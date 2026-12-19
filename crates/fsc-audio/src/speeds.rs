//! What turned out too slow for this PC, kept between starts. Finding it out
//! means loading the bigger model and timing it, which on a slow PC takes many
//! seconds, with the memory of it too, at every sign-in.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fsc_core::models::SpeechModels;
use serde::{Deserialize, Serialize};

use crate::stt::SLOW_ON_CPU;

/// Found out afresh after this long: a new driver, or a PC that was busy then.
const GOOD_FOR: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Slow again this long after it was first, and the GPU is taken to be so:
/// someone starting fscd over and over during a game doesn't settle it.
const APART: Duration = Duration::from_secs(3 * 60 * 60);

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Speeds {
    /// The PC, the version and the models it's about.
    key: String,
    /// When it was found out, in seconds since 1970.
    since: u64,
    pub gpu: Option<SlowGpu>,
    pub cpu: Option<SlowCpu>,
}

/// The GPU was too slow.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SlowGpu {
    pub took: Duration,
    /// It was at two starts some time apart, so not just busy (with a game,
    /// say). Until then it's tried at every start.
    pub sure: bool,
}

/// The bigger model was too slow for the CPU: how long each took.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SlowCpu {
    pub bigger: Duration,
    pub smaller: Duration,
}

impl SlowCpu {
    /// Still so, the smaller one taking `now`? Not if the CPU had been busy
    /// with something else while the bigger one was timed.
    pub fn holds(&self, now: Duration) -> bool {
        // small takes 3.5 times as long as base. Much more than that, and it
        // was only the bigger one that was held up.
        let times = (self.bigger.as_secs_f32() / self.smaller.as_secs_f32().max(0.001)).min(4.0);
        // 0.9: near the limit, don't go back and forth.
        now.as_secs_f32() * times > SLOW_ON_CPU.as_secs_f32() * 0.9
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
    format!("{} | {processor}, {code}, {threads} | {gpus} | {}, {wake}, {cpu}, {slow}", env!("CARGO_PKG_VERSION"), there(&m.main))
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

impl Speeds {
    /// What `file` has about `key`; nothing if it's old, or can't be read.
    pub fn read(file: &Path, key: &str) -> Self {
        let kept: Option<Self> = std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok());
        kept.filter(|s| s.key == key && now().checked_sub(s.since).is_some_and(|age| age < GOOD_FOR.as_secs())).unwrap_or_default()
    }

    /// The GPU was too slow at this start: it took this long.
    pub fn gpu_was_slow(&mut self, took: Duration) {
        if self.gpu.is_none() {
            self.since = now();
        }
        let sure = now().saturating_sub(self.since) >= APART.as_secs();
        self.gpu = Some(SlowGpu { took, sure });
    }

    /// Keep it, or with nothing too slow, keep nothing.
    pub fn write(mut self, file: &Path, key: &str) {
        if self.gpu.is_none() && self.cpu.is_none() {
            let _ = std::fs::remove_file(file);
            return;
        }
        if self.since == 0 {
            self.since = now();
        }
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
        // Right at the limit: it stays as it is.
        assert!(SlowCpu { bigger: ms(2100), smaller: ms(600) }.holds(ms(570)));
        // Only the bigger one was held up.
        assert!(!SlowCpu { bigger: ms(9000), smaller: ms(300) }.holds(ms(300)));
    }

    #[test]
    fn a_gpu_slow_once_may_only_be_busy() {
        let again = |ago: u64, gpu: Option<SlowGpu>| {
            let mut s = Speeds { since: now() - ago, gpu, ..Default::default() };
            s.gpu_was_slow(ms(900));
            s.gpu.unwrap().sure
        };
        let once = Some(SlowGpu { took: ms(900), sure: false });
        assert!(!again(10 * 60, once));
        assert!(again(24 * 60 * 60, once));
        // The first time, whenever the CPU was found slow.
        assert!(!again(24 * 60 * 60, None));
    }

    #[test]
    fn kept_for_this_pc_and_not_for_ever() {
        let dir = std::env::temp_dir().join(format!("fsc-speeds-{}", std::process::id()));
        let file = dir.join("speeds.json");
        let found = Speeds { cpu: Some(SlowCpu { bigger: ms(6000), smaller: ms(1700) }), ..Default::default() };
        found.clone().write(&file, "this pc");
        assert_eq!(Speeds::read(&file, "this pc").cpu, found.cpu);
        assert_eq!(Speeds::read(&file, "another"), Speeds::default());
        // Found out a fortnight ago.
        Speeds { since: now() - 14 * 24 * 60 * 60, ..found }.write(&file, "this pc");
        assert_eq!(Speeds::read(&file, "this pc"), Speeds::default());
        // Nothing's too slow any more.
        Speeds::default().write(&file, "this pc");
        assert!(!file.exists());
        std::fs::remove_dir(&dir).unwrap();
    }
}
