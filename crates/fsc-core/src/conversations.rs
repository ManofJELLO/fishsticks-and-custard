//! Saved conversations (`[history] save`): each one a Markdown file, written
//! again after every reply, so a crash loses nothing. Only the newest
//! `[history] keep` are kept. They're in `dir`, which follows
//! `[agent] memory_path` (so they sync with the memory) unless
//! `[history] local` keeps them on this computer.
//!
//! The file is for people first: a title (the first question), a line saying
//! when, where and with which agent, then the questions and replies.
//! `read` takes it back apart for the popup's list of past conversations.

use std::path::{Path, PathBuf};

use crate::config::Config;

/// Marks a file as one of ours, in its first lines.
const MARK: &str = "<!-- Custard Fish conversation";
/// The same up to 0.31.
const OLD_MARK: &str = "<!-- Fishsticks & Custard conversation";

/// What follows the mark in `line`, if it's the line with it.
fn marked(line: &str) -> Option<&str> {
    line.strip_prefix(MARK).or_else(|| line.strip_prefix(OLD_MARK))
}
const YOU: &str = "**You:**";
const YOU_SPOKEN: &str = "**You (spoken):**";
/// Before each further line of a question.
const INDENT: &str = "    ";

/// Where saved conversations go.
pub fn dir(cfg: &Config) -> PathBuf {
    if cfg.agent.memory_path.as_ref().is_some_and(|p| !p.as_os_str().is_empty()) && !cfg.history.local {
        return cfg.memory_dir().join("conversations");
    }
    directories::BaseDirs::new()
        .map(|d| d.data_dir().join("fsc").join("conversations"))
        .unwrap_or_else(|| PathBuf::from(".fsc-conversations"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exchange {
    pub question: String,
    /// Asked aloud rather than typed.
    pub spoken: bool,
    /// The reply so far; may be empty.
    pub answer: String,
}

/// A conversation being recorded.
#[derive(Debug, Clone)]
pub struct Conversation {
    /// "2026-12-07 16:30:12", local time, when it started.
    pub started: String,
    pub computer: String,
    pub agent: String,
    pub exchanges: Vec<Exchange>,
}

impl Conversation {
    pub fn new(started: impl Into<String>, computer: impl Into<String>, agent: impl Into<String>) -> Self {
        Self { started: started.into(), computer: computer.into(), agent: agent.into(), exchanges: Vec::new() }
    }

    /// Its file's name: sorts by start time, and two computers sharing the
    /// folder never write the same one.
    pub fn file_name(&self) -> String {
        let when: String = self.started.chars().map(|c| if c == ':' { '.' } else { c }).collect();
        let computer: String = self
            .computer
            .chars()
            .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
            .collect();
        format!("{when} {computer}.md")
    }

    pub fn to_markdown(&self) -> String {
        let title = self.exchanges.first().map(|e| one_line(&e.question, 80)).unwrap_or_default();
        let mut out = format!("# {title}\n\n{MARK} · {} · {} · {} -->\n", self.started, self.computer, self.agent);
        for e in &self.exchanges {
            let who = if e.spoken { YOU_SPOKEN } else { YOU };
            // More lines of it are set in, to tell them from the reply.
            out.push_str(&format!("\n{who} {}\n", e.question.trim().replace('\n', &format!("\n{INDENT}"))));
            let answer = e.answer.trim();
            if !answer.is_empty() {
                out.push_str(&format!("\n{answer}\n"));
            }
        }
        out
    }
}

/// Write `conv` into `dir`, then delete all but the newest `keep` files.
pub fn save(dir: &Path, conv: &Conversation, keep: usize) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(conv.file_name());
    let tmp = dir.join(format!(".{}.tmp", conv.file_name()));
    std::fs::write(&tmp, conv.to_markdown())?;
    std::fs::rename(&tmp, &path)?;
    prune(dir, keep)
}

/// Delete all but the newest `keep` saved conversations (ours only).
pub fn prune(dir: &Path, keep: usize) -> std::io::Result<()> {
    let all = files(dir);
    for old in all.iter().skip(keep.max(1)) {
        std::fs::remove_file(old)?;
    }
    Ok(())
}

/// One saved conversation, for a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub path: PathBuf,
    pub title: String,
    pub started: String,
    pub computer: String,
    pub agent: String,
}

/// The saved conversations, newest first.
pub fn list(dir: &Path) -> Vec<Summary> {
    files(dir)
        .into_iter()
        .filter_map(|path| {
            let text = std::fs::read_to_string(&path).ok()?;
            let title = text.lines().next()?.strip_prefix("# ")?.trim().to_string();
            let meta = text.lines().find_map(marked)?.trim().trim_end_matches("-->").trim().trim_start_matches('·');
            let mut parts = meta.split(" · ").map(str::trim).filter(|p| !p.is_empty());
            let started = parts.next().unwrap_or_default().to_string();
            let computer = parts.next().unwrap_or_default().to_string();
            let agent = parts.next().unwrap_or_default().to_string();
            Some(Summary { path, title, started, computer, agent })
        })
        .collect()
}

/// A saved conversation's exchanges, from its file.
pub fn read(path: &Path) -> std::io::Result<Vec<Exchange>> {
    let text = std::fs::read_to_string(path)?;
    let mut out: Vec<Exchange> = Vec::new();
    // Until the empty line after it, a question goes on.
    let mut asking = false;
    for line in text.lines() {
        let asked = line.strip_prefix(YOU_SPOKEN).map(|q| (q, true)).or_else(|| line.strip_prefix(YOU).map(|q| (q, false)));
        match (asked, out.last_mut()) {
            (Some((q, spoken)), _) => {
                out.push(Exchange { question: q.trim().to_string(), spoken, answer: String::new() });
                asking = true;
            }
            (None, Some(e)) if asking && !line.is_empty() => {
                e.question.push('\n');
                e.question.push_str(line.strip_prefix(INDENT).unwrap_or(line));
            }
            (None, Some(e)) => {
                asking = false;
                e.answer.push_str(line);
                e.answer.push('\n');
            }
            (None, None) => {}
        }
    }
    for e in &mut out {
        e.answer = e.answer.trim().to_string();
    }
    Ok(out)
}

/// Our files in `dir`, newest first.
fn files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension().is_some_and(|e| e == "md")
                && !p.file_name().and_then(|n| n.to_str()).unwrap_or_default().starts_with('.')
                && std::fs::read_to_string(p).is_ok_and(|t| t.lines().take(4).any(|l| marked(l).is_some()))
        })
        .collect();
    // The name starts with the start time, so this is newest first.
    out.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
    out
}

