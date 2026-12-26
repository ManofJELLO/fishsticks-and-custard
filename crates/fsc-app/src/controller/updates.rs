//! Windows: finding and installing a newer version (`fsc_core::update`),
//! driven from the tray's update item and `fsc update`. Elsewhere a package
//! manager updates FSC, and none of this runs.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use fsc_core::ipc::Reply;
use fsc_core::ui_text::{fill, tr};
use fsc_core::update::{self, Install, Release};

use super::{Controller, Timer};
use crate::AppEvent;
use crate::platform::notify;
use crate::tray_menu::UpdateShown;

/// The first look, once fscd has settled after starting.
const FIRST_CHECK: Duration = Duration::from_secs(20);
/// Then once a day.
const EVERY: Duration = Duration::from_secs(24 * 60 * 60);

const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// News from the threads doing the network and file work.
#[derive(Debug)]
pub enum UpdateEvent {
    /// The newest release with a Windows zip, if it could be found.
    Checked(Result<Option<Release>, String>),
    /// Downloading it: percent.
    Progress(u32),
    /// Downloaded, checked and unpacked into `new`, for the app in `app`.
    Ready { new: PathBuf, app: PathBuf },
    Failed(String),
}

/// Where looking for and installing updates has got to.
#[derive(Default)]
pub(super) struct Updates {
    pub shown: UpdateShown,
    /// The newer release found, to install.
    release: Option<Release>,
    /// Install what the check running now finds (`fsc update` asked).
    install_when_found: bool,
    /// What was shown before the check running now.
    shown_before: UpdateShown,
}

impl Updates {
    fn busy(&self) -> bool {
        matches!(self.shown, UpdateShown::Checking | UpdateShown::Downloading(..) | UpdateShown::Installing(_))
    }
}

impl Controller {
    /// At start (Windows): clear what an earlier update left, and look for
    /// a newer version soon unless `[updates] check` is off.
    pub(super) fn start_updates(&mut self) {
        if !cfg!(windows) || cfg!(test) {
            return;
        }
        if let Ok(Install::Folder(dir)) = update::install() {
            update::cleanup(&dir);
            #[cfg(windows)]
            if update::note_version(&dir, env!("CARGO_PKG_VERSION")) {
                eprintln!("fsc: Windows' list of apps now says {}", env!("CARGO_PKG_VERSION"));
            }
        }
        if self.cfg.updates.check {
            self.timer(FIRST_CHECK, Timer::UpdateCheck);
        }
    }

    /// The daily look.
    pub(super) fn update_timer(&mut self) {
        if !self.st.updates.busy() {
            self.check_updates();
        }
        self.timer(EVERY, Timer::UpdateCheck);
    }

    /// `fsc update` and the tray's update item: look, and with `install`
    /// install what's found.
    pub(super) fn update_command(&mut self, install: bool) -> Reply {
        if !cfg!(windows) {
            return Reply::err("your package manager updates FSC here (pacman, Nix or Homebrew)");
        }
        let u = &mut self.st.updates;
        match u.shown.clone() {
            UpdateShown::Downloading(v, _) | UpdateShown::Installing(v) => Reply::state(format!("already updating to {v}")),
            UpdateShown::Checking => {
                u.install_when_found |= install;
                Reply::state("looking for a newer version")
            }
            UpdateShown::Scoop(v) => match update::install() {
                Ok(Install::Scoop(app)) => Reply::err(format!("{v} is out; Scoop installed FSC, so run `scoop update {app}`")),
                _ => Reply::err(format!("{v} is out; Scoop installed FSC, so run `scoop update`")),
            },
            UpdateShown::Available(_) if install => self.install_update(),
            _ => {
                u.install_when_found = install;
                self.check_updates();
                Reply::state(if install {
                    "looking for a newer version; if there is one, it's installed and fscd starts again"
                } else {
                    "looking for a newer version (the tray menu says what's found)"
                })
            }
        }
    }

    fn check_updates(&mut self) {
        let u = &mut self.st.updates;
        u.shown_before = std::mem::replace(&mut u.shown, UpdateShown::Checking);
        self.push_tray();
        let tx = self.events.clone();
        std::thread::spawn(move || {
            let r = update::latest().map_err(|e| format!("{e:#}"));
            let _ = tx.send_blocking(AppEvent::Update(UpdateEvent::Checked(r)));
        });
    }

