//! The only bridge between QML and the controller.
//!
//! QML sees one singleton, `Backend`: properties for what the popup shows,
//! signals for changes to the conversation list and for things to do
//! (show, hide, scroll), and invokables for what you do in it. All the
//! logic is in `controller`; this file only carries things across.
//!
//! `Raster` is an item that shows one of the parts drawn in Rust (panel,
//! status line, visualiser): QML says which, and calls `update()` when
//! `Backend` says it has been drawn again.

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qcolor.h");
        type QColor = cxx_qt_lib::QColor;
        include!("cxx-qt-lib/qpainter.h");
        type QPainter = cxx_qt_lib::QPainter;
        include!("cxx-qt-lib/qrect.h");
        type QRect = cxx_qt_lib::QRect;
        include!(<QtQuick/QQuickPaintedItem>);
        type QQuickPaintedItem;
    }

    unsafe extern "C++" {
        include!("fsc-app/cpp/fsc_qt.h");

        #[namespace = "fsc"]
        fn set_clipboard(text: &QString);

        /// Set a LayerShellQt window's margins.
        #[namespace = "fsc"]
        unsafe fn set_margins(layer_window: *mut QObject, left: i32, top: i32, right: i32, bottom: i32);

        /// The system has this font family.
        #[namespace = "fsc"]
        fn has_font(family: &QString) -> bool;

        /// Make a font built into fscd available to it.
        #[namespace = "fsc"]
        fn add_font(bytes: &'static [u8]);

        /// Use `other` where `family` is missing, or lacks a character.
        #[namespace = "fsc"]
        fn back_font(family: &QString, other: &QString);

        /// The part of a window that takes the pointer.
        #[namespace = "fsc"]
        unsafe fn set_mask(window: *mut QObject, x: i32, y: i32, w: i32, h: i32);

        /// The part of a window the compositor blurs behind (cpp/blur.h).
        #[namespace = "fsc"]
        unsafe fn blur_behind(window: *mut QObject, x: i32, y: i32, w: i32, h: i32, radius: i32, on: bool);

        #[namespace = "fsc"]
        fn forget_blur();

        /// Whether something blurs behind a see-through ordinary window.
        #[namespace = "fsc"]
        fn windows_blur() -> bool;

        /// Blur behind all of the settings window, or none of it.
        #[namespace = "fsc"]
        unsafe fn blur_window(window: *mut QObject, on: bool);

        #[namespace = "fsc"]
        fn quit_app();

        /// The part of a window's screen it may use (less the menu bar and
        /// Dock on macOS); empty without one.
        #[namespace = "fsc"]
        unsafe fn screen_area(window: *mut QObject) -> QRect;

        #[namespace = "fsc"]
        unsafe fn window_rect(window: *mut QObject) -> QRect;

        #[namespace = "fsc"]
        unsafe fn move_window(window: *mut QObject, x: i32, y: i32);

        /// Linux: the compositor offers wlr-layer-shell (the layer popup's
        /// protocol). False elsewhere.
        #[namespace = "fsc"]
        fn has_layer_shell() -> bool;

        /// Linux: an OpenGL context can be made (Qt Quick aborts without
        /// one). True elsewhere. Only once the QGuiApplication exists.
        #[namespace = "fsc"]
        fn opengl_works() -> bool;

        /// Qt Quick draws in software. Before the first window.
        #[namespace = "fsc"]
        fn draw_in_software();

        /// Windows: Qt Quick windows have an alpha channel (it has to be
        /// asked for there). Nothing elsewhere. Before the first window.
        #[namespace = "fsc"]
        fn alpha_windows();

        /// Windows: whether the system can blur behind a window (Windows 11
        /// 22H2 and later). Elsewhere false.
        #[namespace = "fsc"]
        fn window_backdrop() -> bool;

        /// macOS: the popup floats on every Space and over full-screen apps;
        /// with `activate`, fscd becomes the active app; with `glass`, the
        /// system's glass is behind it. Windows: with `glass`, the system's
        /// acrylic is behind it. Nothing elsewhere.
        #[namespace = "fsc"]
        unsafe fn float_window(window: *mut QObject, activate: bool, glass: bool, dark: bool, radius: f64);

        /// macOS: fscd becomes the active app. Nothing elsewhere.
        #[namespace = "fsc"]
        fn activate_app();

        /// macOS: a left click on the menu bar icon calls `backend`'s
        /// `trayClicked`, in place of opening its menu. Nothing elsewhere.
        #[namespace = "fsc"]
        unsafe fn watch_tray_clicks(backend: *mut QObject);

        #[namespace = "fsc"]
        fn set_icon_name(name: &QString);

        /// macOS 27: keep Qt's tray from crashing on a click (see the header).
        #[namespace = "fsc"]
        fn patch_tray_clicks() -> bool;

        /// The window in use (Windows), or the frontmost app (macOS); 0 on Linux.
        #[namespace = "fsc"]
        fn foreground_window() -> i64;

        /// Changes whenever something is copied (Windows, macOS; 0 on Linux).
        #[namespace = "fsc"]
        fn clipboard_serial() -> i64;

        /// Keep what's on the clipboard to put back; returns `clipboard_serial`.
        #[namespace = "fsc"]
        fn save_clipboard() -> i64;

        #[namespace = "fsc"]
        fn clipboard_text() -> QString;

        /// Put back what `save_clipboard` kept, if anything was copied since
        /// `serial`.
        #[namespace = "fsc"]
        fn restore_clipboard(serial: i64);
    }

    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QString, meta)]
        /// The language the popup's own words are in (`ui_text`): its code.
        /// `tr` takes it, so a binding showing a word follows a change.
        #[qproperty(QString, lang)]
        #[qproperty(bool, shown)]
        #[qproperty(bool, history_shown, cxx_name = "historyShown")]
        /// Saved conversations can be shown: saving is on, or some exist.
        #[qproperty(bool, past_enabled, cxx_name = "pastEnabled")]
        /// A screenshot waits to go with the next question.
        #[qproperty(bool, attached)]
        /// What's being said, as it's said ("" when there's none to show).
        #[qproperty(QString, live_text, cxx_name = "liveText")]
        /// A reply is on its way (the popup keeps room for it).
        #[qproperty(bool, busy)]
        /// The marker's message (dictating, reading aloud); "" when it's hidden.
        #[qproperty(QString, marker)]
        /// The marker's mic is recording.
        #[qproperty(bool, marker_live, cxx_name = "markerLive")]
        /// A voice is loaded: replies' speakers can read them aloud.
        #[qproperty(bool, can_speak, cxx_name = "canSpeak")]
        #[qproperty(QColor, fg)]
        #[qproperty(QColor, bg)]
        #[qproperty(QColor, accent)]
        #[qproperty(QColor, accent_text, cxx_name = "accentText")]
        #[qproperty(QColor, error)]
        #[qproperty(QString, font_family, cxx_name = "fontFamily")]
        /// How the popup's shapes are drawn (`[ui] style`), and acrylic's
        /// frost (`[ui] opacity`).
        #[qproperty(QString, style)]
        #[qproperty(f64, frost)]
        /// Room at the panel's right and bottom for neubrutalism's shadow.
        #[qproperty(i32, panel_shadow, cxx_name = "panelShadow")]
        /// Room round the panel for its own shadow (the layer popup), and
        /// the panel's corners.
        #[qproperty(i32, shadow_room, cxx_name = "shadowRoom")]
        #[qproperty(i32, panel_radius, cxx_name = "panelRadius")]
        /// The caret drawn in the style (`[ui] caret`).
        #[qproperty(bool, styled_caret, cxx_name = "styledCaret")]
        #[qproperty(QString, surface)]
        #[qproperty(i32, popup_width, cxx_name = "popupWidth")]
        #[qproperty(i32, max_height, cxx_name = "maxHeight")]
        #[qproperty(i32, anchors)]
        /// The popup sits where `[ui] anchor` says (`UiConfig::placed`).
        #[qproperty(bool, placed)]
        #[qproperty(QString, monitor)]
        #[qproperty(i32, viz_height, cxx_name = "vizHeight")]
        #[qproperty(i32, status_height, cxx_name = "statusHeight")]
        #[qproperty(i32, status_width, cxx_name = "statusWidth")]
        /// The popup was shown, and its next frame on screen is to be
        /// reported (`onScreen`) for the log's timings.
        #[qproperty(bool, awaiting_frame, cxx_name = "awaitingFrame")]
        #[qproperty(QString, shot)]
        /// The screen's device pixel ratio, for drawing sharp on HiDPI.
        #[qproperty(f64, scale)]
        /// The visualiser and status line may change: draw them each frame.
        /// Set whenever something happens, until they've settled.
        #[qproperty(bool, moving)]
        /// The Qt tray (`TrayIcon.qml`): its icon (a file URL), whether the
        /// system tints it (a macOS template image), tooltip, and menu (JSON
        /// from `tray_qt`).
        #[qproperty(QString, tray_icon, cxx_name = "trayIcon")]
        #[qproperty(bool, tray_mask, cxx_name = "trayMask")]
        #[qproperty(QString, tray_tip, cxx_name = "trayTip")]
        #[qproperty(QString, tray_menu, cxx_name = "trayMenu")]
        /// What the settings window shows (JSON from `settings`), while it's open.
        #[qproperty(QString, settings)]
        type Backend = super::BackendRust;
    }

    extern "RustQt" {
        /// A block was added to the conversation at `index` (JSON).
        #[qsignal]
        #[cxx_name = "historyInsert"]
        fn history_insert(self: Pin<&mut Backend>, index: i32, block: &QString);

        /// The block at `index` changed (JSON).
        #[qsignal]
        #[cxx_name = "historyUpdate"]
        fn history_update(self: Pin<&mut Backend>, index: i32, block: &QString);

        #[qsignal]
        #[cxx_name = "historyRemove"]
        fn history_remove(self: Pin<&mut Backend>, index: i32, count: i32);

        #[qsignal]
        #[cxx_name = "historyClear"]
        fn history_clear(self: Pin<&mut Backend>);

        /// Show the newest text; `force`: even if scrolled up to read.
        #[qsignal]
        #[cxx_name = "scrollToEnd"]
        fn scroll_to_end(self: Pin<&mut Backend>, force: bool);

        /// Drop the highlight in the line last clicked.
        #[qsignal]
        #[cxx_name = "clearPick"]
        fn clear_pick(self: Pin<&mut Backend>);

        /// Show the saved conversations: the list (`path` empty), or one.
        #[qsignal]
        #[cxx_name = "showPast"]
        fn show_past(self: Pin<&mut Backend>, path: &QString);

        /// Put the popup up; `focus`: with the text field focused.
        #[qsignal]
        #[cxx_name = "showPopup"]
        fn show_popup(self: Pin<&mut Backend>, focus: bool);

        /// A frame is on screen while `awaitingFrame`.
        #[qinvokable]
        #[cxx_name = "onScreen"]
        fn on_screen(self: Pin<&mut Backend>);

        #[qsignal]
        #[cxx_name = "hidePopup"]
        fn hide_popup(self: Pin<&mut Backend>);

        /// A drawn part ("panel", "status", "viz") has a new frame.
        #[qsignal]
        fn repaint(self: Pin<&mut Backend>, part: &QString);

        /// `[ui] anchor` changed (`anchors` is already the new one): an open
        /// popup moves there.
        #[qsignal]
        #[cxx_name = "placementChanged"]
        fn placement_changed(self: Pin<&mut Backend>);

        /// Put the settings window up (`settings` has what it shows).
        #[qsignal]
        #[cxx_name = "showSettings"]
        fn show_settings(self: Pin<&mut Backend>);
    }

    extern "RustQt" {
        /// Enter in the text field. True: clear it.
        #[qinvokable]
        fn submit(self: Pin<&mut Backend>, text: &QString) -> bool;

        /// A permission card's button.
        #[qinvokable]
        fn answer(self: Pin<&mut Backend>, ask_id: &QString, label: &QString);

        /// Escape, or the window closed by the compositor.
        #[qinvokable]
        fn close(self: Pin<&mut Backend>);

        /// Ctrl+C with nothing highlighted.
        #[qinvokable]
        #[cxx_name = "stopAll"]
        fn stop_all(self: Pin<&mut Backend>);

        #[qinvokable]
        #[cxx_name = "newConversation"]
        fn new_conversation(self: Pin<&mut Backend>);

        #[qinvokable]
        #[cxx_name = "copyHistory"]
        fn copy_history(self: Pin<&mut Backend>);

        /// `key` (English) in the language shown. `lang` is `Backend.lang`,
        /// passed only so the binding shows the word again when it changes.
        #[qinvokable]
        fn tr(self: &Backend, key: &QString, lang: &QString) -> QString;

        /// The saved conversations, newest first, as JSON: [{path, title,
        /// started, computer, agent}].
        #[qinvokable]
        #[cxx_name = "pastList"]
        fn past_list(self: Pin<&mut Backend>) -> QString;

        /// One saved conversation (a `path` from `pastList`) as JSON:
        /// {title, started, computer, agent, exchanges: [{question, spoken,
        /// answer}]}, or "null".
        #[qinvokable]
        #[cxx_name = "pastRead"]
        fn past_read(self: Pin<&mut Backend>, path: &QString) -> QString;

        /// Copy `text` (a highlight) and say so.
        #[qinvokable]
        #[cxx_name = "copyText"]
        fn copy_text(self: Pin<&mut Backend>, text: &QString);

        /// A reply's speaker: read it aloud, or stop reading it.
        #[qinvokable]
        #[cxx_name = "readAloud"]
        fn read_aloud(self: Pin<&mut Backend>, key: f64);

        /// The Qt tray's menu is opening: look for microphones again.
        #[qinvokable]
        #[cxx_name = "trayOpening"]
        fn tray_opening(self: Pin<&mut Backend>);

        /// The Qt tray icon was clicked, not for its menu.
        #[qinvokable]
        #[cxx_name = "trayClicked"]
        fn tray_clicked(self: Pin<&mut Backend>);

        /// The tray icon is there: macOS needs its clicks watched for
        /// (`fsc::watch_tray_clicks`). `me`: this object.
        #[qinvokable]
        #[cxx_name = "watchTray"]
        unsafe fn watch_tray(self: Pin<&mut Backend>, me: *mut QObject);

        /// A Qt tray menu entry was chosen (its `act`).
        #[qinvokable]
        #[cxx_name = "trayActivate"]
        fn tray_activate(self: Pin<&mut Backend>, act: i32);

        /// A control in the settings window was used: its `act`, and what was
        /// typed in it. Returns what's wrong with that ("": nothing).
        #[qinvokable]
        #[cxx_name = "settingsAct"]
        fn settings_act(self: Pin<&mut Backend>, act: i32, text: &QString) -> QString;

        /// It has the keyboard again: show things as they are now.
        #[qinvokable]
        #[cxx_name = "settingsSeen"]
        fn settings_seen(self: Pin<&mut Backend>);

        /// A `fresh` list is about to be opened: look up what it offers.
        #[qinvokable]
        #[cxx_name = "settingsLook"]
        fn settings_look(self: Pin<&mut Backend>);

        /// Its Restart.
        #[qinvokable]
        #[cxx_name = "settingsRestart"]
        fn settings_restart(self: Pin<&mut Backend>);

        /// The settings window has gone.
        #[qinvokable]
        #[cxx_name = "settingsClosed"]
        fn settings_closed(self: Pin<&mut Backend>);

        /// fscd becomes the active app (macOS), so its new window is in front.
        #[qinvokable]
        #[cxx_name = "comeForward"]
        fn come_forward(self: Pin<&mut Backend>);

        #[qinvokable]
        #[cxx_name = "setEntryEmpty"]
        fn set_entry_empty(self: Pin<&mut Backend>, empty: bool);

        /// One animation frame: `dt` seconds since the last. Draws the
        /// visualiser and the status line at their sizes.
        #[qinvokable]
        fn frame(self: Pin<&mut Backend>, dt: f64, viz_w: f64, viz_h: f64, status_w: f64, status_h: f64);

        /// Draw the panel `w` x `h`, its regions in panel coordinates.
        #[qinvokable]
        #[cxx_name = "paintPanel"]
        fn paint_panel(
            self: Pin<&mut Backend>,
            w: f64,
            h: f64,
            header_bottom: f64,
            viz_top: f64,
            viz_bottom: f64,
            text_top: f64,
        );

        /// The desktop palette's window, text and accent colours.
        #[qinvokable]
        #[cxx_name = "setSystemColors"]
        fn set_system_colors(self: Pin<&mut Backend>, bg: &QColor, fg: &QColor, accent: &QColor);

        /// macOS: float the popup's window; Windows: its blur (see
        /// `fsc::float_window`).
        #[qinvokable]
        #[cxx_name = "floatWindow"]
        unsafe fn float_window_from_qml(self: Pin<&mut Backend>, window: *mut QObject, activate: bool);

        /// Linux: whether what's behind a see-through window is blurred.
        #[qinvokable]
        #[cxx_name = "windowsBlur"]
        fn windows_blur_from_qml(self: &Backend) -> bool;

        /// Linux: blur behind the settings window, or not; null once it's
        /// closed.
        #[qinvokable]
        #[cxx_name = "blurWindow"]
        unsafe fn blur_window_from_qml(self: &Backend, window: *mut QObject, on: bool);

        /// Give the popup's LayerShellQt window (`LayerShell.Window`) its margins.
        #[qinvokable]
        #[cxx_name = "layerMargins"]
        unsafe fn layer_margins(self: Pin<&mut Backend>, layer_window: *mut QObject);

        /// The marker's LayerShellQt window: off the bottom edge.
        #[qinvokable]
        #[cxx_name = "markerMargins"]
        unsafe fn marker_margins(self: Pin<&mut Backend>, layer_window: *mut QObject);

        /// The layer popup's window is bigger than its panel, by the room for
        /// the panel's shadow: the shadow lets clicks through, and isn't
        /// blurred behind. After it's shown, resized or restyled.
        #[qinvokable]
        #[cxx_name = "fitLayer"]
        unsafe fn fit_layer(self: Pin<&mut Backend>, window: *mut QObject, width: i32, height: i32);

        /// The layer popup was hidden.
        #[qinvokable]
        #[cxx_name = "layerHidden"]
        fn layer_hidden(self: Pin<&mut Backend>);

        /// macOS: put the popup's window where `[ui] anchor` and the margins
        /// say (`opening`, or the anchor changed); else, as it grows or
        /// shrinks, keep its bottom edge if it's pinned there, and keep it
        /// on screen.
        #[qinvokable]
        #[cxx_name = "placeWindow"]
        unsafe fn place_window(self: Pin<&mut Backend>, window: *mut QObject, opening: bool);
    }

    impl cxx_qt::Initialize for Backend {}
    impl cxx_qt::Threading for Backend {}

    extern "RustQt" {
        #[qobject]
        #[base = QQuickPaintedItem]
        #[qml_element]
        #[qproperty(QString, part)]
        type Raster = super::RasterRust;

        #[cxx_override]
        #[cxx_name = "paint"]
        unsafe fn paint(self: Pin<&mut Raster>, painter: *mut QPainter);
    }

    impl cxx_qt::Initialize for Raster {}
}

