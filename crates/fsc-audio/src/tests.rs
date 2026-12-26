use super::*;

/// ONNX Runtime is set up once per process, so the tests share it.
pub(crate) fn test_env() -> &'static ort::environment::Environment {
    static ENV: std::sync::OnceLock<ort::environment::Environment> = std::sync::OnceLock::new();
    ENV.get_or_init(|| ort::init().with_name("fsc-test").build().unwrap())
}

/// The usual settings, or with `FSC_TEST_MODEL=small-q8_0` that model
/// alone, on the CPU: as a PC without a fast GPU hears.
fn test_cfg() -> VoiceConfig {
    match std::env::var("FSC_TEST_MODEL") {
        Ok(model) => VoiceConfig { whisper_model: model, gpu: false, wake_model: "".into(), cpu_model: "".into(), slow_cpu_model: "".into(), ..Default::default() },
        Err(_) => VoiceConfig::default(),
    }
}

/// Whisper with `cfg`'s models. Paced (`FSC_TEST_PACED`), nothing goes by how
/// quick this PC was, which differs from run to run, and so would the words:
/// each run counts as 0.32 s, and a small model on the CPU goes through the
/// least of its window, as on a slow PC.
fn load_stt(cfg: &VoiceConfig) -> Stt {
    let mut stt = Stt::load(&models::speech_models(cfg), &cfg.spoken().whisper, cfg.gpu, &cfg.wake_phrase).unwrap();
    if paced().is_some() {
        // As quick as `paced` has the answers come.
        stt::pin_took(320);
        if !cfg.gpu && models::is_small(&models::whisper_path(cfg)) {
            stt.set_short_window(Some(stt::LEAST_WINDOW));
        }
    }
    stt
}

/// The voice tests' models, for CI: what `test_cfg` uses, the voices they
/// speak with, and the voice-print model, each checked against its SHA-256.
/// `FSC_TEST_MODEL=small-q8_0 cargo test -p fsc-audio --release -- --ignored fetch_voice_test_models`
#[test]
#[ignore]
fn fetch_voice_test_models() {
    let mut files = models::required(&test_cfg());
    for voice in ["en_GB-alan-medium", "en_GB-cori-high", "en_US-kristin-medium", "en_US-ryan-high", "en_US-lessac-high"] {
        files.extend(models::voice_files(voice));
    }
    files.push(models::speaker_file());
    for m in files.iter().filter(|m| !models::verified(m)) {
        eprintln!("fetching {}", m.path.display());
        models::download(m, |_, _| {}).unwrap();
        assert!(models::verified(m), "{} doesn't check out", m.path.display());
    }
}

/// Supertonic says what FSC itself says, in each of its languages; whisper,
/// set to that language, must hear it back. Downloads it (400 MB) if need be.
/// `FSC_TEST_LANGS=en,de` for some of them, `FSC_TEST_STYLES=F1,M1` for which
/// voices, `FSC_TEST_WAV=folder` to keep what they said, `FSC_TEST_SAY=file`
/// for lines of your own ("en Hello.").
/// `cargo test -p fsc-audio --release -- --ignored --nocapture supertonic_round_trip`
#[test]
#[ignore]
fn supertonic_round_trip() {
    use fsc_core::lang::{self, AskKind::*};
    let env = test_env();
    let set = |name: &str| std::env::var(name).ok();
    let list = |name: &str, usual: &str| set(name).unwrap_or(usual.into()).split(',').map(str::to_string).collect::<Vec<_>>();
    let base = VoiceConfig::default();
    let only = models::SpeechModels { main: models::whisper_path(&base), wake: None, cpu: None, slow: None };
    let stt = Stt::load(&only, "en", base.gpu, &base.wake_phrase).unwrap();
    for m in models::voice_files("en-F1-supertonic").iter().filter(|m| !m.path.exists()) {
        models::download(m, |_, _| {}).unwrap();
    }
    assert!(models::voice_ready("en-F1-supertonic"));
    let letters = |t: &str| lang::lower(t).chars().filter(|c| c.is_alphanumeric()).collect::<Vec<_>>();
    // Letters to add, drop or change to make one the other.
    let apart = |a: &[char], b: &[char]| {
        let mut row: Vec<usize> = (0..=b.len()).collect();
        for (i, x) in a.iter().enumerate() {
            let mut corner = std::mem::replace(&mut row[0], i + 1);
            for (j, y) in b.iter().enumerate() {
                let least = (corner + (x != y) as usize).min(row[j] + 1).min(row[j + 1] + 1);
                corner = std::mem::replace(&mut row[j + 1], least);
            }
        }
        row[b.len()]
    };
    let own = set("FSC_TEST_SAY").map(|f| std::fs::read_to_string(f).unwrap());
    let langs = list("FSC_TEST_LANGS", "cs,da,de,en,es,fi,fr,hi,hu,id,it,ko,nl,pl,pt,ro,ru,sv,tr,uk,vi");
    let (mut wrong, mut all) = (0, 0);
    for l in lang::LANGUAGES.iter().filter(|l| langs.iter().any(|c| c == l.code)) {
        stt.set_language(l.code);
        let lines: Vec<String> = match &own {
            Some(own) => own.lines().filter_map(|line| Some(line.strip_prefix(l.code)?.strip_prefix(' ')?.to_string())).collect(),
            None => {
                let ask = [Command, Edit, Write, Delete, Move, Read, WebSearch, OpenPage, SearchFiles, Think].map(|k| l.question(k, ""));
                ask.into_iter().chain([l.phrases.sample, l.phrases.code_on_screen, l.phrases.sorry].map(str::to_string)).collect()
            }
        };
        for style in list("FSC_TEST_STYLES", "F1,M1") {
            let mut tts = Tts::load(env, &format!("{}-{style}-supertonic", l.code), 1.0).unwrap();
            let (mut bad, mut count) = (0, 0);
            for (i, line) in lines.iter().enumerate() {
                let pcm = tts.synth(line).unwrap();
                if let Some(dir) = set("FSC_TEST_WAV") {
                    save_wav(&std::path::Path::new(&dir).join(format!("{}-{style}-{i}.wav", l.code)), &pcm, tts.sample_rate());
                }
                let mut audio = vec![0.0; PREROLL];
                io::Resampler::new(tts.sample_rate(), MIC_RATE).push(&pcm, &mut audio);
                audio.extend(vec![0.0; MIC_RATE as usize / 2]);
                let heard = stt.transcribe(&audio).unwrap();
                let (said, got) = (letters(line), letters(&heard));
                let n = apart(&said, &got);
                if n * 10 > said.len() {
                    eprintln!("  {} {style} {line:?} was heard as {heard:?}", l.code);
                }
                bad += n;
                count += said.len();
            }
            eprintln!("{} {style}: {:.1}% of letters wrong, made {:.1} times as fast as it's said", l.code, 100.0 * bad as f32 / count.max(1) as f32, tts.speed());
            wrong += bad;
            all += count;
        }
    }
    let share = 100.0 * wrong as f32 / all.max(1) as f32;
    eprintln!("all: {share:.1}% of {all} letters wrong");
    assert!(own.is_some() || share < 5.0);
}

/// 16-bit mono.
fn save_wav(path: &std::path::Path, pcm: &[f32], rate: u32) {
    let size = pcm.len() as u32 * 2;
    let mut out = Vec::with_capacity(44 + size as usize);
    out.extend(b"RIFF");
    out.extend((36 + size).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend([1u16, 1].map(u16::to_le_bytes).concat());
    out.extend([rate, rate * 2].map(u32::to_le_bytes).concat());
    out.extend([2u16, 16].map(u16::to_le_bytes).concat());
    out.extend(b"data");
    out.extend(size.to_le_bytes());
    out.extend(pcm.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()));
    std::fs::write(path, out).unwrap();
}

