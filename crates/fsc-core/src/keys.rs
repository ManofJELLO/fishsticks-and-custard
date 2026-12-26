//! Key combinations as people write them ("alt+shift+a"): the `[keys]`
//! settings, for `fsc setup-keys` and the settings window.

/// One combination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keys {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub logo: bool,
    /// Lower case: "a", "1", "space", "f5".
    pub key: String,
}

/// Keys that may follow the modifiers, besides letters, digits and F1-F24.
const NAMED_KEYS: [&str; 12] =
    ["space", "return", "tab", "escape", "slash", "backslash", "period", "comma", "semicolon", "minus", "equal", "grave"];

impl Keys {
    /// "alt+shift+a", "Super+Space", "<Alt><Shift>a", "Mod1+Shift+a",
    /// "ALT + SHIFT + A". `None` if it isn't one we can write for every
    /// desktop.
    pub fn parse(text: &str) -> Option<Keys> {
        let text = text.trim();
        let mut parts: Vec<String> = Vec::new();
        // GNOME's <Alt><Shift>a.
        let mut rest = text;
        while let Some(stripped) = rest.strip_prefix('<') {
            let end = stripped.find('>')?;
            parts.push(stripped[..end].to_string());
            rest = &stripped[end + 1..];
        }
        parts.extend(rest.split('+').map(|p| p.trim().to_string()));
        let key = parts.pop()?.to_ascii_lowercase();
        let mut keys = Keys { ctrl: false, alt: false, shift: false, logo: false, key };
        for m in parts {
            match m.to_ascii_lowercase().as_str() {
                "ctrl" | "control" | "primary" => keys.ctrl = true,
                "alt" | "option" | "opt" | "mod1" => keys.alt = true,
                "shift" => keys.shift = true,
                "super" | "meta" | "logo" | "win" | "cmd" | "command" | "mod4" | "mod" => keys.logo = true,
                _ => return None,
            }
        }
        let k = keys.key.as_str();
        let single = k.len() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric());
        let fkey = k.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=24).contains(&n));
        (single || fkey || NAMED_KEYS.contains(&k)).then_some(keys)
    }

    /// A key that types something, or moves around, in any app: no ctrl, alt
    /// or super with it, and not an F key.
    pub fn is_typing(&self) -> bool {
        !(self.ctrl || self.alt || self.logo || self.key.starts_with('f') && self.key.len() > 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combinations_read_however_they_are_written() {
        let a = Keys::parse("alt+shift+a").unwrap();
        for same in ["ALT + SHIFT + A", "<Alt><Shift>a", "option+shift+a", "Mod1+Shift+a"] {
            assert_eq!(Keys::parse(same), Some(a.clone()), "{same}");
        }
        for not in ["", "alt+", "hyper+a", "alt+left button", "alt"] {
            assert_eq!(Keys::parse(not), None, "{not}");
        }
        assert!(Keys::parse("a").unwrap().is_typing() && Keys::parse("shift+a").unwrap().is_typing());
        assert!(!a.is_typing() && !Keys::parse("f5").unwrap().is_typing());
    }
}
