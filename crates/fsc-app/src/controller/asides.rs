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
    /// The conversation it was part of is over, and has what there was of it.
    left: bool,
    /// The tool it's using is the one that looks at the screen.
    looks: bool,
    since: Instant,
}

impl Aside {
    pub(super) fn id(&self) -> u64 {
        self.id
    }

    pub(super) fn runs(&self) -> bool {
        !self.stopped
    }
}

/// An answer that hasn't been told yet: an aside's (or what was left of the
/// main one, when the user talked over an aside's before it).
pub(super) struct Ready {
    text: String,
    pub(super) speak: bool,
    /// The user hung up on it: not aloud, whatever `voice.speak` says.
    pub(super) hung_up: bool,
    /// Its place in the history.
    reply: Option<u64>,
}

/// Something the voice was given: a sentence, or all of an aside's answer.
pub(super) struct Told {
    pub(super) text: String,
    /// The reply it's from, if it is from one.
    pub(super) reply: Option<u64>,
    pub(super) aside: Option<Ready>,
}

/// Whether an answer is that the question has to wait. (It may have said
/// something before it looked and found that out.)
pub(super) fn waits(text: &str) -> bool {
    let text = text.trim();
    text.starts_with(WAIT) || text.ends_with(WAIT) || text.lines().any(|l| l.trim() == WAIT)
}

/// `text` without that, or what there is of it so far, at its end.
pub(super) fn unmarked(text: &str) -> &str {
    let text = text.trim_end();
    (2..=WAIT.len()).rev().find_map(|n| text.strip_suffix(&WAIT[..n])).unwrap_or(text)
}

/// `tool` is the one that looks at the screen.
pub(super) fn names_screen_tool(tool: &str) -> bool {
    let tool = tool.to_lowercase();
    SCREEN_TOOL.iter().any(|t| tool.contains(t))
}

/// Some space between words is as good as another.
fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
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

impl State {
    /// How many asides are at work.
    pub(super) fn asides_running(&self) -> usize {
        self.asides.iter().filter(|a| !a.stopped).count()
    }

