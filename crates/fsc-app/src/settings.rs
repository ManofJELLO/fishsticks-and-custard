//! FSC's own settings window as plain data, as `tray_menu` is the tray's:
//! its pages, what each row says and holds, and what choosing something
//! does. `qml/SettingsWindow.qml` shows it; `controller::settings` makes the
//! changes.
//!
//! It has what most people would want to change; the rest is in the settings
//! file, which its last page opens. What the tray menu also has comes from
//! there, so the two can't drift apart.
//!
//! A page keeps its rows whatever happens: they're greyed out, never added
//! or removed (nothing may move under the pointer).

use serde_json::{Value as Json, json};

use fsc_core::config::{Config, KeysConfig, OnlyMyVoice, ScreenTool, ThemePref, TrayIcon};
use fsc_core::ipc::Command;
use fsc_core::ui_text::{fill, tr};

use crate::tray_menu::{self as tray, Item, MenuState, Mics};

/// What a control does.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// As the tray menu and `fsc` do it.
    Do(Command),
    /// Set `[table] key` in the settings file.
    Save(&'static str, &'static str, Value),
    /// Listen for the phrase typed.
    WakePhrase,
    /// Set `[keys]`'s this to the keys typed.
    Key(&'static str),
    /// Open the settings file in the desktop's editor.
    OpenFile,
}

/// A value for the settings file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Value {
    On(bool),
    Number(i64),
    Decimal(f64),
    Word(&'static str),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub title: String,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub label: String,
    /// Smaller, below it.
    pub note: String,
    pub enabled: bool,
    /// What it offers is looked up anew when you go to open it (`settingsLook`).
    pub fresh: bool,
    pub control: Control,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Control {
    /// `to`: what a click does.
    Switch { on: bool, to: Change },
    Pick { selected: Option<usize>, options: Vec<Choice> },
    /// Text to type; `to` is given it.
    Text { value: String, to: Change },
    /// The row's buttons (there may be none: a line to read).
    Buttons(Vec<Choice>),
}

/// An option, or a button. Without a change it's a note, greyed out.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub label: String,
    pub enabled: bool,
    pub to: Option<Change>,
}

/// What the window shows it from.
pub struct View<'a> {
    pub menu: &'a MenuState,
    pub muted: bool,
    pub mics: &'a Mics,
    /// The settings file as it is now. (What's running can lag behind it:
    /// `needs_restart`.)
    pub file: &'a Config,
    /// `voice.volume`, which "louder" changes too.
    pub volume: f32,
    /// What "ignore distant voices" goes back to when it's turned on.
    pub distant: f32,
}

impl Row {
    fn new(label: &str, control: Control) -> Self {
        Self { label: label.into(), note: String::new(), enabled: true, fresh: false, control }
    }

    fn note(mut self, note: &str) -> Self {
        self.note = note.into();
        self
    }

    fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }
}

fn switch(label: &str, on: bool, to: Change) -> Row {
    Row::new(label, Control::Switch { on, to })
}

/// A switch for a setting that's on or off in the file.
fn saved(label: &str, on: bool, table: &'static str, key: &'static str) -> Row {
    switch(label, on, Change::Save(table, key, Value::On(!on)))
}

/// A choice of `values` for a setting in the file.
fn pick(label: &str, table: &'static str, key: &'static str, selected: Option<usize>, values: Vec<(String, Value)>) -> Row {
    let options = values.into_iter().map(|(label, v)| Choice { label, enabled: true, to: Some(Change::Save(table, key, v)) }).collect();
    Row::new(label, Control::Pick { selected, options })
}

/// One of the tray's submenus.
fn from_menu(label: &str, item: Item) -> Row {
    let Item::Choice { enabled, selected, options, .. } = item else { return Row::new(label, Control::Buttons(vec![])) };
    let options = options.into_iter().map(|o| Choice { label: o.label, enabled: o.enabled, to: o.cmd.map(Change::Do) }).collect();
    Row::new(label, Control::Pick { selected, options }).enabled(enabled)
}

/// One of the tray's entries, as a button.
fn button(item: Item) -> Choice {
    match item {
        Item::Action { label, enabled, cmd, .. } => Choice { label, enabled, to: Some(Change::Do(cmd)) },
        _ => Choice { label: String::new(), enabled: false, to: None },
    }
}

/// The tray's words, there in the middle of a line, on their own.
fn sentence(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|first| first.to_uppercase().chain(c).collect()).unwrap_or_default()
}

