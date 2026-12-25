//! The performance report people can send from the tray menu ("Send
//! performance report…"): what kind of PC it is, how long each step takes on it
//! and what goes wrong (`timings.rs`). These fields and nothing else: no log
//! lines, no device names, nothing said, and nothing that ties one report to
//! another. The popup shows all of it before
//! it goes. The service that takes it is in `server/reports`, and refuses a
//! field it doesn't know: change both together.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, bail};
use serde::de::{MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

use crate::timings::{Problem, Seen, Step};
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cores: Option<u32>,
    pub threads: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_gb: Option<u32>,
    /// What FSC itself is using.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fsc_memory_mb: Option<u32>,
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
    /// The wake phrase's own, if it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wake_model: Option<String>,
    /// "medium", "high": not which voice, which would say the language.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice_quality: Option<String>,
    /// How many times as fast as it's said the voice makes speech.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice_speed: Option<f32>,
    /// What kind: "USB", "Bluetooth", "built-in"...
    pub microphone: String,
    pub speaker: String,
    /// Over the last week (`timings::DAYS`), with this version and models.
    pub steps: Vec<Timed>,
    pub problems: Vec<Went>,
}

/// One step: how often, and how long the middle one, the slowest tenth and
/// the longest took.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timed {
    pub what: String,
    pub times: u32,
    pub middle_ms: u32,
    pub slowest_tenth_ms: u32,
    pub longest_ms: u32,
}

/// Something that went wrong, and how often.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Went {
    pub what: String,
    pub times: u32,
}

/// One kind of wait in the log, for `fsc report`: how often, the middle one,
/// the longest.
#[derive(Debug, Clone, PartialEq)]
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
    /// This PC, and what's known of how quick FSC is on it.
    pub fn new(here: &Here, seen: Option<&Seen>) -> Self {
        let mut r = Self::of(here, seen);
        r.system = match system::windows_build() {
            Some(build) => short(&format!("{}, build {build}", system::describe())),
            None => short(system::describe()),
        };
        r.processor = short(&system::processor());
        r.cores = system::cores();
        r.threads = std::thread::available_parallelism().map_or(0, |n| n.get() as u32);
        r.memory_gb = system::memory_gb();
        r.fsc_memory_mb = system::own_memory_mb();
        r
    }

    fn of(here: &Here, seen: Option<&Seen>) -> Self {
        let hearing = seen.and_then(|s| s.hearing.as_ref()).filter(|h| !h.model.is_empty());
        let voice = seen.and_then(|s| s.voice.as_ref());
        // In the order they happen in, and only the names there are.
        let steps = Step::ALL.iter().filter_map(|step| {
            let t = seen?.all.steps.get(step.name()).filter(|t| t.times > 0)?;
            Some(Timed { what: step.name().into(), times: t.times, middle_ms: t.at(0.5), slowest_tenth_ms: t.at(0.9), longest_ms: t.longest_ms })
        });
        let problems = Problem::ALL.iter().filter_map(|p| Some(Went { what: p.name().into(), times: *seen?.all.problems.get(p.name())? }));
        Report {
            format: 1,
            version: here.version.into(),
            system: String::new(),
            processor: String::new(),
            cores: None,
            threads: 0,
            memory_gb: None,
            fsc_memory_mb: None,
            hearing_on: hearing.map(|h| if h.cpu_code.is_some() { "CPU" } else { "GPU" }.into()),
            gpu: hearing.and_then(|h| h.gpu.as_deref()).map(short),
            gpu_problem: hearing.and_then(|h| h.gpu_problem).map(Into::into),
            cpu_code: hearing.and_then(|h| h.cpu_code.as_deref()).map(short),
            hearing_model: hearing.map(|h| model(&h.model)),
            wake_model: hearing.and_then(|h| h.wake_model.as_deref()).map(model),
            voice_quality: voice.map(|(name, _)| voice_quality(name).into()),
            voice_speed: voice.map(|(_, speed)| tenths(*speed)).filter(|s| s.is_finite()),
            microphone: short(here.microphone),
            speaker: short(here.speaker),
            steps: steps.collect(),
            problems: problems.collect(),
        }
    }

    /// What's sent.
    pub fn json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

