//! `fscd --report` (which `fsc report` runs): how well this PC hears and
//! speaks, for comparing PCs and finding what's slow on one. It says a reply
//! through the speakers the way a real one is said, and counts the pauses.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use fsc_core::config::VoiceConfig;
use fsc_core::models;

use crate::io::{self, Holes, MIC_RATE, Player};
use crate::stt::Stt;
use crate::tts::{Tts, Voice};
use crate::vad::{CHUNK, Vad};
use crate::{AudioEvent, Engine, Speaking, cpu};

/// About half a minute, with long sentences and short.
const REPLY: [&str; 5] = [
    "The weather in London today is mostly cloudy, with a light breeze from the west and a small chance of rain later this afternoon.",
    "Temperatures should reach about fourteen degrees.",
    "If you're heading out this evening, I'd take a jacket and perhaps an umbrella, because the rain is expected to get heavier after about seven o'clock.",
    "Tomorrow looks better.",
    "It should be dry and bright for most of the day, though it will still feel quite cool in the shade, so dress in layers if you plan to walk around.",
];
const QUESTION: &str = "What's the weather like in London today, and do I need to take an umbrella this evening?";
/// Give up on a reply that's still going, or on a speaker that has taken none
/// of what's there for it for a while (one that's connected but not playing).
const REPLY_MAX: Duration = Duration::from_secs(180);
const STUCK: Duration = Duration::from_secs(8);

/// How saying a reply went.
#[derive(Debug)]
pub(crate) struct Said {
    /// From asking for it to its first sound being ready.
    pub started: Option<Duration>,
    pub finished: bool,
    /// The speaker stopped taking sound, or never took any.
    pub stuck: bool,
    /// How often, and how long in all, the speaker waited for the voice.
    pub waits: (u32, Duration),
    pub holes: Holes,
    pub glitches: u32,
    pub latency: Duration,
}