pub fn pages(v: &View) -> Vec<Page> {
    let page = |title: &str, rows| Page { title: title.into(), rows };
    vec![
        page(tr("Talking"), talking(v)),
        page(tr("Replies"), replies(v)),
        page(tr("Agent"), agent(v)),
        page(tr("Look"), look(v)),
        page(tr("Keys"), keys(&v.file.keys)),
        page(tr("This computer"), computer(v)),
    ]
}

fn talking(v: &View) -> Vec<Row> {
    let (m, voice) = (v.menu, &v.file.voice);
    let learn = |action: &str| Some(Change::Do(Command::MyVoice { action: Some(action.into()) }));
    let whose = [
        (tr("Only mine").to_string(), Value::Word("all")),
        (tr("Anyone can wake it").to_string(), Value::Word("follow-ups")),
        (tr("Anyone's").to_string(), Value::Word("off")),
    ];
    let whose_now = match voice.only_my_voice {
        OnlyMyVoice::All => 0,
        OnlyMyVoice::FollowUps => 1,
        OnlyMyVoice::Off => 2,
    };
    let distant = voice.ignore_quieter_by > 0.0;
    let ignore = if distant { 0.0 } else { (v.distant as f64 * 100.0).round() / 100.0 };
    let live = match tray::live_text_item(m) {
        Item::Check { label, checked, .. } => switch(&label, checked, Change::Do(Command::LiveText { on: Some(!checked) })),
        _ => unreachable!("live text is a tick in the tray"),
    };
    vec![
        Row::new(tr("Wake phrase"), Control::Text { value: m.wake_phrase.trim().into(), to: Change::WakePhrase })
            .note(tr("What you say to start talking to it.")),
        switch(tr("Listen for the wake phrase"), !v.muted, Change::Do(Command::Mute { on: Some(!v.muted) })),
        Row { fresh: true, ..from_menu(tr("Microphone"), tray::mic_menu(m, v.mics)) },
        Row::new(
            tr("My voice"),
            Control::Buttons(vec![
                Choice { label: if m.my_voice { tr("Learn it again…") } else { tr("Learn my voice…") }.into(), enabled: true, to: learn("learn") },
                Choice { label: tr("Forget it").into(), enabled: m.my_voice, to: learn("forget") },
            ]),
        )
        .note(&if m.my_voice { tr("It knows your voice.").to_string() } else { sentence(tr("not learned")) }),
        pick(tr("Whose voice counts"), "voice", "only_my_voice", Some(whose_now), whose.into())
            .note(tr("Once it has learned your voice."))
            .enabled(m.my_voice),
        switch(tr("Ignore distant voices"), distant, Change::Save("voice", "ignore_quieter_by", Value::Decimal(ignore)))
            .note(tr("A TV, or someone across the room.")),
        saved(tr("Keep listening after a reply"), voice.conversation, "voice", "conversation")
            .note(tr("So you can go on without the wake phrase.")),
        saved(tr("Talk over a reply to stop it"), voice.interrupt, "voice", "interrupt"),
        saved(tr("Keep listening while the agent works"), voice.keep_listening, "voice", "keep_listening"),
        live.note(tr("Shows what you say as you say it.")),
    ]
}

/// The loudness offered, in percent.
const VOLUMES: [u32; 6] = [50, 75, 100, 125, 150, 200];

fn replies(v: &View) -> Vec<Row> {
    let m = v.menu;
    // As the speeds do, the one in use is listed even if it's another.
    let mut volumes = VOLUMES.to_vec();
    let now = tray::percent(v.volume);
    if let Err(at) = volumes.binary_search(&now) {
        volumes.insert(at, now);
    }
    let selected = volumes.iter().position(|&p| p == now);
    let label = |p: u32| if p == 100 { tr("Normal").to_string() } else { format!("{p}%") };
    let volumes = volumes.into_iter().map(|p| (label(p), Value::Decimal(p as f64 / 100.0))).collect();
    vec![
        from_menu(tr("Language"), tray::language_menu(m)),
        from_menu(tr("Voice"), tray::voice_menu(m)).note(tr("Pick one to hear it.")),
        from_menu(tr("Speech speed"), tray::speed_menu(m)),
        pick(tr("Volume"), "voice", "volume", selected, volumes),
        from_menu(tr("Speak replies"), tray::speak_menu(m)),
    ]
}

/// How many saved conversations to offer to keep.
const KEEP: [usize; 5] = [10, 25, 50, 100, 500];

