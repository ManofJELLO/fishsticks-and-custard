//! FSC's own settings window (`crate::settings` says what's in it): opening
//! it, and making the changes chosen in it. Most count at once; the few that
//! don't are what its Restart is for.

use super::*;
use crate::settings::{self, Acts, Change, Value, View};
use crate::tray_menu::Mics;
use fsc_core::config::ScreenTool;

/// The window, while it's open.
#[derive(Default)]
pub(super) struct Open {
    acts: Acts,
}

/// The settings file.
pub(super) struct File {
    /// As last read.
    read: Config,
    /// `[voice] ignore_quieter_by` when it was last on: what its switch goes
    /// back to.
    distant: f32,
    /// It was opened in an editor from the window,
    in_editor: bool,
    /// and was changed there, which waits for a restart.
    edited: bool,
}

impl File {
    pub(super) fn new(read: &Config) -> Self {
        let usual = Config::default().voice.ignore_quieter_by;
        let distant = Some(read.voice.ignore_quieter_by).filter(|&d| d > 0.0).unwrap_or(usual);
        Self { read: read.clone(), distant, in_editor: false, edited: false }
    }

    pub(super) fn opened(&mut self) {
        self.in_editor = true;
    }
}

impl Controller {
    /// The tray's Settings…: HyprCustard (whose FSC page covers everything)
    /// when it's installed, else FSC's own window. `own`: that one anyway.
    pub(super) fn open_settings(&mut self, own: bool) -> Reply {
        if !own && fsc_core::config::find_program("hyprcustard").is_some() {
            return match crate::platform::spawn_detached("hyprcustard", &[]) {
                Ok(()) => Reply::state("opened HyprCustard"),
                Err(e) => {
                    settings_failed(&e.to_string());
                    Reply::err(format!("could not run hyprcustard: {e}"))
                }
            };
        }
        // Broken, it can't be changed from here: show it.
        if let Err(e) = self.read_settings(false) {
            eprintln!("fsc: {e:#}");
            return self.open_settings_file();
        }
        self.settings.get_or_insert_default();
        self.effects.push(Effect::Settings { show: true });
        Reply::state("opened the settings")
    }

    pub fn settings_closed(&mut self) {
        self.settings = None;
    }

    /// config.toml in the desktop's editor, made first if there's none.
    pub fn open_settings_file(&self) -> Reply {
        let path = match Config::ensure_file() {
            Ok(path) => path,
            Err(e) => return Reply::err(format!("no config file: {e:#}")),
        };
        let (prog, args) = crate::platform::text_opener(&path);
        match crate::platform::spawn_detached(prog, &args) {
            Ok(()) => Reply::state(format!("opened {}", path.display())),
            Err(e) => {
                settings_failed(&e.to_string());
                Reply::err(format!("could not run {prog}: {e}"))
            }
        }
    }

    /// The window has the keyboard again: the file may have been changed
    /// meanwhile, in an editor or by another program.
    pub fn settings_seen(&mut self) {
        self.before_saving();
        self.push_settings();
    }

    /// About to change the file from here: see first what else has changed
    /// it, to tell the two apart.
    pub(super) fn before_saving(&mut self) {
        if self.settings.is_some()
            && let Err(e) = self.read_settings(false)
        {
            eprintln!("fsc: {e:#}; keeping the settings as they were");
        }
    }

    /// The file has been changed from here.
    pub(super) fn saved_settings(&mut self) {
        if self.settings.is_some()
            && let Err(e) = self.read_settings(true)
        {
            eprintln!("fsc: {e:#}; keeping the settings as they were");
        }
        self.push_settings();
    }

    /// Read the file, and go by what has changed in it. `ours`: that was
    /// done from here.
    fn read_settings(&mut self, ours: bool) -> anyhow::Result<()> {
        self.take_file(Config::load()?, ours);
        Ok(())
    }

    pub(super) fn take_file(&mut self, new: Config, ours: bool) {
        if new.voice.ignore_quieter_by > 0.0 {
            self.file.distant = new.voice.ignore_quieter_by;
        }
        let was = std::mem::replace(&mut self.file.read, new.clone());
        self.file.edited |= !ours && self.file.in_editor && format!("{was:?}") != format!("{new:?}");
        self.go_by(&was, &new);
    }

