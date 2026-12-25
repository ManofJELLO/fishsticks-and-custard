//! The performance report people can send from the tray menu ("Send
//! performance report…"): what PC it is, and how quick FSC is on it. These
//! fields and nothing else: no log lines, no device names, nothing said, and
//! nothing that ties one report to another. The popup shows all of it before
//! it goes. The service that takes it is in `server/reports`, and refuses a
//! field it doesn't know: change both together.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, bail};
use serde::de::{MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

use crate::{model_hashes, paths, system};

const URL: &str = "https://fsc-reports.custardfish.workers.dev/v1/report";

/// How many can be sent in a day (UTC). The service has the same limit, for
/// anything that isn't this app.
pub const PER_DAY: u32 = 3;

/// The longest text in a field (the service takes 120 characters).
const LONGEST: usize = 100;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub format: u32,
    pub version: String,
    pub system: String,
    pub processor: String,
    pub threads: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_gb: Option<u32>,
    /// "GPU" or "CPU": where whisper runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hearing_on: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu: Option<String>,
    /// Why it isn't the GPU, in our own words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_problem: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_code: Option<String>,
    /// Its file's name, or "other" for one that isn't ours.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hearing_model: Option<String>,
    /// "medium", "high": not which voice, which would say the language.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice_quality: Option<String>,
    /// How many times as fast as it's said the voice makes speech.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice_speed: Option<f32>,
    /// What kind: "USB", "Bluetooth", "built-in"...
    pub microphone: String,
    pub speaker: String,
    pub start: Start,
    pub speech: Speech,
    pub waits: Vec<Wait>,
}

/// How long starting took.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Start {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice_s: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hearing_s: Option<f32>,
    /// From fscd starting until it could hear the wake phrase.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub listening_after_s: Option<u32>,
}

/// Replies read aloud, and those that paused because the voice wasn't made
/// in time.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Speech {
    pub replies: u32,
    pub with_pauses: u32,
    pub pauses: u32,
    pub in_all_s: f32,
}

/// One kind of wait: how often, the middle one, the longest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wait {
    pub what: String,
    pub times: u32,
    pub middle_ms: u32,
    pub longest_ms: u32,
}

/// What only the caller knows.
pub struct Here<'a> {
    pub version: &'a str,
    pub microphone: &'a str,
    pub speaker: &'a str,
}

impl Report {
    /// This PC, and what `log` (this run's) says of how quick it was.
    pub fn new(here: &Here, log: &str) -> Self {
        let mut r = Self::of(here, log);
        r.system = match system::windows_build() {
            Some(build) => short(&format!("{}, build {build}", system::describe())),
            None => short(system::describe()),
        };
        r.processor = short(&system::processor());
        r.threads = std::thread::available_parallelism().map_or(0, |n| n.get() as u32);
        r.memory_gb = system::memory_gb();
        r
    }

