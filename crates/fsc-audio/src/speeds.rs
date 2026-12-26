//! How fast speech recognition is on this PC, kept between starts. Finding it
//! out means loading the models and timing them, which on a slow PC takes many
//! seconds: that's done at the first start and when asked to (`Stt::analyze`).
//! After an update what's known is used at once, and checked in the background
//! (`Stt::check`).

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fsc_core::models::SpeechModels;
use serde::{Deserialize, Serialize};

use crate::stt::SLOW_ON_CPU;

/// Slow again this long after it was first, and the GPU is taken to be so:
/// someone starting fscd over and over during a game doesn't settle it.
const APART: Duration = Duration::from_secs(3 * 60 * 60);

/// How many times as long as base small takes.
pub const SMALL_TO_BASE: f32 = 3.5;

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Speeds {
    /// The PC and the models it's about.
    key: String,
    /// The version that last checked it.
    #[serde(default)]
    version: String,
    /// When the GPU was first slow, in seconds since 1970.
    since: u64,
    pub gpu: Option<SlowGpu>,
    /// The GPU was fast enough.
    #[serde(default)]
    pub gpu_fine: bool,
    pub cpu: Option<SlowCpu>,
    /// The CPU was fast enough for the bigger model.
    #[serde(default)]
    pub cpu_fine: Option<FineCpu>,
    /// The CPU was much slower than what's kept when last checked.
    #[serde(default)]
    pub slower: bool,
}

/// `now` is more than chance makes of `kept`.
pub fn much_slower(kept: Duration, now: Duration) -> bool {
    now > kept.mul_f32(1.3)
}

/// How long the CPU took with the usual models for it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FineCpu {
    pub main: Duration,
    /// The wake phrase's own model, if it has one.
    pub wake: Option<Duration>,
}

impl FineCpu {
    pub fn much_slower(&self, main: Duration, wake: Option<Duration>) -> bool {
        much_slower(self.main, main) || self.wake.zip(wake).is_some_and(|(kept, now)| much_slower(kept, now))
    }

    /// Timed again. The quicker times stay, unless it's `slower` (see
    /// `Speeds::slower_again`): one busy moment, and brief clips would be
    /// heard with less of the window from then on.
    pub fn again(self, main: Duration, wake: Option<Duration>, slower: bool) -> Self {
        if slower {
            return Self { main, wake: wake.or(self.wake) };
        }
        let wake = match (self.wake, wake) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => b.or(a),
        };
        Self { main: self.main.min(main), wake }
    }
}

/// The GPU was too slow.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SlowGpu {
    pub took: Duration,
    /// It was at two starts some time apart, so not just busy (with a game,
    /// say). Until then it's tried at every start.
    pub sure: bool,
    /// It was with the wake phrase's small model already.
    #[serde(default)]
    pub with_small: bool,
}

/// The bigger model was too slow for the CPU: how long each took.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SlowCpu {
    pub bigger: Duration,
    pub smaller: Duration,
}

impl SlowCpu {
    /// The bigger model needn't be tried where the smaller one is this slow
    /// already: it took `smaller`. `None`: it has to be, as it may do, or it
    /// isn't known how these two compare.
    pub fn plainly(bigger: &Path, smaller: &Path, took: Duration) -> Option<Self> {
        let is = |p: &Path, name: &str| p.file_stem().is_some_and(|f| f.to_string_lossy().starts_with(&format!("ggml-{name}")));
        if !is(bigger, "small") || !is(smaller, "base") {
            return None;
        }
        let guess = took.mul_f32(SMALL_TO_BASE);
        (guess > SLOW_ON_CPU).then_some(Self { bigger: guess, smaller: took })
    }

    /// Timed again, the smaller one takes `now` (kept if it's quicker, or
    /// `slower`: see `Speeds::slower_again`). `None` if the bigger one
    /// would do after all, as when the CPU had been busy with something else
    /// while that was timed.
    pub fn again(&self, now: Duration, slower: bool) -> Option<Self> {
        self.holds(now).then(|| if slower || now < self.smaller { Self { bigger: now.mul_f32(self.times()), smaller: now } } else { *self })
    }

    /// How many times as long the bigger one takes.
    fn times(&self) -> f32 {
        // `SMALL_TO_BASE`. Much more than that, and it was only the bigger one that was held up.
        (self.bigger.as_secs_f32() / self.smaller.as_secs_f32().max(0.001)).min(4.0)
    }

    fn holds(&self, now: Duration) -> bool {
        // 0.9: near the limit, don't go back and forth.
        now.as_secs_f32() * self.times() > SLOW_ON_CPU.as_secs_f32() * 0.9
    }
}

