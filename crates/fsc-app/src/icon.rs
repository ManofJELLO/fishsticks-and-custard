//! The tray icon, drawn on a 32-unit grid and rasterised at whatever
//! sizes the tray asks for. Three shapes: a custard fish (the default), a
//! fishbone at 45°, or a fez.
//!
//! - white on dark themes, black on light themes; the fish's custard is
//!   yellow, and a faint outline in the other shade keeps it in sight on a
//!   bar that doesn't follow the theme
//! - macOS: one colour, as the menu bar tints it itself, from its shape alone
//! - recording: a red dot in the bottom-right corner, cut out of the shape
//! - muted: dimmed

use tiny_skia::{
    BlendMode, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform,
};

use fsc_core::Phase;
use fsc_core::config::TrayIcon;

use crate::style::{Rgb, ThemeMode};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IconState {
    pub phase: Phase,
    pub theme: ThemeMode,
    pub muted: bool,
    pub accent: Rgb,
    pub shape: TrayIcon,
}

/// The sizes a StatusNotifierItem is offered (Linux).
#[cfg(target_os = "linux")]
pub const SIZES: [u32; 6] = [16, 22, 24, 32, 48, 64];

/// Recording dot, in grid units.
const DOT_C: (f32, f32) = (26.0, 26.0);
const DOT_R: f32 = 4.6;
/// Clear gap kept around the dot so it reads as separate from the shape.
const DOT_GAP: f32 = 1.8;

pub fn render(size: u32, st: &IconState) -> Pixmap {
    draw(size, st, cfg!(target_os = "macos"))
}

/// `mono`: in one colour (for the macOS menu bar), but for the recording dot.
pub fn draw(size: u32, st: &IconState, mono: bool) -> Pixmap {
    let mut pm = Pixmap::new(size, size).expect("non-zero icon size");
    let s = size as f32 / 32.0;
    let t = Transform::from_scale(s, s);
    let recording = st.phase == Phase::Listening;

    let fg = match st.theme {
        ThemeMode::Dark => [255u8, 255, 255],
        ThemeMode::Light => [18, 18, 18],
    };
    let alpha: u8 = if st.muted { 150 } else { 255 };
    let mut paint = Paint::default();
    paint.set_color_rgba8(fg[0], fg[1], fg[2], alpha);
    paint.anti_alias = true;

    match st.shape {
        TrayIcon::CustardFish => custard_fish(&mut pm, st.theme, mono, alpha),
        TrayIcon::Fishbone => fishbone(&mut pm, &paint, t, size),
        TrayIcon::Fez => fez(&mut pm, &paint, t, size),
    }

    if recording {
        // Knock a hole out of the shape, then put the dot in it.
        let clear = Paint {
            blend_mode: BlendMode::Clear,
            anti_alias: true,
            ..Default::default()
        };
        fill_circle(&mut pm, &clear, t, DOT_C, DOT_R + DOT_GAP);
        let mut red = Paint::default();
        let a = st.accent.bytes();
        red.set_color_rgba8(a[0], a[1], a[2], 255);
        red.anti_alias = true;
        fill_circle(&mut pm, &red, t, DOT_C, DOT_R);
    }
    pm
}

fn fill_circle(pm: &mut Pixmap, paint: &Paint, t: Transform, c: (f32, f32), r: f32) {
    if let Some(path) = PathBuilder::from_circle(c.0, c.1, r) {
        pm.fill_path(&path, paint, FillRule::Winding, t, None);
    }
}

/// The custard fish as SVG (drawn by packaging/icons/custard-fish/generate.py),
/// which writes each colour as one `<path fill="#rrggbb" d="…"/>`.
macro_rules! fish_svg {
    ($name:literal) => {
        include_str!(concat!("../../../packaging/icons/custard-fish/custard-fish-", $name, ".svg"))
    };
}

