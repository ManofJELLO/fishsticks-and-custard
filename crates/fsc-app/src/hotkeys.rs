//! Global keys, where nothing else binds them: macOS and Windows. (On Linux
//! the compositor does: Hyprland's `bind`s run `fsc type` / `fsc listen`.)
//!
//! `[keys]` in the config: `type` opens the popup to type; `talk` listens
//! while held and stops when let go (a tap listens until you stop talking),
//! just as the Linux binds do with `fsc listen` and `fsc release`; `look`
//! picks a part of the screen to ask about (`fsc look`); `dictate` types
//! what's said into the app in use, held like `talk` or tapped twice
//! (`fsc dictate`); `read` reads the selected text aloud (`fsc read`).

use global_hotkey::hotkey::{HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use fsc_core::config::KeysConfig;
use fsc_core::ipc::Command;

use crate::AppEvent;

/// Keeps the keys registered while it lives.
pub struct Hotkeys {
    _manager: GlobalHotKeyManager,
}

/// A combination that can be bound here, as `fsc_core::keys::Keys` is one
/// that `fsc setup-keys` can write for a Linux desktop.
#[derive(Debug, PartialEq)]
pub struct Keys(HotKey);

impl Keys {
    pub fn parse(text: &str) -> Option<Self> {
        text.trim().parse().ok().filter(|k: &HotKey| can_bind(&k.key.to_string())).map(Self)
    }

    /// It types something, or moves around, in any app: no ctrl, alt or super
    /// with it, and not an F key.
    pub fn is_typing(&self) -> bool {
        let name = self.0.key.to_string();
        let f_key = name.strip_prefix('F').is_some_and(|n| n.parse::<u8>().is_ok());
        !(f_key || self.0.mods.intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META))
    }
}

/// Whether the system has this key (a `Code`'s name). More are read than can
/// be bound, and that's only told when binding them.
fn can_bind(name: &str) -> bool {
    // (`key_to_scancode` and `key_to_vk` in the global-hotkey crate.)
    const NAMED: &[&str] = &[
        "Space", "Tab", "Enter", "Backspace", "Escape", "Delete", "Insert", "Home", "End", "PageUp", "PageDown", "ArrowUp",
        "ArrowDown", "ArrowLeft", "ArrowRight", "Backquote", "Backslash", "BracketLeft", "BracketRight", "Comma", "Equal",
        "Minus", "Period", "Quote", "Semicolon", "Slash", "IntlBackslash", "IntlRo", "IntlYen", "PrintScreen", "CapsLock",
        "NumLock", "Help", "NumpadAdd", "NumpadComma", "NumpadDecimal", "NumpadDivide", "NumpadEnter", "NumpadEqual",
        "NumpadMultiply", "NumpadSubtract", "MediaPlayPause", "MediaTrackNext", "MediaTrackPrevious", "AudioVolumeUp",
        "AudioVolumeDown", "AudioVolumeMute",
    ];
    const HERE: &[&str] = if cfg!(windows) {
        &[
            "Pause", "ScrollLock", "ContextMenu", "Convert", "NonConvert", "KanaMode", "NumpadClear", "BrowserBack",
            "BrowserFavorites", "BrowserForward", "BrowserHome", "BrowserRefresh", "BrowserSearch", "BrowserStop", "LaunchApp1",
            "LaunchApp2", "LaunchMail", "MediaSelect", "MediaPlay", "MediaPause", "MediaStop", "Sleep",
        ]
    } else {
        &["Lang1", "Lang2", "MediaFastForward", "MediaRewind"]
    };
    let numbered = |kind: &str, upto: u8| name.strip_prefix(kind).and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| n <= upto);
    let letter = name.strip_prefix("Key").is_some_and(|l| l.len() == 1);
    letter
        || numbered("Digit", 9)
        || numbered("Numpad", 9)
        || numbered("F", if cfg!(windows) { 24 } else { 20 })
        || NAMED.contains(&name)
        || HERE.contains(&name)
}

/// Register the keys. Call on the main thread, before its event loop runs
/// (macOS delivers them through it). A key another app already has is
/// skipped and logged.
pub fn start(keys: &KeysConfig, tx: async_channel::Sender<AppEvent>) -> Option<Hotkeys> {
    let manager = match GlobalHotKeyManager::new() {
        Ok(m) => m,
        Err(e) => {
            eprintln!("fsc: global keys unavailable: {e}");
            return None;
        }
    };
    let register = |what: &str, spec: &str| -> Option<u32> {
        let spec = spec.trim();
        if spec.is_empty() {
            return None;
        }
        let key: HotKey = match spec.parse() {
            Ok(k) => k,
            Err(e) => {
                eprintln!("fsc: [keys] {what} = {spec:?} isn't a key: {e}");
                return None;
            }
        };
        match manager.register(key) {
            Ok(()) => {
                eprintln!("fsc: {spec} to {what}");
                Some(key.id())
            }
            Err(e) => {
                eprintln!("fsc: {spec} is taken (another app may use it; change [keys] {what}): {e}");
                None
            }
        }
    };
    let (type_id, talk_id) = (register("type", &keys.type_key), register("talk", &keys.talk));
    let look_id = register("look", &keys.look);
    let (dictate_id, read_id) = (register("dictate", &keys.dictate), register("read", &keys.read));
    let rt = tokio::runtime::Handle::current();
    GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
        if e.state == HotKeyState::Pressed && Some(e.id) == look_id {
            let tx = tx.clone();
            rt.spawn(async move {
                if let Err(e) = crate::server::look(tx).await {
                    eprintln!("fsc: can't take a screenshot: {e}");
                }
            });
            return;
        }
        let cmd = match e.state {
            HotKeyState::Pressed if Some(e.id) == type_id => Command::Type,
            HotKeyState::Pressed if Some(e.id) == talk_id => Command::Listen,
            HotKeyState::Released if Some(e.id) == talk_id => Command::Release,
            HotKeyState::Pressed if Some(e.id) == dictate_id => Command::Dictate,
            HotKeyState::Released if Some(e.id) == dictate_id => Command::Release,
            HotKeyState::Pressed if Some(e.id) == read_id => Command::Read,
            _ => return,
        };
        let _ = tx.try_send(AppEvent::Command(cmd, None, crate::Asked::now("key")));
    }));
    Some(Hotkeys { _manager: manager })
}
