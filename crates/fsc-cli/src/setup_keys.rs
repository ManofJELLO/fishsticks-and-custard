//! `fsc setup-keys`: bind the keys from `[keys]` in fsc's settings in the
//! desktop's own shortcuts, so they work on any supported Wayland desktop
//! without editing its config by hand.
//!
//! Each desktop is changed the way its own settings would change it: a file
//! of ours that its config includes (Hyprland, Sway, niri), custom shortcuts
//! (GNOME, COSMIC) or hidden launcher entries with a shortcut (KDE). Nothing
//! is changed before the user has seen the list and said yes, a key the
//! desktop already uses stops it, and `--remove` takes it all back out.

use anyhow::{Context, Result, bail};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use fsc_core::config::Config;

/// The popup's window class / app id, for the rules that float it.
const APP_ID: &str = "dev.fsc.FishsticksAndCustard";
/// The first line of every file this command writes.
const MARK: &str = "Written by `fsc setup-keys` from [keys] in fsc's settings; `fsc setup-keys --remove` takes it away.";
const GNOME_SCHEMA: &str = "org.gnome.settings-daemon.plugins.media-keys";
const GNOME_ENTRY_SCHEMA: &str = "org.gnome.settings-daemon.plugins.media-keys.custom-keybinding";
const GNOME_DIR: &str = "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    /// `fsc setup-keys`: the keys in [keys].
    Keys,
    /// `fsc autostart`: start fscd at login.
    Autostart,
}

pub struct Args {
    pub what: What,
    pub desktop: Option<String>,
    pub remove: bool,
    pub yes: bool,
    pub force: bool,
}

pub fn run(args: Args) -> ExitCode {
    match setup(args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("fsc: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn setup(args: Args) -> Result<ExitCode> {
    if !cfg!(target_os = "linux") {
        let say = match args.what {
            What::Keys => "Nothing to set up here: on this system fscd binds the keys in [keys] itself.",
            What::Autostart => "Not on this system yet: on a Mac, add Custard Fish in System Settings > General > Login Items.",
        };
        println!("{say}");
        return Ok(ExitCode::SUCCESS);
    }
    let desktop = match &args.desktop {
        Some(name) => Desktop::parse(name).with_context(|| format!("unknown desktop \"{name}\"; {}", Desktop::list()))?,
        None => Desktop::detect().with_context(|| {
            format!("couldn't tell which desktop this is; {}, with --desktop", Desktop::list())
        })?,
    };
    let env = Env::from_system()?;
    let plan = match (args.what, args.remove) {
        (What::Keys, false) => {
            let cfg = Config::load()?;
            let k = &cfg.keys;
            let keys = Keys::from_config(&k.type_key, &k.talk, &k.look, &k.dictate, &k.read)?;
            binding(desktop, &env, &keys)?
        }
        (What::Autostart, false) => autostart_on(desktop, &env)?,
        (What::Keys, true) => removal(desktop, &env)?,
        (What::Autostart, true) => autostart_off(desktop, &env)?,
    };
    let (command, doing, undoing) = match args.what {
        What::Keys => ("fsc setup-keys", "To bind the keys", "To remove the keys"),
        What::Autostart => ("fsc autostart on", "To start fscd when you log in", "To stop starting fscd at login"),
    };

    if args.what == What::Autostart && !plan.clashes.is_empty() {
        println!("fscd already starts when you log in, so nothing was changed:");
        for c in &plan.clashes {
            println!("  - {c}");
        }
        return Ok(ExitCode::SUCCESS);
    }
    if !plan.clashes.is_empty() && !args.force {
        eprintln!("fsc: not changing anything on {}:", desktop.name());
        for c in &plan.clashes {
            eprintln!("  - {c}");
        }
        eprintln!(
            "Choose other keys in [keys] (fsc settings) and run this again, or pass --force to bind them anyway."
        );
        return Ok(ExitCode::FAILURE);
    }
    // A config that's broken already would make the check after the change blame it.
    if let Some(check) = &plan.check
        && plan.changes.iter().all(|c| !matches!(c, Change::AddLine { path, .. } if !path.exists()))
        && let Err(e) = check.run()
    {
        eprintln!("fsc: {}'s config has errors already, so nothing was changed. Fix them first:\n{e:#}", desktop.name());
        return Ok(ExitCode::FAILURE);
    }
    for note in &plan.notes {
        println!("{note}");
    }
    if plan.changes.is_empty() {
        println!("Nothing to change on {}.", desktop.name());
        return Ok(ExitCode::SUCCESS);
    }
    println!("{} on {}:", if args.remove { undoing } else { doing }, desktop.name());
    for line in plan.changes.iter().filter_map(|c| c.describe(&env)) {
        println!("  - {line}");
    }
    if !args.yes {
        if !std::io::stdin().is_terminal() {
            let command = match (args.what, args.remove) {
                (What::Keys, true) => "fsc setup-keys --remove",
                (What::Autostart, true) => "fsc autostart off",
                _ => command,
            };
            println!("Nothing was changed. Run `{command}` in a terminal, or add --yes.");
            return Ok(ExitCode::FAILURE);
        }
        print!("Make these changes? [y/N] ");
        std::io::stdout().flush()?;
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            println!("Nothing was changed.");
            return Ok(ExitCode::SUCCESS);
        }
    }
    // The files as they are now, to put back if it doesn't work out: keys
    // bound by an earlier run stay bound then.
    let before = Before::of(&plan.changes)?;
    // A reload waits for the check: the desktop never loads a broken config.
    let (last, first): (Vec<Change>, Vec<Change>) = plan.changes.into_iter().partition(|c| matches!(c, Change::Run { needed: false, .. }));
    if let Err(e) = apply(&first) {
        before.put_back()?;
        return Err(e);
    }
    if let Some(check) = &plan.check
        && let Err(e) = check.run()
    {
        eprintln!("fsc: {} doesn't accept the change:\n{e:#}", desktop.name());
        before.put_back()?;
        eprintln!("It was taken back out; everything is as it was.");
        return Ok(ExitCode::FAILURE);
    }
    apply(&last)?;
    match (args.what, args.remove) {
        (What::Keys, true) => println!("Done: the keys are gone."),
        (What::Autostart, true) => println!("Done: fscd won't start at login."),
        (What::Keys, false) => {
            println!("Done. {}", plan.done);
            println!("To take them away again: fsc setup-keys --remove");
        }
        (What::Autostart, false) => {
            println!("Done. {}", plan.done);
            println!("To stop it: fsc autostart off");
        }
    }
    Ok(ExitCode::SUCCESS)
}

// ---------------------------------------------------------------------------
// Desktops

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Desktop {
    Hyprland,
    Gnome,
    Kde,
    Cosmic,
    Sway,
    Niri,
}

impl Desktop {
    const ALL: [Desktop; 6] = [Desktop::Hyprland, Desktop::Gnome, Desktop::Kde, Desktop::Cosmic, Desktop::Sway, Desktop::Niri];

    fn name(self) -> &'static str {
        match self {
            Desktop::Hyprland => "Hyprland",
            Desktop::Gnome => "GNOME",
            Desktop::Kde => "KDE Plasma",
            Desktop::Cosmic => "COSMIC",
            Desktop::Sway => "Sway",
            Desktop::Niri => "niri",
        }
    }

    fn list() -> String {
        let names: Vec<_> = Desktop::ALL.iter().map(|d| d.key()).collect();
        format!("name one of {}", names.join(", "))
    }

    fn key(self) -> &'static str {
        match self {
            Desktop::Hyprland => "hyprland",
            Desktop::Gnome => "gnome",
            Desktop::Kde => "kde",
            Desktop::Cosmic => "cosmic",
            Desktop::Sway => "sway",
            Desktop::Niri => "niri",
        }
    }

    /// A name as XDG_CURRENT_DESKTOP or a user writes it ("ubuntu:GNOME",
    /// "KDE", "plasma").
    fn parse(name: &str) -> Option<Desktop> {
        name.split(':').find_map(|part| match part.trim().to_ascii_lowercase().as_str() {
            "hyprland" => Some(Desktop::Hyprland),
            "gnome" | "gnome-classic" => Some(Desktop::Gnome),
            "kde" | "plasma" | "kde-plasma" => Some(Desktop::Kde),
            "cosmic" => Some(Desktop::Cosmic),
            "sway" => Some(Desktop::Sway),
            "niri" => Some(Desktop::Niri),
            _ => None,
        })
    }

    fn detect() -> Option<Desktop> {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        if let Some(d) = var("XDG_CURRENT_DESKTOP").and_then(|v| Desktop::parse(&v)) {
            return Some(d);
        }
        if var("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
            Some(Desktop::Hyprland)
        } else if var("NIRI_SOCKET").is_some() {
            Some(Desktop::Niri)
        } else if var("SWAYSOCK").is_some() {
            Some(Desktop::Sway)
        } else {
            None
        }
    }

    /// Whether its binds can run something when a key is let go, for hold
    /// to talk. The others start listening on a tap and stop on silence.
    fn has_release(self) -> bool {
        matches!(self, Desktop::Hyprland | Desktop::Sway)
    }
}