use core::pin::Pin;
use std::cell::RefCell;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QColor, QImage, QImageFormat, QRect, QString};

use crate::AppEvent;
use crate::controller::{self, Controller, Effect};
use crate::draw::{self, Part, panel};
use crate::history::Op;
use crate::style::{Rgb, SystemColors, ThemeMode};

/// What `main` hands the singleton when QML first asks for it.
pub struct Startup {
    pub ctl: Controller,
    pub events: async_channel::Receiver<AppEvent>,
}

thread_local! {
    /// Set by `main` before the interface loads; taken by `Backend`.
    pub static STARTUP: RefCell<Option<Startup>> = const { RefCell::new(None) };
}

#[derive(Default)]
pub struct BackendRust {
    meta: QString,
    lang: QString,
    shown: bool,
    history_shown: bool,
    past_enabled: bool,
    attached: bool,
    live_text: QString,
    busy: bool,
    marker: QString,
    marker_live: bool,
    can_speak: bool,
    fg: QColor,
    bg: QColor,
    accent: QColor,
    accent_text: QColor,
    error: QColor,
    font_family: QString,
    style: QString,
    frost: f64,
    panel_shadow: i32,
    shadow_room: i32,
    panel_radius: i32,
    styled_caret: bool,
    surface: QString,
    popup_width: i32,
    max_height: i32,
    anchors: i32,
    placed: bool,
    monitor: QString,
    viz_height: i32,
    status_height: i32,
    /// Room kept for the widest status word in the language shown.
    status_width: i32,
    awaiting_frame: bool,
    /// `FSC_SHOT`: render the popup to this PNG and quit (a development aid
    /// for checking the look without a compositor or taking focus).
    shot: QString,
    scale: f64,
    moving: bool,
    tray_icon: QString,
    tray_mask: bool,
    tray_tip: QString,
    tray_menu: QString,
    settings: QString,
    tray: crate::tray_qt::QtTray,
    ctl: Option<Controller>,
}

