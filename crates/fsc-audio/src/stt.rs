//! Speech to text with whisper.cpp, on the GPU through Vulkan (AMD, Intel and
//! NVIDIA alike), else on the CPU.

use anyhow::{Context, Result, anyhow};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};
use fsc_core::models::SpeechModels;
use fsc_core::timings::{self, Problem, Step, took, went_wrong};
use crate::speeds::{self, FineCpu, SlowCpu, SlowGpu, Speeds};
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState};

/// Shared between the audio thread and wake-phrase transcriptions. One
/// whisper state is reused for every run, which also means runs take turns
/// (on the GPU they would anyway). The wake phrase may have a small model of
/// its own (`voice.wake_model`), so it's heard fast.
pub struct Stt {
    main: Model,
    wake: Option<Model>,
    /// "en", "de", ... or "auto".
    language: Mutex<String>,
    wake_phrase: Mutex<String>,
    /// The smaller model loaded because there's no GPU that's fast enough
    /// (its file name).
    pub cpu_fallback: Option<String>,
    /// The file name of the model that hears what's said.
    pub model: String,
    /// The CPU is slow enough for `voice.slow_cpu_model`, and it isn't
    /// downloaded: where it goes.
    pub wants: Option<PathBuf>,
    /// See `speech_first`.
    speech_first: AtomicBool,
    /// Where what's known of this PC's speed is kept, and as what.
    kept: Option<(PathBuf, String)>,
    /// This version hasn't checked that yet: see `check`.
    pub unchecked: bool,
    /// There's something to hear, so `check` gives way.
    wanted: AtomicBool,
    /// Runs there are for something heard.
    hearing: AtomicU32,
    /// Another takes this one's place: `check` is to end, and keep nothing.
    retired: AtomicBool,
    /// What it can turn to if these are slow (`voice.slow_cpu_model` on the
    /// CPU, the CPU's models on the GPU) is there.
    has_smaller: bool,
    /// The GPU's models, the small one (if any) and the main one, if it may
    /// be used.
    gpu_try: Option<(Option<PathBuf>, PathBuf)>,
}

/// A whisper model, ready to run.
struct Model {
    /// Its file's name.
    name: String,
    _ctx: WhisperContext,
    state: Mutex<WhisperState>,
    on_cpu: bool,
    /// It can skip most of the silence whisper pads each clip with
    /// (`window`): the least to go through for a brief clip.
    short_window: Option<usize>,
    /// How long the last run took, in ms.
    took: AtomicU32,
}

/// How much of its window a model goes through (if it's one that can skip some).
#[derive(Clone, Copy)]
enum Look {
    /// `window`.
    Usual,
    /// Only this much, and no second go at what comes out garbled.
    Glance(i32),
    /// The least, however quick this PC is: so times can be compared.
    Timed,
}

/// What to listen for in some audio.
#[derive(Clone, Copy)]
pub enum Listen {
    /// What was said, in the language spoken.
    Said,
    /// The same, heard in the wake phrase's language (by the wake phrase's
    /// model, if it has one): for spotting it.
    Wake,
    /// `Said` with no prompt: to check that an early spot of the wake phrase
    /// wasn't the prompt (which has it) echoed back.
    Unprompted,
    /// Said over our speech: short, and likely one of the spoken commands or
    /// a nod, which the prompt (in English) leans it toward.
    Over,
}

/// Dropped, it stops the run it was made for: nobody wants what that hears.
/// (Whisper looks at it between its two halves, so not at once.)
#[derive(Default)]
pub struct Wanted(Arc<AtomicBool>);

impl Wanted {
    /// For the run: true once it's to stop.
    pub fn stop(&self) -> Arc<AtomicBool> {
        self.0.clone()
    }
}

