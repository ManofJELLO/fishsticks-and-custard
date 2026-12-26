//! fscd: the Custard Fish assistant. Tray icon, popup UI, control
//! socket and the agent session, all in one process.
//!
//! Threads: Qt runs on the main thread; tokio (socket, portal, tray, agent)
//! runs on a small worker pool. Everything flows to the UI as `AppEvent`s
//! over one async channel, which `qt::bridge` hands to the `controller` on
//! the Qt thread.

// A tray app, not a console program: started from Explorer or at sign-in,
// Windows opens no console window for it (and closing one won't kill it).
// Its messages go to the log. Debug builds keep the console.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod controller;
mod draw;
mod history;
#[cfg(not(target_os = "linux"))]
mod hotkeys;
mod icon;
mod log;
mod outside;
mod platform;
mod qt;
mod restart;
mod screen;
mod server;
mod settings;
mod speech_text;
mod style;
#[cfg(windows)]
mod taskbar;
#[cfg(target_os = "linux")]
mod gtk_colors;
#[cfg(target_os = "linux")]
mod theme;
#[cfg(target_os = "linux")]
mod tray;
mod tray_menu;
mod tray_qt;
#[cfg(all(test, target_os = "linux"))]
mod qml_tests;
#[cfg(test)]
mod ui_keys;
mod wait;

use anyhow::Result;
use cxx_qt_lib::{QGuiApplication, QQmlApplicationEngine, QString, QUrl};
use tokio::sync::{mpsc, oneshot};

use fsc_core::agent::{AgentEvent, AgentHandle};
use fsc_core::config::{Config, Surface, ThemePref};
use fsc_core::ipc::{Command, Reply};

use crate::style::{Palette, Rgb, ThemeMode};

/// The steps of taking a screenshot, for the controller.
pub enum Capture {
    /// About to: hide the popup (it mustn't be in the picture) and say
    /// whether it was up, or why it can't be done (`Err`). `ask`: it's for
    /// the agent, so the user is asked first (unless they've said ALWAYS,
    /// or just allowed the agent's own question about it).
    Begin { ask: bool, reply: oneshot::Sender<Result<bool, String>> },
    /// For `fsc look`: the picture to attach to the next question (`None`:
    /// cancelled), or why there's none.
    Attach(Result<Option<Vec<u8>>, String>),
    /// For the agent's tool: done; put the popup back up if it was.
    Restore(bool),
}

/// When a command came in, and from where: the log times the popup from it.
#[derive(Clone, Copy, Debug)]
pub struct Asked {
    pub at: std::time::Instant,
    /// "key", "tray", "fsc command" (a key bound to it, or a script), …
    pub by: &'static str,
}

impl Asked {
    pub fn now(by: &'static str) -> Self {
        Self { at: std::time::Instant::now(), by }
    }
}