const DAY: u32 = 24 * 60 * 60;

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
        let unit = [("_ms", " ms"), ("_mb", " MB"), ("_gb", " GB")].into_iter().find_map(|(end, unit)| Some((k.strip_suffix(end)?, unit)));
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
    /// A step's: "reply voice ×2: 1217 / 1394 / 1394 ms".
    fn step(v: &Node) -> Option<String> {
        let Node::Fields(o) = v else { return None };
        let [(a, what), (b, times), (c, middle), (d, slow), (e, longest)] = &o[..] else { return None };
        let same = [a, b, c, d, e].into_iter().eq(["what", "times", "middle_ms", "slowest_tenth_ms", "longest_ms"]);
        same.then(|| format!("{} ×{}: {} / {} / {} ms", plain(what), plain(times), plain(middle), plain(slow), plain(longest)))
    }
    let Ok(Node::Fields(fields)) = serde_json::from_str(json) else { return json.to_string() };
    let mut lines = Vec::new();
    for (k, v) in &fields {
        match v {
            Node::List(items) => {
                if items.first().is_some_and(|i| step(i).is_some()) {
                    lines.push("each step ×times: middle / slowest tenth / longest".into());
                }
                lines.extend(items.iter().map(|i| step(i).unwrap_or_else(|| plain(i))));
            }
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
    use crate::timings::{Hearing, Tallies};
    use serde_json::Value;

    /// What the service's own test takes.
    const EXAMPLE: &str = include_str!("../../../server/reports/example.json");

    fn here() -> Here<'static> {
        Here { version: "0.30.0", microphone: "USB", speaker: "built-in" }
    }

    fn seen() -> Seen {
        let hearing = Hearing {
            gpu: Some("Intel(R) UHD Graphics 600".into()),
            gpu_problem: Some("too slow"),
            cpu_code: Some("SSE4.2".into()),
            model: "ggml-base-q8_0.bin".into(),
            wake_model: Some("anns-own.bin".into()),
        };
        Seen { hearing: Some(hearing), voice: Some(("en_GB-alan-medium".into(), 2.14)), all: Tallies::default() }
    }

    #[test]
    fn from_what_was_seen() {
        let mut s = seen();
        let tally = serde_json::json!({ "times": 3, "longest_ms": 90, "marks": { "24": 3 } });
        for step in [Step::PopupKey, Step::Ready] {
            s.all.steps.insert(step.name().into(), serde_json::from_value(tally.clone()).unwrap());
        }
        s.all.problems.insert(Problem::MicStopped.name().into(), 2);
        // The file could have been changed: only the names there are, are sent.
        s.all.steps.insert("secret".into(), serde_json::from_value(tally).unwrap());
        s.all.problems.insert("secret".into(), 1);
        let r = Report::of(&here(), Some(&s));
        assert_eq!((r.hearing_on.as_deref(), r.gpu_problem.as_deref()), (Some("CPU"), Some("too slow")));
        // A model of the user's own can be called anything.
        assert_eq!((r.hearing_model.as_deref(), r.wake_model.as_deref()), (Some("ggml-base-q8_0.bin"), Some("other")));
        assert_eq!((r.voice_quality.as_deref(), r.voice_speed), (Some("medium"), Some(2.1)));
        assert_eq!(r.steps.iter().map(|t| &*t.what).collect::<Vec<_>>(), ["start: ready", "popup on screen (key)"]);
        assert_eq!((r.steps[0].times, r.steps[0].middle_ms, r.steps[0].longest_ms), (3, 63, 90));
        assert_eq!(r.problems, [Went { what: "microphone stopped".into(), times: 2 }]);
        assert!(!r.json().contains("secret") && !r.json().contains("ann") && !r.json().contains("alan"));
        // Where whisper runs, when it didn't load.
        s.hearing = Some(Hearing::default());
        let r = Report::of(&here(), Some(&s));
        assert!(r.hearing_on.is_none() && r.hearing_model.is_none());
        // Before anything's known.
        let r = Report::of(&here(), None);
        assert!(r.steps.is_empty() && r.hearing_on.is_none());
    }

    #[test]
    fn the_service_knows_every_field() {
        let example: Report = serde_json::from_str(EXAMPLE).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&example.json()).unwrap().as_object().unwrap().len(), serde_json::from_str::<Value>(EXAMPLE).unwrap().as_object().unwrap().len());
        // Every field is in the example, so the service's test has them all.
        let mut full = Report::new(&here(), Some(&seen()));
        (full.memory_gb, full.cores, full.fsc_memory_mb) = (Some(1), Some(1), Some(1));
        let keys = |v: &str| serde_json::from_str::<Value>(v).unwrap().as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        assert_eq!(keys(&full.json()), keys(EXAMPLE));
        // And every name.
        assert!(example.steps.iter().map(|t| &*t.what).eq(Step::ALL.iter().map(|s| s.name())));
        assert!(example.problems.iter().map(|p| &*p.what).eq(Problem::ALL.iter().map(|p| p.name())));
    }

    #[test]
    fn everything_sent_is_shown() {
        let shown = shown(EXAMPLE);
        assert!(shown.contains("processor: Intel(R) Celeron(R) N4020 CPU @ 1.10GHz\n"), "{shown}");
        assert!(shown.contains("\nfsc memory: 900 MB\n"), "{shown}");
        assert!(shown.contains("\nstart: ready ×3: 34000 / 41000 / 41250 ms\n"), "{shown}");
        assert!(shown.contains("\nmicrophone stopped: times 2\n"), "{shown}");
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
