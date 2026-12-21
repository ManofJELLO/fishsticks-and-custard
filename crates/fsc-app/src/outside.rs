//! Dictation and reading aloud: typing into the app the user is in, and
//! taking the text they selected there.
//!
//! Typing, by system:
//! - Hyprland, Sway, niri: `wtype` (Wayland's virtual keyboard).
//! - Windows: `SendInput`, as Unicode characters.
//! - macOS: keyboard events carrying the text (needs Accessibility).
//! - Elsewhere (GNOME, KDE Plasma, COSMIC) other programs can't type, so
//!   the text goes to the clipboard, to paste.
//!
//! The text is only typed into the window that was in use when dictation
//! began: if another has come up since, it's copied instead.
//!
//! The selection: Wayland's primary selection (`wl-paste --primary`) on
//! Linux; on Windows and macOS the copy keys are pressed for the user, and
//! the clipboard put back as it was (`qt::bridge`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
use crate::screen::{Desktop, on_path, quick, wlr_desktop};

/// Whether there's a marker (the small window that says it's dictating or
/// reading): there isn't on GNOME, which has no layer shell. Without one,
/// what happened is said in a notification.
static MARKER: AtomicBool = AtomicBool::new(false);

pub fn set_marker(on: bool) {
    MARKER.store(on, Ordering::Relaxed);
}

pub fn has_marker() -> bool {
    MARKER.load(Ordering::Relaxed)
}