pub enum AppEvent {
    Command(Command, Option<oneshot::Sender<Reply>>, Asked),
    Agent(AgentEvent),
    /// The same from the session of a question asked meanwhile, by number.
    Aside(u64, AgentEvent),
    Audio(fsc_audio::AudioEvent),
    Theme(ThemeMode),
    /// The desktop's accent colour changed (`None`: it has none).
    Accent(Option<Rgb>),
    /// The GTK theme's colours, read for `[ui] palette = "gtk"`.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    GtkColors(style::SystemColors),
    /// A voice download moved on: `Ok(Some(percent))` while it runs,
    /// `Ok(None)` when it's done, `Err` if it failed.
    VoiceFetch { voice: String, progress: Result<Option<u32>, String> },
    /// The speaker model's download (to learn the user's voice) moved on, as
    /// `VoiceFetch`.
    SpeakerFetch(Result<Option<u32>, String>),
    /// The live-text model's download (`[voice] live_text`) moved on, as
    /// `VoiceFetch`.
    LiveFetch(Result<Option<u32>, String>),
    /// Windows: news of looking for, or installing, a newer version.
    Update(controller::UpdateEvent),
    /// The performance report is gathered, or has gone.
    Report(controller::ReportEvent),
    /// A timer the controller set is due.
    Timer(controller::Timer),
    /// A minute has passed (idle sessions are rotated, and a new day is noticed).
    IdleTick,
    /// A mic just chosen by id has this name.
    MicName(String),
    /// Show streamed text now: the events before this one are handled.
    Flush,
    /// A screenshot is being taken (see `server`'s `capture`).
    Capture(Capture),
    /// What became of dictated text, and the text (to copy, if it has to
    /// be on this thread).
    Dictation(outside::Outcome, String),
    /// The selected text, to read aloud: none, or why it can't be had.
    Selection(Result<Option<String>, &'static str>),
    /// Windows, macOS: the copy keys were pressed for the user (`allowed`:
    /// they could be), and the clipboard had this serial before.
    Copied { serial: i64, allowed: bool },
    /// For the Qt tray (`tray_qt`), which lives on the Qt thread.
    Tray(tray_menu::TrayUpdate),
    TrayMics(Vec<fsc_audio::Microphone>),
}

pub const APP_ID: &str = "dev.fsc.FishsticksAndCustard";

fn main() -> std::process::ExitCode {
    let result = run();
    // Said here, not by the runtime after main, so it reaches the log.
    if let Err(e) = &result {
        eprintln!("fscd: {e:#}");
    }
    log::drain();
    if result.is_ok() { std::process::ExitCode::SUCCESS } else { std::process::ExitCode::FAILURE }
}

/// The tray is Qt's (`tray_qt`): everywhere but Linux, and there when
/// `FSC_QT_TRAY` is set, to try it.
pub fn qt_tray() -> bool {
    !cfg!(target_os = "linux") || std::env::var_os("FSC_QT_TRAY").is_some()
}

/// The platform Qt runs on. On Linux the popup is a Wayland surface (a
/// layer-shell one has no X11 equivalent), though a test may ask for
/// `offscreen`.
fn offscreen() -> bool {
    // Options may follow, as in "offscreen:configfile=screens.json".
    std::env::var("QT_QPA_PLATFORM").is_ok_and(|p| p.split(':').next() == Some("offscreen"))
}

fn run() -> Result<()> {
    // Before any threads exist (these set environment variables).
    // SAFETY: no other threads exist yet.
    // (A shortcut can't set a variable, so the Windows installer's passes an option.)
    let autostarted = std::env::var_os("FSC_AUTOSTART").is_some() || std::env::args().any(|a| a == "--autostart");
    unsafe { std::env::remove_var("FSC_AUTOSTART") };
    // What the Nix package's wrapper changed, for the programs fscd starts.
    unsafe { fsc_core::own_env::adopt_launcher_notes() };
    unsafe { restart::note() };
    fsc_audio::prepare_env();
    // For fscd's own Qt only: the programs it starts get these as they were.
    // (The QML imports QtQuick.Controls.Basic by name, so the user's
    // QT_QUICK_CONTROLS_STYLE can't restyle the popup and needn't be set.)
    // SAFETY (both below): no other threads exist yet.
    if cfg!(target_os = "linux") && !offscreen() {
        unsafe { fsc_core::own_env::set("QT_QPA_PLATFORM", "wayland") };
    }
    // Qt's own messages (QML errors among them) go to the systemd journal
    // when stderr isn't a terminal; fscd's stderr is the log, so keep them there.
    unsafe { fsc_core::own_env::set("QT_FORCE_STDERR_LOGGING", "1") };
    // Qt's Wayland text input warns each time focus leaves a text field.
    if std::env::var_os("QT_LOGGING_RULES").is_none() {
        unsafe { fsc_core::own_env::set("QT_LOGGING_RULES", "qt.qpa.wayland.textinput=false") };
    }

    // Headless diagnostics: no display needed.
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--self-test") {
        return fsc_audio::self_test(&Config::load()?.voice);
    }
    // For `fsc report`.
    if args.iter().any(|a| a == "--report") {
        return fsc_audio::report(&Config::load()?.voice);
    }
    if let Some(i) = args.iter().position(|a| a == "--dump-icons") {
        let dir = args.get(i + 1).map(String::as_str).unwrap_or(".");
        return dump_icons(dir);
    }

    restart::wait_for_last();
    // Already running? Launching again (e.g. from a launcher) toggles the popup,
    // unless this copy was started at login (FSC_AUTOSTART, set by the Home
    // Manager service, or --autostart, from the Windows installer) while something else starts fscd too: nobody asked for
    // the popup then.
    if fsc_core::ipc::send(&Command::Status).is_ok() {
        if autostarted {
            println!("fscd is already running; this copy, started at login, stops here");
            return Ok(());
        }
        fsc_core::ipc::send(&Command::Toggle)?;
        println!("fscd is already running; toggled its popup");
        return Ok(());
    }