    fn of(here: &Here, log: &str) -> Self {
        let mut r = Report {
            format: 1,
            version: here.version.into(),
            system: String::new(),
            processor: String::new(),
            threads: 0,
            memory_gb: None,
            hearing_on: None,
            gpu: None,
            gpu_problem: None,
            cpu_code: None,
            hearing_model: None,
            voice_quality: None,
            voice_speed: None,
            microphone: short(here.microphone),
            speaker: short(here.speaker),
            start: Start::default(),
            speech: Speech::default(),
            waits: waits(log),
        };
        let mut started = None;
        for line in log.lines() {
            if let Some((time, said)) = line.split_once(' ')
                && said.starts_with("fscd ")
                && said.contains(" started ")
            {
                started = clock(time);
            }
            let Some((time, said)) = ours(line) else { continue };
            // What's said once at the start, before anything the user says.
            if r.hearing_on.is_none() {
                if let Some(gpu) = said.strip_prefix("speech recognition runs on the GPU: ") {
                    (r.hearing_on, r.gpu) = (Some("GPU".into()), Some(short(gpu)));
                } else if let Some(why) = said.strip_prefix("speech recognition runs on the CPU: ") {
                    let (gpu, problem) = no_gpu(why);
                    (r.hearing_on, r.gpu, r.gpu_problem) = (Some("CPU".into()), gpu, Some(problem.into()));
                }
            }
            if r.cpu_code.is_none()
                && let Some((code, _)) = said.strip_prefix("its CPU code uses ").and_then(|s| s.rsplit_once(", with "))
            {
                r.cpu_code = Some(short(code));
            }
            if r.start.hearing_s.is_none()
                && let Some(rest) = said.strip_prefix("whisper ready in ")
            {
                r.start.hearing_s = seconds(rest);
                r.hearing_model = rest.split_once(", with ").map(|(_, m)| model(m));
                r.start.listening_after_s = started.zip(clock(time)).map(|(from, to)| (to + DAY - from) % DAY);
            }
            if let Some((name, rest)) = said.strip_prefix("voice ").and_then(|v| v.split_once(" ready in ")) {
                // The first is the start's; the last is the voice in use.
                r.start.voice_s = r.start.voice_s.or_else(|| seconds(rest));
                r.voice_quality = Some(voice_quality(name).into());
                r.voice_speed = rest.split_once("it makes speech ").and_then(|(_, s)| s.split(' ').next()?.parse().ok()).filter(|s: &f32| s.is_finite());
            }
            if let Some(rest) = said.strip_prefix("finished speaking") {
                r.speech.replies += 1;
                if let Some((n, rest)) = rest.split_once("waited for the voice ").and_then(|(_, w)| w.split_once(" times, "))
                    && let (Ok(n), Some(s)) = (n.parse::<u32>(), seconds(rest))
                {
                    r.speech.with_pauses += 1;
                    r.speech.pauses = r.speech.pauses.saturating_add(n);
                    r.speech.in_all_s = tenths(r.speech.in_all_s + s);
                }
            }
        }
        r
    }

    /// What's sent.
    pub fn json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

const DAY: u32 = 24 * 60 * 60;

/// "09:00:12" as seconds into the day.
fn clock(time: &str) -> Option<u32> {
    let mut parts = time.split(':').map(|p| p.parse::<u32>().ok());
    let (h, m, s) = (parts.next()??, parts.next()??, parts.next()??);
    (h < 24 && m < 60 && s < 61 && parts.next().is_none()).then_some((h * 3600 + m * 60 + s) % DAY)
}

/// The seconds `s` begins with ("1.2s; and so on").
fn seconds(s: &str) -> Option<f32> {
    s.split_once('s')?.0.parse().ok().filter(|s: &f32| s.is_finite() && (0.0..=DAY as f32).contains(s))
}

fn tenths(s: f32) -> f32 {
    (s * 10.0).round() / 10.0
}

/// One line of plain text, not too long.
fn short(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).take(LONGEST).collect::<String>().trim().to_string()
}

/// The GPU, and why it isn't used, from the log's words for it. An error's
/// own words can have a file's path in them, so they're left out.
fn no_gpu(why: &str) -> (Option<String>, &'static str) {
    if let Some((gpu, _)) = why.split_once(" is too slow for it (").or_else(|| why.split_once(" was too slow for it (")) {
        return (Some(short(gpu)), "too slow");
    }
    if why.starts_with("voice.gpu is off") {
        (None, "turned off")
    } else if why.starts_with("no Vulkan GPU found") {
        (None, "none found")
    } else {
        (None, "didn't start")
    }
}

/// A model's file name if it's one FSC downloads; one of the user's own can
/// be called anything.
fn model(file: &str) -> String {
    if model_hashes::SHA256.iter().any(|(n, _)| *n == file) { file.into() } else { "other".into() }
}

