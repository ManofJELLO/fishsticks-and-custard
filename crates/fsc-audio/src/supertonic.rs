//! Supertonic 3 (Supertone; the model OpenRAIL-M), a voice that reads letters:
//! no espeak-ng, and the same ten voices in every language it speaks. Its
//! makers stopped working on it in 2026, so this is FSC's own way of running
//! it, and only the model comes from them.
//!
//! text --its number for each letter--> ids --four models--> PCM
//!
//! The first model says how long the text takes to say, the second turns it
//! into what the third goes by. That one starts from noise and makes it more
//! like speech with each step, and the last turns the result into sound.

use anyhow::{Context, Result, bail};
use ort::session::{RunOptions, Session};
use ort::value::Tensor;
use serde::Deserialize;
use std::path::Path;
use unicode_normalization::UnicodeNormalization;

pub const SAMPLE_RATE: u32 = 44_100;
/// One column of what the third model works on: this much sound, as this
/// many numbers.
const COLUMN: usize = 3072;
const CHANNELS: usize = 144;
/// Steps from noise to speech: as its makers have it, and for a PC that
/// can't keep up with that. No fewer: whisper heard 1.5% of the letters wrong
/// with 8, 1.6% with 5 and 38% with 3 (`supertonic_round_trip`, 2026-12-26).
pub const STEPS: usize = 8;
pub const FEWER_STEPS: usize = 5;
/// More are no quicker (2026-12-26, 8 cores).
pub const THREADS: usize = 2;
/// How much faster than it was taught to its makers have it talk.
const USUAL_SPEED: f32 = 1.05;
/// It's quieter than Piper's voices by about this.
const GAIN: f32 = 2.2;
/// It was taught on no more than this at once. Korean says more with each.
const LONGEST: usize = 300;
const LONGEST_KOREAN: usize = 120;

/// How a voice sounds, and how it takes its time.
#[derive(Deserialize)]
struct Style {
    style_ttl: Numbers,
    style_dp: Numbers,
}

#[derive(Deserialize)]
struct Numbers {
    data: Vec<Vec<Vec<f32>>>,
    dims: [usize; 3],
}

impl Numbers {
    fn tensor(self) -> Result<Tensor<f32>> {
        let all: Vec<f32> = self.data.into_iter().flatten().flatten().collect();
        Ok(Tensor::from_array((self.dims, all))?)
    }
}

pub struct Supertonic {
    duration: Session,
    text: Session,
    steps_on: Session,
    sound: Session,
    pub options: RunOptions,
    /// Its number for each letter, by the letter's own; -1 for none.
    letters: Vec<i64>,
    manner: Tensor<f32>,
    timing: Tensor<f32>,
    pub lang: &'static str,
    pub steps: usize,
}

impl Supertonic {
    /// `session` loads a model; `file` says where each is.
    pub fn load(session: impl Fn(&Path) -> Result<Session>, options: RunOptions, file: impl Fn(&str) -> std::path::PathBuf, lang: &'static str, style: &str) -> Result<Self> {
        let read = |f: &str| {
            let path = file(f);
            std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))
        };
        let style: Style = serde_json::from_str(&read(&format!("{style}.json"))?)?;
        Ok(Self {
            duration: session(&file("duration_predictor.onnx"))?,
            text: session(&file("text_encoder.onnx"))?,
            steps_on: session(&file("vector_estimator.onnx"))?,
            sound: session(&file("vocoder.onnx"))?,
            options,
            letters: serde_json::from_str(&read("unicode_indexer.json")?)?,
            manner: style.style_ttl.tensor()?,
            timing: style.style_dp.tensor()?,
            lang,
            steps: STEPS,
        })
    }

    /// `text` as mono f32 at `SAMPLE_RATE`, `rate` times as fast as usual.
    /// Nothing when there's nothing to say in it.
    pub fn say(&mut self, text: &str, rate: f32) -> Result<Vec<f32>> {
        let text = readable(text, self.lang);
        if !text.chars().any(char::is_alphanumeric) {
            return Ok(Vec::new());
        }
        let ids: Vec<i64> = format!("<{0}>{text}</{0}>", self.lang).chars().filter_map(|c| self.letters.get(c as usize).copied().filter(|id| *id >= 0)).collect();
        let n = ids.len();
        let ids = Tensor::from_array(([1usize, n], ids))?;
        let ids_mask = Tensor::from_array(([1usize, 1, n], vec![1f32; n]))?;
        let secs = {
            let out = self.duration.run_with_options(ort::inputs!["text_ids" => &ids, "style_dp" => &self.timing, "text_mask" => &ids_mask], &self.options)?;
            let (_, secs) = out[0].try_extract_tensor::<f32>()?;
            secs.first().copied().unwrap_or(0.0) / (USUAL_SPEED * rate)
        };
        // Far more than the longest text it's given takes.
        if !(secs > 0.0 && secs < 120.0) {
            bail!("the voice wants {secs} s for {text:?}");
        }
        let samples = (secs * SAMPLE_RATE as f32) as usize;
        let columns = samples.div_ceil(COLUMN).max(1);
        let words = {
            let out = self.text.run_with_options(ort::inputs!["text_ids" => &ids, "style_ttl" => &self.manner, "text_mask" => &ids_mask], &self.options)?;
            let (shape, data) = out[0].try_extract_tensor::<f32>()?;
            Tensor::from_array((shape.to_vec(), data.to_vec()))?
        };
        let shape = [1usize, CHANNELS, columns];
        let mask = Tensor::from_array(([1usize, 1, columns], vec![1f32; columns]))?;
        let total = Tensor::from_array(([1usize], vec![self.steps as f32]))?;
        let mut speech = noise(&text, CHANNELS * columns);
        for step in 0..self.steps {
            let out = self.steps_on.run_with_options(
                ort::inputs![
                    "noisy_latent" => Tensor::from_array((shape, speech))?,
                    "text_emb" => &words,
                    "style_ttl" => &self.manner,
                    "latent_mask" => &mask,
                    "text_mask" => &ids_mask,
                    "current_step" => Tensor::from_array(([1usize], vec![step as f32]))?,
                    "total_step" => &total,
                ],
                &self.options,
            )?;
            speech = out[0].try_extract_tensor::<f32>()?.1.to_vec();
        }
        let out = self.sound.run_with_options(ort::inputs!["latent" => Tensor::from_array((shape, speech))?], &self.options)?;
        let (_, pcm) = out[0].try_extract_tensor::<f32>()?;
        Ok(trimmed(&pcm[..samples.min(pcm.len())]).iter().map(|s| louder(*s)).collect())
    }
}