    /// Download, check and unpack the release found; `update_event` takes
    /// it from there.
    fn install_update(&mut self) -> Reply {
        let Some(rel) = self.st.updates.release.clone() else { return Reply::err("no newer version has been found") };
        let app = match update::install() {
            Ok(Install::Folder(dir)) => dir,
            Ok(Install::Scoop(app)) => {
                return Reply::err(format!("Scoop installed FSC, so run `scoop update {app}`"));
            }
            Err(e) => return Reply::err(format!("{e:#}")),
        };
        if !update::writable(&app) {
            let folder = app.display().to_string();
            notify(&fill(
                "Can't update: {folder} can't be written to. Move the CustardFish folder somewhere of yours \
                 (not Program Files) and try again.",
                &[("folder", &folder)],
            ));
            return Reply::err(format!(
                "can't update: {folder} can't be written to. Move the CustardFish folder somewhere of yours \
                 (not Program Files) and try again."
            ));
        }
        let Some(staging) = update::staging_dir() else { return Reply::err("there's no folder to download the update into") };
        eprintln!("fsc: updating to {} from {}", rel.version, rel.url);
        self.st.updates.shown = UpdateShown::Downloading(rel.version.clone(), 0);
        self.flash_meta_for(tr("DOWNLOADING UPDATE…"), Duration::from_secs(60));
        self.push_tray();
        let tx = self.events.clone();
        let reply = format!("updating to {}: fscd starts again when it's done", rel.version);
        std::thread::spawn(move || {
            let mut last = 0;
            let result = update::fetch(&rel, &staging, |done, total| {
                let pct = (done * 100 / total.max(1)).min(99) as u32;
                if pct >= last + 5 {
                    last = pct;
                    let _ = tx.send_blocking(AppEvent::Update(UpdateEvent::Progress(pct)));
                }
            })
            .and_then(|zip| update::unpack(&zip, &staging.join(&rel.version)));
            let ev = match result {
                Ok(new) => UpdateEvent::Ready { new, app },
                Err(e) => UpdateEvent::Failed(format!("{e:#}")),
            };
            let _ = tx.send_blocking(AppEvent::Update(ev));
        });
        Reply::state(reply)
    }

    pub(super) fn update_event(&mut self, ev: UpdateEvent) {
        match ev {
            UpdateEvent::Checked(r) => {
                let install = std::mem::take(&mut self.st.updates.install_when_found);
                match r {
                    Ok(Some(rel)) if update::newer(CURRENT, &rel.version) => {
                        eprintln!("fsc: {} is out (this is {CURRENT})", rel.version);
                        let scoop = matches!(update::install(), Ok(Install::Scoop(_)));
                        let u = &mut self.st.updates;
                        u.shown = if scoop { UpdateShown::Scoop(rel.version.clone()) } else { UpdateShown::Available(rel.version.clone()) };
                        u.release = Some(rel);
                        if install && !scoop {
                            let r = self.install_update();
                            if !r.ok {
                                eprintln!("fsc: {}", r.error.unwrap_or_default());
                            }
                        }
                    }
                    // The newest release has no Windows zip yet: one found
                    // before is still worth installing.
                    Ok(None) if matches!(self.st.updates.shown_before, UpdateShown::Available(_) | UpdateShown::Scoop(_)) => {
                        self.st.updates.shown = self.st.updates.shown_before.clone();
                    }
                    Ok(_) => self.st.updates.shown = UpdateShown::Current,
                    Err(e) => {
                        eprintln!("fsc: couldn't look for updates: {e}");
                        self.st.updates.shown = UpdateShown::Failed;
                    }
                }
            }
            UpdateEvent::Progress(pct) => {
                if let UpdateShown::Downloading(_, p) = &mut self.st.updates.shown {
                    *p = pct;
                    self.flash_meta_for(&fill("DOWNLOADING UPDATE · {pct}%", &[("pct", &pct.to_string())]), Duration::from_secs(60));
                }
            }
            UpdateEvent::Ready { new, app } => {
                let version = self.st.updates.release.as_ref().map(|r| r.version.clone()).unwrap_or_default();
                // The new version's own fsc.exe does the swap once fscd has gone.
                let mut cmd = std::process::Command::new(new.join("fsc.exe"));
                cmd.arg("apply-update").arg("--from").arg(&new).arg("--to").arg(&app);
                cmd.arg("--pid").arg(std::process::id().to_string()).current_dir(&new);
                // Not fscd's log pipe: nobody reads it once fscd has quit.
                cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
                fsc_core::spawn::no_window(&mut cmd);
                match cmd.spawn() {
                    Ok(_) => {
                        eprintln!("fsc: installing {version}: quitting so it can (see update.log)");
                        self.st.updates.shown = UpdateShown::Installing(version);
                        self.flash_meta_for(tr("UPDATING · RESTARTING"), Duration::from_secs(60));
                        self.push_tray();
                        self.st.restarting = false; // apply-update starts the new one
                        self.quit();
                        return;
                    }
                    Err(e) => self.update_failed(format!("couldn't start the new fsc.exe: {e}")),
                }
            }
            UpdateEvent::Failed(e) => self.update_failed(e),
        }
        self.push_tray();
    }

    /// Installing didn't work: say so, and offer it again.
    fn update_failed(&mut self, e: String) {
        let u = &mut self.st.updates;
        let version = u.release.as_ref().map(|r| r.version.clone()).unwrap_or_default();
        eprintln!("fsc: couldn't update to {version}: {e}");
        u.shown = if version.is_empty() { UpdateShown::Failed } else { UpdateShown::Available(version.clone()) };
        self.flash_meta_for(tr("UPDATE FAILED"), Duration::from_secs(8));
        notify(&fill("Couldn't update to {version}: {e}", &[("version", &version), ("e", &e)]));
    }
}
