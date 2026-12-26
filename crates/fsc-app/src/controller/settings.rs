//! FSC's own settings window (`crate::settings` says what's in it): opening
//! it, and making the changes chosen in it. Most count at once; the few that
//! don't are what its Restart is for.

use super::*;
use crate::settings::{self, Acts, Change, Value, View};
use crate::tray_menu::Mics;
use fsc_core::config::ScreenTool;

/// The window, while it's open.
pub(super) struct Open {
    /// The settings file, as last read.
    file: Config,
    acts: Acts,
    /// `[voice] ignore_quieter_by` when it was last on: what its switch goes
    /// back to.
    distant: f32,
    /// The file has been opened in an editor from here,
    in_editor: bool,
    /// and was changed there, which waits for a restart.
    edited: bool,
}

impl Open {
    fn take(&mut self, file: Config) {
        if file.voice.ignore_quieter_by > 0.0 {
            self.distant = file.voice.ignore_quieter_by;
        }
        self.file = file;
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
        let file = match Config::load() {
            Ok(file) => file,
            // Broken, it can't be changed from here: show it.
            Err(e) => {
                eprintln!("fsc: {e:#}");
                return self.open_settings_file();
            }
        };
        let distant = Config::default().voice.ignore_quieter_by;
        let open = self.settings.get_or_insert_with(|| Open {
            file: Config::default(),
            acts: Acts::default(),
            distant,
            in_editor: false,
            edited: false,
        });
        open.take(file);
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
        let Some(open) = &self.settings else { return };
        let was = format!("{:?}", open.file);
        self.reread_settings();
        if let Some(open) = self.settings.as_mut().filter(|o| o.in_editor && format!("{:?}", o.file) != was) {
            (open.in_editor, open.edited) = (false, true);
            self.push_settings();
        }
    }

    /// Show what the file says now.
    pub(super) fn reread_settings(&mut self) {
        if self.settings.is_none() {
            return;
        }
        match Config::load() {
            Ok(file) => {
                self.go_by(&file);
                if let Some(open) = &mut self.settings {
                    open.take(file);
                }
            }
            Err(e) => eprintln!("fsc: {e:#}; keeping the settings as they were"),
        }
        self.push_settings();
    }

    /// What the window shows (JSON; `None` while it's closed).
    pub fn settings_json(&mut self, mics: &Mics) -> Option<String> {
        let menu = self.menu_state();
        let open = self.settings.as_mut()?;
        let view = View { menu: &menu, muted: self.st.muted, mics, file: &open.file, volume: self.cfg.voice.volume, distant: open.distant };
        let pages = settings::pages(&view);
        Some(open.acts.json(pages, open.edited || settings::needs_restart(&self.cfg, &open.file)))
    }

    /// A control was used: its number, and what was typed in it. What went
    /// wrong, to show at its row ("": nothing).
    pub fn settings_act(&mut self, act: i32, text: &str) -> String {
        let Some(change) = self.settings.as_ref().and_then(|o| o.acts.get(act)) else { return String::new() };
        let done = match change {
            Change::Do(cmd) => told(self.command(cmd)),
            Change::OpenFile => {
                if let Some(open) = &mut self.settings {
                    open.in_editor = true;
                }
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
        self.reread_settings();
        self.push_tray();
        done.err().unwrap_or_default()
    }

    fn set_key(&mut self, which: &'static str, typed: &str) -> Result<(), String> {
        let now = self.settings.as_ref().map(|o| o.file.keys.clone()).unwrap_or_default();
        let spec = settings::check_key(which, typed, &now)?;
        Config::save_value("keys", which, spec).map_err(|e| format!("{e:#}"))
    }

    /// Go by the settings file from now on, as far as that can be done while
    /// running. (What the tray also has, it has seen to itself.)
    pub(super) fn go_by(&mut self, file: &Config) {
        let (voice, new) = (&mut self.cfg.voice, &file.voice);
        voice.conversation = new.conversation;
        voice.keep_listening = new.keep_listening;
        if (voice.only_my_voice, voice.ignore_quieter_by, voice.interrupt) != (new.only_my_voice, new.ignore_quieter_by, new.interrupt) {
            voice.only_my_voice = new.only_my_voice;
            voice.ignore_quieter_by = new.ignore_quieter_by;
            voice.interrupt = new.interrupt;
            self.audio.set_who(voice);
        }
        if voice.volume != new.volume {
            voice.volume = new.volume;
            self.audio.set_volume(new.volume);
            self.say_sample();
        }
        if self.cfg.history.save != file.history.save {
            // From here on: what's saved stays as it is, and the turn under
            // way isn't added to it, nor to the next.
            self.st.saved = None;
            self.st.unrecorded = self.st.current.is_some();
        }
        self.cfg.history = file.history.clone();
        self.cfg.context.window = file.context.window;
        // Turned off, the agent still has its tool until a restart, and is
        // refused; started without it, it can't be given it before one.
        if self.cfg.context.screen_tool != ScreenTool::Off {
            self.cfg.context.screen_tool = file.context.screen_tool;
        }
        self.cfg.ui.notify_when_hidden = file.ui.notify_when_hidden;
        self.cfg.ui.tray_icon = file.ui.tray_icon;
    }
}

fn told(r: Reply) -> Result<(), String> {
    r.error.or(r.unsaved).map_or(Ok(()), Err)
}

fn settings_failed(e: &str) {
    let path = Config::path().map(|p| p.display().to_string()).unwrap_or_default();
    notify(&fill("Couldn't open the settings ({e}). They are in {path}", &[("e", e), ("path", &path)]));
}