/// Where things are, so tests can point it at a scratch folder.
pub struct Env {
    pub home: PathBuf,
    pub config: PathBuf,
    pub data: PathBuf,
    /// Folders holding the desktops' shipped defaults (XDG_DATA_DIRS).
    pub data_dirs: Vec<PathBuf>,
    /// How binds run fsc: "fsc" when that's this program, else its path.
    pub fsc: String,
    /// How to start fscd, found the same way (next to fsc).
    pub fscd: String,
    /// GNOME's settings, read with `gsettings` (tests give their own).
    pub gnome: Option<GnomeState>,
}

impl Env {
    fn from_system() -> Result<Env> {
        let home = fsc_core::paths::home().context("can't find your home folder")?;
        let xdg = |var: &str, fallback: &str| {
            std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(fallback))
        };
        let data_dirs = std::env::var("XDG_DATA_DIRS")
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "/usr/local/share:/usr/share".into())
            .split(':')
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .collect();
        Ok(Env {
            config: xdg("XDG_CONFIG_HOME", ".config"),
            data: xdg("XDG_DATA_HOME", ".local/share"),
            home,
            data_dirs,
            fsc: fsc_program(),
            fscd: fscd_program(),
            gnome: None,
        })
    }

    /// `path` with the home folder written as ~, for messages.
    fn show(&self, path: &Path) -> String {
        match path.strip_prefix(&self.home) {
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => path.display().to_string(),
        }
    }

    fn gnome(&self) -> Result<GnomeState> {
        match &self.gnome {
            Some(g) => Ok(g.clone()),
            None => GnomeState::read(),
        }
    }
}

/// "fsc" if that's what PATH finds and it's this program; else this
/// program's full path. A plain "fsc" survives updates that move the file
/// (Nix store paths change with every version).
fn fsc_program() -> String {
    program_named("fsc")
}

/// fscd, installed next to this fsc, the same way.
fn fscd_program() -> String {
    program_named("fscd")
}

fn program_named(name: &str) -> String {
    let mine = std::env::current_exe().ok().and_then(|p| p.canonicalize().ok()).map(|p| p.with_file_name(name));
    let on_path = std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_file()).and_then(|p| p.canonicalize().ok())
    });
    match (mine, on_path) {
        (Some(mine), Some(found)) if mine == found => name.into(),
        (Some(mine), _) if mine.is_file() => mine.display().to_string(),
        _ => name.into(),
    }
}

// ---------------------------------------------------------------------------
// Key combinations

/// A key with its modifiers, from settings like "alt+shift+a".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Combo {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub logo: bool,
    /// Lower case: "a", "1", "space", "f5".
    pub key: String,
}

/// Keys that may follow the modifiers, besides letters, digits and F1-F24.
const NAMED_KEYS: [&str; 12] =
    ["space", "return", "tab", "escape", "slash", "backslash", "period", "comma", "semicolon", "minus", "equal", "grave"];

impl Combo {
    /// "alt+shift+a", "Super+Space", "<Alt><Shift>a", "Mod1+Shift+a",
    /// "ALT + SHIFT + A". `None` if it isn't one we can write for every
    /// desktop.
    pub fn parse(text: &str) -> Option<Combo> {
        let text = text.trim();
        let mut parts: Vec<String> = Vec::new();
        // GNOME's <Alt><Shift>a.
        let mut rest = text;
        while let Some(stripped) = rest.strip_prefix('<') {
            let end = stripped.find('>')?;
            parts.push(stripped[..end].to_string());
            rest = &stripped[end + 1..];
        }
        parts.extend(rest.split('+').map(|p| p.trim().to_string()));
        let key = parts.pop()?.to_ascii_lowercase();
        let mut combo = Combo { ctrl: false, alt: false, shift: false, logo: false, key };
        for m in parts {
            match m.to_ascii_lowercase().as_str() {
                "ctrl" | "control" | "primary" => combo.ctrl = true,
                "alt" | "option" | "opt" | "mod1" => combo.alt = true,
                "shift" => combo.shift = true,
                "super" | "meta" | "logo" | "win" | "cmd" | "command" | "mod4" | "mod" => combo.logo = true,
                _ => return None,
            }
        }
        let k = combo.key.as_str();
        let single = k.len() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric());
        let fkey = k.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=24).contains(&n));
        (single || fkey || NAMED_KEYS.contains(&k)).then_some(combo)
    }

    /// A key that types something, or moves around, in any app: no ctrl, alt
    /// or super with it, and not an F key.
    fn is_typing(&self) -> bool {
        !(self.ctrl || self.alt || self.logo || self.key.starts_with('f') && self.key.len() > 1)
    }

    /// Keys written with a capital first letter (niri, KDE, Hyprland).
    fn key_title(&self) -> String {
        let mut c = self.key.chars();
        match c.next() {
            Some(first) => first.to_ascii_uppercase().to_string() + c.as_str(),
            None => String::new(),
        }
    }

    fn mods(&self, names: [&str; 4]) -> Vec<String> {
        let [logo, ctrl, alt, shift] = names;
        [(self.logo, logo), (self.ctrl, ctrl), (self.alt, alt), (self.shift, shift)]
            .into_iter()
            .filter(|(on, _)| *on)
            .map(|(_, n)| n.to_string())
            .collect()
    }

    /// "ALT + SHIFT + A"
    fn hyprland(&self) -> String {
        let mut parts = self.mods(["SUPER", "CTRL", "ALT", "SHIFT"]);
        parts.push(self.key.to_ascii_uppercase());
        parts.join(" + ")
    }

    /// "Mod1+Shift+a"
    fn sway(&self) -> String {
        let mut parts = self.mods(["Mod4", "Ctrl", "Mod1", "Shift"]);
        parts.push(if self.key.starts_with('f') && self.key.len() > 1 { self.key.to_ascii_uppercase() } else { self.key.clone() });
        parts.join("+")
    }

    /// "Alt+Shift+A"
    fn niri(&self) -> String {
        let mut parts = self.mods(["Super", "Ctrl", "Alt", "Shift"]);
        parts.push(self.key_title());
        parts.join("+")
    }

    /// "<Alt><Shift>a"
    fn gnome(&self) -> String {
        let mods: String = self.mods(["<Super>", "<Control>", "<Alt>", "<Shift>"]).concat();
        let key = if self.key.starts_with('f') && self.key.len() > 1 { self.key.to_ascii_uppercase() } else { self.key.clone() };
        mods + &key
    }

    /// "Alt+Shift+A", as KDE's settings write it.
    fn kde(&self) -> String {
        let mut parts = self.mods(["Meta", "Ctrl", "Alt", "Shift"]);
        parts.push(self.key_title());
        parts.join("+")
    }

    /// `(modifiers: [Alt, Shift], key: "a")`
    fn cosmic(&self) -> String {
        let mods = self.mods(["Super", "Ctrl", "Alt", "Shift"]).join(", ");
        let key = if self.key.starts_with('f') && self.key.len() > 1 { self.key.to_ascii_uppercase() } else { self.key.clone() };
        format!("(modifiers: [{mods}], key: \"{key}\")")
    }
}

impl std::fmt::Display for Combo {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.niri())
    }
}

/// The keys from the settings; any may be off ("").
pub struct Keys {
    pub type_key: Option<Combo>,
    pub talk: Option<Combo>,
    pub look: Option<Combo>,
    /// Held, or tapped twice, like talk.
    pub dictate: Option<Combo>,
    pub read: Option<Combo>,
}

const NAMES: [&str; 5] = ["type", "talk", "look", "dictate", "read"];

impl Keys {
    fn from_config(type_key: &str, talk: &str, look: &str, dictate: &str, read: &str) -> Result<Keys> {
        let one = |what: &str, spec: &str| -> Result<Option<Combo>> {
            if spec.trim().is_empty() {
                return Ok(None);
            }
            let combo = Combo::parse(spec);
            if combo.as_ref().is_some_and(Combo::is_typing) {
                bail!("[keys] {what} = \"{spec}\" would take that key away from every app: add ctrl, alt or super, like \"alt+{spec}\"");
            }
            combo.map(Some).with_context(|| {
                format!(
                    "[keys] {what} = \"{spec}\" isn't a key this can bind: use modifiers (ctrl, alt, shift, super) \
                     and a letter, digit, F1-F24, space or another plain key, like \"alt+shift+a\""
                )
            })
        };
        let keys = Keys {
            type_key: one("type", type_key)?,
            talk: one("talk", talk)?,
            look: one("look", look)?,
            dictate: one("dictate", dictate)?,
            read: one("read", read)?,
        };
        if keys.list().is_empty() {
            bail!("[keys] in fsc's settings has no keys to bind (all are \"\")");
        }
        for (i, a) in NAMES.iter().enumerate() {
            for b in &NAMES[i + 1..] {
                if keys.get(a).is_some() && keys.get(a) == keys.get(b) {
                    bail!("[keys] {a} and {b} are the same key");
                }
            }
        }
        Ok(keys)
    }

