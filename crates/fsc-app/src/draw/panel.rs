//! The popup's panel, in the theme's background colour.
//!
//! - window: a plain, full rectangle. Hyprland adds rounding, border,
//!   shadow and opacity through its window rules. On macOS it's drawn like
//!   layer, a tint over the system's glass, which rounds to `RADIUS` too;
//!   on Windows, like layer, with the system's corners (`WINDOWS_RADIUS`)
//!   over its blur.
//! - layer: rounded with a hairline edge, at `ui.opacity`, in a soft shadow
//!   of its own (qml/Shadow.qml), as Hyprland gives layers none. With
//!   `ui.gradient` the opacity follows the content: most see-through behind
//!   the visualiser, most solid behind text, with smooth fades between.
//!
//! That's the original style. HyprCustard's three (`ui.style`), with the
//! numbers from its style/spec.toml (`spec.rs`), as qml/Look.qml has them:
//!
//! - neumorphic: the background, solid at `opacity`; its shapes' shadows
//!   are worked out from it, so it has no gradient and no edge.
//! - neubrutalism: square and solid (`opacity` doesn't apply), the face
//!   lifted off the background (so the ink shows on a dark one), a thick
//!   black outline, and a hard black shadow
//!   `BRUTAL_SHADOW` to the bottom right (layer and macOS only: Hyprland
//!   frames a window).
//! - acrylic: a frosted tint, at `opacity`, with a lit rim brightest at
//!   the top; the desktop shows through, blurred where the compositor
//!   blurs it.

use tiny_skia::{GradientStop, LinearGradient, Point, SpreadMode, Transform};

use fsc_core::config::Style;

use super::{Canvas, color, rounded_rect, spec};
use crate::style::{Palette, Rgb};

pub const RADIUS: f64 = 26.0;
/// Windows 11's own window corners (DWMWCP_ROUND), which the panel takes
/// over the system's blur: the blur fills the window's shape.
pub const WINDOWS_RADIUS: f64 = 8.0;
/// Neubrutalism's panel: the hard shadow's offset (`brutal.shadow_large`),
/// and the outline's width (`brutal.ink_width`).
pub const BRUTAL_SHADOW: f64 = spec::BRUTAL_SHADOW_LARGE;
const BRUTAL_INK: f64 = spec::BRUTAL_INK_WIDTH;
/// Room round a layer popup's panel for the shadow it casts (qml/Shadow.qml).
/// Enough for the widest, neumorphic's: its offset and three times its blur.
/// The same in every style, so a change of style moves nothing.
pub const ROOM: f64 = spec::DEPTH_NORMAL * (spec::NEU_FLOAT_OFFSET + 3.0 * spec::NEU_FLOAT_BLUR);
/// Fade length between regions.
const FADE: f64 = 14.0;

/// Vertical layout of the panel, in panel coordinates.
#[derive(Debug, Clone, Copy)]
pub struct Regions {
    /// Bottom of the header (status + meta text).
    pub header_bottom: f64,
    /// Visualiser top and bottom.
    pub graphic_top: f64,
    pub graphic_bottom: f64,
    /// Where text (conversation or input) begins.
    pub text_top: f64,
}

/// How the panel is painted.
#[derive(Debug, Clone, Copy)]
pub struct Look {
    /// Rounded corners and a hairline edge (layer); a plain rectangle (window).
    pub framed: bool,
    pub opacity: f64,
    pub gradient: bool,
    /// The hairline round the edge of a framed panel. Not over macOS's
    /// glass, which has a rim of its own.
    pub edge: bool,
    pub style: Style,
    /// Acrylic: how opaque the panel's tint is.
    pub frost: f64,
    /// A layer popup: it casts its own shadow, which the compositor doesn't.
    pub layer: bool,
    /// The corners' radius, where the style rounds them: `RADIUS`, or
    /// `WINDOWS_RADIUS` over Windows' blur.
    pub corner: f64,
}

impl Look {
    /// The panel's corner radius: square in neubrutalism.
    pub fn radius(&self) -> f64 {
        if self.style == Style::Neubrutalism { 0.0 } else { self.corner }
    }

    /// Room kept at the right and bottom for neubrutalism's hard shadow.
    pub fn shadow(&self) -> f64 {
        if self.style == Style::Neubrutalism && self.framed { BRUTAL_SHADOW } else { 0.0 }
    }

