//! How long each step takes on this PC, and what goes wrong, for the
//! performance report (`perf.rs`). Only the steps and problems named here,
//! as counts and times: there's no way to put any text in, so nothing that's
//! said, no names and no paths can be. Kept for a week in `timings.json` in
//! the state folder, and never sent but by the user (`Send performance
//! report…`).
//!
//! Only fscd keeps them (`begin`); elsewhere, tests too, these do nothing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// How many days are kept, today's among them.
pub const DAYS: u64 = 7;

/// How often they're written down, at most (and when fscd quits).
const WRITE_EVERY: Duration = Duration::from_secs(15 * 60);

macro_rules! named {
    ($(#[$doc:meta])* $kind:ident { $($(#[$d:meta])* $one:ident = $name:literal,)* }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $kind { $($(#[$d])* $one,)* }
        impl $kind {
            /// In the order they're shown.
            pub const ALL: &[Self] = &[$(Self::$one,)*];
            pub fn name(self) -> &'static str {
                match self { $(Self::$one => $name,)* }
            }
        }
    };
}

named! {
    /// A step that's timed. The service knows these names too
    /// (server/reports/service.js).
    Step {
        /// From fscd starting to the first of the below.
        StartApp = "start: the app itself",
        StartFiles = "start: checking the models' files",
        StartOnnx = "start: ONNX Runtime",
        StartPauses = "start: speech detector",
        StartEndOfTurn = "start: end-of-turn model",
        /// The user's voice, if it was learned, and the model that knows it.
        StartKnown = "start: model that knows your voice",
        /// And the graphics driver with it.
        StartGpu = "start: finding the GPU",
        StartWakeModel = "start: wake phrase model",
        StartWakeTest = "start: wake phrase model's speed test",
        StartMainModel = "start: main speech model",
        StartMainTest = "start: main speech model's speed test",
        /// In the background, once the wake phrase can be heard.
        StartVoice = "start: reply voice",
        /// All of the above, from fscd starting.
        Ready = "start: ready",
        /// The same, the first time this version is started: what's too slow
        /// is found out then, and the GPU's shaders are compiled.
        ReadyFirst = "start: ready, first time on a version",
        /// From fscd starting, if the wake phrase is on.
        Listening = "start: listening for the wake phrase",
        LiveText = "live text model loading",
        MicOpens = "microphone opening",
        MicLive = "microphone's first sound",
        /// One look for the phrase in what's being said.
        WakeCheck = "wake phrase: one check",
        /// From the audio that had the phrase to knowing it did.
        WakeHeard = "wake phrase: noticing it",
        PopupWake = "popup on screen (wake phrase)",
        PopupKey = "popup on screen (key)",
        PopupOther = "popup on screen (tray or command)",
        /// The pause that ended what was said.
        PauseEnds = "hearing: pause before you're taken as finished",
        HearShort = "hearing: up to 3 s of speech",
        HearMedium = "hearing: 3 to 10 s of speech",
        HearLong = "hearing: over 10 s of speech",
        /// What's left of that after the pause (it begins during it).
        HearWait = "hearing: wait after the pause",
        AnswerAll = "answer: in all",
        AnswerAi = "answer: the AI",
        AnswerTools = "answer: its tools",
        AnswerPermission = "answer: your permission",
        AnswerFsc = "answer: FSC",
        FirstSound = "speaking: first sound",
        SoundDelay = "speaking: speaker's own delay",
        SpeechGap = "speaking: gap, the voice not being ready",
    }
}

named! {
    /// Something that went wrong: that it did, never an error's own words.
    Problem {
        MicMissing = "microphone missing",
        MicFailed = "microphone didn't open",
        MicStopped = "microphone stopped",
        MicSilent = "microphone silent",
        SpeakerFailed = "speaker failed",
        SpeechDetector = "speech detector didn't load",
        EndOfTurn = "end-of-turn model didn't load",
        WakeModel = "wake phrase model didn't load",
        SpeechModel = "speech model didn't load",
        Hearing = "speech recognition failed",
        LiveText = "live text failed",
        Voice = "reply voice didn't load",
        Speaking = "speaking failed",
        /// Taken for the wake phrase at first, and wasn't.
        FalseWake = "wake phrase: false alarm",
        AiStart = "AI didn't start",
    }
}

