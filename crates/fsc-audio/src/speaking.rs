//! Speaking replies: sentences queued for the voice, played as they're
//! made, and stopped when it's interrupted.

#[allow(clippy::wildcard_imports)]
use super::*;

/// How long after the user is done speaking a reply that waited for that
/// starts: enough for the UI to say what becomes of it.
pub(crate) const AFTER_USER: Duration = Duration::from_millis(150);

pub(crate) struct Speaking {
    pub(crate) player: Player,
    /// Sentences not yet given to the voice.
    pub(crate) queue: VecDeque<String>,
    /// The voice is making one.
    pub(crate) making: bool,
    /// That one has the wake phrase in it.
    pub(crate) mentions: bool,
    pub(crate) active: bool,
    pub(crate) idle_since: Option<Instant>,
    /// For the log: when there was first something to say.
    pub(crate) asked: Option<Instant>,
    /// It waited for the user to finish speaking since: no measure of the voice.
    pub(crate) waited: bool,
    /// For the log: the speaker ran out while the voice was still making
    /// more: since when, how often, and for how long in all.
    pub(crate) dry_since: Option<Instant>,
    pub(crate) dry: (u32, Duration),
    /// For the log: how loud the mic was meanwhile, and without our speech.
    pub(crate) echo: (Level, Level),
    /// The latest sentences given to the voice, and when each begins (or
    /// will: they're made ahead). For telling our own voice from the user's
    /// and saying where a reply was cut off.
    pub(crate) said: VecDeque<(Instant, String)>,
}

impl Speaking {
    pub(crate) fn new(player: Player) -> Self {
        Self {
            player,
            queue: VecDeque::new(),
            making: false,
            mentions: false,
            active: false,
            idle_since: None,
            asked: None,
            waited: false,
            dry_since: None,
            dry: (0, Duration::ZERO),
            echo: Default::default(),
            said: VecDeque::new(),
        }
    }

    /// The sentence playing at `t`, if it's known.
    pub(crate) fn playing_at(&self, t: Instant) -> Option<&str> {
        self.said.iter().rev().find(|(from, _)| *from <= t).map(|(_, text)| text.as_str())
    }

    /// There's more to say than the player has.
    pub(crate) fn more(&self) -> bool {
        self.making || !self.queue.is_empty()
    }
}

impl<F: Fn(AudioEvent)> Engine<F> {
    /// Start the idle countdown on an open-but-silent player.
    pub(crate) fn idle_player(&mut self) {
        if let Some(s) = self.speaking.as_mut()
            && !s.active
            && !s.more()
            && s.idle_since.is_none()
        {
            s.idle_since = Some(Instant::now());
        }
    }

    /// Make sure an output stream is open (idle until speech is queued).
    pub(crate) fn open_player(&mut self) {
        let Some(tts) = self.tts.as_ref() else { return };
        if let Some(s) = self.speaking.as_mut() {
            s.idle_since = None; // it's about to be needed
            return;
        }
        match Player::open(tts.sample_rate()) {
            Ok(player) => {
                player.set_keep_alive(self.conversation);
                player.set_gain(self.cfg.volume);
                self.speaking = Some(Speaking::new(player));
                self.speaker_failing = false;
            }
            Err(e) => {
                // Tried for every sentence: counted once until it opens.
                if !std::mem::replace(&mut self.speaker_failing, true) {
                    went_wrong(Problem::SpeakerFailed);
                }
                (self.emit)(AudioEvent::Error(format!("audio output: {e:#}")));
            }
        }
    }

    pub(crate) fn queue_speech(&mut self, text: String) {
        if (self.voice_loading.is_some() || self.being_analyzed()) && !text.trim().is_empty() {
            self.unsaid.push(text);
            return;
        }
        if self.tts.is_some() && !text.trim().is_empty() {
            self.open_player();
            if let Some(s) = self.speaking.as_mut() {
                s.idle_since = None;
                if s.asked.is_none() {
                    (s.asked, s.waited) = (Some(Instant::now()), false);
                }
                s.queue.push_back(text);
                return;
            }
        }
        // Couldn't take it (no voice, no output, nothing to say). Still
        // answer, so the UI isn't left waiting for speech that never comes.
        if self.unsaid.is_empty() && !self.speaking.as_ref().is_some_and(|s| s.active || s.more()) {
            (self.emit)(AudioEvent::SpeakingDone);
        }
    }

