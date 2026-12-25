//! Where the wait for an answer went: the agent thinking, its tools (mostly
//! looking things up), the user being asked for permission, or fscd hearing
//! the question and making the speech. Logged once per question, so a slow
//! answer can be told from a slow app. No events are known here: the
//! controller says what happened and when.

use std::time::{Duration, Instant};

use fsc_core::timings::{Step, took};

/// How many tools the line names.
const NAMED: usize = 8;

/// Who was being waited for.
#[derive(Clone, Copy)]
enum On {
    Agent,
    Tools,
    User,
    Fsc,
}

type Spent = [Duration; 4];

struct Running {
    id: String,
    kind: String,
    since: Instant,
}

pub struct Wait {
    /// When `spent` was last brought up to date.
    mark: Instant,
    spent: Spent,
    running: Vec<Running>,
    /// The tools that ended, and how long each took.
    ran: Vec<(String, Duration)>,
    asking: bool,
    /// The wait up to the answer's first words. Words before a tool ("Let me
    /// look that up") aren't the answer: the next tool takes this back.
    began: Option<Spent>,
    /// The answer's first words went to the voice, and aren't heard yet.
    saying: Option<Instant>,
    over: bool,
    /// Something has been said aloud since the question.
    pub said: bool,
    /// It's been long enough to say that it's being looked up.
    pub due: bool,
}

impl Wait {
    /// The question was sent at `now`, having ended at `ended` (a spoken one
    /// is transcribed in between).
    pub fn new(ended: Instant, now: Instant) -> Self {
        let mut spent = Spent::default();
        spent[On::Fsc as usize] = now.saturating_duration_since(ended);
        Self { mark: now, spent, running: Vec::new(), ran: Vec::new(), asking: false, began: None, saying: None, over: false, said: false, due: false }
    }

    fn lap(&mut self, now: Instant) {
        let on = if self.asking {
            On::User
        } else if self.running.is_empty() {
            On::Agent
        } else {
            On::Tools
        };
        self.spent[on as usize] += now.saturating_duration_since(self.mark);
        self.mark = now;
    }

    pub fn tool_runs(&mut self, id: String, kind: String, now: Instant) {
        self.lap(now);
        self.running.push(Running { id, kind, since: now });
        self.began = None;
        self.saying = None;
    }

    pub fn tool_ends(&mut self, id: &str, now: Instant) {
        let Some(i) = self.running.iter().position(|r| r.id == id) else { return };
        self.lap(now);
        let r = self.running.remove(i);
        self.ran.push((r.kind, now.saturating_duration_since(r.since)));
    }

    /// A permission question is open, or none is any more.
    pub fn asks(&mut self, asking: bool, now: Instant) {
        self.lap(now);
        self.asking = asking;
    }

    /// The answer's first words: shown, or with `to_voice` given to the
    /// voice, which `speaks` later.
    pub fn answers(&mut self, to_voice: bool, now: Instant) {
        if self.began.is_none() {
            self.lap(now);
            self.began = Some(self.spent);
            self.saying = to_voice.then_some(now);
        }
    }

    pub fn speaks(&mut self, now: Instant) {
        if let (Some(since), Some(began)) = (self.saying.take(), self.began.as_mut()) {
            began[On::Fsc as usize] += now.saturating_duration_since(since);
        }
    }

    /// Nothing more will be heard of it.
    pub fn silenced(&mut self) {
        self.saying = None;
    }

    pub fn ends(&mut self, now: Instant) {
        self.lap(now);
        self.over = true;
    }

    /// The turn is over and its first words, if spoken, were heard.
    pub fn known(&self) -> bool {
        self.over && self.saying.is_none()
    }

    /// Keep the times of an answer, for the performance report.
    pub fn time(&self) {
        let Some(spent) = self.began else { return };
        took(Step::AnswerAll, spent.iter().sum());
        for (on, step) in [(On::Agent, Step::AnswerAi), (On::Tools, Step::AnswerTools), (On::User, Step::AnswerPermission), (On::Fsc, Step::AnswerFsc)] {
            // Only where there were tools, or permission was asked.
            if !spent[on as usize].is_zero() {
                took(step, spent[on as usize]);
            }
        }
    }

    /// For the log. Anything that isn't a number comes after a semicolon:
    /// `fsc report` leaves that out.
    pub fn line(&self, agent: &str) -> String {
        let spent = self.began.unwrap_or(self.spent);
        let s = |d: Duration| format!("{:.1}s", d.as_secs_f32());
        let mut line = format!(
            "{} {}: {agent} {}",
            if self.began.is_some() { "answered after" } else { "no answer in" },
            s(spent.iter().sum()),
            s(spent[On::Agent as usize])
        );
        for (on, what) in [(On::Tools, "its tools"), (On::User, "your permission"), (On::Fsc, "fsc")] {
            if spent[on as usize] >= Duration::from_millis(50) {
                line.push_str(&format!(", {what} {}", s(spent[on as usize])));
            }
        }
        if !self.ran.is_empty() {
            let named: Vec<_> = self.ran.iter().take(NAMED).map(|(kind, took)| format!("{kind} {}", s(*took))).collect();
            line.push_str(&format!("; {}", named.join(", ")));
            if self.ran.len() > NAMED {
                line.push_str(&format!(" and {} more", self.ran.len() - NAMED));
            }
        }
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock() -> impl Fn(u64) -> Instant {
        let t = Instant::now();
        move |ms| t + Duration::from_millis(ms)
    }

    #[test]
    fn a_spoken_question_with_two_lookups_at_once() {
        let t = clock();
        let mut w = Wait::new(t(0), t(300));
        // Words before the lookups aren't the answer.
        w.answers(true, t(1300));
        w.speaks(t(1500));
        w.tool_runs("a".into(), "Bash".into(), t(2300));
        w.tool_runs("b".into(), "WebFetch".into(), t(2300));
        w.tool_ends("a", t(5300));
        w.tool_ends("b", t(12300));
        w.tool_ends("never started", t(12300));
        w.answers(true, t(14300));
        // Only the first words count.
        w.answers(true, t(15000));
        w.ends(t(14400));
        assert!(!w.known());
        w.speaks(t(14500));
        assert!(w.known());
        assert_eq!(w.line("Claude"), "answered after 14.5s: Claude 4.0s, its tools 10.0s, fsc 0.5s; Bash 3.0s, WebFetch 10.0s");
    }

    #[test]
    fn waiting_for_permission_is_the_users() {
        let t = clock();
        let mut w = Wait::new(t(0), t(0));
        w.tool_runs("a".into(), "Bash".into(), t(1000));
        w.asks(true, t(1000));
        w.asks(false, t(6000));
        w.tool_ends("a", t(7000));
        w.answers(false, t(8000));
        w.ends(t(9000));
        assert!(w.known());
        assert_eq!(w.line("Codex"), "answered after 8.0s: Codex 2.0s, its tools 1.0s, your permission 5.0s; Bash 6.0s");
    }

    #[test]
    fn stopped_before_an_answer() {
        let t = clock();
        let mut w = Wait::new(t(0), t(0));
        w.ends(t(2000));
        assert!(w.known());
        assert_eq!(w.line("Claude"), "no answer in 2.0s: Claude 2.0s");
    }
}
