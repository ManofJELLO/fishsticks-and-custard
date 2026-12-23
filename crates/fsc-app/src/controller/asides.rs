//! Questions asked while the agent is busy with another. Each gets a session
//! of its own (an "aside"), so they're worked on at the same time, and the
//! answers are told one after another, as one: each as soon as it's there and
//! nobody else is speaking. The sessions know of each other by what they're
//! told here; one that needs the other's result says so, and then the
//! question waits its turn (`Waiting`).

use super::*;

/// What an aside answers when its question has to wait for the main one.
const WAIT: &str = "[[wait]]";
/// Its permission questions, among all the open ones: `aside-<n>:<id>`.
const ASIDE_ASK: &str = "aside-";
/// How many exchanges an aside is told of, and how much of each answer.
const RECENT: usize = 6;
const RECENT_CHARS: usize = 800;

/// Starts a session for aside `n`.
pub(super) type StartAside = Box<dyn FnMut(&Config, u64) -> AgentHandle>;

pub(super) struct Aside {
    id: u64,
    agent: AgentHandle,
    pub(super) w: Waiting,
    text: String,
    /// It was told to stop; what's left is its end.
    stopped: bool,
    since: Instant,
}

/// An aside's answer that hasn't been told yet.
pub(super) struct Ready {
    text: String,
    pub(super) speak: bool,
}

/// Something the voice was given: a sentence, or all of an aside's answer.
pub(super) struct Told {
    pub(super) text: String,
    pub(super) aside: Option<Ready>,
}

/// The first `RECENT_CHARS` of `text`.
fn short(text: &str) -> String {
    match text.char_indices().nth(RECENT_CHARS) {
        Some((i, _)) => format!("{}…", &text[..i]),
        None => text.to_string(),
    }
}

/// The aside whose question `id` is, and what it calls it.
fn aside_ask(id: &str) -> Option<(u64, &str)> {
    let (n, own) = id.strip_prefix(ASIDE_ASK)?.split_once(':')?;
    Some((n.parse().ok()?, own))
}

pub(super) fn is_aside_ask(id: &str) -> bool {
    aside_ask(id).is_some()
}

impl State {
    /// How many asides are at work.
    pub(super) fn asides_running(&self) -> usize {
        self.asides.iter().filter(|a| !a.stopped).count()
    }
}

impl Controller {
    /// Whether another question can be worked on right now.
    pub(super) fn aside_free(&self) -> bool {
        self.st.asides_running() < self.cfg.agent.parallel as usize && !self.st.quitting
    }

    /// Work on `w` in a session of its own, beside what's going on.
    pub(super) fn start_aside(&mut self, mut w: Waiting) {
        self.st.asides_made += 1;
        let id = self.st.asides_made;
        let mut cfg = self.cfg.clone();
        cfg.agent.backend = self.st.agent;
        cfg.voice.language = self.st.language.clone();
        let agent = (self.asides_from)(&cfg, id);
        let mut sent = self.window_note();
        sent.push_str(&self.briefing());
        if let Some(cut) = w.cut.take() {
            sent.push_str(&cut_note(&cut));
        }
        sent.push_str(&w.text);
        agent.ask(fsc_core::agent::Prompt { text: sent, images: w.image.iter().cloned().collect() });
        let note = format!("— {}", tr("WORKING ON THIS TOO"));
        match w.note {
            Some(n) => self.history.set_text(n, &note),
            None => w.note = self.history.append_to_group(w.group, Kind::Note, &note),
        }
        self.st.asides.push(Aside { id, agent, w, text: String::new(), stopped: false, since: Instant::now() });
        self.flash_meta(tr("WORKING ON THIS TOO"));
        self.refresh();
    }

    /// What an aside has to know: what was said before, what's being worked
    /// on, and how to answer.
    fn briefing(&self) -> String {
        let mut s = String::from(
            "(You're answering beside yourself: the user asked this while you're busy with something else in another session.",
        );
        if !self.st.recent.is_empty() {
            s.push_str(" The conversation so far:");
            for (q, a) in &self.st.recent {
                s.push_str(&format!("\n\nUser: {q}\nYou: {a}"));
            }
            s.push_str("\n\n");
        }
        let main = self.st.current.as_ref().filter(|c| !c.unprompted).map(|c| c.question.as_str());
        let busy: Vec<String> =
            main.into_iter().chain(self.st.asides.iter().filter(|a| !a.stopped).map(|a| a.w.text.as_str())).map(|q| format!("\"{q}\"")).collect();
        if !busy.is_empty() {
            s.push_str(&format!(" Still being worked on there: {}.", busy.join(", ")));
        }
        s.push_str(&format!(
            " If this needs the result of that, or would change the same files or settings, do nothing and answer with \
             exactly {WAIT}: it's asked again once that's done. Otherwise go ahead, and finish everything before you \
             answer: this session ends with your answer. It's told right after another one, as if in one breath, so \
             begin with a few words that lead over to it and say what it's about, such as \"As for the match, …\", in \
             the user's language. Don't mention sessions.)\n\n"
        ));
        s
    }

