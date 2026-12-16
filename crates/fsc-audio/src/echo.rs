//! Takes our own voice out of what the mic hears, so the wake phrase is heard
//! over a reply on speakers. The canceller is WebRTC's (AEC3, in Rust).
//!
//! Set up for recognising speech, not for a call: a call must never carry the
//! echo, so the other voice is cut too while both talk. Here some echo may
//! stay, and whisper hears the user through it.

use std::collections::VecDeque;

use sonora::config::{EchoCanceller, EchoCanceller3Config};
use sonora::{AudioProcessing, Config, StreamConfig};

use crate::io::{MIC_RATE, Resampler};

/// 10 ms, what it works in.
const FRAME: usize = MIC_RATE as usize / 100;
/// How far behind the mic's sound what was played may come to be, for good
/// (the two devices' clocks differ, a device stalls): 100 ms.
const MOST_AHEAD: usize = MIC_RATE as usize / 10;
/// Look at that every 2 s.
const CHECK_EVERY: u32 = 200;

pub struct Echo {
    apm: AudioProcessing,
    /// What went to the speaker, at the mic's rate, and not yet matched with
    /// what the mic heard meanwhile.
    played: VecDeque<f32>,
    resampler: Option<(u32, Resampler)>,
    /// Less than a frame from the mic.
    mic: Vec<f32>,
    /// The least of `played` left over in the last `frames`.
    least: usize,
    frames: u32,
}

impl Echo {
    pub fn new() -> Self {
        let mono = StreamConfig::new(MIC_RATE, 1);
        let config = Config { echo_canceller: Some(EchoCanceller::default()), ..Default::default() };
        let apm = AudioProcessing::builder().config(config).echo_canceller3_config(tuning()).capture_config(mono).render_config(mono).build();
        Self { apm, played: VecDeque::new(), resampler: None, mic: Vec::new(), least: usize::MAX, frames: 0 }
    }

    /// The mic was away meanwhile: match it with what's played from now on.
    /// What's been learnt of the room is kept.
    pub fn restart(&mut self) {
        self.played.clear();
        self.mic.clear();
        (self.least, self.frames) = (usize::MAX, 0);
    }

    /// `mic` without what the speaker was given meanwhile, `played` at `rate`
    /// (silence too, so both go on alike). At most a frame comes later.
    pub fn cancel(&mut self, mic: &[f32], played: &[f32], rate: u32) -> Vec<f32> {
        if self.resampler.as_ref().is_none_or(|(r, _)| *r != rate) {
            self.resampler = Some((rate, Resampler::new(rate, MIC_RATE)));
        }
        if let Some((_, r)) = &mut self.resampler {
            r.push(played, &mut self.played);
        }
        self.mic.extend_from_slice(mic);
        let whole = self.mic.len() / FRAME * FRAME;
        let mut out = Vec::with_capacity(whole);
        for m in self.mic[..whole].as_chunks::<FRAME>().0 {
            let mut ours = [0f32; FRAME];
            let have = self.played.len().min(FRAME);
            for (o, p) in ours.iter_mut().zip(self.played.drain(..have)) {
                *o = p;
            }
            let (mut unused, mut clean) = ([0f32; FRAME], [0f32; FRAME]);
            let done = self
                .apm
                .process_render_f32(&[&ours], &mut [&mut unused])
                .and_then(|_| self.apm.process_capture_f32(&[&m[..]], &mut [&mut clean]));
            out.extend_from_slice(if done.is_ok() { &clean } else { &m[..] });
            self.least = self.least.min(self.played.len());
            self.frames += 1;
            if self.frames == CHECK_EVERY {
                if self.least > MOST_AHEAD {
                    self.played.drain(..self.least - 2 * FRAME);
                }
                (self.least, self.frames) = (usize::MAX, 0);
            }
        }
        self.mic.drain(..whole);
        out
    }
}

