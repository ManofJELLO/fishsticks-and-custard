//! Global keys, where nothing else binds them: macOS and Windows. (On Linux
//! the compositor does: Hyprland's `bind`s run `fsc type` / `fsc listen`.)
//!
//! `[keys]` in the config: `type` opens the popup to type; `talk` listens
//! while held and stops when let go (a tap listens until you stop talking),
//! just as the Linux binds do with `fsc listen` and `fsc release`; `look`
//! picks a part of the screen to ask about (`fsc look`); `dictate` types
//! what's said into the app in use, held like `talk` or tapped twice
//! (`fsc dictate`); `read` reads the selected text aloud (`fsc read`).

use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use fsc_core::config::KeysConfig;
use fsc_core::ipc::Command;

use crate::AppEvent;

/// Keeps the keys registered while it lives.
pub struct Hotkeys {
    _manager: GlobalHotKeyManager,
}

/// Whether `spec` can be bound here.
pub fn known(spec: &str) -> bool {
    spec.trim().parse::<HotKey>().is_ok()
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
