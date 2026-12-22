//! The voice pipeline, run on one dedicated thread:
//!
//! ```text
//! watch:   mic ─► VAD segments ─► whisper ─► wake phrase? ─► Wake
//! listen:  mic (16 kHz) ─► Silero VAD endpointing ─► whisper ─► Transcript
//! speak:   sentence ─► espeak-ng + Piper (own thread, works ahead) ─► speaker
//! both:    recent samples ─► FFT ─► Spectrum (for the visualiser)
//! ```
//!
//! The UI talks to it through `AudioHandle` and hears back through the
//! `emit` callback.
//!
//! There is one microphone, handed between three owners: `Watching` (idle,
//! waiting for the wake phrase), `Listening` (capturing a prompt) and `Held`
//! (open while a reply is pending or a conversation is open; it only
//! listens for the wake phrase, so you can talk over a reply).
//! `take_mic` and `park_mic` move it between them.

mod cpu;
mod echo;
mod io;
mod live;
mod near;
mod report;
mod speaker;
mod spectrum;
mod speeds;
mod stt;
mod tts;
mod turn;
mod vad;
mod wake;

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use fsc_core::commands::{self, SpokenCommand};
use fsc_core::config::{OnlyMyVoice, VoiceConfig};
use fsc_core::models;
use fsc_core::turn_words;

use echo::Echo;
use io::{MIC_RATE, Mic, Player};
use near::{Gate, Level};
use spectrum::Analyzer;
use stt::{Listen, Stt, Wanted};
use tts::{Made, Tts, Voice};
use vad::{CHUNK, Vad};

pub use report::report;
pub use spectrum::BANDS;
pub use io::{Microphone, device_setting, is_device_id, microphones, which_mic};
pub use wake::check_phrase as check_wake_phrase;

/// Whether the user's voice is learned: the seconds of speech it was
/// learned from.
pub fn voice_learned() -> Option<f32> {
    speaker::learned(&speaker::print_path()?)
}

#[derive(Debug, Clone)]
pub enum AudioEvent {
    /// What's being said so far (`[voice] live_text`), as the live-text
    /// model hears it: only to watch; `Transcript` has what was said.
    Live(String),
    /// Models finished loading. `stt`/`tts` say which halves work.
    /// `cpu_fallback`: there's no GPU, or a slow one, so a smaller speech
    /// model is used.
    Ready { stt: bool, tts: bool, missing_models: bool, cpu_fallback: bool },
    /// The mic is open but delivering silence (e.g. Bluetooth earbuds still
    /// switching to their headset profile, which can take several seconds).
    MicWaiting,
    /// Real audio is now arriving: speak.
    MicLive,
    /// The mic named in `voice.input_device` is missing (`Some(name)`): it's
    /// waited for, never swapped for another. `None`: it's back.
    MicMissing(Option<String>),
    /// Band levels 0..1, low to high frequency.
    Spectrum(Vec<f32>),
    /// The VAD heard speech start.
    SpeechStarted,
    /// Waiting for a follow-up, it's ignoring someone much quieter than the
    /// user (`voice.ignore_quieter_by`). Said once each time it listens.
    TooQuiet,
    /// Waiting for a follow-up, it ignored someone whose voice isn't the
    /// user's (`voice.only_my_voice`, once their voice is learned).
    OtherVoice,
    /// Learning the user's voice (the id `learn_voice` was given): how far
    /// along, in percent.
    Learning(u64, u32),
    /// Learning the user's voice ended: the seconds of speech their print is
    /// made from, or why it failed (for the user).
    Learned(u64, Result<f32, String>),
    /// Capture ended; whisper is running.
    Transcribing,
    /// What was dictated (`AudioHandle::dictate`), as heard. Empty if
    /// nothing intelligible was.
    Dictated(String),
    /// Final text. Empty if nothing intelligible was heard.
    Transcript(String),
    /// A conversation follow-up waited `hang_up_after_secs` and nobody
    /// spoke. The mic is held until the UI ends the conversation.
    NobodySpoke,
    SpeakingStarted,
    SpeakingDone,
    /// A `stop_speaking` has been carried out. Speaking events before this
    /// were for the speech it cut off; those after, for speech queued later.
    SpeechStopped,
    /// After `set_language`: whether `voice` loaded (`false`: it isn't
    /// downloaded, or is broken; replies aren't spoken meanwhile).
    Voice { voice: String, ok: bool },
    /// The wake phrase was heard at the start of what's still being said:
    /// show that it's listening. `Wake` follows once it's all been heard
    /// (or `WakeDropped`, if the whole of it turns out not to start with
    /// the phrase); `Transcribing` meanwhile, once it's been said.
    WakeSpotted,
    /// What `WakeSpotted` was for wasn't the wake phrase after all.
    WakeDropped,
    /// The wake phrase was heard. `command` is anything said right after it
    /// in the same breath ("fishsticks and custard, what time is it?").
    Wake { command: Option<String> },
    /// In a conversation, the user talked over our speech: it's stopped,
    /// and what they're saying is already being listened to as the next
    /// question (`MicLive` follows). `cut`: the sentence it was cut off in.
    Interrupted { cut: Option<String> },
    /// In a conversation, a short command was said over our speech
    /// ("louder", "wait", "say that again"). Our speech carries on after
    /// one that changes how it sounds, is held after "wait" (until "go on",
    /// which comes too), and is left paused for the UI after the others.
    /// "Stop" comes as `Interrupted`.
    Command(SpokenCommand),
    Error(String),
}

enum Cmd {
    /// `follow_up`: part of an ongoing conversation; wait for speech
    /// indefinitely instead of giving up after `no_speech_timeout_ms`.
    Listen { follow_up: bool, dictate: bool },
    /// While on, the mic stays open between utterances (headset stays in
    /// its two-way profile), like a phone call.
    Conversation(bool),
    /// End the utterance now (push-to-talk released) and transcribe it.
    Finish,
    /// Abandon the utterance.
    Cancel,
    Speak(String),
    StopSpeaking,
    /// The reply won't be spoken; don't keep the mic open for it.
    ReleaseMic,
    /// Enable/disable wake-phrase watching (the tray's mute).
    WakeEnabled(bool),
    /// Listen for another phrase (already checked with `check_wake_phrase`).
    WakePhrase(String),
    /// Use another microphone (`voice.input_device`) from now on.
    InputDevice(String),
    /// Hear `whisper` (a language code or "auto") and speak with Piper
    /// voice `voice` from now on.
    Language { whisper: String, voice: String },
    /// Learn the user's voice (its events carry this id), or stop learning it.
    Learn(Option<u64>),
    /// Forget the user's voice: anyone's goes again.
    ForgetVoice,
    /// A permission question is open (or isn't any more).
    Asking(bool),
    /// Hold our speech where it is until told to carry on ("wait").
    Hold(bool),
    /// How loud our voice is, and how fast it talks.
    Volume(f32),
    Speed(f32),
    /// Show what's being said as it's said (`[voice] live_text`).
    LiveText(bool),
}

#[derive(Clone)]
pub struct AudioHandle {
    tx: mpsc::Sender<Cmd>,
}

impl AudioHandle {
    pub fn listen(&self) {
        let _ = self.tx.send(Cmd::Listen { follow_up: false, dictate: false });
    }
    pub fn listen_follow_up(&self) {
        let _ = self.tx.send(Cmd::Listen { follow_up: true, dictate: false });
    }
    /// Hear what the user dictates: answered with `Dictated`, not
    /// `Transcript`. `finish` ends it.
    pub fn dictate(&self) {
        let _ = self.tx.send(Cmd::Listen { follow_up: false, dictate: true });
    }
    pub fn set_conversation(&self, on: bool) {
        let _ = self.tx.send(Cmd::Conversation(on));
    }
    pub fn finish(&self) {
        let _ = self.tx.send(Cmd::Finish);
    }
    pub fn cancel(&self) {
        let _ = self.tx.send(Cmd::Cancel);
    }
    pub fn speak(&self, text: impl Into<String>) {
        let _ = self.tx.send(Cmd::Speak(text.into()));
    }
    pub fn stop_speaking(&self) {
        let _ = self.tx.send(Cmd::StopSpeaking);
    }
    pub fn release_mic(&self) {
        let _ = self.tx.send(Cmd::ReleaseMic);
    }
    pub fn set_wake_enabled(&self, on: bool) {
        let _ = self.tx.send(Cmd::WakeEnabled(on));
    }
    pub fn set_wake_phrase(&self, phrase: impl Into<String>) {
        let _ = self.tx.send(Cmd::WakePhrase(phrase.into()));
    }
    /// Use another microphone: a substring of its name, "" for the system's.
    pub fn set_input_device(&self, name: impl Into<String>) {
        let _ = self.tx.send(Cmd::InputDevice(name.into()));
    }
    /// Recognise `whisper` and speak with `voice` (reloaded if it changed,
    /// or if it failed to load before: say once it's downloaded). Answered
    /// with `AudioEvent::Voice`.
    pub fn set_language(&self, whisper: impl Into<String>, voice: impl Into<String>) {
        let _ = self.tx.send(Cmd::Language { whisper: whisper.into(), voice: voice.into() });
    }
    /// Hear the user read for a while and learn their voice (the speaker
    /// model must be downloaded). Answered with `Learning` and `Learned`,
    /// carrying `id`.
    pub fn learn_voice(&self, id: u64) {
        let _ = self.tx.send(Cmd::Learn(Some(id)));
    }
    pub fn stop_learning(&self) {
        let _ = self.tx.send(Cmd::Learn(None));
    }
    pub fn forget_voice(&self) {
        let _ = self.tx.send(Cmd::ForgetVoice);
    }
    /// A permission question is open, so "yes" or "no" said over our speech
    /// answers it.
    pub fn set_asking(&self, on: bool) {
        let _ = self.tx.send(Cmd::Asking(on));
    }
    /// Hold what's being said where it is ("wait"), or carry on ("go on").
    pub fn hold_speech(&self, on: bool) {
        let _ = self.tx.send(Cmd::Hold(on));
    }
    /// How loud the voice is (1 as it comes), from now on.
    pub fn set_volume(&self, volume: f32) {
        let _ = self.tx.send(Cmd::Volume(volume));
    }
    /// How fast it talks (1 as the voice comes), from the next sentence on.
    pub fn set_speed(&self, speed: f32) {
        let _ = self.tx.send(Cmd::Speed(speed));
    }
    /// Show what's being said as it's said, where the language's model is
    /// downloaded. Answered with `Live` while listening.
    pub fn set_live_text(&self, on: bool) {
        let _ = self.tx.send(Cmd::LiveText(on));
    }
}

/// Must be called at the very start of `main`, before any threads exist:
/// points the bundled espeak-ng at the system's phoneme data.
pub fn prepare_env() {
    const VAR: &str = "PIPER_ESPEAKNG_DATA_DIRECTORY";
    if std::env::var_os(VAR).is_some() {
        return;
    }
    // The app's own copy first (it matches the espeak-ng built in): in a
    // macOS app's Resources, or beside the program on Windows. Then the
    // system's, and Homebrew's for a build run from the source tree.
    let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(std::path::Path::to_path_buf));
    let bundled = exe_dir.iter().flat_map(|d| [d.join("../Resources"), d.clone()]);
    let system = ["/usr/share", "/usr/lib/x86_64-linux-gnu", "/usr/local/share", "/opt/homebrew/share"].map(std::path::PathBuf::from);
    if let Some(dir) = bundled.chain(system).find(|d| d.join("espeak-ng-data").is_dir()) {
        // SAFETY: documented to run before any other threads start.
        unsafe { std::env::set_var(VAR, dir) };
    }
}

pub fn spawn<F>(cfg: VoiceConfig, emit: F) -> AudioHandle
where
    F: Fn(AudioEvent) + Send + 'static,
{
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("fsc-audio".into())
        .spawn(move || Engine::new(cfg, emit).run(rx))
        .expect("spawn audio thread");
    AudioHandle { tx }
}

struct Listening {
    mic: Mic,
    follow_up: bool,
    /// When real (non-zero) audio started arriving.
    live: Option<Instant>,
    pcm: Vec<f32>,
    pending: Vec<f32>,
    speech_start: Option<usize>,
    last_speech: usize,
    onset: Onset,
    /// Whose speech counts.
    gate: Gate,
    /// Anyone's voice counts: the user asked to be heard (the talk key),
    /// rather than it listening for a follow-up by itself.
    anyone: bool,
    /// Chunks since the speech being heard now began, if it has.
    going_on: usize,
    /// Chunks since there was any.
    pause: usize,
    told_quiet: bool,
    started: Instant,
    /// What was said so far, being transcribed while the pause after it
    /// shows whether that was all.
    ahead: Option<Ahead>,
    /// When the pause after it ends what's said.
    ender: turn::Ender,
    /// What's being said, as it's said (`[voice] live_text`).
    live_text: Option<LiveRun>,
    /// Dictation: longer pauses, a longer limit, and the text goes back as
    /// `Dictated`.
    dictate: bool,
}

/// Dictating, a pause this long ends it (the key ends it sooner): people
/// stop to think.
const DICTATE_PAUSE: Duration = Duration::from_secs(4);
/// The most that's dictated at once.
const DICTATE_MAX: Duration = Duration::from_secs(300);

/// The pause after what was said, in samples.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Pause {
    /// Without the user clearly speaking: enough of it ends the segment.
    silence: usize,
    /// Since the last sound that might be speech. A word trailing off isn't
    /// clear enough to go on with, but belongs in what's transcribed.
    quiet: usize,
}

impl Pause {
    /// One more chunk in which the user isn't clearly speaking. `p`: how much
    /// like speech it is; `theirs`: it would be the user's.
    fn add(&mut self, p: f32, theirs: bool) {
        if p < VAD_OFF || !theirs {
            self.silence += CHUNK;
        }
        self.quiet = if (VAD_OFF..VAD_ON).contains(&p) { 0 } else { self.quiet + CHUNK };
    }
}

/// A transcription begun before it was known to be needed.
struct Ahead {
    /// The audio it's of: from and to, in `Listening::pcm`.
    of: (usize, usize),
    /// What was heard, and how long that took.
    rx: mpsc::Receiver<(anyhow::Result<String>, Duration)>,
    /// What came back on `rx`, once it has.
    heard: Option<(anyhow::Result<String>, Duration)>,
    _wanted: Wanted,
}

impl Listening {
    /// What was heard is as good as silence: it goes on waiting for the
    /// user, and the wait to hang up isn't restarted (a TV talking on would
    /// otherwise keep the conversation open for ever).
    fn start_over(&mut self, gate: Gate) {
        self.gate = gate;
        self.speech_start = None;
        self.ahead = None;
        self.live_text = None;
        self.going_on = 0;
        self.onset.reset();
    }
}

impl Ahead {
    fn start(stt: &Arc<Stt>, pcm: &[f32], of: (usize, usize)) -> Option<Self> {
        let (tx, rx) = mpsc::channel();
        let wanted = Wanted::default();
        let (stt, stop, audio) = (stt.clone(), wanted.stop(), pcm[of.0..of.1].to_vec());
        let run = move || {
            let t = Instant::now();
            let heard = stt.hear(Listen::Said, &audio, &stop);
            let _ = tx.send((heard, t.elapsed()));
        };
        // Without the thread, it's transcribed at the end as ever.
        std::thread::Builder::new().name("fsc-stt".into()).spawn(run).ok()?;
        Some(Self { of, rx, heard: None, _wanted: wanted })
    }

    /// What was heard, if it's in.
    fn text(&mut self) -> Option<&str> {
        if self.heard.is_none() {
            self.heard = self.rx.try_recv().ok();
        }
        self.heard.as_ref().and_then(|(r, _)| r.as_deref().ok())
    }

    /// What was heard, waiting for it if need be.
    fn wait(self) -> Option<(anyhow::Result<String>, Duration)> {
        self.heard.or_else(|| self.rx.recv().ok())
    }
}

/// Live text of what's being said, made on a thread of its own as the audio
/// comes.
struct LiveRun {
    tx: mpsc::Sender<Vec<f32>>,
    rx: mpsc::Receiver<String>,
    /// How much of `Listening::pcm` it's had.
    fed: usize,
}

/// Live text is made again after this much more audio (0.4 s).
const LIVE_EVERY: usize = MIC_RATE as usize * 2 / 5;
/// After the wake phrase, the end-of-turn model's "sounds finished" starts
/// transcribing only after this much real quiet: a breath or a murmur just
/// under speech drops what's being transcribed, and mustn't restart it at
/// every chunk.
const EARLY_QUIET: usize = MIC_RATE as usize / 8;

impl LiveRun {
    /// Hearing from `from` in what's been listened to.
    fn start(model: Arc<std::sync::Mutex<live::Live>>, from: usize) -> Option<Self> {
        let (tx, audio) = mpsc::channel::<Vec<f32>>();
        let (said, rx) = mpsc::channel();
        let run = move || {
            // Locked only while it works, never while it waits: a run whose
            // utterance is over mustn't hold up the next one's.
            let lock = || model.lock().unwrap_or_else(|e| e.into_inner());
            let mut stream = lock().stream();
            let (mut since, mut last) = (0, String::new());
            while let Ok(first) = audio.recv() {
                // Whatever's come meanwhile, at once.
                let more: Vec<f32> = std::iter::once(first).chain(audio.try_iter()).flatten().collect();
                since += more.len();
                let mut live = lock();
                if let Err(e) = live.hear(&mut stream, &more) {
                    eprintln!("fsc: live text stopped: {e:#}");
                    return;
                }
                if since >= LIVE_EVERY {
                    since = 0;
                    match live.text(&mut stream, false) {
                        Ok(text) if text != last => {
                            last = text.clone();
                            if said.send(text).is_err() {
                                return;
                            }
                        }
                        Ok(_) => {}
                        Err(e) => {
                            eprintln!("fsc: live text stopped: {e:#}");
                            return;
                        }
                    }
                }
            }
        };
        std::thread::Builder::new().name("fsc-live".into()).spawn(run).ok()?;
        Some(Self { tx, rx, fed: from })
    }

    /// Give it what's new in `pcm`; the newest text, if there's new.
    fn step(&mut self, pcm: &[f32]) -> Option<String> {
        if pcm.len() > self.fed {
            let _ = self.tx.send(pcm[self.fed..].to_vec());
            self.fed = pcm.len();
        }
        self.rx.try_iter().last()
    }
}

/// What to transcribe of `len` samples: from `start` to `last_speech`, and a
/// little either side.
fn said(start: usize, last_speech: usize, len: usize) -> (usize, usize) {
    let a = start.saturating_sub(PAD);
    (a, (last_speech + PAD).min(len).max(a))
}

/// The mic kept open after an utterance until the spoken reply has
/// finished. On Bluetooth headsets, closing the mic flips the headset back
/// to its playback-only profile, which removes the audio device the reply
/// is about to play on. Holding the mic also makes a follow-up question
/// start instantly. Meanwhile it listens for the wake phrase (barge-in).
struct Held {
    mic: Mic,
    since: Instant,
    det: WakeDetector,
    /// What the mic heard since our own speech went quiet (most recent
    /// `AFTER_SPEECH_MAX`). A follow-up starts with it: people answer the
    /// moment the reply ends, before the UI has asked to listen.
    after_speech: VecDeque<f32>,
    /// Our speech has played while this mic was held. Until it has, nothing
    /// is kept: what's said while the agent works isn't an answer to it.
    spoke: bool,
}

impl Held {
    fn new(mic: Mic) -> Self {
        Self { mic, since: Instant::now(), det: WakeDetector::default(), after_speech: VecDeque::new(), spoke: false }
    }
}

/// Idle mic, listening for the wake phrase.
struct Watching {
    mic: Mic,
    det: WakeDetector,
}

impl Watching {
    fn new(mic: Mic) -> Self {
        Self { mic, det: WakeDetector::default() }
    }
}

/// Talking over our speech, in a conversation. A voice that starts over it
/// pauses it (at once: nothing is missed, and with our voice quiet the user
/// is heard clearly). What it was then decides: the user going on talking
/// interrupts; our own voice coming back, someone else's, or a short nod
/// ("mm-hm", "yeah") lets it carry on from where it paused. A short "stop"
/// or "no" interrupts too.
#[derive(Default)]
struct Barge {
    /// The latest audio while our speech plays, so the voice's first
    /// syllable is kept.
    pre: VecDeque<f32>,
    onset: Onset,
    over: Option<Over>,
    /// How loud what the mic hears is while our speech plays (mean power,
    /// echo taken out): what's left of our own voice, mostly. A voice has
    /// to be well above it to count. And how many chunks that's from.
    floor: f32,
    heard: usize,
    /// After a voice that let it carry on: no new one pauses it until then,
    /// nor (someone else, a TV) one no louder than that one (dB) until the
    /// second time, so it doesn't stutter on every word they say.
    hush: Option<Instant>,
    not_above: Option<(f32, Instant)>,
}

/// A voice over our speech, being found out.
struct Over {
    since: Instant,
    /// What was heard, from just before it started (echo taken out); the
    /// first `pre` samples of it were before its onset (and have more of our
    /// own voice in them).
    audio: Vec<f32>,
    pre: usize,
    /// Samples of speech since it started, and since the last of it.
    talked: usize,
    gap: usize,
    /// How loud the speech was.
    level: Level,
    /// The sentence that was playing.
    cut: Option<String>,
    /// What was said and whose voice it was, being found out, since when;
    /// and whether it was short (over before `BARGE_GOING_ON`) when that began.
    check: Option<(mpsc::Receiver<Overheard>, Wanted, Instant)>,
    short: bool,
}

/// Why a voice over our speech let it carry on: for how long no other
/// voice pauses it, and whether one no louder is let by for longer.
#[derive(Clone, Copy, PartialEq)]
enum Passed {
    /// A nod, a short word, or it couldn't tell.
    Brief,
    /// Someone else, our own voice, or no words.
    NotTheUser,
}

/// What was said over our speech, and how like the user's voice it was.
type Overheard = (String, Option<f32>);

