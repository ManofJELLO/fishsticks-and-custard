//! Long-term memory across Claude sessions.
//!
//! Sessions are rotated (after idle time, on `fsc new`, on quit) so context
//! doesn't grow forever. Before a session ends, Claude is asked, in that
//! session, to update a short list of durable facts about the user. The list
//! lives in `<home>/memory.md`, a plain file the user can read or edit, and
//! is appended to the system prompt of every new session. `fsc forget`
//! deletes it.
//!
//! The folder it's in is `Config::memory_dir`: the assistant's home, or a
//! folder of the user's choosing (`[agent] memory_path`) that a sync
//! service may share between computers. Hence `merge_conflicts`.

use std::path::{Path, PathBuf};

pub const MAX_FACTS: usize = 40;
const NONE: &str = "NONE";
const HEADER: &str = "# Memory\n\n<!-- Facts Custard Fish remembers between sessions. \
Edit freely; `fsc forget` deletes this file. -->\n\n";

pub fn path(home: &Path) -> PathBuf {
    home.join("memory.md")
}

/// The remembered facts as bullet lines ("- ..."), or empty.
pub fn load(home: &Path) -> Vec<String> {
    std::fs::read_to_string(path(home)).map(|s| bullets(&s)).unwrap_or_default()
}

pub fn forget(home: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path(home)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The hidden end-of-session request. `beside`: what else was said during
/// the session, that it doesn't know of ("" for nothing).
pub fn update_prompt(current: &[String], beside: &str) -> String {
    let current = if current.is_empty() { "(empty)".to_string() } else { current.join("\n") };
    let beside = match beside.trim() {
        "" => String::new(),
        said => format!("This was said as part of this session too, while you were busy with something else:\n\n{said}\n\n"),
    };
    format!(
        "[Internal maintenance request from the Custard Fish app, not from the user. \
Do not use any tools, and do not mention this request later.]\n\n\
Update your long-term memory about the user so future conversations don't make them repeat themselves.\n\n\
Current memory:\n{current}\n\n{beside}\
From this session, add durable facts worth remembering: the user's preferences, location, people and pets, \
devices and setup, ongoing projects or plans, and anything they asked you to remember. Merge with the current \
memory, removing duplicates and anything now outdated or contradicted. Leave out one-off questions and their \
answers, small talk, and sensitive details (passwords, keys, financial or health information) unless the user \
explicitly asked you to remember them. Don't copy things already stated in your instructions (such as the \
desktop setup); only what you learned from the user.\n\n\
Reply with only the complete updated memory as a Markdown bullet list, one fact per bullet, at most {MAX_FACTS} \
bullets. If there is nothing worth remembering at all, reply with exactly: {NONE}"
    )
}

/// Validate Claude's reply. `Some(facts)` to store (possibly empty: nothing
/// to remember), `None` if the reply isn't usable and the old memory should
/// be kept.
pub fn parse_reply(reply: &str, current: &[String]) -> Option<Vec<String>> {
    let trimmed = reply.trim();
    let facts = bullets(trimmed);
    if facts.is_empty() {
        // "NONE", "NONE.", "None - nothing new": nothing to add. That must
        // never wipe what we already had.
        let first = trimmed.split(|c: char| !c.is_alphanumeric()).next().unwrap_or_default();
        return first.eq_ignore_ascii_case(NONE).then(|| current.to_vec());
    }
    Some(facts.into_iter().take(MAX_FACTS).collect())
}

pub fn save(home: &Path, facts: &[String]) -> std::io::Result<()> {
    if facts.is_empty() {
        return forget(home);
    }
    crate::paths::replace_file(&path(home), &format!("{HEADER}{}\n", facts.join("\n")))
}

/// The system prompt: the persona, how memory works, and what's remembered.
/// `saves`: memory is on, so this session's facts are saved when it ends.
pub fn session_prompt(persona: &str, facts: &[String], saves: bool) -> String {
    let mut out = persona.trim_end().to_string();
    if saves {
        out.push_str(
            "\n\n## Memory\n\n\
The app saves what's worth remembering from this conversation when it ends, on its own. \
When the user asks you to remember something, just confirm it in a few words. \
Don't write memory files or use tools for it.",
        );
    }
    if !facts.is_empty() {
        out.push_str(&format!(
            "\n\n## What you remember about the user\n\n\
From earlier conversations. Use it naturally; don't recite it unless asked.\n\n{}",
            facts.join("\n")
        ));
    }
    out.push('\n');
    out
}

/// `facts` with `more` added after them (those not already there). It may be
/// more than `MAX_FACTS`: which to drop, and which are near-duplicates, is for
/// the next memory update to say, not for the order they're in.
pub fn union(facts: &[String], more: &[String]) -> Vec<String> {
    let mut out = facts.to_vec();
    for f in more {
        if !out.contains(f) {
            out.push(f.clone());
        }
    }
    out
}

/// Fold copies a sync service made of `memory.md` when two computers changed
/// it at once (Dropbox's "memory (conflicted copy …).md", Syncthing's
/// "memory.sync-conflict-….md", iCloud's "memory 2.md", OneDrive's
/// "memory-PC.md") back into it, and delete them. Only files that start with
/// our header count. Returns the copies merged.
pub fn merge_conflicts(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Ok(Vec::new()) };
    let mut copies: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            name != "memory.md"
                && name.starts_with("memory")
                && name.ends_with(".md")
                && std::fs::read_to_string(p).is_ok_and(|t| t.starts_with(HEADER.lines().next().unwrap_or_default()) && (t.contains(MARK) || t.contains(OLD_MARK)))
        })
        .collect();
    if copies.is_empty() {
        return Ok(copies);
    }
    copies.sort();
    let mut facts = load(dir);
    for copy in &copies {
        let theirs = std::fs::read_to_string(copy).map(|t| bullets(&t)).unwrap_or_default();
        facts = union(&facts, &theirs);
    }
    save(dir, &facts)?;
    for copy in &copies {
        std::fs::remove_file(copy)?;
    }
    Ok(copies)
}