    fn get(&self, name: &str) -> Option<&Combo> {
        match name {
            "type" => self.type_key.as_ref(),
            "talk" => self.talk.as_ref(),
            "look" => self.look.as_ref(),
            "dictate" => self.dictate.as_ref(),
            _ => self.read.as_ref(),
        }
    }

    fn list(&self) -> Vec<&Combo> {
        NAMES.iter().filter_map(|n| self.get(n)).collect()
    }
}

/// `program cmd` as a shell would read it.
fn shell_cmd(program: &str, cmd: &str) -> String {
    if program.chars().all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c)) {
        format!("{program} {cmd}")
    } else {
        format!("'{}' {cmd}", program.replace('\'', r"'\''"))
    }
}

/// Whether `command` runs fsc's type or listen, however fsc is written.
fn runs_fsc(command: &str) -> bool {
    let words: Vec<&str> = command
        .split(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == '(' || c == ')' || c == ',')
        .filter(|w| !w.is_empty())
        .collect();
    words.windows(2).any(|w| {
        Path::new(w[0]).file_name().is_some_and(|n| n == "fsc") && matches!(w[1], "type" | "listen" | "release" | "look" | "dictate" | "read")
    })
}

// ---------------------------------------------------------------------------
// Plans

pub enum Change {
    /// Create or replace a file of ours.
    Write { path: PathBuf, text: String },
    /// Replace a file of the desktop's with an edited copy.
    Edit { path: PathBuf, text: String, what: String },
    /// Delete a file of ours.
    Remove { path: PathBuf },
    /// Add `line` to the end of `path` unless it's there; `seed` is copied
    /// to `path` first when `path` doesn't exist yet.
    AddLine { path: PathBuf, line: String, seed: Option<PathBuf> },
    /// Take `line` out of `path`.
    RemoveLine { path: PathBuf, line: String },
    /// Delete `path` if it's still an unchanged copy of `original` (a config
    /// `AddLine` seeded).
    RemoveCopy { path: PathBuf, original: PathBuf },
    /// Run a program; `needed`: fail if it can't run. `what` says it in
    /// words; "" folds it into the step before.
    Run { program: String, args: Vec<String>, needed: bool, what: Option<String> },
}

impl Change {
    /// `None`: part of the step before.
    fn describe(&self, env: &Env) -> Option<String> {
        if let Change::Run { what: Some(what), .. } = self {
            return (!what.is_empty()).then(|| what.clone());
        }
        Some(match self {
            Change::Write { path, .. } => format!("write {}", env.show(path)),
            Change::Edit { path, what, .. } => format!("{what} in {}", env.show(path)),
            Change::Remove { path } => format!("delete {}", env.show(path)),
            Change::AddLine { path, line, seed: Some(seed) } if !path.exists() => format!(
                "copy {} to {}, then add the line `{line}` to its end",
                env.show(seed),
                env.show(path)
            ),
            // Run again: it's there already.
            Change::AddLine { path, line, .. }
                if std::fs::read_to_string(path).is_ok_and(|t| t.lines().any(|l| same_line(l, line))) =>
            {
                return None;
            }
            Change::AddLine { path, line, .. } => format!("add the line `{line}` to the end of {}", env.show(path)),
            Change::RemoveLine { path, line } => format!("take the line `{line}` out of {}", env.show(path)),
            Change::RemoveCopy { path, original } => {
                format!("delete {}: fsc copied it from {} and it's unchanged", env.show(path), env.show(original))
            }
            Change::Run { program, args, .. } => {
                let args: Vec<String> =
                    args.iter().map(|a| if a.contains([' ', '\'', '"', '[', '<']) { format!("\"{a}\"") } else { a.clone() }).collect();
                format!("run: {program} {}", args.join(" "))
            }
        })
    }
}

/// A config check run after the change; a failure undoes it.
pub struct Check {
    program: String,
    args: Vec<String>,
    env: Vec<(&'static str, &'static str)>,
}

impl Check {
    fn run(&self) -> Result<()> {
        let mut cmd = std::process::Command::new(&self.program);
        cmd.args(&self.args).envs(self.env.iter().copied()).stdin(std::process::Stdio::null());
        let out = match cmd.output() {
            Ok(out) => out,
            // Not installed here (a config prepared for another machine).
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e).with_context(|| format!("running {}", self.program)),
        };
        if out.status.success() {
            return Ok(());
        }
        let text = String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
        let mut lines: Vec<&str> = text.lines().filter(|l| l.contains("ERROR") || l.contains("error")).collect();
        if lines.is_empty() {
            lines = text.lines().filter(|l| !l.trim().is_empty()).collect();
        }
        bail!("{}", lines[lines.len().saturating_sub(6)..].join("\n"))
    }
}

#[derive(Default)]
pub struct Plan {
    pub changes: Vec<Change>,
    /// Keys the desktop already uses, or fsc binds the user already has.
    pub clashes: Vec<String>,
    /// Said before the list of changes.
    pub notes: Vec<String>,
    /// Said when it's done.
    pub done: String,
    pub check: Option<Check>,
}

/// The files a plan changes, as they were before it (`None`: no such file).
struct Before(Vec<(PathBuf, Option<Vec<u8>>)>);

impl Before {
    fn of(changes: &[Change]) -> Result<Before> {
        let mut files: Vec<(PathBuf, Option<Vec<u8>>)> = Vec::new();
        for change in changes {
            let path = match change {
                Change::Write { path, .. }
                | Change::Edit { path, .. }
                | Change::Remove { path }
                | Change::AddLine { path, .. }
                | Change::RemoveLine { path, .. }
                | Change::RemoveCopy { path, .. } => path,
                Change::Run { .. } => continue,
            };
            if files.iter().any(|(p, _)| p == path) {
                continue;
            }
            let was = match std::fs::read(path) {
                Ok(bytes) => Some(bytes),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
            };
            files.push((path.clone(), was));
        }
        Ok(Before(files))
    }

    fn put_back(&self) -> Result<()> {
        for (path, was) in &self.0 {
            let now = std::fs::read(path).ok();
            if now == *was {
                continue;
            }
            match was {
                Some(bytes) => std::fs::write(path, bytes),
                None => std::fs::remove_file(path),
            }
            .with_context(|| format!("putting {} back as it was", path.display()))?;
        }
        Ok(())
    }
}