    /// There's something to say, and it isn't said over the user: while they
    /// speak (or are to, having pressed the talk key) it waits until they're
    /// done. Only waiting to see whether they will gives way to it.
    pub(crate) fn wait_for_user(&mut self) -> bool {
        if !self.speaking.as_ref().is_some_and(|s| !s.active && s.more()) {
            return false;
        }
        match &self.listening {
            Some(l) if l.dictate => false,
            Some(l) if !l.follow_up || l.anyone || l.speech_start.is_some() => true,
            Some(_) => {
                if let Some(l) = self.listening.take() {
                    if self.conversation {
                        self.held = Some(Held::new(l.mic));
                    } else {
                        self.park_mic(l.mic);
                    }
                }
                (self.emit)(AudioEvent::GaveWay);
                false
            }
            // Just done: the UI may want none of it said ("stop").
            None => self.speak_after.is_some_and(|t| t.elapsed() < AFTER_USER),
        }
    }

    pub(crate) fn step_speak(&mut self) {
        let wait = self.wait_for_user();
        let Some(s) = self.speaking.as_mut() else { return };
        s.waited |= wait;
        s.player.revive_if_dead();
        if s.player.gone_for().is_some_and(|t| t > SPEAKER_GONE_MAX) {
            let waiting = !s.active && s.more();
            (self.emit)(AudioEvent::Error("audio output: the speaker is gone".into()));
            self.stop_speaking();
            if waiting {
                (self.emit)(AudioEvent::SpeakingDone);
            }
            // The next thing to say looks for one again.
            self.speaking = None;
            return;
        }
        if let Some(voice) = &self.tts {
            while !wait && s.making && let Some(made) = voice.made() {
                match made {
                    Made::Part(pcm) => {
                        if std::mem::take(&mut s.mentions) {
                            self.said_phrase.retain(|t| t.elapsed() < OWN_VOICE_WINDOW);
                            self.said_phrase.push(Instant::now() + Duration::from_secs_f32(s.player.queued_secs()));
                        }
                        s.player.enqueue(&pcm);
                        s.idle_since = None;
                        if let Some(t) = s.dry_since.take() {
                            took(Step::SpeechGap, t.elapsed());
                            s.dry = (s.dry.0 + 1, s.dry.1 + t.elapsed());
                        }
                        if !s.active {
                            s.active = true;
                            if let Some(t) = s.asked.filter(|_| !s.waited) {
                                took(Step::FirstSound, t.elapsed());
                            }
                            took(Step::SoundDelay, s.player.latency());
                            eprintln!(
                                "fsc: speaking after {:.2}s (mic held: {}, output latency {} ms)",
                                s.asked.map_or(0.0, |t| t.elapsed().as_secs_f32()),
                                self.held.is_some(),
                                s.player.latency().as_millis()
                            );
                            self.analyzer.reset();
                            (self.emit)(AudioEvent::SpeakingStarted);
                        }
                    }
                    Made::End(end) => {
                        s.making = false;
                        s.dry_since = None;
                        if let Err(e) = end {
                            went_wrong(Problem::Speaking);
                            (self.emit)(AudioEvent::Error(format!("speech: {e:#}")));
                        }
                        // Nothing playing and nothing left: report done so the UI moves on.
                        if !s.active && s.queue.is_empty() {
                            (self.held_since, self.paused, self.paused_from) = (None, None, None);
                            s.player.pause(false);
                            s.idle_since = Some(Instant::now());
                            s.asked = None;
                            (self.emit)(AudioEvent::SpeakingDone);
                        }
                    }
                }
            }
            let left = s.player.queued_secs();
            if !s.making
                && left < SPEECH_AHEAD
                && let Some(text) = s.queue.pop_front()
            {
                s.making = true;
                s.mentions = wake::mentions(&text, &self.cfg.wake_phrase);
                s.said.push_back((Instant::now() + Duration::from_secs_f32(left), text.clone()));
                if s.said.len() > SAID_KEPT {
                    s.said.pop_front();
                }
                voice.make(text, left);
            }
            if s.active && s.making && left == 0.0 {
                s.dry_since.get_or_insert_with(Instant::now);
            }
            if let Some(stt) = &self.stt {
                stt.speech_first(!wait && s.making && left < SPEECH_LOW);
            }
        }
        if s.active && !s.more() && !s.player.busy(SPEECH_TAIL) {
            let dry = match s.dry {
                (0, _) => String::new(),
                (n, t) => format!("; waited for the voice {n} times, {:.1}s in all", t.as_secs_f32()),
            };
            let (heard, left) = std::mem::take(&mut s.echo);
            let echo = match (heard.db(), left.db()) {
                (Some(heard), Some(left)) if self.cfg.cancel_echo => format!("; echo {heard:.0} dB, {left:.0} dB left"),
                (Some(heard), _) => format!("; echo {heard:.0} dB"),
                _ => String::new(),
            };
            eprintln!("fsc: finished speaking (output latency {} ms{dry}{echo})", s.player.latency().as_millis());
            // Held or paused as the last of it played: nothing is now.
            (self.held_since, self.paused, self.paused_from) = (None, None, None);
            s.player.pause(false);
            // The user had begun to talk over the last of it, and maybe still
            // is: whether that was a nod, or our own voice, is found out from
            // what's heard in the end (`only_over`).
            if let Some(o) = self.barge.over.take().filter(|o| !self.spotted && o.gap < BARGE_ENDED)
                && let Some(h) = self.held.as_mut()
            {
                let audio = o.audio[o.pre.saturating_sub(CHUNK).min(o.audio.len())..].to_vec();
                h.tail = Tail { audio, theirs: true, ..Tail::default() };
                h.after_speech.clear();
            }
            s.active = false;
            s.asked = None;
            s.dry = Default::default();
            s.idle_since = Some(Instant::now());
            (self.emit)(AudioEvent::SpeakingDone);
        }
        // Opened for a reply that never came (the question was cancelled, or
        // nothing was said after the wake phrase).
        if !s.active && !s.more() && self.held.is_none() && self.listening.is_none() {
            s.idle_since.get_or_insert_with(Instant::now);
        }
        // Release the output device after a few idle seconds (never mid-conversation).
        if !self.conversation
            && s.idle_since.is_some_and(|t| t.elapsed() > Duration::from_secs(3))
            && !s.more()
        {
            self.speaking = None;
        }
    }

