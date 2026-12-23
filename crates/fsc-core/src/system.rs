//! What computer fscd is running on, in words: for the agent's prompt,
//! speech recognition's hint and the log. Found out once, at first use, from the system itself, so it is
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

/// The names someone would say: "Arch Linux and Hyprland", "Ubuntu and
/// GNOME", "macOS". For speech recognition, so it spells them right.
pub fn spoken_names() -> &'static str {
    static ONCE: OnceLock<String> = OnceLock::new();
    ONCE.get_or_init(|| {
        let os = if cfg!(target_os = "linux") {
            os_release().and_then(|t| os_release_field(&t, "NAME")).unwrap_or_else(|| "Linux".into())
        } else if cfg!(target_os = "macos") {
            "macOS".into()
        } else if cfg!(windows) {
            "Windows".into()
        } else {
            std::env::consts::OS.into()
        };
        match desktop_name(env("XDG_CURRENT_DESKTOP").as_deref()) {
            Some(desktop) if !cfg!(any(target_os = "macos", windows)) => format!("{os} and {desktop}"),
            _ => os,
        }
    })
}

/// This computer's name ("arch-desktop", "Anns-MacBook-Air"), or
/// "computer" if it can't be told.
pub fn computer_name() -> String {
    let name = if cfg!(target_os = "macos") {
        std::process::Command::new("scutil")
            .args(["--get", "LocalHostName"])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
    } else if cfg!(windows) {
        std::env::var("COMPUTERNAME").ok()
    } else {
        std::fs::read_to_string("/proc/sys/kernel/hostname").or_else(|_| std::fs::read_to_string("/etc/hostname")).ok()
    };
    name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| "computer".into())
}

/// The processor's name for itself ("AMD Ryzen 7 5800XT 8-Core Processor",
/// "Apple M4"), or its kind if it doesn't say.
pub fn processor() -> String {
    #[cfg(target_arch = "x86_64")]
    let name = {
        use std::arch::x86_64::__cpuid;
        // Twelve words of text, when the processor has that many leaves.
        (__cpuid(0x8000_0000).eax >= 0x8000_0004).then(|| {
            let words = (0x8000_0002..=0x8000_0004).map(__cpuid).flat_map(|r| [r.eax, r.ebx, r.ecx, r.edx]);
            String::from_utf8_lossy(&words.flat_map(u32::to_le_bytes).collect::<Vec<_>>()).replace('\0', "")
        })
    };
    #[cfg(not(target_arch = "x86_64"))]
    let name = if cfg!(target_os = "macos") {
        let out = std::process::Command::new("/usr/sbin/sysctl").args(["-n", "machdep.cpu.brand_string"]).output().ok();
        out.and_then(|o| String::from_utf8(o.stdout).ok())
    } else {
        None
    };
    name.map(|n| n.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|n| !n.is_empty()).unwrap_or_else(|| std::env::consts::ARCH.into())
}

/// os-release(5): /etc first, /usr/lib as the fallback.
fn os_release() -> Option<String> {
    ["/etc/os-release", "/usr/lib/os-release"].iter().find_map(|f| std::fs::read_to_string(f).ok())
}

/// The language the system is shown in ("de-DE"), on macOS and Windows,
/// where no environment variable has it. Empty elsewhere, or if it can't be
/// told.
pub fn language() -> &'static str {
    static ONCE: OnceLock<String> = OnceLock::new();
    ONCE.get_or_init(|| {
        #[cfg(target_os = "macos")]
        {
            let out = std::process::Command::new("/usr/bin/defaults").args(["read", "-g", "AppleLanguages"]).output().ok();
            out.and_then(|o| String::from_utf8(o.stdout).ok()).and_then(|t| first_apple_language(&t)).unwrap_or_default()
        }
        #[cfg(windows)]
        {
            use windows_sys::Win32::Globalization::{GetUserDefaultUILanguage, LCIDToLocaleName};
            let mut name = [0u16; 85]; // LOCALE_NAME_MAX_LENGTH
            // SAFETY: the buffer is as long as it's said to be.
            let n = unsafe { LCIDToLocaleName(GetUserDefaultUILanguage() as u32, name.as_mut_ptr(), name.len() as i32, 0) };
            // The length counts the NUL at the end; 0 is a failure.
            String::from_utf16_lossy(&name[..(n.max(1) - 1) as usize])
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            String::new()
        }
    })
}