    if cfg!(target_os = "linux") && !offscreen() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
        anyhow::bail!("fscd needs a Wayland session (WAYLAND_DISPLAY is not set)");
    }
    // Still before any threads: this sets PATH, for fscd and all it starts.
    #[cfg(target_os = "macos")]
    let path_note = platform::adopt_login_path();
    #[cfg(windows)]
    let path_note = platform::adopt_usual_path();
    // Asked again: reading the login shell's PATH can take seconds, and
    // another launch may have started meanwhile.
    #[cfg(target_os = "macos")]
    if fsc_core::ipc::send(&Command::Status).is_ok() {
        fsc_core::ipc::send(&Command::Toggle)?;
        println!("fscd is already running; toggled its popup");
        return Ok(());
    }
    // Only the instance that stays: a second launch mustn't rotate its log.
    log::start();
    fsc_core::timings::begin(env!("CARGO_PKG_VERSION"));
    #[cfg(any(target_os = "macos", windows))]
    eprintln!("fsc: {path_note}");

    let mut cfg = Config::load()?;
    // GNOME has no layer shell: the popup is a window there.
    if cfg.ui.surface == Surface::Layer && cfg!(target_os = "linux") && !offscreen() && !qt::bridge::qobject::has_layer_shell() {
        eprintln!("fsc: this desktop has no layer shell, so the popup is a window (ui.surface = \"layer\" needs one)");
        cfg.ui.surface = Surface::Window;
    }
    #[cfg(not(target_os = "linux"))]
    let keys = cfg.keys.clone();
    let ui_font = cfg.ui.font.clone();
    // A hex colour in the config pins the accent; otherwise follow the desktop.
    let accent = Rgb::from_hex(&cfg.ui.accent);

    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    // Keep the runtime entered on the Qt thread so UI code can tokio::spawn.
    let _guard = rt.enter();

    let (ev_tx, ev_rx) = async_channel::unbounded::<AppEvent>();

    let listener = rt.block_on(server::bind())?;
    rt.spawn(server::serve(listener, ev_tx.clone()));

    let initial_theme = match cfg.ui.theme {
        ThemePref::Light => ThemeMode::Light,
        ThemePref::Dark | ThemePref::Auto => ThemeMode::Dark,
    };
    #[cfg(target_os = "linux")]
    {
        if cfg.ui.theme == ThemePref::Auto {
            rt.spawn(theme::watch(ev_tx.clone()));
        }
        if accent.is_none() {
            rt.spawn(theme::watch_accent(ev_tx.clone()));
        }
        rt.spawn(gtk_colors::watch(ev_tx.clone()));
    }

    #[cfg(windows)]
    if cfg.ui.theme == ThemePref::Auto {
        taskbar::watch(ev_tx.clone());
    }

    let (tray_tx, tray_rx) = mpsc::unbounded_channel();
    let first_icon = icon::IconState {
        phase: fsc_core::Phase::Idle,
        theme: initial_theme,
        muted: !cfg.voice.wake_word,
        // The recording dot is always red, whatever the theme.
        accent: style::NOTHING_RED,
        shape: cfg.ui.tray_icon,
    };
    let first_menu = tray_menu::MenuState::new(&cfg);
    if qt_tray() {
        rt.spawn(tray_qt::run(first_icon, first_menu, tray_rx, ev_tx.clone()));
    } else {
        #[cfg(target_os = "linux")]
        rt.spawn(tray::run(first_icon, first_menu, tray_rx, ev_tx.clone()));
    }

    let agent = {
        let tx = ev_tx.clone();
        AgentHandle::spawn(&cfg, cfg.home(), move |e| {
            let _ = tx.try_send(AppEvent::Agent(e));
        })
    };

    let audio = {
        let tx = ev_tx.clone();
        fsc_audio::spawn(cfg.voice.clone(), move |e| {
            let _ = tx.try_send(AppEvent::Audio(e));
        })
    };

    let tx = ev_tx.clone();
    rt.spawn(async move {
        let mut every = tokio::time::interval(std::time::Duration::from_secs(60));
        every.tick().await;
        loop {
            every.tick().await;
            if tx.send(AppEvent::IdleTick).await.is_err() {
                break;
            }
        }
    });

    // SIGINT/SIGTERM: clean quit (saves memory, removes the socket). A second
    // signal while that's under way exits immediately.
    {
        let tx = ev_tx.clone();
        rt.spawn(async move {
            if !platform::quit_signal().await {
                return;
            }
            restart::told_to_stop();
            let _ = tx.send(AppEvent::Command(Command::Quit, None, Asked::now("signal"))).await;
            platform::quit_signal().await;
            eprintln!("fsc: second signal, exiting now");
            server::cleanup();
            platform::exit_now(130);
        });
    }

    let surface = cfg.ui.surface;
    let ctl = controller::Controller::new(
        cfg,
        Palette::new(initial_theme, accent.unwrap_or(style::NOTHING_RED)),
        accent,
        agent,
        audio,
        tray_tx,
        ev_tx.clone(),
    );
    qt::bridge::STARTUP.with(|s| *s.borrow_mut() = Some(qt::bridge::Startup { ctl, events: ev_rx }));

    let mut app = QGuiApplication::new();
    if let Some(mut app) = app.as_mut() {
        app.as_mut().set_application_name(&QString::from("fscd"));
        app.as_mut().set_application_display_name(&QString::from("Custard Fish"));
        // The Wayland app id, which Hyprland's window rules match as the class.
        QGuiApplication::set_desktop_file_name(&QString::from(APP_ID));
    }
    // Qt Quick aborts when it can't make an OpenGL context: a broken or
    // missing graphics driver, or Nix's Qt on another distribution. Draw the
    // popup in software then, unless a renderer was chosen on purpose.
    #[cfg(target_os = "linux")]
    if !offscreen()
        && std::env::var_os("QT_QUICK_BACKEND").is_none()
        && std::env::var_os("QSG_RHI_BACKEND").is_none()
        && !qt::bridge::qobject::opengl_works()
    {
        eprintln!("fsc: OpenGL isn't working here (check the graphics driver), so the popup is drawn in software");
        qt::bridge::qobject::draw_in_software();
    }
    fonts(&ui_font);
    // The popup's panel is see-through with rounded corners: on Windows the
    // window has to ask for an alpha channel to show them.
    qt::bridge::qobject::alpha_windows();
    platform::set_window_backdrop(qt::bridge::qobject::window_backdrop());
    // After the app exists, before its event loop runs (macOS sends the
    // keys through it). Kept until fscd exits.
    #[cfg(not(target_os = "linux"))]
    let _hotkeys = hotkeys::start(&keys, ev_tx.clone());
    let mut engine = QQmlApplicationEngine::new();
    if let Some(mut engine) = engine.as_mut() {
        engine
            .as_mut()
            .on_object_creation_failed(|_, url| {
                // Without its tray icon fscd still works (hotkeys, the wake
                // phrase, `fsc`): say so and carry on.
                if format!("{url}").ends_with("TrayIcon.qml") {
                    eprintln!("fscd: the tray icon failed to load ({url}); carrying on without it");
                    return;
                }
                // Dictation and reading aloud say what happened in
                // notifications instead.
                if format!("{url}").ends_with("Marker.qml") {
                    eprintln!("fscd: the dictation marker failed to load ({url}); carrying on without it");
                    outside::set_marker(false);
                    return;
                }
                if format!("{url}").ends_with("/Settings.qml") {
                    eprintln!("fscd: the settings window failed to load ({url}); carrying on without it");
                    return;
                }
                eprintln!(
                    "fscd: the popup failed to load ({url}). On Arch, check that qt6-declarative \
                     (and, for surface = \"layer\", layer-shell-qt) are installed."
                );
                // Straight out, but not before the hint reaches the log
                // (exit_now: the audio thread is loading its models).
                server::cleanup();
                platform::exit_now(1);
            })
            .release();
        // Layer shell is Wayland's; elsewhere the popup is a window.
        let root = match surface {
            Surface::Layer if cfg!(target_os = "linux") && !offscreen() => "LayerPopup",
            _ => "WindowPopup",
        };
        engine.as_mut().load(&QUrl::from(&format!("qrc:/qt/qml/dev/fsc/app/qml/{root}.qml")));
        if qt_tray() {
            engine.as_mut().load(&QUrl::from("qrc:/qt/qml/dev/fsc/app/qml/TrayIcon.qml"));
        }
        // Makes the settings window when it's asked for.
        engine.as_mut().load(&QUrl::from("qrc:/qt/qml/dev/fsc/app/qml/Settings.qml"));
        // The marker that says it's dictating or reading aloud: never takes
        // the keyboard. Linux needs layer shell for that (not on GNOME).
        let marker = if cfg!(target_os = "linux") {
            (!offscreen() && qt::bridge::qobject::has_layer_shell()).then_some("LayerMarker")
        } else {
            Some("WindowMarker")
        };
        if let Some(marker) = marker {
            outside::set_marker(true);
            engine.load(&QUrl::from(&format!("qrc:/qt/qml/dev/fsc/app/qml/{marker}.qml")));
        }
    }
    if let Some(app) = app.as_mut() {
        app.exec();
    }
    server::cleanup();
    restart::heed_signals();
    // What's fscd's own is closed in order: the engine takes the popup, the
    // tray icon (on Windows a dead one stays until the pointer passes over
    // it) and the controller, and the runtime's tasks go with the runtime,
    // their agents with them (kill_on_drop).
    drop(engine);
    drop(app);
    #[cfg(not(target_os = "linux"))]
    drop(_hotkeys);
    drop(_guard);
    rt.shutdown_timeout(std::time::Duration::from_secs(2));
    fsc_core::timings::end();
    eprintln!("fsc: stopped");
    // Then the process ends at once, skipping the libraries' own teardown:
    // the audio thread may still be loading whisper.cpp or ONNX Runtime, or
    // running them, and their static destructors ran under it (fscd crashed
    // when quit within a second of starting). On Windows, too, exit can hang
    // in a library's teardown (see exit_now).
    // A restart starts the new fscd here.
    restart::end()
}

