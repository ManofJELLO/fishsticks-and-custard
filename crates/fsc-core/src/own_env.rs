//! Environment variables fscd sets for its own toolkit (Qt's platform and
//! logging rules), or that its launcher set for it (the Nix package's
//! wrapper: Qt's plugin and QML paths, ALSA's plugins). The programs it
//! starts (the agent, the settings app, an editor, notify-send) get the
//! environment as it was before, so a Qt app opened from the tray looks,
//! logs and loads its plugins as it would anywhere else.

use std::borrow::Cow;
use std::ffi::{OsStr, OsString};
use std::sync::Mutex;

/// Each variable fscd (or its launcher) set, with the value it had before
/// (`None`: unset).
static SAVED: Mutex<Vec<(Cow<'static, str>, Option<OsString>)>> = Mutex::new(Vec::new());

/// Names the launcher changed, space-separated; each one's earlier value is
/// in `FSC_BEFORE_<name>`, absent if it was unset.
const LAUNCHER_LIST: &str = "FSC_SAVED_VARS";

/// Set `name` for fscd itself, remembering what it was for child programs.
///
/// # Safety
/// As for `std::env::set_var`: no other thread may be reading or writing
/// the environment, so call it before any threads start.
pub unsafe fn set(name: &'static str, value: impl AsRef<OsStr>) {
    let before = std::env::var_os(name);
    let mut saved = SAVED.lock().unwrap_or_else(|e| e.into_inner());
    if !saved.iter().any(|(n, _)| *n == name) {
        saved.push((Cow::Borrowed(name), before));
    }
    // SAFETY: the caller's promise.
    unsafe { std::env::set_var(name, value) };
}

/// Take over what the launcher noted (see `LAUNCHER_LIST`), so the programs
/// fscd starts get those variables as they were before it, too. The notes
/// themselves are removed. Nothing to do when fscd wasn't started that way.
///
/// # Safety
/// As for `set`: call it before any threads start.
pub unsafe fn adopt_launcher_notes() {
    let Some(names) = std::env::var_os(LAUNCHER_LIST) else { return };
    let notes = launcher_notes(&names.to_string_lossy(), |k| std::env::var_os(k));
    // SAFETY (all below): the caller's promise.
    unsafe { std::env::remove_var(LAUNCHER_LIST) };
    let mut saved = SAVED.lock().unwrap_or_else(|e| e.into_inner());
    for (name, before) in notes {
        unsafe { std::env::remove_var(format!("FSC_BEFORE_{name}")) };
        if !saved.iter().any(|(n, _)| *n == name) {
            saved.push((Cow::Owned(name), before));
        }
    }
}

/// The launcher's notes: each listed name with its earlier value.
fn launcher_notes(names: &str, get: impl Fn(&str) -> Option<OsString>) -> Vec<(String, Option<OsString>)> {
    names.split_whitespace().map(|n| (n.to_string(), get(&format!("FSC_BEFORE_{n}")))).collect()
}

/// Give `cmd` the environment as it was before fscd's own changes. Call it
/// before setting any variables the child should have, since it overrides them.
pub fn restore(cmd: &mut std::process::Command) {
    let saved = SAVED.lock().unwrap_or_else(|e| e.into_inner());
    for (name, before) in saved.iter() {
        match before {
            Some(v) => cmd.env(name.as_ref(), v),
            None => cmd.env_remove(name.as_ref()),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A child sees each variable as it was, not as fscd set it. (The
    /// environment itself is left alone: other tests run alongside.)
    #[test]
    fn child_gets_the_old_value() {
        SAVED.lock().unwrap().extend([("FSC_TEST_UNSET".into(), None), ("FSC_TEST_SET".into(), Some("user's".into()))]);
        let mut cmd = std::process::Command::new("true");
        restore(&mut cmd);
        let mut got: Vec<_> = cmd.get_envs().filter(|(k, _)| k.to_string_lossy().starts_with("FSC_TEST_")).collect();
        got.sort();
        assert_eq!(
            got,
            vec![(OsStr::new("FSC_TEST_SET"), Some(OsStr::new("user's"))), (OsStr::new("FSC_TEST_UNSET"), None)]
        );
    }

    /// The launcher's list names each variable; a missing note means it was
    /// unset before.
    #[test]
    fn launcher_notes_read_back() {
        let get = |k: &str| (k == "FSC_BEFORE_QT_PLUGIN_PATH").then(|| OsString::from("/usr/lib/qt6/plugins"));
        assert_eq!(
            launcher_notes(" QT_PLUGIN_PATH  ALSA_PLUGIN_DIR ", get),
            vec![("QT_PLUGIN_PATH".to_string(), Some("/usr/lib/qt6/plugins".into())), ("ALSA_PLUGIN_DIR".to_string(), None)]
        );
        assert!(launcher_notes("", get).is_empty());
    }
}