    /// Something that was said is being worked on or answered.
    pub(super) fn by_voice(&self) -> bool {
        self.voice_turn || self.asides.iter().any(|a| !a.stopped && a.w.speak)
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
        cfg.agent.updates = false; // it's heard once it's done
        let agent = (self.asides_from)(&cfg, id);
        let mut sent = self.context_note(&w.text);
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
        self.st.asides.push(Aside { id, agent, w, text: String::new(), stopped: false, left: false, looks: false, since: Instant::now() });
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
             answer: this session ends with your answer. Say nothing before that, not even what you're looking up: nobody hears \
             it until you're done. The answer is told right after another one, as if in one breath, so \
             begin with a few words that lead over to it and say what it's about, such as \"As for the match, …\", in \
             the user's language. Don't mention sessions.)\n\n"
        ));
        s
    }

    /// For the main session: what was asked and answered beside it.
    /// `can_wait`: it may leave this question until that's done.
    pub(super) fn meanwhile(&mut self, can_wait: bool) -> String {
        let mut s = String::new();
        for (q, a) in std::mem::take(&mut self.st.beside) {
            s.push_str(&format!("(Meanwhile the user also asked: \"{q}\", and you answered: \"{a}\")\n\n"));
        }
        for a in self.st.asides.iter().filter(|a| !a.stopped) {
            s.push_str(&format!("(You're also working on this in another session: \"{}\")\n\n", a.w.text));
        }
        if can_wait {
            s.push_str(&format!(
                "(If what the user asks now needs the result of that, do nothing and answer with exactly {WAIT}: it's \
                 asked again once that's done.)\n\n"
            ));
        }
        s
    }

    /// The agent says its question needs what the asides are doing: it's
    /// asked again after them.
    pub(super) fn wait_for_asides(&mut self, cur: Exchange) {
        let Some(mut w) = cur.again else { return };
        eprintln!("fsc: that question waits for the ones asked before it");
        self.history.remove(cur.reply);
        w.note = self.history.append_to_group(cur.group, Kind::Note, &format!("— {}", tr("WAITING ITS TURN")));
        w.text = cur.question; // with what was added to it
        w.speak &= self.st.voice_turn;
        self.st.wait = None;
        if let Some(conv) = self.st.saved.as_mut().filter(|_| !cur.left) {
            conv.exchanges.pop();
        }
        self.st.waiting.push_front(w);
    }

    /// The session ends, and what the asides do is part of it: they end too,
    /// with what there is of them kept in the saved conversation. It's told
    /// (`save`) what it doesn't know of yet, for its memory update.
    pub(super) fn leave_asides(&mut self, save: bool) {
        self.drop_aside_asks();
        let mut said = std::mem::take(&mut self.st.beside);
        for i in 0..self.st.asides.len() {
            let a = &mut self.st.asides[i];
            if std::mem::replace(&mut a.left, true) {
                continue;
            }
            if !std::mem::replace(&mut a.stopped, true) {
                a.agent.interrupt();
            }
            let text = if waits(&a.text) { String::new() } else { a.text.trim().to_string() };
            let (question, voice) = (a.w.text.clone(), a.w.voice);
            self.record_aside(&question, voice, &text, Some(format!("({})", tr("stopped"))));
            said.push((question, short(&text)));
        }
        if save && self.st.session_dirty && !said.is_empty() {
            let said: Vec<String> = said.iter().map(|(q, a)| format!("User: {q}\nYou: {a}")).collect();
            self.claude.also_said(said.join("\n\n"));
        }
        self.st.recent.clear();
        if let Some(cur) = &mut self.st.current {
            cur.left = true;
        }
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
            AgentEvent::ToolUse { name } => {
                // (It may call others along with it.)
                a.looks |= names_screen_tool(&name);
            }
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

    /// The aside whose permission question `ask` is.
    pub(super) fn aside_of(&self, ask: &str) -> Option<u64> {
        if ask.starts_with(SCREEN_ASK) {
            return self.st.screen_from.filter(|_| self.st.screen_ask.as_ref().is_some_and(|(id, _)| id == ask));
        }
        aside_ask(ask).map(|(n, _)| n)
    }

    /// The screen tool has been called: by which aside? `None`: the main
    /// session (or another program's). Each call is asked about once.
    pub(super) fn looking(&mut self) -> Option<u64> {
        if self.st.current.as_mut().is_some_and(|c| std::mem::take(&mut c.looks)) {
            return None;
        }
        let a = self.st.asides.iter_mut().rfind(|a| !a.stopped && a.looks)?;
        a.looks = false;
        Some(a.id)
    }

    /// The user won't have it look at the screen: it doesn't get to ask.
    fn looks_no_more(&mut self, ask: &str) {
        match aside_ask(ask) {
            Some((n, _)) => self.st.asides.iter_mut().filter(|a| a.id == n).for_each(|a| a.looks = false),
            None => self.st.current.iter_mut().for_each(|c| c.looks = false),
        }
    }

    /// `answer` to an agent's own question whether it may look.
    pub(super) fn may_look(&mut self, ask: &str, answer: Answer) {
        if answer == Answer::Deny {
            self.looks_no_more(ask);
        } else {
            self.st.screen_allowed_at = Some(Instant::now());
        }
        if answer == Answer::Always {
            self.always_look();
        }
    }

    /// An aside's permission question is open. The main reply doesn't wait
    /// for the answer, but isn't to be spoken over the question.
    pub(super) fn aside_asking(&self) -> bool {
        self.st.asks.iter().any(|a| self.aside_of(&a.ask.id).is_some())
    }

    /// Whether the question that led to `ask` was spoken.
    pub(super) fn asked_by_voice(&self, ask: &str) -> bool {
        let aside = self.aside_of(ask).and_then(|n| self.st.asides.iter().find(|a| a.id == n));
        aside.map_or(self.st.voice_turn, |a| a.w.speak)
    }

    /// The group an aside's permission card belongs in.
    pub(super) fn aside_group(&self, ask: &str) -> Option<u64> {
        let n = self.aside_of(ask)?;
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
        let Aside { mut w, text, stopped, left, since, .. } = self.st.asides.remove(i);
        let ids = self.st.asks.iter().map(|a| &a.ask.id).chain(self.st.aside_asks.iter().map(|a| &a.id));
        let open: Vec<String> = ids.filter(|a| self.aside_of(a) == Some(id)).cloned().collect();
        self.st.aside_asks.retain(|a| !open.contains(&a.id));
        let mut next = false;
        for ask in open {
            next |= self.close_ask(&ask, &format!("— {}", tr("NOT ANSWERED")));
        }
        let text = text.trim();
        let stopped = stopped || interrupted;
        if left {
            // Of a conversation that's over, which has it already.
            if let Some(n) = w.note {
                self.history.set_text(n, &format!("— {}", tr("STOPPED")));
            }
        } else if ok && !stopped && waits(text) {
            eprintln!("fsc: the question asked meanwhile waits for the one before it");
            if let Some(n) = w.note {
                self.history.set_text(n, &format!("— {}", tr("WAITING ITS TURN")));
            }
            w.in_turn = Some(id);
            self.st.waiting.push_back(w);
        } else {
            eprintln!("fsc: the question asked meanwhile was {} after {:.1}s", if ok && !stopped { "answered" } else { "ended" }, since.elapsed().as_secs_f32());
            let reply = self.show_aside(&w, text, stopped, &error);
            // The conversation goes on from here.
            self.st.last_activity = Some(Instant::now());
            if ok && !stopped && !text.is_empty() {
                self.remember(&w.text, text);
                self.st.beside.push((w.text.clone(), short(text)));
                self.st.ready.push_back(Ready { text: text.to_string(), speak: w.speak, hung_up: false, reply });
            }
        }
        if next {
            self.next_ask();
        }
        self.scroll_to_end(false);
        self.refresh();
        self.maybe_follow_up();
    }

    /// Show an aside's answer under its question, and save it. Its place.
    fn show_aside(&mut self, w: &Waiting, text: &str, stopped: bool, error: &Option<String>) -> Option<u64> {
        let mut reply = None;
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
            reply = id;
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
        reply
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
                && !r.hung_up
                && match self.st.speak {
                    SpeakMode::Voice => r.speak,
                    SpeakMode::Always => true,
                    SpeakMode::Never => false,
                };
            if !aloud {
                self.st.last_told = r.reply;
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
            self.st.told.push(Told { text: parts.join(" "), reply: r.reply, aside: Some(r) });
            for part in parts {
                self.audio.speak(part);
            }
        }
    }

    /// How much of what the voice was given (`told`) has been begun, when
    /// `cut` is what it's saying. `None`: it can't tell.
    fn begun(&self, cut: Option<&str>) -> Option<usize> {
        let Some(cut) = cut.map(words).filter(|c| !c.is_empty()) else {
            // Nothing's being said: it hasn't begun, or is just done.
            return (!self.st.speaking).then_some(0);
        };
        let says = |t: &Told| {
            let text = words(&t.text);
            text.contains(&cut) || (!text.is_empty() && cut.ends_with(&text))
        };
        self.st.told.iter().rposition(says).map(|i| i + 1)
    }

    /// What's being said (at `cut`), or is about to be, is an aside's answer.
    pub(super) fn over_aside(&self, cut: Option<&str>) -> bool {
        let told = &self.st.told;
        match self.begun(cut) {
            Some(n) => told.get(n.saturating_sub(1)).is_some_and(|t| t.aside.is_some()),
            None => !told.is_empty() && told.iter().all(|t| t.aside.is_some()),
        }
    }

    /// The user speaks, and what the main session does goes on: they don't
    /// speak over its answer, but over an aside's (at `cut`) or nothing.
    pub(super) fn goes_on(&self, cut: Option<&str>) -> bool {
        let st = &self.st;
        let answers = self.cfg.voice.keep_listening && st.claude.busy() && !st.stopping && st.asks.is_empty();
        self.works() || (answers && self.over_aside(cut))
    }

    /// Stop speaking for the user, who isn't speaking over the main reply:
    /// what there is of that is returned, to be said (`say_rest`) once
    /// they're listened to: beginning to do that stops all speech.
    #[must_use]
    pub(super) fn make_way(&mut self, cut: Option<&str>) -> Vec<(String, u64)> {
        let goes_on = self.goes_on(cut) && self.st.asks.is_empty();
        let rest = self.keep_unheard(cut);
        self.stop_speaking();
        if goes_on { rest } else { Vec::new() }
    }

    pub(super) fn say_rest(&mut self, rest: Vec<(String, u64)>) {
        for (text, reply) in rest {
            self.say(text, reply);
        }
    }

    /// What's being said (at `cut`) is to stop: keep asides' answers that
    /// weren't begun, to be told later. If it's one of those that's cut off,
    /// so is what there was of the main reply after it: the rest of a reply
    /// that's still being written is returned instead.
    pub(super) fn keep_unheard(&mut self, cut: Option<&str>) -> Vec<(String, u64)> {
        let over_aside = self.over_aside(cut);
        // (If it can't tell, rather not twice. It can be read.)
        let begun = self.begun(cut).unwrap_or(self.st.told.len());
        self.heard_to(begun);
        let writing = self.st.claude.busy();
        let mut rest = Vec::new();
        let mut keep: Vec<Ready> = Vec::new();
        for t in std::mem::take(&mut self.st.told).into_iter().skip(begun) {
            match (t.aside, t.reply) {
                (Some(r), _) => keep.push(r),
                (None, Some(reply)) if over_aside && writing => rest.push((t.text, reply)),
                (None, Some(reply)) if over_aside => match keep.last_mut().filter(|k| k.reply == Some(reply)) {
                    Some(k) => k.text.push_str(&format!(" {}", t.text)),
                    None => keep.push(Ready { text: t.text, speak: true, hung_up: false, reply: Some(reply) }),
                },
                _ => {}
            }
        }
        for r in keep.into_iter().rev() {
            self.st.ready.push_front(r);
        }
        rest
    }

    /// The first `n` things the voice was given have been heard, or begun.
    pub(super) fn heard_to(&mut self, n: usize) {
        if let Some(reply) = self.st.told.iter().take(n).rev().find_map(|t| t.reply) {
            self.st.last_told = Some(reply);
        }
    }

    /// The reply that's being said, or was last ("say that again").
    pub(super) fn last_heard(&self) -> Option<u64> {
        let begun = self.begun(self.audio.saying().as_deref()).unwrap_or(0);
        let told = self.st.told.iter().take(begun).rev().find_map(|t| t.reply).or(self.st.last_told);
        let there = |id: &u64| self.history.get(*id).is_some_and(|b| !b.text.trim().is_empty());
        told.filter(there).or_else(|| self.history.last_reply())
    }

    /// Begin on what waits for its turn, if it needn't.
    pub(super) fn fill_asides(&mut self) {
        while !self.st.stopping
            && (self.st.claude.busy() || self.st.speaking || self.st.speech_pending)
            && self.aside_free()
            && let Some(i) = self.st.waiting.iter().position(|w| w.in_turn.is_none())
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
    pub(super) fn add_to_aside(&mut self, id: u64, text: &str, voice: bool) -> Option<u64> {
        let a = self.st.asides.iter_mut().find(|a| a.id == id)?;
        a.agent.add(text);
        a.w.speak |= voice;
        a.w.text.push_str(&format!("\n\n{text}"));
        Some(a.w.group)
    }

    /// What they'd still have asked isn't any more.
    fn drop_aside_asks(&mut self) {
        for ask in std::mem::take(&mut self.st.aside_asks) {
            self.send_answer(&ask.id, Answer::Deny);
        }
    }

    /// Stop them all, and tell nothing more.
    pub(super) fn stop_asides(&mut self) {
        self.st.ready.clear();
        self.st.told.clear();
        self.drop_aside_asks();
        for a in self.st.asides.iter_mut().filter(|a| !a.stopped) {
            a.stopped = true;
            a.agent.interrupt();
        }
    }
}
