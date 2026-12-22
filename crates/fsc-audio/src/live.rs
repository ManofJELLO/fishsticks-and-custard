//! Live text: what the user is saying, shown as they say it. Moonshine's
//! streaming models (Moonshine AI, MIT; downloaded on request, in ONNX
//! Runtime's own format) hear audio as it comes, 80 ms at a time, and a
//! transcript of all of it so far can be had at any moment, for little
//! work. Whisper still makes the text that's sent: this is only to watch.
//!
//! Five models in a row, as Moonshine's own C++ runs them
//! (`core/moonshine-streaming-model.cpp`): the frontend turns each 80 ms of
//! audio into features, keeping what it needs of the last in buffers that
//! go in and out with each chunk; the encoder runs over the features with
//! 16 frames of left context per layer and 16 frames of lookahead, so only
//! frames that far back are final; the adapter turns each new encoded frame
//! into decoder memory; the decoder writes the text from the start each
//! time, a token at a time, from the memory's keys and values (`cross_kv`).

use std::path::Path;

use anyhow::{Context, Result, bail};
use ort::session::{Session, SessionInputValue};
use ort::value::{DynTensor, Tensor};
use serde::Deserialize;

/// The frontend takes audio in pieces this long (80 ms): its graph loses
/// what's left over of any other length.
const CHUNK: usize = 1280;
/// Text is at most this many tokens per second of audio, as Moonshine has it.
const TOKENS_PER_SEC: f32 = 6.5;
const MAX_TOKENS: usize = 448;
/// Encoded frames come 50 a second.
const FRAME_SECS: f32 = 0.02;

#[derive(Deserialize)]
struct Config {
    encoder_dim: usize,
    decoder_dim: usize,
    depth: usize,
    nheads: usize,
    head_dim: usize,
    vocab_size: usize,
    bos_id: i64,
    eos_id: i64,
    total_lookahead: usize,
    d_model_frontend: usize,
    c1: usize,
}

/// A language's streaming model, loaded.
pub struct Live {
    frontend: Session,
    encoder: Session,
    adapter: Session,
    cross_kv: Session,
    decoder: Session,
    /// The frontend's weights, which it takes as inputs (`frontend.weights.ort`
    /// makes them, once).
    weights: Vec<(String, DynTensor)>,
    /// Newer encoders take a cache of their own; left empty, they work as the
    /// older ones, from the left context fed again each time.
    encoder_cache: bool,
    cfg: Config,
    tokens: Vec<Vec<u8>>,
}

/// One utterance being heard.
pub struct Stream {
    /// Audio short of a whole `CHUNK`.
    pending: Vec<f32>,
    sample_buffer: Vec<f32>,
    sample_len: i64,
    conv1: Vec<f32>,
    conv2: Vec<f32>,
    frame_count: i64,
    /// Every feature so far, `encoder_dim` each.
    features: Vec<f32>,
    /// Features already encoded for good (past the lookahead).
    emitted: usize,
    /// The decoder's memory, `decoder_dim` a frame.
    memory: Vec<f32>,
}

fn session(env: &ort::environment::Environment, path: &Path) -> Result<Session> {
    Session::builder(env)?
        .with_auto_device(ort::session::builder::AutoDevicePolicy::PreferCPU)
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .with_intra_threads(1)
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .commit_from_file(path)
        .with_context(|| format!("loading {}", path.display()))
}