fn agent(v: &View) -> Vec<Row> {
    let (m, file) = (v.menu, v.file);
    let mut keep = KEEP.to_vec();
    if let Err(at) = keep.binary_search(&file.history.keep) {
        keep.insert(at, file.history.keep);
    }
    let kept = keep.iter().position(|&n| n == file.history.keep);
    let keep = keep.into_iter().map(|n| (n.to_string(), Value::Number(n as i64))).collect();
    let screen = [
        (tr("Ask each time").to_string(), Value::Word("ask")),
        (tr("Always").to_string(), Value::Word("always")),
        (tr("Never").to_string(), Value::Word("off")),
    ];
    let screen_now = match file.context.screen_tool {
        ScreenTool::Ask => 0,
        ScreenTool::Always => 1,
        ScreenTool::Off => 2,
    };
    let forget = Choice { label: tr("Forget memories").into(), enabled: true, to: Some(Change::Do(Command::Forget)) };
    vec![
        from_menu(tr("Agent"), tray::agent_menu(m)),
        from_menu(tr("Model"), tray::choice_menu(tr("Model"), m.choices.model.as_ref(), |v| Command::Model { value: Some(v) })),
        from_menu(tr("Mode"), tray::choice_menu(tr("Mode"), m.choices.mode.as_ref(), |v| Command::Mode { value: Some(v) })),
        saved(tr("Say what it's doing"), file.agent.updates, "agent", "updates")
            .note(tr("What it's looking up, and how longer work is going.")),
        saved(tr("Remember things about me"), file.memory(), "agent", "memory"),
        Row::new("", Control::Buttons(vec![forget])),
        saved(tr("Save conversations"), file.history.save, "history", "save"),
        pick(tr("Conversations to keep"), "history", "keep", kept, keep).enabled(file.history.save),
        saved(tr("Tell it which window I'm in"), file.context.window, "context", "window")
            .note(tr("The app, its title, and any text you've selected.")),
        pick(tr("Let it look at my screen"), "context", "screen_tool", Some(screen_now), screen.into()),
    ]
}

fn look(v: &View) -> Vec<Row> {
    let (m, ui) = (v.menu, &v.file.ui);
    let icons = [
        (tr("Custard fish").to_string(), Value::Word("custard-fish")),
        (tr("Fishbone").to_string(), Value::Word("fishbone")),
        (tr("Fez").to_string(), Value::Word("fez")),
    ];
    let icon = match ui.tray_icon {
        TrayIcon::CustardFish => 0,
        TrayIcon::Fishbone => 1,
        TrayIcon::Fez => 2,
    };
    let mut rows = vec![from_menu(tr("Style"), tray::style_menu(m))];
    // macOS and Windows: the popup follows the system's colours.
    if cfg!(target_os = "linux") {
        rows.push(from_menu(tr("Colours"), tray::palette_menu(m)));
    }
    let position = from_menu(tr("Position"), tray::position_menu(m));
    rows.push(if m.placed { position } else { position.note(&sentence(tr("set by the desktop"))) });
    rows.push(pick(tr("Tray icon"), "ui", "tray_icon", Some(icon), icons.into()));
    // macOS sees to it by itself.
    if !cfg!(target_os = "macos") {
        // "dark" is for a dark bar.
        let themes = [
            (tr("As the system").to_string(), Value::Word("auto")),
            (tr("White").to_string(), Value::Word("dark")),
            (tr("Black").to_string(), Value::Word("light")),
        ];
        let theme = match ui.theme {
            ThemePref::Auto => 0,
            ThemePref::Dark => 1,
            ThemePref::Light => 2,
        };
        let row = pick(tr("Tray icon colour"), "ui", "theme", Some(theme), themes.into());
        rows.push(if cfg!(target_os = "linux") { row.note(tr("White also makes the app's own colours dark; black, light.")) } else { row });
    }
    rows.push(
        saved(tr("Tell me when a reply is ready"), ui.notify_when_hidden, "ui", "notify_when_hidden")
            .note(tr("With a notification, while the popup is closed.")),
    );
    rows
}

fn keys(k: &KeysConfig) -> Vec<Row> {
    let row = |label: &str, value: &str, key| Row::new(label, Control::Text { value: value.trim().into(), to: Change::Key(key) });
    let how = if cfg!(target_os = "linux") {
        tr("Your desktop holds these keys: after a change here, run fsc setup-keys in a terminal.")
    } else {
        tr("Write them like alt+shift+a, or leave one empty for no key.")
    };
    vec![
        row(tr("Type a question"), &k.type_key, "type").note(how),
        row(tr("Talk"), &k.talk, "talk").note(tr("Hold it while you talk, or tap it.")),
        row(tr("Ask about a part of the screen"), &k.look, "look"),
        row(tr("Dictate into the app I'm in"), &k.dictate, "dictate"),
        row(tr("Read the selected text aloud"), &k.read, "read"),
    ]
}