    /// Room round the panel for the soft shadow of a layer popup.
    pub fn room(&self) -> f64 {
        if self.layer { ROOM } else { 0.0 }
    }

    /// What's behind shows through the panel somewhere.
    pub fn see_through(&self) -> bool {
        match self.style {
            Style::Acrylic => true,
            Style::Original => self.gradient || self.opacity < 1.0,
            Style::Neumorphic | Style::Neubrutalism => self.opacity < 1.0,
        }
    }
}

/// The panel's background. HyprCustard's dark popups are a little lighter in
/// neumorphic, to stand apart from a dark window where a dark shadow can't
/// show (its Theme.qml's popupFill); the layer popup is too.
pub fn ground(bg: Rgb, style: Style, layer: bool) -> Rgb {
    if layer && style == Style::Neumorphic && dark(bg) { bg.shade(spec::NEU_POPUP_SHADE) } else { bg }
}

/// Dark or light as qml/Look.qml decides it, so both pick the same numbers.
fn dark(bg: Rgb) -> bool {
    0.299 * bg.0 + 0.587 * bg.1 + 0.114 * bg.2 < 0.5
}

/// A spec value: on a dark background, on a light one.
fn pick(bg: Rgb, (on_dark, on_light): (f64, f64)) -> f64 {
    if dark(bg) { on_dark } else { on_light }
}

/// Gradient opacities relative to `Look::opacity`.
const HEADER: f64 = 0.72;
const GRAPHIC: f64 = 0.45;
const TEXT: f64 = 1.0;

pub fn draw(cr: &mut Canvas, w: f64, h: f64, p: &Palette, r: Regions, look: Look) {
    if w < 2.0 || h < 2.0 {
        return;
    }
    match look.style {
        Style::Original => {}
        Style::Neumorphic => return neumorphic(cr, w, h, p, look),
        Style::Neubrutalism => return neubrutalism(cr, w, h, p, look),
        Style::Acrylic => return acrylic(cr, w, h, p, look),
    }
    let bg = p.bg;
    let o = look.opacity.clamp(0.0, 1.0);
    if !look.framed {
        cr.paint(bg, o);
        return;
    }
    let Some(shape) = rounded_rect(0.5, 0.5, w - 1.0, h - 1.0, look.radius()) else { return };
    if !look.gradient {
        cr.fill(&shape, bg, o);
        if look.edge {
            hairline(cr, &shape, p);
        }
        return;
    }

    // (y, alpha) stops, kept monotonic in y.
    let mid = |x: f64, y: f64| (x + y) / 2.0;
    let head_to_gfx = mid(r.header_bottom, r.graphic_top);
    let mut stops = vec![
        (0.0, HEADER * o),
        (head_to_gfx - FADE / 2.0, HEADER * o),
        (head_to_gfx + FADE / 2.0, GRAPHIC * o),
        (r.graphic_bottom - FADE / 2.0, GRAPHIC * o),
        (r.text_top.max(r.graphic_bottom + FADE / 2.0), TEXT * o),
        (h, TEXT * o),
    ];
    let mut last = 0.0;
    for s in stops.iter_mut() {
        s.0 = s.0.clamp(last, h);
        last = s.0;
    }

    let stops = stops.into_iter().map(|(y, alpha)| GradientStop::new((y / h) as f32, color(bg, alpha))).collect();
    let g = LinearGradient::new(Point::from_xy(0.0, 0.0), Point::from_xy(0.0, h as f32), stops, SpreadMode::Pad, Transform::identity());
    match g {
        Some(g) => cr.fill_with(&shape, g),
        None => cr.fill(&shape, bg, o),
    }
    if look.edge {
        hairline(cr, &shape, p);
    }
}

fn hairline(cr: &mut Canvas, shape: &tiny_skia::Path, p: &Palette) {
    cr.stroke(shape, p.fg, 0.14, 1.0);
}

fn neumorphic(cr: &mut Canvas, w: f64, h: f64, p: &Palette, look: Look) {
    let o = look.opacity.clamp(0.0, 1.0);
    if !look.framed {
        cr.paint(p.bg, o);
    } else if let Some(shape) = rounded_rect(0.0, 0.0, w, h, look.radius()) {
        cr.fill(&shape, p.bg, o);
    }
}