/// Say `REPLY` as fscd says one. `listening`: with whisper checking for the
/// wake phrase meanwhile, as it does while the mic is open.
pub(crate) fn say_reply(cfg: &VoiceConfig, voice: Voice, stt: Arc<Stt>, player: Player, listening: bool) -> Said {
    let done = Arc::new(AtomicBool::new(false));
    let checks = listening.then(|| {
        let (stt, done) = (stt.clone(), done.clone());
        std::thread::spawn(move || {
            while !done.load(Ordering::Relaxed) {
                stt.wait_for_speech();
                let _ = stt.transcribe_wake(&[0.01; MIC_RATE as usize * 3]);
                std::thread::sleep(Duration::from_millis(500));
            }
        })
    });
    let (tx, events) = mpsc::channel();
    let mut e = Engine::new(cfg.clone(), move |ev| {
        let _ = tx.send(ev);
    });
    e.tts = Some(voice);
    e.stt = Some(stt);
    e.speaking = Some(Speaking::new(player));
    let t = Instant::now();
    let mut said = Said { started: None, finished: false, stuck: false, waits: Default::default(), holes: Holes::default(), glitches: 0, latency: Duration::ZERO };
    let mut taken = (0, t);
    for sentence in REPLY {
        e.queue_speech(sentence.to_string());
    }
    while !said.finished && t.elapsed() < REPLY_MAX && taken.1.elapsed() < STUCK {
        // Before the step that ends it, which starts these counts again.
        if let Some(s) = &e.speaking {
            said.waits = s.dry;
            (said.holes, said.glitches) = s.player.trouble();
            said.latency = said.latency.max(s.player.latency());
            // Waiting for the voice isn't the speaker's doing.
            if s.player.queued_secs() == 0.0 || s.player.taken() != taken.0 {
                taken = (s.player.taken(), Instant::now());
            }
        }
        e.step_speak();
        for ev in events.try_iter() {
            match ev {
                AudioEvent::SpeakingStarted => said.started = Some(t.elapsed()),
                AudioEvent::SpeakingDone => said.finished = true,
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    said.stuck = !said.finished && taken.1.elapsed() >= STUCK;
    done.store(true, Ordering::Relaxed);
    if let Some(c) = checks {
        let _ = c.join();
    }
    said
}

impl Said {
    /// What went wrong, in words (empty if nothing did).
    fn faults(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.started.is_none() {
            out.push("it never started speaking".into());
        } else if self.stuck {
            out.push("the speaker stopped taking sound, so it's connected but isn't playing".into());
        } else if !self.finished {
            out.push("it didn't finish speaking".into());
        }
        if self.waits.0 > 0 {
            out.push(format!("the speaker waited for the voice {} times, {:.1}s in all", self.waits.0, self.waits.1.as_secs_f32()));
        }
        if self.holes.count > 0 {
            out.push(format!("the sound had {} holes, the longest {} ms", self.holes.count, self.holes.longest.as_millis()));
        }
        if self.glitches > 0 {
            out.push(format!("the sound system reported {} glitches", self.glitches));
        }
        out
    }
}

/// Print the report. Anything the parts say on the way (which GPU, which
/// models) goes to stderr as usual, and `fsc report` keeps that too.
pub fn report(cfg: &VoiceConfig) -> anyhow::Result<()> {
    use fsc_core::system;
    println!("version    {}", env!("CARGO_PKG_VERSION"));
    println!("system     {}", system::describe());
    let cpus = std::thread::available_parallelism().map_or(0, |n| n.get());
    println!("processor  {}, {cpus} threads ({} for whisper on the CPU, {} for the voice)", system::processor(), cpu::threads(), cpu::speech_threads());
    let (speaker, mic) = io::default_devices();
    println!("speaker    {speaker}");
    match cfg.input_device.trim() {
        "" | "default" => println!("microphone {mic}"),
        chosen => match io::which_mic(chosen, &io::microphones()) {
            Some(m) => println!("microphone {} (chosen in the settings)", m.name),
            None => println!("microphone the one chosen in the settings isn't connected"),
        },
    }

    let missing = models::missing(cfg);
    if !missing.is_empty() {
        anyhow::bail!("missing models (run `fsc fetch-models`): {}", missing.iter().map(|m| m.label).collect::<Vec<_>>().join(", "));
    }
    let env = ort::init().with_name("fsc-report").build()?;
    let mut vad = Vad::load(&env, &models::vad_path())?;

    let name = cfg.voice();
    let t = Instant::now();
    let mut tts = Tts::load(&env, &models::piper_path(&name), &models::piper_config_path(&name), cfg.speech_rate)?;
    println!("voice      {name}, loaded in {:.1}s", secs(t));
    let t = Instant::now();
    let pcm = tts.synth(QUESTION)?;
    let spoken = pcm.len() as f32 / tts.sample_rate() as f32;
    println!("           {spoken:.1}s of speech made in {:.2}s ({:.1} times as fast as it's said)", secs(t), tts.speed());

    let t = Instant::now();
    let stt = Arc::new(Stt::load(&models::speech_models(cfg), &cfg.spoken().whisper, cfg.gpu, &cfg.wake_phrase)?);
    println!("hearing    loaded in {:.1}s", secs(t));
    let mut rs = io::Resampler::new(tts.sample_rate(), MIC_RATE);
    let mut question = Vec::new();
    rs.push(&pcm, &mut question);
    let t = Instant::now();
    let chunks = question.as_chunks::<CHUNK>().0;
    for c in chunks {
        vad.prob(c)?;
    }
    println!("           noticing speech takes {:.1}% of one processor", 100.0 * secs(t) / (chunks.len() * CHUNK) as f32 * MIC_RATE as f32);
    // Three goes each: the PC may be busy with something else for a moment.
    let times = |what: &str, run: &dyn Fn() -> anyhow::Result<String>| -> anyhow::Result<()> {
        let mut took = Vec::new();
        for _ in 0..3 {
            let t = Instant::now();
            run()?;
            took.push(format!("{:.2}s", secs(t)));
        }
        println!("           {what}: {}", took.join(", "));
        Ok(())
    };
    times(&format!("a question of {spoken:.1}s"), &|| stt.transcribe(&question))?;
    let brief = &question[..question.len().min(MIC_RATE as usize * 3 / 2)];
    times("a check for the wake phrase", &|| stt.transcribe_wake(brief))?;

    let player = match Player::open(tts.sample_rate()) {
        Ok(p) => p,
        Err(e) => {
            println!("speaking   not tried: no sound output ({e:#})");
            return Ok(());
        }
    };
    println!("speaking   a reply of half a minute, listening for the wake phrase meanwhile...");
    let said = say_reply(cfg, Voice::start(tts)?, stt, player, true);
    if let Some(t) = said.started {
        println!("           started after {:.2}s; the sound takes {} ms to come out", t.as_secs_f32(), said.latency.as_millis());
    }
    let faults = said.faults();
    println!("result     {}", if faults.is_empty() { "no pauses".to_string() } else { faults.join("; ") });
    Ok(())
}

fn secs(since: Instant) -> f32 {
    since.elapsed().as_secs_f32()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faults_in_words() {
        let mut s = Said {
            started: Some(Duration::from_millis(300)),
            finished: true,
            stuck: false,
            waits: (0, Duration::ZERO),
            holes: Holes::default(),
            glitches: 0,
            latency: Duration::ZERO,
        };
        assert!(s.faults().is_empty());
        s.waits = (2, Duration::from_millis(1500));
        s.holes.count = 3;
        s.holes.longest = Duration::from_millis(40);
        assert_eq!(s.faults(), ["the speaker waited for the voice 2 times, 1.5s in all", "the sound had 3 holes, the longest 40 ms"]);
        s.started = None;
        assert_eq!(s.faults()[0], "it never started speaking");
    }
}
