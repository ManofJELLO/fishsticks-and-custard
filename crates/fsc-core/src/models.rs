//! Where the speech models live and where they come from.
//! `fsc fetch-models` downloads anything missing into `models_dir()`.
//!
//! Downloads come from fixed upstream revisions (`model_hashes`), and every
//! file this version offers is checked against the SHA-256 recorded for it:
//! when downloaded, and once more before its first use (files fetched by
//! older versions included). whisper.cpp and ONNX Runtime parse these files
//! in C/C++, so a replaced upload must never load. A model named in the
//! config that isn't listed has no checksum: it comes from the same fixed
//! revision, unchecked, and the log says so.

use std::path::PathBuf;

use crate::config::VoiceConfig;
use crate::model_hashes::{MOONSHINE_REV, PIPER_REV, SHA256, SILERO_REV, SPEAKER_REV, SUPERTONIC_REV, WHISPER_REV};

pub struct ModelFile {
    /// What it's for, shown while downloading.
    pub label: &'static str,
    /// `None` when the configured name can't be turned into a download.
    pub url: Option<String>,
    pub path: PathBuf,
    /// Fetched by `fsc fetch-models`, but nothing is missing without it
    /// (the smaller model for when there's no GPU).
    pub optional: bool,
}

impl ModelFile {
    /// The SHA-256 this version expects, for any file it offers. `None` for a
    /// voice or whisper model named in the config but not known here.
    pub fn sha256(&self) -> Option<&'static str> {
        let name = self.path.file_name()?.to_str()?;
        // A live-text model's files are named alike in each language's folder,
        // and Supertonic's names say little without theirs.
        let folder = self.path.parent().and_then(|p| p.file_name()).and_then(|n| n.to_str());
        let folder = folder.filter(|f| f.contains("-streaming-") || *f == SUPERTONIC);
        let key = folder.map_or_else(|| name.to_string(), |f| format!("{f}/{name}"));
        SHA256.iter().find(|(n, _)| *n == key).map(|(_, sha)| *sha)
    }
}

/// The local data folder: on Windows `%LOCALAPPDATA%`, so ~1 GB of models
/// don't travel with a roaming profile. (On Linux and macOS it's the same
/// folder as `data_dir`.)
pub fn models_dir() -> PathBuf {
    directories::BaseDirs::new()
        .map(|d| d.data_local_dir().join("fsc").join("models"))
        .unwrap_or_else(|| PathBuf::from(".fsc-models"))
}

pub fn whisper_path(v: &VoiceConfig) -> PathBuf {
    models_dir().join(format!("ggml-{}.bin", v.whisper_model))
}

/// The wake phrase's own model (`voice.wake_model`), if it has one: only
/// when it's a smaller kind of model than `whisper_model`, as it's there to
/// be quicker. (Someone running `base` keeps hearing it with `base`.)
pub fn wake_path(v: &VoiceConfig) -> Option<PathBuf> {
    wake_beside(v, v.whisper_model.trim())
}

fn wake_beside(v: &VoiceConfig, main: &str) -> Option<PathBuf> {
    let name = v.wake_model.trim();
    separate_wake(name, main).then(|| ggml_path(name))
}

fn ggml_path(name: &str) -> PathBuf {
    models_dir().join(format!("ggml-{name}.bin"))
}

/// The model used instead of `whisper_model` when whisper runs on the CPU
/// (`voice.cpu_model`): only when it's a smaller kind, as it's there to be
/// quicker.
pub fn cpu_path(v: &VoiceConfig) -> Option<PathBuf> {
    let name = v.cpu_model.trim();
    separate_wake(name, v.whisper_model.trim()).then(|| ggml_path(name))
}

/// The whisper models to load: the usual pair, and the pair for the CPU.
#[derive(Debug, Clone, PartialEq)]
pub struct SpeechModels {
    pub main: PathBuf,
    pub wake: Option<PathBuf>,
    /// For when whisper runs on the CPU: `cpu_model`, and the wake model
    /// beside it (if that's smaller still). `None`: the usual pair.
    pub cpu: Option<(PathBuf, Option<PathBuf>)>,
    /// For when even those are slow there: `slow_cpu_model`, which then
    /// listens for the wake phrase too.
    pub slow: Option<PathBuf>,
}