/// What became of dictated text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Typed,
    /// It's on the clipboard to paste, and why it wasn't typed.
    Copied(&'static str),
    /// It still has to be put on the clipboard (on the Qt thread: Windows
    /// and macOS), and why it wasn't typed.
    CopyHere(&'static str),
    /// Neither typed nor copied.
    Failed(String),
}

/// The window in use, as an id to tell if it's still the one later. None
/// where the desktop can't say (then it's taken to be the same).
pub fn focused() -> Option<String> {
    // Windows' and macOS's (0 on Linux).
    let native = crate::qt::bridge::qobject::foreground_window();
    if native != 0 {
        return Some(native.to_string());
    }
    #[cfg(target_os = "linux")]
    {
        let json = |out: Option<Vec<u8>>| out.and_then(|o| serde_json::from_slice::<serde_json::Value>(&o).ok());
        let id = match wlr_desktop()? {
            Desktop::Hyprland => json(quick("hyprctl", &["activewindow", "-j"]))?["address"].as_str()?.to_string(),
            Desktop::Sway => crate::screen::sway_focused(&json(quick("swaymsg", &["-t", "get_tree"]))?)?["id"].to_string(),
            Desktop::Niri => json(quick("niri", &["msg", "--json", "focused-window"]))?["id"].to_string(),
        };
        (!id.is_empty() && id != "null").then_some(id)
    }
    #[cfg(not(target_os = "linux"))]
    None
}

/// Type `text` where the user is (`same`: in the window dictation began
/// in), or copy it. Blocks for as long as typing takes: call off the Qt
/// thread.
pub fn deliver(text: &str, same: bool) -> Outcome {
    let text = one_line(text);
    if !same {
        return copy(&text, "another window came up");
    }
    #[cfg(target_os = "linux")]
    {
        if wlr_desktop().is_none() {
            return copy(&text, "this desktop doesn't let other programs type");
        }
        if !on_path("wtype") {
            return copy(&text, "wtype isn't installed");
        }
        let mut cmd = std::process::Command::new("wtype");
        fsc_core::own_env::restore(&mut cmd);
        match cmd.arg("--").arg(&text).stdin(std::process::Stdio::null()).output() {
            Ok(o) if o.status.success() => Outcome::Typed,
            Ok(o) => {
                eprintln!("fsc: wtype failed: {}", String::from_utf8_lossy(&o.stderr).trim());
                copy(&text, "typing failed")
            }
            Err(e) => {
                eprintln!("fsc: can't run wtype: {e}");
                copy(&text, "typing failed")
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        if !keys::allowed() {
            return Outcome::CopyHere("FSC isn't allowed to type (Privacy & Security ▸ Accessibility)");
        }
        keys::wait_released();
        if keys::type_text(&text) { Outcome::Typed } else { Outcome::CopyHere("typing failed") }
    }
}

/// One line, single-spaced: a new line could send what's typed so far (a
/// chat's Enter).
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Put `text` on the clipboard where that's done off the Qt thread (Linux:
/// `wl-copy`); elsewhere say it's still to be done.
fn copy(text: &str, why: &'static str) -> Outcome {
    #[cfg(target_os = "linux")]
    {
        use std::io::Write;
        let mut cmd = std::process::Command::new("wl-copy");
        fsc_core::own_env::restore(&mut cmd);
        let child = cmd
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => return Outcome::Failed(format!("{why}, and it can't be copied either (wl-copy: {e}; install wl-clipboard)")),
        };
        let wrote = child.stdin.take().map(|mut i| i.write_all(text.as_bytes()));
        // wl-copy stays in the background to hand the text out; its first
        // process ends once that's set up.
        match (wrote, child.wait()) {
            (Some(Ok(())), Ok(s)) if s.success() => Outcome::Copied(why),
            _ => Outcome::Failed(format!("{why}, and it couldn't be copied either")),
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = text;
        Outcome::CopyHere(why)
    }
}

/// Most of a selection that's read aloud.
const MAX_SELECTION: usize = 20_000;

/// Linux: the text selected in any app (Wayland's primary selection). None
/// if there's none, or the desktop doesn't let it be read (GNOME).
#[cfg(target_os = "linux")]
pub fn selection() -> Result<Option<String>, &'static str> {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_lowercase();
    if desktop.contains("gnome") {
        return Err("GNOME doesn't let other programs read the selection");
    }
    if !on_path("wl-paste") {
        return Err("wl-paste isn't installed (wl-clipboard)");
    }
    let out = quick("wl-paste", &["--primary", "--no-newline", "--type", "text/plain"]);
    Ok(out.map(|o| String::from_utf8_lossy(&o).chars().take(MAX_SELECTION).collect::<String>()).filter(|t| !t.trim().is_empty()))
}

/// Windows and macOS: press the copy keys for the user, once the keys they
/// pressed are let go. False if that isn't allowed (macOS Accessibility),
/// or on Linux, which reads the selection itself.
pub fn press_copy() -> bool {
    #[cfg(not(target_os = "linux"))]
    {
        if !keys::allowed() {
            return false;
        }
        keys::wait_released();
        keys::copy();
        true
    }
    #[cfg(target_os = "linux")]
    false
}

/// Linux has no other way: see `selection`.
#[cfg(not(target_os = "linux"))]
pub fn selection() -> Result<Option<String>, &'static str> {
    Err("not here")
}

/// How long the copy keys get to put the selection on the clipboard.
pub const COPY_WAIT: Duration = Duration::from_millis(300);

/// Cut to `MAX_SELECTION`.
pub fn clip(text: String) -> String {
    text.chars().take(MAX_SELECTION).collect()
}

/// The longest it waits for the user to let go of the keys they pressed.
#[allow(dead_code)]
const RELEASE_WAIT: Duration = Duration::from_secs(3);

#[allow(dead_code)]
fn wait_until(mut done: impl FnMut() -> bool) {
    let t = Instant::now();
    while !done() && t.elapsed() < RELEASE_WAIT {
        std::thread::sleep(Duration::from_millis(15));
    }
    // A moment more, for the release to reach the app.
    std::thread::sleep(Duration::from_millis(30));
}

#[cfg(windows)]
mod keys {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, SendInput, VK_CONTROL,
        VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    };

    pub fn allowed() -> bool {
        true
    }

    /// Until Shift, Ctrl, Alt and the Windows keys are all up.
    pub fn wait_released() {
        super::wait_until(|| {
            [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN].iter().all(|&k| unsafe { GetAsyncKeyState(k as i32) } as u16 & 0x8000 == 0)
        });
    }

    fn key(vk: u16, scan: u16, flags: u32) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
        }
    }

    fn send(inputs: &[INPUT]) -> bool {
        let sent = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
        sent as usize == inputs.len()
    }

    /// As Unicode characters, whatever the keyboard layout. False if the
    /// system refused (an app run as administrator).
    pub fn type_text(text: &str) -> bool {
        let inputs: Vec<INPUT> =
            text.encode_utf16().flat_map(|u| [key(0, u, KEYEVENTF_UNICODE), key(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)]).collect();
        inputs.chunks(512).all(send)
    }

    /// Ctrl+C.
    pub fn copy() {
        let c = b'C' as u16;
        send(&[key(VK_CONTROL, 0, 0), key(c, 0, 0), key(c, 0, KEYEVENTF_KEYUP), key(VK_CONTROL, 0, KEYEVENTF_KEYUP)]);
    }
}

