//! Has the user finished what they were saying? Pipecat's Smart Turn v3
//! (BSD-2, 8.7 MB, built in) hears it in how they said it, the way their
//! voice falls or hangs, on the last 8 s of their turn: from a pause a
//! quarter of a second in, rather than waiting for a long silence.
//!
//! It wants Whisper's log mel spectrogram (as Hugging Face's
//! `WhisperFeatureExtractor` makes it, which the numbers were checked
//! against): the audio first scaled to no mean and unit variance, 25 ms Hann
//! frames every 10 ms centred on their times, the power in 80 Slaney mel
//! bands up to 8 kHz, its log10 kept within 8 of the loudest and moved to
//! about -1..1.

use std::sync::{Arc, Mutex, mpsc};

use crate::later::Later;

use anyhow::{Context, Result};
use fsc_core::turn_words::Ending;
use ort::session::Session;
use ort::value::Tensor;
use rustfft::FftPlanner;
use rustfft::num_complex::Complex;

/// The model. `models/README.md` says where it's from.
static MODEL: &[u8] = include_bytes!("../models/smart-turn-v3.2-cpu.onnx");

const RATE: f32 = 16000.0;
/// What it hears: the last 8 s, silence in front of anything shorter.
pub const HEARS: usize = 16000 * 8;
const FFT: usize = 400;
const HOP: usize = 160;
const BANDS: usize = 80;
const FRAMES: usize = HEARS / HOP;

/// The model, loaded.
pub struct Turn {
    session: Session,
    banks: Vec<Vec<(usize, f32)>>,
}

impl Turn {
    pub fn load(env: &ort::environment::Environment) -> Result<Self> {
        let session = Session::builder(env)?
            .with_auto_device(ort::session::builder::AutoDevicePolicy::PreferCPU)
            .map_err(|e| anyhow::anyhow!("{e}"))?
            .with_intra_threads(2)
            .map_err(|e| anyhow::anyhow!("{e}"))?
            .commit_from_memory(MODEL)
            .context("loading the end-of-turn model")?;
        Ok(Self { session, banks: mel_banks() })
    }

    /// How sure it is that `audio` (16 kHz, the turn so far and the pause
    /// after it) is all they meant to say, 0..1.
    pub fn done(&mut self, audio: &[f32]) -> Result<f32> {
        let feats = features(audio, &self.banks);
        let outputs = self.session.run(ort::inputs![
            "input_features" => Tensor::from_array(([1usize, BANDS, FRAMES], feats))?
        ])?;
        let (_, p) = outputs[0].try_extract_tensor::<f32>()?;
        p.first().copied().context("the end-of-turn model said nothing")
    }
}

/// The model, shared with the threads that ask it.
pub type Shared = Arc<Mutex<Turn>>;

/// A pause this long (0.25 s) is when the model is first asked.
const ASK_AFTER: usize = 16000 / 4;
/// The model this sure, they're done.
const DONE: f32 = 0.5;
/// Asked again near the usual pause, it gets this long past it (0.5 s) to
/// answer.
const LATE: usize = 16000 / 2;

/// What `Ender::step` says to do.
#[derive(Debug, Default, PartialEq)]
pub struct Step {
    /// That was all they had to say.
    pub done: bool,
    /// They sound done: transcribe it now, to see what the words say.
    pub transcribe: bool,
}

/// Decides when a pause ends what the user is saying: sooner when they
/// sound finished and the words don't say otherwise, at the usual pause
/// (`end_silence_ms`) as ever, or up to twice that when both the voice and
/// the words say more is coming.
pub struct Ender {
    model: Option<Shared>,
    asking: Option<Later<Option<f32>>>,
    /// What the model last said in this pause.
    p: Option<f32>,
    /// How often it was asked in this pause.
    asked: u8,
    /// The pause, when last stepped: shorter means they spoke again.
    was: usize,
    /// Said what it decided, for this pause.
    told: bool,
    /// How the words ended, once known in this pause: a sound that isn't
    /// quite speech can throw the transcript away mid-pause, not this.
    words: Option<Ending>,
    /// The tenth of a second last traced (`FSC_TRACE_TURN`).
    was_traced: usize,
}