pub fn speech_models(v: &VoiceConfig) -> SpeechModels {
    let cpu = cpu_path(v).map(|p| (p, wake_beside(v, v.cpu_model.trim())));
    SpeechModels { main: whisper_path(v), wake: wake_path(v), cpu, slow: slow_path(v) }
}

/// The model for a slow CPU (`voice.slow_cpu_model`): only when it's smaller
/// than the one it would replace, and not when `cpu_model` is empty, which
/// asks for the usual model however slow it is.
pub fn slow_path(v: &VoiceConfig) -> Option<PathBuf> {
    if v.cpu_model.trim().is_empty() {
        return None;
    }
    let name = v.slow_cpu_model.trim();
    let usual = cpu_path(v).map_or(v.whisper_model.trim(), |_| v.cpu_model.trim());
    separate_wake(name, usual).then(|| ggml_path(name))
}

/// A whisper model no bigger than "small", by its file name.
pub fn is_small(path: &std::path::Path) -> bool {
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    separate_wake(name.strip_prefix("ggml-").unwrap_or(&name), "medium")
}

/// Smaller kinds of whisper model: is `small` one, compared with `big`?
fn separate_wake(small: &str, big: &str) -> bool {
    // tiny < base < small < medium < large; a name we don't know counts as
    // large (a custom main model, say).
    let size = |name: &str| {
        let kind = name.split(['-', '.']).next().unwrap_or("");
        ["tiny", "base", "small", "medium"].iter().position(|k| *k == kind).unwrap_or(4)
    };
    !small.is_empty() && small != big && size(small) < size(big)
}

pub fn vad_path() -> PathBuf {
    models_dir().join("silero_vad.onnx")
}

/// The speaker model, which knows the user's voice once it's learned.
pub fn speaker_path() -> PathBuf {
    models_dir().join("3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx")
}

/// The speaker model's download. Optional: only needed once the user has
/// their voice learned (`fsc my-voice learn` fetches it then).
pub fn speaker_file() -> ModelFile {
    let name = speaker_path().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    ModelFile {
        label: "voice recognition (3D-Speaker CAM++)",
        url: Some(format!("https://huggingface.co/csukuangfj/speaker-embedding-models/resolve/{SPEAKER_REV}/{name}")),
        path: speaker_path(),
        optional: true,
    }
}

pub fn piper_path(voice: &str) -> PathBuf {
    models_dir().join(format!("{voice}.onnx"))
}

pub fn piper_config_path(voice: &str) -> PathBuf {
    models_dir().join(format!("{voice}.onnx.json"))
}

/// The folder its files are in.
const SUPERTONIC: &str = "supertonic-3";

pub fn supertonic_path(file: &str) -> PathBuf {
    models_dir().join(SUPERTONIC).join(file)
}

/// Supertonic 3 (Supertone's archive of it): four models, the numbers it
/// knows each letter by, and its voices. The same for all of them.
fn supertonic_files() -> Vec<ModelFile> {
    let models = ["vector_estimator.onnx", "vocoder.onnx", "text_encoder.onnx", "duration_predictor.onnx", "unicode_indexer.json"];
    let files = models.map(|f| ("onnx", f.to_string())).into_iter();
    let styles = crate::voices::SUPERTONIC_STYLES.map(|s| ("voice_styles", format!("{s}.json")));
    files
        .chain(styles)
        .map(|(folder, f)| ModelFile {
            label: "voice (supertonic)",
            url: Some(format!("https://huggingface.co/supertone-oss-archive/supertonic-3/resolve/{SUPERTONIC_REV}/{folder}/{f}")),
            path: supertonic_path(&f),
            optional: false,
        })
        .collect()
}

/// Two voices that come in the same download.
pub fn same_download(a: &str, b: &str) -> bool {
    let shared = |v| crate::voices::supertonic(v).is_some();
    a == b || (shared(a) && shared(b))
}

