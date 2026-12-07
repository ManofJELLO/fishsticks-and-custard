//! What computer fscd is running on, in words: for the agent's prompt and
//! the log. Found out once, at first use, from the system itself, so it is
//! right on any Linux distribution and desktop, on macOS and on Windows.

use std::sync::OnceLock;

/// "Arch Linux (x86_64), Hyprland desktop on Wayland", "macOS 15.2 (aarch64)".
pub fn describe() -> &'static str {
    static ONCE: OnceLock<String> = OnceLock::new();
    ONCE.get_or_init(|| {
        let os = format!("{} ({})", os_name(), std::env::consts::ARCH);
        match desktop() {
            Some(desktop) => format!("{os}, {desktop}"),
            None => os,
        }
    })
}

/// The operating system's own name for itself, with its version where the
/// system offers one.
fn os_name() -> String {
    #[cfg(target_os = "linux")]
    {
        // os-release(5): /etc first, /usr/lib as the fallback.
        for file in ["/etc/os-release", "/usr/lib/os-release"] {
            if let Some(name) = std::fs::read_to_string(file).ok().and_then(|s| os_release_name(&s)) {
                return name;
            }
        }
        "Linux".into()
    }
    #[cfg(target_os = "macos")]
    {
        let version = std::process::Command::new("/usr/bin/sw_vers")
            .arg("-productVersion")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        match version {
            Some(v) => format!("macOS {v}"),
            None => "macOS".into(),
        }
    }
    #[cfg(windows)]
    {
        "Windows".into()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        std::env::consts::OS.into()
    }
}

/// PRETTY_NAME, or NAME, from an os-release file.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn os_release_name(text: &str) -> Option<String> {
    let field = |key: &str| {
        text.lines().find_map(|line| {
            let value = line.trim().strip_prefix(key)?.strip_prefix('=')?.trim();
            let value = value.trim_matches(|c| c == '"' || c == '\'').trim();
            (!value.is_empty()).then(|| value.to_string())
        })
    };
    field("PRETTY_NAME").or_else(|| field("NAME"))
}

/// The desktop and display server on Linux and the BSDs ("GNOME desktop on
/// Wayland"); `None` where there is only the one (macOS, Windows) or the
/// session doesn't say.
fn desktop() -> Option<String> {
    if cfg!(any(target_os = "macos", windows)) {
        return None;
    }
    let var = |key: &str| std::env::var(key).ok().filter(|v| !v.trim().is_empty());
    let name = var("XDG_CURRENT_DESKTOP")
        .or_else(|| var("XDG_SESSION_DESKTOP"))
        .or_else(|| var("DESKTOP_SESSION"));
    let session = var("XDG_SESSION_TYPE")
        .filter(|t| t != "tty" && t != "unspecified")
        .or_else(|| var("WAYLAND_DISPLAY").map(|_| "wayland".into()))
        .or_else(|| var("DISPLAY").map(|_| "x11".into()));
    desktop_words(name.as_deref(), session.as_deref())
}

fn desktop_words(name: Option<&str>, session: Option<&str>) -> Option<String> {
    // XDG_CURRENT_DESKTOP is a list, most specific first ("ubuntu:GNOME").
    // The last entry is the desktop people know it by.
    let name = name.and_then(|n| n.split(':').map(str::trim).rfind(|n| !n.is_empty()));
    let session = session.map(|s| match s.to_ascii_lowercase().as_str() {
        "wayland" => "Wayland".to_string(),
        "x11" => "X11".to_string(),
        other => other.to_string(),
    });
    match (name, session) {
        (Some(n), Some(s)) => Some(format!("{n} desktop on {s}")),
        (Some(n), None) => Some(format!("{n} desktop")),
        (None, Some(s)) => Some(s),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_release() {
        let arch = "NAME=\"Arch Linux\"\nPRETTY_NAME=\"Arch Linux\"\nID=arch\n";
        assert_eq!(os_release_name(arch).as_deref(), Some("Arch Linux"));
        let fedora = "NAME='Fedora Linux'\nVERSION_ID=41\n";
        assert_eq!(os_release_name(fedora).as_deref(), Some("Fedora Linux"));
        let ubuntu = "PRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\nNAME=\"Ubuntu\"\n";
        assert_eq!(os_release_name(ubuntu).as_deref(), Some("Ubuntu 24.04.1 LTS"));
        // PRETTY_NAME_EXTRA isn't PRETTY_NAME; an empty value is no value.
        assert_eq!(os_release_name("PRETTY_NAME_EXTRA=x\nPRETTY_NAME=\"\"\nNAME=Void\n").as_deref(), Some("Void"));
        assert_eq!(os_release_name("ID=x\n"), None);
    }

    #[test]
    fn desktop_names() {
        assert_eq!(desktop_words(Some("Hyprland"), Some("wayland")).as_deref(), Some("Hyprland desktop on Wayland"));
        assert_eq!(desktop_words(Some("ubuntu:GNOME"), Some("x11")).as_deref(), Some("GNOME desktop on X11"));
        assert_eq!(desktop_words(Some("KDE"), None).as_deref(), Some("KDE desktop"));
        assert_eq!(desktop_words(None, Some("wayland")).as_deref(), Some("Wayland"));
        assert_eq!(desktop_words(Some(":"), None), None);
        assert_eq!(desktop_words(None, None), None);
    }

    #[test]
    fn describes_something() {
        assert!(describe().contains(std::env::consts::ARCH));
    }
}
