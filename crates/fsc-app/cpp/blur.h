// Linux: which part of the layer popup the compositor blurs behind (blur.cpp).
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

} // namespace fsc