/// A voice's files: a Piper voice's two, or all of Supertonic.
pub fn voice_files(voice: &str) -> Vec<ModelFile> {
    if crate::voices::supertonic(voice).is_some() {
        return supertonic_files();
    }
    let base = piper_base_url(voice);
    vec![
        ModelFile { label: "voice (piper)", url: base.as_ref().map(|b| format!("{b}.onnx")), path: piper_path(voice) , optional: false },
        ModelFile { label: "voice config (piper)", url: base.map(|b| format!("{b}.onnx.json")), path: piper_config_path(voice) , optional: false },
    ]
}

/// The voice is downloaded. Cheap (no hashing), for menus.
pub fn has_voice(voice: &str) -> bool {
    voice_files(voice).iter().all(|m| m.path.exists())
}

/// The voice is downloaded and its files check out (see `verified`).
pub fn voice_ready(voice: &str) -> bool {
    voice_files(voice).iter().all(|m| m.path.exists() && verified(m))
}

/// `m`'s file on disk matches its recorded SHA-256, or has none recorded.
/// Hashed once: a match leaves `<file>.ok` with its size and time, so
/// later checks are a `stat`. A mismatch moves the file to `<file>.bad`,
/// so it's missing (and downloaded again) rather than loaded.
pub fn verified(m: &ModelFile) -> bool {
    let Some(want) = m.sha256() else { return true };
    let Some(stamp) = stamp(m, want) else { return false };
    let marker = marker(m);
    if std::fs::read_to_string(&marker).is_ok_and(|s| s.trim() == stamp) {
        return true;
    }
    match sha256_of(&m.path) {
        Ok(got) if got == want => {
            let _ = std::fs::write(&marker, format!("{stamp}\n"));
            true
        }
        Ok(got) => {
            let bad = PathBuf::from(format!("{}.bad", m.path.display()));
            eprintln!(
                "fsc: {} doesn't match its checksum (SHA-256 {got}, expected {want}); moved to {} and not used",
                m.path.display(),
                bad.display()
            );
            let _ = std::fs::rename(&m.path, &bad);
            let _ = std::fs::remove_file(&marker);
            false
        }
        Err(e) => {
            eprintln!("fsc: couldn't check {}: {e}", m.path.display());
            false
        }
    }
}

/// `<file>.ok`: the file matched its checksum as it was then.
fn marker(m: &ModelFile) -> PathBuf {
    PathBuf::from(format!("{}.ok", m.path.display()))
}

/// The file's size and time, with the checksum it matched.
fn stamp(m: &ModelFile, sha: &str) -> Option<String> {
    let meta = std::fs::metadata(&m.path).ok()?;
    let time = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some(format!("{} {time} {sha}", meta.len()))
}

