//! `fsc report`: run `fscd --report` (it has the speech code), show what it
//! finds, and keep it in a file with the timings from the last real use. For
//! comparing PCs, and for finding what's slow on one.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use anyhow::{Context, Result, bail};
use fsc_core::{ipc, paths};

/// How many of the log's timings are kept, the newest.
const FROM_LOG: usize = 40;

pub fn run() -> ExitCode {
    match make() {
        Ok((file, true)) => {
            println!("\nSaved in {}", file.display());
            println!("It has nothing you said in it. It does name your microphone and speaker, so look it over before you post it.");
            crate::show_file(&file)
        }
        Ok((file, false)) => {
            eprintln!("\nfsc: the test didn't finish; what it found is in {}", file.display());
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("fsc: {e:#}");
            ExitCode::FAILURE
        }
    }
}

/// The report's file, and whether the test got to its end.
fn make() -> Result<(PathBuf, bool)> {
    // Two would get in each other's way, and this measures how fast one is.
    if ipc::send(&ipc::Command::Status).is_ok() {
        bail!("quit the assistant first (its tray icon's Quit, or `fsc quit`), so the two don't slow each other down; start it again afterwards");
    }
    let dir = paths::state_dir().context("no home folder to save the report in")?;
    println!("This takes a minute or two, and speaks out loud for half a minute.\n");

    let fscd = fscd();
    let mut cmd = Command::new(&fscd);
    cmd.arg("--report").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().with_context(|| format!("running {}", fscd.display()))?;
    let (out, err) = (child.stdout.take().context("no output")?, child.stderr.take().context("no messages")?);
    // Read as it comes: a full pipe would hold fscd up.
    let messages = std::thread::spawn(move || {
        let mut all = Vec::new();
        let _ = BufReader::new(err).read_to_end(&mut all);
        String::from_utf8_lossy(&all).into_owned()
    });
    let mut found = String::new();
    for line in BufReader::new(out).split(b'\n').map_while(Result::ok) {
        let line = String::from_utf8_lossy(&line).trim_end().to_string();
        println!("{line}");
        found.push_str(&line);
        found.push('\n');
    }
    let ok = child.wait()?.success();
    let messages = messages.join().unwrap_or_default();
    if !ok {
        // Why: the last thing it said.
        eprintln!("{}", messages.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("fscd stopped without saying why"));
    }

    let now = jiff::ZonedDateTime::now();
    let mut text = format!("Fishsticks & Custard report, {}\n\n{found}\nWhat fscd said meanwhile:\n", now.strftime("%Y-%m-%d %H:%M"));
    messages.lines().filter(|l| ["fsc:", "fscd:", "whisper:"].iter().any(|p| l.starts_with(p))).for_each(|l| push_line(&mut text, l));
    let log = std::fs::read(dir.join("fscd.log")).unwrap_or_default();
    let log = String::from_utf8_lossy(&log);
    let summary = summary(&timings_all(&log));
    if !summary.is_empty() {
        text.push_str("\nHow quick it was, since it last started:\n");
        summary.iter().for_each(|l| push_line(&mut text, l));
    }
    let timings = timings(&log);
    if !timings.is_empty() {
        text.push_str("\nTimings from the last time it was used:\n");
        timings.iter().for_each(|l| push_line(&mut text, l));
    }
    let text = without_home(&text, paths::home().as_deref());
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(format!("report-{}.txt", now.strftime("%Y-%m-%d-%H%M%S")));
    std::fs::write(&file, if cfg!(windows) { text.replace('\n', "\r\n") } else { text }).with_context(|| format!("writing {}", file.display()))?;
    Ok((file, ok))
}

fn push_line(text: &mut String, line: &str) {
    text.push_str("  ");
    text.push_str(line);
    text.push('\n');
}

/// The fscd that came with this fsc: beside it (a link to fsc followed, as
/// Homebrew makes one), else the one on the PATH.
fn fscd() -> PathBuf {
    let name = format!("fscd{}", std::env::consts::EXE_SUFFIX);
    let exe = std::env::current_exe().ok();
    let real = exe.as_ref().and_then(|e| e.canonicalize().ok());
    exe.into_iter().chain(real).filter_map(|e| Some(e.parent()?.join(&name))).find(|p| p.is_file()).unwrap_or_else(|| name.into())
}

/// The log's lines about speed, the newest `FROM_LOG`. Only those known to
/// hold nothing that was said; one that does ("transcribed 3.1s of audio in
/// 0.52s: …") is cut before it, as is which tools an answer took.
fn timings(log: &str) -> Vec<String> {
    let mut lines = timings_all(log);
    lines.drain(..lines.len().saturating_sub(FROM_LOG));
    lines
}

/// All of the log's lines about speed (see `timings`).
fn timings_all(log: &str) -> Vec<String> {
    const KNOWN: [&str; 20] = [
        "ignoring a voice ",
        "ignored what a voice ",
        "that was ",
        "answered after ",
        "no answer in ",
        "speaking after ",
        "speaking (",
        "finished speaking",
        "voice ",
        "whisper ready",
        "speech recognition runs on ",
        "its CPU code ",
        "speech is heard by ",
        "using ",
        "begun in the pause",
        "audio output reopened",
        "output error",
        "mic live after ",
        "popup on screen after ",
        "wake phrase spotted ",
    ];
    let lines: Vec<String> = log
        .lines()
        .filter_map(|line| {
            let (time, said) = line.split_once(" fsc: ")?;
            let time = time.trim();
            if time.contains(' ') {
                return None;
            }
            if said.starts_with("transcribed ") {
                let (took, _) = said.split_once(':')?;
                return Some(format!("{time} {took}"));
            }
            // Which tools an answer took comes after a semicolon.
            let said = if said.starts_with("answered ") || said.starts_with("no answer ") { said.split(';').next()? } else { said };
            KNOWN.iter().any(|k| said.starts_with(k)).then(|| format!("{time} {said}"))
        })
        .collect();
    lines
}

