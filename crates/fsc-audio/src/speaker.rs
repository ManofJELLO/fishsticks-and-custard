//! Knows the user's voice: a speaker model (3D-Speaker's CAM++, ONNX) turns
//! speech into a voice print, a direction in 192 dimensions, and voices are
//! told apart by how closely their prints point the same way (the cosine).
//!
//! The user's own print is the average of what they read out once
//! (`fsc my-voice learn`). It's kept on this computer, in the data folder,
//! and never leaves it.
//!
//! The model wants Kaldi's log mel filterbank: 80 bands, 25 ms frames every
//! 10 ms, a Povey window, frames centred on their times (no snipped edges),
//! each band's mean over the recording taken away. As sherpa-onnx computes
//! it, which the numbers were checked against.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use ort::session::Session;
use ort::value::Tensor;
use rustfft::FftPlanner;
use rustfft::num_complex::Complex;

const RATE: f32 = 16000.0;
const FRAME: usize = 400;
const SHIFT: usize = 160;
const FFT: usize = 512;
const BANDS: usize = 80;
const LOW_HZ: f32 = 20.0;
const HIGH_HZ: f32 = RATE / 2.0 - 400.0;
const PREEMPH: f32 = 0.97;

/// Under this much speech (0.8 s) a print says too little to go by.
pub const LEAST: usize = 16000 * 4 / 5;
/// The most of a recording that goes into a print (10 s): more says little more.
const MOST: usize = 16000 * 10;

/// Speech whose print is this close to the user's (cosine) is theirs. Other
/// voices score about 0 to 0.35, the user 0.5 to 0.8 in a quiet room; this
/// leaves room for the user over a TV, a cold, another room. The model's own
/// page suggests 0.33.
pub const SAME: f32 = 0.3;

fn mel(hz: f32) -> f32 {
    1127.0 * (1.0 + hz / 700.0).ln()
}

/// Kaldi's filterbank, as weights over the FFT's first `FFT / 2` bins.
fn mel_banks() -> Vec<Vec<(usize, f32)>> {
    let (lo, hi) = (mel(LOW_HZ), mel(HIGH_HZ));
    let delta = (hi - lo) / (BANDS + 1) as f32;
    (0..BANDS)
        .map(|b| {
            let left = lo + b as f32 * delta;
            let (centre, right) = (left + delta, left + 2.0 * delta);
            (0..FFT / 2)
                .filter_map(|i| {
                    let m = mel(i as f32 * RATE / FFT as f32);
                    (m > left && m < right).then_some((i, if m <= centre { (m - left) / (centre - left) } else { (right - m) / (right - centre) }))
                })
                .collect()
        })
        .collect()
}

/// Log mel filterbank of `audio` (16 kHz, -1..1), frame by frame, each band's
/// mean taken away.
pub fn fbank(audio: &[f32]) -> Vec<[f32; BANDS]> {
    let n = audio.len();
    let frames = (n + SHIFT / 2) / SHIFT;
    if n == 0 || frames == 0 {
        return Vec::new();
    }
    let banks = mel_banks();
    let window: Vec<f32> =
        (0..FRAME).map(|i| (0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (FRAME - 1) as f32).cos()).powf(0.85)).collect();
    let fft = FftPlanner::<f32>::new().plan_fft_forward(FFT);
    let mut buf = vec![Complex::new(0.0, 0.0); FFT];
    let mut frame = [0f32; FRAME];
    let mut out = Vec::with_capacity(frames);
    for f in 0..frames {
        // Centred on f * SHIFT + SHIFT / 2; reflected at the ends.
        let start = (f * SHIFT + SHIFT / 2) as isize - (FRAME / 2) as isize;
        for (i, x) in frame.iter_mut().enumerate() {
            let mut s = start + i as isize;
            if s < 0 {
                s = -s - 1;
            }
            while s >= n as isize {
                s = 2 * n as isize - 1 - s;
                if s < 0 {
                    s = -s - 1;
                }
            }
            *x = audio[s as usize];
        }
        let mean = frame.iter().sum::<f32>() / FRAME as f32;
        frame.iter_mut().for_each(|x| *x -= mean);
        for i in (1..FRAME).rev() {
            frame[i] -= PREEMPH * frame[i - 1];
        }
        frame[0] -= PREEMPH * frame[0];
        for (i, c) in buf.iter_mut().enumerate() {
            *c = Complex::new(if i < FRAME { frame[i] * window[i] } else { 0.0 }, 0.0);
        }
        fft.process(&mut buf);
        let power: Vec<f32> = buf[..FFT / 2].iter().map(|c| c.norm_sqr()).collect();
        let mut row = [0f32; BANDS];
        for (r, bank) in row.iter_mut().zip(&banks) {
            let e: f32 = bank.iter().map(|&(i, w)| w * power[i]).sum();
            *r = e.max(f32::EPSILON).ln();
        }
        out.push(row);
    }
    for b in 0..BANDS {
        let mean = out.iter().map(|r| r[b]).sum::<f32>() / out.len() as f32;
        out.iter_mut().for_each(|r| r[b] -= mean);
    }
    out
}