/// Without the half second or so of quiet it leaves at both ends, which
/// would have each reply start late and stop for over a second between
/// sentences.
fn trimmed(pcm: &[f32]) -> &[f32] {
    /// 5 ms.
    const PIECE: usize = SAMPLE_RATE as usize / 200;
    /// Kept before and after, as a soft "f" or "s" is quieter than this looks for.
    const BEFORE: usize = 8 * PIECE;
    const AFTER: usize = 20 * PIECE;
    const QUIET: f32 = 0.003;
    let loud = |p: &[f32]| p.iter().map(|s| s * s).sum::<f32>() / p.len() as f32 > QUIET * QUIET;
    let Some(first) = pcm.chunks(PIECE).position(loud) else { return &[] };
    let last = pcm.chunks(PIECE).rposition(loud).unwrap_or(first);
    &pcm[(first * PIECE).saturating_sub(BEFORE)..((last + 1) * PIECE + AFTER).min(pcm.len())]
}

/// As loud as the other voices, with peaks rounded off rather than cut.
fn louder(s: f32) -> f32 {
    const ROUND_FROM: f32 = 0.7;
    let s = s * GAIN;
    let over = s.abs() - ROUND_FROM;
    if over <= 0.0 { s } else { s.signum() * (ROUND_FROM + (1.0 - ROUND_FROM) * (over / (1.0 - ROUND_FROM)).tanh()) }
}

/// `n` numbers of noise to start from. The same for the same text, so what
/// goes wrong once can be heard again.
fn noise(text: &str, n: usize) -> Vec<f32> {
    let mut state = text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    // SplitMix64, 0 to 1 without the 0.
    let mut next = || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (((z ^ (z >> 31)) >> 11) + 1) as f64 / (1u64 << 53) as f64
    };
    let mut out = Vec::with_capacity(n + 1);
    while out.len() < n {
        // Two evenly spread numbers make two normally spread ones (Box-Muller).
        let (r, a) = ((-2.0 * next().ln()).sqrt(), std::f64::consts::TAU * next());
        out.extend([(r * a.cos()) as f32, (r * a.sin()) as f32]);
    }
    out.truncate(n);
    out
}

/// `text` as it was taught to read: letters and their marks apart, plain
/// quotes and dashes, and always an end.
fn readable(text: &str, lang: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.nfkd() {
        match c {
            '–' | '—' | '‑' | '−' => out.push('-'),
            '“' | '”' | '„' => out.push('"'),
            '‘' | '’' | '´' | '`' => out.push('\''),
            '_' | '[' | ']' | '|' | '/' | '#' | '→' | '←' | '\\' => out.push(' '),
            '@' if lang == "en" => out.push_str(" at "),
            c if c.is_whitespace() => out.push(' '),
            c => out.push(c),
        }
    }
    let mut out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for mark in [",", ".", "!", "?", ";", ":"] {
        out = out.replace(&format!(" {mark}"), mark);
    }
    if !out.ends_with(|c: char| ".!?;:,'\")}»。」』".contains(c)) {
        out.push('.');
    }
    out
}

