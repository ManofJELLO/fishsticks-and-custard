//! The tray as Qt shows it (`qml/TrayIcon.qml`): the macOS menu bar, where
//! Qt's SystemTrayIcon is a native status item. On Linux the tray is a
//! StatusNotifierItem of our own (`tray.rs`); `FSC_QT_TRAY=1` uses this one
//! there instead, to try it.
//!
//! The menu is `tray_menu`'s, sent to QML as JSON. Commands stay here: an
//! item carries its command's number, and choosing it hands that back.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use tokio::sync::mpsc;

use fsc_core::ipc::Command;

use crate::AppEvent;
use crate::icon::{self, IconState};
use crate::tray_menu::{self, Item, MenuState, Mics, TrayUpdate};

/// Hand the controller's updates to the Qt thread, which shows them.
pub async fn run(initial: IconState, menu: MenuState, mut rx: mpsc::UnboundedReceiver<TrayUpdate>, tx: async_channel::Sender<AppEvent>) {
    let _ = tx.send(AppEvent::Tray(TrayUpdate::Icon(initial))).await;
    let _ = tx.send(AppEvent::Tray(TrayUpdate::Menu(Box::new(menu)))).await;
    let _ = tx.send(AppEvent::TrayMics(list_mics().await)).await;
    while let Some(u) = rx.recv().await {
        if tx.send(AppEvent::Tray(u)).await.is_err() {
            break;
        }
    }
}

/// `fsc_audio::microphones`, off the async threads.
pub async fn list_mics() -> Vec<fsc_audio::Microphone> {
    tokio::task::spawn_blocking(fsc_audio::microphones).await.unwrap_or_default()
}

/// What the Qt tray shows, kept on the Qt thread.
#[derive(Default)]
pub struct QtTray {
    pub icon: Option<IconState>,
    pub menu: Option<MenuState>,
    pub mics: Mics,
    /// Every command a menu sent has had, once each, by number. Numbers are
    /// never used again for another: an open menu keeps a list as it was
    /// (`TrayIcon.qml`), and its entries must still do what they say.
    cmds: Vec<Command>,
}

impl QtTray {
    /// The menu as JSON for `TrayIcon.qml` (`None` until the controller has
    /// sent its state). Each choosable entry has an `act`: the number of its
    /// command, for `command`.
    pub fn menu_json(&mut self) -> Option<String> {
        let (menu, muted) = (self.menu.as_ref()?, self.icon.is_some_and(|i| i.muted));
        let cmds = &mut self.cmds;
        let mut act = |c: Option<Command>| -> i64 {
            let Some(c) = c else { return -1 };
            let i = cmds.iter().position(|x| *x == c).unwrap_or_else(|| {
                cmds.push(c);
                cmds.len() - 1
            });
            i as i64
        };
        let items: Vec<Value> = tray_menu::items(muted, menu, &self.mics)
            .into_iter()
            .map(|item| match item {
                Item::Separator => json!({ "kind": "sep" }),
                Item::Header { label } => json!({ "kind": "header", "label": label, "enabled": false, "act": -1 }),
                Item::Action { label, enabled, cmd, .. } => {
                    json!({ "kind": "action", "label": label, "enabled": enabled, "act": act(Some(cmd)) })
                }
                Item::Check { label, checked, cmd } => {
                    json!({ "kind": "check", "label": label, "checked": checked, "act": act(Some(cmd)) })
                }
                Item::Choice { label, enabled, selected, options, .. } => {
                    let options: Vec<Value> = options
                        .into_iter()
                        .map(|o| json!({ "label": o.label, "enabled": o.enabled, "act": act(o.cmd) }))
                        .collect();
                    let selected = selected.map_or(-1, |i| i as i64);
                    json!({ "kind": "choice", "label": label, "enabled": enabled, "selected": selected, "options": options })
                }
            })
            .collect();
        serde_json::to_string(&items).ok()
    }

    /// The command of the entry chosen.
    pub fn command(&self, act: i32) -> Option<Command> {
        usize::try_from(act).ok().and_then(|i| self.cmds.get(i)).cloned()
    }

    pub fn tooltip(&self) -> String {
        let missing = self.menu.as_ref().is_some_and(|m| m.mic_missing);
        self.icon.map(|i| tray_menu::tooltip(&i, missing)).unwrap_or_default()
    }
}