    /// What the window shows (JSON; `None` while it's closed).
    pub fn settings_json(&mut self, mics: &Mics) -> Option<String> {
        let menu = self.menu_state();
        let open = self.settings.as_mut()?;
        let view = View { menu: &menu, muted: self.st.muted, mics, file: &self.file.read, volume: self.cfg.voice.volume, distant: self.file.distant };
        let pages = settings::pages(&view);
        Some(open.acts.json(pages, self.file.edited || settings::needs_restart(&self.cfg, &self.file.read)))
    }

    /// A control was used: its number, and what was typed in it. What went
    /// wrong, to show at its row ("": nothing).
    pub fn settings_act(&mut self, act: i32, text: &str) -> String {
        let Some(change) = self.settings.as_ref().and_then(|o| o.acts.get(act)) else { return String::new() };
        self.before_saving();
        let loudness = matches!(change, Change::Save("voice", "volume", _));
        let done = match change {
            Change::Do(cmd) => told(self.command(cmd)),
            Change::OpenFile => {
                self.file.opened();
                told(self.open_settings_file())
            }
            Change::WakePhrase => told(self.set_wake_phrase(text)),
            Change::Key(which) => self.set_key(which, text),
            Change::Save(table, key, value) => {
                let saved = match value {
                    Value::On(v) => Config::save_value(table, key, v),
                    Value::Number(v) => Config::save_value(table, key, v),
                    Value::Decimal(v) => Config::save_value(table, key, v),
                    Value::Word(v) => Config::save_value(table, key, v),
                };
                saved.map_err(|e| format!("{e:#}"))
            }
        };
        self.saved_settings();
        if loudness && done.is_ok() {
            self.say_sample();
        }
        self.push_tray();
        done.err().unwrap_or_default()
    }

    fn set_key(&mut self, which: &'static str, typed: &str) -> Result<(), String> {
        let spec = settings::check_key(which, typed, &self.file.read.keys)?;
        Config::save_value("keys", which, spec).map_err(|e| format!("{e:#}"))
    }

    /// Go by what has changed in the settings file, as far as that can be
    /// done while running. (What the tray also has, it has seen to itself.)
    /// What hasn't changed there is left: it may be in use without having
    /// been saved.
    fn go_by(&mut self, was: &Config, new: &Config) {
        let mut who = false;
        macro_rules! take {
            ($($at:ident).+) => {{
                let changed = was.$($at).+ != new.$($at).+ && self.cfg.$($at).+ != new.$($at).+;
                if changed {
                    self.cfg.$($at).+ = new.$($at).+.clone();
                }
                changed
            }};
        }
        take!(voice.conversation);
        take!(voice.keep_listening);
        who |= take!(voice.only_my_voice);
        who |= take!(voice.ignore_quieter_by);
        who |= take!(voice.interrupt);
        if who {
            self.audio.set_who(&self.cfg.voice);
        }
        if take!(voice.volume) {
            self.audio.set_volume(new.voice.volume);
        }
        if take!(history.save) {
            // From here on: what's saved stays as it is, and the turn under
            // way isn't added to it, nor to the next.
            self.st.saved = None;
            self.st.unrecorded = self.st.current.is_some();
        }
        take!(history.keep);
        take!(history.local);
        take!(context.window);
        // Turned off, the agent still has its tool until a restart, and is
        // refused; started without it, it can't be given it before one.
        if self.cfg.context.screen_tool != ScreenTool::Off {
            take!(context.screen_tool);
        }
        take!(ui.notify_when_hidden);
        take!(ui.tray_icon);
    }
}

fn told(r: Reply) -> Result<(), String> {
    r.error.or(r.unsaved).map_or(Ok(()), Err)
}

fn settings_failed(e: &str) {
    let path = Config::path().map(|p| p.display().to_string()).unwrap_or_default();
    notify(&fill("Couldn't open the settings ({e}). They are in {path}", &[("e", e), ("path", &path)]));
}
