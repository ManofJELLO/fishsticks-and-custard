//! Learning the user's voice (`fsc my-voice learn`): the mic, the speech
//! it hears, and the voice print made of it.

#[allow(clippy::wildcard_imports)]
use super::*;

/// Learning the user's voice: the mic, and what of it was speech.
pub(crate) struct Learning {
    /// Said with its events.
    pub(crate) id: u64,
    pub(crate) mic: Mic,
    pub(crate) live: Option<Instant>,
    pub(crate) started: Instant,
    pub(crate) pending: Vec<f32>,
    /// The latest audio, for the visualiser.
    pub(crate) recent: VecDeque<f32>,
    pub(crate) speech: Vec<f32>,
    /// The progress last told, in percent.
    pub(crate) told: u32,
}

/// Speech it learns the user's voice from (20 s).
pub(crate) const LEARN: usize = MIC_RATE as usize * 20;

/// It gives up after this long without enough.
pub(crate) const LEARN_MAX: Duration = Duration::from_secs(150);

impl<F: Fn(AudioEvent)> Engine<F> {
    /// The speaker model, loaded if it's downloaded (and checked).
    pub(crate) fn speaker(&mut self) -> Option<speaker::Shared> {
        if self.speaker.is_none() {
            let env = self.env.as_ref()?;
            let m = models::speaker_file();
            if !m.path.exists() || !models::verified(&m) {
                return None;
            }
            match speaker::Speaker::load(env, &m.path) {
                Ok(s) => self.speaker = Some(Arc::new(std::sync::Mutex::new(s))),
                Err(e) => eprintln!("fsc: voice recognition unavailable: {e:#}"),
            }
        }
        self.speaker.clone()
    }

    /// The user's voice, if it was learned.
    pub(crate) fn load_known(&mut self) {
        let Some(print) = speaker::print_path().and_then(|p| speaker::load_print(&p)) else { return };
        let Some(speaker) = self.speaker() else {
            eprintln!("fsc: your voice was learned, but the voice recognition model isn't downloaded: run `fsc fetch-models`");
            return;
        };
        self.known = Some(Arc::new(speaker::Known { speaker, print }));
        eprintln!(
            "fsc: your voice is known: {}",
            match self.cfg.only_my_voice {
                OnlyMyVoice::All => "only it wakes FSC and goes on with a conversation",
                OnlyMyVoice::FollowUps => "only it goes on with a conversation",
                OnlyMyVoice::Off => "but anyone's goes (voice.only_my_voice = \"off\")",
            }
        );
    }

    pub(crate) fn start_learning(&mut self, id: u64) {
        if self.learning.is_some() {
            self.end_learning(Err("stopped".into()));
        }
        if self.vad.is_none() || self.speaker().is_none() {
            (self.emit)(AudioEvent::Learned(id, Err("the voice recognition model isn't downloaded (run `fsc fetch-models`)".into())));
            return;
        }
        self.stop_speaking();
        if let Some(l) = self.listening.take() {
            self.park_mic(l.mic);
        }
        let mic = match self.take_mic(None) {
            Some(mic) => Ok(mic),
            None => {
                let opened = Mic::open(&self.cfg.input_device);
                self.mic_result(opened.as_ref().map(|_| ()));
                opened
            }
        };
        match mic {
            Ok(mic) => {
                eprintln!("fsc: learning your voice");
                if let Some(v) = self.vad.as_mut() {
                    v.reset();
                }
                self.learning = Some(Learning {
                    id,
                    mic,
                    live: None,
                    started: Instant::now(),
                    pending: Vec::new(),
                    recent: VecDeque::new(),
                    speech: Vec::with_capacity(LEARN + MIC_RATE as usize),
                    told: 0,
                });
                (self.emit)(AudioEvent::MicWaiting);
            }
            Err(e) => (self.emit)(AudioEvent::Learned(id, Err(format!("microphone: {e:#}")))),
        }
    }

    pub(crate) fn step_learn(&mut self) {
        let Some(l) = self.learning.as_mut() else { return };
        let fresh = l.mic.drain();
        if l.mic.failed() {
            went_wrong(Problem::MicStopped);
            self.end_learning(Err("the microphone stopped".into()));
            return;
        }
        if l.live.is_none() {
            if !fresh.iter().any(|x| x.abs() > 1e-5) {
                if l.started.elapsed() > MIC_START_TIMEOUT {
                    went_wrong(Problem::MicSilent);
                    self.end_learning(Err("the microphone sent no audio (muted?)".into()));
                }
                return;
            }
            l.live = Some(Instant::now());
            if let Some(v) = self.vad.as_mut() {
                v.reset();
            }
            (self.emit)(AudioEvent::MicLive);
        }
        let Some(vad) = self.vad.as_mut() else { return };
        l.recent.extend(&fresh);
        let excess = l.recent.len().saturating_sub(4096);
        l.recent.drain(..excess);
        l.pending.extend(fresh);
        while l.pending.len() >= CHUNK {
            let chunk: Vec<f32> = l.pending.drain(..CHUNK).collect();
            // Only speech: soft words too, not the pauses between.
            if vad.prob(&chunk).unwrap_or(0.0) >= VAD_OFF {
                l.speech.extend(chunk);
            }
        }
        let pct = (l.speech.len() * 100 / LEARN).min(100) as u32;
        if pct / 5 > l.told / 5 {
            l.told = pct;
            (self.emit)(AudioEvent::Learning(l.id, pct));
        }
        if l.speech.len() >= LEARN {
            let speech = std::mem::take(&mut l.speech);
            let result = self.learned(&speech);
            self.end_learning(result);
        } else if l.live.is_some_and(|t| t.elapsed() > LEARN_MAX) {
            let secs = l.speech.len() / MIC_RATE as usize;
            self.end_learning(Err(format!("heard only {secs} s of speech in {} minutes", LEARN_MAX.as_secs() / 60)));
        }
    }

    /// The user's print from what they read: kept, and used from now on.
    pub(crate) fn learned(&mut self, speech: &[f32]) -> Result<f32, String> {
        let speaker = self.speaker().ok_or("the voice recognition model isn't loaded")?;
        let t = Instant::now();
        let print = speaker::learn(&mut speaker.lock().unwrap_or_else(|e| e.into_inner()), speech)?;
        let secs = speech.len() as f32 / MIC_RATE as f32;
        let path = speaker::print_path().ok_or("there's no data folder to keep it in")?;
        speaker::save_print(&path, &print, secs).map_err(|e| format!("could not save it in {}: {e:#}", path.display()))?;
        eprintln!("fsc: learned your voice from {secs:.0} s of speech in {:.2}s; kept in {}", t.elapsed().as_secs_f32(), path.display());
        self.known = Some(Arc::new(speaker::Known { speaker, print }));
        Ok(secs)
    }

    pub(crate) fn end_learning(&mut self, result: Result<f32, String>) {
        let Some(l) = self.learning.take() else { return };
        if let Err(e) = &result {
            eprintln!("fsc: didn't learn your voice: {e}");
        }
        self.park_mic(l.mic);
        (self.emit)(AudioEvent::Learned(l.id, result));
    }
}