/// How far the marker sits above the screen's bottom edge.
const MARKER_MARGIN: i32 = 64;

/// LayerShellQt's anchor bits (also how QML tells a bottom anchor).
fn anchor_bits(anchor: fsc_core::config::Anchor) -> i32 {
    let (top, bottom, left, right) = anchor.edges();
    top as i32 | (bottom as i32) << 1 | (left as i32) << 2 | (right as i32) << 3
}

fn qcolor(c: Rgb) -> QColor {
    QColor::from_rgb_f(c.0 as f32, c.1 as f32, c.2 as f32)
}

fn rgb(c: &QColor) -> Option<Rgb> {
    c.is_valid().then(|| Rgb(c.red_f() as f64, c.green_f() as f64, c.blue_f() as f64))
}

impl cxx_qt::Initialize for qobject::Backend {
    fn initialize(mut self: Pin<&mut Self>) {
        let Some(start) = STARTUP.with(|s| s.borrow_mut().take()) else {
            eprintln!("fsc: the interface started without the assistant behind it");
            return;
        };
        let ui = start.ctl.cfg.ui.clone();
        use fsc_core::config::Surface;
        self.as_mut().set_surface(QString::from(match ui.surface {
            Surface::Layer => "layer",
            Surface::Window => "window",
            Surface::Headless => "headless",
        }));
        self.as_mut().set_font_family(QString::from(&ui.font));
        self.as_mut().set_lang(QString::from(fsc_core::ui_text::language().code));
        self.as_mut().set_popup_width(ui.width);
        self.as_mut().set_max_height(ui.max_height);
        let history = &start.ctl.cfg.history;
        let past = history.save || !fsc_core::conversations::list(&fsc_core::conversations::dir(&start.ctl.cfg)).is_empty();
        self.as_mut().set_past_enabled(past);
        self.as_mut().set_anchors(anchor_bits(ui.anchor));
        self.as_mut().set_placed(ui.placed());
        self.as_mut().set_monitor(QString::from(&ui.monitor));
        self.as_mut().set_viz_height(draw::viz::HEIGHT);
        self.as_mut().set_status_height(controller::status_height() as i32);
        self.as_mut().set_status_width(controller::status_width() as i32);
        self.as_mut().set_shot(QString::from(&std::env::var("FSC_SHOT").unwrap_or_default()));
        self.as_mut().set_scale(1.0);
        self.as_mut().set_moving(true);
        if cfg!(target_os = "macos") && !qobject::patch_tray_clicks() {
            eprintln!("fsc: couldn't guard Qt's menu-bar icon against macOS 27's clicks; clicking it may crash");
        }
        qobject::set_icon_name(&QString::from(crate::APP_ID));

        let meta = QString::from(start.ctl.meta());
        self.as_mut().set_meta(meta);
        self.as_mut().rust_mut().ctl = Some(start.ctl);
        self.as_mut().push_palette();

        // Everything else arrives as events, handled here on the Qt thread.
        let thread = self.qt_thread();
        let rx = start.events;
        tokio::spawn(async move {
            while let Ok(ev) = rx.recv().await {
                if thread.queue(move |b| b.handle_event(ev)).is_err() {
                    break;
                }
            }
        });
    }
}