fn computer(v: &View) -> Vec<Row> {
    let m = v.menu;
    let version = fill("Version {v}", &[("v", env!("CARGO_PKG_VERSION"))]);
    // Windows: elsewhere a package manager updates it.
    let update = if cfg!(windows) { vec![button(tray::update_item(&m.update))] } else { vec![] };
    let mut rows = vec![Row::new(&version, Control::Buttons(update))];
    if cfg!(windows) {
        rows.push(saved(tr("Look for updates every day"), v.file.updates.check, "updates", "check"));
    }
    let open = Choice { label: tr("Open the file").into(), enabled: true, to: Some(Change::OpenFile) };
    rows.extend([
        Row::new(tr("Speech models"), Control::Buttons(vec![button(tray::analyze_item(m.analyzing))]))
            .note(tr("Finds out which ones this computer is fast enough for.")),
        Row::new(tr("Help make it faster"), Control::Buttons(vec![button(tray::report_item(m.report))]))
            .note(tr("You see all of it before it's sent.")),
        Row::new(tr("All settings"), Control::Buttons(vec![open]))
            .note(tr("There are more in the settings file, each with a note.")),
    ]);
    rows
}

/// Whether the settings file holds something that what's `running` only
/// takes at its next start. (The rest is taken at once: `controller::settings`.)
pub fn needs_restart(running: &Config, file: &Config) -> bool {
    running.ui.theme != file.ui.theme
        || running.agent.updates != file.agent.updates
        || running.memory() != file.memory()
        // Turned off, it's refused at once; its tool comes back at a start.
        || (running.context.screen_tool == ScreenTool::Off && file.context.screen_tool != ScreenTool::Off)
        || (cfg!(windows) && running.updates.check != file.updates.check)
        // On Linux the desktop holds them.
        || (!cfg!(target_os = "linux") && running.keys != file.keys)
}

/// `spec`, typed for the key `which`: as it's to be saved, or what's wrong.
pub fn check_key(which: &str, spec: &str, now: &KeysConfig) -> Result<String, String> {
    #[cfg(target_os = "linux")]
    use fsc_core::keys::Keys;
    // There, what can be bound is what the app itself can.
    #[cfg(not(target_os = "linux"))]
    use crate::hotkeys::Keys;
    let spec = spec.trim().to_lowercase();
    if spec.is_empty() {
        return Ok(spec);
    }
    let bad = || fill("{key} can't be used. Write it like alt+shift+a.", &[("key", &spec)]);
    let keys = Keys::parse(&spec).filter(|k| !k.is_typing()).ok_or_else(bad)?;
    let others = [("type", &now.type_key), ("talk", &now.talk), ("look", &now.look), ("dictate", &now.dictate), ("read", &now.read)];
    if others.iter().any(|(name, other)| *name != which && Keys::parse(other).as_ref() == Some(&keys)) {
        return Err(fill("{key} is already used for something else here.", &[("key", &spec)]));
    }
    Ok(spec)
}

/// The changes the window's controls make, by number. Numbers are never used
/// again for another: a list that's open is kept as it was, and must still do
/// what it says.
#[derive(Default)]
pub struct Acts(Vec<Change>);

impl Acts {
    fn number(&mut self, c: Option<Change>) -> i64 {
        let Some(c) = c else { return -1 };
        let at = self.0.iter().position(|x| *x == c).unwrap_or_else(|| {
            self.0.push(c);
            self.0.len() - 1
        });
        at as i64
    }

    pub fn get(&self, act: i32) -> Option<Change> {
        usize::try_from(act).ok().and_then(|i| self.0.get(i)).cloned()
    }

    /// The window's content for `SettingsWindow.qml`.
    pub fn json(&mut self, pages: Vec<Page>, restart: bool) -> String {
        let pages: Vec<Json> = pages
            .into_iter()
            .map(|p| json!({ "title": p.title, "rows": p.rows.into_iter().map(|r| self.row(r)).collect::<Vec<_>>() }))
            .collect();
        json!({ "pages": pages, "restart": restart }).to_string()
    }