/// Blocks of this many samples (32 ms) are kept or left out by `speech_only`.
const BLOCK: usize = 512;
/// A block this much quieter (dB) than the loud parts of a recording is a
/// pause, not speech: an "s" or a "t" is 20 to 30 dB below the vowels.
const PAUSE_BELOW: f32 = 30.0;

/// The speech in `audio`, without the silence before, after and between:
/// silence makes every voice look a little alike (a wake-up's recording is
/// nearly half silence, and another voice came out 0.37 like the user's
/// with it, 0.21 without).
pub fn speech_only(audio: &[f32]) -> Vec<f32> {
    let db: Vec<f32> = audio.chunks(BLOCK).map(|b| 10.0 * (b.iter().map(|x| x * x).sum::<f32>() / b.len() as f32).max(1e-12).log10()).collect();
    if db.is_empty() {
        return Vec::new();
    }
    let mut sorted = db.clone();
    sorted.sort_by(f32::total_cmp);
    let loud = sorted[(sorted.len() - 1) * 9 / 10];
    let speech = |i: usize| db.get(i).is_some_and(|&d| d >= loud - PAUSE_BELOW);
    // A block either side of speech too: words fade in and out.
    audio
        .chunks(BLOCK)
        .enumerate()
        .filter(|&(i, _)| speech(i) || speech(i + 1) || (i > 0 && speech(i - 1)))
        .flat_map(|(_, b)| b.iter().copied())
        .collect()
}

/// A voice print: unit length.
#[derive(Debug, Clone, PartialEq)]
pub struct Print(pub Vec<f32>);

impl Print {
    fn unit(mut v: Vec<f32>) -> Self {
        let len = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
        v.iter_mut().for_each(|x| *x /= len);
        Self(v)
    }

    /// How alike two voices are: about 0 for strangers, 1 for the same.
    pub fn like(&self, other: &Print) -> f32 {
        self.0.iter().zip(&other.0).map(|(a, b)| a * b).sum()
    }

    /// The average of several (each counts the same).
    pub fn mean(prints: &[Print]) -> Option<Print> {
        let dim = prints.first()?.0.len();
        let mut sum = vec![0f32; dim];
        for p in prints {
            sum.iter_mut().zip(&p.0).for_each(|(s, x)| *s += x);
        }
        Some(Self::unit(sum))
    }
}

/// The speaker model, loaded.
pub struct Speaker {
    session: Session,
}

impl Speaker {
    pub fn load(env: &ort::environment::Environment, path: &Path) -> Result<Self> {
        let session = Session::builder(env)?
            // The CPU, as the VAD: small enough, and Core ML crashes on some models.
            .with_auto_device(ort::session::builder::AutoDevicePolicy::PreferCPU)
            .map_err(|e| anyhow::anyhow!("{e}"))?
            .with_intra_threads(1)
            .map_err(|e| anyhow::anyhow!("{e}"))?
            .commit_from_file(path)
            .with_context(|| format!("loading {}", path.display()))?;
        Ok(Self { session })
    }

    /// The print of `audio` (16 kHz), of its first `MOST` samples; none for
    /// less than `LEAST`.
    pub fn print(&mut self, audio: &[f32]) -> Result<Option<Print>> {
        if audio.len() < LEAST {
            return Ok(None);
        }
        let feats = fbank(&audio[..audio.len().min(MOST)]);
        let frames = feats.len();
        let flat: Vec<f32> = feats.into_iter().flatten().collect();
        let outputs = self.session.run(ort::inputs!["x" => Tensor::from_array(([1usize, frames, BANDS], flat))?])?;
        let (_, e) = outputs["embedding"].try_extract_tensor::<f32>()?;
        Ok(Some(Print::unit(e.to_vec())))
    }
}