/// The icon for `st` as a PNG file, written once per look, as a file URL
/// (Qt's tray takes an image by URL). In the state directory, or the
/// temporary one, in a folder for this version: an update that redraws an
/// icon mustn't keep showing the old drawing. Older versions' folders go.
pub fn icon_url(st: &IconState) -> Option<String> {
    // (All in it but this version's is removed, so it must be a folder of fscd's own.)
    let root = fsc_core::paths::state_dir().unwrap_or_else(|| std::env::temp_dir().join("fsc")).join("tray");
    let dir = root.join(env!("CARGO_PKG_VERSION"));
    if !dir.is_dir() {
        clear_old_icons(&root);
    }
    // Every part of the look, so a file never shows another state's icon.
    let name = format!("{:?}-{:?}-{}-{:?}-{:02x}{:02x}{:02x}.png", st.shape, st.phase, st.muted, st.theme, to8(st.accent.0), to8(st.accent.1), to8(st.accent.2))
        .to_lowercase();
    let path: PathBuf = dir.join(name);
    if !path.exists() {
        std::fs::create_dir_all(&dir).ok()?;
        // Twice the menu bar's 22 points, for Retina screens.
        let png = icon::render(44, st).encode_png().ok()?;
        let tmp = path.with_extension("png.tmp");
        std::fs::write(&tmp, png).ok()?;
        std::fs::rename(&tmp, &path).ok()?;
    }
    Some(file_url(&path))
}

/// Everything in `root` (the tray icon folder) left by other versions.
fn clear_old_icons(root: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else { return };
    for e in entries.flatten() {
        let p = e.path();
        let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
    }
}

/// `path` (absolute) as a file URL: `file:///Users/…`, or on Windows
/// `file:///C:/Users/…` (not `file://C:\Users\…`, where `C:` would be read
/// as the host). What a URL reads as something else is escaped.
fn file_url(path: &Path) -> String {
    let p = path.display().to_string();
    let p = if cfg!(windows) { p.replace('\\', "/") } else { p };
    let p = p.replace('%', "%25").replace('#', "%23").replace('?', "%3F");
    if p.starts_with('/') { format!("file://{p}") } else { format!("file:///{p}") }
}

fn to8(c: f64) -> u8 {
    (c.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use fsc_core::config::{AgentKind, SpeakMode};

    #[test]
    fn icon_urls_are_file_urls() {
        #[cfg(unix)]
        assert_eq!(file_url(Path::new("/Users/u/Library/Application Support/fsc/x.png")), "file:///Users/u/Library/Application Support/fsc/x.png");
        #[cfg(unix)]
        assert_eq!(file_url(Path::new("/home/a#1 50%/x.png")), "file:///home/a%231 50%25/x.png");
        #[cfg(windows)]
        assert_eq!(file_url(Path::new(r"C:\Users\u\x.png")), "file:///C:/Users/u/x.png");
    }

    #[test]
    fn menu_json_carries_commands_by_index() {
        let mut t = QtTray {
            menu: Some(MenuState {
                wake_phrase: "custard fish".into(),
                agent: AgentKind::Claude,
                agents: AgentKind::ALL.map(|_| true),
                choices: Default::default(),
                mic: String::new(),
                mic_missing: false,
                speak: SpeakMode::Voice,
                palette: Default::default(),
                style: Default::default(),
                anchor: Default::default(),
                placed: true,
                language: "en",
                voice: "en_GB-alan-medium".into(),
                fetching: None,
                speed: 100,
                my_voice: false,
                live_text: false,
                live_fetching: None,
                update: Default::default(),
                report: Default::default(),
                analyzing: false,
            }),
            ..Default::default()
        };
        let v: Value = serde_json::from_str(&t.menu_json().unwrap()).unwrap();
        // The wake phrase, to read.
        assert_eq!((&v[0]["kind"], &v[0]["act"], &v[0]["enabled"]), (&json!("header"), &json!(-1), &json!(false)));
        assert_eq!(v[2]["kind"], "action");
        assert_eq!(t.command(v[2]["act"].as_i64().unwrap() as i32), Some(Command::Type));
        // "Model: not loaded" offers nothing to choose.
        let model = v.as_array().unwrap().iter().find(|i| i["label"] == "Model: not loaded").unwrap();
        assert_eq!(model["options"][0]["act"], -1);
        assert_eq!(model["enabled"], false);
        // A mic plugged in while the menu is open: entries of the menu as it
        // was still mean what they did.
        let act = |v: &Value, label: &str| {
            let mut options = v.as_array().unwrap().iter().filter_map(|i| i["options"].as_array()).flatten();
            options.find(|o| o["label"] == label).unwrap()["act"].as_i64().unwrap() as i32
        };
        let (always, never) = (act(&v, "Always"), act(&v, "Never"));
        let before = (t.command(always), t.command(never));
        t.mics.update(vec![fsc_audio::Microphone { id: "7".into(), name: "USB".into() }]);
        let v: Value = serde_json::from_str(&t.menu_json().unwrap()).unwrap();
        assert_eq!((t.command(always), t.command(never)), before);
        assert_eq!(act(&v, "Always"), always);
        assert!(matches!(t.command(act(&v, "USB")), Some(Command::Mic { name: Some(_) })));
        assert_eq!(t.command(-1), None);
        assert_eq!(t.command(10_000), None);
    }
}
