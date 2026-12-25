//! Every word the app shows has a translation in every language's file
//! (`fsc_core::ui_text`), and no file keeps words the app no longer shows.
//!
//! The keys are found in the source: the English string literal in each
//! `tr("…")`, `fill("…"`, `titled("…"` and QML `Backend.tr("…"`, plus the
//! names the menus show from lists (`dynamic`).

use std::collections::BTreeSet;
use std::path::Path;

use fsc_core::config::{AgentKind, Anchor, PaletteSource, SpeakMode, Style};
use fsc_core::ui_text;

/// Keys shown from a list rather than written out at the call.
fn dynamic() -> BTreeSet<String> {
    let mut keys: BTreeSet<String> = BTreeSet::new();
    keys.extend(fsc_core::Phase::ALL.iter().map(|p| p.label().to_string()));
    keys.extend(Anchor::ALL.iter().map(|a| a.name().to_string()));
    keys.extend(Style::ALL.iter().map(|s| s.name().to_string()));
    keys.extend(PaletteSource::ALL.iter().map(|s| s.name().to_string()));
    keys.extend(SpeakMode::ALL.iter().map(|s| s.name().to_string()));
    // Agents' own names are the same everywhere; only "Custom agent" is words.
    keys.insert(AgentKind::Acp.name().to_string());
    keys.extend(fsc_core::voices::VOICES.iter().filter(|v| !v.terms.is_empty()).map(|v| v.terms.to_string()));
    keys.insert("high quality".into());
    keys.insert(crate::controller::LEARN_TEXT.to_string());
    keys.extend(crate::controller::BUTTONS.iter().map(|(t, _)| t.to_string()));
    keys.extend(crate::controller::REPORT_BUTTONS.map(str::to_string));
    keys
}

/// The string literal starting at `s` (just after its opening quote), as
/// the program sees it.
fn literal(s: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '\'' => out.push('\''),
                // A line continuation: the newline (Windows' "\r\n" too, as git
                // checks files out there) and the next line's indent go.
                '\n' | '\r' => {
                    let rest = chars.as_str().trim_start();
                    chars = rest.chars();
                }
                other => panic!("unexpected escape \\{other}"),
            },
            c => out.push(c),
        }
    }
    None
}

fn keys_in(text: &str, out: &mut BTreeSet<String>) {
    for call in ["tr(", "fill(", "titled("] {
        let mut from = 0;
        while let Some(at) = text[from..].find(call) {
            let start = from + at;
            from = start + call.len();
            let before = text[..start].chars().next_back();
            if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                continue; // push_str("…") and the like
            }
            // The key may start on the next line.
            let Some(rest) = text[from..].trim_start().strip_prefix('"') else { continue };
            if let Some(key) = literal(rest) {
                out.insert(key);
            }
        }
    }
}

fn walk(dir: &Path, out: &mut BTreeSet<String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            walk(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs" || e == "qml") && path.file_name() != Some("ui_keys.rs".as_ref()) {
            keys_in(&std::fs::read_to_string(&path).unwrap(), out);
        }
    }
}

/// Every key the app shows.
pub fn all() -> BTreeSet<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut keys = dynamic();
    walk(&root.join("src"), &mut keys);
    walk(&root.join("qml"), &mut keys);
    keys
}

#[test]
fn every_language_has_every_word_and_no_more() {
    let keys = all();
    // `FSC_UI_KEYS=file cargo test`: the keys, one TOML line each, to start a file from.
    if let Ok(path) = std::env::var("FSC_UI_KEYS") {
        let lines: Vec<String> = keys.iter().map(|k| format!("{} = \"\"", toml_string(k))).collect();
        std::fs::write(path, lines.join("\n") + "\n").unwrap();
    }
    let mut problems = Vec::new();
    for (code, text) in ui_text::FILES {
        let table = ui_text::parse(text).unwrap();
        let have: BTreeSet<String> = table.keys().cloned().collect();
        for k in keys.difference(&have) {
            problems.push(format!("ui/{code}.toml lacks {k:?}"));
        }
        for k in have.difference(&keys) {
            problems.push(format!("ui/{code}.toml has {k:?}, which isn't shown"));
        }
    }
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
}

#[test]
fn the_status_word_fits_the_dot_font_or_stays_english() {
    use crate::draw::dotfont;
    let wide = 12; // letters the status line has room for beside the record dot
    for (code, _) in ui_text::FILES {
        // Chinese, Korean and Hindi have no 5x7 letters, and Vietnamese
        // stacks two marks on one: these show the English word, by design.
        let english = matches!(*code, "zh" | "ko" | "hi" | "vi");
        let words = fsc_core::Phase::ALL.map(|p| ui_text::tr_in(code, p.label()));
        assert_eq!(words.iter().all(|w| dotfont::draws(w)), !english, "{code}: {words:?}");
        if !english {
            for word in words {
                assert!(word.chars().count() <= wide, "{code}: {word:?} is too long for the status line");
            }
        }
    }
}

fn toml_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[test]
fn literals_read_as_the_program_sees_them() {
    let mut keys = BTreeSet::new();
    keys_in("x(tr(\"a \\\"b\\\"\")); s.push_str(\"no\"); fill(\"c \\\n      d {v}\", &[])", &mut keys);
    assert_eq!(keys.into_iter().collect::<Vec<_>>(), vec!["a \"b\"".to_string(), "c d {v}".to_string()]);
}

#[test]
fn a_literal_goes_on_over_a_line_end() {
    assert_eq!(literal("one \\\n    two\" rest").as_deref(), Some("one two"));
    assert_eq!(literal("one \\\r\n    two\" rest").as_deref(), Some("one two"));
}