#[cfg(target_os = "macos")]
mod keys {
    use std::ffi::c_void;

    type Ref = *const c_void;

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXIsProcessTrusted() -> bool;
        fn AXIsProcessTrustedWithOptions(options: Ref) -> bool;
        static kAXTrustedCheckOptionPrompt: Ref;
        fn CGEventSourceFlagsState(state: i32) -> u64;
        fn CGEventCreateKeyboardEvent(source: Ref, key: u16, down: bool) -> Ref;
        fn CGEventKeyboardSetUnicodeString(event: Ref, length: usize, text: *const u16);
        fn CGEventSetFlags(event: Ref, flags: u64);
        fn CGEventPost(tap: u32, event: Ref);
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFBooleanTrue: Ref;
        static kCFTypeDictionaryKeyCallBacks: c_void;
        static kCFTypeDictionaryValueCallBacks: c_void;
        fn CFDictionaryCreate(alloc: Ref, keys: *const Ref, values: *const Ref, n: isize, kcb: *const c_void, vcb: *const c_void) -> Ref;
        fn CFRelease(object: Ref);
    }

    const SHIFT: u64 = 0x2_0000;
    const CONTROL: u64 = 0x4_0000;
    const OPTION: u64 = 0x8_0000;
    const COMMAND: u64 = 0x10_0000;
    /// kCGHIDEventTap.
    const HID: u32 = 0;

    /// Allowed to type for the user (Privacy & Security ▸ Accessibility).
    /// If not, macOS is asked to offer it (once: it remembers).
    pub fn allowed() -> bool {
        if unsafe { AXIsProcessTrusted() } {
            return true;
        }
        unsafe {
            let keys = [kAXTrustedCheckOptionPrompt];
            let values = [kCFBooleanTrue];
            let options = CFDictionaryCreate(
                std::ptr::null(),
                keys.as_ptr(),
                values.as_ptr(),
                1,
                &raw const kCFTypeDictionaryKeyCallBacks,
                &raw const kCFTypeDictionaryValueCallBacks,
            );
            let ok = AXIsProcessTrustedWithOptions(options);
            if !options.is_null() {
                CFRelease(options);
            }
            ok
        }
    }

    /// Until Shift, Control, Option and Command are all up.
    pub fn wait_released() {
        // kCGEventSourceStateCombinedSessionState.
        super::wait_until(|| unsafe { CGEventSourceFlagsState(0) } & (SHIFT | CONTROL | OPTION | COMMAND) == 0);
    }

    fn post(key: u16, down: bool, flags: u64, text: Option<&[u16]>) -> bool {
        unsafe {
            let ev = CGEventCreateKeyboardEvent(std::ptr::null(), key, down);
            if ev.is_null() {
                return false;
            }
            CGEventSetFlags(ev, flags);
            if let Some(t) = text {
                CGEventKeyboardSetUnicodeString(ev, t.len(), t.as_ptr());
            }
            CGEventPost(HID, ev);
            CFRelease(ev);
        }
        true
    }

    /// The text rides on key events, 20 UTF-16 units each (as many as one
    /// carries).
    pub fn type_text(text: &str) -> bool {
        let units: Vec<u16> = text.encode_utf16().collect();
        for piece in units.chunks(20) {
            if !(post(0, true, 0, Some(piece)) && post(0, false, 0, Some(piece))) {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        true
    }

    /// Command+C (kVK_ANSI_C is 8).
    pub fn copy() {
        post(8, true, COMMAND, None);
        post(8, false, COMMAND, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictation_is_one_line() {
        assert_eq!(one_line(" Send it to Sam.\nThen call him.  "), "Send it to Sam. Then call him.");
        assert_eq!(one_line("\n\n"), "");
    }

    #[test]
    fn selections_are_cut_short() {
        assert_eq!(clip("x".repeat(MAX_SELECTION + 10)).chars().count(), MAX_SELECTION);
        assert_eq!(clip("é".into()), "é");
    }
}