impl Default for Ender {
    fn default() -> Self {
        Self::new(None)
    }
}

impl Ender {
    /// Without the model, a pause of the usual length ends it, as ever.
    pub fn new(model: Option<Shared>) -> Self {
        Self { model, asking: None, p: None, asked: 0, was: 0, told: false, words: None, was_traced: usize::MAX }
    }

    /// `silence`: the pause so far; `pause`: the usual pause that ends
    /// what's said (both in samples). `audio`: what was said and the pause
    /// after it, if the model is to be asked. `words`: how its transcript
    /// ends, once there is one.
    pub fn step(&mut self, silence: usize, pause: usize, audio: impl FnOnce() -> Vec<f32>, words: Option<Ending>) -> Step {
        if silence < self.was {
            // They spoke again: a new pause.
            *self = Self::new(self.model.take());
        }
        self.was = silence;
        let words = words.or(self.words);
        self.words = words;
        let Some(model) = self.model.clone() else { return Step { done: silence > pause, transcribe: false } };
        if let Some(rx) = self.asking.as_mut() {
            match rx.try_recv() {
                Ok(p) => {
                    self.p = p;
                    self.asking = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => self.asking = None,
            }
        }
        // Asked again before the usual pause, so the answer's in by then.
        let again = self.asked == 1 && silence >= pause * 2 / 3 && self.p.is_some_and(|p| p < DONE);
        if (self.asked == 0 && silence >= ASK_AFTER) || again {
            self.ask(model, audio());
        }
        let sure = self.p.is_some_and(|p| p >= DONE);
        if trace() && silence / 1600 != self.was_traced {
            // Every 0.1 s of the pause: what it has to go by.
            self.was_traced = silence / 1600;
            eprintln!("TRACE turn {:.1}s/{:.1}s p={:?} asking={} words={words:?}", secs(silence), secs(pause), self.p, self.asking.is_some());
        }
        if sure && words.is_some_and(|w| w != Ending::Unfinished) {
            self.tell(format_args!("sounded finished ({:.2}), so that was all after {:.2}s", self.p.unwrap_or(0.0), secs(silence)));
            return Step { done: true, transcribe: true };
        }
        if silence <= pause {
            return Step { done: false, transcribe: sure };
        }
        // An answer still on its way only matters if the words trail off
        // (it may then wait longer), or aren't in yet.
        if self.asking.is_some() && words.is_none_or(|w| w == Ending::Unfinished) && silence <= pause + LATE {
            return Step { done: false, transcribe: sure };
        }
        // Longer only when the words agree: on real talk (AMI meetings), the
        // model alone was sure about many a finished sentence that it wasn't.
        // While they're still on their way (a slow PC's whisper), it waits
        // for them: else a pause after "um" ends what's said there.
        let longer = self.p.is_some_and(|p| p < DONE) && words.is_none_or(|w| w == Ending::Unfinished);
        if longer && silence <= 2 * pause {
            self.tell(format_args!("sounded unfinished ({:.2}, {words:?}), so waiting longer", self.p.unwrap_or(0.0)));
            return Step { done: false, transcribe: false };
        }
        Step { done: true, transcribe: false }
    }

    /// The last answer stands until the new one's in: on a slow PC the
    /// second can come after the pause is over, and without the first, a
    /// pause after "um" would end what's said.
    fn ask(&mut self, model: Shared, audio: Vec<f32>) {
        self.asked += 1;
        let run = move || {
            let mut turn = model.lock().unwrap_or_else(|e| e.into_inner());
            turn.done(&audio).map_err(|e| eprintln!("fsc: end-of-turn model failed: {e:#}")).ok()
        };
        self.asking = Later::spawn("fsc-turn", run).ok();
    }

    fn tell(&mut self, what: std::fmt::Arguments) {
        if !std::mem::replace(&mut self.told, true) {
            eprintln!("fsc: {what}");
        }
    }
}

/// `FSC_TRACE_TURN` set: say what each pause is decided on.
fn trace() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("FSC_TRACE_TURN").is_some())
}