impl qobject::Backend {
    fn handle_event(mut self: Pin<&mut Self>, ev: AppEvent) {
        match ev {
            AppEvent::Tray(u) => self.tray_update(u),
            AppEvent::TrayMics(mics) => {
                if self.as_mut().rust_mut().tray.mics.update(mics) {
                    self.as_mut().tray_refresh(false);
                    self.settings_refresh();
                }
            }
            ev => self.as_mut().with_ctl(|c| c.handle(ev)),
        }
    }

    fn tray_update(mut self: Pin<&mut Self>, u: crate::tray_menu::TrayUpdate) {
        use crate::tray_menu::TrayUpdate;
        let icon = matches!(u, TrayUpdate::Icon(_));
        match u {
            TrayUpdate::Icon(st) => self.as_mut().rust_mut().tray.icon = Some(st),
            TrayUpdate::Menu(m) => self.as_mut().rust_mut().tray.menu = Some(*m),
        }
        self.tray_refresh(icon);
    }

    /// Show the Qt tray's state: the menu (only when it changed, so an
    /// open menu isn't redone for nothing), the tooltip, and the icon too
    /// when `icon`.
    fn tray_refresh(mut self: Pin<&mut Self>, icon: bool) {
        if icon && let Some(st) = self.as_ref().rust().tray.icon {
            // The macOS menu bar tints a one-colour (template) image to suit
            // itself.
            let mask = cfg!(target_os = "macos");
            if *self.tray_mask() != mask {
                self.as_mut().set_tray_mask(mask);
            }
            if let Some(url) = crate::tray_qt::icon_url(&st) {
                self.as_mut().set_tray_icon(QString::from(&url));
            }
        }
        let tip = QString::from(&self.as_ref().rust().tray.tooltip());
        if *self.tray_tip() != tip {
            self.as_mut().set_tray_tip(tip);
        }
        if let Some(json) = self.as_mut().rust_mut().tray.menu_json() {
            let json = QString::from(&json);
            if *self.tray_menu() != json {
                self.as_mut().set_tray_menu(json);
            }
        }
    }