/// Words in `HEADER` that mark a file as ours.
const MARK: &str = "Facts Custard Fish remembers";
/// The same up to 0.31.
const OLD_MARK: &str = "Facts Fishsticks & Custard remembers";

fn bullets(s: &str) -> Vec<String> {
    s.lines()
        .map(str::trim)
        .filter_map(|l| l.strip_prefix("- ").or_else(|| l.strip_prefix("* ")).or_else(|| l.strip_prefix("• ")))
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .map(|f| format!("- {f}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_update_covers_what_was_said_beside() {
        assert!(!update_prompt(&[], " ").contains("busy with something else"));
        let p = update_prompt(&["- likes tea".into()], "User: I'm allergic to nuts.\nYou: Noted.");
        assert!(p.find("- likes tea").unwrap() < p.find("allergic").unwrap() && p.contains("busy with something else"));
    }

    fn facts(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_bullets_and_ignores_chatter() {
        let reply = "Here you go:\n- Lives in Springfield\n* Prefers metric units\n\n• Has a cat named Rex\n";
        assert_eq!(
            parse_reply(reply, &[]).unwrap(),
            facts(&["- Lives in Springfield", "- Prefers metric units", "- Has a cat named Rex"])
        );
    }

    #[test]
    fn none_keeps_existing_memory() {
        let current = facts(&["- Likes jazz"]);
        assert_eq!(parse_reply("NONE", &current).unwrap(), current);
        assert_eq!(parse_reply(" none \n", &[]).unwrap(), Vec::<String>::new());
        assert_eq!(parse_reply("NONE.", &current).unwrap(), current);
        assert_eq!(parse_reply("None - nothing new this time.", &current).unwrap(), current);
    }

    #[test]
    fn unusable_reply_keeps_old() {
        assert_eq!(parse_reply("Sorry, I can't do that.", &facts(&["- x"])), None);
    }

    #[test]
    fn caps_fact_count() {
        let many: String = (0..100).map(|i| format!("- fact {i}\n")).collect();
        assert_eq!(parse_reply(&many, &[]).unwrap().len(), MAX_FACTS);
    }

    #[test]
    fn round_trip_file() {
        let dir = std::env::temp_dir().join(format!("fsc-mem-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = facts(&["- Lives in Springfield", "- Prefers metric units"]);
        save(&dir, &f).unwrap();
        assert_eq!(load(&dir), f);
        assert!(session_prompt("Persona.", &f, true).contains("- Prefers metric units"));
        forget(&dir).unwrap();
        assert!(load(&dir).is_empty());
        forget(&dir).unwrap(); // idempotent
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn union_keeps_order_and_every_fact() {
        let a = facts(&["- a", "- b"]);
        assert_eq!(union(&a, &facts(&["- b", "- c"])), facts(&["- a", "- b", "- c"]));
        let many: Vec<String> = (0..50).map(|i| format!("- {i}")).collect();
        assert_eq!(union(&a, &many).len(), 52);
        assert_eq!(union(&a, &many)[..2], a[..]);
    }

    #[test]
    fn sync_conflict_copies_are_merged() {
        let dir = std::env::temp_dir().join(format!("fsc-mem-conflict-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        save(&dir, &facts(&["- Has a cat", "- Lives in Leeds"])).unwrap();
        let copy = |name: &str, f: &[&str]| std::fs::write(dir.join(name), format!("{HEADER}{}\n", f.join("\n"))).unwrap();
        copy("memory (conflicted copy 2026-12-07).md", &["- Has a cat", "- Plays the cello"]);
        // By a computer with an older version, from before the new name.
        let old = format!("{}- Drinks tea\n", HEADER.replace(MARK, OLD_MARK));
        std::fs::write(dir.join("memory.sync-conflict-20261207-101010-ABCDEFG.md"), old).unwrap();
        // Not ours: kept as it is.
        std::fs::write(dir.join("memory notes.md"), "- my own notes\n").unwrap();
        let merged = merge_conflicts(&dir).unwrap();
        assert_eq!(merged.len(), 2);
        assert_eq!(load(&dir), facts(&["- Has a cat", "- Lives in Leeds", "- Plays the cello", "- Drinks tea"]));
        assert!(dir.join("memory notes.md").exists());
        assert!(!dir.join("memory (conflicted copy 2026-12-07).md").exists());
        assert!(merge_conflicts(&dir).unwrap().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