/// How whisper runs here. No `model`: it didn't load.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hearing {
    /// The GPU's name, if there's one (used or not).
    pub gpu: Option<String>,
    /// Why it runs on the CPU instead, in our own words.
    pub gpu_problem: Option<&'static str>,
    /// The CPU code it uses then.
    pub cpu_code: Option<String>,
    /// The models' file names.
    pub model: String,
    pub wake_model: Option<String>,
}

/// One step's times, in marks a fifth apart: enough for the middle one and
/// the slowest tenth without keeping each.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Tally {
    pub times: u32,
    pub longest_ms: u32,
    marks: BTreeMap<u32, u32>,
}

impl Tally {
    fn add(&mut self, ms: u32) {
        self.times = self.times.saturating_add(1);
        self.longest_ms = self.longest_ms.max(ms);
        let mark = ((f64::from(ms) + 1.0).log2() * 4.0).round() as u32;
        let n = self.marks.entry(mark).or_default();
        *n = n.saturating_add(1);
    }

    fn merge(&mut self, other: &Self) {
        self.times = self.times.saturating_add(other.times);
        self.longest_ms = self.longest_ms.max(other.longest_ms);
        for (mark, n) in &other.marks {
            let mine = self.marks.entry(*mark).or_default();
            *mine = mine.saturating_add(*n);
        }
    }

    /// The time that this share of them took at most (0.5: the middle one),
    /// to about a tenth.
    pub fn at(&self, share: f64) -> u32 {
        if self.times <= 1 {
            return self.longest_ms;
        }
        let nth = (f64::from(self.times) * share).ceil().max(1.0) as u64;
        let mut seen = 0;
        for (mark, n) in &self.marks {
            seen += u64::from(*n);
            if seen >= nth {
                return ((f64::from(*mark) / 4.0).exp2() - 1.0).round().min(f64::from(self.longest_ms)) as u32;
            }
        }
        self.longest_ms
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Tallies {
    pub steps: BTreeMap<String, Tally>,
    pub problems: BTreeMap<String, u32>,
}

impl Tallies {
    fn merge(&mut self, other: &Self) {
        for (name, t) in &other.steps {
            self.steps.entry(name.clone()).or_default().merge(t);
        }
        for (name, n) in &other.problems {
            let mine = self.problems.entry(name.clone()).or_default();
            *mine = mine.saturating_add(*n);
        }
    }

    fn is_empty(&self) -> bool {
        self.steps.is_empty() && self.problems.is_empty()
    }
}

/// A day with one version and its models: another's times aren't mixed in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Day {
    day: u64,
    setup: String,
    all: Tallies,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct File {
    /// The version last started, all the way to being ready.
    version: String,
    /// The voice last used.
    voice: String,
    days: Vec<Day>,
}

struct Keeper {
    began: Instant,
    path: Option<PathBuf>,
    file: File,
    first: bool,
    version: String,
    hearing: Option<Hearing>,
    /// The voice's quality is in its name.
    voice: Option<(String, f32)>,
    /// Not in `file` yet.
    fresh: Tallies,
    /// Something in it that shouldn't be lost if fscd crashes or is killed.
    soon: bool,
    written: Instant,
}

/// What there is for a report.
pub struct Seen {
    pub hearing: Option<Hearing>,
    pub voice: Option<(String, f32)>,
    pub all: Tallies,
}

impl Keeper {
    fn new(path: Option<PathBuf>, version: &str) -> Self {
        let file: File = path.as_deref().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let first = file.version != version;
        let now = Instant::now();
        Self { began: now, path, file, first, version: version.into(), hearing: None, voice: None, fresh: Tallies::default(), soon: false, written: now }
    }

    /// The version, and what hears: what the times go with.
    fn setup(&self) -> String {
        let h = self.hearing.clone().unwrap_or_default();
        let on = if h.cpu_code.is_some() { "CPU" } else { "GPU" };
        format!("{}|{on}|{}|{}", self.version, h.model, h.wake_model.unwrap_or_default())
    }

    /// Put what's fresh with the day's.
    fn gather(&mut self, today: u64) {
        let setup = self.setup();
        self.file.days.retain(|d| d.day <= today && d.day + DAYS > today);
        // While it's loading, what they go with isn't known yet.
        if self.fresh.is_empty() || self.hearing.is_none() {
            return;
        }
        let fresh = std::mem::take(&mut self.fresh);
        match self.file.days.iter_mut().find(|d| d.day == today && d.setup == setup) {
            Some(d) => d.all.merge(&fresh),
            None => self.file.days.push(Day { day: today, setup, all: fresh }),
        }
    }

    /// Another voice's times aren't mixed in: the old one's go.
    fn speaks_with(&mut self, name: &str, speed: f32) {
        if self.file.voice != name {
            self.file.voice = name.into();
            for all in self.file.days.iter_mut().map(|d| &mut d.all).chain([&mut self.fresh]) {
                all.steps.retain(|step, _| ![Step::StartVoice, Step::FirstSound, Step::SpeechGap].iter().any(|s| s.name() == step));
            }
        }
        self.voice = Some((name.into(), speed));
    }

    /// All loaded: this version has been started.
    fn ready(&mut self) {
        let step = if self.first { Step::ReadyFirst } else { Step::Ready };
        self.took(step, self.began.elapsed());
        self.file.version = self.version.clone();
        self.soon = true;
    }

    fn took(&mut self, step: Step, d: Duration) {
        self.fresh.steps.entry(step.name().into()).or_default().add(d.as_millis().try_into().unwrap_or(u32::MAX));
    }

    fn seen(&mut self, today: u64) -> Seen {
        self.gather(today);
        let setup = self.setup();
        let mut all = Tallies::default();
        for d in self.file.days.iter().filter(|d| d.setup == setup) {
            all.merge(&d.all);
        }
        all.merge(&self.fresh);
        Seen { hearing: self.hearing.clone(), voice: self.voice.clone(), all }
    }

    fn write(&mut self, today: u64) {
        (self.written, self.soon) = (Instant::now(), false);
        self.gather(today);
        let Some(path) = &self.path else { return };
        if let Err(e) = write(path, &self.file) {
            eprintln!("fsc: couldn't keep the timings: {e}");
        }
    }
}

fn write(path: &Path, file: &File) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    crate::paths::replace_file(path, &serde_json::to_string(file)?)
}

/// Days since 1970, UTC.
fn today() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() / (24 * 60 * 60)
}

