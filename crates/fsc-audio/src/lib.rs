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

mod barge;
mod cpu;
mod detector;
mod echo;
mod io;
mod later;
mod learning;
mod listening;
mod live;
mod live_text;
mod near;
mod report;
mod speaker;
mod spectrum;
mod speaking;
mod speeds;
mod stt;
mod tts;
mod turn;
mod vad;
mod wake;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use fsc_core::commands::{self, SpokenCommand};
use fsc_core::config::{OnlyMyVoice, VoiceConfig};
use fsc_core::models;
use fsc_core::timings::{self, Problem, Step, took, went_wrong};
use fsc_core::turn_words;

use echo::Echo;
use later::Later;
use barge::*;
use detector::*;
use listening::*;
use learning::*;
use live_text::*;
use speaking::*;
use io::{MIC_RATE, Mic, Player};
use near::{Gate, Level};
use spectrum::Analyzer;
use stt::{Listen, Stt, Wanted};
use tts::{Made, Tts, Voice};
use vad::{CHUNK, Vad};

pub use report::report;
pub use spectrum::BANDS;
pub use io::{Microphone, device_kinds, device_setting, is_device_id, microphones, which_mic};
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
    /// A `cancel` has been carried out. What was heard before this was for
    /// what it called off (transcribing holds up the commands that follow).
    Cancelled,
    /// A conversation follow-up waited `hang_up_after_secs` and nobody
    /// spoke. The mic is held until the UI ends the conversation.
    NobodySpoke,
    /// It was listening for a follow-up, and nobody was speaking: it stopped,
    /// so that the speech queued meanwhile can be heard.
    GaveWay,
    SpeakingStarted,
    SpeakingDone,
    /// A `stop_speaking` has been carried out. Speaking events before this
    /// were for the speech it cut off; those after, for speech queued later.
    SpeechStopped,
    /// After `set_language`: whether `voice` loaded (`false`: it isn't
    /// downloaded, or is broken; replies aren't spoken meanwhile).
    Voice { voice: String, ok: bool },
    /// After `analyze`: whether speech is now heard on the GPU (`false`: on
    /// the processor). `None`: the models didn't load.
    Analyzed(Option<bool>),
    /// The wake phrase was heard at the start of what's still being said:
    /// show that it's listening. `Wake` follows once it's all been heard
    /// (or `WakeDropped`, if the whole of it turns out not to start with
    /// the phrase); `Transcribing` meanwhile, once it's been said.
    WakeSpotted,
    /// What `WakeSpotted` was for wasn't the wake phrase after all.
    WakeDropped,
    /// The wake phrase was heard. `command` is anything said right after it
    /// in the same breath ("custard fish, what time is it?").
    Wake { command: Option<String> },
    /// In a conversation, the user talked over our speech: it's stopped,
    /// and what they're saying is already being listened to as the next
    /// question (`MicLive` follows). `cut`: the sentence it was cut off in.
    /// `stop`: all they said was to stop (and no permission question is open).
    Interrupted { cut: Option<String>, stop: bool },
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
    /// `working`: the agent is working meanwhile, so the wait has no end.
    Listen { follow_up: bool, dictate: bool, working: bool },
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
    /// Whose voice counts, and what's done about others.
    Who { mine: OnlyMyVoice, quieter: f32, interrupt: bool },
    /// Find out afresh what this PC is fast enough for.
    Analyze,
}

#[derive(Clone)]
pub struct AudioHandle {
    tx: mpsc::Sender<Cmd>,
    saying: Saying,
}

/// The sentence being said right now.
type Saying = Arc<Mutex<Option<String>>>;

impl AudioHandle {
    /// For the app's tests: no engine, and what it was told, by name, since
    /// last asked.
    #[doc(hidden)]
    pub fn stand_in() -> (Self, impl Fn() -> Vec<&'static str>) {
        let (tx, rx) = mpsc::channel();
        let name = |c| match c {
            Cmd::Listen { dictate: true, .. } => "dictate",
            Cmd::Listen { working: true, .. } => "listen along",
            Cmd::Listen { follow_up: true, .. } => "follow up",
            Cmd::Listen { .. } => "listen",
            Cmd::Finish => "finish",
            Cmd::Cancel => "cancel",
            Cmd::Speak(_) => "speak",
            Cmd::StopSpeaking => "stop speaking",
            Cmd::ReleaseMic => "release mic",
            Cmd::Analyze => "analyze",
            _ => "other",
        };
        (Self { tx, saying: Saying::default() }, move || rx.try_iter().map(name).collect())
    }

