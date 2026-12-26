// ext-background-effect-v1, spoken on Qt's own Wayland connection. The two
// protocol files beside this one are written by wayland-scanner from
// wayland-protocols' staging/ext-background-effect:
//   wayland-scanner client-header XML ext-background-effect-v1.h
//   wayland-scanner private-code  XML ext-background-effect-v1.c.h
#include "blur.h"

#include <QtGui/QGuiApplication>
#include <QtGui/QWindow>

#if defined(__linux__) && __has_include(<qpa/qplatformnativeinterface.h>)

#include <cmath>
#include <cstring>

#include <qpa/qplatformnativeinterface.h>
#include <wayland-client.h>

#include "ext-background-effect-v1.h"

// (Written for C: in C++ its constants are private to this file anyway.)
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wattributes"
#include "ext-background-effect-v1.c.h"
#pragma GCC diagnostic pop

namespace fsc {
namespace {

wl_compositor* g_compositor = nullptr;
ext_background_effect_manager_v1* g_manager = nullptr;
uint32_t g_can = 0; // the manager's capabilities

// A window's surface, and its effect.
struct Blurred {
    wl_surface* surface = nullptr;
    ext_background_effect_surface_v1* effect = nullptr;

    void forget()
    {
        if (effect)
            ext_background_effect_surface_v1_destroy(effect);
        effect = nullptr;
        surface = nullptr;
    }
};
Blurred g_popup;
Blurred g_settings;

// Our own wl_compositor (for regions) and the effect's manager, once.
bool ready(wl_display* display)
{
    static bool asked = false;
    if (asked)
        return g_compositor && g_manager;
    asked = true;
    static const ext_background_effect_manager_v1_listener capabilities = {
        [](void*, ext_background_effect_manager_v1*, uint32_t can) { g_can = can; },
    };
    static const wl_registry_listener globals = {
        [](void*, wl_registry* registry, uint32_t name, const char* interface, uint32_t) {
            if (!std::strcmp(interface, wl_compositor_interface.name)) {
                g_compositor = static_cast<wl_compositor*>(wl_registry_bind(registry, name, &wl_compositor_interface, 1));
            } else if (!std::strcmp(interface, ext_background_effect_manager_v1_interface.name)) {
                g_manager = static_cast<ext_background_effect_manager_v1*>(
                    wl_registry_bind(registry, name, &ext_background_effect_manager_v1_interface, 1));
                ext_background_effect_manager_v1_add_listener(g_manager, &capabilities, nullptr);
            }
        },
        [](void*, wl_registry*, uint32_t) {},
    };
    // On a queue of our own: Qt's events stay Qt's to handle.
    wl_event_queue* queue = wl_display_create_queue(display);
    auto* wrapped = static_cast<wl_display*>(wl_proxy_create_wrapper(display));
    wl_proxy_set_queue(reinterpret_cast<wl_proxy*>(wrapped), queue);
    wl_registry* registry = wl_display_get_registry(wrapped);
    wl_proxy_wrapper_destroy(wrapped);
    wl_registry_add_listener(registry, &globals, nullptr);
    wl_display_roundtrip_queue(display, queue);
    wl_display_roundtrip_queue(display, queue); // what the manager can do
    wl_registry_destroy(registry);
    // What's kept moves to Qt's queue, so ours can go.
    if (g_compositor)
        wl_proxy_set_queue(reinterpret_cast<wl_proxy*>(g_compositor), nullptr);
    if (g_manager)
        wl_proxy_set_queue(reinterpret_cast<wl_proxy*>(g_manager), nullptr);
    wl_event_queue_destroy(queue);
    return g_compositor && g_manager;
}

// Qt's Wayland connection, if that's what it's on.
wl_display* connection()
{
    QPlatformNativeInterface* native = QGuiApplication::platformNativeInterface();
    if (!native || !QGuiApplication::platformName().startsWith(QLatin1String("wayland")))
        return nullptr;
    return static_cast<wl_display*>(native->nativeResourceForIntegration("wl_display"));
}

// `kept` is this window's now: false if it can't be blurred behind.
bool attach(Blurred& kept, QObject* object)
{
    auto* window = qobject_cast<QWindow*>(object);
    wl_display* display = connection();
    if (!window || !display)
        return false;
    auto* surface = static_cast<wl_surface*>(QGuiApplication::platformNativeInterface()->nativeResourceForWindow("surface", window));
    if (!surface || !ready(display))
        return false;
    if (surface != kept.surface) {
        kept.forget();
        kept.effect = ext_background_effect_manager_v1_get_background_effect(g_manager, surface);
        kept.surface = surface;
    }
    return true;
}

} // namespace

void forget_blur()
{
    g_popup.forget();
}

bool windows_blur()
{
    wl_display* display = connection();
    if (!display)
        return false;
    return qEnvironmentVariableIsSet("HYPRLAND_INSTANCE_SIGNATURE")
        || (ready(display) && (g_can & EXT_BACKGROUND_EFFECT_MANAGER_V1_CAPABILITY_BLUR));
}

void blur_window(QObject* object, bool on)
{
    if (!object) {
        g_settings.forget();
        return;
    }
    if (qEnvironmentVariableIsSet("HYPRLAND_INSTANCE_SIGNATURE") || !attach(g_settings, object))
        return;
    wl_region* region = wl_compositor_create_region(g_compositor);
    // The compositor cuts it to the window, whatever size that's made.
    if (on)
        wl_region_add(region, 0, 0, INT32_MAX, INT32_MAX);
    ext_background_effect_surface_v1_set_blur_region(g_settings.effect, region);
    wl_region_destroy(region);
}

void blur_behind(QObject* object, int x, int y, int w, int h, int radius, bool on)
{
    if (!attach(g_popup, object))
        return;
    // An empty region is "no blur"; none at all would leave it to the rule.
    wl_region* region = wl_compositor_create_region(g_compositor);
    if (on && w > 0 && h > 0) {
        const int r = qBound(0, radius, qMin(w, h) / 2);
        wl_region_add(region, x, y + r, w, h - 2 * r);
        // The round corners, a row at a time, never outside the panel.
        for (int row = 0; row < r; ++row) {
            const double up = r - row;
            const int in = r - int(std::sqrt(double(r) * r - up * up));
            if (in * 2 >= w)
                continue;
            wl_region_add(region, x + in, y + row, w - 2 * in, 1);
            wl_region_add(region, x + in, y + h - 1 - row, w - 2 * in, 1);
        }
    }
    ext_background_effect_surface_v1_set_blur_region(g_popup.effect, region);
    wl_region_destroy(region);
}

} // namespace fsc

#else

namespace fsc {
void blur_behind(QObject*, int, int, int, int, int, bool) {}
void forget_blur() {}
bool windows_blur()
{
    return QGuiApplication::platformName().startsWith(QLatin1String("wayland"))
        && qEnvironmentVariableIsSet("HYPRLAND_INSTANCE_SIGNATURE");
}
void blur_window(QObject*, bool) {}
} // namespace fsc

#endif