    /// For the main session: what was asked and answered beside it.
    pub(super) fn meanwhile(&mut self) -> String {
        let mut s = String::new();
        for (q, a) in std::mem::take(&mut self.st.beside) {
            s.push_str(&format!("(Meanwhile the user also asked: \"{q}\", and you answered: \"{a}\")\n\n"));
        }
        for a in self.st.asides.iter().filter(|a| !a.stopped) {
            s.push_str(&format!("(You're also working on this in another session: \"{}\")\n\n", a.w.text));
        }
        s
    }

    /// Keep an exchange for the asides to know.
    pub(super) fn remember(&mut self, question: &str, answer: &str) {
        self.st.recent.push_back((question.to_string(), short(answer.trim())));
        if self.st.recent.len() > RECENT {
            self.st.recent.pop_front();
        }
    }

    pub fn aside_event(&mut self, id: u64, e: AgentEvent) {
        // (It may be over, and what was to be added to it came too late.)
        if let AgentEvent::NotAdded(text) = &e {
            return self.not_added(text);
        }
        let Some(a) = self.st.asides.iter_mut().find(|a| a.id == id) else { return };
        match e {
            AgentEvent::TextDelta(t) => a.text.push_str(&t),
            AgentEvent::Permission(ask) if a.stopped => a.agent.answer(ask.id, Answer::Deny),
            AgentEvent::Permission(mut ask) => {
                ask.id = format!("{ASIDE_ASK}{id}:{}", ask.id);
                self.st.aside_asks.push_back(ask);
                self.put_aside_asks();
            }
            AgentEvent::PermissionClosed { id: own } => {
                let ask = format!("{ASIDE_ASK}{id}:{own}");
                self.st.aside_asks.retain(|a| a.id != ask);
                if self.close_ask(&ask, &format!("— {}", tr("WITHDRAWN"))) {
                    self.next_ask();
                }
            }
            AgentEvent::TurnDone { ok, interrupted, error } => self.aside_done(id, ok, interrupted, error),
            _ => {}
        }
    }

    /// Ask what the asides need permission for. Not in the middle of a reply:
    /// the question would be spoken into it.
    pub(super) fn put_aside_asks(&mut self) {
        while self.st.claude != Phase::Responding
            && let Some(ask) = self.st.aside_asks.pop_front()
        {
            self.on_permission(ask);
        }
    }

    /// The group an aside's permission card belongs in.
    pub(super) fn aside_group(&self, ask: &str) -> Option<u64> {
        let (n, _) = aside_ask(ask)?;
        self.st.asides.iter().find(|a| a.id == n).map(|a| a.w.group)
    }

    /// Answer an aside's permission question. Whether it was one.
    pub(super) fn answer_aside(&mut self, ask: &str, answer: Answer) -> bool {
        let Some((n, own)) = aside_ask(ask) else { return false };
        if let Some(a) = self.st.asides.iter().find(|a| a.id == n) {
            a.agent.answer(own, answer);
        }
        true
    }

    fn aside_done(&mut self, id: u64, ok: bool, interrupted: bool, error: Option<String>) {
        let Some(i) = self.st.asides.iter().position(|a| a.id == id) else { return };
        // (Its session ends here, as `agent` is dropped.)
        let Aside { mut w, text, stopped, since, .. } = self.st.asides.remove(i);
        let its = |ask: &str| aside_ask(ask).is_some_and(|(n, _)| n == id);
        self.st.aside_asks.retain(|a| !its(&a.id));
        let open: Vec<String> = self.st.asks.iter().map(|a| a.ask.id.clone()).filter(|a| its(a)).collect();
        let mut next = false;
        for ask in open {
            next |= self.close_ask(&ask, &format!("— {}", tr("NOT ANSWERED")));
        }
        let text = text.trim();
        let stopped = stopped || interrupted;
        if ok && !stopped && text.starts_with(WAIT) {
            eprintln!("fsc: the question asked meanwhile waits for the one before it");
            if let Some(n) = w.note {
                self.history.set_text(n, &format!("— {}", tr("WAITING ITS TURN")));
            }
            w.in_turn = true;
            self.st.waiting.push_back(w);
        } else {
            eprintln!("fsc: the question asked meanwhile was {} after {:.1}s", if ok && !stopped { "answered" } else { "ended" }, since.elapsed().as_secs_f32());
            self.show_aside(&w, text, stopped, &error);
            if ok && !stopped && !text.is_empty() {
                self.remember(&w.text, text);
                self.st.beside.push((w.text.clone(), short(text)));
                self.st.ready.push_back(Ready { text: text.to_string(), speak: w.speak });
            }
        }
        if next {
            self.next_ask();
        }
        self.scroll_to_end(false);
        self.refresh();
        self.maybe_follow_up();
    }