/// Each language's voice says a few things; whisper, set to that
/// language, must hear them back, and the answers must read right. Then
/// the English wake phrase with a German question. Downloads the voices.
/// `cargo test -p fsc-audio --release -- --ignored --nocapture languages_`
#[test]
#[ignore]
fn languages_round_trip() {
    use fsc_core::lang;
    use fsc_core::permission::{Answer, parse_answer};
    let env = test_env();
    let base = VoiceConfig::default();
    let only = models::SpeechModels { main: models::whisper_path(&base), wake: None, cpu: None, slow: None };
    let stt = Arc::new(Stt::load(&only, "en", base.gpu, &base.wake_phrase).unwrap());
    let fetch = |voice: &str| {
        for m in models::voice_files(voice) {
            if !m.path.exists() {
                models::download(&m, |_, _| {}).unwrap_or_else(|e| panic!("{voice}: {e:#}"));
            }
        }
    };
    let say = |tts: &mut Tts, text: &str| {
        let pcm = tts.synth(text).unwrap();
        let mut rs = io::Resampler::new(tts.sample_rate(), MIC_RATE);
        let mut out = Vec::new();
        rs.push(&pcm, &mut out);
        out
    };
    let only: Option<String> = std::env::var("FSC_TEST_LANGS").ok();
    let mut failures: Vec<String> = Vec::new();
    for l in &lang::LANGUAGES {
        if only.as_ref().is_some_and(|o| !o.split(',').any(|c| c == l.code)) {
            continue;
        }
        let voice = l.voice(if l.code == "pt" { "PT" } else { "" });
        fetch(voice);
        let mut tts = Tts::load(env, voice, 1.0).unwrap();
        stt.set_language(l.code);
        let heard = |tts: &mut Tts, text: &str| stt.transcribe(&say(tts, text)).unwrap();
        let sample = heard(&mut tts, l.phrases.sample);
        let yes = heard(&mut tts, &format!("{}.", l.answers.consent[0]));
        let always = heard(&mut tts, &format!("{}, {}.", l.answers.consent[0], l.answers.always.last().unwrap()));
        let no = heard(&mut tts, &format!("{}.", l.answers.deny[0]));
        let q = heard(&mut tts, &l.question(lang::AskKind::Command, ""));
        eprintln!("{} {voice}\n  sample {sample:?}\n  yes {yes:?} always {always:?} no {no:?}\n  question {q:?}", l.code);
        // The "ch" the voice was taught in two parts (`tts::split_cedilla`).
        if l.code == "de" {
            let said = "Ich möchte nicht, dass euch das Mädchen auslacht.";
            let got = heard(&mut tts, said).to_lowercase();
            if !got.contains("ich möchte nicht") || !got.contains("mädchen") {
                failures.push(format!("de: {said:?} was heard as {got:?}"));
            }
        }
        // One synthetic word is a harsh test (Piper varies each take, and
        // whisper invents things for very short clips), so a miss is
        // reported, not failed: the question is asked again in real use.
        for (what, text, want) in [("yes", &yes, Answer::Once), ("always", &always, Answer::Always), ("no", &no, Answer::Deny)] {
            let got = parse_answer(text, l);
            if got != Some(want) {
                eprintln!("  WEAK {what}: heard {text:?} -> {got:?}");
            }
        }
    }
    // The English wake phrase, then German, heard as German.
    if only.as_ref().is_none_or(|o| o.contains("wake")) {
        let de = lang::find("de").unwrap();
        fetch(de.voice(""));
        let mut alan = Tts::load(env, "en_GB-alan-medium", 1.0).unwrap();
        let mut thorsten = Tts::load(env, de.voice(""), 1.0).unwrap();
        stt.set_language("de");
        let mut cfg = base.clone();
        cfg.language = "de".into();
        let mut audio = say(&mut alan, "Custard fish,");
        audio.extend(say(&mut thorsten, "wie spät ist es?"));
        audio.extend(vec![0.0f32; MIC_RATE as usize * 2]);
        let mut vad = Vad::load(env, &models::vad_path()).unwrap();
        let mut det = WakeDetector::default();
        let mut hit = None;
        for c in audio.chunks(MIC_RATE as usize / 50) {
            tick();
            if let Some(h) = detect_wake(&mut det, c, &mut vad, &stt, &cfg, cfg.ignore_quieter_by, None) {
                hit = Some(h);
                break;
            }
        }
        let t = Instant::now();
        while hit.is_none() && t.elapsed() < Duration::from_secs(20) && !det.jobs.is_empty() {
            tick();
            hit = det.poll(&cfg.wake_phrase, "de");
        }
        eprintln!("wake (de): {hit:?}");
        if hit.is_none() {
            failures.push("the English wake phrase wasn't heard with language de".into());
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// The CPU's models going through only the part of whisper's window the
/// speech needs (`stt::window`) hear as well as with all of it: words
/// wrong against what was said, and nothing said twice. Downloads the
/// voices and models. `FSC_CPU_CODE=<packaging/cpu-code's output> cargo
/// test -p fsc-audio --release -- --ignored --nocapture short_window`
#[test]
#[ignore]
fn short_window_hears_as_well() {
    use fsc_core::lang;
    let env = test_env();
    let words = |s: &str| -> Vec<String> {
        s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect()
    };
    // Words added, missing or changed.
    let wrong = |said: &[String], heard: &[String]| {
        let mut row: Vec<usize> = (0..=heard.len()).collect();
        for (i, a) in said.iter().enumerate() {
            let mut last = std::mem::replace(&mut row[0], i + 1);
            for (j, b) in heard.iter().enumerate() {
                let next = (last + (a != b) as usize).min(row[j] + 1).min(row[j + 1] + 1);
                last = std::mem::replace(&mut row[j + 1], next);
            }
        }
        row[heard.len()]
    };
    let fetch = |m: &models::ModelFile| {
        if !m.path.exists() {
            models::download(m, |_, _| {}).unwrap_or_else(|e| panic!("{}: {e:#}", m.label));
        }
    };
    const ENGLISH: &[&str] = &[
        "Yes.",
        "No, don't.",
        "Stop.",
        "What time is it?",
        "Set a timer for ten minutes.",
        "Remind me to call my mother at six tomorrow evening.",
        "What's the difference between a fish finger and a fish stick?",
        "Open my email, find the one from the landlord, and tell me what it says about the parking space.",
        "I was thinking about the holiday, and I can't decide between the coast and the mountains. Which would be cheaper in March, \
         and is there a train that goes most of the way, so that we don't need to hire a car?",
    ];
    // Piper varies each take.
    const TAKES: usize = 4;
    let windows = [None, Some(stt::LEAST_WINDOW), Some(640), Some(768), Some(1024)];
    let mut totals = Vec::new();
    for model in ["small-q8_0", "base-q8_0"] {
        let cfg = VoiceConfig { whisper_model: model.into(), wake_model: "".into(), cpu_model: "".into(), slow_cpu_model: "".into(), ..Default::default() };
        models::required(&cfg).iter().for_each(fetch);
        let mut stt = Stt::load(&models::speech_models(&cfg), "en", false, &cfg.wake_phrase).unwrap();
        // Of clips under two seconds, and of the rest.
        let (mut errors, mut count, mut time) = ([[0usize; 2]; 5], [0usize; 2], [0f32; 5]);
        for code in ["en", "de", "fr", "es"] {
            let l = lang::LANGUAGES.iter().find(|l| l.code == code).unwrap();
            models::voice_files(l.voice("")).iter().for_each(fetch);
            let mut tts = Tts::load(env, l.voice(""), 1.0).unwrap();
            stt.set_language(code);
            let mut lines = vec![l.phrases.sample.to_string(), l.question(lang::AskKind::Command, "")];
            lines.push(format!("{}, {}.", l.answers.consent[0], l.answers.always.last().unwrap()));
            if code == "en" {
                lines.extend(ENGLISH.iter().map(|s| s.to_string()));
            }
            for line in lines.iter().flat_map(|l| std::iter::repeat_n(l, TAKES)) {
                let pcm = tts.synth(line).unwrap();
                let mut rs = io::Resampler::new(tts.sample_rate(), MIC_RATE);
                // With the moment before and the pause after, as the mic has it.
                let mut audio = vec![0.0; PREROLL];
                rs.push(&pcm, &mut audio);
                audio.extend(vec![0.0; MIC_RATE as usize / 2]);
                let long = (pcm.len() > tts.sample_rate() as usize * 2) as usize;
                count[long] += words(line).len();
                for (i, least) in windows.into_iter().enumerate() {
                    stt.set_short_window(least);
                    let t = Instant::now();
                    let heard = stt.transcribe(&audio).unwrap();
                    time[i] += t.elapsed().as_secs_f32();
                    let n = wrong(&words(line), &words(&heard));
                    errors[i][long] += n;
                    if std::env::var_os("FSC_PROBE_ALL").is_some() && n > 0 {
                        eprintln!("  {model} {code} {least:?}: {line:?} -> {heard:?}");
                    }
                }
            }
        }
        for (i, least) in windows.iter().enumerate() {
            let [short, long] = errors[i];
            eprintln!("{model} {least:?}: wrong in short clips {short} of {}, in long ones {long} of {}, {:.1}s", count[0], count[1], time[i]);
        }
        totals.push((model, count, errors));
    }
    for (model, count, errors) in totals {
        let sum = |e: [usize; 2]| e[0] + e[1];
        let (all, short) = (sum(errors[0]), sum(errors[1]));
        assert!(short <= all + sum(count) / 50, "{model}: {short} words wrong with a short window, {all} with all of it");
    }
}

/// Only the user's voice wakes it, once it's learned: Piper's ryan is the
/// user, learned from reading a passage; kristin and alan (and ryan over
#[test]
fn talking_over_a_reply_is_read_right() {
    assert!(says_stop("Stop, stop.", "en"));
    assert!(says_stop("Hold on a second", "en"));
    assert!(says_stop("Nein.", "de"));
    assert!(!says_stop("Notably, yes", "en"));
    assert!(!says_stop("Okay.", "en"));
    assert!(just_a_nod("Mm-hm.", "en"));
    assert!(just_a_nod("M.M.H.M.", "en"));
    assert!(just_a_nod("Yeah, right.", "en"));
    assert!(!just_a_nod("Yeah, but what about Friday?", "en"));
    assert!(!just_a_nod("", "en"));
    let spoken = ["On Tuesday the plumber comes between two and four.", "So someone needs to be home."];
    assert!(sounds_like_ours("the plumber comes between two", &spoken));
    assert!(!sounds_like_ours("what about the plumber on Friday?", &spoken));
    assert!(!sounds_like_ours("plumber", &spoken));
    // There's a question in it, or only "stop".
    assert!(only_stop("Stop, stop, stop!", "en"));
    assert!(only_stop("No, wait.", "en"));
    assert!(only_stop("Oh, stop it.", "en"));
    assert!(!only_stop("Wait, what about Friday?", "en"));
    assert!(!only_stop("Okay.", "en"));
    // Chinese: no spaces, and 不 is in many words that aren't "no".
    assert!(says_stop("停！", "zh"));
    assert!(says_stop("别说了", "zh"));
    assert!(!says_stop("不错", "zh"));
    assert!(!says_stop("对不对？", "zh"));
    assert!(only_stop("停停停", "zh"));
    assert!(just_a_nod("对对对", "zh"));
    assert!(just_a_nod("不错。", "zh"));
    assert!(!just_a_nod("明天呢？", "zh"));
    assert!(word_count("明天呢？", "zh") >= BARGE_SHORT_WORDS);
}

/// Short words said over a reply: a "stop" must stop it, a nod mustn't.
/// As heard in `step_barge`, with the silence either side it has there.
/// `cargo test -p fsc-audio --release -- --ignored --nocapture short_words`
#[test]
#[ignore]
fn short_words_over_speech() {
    let cfg = test_cfg();
    let env = test_env();
    let stt = Arc::new(load_stt(&cfg));
    let stop = std::sync::atomic::AtomicBool::new(false);
    let (mut wrong, mut missed) = (Vec::new(), 0);
    for name in ["en_US-ryan-high", "en_US-kristin-medium", "en_GB-alan-medium", "en_GB-cori-high"] {
        let mut tts = match Tts::load(env, name, 1.0) {
            Ok(t) => t,
            Err(e) => {
                println!("{name}: {e:#}");
                continue;
            }
        };
        for (text, stops) in [
            ("Stop.", true), ("Stop!", true), ("Stop, stop.", true), ("Wait.", true), ("No.", true), ("Hold on.", true),
            ("Mm-hm.", false), ("Yeah.", false), ("Okay.", false), ("Right.", false), ("Uh-huh.", false), ("I see.", false),
        ] {
            let pcm = tts.synth(text).unwrap();
            let mut rs = io::Resampler::new(tts.sample_rate(), MIC_RATE);
            let mut audio = vec![0.0; PREROLL];
            rs.push(&pcm, &mut audio);
            audio.extend(std::iter::repeat_n(0.0, BARGE_ENDED));
            let said = stt.hear(Listen::Said, &audio, &stop).unwrap_or_default();
            let bare = stt.hear(Listen::Unprompted, &audio, &stop).unwrap_or_default();
            let (got, nod) = (says_stop(&said, "en"), just_a_nod(&said, "en"));
            println!("{name:22} {text:12} said {said:24?} bare {bare:24?} stop: {got} nod: {nod}");
            // A missed "stop" is a nuisance (Esc stops it); a nod that
            // stops the reply is worse.
            if got && !stops {
                wrong.push(format!("{name} {text} -> {said:?}"));
            }
            missed += usize::from(stops && !got);
        }
    }
    println!("{missed} stops missed");
    // The small models write "Yeah." as "no." now and then, whatever the
    // prompt (2 in 280 nods, 2026-12-25); the usual one didn't once.
    let may = usize::from(models::is_small(&models::whisper_path(&cfg)));
    assert!(wrong.len() <= may, "nods taken for a stop: {wrong:#?}");
}

/// Short commands said over a reply, heard with the usual prompt and with
/// `Listen::Over`'s: how many are heard right, and whether nods or noise
/// come out as commands. Needs Piper voices:
/// `cargo test -p fsc-audio --release -- --ignored --nocapture commands_over`
#[test]
#[ignore]
fn commands_over_speech() {
    let cfg = test_cfg();
    let env = test_env();
    let stt = Arc::new(load_stt(&cfg));
    let stop = std::sync::atomic::AtomicBool::new(false);
    use commands::SpokenCommand as C;
    let words: &[(&str, Option<C>)] = &[
        ("Stop.", Some(C::Stop)), ("Wait.", Some(C::Pause)), ("Pause.", Some(C::Pause)), ("Hold on.", Some(C::Pause)),
        ("Go on.", Some(C::Resume)), ("Louder.", Some(C::Louder)), ("Quieter.", Some(C::Quieter)), ("Faster.", Some(C::Faster)),
        ("Slower.", Some(C::Slower)), ("Say that again.", Some(C::Repeat)), ("Goodbye.", Some(C::HangUp)),
        ("Mm-hm.", None), ("Yeah.", None), ("Okay.", None), ("Right.", None), ("I see.", None), ("Uh-huh.", None),
    ];
    let mut score = [(0, 0); 2]; // (right, false commands) for each prompt
    let mut seed = 1u32;
    let mut noise = |len: usize, level: f32| -> Vec<f32> {
        (0..len)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                (seed as f32 / u32::MAX as f32 - 0.5) * level
            })
            .collect()
    };
    let bursts: Vec<(String, Vec<f32>)> =
        [0.02, 0.1, 0.3].iter().map(|l| (format!("noise {l}"), noise(MIC_RATE as usize * 4 / 10, *l))).collect();
    for name in ["en_US-ryan-high", "en_US-kristin-medium", "en_GB-alan-medium", "en_GB-cori-high"] {
        let Ok(mut tts) = Tts::load(env, name, 1.0) else { continue };
        let mut cases: Vec<(String, Option<C>, Vec<f32>)> = Vec::new();
        for (text, c) in words {
            let pcm = tts.synth(text).unwrap();
            let mut rs = io::Resampler::new(tts.sample_rate(), MIC_RATE);
            let mut audio = vec![0.0; PREROLL];
            rs.push(&pcm, &mut audio);
            cases.push((text.to_string(), *c, audio));
        }
        if name == "en_US-ryan-high" {
            cases.extend(bursts.iter().map(|(t, a)| (t.clone(), None, [vec![0.0; PREROLL], a.clone()].concat())));
        }
        for (text, want, mut audio) in cases {
            audio.extend(std::iter::repeat_n(0.0, BARGE_ENDED));
            let mut line = format!("{name:22} {text:16}");
            for (i, how) in [Listen::Said, Listen::Over].into_iter().enumerate() {
                let said = stt.hear(how, &audio, &stop).unwrap_or_default();
                let got = commands::heard(&said, "en");
                score[i].0 += usize::from(got == want);
                score[i].1 += usize::from(want.is_none() && got.is_some());
                line += &format!(" | {said:20?} {got:?}");
            }
            println!("{line}");
        }
    }
    println!("usual prompt: {} right, {} false commands", score[0].0, score[0].1);
    println!("over prompt:  {} right, {} false commands", score[1].0, score[1].1);
}

/// kristin talking 10 dB quieter) say the phrase too. Needs those voices
/// and the speaker model:
/// `cargo test -p fsc-audio --release -- --ignored --nocapture only_my_voice`
#[test]
#[ignore]
fn only_my_voice_wakes_it() {
    let _paced = pace_if_asked();
    let cfg = test_cfg();
    let env = test_env();
    let mut vad = Vad::load(env, &models::vad_path()).unwrap();
    let stt = Arc::new(load_stt(&cfg));
    let voice = |name: &str| Tts::load(env, name, 1.0).unwrap();
    let (mut user, mut kristin, mut alan) = (voice("en_US-ryan-high"), voice("en_US-kristin-medium"), voice("en_GB-alan-medium"));
    let say = |tts: &mut Tts, text: &str| {
        let pcm = tts.synth(text).unwrap();
        let mut rs = io::Resampler::new(tts.sample_rate(), MIC_RATE);
        let mut out = Vec::new();
        rs.push(&pcm, &mut out);
        out
    };
    let passage = say(
        &mut user,
        "Every morning I make a cup of tea and look out of the window. Some days the garden is full of birds, and some \
         days it rains so hard that I can barely see the fence. I like to plan the day before anyone else is awake: what \
         to cook, who to call, and which jobs can wait until tomorrow. When the kettle clicks off, the house starts to \
         wake up too. On Sundays we walk down to the river and feed the ducks.",
    );
    let speaker = Arc::new(std::sync::Mutex::new(speaker::Speaker::load(env, &models::speaker_path()).unwrap()));
    let print = speaker::learn(&mut speaker.lock().unwrap(), &passage).unwrap();
    let known = Arc::new(speaker::Known { speaker, print });
    let silence = vec![0.0f32; MIC_RATE as usize * 2];
    let run = |vad: &mut Vad, audio: &[f32]| {
        vad.reset();
        let mut det = WakeDetector::default();
        let mut spotted = false;
        let t = Instant::now();
        for c in audio.chunks(MIC_RATE as usize / 50) {
            tick();
            let hit = detect_wake(&mut det, c, vad, &stt, &cfg, cfg.ignore_quieter_by, Some(known.clone()));
            spotted |= det.take_news().spotted;
            if hit.is_some() {
                return (hit, spotted);
            }
        }
        while t.elapsed() < Duration::from_secs(20) && !det.jobs.is_empty() {
            tick();
            let hit = det.poll(&cfg.wake_phrase, "en");
            spotted |= det.take_news().spotted;
            if hit.is_some() {
                return (hit, spotted);
            }
        }
        (None, spotted)
    };
    let phrase = "Custard fish, what time is it?";
    for (who, tts) in [("kristin", &mut kristin), ("alan", &mut alan)] {
        let mut a = say(tts, phrase);
        eprintln!("{who}: {:.2} like the user's", known.like(&a).unwrap());
        a.extend(&silence);
        let (hit, spotted) = run(&mut vad, &a);
        assert!(hit.is_none() && !spotted, "{who} woke it: {hit:?}, spotted {spotted}");
    }
    let mut a = say(&mut user, phrase);
    eprintln!("the user: {:.2}", known.like(&a).unwrap());
    a.extend(&silence);
    let (hit, spotted) = run(&mut vad, &a);
    assert!(hit.is_some() && spotted, "the user didn't wake it");
    // Over someone else talking, 10 dB quieter.
    let talk = say(&mut kristin, "and then we walked all the way down to the harbour to look at the boats, and the weather was lovely all day long");
    let mut b = say(&mut user, phrase);
    let p = |x: &[f32]| x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32;
    let gain = (p(&b) / p(&talk) / 10.0).sqrt();
    b.iter_mut().zip(talk.iter().cycle()).for_each(|(x, t)| *x += t * gain);
    eprintln!("the user over talk: {:.2}", known.like(&b).unwrap());
    b.extend(&silence);
    assert!(run(&mut vad, &b).0.is_some(), "the user over talk didn't wake it");
}

/// Speech from Piper through the wake detector, as the mic would deliver
/// it. Needs the models: `cargo test -p fsc-audio --release -- --ignored wake_`.
#[test]
#[ignore]
fn wake_detector_end_to_end() {
    let _paced = pace_if_asked();
    let cfg = test_cfg();
    let env = test_env();
    let mut vad = Vad::load(env, &models::vad_path()).unwrap();
    let voice = std::env::var("FSC_TEST_VOICE").unwrap_or_else(|_| cfg.voice());
    let mut tts = Tts::load(env, &voice, 1.0).unwrap();
    let stt = Arc::new(load_stt(&cfg));
    let say = |tts: &mut Tts, text: &str| {
        let pcm = tts.synth(text).unwrap();
        let mut rs = io::Resampler::new(tts.sample_rate(), MIC_RATE);
        let mut out = Vec::new();
        rs.push(&pcm, &mut out);
        out
    };
    let silence = vec![0.0f32; MIC_RATE as usize * 2];
    let run = |vad: &mut Vad, audio: &[f32]| {
        vad.reset();
        let mut det = WakeDetector::default();
        let t = Instant::now();
        // In real time, as a mic delivers it, so transcriptions keep pace.
        let news = |det: &mut WakeDetector| {
            let into = det.speech_so_far();
            let n = det.take_news();
            if n != WakeNews::default() {
                eprintln!("  {:.2}s {n:?}", t.elapsed().as_secs_f32());
            }
            // The log's "spotted … into the speech": the phrase and a little
            // after it, not the quiet before. Over other talk, nothing: when
            // the phrase began isn't known.
            if n.spotted
                && let Some(into) = into
            {
                eprintln!("  spotted {into:.2}s into the speech");
                assert!((0.6..3.5).contains(&into), "spotted {into:.2}s into the speech");
            }
        };
        for c in audio.chunks(MIC_RATE as usize / 50) {
            tick();
            let hit = detect_wake(&mut det, c, vad, &stt, &cfg, cfg.ignore_quieter_by, None);
            news(&mut det);
            if hit.is_some() {
                eprintln!("  {:.2}s wake", t.elapsed().as_secs_f32());
                return hit;
            }
        }
        // Let the last transcriptions finish.
        while t.elapsed() < Duration::from_secs(20) && !det.jobs.is_empty() {
            tick();
            let hit = det.poll(&cfg.wake_phrase, "en");
            news(&mut det);
            if hit.is_some() {
                eprintln!("  {:.2}s wake", t.elapsed().as_secs_f32());
                return hit;
            }
        }
        None
    };

    // A plain wake-up with a command.
    let mut a = say(&mut tts, "Custard fish, what time is it?");
    a.extend(&silence);
    let hit = run(&mut vad, &a).expect("plain wake");
    eprintln!("plain: {hit:?}");

    // The phrase said over other speech that never pauses (#7) and after
    // more than the early check's worth of it (#6).
    let mut b = say(
        &mut tts,
        "and then we walked all the way down to the harbour to look at the boats, and the weather was lovely, \
         Custard fish, what time is it?",
    );
    b.extend(&silence);
    let hit = run(&mut vad, &b).expect("wake after continuous speech");
    eprintln!("continuous: {hit:?}");
    // On a slow PC, its whisper 2 s behind, with talk carrying on after
    // the question (a TV): speech that's turned down late mustn't take
    // the phrase after it along.
    if paced().is_some() {
        later::pace(Some(|name| if name == "fsc-turn" { 5 } else { 60 }));
        let mut d = say(
            &mut tts,
            "and then we walked all the way down to the harbour to look at the boats, and the weather was lovely, \
             Custard fish, what time is it? and after that we went back home and had tea with the neighbours \
             and talked about the garden for a while.",
        );
        d.extend(&silence);
        let hit = run(&mut vad, &d).expect("wake amid continuous speech, on a slow PC");
        eprintln!("continuous, slow PC: {hit:?}");
        later::pace(paced());
    }

    // A slow start: the early check lands partway into the phrase (#6).
    let mut h = say(&mut tts, "Hey, um... so... hmm, okay.");
    h.extend(say(&mut tts, "Custard fish, what time is it?"));
    h.extend(&silence);
    let hit = run(&mut vad, &h).expect("wake after a hesitation");
    eprintln!("hesitation: {hit:?}");

    // No phrase: nothing.
    let mut c = say(&mut tts, "and then we walked all the way down to the harbour to look at the boats.");
    c.extend(&silence);
    assert!(run(&mut vad, &c).is_none());
}

/// `FSC_TEST_PACED` set (as in CI): answers from the background come as on a
/// quick PC, exactly (the turn model 0.1 s, transcriptions 0.3 s), nothing
/// waits in real time, and the voices leave out their random noise (`tts`): the same
/// result every time, on any machine, however slow.
fn paced() -> Option<later::Pace> {
    std::env::var_os("FSC_TEST_PACED").is_some().then_some((|name: &str| if name == "fsc-turn" { 3 } else { 10 }) as later::Pace)
}

/// Paced for the rest of the test, if `paced` says so.
fn pace_if_asked() -> Unpace {
    later::pace(paced());
    Unpace
}

/// A step of real time (20 ms), unless paced.
fn tick() {
    if paced().is_none() {
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Back to threads, however the test ends.
struct Unpace;
impl Drop for Unpace {
    fn drop(&mut self) {
        later::pace(None);
    }
}

/// How many words whisper gets wrong in plain requests, with the usual
/// prompt and with others (`FSC_PROBE_PROMPTS`, `|` between; `{usual}` is
/// the usual one), counted on what's sent (`without_thinking`).
/// `FSC_TEST_MODEL=small-q8_0 FSC_TEST_PACED=1 cargo test -p fsc-audio --release -- --ignored --nocapture probe_prompt_words`
#[test]
#[ignore]
fn probe_prompt_words() {
    let cfg = test_cfg();
    let env = test_env();
    let stt = load_stt(&cfg);
    let voices = std::env::var("FSC_TEST_VOICES")
        .unwrap_or_else(|_| "en_GB-alan-medium,en_US-ryan-high,en_US-lessac-high,en_GB-cori-high,en_US-kristin-medium".into());
    let usual = stt::prompt_for("en", &cfg.wake_phrase);
    let mut prompts = vec![usual.clone()];
    if let Ok(more) = std::env::var("FSC_PROBE_PROMPTS") {
        prompts.extend(more.split('|').map(|p| p.replace("{usual}", &usual)));
    }
    let lines = [
        "Set a timer for ten minutes.",
        "What's the weather going to be like in Paris tomorrow?",
        "Remind me to call the dentist on Thursday afternoon.",
        "How many tablespoons are in a quarter cup?",
        "Turn off the lights in the living room.",
        "Can you summarise the last email from my manager?",
        "Open the project folder and run the tests again.",
        "Who won the football match last night?",
        "Add eggs, milk and bread to the shopping list.",
        "Explain how a heat pump works in simple terms.",
        "Play something relaxing by Brian Eno.",
        "What's twelve percent of three hundred and forty?",
    ];
    let words = |s: &str| -> Vec<String> {
        s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect()
    };
    // Words added, missing or changed.
    let wrong = |said: &[String], heard: &[String]| {
        let mut row: Vec<usize> = (0..=heard.len()).collect();
        for (i, a) in said.iter().enumerate() {
            let mut next = vec![i + 1];
            for (j, b) in heard.iter().enumerate() {
                next.push((row[j] + usize::from(a != b)).min(row[j + 1] + 1).min(next[j] + 1));
            }
            row = next;
        }
        row[heard.len()]
    };
    let mut errors = vec![0; prompts.len()];
    // Whole requests whose words say more is coming: they'd wait longer.
    let mut unfinished = vec![0; prompts.len()];
    let mut total = 0;
    for voice in voices.split(',') {
        let mut tts = Tts::load(env, voice, 1.0).unwrap();
        for line in lines {
            let pcm = tts.synth(line).unwrap();
            let mut rs = io::Resampler::new(tts.sample_rate(), MIC_RATE);
            let mut audio = Vec::new();
            rs.push(&pcm, &mut audio);
            let said = words(line);
            total += said.len();
            let mut heard_all = Vec::new();
            for (i, prompt) in prompts.iter().enumerate() {
                let raw = stt.transcribe_wake_prompted(&audio, prompt).unwrap_or_default();
                let ends = fsc_core::turn_words::ending(&raw, "en");
                unfinished[i] += usize::from(ends == fsc_core::turn_words::Ending::Unfinished);
                let heard = fsc_core::turn_words::without_thinking(&raw, "en");
                let n = wrong(&said, &words(&heard));
                errors[i] += n;
                heard_all.push(format!("{n} {ends:?} {raw:?}"));
            }
            eprintln!("{voice:22} {}", heard_all.join(" | "));
        }
    }
    for (i, prompt) in prompts.iter().enumerate() {
        eprintln!("prompt {i} {prompt:?}: {} words wrong of {total}; {} of {} heard as unfinished", errors[i], unfinished[i], lines.len() * voices.split(',').count());
    }
}

/// Questions that trail off on a filler ("…like, um,") and the same ones
/// finished ("…like?"): does whisper keep the filler, so the words say more
/// is coming, and what does the end-of-turn model make of the pause? With
/// the usual prompt and with others (`FSC_PROBE_PROMPTS`, `|` between).
/// `FSC_TEST_MODEL=small-q8_0 FSC_TEST_PACED=1 cargo test -p fsc-audio --release -- --ignored --nocapture probe_trailing`
#[test]
#[ignore]
fn probe_trailing_fillers() {
    use fsc_core::turn_words::{Ending, ending};
    let cfg = test_cfg();
    let env = test_env();
    let stt = load_stt(&cfg);
    let mut model = turn::Turn::load(env).unwrap();
    let voices = std::env::var("FSC_TEST_VOICES")
        .unwrap_or_else(|_| "en_GB-alan-medium,en_US-ryan-high,en_US-lessac-high,en_GB-cori-high,en_US-kristin-medium".into());
    let usual = stt::prompt_for("en", &cfg.wake_phrase);
    let mut prompts = vec![usual.clone()];
    if let Ok(more) = std::env::var("FSC_PROBE_PROMPTS") {
        prompts.extend(more.split('|').map(|p| p.replace("{usual}", &usual)));
    }
    let questions = [
        "what's the weather going to be like",
        "can you turn on the kitchen lights",
        "how long should I boil an egg",
        "what time does the shop close",
        "remind me to call my mother",
        "tell me a joke about cats",
        "what's the capital of Australia",
        "play some music by the Beatles",
    ];
    let quiet = |s: f32| vec![0.0f32; (s * MIC_RATE as f32) as usize];
    // Per prompt: fillers kept, of so many; finished heard as finished.
    let mut kept = vec![0; prompts.len()];
    let mut finished = vec![0; prompts.len()];
    let mut wrong = vec![0; prompts.len()];
    let (mut trailing, mut done) = (0, 0);
    let (mut p_trailing, mut p_done) = (Vec::new(), Vec::new());
    for voice in voices.split(',') {
        let mut tts = Tts::load(env, voice, 1.0).unwrap();
        let mut say = |text: &str| {
            let pcm = tts.synth(text).unwrap();
            let mut rs = io::Resampler::new(tts.sample_rate(), MIC_RATE);
            let mut out = Vec::new();
            rs.push(&pcm, &mut out);
            let end = out.iter().rposition(|v| v.abs() > 0.01).map_or(0, |i| i + 1);
            out.truncate(end);
            out
        };
        for q in questions {
            for tail in [", um,", ", uh,", ", er,", ", hmm,", "?"] {
                let speech = say(&format!("Custard fish, {q}{tail}"));
                let at = |s: f32| [speech.clone(), quiet(s)].concat();
                let (p1, p2) = (model.done(&at(0.25)).unwrap(), model.done(&at(1.0)).unwrap());
                let is_done = tail == "?";
                if is_done {
                    done += 1;
                    p_done.push(p1);
                } else {
                    trailing += 1;
                    p_trailing.push(p1);
                }
                let mut heard = Vec::new();
                for (i, prompt) in prompts.iter().enumerate() {
                    let text = stt.transcribe_wake_prompted(&at(0.3), prompt).unwrap_or_default();
                    let after = wake::match_wake_after(&text, &cfg.wake_phrase, wake::Lead::Fillers, "en").unwrap_or(text.clone());
                    let e = ending(&after, "en");
                    match (is_done, e) {
                        (false, Ending::Unfinished) => kept[i] += 1,
                        (true, Ending::Finished) => finished[i] += 1,
                        (true, Ending::Unfinished) => wrong[i] += 1,
                        _ => {}
                    }
                    heard.push(format!("{e:?} {after:?}"));
                }
                eprintln!("{voice:22} {:44} p {p1:.2} {p2:.2} | {}", format!("{q}{tail}"), heard.join(" | "));
            }
        }
    }
    let share = |v: &[f32], f: fn(f32) -> bool| v.iter().filter(|&&p| f(p)).count();
    eprintln!("\nend-of-turn model at 0.25 s: trailing off, sure it's done (p >= 0.5): {} of {trailing}; finished, sure: {} of {done}",
        share(&p_trailing, |p| p >= 0.5), share(&p_done, |p| p >= 0.5));
    for t in [0.1f32, 0.2, 0.3] {
        let below = |v: &[f32]| v.iter().filter(|&&p| p < t).count();
        eprintln!("  p < {t}: trailing off {} of {trailing}, finished {} of {done}", below(&p_trailing), below(&p_done));
    }
    for (i, prompt) in prompts.iter().enumerate() {
        eprintln!("prompt {i} {prompt:?}: filler kept {} of {trailing}; finished heard so {} of {done}, as unfinished {}", kept[i], finished[i], wrong[i]);
    }
}

/// The end-of-turn model through the wake detector, in real time: how
/// soon a question ends after the voice stops, with and without it, and
/// that pauses mid-sentence aren't taken for the end. Needs the models:
/// `cargo test -p fsc-audio --release -- --ignored turn_ends`.
#[test]
#[ignore]
fn turn_ends_when_they_sound_done() {
    let cfg = test_cfg();
    let env = test_env();
    let mut vad = Vad::load(env, &models::vad_path()).unwrap();
    let stt = Arc::new(load_stt(&cfg));
    let model: turn::Shared = Arc::new(std::sync::Mutex::new(turn::Turn::load(env).unwrap()));
    let voices = std::env::var("FSC_TEST_VOICES").unwrap_or_else(|_| "en_GB-alan-medium,en_US-ryan-high,en_US-lessac-high".into());
    let quiet = |s: f32| vec![0.0f32; (s * MIC_RATE as f32) as usize];
    // What it heard after the phrase, and how long after the voice stopped.
    // `late`: as on a slow PC, how many looks (one a 32 ms chunk) each
    // kind of answer from the background comes late, exactly; `None`: as
    // fast as this machine is, in real time.
    let run_late = |vad: &mut Vad, audio: &[f32], spoken: usize, turn: Option<turn::Shared>, late: Option<later::Pace>| -> (String, f32) {
        vad.reset();
        later::pace(late);
        let _unpace = Unpace;
        let mut det = WakeDetector { turn, ..WakeDetector::default() };
        let t = Instant::now();
        let mut finished = None;
        let mut fed = 0;
        for c in audio.chunks(MIC_RATE as usize / 50) {
            if late.is_none() {
                std::thread::sleep(Duration::from_millis(20));
            }
            fed += c.len();
            let hit = detect_wake(&mut det, c, vad, &stt, &cfg, cfg.ignore_quieter_by, None);
            if det.take_news().finishing && finished.is_none() {
                finished = Some(fed);
            }
            if let Some((_, rest)) = hit {
                let at = finished.unwrap_or(fed);
                return (rest, (at as f32 - spoken as f32) / MIC_RATE as f32);
            }
        }
        while t.elapsed() < Duration::from_secs(20) && !det.jobs.is_empty() {
            tick();
            if let Some((_, rest)) = det.poll(&cfg.wake_phrase, "en") {
                return (rest, (finished.unwrap_or(fed) as f32 - spoken as f32) / MIC_RATE as f32);
            }
        }
        (String::new(), f32::NAN)
    };
    let run = |vad: &mut Vad, audio: &[f32], spoken: usize, turn: Option<turn::Shared>| run_late(vad, audio, spoken, turn, paced());
    let (mut sooner, mut was) = (Vec::new(), Vec::new());
    for voice in voices.split(',') {
        let mut tts = Tts::load(env, voice, 1.0).unwrap();
        let say = |tts: &mut Tts, text: &str| {
            let pcm = tts.synth(text).unwrap();
            let mut rs = io::Resampler::new(tts.sample_rate(), MIC_RATE);
            let mut out = Vec::new();
            rs.push(&pcm, &mut out);
            // Piper's own quiet at the end isn't the user's pause.
            let end = out.iter().rposition(|v| v.abs() > 0.01).map_or(0, |i| i + 1);
            out.truncate(end);
            out
        };
        eprintln!("{voice}");
        for q in ["Custard fish, what time is it?", "Custard fish, how long should I boil an egg?"] {
            let mut a = say(&mut tts, q);
            let spoken = a.len();
            a.extend(quiet(3.0));
            let (with, t1) = run(&mut vad, &a, spoken, Some(model.clone()));
            let (without, t0) = run(&mut vad, &a, spoken, None);
            eprintln!("  {q:?}: ended {t1:.2}s after the voice ({t0:.2}s without): {with:?} / {without:?}");
            assert!(!with.trim().is_empty(), "{q}");
            sooner.push(t1);
            was.push(t0);
        }
        // A pause after a word that needs more: not the end.
        let mut a = say(&mut tts, "Custard fish, set a timer for");
        a.extend(quiet(1.2));
        a.extend(say(&mut tts, "ten minutes."));
        let spoken = a.len();
        a.extend(quiet(3.0));
        let (with, t1) = run(&mut vad, &a, spoken, Some(model.clone()));
        eprintln!("  timer for... ten minutes: {with:?} {t1:.2}s");
        assert!(with.to_lowercase().contains("ten") || with.contains("10"), "cut off: {with:?}");
        // Thinking longer than the usual pause.
        let mut a = say(&mut tts, "Custard fish, what's the weather going to be like, um,");
        a.extend(quiet(2.0));
        a.extend(say(&mut tts, "in Paris tomorrow?"));
        let spoken = a.len();
        a.extend(quiet(4.0));
        let (with, t1) = run(&mut vad, &a, spoken, Some(model.clone()));
        let (without, _) = run(&mut vad, &a, spoken, None);
        eprintln!("  weather, um... in Paris: {with:?} {t1:.2}s (without: {without:?})");
        // On slow PCs, exactly. The end-of-turn model is small: quick on
        // any CPU; whisper isn't. Transcriptions 1 s and 2 s late (with
        // the turn model 0.15 s), then everything 1 s late.
        // A small model (a PC without a fast GPU) can leave out the "um", and
        // then the words say the question was finished: whether it does
        // depends on the CPU code (AVX2 or not), so that isn't a failure
        // there, only reported. The big one keeps it.
        let fillers_kept = !models::is_small(&models::whisper_path(&cfg));
        let slow_pcs: [(&str, later::Pace); 3] = [
            ("whisper 1 s late", |name| if name == "fsc-turn" { 5 } else { 30 }),
            ("whisper 2 s late", |name| if name == "fsc-turn" { 5 } else { 60 }),
            ("everything 1 s late", |_| 30),
        ];
        for (how, late) in slow_pcs {
            let (slow, _) = run_late(&mut vad, &a, spoken, Some(model.clone()), Some(late));
            eprintln!("  weather, um... in Paris, {how}: {slow:?}");
            if fillers_kept {
                assert!(slow.contains("Paris"), "cut off while thinking on a slow PC ({how}): {slow:?}");
            } else if !slow.contains("Paris") {
                eprintln!("  KNOWN LIMIT: cut off while thinking on a slow PC ({how}): the small model left out the \"um\"");
            }
        }
        if !with.contains("Paris") {
            eprintln!("  WEAK: cut off while thinking");
        }
    }
    let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
    eprintln!("questions ended {:.2}s after the voice on average ({:.2}s without)", mean(&sooner), mean(&was));
    assert!(mean(&sooner) < mean(&was) - 0.3);
}

#[test]
fn live_text_leaves_out_the_phrase() {
    let phrase = "Fishsticks and custard";
    assert_eq!(after_phrase("Fishsticks and custard, what time is it?", phrase, "en"), "what time is it?");
    assert_eq!(after_phrase("Basics and custard tell me three.", phrase, "en"), "tell me three.");
    assert_eq!(after_phrase("Fish sticks and custard, tell me", phrase, "en"), "tell me");
    assert_eq!(after_phrase("Fish sticks in custody tell me", phrase, "en"), "custody tell me");
    let phrase = "custard fish";
    assert_eq!(after_phrase("Custard fish, what time is it?", phrase, "en"), "what time is it?");
    assert_eq!(after_phrase("Pasted fish tell me three.", phrase, "en"), "tell me three.");
    assert_eq!(after_phrase("Custard phish tell me", phrase, "en"), "tell me");
    // The old phrase works with it too.
    assert_eq!(after_phrase("Basics and custard tell me three.", phrase, "en"), "tell me three.");
    assert_eq!(after_phrase("Basics and", phrase, "en"), "");
    assert_eq!(after_phrase("费士提克斯今天天气怎么样", phrase, "zh"), "费士提克斯今天天气怎么样");
}

/// A word that trails off after the pause began doesn't hold up the end,
/// but what was transcribed before it is no use any more.
#[test]
fn a_soft_word_in_the_pause_counts() {
    let mut pause = Pause::default();
    (0..15).for_each(|_| pause.add(0.1, false));
    assert_eq!(pause, Pause { silence: 15 * CHUNK, quiet: 15 * CHUNK });
    // Once the phrase is heard, soft speech isn't taken for the user's.
    pause.add(0.4, false);
    assert_eq!(pause, Pause { silence: 16 * CHUNK, quiet: 0 });
    pause.add(0.1, false);
    assert_eq!(pause, Pause { silence: 17 * CHUNK, quiet: CHUNK });
    // Someone else, far off: not the user's word.
    pause.add(0.9, false);
    assert_eq!(pause, Pause { silence: 18 * CHUNK, quiet: 2 * CHUNK });
}

/// The recheck of a spot the whole transcript lost: the audio an early
/// check first hears the phrase in, and a little after, is still heard
/// as the phrase by the main model with no prompt at all. Piper varies
/// each take, and whisper misspells one now and then, so it's how often
/// that counts. Also once with `FSC_TEST_MODEL=small-q8_0`. (Needs
/// PIPER_ESPEAKNG_DATA_DIRECTORY=/usr/share outside a package build.)
#[test]
#[ignore]
fn the_phrase_is_heard_without_the_prompt() {
    const TAKES: usize = 6;
    let cfg = test_cfg();
    let env = test_env();
    let voice = cfg.voice();
    let mut tts = Tts::load(env, &voice, 1.0).unwrap();
    let stt = load_stt(&cfg);
    let hit = |heard: &str| wake::match_wake_after(heard, &cfg.wake_phrase, wake::Lead::Fillers, "en").is_some();
    let (mut takes, mut spotted, mut unprompted) = (0, 0, 0);
    // FSC's phrase, and the one it had up to 0.31.
    let said = [
        "{phrase}. For gaming, is there any disadvantage to using Windows 10?",
        "{phrase}, what's the weather like tomorrow?",
        "Hey {phrase}, open my email.",
        "Okay, {phrase}. Set a timer for ten minutes.",
        "{phrase}, how far away is the moon?",
        "Um, {phrase}, play some music.",
        "{phrase}. Remind me to call my mother at six.",
        "Hey, {phrase}. What does this error mean?",
    ];
    for (phrase, text) in ["custard fish", "fishsticks and custard"].into_iter().flat_map(|p| said.map(|t| (p, t))) {
        let text = &text.replace("{phrase}", phrase);
        for _ in 0..TAKES {
            takes += 1;
            // From before the speech, as the detector keeps it: cut right
            // at the first word, whisper takes the phrase for the end of
            // the prompt and leaves it out, one time in ten.
            let mut audio = vec![0.0; PREROLL];
            io::Resampler::new(tts.sample_rate(), MIC_RATE).push(&tts.synth(text).unwrap(), &mut audio);
            // The head an early check first hears the phrase in.
            let head = (0..4)
                .map(|i| (EARLY_CHECK + i * RECHECK).min(audio.len()))
                .find(|&len| hit(&stt.transcribe_wake(&audio[..len]).unwrap()));
            let Some(len) = head else {
                eprintln!("  never spotted in {text:?}");
                continue;
            };
            spotted += 1;
            let heard = stt.hear(Listen::Unprompted, &audio[..recheck_len(len, audio.len())], &Default::default()).unwrap();
            if hit(&heard) {
                unprompted += 1;
            } else {
                eprintln!("  not the phrase without the prompt: {heard:?}");
            }
        }
    }
    eprintln!("of {takes} takes, {spotted} spotted, {unprompted} of those heard without the prompt");
    assert!(spotted * 20 >= takes * 19, "spotted only {spotted} of {takes}");
    assert!(unprompted * 10 >= spotted * 8, "without the prompt, heard only {unprompted} of {spotted}");
}

/// How often saying the phrase wakes it, over many takes (Piper varies
/// each): with the usual models, and by the CPU's with all of whisper's
/// window and with less of it. Decided as `WakeDetector` does. `cargo
/// test -p fsc-audio --release -- --ignored --nocapture wake_phrase_rate`
#[test]
#[ignore]
fn wake_phrase_rate() {
    const TAKES: usize = 8;
    let env = test_env();
    let usual = VoiceConfig::default();
    let voice = usual.voice();
    let mut tts = Tts::load(env, &voice, 1.0).unwrap();
    let mut clips = Vec::new();
    // FSC's phrase, and the one it had up to 0.31.
    let said = [
        "{phrase}.",
        "{phrase}, what time is it?",
        "{phrase}, what's the weather like tomorrow?",
        "Hey {phrase}, open my email.",
        "Okay, {phrase}. Set a timer for ten minutes.",
        "Um, {phrase}, play some music.",
    ];
    for (phrase, text) in ["custard fish", "fishsticks and custard"].into_iter().flat_map(|p| said.map(|t| (p, t))) {
        let text = &text.replace("{phrase}", phrase);
        for _ in 0..TAKES {
            let pcm = tts.synth(text).unwrap();
            let mut rs = io::Resampler::new(tts.sample_rate(), MIC_RATE);
            let mut audio = vec![0.0; PREROLL];
            rs.push(&pcm, &mut audio);
            // The pause that ends it.
            audio.extend(vec![0.0; usual.end_silence_ms as usize * MIC_RATE as usize / 1000]);
            clips.push(audio);
        }
    }
    let rate = |name: &str, stt: &Stt| -> f32 {
        let hit = |heard: &str| wake::match_wake_after(heard, &usual.wake_phrase, wake::Lead::Fillers, "en").is_some();
        let (mut early, mut whole, mut woke, mut time) = (0, 0, 0, 0f32);
        for audio in &clips {
            let head = [EARLY_CHECK, EARLY_CHECK + RECHECK].map(|n| n.min(audio.len())).into_iter().find(|&n| {
                let t = Instant::now();
                let heard = stt.transcribe_wake(&audio[..n]).unwrap();
                time = time.max(t.elapsed().as_secs_f32());
                hit(&heard)
            });
            early += head.is_some() as usize;
            let all = stt.transcribe_wake(audio).unwrap();
            whole += hit(&all) as usize;
            let rescued = || {
                head.is_some_and(|n| hit(&stt.hear(Listen::Unprompted, &audio[..recheck_len(n, audio.len())], &Default::default()).unwrap()))
            };
            if hit(&all) || rescued() {
                woke += 1;
            } else {
                eprintln!("  missed (early: {}): {all:?}", head.is_some());
            }
        }
        let n = clips.len();
        eprintln!("{name}: woke {woke}/{n}; spotted early {early}, in the whole {whole}; at most {time:.2}s");
        woke as f32 / n as f32
    };
    rate("usual models", &Stt::load(&models::speech_models(&usual), "en", true, &usual.wake_phrase).unwrap());
    for model in ["small-q8_0", "base-q8_0"] {
        let cfg = VoiceConfig { whisper_model: model.into(), wake_model: "".into(), cpu_model: "".into(), slow_cpu_model: "".into(), ..Default::default() };
        let mut stt = Stt::load(&models::speech_models(&cfg), "en", false, &cfg.wake_phrase).unwrap();
        for brief in [None, Some(768), Some(stt::LEAST_WINDOW)] {
            stt.set_short_window(brief);
            let rate = rate(&format!("{model} {brief:?}"), &stt);
            // base runs "Um," into the phrase, whatever the window.
            let least = if model.starts_with("base") { 0.7 } else { 0.9 };
            assert!(rate > least, "{model} {brief:?} misses the phrase too often");
        }
    }
}

/// What's heard of a wake-up begun early in the pause after it has the
/// phrase as often as with all of the pause. Once with
/// `FSC_TEST_MODEL=small-q8_0`, once with `base-q8_0`.
#[test]
#[ignore]
fn a_short_pause_hears_the_phrase_as_well() {
    let (cfg, env) = (test_cfg(), test_env());
    let voice = cfg.voice();
    let mut tts = Tts::load(env, &voice, 1.0).unwrap();
    let mut stt = Stt::load(&models::speech_models(&cfg), "en", cfg.gpu, &cfg.wake_phrase).unwrap();
    stt.set_short_window(Some(stt::LEAST_WINDOW));
    let whole = cfg.end_silence_ms as usize * MIC_RATE as usize / 1000;
    let (mut hits, mut takes) = ([0; 2], 0);
    // FSC's phrase, and the one it had up to 0.31.
    let said = [
        "{phrase}.",
        "{phrase}, what time is it?",
        "Hey {phrase}, open my email.",
        "Okay, {phrase}. Set a timer for ten minutes.",
    ];
    for (phrase, text) in ["custard fish", "fishsticks and custard"].into_iter().flat_map(|p| said.map(|t| (p, t))) {
        let text = &text.replace("{phrase}", phrase);
        for _ in 0..8 {
            let mut audio = vec![0.0; PREROLL];
            io::Resampler::new(tts.sample_rate(), MIC_RATE).push(&tts.synth(text).unwrap(), &mut audio);
            let speech = audio.len();
            audio.resize(speech + whole, 0.0);
            takes += 1;
            for (n, pause) in [whole, MIC_RATE as usize * 2 / 5].into_iter().enumerate() {
                let heard = stt.transcribe_wake(&audio[..speech + pause]).unwrap();
                if wake::match_wake_after(&heard, &cfg.wake_phrase, wake::Lead::Fillers, "en").is_some() {
                    hits[n] += 1;
                } else {
                    eprintln!("  missed, {pause} samples of pause: {heard:?}");
                }
            }
        }
    }
    eprintln!("all of the pause {}/{takes}, the start of it {}/{takes}", hits[0], hits[1]);
    assert!(hits[1] + 2 >= hits[0]);
}

/// How often the early wake check "hears" the phrase in short sounds that
/// aren't it, per prompt. `cargo test -p fsc-audio --release -- --ignored
/// false_wake_probe --nocapture`.
#[test]
#[ignore]
fn false_wake_probe() {
    let cfg = test_cfg();
    let env = test_env();
    let voice = cfg.voice();
    let mut tts = Tts::load(env, &voice, 1.0).unwrap();
    let stt = load_stt(&cfg);
    let say = |tts: &mut Tts, text: &str| {
        let pcm = tts.synth(text).unwrap();
        let mut rs = io::Resampler::new(tts.sample_rate(), MIC_RATE);
        let mut out = Vec::new();
        rs.push(&pcm, &mut out);
        out
    };
    let rate = MIC_RATE as usize;
    // A cheap repeatable noise source.
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut noise = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f32 / (1u64 << 53) as f32 * 2.0 - 1.0
    };
    let mut clips: Vec<(String, Vec<f32>)> = Vec::new();
    for text in [
        "Okay.", "Yes.", "No.", "Hmm.", "Uh huh.", "Thanks.", "What?", "Hey.", "Right.", "Oh no.", "Sure thing.",
        "Fish.", "Custard.", "Dinner.", "Hello there.", "Come here.", "Good dog.", "See you later.", "One moment.",
        "Let me think.", "I don't know.", "Oh, nice.", "Wait.", "Excuse me.", "Bless you.", "Alright then.",
    ] {
        let pcm = say(&mut tts, text);
        clips.push((format!("said {text:?}"), pcm));
    }
    for (name, secs, level) in [("cough-like burst", 0.25, 0.5), ("breath", 0.8, 0.05), ("long noise", 1.5, 0.2), ("loud burst", 0.1, 0.9)] {
        let n = (rate as f32 * secs) as usize;
        let pcm = (0..n).map(|i| noise() * level * (1.0 - i as f32 / n as f32)).collect();
        clips.push((name.into(), pcm));
    }
    // Key clicks: short decaying impulses.
    let mut clicks = vec![0.0f32; rate * 3 / 2];
    for k in 0..12 {
        let at = k * rate / 9;
        for i in 0..200 {
            clicks[at + i] = noise() * 0.6 * (1.0 - i as f32 / 200.0);
        }
    }
    clips.push(("typing".into(), clicks));
    let hum: Vec<f32> = (0..rate * 3 / 2).map(|i| (i as f32 * 120.0 * std::f32::consts::TAU / rate as f32).sin() * 0.2).collect();
    clips.push(("120 Hz hum".into(), hum));
    let chord: Vec<f32> = (0..rate * 3 / 2)
        .map(|i| {
            let t = i as f32 / rate as f32;
            [261.6f32, 329.6, 392.0].iter().map(|f| (t * f * std::f32::consts::TAU).sin()).sum::<f32>() * 0.08
        })
        .collect();
    clips.push(("music chord".into(), chord));

    let current = super::stt::prompt_for("en", &cfg.wake_phrase);
    let prompts = [("current", current.clone()), ("none", String::new()), ("phrase only", "Custard fish.".to_string())];
    for (label, prompt) in &prompts {
        let mut hits = Vec::new();
        for (name, pcm) in &clips {
            // As the early check sees it: the preroll and up to 1.5 s.
            let mut seg = vec![0.0f32; PREROLL / 2];
            seg.extend(pcm.iter().take(EARLY_CHECK));
            let heard = stt.transcribe_wake_prompted(&seg, prompt).unwrap_or_default();
            if wake::match_wake_after(&heard, &cfg.wake_phrase, wake::Lead::Fillers, "en").is_some() {
                hits.push(format!("{name} -> {heard:?}"));
            }
            if std::env::var_os("FSC_PROBE_ALL").is_some() {
                eprintln!("  [{label}] {name}: {heard:?}");
            }
        }
        eprintln!("prompt {label} ({prompt:?}): {} of {} clips heard as the wake phrase", hits.len(), clips.len());
        for h in &hits {
            eprintln!("    {h}");
        }
    }
}

#[test]
fn a_dropped_spot_keeps_what_was_heard() {
    let phrase = "fishsticks and custard";
    let mut det = WakeDetector::default();
    det.start(vec![0.0; EARLY_CHECK], EARLY_CHECK, wake::Lead::Fillers);
    det.check = Check::Waiting;
    let job = |det: &WakeDetector, done: bool, text: &str| {
        let rx = Later::ready(Heard { text: text.to_string(), ..Heard::default() });
        Job { generation: det.generation, done, lead: wake::Lead::Fillers, heard: det.heard, len: EARLY_CHECK, level: Level::default(), since: Instant::now(), ended: None, rx, got: None, _wanted: Wanted::default() }
    };
    let early = job(&det, false, "Fish sticks and custard");
    det.jobs.push_back(early);
    assert!(det.poll(phrase, "en").is_none());
    assert!(det.take_news().spotted);
    let full = job(&det, true, "Fish, I said, sticks to the pan and the custard went everywhere today");
    det.jobs.push_back(full);
    assert!(det.poll(phrase, "en").is_none());
    assert!(det.take_news().dropped);
    assert_eq!(det.spot_heard, "Fish sticks and custard");
    assert!(det.drop_heard.starts_with("Fish, I said"));
}

#[test]
fn a_spot_the_whole_transcript_lost_stands_when_heard_again() {
    // 2026-12-11: the early look heard "Fishsticks And Custard.", the whole
    // segment's transcript only the question after it.
    let phrase = "fishsticks and custard";
    let mut det = WakeDetector::default();
    det.start(vec![0.0; EARLY_CHECK], EARLY_CHECK, wake::Lead::Fillers);
    det.check = Check::Waiting;
    let job = |det: &WakeDetector, done: bool, heard: Heard| {
        let rx = Later::ready(heard);
        Job { generation: det.generation, done, lead: wake::Lead::Fillers, heard: det.heard, len: EARLY_CHECK, level: Level::default(), since: Instant::now(), ended: None, rx, got: None, _wanted: Wanted::default() }
    };
    let early = job(&det, false, Heard { text: "Fishsticks And Custard.".into(), ..Heard::default() });
    det.jobs.push_back(early);
    assert!(det.poll(phrase, "en").is_none());
    assert!(det.take_news().spotted);
    assert_eq!(det.heard_head, (EARLY_CHECK, wake::Lead::Fillers));
    let question = "For gaming, is there any disadvantage to using Windows 10?";
    let full = job(
        &det,
        true,
        Heard { text: question.into(), main: Some(question.into()), confirmed: true, ..Heard::default() },
    );
    det.jobs.push_back(full);
    assert_eq!(det.poll(phrase, "en"), Some(("Fishsticks And Custard.".into(), question.into())));
    assert!(!det.take_news().dropped);
}

#[test]
fn a_spot_over_other_speech_opens_the_popup_only_when_heard_again() {
    // 2026-12-11: "Hi, I'm Fishsticks And Custard." in a look carrying on
    // from other speech; the whole segment was something else.
    let phrase = "fishsticks and custard";
    let lead = wake::Lead::Any(OVERLAP_LEADING_WORDS);
    let job = |det: &WakeDetector, done: bool, heard: Heard| {
        let rx = Later::ready(heard);
        Job { generation: det.generation, done, lead: det.lead, heard: det.heard, len: OVERLAP + RECHECK, level: Level::default(), since: Instant::now(), ended: None, rx, got: None, _wanted: Wanted::default() }
    };
    let echo = "Hi, I'm Fishsticks And Custard.";
    for confirmed in [false, true] {
        let mut det = WakeDetector::default();
        det.start(vec![0.0; OVERLAP + RECHECK], OVERLAP + RECHECK, lead);
        det.check = Check::Waiting;
        det.jobs.push_back(job(&det, false, Heard { text: echo.into(), confirmed, ..Heard::default() }));
        assert!(det.poll(phrase, "en").is_none());
        assert_eq!(det.take_news().spotted, confirmed);
        assert!(det.heard, "the finished segment still gets the last word");
        let full = "We're still looking at the GRR and the KICK program.";
        det.jobs.push_back(job(&det, true, Heard { text: full.into(), ..Heard::default() }));
        assert!(det.poll(phrase, "en").is_none());
        assert!(det.take_news().dropped);
    }
    // Not heard again, but the finished segment has it: woken all the same.
    let mut det = WakeDetector::default();
    det.start(vec![0.0; OVERLAP + RECHECK], OVERLAP + RECHECK, lead);
    det.check = Check::Waiting;
    det.jobs.push_back(job(&det, false, Heard { text: echo.into(), ..Heard::default() }));
    assert!(det.poll(phrase, "en").is_none());
    assert!(!det.take_news().spotted);
    let full = "and so on. Fishsticks and custard, what time is it?";
    det.jobs.push_back(job(&det, true, Heard { text: full.into(), ..Heard::default() }));
    assert_eq!(det.poll(phrase, "en").map(|(_, rest)| rest).as_deref(), Some("what time is it?"));
}

#[test]
fn first_words_cuts_long_text() {
    assert_eq!(first_words("Fish sticks and custard", 10), "Fish sticks and custard");
    assert_eq!(first_words("one two three four", 2), "one two…");
    assert_eq!(first_words("", 3), "");
}

#[test]
fn onset_needs_a_run_and_tolerates_dips() {
    let mut o = Onset::default();
    assert!(!o.step(0.9));
    assert!(!o.step(0.9));
    assert!(!o.step(0.4)); // between OFF and ON: neither counts nor resets
    assert!(o.step(0.9));
    assert!(o.step(0.4));
    assert!(!o.step(0.1)); // below OFF resets
    assert!(!o.step(0.9));
    o.reset();
    assert!(!o.step(0.9));
}

/// A reply is spoken without a pause while whisper listens for the wake
/// phrase beside it, as on a PC with speakers. For a slow PC, run it with
/// `FSC_TEST_MODEL=small-q8_0` on two processors (`taskset -c 12,13`)
/// with busy loops on both. Nothing is heard: the speaker is a pretend one.
#[test]
#[ignore]
fn reply_without_pauses() {
    let cfg = test_cfg();
    let voice = cfg.voice();
    let tts = Tts::load(test_env(), &voice, 1.0).unwrap();
    eprintln!("{:.1} times as fast as it's said", tts.speed());
    let stt = Arc::new(load_stt(&cfg));
    for listening in [false, true] {
        let tts = Tts::load(test_env(), &voice, 1.0).unwrap();
        let player = Player::silent(tts.sample_rate());
        let said = report::say_reply(&cfg, Voice::start(tts).unwrap(), stt.clone(), player, listening);
        eprintln!("listening {listening}: {said:.2?}");
        assert!(said.finished && said.started.is_some());
        assert_eq!(said.waits.0, 0);
    }
}

/// It loads in the background: what's to be said meanwhile waits for it
/// without holding anything else up, and the UI isn't left waiting if it
/// never comes.
#[test]
fn speech_waits_for_the_voice() {
    let (tx, events) = mpsc::channel();
    let mut e = Engine::new(VoiceConfig::default(), move |ev| {
        let _ = tx.send(ev);
    });
    let (go, gone) = mpsc::channel::<()>();
    let slow = move || {
        let _ = gone.recv();
        Err(anyhow::anyhow!("no such voice"))
    };
    e.voice_loading = Some(Later::spawn("test", slow).unwrap());
    e.starting = true;
    e.queue_speech("Hello.".into());
    e.take_voice();
    assert!(e.voice_loading.is_some() && e.starting && e.unsaid == ["Hello."]);
    assert!(events.try_recv().is_err());
    // Stopped, it isn't said later.
    e.command(Cmd::Hold(true));
    assert!(e.held_since.is_some());
    e.stop_speaking();
    assert!(e.unsaid.is_empty() && e.held_since.is_none());
    e.queue_speech("Hello again.".into());
    go.send(()).unwrap();
    while e.voice_loading.is_some() {
        e.take_voice();
        std::thread::yield_now();
    }
    assert!(e.tts.is_none() && !e.starting && e.unsaid.is_empty());
    assert!(matches!(events.try_recv(), Ok(AudioEvent::Voice { ok: false, .. })));
    assert!(matches!(events.try_recv(), Ok(AudioEvent::SpeakingDone)));
    assert!(events.try_recv().is_err());
}

/// This PC's speed is timed with nothing else going on: not the voice, whether
/// it's loading or speaking.
#[test]
fn nothing_is_said_while_the_pc_is_analyzed() {
    let (tx, events) = mpsc::channel();
    let mut e = Engine::new(VoiceConfig::default(), move |ev| {
        let _ = tx.send(ev);
    });
    let (go, gone) = mpsc::channel::<()>();
    let slow = move || {
        let _ = gone.recv();
        Err(anyhow::anyhow!("no such voice"))
    };
    e.voice_loading = Some(Later::spawn("test", slow).unwrap());
    e.command(Cmd::Analyze);
    e.step_analyze();
    assert!(e.being_analyzed() && e.analyzing.is_none(), "it waits for the voice");
    go.send(()).unwrap();
    while e.voice_loading.is_some() {
        e.take_voice();
        std::thread::yield_now();
    }
    assert!(matches!(events.try_recv(), Ok(AudioEvent::Voice { ok: false, .. })));
    e.queue_speech("Hello.".into());
    assert!(e.unsaid == ["Hello."] && events.try_recv().is_err());
    (e.analyze_next, e.analyzing) = (false, Some(Later::ready(Err(anyhow::anyhow!("no models")))));
    e.take_analysis();
    assert!(!e.being_analyzed() && e.unsaid.is_empty());
    assert!(matches!(events.try_recv(), Ok(AudioEvent::Analyzed(None))));
    assert!(matches!(events.try_recv(), Ok(AudioEvent::SpeakingDone)));
}

#[test]
fn own_voice_covers_every_mention() {
    let mut e = Engine::new(VoiceConfig::default(), |_| {});
    let now = Instant::now();
    assert!(!e.own_voice());
    // Made ahead, to be said in a while: not our voice yet.
    e.said_phrase = vec![now + Duration::from_secs(10)];
    assert!(!e.own_voice());
    // One being said now, and that one after it.
    e.said_phrase.insert(0, now);
    assert!(e.own_voice());
}

#[test]
fn a_paused_reply_carries_on() {
    let mut e = Engine::new(VoiceConfig::default(), |_| {});
    let paused = |e: &mut Engine<_>, spotted: bool, ago: Duration| {
        e.speaking = Some(Speaking::new(Player::silent(MIC_RATE)));
        let player = &e.speaking.as_ref().unwrap().player;
        player.enqueue(&vec![0.1; MIC_RATE as usize]);
        player.pause(true);
        (e.spotted, e.paused) = (spotted, Instant::now().checked_sub(ago));
    };
    let goes_on = |e: &Engine<_>| {
        std::thread::sleep(Duration::from_millis(60));
        e.speaking.as_ref().unwrap().player.queued_secs() < 1.0
    };
    // The wake word is muted before it's settled.
    paused(&mut e, true, Duration::ZERO);
    e.command(Cmd::WakeEnabled(false));
    assert!(goes_on(&e) && e.paused.is_none());
    // It was heard, and the UI is about to stop the reply.
    paused(&mut e, false, Duration::ZERO);
    e.step_watch();
    assert!(!goes_on(&e));
    // It never did.
    paused(&mut e, false, PAUSED_MAX * 2);
    e.step_watch();
    assert!(goes_on(&e));
    // Stopped: the next reply is heard.
    paused(&mut e, false, Duration::ZERO);
    e.stop_speaking();
    e.speaking.as_ref().unwrap().player.enqueue(&vec![0.1; MIC_RATE as usize]);
    assert!(goes_on(&e));
}

#[test]
fn a_pause_moves_when_the_phrase_is_said() {
    let mut e = Engine::new(VoiceConfig::default(), |_| {});
    let pause = |e: &mut Engine<_>, ago: u64| {
        e.speaking = Some(Speaking::new(Player::silent(MIC_RATE)));
        let from = Instant::now().checked_sub(Duration::from_secs(ago));
        (e.paused, e.paused_from) = (from, from);
        // It was to be said 5 s into the pause.
        e.said_phrase = vec![from.unwrap() + Duration::from_secs(5)];
    };
    // Held for a minute, then carried on: it comes in 5 s.
    pause(&mut e, 60);
    e.resume();
    let left = e.said_phrase[0].saturating_duration_since(Instant::now()).as_secs_f32();
    assert!((left - 5.0).abs() < 0.5, "{left}");
    // Stopped instead: it was never said, so a wake phrase now is the user's.
    pause(&mut e, 10);
    e.stop_speaking();
    assert!(!e.own_voice() && e.said_phrase.is_empty());
}

#[test]
fn a_speaker_nobody_uses_is_let_go() {
    let mut e = Engine::new(VoiceConfig::default(), |_| {});
    // Opened after the wake phrase, and then nothing was said.
    e.speaking = Some(Speaking::new(Player::silent(MIC_RATE)));
    e.step_speak();
    assert!(e.speaking.as_ref().unwrap().idle_since.is_some());
    // In a conversation it stays.
    e.conversation = true;
    e.speaking.as_mut().unwrap().idle_since = Instant::now().checked_sub(Duration::from_secs(9));
    e.step_speak();
    assert!(e.speaking.is_some());
    e.conversation = false;
    e.step_speak();
    assert!(e.speaking.is_none());
}

#[test]
fn a_reply_ends_when_the_speaker_is_gone() {
    let (tx, events) = mpsc::channel();
    let mut e = Engine::new(VoiceConfig::default(), move |ev| {
        let _ = tx.send(ev);
    });
    for (ago, ends) in [(SPEAKER_GONE_MAX / 2, false), (SPEAKER_GONE_MAX * 2, true)] {
        let mut s = Speaking::new(Player::silent(MIC_RATE));
        s.player.lose(ago);
        s.queue.push_back("Hello.".into());
        e.speaking = Some(s);
        e.step_speak();
        assert_eq!(e.speaking.is_none(), ends);
        assert_eq!(events.try_iter().filter(|e| matches!(e, AudioEvent::SpeakingDone)).count(), ends as usize);
    }
}

#[test]
fn a_reply_waits_for_the_user_not_for_silence() {
    let (tx, events) = mpsc::channel();
    let mut e = Engine::new(VoiceConfig::default(), move |ev| {
        let _ = tx.send(ev);
    });
    e.conversation = true;
    let listen = |e: &mut Engine<_>, follow_up: bool, working: bool| {
        e.held = None;
        e.begin_listening(Mic::heard(&[0.0; 16]), follow_up, Vec::new(), true, false);
        e.listening.as_mut().unwrap().working = working;
        let mut s = Speaking::new(Player::silent(MIC_RATE));
        s.queue.push_back("Here it is.".into());
        e.speaking = Some(s);
    };
    let gave_way = || events.try_iter().any(|e| matches!(e, AudioEvent::GaveWay));
    // Nobody is speaking: the mic goes back to listening for an interruption.
    listen(&mut e, true, true);
    assert!(!e.wait_for_user());
    assert!(gave_way() && e.listening.is_none() && e.held.is_some());
    // The user is: it waits, and a moment more once they're done.
    listen(&mut e, true, true);
    e.listening.as_mut().unwrap().speech_start = Some(0);
    assert!(e.wait_for_user());
    assert!(!gave_way() && e.listening.is_some());
    e.listening = None;
    e.speak_after = Some(Instant::now());
    assert!(e.wait_for_user());
    e.speak_after = Instant::now().checked_sub(AFTER_USER * 2);
    assert!(!e.wait_for_user());
    // They pressed the talk key to speak.
    listen(&mut e, false, false);
    assert!(e.wait_for_user());
    listen(&mut e, true, true);
    e.command(Cmd::Listen { follow_up: false, dictate: false, working: false });
    let l = e.listening.as_ref().unwrap();
    assert!(l.anyone && !l.follow_up && !l.working);
    assert!(e.speaking.as_ref().unwrap().more(), "the reply that waits is kept");
    // Nor for long, if they then say nothing.
    listen(&mut e, true, false);
    e.command(Cmd::Listen { follow_up: false, dictate: false, working: false });
    assert!(!e.listening.as_ref().unwrap().follow_up && e.wait_for_user());
    // One that came just as it was to listen is kept too.
    listen(&mut e, true, true);
    e.listening = None;
    e.command(Cmd::Listen { follow_up: true, dictate: false, working: true });
    assert!(e.speaking.as_ref().unwrap().more());
    // What's being said already isn't cut off by it.
    listen(&mut e, true, true);
    e.listening.as_mut().unwrap().speech_start = Some(0);
    e.speaking.as_mut().unwrap().active = true;
    assert!(!e.wait_for_user() && e.listening.is_some());
}

#[test]
fn listening_along_doesnt_hang_up() {
    let mut e = Engine::new(VoiceConfig::default(), |_| {});
    e.conversation = true;
    let long_ago = Instant::now().checked_sub(Duration::from_secs(600));
    e.begin_listening(Mic::heard(&[]), true, Vec::new(), true, false);
    let l = e.listening.as_mut().unwrap();
    (l.working, l.live) = (true, long_ago);
    // The agent is done: the wait for a follow-up starts now.
    e.command(Cmd::Listen { follow_up: true, dictate: false, working: false });
    let l = e.listening.as_ref().unwrap();
    assert!(!l.working && l.live.unwrap().elapsed() < Duration::from_secs(5));
    // Asked again, it isn't put off.
    e.listening.as_mut().unwrap().live = long_ago;
    e.command(Cmd::Listen { follow_up: true, dictate: false, working: false });
    assert_eq!(e.listening.as_ref().unwrap().live, long_ago);
}

/// What a mic heard: `ours` chunks (1.0) over our speech, `guard` (2.0) as
/// it may be heard still, then `next`; each how much like speech it was.
fn tail(ours: &[f32], guard: &[f32], next: &[f32]) -> Tail {
    let mut t = Tail::default();
    ours.iter().for_each(|p| t.hear(true, true, *p, &[1.0; CHUNK]));
    guard.iter().for_each(|p| t.hear(false, true, *p, &[2.0; CHUNK]));
    next.iter().for_each(|p| t.hear(false, false, *p, &[3.0; CHUNK]));
    t
}

/// How many chunks of those are the user's (`Tail::voice`).
fn theirs(t: &Tail) -> (usize, usize) {
    let (voice, over) = t.voice();
    let of = |v: f32| voice.iter().filter(|x| **x == v).count() / CHUNK;
    assert_eq!(of(1.0), over / CHUNK);
    (of(1.0), of(2.0))
}

#[test]
fn a_voice_over_the_end_of_our_speech_is_kept_from_its_start() {
    let (on, off) = (0.9, 0.1);
    let kept = |guard: &[f32], next: &[f32]| theirs(&tail(&[off; 20], guard, next)).1;
    // They began as our speech ended, and went on: from just before that.
    assert_eq!(kept(&[off, off, off, off, on, on, on, on], &[on, on, on, on]), 5);
    // A short pause between words is part of it.
    assert_eq!(kept(&[off, off, on, on, off, off, on, on], &[on, on, off, on]), 7);
    // Our own voice dying away, then nothing, or the user later on.
    assert_eq!(kept(&[on, on, on, on, on, off, off, off], &[off, off, off, off]), 0);
    assert_eq!(kept(&[on, on, on, on, off, off, off, off], &[on, on, on, on]), 0);
    assert_eq!(kept(&[on; 8], &[on, off, off, off]), 0);
    // Asked for very soon: the voice had gone on through the guard.
    assert_eq!(kept(&[off, off, on, on, on, on, on, on], &[on, on]), 7);
    assert_eq!(kept(&[off, off, off, off, off, off, off, on], &[on, on]), 0);
    // Nothing known of what came next.
    assert_eq!(kept(&[on; 8], &[]), 0);
    assert_eq!(kept(&[], &[on; 5]), 0);
}

#[test]
fn a_voice_over_a_short_phrase_of_ours_is_kept_whole() {
    let (on, off) = (0.9, 0.1);
    // A voice all through and on: ours is in there too, which is said.
    assert_eq!(theirs(&tail(&[on; 20], &[on; 8], &[on; 5])), (20, 8));
    // They began after it.
    assert_eq!(theirs(&tail(&[on; 20], &[off, off, off, off, on, on, on, on], &[on; 5])), (0, 5));
    // It was only ours.
    assert_eq!(theirs(&tail(&[on; 20], &[on, on, on, off, off, off, off, off], &[off; 5])), (0, 0));
    // A long reply isn't kept, only what came once it was due to end.
    assert_eq!(theirs(&tail(&[on; FLOOR_CHUNKS * 3], &[on; 8], &[on; 5])), (0, 8));
    // The next phrase starts over.
    let mut t = tail(&[on; 20], &[on; 8], &[on; 5]);
    t.hear(true, true, on, &[1.0; CHUNK]);
    assert_eq!((t.audio.len(), t.probs.len(), t.next.len(), t.ours), (CHUNK, 1, 0, 1));
}

#[test]
fn what_was_over_our_speech_is_soon_forgotten() {
    let mut e = Engine::new(VoiceConfig::default(), |_| {});
    e.begin_listening(Mic::heard(&[]), true, Vec::new(), true, false);
    let l = e.listening.as_mut().unwrap();
    l.ours = Some(("Let me check.".into(), 1000));
    l.unsure = Some(vec!["Let me check.".into()]);
    assert_eq!(l.over_ours(400), Some(("Let me check.", 1000)));
    // They began after it: "Let me know…" is all theirs.
    assert_eq!(l.over_ours(1000), None);
    // It wasn't the user: nor is it over what they say next.
    l.start_over(Gate::new(0.0, near::Voice::default()));
    assert!(l.over_ours(400).is_none() && l.unsure.is_none());
}

#[test]
fn a_nod_to_our_last_word_isnt_a_question() {
    let only = |text: &str, last: &str| only_over(text, &["You have two meetings today.".into(), last.into()], "en");
    let last = "Both of them are online.";
    assert!(only("Mm-hm.", last) && only("Yeah, okay.", last) && only("them are online", last));
    assert!(!only("Yeah, what about Friday?", last) && !only("No, I meant Friday.", last) && !only("Stop.", last));
    // Unless we asked something.
    assert!(!only("Yeah.", "Shall I move one of them?"));
}

#[test]
fn a_follow_up_starts_with_what_was_said_over_our_last_word() {
    let mut e = Engine::new(VoiceConfig::default(), |_| {});
    e.conversation = true;
    let over = |e: &mut Engine<_>, gap: usize| {
        let mut held = Held::new(Mic::heard(&[]));
        held.spoke = true;
        held.after_speech.extend([9.0; CHUNK]);
        e.held = Some(held);
        let mut s = Speaking::new(Player::silent(MIC_RATE));
        s.active = true;
        e.speaking = Some(s);
        let mut audio = vec![1.0; 4 * CHUNK]; // ours, before them
        audio.extend([2.0; 6 * CHUNK]);
        e.barge.over = Some(Over {
            since: Instant::now(),
            audio,
            pre: 4 * CHUNK,
            talked: 6 * CHUNK,
            gap,
            level: Level::default(),
            cut: None,
            check: None,
            short: false,
        });
        e.step_speak();
        assert!(!e.speaking.as_ref().unwrap().active && e.barge.over.is_none());
        let mut early = Early::default();
        assert!(e.take_mic(Some(&mut early)).is_some());
        assert_eq!((early.over, early.unsure), (0, early.audio.len() > CHUNK));
        early.audio
    };
    // All they said, once, and next to nothing of ours.
    let early = over(&mut e, 0);
    assert_eq!(early.len(), 7 * CHUNK);
    assert_eq!(early.iter().filter(|x| **x == 2.0).count(), 6 * CHUNK);
    // Between two words just then, it's no different.
    assert_eq!(over(&mut e, BARGE_ENDED / 2).len(), 7 * CHUNK);
    // They'd stopped before we did.
    assert_eq!(over(&mut e, BARGE_ENDED), [9.0; CHUNK]);
}

#[test]
fn our_own_words_are_left_out_of_what_was_said_over_them() {
    let without = |text, ours| without_ours(text, ours, "en");
    let ours = "Let me check.";
    assert_eq!(without("Let me check. What time is the next train?", ours), "What time is the next train?");
    assert_eq!(without("Me check, what time is it?", ours), "what time is it?");
    assert_eq!(without("What time is it? Let me check.", ours), "What time is it? Let me check.");
    assert_eq!(without("Check the mail, let me know.", ours), "the mail, let me know."); // the price of it
    assert_eq!(without("Let me check.", ours), "");
    assert_eq!(without("...", ours), "");
    assert_eq!(without_ours("Je vérifie. Quelle heure est-il ?", "Je vérifie.", "fr"), "Quelle heure est-il ?");
    assert_eq!(without_ours("我查一下。现在几点？", "我查一下。", "zh"), "现在几点？");
}