fn apply(changes: &[Change]) -> Result<()> {
    for change in changes {
        match change {
            Change::Write { path, text } | Change::Edit { path, text, .. } => {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                // A link (into a dotfiles folder, say) stays one: the file
                // it leads to is replaced.
                let real = path.canonicalize().unwrap_or_else(|_| path.clone());
                let tmp = real.with_extension("fsc-tmp");
                std::fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
                std::fs::rename(&tmp, &real).with_context(|| format!("writing {}", real.display()))?;
            }
            Change::Remove { path } => match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    return Err(e).with_context(|| format!("deleting {}", path.display()));
                }
                _ => {}
            },
            Change::AddLine { path, line, seed } => {
                let text = match std::fs::read_to_string(path) {
                    Ok(text) => text,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => match seed {
                        // Marked, so taking fsc's lines out can delete the copy.
                        Some(seed) => {
                            let text = std::fs::read_to_string(seed).with_context(|| format!("reading {}", seed.display()))?;
                            let sep = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
                            format!("{text}{sep}\n{}\n", copied_marker(path, seed))
                        }
                        None => String::new(),
                    },
                    Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
                };
                if text.lines().any(|l| same_line(l, line)) {
                    continue;
                }
                let sep = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::write(path, format!("{text}{sep}\n{line}\n")).with_context(|| format!("writing {}", path.display()))?;
            }
            Change::RemoveLine { path, line } => {
                let Ok(text) = std::fs::read_to_string(path) else { continue };
                let kept = without_line(&text, line);
                if kept != text {
                    std::fs::write(path, kept).with_context(|| format!("writing {}", path.display()))?;
                }
            }
            Change::RemoveCopy { path, original } => {
                if let (Ok(text), Ok(orig)) = (std::fs::read_to_string(path), std::fs::read_to_string(original))
                    && is_our_copy(&text, &orig, path, original)
                {
                    std::fs::remove_file(path).with_context(|| format!("deleting {}", path.display()))?;
                }
            }
            Change::Run { program, args, needed, .. } => {
                match std::process::Command::new(program).args(args).output() {
                    Ok(out) if out.status.success() => {}
                    Ok(out) if *needed => {
                        bail!("{program} failed: {}", String::from_utf8_lossy(&out.stderr).trim());
                    }
                    Err(e) if *needed => return Err(e).with_context(|| format!("running {program}")),
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

/// `base` joined with `rel`'s parts one by one, so the path is spelled with
/// the platform's separator throughout: lines written into configs and
/// lines looked for when taking them out must match exactly.
fn under(base: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(base.to_path_buf(), |path, part| path.join(part))
}

/// The line marking a config fsc copied from the desktop's default.
fn copied_marker(path: &Path, seed: &Path) -> String {
    let comment = if path.extension().is_some_and(|e| e == "kdl") { "//" } else { "#" };
    format!("{comment} fsc copied this file from {}; it deletes it again once fsc's lines are out.", seed.display())
}

/// `text` (a config with fsc's lines taken out) is a copy fsc made of
/// `original` and still unchanged: then it can go. A copy the user made
/// themselves has no marker and stays.
fn is_our_copy(text: &str, original: &str, path: &Path, seed: &Path) -> bool {
    let marker = copied_marker(path, seed);
    text.lines().any(|l| l.trim() == marker) && without_line(text, &marker) == original
}

/// Whether a config has `line` in `l`. Hyprland's says after `--` what it's
/// for, by the name FSC had when it was added, and only the file counts:
/// it was Fishsticks & Custard up to 0.31.
fn same_line(l: &str, line: &str) -> bool {
    let bare = |s: &str| match s.trim().split_once(" -- ") {
        Some((code, _)) if code.starts_with("dofile(") => code.trim().to_string(),
        _ => s.trim().to_string(),
    };
    bare(l) == bare(line)
}

/// `text` without the lines equal to `line`, and without the blank line
/// `AddLine` put before it.
fn without_line(text: &str, line: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<&str> = Vec::with_capacity(lines.len());
    for l in lines {
        if same_line(l, line) {
            if out.last().is_some_and(|prev| prev.trim().is_empty()) {
                out.pop();
            }
            continue;
        }
        out.push(l);
    }
    let mut s = out.join("\n");
    if text.ends_with('\n') && !s.is_empty() {
        s.push('\n');
    }
    s
}

fn binding(desktop: Desktop, env: &Env, keys: &Keys) -> Result<Plan> {
    let mut plan = match desktop {
        Desktop::Hyprland => hyprland(env, keys)?,
        Desktop::Sway => sway(env, keys)?,
        Desktop::Niri => niri(env, keys)?,
        Desktop::Gnome => gnome(env, keys)?,
        Desktop::Kde => kde(env, keys)?,
        Desktop::Cosmic => cosmic(env, keys)?,
    };
    if keys.talk.is_some() && !desktop.has_release() {
        plan.notes.push(format!(
            "{} can't run anything when a key is let go, so the talk key works by tapping: tap it, then just talk.",
            desktop.name()
        ));
    }
    if keys.dictate.is_some() && !desktop.has_release() {
        plan.notes.push("Dictating works by tapping too: tap the key, talk, and tap it again.".into());
    }
    Ok(plan)
}

fn removal(desktop: Desktop, env: &Env) -> Result<Plan> {
    let mut plan = Plan::default();
    match desktop {
        Desktop::Hyprland => {
            let file = under(&env.config, "hypr/fsc-keys.lua");
            plan.changes.push(Change::RemoveLine { path: under(&env.config, "hypr/hyprland.lua"), line: hyprland_include(&file) });
            plan.changes.push(Change::Remove { path: file });
        }
        Desktop::Sway => {
            let file = under(&env.config, "sway/fsc-keys");
            plan.changes.extend(sway_line_out(env, &sway_include(&file)));
            plan.changes.push(Change::Remove { path: file });
            plan.changes.push(Change::Run { program: "swaymsg".into(), args: vec!["reload".into()], needed: false, what: None });
        }
        Desktop::Niri => {
            let main = niri_config(env);
            plan.changes.push(Change::Remove { path: main.with_file_name("fsc.kdl") });
            plan.changes.push(Change::RemoveLine { path: main.clone(), line: NIRI_INCLUDE.into() });
            if let Some(original) = niri_default(env) {
                plan.changes.push(Change::RemoveCopy { path: main, original });
            }
        }
        Desktop::Gnome => {
            let state = env.gnome()?;
            let ours = gnome_ours();
            if state.list.iter().any(|p| ours.contains(p)) {
                let kept: Vec<String> = state.list.iter().filter(|p| !ours.contains(p)).cloned().collect();
                plan.changes.push(gsettings_said(
                    &["set", GNOME_SCHEMA, "custom-keybindings", &gvariant_list(&kept)],
                    "take fsc's custom shortcuts out of GNOME's settings",
                ));
                for path in &ours {
                    for key in ["name", "command", "binding"] {
                        plan.changes.push(gsettings_said(&["reset", &format!("{GNOME_ENTRY_SCHEMA}:{path}"), key], ""));
                    }
                }
            }
        }
        Desktop::Kde => {
            for name in NAMES {
                plan.changes.push(Change::Remove { path: kde_file(env, name) });
            }
            plan.changes.push(Change::Run { program: "kbuildsycoca6".into(), args: vec![], needed: false, what: None });
        }
        Desktop::Cosmic => {
            for (path, open, close) in [(cosmic_shortcuts(env), '{', '}'), (cosmic_rules(env), '[', ']')] {
                let Ok(text) = std::fs::read_to_string(&path) else { continue };
                let entries = ron_entries(&text, open, close).with_context(|| format!("can't read {}", path.display()))?;
                let kept: Vec<String> = entries.iter().filter(|e| !cosmic_ours(e)).cloned().collect();
                if kept.len() != entries.len() {
                    plan.changes.push(Change::Edit {
                        path,
                        text: ron_join(&kept, open, close),
                        what: "take out fsc's entries".into(),
                    });
                }
            }
        }
    }
    Ok(only_whats_there(plan))
}

/// A removal plan without the steps that have nothing to remove, so removing
/// twice says there's nothing to do.
fn only_whats_there(mut plan: Plan) -> Plan {
    let lines_out: Vec<(PathBuf, String)> = plan
        .changes
        .iter()
        .filter_map(|c| match c {
            Change::RemoveLine { path, line } => Some((path.clone(), line.clone())),
            _ => None,
        })
        .collect();
    plan.changes.retain(|c| match c {
        Change::Remove { path } => path.exists(),
        Change::RemoveLine { path, line } => {
            std::fs::read_to_string(path).is_ok_and(|t| t.lines().any(|l| same_line(l, line)))
        }
        // Our copy, once our line is out of it.
        Change::RemoveCopy { path, original } => match (std::fs::read_to_string(path), std::fs::read_to_string(original)) {
            (Ok(text), Ok(orig)) => {
                let text = lines_out.iter().filter(|(p, _)| p == path).fold(text, |t, (_, l)| without_line(&t, l));
                is_our_copy(&text, &orig, path, original)
            }
            _ => false,
        },
        _ => true,
    });
    // A reload alone isn't a change.
    if plan.changes.iter().all(|c| matches!(c, Change::Run { needed: false, .. })) {
        plan.changes.clear();
    }
    plan
}

/// Lines of the user's own config that already use one of our keys or run
/// fsc. `combo_of(line)` finds a line's key, if it binds one; `skip`: lines
/// that are ours.
fn scan_config(
    env: &Env,
    path: &Path,
    keys: &Keys,
    skip: &dyn Fn(&str) -> bool,
    combo_of: &dyn Fn(&str) -> Option<Combo>,
) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
    let mut found = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') || t.starts_with("--") || t.starts_with("//") || skip(t) {
            continue;
        }
        let place = format!("{} line {}: {t}", env.show(path), n + 1);
        if runs_fsc(t) {
            found.push(format!("you already bind fsc: {place}"));
        } else if let Some(c) = combo_of(t)
            && keys.list().contains(&&c)
        {
            found.push(format!("{c} is already used: {place}"));
        }
    }
    found
}

// --- Hyprland

fn hyprland_include(file: &Path) -> String {
    let what = if file.ends_with("fsc-autostart.lua") { "autostart (fsc autostart)" } else { "keys (fsc setup-keys)" };
    format!("dofile(\"{}\") -- Custard Fish {what}", lua_escape(&file.display().to_string()))
}

fn lua_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// `local mainMod = "SUPER"` lines.
fn lua_strings(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let (name, value) = l.trim().split_once('=')?;
            let name = name.trim();
            let name = name.strip_prefix("local ").unwrap_or(name).trim();
            let word = !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_');
            Some((word.then(|| name.to_string())?, lua_joined(value, &[])?))
        })
        .collect()
}

/// The string at the start of `text`: quoted, a variable, or some of those
/// joined with `..` (`mainMod .. " + Q"`, as Hyprland's own config has it).
fn lua_joined(text: &str, vars: &[(String, String)]) -> Option<String> {
    let mut out = String::new();
    let mut rest = text.trim_start();
    loop {
        if let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) {
            let inner = &rest[1..];
            let end = inner.find(quote)?;
            out.push_str(&inner[..end]);
            rest = &inner[end + 1..];
        } else {
            let end = rest.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(rest.len());
            out.push_str(&vars.iter().rfind(|(n, _)| *n == rest[..end])?.1);
            rest = &rest[end..];
        }
        match rest.trim_start().strip_prefix("..") {
            Some(more) => rest = more.trim_start(),
            None => return Some(out),
        }
    }
}