/// This much speech over ours, and it's someone talking, not a nod (1.2 s;
/// a long "mm-hm" can take 0.8). Our speech is paused meanwhile, so the wait
/// isn't heard.
const BARGE_GOING_ON: usize = MIC_RATE as usize * 12 / 10;
/// A shorter voice is someone talking if it says at least this many words
/// besides nods ("what about Friday?").
const BARGE_SHORT_WORDS: usize = 3;
/// A voice that stops for this long before that was a short one (0.5 s).
const BARGE_ENDED: usize = MIC_RATE as usize / 2;
/// Not found out by then: carry on speaking.
const BARGE_MAX: Duration = Duration::from_secs(4);
/// What was said not known this long after asking (a slow computer): if they
/// went on talking it's taken for the user, or else it carries on.
const BARGE_CHECK_MAX: Duration = Duration::from_secs(8);
/// After a voice that let it carry on, no other pauses it for this long; or
/// after someone else's, one no louder (`BARGE_LOUDER` dB) for `BARGE_NOT_ABOVE`.
const BARGE_HUSH: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(3));
const BARGE_NOT_ABOVE: Duration = Duration::from_secs(15);
const BARGE_LOUDER: f32 = 3.0;
/// The floor (`Barge::floor`) is the mean of about this many chunks (2 s).
const FLOOR_CHUNKS: usize = 62;
/// A voice must start this far (dB) above the floor to pause our speech.
const BARGE_ABOVE_FLOOR: f32 = 10.0;
/// Sentences kept for telling our own voice from the user's (`Speaking::said`).
const SAID_KEPT: usize = 6;
/// Of the words heard over our speech, this share being words it was just
/// saying, and it's taken for our own voice coming back.
const BARGE_ECHO: f32 = 0.7;

/// Words that only say "go on", in any language FSC knows, besides its
/// `consent` and `filler` words. "Mm-hm" comes out of whisper all sorts of
/// ways ("MMHM", "M.M.H.M."), so single letters count too.
const NOD_WORDS: &[&str] = &[
    "mm", "mmm", "mhm", "mmhm", "hm", "hmm", "uh", "huh", "uhhuh", "aha", "ah", "oh", "yeah", "yep", "yes", "ok", "okay",
    "right", "sure", "i", "see", "got", "it", "cool", "nice", "great",
];

/// `text` only says "go on" (a nod: "mm-hm", "yeah, right").
fn just_a_nod(text: &str, language: &str) -> bool {
    let answers = fsc_core::lang::find(language).map(|l| &l.answers);
    if spaceless(language) {
        // "对对对", "好的好的", "不错": nothing left once those are taken out.
        let nods = answers.iter().flat_map(|a| a.consent.iter().chain(a.filler).chain(a.agree)).chain(NOD_WORDS);
        return text.chars().any(char::is_alphanumeric) && !strip(text, nods).chars().any(char::is_alphanumeric);
    }
    let words = words_of(&text.replace('-', ""));
    let theirs = |w: &str| answers.is_some_and(|a| a.consent.iter().chain(a.filler).any(|x| x.eq_ignore_ascii_case(w)));
    !words.is_empty() && words.iter().all(|w| w.chars().count() == 1 || NOD_WORDS.contains(&w.as_str()) || theirs(w))
}

/// Words said to stop it, in any language FSC knows, besides its `deny` words.
const STOP_WORDS: &[&str] = &[
    "stop", "wait", "hold on", "hang on", "pause", "quiet", "enough", "shut up", "cancel", "别说了", "等等", "等一下", "停下",
    "安静",
];

/// A language written without spaces between words.
fn spaceless(language: &str) -> bool {
    matches!(language, "zh" | "ja" | "th")
}

/// `text` with every one of `words` taken out (longest first), lower case.
fn strip<'a>(text: &str, words: impl Iterator<Item = &'a &'a str>) -> String {
    let mut words: Vec<String> = words.map(|w| w.to_lowercase()).filter(|w| !w.is_empty()).collect();
    words.sort_by_key(|w| std::cmp::Reverse(w.chars().count()));
    words.iter().fold(text.to_lowercase(), |t, w| t.replace(w.as_str(), " "))
}

/// How many words `text` has; without spaces, how many letters.
fn word_count(text: &str, language: &str) -> usize {
    if spaceless(language) { text.chars().filter(|c| c.is_alphanumeric()).count() } else { words_of(text).len() }
}

/// The words in `text`, lower case, punctuation left out.
fn words_of(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// `text` says to stop: one of the language's no-words or `STOP_WORDS`.
fn says_stop(text: &str, language: &str) -> bool {
    if spaceless(language) {
        // A no-word can be part of any other ("不错", "对不对"): only the
        // longer stop phrases count anywhere, and they alone otherwise.
        let text = text.to_lowercase();
        return STOP_WORDS.iter().any(|w| w.chars().count() > 1 && !w.is_ascii() && text.contains(w)) || only_stop(&text, language);
    }
    let deny = fsc_core::lang::find(language).map_or(&[][..], |l| l.answers.deny);
    let joined = format!(" {} ", words_of(text).join(" "));
    STOP_WORDS.iter().chain(deny).any(|w| joined.contains(&format!(" {} ", w.to_lowercase())))
}

/// All `text` says is to stop ("stop, stop, stop", "no, wait"): there's no
/// question in it to send.
fn only_stop(text: &str, language: &str) -> bool {
    let answers = fsc_core::lang::find(language).map(|l| &l.answers);
    let stops = || STOP_WORDS.iter().chain(answers.iter().flat_map(|a| a.deny.iter()));
    let fillers = || NOD_WORDS.iter().chain(answers.iter().flat_map(|a| a.filler.iter()));
    let stopped = strip(text, stops());
    // Something to stop with was there, and nothing but fillers besides.
    let left = if spaceless(language) {
        strip(&stopped, fillers()).chars().any(char::is_alphanumeric)
    } else {
        let joined = format!(" {} ", words_of(text).join(" "));
        let found = stops().any(|w| joined.contains(&format!(" {} ", w.to_lowercase())));
        let fill: Vec<String> = fillers().map(|w| w.to_lowercase()).collect();
        !found || words_of(&stopped).iter().any(|w| !fill.contains(w))
    };
    !left && stopped.trim() != text.trim().to_lowercase()
}

/// Most of `heard` is words from `spoken`: our own voice coming back.
fn sounds_like_ours(heard: &str, spoken: &[&str]) -> bool {
    let heard = words_of(heard);
    let ours: std::collections::HashSet<String> = spoken.iter().flat_map(|s| words_of(s)).collect();
    if heard.len() < 3 || ours.is_empty() {
        return false;
    }
    let same = heard.iter().filter(|w| ours.contains(*w)).count();
    same as f32 >= BARGE_ECHO * heard.len() as f32
}

/// Learning the user's voice: the mic, and what of it was speech.
struct Learning {
    /// Said with its events.
    id: u64,
    mic: Mic,
    live: Option<Instant>,
    started: Instant,
    pending: Vec<f32>,
    /// The latest audio, for the visualiser.
    recent: VecDeque<f32>,
    speech: Vec<f32>,
    /// The progress last told, in percent.
    told: u32,
}

/// Speech it learns the user's voice from (20 s).
const LEARN: usize = MIC_RATE as usize * 20;
/// It gives up after this long without enough.
const LEARN_MAX: Duration = Duration::from_secs(150);

/// Cuts mic audio into speech segments with the VAD; each segment is
/// transcribed and checked for the wake phrase. Transcription runs on its
/// own thread, so the audio thread keeps feeding the speaker meanwhile
/// (on speakers, the mic hears our own reply as speech).
#[derive(Default)]
struct WakeDetector {
    /// Recent audio before speech starts, so the first syllable isn't lost.
    preroll: VecDeque<f32>,
    pending: Vec<f32>,
    /// The current speech segment, if one is in progress.
    seg: Option<Vec<f32>>,
    onset: Onset,
    pause: Pause,
    /// Once the phrase is heard, whose speech keeps the segment going.
    gate: Gate,
    margin: f32,
    /// The user's voice, when only it may wake FSC.
    known: Option<Arc<speaker::Known>>,
    /// A wake phrase in another voice was ignored, and said so in the log.
    other_voice: bool,
    /// How loud the speech in the segment that had the phrase was, and the
    /// segment's samples.
    said: (Level, usize),
    /// Early checks of the segment in progress.
    check: Check,
    /// Words allowed before the phrase in this segment: more when it carries
    /// on from a rejected one, which ends with whatever was being said.
    lead: wake::Lead,
    /// Counts segments, so a late early-check result for an abandoned one is ignored.
    generation: u64,
    /// Transcriptions in flight, oldest first.
    jobs: VecDeque<Job>,
    /// The segment's last transcription, begun in the pause that may end it.
    /// It joins `jobs` if it does, and is dropped if the user carries on.
    ahead: Option<Job>,
    /// An early check heard the phrase at the start of this segment.
    heard: bool,
    /// The audio that early check heard it in (the segment's first this
    /// many samples), and what it allowed before the phrase.
    heard_head: (usize, wake::Lead),
    /// Said once to the engine (`take_news`), for the UI: an early check
    /// just heard the phrase; the segment it was heard in ended (and is
    /// being heard in full); its full transcript didn't have the phrase
    /// after all.
    spotted: bool,
    finishing: bool,
    dropped: bool,
    /// For the log when a spot is dropped: what the early check heard, and
    /// what the whole segment turned out to be.
    spot_heard: String,
    drop_heard: String,
    /// While set, every chunk fed is copied here with its VAD probability
    /// (for `Barge`, which shares the VAD).
    tap: Option<Vec<(f32, Vec<f32>)>>,
    /// The end-of-turn model, if it's to say when what follows the phrase
    /// ends; and its decision for the segment in progress.
    turn: Option<turn::Shared>,
    ender: turn::Ender,
    /// Once the phrase is heard, the segment's live text (`[voice]
    /// live_text`): the model, the run, and its newest text for the engine.
    live_model: Option<Arc<std::sync::Mutex<live::Live>>>,
    live: Option<LiveRun>,
    live_said: Option<String>,
}

#[derive(Default, PartialEq)]
enum Check {
    /// Transcribe what there is once the segment is this long.
    Due(usize),
    /// An early transcription is running.
    Waiting,
    /// The phrase was heard (or there's nothing to check): wait for the end.
    #[default]
    Done,
}

struct Job {
    generation: u64,
    /// The finished segment, rather than an early look at one in progress.
    done: bool,
    lead: wake::Lead,
    /// An early check of this segment had already heard the phrase.
    heard: bool,
    /// Samples transcribed.
    len: usize,
    level: Level,
    rx: mpsc::Receiver<Heard>,
    /// What came back on `rx`, if it was looked at before `poll`.
    got: Option<Heard>,
    _wanted: Wanted,
}

impl Job {
    /// What was heard, if it's in: by the main model, if it heard it again.
    fn text(&mut self) -> Option<&str> {
        if self.got.is_none() {
            self.got = self.rx.try_recv().ok();
        }
        self.got.as_ref().map(|h| h.main.as_deref().unwrap_or(&h.text))
    }
}

/// A transcription's result.
#[derive(Default)]
struct Heard {
    /// What was heard in the wake phrase's language.
    text: String,
    /// For a finished segment with a command after the phrase, that heard
    /// again by the main model in the language spoken (when the phrase has
    /// a model or a language of its own).
    main: Option<String>,
    /// The phrase's language differs from the one spoken.
    differs: bool,
    /// When the phrase was heard and only the user may wake FSC: how like
    /// theirs the voice was (`Print::like`).
    voice: Option<f32>,
    /// Heard again without the prompt, the phrase is still there: so it was
    /// said, and not the prompt echoed back. For a finished segment: an
    /// early check heard the phrase and this transcript lost it. For an
    /// early check of speech carrying on from other speech: it heard the
    /// phrase there.
    confirmed: bool,
}

/// What `WakeDetector::take_news` reports.
#[derive(Debug, Default, PartialEq)]
struct WakeNews {
    spotted: bool,
    finishing: bool,
    dropped: bool,
}

impl WakeDetector {
    /// `margin`: see `Gate`. `known`: the user's voice, when only it may wake FSC.
    #[allow(clippy::too_many_arguments)]
    fn feed(
        &mut self,
        fresh: &[f32],
        vad: &mut Vad,
        stt: &Arc<Stt>,
        end_silence: usize,
        max_len: usize,
        phrase: &str,
        margin: f32,
        known: Option<Arc<speaker::Known>>,
    ) {
        self.margin = margin;
        self.known = known;
        self.pending.extend_from_slice(fresh);
        while self.pending.len() >= CHUNK {
            let chunk: Vec<f32> = self.pending.drain(..CHUNK).collect();
            let p = vad.prob(&chunk).unwrap_or(0.0);
            if let Some(tap) = self.tap.as_mut() {
                tap.push((p, chunk.clone()));
            }
            match self.seg.as_mut() {
                None => {
                    self.preroll.extend(&chunk);
                    let excess = self.preroll.len().saturating_sub(PREROLL);
                    self.preroll.drain(..excess);
                    if self.onset.step(p) {
                        let seg = self.preroll.drain(..).collect();
                        self.start(seg, EARLY_CHECK, wake::Lead::Fillers);
                    }
                }
                Some(seg) => {
                    seg.extend_from_slice(&chunk);
                    // Until the phrase is heard, any speech may lead up to it.
                    let theirs = self.gate.hears(near::power(&chunk), p >= VAD_ON, true) || !self.heard;
                    if p >= VAD_ON && theirs {
                        self.pause = Pause::default();
                    } else {
                        self.pause.add(p, theirs);
                    }
                    if self.pause.quiet == 0 {
                        self.ahead = None;
                    }
                    // Once the phrase is heard, how they sound and the words
                    // say when what follows it ends.
                    let step = if self.heard {
                        let language = stt.language();
                        let words = self.ahead.as_mut().and_then(Job::text).map(|t| turn_words::ending(t, &language));
                        let said = &*seg;
                        self.ender.step(self.pause.silence, end_silence, || said[said.len().saturating_sub(turn::HEARS)..].to_vec(), words)
                    } else {
                        turn::Step { done: self.pause.silence >= end_silence, transcribe: false }
                    };
                    if self.heard
                        && self.live.is_none()
                        && let Some(m) = self.live_model.clone()
                    {
                        self.live = LiveRun::start(m, 0);
                    }
                    if let Some(text) = self.live.as_mut().and_then(|r| r.step(seg)) {
                        self.live_said = Some(text);
                    }
                    if step.done || seg.len() >= max_len {
                        self.live = None;
                        let seg = self.seg.take().unwrap_or_default();
                        self.onset.reset();
                        self.check = Check::Done;
                        self.finishing |= self.heard;
                        match self.ahead.take() {
                            Some(job) => self.jobs.push_back(Job { len: seg.len(), level: self.gate.said(), ..job }),
                            None => {
                                let job = self.transcribe(stt, seg, true, phrase);
                                self.jobs.extend(job);
                            }
                        }
                    } else if self.heard
                        && self.ahead.is_none()
                        && (self.pause.quiet >= stt.ahead_after() || (step.transcribe && self.pause.quiet >= EARLY_QUIET))
                    {
                        let seg = seg.clone();
                        self.ahead = self.transcribe(stt, seg, true, phrase);
                    } else if let Check::Due(at) = self.check
                        && seg.len() >= at
                        && self.jobs.is_empty()
                    {
                        // Only when nothing else is being transcribed: on a slow
                        // (CPU) whisper, early checks wait rather than pile up.
                        let seg = seg.clone();
                        self.check = Check::Waiting;
                        let job = self.transcribe(stt, seg, false, phrase);
                        self.jobs.extend(job);
                    }
                }
            }
        }
    }

    /// What's happened since last asked (see `spotted`).
    fn take_news(&mut self) -> WakeNews {
        WakeNews {
            spotted: std::mem::take(&mut self.spotted),
            finishing: std::mem::take(&mut self.finishing),
            dropped: std::mem::take(&mut self.dropped),
        }
    }

    /// The segment in progress, once an early check has heard the phrase
    /// in it: for the visualiser.
    fn heard_audio(&self) -> Option<&[f32]> {
        self.seg.as_deref().filter(|_| self.heard)
    }

    fn start(&mut self, seg: Vec<f32>, check_at: usize, lead: wake::Lead) {
        self.seg = Some(seg);
        self.pause = Pause::default();
        self.ender = turn::Ender::new(self.turn.clone());
        self.live = None;
        self.live_said = None;
        self.gate = Gate::new(self.margin, near::Voice::default());
        self.check = Check::Due(check_at);
        self.lead = lead;
        self.heard = false;
        self.ahead = None;
        self.generation += 1;
    }

    fn transcribe(&self, stt: &Arc<Stt>, audio: Vec<f32>, done: bool, phrase: &str) -> Option<Job> {
        let (tx, rx) = mpsc::channel();
        let wanted = Wanted::default();
        let stop = wanted.stop();
        let stt = stt.clone();
        let (lead, heard_early, phrase) = (self.lead, self.heard, phrase.to_string());
        let known = self.known.clone();
        let (head, head_lead) = self.heard_head;
        let len = audio.len();
        let spawned = std::thread::Builder::new()
            .name("fsc-wake-stt".into())
            .spawn(move || {
                stt.wait_for_speech();
                // Other talk going on (a TV, a call) is hardly ever the
                // phrase, and takes all of a slow PC: a quick look first.
                let going_on = matches!(lead, wake::Lead::Any(_)) && !heard_early;
                let glance = going_on.then(|| stt.glance(&audio, &stop)).flatten().and_then(Result::ok);
                let text = match glance {
                    Some(text) if !wake::nearly(&text, &phrase) => text,
                    _ => stt.hear(Listen::Wake, &audio, &stop).unwrap_or_default(),
                };
                let language = stt.language();
                let found = wake::match_wake_after(&text, &phrase, lead, &language);
                let said_more = found.as_ref().is_some_and(|r| !r.trim().is_empty());
                let differs = stt.wake_differs();
                // The early look heard the phrase but the whole segment's
                // transcript lost it. Either the early look took the prompt
                // (which has the phrase in it) for speech, or whisper, primed
                // with the phrase, left it out of the longer transcript (seen
                // 2026-12-11: "Fishsticks And Custard." early, then only the
                // question). Hear that early audio again with no prompt, so
                // no echo of it, by the main model (the small wake model
                // can't spell the phrase unprompted: "Fistics and custom").
                let heard_unprompted = |audio: &[f32], lead| {
                    let text = stt.hear(Listen::Unprompted, audio, &stop).unwrap_or_default();
                    let hit = wake::match_wake_after(&text, &phrase, lead, &language);
                    if std::env::var_os("FSC_TRACE_WAKE").is_some() {
                        eprintln!("TRACE unprompted lead={lead:?} {text:?} -> {hit:?}");
                    }
                    hit.is_some()
                };
                let confirmed = if done {
                    heard_early && found.is_none() && !differs && heard_unprompted(&audio[..recheck_len(head, audio.len())], head_lead)
                } else {
                    // An early look into speech that carries on from other
                    // speech (a TV, a call) heard the phrase among other
                    // words. The prompt echoes back most there: "Hi, I'm
                    // Fishsticks And Custard." over a video (2026-12-11).
                    // The popup opens only if it's heard again with no prompt;
                    // otherwise the finished segment decides, without it.
                    found.is_some() && matches!(lead, wake::Lead::Any(_)) && (differs || heard_unprompted(&audio, lead))
                };
                // Woken with a command: hear it again with the main model
                // when the phrase has a smaller one of its own, or in its
                // own language when that's another than the phrase's (here,
                // off the audio thread).
                let command = done
                    && ((differs && (heard_early || said_more)) || (stt.separate_wake() && (said_more || confirmed)));
                let main = command.then(|| stt.hear(Listen::Said, &audio, &stop).unwrap_or_default());
                // Whose voice that was, if it may wake FSC: only then worth asking.
                let maybe = found.is_some() || confirmed || (done && heard_early && main.is_some());
                let voice = known.filter(|_| maybe).and_then(|k| k.like(&audio));
                let _ = tx.send(Heard { text, main, differs, confirmed, voice });
            });
        match spawned {
            Ok(_) => Some(Job {
                generation: self.generation,
                done,
                lead: self.lead,
                heard: self.heard,
                len,
                level: self.gate.said(),
                rx,
                got: None,
                _wanted: wanted,
            }),
            Err(e) => {
                eprintln!("fsc: could not start wake transcription: {e}");
                None
            }
        }
    }

    /// Collect finished transcriptions. Returns (what was heard, what followed
    /// the phrase) once a finished segment starts with the wake phrase.
    fn poll(&mut self, phrase: &str, language: &str) -> Option<(String, String)> {
        while let Some(job) = self.jobs.front_mut() {
            let got = job.got.take().map(Ok).unwrap_or_else(|| job.rx.try_recv());
            let Heard { text: heard, main, differs, confirmed, voice } = match got {
                Ok(r) => r,
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => Heard::default(),
            };
            let Some(job) = self.jobs.pop_front() else { break };
            let hit = wake::match_wake_after(&heard, phrase, job.lead, language);
            if std::env::var_os("FSC_TRACE_WAKE").is_some() {
                eprintln!("TRACE done={} gen={}/{} lead={:?} {heard:?} -> {hit:?}", job.done, job.generation, self.generation, job.lead);
            }
            // Said, but not by the user, when only they may wake FSC.
            let other = voice.filter(|&v| v < speaker::SAME);
            if job.done {
                self.said = (job.level, job.len);
                let would = hit.is_some() || (job.heard && (confirmed || (differs && main.is_some())));
                if let Some(v) = other.filter(|_| would) {
                    eprintln!("fsc: heard the wake phrase in a voice that isn't the user's ({v:.2} like theirs): ignored");
                    self.dropped = job.heard;
                    self.other_voice = true;
                    continue;
                }
                if let Some(v) = voice.filter(|_| would) {
                    eprintln!("fsc: the wake phrase was in the user's voice ({v:.2} like theirs)");
                }
                // The command as heard again by the main model: after the
                // phrase if whisper kept that, else (the phrase was in
                // another language, so left out) all of it; or, if it kept
                // nothing like the phrase, what the wake model heard.
                let command = |rest: String| match &main {
                    Some(m) => wake::match_wake_after(m, phrase, wake::Lead::Any(usize::MAX), language)
                        .unwrap_or_else(|| if differs { m.clone() } else { rest }),
                    None => rest,
                };
                if let Some(rest) = hit {
                    return Some((heard, command(rest)));
                }
                if job.heard && confirmed {
                    // All of it is the command, as the main model heard it
                    // if it heard it again (after the phrase, if it kept that).
                    eprintln!("fsc: the whole transcript lost the wake phrase; heard again without the prompt, it was said");
                    let spot = std::mem::take(&mut self.spot_heard);
                    let command = match main {
                        Some(m) => wake::match_wake_after(&m, phrase, wake::Lead::Any(usize::MAX), language).unwrap_or(m),
                        None => heard,
                    };
                    return Some((spot, command));
                }
                if job.heard {
                    self.dropped = true;
                    self.drop_heard = heard.clone();
                }
                if job.heard && differs && let Some(m) = main {
                    self.dropped = false;
                    // The early look heard the phrase but the whole segment's
                    // transcript lost it: whisper can leave out a phrase in
                    // another language than it's set to. Only then (`main`
                    // is heard only when the languages differ); otherwise the
                    // finished transcript has the last word, as a late
                    // correction of a loose early match.
                    return Some((heard, m));
                }
                continue;
            }
            if job.generation != self.generation || self.check != Check::Waiting {
                continue; // that segment is over
            }
            let Some(seg) = self.seg.as_mut() else { continue };
            if hit.is_some() {
                // Heard. The finished segment's transcript also has whatever
                // came before (other speech carried over), so it may sit
                // further in by then.
                self.check = Check::Done;
                self.heard_head = (job.len, job.lead);
                self.lead = wake::Lead::Any(usize::MAX);
                self.heard = true;
                // Not in the user's voice: the finished segment decides,
                // with more to go by, and the popup stays shut meanwhile.
                self.spotted = (job.lead == wake::Lead::Fillers || confirmed) && other.is_none();
                self.spot_heard = heard.clone();
            } else if wake::could_start(&heard, phrase) {
                // Maybe mid-phrase ("hey, uh... fishsticks and"): look again later.
                self.check = Check::Due(seg.len() + RECHECK);
            } else {
                // Not the wake phrase (a TV, a conversation). Carry on with
                // just the end of it, so the phrase said over continuing
                // background speech is still caught.
                let keep = seg.split_off(seg.len().saturating_sub(OVERLAP));
                self.start(keep, OVERLAP + RECHECK, wake::Lead::Any(OVERLAP_LEADING_WORDS));
            }
        }
        None
    }
}

/// How much of a finished segment of `len` samples is heard again when its
/// transcript lost a phrase an early check heard in its first `head`: that,
/// and `RECHECK` more (unprompted, whisper needs the words after the phrase
/// to hear its start: "Um, fishsticks and custard" cut there was "and custard").
fn recheck_len(head: usize, len: usize) -> usize {
    (head + RECHECK).min(len)
}

/// The first `n` words of `text`, with "…" if there were more.
fn first_words(text: &str, n: usize) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut out = words.iter().take(n).copied().collect::<Vec<_>>().join(" ");
    if words.len() > n {
        out.push('…');
    }
    out
}