fn secs(samples: usize) -> f32 {
    samples as f32 / RATE
}

fn hz_to_mel(hz: f64) -> f64 {
    if hz < 1000.0 { 3.0 * hz / 200.0 } else { 15.0 + (hz / 1000.0).ln() * 27.0 / 6.4f64.ln() }
}

fn mel_to_hz(mel: f64) -> f64 {
    if mel < 15.0 { 200.0 * mel / 3.0 } else { 1000.0 * ((mel - 15.0) * 6.4f64.ln() / 27.0).exp() }
}

/// Slaney's triangles, each scaled to the same area: per band, the FFT bins
/// it takes and how much of each.
fn mel_banks() -> Vec<Vec<(usize, f32)>> {
    let bins = FFT / 2 + 1;
    let (lo, hi) = (hz_to_mel(0.0), hz_to_mel(f64::from(RATE) / 2.0));
    let edges: Vec<f64> = (0..BANDS + 2).map(|i| mel_to_hz(lo + (hi - lo) * i as f64 / (BANDS + 1) as f64)).collect();
    (0..BANDS)
        .map(|b| {
            let (left, mid, right) = (edges[b], edges[b + 1], edges[b + 2]);
            let area = 2.0 / (right - left);
            (0..bins)
                .filter_map(|k| {
                    let f = k as f64 * f64::from(RATE) / 2.0 / (bins - 1) as f64;
                    let w = ((f - left) / (mid - left)).min((right - f) / (right - mid)).max(0.0) * area;
                    (w > 0.0).then_some((k, w as f32))
                })
                .collect()
        })
        .collect()
}