fn hyprland(env: &Env, keys: &Keys) -> Result<Plan> {
    let dir = env.config.join("hypr");
    let main = dir.join("hyprland.lua");
    let file = dir.join("fsc-keys.lua");
    if !main.exists() {
        if dir.join("hyprland.conf").exists() {
            let mut lines = Vec::new();
            if let Some(k) = &keys.type_key {
                lines.push(format!("bind = {}, exec, {}", hyprlang(k), shell_cmd(&env.fsc, "type")));
            }
            if let Some(k) = &keys.talk {
                lines.push(format!("bind = {}, exec, {}", hyprlang(k), shell_cmd(&env.fsc, "listen")));
                lines.push(format!("bindr = {}, exec, {}", hyprlang(k), shell_cmd(&env.fsc, "release")));
            }
            if let Some(k) = &keys.look {
                lines.push(format!("bind = {}, exec, {}", hyprlang(k), shell_cmd(&env.fsc, "look")));
            }
            if let Some(k) = &keys.dictate {
                lines.push(format!("bind = {}, exec, {}", hyprlang(k), shell_cmd(&env.fsc, "dictate")));
                lines.push(format!("bindr = {}, exec, {}", hyprlang(k), shell_cmd(&env.fsc, "release")));
            }
            if let Some(k) = &keys.read {
                lines.push(format!("bind = {}, exec, {}", hyprlang(k), shell_cmd(&env.fsc, "read")));
            }
            bail!(
                "this Hyprland reads hyprland.conf, which setup-keys doesn't edit. Add these lines to it:\n{}",
                lines.join("\n")
            );
        }
        bail!("no Hyprland config at {}", env.show(&main));
    }
    let mut plan = Plan::default();
    let include = hyprland_include(&file);
    let vars = lua_strings(&std::fs::read_to_string(&main).unwrap_or_default());
    let hypr_combo = |line: &str| Combo::parse(&lua_joined(line.split_once("hl.bind(")?.1, &vars)?);
    plan.clashes = scan_config(env, &main, keys, &|l| l.contains("fsc-keys.lua"), &hypr_combo);

    let exec = |cmd: &str| format!("hl.dsp.exec_cmd(\"{}\")", lua_escape(&shell_cmd(&env.fsc, cmd)));
    let mut text = format!("-- {MARK}\n\n");
    if let Some(k) = &keys.type_key {
        text += &format!("-- Type a question.\nhl.bind(\"{}\", {})\n", k.hyprland(), exec("type"));
    }
    if let Some(k) = &keys.talk {
        text += &format!(
            "-- Hold to talk; a quick tap listens until you stop talking.\n\
             hl.bind(\"{0}\", {1})\nhl.bind(\"{0}\", {2}, {{ release = true }})\n",
            k.hyprland(),
            exec("listen"),
            exec("release")
        );
    }
    if let Some(k) = &keys.look {
        text += &format!("-- Pick a part of the screen to ask about.\nhl.bind(\"{}\", {})\n", k.hyprland(), exec("look"));
    }
    if let Some(k) = &keys.dictate {
        text += &format!(
            "-- Dictate into the app you're in: hold, or tap, talk, and tap again.\n\
             hl.bind(\"{0}\", {1})\nhl.bind(\"{0}\", {2}, {{ release = true }})\n",
            k.hyprland(),
            exec("dictate"),
            exec("release")
        );
    }
    if let Some(k) = &keys.read {
        text += &format!("-- Read the selected text aloud.\nhl.bind(\"{}\", {})\n", k.hyprland(), exec("read"));
    }
    text += &format!(
        "\n-- The popup (ui.surface = \"window\") floats, top-centre, on every workspace.\n\
         hl.window_rule({{\n    name  = \"fsc-setup-keys-window\",\n    match = {{ class = \"^({})$\" }},\n    \
         float = true,\n    pin   = true,\n    move  = \"(monitor_w*0.5-window_w*0.5) 80\",\n}})\n",
        APP_ID.replace('.', "\\\\.")
    );
    plan.changes.push(Change::Write { path: file, text });
    plan.changes.push(Change::AddLine { path: main, line: include, seed: None });
    plan.done = "Hyprland reloads its config by itself.".into();
    Ok(plan)
}

/// "ALT SHIFT, A" for hyprland.conf.
fn hyprlang(k: &Combo) -> String {
    let mods = k.mods(["SUPER", "CTRL", "ALT", "SHIFT"]).join(" ");
    format!("{mods}, {}", k.key.to_ascii_uppercase())
}

// --- Sway

/// The user's configs Sway looks for, in its order; it reads the first
/// there is (an i3 config too).
fn sway_configs(env: &Env) -> impl Iterator<Item = PathBuf> {
    [
        under(&env.home, ".sway/config"),
        under(&env.config, "sway/config"),
        under(&env.home, ".i3/config"),
        under(&env.config, "i3/config"),
    ]
    .into_iter()
    .filter(|p| p.exists())
}

fn sway_config(env: &Env) -> Option<PathBuf> {
    sway_configs(env).next()
}

/// Take `line` out of whichever of Sway's configs has it.
fn sway_line_out(env: &Env, line: &str) -> Vec<Change> {
    let mut changes = Vec::new();
    for path in sway_configs(env) {
        changes.push(Change::RemoveLine { path: path.clone(), line: line.into() });
        if let Some(original) = sway_default() {
            changes.push(Change::RemoveCopy { path, original });
        }
    }
    changes
}

/// The config Sway uses when the user has none.
fn sway_default() -> Option<PathBuf> {
    ["/etc/sway/config", "/usr/local/etc/sway/config"].iter().map(PathBuf::from).find(|p| p.exists())
}

fn sway_include(file: &Path) -> String {
    format!("include \"{}\"", file.display())
}

fn sway(env: &Env, keys: &Keys) -> Result<Plan> {
    let file = under(&env.config, "sway/fsc-keys");
    let (main, seed) = match sway_config(env) {
        Some(main) => (main, None),
        None => {
            let seed = sway_default().context("no Sway config found (~/.config/sway/config or /etc/sway/config)")?;
            (under(&env.config, "sway/config"), Some(seed))
        }
    };
    let mut plan = Plan::default();
    let read_from = seed.clone().unwrap_or_else(|| main.clone());
    let vars = sway_vars(&std::fs::read_to_string(&read_from).unwrap_or_default());
    let sway_combo = |line: &str| -> Option<Combo> {
        let mut words = line.split_whitespace();
        if !matches!(words.next()?, "bindsym" | "bindcode") {
            return None;
        }
        let spec = words.find(|w| !w.starts_with("--"))?;
        Combo::parse(&sway_expand(spec, &vars))
    };
    plan.clashes = scan_config(env, &read_from, keys, &|l| l.contains("fsc-keys"), &sway_combo);

    let mut text = format!("# {MARK}\n\n");
    if let Some(k) = &keys.type_key {
        text += &format!("# Type a question.\nbindsym {} exec {}\n", k.sway(), shell_cmd(&env.fsc, "type"));
    }
    if let Some(k) = &keys.talk {
        text += &format!(
            "# Hold to talk; a quick tap listens until you stop talking.\n\
             bindsym {0} exec {1}\nbindsym --release {0} exec {2}\n",
            k.sway(),
            shell_cmd(&env.fsc, "listen"),
            shell_cmd(&env.fsc, "release")
        );
    }
    if let Some(k) = &keys.look {
        text += &format!("# Pick a part of the screen to ask about.\nbindsym {} exec {}\n", k.sway(), shell_cmd(&env.fsc, "look"));
    }
    if let Some(k) = &keys.dictate {
        text += &format!(
            "# Dictate into the app you're in: hold, or tap, talk, and tap again.\n\
             bindsym {0} exec {1}\nbindsym --release {0} exec {2}\n",
            k.sway(),
            shell_cmd(&env.fsc, "dictate"),
            shell_cmd(&env.fsc, "release")
        );
    }
    if let Some(k) = &keys.read {
        text += &format!("# Read the selected text aloud.\nbindsym {} exec {}\n", k.sway(), shell_cmd(&env.fsc, "read"));
    }
    text += &format!(
        "\n# The popup (ui.surface = \"window\") floats on every workspace.\n\
         for_window [app_id=\"^{APP_ID}$\"] floating enable, sticky enable\n"
    );
    plan.changes.push(Change::Write { path: file.clone(), text });
    plan.changes.push(Change::AddLine { path: main.clone(), line: sway_include(&file), seed });
    plan.changes.push(Change::Run { program: "swaymsg".into(), args: vec!["reload".into()], needed: false, what: None });
    // Headless: sway starts a backend even to check a config, and without
    // these it needs a seat (none over ssh) or opens a window (in Sway).
    plan.check = Some(Check {
        program: "sway".into(),
        args: vec!["--validate".into(), "--config".into(), main.display().to_string()],
        env: vec![("WLR_BACKENDS", "headless"), ("WLR_LIBINPUT_NO_DEVICES", "1"), ("WLR_RENDERER", "pixman")],
    });
    plan.done = "If Sway is running, it has reloaded its config.".into();
    Ok(plan)
}