/// The first language in what `defaults read -g AppleLanguages` prints:
/// `(`, `    "de-DE",`, `    "en-GB"`, `)`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn first_apple_language(text: &str) -> Option<String> {
    let first = text.lines().map(|l| l.trim().trim_end_matches(',').trim_matches('"')).find(|l| !l.is_empty() && *l != "(")?;
    (first != ")").then(|| first.to_string())
}

fn env(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.trim().is_empty())
}

/// The operating system's own name for itself, with its version where the
/// system offers one.
fn os_name() -> String {
    #[cfg(target_os = "linux")]
    {
        os_release().and_then(|t| os_release_name(&t)).unwrap_or_else(|| "Linux".into())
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
    os_release_field(text, "PRETTY_NAME").or_else(|| os_release_field(text, "NAME"))
}

fn os_release_field(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let value = line.trim().strip_prefix(key)?.strip_prefix('=')?.trim();
        let value = value.trim_matches(|c| c == '"' || c == '\'').trim();
        (!value.is_empty()).then(|| value.to_string())
    })
}

/// XDG_CURRENT_DESKTOP is a list, most specific first ("ubuntu:GNOME"); the
/// last entry is the desktop people know it by. "X-Cinnamon" is Cinnamon.
fn desktop_name(list: Option<&str>) -> Option<String> {
    let name = list?.split(':').map(str::trim).rfind(|n| !n.is_empty())?;
    Some(name.strip_prefix("X-").filter(|n| !n.is_empty()).unwrap_or(name).to_string())
}

/// The desktop and display server on Linux and the BSDs ("GNOME desktop on
/// Wayland"); `None` where there is only the one (macOS, Windows) or the
/// session doesn't say.
fn desktop() -> Option<String> {
    if cfg!(any(target_os = "macos", windows)) {
        return None;
    }
    let name = env("XDG_CURRENT_DESKTOP").or_else(|| env("XDG_SESSION_DESKTOP")).or_else(|| env("DESKTOP_SESSION"));
    let session = env("XDG_SESSION_TYPE")
        .filter(|t| t != "tty" && t != "unspecified")
        .or_else(|| env("WAYLAND_DISPLAY").map(|_| "wayland".into()))
        .or_else(|| env("DISPLAY").map(|_| "x11".into()));
    desktop_words(name.as_deref(), session.as_deref())
}

fn desktop_words(name: Option<&str>, session: Option<&str>) -> Option<String> {
    let name = desktop_name(name);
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
        assert_eq!(os_release_field(ubuntu, "NAME").as_deref(), Some("Ubuntu"));
    }

    #[test]
    fn desktop_names() {
        assert_eq!(desktop_words(Some("Hyprland"), Some("wayland")).as_deref(), Some("Hyprland desktop on Wayland"));
        assert_eq!(desktop_words(Some("ubuntu:GNOME"), Some("x11")).as_deref(), Some("GNOME desktop on X11"));
        assert_eq!(desktop_words(Some("KDE"), None).as_deref(), Some("KDE desktop"));
        assert_eq!(desktop_words(None, Some("wayland")).as_deref(), Some("Wayland"));
        assert_eq!(desktop_words(Some(":"), None), None);
        assert_eq!(desktop_words(Some("X-Cinnamon"), Some("x11")).as_deref(), Some("Cinnamon desktop on X11"));
        assert_eq!(desktop_words(None, None), None);
    }

    #[test]
    fn the_first_apple_language() {
        assert_eq!(first_apple_language("(\n    \"de-DE\",\n    \"en-GB\"\n)\n").as_deref(), Some("de-DE"));
        assert_eq!(first_apple_language("(\n    fr\n)\n").as_deref(), Some("fr"));
        assert_eq!(first_apple_language("(\n)\n"), None);
        assert_eq!(first_apple_language(""), None);
    }

    #[test]
    fn processor_has_a_name() {
        let name = processor();
        assert!(!name.is_empty() && !name.contains('\0') && name.trim() == name, "{name:?}");
    }

    #[test]
    fn describes_something() {
        assert!(describe().contains(std::env::consts::ARCH));
    }
}