/// The model, shared by the threads that check voices.
pub type Shared = Arc<Mutex<Speaker>>;

/// The user's voice, known: the model and their print.
pub struct Known {
    pub speaker: Shared,
    pub print: Print,
}

impl Known {
    /// How like the user's voice `audio` is (`Print::like`); none if it's too
    /// short to tell.
    pub fn like(&self, audio: &[f32]) -> Option<f32> {
        let speech = speech_only(audio);
        let mut speaker = self.speaker.lock().unwrap_or_else(|e| e.into_inner());
        match speaker.print(&speech) {
            Ok(p) => Some(p?.like(&self.print)),
            Err(e) => {
                eprintln!("fsc: voice recognition failed: {e:#}");
                None
            }
        }
    }
}

/// Learning the user's voice: speech is cut into pieces this long (4 s),
/// each gets a print, and theirs is the average.
pub const PIECE: usize = 16000 * 4;
/// A piece this unlike the rest wasn't the same voice (someone else spoke,
/// or a noise): it's left out.
const ODD_ONE: f32 = 0.45;

/// The user's print from `speech` (only speech, 16 kHz). An error says why
/// not, for the user.
pub fn learn(speaker: &mut Speaker, speech: &[f32]) -> Result<Print, String> {
    let speech = speech_only(speech);
    let mut prints = Vec::new();
    for piece in speech.chunks(PIECE).filter(|p| p.len() >= PIECE / 2) {
        match speaker.print(piece) {
            Ok(Some(p)) => prints.push(p),
            Ok(None) => {}
            Err(e) => return Err(format!("voice recognition failed: {e:#}")),
        }
    }
    let kept: Vec<Print> = (0..prints.len())
        .filter(|&i| {
            let rest: Vec<Print> = prints.iter().enumerate().filter(|&(j, _)| j != i).map(|(_, p)| p.clone()).collect();
            Print::mean(&rest).is_none_or(|m| prints[i].like(&m) >= ODD_ONE)
        })
        .map(|i| prints[i].clone())
        .collect();
    if kept.len() < 3 || kept.len() * 3 < prints.len() * 2 {
        return Err("it didn't all sound like one voice: was someone else talking, or a TV on? Try again somewhere quieter".into());
    }
    if kept.len() < prints.len() {
        eprintln!("fsc: learning your voice: left out {} of {} pieces that sounded unlike the rest", prints.len() - kept.len(), prints.len());
    }
    Print::mean(&kept).ok_or_else(|| "nothing was heard".into())
}