impl Live {
    /// The model in `dir` (the files Moonshine's library downloads).
    pub fn load(env: &ort::environment::Environment, dir: &Path) -> Result<Self> {
        let cfg: Config = serde_json::from_str(&std::fs::read_to_string(dir.join("streaming_config.json"))?)
            .context("reading streaming_config.json")?;
        let mut maker = session(env, &dir.join("frontend.weights.ort"))?;
        let mut weights = Vec::new();
        {
            let outputs = maker.run(Vec::<(String, SessionInputValue)>::new())?;
            for (name, value) in outputs.iter() {
                let (shape, data) = value.try_extract_tensor::<f32>()?;
                weights.push((name.to_string(), Tensor::from_array((shape.to_vec(), data.to_vec()))?.upcast()));
            }
        }
        let encoder = session(env, &dir.join("encoder.ort"))?;
        let encoder_cache = encoder.inputs().iter().any(|i| i.name() == "cache");
        let tokens = parse_tokens(&std::fs::read(dir.join("tokenizer.bin"))?)?;
        if tokens.len() < cfg.vocab_size {
            bail!("the tokenizer has {} tokens, the model {}", tokens.len(), cfg.vocab_size);
        }
        Ok(Self {
            frontend: session(env, &dir.join("frontend.model.ort"))?,
            encoder,
            adapter: session(env, &dir.join("adapter.ort"))?,
            cross_kv: session(env, &dir.join("cross_kv.ort"))?,
            decoder: session(env, &dir.join("decoder_kv.ort"))?,
            weights,
            encoder_cache,
            cfg,
            tokens,
        })
    }

    pub fn stream(&self) -> Stream {
        Stream {
            pending: Vec::new(),
            sample_buffer: vec![0.0; 79],
            sample_len: 0,
            conv1: vec![0.0; self.cfg.d_model_frontend * 4],
            conv2: vec![0.0; self.cfg.c1 * 4],
            frame_count: 0,
            features: Vec::new(),
            emitted: 0,
            memory: Vec::new(),
        }
    }

    /// More of what's being said (16 kHz).
    pub fn hear(&mut self, s: &mut Stream, audio: &[f32]) -> Result<()> {
        s.pending.extend_from_slice(audio);
        let whole = s.pending.len() / CHUNK * CHUNK;
        let chunks: Vec<f32> = s.pending.drain(..whole).collect();
        for chunk in chunks.chunks(CHUNK) {
            self.frontend_step(s, chunk)?;
        }
        Ok(())
    }

    fn frontend_step(&mut self, s: &mut Stream, chunk: &[f32]) -> Result<()> {
        let c = &self.cfg;
        let mut inputs: Vec<(String, SessionInputValue)> = vec![
            ("audio_chunk".into(), Tensor::from_array(([1usize, chunk.len()], chunk.to_vec()))?.into()),
            ("sample_buffer".into(), Tensor::from_array(([1usize, 79], s.sample_buffer.clone()))?.into()),
            ("sample_len".into(), Tensor::from_array(([1usize], vec![s.sample_len]))?.into()),
            ("conv1_buffer".into(), Tensor::from_array(([1usize, c.d_model_frontend, 4], s.conv1.clone()))?.into()),
            ("conv2_buffer".into(), Tensor::from_array(([1usize, c.c1, 4], s.conv2.clone()))?.into()),
            ("frame_count".into(), Tensor::from_array(([1usize], vec![s.frame_count]))?.into()),
        ];
        for (name, w) in &self.weights {
            inputs.push((name.clone(), w.into()));
        }
        let out = self.frontend.run(inputs)?;
        let (_, features) = out["features"].try_extract_tensor::<f32>()?;
        s.features.extend_from_slice(features);
        s.sample_buffer = out["sample_buffer_out"].try_extract_tensor::<f32>()?.1.to_vec();
        s.sample_len = out["sample_len_out"].try_extract_tensor::<i64>()?.1[0];
        s.conv1 = out["conv1_buffer_out"].try_extract_tensor::<f32>()?.1.to_vec();
        s.conv2 = out["conv2_buffer_out"].try_extract_tensor::<f32>()?.1.to_vec();
        s.frame_count = out["frame_count_out"].try_extract_tensor::<i64>()?.1[0];
        if s.conv1.len() != c.d_model_frontend * 4 || s.conv2.len() != c.c1 * 4 || s.sample_buffer.len() != 79 {
            bail!("the frontend's buffers came back the wrong size");
        }
        Ok(())
    }