/// The drawing for a tray icon `size` pixels wide: without the scales and
/// fin lines below 48, where they'd blur (macOS draws its 22-point icon at
/// 44, and Windows shrinks that further).
fn fish_drawing(size: u32, theme: ThemeMode, mono: bool) -> &'static str {
    match (theme, mono, size < 48) {
        (ThemeMode::Dark, false, true) => fish_svg!("custard-light-small"),
        (ThemeMode::Dark, false, false) => fish_svg!("custard-light"),
        (ThemeMode::Light, false, true) => fish_svg!("custard-dark-small"),
        (ThemeMode::Light, false, false) => fish_svg!("custard-dark"),
        (ThemeMode::Dark, true, true) => fish_svg!("mono-light-small"),
        (ThemeMode::Dark, true, false) => fish_svg!("mono-light"),
        (ThemeMode::Light, true, true) => fish_svg!("mono-dark-small"),
        (ThemeMode::Light, true, false) => fish_svg!("mono-dark"),
    }
}

/// How solid the fish's outline is: lost on a bar that suits the fish, and
/// enough to see it by on one that doesn't.
const OUTLINE: f32 = 0.55;

/// A custard fish: a taiyaki torn in two, its custard showing. Not `mono`,
/// it has an outline a pixel wide in the other shade: the theme doesn't
/// always say what the bar looks like (Plasma's Twilight has a dark panel
/// with light apps, and Waybar is whatever its CSS says).
fn custard_fish(pm: &mut Pixmap, theme: ThemeMode, mono: bool, alpha: u8) {
    let size = pm.width();
    let paths = svg_paths(fish_drawing(size, theme, mono));
    // Drawn on 128 units, 122 of them wide: with an outline, it leaves a
    // pixel free on either side.
    let side = size as f32;
    let scale = if mono { side / 128.0 } else { (side - 2.0) / 122.0 };
    let t = Transform::from_translate(side / 2.0, side / 2.0).pre_scale(scale, scale).pre_translate(-64.0, -64.0);
    let solid = |rgb: [u8; 3]| {
        let mut p = Paint::default();
        p.set_color_rgba8(rgb[0], rgb[1], rgb[2], 255);
        p.anti_alias = true;
        p
    };
    let faded = |opacity: f32| PixmapPaint { opacity, ..Default::default() };

    let (Some(mut fish), Some(mut outline)) = (Pixmap::new(size, size), Pixmap::new(size, size)) else { return };
    if !mono {
        let other = match theme {
            ThemeMode::Dark => [18, 18, 18],
            ThemeMode::Light => [255, 255, 255],
        };
        let stroke = Stroke { width: 2.0 / scale, line_join: LineJoin::Round, ..Default::default() };
        for (_, path) in &paths {
            outline.stroke_path(path, &solid(other), &stroke, t, None);
        }
        fish.draw_pixmap(0, 0, outline.as_ref(), &faded(OUTLINE), Transform::identity(), None);
    }
    for (rgb, path) in &paths {
        fish.fill_path(path, &solid(*rgb), FillRule::Winding, t, None);
    }
    pm.draw_pixmap(0, 0, fish.as_ref(), &faded(f32::from(alpha) / 255.0), Transform::identity(), None);
}

/// The filled paths of one of the fish's SVGs, bottom first.
fn svg_paths(svg: &str) -> Vec<([u8; 3], Path)> {
    let paths = svg.split("<path fill=\"#").skip(1);
    paths.filter_map(|p| Some((svg_colour(p.get(..6)?)?, svg_path(p.split(" d=\"").nth(1)?.split('"').next()?)?))).collect()
}

fn svg_colour(hex: &str) -> Option<[u8; 3]> {
    let part = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
    Some([part(0)?, part(2)?, part(4)?])
}

/// An SVG path of absolute M, L, Q, C and Z, each with its letter.
fn svg_path(d: &str) -> Option<Path> {
    let mut pb = PathBuilder::new();
    let mut rest = d;
    while let Some(op) = rest.chars().next() {
        let end = rest[1..].find(|c: char| c.is_ascii_alphabetic()).map_or(rest.len(), |i| i + 1);
        let n = rest[1..end].split([' ', ',']).filter(|n| !n.is_empty()).map(|n| n.parse().ok()).collect::<Option<Vec<f32>>>()?;
        match (op, n[..].as_ref()) {
            ('M', &[x, y]) => pb.move_to(x, y),
            ('L', &[x, y]) => pb.line_to(x, y),
            ('Q', &[a, b, x, y]) => pb.quad_to(a, b, x, y),
            ('C', &[a, b, c, d, x, y]) => pb.cubic_to(a, b, c, d, x, y),
            ('Z', &[]) => pb.close(),
            _ => return None,
        }
        rest = &rest[end..];
    }
    pb.finish()
}