/// `text` a sentence at a time, none longer than it can say at once.
pub fn sentences(text: &str, lang: &str) -> Vec<String> {
    let longest = if lang == "ko" { LONGEST_KOREAN } else { LONGEST };
    let mut out = Vec::new();
    for line in text.lines() {
        let line = if lang == "en" { &crate::numbers::in_words(line) } else { line };
        let mut start = 0;
        for (i, c) in line.char_indices() {
            let end = i + c.len_utf8();
            if !matches!(c, '.' | '?' | '!' | '…' | '।') || !line[end..].starts_with(char::is_whitespace) {
                continue;
            }
            let (so_far, before) = (line[start..end].trim(), &line[start..i]);
            // "14. März", "Dr. Smith", and "Yes.", which is too short to say alone.
            let goes_on = c == '.' && (before.ends_with(|c: char| c.is_ascii_digit()) || crate::tts::is_short_for(before));
            if !goes_on && so_far.chars().count() >= crate::tts::LEAST_PART {
                split_long(so_far, longest, &mut out);
                start = end;
            }
        }
        split_long(line[start..].trim(), longest, &mut out);
    }
    out
}

/// `text` in parts of at most `longest` characters: up to a comma where
/// there's one, else a space.
fn split_long(mut text: &str, longest: usize, out: &mut Vec<String>) {
    while let Some((most, _)) = text.char_indices().nth(longest) {
        let head = &text[..most];
        let at = head.rfind([',', ';', ':']).map(|i| i + 1).filter(|i| *i >= most / 3 && text[*i..].starts_with(' '));
        let at = at.or_else(|| head.rfind(' ')).filter(|i| *i > 0).unwrap_or(most);
        out.push(text[..at].trim().to_string());
        text = text[at..].trim();
    }
    if !text.is_empty() {
        out.push(text.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_made_readable() {
        assert_eq!(readable("It’s done — see “notes”… OK", "en"), "It's done - see \"notes\"... OK.");
        assert_eq!(readable("mail me@example.com , now !", "en"), "mail me at example.com, now!");
        // Letters and their marks apart.
        assert_eq!(readable("déjà", "fr"), "de\u{301}ja\u{300}.");
    }

    #[test]
    fn sentences_end_where_they_should() {
        let all = |t: &str| sentences(t, "en");
        assert_eq!(all("The tests have passed. Shall I fix the rest?"), ["The tests have passed.", "Shall I fix the rest?"]);
        assert_eq!(all("Yes. It should be dry today."), ["Yes. It should be dry today."]);
        assert_eq!(all("Yesterday I asked Dr. Smith about it."), ["Yesterday I asked Dr. Smith about it."]);
        assert_eq!(sentences("Das Treffen ist am 14. März um 15:30 Uhr.", "de").len(), 1);
        assert_eq!(all("Version 3.5 is out now"), ["Version three point five is out now"]);
        assert_eq!(all("one line\nand another\n\n"), ["one line", "and another"]);
        assert!(all(" ").is_empty());
    }

    #[test]
    fn long_sentences_are_cut_at_commas() {
        let text = format!("{}, {}", "word ".repeat(40).trim(), "word ".repeat(80).trim());
        let parts = sentences(&text, "en");
        assert!(parts.iter().all(|p| p.chars().count() <= LONGEST), "{parts:?}");
        assert!(parts[0].ends_with(','));
        assert_eq!(parts.join(" "), text);
        // Nowhere to cut, and letters longer than a byte.
        let parts = sentences(&"é".repeat(700), "en");
        assert_eq!(parts.iter().map(|p| p.chars().count()).collect::<Vec<_>>(), [300, 300, 100]);
    }

    #[test]
    fn noise_is_spread_as_it_should_be() {
        let n = noise("hello", 100_001);
        assert_eq!(n.len(), 100_001);
        let mean = n.iter().sum::<f32>() / n.len() as f32;
        let var = n.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / n.len() as f32;
        assert!(mean.abs() < 0.02 && (var - 1.0).abs() < 0.02, "{mean} {var}");
        assert_eq!(n[..9], noise("hello", 9));
        assert_ne!(n[..9], noise("hullo", 9));
    }

    #[test]
    fn quiet_ends_go_and_peaks_stay_below_one() {
        let mut pcm = vec![0.0005f32; 44_100];
        pcm[20_000..30_000].fill(0.3);
        let t = trimmed(&pcm);
        assert!((10_000..17_000).contains(&t.len()), "{}", t.len());
        assert!(trimmed(&[0.0; 5000]).is_empty() && trimmed(&[]).is_empty());
        assert_eq!(louder(0.1), 0.1 * GAIN);
        assert!(louder(1.0) <= 1.0 && louder(-1.0) >= -1.0 && louder(0.5) > louder(0.4));
    }
}