    /// Show the settings window's state, if it's open.
    fn settings_refresh(mut self: Pin<&mut Self>) {
        let json = {
            let mut this = self.as_mut().rust_mut();
            let this = &mut *this;
            this.ctl.as_mut().and_then(|c| c.settings_json(&this.tray.mics))
        };
        let Some(json) = json.map(|j| QString::from(&j)) else { return };
        if *self.settings() != json {
            self.as_mut().set_settings(json);
        }
    }

    pub fn settings_act(self: Pin<&mut Self>, act: i32, text: &QString) -> QString {
        let text = text.to_string();
        QString::from(&self.with_ctl(|c| c.settings_act(act, &text)))
    }

    pub fn settings_seen(mut self: Pin<&mut Self>) {
        self.as_mut().with_ctl(Controller::settings_seen);
        self.settings_look();
    }

    pub fn settings_look(self: Pin<&mut Self>) {
        self.tray_opening(); // the microphones there are now
    }

    pub fn settings_restart(self: Pin<&mut Self>) {
        self.with_ctl(|c| {
            c.command(fsc_core::ipc::Command::Restart);
        });
    }

    pub fn settings_closed(self: Pin<&mut Self>) {
        self.with_ctl(Controller::settings_closed);
    }

    pub fn come_forward(self: Pin<&mut Self>) {
        qobject::activate_app();
    }