    /// Keep `AudioHandle::saying` up to date. Paused, it's still where it was.
    pub(crate) fn note_saying(&self) {
        if self.paused.is_some() || self.held_since.is_some() {
            return;
        }
        let now = self.speaking.as_ref().filter(|s| s.active).and_then(|s| s.playing_at(Instant::now()));
        let mut saying = self.saying.lock().unwrap_or_else(|e| e.into_inner());
        if saying.as_deref() != now {
            *saying = now.map(str::to_string);
        }
    }

    pub(crate) fn stop_speaking(&mut self) {
        if !self.unsaid.is_empty() {
            self.unsaid.clear();
            self.held_since = None;
        }
        // Only an actual interruption ends the hold. A precautionary stop
        // (e.g. when a new prompt is sent) must not release the mic while
        // the reply that needs it hasn't started yet.
        let was_speaking = self.speaking.as_ref().is_some_and(|s| s.active || s.more());
        if was_speaking && let Some(h) = self.held.as_mut() {
            h.since = Instant::now();
        }
        if let Some(s) = self.speaking.as_mut() {
            s.queue.clear();
            if let Some(voice) = &self.tts {
                voice.stop();
            }
            if let Some(stt) = &self.stt {
                stt.speech_first(false);
            }
            (s.making, s.asked, s.dry_since, s.dry) = (false, None, None, Default::default());
            s.player.clear();
            // Cut off (when it was paused, if it was) before it got to the
            // wake phrase.
            let cut = self.paused_from.unwrap_or_else(Instant::now);
            self.said_phrase.retain(|t| *t <= cut);
            self.paused = None;
            self.paused_from = None;
            self.held_since = None;
            self.barge.over = None;
            s.echo = Default::default();
            if s.active {
                s.active = false;
                s.idle_since = Some(Instant::now());
                (self.emit)(AudioEvent::SpeakingDone);
            }
        }
    }
}
