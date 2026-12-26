use clap::{Parser, Subcommand, ValueEnum};
use fsc_core::ipc::{self, Command};
use std::process::ExitCode;

mod fetch;
mod mcp;
mod report;
mod setup_keys;

/// Control the Custard Fish assistant daemon (fscd).
#[derive(Parser)]
#[command(name = "fsc", version)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show the popup if hidden, hide it if shown
    Toggle,
    /// Show the popup
    Show,
    /// Hide the popup
    Hide,
    /// Show the popup with the text field focused
    Type,
    /// Start voice input now, skipping the wake word
    Listen,
    /// Stop listening, or interrupt the current reply
    Stop,
    /// Push-to-talk key released: finish recording (never interrupts a reply)
    Release,
    /// Type what you say into the app you're in: run it again (or `fsc
    /// release` after holding a key) to finish
    Dictate,
    /// Read the text selected in any app aloud, or stop reading it
    Read,
    /// Send a prompt
    Ask {
        #[arg(required = true, num_args = 1.., trailing_var_arg = true, allow_hyphen_values = true)]
        text: Vec<String>,
    },
    /// Allow what the assistant is asking permission for
    Allow {
        /// Also allow it from now on
        #[arg(long)]
        always: bool,
    },
    /// Refuse what the assistant is asking permission for
    Deny,
    /// Start a fresh conversation
    New,
    /// Mute or unmute the wake word
    Mute {
        #[arg(value_enum, default_value_t = MuteMode::Toggle)]
        mode: MuteMode,
    },
    /// Show what you're saying as you say it, in the popup's text field
    /// (downloads a small model: English, German, Spanish, Chinese, Vietnamese)
    #[command(name = "live-text")]
    LiveText {
        #[arg(value_enum, default_value_t = MuteMode::Toggle)]
        mode: MuteMode,
    },
    /// Show the wake phrase, or change it (saved in config.toml)
    Wake {
        /// The new phrase, e.g. `fsc wake hey computer`
        phrase: Vec<String>,
    },
    /// Print the current state
    Status,
    /// Show what the assistant remembers between sessions
    Memory,
    /// Delete everything the assistant remembers and start a fresh session
    Forget,
    /// Show which agent answers, or switch to another (saved in config.toml)
    Agent {
        /// claude, codex, antigravity, opencode or acp
        backend: Option<String>,
    },
    /// List the agent's models, or switch to one (saved in config.toml)
    Model {
        /// An id from the list
        id: Option<String>,
    },
    /// List the agent's modes (how much it asks first), or switch to one
    Mode {
        /// An id from the list
        id: Option<String>,
    },
    /// List the microphones, or listen with another (saved in config.toml)
    Mic {
        /// A name from the list, or part of it; `default` for the system's
        #[arg(num_args = 0..)]
        name: Vec<String>,
    },
    /// Teach FSC your voice, so only you wake it and go on with a conversation
    /// (`learn`: read aloud for about 20 seconds), or forget it; with
    /// nothing, say whether it knows it
    MyVoice {
        #[arg(value_enum)]
        action: Option<MyVoiceArg>,
    },
    /// Say when replies are read aloud, or change it (saved in config.toml)
    Speak {
        #[arg(value_enum)]
        mode: Option<SpeakArg>,
    },
    /// Linux: say where the popup's colours come from, or change it (saved in config.toml)
    Palette {
        #[arg(value_enum)]
        source: Option<PaletteArg>,
    },
    /// Say how the popup is drawn, or change it (saved in config.toml)
    Style {
        #[arg(value_enum)]
        name: Option<StyleArg>,
    },
    /// Say where the popup sits, or move it (saved in config.toml; macOS, Windows, and surface = "layer" on Linux)
    Position {
        #[arg(value_enum)]
        anchor: Option<PositionArg>,
    },
    /// Open the settings (HyprCustard if installed, else the app's own window)
    Settings {
        /// The app's own window, even with HyprCustard installed
        #[arg(long)]
        own: bool,
    },
    /// List the languages, or speak and listen in another (saved in config.toml)
    Language {
        /// A code from the list (de, fr, ...); `default` follows your desktop's
        code: Option<String>,
    },
    /// List the language's voices, or speak with another (downloaded if need be; saved)
    Voice {
        /// A name from the list (de_DE-thorsten-medium); `default` for the language's usual one
        name: Option<String>,
    },
    /// Say how fast it talks, or change it (saved in config.toml)
    Speed {
        /// In percent, 50 to 200: 100 is the voice's own speed
        percent: Option<u32>,
    },
    /// Quit the daemon and start it again (changes to config.toml need that)
    Restart,
    /// Quit the daemon
    Quit,
    /// Bind the keys in [keys] (type, hold to talk) in this desktop's shortcuts:
    /// Hyprland, GNOME, KDE Plasma, COSMIC, Sway or niri. Shows the changes
    /// and asks first.
    SetupKeys {
        /// The desktop, if it can't be told: hyprland, gnome, kde, cosmic, sway or niri
        #[arg(long)]
        desktop: Option<String>,
        /// Take the keys back out
        #[arg(long)]
        remove: bool,
        /// Don't ask before changing anything
        #[arg(long, short)]
        yes: bool,
        /// Bind them even where the desktop already uses those keys
        #[arg(long)]
        force: bool,
    },
    /// Pick a part of the screen (drag a box, or click a window), then ask
    /// about it: the popup opens with it attached to your next question
    Look,
    /// Run the screen tool the assistant gives its agent (an MCP server on
    /// stdin/stdout; the agent starts it)
    #[command(hide = true)]
    Mcp,
    /// Saved conversations ([history] save): list them, newest first, or
    /// print one by its number in that list.
    History {
        /// Which to print (1 is the newest).
        number: Option<usize>,
        /// Print the folder they're kept in.
        #[arg(long)]
        path: bool,
        /// Show them in the popup instead (with a number: that one).
        #[arg(long)]
        open: bool,
    },
    /// Show the assistant's log, fscd.log, in the file manager (the run
    /// before is fscd.log.old, beside it), and print where it is
    Log {
        /// Only print where it is
        #[arg(long)]
        path: bool,
    },
    /// Time how well this computer hears and speaks (it speaks out loud for
    /// half a minute), and save that in a file. Quit the assistant first
    Report,
    /// Find out again which speech models this PC is fast enough for, and use
    /// those (it does so by itself when first started)
    Analyze,
    /// Start fscd when you log in (on), or stop doing that (off), the way
    /// this desktop does it. Shows the changes and asks first.
    Autostart {
        #[arg(value_enum)]
        state: OnOff,
        /// The desktop, if it can't be told: hyprland, gnome, kde, cosmic, sway or niri
        #[arg(long)]
        desktop: Option<String>,
        /// Don't ask before changing anything
        #[arg(long, short)]
        yes: bool,
    },
    /// Windows: install the newest version (fscd downloads it, quits and
    /// starts again). Elsewhere your package manager updates FSC.
    Update {
        /// Only say whether there's a newer version
        #[arg(long)]
        check: bool,
    },
    /// The last step of an update, run from the new version's folder by
    /// fscd as it quits: wait for it to exit, copy the new files into the
    /// app's folder, and start the new fscd.
    #[command(hide = true)]
    ApplyUpdate {
        #[arg(long)]
        from: std::path::PathBuf,
        #[arg(long)]
        to: std::path::PathBuf,
        /// fscd's process id.
        #[arg(long)]
        pid: u32,
    },
    /// For the Windows installer, with fscd not running: use this agent from
    /// now on. After `--`, the command of an agent of your own (acp).
    #[command(hide = true)]
    SetAgent {
        agent: String,
        #[arg(last = true)]
        command: Vec<String>,
    },
    /// Download any missing speech models (whisper, silero VAD, piper voice)
    FetchModels {
        /// Print the default models' URLs instead (for the release check)
        #[arg(long, hide = true)]
        urls: bool,
        /// Write how far it is to this file, for the Windows installer (see
        /// fetch.rs)
        #[arg(long, hide = true)]
        progress: Option<std::path::PathBuf>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum MyVoiceArg {
    /// Read aloud for about 20 seconds, so FSC knows your voice
    Learn,
    /// Forget your voice: anyone's goes again
    Forget,
}

#[derive(Clone, Copy, ValueEnum)]
enum SpeakArg {
    /// Replies to spoken prompts (typed ones stay silent)
    Voice,
    Always,
    Never,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum PaletteArg {
    /// Your Qt theme's colours (qt6ct, KDE)
    Qt,
    /// Your GTK theme's colours, with your gtk.css
    Gtk,
    /// The app's own black and white
    App,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum StyleArg {
    /// Hairline pills on a translucent panel
    Original,
    /// Raised and pressed-in shapes with soft shadows
    Neumorphic,
    /// Thick black outlines over hard shadows
    Neubrutalism,
    /// Frosted sheets over the blurred desktop
    Acrylic,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum PositionArg {
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum OnOff {
    On,
    Off,
}

#[derive(Clone, Copy, ValueEnum)]
enum MuteMode {
    On,
    Off,
    Toggle,
}

fn main() -> ExitCode {
    let cmd = match Cli::parse().cmd {
        Cmd::FetchModels { urls: true, .. } => return fetch::print_default_urls(),
        Cmd::FetchModels { urls: false, progress } => return fetch::run(progress),
        Cmd::SetupKeys { desktop, remove, yes, force } => {
            return setup_keys::run(setup_keys::Args { what: setup_keys::What::Keys, desktop, remove, yes, force });
        }
        Cmd::History { number, open: true, .. } => Command::Past { number },
        Cmd::History { number, path, open: false } => return history(number, path),
        Cmd::Log { path } => return log(path),
        Cmd::Report => return report::run(),
        Cmd::Look => Command::Look,
        Cmd::Analyze => Command::Analyze,
        Cmd::Restart => Command::Restart,
        Cmd::Speed { percent } => Command::Speed { percent },
        Cmd::Mcp => return mcp::run(),
        Cmd::Update { check: true } => return check_update(),
        Cmd::Update { check: false } => Command::Update { install: true },
        Cmd::ApplyUpdate { from, to, pid } => return apply_update(&from, &to, pid),
        Cmd::SetAgent { agent, command } => return set_agent(&agent, &command),
        Cmd::Autostart { state, desktop, yes } => {
            let remove = state == OnOff::Off;
            return setup_keys::run(setup_keys::Args { what: setup_keys::What::Autostart, desktop, remove, yes, force: false });
        }
        Cmd::Toggle => Command::Toggle,
        Cmd::Show => Command::Show,
        Cmd::Hide => Command::Hide,
        Cmd::Type => Command::Type,
        Cmd::Listen => Command::Listen,
        Cmd::Stop => Command::Stop,
        Cmd::Release => Command::Release,
        Cmd::Dictate => Command::Dictate,
        Cmd::Read => Command::Read,
        Cmd::Ask { text } => Command::Ask { text: text.join(" ") },
        Cmd::Allow { always } => Command::Allow { always },
        Cmd::Deny => Command::Deny,
        Cmd::New => Command::New,
        Cmd::Mute { mode } => Command::Mute {
            on: match mode {
                MuteMode::On => Some(true),
                MuteMode::Off => Some(false),
                MuteMode::Toggle => None,
            },
        },
        Cmd::LiveText { mode } => Command::LiveText {
            on: match mode {
                MuteMode::On => Some(true),
                MuteMode::Off => Some(false),
                MuteMode::Toggle => None,
            },
        },
        Cmd::Wake { phrase } => Command::Wake { phrase: (!phrase.is_empty()).then(|| phrase.join(" ")) },
        Cmd::Status => Command::Status,
        Cmd::Memory => Command::Memory,
        Cmd::Forget => Command::Forget,
        Cmd::Agent { backend } => Command::Agent { backend },
        Cmd::Model { id } => Command::Model { value: id },
        Cmd::Mode { id } => Command::Mode { value: id },
        Cmd::Mic { name } => Command::Mic { name: (!name.is_empty()).then(|| name.join(" ")) },
        Cmd::MyVoice { action } => Command::MyVoice {
            action: action.map(|a| match a {
                MyVoiceArg::Learn => "learn",
                MyVoiceArg::Forget => "forget",
            }
            .into()),
        },
        Cmd::Speak { mode } => Command::Speak {
            mode: mode.map(|m| match m {
                SpeakArg::Voice => "voice",
                SpeakArg::Always => "always",
                SpeakArg::Never => "never",
            }
            .into()),
        },
        Cmd::Palette { source } => Command::Palette {
            source: source.map(|s| match s {
                PaletteArg::Qt => "qt",
                PaletteArg::Gtk => "gtk",
                PaletteArg::App => "app",
            }
            .into()),
        },
        Cmd::Style { name } => Command::Style {
            name: name.map(|s| match s {
                StyleArg::Original => "original",
                StyleArg::Neumorphic => "neumorphic",
                StyleArg::Neubrutalism => "neubrutalism",
                StyleArg::Acrylic => "acrylic",
            }
            .into()),
        },
        Cmd::Position { anchor } => Command::Position {
            anchor: anchor.map(|a| a.to_possible_value().expect("no skipped values").get_name().to_string()),
        },
        Cmd::Settings { own } => Command::Settings { own },
        Cmd::Language { code } => Command::Language { code },
        Cmd::Voice { name } => Command::Voice { name },
        Cmd::Quit => Command::Quit,
    };

    match ipc::send(&cmd) {
        Ok(reply) if reply.ok => {
            if let Some(state) = reply.state {
                say(&format!("{state}\n"));
            }
            ExitCode::SUCCESS
        }
        Ok(reply) => {
            eprintln!("fsc: {}", reply.error.unwrap_or_else(|| "failed".into()));
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("fsc: {e:#}");
            ExitCode::FAILURE
        }
    }
}

/// Print, not minding a reader that has seen enough (`fsc history | head`),
/// which would make `println!` panic.
fn say(text: &str) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
}

/// `fsc update --check`: asks GitHub itself, so fscd needn't be running.
fn check_update() -> ExitCode {
    let current = env!("CARGO_PKG_VERSION");
    match fsc_core::update::latest() {
        Ok(Some(rel)) if fsc_core::update::newer(current, &rel.version) => {
            let how = if cfg!(windows) { "`fsc update` (or the tray menu) installs it" } else { "your package manager installs it" };
            println!("{} is out (this is {current}): {how}.", rel.version);
            ExitCode::SUCCESS
        }
        Ok(_) => {
            println!("{current} is the newest version.");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("fsc: {e:#}");
            ExitCode::FAILURE
        }
    }
}

/// `fsc set-agent`: see `Cmd::SetAgent`.
fn set_agent(agent: &str, command: &[String]) -> ExitCode {
    use fsc_core::config::{AgentKind, Config};
    let Some(kind) = AgentKind::from_key(agent) else {
        eprintln!("fsc: no agent {agent}: {}", AgentKind::all_keys());
        return ExitCode::FAILURE;
    };
    let save = || -> anyhow::Result<()> {
        // With every setting and its note in it, if it's new.
        Config::ensure_file()?;
        if let [program, args @ ..] = command {
            Config::save_command(kind, program, args)?;
        }
        Config::save_backend(kind)
    };
    match save() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("fsc: {e:#}");
            ExitCode::FAILURE
        }
    }
}

/// `fsc apply-update`: see `Cmd::ApplyUpdate`. It has no console (fscd
/// starts it without one), so it says how it went in `update.log`, beside
/// fscd's log.
fn apply_update(from: &std::path::Path, to: &std::path::Path, pid: u32) -> ExitCode {
    use std::io::Write;
    let state = fsc_core::paths::state_dir();
    if let Some(d) = &state {
        let _ = std::fs::create_dir_all(d);
    }
    let log_path = state.map(|d| d.join("update.log"));
    let mut log = |line: &str| {
        let stamp = jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H:%M:%S");
        if let Some(mut f) = log_path.as_ref().and_then(|p| std::fs::OpenOptions::new().create(true).append(true).open(p).ok()) {
            let _ = writeln!(f, "{stamp} {line}");
        }
        // Not eprintln!, which panics if stderr has gone: that would stop
        // the update halfway, with no fscd started and no rollback.
        let _ = writeln!(std::io::stderr(), "fsc: {line}");
    };
    log(&format!("updating {} from {}", to.display(), from.display()));
    // A minute: fscd may first save memory (up to 30 s), then gets 10 s
    // more to stop by itself.
    match fsc_core::update::wait_or_end(pid, std::time::Duration::from_secs(60)) {
        fsc_core::update::Gone::Quit => {}
        fsc_core::update::Gone::Ended => log("fscd was still running a minute after it quit; ended it"),
        fsc_core::update::Gone::Stuck => {
            log("fscd didn't quit, and couldn't be ended; the update wasn't installed");
            return ExitCode::FAILURE;
        }
    }
    let result = fsc_core::update::apply(from, to, &mut log);
    if let Err(e) = &result {
        log(&format!("the update wasn't installed: {e:#}"));
    }
    // The new fscd, or the old one again if the update failed.
    let fscd = to.join("fscd.exe");
    match std::process::Command::new(&fscd).current_dir(to).spawn() {
        Ok(_) => log(&format!("started {}", fscd.display())),
        Err(e) => log(&format!("couldn't start {}: {e}", fscd.display())),
    }
    if result.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// `fsc log`: works without fscd, as a log is most wanted after it stopped.
/// Windows hides %LOCALAPPDATA% in Explorer, so the folder is opened for you.
fn log(path_only: bool) -> ExitCode {
    let Some(dir) = fsc_core::paths::state_dir() else {
        eprintln!("fsc: no home folder, so no log");
        return ExitCode::FAILURE;
    };
    let file = dir.join("fscd.log");
    println!("{}", file.display());
    if path_only {
        return ExitCode::SUCCESS;
    }
    if !dir.is_dir() {
        eprintln!("fsc: there's no log yet: fscd hasn't run");
        return ExitCode::FAILURE;
    }
    show_file(&file)
}

/// Open the file's folder in the file manager, with the file picked out
/// where that can be done (just the folder if there's no such file).
fn show_file(file: &std::path::Path) -> ExitCode {
    let dir = file.parent().unwrap_or(file);
    let (prog, args): (&str, Vec<std::ffi::OsString>) = if !file.exists() {
        (if cfg!(windows) { "explorer" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" }, vec![dir.into()])
    } else if cfg!(windows) {
        let mut select = std::ffi::OsString::from("/select,");
        select.push(file);
        ("explorer", vec![select])
    } else if cfg!(target_os = "macos") {
        ("open", vec!["-R".into(), file.into()])
    } else {
        ("xdg-open", vec![dir.into()])
    };
    let mut cmd = std::process::Command::new(prog);
    cmd.args(&args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    // Explorer exits with 1 even when it opened the window, so its exit
    // code says nothing: only a failure to start counts.
    match cmd.spawn() {
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("fsc: could not run {prog}: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `fsc history`: reads the saved files itself, so fscd needn't be running.
fn history(number: Option<usize>, path: bool) -> ExitCode {
    let cfg = match fsc_core::config::Config::load() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("fsc: {e:#}");
            return ExitCode::FAILURE;
        }
    };
    let dir = fsc_core::conversations::dir(&cfg);
    if path {
        println!("{}", dir.display());
        return ExitCode::SUCCESS;
    }
    let all = fsc_core::conversations::list(&dir);
    match number {
        None if all.is_empty() => {
            if cfg.history.save {
                println!("No saved conversations yet (in {}).", dir.display());
            } else {
                println!("Conversations aren't being saved. To save them, set `save = true` in [history] (fsc settings) and restart.");
            }
        }
        None => {
            let wide = all.len().to_string().len();
            for (i, c) in all.iter().enumerate() {
                let when = c.started.get(..16).unwrap_or(&c.started);
                say(&format!("{:>wide$}  {when}  {}  ({})\n", i + 1, c.title, c.computer));
            }
        }
        Some(n) => match n.checked_sub(1).and_then(|i| all.get(i)) {
            Some(c) => match std::fs::read_to_string(&c.path) {
                Ok(text) => say(&text),
                Err(e) => {
                    eprintln!("fsc: reading {}: {e}", c.path.display());
                    return ExitCode::FAILURE;
                }
            },
            None => {
                eprintln!("fsc: there's no conversation {n}; `fsc history` lists {}", all.len());
                return ExitCode::FAILURE;
            }
        },
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A prompt may hold words that look like options.
    #[test]
    fn a_prompt_with_dashes() {
        let ask = |args: &[&str]| match Cli::try_parse_from(args).map(|c| c.cmd) {
            Ok(Cmd::Ask { text }) => Some(text.join(" ")),
            _ => None,
        };
        assert_eq!(ask(&["fsc", "ask", "what", "is", "-5", "plus", "3"]).as_deref(), Some("what is -5 plus 3"));
        assert_eq!(ask(&["fsc", "ask", "-5", "plus", "3"]).as_deref(), Some("-5 plus 3"));
        assert_eq!(ask(&["fsc", "ask", "what", "does", "ls", "--help", "say"]).as_deref(), Some("what does ls --help say"));
        assert_eq!(ask(&["fsc", "ask"]), None);
        assert_eq!(ask(&["fsc", "ask", "--help"]), None);
    }
}