    fn row(&mut self, r: Row) -> Json {
        let mut choices = |list: Vec<Choice>| -> Vec<Json> {
            list.into_iter().map(|c| json!({ "label": c.label, "enabled": c.enabled && c.to.is_some(), "act": self.number(c.to) })).collect()
        };
        let mut row = match r.control {
            Control::Switch { on, to } => json!({ "kind": "switch", "on": on, "act": self.number(Some(to)) }),
            Control::Pick { selected, options } => {
                json!({ "kind": "pick", "selected": selected.map_or(-1, |i| i as i64), "options": choices(options) })
            }
            Control::Text { value, to } => json!({ "kind": "text", "value": value, "act": self.number(Some(to)) }),
            Control::Buttons(list) => json!({ "kind": "buttons", "options": choices(list) }),
        };
        row["label"] = json!(r.label);
        row["note"] = json!(r.note);
        row["enabled"] = json!(r.enabled);
        row["fresh"] = json!(r.fresh);
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tray_menu::UpdateShown;
    use fsc_audio::Microphone;

    fn shown(cfg: &Config, change: impl FnOnce(&mut MenuState), mics: &Mics) -> Vec<Page> {
        let mut m = MenuState::new(cfg);
        (m.my_voice, m.report) = (false, Default::default());
        change(&mut m);
        pages(&View { menu: &m, muted: false, mics, file: cfg, volume: cfg.voice.volume, distant: 5.0 })
    }

    fn row<'a>(pages: &'a [Page], label: &str) -> &'a Row {
        pages.iter().flat_map(|p| &p.rows).find(|r| r.label == label).unwrap_or_else(|| panic!("no {label}"))
    }

    #[test]
    fn pages_keep_their_rows_whatever_the_state() {
        let mut cfg = Config::default();
        let shape = |p: &[Page]| -> Vec<Vec<std::mem::Discriminant<Control>>> {
            p.iter().map(|p| p.rows.iter().map(|r| std::mem::discriminant(&r.control)).collect()).collect()
        };
        let before = shape(&shown(&cfg, |_| {}, &Mics::default()));
        cfg.history.save = true;
        cfg.history.keep = 7;
        cfg.voice.volume = 1.4;
        cfg.voice.ignore_quieter_by = 0.0;
        cfg.ui.surface = fsc_core::config::Surface::Layer;
        let mics = Mics { now: vec![Microphone { id: "7".into(), name: "USB".into() }], ..Default::default() };
        let after = shown(
            &cfg,
            |m| {
                (m.my_voice, m.analyzing, m.live_text, m.live_fetching) = (true, true, true, Some(4));
                m.update = UpdateShown::Available("9.0.0".into());
                m.mic = "gone".into();
            },
            &mics,
        );
        assert_eq!(shape(&after), before);
        // What's in use is listed, though it's not one that's offered.
        let picked = |label| match &row(&after, label).control {
            Control::Pick { selected, options } => options[selected.unwrap()].label.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!((picked("Conversations to keep"), picked("Volume")), ("7".into(), "140%".into()));
    }

    #[test]
    fn a_switch_turns_to_what_it_isnt() {
        let cfg = Config::default();
        let p = shown(&cfg, |_| {}, &Mics::default());
        let to = |label| match &row(&p, label).control {
            Control::Switch { on, to } => (*on, to.clone()),
            other => panic!("{other:?}"),
        };
        assert_eq!(to("Save conversations"), (false, Change::Save("history", "save", Value::On(true))));
        assert_eq!(to("Talk over a reply to stop it"), (true, Change::Save("voice", "interrupt", Value::On(false))));
        assert_eq!(to("Ignore distant voices"), (true, Change::Save("voice", "ignore_quieter_by", Value::Decimal(0.0))));
        // Back to the level it had, not the usual one.
        let mut off = cfg.clone();
        off.voice.ignore_quieter_by = 0.0;
        let on = Change::Save("voice", "ignore_quieter_by", Value::Decimal(5.0));
        assert_eq!(row(&shown(&off, |_| {}, &Mics::default()), "Ignore distant voices").control, Control::Switch { on: false, to: on });
        assert_eq!(to("Listen for the wake phrase"), (true, Change::Do(Command::Mute { on: Some(true) })));
        assert!(!row(&p, "Whose voice counts").enabled && !row(&p, "Conversations to keep").enabled);
    }

    /// Every word the window can save is one the settings file takes, for
    /// the setting it's saved as.
    #[test]
    fn what_it_saves_can_be_read_back() {
        let p = shown(&Config::default(), |_| {}, &Mics::default());
        let mut n = 0;
        let mut check = |c: &Change| {
            let Change::Save(table, key, value) = c else { return };
            let value = match value {
                Value::On(b) => b.to_string(),
                Value::Number(i) => i.to_string(),
                Value::Decimal(f) => format!("{f:?}"),
                Value::Word(w) => format!("{w:?}"),
            };
            toml::from_str::<Config>(&format!("[{table}]\n{key} = {value}")).unwrap_or_else(|e| panic!("{e}"));
            // A setting there is: unknown ones are let through when read.
            let example = include_str!("../../../packaging/config.example.toml");
            let own = example.split(&format!("\n[{table}]")).nth(1).unwrap().split("\n[").next().unwrap();
            assert!(own.lines().any(|l| l.trim_start_matches(['#', ' ']).starts_with(&format!("{key} ="))), "[{table}] {key}");
            n += 1;
        };
        for r in p.iter().flat_map(|p| &p.rows) {
            match &r.control {
                Control::Switch { to, .. } | Control::Text { to, .. } => check(to),
                Control::Pick { options, .. } | Control::Buttons(options) => options.iter().filter_map(|o| o.to.as_ref()).for_each(&mut check),
            }
        }
        assert!(n > 25, "{n}");
    }

    #[test]
    fn it_says_when_a_restart_is_due() {
        let running = Config::default();
        let due = |change: fn(&mut Config)| {
            let mut file = running.clone();
            change(&mut file);
            needs_restart(&running, &file)
        };
        assert!(!due(|_| {}));
        assert!(due(|c| c.ui.theme = ThemePref::Light));
        assert!(due(|c| c.agent.memory = Some(false)));
        assert!(!due(|c| c.agent.memory = Some(true))); // as it is by default
        assert!(!due(|c| c.voice.conversation = false));
        assert!(!due(|c| c.context.screen_tool = ScreenTool::Off));
        assert_eq!(due(|c| c.keys.talk = "alt+z".into()), !cfg!(target_os = "linux"));
    }

    #[test]
    fn keys_are_checked() {
        let now = KeysConfig::default();
        assert_eq!(check_key("talk", " Alt+Z ", &now), Ok("alt+z".into()));
        assert_eq!(check_key("talk", "", &now), Ok(String::new()));
        // As it is.
        assert_eq!(check_key("talk", &now.talk, &now), Ok(now.talk.clone()));
        assert!(check_key("talk", "a", &now).is_err());
        assert!(check_key("talk", "alt+banana", &now).is_err());
        // The one that opens the popup, written another way.
        assert!(check_key("talk", "option+a", &now).unwrap_err().contains("already used"));
        // More can be bound where the app does it itself.
        for key in ["ctrl+alt+up", "alt+enter", "ctrl+["] {
            assert_eq!(check_key("talk", key, &now).is_ok(), !cfg!(target_os = "linux"), "{key}");
        }
        // Read as a key, but no system has it.
        assert!(check_key("talk", "alt+fnlock", &now).is_err());
        assert!(check_key("talk", "shift+up", &now).is_err() && check_key("talk", "f9", &now).is_ok());
    }

    #[test]
    fn a_number_keeps_its_meaning() {
        let cfg = Config::default();
        let mut acts = Acts::default();
        let read = |json: String| -> Json { serde_json::from_str(&json).unwrap() };
        let find = |v: &Json, label: &str| {
            let mut rows = v["pages"].as_array().unwrap().iter().flat_map(|p| p["rows"].as_array().unwrap());
            rows.find(|r| r["label"] == label).cloned().unwrap()
        };
        let v = read(acts.json(shown(&cfg, |_| {}, &Mics::default()), false));
        let mic = find(&v, "Microphone")["options"][0]["act"].clone();
        let was = acts.get(mic.as_i64().unwrap() as i32);
        assert_eq!(was, Some(Change::Do(Command::Mic { name: Some(String::new()) })));
        let mics = Mics { now: vec![Microphone { id: "7".into(), name: "USB".into() }], ..Default::default() };
        let v = read(acts.json(shown(&cfg, |_| {}, &mics), true));
        assert_eq!((find(&v, "Microphone")["options"][0]["act"].clone(), &v["restart"]), (mic, &json!(true)));
        // The agent hasn't said what models it has: nothing to choose.
        assert_eq!((&find(&v, "Model")["options"][0]["act"], &find(&v, "Model")["enabled"]), (&json!(-1), &json!(false)));
        assert_eq!((acts.get(-1), acts.get(10_000)), (None, None));
    }
}
