//! The GTK theme's colours, for `[ui] palette = "gtk"`: the theme's
//! `@define-color`s (GTK 3 theme folders), then the user's own gtk.css
//! (GTK 3, then GTK 4, as HyprCustard writes them) on top, then libadwaita's
//! defaults for anything still missing. Followed live: the files' times are
//! checked every couple of seconds while the setting is on.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use crate::AppEvent;
use crate::style::{Rgb, SystemColors};

/// Whether anyone needs GTK's colours (the palette is "gtk"). Unset, the
/// watcher only sleeps.
pub static WANTED: AtomicBool = AtomicBool::new(false);

const POLL: Duration = Duration::from_secs(2);

/// The files read for the colours, and when each last changed.
type Seen = Vec<(PathBuf, Option<SystemTime>)>;

/// Read the colours again whenever the theme, light/dark or a file changes.
pub async fn watch(tx: async_channel::Sender<AppEvent>) {
    let settings = ashpd::desktop::settings::Settings::new().await.ok();
    let mut last: Option<(Inputs, Seen)> = None;
    let mut sent: Option<SystemColors> = None;
    loop {
        if WANTED.load(Ordering::Relaxed) {
            let inputs = Inputs::now(settings.as_ref()).await;
            let unchanged = last.as_ref().is_some_and(|(i, files)| *i == inputs && files.iter().all(|(p, t)| mtime(p) == *t));
            if !unchanged {
                let (colors, files) = read(&inputs);
                let times = files.into_iter().map(|p| (mtime(&p), p)).map(|(t, p)| (p, t)).collect::<Seen>();
                last = Some((inputs, times));
                if sent != Some(colors) {
                    sent = Some(colors);
                    if tx.send(AppEvent::GtkColors(colors)).await.is_err() {
                        return;
                    }
                }
            }
        } else {
            last = None;
            sent = None;
        }
        tokio::time::sleep(POLL).await;
    }
}

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// What decides the colours, besides the files' contents.
#[derive(Debug, Clone, PartialEq)]
struct Inputs {
    theme: String,
    dark: bool,
}

impl Inputs {
    async fn now(settings: Option<&ashpd::desktop::settings::Settings>) -> Inputs {
        use ashpd::desktop::settings::ColorScheme;
        let (mut theme, mut dark) = (None, None);
        if let Some(s) = settings {
            theme = s.read::<String>("org.gnome.desktop.interface", "gtk-theme").await.ok();
            // No preference says nothing: settings.ini or the theme's name decide.
            dark = match s.color_scheme().await {
                Ok(ColorScheme::PreferDark) => Some(true),
                Ok(ColorScheme::PreferLight) => Some(false),
                _ => None,
            };
        }
        let ini = config_dirs().iter().find_map(|d| settings_ini(&d.join("gtk-3.0/settings.ini")));
        let theme = theme.filter(|t| !t.is_empty()).or(ini.as_ref().and_then(|i| i.0.clone())).unwrap_or_default();
        let dark = dark.or(ini.and_then(|i| i.1)).unwrap_or(theme.to_lowercase().ends_with("-dark"));
        Inputs { theme, dark }
    }
}

/// `gtk-theme-name` and `gtk-application-prefer-dark-theme` from a settings.ini.
fn settings_ini(path: &Path) -> Option<(Option<String>, Option<bool>)> {
    let text = std::fs::read_to_string(path).ok()?;
    let get = |key: &str| {
        text.lines().find_map(|l| {
            let (k, v) = l.split_once('=')?;
            (k.trim() == key).then(|| v.trim().trim_matches('"').to_string())
        })
    };
    let dark = get("gtk-application-prefer-dark-theme").map(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    Some((get("gtk-theme-name"), dark))
}

fn config_dirs() -> Vec<PathBuf> {
    directories::BaseDirs::new().map(|d| vec![d.config_dir().to_path_buf()]).unwrap_or_default()
}

/// Where a theme of that name may be, most personal first.
fn theme_dirs(name: &str) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(b) = directories::BaseDirs::new() {
        dirs.push(b.data_dir().join("themes"));
        dirs.push(b.home_dir().join(".themes"));
    }
    let data = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
    let data = if data.is_empty() { "/usr/local/share:/usr/share".to_string() } else { data };
    dirs.extend(data.split(':').filter(|d| !d.is_empty()).map(|d| Path::new(d).join("themes")));
    dirs.into_iter().map(|d| d.join(name)).collect()
}