/// A minimal fishbone, head down-left and tail up-right.
fn fishbone(pm: &mut Pixmap, paint: &Paint, t: Transform, size: u32) {
    // Drawn horizontally (head left), then turned 45° and shrunk a little so
    // the diagonal fits, leaving the bottom-right corner for the dot.
    let t = t
        .pre_concat(Transform::from_rotate_at(-45.0, 16.0, 16.0))
        .pre_concat(
            Transform::from_translate(16.0, 16.0)
                .pre_scale(0.94, 0.94)
                .pre_translate(-16.0, -16.0),
        );

    let mut head = PathBuilder::new();
    head.move_to(3.5, 16.0);
    head.quad_to(6.5, 10.5, 11.0, 9.5);
    head.line_to(11.0, 22.5);
    head.quad_to(6.5, 21.5, 3.5, 16.0);
    head.close();
    if let Some(path) = head.finish() {
        pm.fill_path(&path, paint, FillRule::Winding, t, None);
    }

    let mut bones = PathBuilder::new();
    bones.move_to(11.0, 16.0);
    bones.line_to(24.5, 16.0);
    for (x, h) in [(14.0, 5.6), (18.0, 4.8), (22.0, 3.6)] {
        bones.move_to(x, 16.0);
        bones.line_to(x + 2.4, 16.0 - h);
        bones.move_to(x, 16.0);
        bones.line_to(x + 2.4, 16.0 + h);
    }
    bones.move_to(24.5, 16.0);
    bones.line_to(28.8, 11.2);
    bones.move_to(24.5, 16.0);
    bones.line_to(28.8, 20.8);
    let stroke = Stroke {
        width: if size <= 16 { 2.8 } else { 2.4 },
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    if let Some(path) = bones.finish() {
        pm.stroke_path(&path, paint, &stroke, t, None);
    }
}

/// A fez, its tassel hanging off the left (the bottom-right corner is the
/// recording dot's). Drawn by its outline alone, with a band cut out above
/// the brim, so it reads when the menu bar keeps only its shape.
fn fez(pm: &mut Pixmap, paint: &Paint, t: Transform, size: u32) {
    // The body: a cone cut flat, its top slightly domed, its brim curved.
    let mut body = PathBuilder::new();
    body.move_to(11.0, 9.6);
    body.quad_to(17.0, 8.2, 23.0, 9.6);
    body.line_to(26.2, 26.6);
    body.quad_to(16.6, 29.4, 7.0, 26.6);
    body.close();
    if let Some(path) = body.finish() {
        pm.fill_path(&path, paint, FillRule::Winding, t, None);
    }

    // The band above the brim, cut out of the body.
    let clear = Paint {
        blend_mode: BlendMode::Clear,
        anti_alias: true,
        ..Default::default()
    };
    let mut band = PathBuilder::new();
    band.move_to(5.0, 21.4);
    band.quad_to(16.6, 24.4, 28.0, 21.4);
    let cut = Stroke {
        width: if size <= 22 { 1.9 } else { 1.5 },
        ..Default::default()
    };
    if let Some(path) = band.finish() {
        pm.stroke_path(&path, &clear, &cut, t, None);
    }

    // The tassel: a cord from the button on top, over to the left and down,
    // ending in a tuft.
    let mut cord = PathBuilder::new();
    cord.move_to(17.0, 8.6);
    cord.quad_to(9.0, 3.0, 5.6, 9.4);
    cord.line_to(5.0, 14.6);
    let stroke = Stroke {
        width: if size <= 22 { 2.0 } else { 1.6 },
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    if let Some(path) = cord.finish() {
        pm.stroke_path(&path, paint, &stroke, t, None);
    }
    fill_circle(pm, paint, t, (17.0, 8.4), 1.7);
    let mut tuft = PathBuilder::new();
    tuft.move_to(5.0, 13.4);
    tuft.line_to(7.0, 20.2);
    tuft.quad_to(5.0, 21.2, 3.0, 20.2);
    tuft.close();
    if let Some(path) = tuft.finish() {
        pm.fill_path(&path, paint, FillRule::Winding, t, None);
    }
}

/// StatusNotifierItem wants ARGB32 in network byte order, non-premultiplied.
#[cfg(target_os = "linux")]
pub fn to_sni(pm: &Pixmap) -> ksni::Icon {
    let mut data = Vec::with_capacity(pm.pixels().len() * 4);
    for p in pm.pixels() {
        let c = p.demultiply();
        data.extend_from_slice(&[c.alpha(), c.red(), c.green(), c.blue()]);
    }
    ksni::Icon {
        width: pm.width() as i32,
        height: pm.height() as i32,
        data,
    }
}

#[cfg(target_os = "linux")]
pub fn sni_icons(st: &IconState) -> Vec<ksni::Icon> {
    SIZES.iter().map(|&s| to_sni(&render(s, st))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZES: [u32; 7] = [16, 22, 24, 32, 44, 48, 64];

    #[test]
    fn every_fish_is_read_whole() {
        for size in SIZES {
            for theme in [ThemeMode::Dark, ThemeMode::Light] {
                for mono in [false, true] {
                    let svg = fish_drawing(size, theme, mono);
                    let paths = svg_paths(svg);
                    assert_eq!(paths.len(), svg.matches("<path").count());
                    assert_eq!(paths.len(), if mono { 1 } else { 2 });
                    for (_, p) in paths {
                        // Of the curves themselves: their control points may lie further out.
                        let b = p.compute_tight_bounds().unwrap();
                        assert!(b.left() > 2.8 && b.top() > 2.8 && b.right() < 125.2 && b.bottom() < 125.2, "{b:?}");
                    }
                }
            }
        }
    }

    /// The head's colour follows the theme, and only the coloured fish has
    /// yellow in it.
    #[test]
    fn the_fish_suits_the_bar() {
        for (theme, body) in [(ThemeMode::Dark, [255, 255, 255]), (ThemeMode::Light, [18, 18, 18])] {
            let st = IconState { phase: Phase::Idle, theme, muted: false, accent: crate::style::NOTHING_RED, shape: TrayIcon::CustardFish };
            for size in SIZES {
                for mono in [false, true] {
                    let pm = draw(size, &st, mono);
                    let solid: Vec<[u8; 3]> =
                        pm.pixels().iter().map(|p| p.demultiply()).filter(|c| c.alpha() == 255).map(|c| [c.red(), c.green(), c.blue()]).collect();
                    assert!(solid.iter().filter(|&&c| c == body).count() > solid.len() / 2, "{size} {theme:?}");
                    let yellow = solid.iter().any(|&[r, g, b]| r > 200 && g > 150 && b < 100);
                    assert_eq!(yellow, !mono, "{size} {theme:?}");
                }
            }
        }
    }

    /// On a bar of the fish's own shade, its outline shows all the way round.
    #[test]
    fn the_fish_shows_on_the_wrong_bar() {
        for (theme, bar) in [(ThemeMode::Dark, 255.0), (ThemeMode::Light, 18.0)] {
            let st = IconState { phase: Phase::Idle, theme, muted: false, accent: crate::style::NOTHING_RED, shape: TrayIcon::CustardFish };
            for size in SIZES {
                let pm = draw(size, &st, false);
                // Green tells both shades and the custard apart from the bar.
                let on_bar = |c: tiny_skia::PremultipliedColorU8| f32::from(c.green()) + bar * (1.0 - f32::from(c.alpha()) / 255.0);
                let row = |y: u32| (0..size).map(move |x| (x, y));
                let seen = (0..size).filter(|&y| row(y).any(|(x, y)| (on_bar(pm.pixel(x, y).unwrap()) - bar).abs() > 60.0)).count();
                let drawn = (0..size).filter(|&y| row(y).any(|(x, y)| pm.pixel(x, y).unwrap().alpha() > 200)).count();
                assert!(drawn > 0 && seen >= drawn, "{size} {theme:?}: {seen} rows of {drawn}");
            }
        }
    }
}