/// Feed fresh mic audio to `det`. Returns (what was heard, what followed the
/// phrase) once a finished segment starts with the wake phrase.
/// Live text after the wake phrase. The small live-text model often
/// mishears the phrase ("Basics and custard"), so failing a match, it's cut
/// after the phrase's last word if that's near the start, or else after as
/// many words as the phrase has.
fn after_phrase(text: &str, phrase: &str, language: &str) -> String {
    if let Some(rest) = wake::match_wake_after(text, phrase, wake::Lead::Fillers, language) {
        return rest;
    }
    let plain = |w: &str| w.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let phrase: Vec<String> = phrase.split_whitespace().map(plain).filter(|w| !w.is_empty()).collect();
    let words: Vec<&str> = text.split_whitespace().collect();
    let Some(last) = phrase.last() else { return text.to_string() };
    // Chinese has no spaces to count words by: all of it, rather than none.
    if language == "zh" {
        return text.to_string();
    }
    let near = words.iter().take(phrase.len() + 2).rposition(|w| plain(w) == *last);
    let skip = near.map_or(phrase.len(), |i| i + 1);
    words.get(skip..).map(|w| w.join(" ")).unwrap_or_default()
}

/// The live-text model for the language whisper is set to, loaded once (it's
/// for the language spoken, so not for "auto"), on a thread of its own: it
/// takes a moment, and the engine mustn't stop listening meanwhile.
type LiveLoad = mpsc::Receiver<Result<live::Live, String>>;

#[derive(Default)]
struct LiveModel {
    loaded: Option<(String, Arc<std::sync::Mutex<live::Live>>)>,
    /// The language being loaded, its model when it's in, and since when.
    loading: Option<(String, LiveLoad, Instant)>,
    /// The language whose model wouldn't load.
    failed: Option<String>,
}

impl LiveModel {
    /// The model, once it's ready; none if live text is off, or the model
    /// isn't downloaded or doesn't check out. Starts loading it if need be.
    fn get(&mut self, cfg: &VoiceConfig, stt: Option<&Stt>, env: Option<&ort::environment::Environment>) -> Option<Arc<std::sync::Mutex<live::Live>>> {
        if !cfg.live_text {
            return None;
        }
        let code = stt?.language();
        if let Some((c, m)) = &self.loaded
            && *c == code
        {
            return Some(m.clone());
        }
        if let Some((c, rx, t)) = &self.loading {
            if *c == code {
                let got = match rx.try_recv() {
                    Err(mpsc::TryRecvError::Empty) => return None,
                    Ok(got) => got,
                    Err(mpsc::TryRecvError::Disconnected) => Err("its loader stopped".to_string()),
                };
                let took = t.elapsed();
                self.loading = None;
                return match got {
                    Ok(m) => {
                        eprintln!("fsc: live text in {code}, loaded in {:.2}s", took.as_secs_f32());
                        let m = Arc::new(std::sync::Mutex::new(m));
                        self.loaded = Some((code, m.clone()));
                        Some(m)
                    }
                    Err(why) => {
                        eprintln!("fsc: no live text in {code}: {why}");
                        self.failed = Some(code);
                        None
                    }
                };
            }
            // For another language: that one's no longer wanted.
            self.loading = None;
        }
        if self.failed.as_deref() == Some(code.as_str()) || !models::has_live(&code) {
            return None;
        }
        let env = env?.clone();
        let (tx, rx) = mpsc::channel();
        let lang = code.clone();
        let load = move || {
            let files = models::live_files(&lang);
            let got = if !files.iter().all(models::verified) {
                Err("its model doesn't check out (fsc fetch-models gets it again)".to_string())
            } else {
                live::Live::load(&env, &models::live_dir(&lang)).map_err(|e| format!("{e:#}"))
            };
            let _ = tx.send(got);
        };
        if std::thread::Builder::new().name("fsc-live-load".into()).spawn(load).is_ok() {
            self.loading = Some((code, rx, Instant::now()));
        }
        None
    }
}

fn detect_wake(
    det: &mut WakeDetector,
    fresh: &[f32],
    vad: &mut Vad,
    stt: &Arc<Stt>,
    cfg: &VoiceConfig,
    margin: f32,
    known: Option<Arc<speaker::Known>>,
) -> Option<(String, String)> {
    let end_silence = cfg.end_silence_ms as usize * MIC_RATE as usize / 1000;
    let max_len = cfg.max_utterance_secs as usize * MIC_RATE as usize;
    det.feed(fresh, vad, stt, end_silence, max_len, &cfg.wake_phrase, margin, known);
    det.poll(&cfg.wake_phrase, &stt.language())
}

/// Audio kept from before speech starts.
const PREROLL: usize = MIC_RATE as usize / 2;
/// A follow-up can begin softly, and be known for the user's only once it's
/// louder: at most this many chunks (1 s) of that are kept.
const SOFT_START: usize = MIC_RATE as usize / CHUNK;
/// A pause this long (0.3 s), and what was said before it isn't part of that.
const SOFT_START_PAUSE: usize = 10;
/// Say someone's being ignored once this many chunks (0.5 s) of them were.
const TOLD_QUIET: u32 = 16;
/// Transcribe a long segment's first part this early to reject non-wake
/// speech (a TV, a conversation) without transcribing all of it.
/// Early: the phrase is shown as heard as soon as an early check hears it.
const EARLY_CHECK: usize = MIC_RATE as usize * 3 / 2;
/// After an early check, look again once this much more has been said.
/// (Not less: over continuous speech, shorter windows cut the phrase.)
const RECHECK: usize = MIC_RATE as usize * 2;
/// What's kept of a rejected segment that's still going: room for the wake
/// phrase to have started just before the cut.
const OVERLAP: usize = MIC_RATE as usize * 2;
/// Words of other speech that can come before the phrase in that overlap.
const OVERLAP_LEADING_WORDS: usize = 6;
/// Don't retry opening a failing mic more often than this.
const WATCH_RETRY: Duration = Duration::from_secs(10);

/// Extra time after the last sample is due at the speaker before we call
/// speech finished.
const SPEECH_TAIL: Duration = Duration::from_millis(400);
/// Seconds of speech made ahead of the speaker. A lot, for a slow PC: one
/// sentence can take it longer than the sentence before lasts.
const SPEECH_AHEAD: f32 = 20.0;
/// With less than this many seconds left to say, and more to be made, checks
/// for the wake phrase leave the CPU to the voice.
const SPEECH_LOW: f32 = 1.5;
/// Mic audio this soon after our speech was due at the speaker isn't kept
/// for a follow-up: on speakers it may still be our own voice. It covers the
/// mic's own delay too (USB and Bluetooth mics deliver late) and a room's echo.
const ECHO_GUARD: Duration = Duration::from_millis(250);
/// The most audio from after our speech that a follow-up starts with.
const AFTER_SPEECH_MAX: usize = MIC_RATE as usize * 3;
/// A held mic is normally released by the UI (`release_mic`) once the reply
/// and its speech are finished. This is only the safety net if that never
/// comes: no activity (speech) for this long.
const HOLD_MAX_WAIT: Duration = Duration::from_secs(120);
/// A wake phrase heard this soon after we said it ourselves is probably our
/// own voice coming back through the mic (speakers, not headphones).
const OWN_VOICE_WINDOW: Duration = Duration::from_secs(30);
/// Paused for the wake phrase, our speech waits this long for the UI to stop it.
const PAUSED_MAX: Duration = Duration::from_secs(2);
/// Held for the user ("wait"), it's given up after this long.
const HELD_MAX: Duration = Duration::from_secs(300);
/// The mic was in other hands this long: the echo canceller starts over
/// matching what's played with what's heard.
const ECHO_AWAY: Duration = Duration::from_millis(500);

struct Speaking {
    player: Player,
    /// Sentences not yet given to the voice.
    queue: VecDeque<String>,
    /// The voice is making one.
    making: bool,
    /// That one has the wake phrase in it.
    mentions: bool,
    active: bool,
    idle_since: Option<Instant>,
    /// For the log: when there was first something to say.
    asked: Option<Instant>,
    /// For the log: the speaker ran out while the voice was still making
    /// more: since when, how often, and for how long in all.
    dry_since: Option<Instant>,
    dry: (u32, Duration),
    /// For the log: how loud the mic was meanwhile, and without our speech.
    echo: (Level, Level),
    /// The latest sentences given to the voice, and when each begins (or
    /// will: they're made ahead). For telling our own voice from the user's
    /// and saying where a reply was cut off.
    said: VecDeque<(Instant, String)>,
}

impl Speaking {
    fn new(player: Player) -> Self {
        Self {
            player,
            queue: VecDeque::new(),
            making: false,
            mentions: false,
            active: false,
            idle_since: None,
            asked: None,
            dry_since: None,
            dry: (0, Duration::ZERO),
            echo: Default::default(),
            said: VecDeque::new(),
        }
    }

    /// The sentence playing at `t`, if it's known.
    fn playing_at(&self, t: Instant) -> Option<&str> {
        self.said.iter().rev().find(|(from, _)| *from <= t).map(|(_, text)| text.as_str())
    }

    /// There's more to say than the player has.
    fn more(&self) -> bool {
        self.making || !self.queue.is_empty()
    }
}

struct Engine<F> {
    cfg: VoiceConfig,
    emit: F,
    vad: Option<Vad>,
    stt: Option<Arc<Stt>>,
    tts: Option<Voice>,
    /// The Piper voice `tts` is (or was meant to be).
    voice: String,
    /// Kept to load another voice later.
    env: Option<ort::environment::Environment>,
    listening: Option<Listening>,
    held: Option<Held>,
    watching: Option<Watching>,
    wake_enabled: bool,
    watch_failed_at: Option<Instant>,
    /// The named mic was reported missing (so it's said once, not on every retry).
    mic_missing: bool,
    conversation: bool,
    /// How loud the user is.
    user: near::Voice,
    /// The speaker model, once it's needed (the user's voice is learned, or
    /// being learned).
    speaker: Option<speaker::Shared>,
    /// The end-of-turn model, unless `smart_turn` is off.
    turn: Option<turn::Shared>,
    /// The live-text model (`[voice] live_text`).
    live: LiveModel,
    /// The user's voice, once learned.
    known: Option<Arc<speaker::Known>>,
    learning: Option<Learning>,
    speaking: Option<Speaking>,
    /// When each spoken sentence with the wake phrase in it began, or will
    /// (they're made ahead).
    said_phrase: Vec<Instant>,
    /// The UI was told the phrase was spotted (`WakeSpotted`), and hasn't
    /// yet had the `Wake` or `WakeDropped` that settles it.
    spotted: bool,
    /// Our speech is paused: the phrase was spotted over it, or just heard,
    /// or someone is talking over it (`barge`).
    paused: Option<Instant>,
    /// Talking over our speech in a conversation.
    barge: Barge,
    /// A permission question is open: a short "yes" or "no" over our speech
    /// is the answer, not a nod or a stop.
    asking: bool,
    /// When our speech was paused (by the wake phrase or a voice over it),
    /// to know how far behind its sentences' times now are.
    paused_from: Option<Instant>,
    /// Since when our speech has been held for the user ("wait"): it isn't
    /// resumed until they say to (or `HELD_MAX`).
    held_since: Option<Instant>,
    /// Takes our speech out of what the mic hears, and when it last did.
    echo: Option<(Echo, Instant)>,
    analyzer: Analyzer,
    last_spectrum: Instant,
}

const SPECTRUM_EVERY: Duration = Duration::from_millis(33);
/// Give up if the mic delivers nothing but silence for this long.
const MIC_START_TIMEOUT: Duration = Duration::from_secs(12);
const VAD_ON: f32 = 0.5;
const VAD_OFF: f32 = 0.35;
/// Speechy chunks in a row (a dip between `VAD_OFF` and `VAD_ON` doesn't
/// break the run) before speech counts as started.
const ONSET_CHUNKS: u32 = 3;

/// Decides when speech starts, from per-chunk VAD probabilities.
#[derive(Default)]
struct Onset {
    run: u32,
}

impl Onset {
    /// Feed one chunk's probability; true while a run of speech is long
    /// enough to count.
    fn step(&mut self, p: f32) -> bool {
        if p >= VAD_ON {
            self.run += 1;
        } else if p < VAD_OFF {
            self.run = 0;
        }
        self.run >= ONSET_CHUNKS
    }

    fn reset(&mut self) {
        self.run = 0;
    }
}
const PAD: usize = (MIC_RATE as usize * 3) / 10; // 300 ms either side of speech

impl<F: Fn(AudioEvent)> Engine<F> {
    fn new(cfg: VoiceConfig, emit: F) -> Self {
        Self {
            // Muted when the config says so (`set_wake_enabled` from then on).
            wake_enabled: cfg.wake_word,
            cfg,
            emit,
            vad: None,
            stt: None,
            tts: None,
            voice: String::new(),
            env: None,
            listening: None,
            held: None,
            watching: None,
            watch_failed_at: None,
            mic_missing: false,
            conversation: false,
            user: near::Voice::default(),
            speaker: None,
            turn: None,
            live: LiveModel::default(),
            known: None,
            learning: None,
            speaking: None,
            said_phrase: Vec::new(),
            spotted: false,
            paused: None,
            barge: Barge::default(),
            asking: false,
            paused_from: None,
            held_since: None,
            echo: None,
            analyzer: Analyzer::default(),
            last_spectrum: Instant::now(),
        }
    }

    fn load(&mut self) {
        if let Err(e) = wake::check_phrase(&self.cfg.wake_phrase) {
            eprintln!("fsc: voice.wake_phrase: {e}; it may not wake, or wake too often");
        }
        let missing = !models::missing(&self.cfg).is_empty();
        let env = match ort::init().with_name("fsc").build() {
            Ok(e) => Some(e),
            Err(e) => {
                (self.emit)(AudioEvent::Error(format!("onnxruntime: {e}")));
                None
            }
        };
        if let Some(env) = &env {
            match Vad::load(env, &models::vad_path()) {
                Ok(v) => self.vad = Some(v),
                Err(e) => eprintln!("fsc: VAD unavailable: {e:#}"),
            }
            if self.cfg.smart_turn {
                match turn::Turn::load(env) {
                    Ok(t) => self.turn = Some(Arc::new(std::sync::Mutex::new(t))),
                    Err(e) => eprintln!("fsc: end-of-turn model unavailable, so pauses alone end what's said: {e:#}"),
                }
            }
        }
        self.env = env;
        self.load_known();
        self.voice = self.cfg.voice();
        self.load_voice();
        let t0 = Instant::now();
        let mut cpu_fallback = false;
        let speeds = fsc_core::paths::state_dir().map(|d| d.join("speech-speeds.json"));
        let models = models::speech_models(&self.cfg);
        match Stt::load_knowing(&models, &self.cfg.spoken().whisper, self.cfg.gpu, &self.cfg.wake_phrase, speeds.as_deref()) {
            Ok(s) => {
                if s.separate_wake() {
                    eprintln!("fsc: the wake phrase is heard by {}", self.cfg.wake_model.trim());
                }
                eprintln!("fsc: whisper ready in {:.1}s", t0.elapsed().as_secs_f32());
                cpu_fallback = s.cpu_fallback.is_some();
                if let Some(path) = &s.wants {
                    self.fetch_slow_cpu_model(path);
                }
                self.stt = Some(Arc::new(s));
            }
            Err(e) => eprintln!("fsc: speech recognition unavailable: {e:#}"),
        }
        (self.emit)(AudioEvent::Ready {
            stt: self.stt.is_some() && self.vad.is_some(),
            tts: self.tts.is_some(),
            missing_models: missing,
            cpu_fallback,
        });
    }

    /// This PC turned out to need `voice.slow_cpu_model`, and it isn't there
    /// (it came with an update): download it, for the next start.
    fn fetch_slow_cpu_model(&self, path: &std::path::Path) {
        let Some(m) = models::required(&self.cfg).into_iter().find(|m| m.path == path) else { return };
        let name = self.cfg.slow_cpu_model.trim().to_string();
        eprintln!("fsc: this CPU is slow at hearing speech; downloading the quicker {name} (voice.slow_cpu_model)");
        std::thread::spawn(move || match models::download(&m, |_, _| {}) {
            Ok(_) => eprintln!("fsc: {name} downloaded: used from the next start"),
            Err(e) => eprintln!("fsc: {name} wasn't downloaded ({e:#}); `fsc fetch-models` tries again"),
        });
    }

    /// Load `self.voice` (none if it isn't downloaded).
    fn load_voice(&mut self) {
        self.tts = None;
        let Some(env) = &self.env else { return };
        if !models::voice_ready(&self.voice) {
            eprintln!("fsc: voice {} isn't downloaded", self.voice);
            return;
        }
        let t0 = Instant::now();
        let loaded = Tts::load(env, &models::piper_path(&self.voice), &models::piper_config_path(&self.voice), self.cfg.speech_rate)
            .and_then(|t| Ok((t.speed(), Voice::start(t)?)));
        match loaded {
            Ok((speed, v)) => {
                let secs = t0.elapsed().as_secs_f32();
                eprintln!("fsc: voice {} ready in {secs:.1}s; it makes speech {speed:.1} times as fast as it's said", self.voice);
                self.tts = Some(v);
            }
            Err(e) => eprintln!("fsc: TTS unavailable: {e:#}"),
        }
    }