/// `set $mod Mod4` lines.
fn sway_vars(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            (w.next()? == "set").then_some(())?;
            let name = w.next()?.strip_prefix('$')?;
            Some((name.to_string(), w.next()?.to_string()))
        })
        .collect()
}

fn sway_expand(spec: &str, vars: &[(String, String)]) -> String {
    spec.split('+')
        .map(|part| match part.strip_prefix('$') {
            Some(name) => vars.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str()).unwrap_or(part).to_string(),
            None => part.to_string(),
        })
        .collect::<Vec<_>>()
        .join("+")
}

// --- niri

const NIRI_INCLUDE: &str = "include \"fsc.kdl\"";

fn kdl_string(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The config niri writes when it first starts.
fn niri_default(env: &Env) -> Option<PathBuf> {
    env.data_dirs.iter().map(|d| under(d, "doc/niri/default-config.kdl")).find(|p| p.exists())
}

/// niri's config: $NIRI_CONFIG, else ~/.config/niri/config.kdl.
fn niri_config(env: &Env) -> PathBuf {
    std::env::var_os("NIRI_CONFIG")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| under(&env.config, "niri/config.kdl"))
}

fn niri(env: &Env, keys: &Keys) -> Result<Plan> {
    let main = niri_config(env);
    let file = main.with_file_name("fsc.kdl");
    let seed = if main.exists() {
        None
    } else {
        // niri writes its default config when it first starts; before that,
        // an include-only file would drop all of niri's own binds.
        Some(niri_default(env).context("niri has no config yet: start niri once (it writes one), then run this again")?)
    };
    let mut plan = Plan::default();
    let read_from = seed.clone().unwrap_or_else(|| main.clone());
    let niri_combo = |line: &str| -> Option<Combo> {
        line.contains('{').then_some(())?;
        let first = line.split_whitespace().next()?;
        first.contains('+').then_some(())?;
        Combo::parse(first)
    };
    plan.clashes = scan_config(env, &read_from, keys, &|l| l.contains("fsc.kdl"), &niri_combo);

    let spawn = |cmd: &str| format!("spawn {} {};", kdl_string(&env.fsc), kdl_string(cmd));
    let mut text = format!("// {MARK}\n\nbinds {{\n");
    if let Some(k) = &keys.type_key {
        text += &format!("    {} hotkey-overlay-title=\"Custard Fish: type\" {{ {} }}\n", k.niri(), spawn("type"));
    }
    if let Some(k) = &keys.talk {
        text += &format!(
            "    // niri binds can't act on a key's release: tap, then just talk.\n    \
             {} hotkey-overlay-title=\"Custard Fish: talk\" {{ {} }}\n",
            k.niri(),
            spawn("listen")
        );
    }
    if let Some(k) = &keys.look {
        text += &format!("    {} hotkey-overlay-title=\"Custard Fish: look\" {{ {} }}\n", k.niri(), spawn("look"));
    }
    if let Some(k) = &keys.dictate {
        text += &format!(
            "    // Tap, talk, and tap again.\n    {} hotkey-overlay-title=\"Custard Fish: dictate\" {{ {} }}\n",
            k.niri(),
            spawn("dictate")
        );
    }
    if let Some(k) = &keys.read {
        text += &format!("    {} hotkey-overlay-title=\"Custard Fish: read aloud\" {{ {} }}\n", k.niri(), spawn("read"));
    }
    text += &format!(
        "}}\n\n// The popup (ui.surface = \"window\") opens floating.\nwindow-rule {{\n    \
         match app-id=r#\"^{}$\"#\n    open-floating true\n}}\n",
        APP_ID.replace('.', "\\.")
    );
    plan.changes.push(Change::Write { path: file, text });
    plan.changes.push(Change::AddLine { path: main.clone(), line: NIRI_INCLUDE.into(), seed });
    plan.check = Some(Check { program: "niri".into(), args: vec!["validate".into(), "-c".into(), main.display().to_string()], env: vec![] });
    plan.done = "niri reloads its config by itself.".into();
    Ok(plan)
}

// --- GNOME

/// What GNOME's settings hold: the custom shortcuts list and every bound
/// accelerator ("where", accelerator).
#[derive(Clone, Default)]
pub struct GnomeState {
    pub list: Vec<String>,
    pub bound: Vec<(String, String)>,
}

impl GnomeState {
    fn read() -> Result<GnomeState> {
        let get = |args: &[&str]| -> Result<String> {
            let out = std::process::Command::new("gsettings")
                .args(args)
                .output()
                .context("running gsettings (it comes with GNOME; is this GNOME?)")?;
            if !out.status.success() {
                bail!("gsettings {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
            }
            Ok(String::from_utf8_lossy(&out.stdout).to_string())
        };
        let list = gvariant_strings(&get(&["get", GNOME_SCHEMA, "custom-keybindings"])?);
        let mut bound = Vec::new();
        for schema in get(&["list-schemas"])?.lines() {
            let s = schema.trim();
            if !(s.contains("keybindings") || s.ends_with("media-keys")) {
                continue;
            }
            for line in get(&["list-recursively", s]).unwrap_or_default().lines() {
                let mut parts = line.splitn(3, ' ');
                let (Some(schema), Some(key), Some(value)) = (parts.next(), parts.next(), parts.next()) else { continue };
                for accel in gvariant_strings(value) {
                    bound.push((format!("{schema} {key}"), accel));
                }
            }
        }
        for path in &list {
            let entry = format!("{GNOME_ENTRY_SCHEMA}:{path}");
            let binding = get(&["get", &entry, "binding"]).unwrap_or_default();
            let command = get(&["get", &entry, "command"]).unwrap_or_default();
            for accel in gvariant_strings(&binding) {
                bound.push((format!("custom shortcut {path} ({})", command.trim()), accel));
            }
        }
        Ok(GnomeState { list, bound })
    }
}

/// The strings in a GVariant text like "['a', 'b']" or "@as []".
fn gvariant_strings(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\'' && c != '"' {
            continue;
        }
        let mut s = String::new();
        while let Some(d) = chars.next() {
            match d {
                '\\' => s.extend(chars.next()),
                d if d == c => break,
                d => s.push(d),
            }
        }
        out.push(s);
    }
    out
}

fn gvariant_list(items: &[String]) -> String {
    let quoted: Vec<String> = items.iter().map(|s| gvariant_str(s)).collect();
    format!("[{}]", quoted.join(", "))
}

