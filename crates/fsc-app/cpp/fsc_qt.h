// The few Qt calls the bridge needs that cxx-qt-lib doesn't bind.
#pragma once

#include <QtCore/QByteArray>
#include <QtCore/QCoreApplication>
#include <QtCore/QMargins>
#include <QtCore/QMimeData>
#include <QtCore/QMetaObject>
#include <QtCore/QObject>
#include <QtCore/QPointer>
#include <QtCore/QRect>
#include <QtCore/QString>
#include <QtCore/QVariant>
#include <QtGui/QClipboard>
#include <QtGui/QFont>
#include <QtGui/QFontDatabase>
#include <QtGui/QGuiApplication>
#include <QtGui/QIcon>
#include <QtGui/QScreen>
#include <QtGui/QWindow>
#include <QtQuick/QQuickWindow>
#include <QtQuick/QSGRendererInterface>

#include "blur.h"
#include "rust/cxx.h"

#ifdef __linux__
#include <cstring>
#include <wayland-client.h>
#if QT_CONFIG(opengl)
#include <QtGui/QOffscreenSurface>
#include <QtGui/QOpenGLContext>
#endif
#endif

#ifdef _WIN32
#include <QtCore/QOperatingSystemVersion>
#ifndef NOMINMAX
#define NOMINMAX
#endif
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <dwmapi.h>
#endif

#ifdef __APPLE__
#include <CoreGraphics/CGGeometry.h>
#include <objc/message.h>
#include <objc/runtime.h>
#endif