static KEEPER: Mutex<Option<Keeper>> = Mutex::new(None);

fn keeper() -> MutexGuard<'static, Option<Keeper>> {
    KEEPER.lock().unwrap_or_else(|e| e.into_inner())
}

/// fscd is starting: keep timings from now on.
pub fn begin(version: &str) {
    *keeper() = Some(Keeper::new(crate::paths::state_dir().map(|d| d.join("timings.json")), version));
}

/// `step` took this long.
pub fn took(step: Step, d: Duration) {
    if let Some(k) = keeper().as_mut() {
        k.took(step, d);
    }
}

/// Everything's loaded.
pub fn ready() {
    if let Some(k) = keeper().as_mut() {
        k.ready();
    }
}

/// `step` is reached now: it took from fscd starting.
pub fn since_start(step: Step) {
    if let Some(k) = keeper().as_mut() {
        k.took(step, k.began.elapsed());
    }
}

pub fn went_wrong(p: Problem) {
    if let Some(k) = keeper().as_mut() {
        let n = k.fresh.problems.entry(p.name().into()).or_default();
        *n = n.saturating_add(1);
        k.soon = true;
    }
}

pub fn hearing(h: Hearing) {
    if let Some(k) = keeper().as_mut() {
        // Those so far go with the models there were.
        k.gather(today());
        k.hearing = Some(h);
    }
}

/// The voice in use, and how many times as fast as it's said it makes speech.
pub fn voice(name: &str, speed: f32) {
    if let Some(k) = keeper().as_mut() {
        k.speaks_with(name, speed);
    }
}