    /// Encode what's final of the features (all of it when `last`) into
    /// memory.
    fn encode(&mut self, s: &mut Stream, last: bool) -> Result<()> {
        let dim = self.cfg.encoder_dim;
        let total = s.features.len() / dim;
        let stable = if last { total } else { total.saturating_sub(self.cfg.total_lookahead) };
        if stable <= s.emitted {
            return Ok(());
        }
        let new = stable - s.emitted;
        let start = s.emitted.saturating_sub(16 * self.cfg.depth);
        let window = s.features[start * dim..].to_vec();
        let mut inputs: Vec<(String, SessionInputValue)> =
            vec![("features".into(), Tensor::from_array(([1usize, total - start, dim], window))?.into())];
        if self.encoder_cache {
            let cache = vec![0f32; self.cfg.depth * 16 * dim];
            inputs.push(("cache".into(), Tensor::from_array(([self.cfg.depth, 1usize, 16, dim], cache))?.into()));
            inputs.push(("cache_valid".into(), Tensor::from_array(([16usize], vec![0f32; 16]))?.into()));
        }
        let encoded = {
            let out = self.encoder.run(inputs)?;
            let (shape, data) = out["encoded"].try_extract_tensor::<f32>()?;
            let from = s.emitted - start;
            if shape.len() != 3 || (shape[1] as usize) < from + new {
                bail!("the encoder gave {shape:?} for {} frames", total - start);
            }
            data[from * dim..(from + new) * dim].to_vec()
        };
        let pos = (s.memory.len() / self.cfg.decoder_dim) as i64;
        let out = self.adapter.run(ort::inputs![
            "encoded" => Tensor::from_array(([1usize, new, dim], encoded))?,
            "pos_offset" => Tensor::from_array(([1usize], vec![pos]))?,
        ])?;
        s.memory.extend_from_slice(out["memory"].try_extract_tensor::<f32>()?.1);
        s.emitted = stable;
        Ok(())
    }

    /// What's been said so far. `last`: that was all of it.
    pub fn text(&mut self, s: &mut Stream, last: bool) -> Result<String> {
        self.encode(s, last)?;
        let c = &self.cfg;
        let frames = s.memory.len() / c.decoder_dim;
        if frames == 0 {
            return Ok(String::new());
        }
        let (k_cross, v_cross) = {
            let out = self.cross_kv.run(ort::inputs![
                "memory" => Tensor::from_array(([1usize, frames, c.decoder_dim], s.memory.clone()))?,
            ])?;
            let k = out["k_cross"].try_extract_tensor::<f32>()?;
            let v = out["v_cross"].try_extract_tensor::<f32>()?;
            (Tensor::from_array((k.0.to_vec(), k.1.to_vec()))?, Tensor::from_array((v.0.to_vec(), v.1.to_vec()))?)
        };
        let most = ((frames as f32 * FRAME_SECS * TOKENS_PER_SEC).ceil() as usize).min(MAX_TOKENS);
        let (mut k_self, mut v_self) = (Vec::new(), Vec::new());
        let mut cached = 0usize;
        let mut token = c.bos_id;
        let mut said = Vec::new();
        for _ in 0..most {
            let shape = [c.depth, 1usize, c.nheads, cached, c.head_dim];
            let out = self.decoder.run(ort::inputs![
                "token" => Tensor::from_array(([1usize, 1], vec![token]))?,
                "k_self" => Tensor::from_array((shape, std::mem::take(&mut k_self)))?,
                "v_self" => Tensor::from_array((shape, std::mem::take(&mut v_self)))?,
                "out_k_cross" => &k_cross,
                "out_v_cross" => &v_cross,
            ])?;
            let (_, logits) = out["logits"].try_extract_tensor::<f32>()?;
            let row = &logits[logits.len().saturating_sub(c.vocab_size)..];
            token = row.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map_or(c.eos_id, |(i, _)| i as i64);
            if token == c.eos_id {
                break;
            }
            said.push(token);
            let (shape, k) = out["out_k_self"].try_extract_tensor::<f32>()?;
            cached = shape.get(3).copied().unwrap_or(0) as usize;
            k_self = k.to_vec();
            v_self = out["out_v_self"].try_extract_tensor::<f32>()?.1.to_vec();
        }
        Ok(words(&self.tokens, &said))
    }
}