    pub fn tray_opening(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        tokio::spawn(async move {
            let mics = crate::tray_qt::list_mics().await;
            let _ = thread.queue(move |b| b.handle_event(AppEvent::TrayMics(mics)));
        });
    }

    pub fn tray_clicked(self: Pin<&mut Self>) {
        self.with_ctl(|c| {
            c.command_from(fsc_core::ipc::Command::Toggle, crate::Asked::now("tray"));
        });
    }

    pub unsafe fn watch_tray(self: Pin<&mut Self>, me: *mut qobject::QObject) {
        // SAFETY: QML's own live object, which it lets go of only at the end.
        unsafe { qobject::watch_tray_clicks(me) };
    }

    pub fn tray_activate(self: Pin<&mut Self>, act: i32) {
        if let Some(cmd) = self.as_ref().rust().tray.command(act) {
            self.with_ctl(|c| {
                c.command(cmd);
            });
        }
    }

    /// Run `f` on the controller, then show what it changed. The controller
    /// is back in place before any signal reaches QML, which may call in again.
    fn with_ctl<R: Default>(mut self: Pin<&mut Self>, f: impl FnOnce(&mut Controller) -> R) -> R {
        let Some(mut ctl) = self.as_mut().rust_mut().ctl.take() else { return R::default() };
        let r = f(&mut ctl);
        let ops = ctl.history.take_ops();
        let effects = ctl.take_effects();
        let busy = ctl.in_turn();
        let can_speak = ctl.can_speak();
        self.as_mut().rust_mut().ctl = Some(ctl);
        if !*self.moving() {
            self.as_mut().set_moving(true);
        }
        if *self.busy() != busy {
            self.as_mut().set_busy(busy);
        }
        if *self.can_speak() != can_speak {
            self.as_mut().set_can_speak(can_speak);
        }
        self.apply(ops, effects);
        r
    }

    fn apply(mut self: Pin<&mut Self>, ops: Vec<Op>, effects: Vec<Effect>) {
        for op in ops {
            match op {
                Op::Insert(i, b) => {
                    let json = QString::from(&serde_json::to_string(&b).unwrap_or_default());
                    self.as_mut().history_insert(i as i32, &json);
                }
                Op::Update(i, b) => {
                    let json = QString::from(&serde_json::to_string(&b).unwrap_or_default());
                    self.as_mut().history_update(i as i32, &json);
                }
                Op::Remove(i, n) => self.as_mut().history_remove(i as i32, n as i32),
                Op::Clear => self.as_mut().history_clear(),
            }
        }
        for e in effects {
            match e {
                Effect::Show { focus } => {
                    self.as_mut().set_shown(true);
                    // Hidden, the window may have let go of its pictures, and
                    // `frame` only shows those that changed.
                    self.as_mut().repaint(&QString::from("viz"));
                    self.as_mut().repaint(&QString::from("status"));
                    self.as_mut().set_awaiting_frame(true);
                    self.as_mut().show_popup(focus);
                }
                Effect::Hide => {
                    self.as_mut().set_awaiting_frame(false);
                    self.as_mut().set_shown(false);
                    self.as_mut().hide_popup();
                }
                Effect::Quit { again } => {
                    eprintln!("fsc: quitting{}", if again { ", to start again" } else { "" });
                    crate::restart::when_done(again);
                    crate::platform::quit_watchdog();
                    qobject::quit_app();
                }
                Effect::Meta(text) => self.as_mut().set_meta(QString::from(&text)),
                Effect::Language(code) => {
                    self.as_mut().set_lang(QString::from(code));
                    self.as_mut().set_status_width(controller::status_width() as i32);
                }
                Effect::Palette => self.as_mut().push_palette(),
                Effect::Place => {
                    let Some(anchor) = self.as_ref().rust().ctl.as_ref().map(|c| c.cfg.ui.anchor) else { continue };
                    self.as_mut().set_anchors(anchor_bits(anchor));
                    self.as_mut().placement_changed();
                }
                Effect::HistoryShown(on) => self.as_mut().set_history_shown(on),
                Effect::Scroll { force } => self.as_mut().scroll_to_end(force),
                Effect::ClearPick => self.as_mut().clear_pick(),
                Effect::Copy(text) => qobject::set_clipboard(&QString::from(&text)),
                Effect::Attached(on) => self.as_mut().set_attached(on),
                Effect::LiveText(text) => self.as_mut().set_live_text(QString::from(&text)),
                Effect::Past(path) => {
                    self.as_mut().set_past_enabled(true);
                    self.as_mut().show_past(&QString::from(&path));
                }
                Effect::Marker { text, live } => {
                    self.as_mut().set_marker_live(live);
                    self.as_mut().set_marker(QString::from(&text));
                }
                Effect::Settings { show } => {
                    self.as_mut().settings_refresh();
                    let keeps = self.as_ref().rust().ctl.as_ref().is_some_and(|c| c.cfg.history.save);
                    if keeps && !*self.past_enabled() {
                        self.as_mut().set_past_enabled(true);
                    }
                    if show {
                        self.as_mut().settings_look();
                        self.as_mut().show_settings();
                    }
                }
                Effect::SaveClipboard => {
                    let serial = qobject::save_clipboard();
                    self.as_mut().with_ctl(|c| c.press_copy(serial));
                }
                Effect::TakeCopied { serial, allowed } => {
                    let copied = qobject::clipboard_serial() != serial;
                    let text = copied.then(|| qobject::clipboard_text().to_string()).filter(|t| !t.trim().is_empty());
                    qobject::restore_clipboard(serial);
                    let r = if allowed { Ok(text) } else { Err("FSC isn't allowed to press keys (Privacy & Security ▸ Accessibility)") };
                    self.as_mut().with_ctl(|c| c.selection(r));
                }
            }
        }
    }