    /// For the app's tests: as if this were being said.
    #[doc(hidden)]
    pub fn says(&self, text: Option<&str>) {
        *self.saying.lock().unwrap_or_else(|e| e.into_inner()) = text.map(str::to_string);
    }

    /// The sentence being said right now (`None`: nothing is).
    pub fn saying(&self) -> Option<String> {
        self.saying.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn listen(&self) {
        let _ = self.tx.send(Cmd::Listen { follow_up: false, dictate: false, working: false });
    }
    pub fn listen_follow_up(&self) {
        let _ = self.tx.send(Cmd::Listen { follow_up: true, dictate: false, working: false });
    }
    /// Like `listen_follow_up`, while the agent works: nobody speaking for a
    /// while isn't the end of the conversation. `listen_follow_up` after it
    /// makes it the usual wait, from then on.
    pub fn listen_along(&self) {
        let _ = self.tx.send(Cmd::Listen { follow_up: true, dictate: false, working: true });
    }
    /// Hear what the user dictates: answered with `Dictated`, not
    /// `Transcript`. `finish` ends it.
    pub fn dictate(&self) {
        let _ = self.tx.send(Cmd::Listen { follow_up: false, dictate: true, working: false });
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
    /// `voice.only_my_voice`, `ignore_quieter_by` and `interrupt`, from now on.
    pub fn set_who(&self, cfg: &VoiceConfig) {
        let _ = self.tx.send(Cmd::Who { mine: cfg.only_my_voice, quieter: cfg.ignore_quieter_by, interrupt: cfg.interrupt });
    }
    /// Find out afresh which speech models this PC is fast enough for, and
    /// use those from now on. Nothing is heard meanwhile. Answered with
    /// `Analyzed`.
    pub fn analyze(&self) {
        let _ = self.tx.send(Cmd::Analyze);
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
    let saying = Saying::default();
    let ours = saying.clone();
    std::thread::Builder::new()
        .name("fsc-audio".into())
        .spawn(move || {
            let mut engine = Engine::new(cfg, emit);
            engine.saying = ours;
            engine.run(rx)
        })
        .expect("spawn audio thread");
    AudioHandle { tx, saying }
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
/// Don't retry opening a failing mic more often than this.
const WATCH_RETRY: Duration = Duration::from_secs(10);

/// Extra time after the last sample is due at the speaker before we call
/// speech finished.
const SPEECH_TAIL: Duration = Duration::from_millis(400);
/// Without a speaker for this long (a headset can take a while to change
/// profile), what was being said is given up.
const SPEAKER_GONE_MAX: Duration = Duration::from_secs(15);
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

/// How long after starting (or being interrupted) this PC's speed is checked:
/// signing in has it busy with other things.
const CHECK_AFTER: Duration = Duration::from_secs(60);
/// It's tried this often, and then left to the next start.
const CHECKS: u32 = 5;

/// What's known of this PC's speed (`speeds`).
fn speeds_file() -> Option<std::path::PathBuf> {
    fsc_core::paths::state_dir().map(|d| d.join("speech-speeds.json"))
}

/// A voice, how many times as fast as it's said it makes speech, and how long
/// it took to load.
type LoadedVoice = (Voice, f32, Duration);

struct Engine<F> {
    cfg: VoiceConfig,
    emit: F,
    vad: Option<Vad>,
    stt: Option<Arc<Stt>>,
    tts: Option<Voice>,
    /// The Piper voice `tts` is (or was meant to be).
    voice: String,
    /// What's to be recognised: `stt`'s language, kept while there's none.
    language: String,
    /// The user asked for this PC to be analyzed: `stt`'s next one, on its
    /// way. There's none meanwhile, so nothing else keeps the PC busy.
    analyzing: Option<Later<anyhow::Result<Stt>>>,
    /// That's asked for, but the voice is still loading: this PC's speed is
    /// timed with nothing else going on.
    analyze_next: bool,
    /// The same, for what waits for it on another thread.
    busy: Arc<std::sync::atomic::AtomicBool>,
    /// When to check how fast this PC is, how often that was put off, and it
    /// being done.
    check_at: Option<Instant>,
    checks: u32,
    checking: Option<Later<bool>>,
    /// `voice`, on its way (`take_voice`).
    voice_loading: Option<Later<anyhow::Result<LoadedVoice>>>,
    /// What there is to say once it's in.
    unsaid: Vec<String>,
    /// The voice is the last of the start still to come.
    starting: bool,
    /// Kept to load another voice later.
    env: Option<ort::environment::Environment>,
    listening: Option<Listening>,
    held: Option<Held>,
    watching: Option<Watching>,
    wake_enabled: bool,
    /// The wake phrase has been on since the start, and wasn't listened for
    /// yet: how long that takes is timed.
    first_watch: bool,
    watch_failed_at: Option<Instant>,
    /// The named mic was reported missing (so it's said once, not on every retry).
    mic_missing: bool,
    /// It's there, but didn't open when last tried.
    mic_failing: bool,
    /// The speaker didn't open when last tried.
    speaker_failing: bool,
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
    /// For the UI: `AudioHandle::saying`.
    saying: Saying,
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
    /// When the user was last done speaking (`wait_for_user`).
    speak_after: Option<Instant>,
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

/// Which step hearing this many samples of speech is.
pub(crate) fn hear_step(samples: usize) -> Step {
    match samples as f32 / MIC_RATE as f32 {
        s if s <= 3.0 => Step::HearShort,
        s if s <= 10.0 => Step::HearMedium,
        _ => Step::HearLong,
    }
}

impl<F: Fn(AudioEvent)> Engine<F> {
    fn new(cfg: VoiceConfig, emit: F) -> Self {
        Self {
            // Muted when the config says so (`set_wake_enabled` from then on).
            wake_enabled: cfg.wake_word,
            first_watch: cfg.wake_word,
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
            mic_failing: false,
            speaker_failing: false,
            conversation: false,
            user: near::Voice::default(),
            speaker: None,
            turn: None,
            live: LiveModel::default(),
            language: String::new(),
            analyzing: None,
            analyze_next: false,
            busy: Default::default(),
            check_at: None,
            checks: 0,
            checking: None,
            voice_loading: None,
            unsaid: Vec::new(),
            starting: false,
            known: None,
            learning: None,
            speaking: None,
            saying: Saying::default(),
            said_phrase: Vec::new(),
            spotted: false,
            paused: None,
            barge: Barge::default(),
            asking: false,
            paused_from: None,
            held_since: None,
            speak_after: None,
            echo: None,
            analyzer: Analyzer::default(),
            last_spectrum: Instant::now(),
        }
    }

    /// What hearing the wake phrase takes comes first. The voice, which isn't
    /// needed until there's a reply, loads after it in the background: not
    /// beside it, as whisper's speed is tested here, and on a slow PC that
    /// decides which model is used.
    fn load(&mut self) {
        timings::since_start(Step::StartApp);
        if let Err(e) = wake::check_phrase(&self.cfg.wake_phrase) {
            eprintln!("fsc: voice.wake_phrase: {e}; it may not wake, or wake too often");
        }
        let t = Instant::now();
        let missing = !models::missing(&self.cfg).is_empty();
        took(Step::StartFiles, t.elapsed());
        let t = Instant::now();
        let env = match ort::init().with_name("fsc").build() {
            Ok(e) => Some(e),
            Err(e) => {
                (self.emit)(AudioEvent::Error(format!("onnxruntime: {e}")));
                None
            }
        };
        took(Step::StartOnnx, t.elapsed());
        if let Some(env) = &env {
            let t = Instant::now();
            match Vad::load(env, &models::vad_path()) {
                Ok(v) => {
                    took(Step::StartPauses, t.elapsed());
                    self.vad = Some(v);
                }
                Err(e) => {
                    went_wrong(Problem::SpeechDetector);
                    eprintln!("fsc: VAD unavailable: {e:#}");
                }
            }
            if self.cfg.smart_turn {
                let t = Instant::now();
                match turn::Turn::load(env) {
                    Ok(m) => {
                        took(Step::StartEndOfTurn, t.elapsed());
                        self.turn = Some(Arc::new(std::sync::Mutex::new(m)));
                    }
                    Err(e) => {
                        went_wrong(Problem::EndOfTurn);
                        eprintln!("fsc: end-of-turn model unavailable, so pauses alone end what's said: {e:#}");
                    }
                }
            }
        }
        self.env = env;
        let t = Instant::now();
        self.load_known();
        if self.known.is_some() {
            took(Step::StartKnown, t.elapsed());
        }
        let t0 = Instant::now();
        let mut cpu_fallback = false;
        let models = models::speech_models(&self.cfg);
        self.language = self.cfg.spoken().whisper;
        match Stt::load_knowing(&models, &self.language, self.cfg.gpu, &self.cfg.wake_phrase, speeds_file().as_deref()) {
            Ok(s) => {
                if s.separate_wake() {
                    eprintln!("fsc: the wake phrase is heard by {}", self.cfg.wake_model.trim());
                }
                eprintln!("fsc: whisper ready in {:.1}s, with {}", t0.elapsed().as_secs_f32(), s.model);
                cpu_fallback = s.cpu_fallback.is_some();
                if let Some(path) = &s.wants {
                    self.fetch_slow_cpu_model(path);
                }
                self.check_at = s.unchecked.then(|| Instant::now() + CHECK_AFTER);
                self.stt = Some(Arc::new(s));
            }
            Err(e) => {
                went_wrong(Problem::SpeechModel);
                timings::hearing(timings::Hearing::default());
                eprintln!("fsc: speech recognition unavailable: {e:#}");
            }
        }
        self.starting = true;
        self.voice = self.cfg.voice();
        self.load_voice();
        (self.emit)(AudioEvent::Ready {
            stt: self.stt.is_some() && self.vad.is_some(),
            // What there is to say meanwhile waits for it, and should it not
            // load, that's an event of its own.
            tts: self.voice_loading.is_some(),
            missing_models: missing,
            cpu_fallback,
        });
    }

    /// This PC turned out to need `voice.slow_cpu_model`, and it isn't there
    /// (it came with an update): download it, for the next start.
    fn fetch_slow_cpu_model(&self, path: &std::path::Path) {
        let Some(m) = models::required(&self.cfg).into_iter().find(|m| m.path == path) else { return };
        // Once at a time: two would write to the same file.
        static FETCHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if FETCHING.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let name = self.cfg.slow_cpu_model.trim().to_string();
        eprintln!("fsc: this CPU is slow at hearing speech; downloading the quicker {name} (voice.slow_cpu_model)");
        std::thread::spawn(move || {
            match models::download(&m, |_, _| {}) {
                Ok(_) => eprintln!("fsc: {name} downloaded: used from the next start"),
                Err(e) => eprintln!("fsc: {name} wasn't downloaded ({e:#}); `fsc fetch-models` tries again"),
            }
            FETCHING.store(false, std::sync::atomic::Ordering::SeqCst);
        });
    }

    /// This version's first start went by how fast the last one found this PC
    /// (or by what it found itself, with everything else starting too): see
    /// whether that's so, once nobody needs the PC.
    fn step_check(&mut self) {
        if let Some(checking) = self.checking.as_mut() {
            match checking.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return,
                // Someone spoke. (With a TV on that's always so.)
                Ok(false) if self.checks < CHECKS => self.check_at = Some(Instant::now() + CHECK_AFTER),
                _ => {}
            }
            self.checking = None;
        }
        let talking = self.conversation || self.listening.is_some() || self.held.is_some() || self.learning.is_some();
        let speaking = self.voice_loading.is_some() || self.being_analyzed() || self.speaking.as_ref().is_some_and(|s| s.active || s.more());
        if talking || speaking || self.spotted || self.check_at.is_none_or(|t| Instant::now() < t) {
            return;
        }
        self.check_at = None;
        self.checks += 1;
        if let Some(stt) = self.stt.clone() {
            self.checking = Later::spawn("fsc-speed-check", move || stt.check()).ok();
        }
    }

    /// It's being found out what this PC is fast enough for, or about to be:
    /// nothing's heard or said meanwhile.
    fn being_analyzed(&self) -> bool {
        self.analyze_next || self.analyzing.is_some()
    }

    /// Find out afresh what this PC is fast enough for, if that's asked for.
    fn step_analyze(&mut self) {
        if !self.analyze_next || self.voice_loading.is_some() {
            return;
        }
        self.analyze_next = false;
        eprintln!("fsc: analyzing how fast speech recognition is here");
        self.busy.store(true, std::sync::atomic::Ordering::SeqCst);
        // It can't be heard now.
        (self.listening, self.held, self.watching) = (None, None, None);
        (self.check_at, self.checking) = (None, None);
        let before = self.stt.take();
        if let Some(stt) = &before {
            stt.retire();
        }
        let (models, language) = (models::speech_models(&self.cfg), self.language.clone());
        let (gpu, phrase) = (self.cfg.gpu, self.cfg.wake_phrase.clone());
        let work = move || {
            // The models now in use go first, for their memory: once what's
            // still being heard with them is done.
            if let Some(before) = before {
                let t = Instant::now();
                while Arc::strong_count(&before) > 1 && t.elapsed() < Duration::from_secs(60) {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            Stt::analyze(&models, &language, gpu, &phrase, speeds_file().as_deref())
        };
        self.analyzing = Some(Later::spawn("fsc-analyze", work).unwrap_or_else(|e| Later::ready(Err(e.into()))));
    }

    fn take_analysis(&mut self) {
        let Some(coming) = self.analyzing.as_mut() else { return };
        let found = match coming.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err(anyhow::anyhow!("it stopped")),
            Ok(found) => found,
        };
        self.analyzing = None;
        self.busy.store(false, std::sync::atomic::Ordering::SeqCst);
        match found {
            Ok(stt) => {
                eprintln!("fsc: analyzed: speech is heard with {}, on the {}", stt.model, if stt.on_gpu() { "GPU" } else { "CPU" });
                if let Some(path) = &stt.wants {
                    self.fetch_slow_cpu_model(path);
                }
                // They may have been changed meanwhile.
                stt.set_language(&self.language);
                stt.set_wake_phrase(&self.cfg.wake_phrase);
                (self.emit)(AudioEvent::Analyzed(Some(stt.on_gpu())));
                self.stt = Some(Arc::new(stt));
            }
            Err(e) => {
                went_wrong(Problem::SpeechModel);
                eprintln!("fsc: speech recognition unavailable: {e:#}");
                (self.emit)(AudioEvent::Analyzed(None));
            }
        }
        self.say_unsaid();
    }

    /// Say what waited for the voice, or for this PC being analyzed.
    fn say_unsaid(&mut self) {
        if self.voice_loading.is_some() || self.being_analyzed() {
            return;
        }
        for text in std::mem::take(&mut self.unsaid) {
            self.queue_speech(text);
        }
        // Held before there was anything to hold.
        if self.paused.is_none() && self.held_since.take().is_some() {
            self.hold();
        }
    }

    /// Start loading `self.voice`, unless it isn't downloaded. `take_voice`
    /// says how that went.
    fn load_voice(&mut self) {
        let before = self.voice_loading.take();
        self.tts = None;
        let Some(env) = self.env.clone() else { return };
        if !models::voice_ready(&self.voice) {
            eprintln!("fsc: voice {} isn't downloaded", self.voice);
            return;
        }
        let (voice, rate, busy) = (self.voice.clone(), self.cfg.speech_rate, self.busy.clone());
        let load = move || {
            // espeak-ng, which every voice reads text with, can't be used by
            // two at once.
            before.map(Later::wait);
            while busy.load(std::sync::atomic::Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(50));
            }
            let t0 = Instant::now();
            let tts = Tts::load(&env, &models::piper_path(&voice), &models::piper_config_path(&voice), rate)?;
            let speed = tts.speed();
            Ok((Voice::start(tts)?, speed, t0.elapsed()))
        };
        self.voice_loading = Some(Later::spawn("fsc-voice-load", load).unwrap_or_else(|e| Later::ready(Err(e.into()))));
    }

    /// The voice, once it's in, and what waited to be said with it.
    fn take_voice(&mut self) {
        if let Some(coming) = self.voice_loading.as_mut() {
            let loaded = match coming.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => Err(anyhow::anyhow!("its loader stopped")),
                Ok(loaded) => loaded,
            };
            self.voice_loading = None;
            match loaded {
                Ok((v, speed, t)) => {
                    eprintln!("fsc: voice {} ready in {:.1}s; it makes speech {speed:.1} times as fast as it's said", self.voice, t.as_secs_f32());
                    timings::voice(&self.voice, speed);
                    if self.starting {
                        took(Step::StartVoice, t);
                    }
                    // It may have been changed since.
                    v.set_speed(self.cfg.speech_rate);
                    self.tts = Some(v);
                    // It would have been opened by now: a headset takes a
                    // while to start.
                    if self.conversation || self.held.is_some() {
                        self.open_player();
                    }
                }
                Err(e) => {
                    went_wrong(Problem::Voice);
                    eprintln!("fsc: TTS unavailable: {e:#}");
                }
            }
            (self.emit)(AudioEvent::Voice { voice: self.voice.clone(), ok: self.tts.is_some() });
            self.say_unsaid();
        }
        if std::mem::take(&mut self.starting) && self.stt.is_some() {
            timings::ready();
        }
    }

    fn run(mut self, rx: mpsc::Receiver<Cmd>) {
        self.load();
        loop {
            let busy = self.listening.is_some()
                || self.learning.is_some()
                || self.watching.is_some()
                || self.held.is_some()
                || self.voice_loading.is_some()
                || self.being_analyzed()
                || self.speaking.as_ref().is_some_and(|s| s.active || s.more());
            let wait = if busy { Duration::from_millis(15) } else { Duration::from_millis(250) };
            match rx.recv_timeout(wait) {
                Ok(cmd) => self.command(cmd),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            self.take_voice();
            self.step_analyze();
            self.take_analysis();
            self.step_check();
            self.step_watch();
            self.step_listen();
            self.step_learn();
            self.step_hold();
            self.step_speak();
            self.note_saying();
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
            Cmd::Listen { follow_up, dictate, working } => {
                if follow_up && let Some(l) = self.listening.as_mut() {
                    // Already: only how long it waits changes.
                    if l.working && !working {
                        l.live = l.live.map(|_| Instant::now());
                    }
                    l.working = working;
                    return;
                }
                if self.learning.is_some() {
                    self.end_learning(Err("stopped".into()));
                }
                // Before stopping: speech still playing means this isn't
                // an answer to it yet.
                let quiet = !self.speech_audible(ECHO_GUARD);
                // What's still to be said is kept if it waits for the user,
                // who has only pressed the talk key to be heard; or if it
                // came just as this did, and has right of way.
                let kept = if follow_up { true } else { self.listening.is_some() && !dictate };
                if !kept || self.speaking.as_ref().is_some_and(|s| s.active) {
                    self.stop_speaking();
                }
                if dictate && let Some(l) = self.listening.take() {
                    // Not a question after all.
                    self.park_mic(l.mic);
                }
                if let Some(l) = self.listening.as_mut() {
                    // The talk key, while it waits for a follow-up: whoever
                    // pressed it is who to listen to, however quiet.
                    l.gate.open();
                    l.anyone = true;
                    // Not for long, though: a reply waits for it.
                    (l.working, l.follow_up) = (false, false);
                    l.live = l.live.map(|_| Instant::now());
                    return;
                }
                let nothing = || answer(dictate, String::new());
                if self.being_analyzed() {
                    (self.emit)(AudioEvent::Error("analyzing your PC: try again in a moment".into()));
                    (self.emit)(nothing());
                    return;
                }
                if self.vad.is_none() || self.stt.is_none() {
                    (self.emit)(AudioEvent::Error("speech models not loaded (run `fsc fetch-models`)".into()));
                    (self.emit)(nothing());
                    return;
                }
                // Reuse an open mic: it's already live (no Bluetooth switch wait).
                // A follow-up keeps what was said since the reply went quiet.
                let mut early = Early::default();
                let held = self.take_mic((follow_up && quiet).then_some(&mut early));
                let reused = held.is_some();
                let Early { audio: early, over, unsure } = early;
                if !early.is_empty() {
                    let from = if over > 0 { "from over the end of the reply" } else { "heard after the reply" };
                    eprintln!("fsc: follow-up starts with {:.2}s {from}", early.len() as f32 / MIC_RATE as f32);
                }
                let ours = self.speaking.as_ref().filter(|_| over > 0).and_then(|s| s.said.back()).map(|(_, text)| (text.clone(), over));
                let unsure = self.speaking.as_ref().filter(|_| unsure).map(|s| s.said.iter().rev().take(2).rev().map(|(_, text)| text.clone()).collect());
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
                    Ok(mic) => {
                        self.begin_listening(mic, follow_up, early, reused, dictate);
                        if let Some(l) = self.listening.as_mut() {
                            (l.working, l.ours, l.unsure) = (working, ours, unsure);
                        }
                    }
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
            Cmd::Who { mine, quieter, interrupt } => {
                self.cfg.only_my_voice = mine;
                self.cfg.ignore_quieter_by = quieter;
                self.cfg.interrupt = interrupt;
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
            Cmd::Analyze => {
                if !self.being_analyzed() {
                    self.stop_speaking();
                    self.analyze_next = true;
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
                (self.emit)(AudioEvent::Cancelled);
            }
            Cmd::WakeEnabled(on) => {
                self.wake_enabled = on;
                self.first_watch &= on;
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
                self.language = whisper;
                // It was begun in the language before.
                if let Some(l) = self.listening.as_mut() {
                    l.ahead = None;
                }
                if voice != self.voice || (self.tts.is_none() && self.voice_loading.is_none()) {
                    self.stop_speaking();
                    self.voice = voice;
                    self.load_voice();
                }
                // Else that's said once it's in.
                if self.voice_loading.is_none() {
                    (self.emit)(AudioEvent::Voice { voice: self.voice.clone(), ok: self.tts.is_some() });
                }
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
                    && self.unsaid.is_empty()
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
            went_wrong(Problem::MicStopped);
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
                    let nothing = answer(l.dictate, String::new());
                    self.listening = None;
                    went_wrong(Problem::MicSilent);
                    (self.emit)(AudioEvent::Error("microphone sent no audio (muted?)".into()));
                    (self.emit)(nothing);
                }
                return;
            }
            l.live = Some(Instant::now());
            if let Some(v) = self.vad.as_mut() {
                v.reset();
            }
            took(Step::MicLive, l.started.elapsed());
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
        // It's the pause that ends a question.
        let mut paused = false;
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
                paused = step.done && !l.dictate;
                step.done || l.pcm.len() - start > most * rate
            }
            // A follow-up waits for the other side of the "call" to speak,
            // but not forever.
            None => {
                let limit = if l.working {
                    None
                } else if l.follow_up {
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
            // Not by what was over our speech: that has our voice in it.
            let a = l.over_ours(start).map_or(a, |(_, until)| until.clamp(a, b));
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
        if paused {
            took(Step::PauseEnds, Duration::from_secs_f32(silence as f32 / MIC_RATE as f32));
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
        if let Some(mut text) = l.live_text.as_mut().and_then(|r| r.step(&l.pcm)) {
            if let (Some((ours, _)), Some(stt)) = (l.speech_start.and_then(|s| l.over_ours(s)), &self.stt) {
                text = without_ours(&text, ours, &stt.language()).to_string();
            }
            (self.emit)(AudioEvent::Live(text));
        }
        let keep = SOFT_START * CHUNK + PREROLL;
        if l.speech_start.is_none() && l.pcm.len() > keep + PREROLL {
            // Waiting (possibly indefinitely) for speech: keep only recent audio.
            // Safe because no index into `pcm` is held until speech starts.
            // (But for where our speech was over: long ago.)
            (l.ours, l.unsure) = (None, None);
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

    fn finish(&mut self, l: Listening) {
        self.hear_out(l);
        // What to do with what was said comes first: the reply waited for it.
        // (From now: transcribing it took a while.)
        self.speak_after = Some(Instant::now());
    }

    fn hear_out(&mut self, l: Listening) {
        let ours = l.speech_start.and_then(|s| l.over_ours(s)).map(|(ours, until)| (ours.to_string(), until));
        let Listening { mic, mut pcm, speech_start, last_speech, follow_up, gate, ahead, dictate, working, unsure, .. } = l;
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
        let Some(start) = speech_start else {
            (self.emit)(answer(dictate, String::new()));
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
        let (heard, run) = ahead.unwrap_or_else(|| (stt.transcribe(&pcm[a..b]), t0.elapsed()));
        match heard {
            Ok(text) => {
                let secs = (b - a) as f32 / MIC_RATE as f32;
                took(hear_step(b - a), run);
                took(Step::HearWait, waited.unwrap_or(run));
                // What's dictated may be anything (an address, a password):
                // only how much.
                let shown = if dictate { format!("dictated, {} words", text.split_whitespace().count()) } else { format!("{text:?}") };
                eprintln!(
                    "fsc: transcribed {:.1}s of audio in {:.2}s: {shown}",
                    secs,
                    run.as_secs_f32()
                );
                if let Some(w) = waited {
                    eprintln!("fsc: begun in the pause, so that held it up for {:.2}s", w.as_secs_f32());
                }
                // (Over our speech, that's how loud we are as well.)
                if !text.trim().is_empty() && !dictate && ours.is_none() {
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
                let mut text = text;
                if let Some((ours, until)) = ours {
                    let mut theirs = without_ours(&text, &ours, &language).to_string();
                    if theirs != text {
                        if word_count(&theirs, &language) < FEW_WORDS
                            && until < b
                            && let Ok(after) = stt.transcribe(&pcm[until..b])
                            && word_count(&after, &language) > word_count(&theirs, &language)
                        {
                            theirs = after;
                        }
                        eprintln!("fsc: begun over our speech, so without our own words that's {theirs:?}");
                        text = theirs;
                    }
                }
                // (It answers a permission question all the same.)
                if !self.asking && unsure.is_some_and(|said| only_over(&text, &said, &language)) {
                    eprintln!("fsc: no more than a nod to the reply, or that coming back: not a question");
                    text.clear();
                }
                let text = match wake::match_wake_after(&text, &self.cfg.wake_phrase, wake::Lead::Fillers, &language) {
                    // Only the phrase, as if to wake it: it's listening already.
                    Some(rest) if follow_up && !dictate && (working || !rest.trim().is_empty()) => rest,
                    _ => text,
                };
                (self.emit)(answer(dictate, turn_words::without_thinking(&text, &language)));
            }
            Err(e) => {
                went_wrong(Problem::Hearing);
                (self.emit)(AudioEvent::Error(format!("transcription: {e:#}")));
                (self.emit)(answer(dictate, String::new()));
            }
        }
    }

    /// Say when the named mic goes missing or comes back (once each).
    fn mic_result(&mut self, r: std::result::Result<(), &anyhow::Error>) {
        let missing = r.err().and_then(|e| e.downcast_ref::<io::MicMissing>());
        // Tried again and again: counted once until it opens.
        let failing = r.is_err() && missing.is_none();
        if failing && !self.mic_failing {
            went_wrong(Problem::MicFailed);
        }
        self.mic_failing = failing;
        match (missing, self.mic_missing) {
            (Some(m), false) => {
                eprintln!("fsc: {m}; waiting for it");
                self.mic_missing = true;
                went_wrong(Problem::MicMissing);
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
        self.first_watch = false;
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
            working: false,
            anyone: !follow_up,
            going_on: 0,
            pause: 0,
            told_quiet: false,
            started: Instant::now(),
            ahead: None,
            ender: turn::Ender::new(if dictate { None } else { self.turn.clone() }),
            live_text: None,
            dictate,
            ours: None,
            unsure: None,
        });
        (self.emit)(if reused { AudioEvent::MicLive } else { AudioEvent::MicWaiting });
        self.analyzer.reset();
    }

    fn wake_active(&self) -> bool {
        self.wake_enabled && self.vad.is_some() && self.stt.is_some() && !self.being_analyzed()
    }

    /// Take the open mic from whoever is idling with it. With `early`, a
    /// held mic's audio from after our speech went quiet goes there
    /// (otherwise it's dropped).
    fn take_mic(&mut self, early: Option<&mut Early>) -> Option<Mic> {
        let (mic, after) = match self.held.take() {
            Some(h) => h.into_early(),
            None => (self.watching.take()?.mic, Early::default()),
        };
        if mic.device != self.cfg.input_device {
            return None; // another mic was chosen since: open that one
        }
        let fresh = mic.drain();
        if let Some(early) = early.filter(|_| !after.audio.is_empty()) {
            *early = after;
            early.audio.extend(fresh);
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
                    if std::mem::take(&mut self.first_watch) {
                        timings::since_start(Step::Listening);
                    }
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
            went_wrong(Problem::MicStopped);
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
            // For the log's timings (`fsc report` gathers them): with the
            // popup's "on screen after", how long the phrase took to show.
            if let Some(into) = det.speech_so_far() {
                eprintln!("fsc: wake phrase spotted {into:.1}s into the speech");
            }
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
                went_wrong(Problem::FalseWake);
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
                self.said_phrase.iter_mut().filter(|t| **t > from).for_each(|t| *t += late);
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
        let language = self.stt.as_ref().map(|s| s.language()).unwrap_or_default();
        let rest = turn_words::without_thinking(&rest, &language);
        (self.emit)(AudioEvent::Wake { command: (!rest.is_empty()).then_some(rest) });
        true
    }

    /// A wake phrase heard now is probably our own voice coming back.
    fn own_voice(&self) -> bool {
        let now = Instant::now();
        self.said_phrase.iter().any(|t| *t <= now && now - *t < OWN_VOICE_WINDOW)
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

    let sentence = "Custard fish. What is the weather like in London today?";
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
        "Custard fish, what time is it?",
        "Custard fish.",
        "I had fish and chips for dinner.",
        "The custard was good, but the fish wasn't.",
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
mod tests;
