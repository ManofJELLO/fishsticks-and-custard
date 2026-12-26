//! The tray menu as plain data, for every platform: what each item says,
//! which is chosen, what's greyed out, and the command each one sends. The
//! Linux tray (StatusNotifierItem) and the Qt one (the macOS menu bar) both
//! show this, so they can't drift apart.
//!
//! The menu keeps its length and order whatever happens: items are greyed
//! out, never added or removed (a menu that shifts under the pointer sets up
//! a misclick).

use std::collections::HashMap;

use fsc_audio::Microphone;
use fsc_core::agent::{Choices, Select};
use fsc_core::config::{AgentKind, Anchor, Config, PaletteSource, SpeakMode, Style};
use fsc_core::ipc::Command;
use fsc_core::ui_text::{fill, lower, tr};

use crate::icon::IconState;

/// What the menu shows beyond the basics: the agents, and the models and
/// modes the current one offers.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuState {
    /// What to say to it (`voice.wake_phrase`).
    pub wake_phrase: String,
    pub agent: AgentKind,
    /// Which agents are installed, in `AgentKind::ALL` order.
    pub agents: [bool; AgentKind::ALL.len()],
    pub choices: Choices,
    /// `voice.input_device`: "" is the system's default mic.
    pub mic: String,
    /// That mic is named but not connected (said in the tooltip).
    pub mic_missing: bool,
    pub speak: SpeakMode,
    /// Where the popup's colours come from (Linux only: macOS follows the system).
    pub palette: PaletteSource,
    /// How the popup is drawn.
    pub style: Style,
    /// Where it sits, and whether that's ours to say (`UiConfig::placed`;
    /// else the desktop places it, and the Position menu is greyed out).
    pub anchor: Anchor,
    pub placed: bool,
    /// The language's code (`fsc_core::lang`).
    pub language: &'static str,
    /// The Piper voice in use, and one being downloaded (percent).
    pub voice: String,
    pub fetching: Option<(String, u32)>,
    /// How fast it talks, in percent.
    pub speed: u32,
    /// The user's voice is learned (`fsc my-voice`).
    pub my_voice: bool,
    /// `voice.live_text`, and its model's download (percent).
    pub live_text: bool,
    pub live_fetching: Option<u32>,
    /// Windows: where looking for a newer version has got to.
    pub update: UpdateShown,
    /// Whether a performance report can be sent now.
    pub report: ReportShown,
    /// It's finding out how fast this PC is.
    pub analyzing: bool,
}

/// The performance report item's state (`report_item`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum ReportShown {
    #[default]
    Ready,
    /// One is being gathered or sent.
    Busy,
    /// As many as a day allows have gone.
    Enough,
}

/// The Windows update item's state (`update_item`).
#[derive(Debug, Clone, PartialEq, Default)]
pub enum UpdateShown {
    /// Not looked yet ([updates] check is off): offers to look.
    #[default]
    Unchecked,
    Checking,
    /// This is the newest version.
    Current,
    /// Looking failed: offers to try again.
    Failed,
    /// This version is newer, and choosing the item installs it.
    Available(String),
    /// Newer, but Scoop installed FSC, so Scoop updates it.
    Scoop(String),
    /// Downloading it (percent).
    Downloading(String, u32),
    /// Downloaded: fscd is about to quit for the swap.
    Installing(String),
}

impl MenuState {
    pub fn new(cfg: &Config) -> Self {
        Self {
            wake_phrase: cfg.voice.wake_phrase.clone(),
            agent: cfg.agent.backend,
            agents: AgentKind::ALL.map(|k| cfg.available(k)),
            choices: Choices::default(),
            mic: cfg.voice.input_device.clone(),
            mic_missing: false,
            speak: cfg.voice.speak,
            palette: cfg.ui.palette,
            style: cfg.ui.style,
            anchor: cfg.ui.anchor,
            placed: cfg.ui.placed(),
            language: cfg.voice.spoken().code,
            voice: cfg.voice.voice(),
            fetching: None,
            speed: percent(cfg.voice.speech_rate),
            my_voice: fsc_audio::voice_learned().is_some(),
            live_text: cfg.voice.live_text,
            live_fetching: None,
            update: UpdateShown::default(),
            report: if fsc_core::perf::Sent::read().enough() { ReportShown::Enough } else { ReportShown::Ready },
            analyzing: false,
        }
    }
}