/// The colours, and every file read for them (to notice changes).
fn read(inputs: &Inputs) -> (SystemColors, Vec<PathBuf>) {
    let mut defs = HashMap::new();
    let mut files = Vec::new();
    if !inputs.theme.is_empty()
        && let Some(dir) = theme_dirs(&inputs.theme).into_iter().find(|d| d.join("gtk-3.0").is_dir())
    {
        let dark = dir.join("gtk-3.0/gtk-dark.css");
        let css = if inputs.dark && dark.is_file() { dark } else { dir.join("gtk-3.0/gtk.css") };
        load(&css, &mut defs, &mut files, 0);
    }
    for d in config_dirs() {
        for v in ["gtk-3.0", "gtk-4.0"] {
            load(&d.join(v).join("gtk.css"), &mut defs, &mut files, 0);
        }
    }
    (colors(&defs, inputs.dark), files)
}

/// Pick the window's background and text and the accent, falling back to
/// libadwaita's own colours (the theme built into GTK has no files). A
/// background or text colour that is missing is matched to the one that is
/// there, so the text always reads on the background.
fn colors(defs: &HashMap<String, String>, dark: bool) -> SystemColors {
    let find = |names: &[&str]| names.iter().find_map(|n| resolve(defs, n, 0));
    let adwaita = |dark: bool| {
        let (bg, fg) = if dark { ("#222226", "#ffffff") } else { ("#fafafb", "#323236") };
        (Rgb::from_hex(bg).unwrap(), Rgb::from_hex(fg).unwrap())
    };
    let (bg, fg) = match (
        find(&["window_bg_color", "theme_bg_color", "bg_color"]),
        find(&["window_fg_color", "theme_fg_color", "fg_color"]),
    ) {
        (Some(bg), Some(fg)) => (bg, fg),
        (Some(bg), None) => (bg, adwaita(bg.luma() < 0.5).1),
        (None, Some(fg)) => (adwaita(fg.luma() >= 0.5).0, fg),
        (None, None) => adwaita(dark),
    };
    SystemColors {
        bg: Some(bg),
        fg: Some(fg),
        accent: find(&["accent_bg_color", "theme_selected_bg_color", "selected_bg_color", "accent_color"])
            .or(Rgb::from_hex("#3584e4")),
    }
}

/// Read `@define-color`s from a CSS file and the files it `@import`s.
fn load(path: &Path, defs: &mut HashMap<String, String>, files: &mut Vec<PathBuf>, depth: u32) {
    files.push(path.to_path_buf());
    let Ok(text) = std::fs::read_to_string(path) else { return };
    let base = path.parent().unwrap_or(Path::new("."));
    for stmt in strip_comments(&text).split(';') {
        let stmt = stmt.trim();
        // Rules and @media blocks don't end in `;`: start after their braces.
        let stmt = stmt.rsplit_once(['{', '}']).map_or(stmt, |(_, s)| s.trim());
        if let Some(rest) = stmt.strip_prefix("@define-color") {
            let mut it = rest.trim().splitn(2, char::is_whitespace);
            if let (Some(name), Some(value)) = (it.next(), it.next()) {
                defs.insert(name.to_string(), value.trim().to_string());
            }
        } else if let Some(rest) = stmt.strip_prefix("@import") {
            let target = rest.trim().trim_start_matches("url(").trim_end_matches(')').trim().trim_matches(['"', '\'']);
            let target = target.strip_prefix("file://").unwrap_or(target);
            if depth < 8 && !target.starts_with("resource:") {
                load(&base.join(target), defs, files, depth + 1);
            }
        }
    }
}

fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        rest = rest[i + 2..].split_once("*/").map_or("", |(_, r)| r);
    }
    out.push_str(rest);
    out
}

/// A colour by name: hex, `rgb()`/`rgba()`, white or black, or another
/// name. Anything computed (`mix()`, `shade()`, `alpha()`) isn't followed.
fn resolve(defs: &HashMap<String, String>, name: &str, depth: u32) -> Option<Rgb> {
    let value = defs.get(name)?;
    parse_color(defs, value, depth)
}