/// The week's, with this version and these models.
pub fn seen() -> Option<Seen> {
    keeper().as_mut().map(|k| k.seen(today()))
}

/// Write them down, if it's been a while or there's something that matters.
/// Asked every minute.
pub fn keep() {
    if let Some(k) = keeper().as_mut().filter(|k| k.soon || (k.written.elapsed() >= WRITE_EVERY && !k.fresh.is_empty())) {
        k.write(today());
    }
}

/// Write them down: fscd is quitting.
pub fn end() {
    if let Some(k) = keeper().as_mut() {
        k.write(today());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(k: &mut Keeper, step: Step, ms: u32) {
        k.fresh.steps.entry(step.name().into()).or_default().add(ms);
    }

    #[test]
    fn the_middle_and_the_slowest_tenth() {
        let mut t = Tally::default();
        for ms in 1..=100 {
            t.add(ms * 10);
        }
        assert!((450..=560).contains(&t.at(0.5)), "{}", t.at(0.5));
        assert!((810..=1000).contains(&t.at(0.9)), "{}", t.at(0.9));
        assert_eq!((t.at(1.0), t.times), (1000, 100));
        let mut one = Tally::default();
        one.add(523);
        assert_eq!((one.at(0.5), one.at(0.9)), (523, 523));
        let mut none = Tally::default();
        none.add(0);
        none.add(0);
        assert_eq!(none.at(0.5), 0);
        assert_eq!(Tally::default().at(0.5), 0);
        none.add(u32::MAX);
        assert_eq!(none.at(1.0), u32::MAX);
    }

    #[test]
    fn a_week_of_one_version() {
        let dir = std::env::temp_dir().join(format!("fsc-timings-{}", std::process::id()));
        let path = dir.join("timings.json");
        let loaded = |k: &mut Keeper| k.hearing = Some(Hearing { model: "one".into(), ..Hearing::default() });
        let mut k = Keeper::new(Some(path.clone()), "1.0.0");
        assert!(k.first);
        k.speaks_with("a voice", 2.0);
        for step in [Step::Ready, Step::FirstSound] {
            add(&mut k, step, 100);
        }
        // Still loading.
        assert_eq!(k.seen(10).all.steps.len(), 2);
        assert!(k.file.days.is_empty());
        loaded(&mut k);
        // Not started to the end yet, as without its models.
        assert!(Keeper::new(Some(path.clone()), "1.0.0").first);
        k.ready();
        assert!(k.soon);
        k.write(10);
        // Started again: it's all still there, and no longer the first time.
        let mut k = Keeper::new(Some(path.clone()), "1.0.0");
        assert!(!k.first);
        loaded(&mut k);
        add(&mut k, Step::Ready, 300);
        k.fresh.problems.insert(Problem::MicStopped.name().into(), 2);
        k.speaks_with("a voice", 2.0);
        assert!(k.seen(12).all.steps.contains_key(Step::FirstSound.name()));
        k.speaks_with("another", 1.0);
        let all = k.seen(12).all;
        assert!(!all.steps.contains_key(Step::FirstSound.name()));
        assert_eq!((all.steps[Step::Ready.name()].times, all.steps[Step::Ready.name()].longest_ms), (2, 300));
        assert_eq!(all.problems[Problem::MicStopped.name()], 2);
        // The first day's is a week old.
        assert_eq!(k.seen(17).all.steps[Step::Ready.name()].times, 1);
        k.write(17);
        // Another version's, or another model's, aren't mixed in.
        let mut k = Keeper::new(Some(path.clone()), "1.1.0");
        loaded(&mut k);
        assert!(k.first && k.seen(17).all.is_empty());
        let mut k = Keeper::new(Some(path.clone()), "1.0.0");
        k.hearing = Some(Hearing { model: "other".into(), ..Hearing::default() });
        assert!(k.seen(17).all.is_empty());
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn does_nothing_unless_begun() {
        took(Step::Ready, Duration::from_secs(1));
        went_wrong(Problem::MicStopped);
        ready();
        end();
        assert!(seen().is_none());
    }
}