pub enum TrayUpdate {
    Icon(IconState),
    Menu(Box<MenuState>),
}

/// The microphones to list: those connected now, and every one seen while
/// running (id -> name), to name a chosen one that's gone.
#[derive(Default, Clone)]
pub struct Mics {
    pub now: Vec<Microphone>,
    pub seen: HashMap<String, String>,
}

impl Mics {
    /// Take a new list. False if it's the same as before.
    pub fn update(&mut self, now: Vec<Microphone>) -> bool {
        self.seen.extend(now.iter().map(|m| (m.id.clone(), m.name.clone())));
        if now == self.now {
            return false;
        }
        self.now = now;
        true
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// A line to read, not to choose.
    Header { label: String },
    Action { label: String, icon: &'static str, enabled: bool, cmd: Command },
    Check { label: String, checked: bool, cmd: Command },
    /// A submenu of options, one of them chosen (if any). Options without
    /// a command are notes ("Not loaded yet"), shown greyed out.
    Choice { label: String, icon: &'static str, enabled: bool, selected: Option<usize>, options: Vec<Opt> },
    Separator,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Opt {
    pub label: String,
    pub enabled: bool,
    pub cmd: Option<Command>,
}

impl Opt {
    fn new(label: impl Into<String>, cmd: Command) -> Self {
        Self { label: label.into(), enabled: true, cmd: Some(cmd) }
    }
}

/// The tray icon's tooltip: what it's doing, and what's wrong.
pub fn tooltip(st: &IconState, mic_missing: bool) -> String {
    let mut desc = lower(tr(st.phase.label()));
    if st.muted {
        desc = format!("{desc} · {}", tr("wake word muted"));
    }
    if mic_missing {
        desc = format!("{desc} · {}", tr("microphone not connected"));
    }
    desc
}

/// The whole menu, top to bottom.
pub fn items(muted: bool, m: &MenuState, mics: &Mics) -> Vec<Item> {
    let action = |label: &str, icon, cmd| Item::Action { label: label.into(), icon, enabled: true, cmd };
    let mut items = vec![
        // First, so a right click says what to say to it.
        Item::Header { label: titled("Wake phrase", &format!("“{}”", m.wake_phrase.trim())) },
        Item::Separator,
        action(tr("Type…"), "input-keyboard-symbolic", Command::Type),
        action(tr("Talk"), "audio-input-microphone-symbolic", Command::Listen),
        Item::Separator,
        Item::Check { label: tr("Mute wake word").into(), checked: muted, cmd: Command::Mute { on: None } },
        mic_menu(m, mics),
        speak_menu(m),
        language_menu(m),
        voice_menu(m),
        speed_menu(m),
        my_voice_menu(m),
        live_text_item(m),
        Item::Separator,
        agent_menu(m),
        choice_menu(tr("Model"), m.choices.model.as_ref(), |v| Command::Model { value: Some(v) }),
        choice_menu(tr("Mode"), m.choices.mode.as_ref(), |v| Command::Mode { value: Some(v) }),
        action(tr("New conversation"), "", Command::New),
        action(tr("Forget memories"), "edit-clear-history-symbolic", Command::Forget),
        Item::Separator,
        position_menu(m),
        style_menu(m),
        action(tr("Settings…"), "preferences-system-symbolic", Command::Settings { own: false }),
        report_item(m.report),
        analyze_item(m.analyzing),
        action(tr("Restart"), "view-refresh-symbolic", Command::Restart),
        action(tr("Quit"), "", Command::Quit),
    ];
    // macOS and Windows: the popup follows the system's colours.
    if cfg!(target_os = "linux") {
        let settings = items.len() - 5;
        items.insert(settings, palette_menu(m));
    }
    // Windows: no package manager updates the zip (see `fsc_core::update`).
    if cfg!(windows) {
        let restart = items.len() - 2;
        items.insert(restart, update_item(&m.update));
    }
    items
}

/// "Send performance report…", greyed out while one is on its way and once a
/// day's have gone.
pub fn report_item(r: ReportShown) -> Item {
    let label = if r == ReportShown::Enough { tr("Performance report: limit reached today") } else { tr("Send performance report…") };
    Item::Action { label: label.into(), icon: "document-send-symbolic", enabled: r == ReportShown::Ready, cmd: Command::SendReport }
}

/// "Analyze PC", greyed out while it does.
pub fn analyze_item(busy: bool) -> Item {
    let label = if busy { tr("Analyzing PC…") } else { tr("Analyze PC") };
    Item::Action { label: label.into(), icon: "computer-symbolic", enabled: !busy, cmd: Command::Analyze }
}

/// Windows: "Update to 0.16.6…" when there's a newer version, else greyed
/// out saying where things stand. Always there, so the menu keeps its shape.
pub fn update_item(u: &UpdateShown) -> Item {
    let current = env!("CARGO_PKG_VERSION");
    let (label, enabled) = match u {
        UpdateShown::Unchecked => (tr("Check for updates").to_string(), true),
        UpdateShown::Checking => (tr("Checking for updates…").to_string(), false),
        UpdateShown::Current => (fill("Up to date ({v})", &[("v", current)]), false),
        UpdateShown::Failed => (tr("Couldn't check for updates: try again").to_string(), true),
        UpdateShown::Available(v) => (fill("Update to {v}…", &[("v", v)]), true),
        UpdateShown::Scoop(v) => (fill("{v} is out: run scoop update", &[("v", v)]), false),
        UpdateShown::Downloading(v, pct) => (fill("Updating to {v} · {pct}%", &[("v", v), ("pct", &pct.to_string())]), false),
        UpdateShown::Installing(v) => (fill("Updating to {v} · restarting", &[("v", v)]), false),
    };
    let install = matches!(u, UpdateShown::Available(_));
    Item::Action { label, icon: "system-software-update-symbolic", enabled, cmd: Command::Update { install } }
}

/// Position ▸ Top left / Top / Top right / Left / Center / ... Greyed out
/// where the desktop places the popup.
pub fn position_menu(m: &MenuState) -> Item {
    let selected = Anchor::ALL.iter().position(|&a| a == m.anchor);
    let options = Anchor::ALL
        .iter()
        .map(|a| Opt { label: tr(a.name()).into(), enabled: m.placed, cmd: Some(Command::Position { anchor: Some(a.key().into()) }) })
        .collect();
    let label = titled("Position", if m.placed { tr(m.anchor.name()) } else { tr("set by the desktop") });
    Item::Choice { label, icon: "view-restore-symbolic", enabled: m.placed, selected: selected.filter(|_| m.placed), options }
}

/// Style ▸ Original / Neumorphic / Neubrutalism / Acrylic.
pub fn style_menu(m: &MenuState) -> Item {
    let selected = Style::ALL.iter().position(|&s| s == m.style).unwrap_or(0);
    let options = Style::ALL.iter().map(|s| Opt::new(tr(s.name()), Command::Style { name: Some(s.key().into()) })).collect();
    choice(titled("Style", tr(m.style.name())), "preferences-desktop-appearance-symbolic", Some(selected), options)
}

/// Colours ▸ Qt theme / GTK theme / App's own.
pub fn palette_menu(m: &MenuState) -> Item {
    let selected = PaletteSource::ALL.iter().position(|&s| s == m.palette).unwrap_or(0);
    let options =
        PaletteSource::ALL.iter().map(|s| Opt::new(tr(s.name()), Command::Palette { source: Some(s.key().into()) })).collect();
    choice(titled("Colours", tr(m.palette.name())), "preferences-desktop-theme-symbolic", Some(selected), options)
}

/// "Title: value", the title in the language shown.
fn titled(title: &str, value: &str) -> String {
    format!("{}: {value}", tr(title))
}

fn choice(label: String, icon: &'static str, selected: Option<usize>, options: Vec<Opt>) -> Item {
    Item::Choice { label, icon, enabled: true, selected, options }
}

/// Agent ▸ Claude / Codex / Antigravity / OpenCode (/ Custom): the ones not
/// installed are greyed out, a custom one only shows when it's set up.
pub fn agent_menu(m: &MenuState) -> Item {
    let shown: Vec<(AgentKind, bool)> = AgentKind::ALL
        .into_iter()
        .zip(m.agents)
        .filter(|&(k, ok)| k != AgentKind::Acp || ok || k == m.agent)
        .collect();
    let selected = shown.iter().position(|&(k, _)| k == m.agent).unwrap_or(0);
    let options = shown
        .iter()
        .map(|&(k, ok)| Opt {
            label: if ok { tr(k.name()).into() } else { fill("{name} (not installed)", &[("name", tr(k.name()))]) },
            enabled: ok || k == m.agent,
            cmd: Some(Command::Agent { backend: Some(k.key().into()) }),
        })
        .collect();
    choice(titled("Agent", tr(m.agent.name())), "system-users-symbolic", Some(selected), options)
}

/// Model ▸ or Mode ▸: the current agent's options. Always there, so the
/// menu keeps its length and order; greyed out until the agent has said
/// what it offers (while it starts, or if it offers none).
pub fn choice_menu(title: &str, sel: Option<&Select>, cmd: fn(String) -> Command) -> Item {
    let Some(sel) = sel.filter(|s| !s.options.is_empty()) else {
        return Item::Choice {
            label: format!("{title}: {}", tr("not loaded")),
            icon: "",
            enabled: false,
            selected: None,
            options: vec![Opt { label: tr("Not loaded yet").into(), enabled: false, cmd: None }],
        };
    };
    let selected = sel.options.iter().position(|o| o.id == sel.current);
    let options = sel.options.iter().map(|o| Opt::new(o.name.clone(), cmd(o.id.clone()))).collect();
    choice(format!("{title}: {}", sel.current_name()), "", selected, options)
}

/// Microphone ▸ System default / each mic there is. A saved mic that isn't
/// plugged in stays listed (and chosen) so you can see why.
pub fn mic_menu(m: &MenuState, mics: &Mics) -> Item {
    let current = m.mic.trim();
    let set = |v: String| Command::Mic { name: Some(v) };
    let mut options = vec![Opt::new(tr("System default"), set(String::new()))];
    options.extend(mics.now.iter().map(|x| Opt::new(x.name.clone(), set(fsc_audio::device_setting(&x.id)))));
    let selected = if current.is_empty() || current.eq_ignore_ascii_case("default") {
        0
    } else {
        match fsc_audio::which_mic(current, &mics.now) {
            Some(x) => mics.now.iter().position(|y| y.id == x.id).map_or(0, |i| i + 1),
            None => {
                let id = current.strip_prefix("pipewire:").unwrap_or(current);
                let name = mics.seen.get(id).map(String::as_str).unwrap_or(id);
                options.push(Opt::new(fill("{name} (not connected)", &[("name", name)]), set(current.to_string())));
                options.len() - 1
            }
        }
    };
    let title = titled("Microphone", &options[selected].label);
    choice(title, "audio-input-microphone-symbolic", Some(selected), options)
}

/// Language ▸ each language, in its own name.
pub fn language_menu(m: &MenuState) -> Item {
    let langs = &fsc_core::lang::LANGUAGES;
    let selected = langs.iter().position(|l| l.code == m.language).unwrap_or(0);
    let options = langs
        .iter()
        .map(|l| {
            let label = if l.native == l.name { l.native.into() } else { format!("{} · {}", l.native, l.name) };
            Opt::new(label, Command::Language { code: Some(l.code.into()) })
        })
        .collect();
    choice(titled("Language", langs[selected].native), "preferences-desktop-locale-symbolic", Some(selected), options)
}

/// Voice ▸ the language's voices; ones still to download say how big.
pub fn voice_menu(m: &MenuState) -> Item {
    let mut keys: Vec<String> = fsc_core::voices::for_language(m.language).map(|v| v.key.to_string()).collect();
    if !keys.contains(&m.voice) {
        keys.push(m.voice.clone()); // set by hand in config.toml
    }
    let fetching = |key: &str| m.fetching.as_ref().filter(|(v, _)| v == key).map(|(_, pct)| *pct);
    // In the list, what a voice's licence limits it to (the title has no room).
    let label = |key: &str, terms: bool| -> String {
        let info = fsc_core::voices::find(key);
        let mut name = info.map(|v| v.label.replace("high quality", tr("high quality"))).unwrap_or_else(|| key.to_string());
        if let Some(v) = info.filter(|v| terms && !v.terms.is_empty()) {
            name = format!("{name} · {}", tr(v.terms));
        }
        match (fetching(key), info) {
            (Some(pct), _) => format!("{name} · {}", fill("downloading {pct}%", &[("pct", &pct.to_string())])),
            (None, Some(v)) if !fsc_core::models::has_voice(key) => format!("{name} · {} MB", v.mb),
            _ => name,
        }
    };
    let selected = keys.iter().position(|k| *k == m.voice).unwrap_or(0);
    let options = keys.iter().map(|k| Opt::new(label(k, true), Command::Voice { name: Some(k.clone()) })).collect();
    choice(titled("Voice", &label(&m.voice, false)), "audio-speakers-symbolic", Some(selected), options)
}

/// `voice.speech_rate` as the menu and `fsc speed` say it.
pub fn percent(rate: f32) -> u32 {
    (rate * 100.0).round() as u32
}

/// The speeds the menu offers, in percent.
const SPEEDS: [u32; 8] = [50, 75, 90, 100, 110, 125, 150, 200];

/// Speech speed ▸ 50% … 200%, and the one in use if it's another ("faster"
/// and "slower", said aloud, go in steps of their own).
pub fn speed_menu(m: &MenuState) -> Item {
    let mut speeds = SPEEDS.to_vec();
    if let Err(at) = speeds.binary_search(&m.speed) {
        speeds.insert(at, m.speed);
    }
    let label = |s: u32| if s == 100 { tr("Normal").to_string() } else { format!("{s}%") };
    let options = speeds.iter().map(|&s| Opt::new(label(s), Command::Speed { percent: Some(s) })).collect();
    let selected = speeds.iter().position(|&s| s == m.speed);
    choice(titled("Speech speed", &label(m.speed)), "media-seek-forward-symbolic", selected, options)
}

/// My voice ▸ Learn my voice… / Forget it: always both, the second greyed
/// out until there's a voice to forget.
fn my_voice_menu(m: &MenuState) -> Item {
    let cmd = |a: &str| Some(Command::MyVoice { action: Some(a.into()) });
    let options = vec![
        Opt { label: if m.my_voice { tr("Learn it again…") } else { tr("Learn my voice…") }.into(), enabled: true, cmd: cmd("learn") },
        Opt { label: tr("Forget it").into(), enabled: m.my_voice, cmd: cmd("forget") },
    ];
    let label = titled("My voice", if m.my_voice { tr("only mine counts") } else { tr("not learned") });
    choice(label, "avatar-default-symbolic", None, options)
}

/// Live text, ticked when on; says when its model is coming, or when the
/// language has none.
pub fn live_text_item(m: &MenuState) -> Item {
    let label = match m.live_fetching {
        Some(pct) => fill("Live text (downloading {pct}%)", &[("pct", &pct.to_string())]),
        None if m.live_text && !fsc_core::models::LIVE_LANGUAGES.contains(&m.language) => tr("Live text (not in this language)").into(),
        None => tr("Live text").into(),
    };
    Item::Check { label, checked: m.live_text, cmd: Command::LiveText { on: None } }
}

/// Speak replies ▸ When I talk / Always / Never.
pub fn speak_menu(m: &MenuState) -> Item {
    let selected = SpeakMode::ALL.iter().position(|&s| s == m.speak).unwrap_or(0);
    let options = SpeakMode::ALL.iter().map(|s| Opt::new(tr(s.name()), Command::Speak { mode: Some(s.key().into()) })).collect();
    choice(titled("Speak replies", tr(m.speak.name())), "audio-volume-high-symbolic", Some(selected), options)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> MenuState {
        MenuState {
            wake_phrase: "custard fish".into(),
            agent: AgentKind::Claude,
            agents: AgentKind::ALL.map(|k| k == AgentKind::Claude),
            choices: Choices::default(),
            mic: String::new(),
            mic_missing: false,
            speak: SpeakMode::Voice,
            palette: PaletteSource::Qt,
            style: Style::Original,
            anchor: Anchor::Top,
            placed: true,
            language: "en",
            voice: "en_GB-alan-medium".into(),
            fetching: None,
            speed: 100,
            my_voice: false,
            live_text: false,
            live_fetching: None,
            update: UpdateShown::Unchecked,
            report: ReportShown::Ready,
            analyzing: false,
        }
    }

    #[test]
    fn the_update_item_installs_only_when_theres_a_version_to_install() {
        let item = |u| match update_item(&u) {
            Item::Action { label, enabled, cmd, .. } => (label, enabled, cmd),
            _ => panic!(),
        };
        assert_eq!(item(UpdateShown::Available("9.0.0".into())), ("Update to 9.0.0…".into(), true, Command::Update { install: true }));
        assert_eq!(item(UpdateShown::Unchecked), ("Check for updates".into(), true, Command::Update { install: false }));
        assert!(item(UpdateShown::Failed).1);
        for greyed in [UpdateShown::Checking, UpdateShown::Current, UpdateShown::Scoop("9.0.0".into()), UpdateShown::Downloading("9.0.0".into(), 40), UpdateShown::Installing("9.0.0".into())] {
            assert!(!item(greyed).1);
        }
        assert_eq!(item(UpdateShown::Current).0, format!("Up to date ({})", env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn the_wake_phrase_heads_the_menu() {
        let head = |m: &MenuState, muted| items(muted, m, &Mics::default()).swap_remove(0);
        let says = |s: &str| Item::Header { label: s.into() };
        let mut m = state();
        assert_eq!(head(&m, false), says("Wake phrase: “custard fish”"));
        // Muted, it's still the phrase; the tick below says it's muted.
        assert_eq!(head(&m, true), says("Wake phrase: “custard fish”"));
        m.wake_phrase = "hey computer".into();
        assert_eq!(head(&m, false), says("Wake phrase: “hey computer”"));
    }

    #[test]
    fn a_report_can_be_sent_only_when_ready() {
        for (r, on, text) in [
            (ReportShown::Ready, true, "Send performance report…"),
            (ReportShown::Busy, false, "Send performance report…"),
            (ReportShown::Enough, false, "Performance report: limit reached today"),
        ] {
            let Item::Action { label, enabled, cmd, .. } = report_item(r) else { panic!() };
            assert_eq!((label.as_str(), enabled, cmd), (text, on, Command::SendReport));
        }
        let all = items(false, &state(), &Mics::default());
        let at = all.iter().position(|i| matches!(i, Item::Action { cmd: Command::Settings { .. }, .. })).unwrap();
        assert_eq!(all[at + 1], report_item(ReportShown::Ready));
        assert_eq!(all[at + 2], analyze_item(false));
    }

    #[test]
    fn the_update_item_sits_above_restart_and_quit_on_windows_only() {
        let all = items(false, &state(), &Mics::default());
        let last = |n: usize| match &all[all.len() - n] {
            Item::Action { cmd, .. } => cmd.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!((last(2), last(1)), (Command::Restart, Command::Quit));
        assert_eq!(matches!(last(3), Command::Update { .. }), cfg!(windows));
    }

    #[test]
    fn the_speed_in_use_is_always_listed() {
        let menu = |speed| match speed_menu(&MenuState { speed, ..state() }) {
            Item::Choice { label, selected, options, .. } => (label, selected.unwrap(), options),
            _ => panic!(),
        };
        let (label, at, options) = menu(100);
        assert_eq!((label.as_str(), at, options.len()), ("Speech speed: Normal", 3, SPEEDS.len()));
        assert_eq!(options[5].cmd, Some(Command::Speed { percent: Some(125) }));
        // As "faster" leaves it, in its place among the others.
        let (label, at, options) = menu(115);
        assert_eq!((label.as_str(), at, options.len()), ("Speech speed: 115%", 5, SPEEDS.len() + 1));
        assert_eq!(options[at].cmd, Some(Command::Speed { percent: Some(115) }));
        assert_eq!(percent(1.15), 115);
    }

    #[test]
    fn the_menu_keeps_its_length_whatever_the_state() {
        let mut m = state();
        let before = items(false, &m, &Mics::default()).len();
        m.mic = "pipewire:42".into();
        m.agents = [true; AgentKind::ALL.len()];
        let mics = Mics { now: vec![Microphone { id: "7".into(), name: "USB".into() }], ..Default::default() };
        m.report = ReportShown::Enough;
        m.analyzing = true;
        m.speed = 115;
        assert_eq!(items(true, &m, &mics).len(), before);
    }

    #[test]
    fn a_missing_mic_stays_listed_and_chosen() {
        let mut m = state();
        m.mic = "pipewire:42".into();
        let mut mics = Mics::default();
        mics.seen.insert("42".into(), "Headset".into());
        let Item::Choice { label, selected, options, .. } = mic_menu(&m, &mics) else { panic!() };
        assert_eq!(label, "Microphone: Headset (not connected)");
        assert_eq!(selected, Some(1));
        assert_eq!(options[1].cmd, Some(Command::Mic { name: Some("pipewire:42".into()) }));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn colours_sit_just_above_settings_on_linux() {
        let all = items(false, &state(), &Mics::default());
        let at = all.iter().position(|i| matches!(i, Item::Action { cmd: Command::Settings { .. }, .. })).unwrap();
        let Item::Choice { label, options, .. } = &all[at - 1] else { panic!("no Colours menu") };
        assert_eq!(label, "Colours: Qt theme");
        assert_eq!(options[1].cmd, Some(Command::Palette { source: Some("gtk".into()) }));
    }

    #[test]
    fn style_sits_above_colours_and_settings() {
        let all = items(false, &state(), &Mics::default());
        let at = all.iter().position(|i| matches!(i, Item::Action { cmd: Command::Settings { .. }, .. })).unwrap();
        let above = if cfg!(target_os = "linux") { 2 } else { 1 };
        let Item::Choice { label, options, .. } = &all[at - above] else { panic!("no Style menu") };
        assert_eq!(label, "Style: Original");
        assert_eq!(options.len(), 4);
        assert_eq!(options[2].cmd, Some(Command::Style { name: Some("neubrutalism".into()) }));
    }

    #[test]
    fn position_sits_above_style_and_greys_out_where_the_desktop_places_it() {
        let all = items(false, &state(), &Mics::default());
        let at = all.iter().position(|i| matches!(i, Item::Choice { label, .. } if label.starts_with("Style"))).unwrap();
        let Item::Choice { label, enabled, selected, options, .. } = &all[at - 1] else { panic!("no Position menu") };
        assert_eq!((label.as_str(), *enabled, *selected), ("Position: Top", true, Some(1)));
        assert_eq!(options.len(), 9);
        assert_eq!(options[8].cmd, Some(Command::Position { anchor: Some("bottom-right".into()) }));

        let mut m = state();
        m.placed = false;
        let menu = items(false, &m, &Mics::default());
        assert_eq!(menu.len(), all.len());
        let Item::Choice { label, enabled, selected, options, .. } = &menu[at - 1] else { panic!("no Position menu") };
        assert_eq!((label.as_str(), *enabled, *selected), ("Position: set by the desktop", false, None));
        assert!(options.iter().all(|o| !o.enabled));
    }

    #[test]
    fn models_are_greyed_until_loaded() {
        let Item::Choice { enabled, options, .. } = choice_menu("Model", None, |v| Command::Model { value: Some(v) }) else {
            panic!()
        };
        assert!(!enabled);
        assert_eq!(options[0].cmd, None);
    }
}
