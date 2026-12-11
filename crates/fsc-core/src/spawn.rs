//! Starting other programs from fscd the same way on every system.

use std::ffi::OsString;

/// `prog` as it's started: on Windows, found on PATH with each of PATHEXT's
/// endings, as a shell would (Rust's own search finds only `.exe`, so an
/// npm-installed `claude.cmd` or `npx.cmd` would be "not found"). Elsewhere,
/// and when it isn't found, `prog` as given.
pub fn program(prog: &str) -> OsString {
    if cfg!(windows)
        && let Some(found) = crate::config::find_program(prog)
    {
        return found.into_os_string();
    }
    prog.into()
}

/// A console program `cmd` starts gets no window of its own on Windows:
/// fscd has no console, so without this each one would flash one up (the
/// agent, and every command it runs, since they share its hidden console).
pub fn no_window(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

#[cfg(test)]
mod tests {
    #[test]
    fn programs_are_found_as_a_shell_would() {
        if cfg!(windows) {
            // cmd.exe, found by its ending.
            let found = super::program("cmd");
            assert!(std::path::Path::new(&found).is_absolute(), "{found:?}");
        } else {
            assert_eq!(super::program("sh"), "sh");
        }
        assert_eq!(super::program("surely-not-a-program-here"), "surely-not-a-program-here");
    }
}
