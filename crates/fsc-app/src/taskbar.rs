//! Windows: whether the taskbar is light or dark, for the tray icon. It's a
//! setting of its own ("Choose your default Windows mode"), apart from the
//! apps' light or dark, and can change while fscd runs.

use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, KEY_QUERY_VALUE, REG_NOTIFY_CHANGE_LAST_SET, RRF_RT_REG_DWORD, RegCloseKey, RegGetValueW,
    RegNotifyChangeKeyValue, RegOpenKeyExW,
};

use crate::AppEvent;
use crate::style::ThemeMode;

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Send the taskbar's mode now, and again whenever it changes.
pub fn watch(tx: async_channel::Sender<AppEvent>) {
    std::thread::spawn(move || {
        let mut key: HKEY = std::ptr::null_mut();
        // SAFETY: the name ends in NUL, and `key` is written before it's used.
        let r = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, wide(KEY).as_ptr(), 0, KEY_NOTIFY | KEY_QUERY_VALUE, &mut key) };
        if r != 0 {
            eprintln!("fsc: could not read the taskbar's colour (error {r}); taking it as dark");
            return;
        }
        let mut sent = None;
        loop {
            let mode = read(key);
            if sent != Some(mode) {
                if tx.send_blocking(AppEvent::Theme(mode)).is_err() {
                    break;
                }
                sent = Some(mode);
            }
            // Waits for the next change to any of the key's values.
            // SAFETY: `key` is open; no event is passed, so it blocks.
            let r = unsafe { RegNotifyChangeKeyValue(key, 0, REG_NOTIFY_CHANGE_LAST_SET, std::ptr::null_mut(), 0) };
            if r != 0 {
                eprintln!("fsc: could not watch the taskbar's colour (error {r})");
                break;
            }
        }
        // SAFETY: opened above, and not used after.
        unsafe { RegCloseKey(key) };
    });
}

/// Dark where the setting isn't there: older versions of Windows 10 have
/// only a dark taskbar.
fn read(key: HKEY) -> ThemeMode {
    let mut light = 0u32;
    let mut bytes = std::mem::size_of::<u32>() as u32;
    // SAFETY: the name ends in NUL, and `bytes` is the size of `light`.
    let r = unsafe {
        let out = (&raw mut light).cast();
        RegGetValueW(key, std::ptr::null(), wide("SystemUsesLightTheme").as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), out, &mut bytes)
    };
    if r == 0 && light != 0 { ThemeMode::Light } else { ThemeMode::Dark }
}