/// Moonshine's `tokenizer.bin`: each token's bytes, after a one-byte length
/// (two bytes past 127), optionally after a header saying how many.
fn parse_tokens(data: &[u8]) -> Result<Vec<Vec<u8>>> {
    const MAGIC: &[u8] = &[0xFF, 0xFF, b'B', b'T', b'O', b'K'];
    let (mut at, count) = if data.starts_with(MAGIC) && data.len() >= 16 {
        if data[6] != 1 {
            bail!("tokenizer format {} isn't known", data[6]);
        }
        (16, u32::from_le_bytes([data[8], data[9], data[10], data[11]]) as usize)
    } else {
        (0, 0)
    };
    let mut tokens = Vec::new();
    while at < data.len() && (count == 0 || tokens.len() < count) {
        let first = data[at] as usize;
        at += 1;
        let len = if first < 128 {
            first
        } else {
            let second = *data.get(at).context("the tokenizer is cut short")? as usize;
            at += 1;
            second * 128 + first - 128
        };
        let bytes = data.get(at..at + len).context("the tokenizer is cut short")?;
        tokens.push(bytes.to_vec());
        at += len;
    }
    if tokens.is_empty() {
        bail!("the tokenizer has no tokens");
    }
    Ok(tokens)
}

/// The text of `ids`: special tokens (`<…>`) left out, U+2581 for a space.
fn words(tokens: &[Vec<u8>], ids: &[i64]) -> String {
    let mut bytes = Vec::new();
    for &id in ids {
        let Some(t) = tokens.get(id as usize) else { continue };
        if t.len() > 2 && t[0] == b'<' && t[t.len() - 1] == b'>' {
            continue;
        }
        bytes.extend_from_slice(t);
    }
    String::from_utf8_lossy(&bytes).replace('\u{2581}', " ").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_read_both_ways() {
        // Flat: "a", "", a 130-byte token, "▁b".
        let long = vec![b'x'; 130];
        let mut flat = vec![1, b'a', 0, 130 % 128 + 128, 1];
        flat.extend_from_slice(&long);
        flat.push(4);
        flat.extend_from_slice("▁b".as_bytes());
        let t = parse_tokens(&flat).unwrap();
        assert_eq!(t.len(), 4);
        assert_eq!(t[2].len(), 130);
        assert_eq!(words(&t, &[0, 3]), "a b");
        // With a header promising two.
        let mut h = vec![0xFF, 0xFF, b'B', b'T', b'O', b'K', 1, 1, 2, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF];
        h.extend_from_slice(&[3, b'<', b's', b'>', 1, b'c', 1, b'd']);
        let t = parse_tokens(&h).unwrap();
        assert_eq!(t.len(), 2);
        assert_eq!(words(&t, &[0, 1]), "c");
        assert!(parse_tokens(&[5, b'a']).is_err());
    }

    /// The English model on a Piper question, as the Python prototype heard
    /// it. Needs it downloaded: `FSC_LIVE_MODEL=<dir> cargo test -p fsc-audio
    /// --release -- --ignored --nocapture live_`.
    #[test]
    #[ignore]
    fn live_text_as_it_comes() {
        let dir = std::env::var("FSC_LIVE_MODEL").expect("FSC_LIVE_MODEL");
        let wav = std::env::var("FSC_LIVE_WAV").expect("FSC_LIVE_WAV: 16 kHz mono f32le");
        let audio: Vec<f32> =
            std::fs::read(wav).unwrap().as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
        let mut live = Live::load(crate::tests::test_env(), Path::new(&dir)).unwrap();
        let mut s = live.stream();
        let t = std::time::Instant::now();
        for piece in audio.chunks(CHUNK * 6) {
            live.hear(&mut s, piece).unwrap();
            eprintln!("{:?}", live.text(&mut s, false).unwrap());
        }
        live.hear(&mut s, &vec![0.0; CHUNK * 8]).unwrap();
        let text = live.text(&mut s, true).unwrap();
        eprintln!("{text:?} in {:.2}s for {:.1}s", t.elapsed().as_secs_f32(), audio.len() as f32 / 16000.0);
        assert!(text.starts_with("Tell me three things I could cook tonight"), "{text}");
    }
}