/// `text` on one line, at most `max` characters, with "…" if cut.
fn one_line(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let mut cut: String = flat.chars().take(max - 1).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conv(started: &str, q: &str) -> Conversation {
        let mut c = Conversation::new(started, "arch desktop", "Claude");
        c.exchanges.push(Exchange { question: q.into(), spoken: false, answer: "Noon.\n\nIn Tokyo, 5 am.".into() });
        c.exchanges.push(Exchange { question: "and in Leeds?".into(), spoken: true, answer: String::new() });
        c
    }

    #[test]
    fn round_trip() {
        let dir = std::env::temp_dir().join(format!("fsc-conv-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let c = conv("2026-12-07 16:30:12", "What time is it?");
        assert_eq!(c.file_name(), "2026-12-07 16.30.12 arch-desktop.md");
        save(&dir, &c, 25).unwrap();
        let md = std::fs::read_to_string(dir.join(c.file_name())).unwrap();
        assert!(md.starts_with("# What time is it?\n\n<!-- Custard Fish conversation · 2026-12-07 16:30:12 · arch desktop · Claude -->\n"));
        assert_eq!(read(&dir.join(c.file_name())).unwrap(), c.exchanges);
        let l = list(&dir);
        assert_eq!(l.len(), 1);
        assert_eq!((l[0].title.as_str(), l[0].started.as_str(), l[0].computer.as_str(), l[0].agent.as_str()),
                   ("What time is it?", "2026-12-07 16:30:12", "arch desktop", "Claude"));
        // A question of several lines, one of them empty.
        let mut c = c;
        c.exchanges[0].question = "Fix this:\n\nfn main() {\n    x\n}".into();
        save(&dir, &c, 25).unwrap();
        assert_eq!(read(&dir.join(c.file_name())).unwrap(), c.exchanges);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn keeps_the_newest_and_leaves_other_files() {
        let dir = std::env::temp_dir().join(format!("fsc-conv-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("notes.md"), "# mine\n").unwrap();
        for day in 1..=5 {
            save(&dir, &conv(&format!("2026-12-0{day} 09:00:00"), &format!("day {day}")), 3).unwrap();
        }
        let titles: Vec<String> = list(&dir).into_iter().map(|s| s.title).collect();
        assert_eq!(titles, ["day 5", "day 4", "day 3"]);
        assert!(dir.join("notes.md").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn long_first_questions_make_short_titles() {
        let c = conv("2026-12-07 16:30:12", &"word ".repeat(40));
        let title = c.to_markdown().lines().next().unwrap().to_string();
        assert!(title.chars().count() <= 82 && title.ends_with('…'));
    }
}