/// The model's input for `audio`: `BANDS` rows of `FRAMES`.
fn features(audio: &[f32], banks: &[Vec<(usize, f32)>]) -> Vec<f32> {
    let mut x = vec![0f32; HEARS];
    let take = audio.len().min(HEARS);
    x[HEARS - take..].copy_from_slice(&audio[audio.len() - take..]);
    // No mean, unit variance, over all 8 s (the silence in front included).
    let mean = x.iter().map(|&v| f64::from(v)).sum::<f64>() / HEARS as f64;
    let var = x.iter().map(|&v| (f64::from(v) - mean).powi(2)).sum::<f64>() / HEARS as f64;
    let scale = 1.0 / (var + 1e-7).sqrt();
    let x: Vec<f32> = x.iter().map(|&v| ((f64::from(v) - mean) * scale) as f32).collect();
    // Frames centred on their times: the ends mirrored.
    let half = FFT / 2;
    let at = |i: isize| -> f32 {
        let n = HEARS as isize;
        let j = if i < 0 { -i } else if i >= n { 2 * (n - 1) - i } else { i };
        x[j as usize]
    };
    let window: Vec<f32> = (0..FFT).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FFT as f32).cos()).collect();
    let fft = FftPlanner::new().plan_fft_forward(FFT);
    let mut buf = vec![Complex::new(0f32, 0f32); FFT];
    let mut power = vec![0f32; FFT / 2 + 1];
    let mut out = vec![0f32; BANDS * FRAMES];
    let mut top = f32::MIN;
    // There'd be one more frame; Whisper drops the last.
    for t in 0..FRAMES {
        let start = (t * HOP) as isize - half as isize;
        for (i, c) in buf.iter_mut().enumerate() {
            *c = Complex::new(at(start + i as isize) * window[i], 0.0);
        }
        fft.process(&mut buf);
        for (p, c) in power.iter_mut().zip(&buf) {
            *p = c.norm_sqr();
        }
        for (b, bank) in banks.iter().enumerate() {
            let e: f32 = bank.iter().map(|&(k, w)| power[k] * w).sum();
            let v = e.max(1e-10).log10();
            top = top.max(v);
            out[b * FRAMES + t] = v;
        }
    }
    for v in &mut out {
        *v = (v.max(top - 8.0) + 4.0) / 4.0;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tone that rises, then hums: the same for both sides of the check.
    fn chirp() -> Vec<f32> {
        (0..16000 * 3)
            .map(|i| {
                let t = i as f32 / RATE;
                0.3 * (std::f32::consts::TAU * (200.0 * t + 300.0 * t * t)).sin() + 0.05 * (std::f32::consts::TAU * 3000.0 * t).sin()
            })
            .collect()
    }

    /// Against Hugging Face's `WhisperFeatureExtractor(chunk_length=8)` on
    /// `chirp()` padded in front to 8 s, `do_normalize=True` (as Smart
    /// Turn's own inference.py calls it).
    #[test]
    fn features_match_whisper() {
        let f = features(&chirp(), &mel_banks());
        assert_eq!(f.len(), BANDS * FRAMES);
        let want = [
            (8, 528, 1.68391),
            (13, 522, 0.49365),
            (30, 707, -0.06884),
            (19, 633, -0.04271),
            (53, 751, -0.17632),
            (42, 760, 1.36423),
            (32, 706, 0.38170),
            (25, 775, -0.07559),
            (7, 572, 0.03631),
            (43, 741, 0.11416),
            (23, 692, -0.16834),
            (3, 552, -0.00007),
            (13, 506, 0.01209),
            (15, 657, -0.12747),
            (0, 0, -0.21840),
            (79, 499, -0.21840),
        ];
        for (band, frame, v) in want {
            let got = f[band * FRAMES + frame];
            assert!((got - v).abs() < 2e-3, "band {band} frame {frame}: {got} not {v}");
        }
    }

    /// The model built in, on the same tone, says what ONNX Runtime from
    /// Python says on the reference features (on x86; near it on ARM).
    #[test]
    fn the_model_hears_as_in_python() {
        let mut turn = Turn::load(crate::tests::test_env()).unwrap();
        let p = turn.done(&chirp()).unwrap();
        // The model is int8: a Mac's ARM kernels round otherwise (0.0111).
        assert!((p - 0.01296).abs() < 5e-3, "{p}");
    }

    /// An `Ender` whose model said `p` when first asked (and isn't asked
    /// again), at a pause of `silence`.
    fn answered(p: f32, silence: usize) -> Ender {
        let model = Arc::new(Mutex::new(Turn::load(crate::tests::test_env()).unwrap()));
        Ender { model: Some(model), asking: None, p: Some(p), asked: 2, was: silence, told: false, words: None, was_traced: usize::MAX }
    }

    #[test]
    fn when_a_pause_ends_it() {
        const PAUSE: usize = 16000 * 3 / 2;
        let quiet = || vec![0f32; 16000];
        let short = ASK_AFTER + 1600;
        // Sounds done: transcribe now, and done as soon as the words agree.
        let mut e = answered(0.9, short);
        assert_eq!(e.step(short, PAUSE, quiet, None), Step { done: false, transcribe: true });
        assert_eq!(e.step(short, PAUSE, quiet, Some(Ending::Unknown)), Step { done: true, transcribe: true });
        assert!(answered(0.9, short).step(short, PAUSE, quiet, Some(Ending::Finished)).done);
        // The words say more is coming: the usual pause, as ever.
        let mut e = answered(0.9, short);
        assert!(!e.step(short, PAUSE, quiet, Some(Ending::Unfinished)).done);
        assert!(e.step(PAUSE + 1, PAUSE, quiet, Some(Ending::Unfinished)).done);
        // Sounds unfinished, and the words agree: up to twice as long.
        let mut e = answered(0.2, PAUSE);
        assert!(!e.step(PAUSE + 1, PAUSE, quiet, Some(Ending::Unfinished)).done);
        assert!(e.step(2 * PAUSE + 1, PAUSE, quiet, Some(Ending::Unfinished)).done);
        // Sounds unfinished, but the words don't say: the usual pause.
        assert!(answered(0.2, PAUSE).step(PAUSE + 1, PAUSE, quiet, Some(Ending::Unknown)).done);
        // Sounds unfinished, and the words aren't in yet (a slow PC): it
        // waits for them, up to twice as long.
        let mut e = answered(0.2, PAUSE);
        assert!(!e.step(PAUSE + 1, PAUSE, quiet, None).done);
        assert!(e.step(PAUSE + 2, PAUSE, quiet, Some(Ending::Unknown)).done, "they're in, and don't say");
        assert!(answered(0.2, PAUSE).step(2 * PAUSE + 1, PAUSE, quiet, None).done);
        // However sure it is, not without the words.
        assert!(answered(0.01, PAUSE).step(PAUSE + 1, PAUSE, quiet, Some(Ending::Unknown)).done);
        // Speaking again starts a new pause: nothing's known about it yet.
        let mut e = answered(0.9, short);
        assert_eq!(e.step(1600, PAUSE, quiet, Some(Ending::Unknown)), Step::default());
        // Without the model, the usual pause.
        let mut e = Ender::new(None);
        assert!(!e.step(PAUSE, PAUSE, quiet, Some(Ending::Unknown)).done);
        assert!(e.step(PAUSE + 1, PAUSE, quiet, None).done);
    }

    /// The model asked for real: in a pause, then again at the usual pause
    /// when it said not yet, and late answers wait (a little).
    #[test]
    fn it_asks_the_model() {
        const PAUSE: usize = 16000 * 3 / 2;
        let model = Arc::new(Mutex::new(Turn::load(crate::tests::test_env()).unwrap()));
        let mut e = Ender::new(Some(model));
        let tone = chirp();
        assert_eq!(e.step(ASK_AFTER - 1, PAUSE, || tone.clone(), None), Step::default());
        assert_eq!(e.asked, 0);
        e.step(ASK_AFTER, PAUSE, || tone.clone(), None);
        assert_eq!(e.asked, 1);
        while e.asking.is_some() {
            std::thread::sleep(std::time::Duration::from_millis(5));
            e.step(ASK_AFTER + 1, PAUSE, || tone.clone(), None);
        }
        // A tone isn't a finished sentence.
        assert!(e.p.is_some_and(|p| p < DONE), "{:?}", e.p);
        assert!(!e.step(PAUSE + 1, PAUSE, || tone.clone(), None).done, "waits for the second answer");
        assert_eq!(e.asked, 2);
        // Done by then: with no answer, as the usual pause; with one that
        // sounds unfinished, once the words don't say so (here, never in).
        let unfinished = e.p.is_some_and(|p| p < DONE);
        assert!(e.step(PAUSE + LATE + 1, PAUSE, || tone.clone(), None).done != unfinished);
        assert!(e.step(2 * PAUSE + 1, PAUSE, || tone.clone(), None).done);
        // Trailing off ("um"): the first answer holds while the second is on
        // its way, however late it comes.
        let mut e = Ender::new(e.model.take());
        e.step(ASK_AFTER, PAUSE, || tone.clone(), None);
        while e.asking.is_some() {
            std::thread::sleep(std::time::Duration::from_millis(5));
            e.step(ASK_AFTER + 1, PAUSE, || tone.clone(), None);
        }
        let um = Some(Ending::Unfinished);
        e.step(PAUSE * 2 / 3, PAUSE, || tone.clone(), um);
        assert_eq!(e.asked, 2);
        assert!(!e.step(PAUSE + LATE + 1, PAUSE, || tone.clone(), um).done, "waits longer");
        // The transcript thrown away (a sound that's almost speech): the words' say still stands.
        assert!(!e.step(PAUSE + LATE + 2, PAUSE, || tone.clone(), None).done, "still waits");
        assert!(e.step(2 * PAUSE + 1, PAUSE, || tone.clone(), um).done);
    }
}