    /// Show an aside's answer under its question, and save it.
    fn show_aside(&mut self, w: &Waiting, text: &str, stopped: bool, error: &Option<String>) {
        if let Some(n) = w.note {
            self.history.remove(n);
        }
        if !text.is_empty() {
            let id = self.history.append_to_group(w.group, Kind::Reply, text);
            // Cleared away: only what's still wanted is shown again.
            let id = id.or_else(|| (!stopped).then(|| self.history.push_item(Kind::Reply, text)));
            if let Some(id) = id {
                self.history.update(id, |b| b.finished = true);
            }
        }
        let note = if stopped {
            Some(tr("STOPPED"))
        } else if text.is_empty() && error.is_none() {
            Some(tr("NO REPLY"))
        } else {
            None
        };
        if let Some(note) = note {
            self.history.append_to_group(w.group, Kind::Note, &format!("— {note}"));
        }
        if let Some(e) = error {
            self.history.append_to_group(w.group, Kind::Error, &format!("! {e}"));
        }
        self.effects.push(Effect::HistoryShown(true));
        let note = if stopped { Some(format!("({})", tr("stopped"))) } else { error.as_ref().map(|e| format!("! {e}")) };
        self.record_aside(&w.text, w.voice, text, note);
    }

    /// Tell what the asides have found: right after what's being said, as if
    /// it went on, but not into a reply that's still coming, nor over the
    /// user.
    pub(super) fn tell_ready(&mut self) {
        loop {
            let st = &self.st;
            let theirs = st.transcribing || (st.listening.is_some() && (st.speech_started || !st.follow_up));
            let other = st.reading.is_some() || st.dictating.is_some() || st.learning.is_some() || st.quitting;
            if theirs || other || !st.asks.is_empty() || st.claude == Phase::Responding || st.stopping {
                return;
            }
            let Some(r) = self.st.ready.pop_front() else { return };
            let aloud = self.st.voice.tts
                && match self.st.speak {
                    SpeakMode::Voice => r.speak,
                    SpeakMode::Always => true,
                    SpeakMode::Never => false,
                };
            if !aloud {
                if (!self.is_open() || self.headless()) && self.cfg.ui.notify_when_hidden {
                    notify(&r.text);
                }
                continue;
            }
            let mut buf = SentenceBuffer::default();
            buf.set_language(self.st.spoken.language());
            let mut parts = buf.push(&r.text);
            parts.extend(buf.flush());
            if parts.is_empty() {
                continue;
            }
            // Not the reply whose wait is being timed.
            self.st.beside_speaks |= !(self.st.speaking || self.st.speech_pending);
            self.st.speech_pending = true;
            for part in parts {
                self.audio.speak(part);
            }
            self.st.told.push(Told { text: r.text.clone(), aside: Some(r) });
        }
    }

    /// The user spoke over what was being said, at `cut`: an answer that was
    /// to follow it is still to be told.
    pub(super) fn keep_untold(&mut self, cut: Option<&str>) {
        let words = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
        let told = std::mem::take(&mut self.st.told);
        let Some(cut) = cut.map(words).filter(|c| !c.is_empty()) else { return };
        let said = |t: &Told| words(&t.text).contains(&cut) || cut.ends_with(&words(&t.text));
        // (Unknown: rather not twice. It can be read.)
        let Some(at) = told.iter().rposition(said) else { return };
        for r in told.into_iter().skip(at + 1).rev().filter_map(|t| t.aside) {
            self.st.ready.push_front(r);
        }
    }

    /// Begin on what waits for its turn, if it needn't.
    pub(super) fn fill_asides(&mut self) {
        while !self.st.stopping
            && (self.st.claude.busy() || self.st.speaking || self.st.speech_pending)
            && self.aside_free()
            && let Some(i) = self.st.waiting.iter().position(|w| !w.in_turn)
            && let Some(w) = self.st.waiting.remove(i)
        {
            self.start_aside(w);
        }
    }

    /// The aside that was asked last, if that's the last question there is:
    /// "also…" is about that.
    pub(super) fn last_aside(&self) -> Option<u64> {
        let a = self.st.asides.iter().rfind(|a| !a.stopped)?;
        self.st.current.as_ref().is_none_or(|c| c.since < a.since).then_some(a.id)
    }

    /// Give aside `id` more for what it's doing. Its group.
    pub(super) fn add_to_aside(&mut self, id: u64, text: &str) -> Option<u64> {
        let a = self.st.asides.iter_mut().find(|a| a.id == id)?;
        a.agent.add(text);
        a.w.text.push_str(&format!("\n\n{text}"));
        Some(a.w.group)
    }

    /// Stop them all, and tell nothing more.
    pub(super) fn stop_asides(&mut self) {
        self.st.ready.clear();
        self.st.told.clear();
        for ask in std::mem::take(&mut self.st.aside_asks) {
            self.answer_aside(&ask.id, Answer::Deny);
        }
        for a in self.st.asides.iter_mut().filter(|a| !a.stopped) {
            a.stopped = true;
            a.agent.interrupt();
        }
    }
}