    fn push_palette(mut self: Pin<&mut Self>) {
        let Some(p) = self.as_ref().rust().ctl.as_ref().map(Controller::palette) else { return };
        self.as_mut().set_fg(qcolor(p.fg));
        self.as_mut().set_bg(qcolor(p.bg));
        self.as_mut().set_accent(qcolor(p.accent));
        self.as_mut().set_accent_text(qcolor(p.on_accent()));
        self.as_mut().set_error(qcolor(p.error));
        let Some((style, look, caret)) = self.as_ref().rust().ctl.as_ref().map(|c| (c.style(), c.panel_look(), c.styled_caret())) else {
            return;
        };
        self.as_mut().set_style(QString::from(style.key()));
        self.as_mut().set_styled_caret(caret);
        self.as_mut().set_frost(look.frost);
        self.as_mut().set_panel_shadow(look.shadow() as i32);
        self.as_mut().set_shadow_room(look.room() as i32);
        self.as_mut().set_panel_radius(look.radius() as i32);
        // The panel is drawn when QML lays it out (`paintPanel`), which a
        // colour change doesn't cause.
        self.as_mut().repaint(&QString::from("panel"));
    }

    pub fn submit(self: Pin<&mut Self>, text: &QString) -> bool {
        let text = text.to_string();
        self.with_ctl(|c| c.submit(&text))
    }

    pub fn answer(self: Pin<&mut Self>, ask_id: &QString, label: &QString) {
        let (id, label) = (ask_id.to_string(), label.to_string());
        self.with_ctl(|c| c.answer_button(&id, &label));
    }

    pub fn close(self: Pin<&mut Self>) {
        self.with_ctl(|c| {
            if c.is_open() {
                c.hide()
            }
        });
    }

    pub fn stop_all(self: Pin<&mut Self>) {
        self.with_ctl(Controller::stop_all);
    }

    pub fn new_conversation(self: Pin<&mut Self>) {
        self.with_ctl(Controller::new_conversation);
    }

    pub fn copy_history(self: Pin<&mut Self>) {
        self.with_ctl(Controller::copy_history);
    }

    pub fn on_screen(mut self: Pin<&mut Self>) {
        self.as_mut().set_awaiting_frame(false);
        // Only the log changes: no need to show anything afterwards.
        if let Some(c) = self.as_mut().rust_mut().ctl.as_mut() {
            c.on_screen();
        }
    }

    pub fn tr(&self, key: &QString, _lang: &QString) -> QString {
        QString::from(fsc_core::ui_text::tr(&key.to_string()))
    }

    pub fn past_list(self: Pin<&mut Self>) -> QString {
        QString::from(&self.with_ctl(|c| c.past_list()))
    }

    pub fn past_read(self: Pin<&mut Self>, path: &QString) -> QString {
        let path = path.to_string();
        QString::from(&self.with_ctl(|c| c.past_read(&path)))
    }

    pub fn copy_text(self: Pin<&mut Self>, text: &QString) {
        qobject::set_clipboard(text);
        self.with_ctl(|c| c.flash_meta(fsc_core::ui_text::tr("COPIED")));
    }

    pub fn read_aloud(self: Pin<&mut Self>, key: f64) {
        if key.is_finite() && key >= 1.0 {
            self.with_ctl(|c| c.read_aloud(key as u64));
        }
    }

    pub fn set_entry_empty(self: Pin<&mut Self>, empty: bool) {
        self.with_ctl(|c| c.set_entry_empty(empty));
    }

    pub fn frame(mut self: Pin<&mut Self>, dt: f64, viz_w: f64, viz_h: f64, status_w: f64, status_h: f64) {
        let (viz, status, still) = {
            let mut rust = self.as_mut().rust_mut();
            let scale = rust.scale;
            let Some(ctl) = rust.ctl.as_mut() else { return };
            ctl.frame(dt, viz_w);
            (
                ctl.draw_viz(viz_w, viz_h, scale).is_some_and(|f| draw::put(Part::Viz, f)),
                ctl.draw_status(status_w, status_h, scale).is_some_and(|f| draw::put(Part::Status, f)),
                ctl.still(),
            )
        };
        if viz {
            self.as_mut().repaint(&QString::from("viz"));
        }
        if status {
            self.as_mut().repaint(&QString::from("status"));
        }
        if still {
            self.as_mut().set_moving(false);
        }
    }

    pub fn paint_panel(mut self: Pin<&mut Self>, w: f64, h: f64, header_bottom: f64, viz_top: f64, viz_bottom: f64, text_top: f64) {
        let regions = panel::Regions { header_bottom, graphic_top: viz_top, graphic_bottom: viz_bottom, text_top };
        let frame = {
            let this = self.as_ref();
            let Some(ctl) = this.rust().ctl.as_ref() else { return };
            ctl.draw_panel(w, h, regions, this.rust().scale)
        };
        if let Some(f) = frame {
            draw::put(Part::Panel, f);
            self.as_mut().repaint(&QString::from("panel"));
        }
    }

