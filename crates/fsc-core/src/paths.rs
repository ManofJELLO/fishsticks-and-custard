//! Where fscd keeps things that aren't settings or models, per platform.

use std::path::{Path, PathBuf};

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

/// Write `text` to `path` by way of a copy renamed over it, so a crash can't
/// leave half a file. If `path` is a link (settings kept with other dotfiles)
/// the file it leads to is replaced, not the link; one that's private stays so.
pub fn replace_file(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".new");
    let tmp = path.with_file_name(name);
    // One left by a crash may have another file's permissions.
    let _ = std::fs::remove_file(&tmp);
    let mut file = std::fs::File::create(&tmp)?;
    let written = (|| {
        if let Ok(meta) = std::fs::metadata(&path) {
            file.set_permissions(meta.permissions())?;
        }
        file.write_all(text.as_bytes())
    })();
    drop(file);
    let done = written.and_then(|()| std::fs::rename(&tmp, &path));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// The user's home folder, as the system has it: `$HOME` on Unix, the
/// profile folder on Windows (which sets no `HOME`).
pub fn home() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn replacing_a_file_keeps_its_link_and_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("fsc-replace-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("dotfiles")).unwrap();
        let (real, link) = (dir.join("dotfiles/config.toml"), dir.join("config.toml"));
        std::fs::write(&real, "old").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        replace_file(&link, "new").unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "new");
        assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600);
        // A new file, and nothing left over.
        replace_file(&dir.join("fresh"), "x").unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3);
        assert_eq!(std::fs::read_dir(dir.join("dotfiles")).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