fn voice_quality(voice: &str) -> &'static str {
    let last = voice.rsplit('-').next().unwrap_or_default();
    ["x_low", "low", "medium", "high"].into_iter().find(|q| *q == last).unwrap_or("other")
}

/// The time and the words of one of our own log lines ("09:00:01 fsc: ...").
pub fn ours(line: &str) -> Option<(&str, &str)> {
    let (time, said) = line.split_once(" fsc: ")?;
    let time = time.trim();
    (!time.contains(' ')).then_some((time, said))
}

/// What each kind of wait in the log came to. Plain numbers, with nothing
/// personal in them.
pub fn waits(log: &str) -> Vec<Wait> {
    // Each kind's name and how its lines start. The popup's are told apart
    // by what asked for it ("(key)").
    const KINDS: [(&str, &str); 6] = [
        ("popup on screen", "popup on screen after "),
        ("wake phrase spotted, into the speech", "wake phrase spotted "),
        ("mic live", "mic live after "),
        ("transcribing", "transcribed "),
        ("voice starting, once asked", "speaking after "),
        ("answered, from the end of the question", "answered after "),
    ];
    const POPUP_BY: [&str; 5] = ["key", "tray", "fsc command", "wake phrase", "signal"];
    let mut kinds: Vec<(String, Vec<f32>)> = Vec::new();
    for (_, said) in log.lines().filter_map(ours) {
        let Some((name, start)) = KINDS.iter().find(|(_, start)| said.starts_with(start)) else { continue };
        let rest = &said[start.len()..];
        // "transcribed 3.1s of audio in 0.52s": the second.
        let rest = if *name == "transcribing" { rest.split_once(" in ").map_or("", |(_, r)| r) } else { rest };
        let Some(secs) = seconds(rest) else { continue };
        let by = rest.split_once('(').and_then(|(_, b)| b.strip_suffix(')')).filter(|b| *name == "popup on screen" && POPUP_BY.contains(b));
        let name = by.map_or(name.to_string(), |b| format!("{name} ({b})"));
        match kinds.iter_mut().find(|(n, _)| *n == name) {
            Some((_, v)) => v.push(secs),
            None => kinds.push((name, vec![secs])),
        }
    }
    let ms = |s: f32| (s * 1000.0).round() as u32;
    kinds
        .into_iter()
        .map(|(what, mut v)| {
            v.sort_by(f32::total_cmp);
            let n = v.len();
            let middle = if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 };
            Wait { what, times: n as u32, middle_ms: ms(middle), longest_ms: ms(v[n - 1]) }
        })
        .collect()
}

/// What's sent, a line for each thing in it, in the order it's sent. Made
/// from the JSON itself, so nothing can be sent that isn't shown.
pub fn shown(json: &str) -> String {
    // "middle_ms", 70 -> "middle", "70 ms".
    fn named(k: &str, v: &Node) -> (String, String) {
        let unit = [("_ms", " ms"), ("_s", " s"), ("_gb", " GB")].into_iter().find_map(|(end, unit)| Some((k.strip_suffix(end)?, unit)));
        let (name, unit) = unit.unwrap_or((k, ""));
        (name.replace('_', " "), plain(v) + unit)
    }
    fn plain(v: &Node) -> String {
        match v {
            Node::One(s) => s.clone(),
            Node::List(l) => l.iter().map(plain).collect::<Vec<_>>().join("; "),
            Node::Fields(o) => {
                let what = o.iter().find(|(k, _)| k == "what").map(|(_, v)| plain(v) + ": ").unwrap_or_default();
                let parts = o.iter().filter(|(k, _)| k != "what").map(|(k, v)| named(k, v)).map(|(k, v)| format!("{k} {v}"));
                what + &parts.collect::<Vec<_>>().join(", ")
            }
        }
    }
    let Ok(Node::Fields(fields)) = serde_json::from_str(json) else { return json.to_string() };
    let mut lines = Vec::new();
    for (k, v) in &fields {
        match v {
            Node::List(items) => lines.extend(items.iter().map(plain)),
            Node::Fields(o) if o.is_empty() => {}
            v => {
                let (k, v) = named(k, v);
                lines.push(format!("{k}: {v}"));
            }
        }
    }
    lines.join("\n")
}