/// `gpus`: the graphics there are.
pub fn key(m: &SpeechModels, gpus: &str) -> String {
    let there = |p: &Path| p.file_name().filter(|_| p.exists()).unwrap_or_default().to_string_lossy().into_owned();
    let cpu = m.cpu.as_ref().map(|(p, _)| there(p)).unwrap_or_default();
    let slow = m.slow.as_deref().map(there).unwrap_or_default();
    let wake = m.wake.as_deref().map(there).unwrap_or_default();
    let processor = fsc_core::system::processor();
    let (code, threads) = (crate::cpu::features(), crate::cpu::threads());
    format!("{processor}, {code}, {threads} | {gpus} | {}, {wake}, {cpu}, {slow}", there(&m.main))
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

impl Speeds {
    /// What `file` has about `key`; nothing if it can't be read.
    pub fn read(file: &Path, key: &str) -> Self {
        let kept: Option<Self> = std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok());
        kept.filter(|s| s.key == key).unwrap_or_default()
    }

    /// This version has checked it.
    pub fn is_checked(&self) -> bool {
        self.version == env!("CARGO_PKG_VERSION")
    }

    pub fn checked(&mut self) {
        self.version = env!("CARGO_PKG_VERSION").into();
    }

    /// Whether to go by slower times than those kept: only if they're slower
    /// (`now`) at two checks in a row. The first time, the PC may be busy.
    pub fn slower_again(&mut self, now: bool) -> bool {
        let again = now && self.slower;
        self.slower = now && !again;
        again
    }

    /// The GPU was too slow at this start: it took this long, with the small
    /// model or the big one.
    pub fn gpu_was_slow(&mut self, took: Duration, with_small: bool) {
        if self.gpu.is_none() {
            self.since = now();
        }
        let sure = now().saturating_sub(self.since) >= APART.as_secs();
        self.gpu = Some(SlowGpu { took, sure, with_small });
        self.gpu_fine = false;
        // To be checked, now that starts go by it.
        self.version.clear();
    }

    pub fn write(mut self, file: &Path, key: &str) {
        self.key = key.to_string();
        let written = serde_json::to_vec_pretty(&self).map_err(std::io::Error::from).and_then(|b| {
            file.parent().map_or(Ok(()), std::fs::create_dir_all)?;
            std::fs::write(file, b)
        });
        if let Err(e) = written {
            eprintln!("fsc: couldn't keep how fast speech recognition is here ({}): {e}", file.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_slow_cpu_is_tried_again_once_it_is_quicker() {
        let known = SlowCpu { bigger: ms(6000), smaller: ms(1700) };
        assert!(known.holds(ms(1700)));
        assert!(known.holds(ms(5000)));
        // Both were held up then.
        assert!(!known.holds(ms(300)));
        // A quicker time is kept, and they compare as before.
        let again = known.again(ms(850), false).unwrap();
        assert!(again.smaller == ms(850) && again.bigger > ms(2990) && again.bigger < ms(3010));
        assert_eq!(known.again(ms(3400), false), Some(known));
        assert_eq!(known.again(ms(300), false), None);
        // Right at the limit: it stays as it is.
        assert!(SlowCpu { bigger: ms(2100), smaller: ms(600) }.holds(ms(570)));
        // Only the bigger one was held up.
        assert!(!SlowCpu { bigger: ms(9000), smaller: ms(300) }.holds(ms(300)));
    }

    #[test]
    fn a_busy_moment_doesnt_stay() {
        let fine = FineCpu { main: ms(280), wake: Some(ms(300)) };
        assert_eq!(fine.again(ms(800), Some(ms(900)), false), fine);
        assert_eq!(fine.again(ms(200), Some(ms(900)), false), FineCpu { main: ms(200), wake: Some(ms(300)) });
        assert_eq!(FineCpu { main: ms(1600), wake: None }.again(ms(300), None, false).main, ms(300));
        assert!(fine.much_slower(ms(280), Some(ms(900))) && !fine.much_slower(ms(320), None));
        // Slower at two checks in a row, it's so.
        let mut s = Speeds::default();
        assert!(!s.slower_again(true) && s.slower);
        assert!(!s.slower_again(false) && !s.slower);
        assert!(!s.slower_again(true) && s.slower_again(true) && !s.slower);
        assert_eq!(fine.again(ms(800), None, true), FineCpu { main: ms(800), wake: Some(ms(300)) });
        assert_eq!(SlowCpu { bigger: ms(7000), smaller: ms(2000) }.again(ms(3000), true).unwrap().smaller, ms(3000));
    }

    #[test]
    fn the_bigger_model_isnt_tried_where_the_smaller_is_slow() {
        let [small, base, tiny] = ["ggml-small-q8_0.bin", "ggml-base-q8_0.bin", "ggml-tiny-q8_0.bin"].map(Path::new);
        let slow = SlowCpu::plainly(small, base, ms(1700)).unwrap();
        assert!(slow.bigger > ms(5000) && slow.holds(ms(1700)) && !slow.holds(ms(300)));
        // It may do.
        assert_eq!(SlowCpu::plainly(small, base, ms(560)), None);
        assert_eq!(SlowCpu::plainly(small, tiny, ms(1700)), None);
    }

    #[test]
    fn a_gpu_slow_once_may_only_be_busy() {
        let again = |ago: u64, gpu: Option<SlowGpu>| {
            let mut s = Speeds { since: now() - ago, gpu, ..Default::default() };
            s.gpu_was_slow(ms(900), true);
            s.gpu.unwrap().sure
        };
        let once = Some(SlowGpu { took: ms(900), sure: false, with_small: true });
        assert!(!again(10 * 60, once));
        assert!(again(24 * 60 * 60, once));
        // The first time, whenever the CPU was found slow.
        assert!(!again(24 * 60 * 60, None));
    }

    #[test]
    fn kept_for_this_pc_and_checked_once_a_version() {
        let dir = std::env::temp_dir().join(format!("fsc-speeds-{}", std::process::id()));
        let file = dir.join("speeds.json");
        let found = Speeds { cpu: Some(SlowCpu { bigger: ms(6000), smaller: ms(1700) }), ..Default::default() };
        found.clone().write(&file, "this pc");
        assert_eq!(Speeds::read(&file, "this pc").cpu, found.cpu);
        assert_eq!(Speeds::read(&file, "another"), Speeds::default());
        // An older version's is still used, and not checked yet.
        let mut old = Speeds { version: "0.1.0".into(), ..found };
        old.clone().write(&file, "this pc");
        let kept = Speeds::read(&file, "this pc");
        assert!(kept.cpu.is_some() && !kept.is_checked());
        old.checked();
        old.write(&file, "this pc");
        assert!(Speeds::read(&file, "this pc").is_checked());
        std::fs::remove_file(&file).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }
}