fn sha256_of(path: &std::path::Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// The languages live text can show (`[voice] live_text`): those of
/// Moonshine's streaming models (MIT) that FSC speaks. Its Korean and
/// Ukrainian models are only under a non-commercial licence.
pub const LIVE_LANGUAGES: &[&str] = &["en", "de", "es", "zh", "vi"];

/// Where a language's live-text model goes.
pub fn live_dir(code: &str) -> PathBuf {
    models_dir().join("moonshine").join(format!("tiny-streaming-{code}"))
}

/// The files of `code`'s live-text model (none for a language without one).
pub fn live_files(code: &str) -> Vec<ModelFile> {
    if !LIVE_LANGUAGES.contains(&code) {
        return Vec::new();
    }
    let dir = live_dir(code);
    let folder = format!("tiny-streaming-{code}");
    ["frontend.model.ort", "frontend.weights.ort", "encoder.ort", "adapter.ort", "cross_kv.ort", "decoder_kv.ort", "streaming_config.json", "tokenizer.bin"]
        .into_iter()
        .map(|f| ModelFile {
            label: "live text (Moonshine)",
            url: Some(format!("https://download.moonshine.ai/model/{folder}/{MOONSHINE_REV}/{f}")),
            path: dir.join(f),
            optional: true,
        })
        .collect()
}

/// `code`'s live-text model is all there (not checked: see `verified`).
pub fn has_live(code: &str) -> bool {
    let files = live_files(code);
    !files.is_empty() && files.iter().all(|m| m.path.exists())
}

/// "en_GB-alan-medium" -> ".../en/en_GB/alan/medium/en_GB-alan-medium"
fn piper_base_url(voice: &str) -> Option<String> {
    let mut parts = voice.splitn(3, '-');
    let (locale, name, quality) = (parts.next()?, parts.next()?, parts.next()?);
    let lang = locale.split('_').next()?;
    Some(format!(
        "https://huggingface.co/rhasspy/piper-voices/resolve/{PIPER_REV}/{lang}/{locale}/{name}/{quality}/{voice}"
    ))
}

pub fn required(v: &VoiceConfig) -> Vec<ModelFile> {
    let mut out = vec![
        ModelFile {
            label: "speech recognition (whisper)",
            url: Some(format!(
                "https://huggingface.co/ggerganov/whisper.cpp/resolve/{WHISPER_REV}/ggml-{}.bin",
                v.whisper_model
            )),
            path: whisper_path(v),
            optional: false,
        },
        ModelFile {
            label: "voice activity detection (silero)",
            url: Some(format!(
                "https://raw.githubusercontent.com/snakers4/silero-vad/{SILERO_REV}/src/silero_vad/data/silero_vad.onnx"
            )),
            path: vad_path(),
            optional: false,
        },
    ];
    if let Some(path) = wake_path(v) {
        out.push(ModelFile {
            label: "wake phrase (whisper)",
            url: Some(format!(
                "https://huggingface.co/ggerganov/whisper.cpp/resolve/{WHISPER_REV}/ggml-{}.bin",
                v.wake_model.trim()
            )),
            path,
            optional: false,
        });
    }
    if let Some(path) = cpu_path(v).filter(|p| out.iter().all(|m| m.path != *p)) {
        out.push(ModelFile {
            label: "speech recognition without a GPU (whisper)",
            url: Some(format!(
                "https://huggingface.co/ggerganov/whisper.cpp/resolve/{WHISPER_REV}/ggml-{}.bin",
                v.cpu_model.trim()
            )),
            path,
            optional: true,
        });
    }
    if let Some(path) = slow_path(v).filter(|p| out.iter().all(|m| m.path != *p)) {
        out.push(ModelFile {
            label: "speech recognition on a slow CPU (whisper)",
            url: Some(format!(
                "https://huggingface.co/ggerganov/whisper.cpp/resolve/{WHISPER_REV}/ggml-{}.bin",
                v.slow_cpu_model.trim()
            )),
            path,
            optional: true,
        });
    }
    // Always listed, so a malformed name shows up as missing (with a clear
    // error from fetch-models) instead of silently disabling speech.
    out.extend(voice_files(&v.voice()));
    // Once the user's voice is learned, it's recognised with this.
    if crate::paths::voice_print().is_some_and(|p| p.exists()) {
        out.push(speaker_file());
    }
    if v.live_text {
        out.extend(live_files(v.spoken().code));
    }
    out
}

/// Where `m` is while it downloads. Each program has its own, as `fsc
/// fetch-models` and fscd may fetch the same file at once: sharing one, the
/// first to finish would put a file in place that the other is still writing.
pub fn part_path(m: &ModelFile) -> PathBuf {
    PathBuf::from(format!("{}.{}.part", m.path.display(), std::process::id()))
}

/// Remove what broken-off downloads of `path` left (up to a GB each): any
/// that nothing has written to for an hour.
fn clear_old_parts(path: &std::path::Path) {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else { return };
    // As versions before 0.26.1 named it.
    let old = path.with_extension("part");
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let file = entry.file_name();
        let ours = file.to_str().and_then(|f| f.strip_prefix(name)?.strip_prefix('.')?.strip_suffix(".part"));
        let ours = ours.is_some_and(|pid| pid.bytes().all(|b| b.is_ascii_digit())) || entry.path() == old;
        let idle = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if ours && idle.is_some_and(|t| t.as_secs() > 3600) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Download `m` into place (through a `.part` file, so a broken download
/// never looks finished). `progress(done, total)` is called as it goes.
pub fn download(m: &ModelFile, mut progress: impl FnMut(u64, Option<u64>)) -> anyhow::Result<()> {
    use anyhow::{Context, bail};
    use sha2::{Digest, Sha256};
    use std::io::{Read, Write};
    let Some(url) = m.url.as_deref() else {
        bail!(
            "can't download the {}: `voice.piper_voice` must look like locale-name-quality, e.g. \"en_GB-alan-medium\"",
            m.label
        );
    };
    // Gives up when the connection stalls, so a dropped line doesn't leave
    // a voice "downloading" for good.
    let resp = ureq::get(&encode_url(url))
        .config()
        .timeout_connect(Some(std::time::Duration::from_secs(30)))
        .timeout_per_read(Some(std::time::Duration::from_secs(60)))
        .build()
        .call()
        .with_context(|| format!("downloading {url}"))?;
    if resp.status() != 200 {
        bail!("HTTP {} for {url}", resp.status());
    }
    let total: Option<u64> =
        resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
    let mut body = resp.into_body().into_with_config().limit(u64::MAX).reader();
    if let Some(dir) = m.path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    clear_old_parts(&m.path);
    let part = part_path(m);
    let mut out = std::fs::File::create(&part).with_context(|| format!("creating {}", part.display()))?;
    let mut buf = vec![0u8; 1 << 16];
    let mut done: u64 = 0;
    let mut hash = Sha256::new();
    loop {
        let n = match body.read(&mut buf).and_then(|n| out.write_all(&buf[..n]).map(|()| n)) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => {
                drop(out);
                let _ = std::fs::remove_file(&part);
                return Err(e).with_context(|| format!("downloading {url}"));
            }
        };
        hash.update(&buf[..n]);
        done += n as u64;
        progress(done, total);
    }
    out.flush()?;
    drop(out);
    // Short only: a compressed reply decodes to more than its length.
    if total.is_some_and(|t| done < t) {
        let _ = std::fs::remove_file(&part);
        bail!("{url} ended early ({done} of {} bytes)", total.unwrap_or(0));
    }
    let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    match m.sha256() {
        Some(want) if got != want => {
            let _ = std::fs::remove_file(&part);
            bail!(
                "{url} isn't the file this version was tested with (SHA-256 {got}, expected {want}). \
                 It wasn't saved. Try again later, and report it if it keeps happening."
            );
        }
        Some(_) => {}
        // A model chosen by name in the config: still from a fixed revision.
        None => eprintln!("fsc: {} has no recorded checksum (SHA-256 {got})", m.path.display()),
    }
    if let Err(e) = std::fs::rename(&part, &m.path) {
        let _ = std::fs::remove_file(&part);
        // Another download of it got there first (Windows won't replace a
        // file that's in use): just as good.
        if !(m.path.exists() && verified(m)) {
            return Err(e).with_context(|| format!("saving {}", m.path.display()));
        }
    }
    // Just checked: no need to hash it again before first use.
    if let Some(want) = m.sha256()
        && let Some(stamp) = stamp(m, want)
    {
        let _ = std::fs::write(marker(m), format!("{stamp}\n"));
    }
    Ok(())
}

/// Percent-encode what a URL can't carry as it is (voice names such as
/// "pt_PT-tugão-medium").
fn encode_url(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    for b in url.bytes() {
        if b.is_ascii_graphic() {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The models it can't do without that aren't there, or don't check out
/// (`verified`, which may hash a file the first time: not for the UI thread).
pub fn missing(v: &VoiceConfig) -> Vec<ModelFile> {
    to_fetch(v).into_iter().filter(|m| !m.optional).collect()
}

/// What `fsc fetch-models` downloads: [`missing`], and the optional ones.
pub fn to_fetch(v: &VoiceConfig) -> Vec<ModelFile> {
    required(v).into_iter().filter(|m| !m.path.exists() || !verified(m)).collect()
}

#[cfg(test)]
mod tests {
    use super::separate_wake;
    use crate::model_hashes::PIPER_REV;

    /// A real download over HTTPS, checked against its pinned SHA-256: for
    /// changes to the TLS stack. `cargo test -p fsc-core -- --ignored real_download`
    #[test]
    #[ignore]
    fn real_download() {
        let dir = std::env::temp_dir().join(format!("fsc-download-test-{}", std::process::id()));
        let mut config = super::voice_files("en_GB-alan-medium").pop().unwrap();
        config.path = dir.join(config.path.file_name().unwrap());
        assert!(config.sha256().is_some());
        super::download(&config, |_, _| {}).unwrap();
        assert!(config.path.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn wake_model_only_when_smaller() {
        assert!(separate_wake("small-q8_0", "large-v3-turbo-q5_0"));
        assert!(separate_wake("small-q8_0", "medium.en"));
        assert!(separate_wake("base", "my-own-model"));
        assert!(!separate_wake("small-q8_0", "base"));
        assert!(!separate_wake("small-q8_0", "small"));
        assert!(!separate_wake("small-q8_0", "small-q8_0"));
        assert!(!separate_wake("", "large-v3-turbo"));
    }

    #[test]
    fn the_cpu_gets_a_smaller_pair() {
        use crate::config::VoiceConfig;
        let name = |p: &std::path::Path| p.file_name().unwrap().to_string_lossy().into_owned();
        // (Less the one that's there because this computer's user taught
        // FSC their voice.)
        let speaker = super::speaker_file().path;
        let required = |v: &VoiceConfig| super::required(v).into_iter().filter(|f| f.path != speaker).collect::<Vec<_>>();
        // Defaults: small on the CPU, which then hears the wake phrase too.
        let m = super::speech_models(&VoiceConfig::default());
        let (cpu, cpu_wake) = m.cpu.unwrap();
        assert_eq!((name(&cpu), cpu_wake), ("ggml-small-q8_0.bin".into(), None));
        // A smaller wake model still has its own beside it.
        let v = VoiceConfig { cpu_model: "small-q8_0".into(), wake_model: "base".into(), ..Default::default() };
        let (_, cpu_wake) = super::speech_models(&v).cpu.unwrap();
        assert_eq!(cpu_wake.as_deref().map(name).as_deref(), Some("ggml-base.bin"));
        // Already small, or turned off: the usual pair everywhere.
        assert_eq!(super::speech_models(&VoiceConfig { whisper_model: "base".into(), ..Default::default() }).cpu, None);
        assert_eq!(super::speech_models(&VoiceConfig { cpu_model: "".into(), ..Default::default() }).cpu, None);
        // Not downloaded twice when it's the wake model as well.
        let files = required(&VoiceConfig::default());
        assert_eq!(files.iter().filter(|f| name(&f.path) == "ggml-small-q8_0.bin").count(), 1);
        // With no wake model of its own it's listed, but only as optional:
        // its absence isn't a missing model.
        let v = VoiceConfig { wake_model: "".into(), ..Default::default() };
        let cpu: Vec<_> = required(&v).into_iter().filter(|f| f.optional).collect();
        assert_eq!(cpu.iter().map(|f| name(&f.path)).collect::<Vec<_>>(), ["ggml-small-q8_0.bin", "ggml-base-q8_0.bin"]);
        // The slow CPU's is always optional, and gone when turned off or no smaller.
        let optional = |v: &VoiceConfig| required(v).iter().filter(|f| f.optional).map(|f| name(&f.path)).collect::<Vec<_>>();
        assert_eq!(optional(&VoiceConfig::default()), ["ggml-base-q8_0.bin"]);
        assert!(optional(&VoiceConfig { slow_cpu_model: "".into(), ..Default::default() }).is_empty());
        assert_eq!(super::speech_models(&VoiceConfig { cpu_model: "base".into(), ..Default::default() }).slow, None);
        assert_eq!(super::speech_models(&VoiceConfig { cpu_model: "".into(), ..Default::default() }).slow, None);
        // A small model of your own choice still gives way on a slow CPU.
        assert!(super::speech_models(&VoiceConfig { whisper_model: "small-q8_0".into(), ..Default::default() }).slow.is_some());
        assert!(super::is_small(&super::ggml_path("small.en-q5_1")) && super::is_small(&super::ggml_path("base-q8_0")));
        assert!(!super::is_small(&super::ggml_path("large-v3-turbo-q5_0")) && !super::is_small(&super::ggml_path("my-own")));
    }

    #[test]
    fn bad_voice_name_is_reported_not_skipped() {
        let v = crate::config::VoiceConfig { piper_voice: "alan".into(), language: "auto".into(), ..Default::default() };
        let piper: Vec<_> = super::required(&v).into_iter().filter(|m| m.label.contains("piper")).collect();
        assert_eq!(piper.len(), 2);
        assert!(piper.iter().all(|m| m.url.is_none()));
    }

    #[test]
    fn non_ascii_urls_are_encoded() {
        assert_eq!(super::encode_url("https://h/pt/pt_PT/tugão/x"), "https://h/pt/pt_PT/tug%C3%A3o/x");
    }

    #[test]
    fn piper_url() {
        assert_eq!(
            super::piper_base_url("en_GB-alan-medium").unwrap(),
            format!("https://huggingface.co/rhasspy/piper-voices/resolve/{PIPER_REV}/en/en_GB/alan/medium/en_GB-alan-medium")
        );
    }

    #[test]
    fn every_offered_model_has_a_checksum() {
        use crate::config::VoiceConfig;
        for v in crate::voices::VOICES.iter().chain(crate::voices::SUPERTONIC) {
            for m in super::voice_files(v.key) {
                assert!(m.sha256().is_some(), "{} has no checksum: run packaging/release/model_hashes.py", v.key);
            }
        }
        for m in super::required(&VoiceConfig { language: "en".into(), ..Default::default() }) {
            assert!(m.sha256().is_some(), "{} has no checksum", m.label);
        }
    }

    #[test]
    fn files_on_disk_are_checked_once() {
        let dir = std::env::temp_dir().join(format!("fsc-models-verify-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("silero_vad.onnx");
        let m = super::ModelFile { label: "test", url: None, path: path.clone(), optional: false };
        // A replaced file is moved aside, not used.
        std::fs::write(&path, b"evil").unwrap();
        assert!(!super::verified(&m));
        assert!(!path.exists() && dir.join("silero_vad.onnx.bad").exists());
        // A file with no recorded checksum passes, unhashed.
        let other = super::ModelFile { label: "test", url: None, path: dir.join("my-own-voice.onnx"), optional: false };
        std::fs::write(&other.path, b"anything").unwrap();
        assert!(super::verified(&other));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_replaced_file_is_refused() {
        // A tiny "model" served locally whose bytes don't match the checksum.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut s, _) = listener.accept().unwrap();
            let mut req = [0u8; 1024];
            let _ = s.read(&mut req);
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nevil");
        });
        let dir = std::env::temp_dir().join(format!("fsc-models-test-{}", std::process::id()));
        let path = dir.join("silero_vad.onnx");
        let m = super::ModelFile { label: "test", url: Some(format!("http://127.0.0.1:{port}/x")), path: path.clone(), optional: false };
        let err = super::download(&m, |_, _| {}).unwrap_err().to_string();
        assert!(err.contains("isn't the file"), "{err}");
        assert!(!path.exists() && !super::part_path(&m).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn broken_off_downloads_are_cleared() {
        let dir = std::env::temp_dir().join(format!("fsc-parts-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let make = |name: &str, hours: u64| {
            let f = std::fs::File::create(dir.join(name)).unwrap();
            f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(hours * 3600)).unwrap();
        };
        make("a.onnx.12.part", 2);
        make("a.part", 2);
        make("a.onnx.13.part", 0);
        make("a.onnx.json.12.part", 2);
        make("a.onnx", 2);
        super::clear_old_parts(&dir.join("a.onnx"));
        let mut left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["a.onnx", "a.onnx.13.part", "a.onnx.json.12.part"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