impl Drop for Wanted {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

thread_local! {
    /// The run on this thread was stopped: whisper.cpp logs that as an error.
    static STOPPED: Cell<bool> = const { Cell::new(false) };
}

/// whisper.cpp asks whether to stop. whisper-rs's own way to set this
/// (`set_abort_callback_safe`) reads its closure as the wrong type.
unsafe extern "C" fn stopped(stop: *mut std::ffi::c_void) -> bool {
    // SAFETY: `Model::run` passes an AtomicBool that outlives the run.
    let stop = unsafe { &*stop.cast::<AtomicBool>() }.load(Ordering::Relaxed);
    if stop {
        STOPPED.set(true);
    }
    stop
}

/// Longest a model may take over a moment of silence before a faster one is
/// used: the wake phrase's small model on the GPU (the main one takes about
/// five times as long), the main model there, and the CPU's. A laptop's
/// built-in graphics can be slower than its processor.
const SLOW_SMALL_ON_GPU: Duration = Duration::from_millis(600);
const SLOW_ON_GPU: Duration = Duration::from_millis(3000);
pub(crate) const SLOW_ON_CPU: Duration = Duration::from_millis(2000);

/// The longest a check for the wake phrase waits for the voice.
const SPEECH_FIRST_MAX: Duration = Duration::from_secs(2);

/// `Stt::ahead_after`: 0.4 s, or 0.8 s where a run takes longer than this.
/// People stop for less in the middle of a sentence, mostly.
const AHEAD_AFTER: usize = 16_000 * 2 / 5;
const AHEAD_AFTER_SLOW: usize = 16_000 * 4 / 5;
const AHEAD_QUICK_MS: u32 = 1500;

/// Tests: every run takes this long (ms), whatever the clock says, so what
/// goes by how quick whisper is (`ahead_after`) is the same on any machine.
#[cfg(test)]
static TOOK: AtomicU32 = AtomicU32::new(0);

#[cfg(test)]
pub(crate) fn pin_took(ms: u32) {
    TOOK.store(ms, Ordering::Relaxed);
}

/// The language the wake phrase is said in: English for FSC's own,
/// else the language spoken (a phrase of your own is in your language).
/// Whisper set to one language leaves out speech in another, so the phrase
/// is listened for in its own.
pub fn wake_language(phrase: &str, language: &str) -> String {
    if crate::wake::is_ours(phrase) {
        "en".into()
    } else {
        language.into()
    }
}

/// Biases whisper toward the wake phrase's spelling (and the names of the
/// system and desktop it runs on). English only: in another language whisper treats a prompt as
/// already said, dropping the phrase from what it hears, and reads it into
/// short answers ("Ja." heard as "Arch Linux, Hyprland."). Tested with real
/// models; the wake matcher's fuzziness covers the spelling instead.
pub(crate) fn prompt_for(language: &str, phrase: &str) -> String {
    if language == "en" {
        // The thinking sounds teach it to write them, as whisper writes
        // what its prompt looks like. They tell when someone isn't done
        // (`turn_words::ending`); without them the small models wrote the
        // "um" in "what's the weather like, um," 38% of the time, with
        // them 80% (Piper's voices). They're taken out of what's sent.
        format!(
            "Um, talking to my desktop assistant, {}, on {}. Uh, hmm, er,",
            crate::wake::named(phrase),
            fsc_core::system::spoken_names()
        )
    } else {
        String::new()
    }
}

/// For `Listen::Over`: the short things said over a reply, so a lone word is
/// heard as the command it was ("Wait." not "Right.").
pub(crate) const OVER_PROMPT: &str = "Stop. Wait. Go on. Louder. Quieter. Faster. Slower. Say that again. Mm-hm. Yeah.";

/// whisper.cpp found a GPU but couldn't start it, so it runs on the CPU.
static GPU_FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// whisper.cpp's and ggml's log: errors go to ours, the rest is dropped,
/// and a GPU that fails to start is noted for `device`.
unsafe extern "C" fn whisper_log(
    level: whisper_rs::whisper_rs_sys::ggml_log_level,
    text: *const std::os::raw::c_char,
    _: *mut std::os::raw::c_void,
) {
    use std::io::Write;
    if text.is_null() {
        return;
    }
    // SAFETY: ggml passes a NUL-terminated message, valid for this call.
    let text = unsafe { std::ffi::CStr::from_ptr(text) }.to_string_lossy();
    if text.contains("whisper_backend_init_gpu: failed to initialize") {
        GPU_FAILED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    if level == whisper_rs::whisper_rs_sys::ggml_log_level_GGML_LOG_LEVEL_ERROR && !STOPPED.get() {
        let _ = write!(std::io::stderr(), "whisper: {}", if text.ends_with('\n') { text.to_string() } else { format!("{text}\n") });
    }
}

/// The GPUs ggml can use (their names), in its order: whisper.cpp takes the first.
fn gpus() -> Vec<String> {
    use std::ffi::CStr;
    use whisper_rs::whisper_rs_sys as sys;
    let mut gpus = Vec::new();
    // SAFETY: ggml's device registry is static once whisper.cpp is loaded;
    // these only read it, and the names live as long as the registry.
    unsafe {
        for i in 0..sys::ggml_backend_dev_count() {
            let dev = sys::ggml_backend_dev_get(i);
            let kind = sys::ggml_backend_dev_type(dev);
            if kind == sys::ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_GPU
                || kind == sys::ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_IGPU
            {
                let desc = sys::ggml_backend_dev_description(dev);
                let name = if desc.is_null() { sys::ggml_backend_dev_name(dev) } else { desc };
                gpus.push(if name.is_null() { "?".into() } else { CStr::from_ptr(name).to_string_lossy().into_owned() });
            }
        }
    }
    gpus
}

/// The GPU whisper.cpp runs on: the first it lists (its default device).
fn gpu_name() -> String {
    match gpus().split_first() {
        None => "no GPU".into(),
        Some((first, [])) => first.clone(),
        Some((first, rest)) => format!("{first} (also found: {})", rest.join(", ")),
    }
}

fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn gpu_failed() -> bool {
    GPU_FAILED.load(std::sync::atomic::Ordering::Relaxed)
}

/// `Model::time` when whisper couldn't run at all: not quick, so no use, but
/// nothing to remember either.
const FAILED: Duration = Duration::from_secs(999);

/// This much memory, and the GPU's big model can be tried in the background.
const ROOMY_GB: u32 = 12;

/// Why whisper isn't on the GPU.
enum NoGpu {
    /// It took this long over a moment of silence, with the wake phrase's
    /// small model (true) or the main one.
    Slow(Duration, bool),
    Other(String),
}

thread_local! {
    /// This thread is analyzing, not starting: its steps aren't the start's.
    static ANALYZING: Cell<bool> = const { Cell::new(false) };
}

/// Do `f`, a step of the start.
fn timed<T>(step: Step, f: impl FnOnce() -> T) -> T {
    let t = Instant::now();
    let done = f();
    if !ANALYZING.get() {
        took(step, t.elapsed());
    }
    done
}

/// The usual models on the GPU. `Err` says why the CPU should do it: the GPU
/// didn't start or, when there are smaller models to turn to, is too slow or
/// can't hold them. `known`: it was fast enough before.
fn load_on_gpu(m: &SpeechModels, known: bool) -> Result<std::result::Result<(Model, Option<Model>), NoGpu>> {
    let didnt_start = || Ok(Err(NoGpu::Other(format!("{} didn't start (whisper's error is above)", gpu_name()))));
    let too_slow = |t: Duration, with_small: bool| match t {
        FAILED => Ok(Err(NoGpu::Other(format!("whisper's first run failed on {}", gpu_name())))),
        t => Ok(Err(NoGpu::Slow(t, with_small))),
    };
    let has_smaller = m.cpu.as_ref().is_some_and(|(p, _)| p.exists());
    // The small one first: if that's slow, the big one needn't be tried,
    // which could take half a minute.
    let wake = m.wake.as_deref().and_then(|p| match timed(Step::StartWakeModel, || Model::load(p, true)) {
        Ok(w) => Some(w),
        Err(e) => {
            went_wrong(Problem::WakeModel);
            eprintln!("fsc: wake phrase model unavailable ({e:#}); the main model listens for it");
            None
        }
    });
    if gpu_failed() {
        return didnt_start();
    }
    if let Some(w) = &wake {
        let t = timed(Step::StartWakeTest, || w.time(SLOW_SMALL_ON_GPU, known, &AtomicBool::new(false)));
        if has_smaller && t > SLOW_SMALL_ON_GPU {
            return too_slow(t, true);
        }
    }
    let main = match timed(Step::StartMainModel, || Model::load(&m.main, true)) {
        Ok(main) => main,
        Err(e) if has_smaller => return Ok(Err(NoGpu::Other(format!("{e:#} (on {})", gpu_name())))),
        Err(e) => return Err(e),
    };
    if gpu_failed() {
        return didnt_start();
    }
    let t = timed(Step::StartMainTest, || main.time(SLOW_ON_GPU, known, &AtomicBool::new(false)));
    if has_smaller && t > SLOW_ON_GPU {
        return too_slow(t, false);
    }
    Ok(Ok((main, wake)))
}

/// The CPU's models: the smaller pair if it's downloaded, or the slow PC's
/// one if that's still slow. The paths are the main one's, and the slow PC's
/// if it's called for but isn't there (`Stt::wants`). `speeds`: what's known
/// from before, which is gone by, and what's found out now.
fn load_on_cpu(m: &SpeechModels, speeds: &mut Speeds) -> Result<(Model, Option<Model>, PathBuf, Option<PathBuf>)> {
    let slow = m.slow.as_ref().filter(|p| p.exists());
    if let Some(known) = speeds.cpu
        && let Some(p) = slow
        && let Ok(mut smaller) = timed(Step::StartMainModel, || Model::load(p, false))
    {
        smaller.fit(known.smaller);
        eprintln!("fsc: using {} ({:.1}s for a word when last timed; the bigger one is too slow here: voice.slow_cpu_model)", file_name(p), known.smaller.as_secs_f32());
        return Ok((smaller, None, p.clone(), None));
    }
    speeds.cpu = None;
    // Nothing's known: the smallest first. Where that's slow the next one up
    // needn't be tried, which could take ten seconds.
    if speeds.cpu_fine.is_none()
        && let Some(p) = slow
        && let Some((bigger, _)) = m.cpu.as_ref().filter(|(p, _)| p.exists())
        && let Ok(mut smaller) = timed(Step::StartMainModel, || Model::load(p, false))
    {
        let t = timed(Step::StartMainTest, || smaller.time(SLOW_ON_CPU.div_f32(speeds::SMALL_TO_BASE), false, &AtomicBool::new(false)));
        if t < FAILED
            && let Some(plainly) = SlowCpu::plainly(bigger, p, t)
        {
            smaller.fit(t);
            speeds.cpu = Some(plainly);
            eprintln!("fsc: {} takes {:.1}s here for a word, so the bigger one would be too slow (voice.slow_cpu_model)", file_name(p), t.as_secs_f32());
            return Ok((smaller, None, p.clone(), None));
        }
    }
    let small = m.cpu.as_ref().filter(|(p, _)| p.exists()).and_then(|(p, wake)| match timed(Step::StartMainModel, || Model::load(p, false)) {
        Ok(model) => Some((model, p.clone(), wake.as_deref())),
        Err(e) => {
            eprintln!("fsc: voice.cpu_model {} didn't load ({e:#}); using {} instead", p.display(), m.main.display());
            None
        }
    });
    let (mut main, path, wake) = match small {
        Some(s) => s,
        None => (timed(Step::StartMainModel, || Model::load(&m.main, false))?, m.main.clone(), m.wake.as_deref()),
    };
    let known = speeds.cpu_fine.take();
    let time = |model: &Model, step, limit| timed(step, || model.time(limit, false, &AtomicBool::new(false)));
    let t = known.map_or_else(|| time(&main, Step::StartMainTest, SLOW_ON_CPU), |k| k.main);
    main.fit(t);
    if known.is_none()
        && t > SLOW_ON_CPU
        && let Some(p) = slow
    {
        // Two at once would take the memory of both.
        drop(main);
        match timed(Step::StartMainModel, || Model::load(p, false)) {
            Ok(mut smaller) => {
                // The better of two, as it's what later starts go by.
                let twice = [(); 2].map(|()| time(&smaller, Step::StartMainTest, Duration::MAX / 4));
                let smaller_t = twice[0].min(twice[1]);
                smaller.fit(smaller_t);
                speeds.cpu = (t < FAILED && smaller_t < FAILED).then_some(SlowCpu { bigger: t, smaller: smaller_t });
                eprintln!(
                    "fsc: {} takes {:.1}s here even for a word; using {} instead ({:.1}s; voice.slow_cpu_model)",
                    file_name(&path),
                    t.as_secs_f32(),
                    file_name(p),
                    smaller_t.as_secs_f32()
                );
                return Ok((smaller, None, p.clone(), None));
            }
            Err(e) => eprintln!("fsc: voice.slow_cpu_model {} didn't load: {e:#}", p.display()),
        }
        main = timed(Step::StartMainModel, || Model::load(&path, false))?;
        main.fit(t);
    }
    let mut wake_t = None;
    let wake = wake.and_then(|p| match timed(Step::StartWakeModel, || Model::load(p, false)) {
        Ok(mut w) => {
            let t = known.and_then(|k| k.wake).unwrap_or_else(|| time(&w, Step::StartWakeTest, Duration::MAX / 4));
            w.fit(t);
            wake_t = Some(t);
            Some(w)
        }
        Err(e) => {
            went_wrong(Problem::WakeModel);
            eprintln!("fsc: wake phrase model unavailable ({e:#}); the main model listens for it");
            None
        }
    });
    let wants = m.slow.clone().filter(|p| t > SLOW_ON_CPU && !p.exists());
    if wants.is_none() && t < FAILED && wake_t.is_none_or(|t| t < FAILED) {
        speeds.cpu_fine = Some(FineCpu { main: t, wake: wake_t });
    }
    Ok((main, wake, path, wants))
}

impl Stt {
    /// `m.wake`: the wake phrase's own model, if it has one. If that one
    /// can't be loaded, the main model listens for the phrase too. Without a
    /// GPU, or with one that's too slow, `m.cpu`'s smaller pair is used
    /// instead, or `m.slow` on a slow CPU, if they're downloaded. The models
    /// come warmed up (the first run compiles the GPU's shaders).
    pub fn load(m: &SpeechModels, language: &str, gpu: bool, wake_phrase: &str) -> Result<Self> {
        Self::load_knowing(m, language, gpu, wake_phrase, None)
    }

    /// `load`, with what was too slow for this PC kept in `file`, so finding
    /// that out again doesn't hold up every start.
    pub fn load_knowing(m: &SpeechModels, language: &str, gpu: bool, wake_phrase: &str, file: Option<&Path>) -> Result<Self> {
        // SAFETY: `whisper_log` is a plain function that never unwinds.
        unsafe { whisper_rs::whisper_rs_sys::whisper_log_set(Some(whisper_log), std::ptr::null_mut()) };
        GPU_FAILED.store(false, std::sync::atomic::Ordering::Relaxed);
        // The first to ask starts the graphics driver.
        let gpus = timed(Step::StartGpu, || {
            crate::cpu::use_best();
            gpus()
        });
        let key = file.map(|_| speeds::key(m, &gpu_name())).unwrap_or_default();
        let known = file.map(|f| Speeds::read(f, &key)).unwrap_or_default();
        let mut speeds = known.clone();
        let on_gpu = if !gpu {
            Err(("voice.gpu is off".to_string(), "turned off"))
        } else if gpus.is_empty() {
            Err(("no Vulkan GPU found (is your graphics driver's Vulkan package installed?)".into(), "none found"))
        } else if let Some(g) = known.gpu.filter(|g| g.sure) {
            Err((format!("{} was too slow for it ({:.1}s) when last tried", gpu_name(), g.took.as_secs_f32()), "too slow"))
        } else {
            load_on_gpu(m, known.gpu_fine)?.map_err(|why| match why {
                NoGpu::Other(why) => (why, "didn't start"),
                NoGpu::Slow(t, with_small) => {
                    speeds.gpu_was_slow(t, with_small);
                    (format!("{} is too slow for it ({:.1}s)", gpu_name(), t.as_secs_f32()), "too slow")
                }
            })
        };
        let gpu_problem = on_gpu.as_ref().err().map(|(_, short)| *short);
        let (main, wake, path, wants) = match on_gpu {
            Ok((main, wake)) => {
                // It was only busy last time, if it was slow.
                (speeds.gpu, speeds.gpu_fine) = (None, true);
                eprintln!("fsc: speech recognition runs on the GPU: {}", gpu_name());
                (main, wake, m.main.clone(), None)
            }
            Err((why, _)) => {
                eprintln!("fsc: speech recognition runs on the CPU: {why}");
                eprintln!("fsc: its CPU code uses {}, with {} threads", crate::cpu::features(), crate::cpu::threads());
                let (main, wake, path, wants) = load_on_cpu(m, &mut speeds)?;
                if path != m.main {
                    eprintln!("fsc: speech is heard by the smaller {} (voice.cpu_model; \"\" keeps {})", file_name(&path), file_name(&m.main));
                } else if m.cpu.is_some() {
                    eprintln!("fsc: {} is slow there; `fsc fetch-models` gets the smaller voice.cpu_model", file_name(&path));
                }
                (main, wake, path, wants)
            }
        };
        let unchecked = file.is_some() && !speeds.is_checked();
        if let Some(f) = file
            && speeds != known
        {
            speeds.write(f, &key);
        }
        let there = |p: &Option<PathBuf>| p.as_ref().is_some_and(|p| p.exists());
        let has_smaller = if main.on_cpu { there(&m.slow) } else { m.cpu.as_ref().is_some_and(|(p, _)| p.exists()) };
        timings::hearing(timings::Hearing {
            gpu: (!gpus.is_empty()).then(gpu_name),
            gpu_problem,
            cpu_code: gpu_problem.map(|_| crate::cpu::features()),
            model: file_name(&path),
            wake_model: wake.as_ref().map(|w| w.name.clone()),
        });
        Ok(Self {
            main,
            wake,
            language: Mutex::new(language.to_string()),
            wake_phrase: Mutex::new(wake_phrase.to_string()),
            cpu_fallback: (path != m.main).then(|| file_name(&path)),
            model: file_name(&path),
            wants,
            speech_first: AtomicBool::new(false),
            kept: file.map(|f| (f.to_path_buf(), key)),
            unchecked,
            wanted: AtomicBool::new(false),
            hearing: AtomicU32::new(0),
            retired: AtomicBool::new(false),
            has_smaller,
            gpu_try: gpu.then(|| (m.wake.clone(), m.main.clone())),
        })
    }

    /// `load_knowing`, with everything found out afresh, and that kept in
    /// `file`: the user asked, so the PC isn't busy with something else.
    pub fn analyze(m: &SpeechModels, language: &str, gpu: bool, wake_phrase: &str, file: Option<&Path>) -> Result<Self> {
        if let Some(f) = file {
            let _ = std::fs::remove_file(f);
        }
        ANALYZING.set(true);
        let done = Self::load_knowing(m, language, gpu, wake_phrase, file);
        ANALYZING.set(false);
        let mut stt = done?;
        if let Some((file, key)) = &stt.kept {
            let mut found = Speeds::read(file, key);
            found.gpu = found.gpu.map(|g| SlowGpu { sure: true, ..g });
            found.checked();
            found.write(file, key);
        }
        stt.unchecked = false;
        Ok(stt)
    }

    /// Whether what's known of this PC's speed is still so, timing the models
    /// in use again: once for each version (`unchecked`), in the background.
    /// The new times are kept. If something else would be best now, that's for
    /// the next start to find out, and it's checked again after that. `false`:
    /// there was something to hear, so it isn't done.
    pub fn check(&self) -> bool {
        let Some((file, key)) = &self.kept else { return true };
        self.wanted.store(false, Ordering::SeqCst);
        if self.hearing.load(Ordering::SeqCst) > 0 || self.ended() {
            return false;
        }
        let mut known = Speeds::read(file, key);
        // `None`: there's something to hear.
        let time = |model: &Model, limit| {
            let t = model.time(limit, false, &self.wanted);
            (!self.ended()).then_some(t)
        };
        // Starts go by these: the better of two, as the PC may be busy. (Over
        // the limit, it's the best of a few already.)
        let twice = |model: &Model, limit| match time(model, limit)? {
            t if t > limit => Some(t),
            t => Some(t.min(time(model, limit)?)),
        };
        let mut same = true;
        if self.main.on_cpu {
            let Some(t) = twice(&self.main, SLOW_ON_CPU) else { return false };
            if t >= FAILED {
                return true; // says nothing about its speed
            }
            if let Some(slow) = known.cpu {
                let slower = known.slower_again(speeds::much_slower(slow.smaller, t));
                known.cpu = slow.again(t, slower);
                same = known.cpu.is_some();
            } else if t > SLOW_ON_CPU && self.has_smaller {
                known.cpu_fine = None;
                same = false;
            } else if let Some(fine) = known.cpu_fine {
                let wake = match &self.wake {
                    Some(w) => match twice(w, Duration::MAX / 4) {
                        Some(t) => Some(t).filter(|t| *t < FAILED),
                        None => return false,
                    },
                    None => None,
                };
                let slower = known.slower_again(fine.much_slower(t, wake));
                known.cpu_fine = Some(fine.again(t, wake, slower));
            }
            // The driver may have been updated too.
            if let Some(slow) = known.gpu.filter(|g| g.sure) {
                match self.try_gpu(slow, time) {
                    Some(now) => {
                        known.gpu = now;
                        same &= now.is_some();
                    }
                    None if self.retired.load(Ordering::SeqCst) => return false,
                    // Loading its models again and again is too much to do
                    // beside someone's work: after the next start, then.
                    None => {
                        known.write(file, key);
                        eprintln!("fsc: checked how fast speech recognition is here, but not on the GPU, as there was something to hear");
                        return true;
                    }
                }
            }
        } else {
            known.slower = false; // about the CPU
            for (model, limit) in self.wake.iter().map(|w| (w, SLOW_SMALL_ON_GPU)).chain([(&self.main, SLOW_ON_GPU)]) {
                let Some(t) = time(model, limit) else { return false };
                if t > limit && self.has_smaller {
                    known.gpu_fine = false;
                    same = false;
                }
            }
        }
        if self.retired.load(Ordering::SeqCst) {
            return false;
        }
        known.slower &= same; // if not, it's all found out afresh
        // Slower for the first time: the next start's check says if it stays so.
        if same && !known.slower {
            known.checked();
        }
        let found = match same {
            true if known.slower => "slower just now, so it's checked again after the next start",
            true => "as before",
            false => "not as before, so the next start finds out what's best",
        };
        known.write(file, key);
        eprintln!("fsc: checked how fast speech recognition is here: {found}");
        true
    }

    /// `check` is to end.
    fn ended(&self) -> bool {
        self.wanted.load(Ordering::SeqCst) || self.retired.load(Ordering::SeqCst)
    }

    /// Whether the GPU, once `slow`, still is (`Some(None)`: no). With both
    /// models at once, as a start has them. `None`: there's something to hear.
    fn try_gpu(&self, slow: SlowGpu, time: impl Fn(&Model, Duration) -> Option<Duration>) -> Option<Option<SlowGpu>> {
        let Some((small, main)) = &self.gpu_try else { return Some(Some(slow)) };
        // The big model comes beside the CPU's, and a laptop's GPU has no
        // memory of its own. Without it, being quick with the small one is
        // enough to have the next start try both.
        let roomy = fsc_core::system::memory_gb().is_some_and(|gb| gb >= ROOMY_GB);
        if !roomy && !slow.with_small {
            return Some(Some(slow));
        }
        let small = small.iter().filter(|p| p.exists()).map(|p| (p, SLOW_SMALL_ON_GPU, true));
        let mut loaded = Vec::new();
        for (path, limit, with_small) in small.chain(roomy.then_some((main, SLOW_ON_GPU, false))) {
            GPU_FAILED.store(false, Ordering::Relaxed);
            let model = Model::load(path, true);
            if self.ended() {
                return None;
            }
            // It doesn't run there at all: as good as slow.
            let Some(model) = model.ok().filter(|_| !gpu_failed()) else { return Some(Some(slow)) };
            match time(&model, limit)? {
                FAILED => return Some(Some(slow)),
                took if took > limit => return Some(Some(SlowGpu { took, sure: true, with_small })),
                _ => loaded.push(model),
            }
        }
        // (Nothing tried: nothing learned.)
        Some(loaded.is_empty().then_some(slow))
    }

    /// Another takes this one's place: end a `check` there is.
    pub fn retire(&self) {
        self.retired.store(true, Ordering::SeqCst);
        self.wanted.store(true, Ordering::SeqCst);
    }

    /// There's something to hear, until this is dropped.
    fn heed(&self) -> impl Drop + '_ {
        struct Heeding<'a>(&'a AtomicU32);
        impl Drop for Heeding<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::SeqCst);
            }
        }
        self.hearing.fetch_add(1, Ordering::SeqCst);
        self.wanted.store(true, Ordering::SeqCst);
        Heeding(&self.hearing)
    }

    /// The voice is about to run out of things to say: on the CPU, which
    /// they share, checks for the wake phrase wait for it (`wait_for_speech`).
    pub fn speech_first(&self, on: bool) {
        self.speech_first.store(on, Ordering::Relaxed);
    }

    /// Before a check for the wake phrase. Not for long, so talking over a
    /// reply always works.
    pub fn wait_for_speech(&self) {
        let t = Instant::now();
        while self.main.on_cpu && self.speech_first.load(Ordering::Relaxed) && t.elapsed() < SPEECH_FIRST_MAX {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn set_wake_phrase(&self, phrase: &str) {
        *self.wake_phrase.lock().unwrap_or_else(|e| e.into_inner()) = phrase.to_string();
    }

    /// Recognise `language` ("de", or "auto") from now on.
    pub fn set_language(&self, language: &str) {
        *self.language.lock().unwrap_or_else(|e| e.into_inner()) = language.to_string();
    }

    fn languages(&self) -> (String, String) {
        let language = self.language.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let phrase = self.wake_phrase.lock().unwrap_or_else(|e| e.into_inner()).clone();
        (language, phrase)
    }

    /// The language recognised ("de", "auto", ...).
    pub fn language(&self) -> String {
        self.languages().0
    }

    /// The wake phrase is said in another language than the rest.
    pub fn wake_differs(&self) -> bool {
        let (language, phrase) = self.languages();
        wake_language(&phrase, &language) != language
    }

    /// What was said, in the language spoken. `pcm`: mono f32 at 16 kHz.
    pub fn transcribe(&self, pcm: &[f32]) -> Result<String> {
        self.hear(Listen::Said, pcm, &AtomicBool::new(false))
    }

    /// See `Listen::Wake`.
    pub fn transcribe_wake(&self, pcm: &[f32]) -> Result<String> {
        self.hear(Listen::Wake, pcm, &AtomicBool::new(false))
    }

    /// Transcribe `pcm`, unless `stop` is set first (an error).
    pub fn hear(&self, what: Listen, pcm: &[f32], stop: &AtomicBool) -> Result<String> {
        let _heed = self.heed();
        let (language, phrase) = self.languages();
        match what {
            Listen::Said => self.main.run(pcm, &language, &prompt_for(&language, &phrase), stop),
            Listen::Unprompted => self.main.run(pcm, &language, "", stop),
            Listen::Over => {
                let prompt = if language == "en" { OVER_PROMPT.to_string() } else { prompt_for(&language, &phrase) };
                self.main.run(pcm, &language, &prompt, stop)
            }
            Listen::Wake => {
                let language = wake_language(&phrase, &language);
                self.wake.as_ref().unwrap_or(&self.main).run(pcm, &language, &prompt_for(&language, &phrase), stop)
            }
        }
    }

    /// How long a pause, in samples, is worth transcribing what came before
    /// it, though the user may carry on: then that was for nothing, and it
    /// holds up the real one until whisper can stop.
    pub fn ahead_after(&self) -> usize {
        let slow = self.main.took.load(Ordering::Relaxed) > AHEAD_QUICK_MS;
        if slow { AHEAD_AFTER_SLOW } else { AHEAD_AFTER }
    }

    /// A quick look through speech that goes on and on (a TV, a call) for
    /// the wake phrase, at half the work of `Listen::Wake`: if this is
    /// `wake::nearly` the phrase, hear it properly. `None` where it wouldn't
    /// save anything, or hasn't been tried: on the GPU, or without a prompt.
    pub fn glance(&self, pcm: &[f32], stop: &AtomicBool) -> Option<Result<String>> {
        let _heed = self.heed();
        let (language, phrase) = self.languages();
        let language = wake_language(&phrase, &language);
        let prompt = prompt_for(&language, &phrase);
        let model = self.wake.as_ref().unwrap_or(&self.main);
        let steps = glance_window(pcm.len());
        let worth_it = !prompt.is_empty() && model.short_window.is_some_and(|brief| steps < window(pcm.len(), brief));
        worth_it.then(|| model.run_in(pcm, &language, &prompt, stop, Look::Glance(steps)).map(|(text, _)| text))
    }

    /// `transcribe_wake` with another prompt: for the false-wake probe.
    #[cfg(test)]
    pub(crate) fn transcribe_wake_prompted(&self, pcm: &[f32], prompt: &str) -> Result<String> {
        let (language, phrase) = self.languages();
        let language = wake_language(&phrase, &language);
        self.wake.as_ref().unwrap_or(&self.main).run(pcm, &language, prompt, &AtomicBool::new(false))
    }

    /// Go through whisper's whole window (`None`), or only what the speech
    /// needs, with at least this much for a brief clip.
    #[cfg(test)]
    pub(crate) fn set_short_window(&mut self, brief: Option<usize>) {
        self.main.short_window = brief;
    }

    pub fn on_gpu(&self) -> bool {
        !self.main.on_cpu
    }

    /// The wake phrase has a (smaller) model of its own: what's said after
    /// it is heard again with the main one.
    pub fn separate_wake(&self) -> bool {
        self.wake.is_some()
    }
}

impl Model {
    fn load(path: &Path, gpu: bool) -> Result<Self> {
        let mut params = WhisperContextParameters::default();
        params.use_gpu(gpu).flash_attn(gpu);
        let ctx = WhisperContext::new_with_params(path, params)
            .map_err(|e| anyhow!("{e}"))
            .with_context(|| format!("loading {}", path.display()))?;
        let state = ctx.create_state().map_err(|e| anyhow!("{e}"))?;
        // On the GPU it's fast enough as it is.
        let short_window = (!gpu && fsc_core::models::is_small(path)).then_some(LEAST_WINDOW);
        Ok(Self { name: file_name(path), _ctx: ctx, state: Mutex::new(state), on_cpu: !gpu, short_window, took: AtomicU32::new(0) })
    }

    /// How long it takes over a second of silence, after a first run to warm
    /// up. Over `limit`, the best of a few: the PC may be busy, as it is
    /// when you've just signed in. `known`: it's been under it before, so if
    /// the first run is too, that will do. Setting `stop` ends it, and what it
    /// says then is of no use.
    fn time(&self, limit: Duration, known: bool, stop: &AtomicBool) -> Duration {
        let once = || {
            match self.run_in(&[0.0; 16_000], "en", "", stop, Look::Timed) {
                Ok((_, t)) => t,
                Err(_) if stop.load(Ordering::Relaxed) => FAILED,
                Err(e) => {
                    eprintln!("fsc: whisper's first run failed: {e:#}");
                    FAILED
                }
            }
        };
        let first = once();
        // On the CPU there's nothing to warm up; and when it's nowhere near,
        // another go would only hold up the start.
        if (self.on_cpu && (first <= limit || first > limit * 2)) || (known && first <= limit) {
            return first;
        }
        let mut best = once();
        if best > limit {
            best = best.min(once());
        }
        if self.on_cpu { best.min(first) } else { best }
    }

    /// Use as much of the window for brief clips as there's time for, `t`
    /// being what `time` said, now or at an earlier start.
    fn fit(&mut self, t: Duration) {
        self.took.store(t.as_millis().try_into().unwrap_or(u32::MAX), Ordering::Relaxed);
        if let Some(brief) = &mut self.short_window {
            *brief = brief_window(t);
        }
    }

    fn run(&self, pcm: &[f32], language: &str, prompt: &str, stop: &AtomicBool) -> Result<String> {
        self.run_in(pcm, language, prompt, stop, Look::Usual).map(|(text, _)| text)
    }

    /// What's heard, and how long that took (not counting other runs waited for).
    fn run_in(&self, pcm: &[f32], language: &str, prompt: &str, stop: &AtomicBool, look: Look) -> Result<(String, Duration)> {
        let mut p = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        p.set_language((language != "auto" && !language.is_empty()).then_some(language));
        let threads = crate::cpu::threads();
        p.set_n_threads(if self.on_cpu { threads } else { threads.min(4) });
        p.set_no_timestamps(true);
        p.set_no_context(true);
        p.set_suppress_blank(true);
        p.set_suppress_nst(true);
        p.set_print_progress(false);
        p.set_print_realtime(false);
        p.set_print_special(false);
        p.set_print_timestamps(false);
        // Bias spelling toward the wake phrase.
        if !prompt.is_empty() {
            p.set_initial_prompt(prompt);
        }

        // whisper wants at least ~1 s of audio; pad short clips with silence.
        let mut audio = pcm.to_vec();
        if audio.len() < 16_000 + 1_600 {
            audio.resize(16_000 + 1_600, 0.0);
        }
        if let Some(brief) = self.short_window {
            p.set_audio_ctx(match look {
                Look::Usual => window(audio.len(), brief),
                Look::Glance(steps) => steps,
                Look::Timed => window(audio.len(), LEAST_WINDOW),
            });
        }
        let glance = matches!(look, Look::Glance(_));
        if glance {
            p.set_temperature_inc(0.0);
            p.set_max_tokens(40);
        }
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if stop.load(Ordering::Relaxed) {
            return Err(anyhow!("not wanted any more"));
        }
        // SAFETY: `stopped` only reads `stop`, which outlives the run, and
        // whisper.cpp keeps neither after it.
        unsafe {
            p.set_abort_callback(Some(stopped));
            p.set_abort_callback_user_data(std::ptr::from_ref(stop).cast_mut().cast());
        }
        STOPPED.set(false);
        let t = Instant::now();
        let ran = state.full(p, &audio);
        STOPPED.set(false);
        ran.map_err(|e| anyhow!("{e}"))?;
        let ran_for = t.elapsed();
        if !glance {
            let took = ran_for.as_millis() as u32;
            #[cfg(test)]
            let took = match TOOK.load(Ordering::Relaxed) {
                0 => took,
                pinned => pinned,
            };
            self.took.store(took, Ordering::Relaxed);
        }

        let mut text = String::new();
        for seg in state.as_iter() {
            if let Ok(s) = seg.to_str_lossy() {
                text.push_str(&s);
            }
        }
        Ok((drop_prompt(&clean(&text), prompt), ran_for))
    }
}

/// The whole of whisper's window, 30 seconds, in its own steps of 20 ms.
const WHOLE_WINDOW: usize = 1500;

/// The least of it a model goes through.
pub(crate) const LEAST_WINDOW: usize = 512;

/// Clips shorter than this are "brief": a yes or no, or the wake phrase.
const BRIEF: usize = 16_000 * 5 / 2;

/// How much of its window whisper needs for `samples` of audio (0: all of
/// it). It fills the rest with silence, which takes as long to go through as
/// speech, so most of the work on a question is for nothing. Some silence is
/// kept: whisper was taught with it, and large models say things twice
/// without, so only small ones do this. Sentences are heard as well this way,
/// but single words a little worse (`short_window_hears_as_well`), so brief
/// clips get more: `brief`, whatever this PC has time for.
fn window(samples: usize, brief: usize) -> i32 {
    let least = if samples < BRIEF { brief } else { LEAST_WINDOW };
    let steps = (samples.div_ceil(320) + 128).next_multiple_of(64).max(least);
    if steps < WHOLE_WINDOW { steps as i32 } else { 0 }
}

/// How much of its window whisper gets for a glance at `samples` of audio:
/// them, and a second of silence. Words come out worse than with `window`,
/// but the phrase is still like itself.
fn glance_window(samples: usize) -> i32 {
    (samples.div_ceil(320) + 50).next_multiple_of(64) as i32
}

/// The most of its window a model has time for on a brief clip, when
/// `LEAST_WINDOW` of it takes `t`: about a second's worth. (How much longer
/// each takes is as measured on a few cores.)
fn brief_window(t: Duration) -> usize {
    [(WHOLE_WINDOW, 3.7), (1024, 2.2), (768, 1.5)]
        .into_iter()
        .find(|&(_, times)| t.mul_f32(times) <= Duration::from_millis(1100))
        .map_or(LEAST_WINDOW, |(steps, _)| steps)
}

/// Whole lines whisper invents on short or quiet clips, learned from video
/// subtitles: outros and subtitle credits. A sentence that is one of these
/// (mostly: see `invented`) is dropped, so it's never sent as a question.
const INVENTED: &[&str] = &[
    "thanks for watching",
    "thank you for watching",
    "thank you so much for watching",
    "please subscribe",
    "subtitles by the amara.org community",
    "untertitel im auftrag des zdf",
    "untertitel der amara.org-community",
    "sous-titres réalisés par la communauté d'amara.org",
    "hãy subscribe cho kênh ghiền mì gõ để không bỏ lỡ những video hấp dẫn",
    "cảm ơn các bạn đã theo dõi",
    "시청해주셔서 감사합니다",
    "구독과 좋아요 부탁드립니다",
    "请不吝点赞 订阅 转发 打赏支持明镜与点点栏目",
    "字幕由amara.org社区提供",
    "谢谢观看",
    "terima kasih telah menonton",
    "jangan lupa subscribe",
];

/// Drop whisper's non-speech annotations like "[BLANK_AUDIO]" or "(wind
/// blowing)", and the lines it invents.
fn clean(s: &str) -> String {
    let s = &drop_invented(s);
    let mut out = String::with_capacity(s.len());
    let mut depth = 0usize;
    for c in s.chars() {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Letters and digits only, lower case, no spaces: how lines are compared.
fn squashed(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| fsc_core::lang::is_word_char(*c)).collect()
}

/// `sentence` is an `INVENTED` line: it starts with one that makes up most
/// of it, or is the start of one, long enough not to be a few real words.
/// "Thank you for watching the kids, remind me at five" is kept.
fn invented(sentence: &str) -> bool {
    let s = squashed(sentence);
    let n = fsc_core::lang::weight(&s);
    INVENTED.iter().any(|line| {
        let line = squashed(line);
        let m = fsc_core::lang::weight(&line);
        // The start of a line only counts when it's most of it: "Thank you
        // so much." is someone thanking, not an outro.
        (s.starts_with(&line) && m * 10 >= n * 7) || (line.starts_with(&s) && n >= 16 && n * 4 >= m * 3)
    })
}

/// `s` without its invented sentences. A sentence ends at ".", "!", "?" or
/// "।" followed by a space or the end (so "Amara.org" stays whole), or at
/// Chinese "。！？".
fn drop_invented(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut kept = String::new();
    let mut sentence = String::new();
    for (i, &c) in chars.iter().enumerate() {
        sentence.push(c);
        let next_blank = chars.get(i + 1).is_none_or(|n| n.is_whitespace());
        if matches!(c, '。' | '！' | '？') || (matches!(c, '.' | '!' | '?' | '।') && next_blank) {
            if !invented(&sentence) {
                kept.push_str(&sentence);
            }
            sentence.clear();
        }
    }
    if !invented(&sentence) {
        kept.push_str(&sentence);
    }
    kept
}

/// Words of the prompt's start that, heard in a row, are whisper saying the
/// prompt back: "Talking to my desktop assistant".
const PROMPT_ECHO_WORDS: usize = 5;

/// `s` without the prompt said back. Given almost nothing to hear (a click,
/// a breath), whisper can answer with its prompt, which holds the wake
/// phrase: on 2026-12-10 that woke FSC with nobody speaking. Any run of
/// words that is the prompt, or its first `PROMPT_ECHO_WORDS` or more, goes;
/// case and punctuation aside. Words around it stay.
fn drop_prompt(s: &str, prompt: &str) -> String {
    let key = |w: &str| w.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let want: Vec<String> = prompt.split_whitespace().map(key).filter(|w| !w.is_empty()).collect();
    if want.is_empty() {
        return s.to_string();
    }
    let need = want.len().min(PROMPT_ECHO_WORDS);
    let words: Vec<&str> = s.split_whitespace().collect();
    // The words with letters in them, by index into `words`.
    let keyed: Vec<(usize, String)> = words.iter().enumerate().map(|(i, w)| (i, key(w))).filter(|(_, k)| !k.is_empty()).collect();
    let mut dropped = vec![false; words.len()];
    let mut i = 0;
    while i < keyed.len() {
        let run = keyed[i..].iter().zip(&want).take_while(|((_, k), w)| k == *w).count();
        if run >= need {
            for (w, _) in &keyed[i..i + run] {
                dropped[*w] = true;
            }
            i += run;
        } else {
            i += 1;
        }
    }
    if !dropped.contains(&true) {
        return s.to_string();
    }
    words.iter().zip(&dropped).filter(|(_, d)| !**d).map(|(w, _)| *w).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    const PROMPT: &str = "Talking to my desktop assistant, Fishsticks and Custard, on Arch Linux and Hyprland.";

    #[test]
    fn the_prompt_said_back_is_dropped() {
        let heard = |s: &str| super::drop_prompt(s, PROMPT);
        // What woke it on 2026-12-10, with nobody speaking.
        assert_eq!(heard("Talking to my desktop assistant, Fishsticks And Custard, on Arch Linux and Hyprland."), "");
        assert_eq!(heard("talking to my desktop assistant fishsticks and custard"), "");
        assert_eq!(heard("Talking to my desktop assistant, Fishsticks and Custard, on Arch Linux and Hyprland. What's the time?"), "What's the time?");
        // Real speech stays, the phrase and the system's names included.
        assert_eq!(heard("Fishsticks and custard, what's the time?"), "Fishsticks and custard, what's the time?");
        assert_eq!(heard("I'm talking to my desktop."), "I'm talking to my desktop.");
        assert_eq!(heard("Update Arch Linux and Hyprland."), "Update Arch Linux and Hyprland.");
        // No prompt (another language): nothing to drop.
        assert_eq!(super::drop_prompt("Talking to my desktop assistant.", ""), "Talking to my desktop assistant.");
    }

    #[test]
    fn the_window_fits_the_speech() {
        // A word, five seconds, twenty, and too long to shorten.
        let least = super::LEAST_WINDOW;
        assert_eq!([1, 5, 20, 30].map(|secs| super::window(secs * 16_000, least)), [512, 512, 1152, 0]);
        // Only the word gets more, when there's time.
        assert_eq!([1, 5].map(|secs| super::window(secs * 16_000, 1024)), [1024, 512]);
        assert_eq!(super::window(16_000, super::WHOLE_WINDOW), 0);
        let brief = |ms| super::brief_window(std::time::Duration::from_millis(ms));
        assert_eq!([150, 400, 700, 1500].map(brief), [1500, 1024, 768, 512]);
    }

    #[test]
    fn wake_languages() {
        assert_eq!(super::wake_language("Fishsticks  and custard", "de"), "en");
        assert_eq!(super::wake_language("Custard fish", "de"), "en");
        assert_eq!(super::wake_language("hallo computer", "de"), "de");
        assert_eq!(super::wake_language("hey computer", "en"), "en");
    }

    #[test]
    fn drops_invented_lines() {
        assert_eq!(super::clean("Thanks for watching!"), "");
        assert_eq!(super::clean("Turn the music down. Thank you for watching."), "Turn the music down.");
        assert_eq!(super::clean("Hãy subscribe cho kênh Ghiền Mì Gõ Để không bỏ lỡ những video hấp dẫn"), "");
        assert_eq!(super::clean("你好。请不吝点赞 订阅 转发 打赏支持明镜与点点栏目"), "你好。");
        assert_eq!(super::clean("Thank you so much."), "Thank you so much.");
        assert_eq!(super::clean("Cảm ơn các bạn đã giúp."), "Cảm ơn các bạn đã giúp.");
        assert_eq!(super::clean("Thanks, that's all."), "Thanks, that's all.");
        assert_eq!(super::clean("Subtitles by the Amara.org community"), "");
        assert_eq!(super::clean("Thank you for watching the kids, remind me at five."), "Thank you for watching the kids, remind me at five.");
        assert_eq!(super::clean("Zeig mir die Untertitel von diesem Film."), "Zeig mir die Untertitel von diesem Film.");
        assert_eq!(super::clean("MBC 뉴스 틀어줘"), "MBC 뉴스 틀어줘");
        assert_eq!(super::clean("Thanks for."), "Thanks for.");
    }

    #[test]
    fn strips_annotations() {
        assert_eq!(super::clean(" [BLANK_AUDIO] hello (laughs) there "), "hello there");
    }

    /// A GPU found slow once is tried again; slow twice, it isn't. Needs a
    /// quick GPU and the models: `cargo test -p fsc-audio --release --
    /// --ignored a_busy_gpu`
    #[test]
    #[ignore]
    fn a_busy_gpu_is_tried_again() {
        use crate::speeds::{SlowGpu, Speeds, key};
        use fsc_core::models;
        use std::time::Duration;
        let cfg = fsc_core::config::VoiceConfig::default();
        let m = models::speech_models(&cfg);
        let file = std::env::temp_dir().join(format!("fsc-busy-gpu-{}.json", std::process::id()));
        for sure in [false, true] {
            let key = key(&m, &super::gpu_name());
            let mut known = Speeds::default();
            known.gpu = Some(SlowGpu { took: Duration::from_secs(1), sure, with_small: true });
            known.write(&file, &key);
            let stt = super::Stt::load_knowing(&m, "en", true, &cfg.wake_phrase, Some(&file)).unwrap();
            assert_eq!(stt.main.on_cpu, sure);
            let kept = Speeds::read(&file, &key);
            assert_eq!((kept.gpu.is_some(), kept.gpu_fine), (sure, !sure));
        }
        std::fs::remove_file(&file).unwrap();
    }
}