    fn run(mut self, rx: mpsc::Receiver<Cmd>) {
        self.load();
        loop {
            let busy = self.listening.is_some()
                || self.learning.is_some()
                || self.watching.is_some()
                || self.held.is_some()
                || self.speaking.as_ref().is_some_and(|s| s.active || s.more());
            let wait = if busy { Duration::from_millis(15) } else { Duration::from_millis(250) };
            match rx.recv_timeout(wait) {
                Ok(cmd) => self.command(cmd),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            self.step_watch();
            self.step_listen();
            self.step_learn();
            self.step_hold();
            self.step_speak();
            self.step_spectrum();
        }
    }

    fn command(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Conversation(on) => {
                self.conversation = on;
                if on {
                    // Warm, continuously running output for the whole call.
                    self.open_player();
                }
                if let Some(s) = self.speaking.as_ref() {
                    s.player.set_keep_alive(on);
                }
                if !on {
                    self.user.forget();
                    if self.listening.is_none()
                        && let Some(h) = self.held.take()
                    {
                        eprintln!("fsc: conversation ended");
                        self.park_mic(h.mic);
                    }
                    self.idle_player();
                }
            }
            Cmd::Listen { follow_up, dictate } => {
                if self.learning.is_some() {
                    self.end_learning(Err("stopped".into()));
                }
                // Before stopping: speech still playing means this isn't
                // an answer to it yet.
                let quiet = !self.speech_audible(ECHO_GUARD);
                self.stop_speaking();
                if dictate && let Some(l) = self.listening.take() {
                    // Not a question after all.
                    self.park_mic(l.mic);
                }
                if let Some(l) = self.listening.as_mut() {
                    // The talk key, while it waits for a follow-up: whoever
                    // pressed it is who to listen to, however quiet.
                    if !follow_up {
                        l.gate.open();
                        l.anyone = true;
                    }
                    return;
                }
                let nothing = move || if dictate { AudioEvent::Dictated(String::new()) } else { AudioEvent::Transcript(String::new()) };
                if self.vad.is_none() || self.stt.is_none() {
                    (self.emit)(AudioEvent::Error("speech models not loaded (run `fsc fetch-models`)".into()));
                    (self.emit)(nothing());
                    return;
                }
                // Reuse an open mic: it's already live (no Bluetooth switch wait).
                // A follow-up keeps what was said since the reply went quiet.
                let mut early = Vec::new();
                let held = self.take_mic((follow_up && quiet).then_some(&mut early));
                let reused = held.is_some();
                if !early.is_empty() {
                    eprintln!("fsc: follow-up starts with {:.2}s heard after the reply", early.len() as f32 / MIC_RATE as f32);
                }
                let opened = match held {
                    Some(mic) => Ok(mic),
                    None => {
                        // Maybe another mic, or the same one moved.
                        self.user.forget();
                        let opened = Mic::open(&self.cfg.input_device);
                        self.mic_result(opened.as_ref().map(|_| ()));
                        opened
                    }
                };
                match opened {
                    Ok(mic) => self.begin_listening(mic, follow_up, early, reused, dictate),
                    Err(e) => {
                        match e.downcast_ref::<io::MicMissing>() {
                            // Said every time it's asked for, not just the first.
                            Some(m) => (self.emit)(AudioEvent::MicMissing(Some(m.0.clone()))),
                            None => (self.emit)(AudioEvent::Error(format!("microphone: {e:#}"))),
                        }
                        (self.emit)(nothing());
                    }
                }
            }
            Cmd::Finish => {
                if let Some(l) = self.listening.take() {
                    self.finish(l);
                }
            }
            Cmd::Learn(Some(id)) => self.start_learning(id),
            Cmd::Learn(None) => {
                if self.learning.is_some() {
                    eprintln!("fsc: stopped learning your voice");
                    self.end_learning(Err("stopped".into()));
                }
            }
            Cmd::Asking(on) => self.asking = on,
            Cmd::Hold(true) => self.hold(),
            Cmd::Hold(false) => {
                if self.held_since.take().is_some() {
                    self.resume();
                }
            }
            Cmd::Volume(v) => {
                self.cfg.volume = v;
                if let Some(s) = &self.speaking {
                    s.player.set_gain(v);
                }
            }
            Cmd::Speed(v) => {
                self.cfg.speech_rate = v;
                if let Some(t) = &self.tts {
                    t.set_speed(v);
                }
            }
            Cmd::LiveText(on) => {
                self.cfg.live_text = on;
                // Off: the model goes. On: one that failed is tried again
                // (its download may have been fixed meanwhile).
                self.live = LiveModel::default();
                if !on && let Some(l) = self.listening.as_mut() {
                    l.live_text = None;
                }
            }
            Cmd::ForgetVoice => {
                if let Some(path) = speaker::print_path() {
                    match std::fs::remove_file(&path) {
                        Ok(()) => eprintln!("fsc: forgot your voice ({} deleted)", path.display()),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => eprintln!("fsc: could not delete {}: {e}", path.display()),
                    }
                }
                self.known = None;
                if self.learning.is_none() {
                    self.speaker = None;
                }
            }
            Cmd::Cancel => {
                if self.learning.is_some() {
                    self.end_learning(Err("stopped".into()));
                }
                if let Some(l) = self.listening.take() {
                    self.park_mic(l.mic);
                } else if !self.conversation
                    && let Some(h) = self.held.take()
                {
                    self.park_mic(h.mic);
                }
            }
            Cmd::WakeEnabled(on) => {
                self.wake_enabled = on;
                eprintln!("fsc: wake word {}", if on { "on" } else { "muted" });
                if !on {
                    self.watching = None;
                    if std::mem::take(&mut self.spotted) {
                        self.resume();
                        (self.emit)(AudioEvent::WakeDropped);
                    }
                }
            }
            Cmd::WakePhrase(phrase) => {
                eprintln!("fsc: wake phrase is now {phrase:?}");
                if let Some(stt) = &self.stt {
                    stt.set_wake_phrase(&phrase);
                }
                self.cfg.wake_phrase = phrase;
            }
            Cmd::Language { whisper, voice } => {
                eprintln!("fsc: language {whisper}, voice {voice}");
                if let Some(stt) = &self.stt {
                    stt.set_language(&whisper);
                }
                // It was begun in the language before.
                if let Some(l) = self.listening.as_mut() {
                    l.ahead = None;
                }
                if voice != self.voice || self.tts.is_none() {
                    self.stop_speaking();
                    self.voice = voice;
                    self.load_voice();
                }
                (self.emit)(AudioEvent::Voice { voice: self.voice.clone(), ok: self.tts.is_some() });
            }
            Cmd::InputDevice(name) => {
                eprintln!("fsc: microphone is now {:?}", if name.is_empty() { "the system default" } else { &name });
                self.cfg.input_device = name;
                // Say now whether it's there (opening it may be a while off,
                // with the wake word muted).
                // Always said: the UI has just shown the new mic as chosen.
                let missing = io::mic_missing(&self.cfg.input_device);
                self.mic_missing = missing;
                (self.emit)(AudioEvent::MicMissing(missing.then(|| self.cfg.input_device.clone())));
                // The wake watch moves over now (step_watch reopens it). A
                // recording in progress finishes on the old one, and a mic
                // held for a reply or a conversation is let go when next
                // handed over (take_mic / park_mic).
                self.watching = None;
                self.watch_failed_at = None;
            }
            Cmd::ReleaseMic => {
                if !self.conversation
                    && self.held.is_some()
                    && self.speaking.as_ref().is_none_or(|s| !s.active && !s.more())
                    && let Some(h) = self.held.take()
                {
                    eprintln!("fsc: released held mic (reply not spoken)");
                    self.park_mic(h.mic);
                    self.idle_player();
                }
            }
            Cmd::Speak(text) => self.queue_speech(text),
            Cmd::StopSpeaking => {
                self.stop_speaking();
                (self.emit)(AudioEvent::SpeechStopped);
            }
        }
    }

    fn step_listen(&mut self) {
        let known = self.known.clone().filter(|_| self.cfg.only_my_voice != OnlyMyVoice::Off);
        let Some(l) = self.listening.as_mut() else { return };
        let fresh = l.mic.drain();
        // Asked even before it's live: a stream to rebuild is rebuilt then too.
        let failed = l.mic.failed();
        if l.live.is_some() && failed {
            // Transcribe what was said before it went.
            (self.emit)(AudioEvent::Error("microphone stopped".into()));
            if let Some(mut l) = self.listening.take() {
                l.pcm.extend(fresh);
                self.finish(l);
            }
            return;
        }
        if l.live.is_none() {
            // A Bluetooth placeholder source yields exact zeros until the
            // headset profile is up; any real mic has a noise floor.
            if !fresh.iter().any(|x| x.abs() > 1e-5) {
                if l.started.elapsed() > MIC_START_TIMEOUT {
                    self.listening = None;
                    (self.emit)(AudioEvent::Error("microphone sent no audio (muted?)".into()));
                    (self.emit)(AudioEvent::Transcript(String::new()));
                }
                return;
            }
            l.live = Some(Instant::now());
            if let Some(v) = self.vad.as_mut() {
                v.reset();
            }
            eprintln!("fsc: mic live after {:.1}s", l.started.elapsed().as_secs_f32());
            (self.emit)(AudioEvent::MicLive);
        }
        let Some(vad) = self.vad.as_mut() else { return };
        l.pcm.extend_from_slice(&fresh);
        l.pending.extend_from_slice(&fresh);

        while l.pending.len() >= CHUNK {
            let chunk: Vec<f32> = l.pending.drain(..CHUNK).collect();
            let end = l.pcm.len() - l.pending.len();
            let p = vad.prob(&chunk).unwrap_or(0.0);
            let started = l.onset.step(p);
            let theirs = l.gate.hears(near::power(&chunk), p >= VAD_ON, l.speech_start.is_some());
            l.pause = if p >= VAD_ON { 0 } else { l.pause + 1 };
            l.going_on = if l.pause >= SOFT_START_PAUSE || (l.going_on == 0 && l.pause > 0) { 0 } else { l.going_on + 1 };
            if theirs {
                if started && l.speech_start.is_none() {
                    let since = l.going_on.clamp(ONSET_CHUNKS as usize, SOFT_START);
                    l.speech_start = Some(end.saturating_sub(since * CHUNK));
                    (self.emit)(AudioEvent::SpeechStarted);
                }
                l.last_speech = end;
            }
        }
        if !l.told_quiet && l.speech_start.is_none() && l.gate.ignored().0 >= TOLD_QUIET {
            l.told_quiet = true;
            eprintln!("fsc: ignoring a voice {:.0} dB quieter than the user's", l.gate.ignored().1);
            (self.emit)(AudioEvent::TooQuiet);
        }

        let rate = MIC_RATE as usize;
        let silence = l.pcm.len().saturating_sub(l.last_speech);
        let mut transcribe = false;
        let done = match l.speech_start {
            // The length cap counts from when speech started, not from when
            // listening started (a follow-up may wait a long time first).
            Some(start) => {
                let (pause, most) = if l.dictate {
                    (DICTATE_PAUSE.as_millis() as usize, DICTATE_MAX.as_secs() as usize)
                } else {
                    (self.cfg.end_silence_ms as usize, self.cfg.max_utterance_secs as usize)
                };
                // Whether the words read finished: from what's being
                // transcribed in the pause, once it's in.
                let of = said(start, l.last_speech, l.pcm.len());
                let language = self.stt.as_ref().map(|s| s.language()).unwrap_or_default();
                let words = l.ahead.as_mut().filter(|a| a.of == of).and_then(Ahead::text).map(|t| turn_words::ending(t, &language));
                let pcm = &l.pcm;
                let step = l.ender.step(silence, pause * rate / 1000, || pcm[start.max(pcm.len().saturating_sub(turn::HEARS))..].to_vec(), words);
                transcribe = step.transcribe;
                step.done || l.pcm.len() - start > most * rate
            }
            // A follow-up waits for the other side of the "call" to speak,
            // but not forever.
            None => {
                let limit = if l.follow_up {
                    (self.cfg.hang_up_after_secs > 0).then(|| Duration::from_secs(self.cfg.hang_up_after_secs as u64))
                } else {
                    Some(Duration::from_millis(self.cfg.no_speech_timeout_ms as u64))
                };
                limit.is_some_and(|d| l.live.is_some_and(|t| t.elapsed() > d))
            }
        };
        if done && l.follow_up && l.speech_start.is_some() && let Some(below) = l.gate.distant() {
            eprintln!("fsc: ignored what a voice {below:.0} dB quieter than the user's said");
            l.start_over(Gate::new(self.cfg.ignore_quieter_by, self.user));
            (self.emit)(AudioEvent::Live(String::new()));
            (self.emit)(AudioEvent::TooQuiet);
            return;
        }
        // A follow-up it heard by itself, once the user's voice is known:
        // someone else's isn't taken (too short to tell, it is).
        if done
            && l.follow_up
            && !l.anyone
            && let (Some(start), Some(known)) = (l.speech_start, known)
        {
            let (a, b) = said(start, l.last_speech, l.pcm.len());
            match known.like(&l.pcm[a..b]) {
                Some(like) if like < speaker::SAME => {
                    eprintln!("fsc: ignored a voice that isn't the user's ({like:.2} like theirs)");
                    l.start_over(Gate::new(self.cfg.ignore_quieter_by, self.user));
                    (self.emit)(AudioEvent::Live(String::new()));
                    (self.emit)(AudioEvent::OtherVoice);
                    return;
                }
                Some(like) => eprintln!("fsc: that was the user's voice ({like:.2} like theirs)"),
                None => {}
            }
        }
        if !done
            && let (Some(start), Some(stt)) = (l.speech_start, self.stt.as_ref())
        {
            let of = said(start, l.last_speech, l.pcm.len());
            if l.ahead.as_ref().is_some_and(|a| a.of != of) {
                l.ahead = None; // they carried on
            }
            // Dictating, not at every pause to think: near the end of one.
            let after = if l.dictate { stt.ahead_after().max(DICTATE_PAUSE.as_millis() as usize * rate / 2000) } else { stt.ahead_after() };
            if l.ahead.is_none() && (silence >= after || transcribe) {
                l.ahead = Ahead::start(stt, &l.pcm, of);
            }
        }
        if !done
            && !l.dictate
            && l.live_text.is_none()
            && let Some(start) = l.speech_start
            && let Some(model) = self.live.get(&self.cfg, self.stt.as_deref(), self.env.as_ref())
        {
            l.live_text = LiveRun::start(model, start.saturating_sub(PAD));
        }
        if let Some(text) = l.live_text.as_mut().and_then(|r| r.step(&l.pcm)) {
            (self.emit)(AudioEvent::Live(text));
        }
        let keep = SOFT_START * CHUNK + PREROLL;
        if l.speech_start.is_none() && l.pcm.len() > keep + PREROLL {
            // Waiting (possibly indefinitely) for speech: keep only recent audio.
            // Safe because no index into `pcm` is held until speech starts.
            let drop = l.pcm.len() - keep;
            l.pcm.drain(..drop);
        }

        if done && let Some(l) = self.listening.take() {
            if l.follow_up && l.speech_start.is_none() {
                eprintln!("fsc: nobody spoke for {}s, hanging up", self.cfg.hang_up_after_secs);
                if self.conversation {
                    self.held = Some(Held::new(l.mic));
                } else {
                    self.park_mic(l.mic);
                }
                (self.emit)(AudioEvent::NobodySpoke);
            } else {
                self.finish(l);
            }
        }
    }

    /// The speaker model, loaded if it's downloaded (and checked).
    fn speaker(&mut self) -> Option<speaker::Shared> {
        if self.speaker.is_none() {
            let env = self.env.as_ref()?;
            let m = models::speaker_file();
            if !m.path.exists() || !models::verified(&m) {
                return None;
            }
            match speaker::Speaker::load(env, &m.path) {
                Ok(s) => self.speaker = Some(Arc::new(std::sync::Mutex::new(s))),
                Err(e) => eprintln!("fsc: voice recognition unavailable: {e:#}"),
            }
        }
        self.speaker.clone()
    }

    /// The user's voice, if it was learned.
    fn load_known(&mut self) {
        let Some(print) = speaker::print_path().and_then(|p| speaker::load_print(&p)) else { return };
        let Some(speaker) = self.speaker() else {
            eprintln!("fsc: your voice was learned, but the voice recognition model isn't downloaded: run `fsc fetch-models`");
            return;
        };
        self.known = Some(Arc::new(speaker::Known { speaker, print }));
        eprintln!(
            "fsc: your voice is known: {}",
            match self.cfg.only_my_voice {
                OnlyMyVoice::All => "only it wakes FSC and goes on with a conversation",
                OnlyMyVoice::FollowUps => "only it goes on with a conversation",
                OnlyMyVoice::Off => "but anyone's goes (voice.only_my_voice = \"off\")",
            }
        );
    }

    fn start_learning(&mut self, id: u64) {
        if self.learning.is_some() {
            self.end_learning(Err("stopped".into()));
        }
        if self.vad.is_none() || self.speaker().is_none() {
            (self.emit)(AudioEvent::Learned(id, Err("the voice recognition model isn't downloaded (run `fsc fetch-models`)".into())));
            return;
        }
        self.stop_speaking();
        if let Some(l) = self.listening.take() {
            self.park_mic(l.mic);
        }
        let mic = match self.take_mic(None) {
            Some(mic) => Ok(mic),
            None => {
                let opened = Mic::open(&self.cfg.input_device);
                self.mic_result(opened.as_ref().map(|_| ()));
                opened
            }
        };
        match mic {
            Ok(mic) => {
                eprintln!("fsc: learning your voice");
                if let Some(v) = self.vad.as_mut() {
                    v.reset();
                }
                self.learning = Some(Learning {
                    id,
                    mic,
                    live: None,
                    started: Instant::now(),
                    pending: Vec::new(),
                    recent: VecDeque::new(),
                    speech: Vec::with_capacity(LEARN + MIC_RATE as usize),
                    told: 0,
                });
                (self.emit)(AudioEvent::MicWaiting);
            }
            Err(e) => (self.emit)(AudioEvent::Learned(id, Err(format!("microphone: {e:#}")))),
        }
    }

    fn step_learn(&mut self) {
        let Some(l) = self.learning.as_mut() else { return };
        let fresh = l.mic.drain();
        if l.mic.failed() {
            self.end_learning(Err("the microphone stopped".into()));
            return;
        }
        if l.live.is_none() {
            if !fresh.iter().any(|x| x.abs() > 1e-5) {
                if l.started.elapsed() > MIC_START_TIMEOUT {
                    self.end_learning(Err("the microphone sent no audio (muted?)".into()));
                }
                return;
            }
            l.live = Some(Instant::now());
            if let Some(v) = self.vad.as_mut() {
                v.reset();
            }
            (self.emit)(AudioEvent::MicLive);
        }
        let Some(vad) = self.vad.as_mut() else { return };
        l.recent.extend(&fresh);
        let excess = l.recent.len().saturating_sub(4096);
        l.recent.drain(..excess);
        l.pending.extend(fresh);
        while l.pending.len() >= CHUNK {
            let chunk: Vec<f32> = l.pending.drain(..CHUNK).collect();
            // Only speech: soft words too, not the pauses between.
            if vad.prob(&chunk).unwrap_or(0.0) >= VAD_OFF {
                l.speech.extend(chunk);
            }
        }
        let pct = (l.speech.len() * 100 / LEARN).min(100) as u32;
        if pct / 5 > l.told / 5 {
            l.told = pct;
            (self.emit)(AudioEvent::Learning(l.id, pct));
        }
        if l.speech.len() >= LEARN {
            let speech = std::mem::take(&mut l.speech);
            let result = self.learned(&speech);
            self.end_learning(result);
        } else if l.live.is_some_and(|t| t.elapsed() > LEARN_MAX) {
            let secs = l.speech.len() / MIC_RATE as usize;
            self.end_learning(Err(format!("heard only {secs} s of speech in {} minutes", LEARN_MAX.as_secs() / 60)));
        }
    }

    /// The user's print from what they read: kept, and used from now on.
    fn learned(&mut self, speech: &[f32]) -> Result<f32, String> {
        let speaker = self.speaker().ok_or("the voice recognition model isn't loaded")?;
        let t = Instant::now();
        let print = speaker::learn(&mut speaker.lock().unwrap_or_else(|e| e.into_inner()), speech)?;
        let secs = speech.len() as f32 / MIC_RATE as f32;
        let path = speaker::print_path().ok_or("there's no data folder to keep it in")?;
        speaker::save_print(&path, &print, secs).map_err(|e| format!("could not save it in {}: {e:#}", path.display()))?;
        eprintln!("fsc: learned your voice from {secs:.0} s of speech in {:.2}s; kept in {}", t.elapsed().as_secs_f32(), path.display());
        self.known = Some(Arc::new(speaker::Known { speaker, print }));
        Ok(secs)
    }

    fn end_learning(&mut self, result: Result<f32, String>) {
        let Some(l) = self.learning.take() else { return };
        if let Err(e) = &result {
            eprintln!("fsc: didn't learn your voice: {e}");
        }
        self.park_mic(l.mic);
        (self.emit)(AudioEvent::Learned(l.id, result));
    }

    fn finish(&mut self, l: Listening) {
        let Listening { mic, mut pcm, speech_start, last_speech, follow_up, gate, ahead, dictate, .. } = l;
        pcm.extend(mic.drain());
        if dictate {
            // Nothing to answer: the mic goes back to the wake phrase.
            self.park_mic(mic);
        } else if self.conversation || (self.cfg.hold_mic_while_speaking && speech_start.is_some()) {
            self.held = Some(Held::new(mic));
            if speech_start.is_some() {
                // Open the output now, while the headset is already in its
                // two-way profile, so the reply doesn't wait for it.
                self.open_player();
            }
        } else {
            self.park_mic(mic);
        }
        let answer = move |text: String| if dictate { AudioEvent::Dictated(text) } else { AudioEvent::Transcript(text) };
        let Some(start) = speech_start else {
            (self.emit)(answer(String::new()));
            return;
        };
        let Some(stt) = self.stt.as_ref() else { return };
        (self.emit)(AudioEvent::Transcribing);
        let (a, b) = said(start, last_speech, pcm.len());
        let t0 = Instant::now();
        // Begun in the pause, unless that's of other audio (the talk key was
        // let go while still speaking) or its thread is gone.
        let ahead = ahead.filter(|r| r.of == (a, b)).and_then(Ahead::wait);
        let waited = ahead.is_some().then(|| t0.elapsed());
        let (heard, took) = ahead.unwrap_or_else(|| (stt.transcribe(&pcm[a..b]), t0.elapsed()));
        match heard {
            Ok(text) => {
                // What's dictated may be anything (an address, a password):
                // only how much.
                let shown = if dictate { format!("dictated, {} words", text.split_whitespace().count()) } else { format!("{text:?}") };
                eprintln!(
                    "fsc: transcribed {:.1}s of audio in {:.2}s: {shown}",
                    (b - a) as f32 / MIC_RATE as f32,
                    took.as_secs_f32()
                );
                if let Some(w) = waited {
                    eprintln!("fsc: begun in the pause, so that held it up for {:.2}s", w.as_secs_f32());
                }
                if !text.trim().is_empty() && !dictate {
                    if let Some(db) = self.user.above(gate.said()).filter(|_| follow_up) {
                        eprintln!("fsc: that was {:.0} dB {} than the user's voice so far", db.abs(), if db < 0.0 { "louder" } else { "quieter" });
                    }
                    if follow_up && gate.guarded() {
                        self.user.follow(gate.said());
                    } else {
                        self.user.is(gate.said(), !self.conversation);
                    }
                }
                // In a conversation the wake phrase isn't needed, but people
                // say it anyway (or talk over a reply with it): it's not part
                // of the question.
                let language = stt.language();
                let text = match wake::match_wake_after(&text, &self.cfg.wake_phrase, wake::Lead::Fillers, &language) {
                    Some(rest) if follow_up && !dictate && !rest.trim().is_empty() => rest,
                    _ => text,
                };
                (self.emit)(answer(text));
            }
            Err(e) => {
                (self.emit)(AudioEvent::Error(format!("transcription: {e:#}")));
                (self.emit)(answer(String::new()));
            }
        }
    }