fn neubrutalism(cr: &mut Canvas, w: f64, h: f64, p: &Palette, look: Look) {
    let face = p.bg.shade(pick(p.bg, spec::BRUTAL_FACE_SHADE));
    let ink = p.bg.shade(spec::BRUTAL_INK_SHADE);
    let o = look.opacity.clamp(0.0, 1.0);
    if !look.framed {
        cr.paint(face, o);
        return;
    }
    let s = look.shadow();
    let (fw, fh) = (w - s, h - s);
    if fw < 2.0 || fh < 2.0 {
        return;
    }
    cr.fill_rounded((s, s, fw, fh), 0.0, ink, 1.0);
    // The face covers its shadow, even when see-through.
    if let Some(shape) = rounded_rect(0.0, 0.0, fw, fh, 0.0) {
        cr.clear(&shape);
        cr.fill(&shape, face, o);
    }
    let i = BRUTAL_INK / 2.0;
    if let Some(edge) = rounded_rect(i, i, fw - BRUTAL_INK, fh - BRUTAL_INK, 0.0) {
        cr.stroke(&edge, ink, 1.0, BRUTAL_INK);
    }
}

fn acrylic(cr: &mut Canvas, w: f64, h: f64, p: &Palette, look: Look) {
    let tint = look.frost.clamp(0.0, 0.95);
    let rim = pick(p.bg, spec::ACRYLIC_RIM_ALPHA);
    if !look.framed {
        cr.paint(p.bg, tint);
        return;
    }
    let radius = look.radius();
    let Some(shape) = rounded_rect(0.0, 0.0, w, h, radius) else { return };
    cr.fill(&shape, p.bg, tint);
    // The rim: a pixel and a half just inside the edge, brightest along
    // the top (as the shader lights a sheet).
    let Some(edge) = rounded_rect(0.75, 0.75, w - 1.5, h - 1.5, radius - 0.75) else { return };
    let white = Rgb(1.0, 1.0, 1.0);
    let stops = vec![GradientStop::new(0.0, color(white, rim)), GradientStop::new(1.0, color(white, rim * 0.3))];
    match LinearGradient::new(Point::from_xy(0.0, 0.0), Point::from_xy(0.0, h as f32), stops, SpreadMode::Pad, Transform::identity()) {
        Some(g) => cr.stroke_with(&edge, g, 1.5),
        None => cr.stroke(&edge, white, rim, 1.5),
    }
}

/// `FSC_VIZ_PNG=dir cargo test -p fsc-app panel_preview -- --ignored`:
/// the layer-mode panel in each style, both themes, as PNGs.
#[cfg(test)]
mod preview {
    use super::*;
    use crate::style::{NOTHING_RED, ThemeMode};

    #[test]
    #[ignore]
    fn panel_preview() {
        let Ok(dir) = std::env::var("FSC_VIZ_PNG") else { return };
        let (w, h) = (680.0, 300.0);
        let regions = Regions { header_bottom: 40.0, graphic_top: 56.0, graphic_bottom: 144.0, text_top: 160.0 };
        for (mode, name) in [(ThemeMode::Dark, "dark"), (ThemeMode::Light, "light")] {
            for style in Style::ALL {
                let mut c = Canvas::new(w, h, 2.0).unwrap();
                let look = Look { framed: true, opacity: 0.85, gradient: true, edge: true, style, frost: 0.6, layer: true, corner: RADIUS };
                draw(&mut c, w, h, &Palette::new(mode, NOTHING_RED), regions, look);
                c.pixmap().save_png(format!("{dir}/panel-{}-{name}.png", style.key())).unwrap();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_dark_neumorphic_layer_is_lifted() {
        let (black, white) = (Rgb(0.0, 0.0, 0.0), Rgb(1.0, 1.0, 1.0));
        assert!(ground(black, Style::Neumorphic, true).luma() > 0.05);
        assert_eq!(ground(black, Style::Neumorphic, false), black);
        assert_eq!(ground(white, Style::Neumorphic, true), white);
        for style in [Style::Original, Style::Neubrutalism, Style::Acrylic] {
            assert_eq!(ground(black, style, true), black);
        }
    }
}
