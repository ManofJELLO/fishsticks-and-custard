//! Live text: what's being said, shown as it's said. The model (`live`) is
//! loaded on a thread of its own; a run per utterance hears it as it comes.

#[allow(clippy::wildcard_imports)]
use super::*;

/// Live text of what's being said, made on a thread of its own as the audio
/// comes.
pub(crate) struct LiveRun {
    pub(crate) tx: mpsc::Sender<Vec<f32>>,
    pub(crate) rx: mpsc::Receiver<String>,
    /// How much of `Listening::pcm` it's had.
    pub(crate) fed: usize,
}

/// Live text is made again after this much more audio (0.4 s).
pub(crate) const LIVE_EVERY: usize = MIC_RATE as usize * 2 / 5;

impl LiveRun {
    /// Hearing from `from` in what's been listened to.
    pub(crate) fn start(model: Arc<std::sync::Mutex<live::Live>>, from: usize) -> Option<Self> {
        let (tx, audio) = mpsc::channel::<Vec<f32>>();
        let (said, rx) = mpsc::channel();
        let run = move || {
            // Locked only while it works, never while it waits: a run whose
            // utterance is over mustn't hold up the next one's.
            let lock = || model.lock().unwrap_or_else(|e| e.into_inner());
            let mut stream = lock().stream();
            let (mut since, mut last) = (0, String::new());
            while let Ok(first) = audio.recv() {
                // Whatever's come meanwhile, at once.
                let more: Vec<f32> = std::iter::once(first).chain(audio.try_iter()).flatten().collect();
                since += more.len();
                let mut live = lock();
                if let Err(e) = live.hear(&mut stream, &more) {
                    went_wrong(Problem::LiveText);
                    eprintln!("fsc: live text stopped: {e:#}");
                    return;
                }
                if since >= LIVE_EVERY {
                    since = 0;
                    match live.text(&mut stream, false) {
                        Ok(text) if text != last => {
                            last = text.clone();
                            if said.send(text).is_err() {
                                return;
                            }
                        }
                        Ok(_) => {}
                        Err(e) => {
                            went_wrong(Problem::LiveText);
                    eprintln!("fsc: live text stopped: {e:#}");
                            return;
                        }
                    }
                }
            }
        };
        std::thread::Builder::new().name("fsc-live".into()).spawn(run).ok()?;
        Some(Self { tx, rx, fed: from })
    }

    /// Give it what's new in `pcm`; the newest text, if there's new.
    pub(crate) fn step(&mut self, pcm: &[f32]) -> Option<String> {
        if pcm.len() > self.fed {
            let _ = self.tx.send(pcm[self.fed..].to_vec());
            self.fed = pcm.len();
        }
        self.rx.try_iter().last()
    }
}

/// Feed fresh mic audio to `det`. Returns (what was heard, what followed the
/// phrase) once a finished segment starts with the wake phrase.
/// Live text after the wake phrase. The small live-text model often
/// mishears the phrase ("Basics and custard"), so failing a match, it's cut
/// after the phrase's last word if that's near the start, or else after as
/// many words as the phrase has.
pub(crate) fn after_phrase(text: &str, phrase: &str, language: &str) -> String {
    if let Some(rest) = wake::match_wake_after(text, phrase, wake::Lead::Fillers, language) {
        return rest;
    }
    let plain = |w: &str| w.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let listed = |p: &str| p.split_whitespace().map(plain).filter(|w| !w.is_empty()).collect::<Vec<String>>();
    let others: Vec<Vec<String>> = wake::phrases(phrase).skip(1).map(listed).collect();
    let phrase = listed(phrase);
    let words: Vec<&str> = text.split_whitespace().collect();
    let Some(last) = phrase.last() else { return text.to_string() };
    // Chinese has no spaces to count words by: all of it, rather than none.
    if language == "zh" {
        return text.to_string();
    }
    let ends = |p: &[String], last: &String| words.iter().take(p.len() + 2).rposition(|w| plain(w) == *last);
    let near = ends(&phrase, last).or_else(|| {
        // FSC's other phrase ("Basics and custard" with "custard fish" set).
        // Its last word first of all is the start of this one.
        others.iter().filter_map(|p| ends(p, p.last()?)).find(|&i| i > 0)
    });
    let skip = near.map_or(phrase.len(), |i| i + 1);
    words.get(skip..).map(|w| w.join(" ")).unwrap_or_default()
}

/// The live-text model for the language whisper is set to, loaded once (it's
/// for the language spoken, so not for "auto"), on a thread of its own: it
/// takes a moment, and the engine mustn't stop listening meanwhile.
pub(crate) type LiveLoad = Later<Result<live::Live, String>>;

#[derive(Default)]
pub(crate) struct LiveModel {
    pub(crate) loaded: Option<(String, Arc<std::sync::Mutex<live::Live>>)>,
    /// The language being loaded, its model when it's in, and since when.
    pub(crate) loading: Option<(String, LiveLoad, Instant)>,
    /// The language whose model wouldn't load.
    pub(crate) failed: Option<String>,
}

impl LiveModel {
    /// The model, once it's ready; none if live text is off, or the model
    /// isn't downloaded or doesn't check out. Starts loading it if need be.
    pub(crate) fn get(&mut self, cfg: &VoiceConfig, stt: Option<&Stt>, env: Option<&ort::environment::Environment>) -> Option<Arc<std::sync::Mutex<live::Live>>> {
        if !cfg.live_text {
            return None;
        }
        let code = stt?.language();
        if let Some((c, m)) = &self.loaded
            && *c == code
        {
            return Some(m.clone());
        }
        if let Some((c, rx, t)) = self.loading.as_mut() {
            if *c == code {
                let got = match rx.try_recv() {
                    Err(mpsc::TryRecvError::Empty) => return None,
                    Ok(got) => got,
                    Err(mpsc::TryRecvError::Disconnected) => Err("its loader stopped".to_string()),
                };
                let took = t.elapsed();
                self.loading = None;
                return match got {
                    Ok(m) => {
                        timings::took(Step::LiveText, took);
                        eprintln!("fsc: live text in {code}, loaded in {:.2}s", took.as_secs_f32());
                        let m = Arc::new(std::sync::Mutex::new(m));
                        self.loaded = Some((code, m.clone()));
                        Some(m)
                    }
                    Err(why) => {
                        went_wrong(Problem::LiveText);
                        eprintln!("fsc: no live text in {code}: {why}");
                        self.failed = Some(code);
                        None
                    }
                };
            }
            // For another language: that one's no longer wanted.
            self.loading = None;
        }
        if self.failed.as_deref() == Some(code.as_str()) || !models::has_live(&code) {
            return None;
        }
        let env = env?.clone();
        let lang = code.clone();
        let load = move || {
            let files = models::live_files(&lang);
            if !files.iter().all(models::verified) {
                return Err("its model doesn't check out (fsc fetch-models gets it again)".to_string());
            }
            live::Live::load(&env, &models::live_dir(&lang)).map_err(|e| format!("{e:#}"))
        };
        if let Ok(rx) = Later::spawn("fsc-live-load", load) {
            self.loading = Some((code, rx, Instant::now()));
        }
        None
    }
}