/// What each kind of wait came to: how often, the middle one, the longest.
/// Plain numbers with nothing personal in them, as a report sent to us one
/// day would carry (sending isn't built: nothing leaves the PC).
fn summary(lines: &[String]) -> Vec<String> {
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
    let mut kinds: Vec<(String, Vec<f32>)> = Vec::new();
    for line in lines {
        let said = line.split_once(' ').map_or(line.as_str(), |(_, s)| s);
        let Some((name, start)) = KINDS.iter().find(|(_, start)| said.starts_with(start)) else { continue };
        let rest = &said[start.len()..];
        // "transcribed 3.1s of audio in 0.52s": the second.
        let rest = if *name == "transcribing" { rest.split_once(" in ").map_or("", |(_, r)| r) } else { rest };
        let Some((secs, after)) = rest.split_once('s') else { continue };
        let Ok(secs) = secs.parse::<f32>() else { continue };
        let by = after.trim().strip_prefix('(').and_then(|b| b.strip_suffix(')')).filter(|_| *name == "popup on screen");
        let name = by.map_or(name.to_string(), |b| format!("{name} ({b})"));
        match kinds.iter_mut().find(|(n, _)| *n == name) {
            Some((_, v)) => v.push(secs),
            None => kinds.push((name, vec![secs])),
        }
    }
    kinds
        .into_iter()
        .map(|(name, mut v)| {
            v.sort_by(f32::total_cmp);
            let n = v.len();
            let middle = if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 };
            let longest = v[n - 1];
            let times = if v.len() == 1 { "once".to_string() } else { format!("{} times", v.len()) };
            format!("{name}: {times}, middle {}, longest {}", secs(middle), secs(longest))
        })
        .collect()
}

/// Seconds, to the millisecond below one.
fn secs(s: f32) -> String {
    if s < 1.0 { format!("{:.0} ms", s * 1000.0) } else { format!("{s:.1} s") }
}

/// The home folder, which has the user's name in it, as "~".
fn without_home(text: &str, home: Option<&Path>) -> String {
    match home.and_then(Path::to_str).filter(|h| h.len() > 1) {
        Some(h) => text.replace(h, "~"),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timings_leave_out_what_was_said() {
        let log = "\
fscd 0.18.1 started 2026-12-16 09:00:00 -08:00
09:00:01 system: Windows (x86_64)
09:00:02 fsc: voice en_GB-alan-medium ready in 1.2s; it makes speech 9.1 times as fast as it's said
09:00:09 fsc: wake phrase heard: \"Fishsticks and custard, secret\"
09:00:10 fsc: transcribed 3.1s of audio in 0.52s: \"my secret: a question\"
09:00:11 fsc: not the wake phrase after all: heard \"secret\" at first, then \"secret\"
09:00:12 fsc: speaking after 0.31s (mic held: true, output latency 20 ms)
09:00:13 a line with fsc: transcribed secret
09:00:14 fsc: voice.wake_phrase: \"secret\" is short
09:00:20 fsc: finished speaking (output latency 20 ms)
09:00:30 fsc: answered after 14.5s: Claude 4.0s, its tools 10.0s, fsc 0.5s; secret 10.0s
";
        let got = timings(log);
        assert_eq!(
            got,
            [
                "09:00:02 voice en_GB-alan-medium ready in 1.2s; it makes speech 9.1 times as fast as it's said",
                "09:00:10 transcribed 3.1s of audio in 0.52s",
                "09:00:12 speaking after 0.31s (mic held: true, output latency 20 ms)",
                "09:00:20 finished speaking (output latency 20 ms)",
                "09:00:30 answered after 14.5s: Claude 4.0s, its tools 10.0s, fsc 0.5s",
            ]
        );
        assert_eq!(timings(&"1 fsc: finished speaking\n".repeat(100)).len(), FROM_LOG);
    }

    #[test]
    fn waits_are_summed_up_by_kind() {
        let log = "\
fscd 0.26.0 started 2026-12-22 09:00:00 -08:00
09:00:01 fsc: popup on screen after 0.050s (key)
09:00:02 fsc: popup on screen after 0.090s (key)
09:00:03 fsc: popup on screen after 0.070s (key)
09:00:04 fsc: popup on screen after 0.400s (wake phrase)
09:00:04 fsc: popup on screen after 0.020s
09:00:05 fsc: wake phrase spotted 1.2s into the speech
09:00:06 fsc: transcribed 3.1s of audio in 0.52s: \"secret\"
09:00:07 fsc: answered after 14.5s: Claude 4.0s, its tools 10.0s, fsc 0.5s; secret 10.0s
09:00:08 fsc: answered after 2.5s: Claude 2.0s, fsc 0.5s
";
        assert_eq!(
            summary(&timings_all(log)),
            [
                "popup on screen (key): 3 times, middle 70 ms, longest 90 ms",
                "popup on screen (wake phrase): once, middle 400 ms, longest 400 ms",
                "popup on screen: once, middle 20 ms, longest 20 ms",
                "wake phrase spotted, into the speech: once, middle 1.2 s, longest 1.2 s",
                "transcribing: once, middle 520 ms, longest 520 ms",
                "answered, from the end of the question: 2 times, middle 8.5 s, longest 14.5 s",
            ]
        );
    }

    #[test]
    fn home_folder_is_left_out() {
        assert_eq!(without_home("loading /home/ann/models/x", Some(Path::new("/home/ann"))), "loading ~/models/x");
        assert_eq!(without_home("a/b", Some(Path::new("/"))), "a/b");
    }
}