    /// Say when the named mic goes missing or comes back (once each).
    fn mic_result(&mut self, r: std::result::Result<(), &anyhow::Error>) {
        let missing = r.err().and_then(|e| e.downcast_ref::<io::MicMissing>());
        match (missing, self.mic_missing) {
            (Some(m), false) => {
                eprintln!("fsc: {m}; waiting for it");
                self.mic_missing = true;
                (self.emit)(AudioEvent::MicMissing(Some(m.0.clone())));
            }
            // Back (opening it may still fail for another reason, which is
            // reported as that).
            (None, true) => {
                eprintln!("fsc: microphone {:?} is back", self.cfg.input_device);
                self.mic_missing = false;
                (self.emit)(AudioEvent::MicMissing(None));
            }
            _ => {}
        }
    }

    /// Listen for an utterance on `mic`, starting with `early` (what was
    /// heard before). `reused`: the mic was already open, so it's live.
    fn begin_listening(&mut self, mic: Mic, follow_up: bool, early: Vec<f32>, reused: bool, dictate: bool) {
        if let Some(v) = self.vad.as_mut() {
            v.reset();
        }
        self.listening = Some(Listening {
            mic,
            follow_up,
            live: reused.then(Instant::now),
            pcm: {
                let mut pcm = Vec::with_capacity(MIC_RATE as usize * 10);
                pcm.extend_from_slice(&early);
                pcm
            },
            pending: early,
            speech_start: None,
            last_speech: 0,
            onset: Onset::default(),
            gate: Gate::new(self.cfg.ignore_quieter_by, if follow_up { self.user } else { near::Voice::default() }),
            anyone: !follow_up,
            going_on: 0,
            pause: 0,
            told_quiet: false,
            started: Instant::now(),
            ahead: None,
            ender: turn::Ender::new(if dictate { None } else { self.turn.clone() }),
            live_text: None,
            dictate,
        });
        (self.emit)(if reused { AudioEvent::MicLive } else { AudioEvent::MicWaiting });
        self.analyzer.reset();
    }

    fn wake_active(&self) -> bool {
        self.wake_enabled && self.vad.is_some() && self.stt.is_some()
    }

    /// Take the open mic from whoever is idling with it. With `early`, a
    /// held mic's audio from after our speech went quiet goes there
    /// (otherwise it's dropped).
    fn take_mic(&mut self, early: Option<&mut Vec<f32>>) -> Option<Mic> {
        let (mic, after) = match self.held.take() {
            Some(h) => (h.mic, h.after_speech),
            None => (self.watching.take()?.mic, VecDeque::new()),
        };
        if mic.device != self.cfg.input_device {
            return None; // another mic was chosen since: open that one
        }
        let fresh = mic.drain();
        if let Some(early) = early.filter(|_| !after.is_empty()) {
            early.extend(after);
            early.extend(fresh);
        }
        Some(mic)
    }

    /// Our own speech is (or is about to be, or was within `margin`) coming
    /// out of the speaker.
    fn speech_audible(&self, margin: Duration) -> bool {
        self.speaking.as_ref().is_some_and(|s| s.more() || s.player.busy(margin))
    }

    /// A mode is done with the mic: watch for the wake phrase with it, or close it.
    fn park_mic(&mut self, mic: Mic) {
        if self.wake_active() && mic.device == self.cfg.input_device {
            mic.drain();
            if let Some(v) = self.vad.as_mut() {
                v.reset();
            }
            self.watching = Some(Watching::new(mic));
        }
    }

    /// Keep a mic open for the wake phrase whenever nothing else is using it.
    fn step_watch(&mut self) {
        // The watch ended (muted, another mic, a recording took the mic)
        // with a spot unsettled.
        if self.spotted && self.watching.is_none() && self.held.is_none() {
            self.spotted = false;
            (self.emit)(AudioEvent::WakeDropped);
        }
        // The UI stops the speech once the phrase is heard. If it didn't
        // (the popup was closed, say), it carries on.
        if !self.spotted && self.barge.over.is_none() && self.paused.is_some_and(|t| t.elapsed() > PAUSED_MAX) {
            self.resume();
        }
        if self.held_since.is_some_and(|t| t.elapsed() > HELD_MAX) {
            eprintln!("fsc: held the reply for {} minutes; giving it up", HELD_MAX.as_secs() / 60);
            self.stop_speaking();
        }
        // A voice over our speech was being found out, and the mic it was on
        // is gone (it failed, or it's listening now).
        if self.barge.over.is_some() && self.held.is_none() {
            self.barge_resume(Passed::Brief);
        }
        if !self.wake_active() {
            self.watching = None;
            return;
        }
        if self.watching.is_none() && self.listening.is_none() && self.held.is_none() && self.learning.is_none() {
            if self.watch_failed_at.is_some_and(|t| t.elapsed() < WATCH_RETRY) {
                return;
            }
            self.user.forget();
            let opened = Mic::open(&self.cfg.input_device);
            self.mic_result(opened.as_ref().map(|_| ()));
            match opened {
                Ok(mic) => {
                    eprintln!("fsc: watching for the wake phrase");
                    self.watch_failed_at = None;
                    if let Some(v) = self.vad.as_mut() {
                        v.reset();
                    }
                    self.watching = Some(Watching::new(mic));
                }
                Err(e) => {
                    // Said once; a missing mic is retried every WATCH_RETRY.
                    if e.downcast_ref::<io::MicMissing>().is_none() {
                        eprintln!("fsc: wake word mic unavailable: {e:#}");
                    }
                    self.watch_failed_at = Some(Instant::now());
                    return;
                }
            }
        }
        let Some(w) = self.watching.as_mut() else { return };
        let fresh = w.mic.drain();
        if w.mic.failed() {
            // Unplugged, or the stream died: reopen it (after WATCH_RETRY,
            // so a device that keeps failing isn't hammered).
            eprintln!("fsc: wake word mic stopped; reopening");
            self.watching = None;
            self.watch_failed_at = Some(Instant::now());
            return;
        }
        let mut det = std::mem::take(&mut w.det);
        let hit = self.hear_wake(&mut det, &fresh, true);
        let (said, _) = det.said;
        if let Some(w) = self.watching.as_mut() {
            w.det = det;
        }
        let Some(hit) = hit else { return };
        if self.wake_heard(hit) {
            self.user.is(said, true);
            // Keep the mic for what comes next, like after any utterance.
            if let Some(w) = self.watching.take() {
                self.held = Some(Held::new(w.mic));
            }
            self.open_player();
        }
    }

    /// Listen for the wake phrase in what the mic just heard, and tell the UI
    /// how that goes. Over our own speech too: with that taken out (`Echo`),
    /// and paused once the phrase is spotted. Otherwise, on speakers, there's
    /// no telling when the user has finished. Without `wake` (muted), only
    /// the echo is taken out and the VAD run, for `Barge`.
    fn hear_wake(&mut self, det: &mut WakeDetector, fresh: &[f32], wake: bool) -> Option<(String, String)> {
        let ours = self.speech_audible(ECHO_GUARD);
        let mut clean = None;
        if let Some(s) = self.speaking.as_mut() {
            if self.cfg.cancel_echo {
                let mut given = s.player.take_given();
                let (echo, last) = self.echo.get_or_insert_with(|| (Echo::new(), Instant::now()));
                if last.elapsed() > ECHO_AWAY {
                    echo.restart();
                    given.clear();
                }
                *last = Instant::now();
                clean = Some(echo.cancel(fresh, &given, s.player.rate));
            }
            if s.active && self.paused.is_none() {
                s.echo.0.add_all(fresh);
                s.echo.1.add_all(clean.as_deref().unwrap_or(fresh));
            }
        }
        let fresh = clean.as_deref().unwrap_or(fresh);
        let (Some(vad), Some(stt)) = (self.vad.as_mut(), self.stt.as_ref()) else { return None };
        // No margin over our own speech: what's left of it may be in there.
        let margin = if ours { 0.0 } else { self.cfg.ignore_quieter_by };
        let known = self.known.clone().filter(|_| self.cfg.only_my_voice == OnlyMyVoice::All);
        if det.turn.is_none() {
            det.turn = self.turn.clone();
        }
        det.live_model = if wake { self.live.get(&self.cfg, Some(stt.as_ref()), self.env.as_ref()) } else { None };
        if det.live_model.is_none() {
            // Off, or no longer listened for (muted): its run lets go.
            det.live = None;
        }
        let hit = detect_wake(det, fresh, vad, stt, &self.cfg, margin, known);
        let news = det.take_news();
        if !wake {
            return None;
        }
        if news.spotted && !self.own_voice() {
            self.spotted = true;
            if ours && let Some(s) = &self.speaking {
                s.player.pause(true);
                self.paused = Some(Instant::now());
                self.paused_from.get_or_insert_with(Instant::now);
            }
            (self.emit)(AudioEvent::WakeSpotted);
        }
        // What's said after the phrase, as it's said.
        if let Some(text) = det.live_said.take().filter(|_| self.spotted) {
            let language = stt.language();
            (self.emit)(AudioEvent::Live(after_phrase(&text, &self.cfg.wake_phrase, &language)));
        }
        if news.finishing && self.spotted {
            (self.emit)(AudioEvent::Transcribing);
        }
        if news.dropped {
            // What it took for the phrase, and the start of what it was:
            // enough to see why, without logging the conversation.
            let (early, full) = (std::mem::take(&mut det.spot_heard), std::mem::take(&mut det.drop_heard));
            if std::mem::take(&mut det.other_voice) {
                // Said in the log already.
                if std::mem::take(&mut self.spotted) {
                    self.resume();
                    (self.emit)(AudioEvent::WakeDropped);
                }
            } else if std::mem::take(&mut self.spotted) {
                eprintln!("fsc: not the wake phrase after all: heard {early:?} at first, then {:?}", first_words(&full, 10));
                self.resume();
                (self.emit)(AudioEvent::WakeDropped);
            } else {
                eprintln!("fsc: not the wake phrase (popup kept shut): heard {early:?} at first, then {:?}", first_words(&full, 10));
            }
        }
        if hit.is_some() && self.paused.is_some() {
            self.paused = Some(Instant::now());
        }
        hit
    }

    /// Our speech carries on from where it was paused, its sentences that
    /// were still to come now that much later.
    fn resume(&mut self) {
        if self.held_since.is_some() {
            return; // until the user says to
        }
        let from = self.paused_from.take();
        if self.paused.take().is_some()
            && let Some(s) = self.speaking.as_mut()
        {
            s.player.pause(false);
            if let Some(from) = from {
                let late = from.elapsed();
                s.said.iter_mut().filter(|(t, _)| *t > from).for_each(|(t, _)| *t += late);
            }
        }
    }

    /// The wake phrase was heard: tell the UI, unless it was our own voice.
    fn wake_heard(&mut self, (heard, rest): (String, String)) -> bool {
        let spotted = std::mem::take(&mut self.spotted);
        if self.own_voice() {
            eprintln!("fsc: ignored wake phrase (probably our own voice): {heard:?}");
            if spotted {
                (self.emit)(AudioEvent::WakeDropped);
            }
            return false;
        }
        eprintln!("fsc: wake phrase heard: {heard:?}");
        (self.emit)(AudioEvent::Wake { command: (!rest.is_empty()).then_some(rest) });
        true
    }

    /// A wake phrase heard now is probably our own voice coming back.
    fn own_voice(&self) -> bool {
        let now = Instant::now();
        self.said_phrase.iter().any(|t| *t <= now && now - *t < OWN_VOICE_WINDOW)
    }

    /// Start the idle countdown on an open-but-silent player.
    fn idle_player(&mut self) {
        if let Some(s) = self.speaking.as_mut()
            && !s.active
            && !s.more()
            && s.idle_since.is_none()
        {
            s.idle_since = Some(Instant::now());
        }
    }

    fn step_hold(&mut self) {
        let wake = self.wake_active();
        let audible = self.speech_audible(ECHO_GUARD);
        let Some(h) = self.held.as_mut() else { return };
        let fresh = h.mic.drain();
        if h.mic.failed() {
            // A follow-up opens a fresh mic; otherwise wake watching does.
            eprintln!("fsc: held mic stopped; dropping it");
            self.held = None;
            return;
        }
        if audible {
            h.spoke = true;
            h.after_speech.clear();
        } else if h.spoke {
            h.after_speech.extend(&fresh);
            let excess = h.after_speech.len().saturating_sub(AFTER_SPEECH_MAX);
            h.after_speech.drain(..excess);
        }
        // Talking over a reply: the UI stops it and takes the mic.
        let mut det = std::mem::take(&mut h.det);
        det.tap = self.barge_wanted().then(Vec::new);
        // Muted, it still listens for the user talking over a reply.
        let hit = if wake || det.tap.is_some() { self.hear_wake(&mut det, &fresh, wake) } else { None };
        let tapped = det.tap.take().unwrap_or_default();
        let (said, len) = det.said;
        if let Some(h) = self.held.as_mut() {
            h.det = det;
        }
        if let Some(hit) = hit
            && self.wake_heard(hit)
        {
            // Nor does it say how loud the user is, if that was.
            if !self.speech_audible(Duration::from_secs_f32(len as f32 / MIC_RATE as f32 + 1.0)) {
                self.user.is(said, !self.conversation);
            }
            if let Some(h) = self.held.as_mut() {
                h.since = Instant::now();
            }
            return;
        }
        if self.step_barge(tapped) {
            return; // interrupted: the mic is listening now
        }
        let Some(h) = self.held.as_mut() else { return };
        if self.conversation {
            return; // the line stays open until the conversation ends
        }
        if self.speaking.as_ref().is_some_and(|s| s.active || s.more()) {
            h.since = Instant::now();
        }
        if h.since.elapsed() > HOLD_MAX_WAIT {
            eprintln!("fsc: released held mic (nothing happened for {}s)", HOLD_MAX_WAIT.as_secs());
            if let Some(h) = self.held.take() {
                self.park_mic(h.mic);
            }
            self.idle_player();
        }
    }

    /// Whether talking over our speech is to be listened for now: in a
    /// conversation, while a reply plays (and not while the wake phrase is
    /// being made sure of, which has paused it), or while that's being done.
    fn barge_wanted(&self) -> bool {
        // Held for the user, it listens for them to say to go on.
        let playing = self.speaking.as_ref().is_some_and(|s| s.active)
            && (self.paused.is_none() || self.held_since.is_some())
            && !self.spotted;
        // With interrupting off, it still listens for "go on" when held.
        let listen = self.cfg.interrupt || (self.cfg.commands && self.held_since.is_some());
        self.conversation && listen && (playing || self.barge.over.is_some())
    }