/// JSON with its fields in the order they came (`Value` sorts them).
enum Node {
    One(String),
    List(Vec<Node>),
    Fields(Vec<(String, Node)>),
}

impl<'de> Deserialize<'de> for Node {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Any;
        impl<'de> Visitor<'de> for Any {
            type Value = Node;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("JSON")
            }
            fn visit_bool<E>(self, v: bool) -> Result<Node, E> {
                Ok(Node::One(v.to_string()))
            }
            fn visit_i64<E>(self, v: i64) -> Result<Node, E> {
                Ok(Node::One(v.to_string()))
            }
            fn visit_u64<E>(self, v: u64) -> Result<Node, E> {
                Ok(Node::One(v.to_string()))
            }
            fn visit_f64<E>(self, v: f64) -> Result<Node, E> {
                Ok(Node::One(v.to_string()))
            }
            fn visit_str<E>(self, v: &str) -> Result<Node, E> {
                Ok(Node::One(v.to_string()))
            }
            fn visit_unit<E>(self) -> Result<Node, E> {
                Ok(Node::One("none".into()))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Node, A::Error> {
                let mut all = Vec::new();
                while let Some(v) = a.next_element()? {
                    all.push(v);
                }
                Ok(Node::List(all))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Node, A::Error> {
                let mut all = Vec::new();
                while let Some(kv) = a.next_entry()? {
                    all.push(kv);
                }
                Ok(Node::Fields(all))
            }
        }
        d.deserialize_any(Any)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Sent,
    /// The service has had enough today: from this address, or in all.
    Limit,
}

/// Send `json` (`Report::json`). `FSC_REPORT_URL` sends it elsewhere, to try
/// the service on this computer.
pub fn send(json: &str) -> anyhow::Result<Outcome> {
    let url = std::env::var("FSC_REPORT_URL").unwrap_or_else(|_| URL.into());
    let resp = ureq::post(&url)
        // It names the program only.
        .header("User-Agent", "fishsticks-and-custard")
        .header("Content-Type", "application/json")
        .config()
        .timeout_global(Some(Duration::from_secs(20)))
        .http_status_as_error(false)
        .build()
        .send(json)
        .context("sending the report")?;
    match resp.status().as_u16() {
        200 | 204 => Ok(Outcome::Sent),
        429 => Ok(Outcome::Limit),
        other => bail!("the report service answered {other}"),
    }
}

/// How many were sent, and on which day: kept between starts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sent {
    /// Days since 1970, UTC as the service counts.
    day: u64,
    count: u32,
}

fn today() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() / DAY as u64
}

impl Sent {
    const FILE: &str = "reports-sent.json";

    pub fn read() -> Self {
        paths::state_dir().map(|d| Self::read_from(&d)).unwrap_or_default()
    }