fn parse_color(defs: &HashMap<String, String>, value: &str, depth: u32) -> Option<Rgb> {
    let v = value.trim();
    if let Some(other) = v.strip_prefix('@') {
        return (depth < 16).then(|| resolve(defs, other, depth + 1)).flatten();
    }
    if let Some(hex) = v.strip_prefix('#') {
        return match hex.len() {
            3 | 4 => Rgb::from_hex(&hex[..3].chars().flat_map(|c| [c, c]).collect::<String>()),
            6 | 8 => Rgb::from_hex(&hex[..6]),
            _ => None,
        };
    }
    let lower = v.to_ascii_lowercase();
    if let Some(args) = lower.strip_prefix("rgba(").or(lower.strip_prefix("rgb(")).and_then(|a| a.strip_suffix(')')) {
        let n: Vec<f64> = args
            .split(',')
            .take(3)
            .map(|x| {
                let x = x.trim();
                x.strip_suffix('%').map_or_else(|| x.parse::<f64>().map(|n| n / 255.0), |p| p.parse::<f64>().map(|n| n / 100.0))
            })
            .collect::<Result<_, _>>()
            .ok()?;
        return (n.len() == 3).then(|| Rgb(n[0].clamp(0.0, 1.0), n[1].clamp(0.0, 1.0), n[2].clamp(0.0, 1.0)));
    }
    match lower.as_str() {
        "white" => Some(Rgb(1.0, 1.0, 1.0)),
        "black" => Some(Rgb(0.0, 0.0, 0.0)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("fsc-gtk-test-{}-{name}", std::process::id()));
        let _ = std::fs::create_dir_all(&d);
        d
    }

    #[test]
    fn user_css_and_its_imports_win_over_the_theme() {
        let d = dir("layers");
        std::fs::write(
            d.join("theme.css"),
            "/* theme */ @define-color blue_3 #3584e4;\n@define-color accent_bg_color @blue_3;\n\
             @define-color window_bg_color #222226; @define-color window_fg_color white;\n\
             .x { color: red; } @define-color theme_bg_color @window_bg_color;",
        )
        .unwrap();
        std::fs::write(d.join("user.css"), "@import \"colors.css\";\n").unwrap();
        std::fs::write(d.join("colors.css"), "@define-color window_bg_color #191e27;\n@define-color accent_bg_color rgb(220, 216, 255);").unwrap();
        let (mut defs, mut files) = (HashMap::new(), Vec::new());
        load(&d.join("theme.css"), &mut defs, &mut files, 0);
        load(&d.join("user.css"), &mut defs, &mut files, 0);
        assert_eq!(files.len(), 3);
        let c = colors(&defs, true);
        assert_eq!(c.bg.unwrap().hex(), "#191e27");
        assert_eq!(c.fg.unwrap().hex(), "#ffffff");
        assert_eq!(c.accent.unwrap().hex(), "#dcd8ff");
        assert_eq!(resolve(&defs, "theme_bg_color", 0).unwrap().hex(), "#191e27");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn missing_or_computed_colours_fall_back_to_adwaita() {
        let mut defs = HashMap::new();
        defs.insert("window_bg_color".to_string(), "mix(@a, white, 0.5)".to_string());
        defs.insert("window_fg_color".to_string(), "#fff".to_string());
        let c = colors(&defs, false);
        // The background is computed, so it's Adwaita's, matched to the white text.
        assert_eq!(c.bg.unwrap().hex(), "#222226");
        assert_eq!(c.fg.unwrap().hex(), "#ffffff");
        assert_eq!(c.accent.unwrap().hex(), "#3584e4");
        // Nothing at all: Adwaita's, light or dark.
        assert_eq!(colors(&HashMap::new(), false).fg.unwrap().hex(), "#323236");
        assert_eq!(colors(&HashMap::new(), true).bg.unwrap().hex(), "#222226");
    }

    #[test]
    fn a_background_alone_gets_text_that_reads_on_it() {
        let mut defs = HashMap::new();
        defs.insert("window_bg_color".to_string(), "#191e27".to_string());
        // Even with the desktop said to be light.
        let c = colors(&defs, false);
        assert_eq!(c.bg.unwrap().hex(), "#191e27");
        assert_eq!(c.fg.unwrap().hex(), "#ffffff");
        defs.insert("window_bg_color".to_string(), "#f0f0f0".to_string());
        assert_eq!(colors(&defs, true).fg.unwrap().hex(), "#323236");
    }

    #[test]
    fn reference_loops_end() {
        let mut defs = HashMap::new();
        defs.insert("a".to_string(), "@b".to_string());
        defs.insert("b".to_string(), "@a".to_string());
        assert_eq!(resolve(&defs, "a", 0), None);
    }

    #[test]
    fn settings_ini_gives_theme_and_dark() {
        let d = dir("ini");
        let p = d.join("settings.ini");
        std::fs::write(&p, "[Settings]\ngtk-theme-name=adw-gtk3-dark\ngtk-application-prefer-dark-theme=1\n").unwrap();
        assert_eq!(settings_ini(&p), Some((Some("adw-gtk3-dark".into()), Some(true))));
        let _ = std::fs::remove_dir_all(&d);
    }
}