fn gvariant_str(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn gnome_path(name: &str) -> String {
    format!("{GNOME_DIR}/{name}/")
}

fn gsettings(args: &[&str]) -> Change {
    Change::Run { program: "gsettings".into(), args: args.iter().map(|a| a.to_string()).collect(), needed: true, what: None }
}

/// The same, said as `what` ("" for a step of the one before).
fn gsettings_said(args: &[&str], what: &str) -> Change {
    match gsettings(args) {
        Change::Run { program, args, needed, .. } => Change::Run { program, args, needed, what: Some(what.into()) },
        other => other,
    }
}

/// The paths of fsc's custom shortcuts in GNOME's settings.
fn gnome_ours() -> Vec<String> {
    NAMES.iter().map(|n| gnome_path(&format!("fsc-{n}"))).collect()
}

fn gnome(env: &Env, keys: &Keys) -> Result<Plan> {
    let state = env.gnome()?;
    let ours = gnome_ours();
    let mut plan = Plan::default();
    for (place, accel) in &state.bound {
        if ours.iter().any(|p| place.contains(p.as_str())) {
            continue;
        }
        if runs_fsc(place) {
            plan.clashes.push(format!("you already bind fsc: {place}"));
        } else if let Some(c) = Combo::parse(accel)
            && keys.list().contains(&&c)
        {
            plan.clashes.push(format!("{c} is already used: {place}"));
        }
    }
    let mut list: Vec<String> = state.list.iter().filter(|p| !ours.contains(p)).cloned().collect();
    let mut sets = Vec::new();
    for (name, label, key, cmd) in [
        ("fsc-type", "Custard Fish: type", &keys.type_key, "type"),
        ("fsc-talk", "Custard Fish: talk", &keys.talk, "listen"),
        ("fsc-look", "Custard Fish: look", &keys.look, "look"),
        ("fsc-dictate", "Custard Fish: dictate", &keys.dictate, "dictate"),
        ("fsc-read", "Custard Fish: read aloud", &keys.read, "read"),
    ] {
        let Some(key) = key else { continue };
        let path = gnome_path(name);
        list.push(path.clone());
        let entry = format!("{GNOME_ENTRY_SCHEMA}:{path}");
        let command = shell_cmd(&env.fsc, cmd);
        let said = format!("add the custom shortcut \"{label}\": {key} runs `{command}`");
        sets.push(gsettings_said(&["set", &entry, "name", &gvariant_str(label)], &said));
        sets.push(gsettings_said(&["set", &entry, "command", &gvariant_str(&command)], ""));
        sets.push(gsettings_said(&["set", &entry, "binding", &gvariant_str(&key.gnome())], ""));
    }
    plan.changes = sets;
    plan.changes.push(gsettings_said(&["set", GNOME_SCHEMA, "custom-keybindings", &gvariant_list(&list)], ""));
    plan.done = "They're in Settings > Keyboard > Custom Shortcuts too.".into();
    Ok(plan)
}

// --- KDE Plasma

fn kde_file(env: &Env, name: &str) -> PathBuf {
    under(&env.data, &format!("applications/dev.fsc.keys.{name}.desktop"))
}

fn kde(env: &Env, keys: &Keys) -> Result<Plan> {
    let mut plan = Plan::default();
    // Every shortcut KDE has given out, by component.
    let path = env.config.join("kglobalshortcutsrc");
    if let Ok(text) = std::fs::read_to_string(&path) {
        let mut group = String::new();
        for line in text.lines() {
            let t = line.trim();
            if t.starts_with('[') {
                group = t.to_string();
                continue;
            }
            if group.contains("dev.fsc.keys.") {
                continue;
            }
            let Some((name, value)) = t.split_once('=') else { continue };
            // "current,default,label"; alternatives within one are separated
            // by an escaped tab: the two characters \t.
            let current = value.split(',').next().unwrap_or("");
            for spec in current.split("\\t").flat_map(|s| s.split('\t')) {
                if let Some(c) = Combo::parse(spec)
                    && keys.list().contains(&&c)
                {
                    plan.clashes.push(format!("{c} is already used: {group} {name} in {}", env.show(&path)));
                }
            }
        }
    }
    let exec = |cmd: &str| {
        if env.fsc.contains([' ', '"', '\'', '\\']) {
            format!("\"{}\" {cmd}", env.fsc.replace('\\', "\\\\").replace('"', "\\\""))
        } else {
            format!("{} {cmd}", env.fsc)
        }
    };
    for (name, label, key, cmd) in [
        ("type", "Custard Fish: type", &keys.type_key, "type"),
        ("talk", "Custard Fish: talk", &keys.talk, "listen"),
        ("look", "Custard Fish: look", &keys.look, "look"),
        ("dictate", "Custard Fish: dictate", &keys.dictate, "dictate"),
        ("read", "Custard Fish: read aloud", &keys.read, "read"),
    ] {
        let path = kde_file(env, name);
        match key {
            Some(key) => plan.changes.push(Change::Write {
                path,
                text: format!(
                    "# {MARK}\n[Desktop Entry]\nType=Application\nName={label}\nExec={}\nIcon={APP_ID}\nNoDisplay=true\n\
                     X-KDE-GlobalAccel-CommandShortcut=true\nX-KDE-Shortcuts={}\n",
                    exec(cmd),
                    key.kde()
                ),
            }),
            None if path.exists() => plan.changes.push(Change::Remove { path }),
            None => {}
        }
    }
    plan.changes.push(Change::Run { program: "kbuildsycoca6".into(), args: vec![], needed: false, what: None });
    plan.done = "They're in System Settings > Keyboard > Shortcuts too.".into();
    Ok(plan)
}

// --- COSMIC

fn cosmic_shortcuts(env: &Env) -> PathBuf {
    under(&env.config, "cosmic/com.system76.CosmicSettings.Shortcuts/v1/custom")
}

fn cosmic_rules(env: &Env) -> PathBuf {
    under(&env.config, "cosmic/com.system76.CosmicSettings.WindowRules/v1/tiling_exception_custom")
}

/// One of our entries: a shortcut that runs fsc, or the rule for its window.
fn cosmic_ours(entry: &str) -> bool {
    (entry.contains("Spawn(") && runs_fsc(entry)) || entry.contains("dev\\\\.fsc\\\\.FishsticksAndCustard")
}

/// The entries of one of COSMIC's files; none if there's no file. One that
/// can't be read is an error: it would be written over without its entries.
fn cosmic_entries(path: &Path, open: char, close: char) -> Result<Vec<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => ron_entries(&text, open, close).with_context(|| format!("can't read {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// A shortcut the user turned off: `(modifiers: [...], key: "a"): Disable`.
fn cosmic_off(entry: &str) -> bool {
    entry.rsplit_once(':').is_some_and(|(_, action)| action.trim() == "Disable")
}

/// The key of a shortcut entry: `(modifiers: [Super, Shift], key: "a"): ...`.
fn cosmic_combo(entry: &str) -> Option<Combo> {
    let mods = entry.split_once("modifiers:")?.1;
    let mods = &mods[mods.find('[')? + 1..mods.find(']')?];
    let key = entry.split_once("key:")?.1;
    let key = key.trim_start().strip_prefix('"')?;
    let key = &key[..key.find('"')?];
    let mut spec: Vec<&str> = mods.split(',').map(str::trim).filter(|m| !m.is_empty()).collect();
    spec.push(key);
    Combo::parse(&spec.join("+"))
}

fn cosmic(env: &Env, keys: &Keys) -> Result<Plan> {
    let mut plan = Plan::default();
    let custom_path = cosmic_shortcuts(env);
    let custom = cosmic_entries(&custom_path, '{', '}')?;
    // A default the user turned off is free to use.
    let off: Vec<Combo> = custom.iter().filter(|e| cosmic_off(e)).filter_map(|e| cosmic_combo(e)).collect();
    let mut sources: Vec<(PathBuf, Vec<String>)> = env
        .data_dirs
        .iter()
        .map(|d| under(d, "cosmic/com.system76.CosmicSettings.Shortcuts/v1/defaults"))
        .filter_map(|p| Some((p.clone(), ron_entries(&std::fs::read_to_string(&p).ok()?, '{', '}')?)))
        .collect();
    sources.push((custom_path.clone(), custom.clone()));
    for (path, entries) in &sources {
        for e in entries {
            if cosmic_ours(e) {
                continue;
            }
            if let Some(c) = cosmic_combo(e)
                && keys.list().contains(&&c)
                && !off.contains(&c)
            {
                let action = e.split_once("):").map(|(_, a)| a.trim()).unwrap_or("");
                plan.clashes.push(format!("{c} is already used: {action} in {}", env.show(path)));
            }
        }
    }
    let taken = |e: &str| cosmic_off(e) && cosmic_combo(e).is_some_and(|c| keys.list().contains(&&c));
    let mut kept: Vec<String> = custom.into_iter().filter(|e| !cosmic_ours(e) && !taken(e)).collect();
    let spawn = |cmd: &str| format!("Spawn({})", kdl_string(&shell_cmd(&env.fsc, cmd)));
    if let Some(k) = &keys.type_key {
        kept.push(format!("{}: {}", k.cosmic(), spawn("type")));
    }
    if let Some(k) = &keys.talk {
        kept.push(format!("{}: {}", k.cosmic(), spawn("listen")));
    }
    if let Some(k) = &keys.look {
        kept.push(format!("{}: {}", k.cosmic(), spawn("look")));
    }
    if let Some(k) = &keys.dictate {
        kept.push(format!("{}: {}", k.cosmic(), spawn("dictate")));
    }
    if let Some(k) = &keys.read {
        kept.push(format!("{}: {}", k.cosmic(), spawn("read")));
    }
    plan.changes.push(Change::Edit {
        path: custom_path,
        text: ron_join(&kept, '{', '}'),
        what: "add fsc's shortcuts".into(),
    });

    let rules_path = cosmic_rules(env);
    let mut rules: Vec<String> = cosmic_entries(&rules_path, '[', ']')?.into_iter().filter(|e| !cosmic_ours(e)).collect();
    rules.push(format!(
        "(appid: \"^{}$\", title: \".*\", enabled: true)",
        APP_ID.replace('.', "\\\\.")
    ));
    plan.changes.push(Change::Edit {
        path: rules_path,
        text: ron_join(&rules, '[', ']'),
        what: "let the popup float when windows tile".into(),
    });
    plan.done = "COSMIC picks them up straight away; they're in Settings > Keyboard > Custom shortcuts.".into();
    Ok(plan)
}

// ---------------------------------------------------------------------------
// Autostart

/// Whether a config line starts fscd (not a one-off like --self-test).
fn starts_fscd(line: &str) -> bool {
    let words: Vec<&str> = line
        .split(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == '(' || c == ')' || c == ',' || c == '=')
        .filter(|w| !w.is_empty())
        .collect();
    words.iter().enumerate().any(|(i, w)| {
        Path::new(w).file_name().is_some_and(|n| n == "fscd") && !words.get(i + 1).is_some_and(|next| next.starts_with("--"))
    })
}

fn xdg_autostart_file(env: &Env) -> PathBuf {
    under(&env.config, &format!("autostart/{APP_ID}.desktop"))
}

/// What starts fscd already, besides our own files: `main`'s lines, for
/// desktops that run them other autostart entries, and enabled systemd user
/// services (the Home Manager module's, say).
fn fscd_starters(env: &Env, main: Option<&Path>, xdg: bool) -> Vec<String> {
    let mut found = Vec::new();
    if let Some(main) = main
        && let Ok(text) = std::fs::read_to_string(main)
    {
        for (n, line) in text.lines().enumerate() {
            let t = line.trim();
            let comment = t.starts_with('#') || t.starts_with("--") || t.starts_with("//");
            if !comment && !t.contains("fsc-autostart") && starts_fscd(t) {
                found.push(format!("{} line {}: {t}", env.show(main), n + 1));
            }
        }
    }
    if xdg && let Ok(dir) = std::fs::read_dir(env.config.join("autostart")) {
        let ours = xdg_autostart_file(env);
        for entry in dir.flatten() {
            let path = entry.path();
            if path == ours || path.extension().is_none_or(|e| e != "desktop") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            let hidden = text.lines().any(|l| matches!(l.trim(), "Hidden=true" | "X-GNOME-Autostart-enabled=false"));
            if !hidden && text.lines().any(|l| l.trim().strip_prefix("Exec=").is_some_and(starts_fscd)) {
                found.push(env.show(&path));
            }
        }
    }
    // An enabled service has a link in its target's .wants folder.
    if let Ok(dirs) = std::fs::read_dir(under(&env.config, "systemd/user")) {
        for wants in dirs.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "wants")) {
            for unit in std::fs::read_dir(&wants).into_iter().flatten().flatten() {
                let text = std::fs::read_to_string(unit.path()).unwrap_or_default();
                if text.lines().any(|l| l.trim().strip_prefix("ExecStart=").is_some_and(starts_fscd)) {
                    found.push(env.show(&unit.path()));
                }
            }
        }
    }
    found
}

fn autostart_on(desktop: Desktop, env: &Env) -> Result<Plan> {
    let mut plan = Plan::default();
    match desktop {
        Desktop::Gnome | Desktop::Kde | Desktop::Cosmic => {
            plan.clashes = fscd_starters(env, None, true);
            let exec = if env.fscd.contains([' ', '"', '\'', '\\']) {
                format!("\"{}\"", env.fscd.replace('\\', "\\\\").replace('"', "\\\""))
            } else {
                env.fscd.clone()
            };
            plan.changes.push(Change::Write {
                path: xdg_autostart_file(env),
                text: format!(
                    "# Written by `fsc autostart on`; `fsc autostart off` takes it away.\n[Desktop Entry]\n\
                     Type=Application\nName=Custard Fish\nComment=Voice assistant\n\
                     Exec={exec}\nIcon={APP_ID}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
                ),
            });
        }
        Desktop::Hyprland => {
            let main = under(&env.config, "hypr/hyprland.lua");
            if !main.exists() {
                bail!("no Hyprland Lua config at {}: add hl.exec_cmd(\"fscd\") to your startup yourself", env.show(&main));
            }
            plan.clashes = fscd_starters(env, Some(&main), false);
            let file = under(&env.config, "hypr/fsc-autostart.lua");
            plan.changes.push(Change::Write {
                path: file.clone(),
                text: format!(
                    "-- Written by `fsc autostart on`; `fsc autostart off` takes it away.\n\
                     hl.on(\"hyprland.start\", function()\n    hl.exec_cmd(\"{}\")\nend)\n",
                    lua_escape(shell_cmd(&env.fscd, "").trim_end())
                ),
            });
            plan.changes.push(Change::AddLine { path: main, line: hyprland_include(&file), seed: None });
        }
        Desktop::Sway => {
            let file = under(&env.config, "sway/fsc-autostart");
            let (main, seed) = match sway_config(env) {
                Some(main) => (main, None),
                None => (under(&env.config, "sway/config"), Some(sway_default().context("no Sway config found")?)),
            };
            plan.clashes = fscd_starters(env, Some(seed.as_deref().unwrap_or(&main)), false);
            plan.changes.push(Change::Write {
                path: file.clone(),
                text: format!(
                    "# Written by `fsc autostart on`; `fsc autostart off` takes it away.\nexec {}\n",
                    shell_cmd(&env.fscd, "").trim_end()
                ),
            });
            plan.changes.push(Change::AddLine { path: main.clone(), line: sway_include(&file), seed });
            plan.check = Some(Check {
                program: "sway".into(),
                args: vec!["--validate".into(), "--config".into(), main.display().to_string()],
                env: vec![("WLR_BACKENDS", "headless"), ("WLR_LIBINPUT_NO_DEVICES", "1"), ("WLR_RENDERER", "pixman")],
            });
        }
        Desktop::Niri => {
            let main = niri_config(env);
            let seed = if main.exists() {
                None
            } else {
                Some(niri_default(env).context("niri has no config yet: start niri once (it writes one), then run this again")?)
            };
            plan.clashes = fscd_starters(env, Some(seed.as_deref().unwrap_or(&main)), false);
            plan.changes.push(Change::Write {
                path: main.with_file_name("fsc-autostart.kdl"),
                text: format!(
                    "// Written by `fsc autostart on`; `fsc autostart off` takes it away.\nspawn-at-startup {}\n",
                    kdl_string(&env.fscd)
                ),
            });
            plan.changes.push(Change::AddLine { path: main.clone(), line: NIRI_AUTOSTART_INCLUDE.into(), seed });
            plan.check = Some(Check { program: "niri".into(), args: vec!["validate".into(), "-c".into(), main.display().to_string()], env: vec![] });
        }
    }
    plan.done = "fscd starts when you log in.".into();
    Ok(plan)
}

const NIRI_AUTOSTART_INCLUDE: &str = "include \"fsc-autostart.kdl\"";

fn autostart_off(desktop: Desktop, env: &Env) -> Result<Plan> {
    let mut plan = Plan::default();
    match desktop {
        Desktop::Gnome | Desktop::Kde | Desktop::Cosmic => plan.changes.push(Change::Remove { path: xdg_autostart_file(env) }),
        Desktop::Hyprland => {
            let file = under(&env.config, "hypr/fsc-autostart.lua");
            plan.changes.push(Change::RemoveLine { path: under(&env.config, "hypr/hyprland.lua"), line: hyprland_include(&file) });
            plan.changes.push(Change::Remove { path: file });
        }
        Desktop::Sway => {
            let file = under(&env.config, "sway/fsc-autostart");
            plan.changes.extend(sway_line_out(env, &sway_include(&file)));
            plan.changes.push(Change::Remove { path: file });
        }
        Desktop::Niri => {
            let main = niri_config(env);
            plan.changes.push(Change::Remove { path: main.with_file_name("fsc-autostart.kdl") });
            plan.changes.push(Change::RemoveLine { path: main.clone(), line: NIRI_AUTOSTART_INCLUDE.into() });
            if let Some(original) = niri_default(env) {
                plan.changes.push(Change::RemoveCopy { path: main, original });
            }
        }
    }
    let main = match desktop {
        Desktop::Gnome | Desktop::Kde | Desktop::Cosmic => None,
        Desktop::Hyprland => Some(under(&env.config, "hypr/hyprland.lua")),
        Desktop::Sway => sway_config(env),
        Desktop::Niri => Some(niri_config(env)),
    };
    for place in fscd_starters(env, main.as_deref(), main.is_none()) {
        plan.notes.push(format!("fscd also starts from {place}. That isn't from `fsc autostart`: take it out yourself to stop it."));
    }
    Ok(only_whats_there(plan))
}

/// The entries of a RON map or list (`{ a: b, c: d }`, `[ x, y ]`), split at
/// its top-level commas. `None` if `text` isn't one.
fn ron_entries(text: &str, open: char, close: char) -> Option<Vec<String>> {
    let text = strip_ron_comments(text);
    let body = text.trim();
    if body.is_empty() {
        return Some(Vec::new());
    }
    let body = body.strip_prefix(open)?.strip_suffix(close)?;
    let mut entries = Vec::new();
    let mut depth = 0i32;
    let mut current = String::new();
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                current.push(c);
                while let Some(d) = chars.next() {
                    current.push(d);
                    if d == '\\' {
                        current.extend(chars.next());
                    } else if d == '"' {
                        break;
                    }
                }
                continue;
            }
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                if !current.trim().is_empty() {
                    entries.push(current.trim().to_string());
                }
                current.clear();
                continue;
            }
            _ => {}
        }
        if depth < 0 {
            return None;
        }
        current.push(c);
    }
    if depth != 0 {
        return None;
    }
    if !current.trim().is_empty() {
        entries.push(current.trim().to_string());
    }
    Some(entries)
}

/// `text` without `// ...` comments (outside strings).
fn strip_ron_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_string = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if c == '\\' {
                out.extend(chars.next());
            } else if c == '"' {
                in_string = false;
            }
        } else if c == '"' {
            in_string = true;
            out.push(c);
        } else if c == '/' && chars.peek() == Some(&'/') {
            for d in chars.by_ref() {
                if d == '\n' {
                    out.push('\n');
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn ron_join(entries: &[String], open: char, close: char) -> String {
    if entries.is_empty() {
        return format!("{open}{close}\n");
    }
    let body: Vec<String> = entries.iter().map(|e| format!("    {e},\n")).collect();
    format!("{open}\n{}{close}\n", body.concat())
}

#[cfg(test)]
mod tests;
