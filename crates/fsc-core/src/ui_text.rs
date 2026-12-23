//! What the app shows (the tray menu, the popup, notifications) in the
//! language picked under Language (`voice.language`), so the screen speaks
//! the same language as the voice.
//!
//! The English text is the key: `tr("Mute wake word")`. Each other language
//! has a file, `ui/<code>.toml`, mapping those keys to its own text; a key
//! it lacks shows in English. A `{name}` in a key is filled in by `fill`,
//! and a translation keeps the same names (in any order).
//!
//! Command-line replies (`fsc status`, `fsc voice` …) stay in English: they
//! are read by scripts as well as people.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::lang::{self, LANGUAGES};

/// The files, by language code. English has none: its text is the key.
pub const FILES: &[(&str, &str)] = &[
    ("de", include_str!("../ui/de.toml")),
    ("fr", include_str!("../ui/fr.toml")),
    ("es", include_str!("../ui/es.toml")),
    ("it", include_str!("../ui/it.toml")),
    ("pt", include_str!("../ui/pt.toml")),
    ("nl", include_str!("../ui/nl.toml")),
    ("pl", include_str!("../ui/pl.toml")),
    ("sv", include_str!("../ui/sv.toml")),
    ("da", include_str!("../ui/da.toml")),
    ("no", include_str!("../ui/no.toml")),
    ("fi", include_str!("../ui/fi.toml")),
    ("cs", include_str!("../ui/cs.toml")),
    ("ru", include_str!("../ui/ru.toml")),
    ("uk", include_str!("../ui/uk.toml")),
    ("tr", include_str!("../ui/tr.toml")),
    ("hu", include_str!("../ui/hu.toml")),
    ("ro", include_str!("../ui/ro.toml")),
    ("zh", include_str!("../ui/zh.toml")),
    ("ko", include_str!("../ui/ko.toml")),
    ("hi", include_str!("../ui/hi.toml")),
    ("vi", include_str!("../ui/vi.toml")),
    ("id", include_str!("../ui/id.toml")),
];

/// The language shown, as an index into `LANGUAGES` (0 is English).
static CURRENT: AtomicUsize = AtomicUsize::new(0);

/// Each file read, in `LANGUAGES` order (English's empty).
fn tables() -> &'static [HashMap<String, String>] {
    static TABLES: OnceLock<Vec<HashMap<String, String>>> = OnceLock::new();
    TABLES.get_or_init(|| {
        LANGUAGES
            .iter()
            .map(|l| match FILES.iter().find(|(code, _)| *code == l.code) {
                Some((code, text)) => parse(text).unwrap_or_else(|e| {
                    eprintln!("fsc: ui/{code}.toml: {e}");
                    HashMap::new()
                }),
                None => HashMap::new(),
            })
            .collect()
    })
}

/// A file's keys and texts.
pub fn parse(text: &str) -> Result<HashMap<String, String>, String> {
    toml::from_str(text).map_err(|e| e.to_string())
}

/// Show `code`'s language from now on; one that isn't listed shows English.
pub fn set_language(code: &str) {
    let at = LANGUAGES.iter().position(|l| l.code == code).unwrap_or(0);
    CURRENT.store(at, Ordering::Relaxed);
}

/// The language shown.
pub fn language() -> &'static lang::Language {
    &LANGUAGES[CURRENT.load(Ordering::Relaxed).min(LANGUAGES.len() - 1)]
}

/// `key` in the language shown.
pub fn tr(key: &str) -> &str {
    tr_index(CURRENT.load(Ordering::Relaxed), key)
}

/// `key` in `code`'s language.
pub fn tr_in<'a>(code: &str, key: &'a str) -> &'a str {
    tr_index(LANGUAGES.iter().position(|l| l.code == code).unwrap_or(0), key)
}

fn tr_index(at: usize, key: &str) -> &str {
    match tables().get(at).and_then(|t| t.get(key)) {
        Some(text) => text,
        None => key,
    }
}

/// `key` in the language shown, with each `{name}` replaced by its value.
pub fn fill(key: &str, values: &[(&str, &str)]) -> String {
    let mut out = tr(key).to_string();
    for (name, value) in values {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}

/// `s` in capitals, as the shown language writes them (Turkish dots its I).
pub fn upper(s: &str) -> String {
    if language().code == "tr" { s.replace('i', "İ").to_uppercase() } else { s.to_uppercase() }
}

/// `s` in small letters, as the shown language writes them.
pub fn lower(s: &str) -> String {
    if language().code == "tr" { s.replace('I', "ı").replace('İ', "i").to_lowercase() } else { s.to_lowercase() }
}

/// The `{name}`s in `s`, sorted.
pub fn placeholders(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else { break };
        let name = &after[..close];
        if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            out.push(name);
        }
        rest = &after[close + 1..];
    }
    out.sort_unstable();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_but_english_has_a_file_that_reads() {
        for l in LANGUAGES.iter().filter(|l| !l.is_english()) {
            let (_, text) = FILES.iter().find(|(c, _)| *c == l.code).unwrap_or_else(|| panic!("no ui/{}.toml", l.code));
            let table = parse(text).unwrap_or_else(|e| panic!("ui/{}.toml: {e}", l.code));
            for (key, value) in &table {
                assert!(!value.trim().is_empty(), "ui/{}.toml: {key:?} is empty", l.code);
                assert_eq!(placeholders(key), placeholders(value), "ui/{}.toml: {key:?} -> {value:?}", l.code);
            }
        }
        assert_eq!(FILES.len(), LANGUAGES.len() - 1);
    }

    #[test]
    fn a_missing_key_shows_in_english_and_fill_puts_values_in() {
        assert_eq!(tr_in("de", "no such key {v}"), "no such key {v}");
        assert_eq!(tr_in("de", "Quit"), "Beenden");
        assert_eq!(tr_in("en", "Quit"), "Quit");
        // The shown language is English unless set, and tests share it.
        assert_eq!(fill("Update to {v}…", &[("v", "9.0.0")]), "Update to 9.0.0…");
    }

    #[test]
    fn placeholders_are_names_in_braces() {
        assert_eq!(placeholders("{v} is out: {pct}% {}"), vec!["pct", "v"]);
        assert_eq!(placeholders("no braces"), Vec::<&str>::new());
    }
}
