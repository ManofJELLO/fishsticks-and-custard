//! Where fscd keeps things that aren't settings or models, per platform.

use std::path::PathBuf;

/// The directory for state that should outlive a restart but isn't worth
/// backing up, like the log: `$XDG_STATE_HOME/fsc` (`~/.local/state/fsc`)
/// on Linux, the local app-data folder elsewhere.
pub fn state_dir() -> Option<PathBuf> {
    if cfg!(target_os = "linux") {
        let state = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
        return Some(state.join("fsc"));
    }
    directories::BaseDirs::new().map(|d| d.data_local_dir().join("fsc").join("state"))
}

/// Where fscd keeps what's the user's own and worth backing up (their voice
/// print): `$XDG_DATA_HOME/fsc` (`~/.local/share/fsc`) on Linux, the
/// roaming app-data folder on Windows.
pub fn data_dir() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|d| d.data_dir().join("fsc"))
}

/// The user's voice print (`fsc my-voice learn`): theirs, so kept with
/// their data, never sent anywhere.
pub fn voice_print() -> Option<PathBuf> {
    data_dir().map(|d| d.join("my-voice.json"))
}

/// The user's home folder, as the system has it: `$HOME` on Unix, the
/// profile folder on Windows (which sets no `HOME`).
pub fn home() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf())
}