/// The popup's icons (the microphone, the gear, the ticks) are a Nerd Font's,
/// which most systems don't have: fscd carries one, used where it isn't
/// installed. It also stands in for `[ui] font` where that isn't installed,
/// or has no such icons.
fn fonts(ui_font: &str) {
    use qt::bridge::qobject::{add_font, back_font, has_font};
    const NERD: &str = "0xProto Nerd Font";
    let nerd = QString::from(NERD);
    if !has_font(&nerd) {
        add_font(include_bytes!("../fonts/0xProtoNerdFont-Regular.ttf"));
        add_font(include_bytes!("../fonts/0xProtoNerdFont-Bold.ttf"));
        if !has_font(&nerd) {
            eprintln!("fsc: the built-in font didn't load, so some icons may be missing");
        }
    }
    if ui_font != NERD {
        let wanted = QString::from(ui_font);
        if !has_font(&wanted) {
            eprintln!("fsc: the font {ui_font:?} isn't installed; using {NERD}");
        }
        back_font(&wanted, &nerd);
    }
}

/// `fscd --dump-icons DIR`: write the tray icon variants as PNGs for a look.
fn dump_icons(dir: &str) -> Result<()> {
    use fsc_core::Phase;
    use fsc_core::config::TrayIcon;
    std::fs::create_dir_all(dir)?;
    for shape in [TrayIcon::CustardFish, TrayIcon::Fishbone, TrayIcon::Fez] {
        for theme in [ThemeMode::Dark, ThemeMode::Light] {
            for (name, phase, muted) in [("idle", Phase::Idle, false), ("rec", Phase::Listening, false), ("muted", Phase::Idle, true)] {
                let st = icon::IconState {
                    phase,
                    theme,
                    muted,
                    accent: style::NOTHING_RED,
                    shape,
                };
                for size in [22u32, 64] {
                    let path = format!("{dir}/{shape:?}-{theme:?}-{name}-{size}.png").to_lowercase();
                    icon::render(size, &st).save_png(&path)?;
                    if shape == TrayIcon::CustardFish {
                        icon::draw(size, &st, true).save_png(path.replace("custardfish-", "custardfish-mono-"))?;
                    }
                }
            }
        }
    }
    println!("wrote icons to {dir}");
    Ok(())
}