    pub fn set_system_colors(self: Pin<&mut Self>, bg: &QColor, fg: &QColor, accent: &QColor) {
        let sys = SystemColors { bg: rgb(bg), fg: rgb(fg), accent: rgb(accent) };
        self.with_ctl(|c| c.set_system_colors(sys));
    }

    /// # Safety
    /// `window` is the popup's live Window, from QML (or null).
    pub unsafe fn float_window_from_qml(self: Pin<&mut Self>, window: *mut qobject::QObject, activate: bool) {
        let this = self.as_ref();
        let Some(ctl) = this.rust().ctl.as_ref() else { return };
        let dark = ctl.palette().mode == ThemeMode::Dark;
        // SAFETY: QML passes its own window object, alive for this call.
        unsafe { qobject::float_window(window, activate, ctl.glass(), dark, ctl.panel_look().radius()) };
    }

    /// # Safety
    /// `layer_window` is the attached `LayerShell.Window` object, from QML.
    pub unsafe fn marker_margins(self: Pin<&mut Self>, layer_window: *mut qobject::QObject) {
        unsafe { qobject::set_margins(layer_window, 0, 0, 0, MARKER_MARGIN) };
    }

    /// # Safety
    /// `layer_window` is the attached `LayerShell.Window` object, from QML.
    pub unsafe fn layer_margins(self: Pin<&mut Self>, layer_window: *mut qobject::QObject) {
        let this = self.as_ref();
        let Some(ctl) = this.rust().ctl.as_ref() else { return };
        let ui = &ctl.cfg.ui;
        let (top, bottom, left, right) = ui.anchor.edges();
        // Less the shadow's room, so the panel itself is where they say.
        let room = ctl.panel_look().room() as i32;
        let m = |on: bool, v: i32| if on { v - room } else { 0 };
        // SAFETY: QML passes the live attached object (or null, which is checked).
        unsafe {
            qobject::set_margins(layer_window, m(left, ui.margin_x), m(top, ui.margin), m(right, ui.margin_x), m(bottom, ui.margin));
        }
    }

    /// # Safety
    /// `window` is the popup's live Window, from QML (or null).
    pub unsafe fn fit_layer(self: Pin<&mut Self>, window: *mut qobject::QObject, width: i32, height: i32) {
        let this = self.as_ref();
        let Some(look) = this.rust().ctl.as_ref().map(Controller::panel_look) else { return };
        let room = look.room() as i32;
        let (w, h) = (width - 2 * room, height - 2 * room);
        // SAFETY: the helpers check it's a window.
        unsafe {
            qobject::set_mask(window, room, room, w, h);
            qobject::blur_behind(window, room, room, w, h, look.radius() as i32, look.see_through());
        }
    }

    pub fn windows_blur_from_qml(&self) -> bool {
        qobject::windows_blur()
    }

    /// # Safety
    /// `window` is the settings window, live, from QML (or null).
    pub unsafe fn blur_window_from_qml(&self, window: *mut qobject::QObject, on: bool) {
        // SAFETY: the helper checks it's a window.
        unsafe { qobject::blur_window(window, on) };
    }

    pub fn layer_hidden(self: Pin<&mut Self>) {
        qobject::forget_blur();
    }

    /// # Safety
    /// `window` is the popup's live Window, from QML (or null).
    pub unsafe fn place_window(self: Pin<&mut Self>, window: *mut qobject::QObject, opening: bool) {
        let this = self.as_ref();
        let Some(ctl) = this.rust().ctl.as_ref() else { return };
        let ui = &ctl.cfg.ui;
        // SAFETY: QML passes its own window object, alive for this call;
        // the helpers check it's a window.
        let (area, now) = unsafe { (qobject::screen_area(window), qobject::window_rect(window)) };
        if area.width() <= 0 || area.height() <= 0 {
            return;
        }
        let area = (area.x(), area.y(), area.width(), area.height());
        let size = (now.width(), now.height());
        let (x, y) = ui.anchor.place(area, size, ui.margin, ui.margin_x);
        let to = if opening {
            (x, y)
        } else if ui.anchor.bottom() {
            (now.x(), y)
        } else {
            // Growing keeps the top edge, unless that runs it off the bottom.
            (now.x(), now.y().min(area.1 + area.3 - size.1).max(area.1))
        };
        if to != (now.x(), now.y()) {
            // SAFETY: as above.
            unsafe { qobject::move_window(window, to.0, to.1) };
        }
    }
}

#[derive(Default)]
pub struct RasterRust {
    part: QString,
}

impl cxx_qt::Initialize for qobject::Raster {
    fn initialize(self: Pin<&mut Self>) {}
}

impl qobject::Raster {
    /// # Safety
    /// Qt passes a painter that's active for this call.
    unsafe fn paint(self: Pin<&mut Self>, painter: *mut qobject::QPainter) {
        let Some(part) = Part::from_name(&self.as_ref().rust().part.to_string()) else { return };
        // SAFETY: Qt's painter is valid for the duration of paint().
        let Some(painter) = (unsafe { painter.as_mut() }) else { return };
        // SAFETY: the painter isn't moved while pinned here.
        let mut painter = unsafe { Pin::new_unchecked(painter) };
        draw::with(part, |f| {
            // SAFETY: the bytes are premultiplied RGBA, `w` x `h`, as stated.
            let img = unsafe { QImage::from_raw_bytes(f.data.clone(), f.w as i32, f.h as i32, QImageFormat::Format_RGBA8888_Premultiplied) };
            let (lw, lh) = f.logical;
            painter.as_mut().draw_image(&QRect::new(0, 0, lw.round() as i32, lh.round() as i32), &img);
        });
    }
}