    fn read_from(dir: &Path) -> Self {
        std::fs::read(dir.join(Self::FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// No more today.
    pub fn enough(&self) -> bool {
        self.enough_on(today())
    }

    fn enough_on(&self, day: u64) -> bool {
        self.day == day && self.count >= PER_DAY
    }

    /// One more went, or (`Outcome::Limit`) no more will today.
    pub fn note(&mut self, outcome: &Outcome) {
        self.note_on(today(), outcome);
        let written = paths::state_dir().context("no home folder").and_then(|d| Ok(self.write_to(&d)?));
        if let Err(e) = written {
            eprintln!("fsc: couldn't keep how many reports were sent today: {e:#}");
        }
    }

    fn note_on(&mut self, day: u64, outcome: &Outcome) {
        let before = if self.day == day { self.count } else { 0 };
        let count = if *outcome == Outcome::Limit { PER_DAY } else { before + 1 };
        *self = Self { day, count };
    }

    fn write_to(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        std::fs::write(dir.join(Self::FILE), serde_json::to_string(self)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    /// What the service's own test takes.
    const EXAMPLE: &str = include_str!("../../../server/reports/example.json");

    const LOG: &str = "\
23:59:50 fscd 0.30.0 started 2026-12-24 23:59:50 -08:00
23:59:50 system: Windows (x86_64)
23:59:59 fsc: voice en_GB-alan-medium ready in 9.5s; it makes speech 2.1 times as fast as it's said
00:00:20 fsc: speech recognition runs on the CPU: Intel(R) UHD Graphics 600 is too slow for it (4.2s)
00:00:20 fsc: its CPU code uses SSE3, SSSE3, with 2 threads
00:00:24 fsc: whisper ready in 21.5s, with ggml-base-q8_0.bin
00:01:00 fsc: popup on screen after 0.050s (key)
00:01:01 fsc: popup on screen after 0.090s (key)
00:01:02 fsc: popup on screen after 0.070s (key)
00:01:03 fsc: popup on screen after 0.400s (secret)
00:01:04 fsc: wake phrase heard: \"secret, speech recognition runs on the GPU: secret\"
00:01:05 fsc: transcribed 3.1s of audio in 0.52s: \"secret\"
00:01:06 fsc: finished speaking (output latency 20 ms)
00:01:07 fsc: finished speaking (output latency 20 ms; waited for the voice 3 times, 1.5s in all; echo -20 dB)
00:01:08 fsc: answered after 14.5s: Claude 4.0s, its tools 10.0s, fsc 0.5s; secret 10.0s
00:01:09 fsc: answered after 2.5s: Claude 2.0s, fsc 0.5s
";

    fn here() -> Here<'static> {
        Here { version: "0.30.0", microphone: "USB", speaker: "built-in" }
    }

    #[test]
    fn a_report_has_the_numbers_and_nothing_said() {
        let r = Report::of(&here(), LOG);
        assert_eq!(r.start, Start { voice_s: Some(9.5), hearing_s: Some(21.5), listening_after_s: Some(34) });
        assert_eq!(r.speech, Speech { replies: 2, with_pauses: 1, pauses: 3, in_all_s: 1.5 });
        assert_eq!((r.hearing_on.as_deref(), r.gpu.as_deref(), r.gpu_problem.as_deref()), (Some("CPU"), Some("Intel(R) UHD Graphics 600"), Some("too slow")));
        assert_eq!((r.cpu_code.as_deref(), r.hearing_model.as_deref()), (Some("SSE3, SSSE3"), Some("ggml-base-q8_0.bin")));
        assert_eq!((r.voice_quality.as_deref(), r.voice_speed), (Some("medium"), Some(2.1)));
        let wait = |what: &str, times, middle_ms, longest_ms| Wait { what: what.into(), times, middle_ms, longest_ms };
        assert_eq!(
            r.waits,
            [
                wait("popup on screen (key)", 3, 70, 90),
                wait("popup on screen", 1, 400, 400),
                wait("transcribing", 1, 520, 520),
                wait("answered, from the end of the question", 2, 8500, 14500),
            ]
        );
        assert!(!r.json().contains("secret") && !r.json().contains("alan"), "{}", r.json());
    }

    #[test]
    fn an_errors_own_words_stay_here() {
        let log = "09:00:01 fsc: speech recognition runs on the CPU: loading /home/ann/models/x: no memory (on Some GPU)\n\
                   09:00:02 fsc: whisper ready in 2.0s, with anns-own.bin\n\
                   09:00:03 fsc: voice ann ready in 1.0s; it makes speech 9.0 times as fast as it's said\n";
        let r = Report::of(&here(), log);
        assert_eq!((r.gpu, r.gpu_problem.as_deref(), r.hearing_model.as_deref()), (None, Some("didn't start"), Some("other")));
        assert_eq!(r.voice_quality.as_deref(), Some("other"));
        assert_eq!(r.start.listening_after_s, None);
    }

    #[test]
    fn the_voice_is_the_one_in_use_now() {
        let log = format!("{LOG}00:02:00 fsc: voice en_GB-cori-high ready in 3.0s; it makes speech 0.6 times as fast as it's said\n");
        let r = Report::of(&here(), &log);
        assert_eq!((r.voice_quality.as_deref(), r.voice_speed, r.start.voice_s), (Some("high"), Some(0.6), Some(9.5)));
    }

    #[test]
    fn the_service_knows_every_field() {
        let example: Report = serde_json::from_str(EXAMPLE).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&example.json()).unwrap().as_object().unwrap().len(), serde_json::from_str::<Value>(EXAMPLE).unwrap().as_object().unwrap().len());
        // Every field is in the example, so the service's test has them all.
        let mut full = Report::new(&here(), LOG);
        full.memory_gb = Some(1);
        let keys = |v: &str| serde_json::from_str::<Value>(v).unwrap().as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        assert_eq!(keys(&full.json()), keys(EXAMPLE));
    }

    #[test]
    fn everything_sent_is_shown() {
        let shown = shown(EXAMPLE);
        assert!(shown.contains("processor: Intel(R) Celeron(R) N4020 CPU @ 1.10GHz\n"), "{shown}");
        assert!(shown.contains("start: ") && shown.contains("listening after 34 s"), "{shown}");
        assert!(shown.ends_with("popup on screen (key): times 3, middle 70 ms, longest 90 ms\ntranscribing: times 1, middle 520 ms, longest 520 ms"), "{shown}");
        assert!(shown.starts_with("format: 1\nversion: 0.30.0\nsystem: "), "{shown}");
        fn leaves(v: &Value, out: &mut Vec<String>) {
            match v {
                Value::Object(o) => o.values().for_each(|v| leaves(v, out)),
                Value::Array(a) => a.iter().for_each(|v| leaves(v, out)),
                Value::String(s) => out.push(s.clone()),
                v => out.push(v.to_string()),
            }
        }
        let mut all = Vec::new();
        leaves(&serde_json::from_str(EXAMPLE).unwrap(), &mut all);
        assert!(all.iter().all(|v| shown.contains(v)), "{shown}");
    }

    /// Send this PC's to the real service, after a change to it
    /// (`--ignored --nocapture`). It counts towards the day's.
    #[test]
    #[ignore]
    fn send_one_from_here() {
        let log = std::fs::read(paths::state_dir().unwrap().join("fscd.log")).unwrap_or_default();
        let here = Here { version: env!("CARGO_PKG_VERSION"), microphone: "unknown", speaker: "unknown" };
        let json = Report::new(&here, &String::from_utf8_lossy(&log)).json();
        println!("{}\n{:?}", shown(&json), send(&json).unwrap());
    }

    #[test]
    fn a_few_a_day() {
        let mut s = Sent::default();
        for _ in 0..PER_DAY {
            assert!(!s.enough_on(20_000));
            s.note_on(20_000, &Outcome::Sent);
        }
        assert!(s.enough_on(20_000) && !s.enough_on(20_001));
        s.note_on(20_001, &Outcome::Sent);
        assert_eq!(s, Sent { day: 20_001, count: 1 });
        s.note_on(20_001, &Outcome::Limit);
        assert!(s.enough_on(20_001));
        let dir = std::env::temp_dir().join(format!("fsc-sent-test-{}", std::process::id()));
        s.write_to(&dir).unwrap();
        assert_eq!(Sent::read_from(&dir), s);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(Sent::read_from(&dir), Sent::default());
    }
}