namespace fsc {

inline void set_clipboard(const QString& text)
{
    if (QClipboard* c = QGuiApplication::clipboard()) {
        c->setText(text);
    }
}

// Whether the system has a font family.
inline bool has_font(const QString& family)
{
    return QFontDatabase::hasFamily(family);
}

// Make a font built into fscd available, to fscd alone. Its bytes are used
// where they are, so they must stay (they're static).
inline void add_font(rust::Slice<const uint8_t> bytes)
{
    QFontDatabase::addApplicationFontFromData(
        QByteArray::fromRawData(reinterpret_cast<const char*>(bytes.data()), qsizetype(bytes.size())));
}

// Where `family` isn't installed, or lacks a character, `other` is used.
inline void back_font(const QString& family, const QString& other)
{
    QFont::insertSubstitution(family, other);
}

// The part of a window that takes the pointer; the rest lets it through to
// what's behind.
inline void set_mask(QObject* window, int x, int y, int w, int h)
{
    if (auto* win = qobject_cast<QWindow*>(window)) {
        win->setMask(QRegion(x, y, w, h));
    }
}

// LayerShellQt's `margins` is a QMargins, which QML can't write. Set
// through the property system, so nothing links against LayerShellQt.
inline void set_margins(QObject* layer_window, int left, int top, int right, int bottom)
{
    if (layer_window) {
        layer_window->setProperty("margins", QVariant::fromValue(QMargins(left, top, right, bottom)));
    }
}

// The part of a window's screen it may use: on macOS, less the menu bar
// and the Dock. Empty if it's no window or has no screen yet.
inline QRect screen_area(QObject* window)
{
    auto* w = qobject_cast<QWindow*>(window);
    return w && w->screen() ? w->screen()->availableGeometry() : QRect();
}

// A window's place and size on the virtual desktop.
inline QRect window_rect(QObject* window)
{
    auto* w = qobject_cast<QWindow*>(window);
    return w ? w->geometry() : QRect();
}

inline void move_window(QObject* window, int x, int y)
{
    if (auto* w = qobject_cast<QWindow*>(window)) {
        w->setPosition(x, y);
    }
}

// Leave the event loop. Not quit(): in Qt 6 that first asks every window
// to close, and the popup refuses (closing it only hides it).
inline void quit_app()
{
    QCoreApplication::exit(0);
}

// Linux: whether an OpenGL context can be made and used, as Qt Quick draws
// with OpenGL there and aborts when it can't (no graphics driver it can
// load, or one that makes contexts it can't make current). Call once the
// QGuiApplication exists. Elsewhere: true.
inline bool opengl_works()
{
#if defined(__linux__) && QT_CONFIG(opengl)
    QOpenGLContext context;
    if (!context.create())
        return false;
    QOffscreenSurface surface;
    surface.setFormat(context.format());
    surface.create();
    if (!surface.isValid() || !context.makeCurrent(&surface))
        return false;
    context.doneCurrent();
    return true;
#else
    return true;
#endif
}

// Have Qt Quick draw in software. Before the first window is made.
inline void draw_in_software()
{
    QQuickWindow::setGraphicsApi(QSGRendererInterface::Software);
}

// Windows: Qt Quick windows get an alpha channel, without which the popup's
// see-through panel and rounded corners come out opaque and square. (Qt
// then draws through DirectComposition.) Before the first window is made.
// Nothing elsewhere: Wayland and macOS windows have one already.
inline void alpha_windows()
{
#ifdef _WIN32
    QQuickWindow::setDefaultAlphaBuffer(true);
#endif
}

// Windows: whether the popup gets a blur behind it and the system's round
// corners (win::backdrop): Windows 11 22H2, build 22621, and later.
// Elsewhere: false.
inline bool window_backdrop()
{
#ifdef _WIN32
    return QOperatingSystemVersion::currentType() == QOperatingSystemVersion::Windows
        && QOperatingSystemVersion::current().microVersion() >= 22621;
#else
    return false;
#endif
}

#ifdef _WIN32
namespace win {
// From dwmapi.h, by number: older SDKs lack the names.
constexpr DWORD USE_IMMERSIVE_DARK_MODE = 20;   // DWMWA_USE_IMMERSIVE_DARK_MODE
constexpr DWORD WINDOW_CORNER_PREFERENCE = 33;  // DWMWA_WINDOW_CORNER_PREFERENCE
constexpr int CORNER_DONOTROUND = 1;            // DWMWCP_DONOTROUND
constexpr int CORNER_ROUND = 2;                 // DWMWCP_ROUND: 8 px, scaled

// user32's SetWindowCompositionAttribute, which has no header: the blur
// behind a window as the taskbar and Start have it (TranslucentTB uses it).
struct AccentPolicy {
    int state;
    int flags;
    DWORD gradient;  // 0xAABBGGRR, a tint the system draws under the window
    int animation;
};
struct CompositionData {
    int attribute;
    void* data;
    SIZE_T size;
};
constexpr int ACCENT_DISABLED = 0;
constexpr int ACCENT_ACRYLIC = 4;               // ACCENT_ENABLE_ACRYLICBLURBEHIND
constexpr int WCA_ACCENT_POLICY = 19;

inline void accent(HWND hwnd, int state)
{
    using Set = BOOL(WINAPI*)(HWND, CompositionData*);
    static const Set set = [] {
        HMODULE user32 = GetModuleHandleW(L"user32.dll");
        return user32 ? reinterpret_cast<Set>(GetProcAddress(user32, "SetWindowCompositionAttribute")) : nullptr;
    }();
    if (!set) {
        return;
    }
    // Next to no tint of its own: the panel draws acrylic's. Not none, as
    // some builds draw a zero-alpha gradient as solid.
    AccentPolicy policy{state, 0, 0x01000000, 0};
    CompositionData data{WCA_ACCENT_POLICY, &policy, sizeof policy};
    set(hwnd, &data);
}

// A blur behind the whole window (`blur`), or none. The window is then
// rounded by the system, at its own radius, which the panel is drawn to
// (panel::WINDOWS_RADIUS), as the blur covers the window's whole shape.
// Without the blur the window stays square, and its corners are
// see-through where the panel's round ones leave them.
//
// The blur is the composition attribute's, not the documented system
// backdrop (DWMWA_SYSTEMBACKDROP_TYPE): that drew solid grey instead
// (2026-12-13, Windows 11 26300), as it does for an inactive window or with
// transparency effects off. Where the accent's blur isn't drawn, the
// desktop shows through unblurred, as under the other styles.
inline void backdrop(HWND hwnd, bool blur, bool dark)
{
    BOOL dark_mode = dark ? TRUE : FALSE;
    DwmSetWindowAttribute(hwnd, USE_IMMERSIVE_DARK_MODE, &dark_mode, sizeof dark_mode);
    int corner = blur ? CORNER_ROUND : CORNER_DONOTROUND;
    DwmSetWindowAttribute(hwnd, WINDOW_CORNER_PREFERENCE, &corner, sizeof corner);
    accent(hwnd, blur ? ACCENT_ACRYLIC : ACCENT_DISABLED);
}
} // namespace win
#endif

// Whether the Wayland compositor offers wlr-layer-shell, which the layer
// popup needs (GNOME's doesn't). Asked over a short connection of its own.
// Elsewhere: false.
inline bool has_layer_shell()
{
#ifdef __linux__
    wl_display* display = wl_display_connect(nullptr);
    if (!display)
        return false;
    bool found = false;
    static const wl_registry_listener listener = {
        [](void* data, wl_registry*, uint32_t, const char* interface, uint32_t) {
            if (std::strcmp(interface, "zwlr_layer_shell_v1") == 0)
                *static_cast<bool*>(data) = true;
        },
        [](void*, wl_registry*, uint32_t) {},
    };
    wl_registry* registry = wl_display_get_registry(display);
    wl_registry_add_listener(registry, &listener, &found);
    wl_display_roundtrip(display);
    wl_registry_destroy(registry);
    wl_display_disconnect(display);
    return found;
#else
    return false;
#endif
}

// The window icon, from the installed icon theme.
inline void set_icon_name(const QString& name)
{
    QGuiApplication::setWindowIcon(QIcon::fromTheme(name));
}

#ifdef __APPLE__
namespace mac {
// Objective-C messages from C++, through the runtime (no .mm file needed).
inline id send(id obj, const char* sel)
{
    return reinterpret_cast<id (*)(id, SEL)>(objc_msgSend)(obj, sel_registerName(sel));
}
inline bool responds(id obj, const char* sel)
{
    return reinterpret_cast<BOOL (*)(id, SEL, SEL)>(objc_msgSend)(obj, sel_registerName("respondsToSelector:"), sel_registerName(sel));
}
inline id cls(const char* name)
{
    return reinterpret_cast<id>(objc_getClass(name));
}
inline id string(const char* s)
{
    return reinterpret_cast<id (*)(id, SEL, const char*)>(objc_msgSend)(cls("NSString"), sel_registerName("stringWithUTF8String:"), s);
}
inline void set_bool(id obj, const char* sel, bool v)
{
    reinterpret_cast<void (*)(id, SEL, BOOL)>(objc_msgSend)(obj, sel_registerName(sel), v ? YES : NO);
}
inline void set_long(id obj, const char* sel, long v)
{
    reinterpret_cast<void (*)(id, SEL, long)>(objc_msgSend)(obj, sel_registerName(sel), v);
}
inline void set_double(id obj, const char* sel, double v)
{
    reinterpret_cast<void (*)(id, SEL, CGFloat)>(objc_msgSend)(obj, sel_registerName(sel), static_cast<CGFloat>(v));
}
inline void set_id(id obj, const char* sel, id v)
{
    reinterpret_cast<void (*)(id, SEL, id)>(objc_msgSend)(obj, sel_registerName(sel), v);
}

// The name the glass view goes by, so it's found again and made once.
inline constexpr const char* GLASS_ID = "dev.fsc.glass";

// The glass view among `frame`'s subviews, or null.
inline id find_glass(id frame)
{
    id views = send(frame, "subviews");
    id want = string(GLASS_ID);
    auto count = reinterpret_cast<unsigned long (*)(id, SEL)>(objc_msgSend)(views, sel_registerName("count"));
    for (unsigned long i = 0; i < count; i++) {
        id v = reinterpret_cast<id (*)(id, SEL, unsigned long)>(objc_msgSend)(views, sel_registerName("objectAtIndex:"), i);
        id name = send(v, "identifier");
        if (name && reinterpret_cast<BOOL (*)(id, SEL, id)>(objc_msgSend)(name, sel_registerName("isEqualToString:"), want)) {
            return v;
        }
    }
    return nullptr;
}

// Put the system's glass behind the window's content: Liquid Glass
// (NSGlassEffectView, macOS 26 and later), else the frosted blur
// (NSVisualEffectView). It's a sibling just below Qt's view rather than its
// parent, so Qt still sees its view as the window's content view and keeps
// sizing the window itself. The window goes clear around it, with a shadow
// that follows the rounded shape. Without `on`, the glass is taken away.
inline void glass(id nswindow, double w, double h, bool on, bool dark, double radius)
{
    id content = send(nswindow, "contentView");
    id frame = content ? send(content, "superview") : nullptr;
    if (!frame) {
        return;
    }
    id existing = find_glass(frame);
    // The whole window is clipped to the panel's rounded shape. Without
    // this, something in it still counts as a rectangle, and macOS draws its
    // focused-window rim (and the shadow) around the square corners.
    set_bool(frame, "setWantsLayer:", true);
    id clip = send(frame, "layer");
    if (clip) {
        set_double(clip, "setCornerRadius:", on ? radius : 0.0);
        set_bool(clip, "setMasksToBounds:", on);
        if (responds(clip, "setCornerCurve:")) {
            set_id(clip, "setCornerCurve:", string("continuous"));
        }
    }
    if (!on) {
        if (existing) {
            send(existing, "removeFromSuperview");
        }
        return;
    }
    if (!existing) {
        id liquid = cls("NSGlassEffectView");
        id v = send(send(liquid ? liquid : cls("NSVisualEffectView"), "alloc"), "init");
        if (!v) {
            return;
        }
        reinterpret_cast<void (*)(id, SEL, CGRect)>(objc_msgSend)(v, sel_registerName("setFrame:"), CGRectMake(0, 0, w, h));
        // NSViewWidthSizable | NSViewHeightSizable: it follows the window.
        set_long(v, "setAutoresizingMask:", 2 | 16);
        set_id(v, "setIdentifier:", string(GLASS_ID));
        if (liquid) {
            set_double(v, "setCornerRadius:", radius);
        } else {
            set_long(v, "setMaterial:", 6);     // NSVisualEffectMaterialPopover
            set_long(v, "setBlendingMode:", 0); // behind the window
            set_long(v, "setState:", 1);        // active even when fscd isn't
            set_bool(v, "setWantsLayer:", true);
            id layer = send(v, "layer");
            if (layer) {
                set_double(layer, "setCornerRadius:", radius);
                set_bool(layer, "setMasksToBounds:", true);
            }
        }
        // NSWindowBelow
        reinterpret_cast<void (*)(id, SEL, id, long, id)>(objc_msgSend)(
            frame, sel_registerName("addSubview:positioned:relativeTo:"), v, -1L, content);
        send(v, "release"); // the window's view now holds it
    }
    set_bool(nswindow, "setOpaque:", false);
    set_id(nswindow, "setBackgroundColor:", send(cls("NSColor"), "clearColor"));
    set_bool(nswindow, "setHasShadow:", true);
    // Light or dark glass, matching the panel drawn over it.
    id look = reinterpret_cast<id (*)(id, SEL, id)>(objc_msgSend)(
        cls("NSAppearance"), sel_registerName("appearanceNamed:"), string(dark ? "NSAppearanceNameDarkAqua" : "NSAppearanceNameAqua"));
    set_id(nswindow, "setAppearance:", look);
    // The shadow is cut from what's drawn, which changes as it grows.
    send(nswindow, "invalidateShadow");
}
} // namespace mac
#endif

// macOS: fscd, which has no Dock icon to click, becomes the active app, so
// its window is in front and typing goes to it. Nothing elsewhere.
inline void activate_app()
{
#ifdef __APPLE__
    id app = mac::send(reinterpret_cast<id>(objc_getClass("NSApplication")), "sharedApplication");
    if (app && mac::responds(app, "activate")) {
        mac::send(app, "activate"); // macOS 14 and later
    } else if (app) {
        reinterpret_cast<void (*)(id, SEL, BOOL)>(objc_msgSend)(app, sel_registerName("activateIgnoringOtherApps:"), YES);
    }
#endif
}

// macOS: a left click on the menu bar icon calls `backend`'s trayClicked().
// Qt gives the icon its menu, and AppKit then opens that at any click; so a
// plain left click is taken before it gets there. A right click, a click with
// Control held and VoiceOver open the menu as ever, in its place below the
// icon. (So would a left click, if the system stopped passing it by here.)
inline void watch_tray_clicks(QObject* backend)
{
#ifdef __APPLE__
    static bool watching = false;
    if (watching || !backend) {
        return;
    }
    watching = true;
    QPointer<QObject> to(backend);
    id (^seen)(id) = ^id(id event) {
        id window = mac::send(event, "window");
        Class bar = objc_getClass("NSStatusBarWindow");
        // Only this app's own events come here, and this is its only icon.
        if (!to || !window || !bar || !reinterpret_cast<BOOL (*)(id, SEL, Class)>(objc_msgSend)(window, sel_registerName("isKindOfClass:"), bar)) {
            return event;
        }
        auto held = reinterpret_cast<unsigned long (*)(id, SEL)>(objc_msgSend)(event, sel_registerName("modifierFlags"));
        // Control: a right click. Command: the icon is dragged elsewhere.
        if (held & ((1UL << 18) | (1UL << 20))) {
            return event;
        }
        // Of a double click, the first counts.
        if (reinterpret_cast<long (*)(id, SEL)>(objc_msgSend)(event, sel_registerName("clickCount")) < 2) {
            QMetaObject::invokeMethod(to.data(), "trayClicked", Qt::QueuedConnection);
        }
        return nullptr;
    };
    // NSEventMaskLeftMouseDown. It's kept for good, as is the block, which is
    // copied.
    id monitor = reinterpret_cast<id (*)(id, SEL, unsigned long long, id (^)(id))>(objc_msgSend)(
        mac::cls("NSEvent"), sel_registerName("addLocalMonitorForEventsMatchingMask:handler:"), 1ULL << 1, seen);
    mac::send(monitor, "retain");
#else
    Q_UNUSED(backend);
#endif
}

// macOS: make the popup's window float like a launcher's. It shows on every
// Space and over full-screen apps, stays above other windows, and isn't
// hidden by macOS when another app becomes active (fscd keeps track of
// whether it's shown). With `activate`, fscd also becomes the active app,
// so typing goes to the popup. `glass` puts macOS's glass behind it (see
// mac::glass), light or dark, its corners `radius` round.
// Windows: `glass` puts the system's acrylic behind it (win::backdrop),
// light or dark; the rest is the window's own (WindowPopup.qml).
// Nothing elsewhere. Called again as the popup changes size or theme; it's
// cheap.
inline void float_window(QObject* window, bool activate, bool glass, bool dark, double radius)
{
#if defined(_WIN32)
    (void)activate;
    (void)radius;
    auto* w = qobject_cast<QWindow*>(window);
    if (w) {
        win::backdrop(reinterpret_cast<HWND>(w->winId()), glass, dark);
    }
#elif defined(__APPLE__)
    auto* w = qobject_cast<QWindow*>(window);
    if (!w) {
        return;
    }
    // On macOS a window's id is its NSView (made now if need be).
    id view = reinterpret_cast<id>(w->winId());
    id nswindow = view ? mac::send(view, "window") : nullptr;
    if (nswindow) {
        // NSWindowCollectionBehaviorCanJoinAllSpaces | ...FullScreenAuxiliary
        const unsigned long behavior = (1UL << 0) | (1UL << 8);
        reinterpret_cast<void (*)(id, SEL, unsigned long)>(objc_msgSend)(
            nswindow, sel_registerName("setCollectionBehavior:"), behavior);
        // NSFloatingWindowLevel
        reinterpret_cast<void (*)(id, SEL, long)>(objc_msgSend)(nswindow, sel_registerName("setLevel:"), 3L);
        reinterpret_cast<void (*)(id, SEL, BOOL)>(objc_msgSend)(nswindow, sel_registerName("setHidesOnDeactivate:"), NO);
        mac::glass(nswindow, w->width(), w->height(), glass, dark, radius);
    }
    if (activate) {
        activate_app();
    }
#else
    (void)window;
    (void)activate;
    (void)glass;
    (void)dark;
    (void)radius;
#endif
}

#ifdef __APPLE__
namespace mac {
// Qt's original handlers, called when the event is a real click.
inline IMP tray_clicked = nullptr;
inline IMP tray_tracking = nullptr;

// Whether the event being handled is a mouse button going down or up, the
// only kind Qt's tray handler can ask for a click count without AppKit
// throwing.
inline bool is_click()
{
    id app = send(reinterpret_cast<id>(objc_getClass("NSApplication")), "sharedApplication");
    id event = app ? send(app, "currentEvent") : nullptr;
    if (!event) {
        return false;
    }
    auto type = reinterpret_cast<unsigned long (*)(id, SEL)>(objc_msgSend)(event, sel_registerName("type"));
    // Left, right and other buttons, down and up.
    return type == 1 || type == 2 || type == 3 || type == 4 || type == 25 || type == 26;
}

inline void on_tray_clicked(id self, SEL sel)
{
    if (tray_clicked && is_click()) {
        reinterpret_cast<void (*)(id, SEL)>(tray_clicked)(self, sel);
    }
}

inline void on_tray_tracking(id self, SEL sel, id note)
{
    if (tray_tracking && is_click()) {
        reinterpret_cast<void (*)(id, SEL, id)>(tray_tracking)(self, sel, note);
    }
}
} // namespace mac
#endif

// macOS 27: clicking the menu-bar icon can kill the app. Qt (up to 6.11.1)
// asks the current event for its click count when the icon is clicked or
// its menu opens, and on macOS 27 that event can be a mouse-exit, for
// which AppKit throws. Qt's own fix (qcocoasystemtrayicon.mm, "macOS 27")
// isn't in a release yet, so this does the same from outside: Qt's two
// handlers run only for real clicks. fscd doesn't use the signal they
// send. False if Qt's tray class wasn't found (another Qt, or not macOS).
inline bool patch_tray_clicks()
{
#ifdef __APPLE__
    Class cls = objc_getClass("QStatusItemDelegate");
    if (!cls) {
        return false;
    }
    Method clicked = class_getInstanceMethod(cls, sel_registerName("statusItemClicked"));
    Method tracking = class_getInstanceMethod(cls, sel_registerName("statusItemMenuBeganTracking:"));
    if (!clicked || !tracking) {
        return false;
    }
    if (!mac::tray_clicked) {
        mac::tray_clicked = method_setImplementation(clicked, reinterpret_cast<IMP>(&mac::on_tray_clicked));
        mac::tray_tracking = method_setImplementation(tracking, reinterpret_cast<IMP>(&mac::on_tray_tracking));
    }
    return true;
#else
    return false;
#endif
}

// --- Dictation and reading aloud (src/outside.rs) ---------------------------

// The window in use, to tell later whether it's still the one: Windows, its
// handle; macOS, the frontmost app's process. 0 elsewhere.
inline int64_t foreground_window()
{
#ifdef _WIN32
    return reinterpret_cast<int64_t>(GetForegroundWindow());
#elif defined(__APPLE__)
    id app = mac::send(mac::send(mac::cls("NSWorkspace"), "sharedWorkspace"), "frontmostApplication");
    return app ? reinterpret_cast<int (*)(id, SEL)>(objc_msgSend)(app, sel_registerName("processIdentifier")) : 0;
#else
    return 0;
#endif
}

// A number that changes whenever something is copied. 0 where there's none.
inline int64_t clipboard_serial()
{
#ifdef _WIN32
    return static_cast<int64_t>(GetClipboardSequenceNumber());
#elif defined(__APPLE__)
    id board = mac::send(mac::cls("NSPasteboard"), "generalPasteboard");
    return board ? reinterpret_cast<long (*)(id, SEL)>(objc_msgSend)(board, sel_registerName("changeCount")) : 0;
#else
    return 0;
#endif
}

namespace clip {
inline QMimeData* saved = nullptr;
}

// Keep a copy of what's on the clipboard, in every form Qt can read, to put
// back (restore_clipboard). Returns clipboard_serial().
inline int64_t save_clipboard()
{
    delete clip::saved;
    clip::saved = new QMimeData;
    if (QClipboard* c = QGuiApplication::clipboard()) {
        if (const QMimeData* d = c->mimeData()) {
            for (const QString& f : d->formats()) {
                clip::saved->setData(f, d->data(f));
            }
        }
    }
    return clipboard_serial();
}

inline QString clipboard_text()
{
    QClipboard* c = QGuiApplication::clipboard();
    return c ? c->text() : QString();
}

// Put back what save_clipboard kept (only if something was copied since:
// otherwise it's still there).
inline void restore_clipboard(int64_t serial)
{
    QMimeData* d = clip::saved;
    clip::saved = nullptr;
    if (!d) {
        return;
    }
    QClipboard* c = QGuiApplication::clipboard();
    if (c && clipboard_serial() != serial) {
        c->setMimeData(d);
    } else {
        delete d;
    }
}

} // namespace fsc