fn tuning() -> EchoCanceller3Config {
    let mut c = EchoCanceller3Config::default();
    // A room's echo is longer than a headset's: 180 ms.
    let f = &mut c.filter;
    (f.refined.length_blocks, f.coarse.length_blocks) = (45, 45);
    (f.refined_initial.length_blocks, f.coarse_initial.length_blocks) = (45, 45);
    // Trust what's worked out of the echo, and take out only that.
    (c.erle.max_l, c.erle.max_h) = (16.0, 8.0);
    for t in [&mut c.suppressor.normal_tuning, &mut c.suppressor.nearend_tuning] {
        for m in [&mut t.mask_lf, &mut t.mask_hf] {
            (m.enr_transparent, m.enr_suppress) = (1e5, 2e5);
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 22_050;

    /// Noise that comes and goes as syllables do.
    fn voice(seed: u32, rate: u32, secs: usize) -> Vec<f32> {
        let mut x = seed;
        let mut last = 0.0;
        (0..rate as usize * secs)
            .map(|i| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                last = 0.7 * last + 0.3 * (x as f32 / u32::MAX as f32 - 0.5);
                last * (i as f32 / rate as f32 * 4.0 * std::f32::consts::PI).sin().max(0.0)
            })
            .collect()
    }

    fn db(x: &[f32]) -> f32 {
        10.0 * (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32 + 1e-12).log10()
    }

    /// The speaker takes 100 ms at once, the mic gives 17 ms.
    fn run(e: &mut Echo, mic: &[f32], played: &[f32]) -> Vec<f32> {
        let mut given = played.chunks(RATE as usize / 10);
        let (mut out, mut due) = (Vec::new(), 0);
        for (i, m) in mic.chunks(272).enumerate() {
            let mut fresh = Vec::new();
            while due <= i * 272 {
                fresh.extend_from_slice(given.next().unwrap_or(&[]));
                due += MIC_RATE as usize / 10;
            }
            out.extend(e.cancel(m, &fresh, RATE));
        }
        out
    }

    /// What's heard of `played` 80 ms later, and once more off a wall.
    fn echo_of(played: &[f32]) -> Vec<f32> {
        let mut x = Vec::new();
        Resampler::new(RATE, MIC_RATE).push(played, &mut x);
        let at = |i: usize, late: usize| if i < late { 0.0 } else { x[i - late] };
        (0..x.len()).map(|i| 0.8 * at(i, 1280) + 0.3 * at(i, 1900)).collect()
    }

    #[test]
    fn our_voice_goes_and_the_users_stays() {
        let played = voice(7, RATE, 12);
        let mut mic = echo_of(&played);
        let user = voice(99, MIC_RATE, 2);
        let at = 9 * MIC_RATE as usize;
        for (m, u) in mic[at..].iter_mut().zip(&user) {
            *m += u;
        }
        let out = run(&mut Echo::new(), &mic, &played);
        let part = |x: &[f32], from: usize, to: usize| db(&x[from * MIC_RATE as usize..to * MIC_RATE as usize]);
        let gone = part(&mic, 6, 9) - part(&out, 6, 9);
        assert!(gone > 12.0, "only {gone:.0} dB less echo");
        let kept = part(&out, 9, 11) - db(&user);
        assert!(kept.abs() < 3.0, "the user is {kept:.0} dB off");
    }

    #[test]
    fn nothing_played_nothing_changed() {
        let user = voice(99, MIC_RATE, 3);
        let out = run(&mut Echo::new(), &user, &vec![0.0; RATE as usize * 3]);
        assert!((db(&out) - db(&user)).abs() < 1.5, "{} {}", db(&out), db(&user));
        assert!(user.len() - out.len() < FRAME);
    }

    #[test]
    fn what_was_played_does_not_pile_up() {
        let mut e = Echo::new();
        // The mic stood still for a second.
        e.cancel(&[], &vec![0.0; RATE as usize], RATE);
        run(&mut e, &vec![0.0; MIC_RATE as usize * 5], &vec![0.0; RATE as usize * 5]);
        assert!(e.played.len() <= MOST_AHEAD * 2, "{}", e.played.len());
        e.restart();
        assert!(e.played.is_empty());
    }
}
