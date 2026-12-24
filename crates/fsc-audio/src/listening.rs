//! An utterance being listened to (the talk key, a follow-up, dictation):
//! its audio, the pause after it, and what's transcribed ahead of its end.

#[allow(clippy::wildcard_imports)]
use super::*;

pub(crate) struct Listening {
    pub(crate) mic: Mic,
    pub(crate) follow_up: bool,
    /// The agent is working meanwhile: it waits for as long as that takes.
    pub(crate) working: bool,
    /// When real (non-zero) audio started arriving.
    pub(crate) live: Option<Instant>,
    pub(crate) pcm: Vec<f32>,
    pub(crate) pending: Vec<f32>,
    pub(crate) speech_start: Option<usize>,
    pub(crate) last_speech: usize,
    pub(crate) onset: Onset,
    /// Whose speech counts.
    pub(crate) gate: Gate,
    /// Anyone's voice counts: the user asked to be heard (the talk key),
    /// rather than it listening for a follow-up by itself.
    pub(crate) anyone: bool,
    /// Chunks since the speech being heard now began, if it has.
    pub(crate) going_on: usize,
    /// Chunks since there was any.
    pub(crate) pause: usize,
    pub(crate) told_quiet: bool,
    pub(crate) started: Instant,
    /// What was said so far, being transcribed while the pause after it
    /// shows whether that was all.
    pub(crate) ahead: Option<Ahead>,
    /// When the pause after it ends what's said.
    pub(crate) ender: turn::Ender,
    /// What's being said, as it's said (`[voice] live_text`).
    pub(crate) live_text: Option<LiveRun>,
    /// Dictation: longer pauses, a longer limit, and the text goes back as
    /// `Dictated`.
    pub(crate) dictate: bool,
    /// What we were saying as they began, if that may have been heard too,
    /// and where in `pcm` it was over.
    pub(crate) ours: Option<(String, usize)>,
    /// The latest sentences we said, if what's heard began over the last of
    /// that and may be no more than a nod.
    pub(crate) unsure: Option<Vec<String>>,
}

/// Dictating, a pause this long ends it (the key ends it sooner): people
/// stop to think.
pub(crate) const DICTATE_PAUSE: Duration = Duration::from_secs(4);

/// The most that's dictated at once.
pub(crate) const DICTATE_MAX: Duration = Duration::from_secs(300);

/// The pause after what was said, in samples.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct Pause {
    /// Without the user clearly speaking: enough of it ends the segment.
    pub(crate) silence: usize,
    /// Since the last sound that might be speech. A word trailing off isn't
    /// clear enough to go on with, but belongs in what's transcribed.
    pub(crate) quiet: usize,
}

impl Pause {
    /// One more chunk in which the user isn't clearly speaking. `p`: how much
    /// like speech it is; `theirs`: it would be the user's.
    pub(crate) fn add(&mut self, p: f32, theirs: bool) {
        if p < VAD_OFF || !theirs {
            self.silence += CHUNK;
        }
        self.quiet = if (VAD_OFF..VAD_ON).contains(&p) { 0 } else { self.quiet + CHUNK };
    }
}

/// A transcription begun before it was known to be needed.
pub(crate) struct Ahead {
    /// The audio it's of: from and to, in `Listening::pcm`.
    pub(crate) of: (usize, usize),
    /// What was heard, and how long that took.
    pub(crate) rx: Later<(anyhow::Result<String>, Duration)>,
    /// What came back on `rx`, once it has.
    pub(crate) heard: Option<(anyhow::Result<String>, Duration)>,
    pub(crate) _wanted: Wanted,
}

impl Listening {
    /// What we were saying as they began at `start`, and where that was over.
    pub(crate) fn over_ours(&self, start: usize) -> Option<(&str, usize)> {
        self.ours.as_ref().filter(|(_, until)| *until > start).map(|(ours, until)| (ours.as_str(), *until))
    }

    /// What was heard is as good as silence: it goes on waiting for the
    /// user, and the wait to hang up isn't restarted (a TV talking on would
    /// otherwise keep the conversation open for ever).
    pub(crate) fn start_over(&mut self, gate: Gate) {
        self.gate = gate;
        self.speech_start = None;
        self.ahead = None;
        self.live_text = None;
        self.going_on = 0;
        (self.ours, self.unsure) = (None, None);
        self.onset.reset();
    }
}

impl Ahead {
    pub(crate) fn start(stt: &Arc<Stt>, pcm: &[f32], of: (usize, usize)) -> Option<Self> {
        let wanted = Wanted::default();
        let (stt, stop, audio) = (stt.clone(), wanted.stop(), pcm[of.0..of.1].to_vec());
        let run = move || {
            let t = Instant::now();
            let heard = stt.hear(Listen::Said, &audio, &stop);
            (heard, t.elapsed())
        };
        // Without the thread, it's transcribed at the end as ever.
        let rx = Later::spawn("fsc-stt", run).ok()?;
        Some(Self { of, rx, heard: None, _wanted: wanted })
    }

    /// What was heard, if it's in.
    pub(crate) fn text(&mut self) -> Option<&str> {
        if self.heard.is_none() {
            self.heard = self.rx.try_recv().ok();
        }
        self.heard.as_ref().and_then(|(r, _)| r.as_deref().ok())
    }

    /// What was heard, waiting for it if need be.
    pub(crate) fn wait(self) -> Option<(anyhow::Result<String>, Duration)> {
        self.heard.or_else(|| self.rx.wait())
    }
}

/// What was heard, as the event for what was asked: a question, or dictation.
pub(crate) fn answer(dictate: bool, text: String) -> AudioEvent {
    if dictate { AudioEvent::Dictated(text) } else { AudioEvent::Transcript(text) }
}

/// What to transcribe of `len` samples: from `start` to `last_speech`, and a
/// little either side.
pub(crate) fn said(start: usize, last_speech: usize, len: usize) -> (usize, usize) {
    let a = start.saturating_sub(PAD);
    (a, (last_speech + PAD).min(len).max(a))
}
