// Linux: what the compositor blurs behind the layer popup, and behind the
// settings window (blur.cpp).
#pragma once

#include <QtCore/QObject>

namespace fsc {

// Blur only behind the panel, `x, y, w, h` in the window with corners of
// `radius`, and not behind its shadow, which a Hyprland layer rule's
// ignore_alpha can't tell from it. With `on` false nothing is blurred (a
// solid panel). It takes effect with the window's next frame. Nothing
// happens where the compositor has no ext-background-effect-v1, or fsc was
// built without Qt's private headers: the layer rule alone decides there.
void blur_behind(QObject* window, int x, int y, int w, int h, int radius, bool on);

// The window is hidden: its surface is gone, and the next one starts afresh.
void forget_blur();

// Whether something blurs what's behind a see-through ordinary window:
// Hyprland does, by its own rules, or the compositor can be asked to.
bool windows_blur();

// The settings window: blur behind all of it, or with `on` false nothing.
// Hyprland is left to its rules. With no window, it's hidden: its surface
// is gone.
void blur_window(QObject* window, bool on);

} // namespace fsc