    /// What the mic heard over our speech (`tapped`: the chunks with their
    /// VAD probability). True once the user has interrupted: the mic is
    /// then listening to them, and `held` is gone.
    fn step_barge(&mut self, tapped: Vec<(f32, Vec<f32>)>) -> bool {
        // The wake phrase took over, or the speech was stopped.
        if self.barge.over.is_some() && (self.spotted || !self.speaking.as_ref().is_some_and(|s| s.active)) {
            self.barge.over = None;
        }
        if !self.barge_wanted() {
            self.barge.pre.clear();
            self.barge.onset.reset();
            (self.barge.floor, self.barge.heard) = (0.0, 0);
            return false;
        }
        for (p, chunk) in tapped {
            let b = &mut self.barge;
            match b.over.as_mut() {
                Some(o) => {
                    o.audio.extend_from_slice(&chunk);
                    if p >= VAD_ON {
                        (o.talked, o.gap) = (o.talked + CHUNK, 0);
                        o.level.add(near::power(&chunk));
                    } else {
                        o.gap += CHUNK;
                    }
                }
                None => {
                    b.pre.extend(&chunk);
                    let excess = b.pre.len().saturating_sub(PREROLL);
                    b.pre.drain(..excess);
                    let power = near::power(&chunk);
                    let onset = b.onset.step(p);
                    let floor = b.floor;
                    // The floor follows what's heard over the last 2 s or so.
                    b.heard += 1;
                    b.floor += (power - b.floor) / b.heard.min(FLOOR_CHUNKS) as f32;
                    if !onset {
                        continue;
                    }
                    b.onset.reset();
                    // How loud its start was (too little for a `Level`).
                    let start: Vec<f32> = b.pre.iter().rev().take(CHUNK * ONSET_CHUNKS as usize).copied().collect();
                    let loud = near::db(near::power(&start));
                    let above = loud - near::db(floor);
                    if std::env::var_os("FSC_TRACE_BARGE").is_some() {
                        eprintln!("TRACE barge onset {above:.1} dB above the floor ({} chunks)", b.heard);
                    }
                    if b.heard < FLOOR_CHUNKS / 4 || above < BARGE_ABOVE_FLOOR {
                        continue;
                    }
                    let now = Instant::now();
                    // Just let one by, or this one is no louder than someone
                    // else who was.
                    if b.hush.is_some_and(|t| now < t) || b.not_above.is_some_and(|(db, t)| now < t && loud < db + BARGE_LOUDER) {
                        continue;
                    }
                    // Much quieter than the user: someone else (a TV), or
                    // what's left of our own voice.
                    if self.cfg.ignore_quieter_by > 0.0
                        && let Some(quieter) = self.user.above_db(loud)
                        && quieter > self.cfg.ignore_quieter_by
                    {
                        continue;
                    }
                    let mut level = Level::default();
                    level.add_all(&start);
                    let Some(s) = self.speaking.as_ref() else { continue };
                    let cut = s.playing_at(now).map(str::to_string);
                    s.player.pause(true);
                    self.paused = Some(now);
                    self.paused_from.get_or_insert(now);
                    let b = &mut self.barge;
                    b.over = Some(Over {
                        since: now,
                        pre: b.pre.len().saturating_sub(CHUNK * ONSET_CHUNKS as usize),
                        audio: b.pre.drain(..).collect(),
                        talked: CHUNK * ONSET_CHUNKS as usize,
                        gap: 0,
                        level,
                        cut,
                        check: None,
                        short: false,
                    });
                }
            }
        }
        let Some(o) = self.barge.over.as_mut() else { return false };
        match &o.check {
            None if o.since.elapsed() > BARGE_MAX => {
                eprintln!("fsc: talked over the reply, but couldn't tell in time what it was; carrying on");
                return self.barge_resume(Passed::Brief);
            }
            // Slow to hear: someone who went on talking is taken at their word.
            Some((_, _, asked)) if asked.elapsed() > BARGE_CHECK_MAX => {
                let secs = o.talked as f32 / MIC_RATE as f32;
                if o.short {
                    eprintln!("fsc: talked over the reply ({secs:.1}s), but couldn't tell in time what it was; carrying on");
                    return self.barge_resume(Passed::Brief);
                }
                eprintln!("fsc: the user talked over the reply ({secs:.1}s of speech; not heard in time): stopped it to listen");
                return self.barge_in(true);
            }
            _ => {}
        }
        if o.check.is_none() && (o.talked >= BARGE_GOING_ON || o.gap >= BARGE_ENDED) {
            let Some(stt) = self.stt.clone() else { return self.barge_resume(Passed::Brief) };
            o.short = o.talked < BARGE_GOING_ON;
            let (tx, rx) = mpsc::channel();
            let wanted = Wanted::default();
            let stop = wanted.stop();
            let (audio, pre) = (o.audio.clone(), o.pre);
            let known = self.known.clone().filter(|_| self.cfg.only_my_voice != OnlyMyVoice::Off);
            // Leaning it toward commands and nods hears a lone word better,
            // but makes noise a "yeah": not while that would answer a question.
            let how = if self.asking { Listen::Said } else { Listen::Over };
            let run = move || {
                let text = stt.hear(how, &audio, &stop).unwrap_or_default();
                // Whose voice: from its onset, without what was before.
                let voice = known.and_then(|k| k.like(&audio[pre.min(audio.len())..]));
                let _ = tx.send((text, voice));
            };
            if std::thread::Builder::new().name("fsc-barge".into()).spawn(run).is_err() {
                return self.barge_resume(Passed::Brief);
            }
            o.check = Some((rx, wanted, Instant::now()));
        }
        let Some((rx, _, _)) = o.check.as_ref() else { return false };
        let (text, voice) = match rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => return self.barge_resume(Passed::Brief),
        };
        let secs = o.talked as f32 / MIC_RATE as f32;
        let spoken: Vec<&str> = match self.speaking.as_ref() {
            // What it was saying then, and just before.
            Some(s) => s.said.iter().filter(|(from, _)| *from <= o.since + ECHO_GUARD).rev().take(2).map(|(_, t)| t.as_str()).collect(),
            None => Vec::new(),
        };
        let language = self.stt.as_ref().map(|s| s.language()).unwrap_or_default();
        let not_them = |why: String| Err((why, Passed::NotTheUser));
        let brief = |why: String| Err((why, Passed::Brief));
        let command = commands::heard(&text, &language).filter(|_| self.cfg.commands);
        // Every way the commands have of saying it ("Ruhe!", "okay, stop please").
        let stop = says_stop(&text, &language) || command == Some(SpokenCommand::Stop);
        let verdict = if voice.is_some_and(|v| v < speaker::SAME) {
            not_them(format!("a voice that isn't the user's ({:.2} like theirs)", voice.unwrap_or_default()))
        } else if words_of(&text).is_empty() && !text.chars().any(char::is_alphanumeric) {
            not_them("no words in it".to_string())
        } else if sounds_like_ours(&text, &spoken) {
            not_them("our own voice coming back".to_string())
        } else if !self.asking && command.is_none() && sounds_like_ours(&text, &[stt::OVER_PROMPT]) {
            // Whisper can make noise into its prompt (a command made of its
            // words, "say that again", is one).
            not_them(format!("the prompt echoed back, {:?}", first_words(&text, 4)))
        } else if self.asking {
            Ok(()) // a "yes" or "no" to the question being asked
        } else if let Some(c) = command.filter(|c| *c != SpokenCommand::Stop) {
            eprintln!("fsc: heard {c:?} over the reply");
            return self.barge_command(c);
        } else if !self.cfg.interrupt {
            // Only listening for "go on", as it was held.
            brief(format!("not a command, {:?}", first_words(&text, 4)))
        } else if !stop && just_a_nod(&text, &language) && o.talked < 2 * BARGE_GOING_ON {
            brief(format!("a nod, {:?}", first_words(&text, 4)))
        } else if o.short && !stop && word_count(&text, &language) < BARGE_SHORT_WORDS {
            // A nod: what it was is in the log, as for a dropped wake phrase.
            brief(format!("a short {:?}", first_words(&text, 4)))
        } else {
            Ok(())
        };
        // Just "stop": that isn't a question, so it's left out (but it is
        // the answer to one).
        let keep = self.asking || !(only_stop(&text, &language) || command == Some(SpokenCommand::Stop));
        match verdict {
            Ok(()) => {
                eprintln!("fsc: the user talked over the reply ({secs:.1}s of speech): stopped it to listen");
                self.barge_in(keep)
            }
            Err((why, passed)) => {
                eprintln!("fsc: talked over the reply ({secs:.1}s), but it was {why}: carrying on");
                if passed == Passed::NotTheUser {
                    let db = self.barge.over.as_ref().and_then(|o| o.level.db());
                    self.barge.not_above = db.map(|db| (db, Instant::now() + BARGE_NOT_ABOVE));
                }
                self.barge_resume(passed)
            }
        }
    }

    /// A command said over our speech.
    fn barge_command(&mut self, c: SpokenCommand) -> bool {
        match c {
            // Carry on, sounding different (the UI says how).
            SpokenCommand::Louder | SpokenCommand::Quieter | SpokenCommand::Faster | SpokenCommand::Slower => {
                (self.emit)(AudioEvent::Command(c));
                self.barge_resume(Passed::Brief)
            }
            SpokenCommand::Pause => {
                self.barge.over = None;
                self.hold();
                (self.emit)(AudioEvent::Command(c));
                false
            }
            // "Go on" with nothing held is a nod.
            SpokenCommand::Resume => {
                if self.held_since.take().is_some() {
                    (self.emit)(AudioEvent::Command(c));
                }
                self.barge_resume(Passed::Brief)
            }
            // Left paused: the UI stops it (or, if not, it carries on).
            _ => {
                self.barge.over = None;
                self.held_since = None;
                (self.emit)(AudioEvent::Command(c));
                false
            }
        }
    }

    /// Hold our speech where it is for the user ("wait").
    fn hold(&mut self) {
        // Not started yet, it's held before it does.
        let Some(s) = self.speaking.as_ref().filter(|s| s.active || s.more()) else { return };
        let now = Instant::now();
        s.player.pause(true);
        self.paused.get_or_insert(now);
        self.paused_from.get_or_insert(now);
        self.held_since = Some(now);
    }

    /// It wasn't the user interrupting: our speech carries on, and for a
    /// moment no other voice pauses it.
    fn barge_resume(&mut self, passed: Passed) -> bool {
        self.barge.over = None;
        let hush = if passed == Passed::Brief { BARGE_HUSH.0 } else { BARGE_HUSH.1 };
        self.barge.hush = Some(Instant::now() + hush);
        self.resume();
        false
    }

    /// The user interrupted: stop speaking, and listen to them, starting
    /// with what they've said so far (with `keep`).
    fn barge_in(&mut self, keep: bool) -> bool {
        let Some(o) = self.barge.over.take() else { return false };
        (self.emit)(AudioEvent::Interrupted { cut: o.cut });
        self.stop_speaking();
        let Some(h) = self.held.take() else { return true };
        if self.listening.is_some() {
            self.held = Some(h);
            return true;
        }
        self.user.follow(o.level);
        let early = if keep { o.audio } else { Vec::new() };
        self.begin_listening(h.mic, true, early, true, false);
        true
    }

    /// Make sure an output stream is open (idle until speech is queued).
    fn open_player(&mut self) {
        let Some(tts) = self.tts.as_ref() else { return };
        if self.speaking.is_some() {
            return;
        }
        match Player::open(tts.sample_rate()) {
            Ok(player) => {
                player.set_keep_alive(self.conversation);
                player.set_gain(self.cfg.volume);
                self.speaking = Some(Speaking::new(player))
            }
            Err(e) => (self.emit)(AudioEvent::Error(format!("audio output: {e:#}"))),
        }
    }

    fn queue_speech(&mut self, text: String) {
        if self.tts.is_some() && !text.trim().is_empty() {
            self.open_player();
            if let Some(s) = self.speaking.as_mut() {
                s.idle_since = None;
                s.asked.get_or_insert_with(Instant::now);
                s.queue.push_back(text);
                return;
            }
        }
        // Couldn't take it (no voice, no output, nothing to say). Still
        // answer, so the UI isn't left waiting for speech that never comes.
        if !self.speaking.as_ref().is_some_and(|s| s.active || s.more()) {
            (self.emit)(AudioEvent::SpeakingDone);
        }
    }

    fn step_speak(&mut self) {
        let Some(s) = self.speaking.as_mut() else { return };
        s.player.revive_if_dead();
        if let Some(voice) = &self.tts {
            while s.making && let Some(made) = voice.made() {
                match made {
                    Made::Part(pcm) => {
                        if std::mem::take(&mut s.mentions) {
                            self.said_phrase.retain(|t| t.elapsed() < OWN_VOICE_WINDOW);
                            self.said_phrase.push(Instant::now() + Duration::from_secs_f32(s.player.queued_secs()));
                        }
                        s.player.enqueue(&pcm);
                        s.idle_since = None;
                        if let Some(t) = s.dry_since.take() {
                            s.dry = (s.dry.0 + 1, s.dry.1 + t.elapsed());
                        }
                        if !s.active {
                            s.active = true;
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
                stt.speech_first(s.making && left < SPEECH_LOW);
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
            s.active = false;
            s.asked = None;
            s.dry = Default::default();
            s.idle_since = Some(Instant::now());
            (self.emit)(AudioEvent::SpeakingDone);
        }
        // Release the output device after a few idle seconds (never mid-conversation).
        if !self.conversation
            && s.idle_since.is_some_and(|t| t.elapsed() > Duration::from_secs(3))
            && !s.more()
        {
            self.speaking = None;
        }
    }

    fn stop_speaking(&mut self) {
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
            self.paused = None;
            self.paused_from = None;
            self.held_since = None;
            self.barge.over = None;
            s.echo = Default::default();
            // Cut off before it got to the wake phrase.
            self.said_phrase.retain(|t| *t <= Instant::now());
            if s.active {
                s.active = false;
                s.idle_since = Some(Instant::now());
                (self.emit)(AudioEvent::SpeakingDone);
            }
        }
    }

    fn step_spectrum(&mut self) {
        if self.last_spectrum.elapsed() < SPECTRUM_EVERY {
            return;
        }
        let spotted = self.watching.as_ref().filter(|_| self.spotted).and_then(|w| w.det.heard_audio());
        let bands = if let Some(l) = &self.listening {
            Some(self.analyzer.analyze(&l.pcm[l.pcm.len().saturating_sub(1024)..], MIC_RATE))
        } else if let Some(l) = self.learning.as_ref().filter(|l| l.recent.len() >= 1024) {
            let recent: Vec<f32> = l.recent.iter().skip(l.recent.len() - 1024).copied().collect();
            Some(self.analyzer.analyze(&recent, MIC_RATE))
        } else if let Some(pcm) = spotted {
            Some(self.analyzer.analyze(&pcm[pcm.len().saturating_sub(1024)..], MIC_RATE))
        } else if let Some(s) = self.speaking.as_ref().filter(|s| s.active) {
            Some(self.analyzer.analyze(&s.player.recent(), s.player.rate))
        } else {
            None
        };
        if let Some(b) = bands {
            self.last_spectrum = Instant::now();
            (self.emit)(AudioEvent::Spectrum(b));
        }
    }
}

/// `fscd --self-test`: speak a sentence with Piper, transcribe it back with
/// whisper, and report timings. Exercises the models, espeak-ng data and
/// the GPU without touching the microphone or speakers.
pub fn self_test(cfg: &VoiceConfig) -> anyhow::Result<()> {
    use anyhow::Context;
    let missing = models::missing(cfg);
    if !missing.is_empty() {
        anyhow::bail!("missing models (run `fsc fetch-models`): {}", missing.iter().map(|m| m.label).collect::<Vec<_>>().join(", "));
    }
    let env = ort::init().with_name("fsc-selftest").build()?;

    let t = Instant::now();
    let mut vad = Vad::load(&env, &models::vad_path())?;
    println!("vad      loaded in {:.2}s", t.elapsed().as_secs_f32());

    let t = Instant::now();
    let voice = cfg.voice();
    let mut tts = Tts::load(&env, &models::piper_path(&voice), &models::piper_config_path(&voice), cfg.speech_rate)?;
    println!("piper    loaded in {:.2}s", t.elapsed().as_secs_f32());

    let t = Instant::now();
    let stt = Stt::load(&models::speech_models(cfg), &cfg.spoken().whisper, cfg.gpu, &cfg.wake_phrase)?;
    println!("whisper  loaded in {:.2}s (gpu: {})", t.elapsed().as_secs_f32(), cfg.gpu);
    if let Some(f) = &stt.cpu_fallback {
        println!("whisper  on the CPU: using the smaller {f}");
    }

    let sentence = "Fishsticks and custard. What is the weather like in London today?";
    let t = Instant::now();
    let pcm = tts.synth(sentence).context("synthesis")?;
    let secs = pcm.len() as f32 / tts.sample_rate() as f32;
    println!("piper    {secs:.1}s of speech in {:.2}s", t.elapsed().as_secs_f32());

    // Visualiser check: walk the speech in 33 ms hops like playback does.
    let mut an = Analyzer::default();
    let hop = tts.sample_rate() as usize / 30;
    let (mut sum, mut sat, mut n) = (0.0f32, 0usize, 0usize);
    for end in (1024..pcm.len()).step_by(hop) {
        for v in an.analyze(&pcm[..end], tts.sample_rate()) {
            sum += v;
            sat += (v >= 0.99) as usize;
            n += 1;
        }
    }
    println!(
        "spectrum mean level {:.2}, {:.1}% of bands pinned at the top (want ~0.3-0.5, <5%)",
        sum / n.max(1) as f32,
        100.0 * sat as f32 / n.max(1) as f32
    );

    // Resample to 16 kHz for VAD + whisper.
    let mut rs = io::Resampler::new(tts.sample_rate(), MIC_RATE);
    let mut pcm16 = Vec::new();
    rs.push(&pcm, &mut pcm16);

    let speechy = pcm16.as_chunks::<CHUNK>().0.iter().filter(|c| vad.prob(c.as_slice()).unwrap_or(0.0) >= VAD_ON).count();
    println!("vad      {speechy} of {} chunks flagged as speech", pcm16.len() / CHUNK);

    let t = Instant::now();
    let text = stt.transcribe(&pcm16)?;
    println!("whisper  transcribed in {:.2}s", t.elapsed().as_secs_f32());
    println!("said:    {sentence}");
    println!("heard:   {text}");

    // Wake phrase: a hit with a command, a bare hit, and two decoys.
    for line in [
        "Fishsticks and custard, what time is it?",
        "Fishsticks and custard.",
        "I had fish and chips for dinner.",
        "The fish sticks were good with custard.",
    ] {
        let pcm = tts.synth(line)?;
        let mut rs = io::Resampler::new(tts.sample_rate(), MIC_RATE);
        // With the moment before and the pause after, as the mic has it.
        let mut pcm16 = vec![0.0; PREROLL];
        rs.push(&pcm, &mut pcm16);
        pcm16.extend(vec![0.0; cfg.end_silence_ms as usize * MIC_RATE as usize / 1000]);
        let t = Instant::now();
        let heard = stt.transcribe_wake(&pcm16)?;
        let verdict = match wake::match_wake(&heard, &cfg.wake_phrase) {
            Some(rest) if rest.is_empty() => "WAKE".to_string(),
            Some(rest) => format!("WAKE + command {rest:?}"),
            None => "no wake".to_string(),
        };
        println!("wake     {:.2}s  {heard:?} -> {verdict}", t.elapsed().as_secs_f32());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ONNX Runtime is set up once per process, so the tests share it.
    pub(crate) fn test_env() -> &'static ort::environment::Environment {
        static ENV: std::sync::OnceLock<ort::environment::Environment> = std::sync::OnceLock::new();
        ENV.get_or_init(|| ort::init().with_name("fsc-test").build().unwrap())
    }

    /// The usual settings, or with `FSC_TEST_MODEL=small-q8_0` that model
    /// alone, on the CPU: as a PC without a fast GPU hears.
    fn test_cfg() -> VoiceConfig {
        match std::env::var("FSC_TEST_MODEL") {
            Ok(model) => VoiceConfig { whisper_model: model, gpu: false, wake_model: "".into(), cpu_model: "".into(), slow_cpu_model: "".into(), ..Default::default() },
            Err(_) => VoiceConfig::default(),
        }
    }

    /// Each language's voice says a few things; whisper, set to that
    /// language, must hear them back, and the answers must read right. Then
    /// the English wake phrase with a German question. Downloads the voices.
    /// `cargo test -p fsc-audio --release -- --ignored --nocapture languages_`
    #[test]
    #[ignore]
    fn languages_round_trip() {
        use fsc_core::lang;
        use fsc_core::permission::{Answer, parse_answer};
        let env = test_env();
        let base = VoiceConfig::default();
        let only = models::SpeechModels { main: models::whisper_path(&base), wake: None, cpu: None, slow: None };
        let stt = Arc::new(Stt::load(&only, "en", base.gpu, &base.wake_phrase).unwrap());
        let fetch = |voice: &str| {
            for m in models::voice_files(voice) {
                if !m.path.exists() {
                    models::download(&m, |_, _| {}).unwrap_or_else(|e| panic!("{voice}: {e:#}"));
                }
            }
        };
        let say = |tts: &mut Tts, text: &str| {
            let pcm = tts.synth(text).unwrap();
            let mut rs = io::Resampler::new(tts.sample_rate(), MIC_RATE);
            let mut out = Vec::new();
            rs.push(&pcm, &mut out);
            out
        };
        let only: Option<String> = std::env::var("FSC_TEST_LANGS").ok();
        let mut failures: Vec<String> = Vec::new();
        for l in &lang::LANGUAGES {
            if only.as_ref().is_some_and(|o| !o.split(',').any(|c| c == l.code)) {
                continue;
            }
            let voice = l.voice(if l.code == "pt" { "PT" } else { "" });
            fetch(voice);
            let mut tts = Tts::load(env, &models::piper_path(voice), &models::piper_config_path(voice), 1.0).unwrap();
            stt.set_language(l.code);
            let heard = |tts: &mut Tts, text: &str| stt.transcribe(&say(tts, text)).unwrap();
            let sample = heard(&mut tts, l.phrases.sample);
            let yes = heard(&mut tts, &format!("{}.", l.answers.consent[0]));
            let always = heard(&mut tts, &format!("{}, {}.", l.answers.consent[0], l.answers.always.last().unwrap()));
            let no = heard(&mut tts, &format!("{}.", l.answers.deny[0]));
            let q = heard(&mut tts, &l.question(lang::AskKind::Command, ""));
            eprintln!("{} {voice}\n  sample {sample:?}\n  yes {yes:?} always {always:?} no {no:?}\n  question {q:?}", l.code);
            // One synthetic word is a harsh test (Piper varies each take, and
            // whisper invents things for very short clips), so a miss is
            // reported, not failed: the question is asked again in real use.
            for (what, text, want) in [("yes", &yes, Answer::Once), ("always", &always, Answer::Always), ("no", &no, Answer::Deny)] {
                let got = parse_answer(text, l);
                if got != Some(want) {
                    eprintln!("  WEAK {what}: heard {text:?} -> {got:?}");
                }
            }
        }
        // The English wake phrase, then German, heard as German.
        if only.as_ref().is_none_or(|o| o.contains("wake")) {
            let de = lang::find("de").unwrap();
            fetch(de.voice(""));
            let mut alan = Tts::load(env, &models::piper_path("en_GB-alan-medium"), &models::piper_config_path("en_GB-alan-medium"), 1.0).unwrap();
            let mut thorsten = Tts::load(env, &models::piper_path(de.voice("")), &models::piper_config_path(de.voice("")), 1.0).unwrap();
            stt.set_language("de");
            let mut cfg = base.clone();
            cfg.language = "de".into();
            let mut audio = say(&mut alan, "Fishsticks and custard,");
            audio.extend(say(&mut thorsten, "wie spät ist es?"));
            audio.extend(vec![0.0f32; MIC_RATE as usize * 2]);
            let mut vad = Vad::load(env, &models::vad_path()).unwrap();
            let mut det = WakeDetector::default();
            let mut hit = None;
            for c in audio.chunks(MIC_RATE as usize / 50) {
                std::thread::sleep(Duration::from_millis(20));
                if let Some(h) = detect_wake(&mut det, c, &mut vad, &stt, &cfg, cfg.ignore_quieter_by, None) {
                    hit = Some(h);
                    break;
                }
            }
            let t = Instant::now();
            while hit.is_none() && t.elapsed() < Duration::from_secs(20) && !det.jobs.is_empty() {
                std::thread::sleep(Duration::from_millis(20));
                hit = det.poll(&cfg.wake_phrase, "de");
            }
            eprintln!("wake (de): {hit:?}");
            if hit.is_none() {
                failures.push("the English wake phrase wasn't heard with language de".into());
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// The CPU's models going through only the part of whisper's window the
    /// speech needs (`stt::window`) hear as well as with all of it: words
    /// wrong against what was said, and nothing said twice. Downloads the
    /// voices and models. `FSC_CPU_CODE=<packaging/cpu-code's output> cargo
    /// test -p fsc-audio --release -- --ignored --nocapture short_window`
    #[test]
    #[ignore]
    fn short_window_hears_as_well() {
        use fsc_core::lang;
        let env = test_env();
        let words = |s: &str| -> Vec<String> {
            s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect()
        };
        // Words added, missing or changed.
        let wrong = |said: &[String], heard: &[String]| {
            let mut row: Vec<usize> = (0..=heard.len()).collect();
            for (i, a) in said.iter().enumerate() {
                let mut last = std::mem::replace(&mut row[0], i + 1);
                for (j, b) in heard.iter().enumerate() {
                    let next = (last + (a != b) as usize).min(row[j] + 1).min(row[j + 1] + 1);
                    last = std::mem::replace(&mut row[j + 1], next);
                }
            }
            row[heard.len()]
        };
        let fetch = |m: &models::ModelFile| {
            if !m.path.exists() {
                models::download(m, |_, _| {}).unwrap_or_else(|e| panic!("{}: {e:#}", m.label));
            }
        };
        const ENGLISH: &[&str] = &[
            "Yes.",
            "No, don't.",
            "Stop.",
            "What time is it?",
            "Set a timer for ten minutes.",
            "Remind me to call my mother at six tomorrow evening.",
            "What's the difference between a fish finger and a fish stick?",
            "Open my email, find the one from the landlord, and tell me what it says about the parking space.",
            "I was thinking about the holiday, and I can't decide between the coast and the mountains. Which would be cheaper in March, \
             and is there a train that goes most of the way, so that we don't need to hire a car?",
        ];
        // Piper varies each take.
        const TAKES: usize = 4;
        let windows = [None, Some(stt::LEAST_WINDOW), Some(640), Some(768), Some(1024)];
        let mut totals = Vec::new();
        for model in ["small-q8_0", "base-q8_0"] {
            let cfg = VoiceConfig { whisper_model: model.into(), wake_model: "".into(), cpu_model: "".into(), slow_cpu_model: "".into(), ..Default::default() };
            models::required(&cfg).iter().for_each(fetch);
            let mut stt = Stt::load(&models::speech_models(&cfg), "en", false, &cfg.wake_phrase).unwrap();
            // Of clips under two seconds, and of the rest.
            let (mut errors, mut count, mut time) = ([[0usize; 2]; 5], [0usize; 2], [0f32; 5]);
            for code in ["en", "de", "fr", "es"] {
                let l = lang::LANGUAGES.iter().find(|l| l.code == code).unwrap();
                models::voice_files(l.voice("")).iter().for_each(fetch);
                let mut tts = Tts::load(env, &models::piper_path(l.voice("")), &models::piper_config_path(l.voice("")), 1.0).unwrap();
                stt.set_language(code);
                let mut lines = vec![l.phrases.sample.to_string(), l.question(lang::AskKind::Command, "")];
                lines.push(format!("{}, {}.", l.answers.consent[0], l.answers.always.last().unwrap()));
                if code == "en" {
                    lines.extend(ENGLISH.iter().map(|s| s.to_string()));
                }
                for line in lines.iter().flat_map(|l| std::iter::repeat_n(l, TAKES)) {
                    let pcm = tts.synth(line).unwrap();
                    let mut rs = io::Resampler::new(tts.sample_rate(), MIC_RATE);
                    // With the moment before and the pause after, as the mic has it.
                    let mut audio = vec![0.0; PREROLL];
                    rs.push(&pcm, &mut audio);
                    audio.extend(vec![0.0; MIC_RATE as usize / 2]);
                    let long = (pcm.len() > tts.sample_rate() as usize * 2) as usize;
                    count[long] += words(line).len();
                    for (i, least) in windows.into_iter().enumerate() {
                        stt.set_short_window(least);
                        let t = Instant::now();
                        let heard = stt.transcribe(&audio).unwrap();
                        time[i] += t.elapsed().as_secs_f32();
                        let n = wrong(&words(line), &words(&heard));
                        errors[i][long] += n;
                        if std::env::var_os("FSC_PROBE_ALL").is_some() && n > 0 {
                            eprintln!("  {model} {code} {least:?}: {line:?} -> {heard:?}");
                        }
                    }
                }
            }
            for (i, least) in windows.iter().enumerate() {
                let [short, long] = errors[i];
                eprintln!("{model} {least:?}: wrong in short clips {short} of {}, in long ones {long} of {}, {:.1}s", count[0], count[1], time[i]);
            }
            totals.push((model, count, errors));
        }
        for (model, count, errors) in totals {
            let sum = |e: [usize; 2]| e[0] + e[1];
            let (all, short) = (sum(errors[0]), sum(errors[1]));
            assert!(short <= all + sum(count) / 50, "{model}: {short} words wrong with a short window, {all} with all of it");
        }
    }

    /// Only the user's voice wakes it, once it's learned: Piper's ryan is the
    /// user, learned from reading a passage; kristin and alan (and ryan over
    #[test]
    fn talking_over_a_reply_is_read_right() {
        assert!(says_stop("Stop, stop.", "en"));
        assert!(says_stop("Hold on a second", "en"));
        assert!(says_stop("Nein.", "de"));
        assert!(!says_stop("Notably, yes", "en"));
        assert!(!says_stop("Okay.", "en"));
        assert!(just_a_nod("Mm-hm.", "en"));
        assert!(just_a_nod("M.M.H.M.", "en"));
        assert!(just_a_nod("Yeah, right.", "en"));
        assert!(!just_a_nod("Yeah, but what about Friday?", "en"));
        assert!(!just_a_nod("", "en"));
        let spoken = ["On Tuesday the plumber comes between two and four.", "So someone needs to be home."];
        assert!(sounds_like_ours("the plumber comes between two", &spoken));
        assert!(!sounds_like_ours("what about the plumber on Friday?", &spoken));
        assert!(!sounds_like_ours("plumber", &spoken));
        // There's a question in it, or only "stop".
        assert!(only_stop("Stop, stop, stop!", "en"));
        assert!(only_stop("No, wait.", "en"));
        assert!(only_stop("Oh, stop it.", "en"));
        assert!(!only_stop("Wait, what about Friday?", "en"));
        assert!(!only_stop("Okay.", "en"));
        // Chinese: no spaces, and 不 is in many words that aren't "no".
        assert!(says_stop("停！", "zh"));
        assert!(says_stop("别说了", "zh"));
        assert!(!says_stop("不错", "zh"));
        assert!(!says_stop("对不对？", "zh"));
        assert!(only_stop("停停停", "zh"));
        assert!(just_a_nod("对对对", "zh"));
        assert!(just_a_nod("不错。", "zh"));
        assert!(!just_a_nod("明天呢？", "zh"));
        assert!(word_count("明天呢？", "zh") >= BARGE_SHORT_WORDS);
    }

    /// Short words said over a reply: a "stop" must stop it, a nod mustn't.
    /// As heard in `step_barge`, with the silence either side it has there.
    /// `cargo test -p fsc-audio --release -- --ignored --nocapture short_words`
    #[test]
    #[ignore]
    fn short_words_over_speech() {
        let cfg = test_cfg();
        let env = test_env();
        let stt = Arc::new(Stt::load(&models::speech_models(&cfg), &cfg.spoken().whisper, cfg.gpu, &cfg.wake_phrase).unwrap());
        let stop = std::sync::atomic::AtomicBool::new(false);
        let (mut wrong, mut missed) = (Vec::new(), 0);
        for name in ["en_US-ryan-high", "en_US-kristin-medium", "en_GB-alan-medium", "en_GB-cori-high"] {
            let mut tts = match Tts::load(env, &models::piper_path(name), &models::piper_config_path(name), 1.0) {
                Ok(t) => t,
                Err(e) => {
                    println!("{name}: {e:#}");
                    continue;
                }
            };
            for (text, stops) in [
                ("Stop.", true), ("Stop!", true), ("Stop, stop.", true), ("Wait.", true), ("No.", true), ("Hold on.", true),
                ("Mm-hm.", false), ("Yeah.", false), ("Okay.", false), ("Right.", false), ("Uh-huh.", false), ("I see.", false),
            ] {
                let pcm = tts.synth(text).unwrap();
                let mut rs = io::Resampler::new(tts.sample_rate(), MIC_RATE);
                let mut audio = vec![0.0; PREROLL];
                rs.push(&pcm, &mut audio);
                audio.extend(std::iter::repeat_n(0.0, BARGE_ENDED));
                let said = stt.hear(Listen::Said, &audio, &stop).unwrap_or_default();
                let bare = stt.hear(Listen::Unprompted, &audio, &stop).unwrap_or_default();
                let (got, nod) = (says_stop(&said, "en"), just_a_nod(&said, "en"));
                println!("{name:22} {text:12} said {said:24?} bare {bare:24?} stop: {got} nod: {nod}");
                // A missed "stop" is a nuisance (Esc stops it); a nod that
                // stops the reply is worse.
                if got && !stops {
                    wrong.push(format!("{name} {text} -> {said:?}"));
                }
                missed += usize::from(stops && !got);
            }
        }
        println!("{missed} stops missed");
        assert!(wrong.is_empty(), "nods taken for a stop: {wrong:#?}");
    }

    /// Short commands said over a reply, heard with the usual prompt and with
    /// `Listen::Over`'s: how many are heard right, and whether nods or noise
    /// come out as commands. Needs Piper voices:
    /// `cargo test -p fsc-audio --release -- --ignored --nocapture commands_over`
    #[test]
    #[ignore]
    fn commands_over_speech() {
        let cfg = test_cfg();
        let env = test_env();
        let stt = Arc::new(Stt::load(&models::speech_models(&cfg), &cfg.spoken().whisper, cfg.gpu, &cfg.wake_phrase).unwrap());
        let stop = std::sync::atomic::AtomicBool::new(false);
        use commands::SpokenCommand as C;
        let words: &[(&str, Option<C>)] = &[
            ("Stop.", Some(C::Stop)), ("Wait.", Some(C::Pause)), ("Pause.", Some(C::Pause)), ("Hold on.", Some(C::Pause)),
            ("Go on.", Some(C::Resume)), ("Louder.", Some(C::Louder)), ("Quieter.", Some(C::Quieter)), ("Faster.", Some(C::Faster)),
            ("Slower.", Some(C::Slower)), ("Say that again.", Some(C::Repeat)), ("Goodbye.", Some(C::HangUp)),
            ("Mm-hm.", None), ("Yeah.", None), ("Okay.", None), ("Right.", None), ("I see.", None), ("Uh-huh.", None),
        ];
        let mut score = [(0, 0); 2]; // (right, false commands) for each prompt
        let mut seed = 1u32;
        let mut noise = |len: usize, level: f32| -> Vec<f32> {
            (0..len)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    (seed as f32 / u32::MAX as f32 - 0.5) * level
                })
                .collect()
        };
        let bursts: Vec<(String, Vec<f32>)> =
            [0.02, 0.1, 0.3].iter().map(|l| (format!("noise {l}"), noise(MIC_RATE as usize * 4 / 10, *l))).collect();
        for name in ["en_US-ryan-high", "en_US-kristin-medium", "en_GB-alan-medium", "en_GB-cori-high"] {
            let Ok(mut tts) = Tts::load(env, &models::piper_path(name), &models::piper_config_path(name), 1.0) else { continue };
            let mut cases: Vec<(String, Option<C>, Vec<f32>)> = Vec::new();
            for (text, c) in words {
                let pcm = tts.synth(text).unwrap();
                let mut rs = io::Resampler::new(tts.sample_rate(), MIC_RATE);
                let mut audio = vec![0.0; PREROLL];
                rs.push(&pcm, &mut audio);
                cases.push((text.to_string(), *c, audio));
            }
            if name == "en_US-ryan-high" {
                cases.extend(bursts.iter().map(|(t, a)| (t.clone(), None, [vec![0.0; PREROLL], a.clone()].concat())));
            }
            for (text, want, mut audio) in cases {
                audio.extend(std::iter::repeat_n(0.0, BARGE_ENDED));
                let mut line = format!("{name:22} {text:16}");
                for (i, how) in [Listen::Said, Listen::Over].into_iter().enumerate() {
                    let said = stt.hear(how, &audio, &stop).unwrap_or_default();
                    let got = commands::heard(&said, "en");
                    score[i].0 += usize::from(got == want);
                    score[i].1 += usize::from(want.is_none() && got.is_some());
                    line += &format!(" | {said:20?} {got:?}");
                }
                println!("{line}");
            }
        }
        println!("usual prompt: {} right, {} false commands", score[0].0, score[0].1);
        println!("over prompt:  {} right, {} false commands", score[1].0, score[1].1);
    }

    /// kristin talking 10 dB quieter) say the phrase too. Needs those voices
    /// and the speaker model:
    /// `cargo test -p fsc-audio --release -- --ignored --nocapture only_my_voice`
    #[test]
    #[ignore]
    fn only_my_voice_wakes_it() {
        let cfg = test_cfg();
        let env = test_env();
        let mut vad = Vad::load(env, &models::vad_path()).unwrap();
        let stt = Arc::new(Stt::load(&models::speech_models(&cfg), &cfg.spoken().whisper, cfg.gpu, &cfg.wake_phrase).unwrap());
        let voice = |name: &str| Tts::load(env, &models::piper_path(name), &models::piper_config_path(name), 1.0).unwrap();
        let (mut user, mut kristin, mut alan) = (voice("en_US-ryan-high"), voice("en_US-kristin-medium"), voice("en_GB-alan-medium"));
        let say = |tts: &mut Tts, text: &str| {
            let pcm = tts.synth(text).unwrap();
            let mut rs = io::Resampler::new(tts.sample_rate(), MIC_RATE);
            let mut out = Vec::new();
            rs.push(&pcm, &mut out);
            out
        };
        let passage = say(
            &mut user,
            "Every morning I make a cup of tea and look out of the window. Some days the garden is full of birds, and some \
             days it rains so hard that I can barely see the fence. I like to plan the day before anyone else is awake: what \
             to cook, who to call, and which jobs can wait until tomorrow. When the kettle clicks off, the house starts to \
             wake up too. On Sundays we walk down to the river and feed the ducks.",
        );
        let speaker = Arc::new(std::sync::Mutex::new(speaker::Speaker::load(env, &models::speaker_path()).unwrap()));
        let print = speaker::learn(&mut speaker.lock().unwrap(), &passage).unwrap();
        let known = Arc::new(speaker::Known { speaker, print });
        let silence = vec![0.0f32; MIC_RATE as usize * 2];
        let run = |vad: &mut Vad, audio: &[f32]| {
            vad.reset();
            let mut det = WakeDetector::default();
            let mut spotted = false;
            let t = Instant::now();
            for c in audio.chunks(MIC_RATE as usize / 50) {
                std::thread::sleep(Duration::from_millis(20));
                let hit = detect_wake(&mut det, c, vad, &stt, &cfg, cfg.ignore_quieter_by, Some(known.clone()));
                spotted |= det.take_news().spotted;
                if hit.is_some() {
                    return (hit, spotted);
                }
            }
            while t.elapsed() < Duration::from_secs(20) && !det.jobs.is_empty() {
                std::thread::sleep(Duration::from_millis(20));
                let hit = det.poll(&cfg.wake_phrase, "en");
                spotted |= det.take_news().spotted;
                if hit.is_some() {
                    return (hit, spotted);
                }
            }
            (None, spotted)
        };
        let phrase = "Fishsticks and custard, what time is it?";
        for (who, tts) in [("kristin", &mut kristin), ("alan", &mut alan)] {
            let mut a = say(tts, phrase);
            eprintln!("{who}: {:.2} like the user's", known.like(&a).unwrap());
            a.extend(&silence);
            let (hit, spotted) = run(&mut vad, &a);
            assert!(hit.is_none() && !spotted, "{who} woke it: {hit:?}, spotted {spotted}");
        }
        let mut a = say(&mut user, phrase);
        eprintln!("the user: {:.2}", known.like(&a).unwrap());
        a.extend(&silence);
        let (hit, spotted) = run(&mut vad, &a);
        assert!(hit.is_some() && spotted, "the user didn't wake it");
        // Over someone else talking, 10 dB quieter.
        let talk = say(&mut kristin, "and then we walked all the way down to the harbour to look at the boats, and the weather was lovely all day long");
        let mut b = say(&mut user, phrase);
        let p = |x: &[f32]| x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32;
        let gain = (p(&b) / p(&talk) / 10.0).sqrt();
        b.iter_mut().zip(talk.iter().cycle()).for_each(|(x, t)| *x += t * gain);
        eprintln!("the user over talk: {:.2}", known.like(&b).unwrap());
        b.extend(&silence);
        assert!(run(&mut vad, &b).0.is_some(), "the user over talk didn't wake it");
    }

    /// Speech from Piper through the wake detector, as the mic would deliver
    /// it. Needs the models: `cargo test -p fsc-audio --release -- --ignored wake_`.
    #[test]
    #[ignore]
    fn wake_detector_end_to_end() {
        let cfg = test_cfg();
        let env = test_env();
        let mut vad = Vad::load(env, &models::vad_path()).unwrap();
        let voice = cfg.voice();
        let mut tts = Tts::load(env, &models::piper_path(&voice), &models::piper_config_path(&voice), 1.0).unwrap();
        let stt = Arc::new(Stt::load(&models::speech_models(&cfg), &cfg.spoken().whisper, cfg.gpu, &cfg.wake_phrase).unwrap());
        let say = |tts: &mut Tts, text: &str| {
            let pcm = tts.synth(text).unwrap();
            let mut rs = io::Resampler::new(tts.sample_rate(), MIC_RATE);
            let mut out = Vec::new();
            rs.push(&pcm, &mut out);
            out
        };
        let silence = vec![0.0f32; MIC_RATE as usize * 2];
        let run = |vad: &mut Vad, audio: &[f32]| {
            vad.reset();
            let mut det = WakeDetector::default();
            let t = Instant::now();
            // In real time, as a mic delivers it, so transcriptions keep pace.
            let news = |det: &mut WakeDetector| {
                let n = det.take_news();
                if n != WakeNews::default() {
                    eprintln!("  {:.2}s {n:?}", t.elapsed().as_secs_f32());
                }
            };
            for c in audio.chunks(MIC_RATE as usize / 50) {
                std::thread::sleep(Duration::from_millis(20));
                let hit = detect_wake(&mut det, c, vad, &stt, &cfg, cfg.ignore_quieter_by, None);
                news(&mut det);
                if hit.is_some() {
                    eprintln!("  {:.2}s wake", t.elapsed().as_secs_f32());
                    return hit;
                }
            }
            // Let the last transcriptions finish.
            while t.elapsed() < Duration::from_secs(20) && !det.jobs.is_empty() {
                std::thread::sleep(Duration::from_millis(20));
                let hit = det.poll(&cfg.wake_phrase, "en");
                news(&mut det);
                if hit.is_some() {
                    eprintln!("  {:.2}s wake", t.elapsed().as_secs_f32());
                    return hit;
                }
            }
            None
        };

        // A plain wake-up with a command.
        let mut a = say(&mut tts, "Fishsticks and custard, what time is it?");
        a.extend(&silence);
        let hit = run(&mut vad, &a).expect("plain wake");
        eprintln!("plain: {hit:?}");

        // The phrase said over other speech that never pauses (#7) and after
        // more than the early check's worth of it (#6).
        let mut b = say(
            &mut tts,
            "and then we walked all the way down to the harbour to look at the boats, and the weather was lovely, \
             Fishsticks and custard, what time is it?",
        );
        b.extend(&silence);
        let hit = run(&mut vad, &b).expect("wake after continuous speech");
        eprintln!("continuous: {hit:?}");

        // A slow start: the early check lands partway into the phrase (#6).
        let mut h = say(&mut tts, "Hey, um... so... hmm, okay.");
        h.extend(say(&mut tts, "Fishsticks and custard, what time is it?"));
        h.extend(&silence);
        let hit = run(&mut vad, &h).expect("wake after a hesitation");
        eprintln!("hesitation: {hit:?}");

        // No phrase: nothing.
        let mut c = say(&mut tts, "and then we walked all the way down to the harbour to look at the boats.");
        c.extend(&silence);
        assert!(run(&mut vad, &c).is_none());
    }

    /// The end-of-turn model through the wake detector, in real time: how
    /// soon a question ends after the voice stops, with and without it, and
    /// that pauses mid-sentence aren't taken for the end. Needs the models:
    /// `cargo test -p fsc-audio --release -- --ignored turn_ends`.
    #[test]
    #[ignore]
    fn turn_ends_when_they_sound_done() {
        let cfg = test_cfg();
        let env = test_env();
        let mut vad = Vad::load(env, &models::vad_path()).unwrap();
        let stt = Arc::new(Stt::load(&models::speech_models(&cfg), &cfg.spoken().whisper, cfg.gpu, &cfg.wake_phrase).unwrap());
        let model: turn::Shared = Arc::new(std::sync::Mutex::new(turn::Turn::load(env).unwrap()));
        let voices = std::env::var("FSC_TEST_VOICES").unwrap_or_else(|_| "en_GB-alan-medium,en_US-ryan-high,en_US-lessac-high".into());
        let quiet = |s: f32| vec![0.0f32; (s * MIC_RATE as f32) as usize];
        // What it heard after the phrase, and how long after the voice stopped.
        let run = |vad: &mut Vad, audio: &[f32], spoken: usize, turn: Option<turn::Shared>| -> (String, f32) {
            vad.reset();
            let mut det = WakeDetector { turn, ..WakeDetector::default() };
            let t = Instant::now();
            let mut finished = None;
            let mut fed = 0;
            for c in audio.chunks(MIC_RATE as usize / 50) {
                std::thread::sleep(Duration::from_millis(20));
                fed += c.len();
                let hit = detect_wake(&mut det, c, vad, &stt, &cfg, cfg.ignore_quieter_by, None);
                if det.take_news().finishing && finished.is_none() {
                    finished = Some(fed);
                }
                if let Some((_, rest)) = hit {
                    let at = finished.unwrap_or(fed);
                    return (rest, (at as f32 - spoken as f32) / MIC_RATE as f32);
                }
            }
            while t.elapsed() < Duration::from_secs(20) && !det.jobs.is_empty() {
                std::thread::sleep(Duration::from_millis(20));
                if let Some((_, rest)) = det.poll(&cfg.wake_phrase, "en") {
                    return (rest, (finished.unwrap_or(fed) as f32 - spoken as f32) / MIC_RATE as f32);
                }
            }
            (String::new(), f32::NAN)
        };
        let (mut sooner, mut was) = (Vec::new(), Vec::new());
        for voice in voices.split(',') {
            let mut tts = Tts::load(env, &models::piper_path(voice), &models::piper_config_path(voice), 1.0).unwrap();
            let say = |tts: &mut Tts, text: &str| {
                let pcm = tts.synth(text).unwrap();
                let mut rs = io::Resampler::new(tts.sample_rate(), MIC_RATE);
                let mut out = Vec::new();
                rs.push(&pcm, &mut out);
                // Piper's own quiet at the end isn't the user's pause.
                let end = out.iter().rposition(|v| v.abs() > 0.01).map_or(0, |i| i + 1);
                out.truncate(end);
                out
            };
            eprintln!("{voice}");
            for q in ["Fishsticks and custard, what time is it?", "Fishsticks and custard, how long should I boil an egg?"] {
                let mut a = say(&mut tts, q);
                let spoken = a.len();
                a.extend(quiet(3.0));
                let (with, t1) = run(&mut vad, &a, spoken, Some(model.clone()));
                let (without, t0) = run(&mut vad, &a, spoken, None);
                eprintln!("  {q:?}: ended {t1:.2}s after the voice ({t0:.2}s without): {with:?} / {without:?}");
                assert!(!with.trim().is_empty(), "{q}");
                sooner.push(t1);
                was.push(t0);
            }
            // A pause after a word that needs more: not the end.
            let mut a = say(&mut tts, "Fishsticks and custard, set a timer for");
            a.extend(quiet(1.2));
            a.extend(say(&mut tts, "ten minutes."));
            let spoken = a.len();
            a.extend(quiet(3.0));
            let (with, t1) = run(&mut vad, &a, spoken, Some(model.clone()));
            eprintln!("  timer for... ten minutes: {with:?} {t1:.2}s");
            assert!(with.to_lowercase().contains("ten") || with.contains("10"), "cut off: {with:?}");
            // Thinking longer than the usual pause.
            let mut a = say(&mut tts, "Fishsticks and custard, what's the weather going to be like, um,");
            a.extend(quiet(2.0));
            a.extend(say(&mut tts, "in Paris tomorrow?"));
            let spoken = a.len();
            a.extend(quiet(4.0));
            let (with, t1) = run(&mut vad, &a, spoken, Some(model.clone()));
            let (without, _) = run(&mut vad, &a, spoken, None);
            eprintln!("  weather, um... in Paris: {with:?} {t1:.2}s (without: {without:?})");
            if !with.contains("Paris") {
                eprintln!("  WEAK: cut off while thinking");
            }
        }
        let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
        eprintln!("questions ended {:.2}s after the voice on average ({:.2}s without)", mean(&sooner), mean(&was));
        assert!(mean(&sooner) < mean(&was) - 0.3);
    }

    #[test]
    fn live_text_leaves_out_the_phrase() {
        let phrase = "Fishsticks and custard";
        assert_eq!(after_phrase("Fishsticks and custard, what time is it?", phrase, "en"), "what time is it?");
        assert_eq!(after_phrase("Basics and custard tell me three.", phrase, "en"), "tell me three.");
        assert_eq!(after_phrase("Fish sticks and custard, tell me", phrase, "en"), "tell me");
        assert_eq!(after_phrase("Fish sticks in custody tell me", phrase, "en"), "custody tell me");
        assert_eq!(after_phrase("Basics and", phrase, "en"), "");
        assert_eq!(after_phrase("费士提克斯今天天气怎么样", phrase, "zh"), "费士提克斯今天天气怎么样");
    }

    /// A word that trails off after the pause began doesn't hold up the end,
    /// but what was transcribed before it is no use any more.
    #[test]
    fn a_soft_word_in_the_pause_counts() {
        let mut pause = Pause::default();
        (0..15).for_each(|_| pause.add(0.1, false));
        assert_eq!(pause, Pause { silence: 15 * CHUNK, quiet: 15 * CHUNK });
        // Once the phrase is heard, soft speech isn't taken for the user's.
        pause.add(0.4, false);
        assert_eq!(pause, Pause { silence: 16 * CHUNK, quiet: 0 });
        pause.add(0.1, false);
        assert_eq!(pause, Pause { silence: 17 * CHUNK, quiet: CHUNK });
        // Someone else, far off: not the user's word.
        pause.add(0.9, false);
        assert_eq!(pause, Pause { silence: 18 * CHUNK, quiet: 2 * CHUNK });
    }

    /// The recheck of a spot the whole transcript lost: the audio an early
    /// check first hears the phrase in, and a little after, is still heard
    /// as the phrase by the main model with no prompt at all. Piper varies
    /// each take, and whisper misspells one now and then, so it's how often
    /// that counts. Also once with `FSC_TEST_MODEL=small-q8_0`. (Needs
    /// PIPER_ESPEAKNG_DATA_DIRECTORY=/usr/share outside a package build.)
    #[test]
    #[ignore]
    fn the_phrase_is_heard_without_the_prompt() {
        const TAKES: usize = 6;
        let cfg = test_cfg();
        let env = test_env();
        let voice = cfg.voice();
        let mut tts = Tts::load(env, &models::piper_path(&voice), &models::piper_config_path(&voice), 1.0).unwrap();
        let stt = Stt::load(&models::speech_models(&cfg), &cfg.spoken().whisper, cfg.gpu, &cfg.wake_phrase).unwrap();
        let hit = |heard: &str| wake::match_wake_after(heard, &cfg.wake_phrase, wake::Lead::Fillers, "en").is_some();
        let (mut takes, mut spotted, mut unprompted) = (0, 0, 0);
        for text in [
            "Fishsticks and custard. For gaming, is there any disadvantage to using Windows 10?",
            "Fishsticks and custard, what's the weather like tomorrow?",
            "Hey fishsticks and custard, open my email.",
            "Okay, fishsticks and custard. Set a timer for ten minutes.",
            "Fishsticks and custard, how far away is the moon?",
            "Um, fishsticks and custard, play some music.",
            "Fishsticks and custard. Remind me to call my mother at six.",
            "Hey, fishsticks and custard. What does this error mean?",
        ] {
            for _ in 0..TAKES {
                takes += 1;
                // From before the speech, as the detector keeps it: cut right
                // at the first word, whisper takes the phrase for the end of
                // the prompt and leaves it out, one time in ten.
                let mut audio = vec![0.0; PREROLL];
                io::Resampler::new(tts.sample_rate(), MIC_RATE).push(&tts.synth(text).unwrap(), &mut audio);
                // The head an early check first hears the phrase in.
                let head = (0..4)
                    .map(|i| (EARLY_CHECK + i * RECHECK).min(audio.len()))
                    .find(|&len| hit(&stt.transcribe_wake(&audio[..len]).unwrap()));
                let Some(len) = head else {
                    eprintln!("  never spotted in {text:?}");
                    continue;
                };
                spotted += 1;
                let heard = stt.hear(Listen::Unprompted, &audio[..recheck_len(len, audio.len())], &Default::default()).unwrap();
                if hit(&heard) {
                    unprompted += 1;
                } else {
                    eprintln!("  not the phrase without the prompt: {heard:?}");
                }
            }
        }
        eprintln!("of {takes} takes, {spotted} spotted, {unprompted} of those heard without the prompt");
        assert!(spotted * 20 >= takes * 19, "spotted only {spotted} of {takes}");
        assert!(unprompted * 10 >= spotted * 8, "without the prompt, heard only {unprompted} of {spotted}");
    }

    /// How often saying the phrase wakes it, over many takes (Piper varies
    /// each): with the usual models, and by the CPU's with all of whisper's
    /// window and with less of it. Decided as `WakeDetector` does. `cargo
    /// test -p fsc-audio --release -- --ignored --nocapture wake_phrase_rate`
    #[test]
    #[ignore]
    fn wake_phrase_rate() {
        const TAKES: usize = 8;
        let env = test_env();
        let usual = VoiceConfig::default();
        let voice = usual.voice();
        let mut tts = Tts::load(env, &models::piper_path(&voice), &models::piper_config_path(&voice), 1.0).unwrap();
        let mut clips = Vec::new();
        for text in [
            "Fishsticks and custard.",
            "Fishsticks and custard, what time is it?",
            "Fishsticks and custard, what's the weather like tomorrow?",
            "Hey fishsticks and custard, open my email.",
            "Okay, fishsticks and custard. Set a timer for ten minutes.",
            "Um, fishsticks and custard, play some music.",
        ] {
            for _ in 0..TAKES {
                let pcm = tts.synth(text).unwrap();
                let mut rs = io::Resampler::new(tts.sample_rate(), MIC_RATE);
                let mut audio = vec![0.0; PREROLL];
                rs.push(&pcm, &mut audio);
                // The pause that ends it.
                audio.extend(vec![0.0; usual.end_silence_ms as usize * MIC_RATE as usize / 1000]);
                clips.push(audio);
            }
        }
        let rate = |name: &str, stt: &Stt| -> f32 {
            let hit = |heard: &str| wake::match_wake_after(heard, &usual.wake_phrase, wake::Lead::Fillers, "en").is_some();
            let (mut early, mut whole, mut woke, mut time) = (0, 0, 0, 0f32);
            for audio in &clips {
                let head = [EARLY_CHECK, EARLY_CHECK + RECHECK].map(|n| n.min(audio.len())).into_iter().find(|&n| {
                    let t = Instant::now();
                    let heard = stt.transcribe_wake(&audio[..n]).unwrap();
                    time = time.max(t.elapsed().as_secs_f32());
                    hit(&heard)
                });
                early += head.is_some() as usize;
                let all = stt.transcribe_wake(audio).unwrap();
                whole += hit(&all) as usize;
                let rescued = || {
                    head.is_some_and(|n| hit(&stt.hear(Listen::Unprompted, &audio[..recheck_len(n, audio.len())], &Default::default()).unwrap()))
                };
                if hit(&all) || rescued() {
                    woke += 1;
                } else {
                    eprintln!("  missed (early: {}): {all:?}", head.is_some());
                }
            }
            let n = clips.len();
            eprintln!("{name}: woke {woke}/{n}; spotted early {early}, in the whole {whole}; at most {time:.2}s");
            woke as f32 / n as f32
        };
        rate("usual models", &Stt::load(&models::speech_models(&usual), "en", true, &usual.wake_phrase).unwrap());
        for model in ["small-q8_0", "base-q8_0"] {
            let cfg = VoiceConfig { whisper_model: model.into(), wake_model: "".into(), cpu_model: "".into(), slow_cpu_model: "".into(), ..Default::default() };
            let mut stt = Stt::load(&models::speech_models(&cfg), "en", false, &cfg.wake_phrase).unwrap();
            for brief in [None, Some(768), Some(stt::LEAST_WINDOW)] {
                stt.set_short_window(brief);
                let rate = rate(&format!("{model} {brief:?}"), &stt);
                // base runs "Um," into the phrase, whatever the window.
                let least = if model.starts_with("base") { 0.7 } else { 0.9 };
                assert!(rate > least, "{model} {brief:?} misses the phrase too often");
            }
        }
    }

    /// What's heard of a wake-up begun early in the pause after it has the
    /// phrase as often as with all of the pause. Once with
    /// `FSC_TEST_MODEL=small-q8_0`, once with `base-q8_0`.
    #[test]
    #[ignore]
    fn a_short_pause_hears_the_phrase_as_well() {
        let (cfg, env) = (test_cfg(), test_env());
        let voice = cfg.voice();
        let mut tts = Tts::load(env, &models::piper_path(&voice), &models::piper_config_path(&voice), 1.0).unwrap();
        let mut stt = Stt::load(&models::speech_models(&cfg), "en", cfg.gpu, &cfg.wake_phrase).unwrap();
        stt.set_short_window(Some(stt::LEAST_WINDOW));
        let whole = cfg.end_silence_ms as usize * MIC_RATE as usize / 1000;
        let (mut hits, mut takes) = ([0; 2], 0);
        for text in [
            "Fishsticks and custard.",
            "Fishsticks and custard, what time is it?",
            "Hey fishsticks and custard, open my email.",
            "Okay, fishsticks and custard. Set a timer for ten minutes.",
        ] {
            for _ in 0..8 {
                let mut audio = vec![0.0; PREROLL];
                io::Resampler::new(tts.sample_rate(), MIC_RATE).push(&tts.synth(text).unwrap(), &mut audio);
                let speech = audio.len();
                audio.resize(speech + whole, 0.0);
                takes += 1;
                for (n, pause) in [whole, MIC_RATE as usize * 2 / 5].into_iter().enumerate() {
                    let heard = stt.transcribe_wake(&audio[..speech + pause]).unwrap();
                    if wake::match_wake_after(&heard, &cfg.wake_phrase, wake::Lead::Fillers, "en").is_some() {
                        hits[n] += 1;
                    } else {
                        eprintln!("  missed, {pause} samples of pause: {heard:?}");
                    }
                }
            }
        }
        eprintln!("all of the pause {}/{takes}, the start of it {}/{takes}", hits[0], hits[1]);
        assert!(hits[1] + 2 >= hits[0]);
    }

    /// How often the early wake check "hears" the phrase in short sounds that
    /// aren't it, per prompt. `cargo test -p fsc-audio --release -- --ignored
    /// false_wake_probe --nocapture`.
    #[test]
    #[ignore]
    fn false_wake_probe() {
        let cfg = test_cfg();
        let env = test_env();
        let voice = cfg.voice();
        let mut tts = Tts::load(env, &models::piper_path(&voice), &models::piper_config_path(&voice), 1.0).unwrap();
        let stt = Stt::load(&models::speech_models(&cfg), &cfg.spoken().whisper, cfg.gpu, &cfg.wake_phrase).unwrap();
        let say = |tts: &mut Tts, text: &str| {
            let pcm = tts.synth(text).unwrap();
            let mut rs = io::Resampler::new(tts.sample_rate(), MIC_RATE);
            let mut out = Vec::new();
            rs.push(&pcm, &mut out);
            out
        };
        let rate = MIC_RATE as usize;
        // A cheap repeatable noise source.
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut noise = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f32 / (1u64 << 53) as f32 * 2.0 - 1.0
        };
        let mut clips: Vec<(String, Vec<f32>)> = Vec::new();
        for text in [
            "Okay.", "Yes.", "No.", "Hmm.", "Uh huh.", "Thanks.", "What?", "Hey.", "Right.", "Oh no.", "Sure thing.",
            "Fish.", "Custard.", "Dinner.", "Hello there.", "Come here.", "Good dog.", "See you later.", "One moment.",
            "Let me think.", "I don't know.", "Oh, nice.", "Wait.", "Excuse me.", "Bless you.", "Alright then.",
        ] {
            let pcm = say(&mut tts, text);
            clips.push((format!("said {text:?}"), pcm));
        }
        for (name, secs, level) in [("cough-like burst", 0.25, 0.5), ("breath", 0.8, 0.05), ("long noise", 1.5, 0.2), ("loud burst", 0.1, 0.9)] {
            let n = (rate as f32 * secs) as usize;
            let pcm = (0..n).map(|i| noise() * level * (1.0 - i as f32 / n as f32)).collect();
            clips.push((name.into(), pcm));
        }
        // Key clicks: short decaying impulses.
        let mut clicks = vec![0.0f32; rate * 3 / 2];
        for k in 0..12 {
            let at = k * rate / 9;
            for i in 0..200 {
                clicks[at + i] = noise() * 0.6 * (1.0 - i as f32 / 200.0);
            }
        }
        clips.push(("typing".into(), clicks));
        let hum: Vec<f32> = (0..rate * 3 / 2).map(|i| (i as f32 * 120.0 * std::f32::consts::TAU / rate as f32).sin() * 0.2).collect();
        clips.push(("120 Hz hum".into(), hum));
        let chord: Vec<f32> = (0..rate * 3 / 2)
            .map(|i| {
                let t = i as f32 / rate as f32;
                [261.6f32, 329.6, 392.0].iter().map(|f| (t * f * std::f32::consts::TAU).sin()).sum::<f32>() * 0.08
            })
            .collect();
        clips.push(("music chord".into(), chord));

        let current = super::stt::prompt_for("en", &cfg.wake_phrase);
        let prompts = [("current", current.clone()), ("none", String::new()), ("phrase only", "Fishsticks and custard.".to_string())];
        for (label, prompt) in &prompts {
            let mut hits = Vec::new();
            for (name, pcm) in &clips {
                // As the early check sees it: the preroll and up to 1.5 s.
                let mut seg = vec![0.0f32; PREROLL / 2];
                seg.extend(pcm.iter().take(EARLY_CHECK));
                let heard = stt.transcribe_wake_prompted(&seg, prompt).unwrap_or_default();
                if wake::match_wake_after(&heard, &cfg.wake_phrase, wake::Lead::Fillers, "en").is_some() {
                    hits.push(format!("{name} -> {heard:?}"));
                }
                if std::env::var_os("FSC_PROBE_ALL").is_some() {
                    eprintln!("  [{label}] {name}: {heard:?}");
                }
            }
            eprintln!("prompt {label} ({prompt:?}): {} of {} clips heard as the wake phrase", hits.len(), clips.len());
            for h in &hits {
                eprintln!("    {h}");
            }
        }
    }

    #[test]
    fn a_dropped_spot_keeps_what_was_heard() {
        let phrase = "fishsticks and custard";
        let mut det = WakeDetector::default();
        det.start(vec![0.0; EARLY_CHECK], EARLY_CHECK, wake::Lead::Fillers);
        det.check = Check::Waiting;
        let job = |det: &WakeDetector, done: bool, text: &str| {
            let (tx, rx) = mpsc::channel();
            tx.send(Heard { text: text.to_string(), ..Heard::default() }).unwrap();
            Job { generation: det.generation, done, lead: wake::Lead::Fillers, heard: det.heard, len: EARLY_CHECK, level: Level::default(), rx, got: None, _wanted: Wanted::default() }
        };
        let early = job(&det, false, "Fish sticks and custard");
        det.jobs.push_back(early);
        assert!(det.poll(phrase, "en").is_none());
        assert!(det.take_news().spotted);
        let full = job(&det, true, "Fish, I said, sticks to the pan and the custard went everywhere today");
        det.jobs.push_back(full);
        assert!(det.poll(phrase, "en").is_none());
        assert!(det.take_news().dropped);
        assert_eq!(det.spot_heard, "Fish sticks and custard");
        assert!(det.drop_heard.starts_with("Fish, I said"));
    }

    #[test]
    fn a_spot_the_whole_transcript_lost_stands_when_heard_again() {
        // 2026-12-11: the early look heard "Fishsticks And Custard.", the whole
        // segment's transcript only the question after it.
        let phrase = "fishsticks and custard";
        let mut det = WakeDetector::default();
        det.start(vec![0.0; EARLY_CHECK], EARLY_CHECK, wake::Lead::Fillers);
        det.check = Check::Waiting;
        let job = |det: &WakeDetector, done: bool, heard: Heard| {
            let (tx, rx) = mpsc::channel();
            tx.send(heard).unwrap();
            Job { generation: det.generation, done, lead: wake::Lead::Fillers, heard: det.heard, len: EARLY_CHECK, level: Level::default(), rx, got: None, _wanted: Wanted::default() }
        };
        let early = job(&det, false, Heard { text: "Fishsticks And Custard.".into(), ..Heard::default() });
        det.jobs.push_back(early);
        assert!(det.poll(phrase, "en").is_none());
        assert!(det.take_news().spotted);
        assert_eq!(det.heard_head, (EARLY_CHECK, wake::Lead::Fillers));
        let question = "For gaming, is there any disadvantage to using Windows 10?";
        let full = job(
            &det,
            true,
            Heard { text: question.into(), main: Some(question.into()), confirmed: true, ..Heard::default() },
        );
        det.jobs.push_back(full);
        assert_eq!(det.poll(phrase, "en"), Some(("Fishsticks And Custard.".into(), question.into())));
        assert!(!det.take_news().dropped);
    }

    #[test]
    fn a_spot_over_other_speech_opens_the_popup_only_when_heard_again() {
        // 2026-12-11: "Hi, I'm Fishsticks And Custard." in a look carrying on
        // from other speech; the whole segment was something else.
        let phrase = "fishsticks and custard";
        let lead = wake::Lead::Any(OVERLAP_LEADING_WORDS);
        let job = |det: &WakeDetector, done: bool, heard: Heard| {
            let (tx, rx) = mpsc::channel();
            tx.send(heard).unwrap();
            Job { generation: det.generation, done, lead: det.lead, heard: det.heard, len: OVERLAP + RECHECK, level: Level::default(), rx, got: None, _wanted: Wanted::default() }
        };
        let echo = "Hi, I'm Fishsticks And Custard.";
        for confirmed in [false, true] {
            let mut det = WakeDetector::default();
            det.start(vec![0.0; OVERLAP + RECHECK], OVERLAP + RECHECK, lead);
            det.check = Check::Waiting;
            det.jobs.push_back(job(&det, false, Heard { text: echo.into(), confirmed, ..Heard::default() }));
            assert!(det.poll(phrase, "en").is_none());
            assert_eq!(det.take_news().spotted, confirmed);
            assert!(det.heard, "the finished segment still gets the last word");
            let full = "We're still looking at the GRR and the KICK program.";
            det.jobs.push_back(job(&det, true, Heard { text: full.into(), ..Heard::default() }));
            assert!(det.poll(phrase, "en").is_none());
            assert!(det.take_news().dropped);
        }
        // Not heard again, but the finished segment has it: woken all the same.
        let mut det = WakeDetector::default();
        det.start(vec![0.0; OVERLAP + RECHECK], OVERLAP + RECHECK, lead);
        det.check = Check::Waiting;
        det.jobs.push_back(job(&det, false, Heard { text: echo.into(), ..Heard::default() }));
        assert!(det.poll(phrase, "en").is_none());
        assert!(!det.take_news().spotted);
        let full = "and so on. Fishsticks and custard, what time is it?";
        det.jobs.push_back(job(&det, true, Heard { text: full.into(), ..Heard::default() }));
        assert_eq!(det.poll(phrase, "en").map(|(_, rest)| rest).as_deref(), Some("what time is it?"));
    }

    #[test]
    fn first_words_cuts_long_text() {
        assert_eq!(first_words("Fish sticks and custard", 10), "Fish sticks and custard");
        assert_eq!(first_words("one two three four", 2), "one two…");
        assert_eq!(first_words("", 3), "");
    }

    #[test]
    fn onset_needs_a_run_and_tolerates_dips() {
        let mut o = Onset::default();
        assert!(!o.step(0.9));
        assert!(!o.step(0.9));
        assert!(!o.step(0.4)); // between OFF and ON: neither counts nor resets
        assert!(o.step(0.9));
        assert!(o.step(0.4));
        assert!(!o.step(0.1)); // below OFF resets
        assert!(!o.step(0.9));
        o.reset();
        assert!(!o.step(0.9));
    }

    /// A reply is spoken without a pause while whisper listens for the wake
    /// phrase beside it, as on a PC with speakers. For a slow PC, run it with
    /// `FSC_TEST_MODEL=small-q8_0` on two processors (`taskset -c 12,13`)
    /// with busy loops on both. Nothing is heard: the speaker is a pretend one.
    #[test]
    #[ignore]
    fn reply_without_pauses() {
        let cfg = test_cfg();
        let voice = cfg.voice();
        let tts = Tts::load(test_env(), &models::piper_path(&voice), &models::piper_config_path(&voice), 1.0).unwrap();
        eprintln!("{:.1} times as fast as it's said", tts.speed());
        let stt = Arc::new(Stt::load(&models::speech_models(&cfg), &cfg.spoken().whisper, cfg.gpu, &cfg.wake_phrase).unwrap());
        for listening in [false, true] {
            let tts = Tts::load(test_env(), &models::piper_path(&voice), &models::piper_config_path(&voice), 1.0).unwrap();
            let player = Player::silent(tts.sample_rate());
            let said = report::say_reply(&cfg, Voice::start(tts).unwrap(), stt.clone(), player, listening);
            eprintln!("listening {listening}: {said:.2?}");
            assert!(said.finished && said.started.is_some());
            assert_eq!(said.waits.0, 0);
        }
    }

    #[test]
    fn own_voice_covers_every_mention() {
        let mut e = Engine::new(VoiceConfig::default(), |_| {});
        let now = Instant::now();
        assert!(!e.own_voice());
        // Made ahead, to be said in a while: not our voice yet.
        e.said_phrase = vec![now + Duration::from_secs(10)];
        assert!(!e.own_voice());
        // One being said now, and that one after it.
        e.said_phrase.insert(0, now);
        assert!(e.own_voice());
    }

    #[test]
    fn a_paused_reply_carries_on() {
        let mut e = Engine::new(VoiceConfig::default(), |_| {});
        let paused = |e: &mut Engine<_>, spotted: bool, ago: Duration| {
            e.speaking = Some(Speaking::new(Player::silent(MIC_RATE)));
            let player = &e.speaking.as_ref().unwrap().player;
            player.enqueue(&vec![0.1; MIC_RATE as usize]);
            player.pause(true);
            (e.spotted, e.paused) = (spotted, Instant::now().checked_sub(ago));
        };
        let goes_on = |e: &Engine<_>| {
            std::thread::sleep(Duration::from_millis(60));
            e.speaking.as_ref().unwrap().player.queued_secs() < 1.0
        };
        // The wake word is muted before it's settled.
        paused(&mut e, true, Duration::ZERO);
        e.command(Cmd::WakeEnabled(false));
        assert!(goes_on(&e) && e.paused.is_none());
        // It was heard, and the UI is about to stop the reply.
        paused(&mut e, false, Duration::ZERO);
        e.step_watch();
        assert!(!goes_on(&e));
        // It never did.
        paused(&mut e, false, PAUSED_MAX * 2);
        e.step_watch();
        assert!(goes_on(&e));
        // Stopped: the next reply is heard.
        paused(&mut e, false, Duration::ZERO);
        e.stop_speaking();
        e.speaking.as_ref().unwrap().player.enqueue(&vec![0.1; MIC_RATE as usize]);
        assert!(goes_on(&e));
    }
}