/// Where the user's print is kept.
pub fn print_path() -> Option<PathBuf> {
    fsc_core::paths::voice_print()
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Saved {
    /// The model it was made with: a print from another means nothing.
    model: String,
    /// Seconds of speech it's made from.
    seconds: f32,
    print: Vec<f32>,
}

/// The user's print, if they've had it learned (with this model).
pub fn load_print(path: &Path) -> Option<Print> {
    let text = std::fs::read_to_string(path).ok()?;
    let saved: Saved = serde_json::from_str(&text).ok()?;
    let want = fsc_core::models::speaker_path().file_name()?.to_string_lossy().into_owned();
    if saved.model != want {
        eprintln!("fsc: your voice was learned with another model ({}); learn it again with `fsc my-voice learn`", saved.model);
        return None;
    }
    (!saved.print.is_empty()).then(|| Print::unit(saved.print))
}

/// The seconds of speech the user's print is from, if there's one (made
/// with this model).
pub fn learned(path: &Path) -> Option<f32> {
    let saved: Saved = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let want = fsc_core::models::speaker_path().file_name()?.to_string_lossy().into_owned();
    (saved.model == want && !saved.print.is_empty()).then_some(saved.seconds)
}

/// Keep `print`, made from `seconds` of speech (written whole, then moved in).
pub fn save_print(path: &Path, print: &Print, seconds: f32) -> Result<()> {
    let model = fsc_core::models::speaker_path().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let text = serde_json::to_string(&Saved { model, seconds, print: print.0.clone() })?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_filterbank_has_kaldis_frames_and_no_mean() {
        // 1 s of a 440 Hz tone: 100 frames, centred.
        let tone: Vec<f32> = (0..16000).map(|i| (i as f32 * 440.0 * 2.0 * std::f32::consts::PI / RATE).sin() * 0.3).collect();
        let f = fbank(&tone);
        assert_eq!(f.len(), 100);
        assert_eq!(fbank(&tone[..239]).len(), 1);
        assert!(fbank(&[]).is_empty());
        for b in 0..BANDS {
            assert!(f.iter().map(|r| r[b]).sum::<f32>().abs() < 1e-2);
        }
    }

    #[test]
    fn only_speech_is_kept() {
        let tone = |n: usize, amp: f32| (0..n).map(move |i| (i as f32 * 0.3).sin() * amp);
        // Silence, speech, a pause, softer speech, silence.
        let audio: Vec<f32> = tone(8000, 1e-4)
            .chain(tone(16000, 0.3))
            .chain(tone(8000, 1e-4))
            .chain(tone(8000, 0.03))
            .chain(tone(16000, 1e-4))
            .collect();
        let kept = speech_only(&audio).len();
        // Both bits of speech (20 dB apart), a block either side (and the
        // blocks they start and end in), no silence.
        assert!((24000..=24000 + 8 * BLOCK).contains(&kept), "{kept}");
        assert!(speech_only(&[]).is_empty());
    }

    #[test]
    fn prints_compare_by_direction() {
        let a = Print::unit(vec![1.0, 0.0]);
        let b = Print::unit(vec![3.0, 4.0]);
        assert!((a.like(&a) - 1.0).abs() < 1e-6);
        assert!((a.like(&b) - 0.6).abs() < 1e-6);
        let m = Print::mean(&[a.clone(), Print::unit(vec![0.0, 1.0])]).unwrap();
        assert!((m.like(&a) - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
        assert!(Print::mean(&[]).is_none());
    }

    /// The prints match sherpa-onnx's for the same audio (made by its Python
    /// package into `FSC_SV_REF`/ref.json, with the clips as raw f32), and
    /// tell its two speakers apart. Needs the model (`fsc fetch-models`).
    /// `FSC_SV_REF=~/.cache/fsc-sv/ref cargo test -p fsc-audio --release -- --ignored sherpa`
    #[test]
    #[ignore]
    fn prints_match_sherpa_onnx() {
        let dir = PathBuf::from(std::env::var("FSC_SV_REF").expect("FSC_SV_REF"));
        let refs: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("ref.json")).unwrap()).unwrap();
        let env = ort::init().with_name("fsc-test").build().unwrap();
        let mut sp = Speaker::load(&env, &fsc_core::models::speaker_path()).unwrap();
        let mut mine = Vec::new();
        for r in refs.as_array().unwrap() {
            let bytes = std::fs::read(dir.join(r["file"].as_str().unwrap())).unwrap();
            let audio: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
            let want = Print(r["print"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap() as f32).collect());
            let t = std::time::Instant::now();
            let got = sp.print(&audio).unwrap().unwrap();
            println!("{}: {:.5} like sherpa-onnx's, {:.1}s in {:.0} ms", r["file"], got.like(&want), audio.len() as f32 / RATE, t.elapsed().as_secs_f32() * 1000.0);
            assert!(got.like(&want) > 0.999);
            mine.push((r["speaker"].as_str().unwrap().to_string(), got));
        }
        for (a, pa) in &mine {
            for (b, pb) in &mine {
                if a != b {
                    assert!(pa.like(pb) < SAME);
                }
            }
        }
    }

    #[test]
    fn a_print_is_kept_and_read_back() {
        let dir = std::env::temp_dir().join(format!("fsc-print-{}", std::process::id()));
        let path = dir.join("my-voice.json");
        let p = Print::unit(vec![0.5, -0.5, 1.0]);
        save_print(&path, &p, 21.5).unwrap();
        let back = load_print(&path).unwrap();
        assert!((back.like(&p) - 1.0).abs() < 1e-6);
        // Made with another model: not used.
        std::fs::write(&path, r#"{"model":"other.onnx","seconds":20,"print":[1,0,0]}"#).unwrap();
        assert!(load_print(&path).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
