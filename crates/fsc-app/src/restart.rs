//! Starting fscd again once it has quit (`fsc restart`, the tray's Restart),
//! so it reads its settings file afresh.
//!
//! On Linux fscd turns into the new one (`exec`): the process id stays, so a
//! service manager that started it still has it. A macOS app is opened anew
//! by the system, and on Windows the new fscd is started just before this
//! one ends; there it's told to wait for this one to be gone (`AFTER`).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// The option that gives the process id to wait for before starting.
const AFTER: &str = "--after";
/// Names the Nix package's launcher (nix/fscd-launcher.sh), which has to
/// come first again.
const LAUNCHER: &str = "FSC_LAUNCHER";

/// How fscd was started.
struct Start {
    program: PathBuf,
    env: Vec<(OsString, OsString)>,
}

static START: OnceLock<Start> = OnceLock::new();
/// Start again once everything is closed.
static AGAIN: AtomicBool = AtomicBool::new(false);
/// A signal has told fscd to stop.
static TOLD: AtomicBool = AtomicBool::new(false);

/// Note how fscd was started, while its program is where it was (an update
/// can replace it while fscd runs) and its environment as it was given.
///
/// # Safety
/// It changes the environment: call it before any threads start.
pub unsafe fn note() {
    let launcher = std::env::var_os(LAUNCHER).filter(|l| !l.is_empty());
    // SAFETY: the caller's promise.
    unsafe { std::env::remove_var(LAUNCHER) };
    let program = launcher.map(PathBuf::from).or_else(|| std::env::current_exe().ok());
    let Some(program) = program.and_then(|p| std::path::absolute(p).ok()) else { return };
    // For the start they came with only.
    let once = ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"];
    let env = std::env::vars_os().filter(|(k, _)| !once.iter().any(|o| k == o)).collect();
    let _ = START.set(Start { program, env });
}

/// Started by an fscd that was still ending: wait for it to be gone, or
/// this one would take it for a running one, and only show its popup.
pub fn wait_for_last() {
    let mut args = std::env::args().skip_while(|a| a != AFTER).skip(1);
    let Some(pid) = args.next().and_then(|p| p.parse::<u32>().ok()) else { return };
    let grace = std::time::Duration::from_secs(10);
    // It ends by itself, and its id may be another program's by now: this
    // only waits.
    #[cfg(windows)]
    // SAFETY: plain Win32 calls; the handle is closed here.
    unsafe {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if !h.is_null() {
            WaitForSingleObject(h, grace.as_millis() as u32);
            CloseHandle(h);
        }
    }
    #[cfg(unix)]
    {
        let until = std::time::Instant::now() + grace;
        // SAFETY: signal 0 sends nothing; it only asks if the process is there.
        while i32::try_from(pid).is_ok_and(|p| p > 0 && unsafe { libc::kill(p, 0) } == 0) && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}

/// Whether fscd could be started again: its program is still there, and its
/// settings file can be read (it stops at once when that has a mistake in it).
pub fn possible() -> anyhow::Result<()> {
    if cfg!(test) {
        return Ok(());
    }
    let start = START.get().ok_or_else(|| anyhow::anyhow!("it isn't known how fscd was started"))?;
    anyhow::ensure!(start.program.is_file(), "{} isn't there any more", start.program.display());
    fsc_core::config::Config::load().map(|_| ())
}

/// Start again when fscd has quit, or don't after all.
pub fn when_done(again: bool) {
    AGAIN.store(again, Ordering::Release);
}

/// A signal said to stop, so no restart. Whether one had already.
pub fn told_to_stop() -> bool {
    AGAIN.store(false, Ordering::Release);
    TOLD.swap(true, Ordering::AcqRel)
}

/// Once the task that waits for signals goes, the same without it: the first
/// means no restart, and a second ends fscd at once.
pub fn heed_signals() {
    #[cfg(unix)]
    {
        extern "C" fn stop(_: libc::c_int) {
            if told_to_stop() {
                // SAFETY: _exit only ends the process, also from here.
                unsafe { libc::_exit(130) }
            }
        }
        let stop: extern "C" fn(libc::c_int) = stop;
        on_signals(stop as libc::sighandler_t);
    }
}

#[cfg(unix)]
fn on_signals(what: libc::sighandler_t) {
    // SAFETY: `what` is the default action, or a function that only uses
    // atomics and _exit, which a signal handler may.
    unsafe {
        libc::signal(libc::SIGINT, what);
        libc::signal(libc::SIGTERM, what);
    }
}

/// The last thing fscd does, everything being closed: end, or start again
/// if that's wanted.
pub fn end() -> ! {
    // The main thread and the quit watchdog can both get here: the first
    // does it, and the other ends fscd if that gets stuck.
    static ENDING: AtomicBool = AtomicBool::new(false);
    if ENDING.swap(true, Ordering::AcqRel) {
        std::thread::sleep(std::time::Duration::from_secs(15));
        crate::platform::exit_now(1);
    }
    crate::log::drain();
    // A signal from here on ends fscd; one before now has cleared `AGAIN`.
    #[cfg(unix)]
    on_signals(libc::SIG_DFL);
    if !AGAIN.load(Ordering::Acquire) {
        crate::platform::exit_now(0);
    }
    let Some(start) = START.get() else { crate::platform::exit_now(1) };
    let e = again(start);
    // Not 0: a service manager may do it instead.
    eprintln!("fsc: couldn't start again: {e}");
    crate::platform::exit_now(1)
}

/// Returns only if it failed.
fn again(start: &Start) -> std::io::Error {
    let pid = std::process::id().to_string();
    if let Some(app) = bundle(&start.program) {
        // Through the system, as when it's opened from Finder: the
        // microphone permission is the app's.
        let mut cmd = Command::new("/usr/bin/open");
        cmd.arg("-n").arg(app).args(["--args", AFTER, &pid]);
        match opened(cmd) {
            Ok(()) => crate::platform::exit_now(0),
            // The way it's done elsewhere, then, rather than not at all.
            Err(e) => eprintln!("fsc: macOS didn't open {}: {e}", app.display()),
        }
    }
    let mut cmd = Command::new(&start.program);
    cmd.env_clear().envs(start.env.iter().map(|(k, v)| (k, v)));
    // The launcher's own changes undone too: it makes them again.
    fsc_core::own_env::restore(&mut cmd);
    #[cfg(unix)]
    {
        crate::log::drain();
        crate::log::undo();
        close_the_rest();
        std::os::unix::process::CommandExt::exec(&mut cmd)
    }
    #[cfg(not(unix))]
    {
        use std::process::Stdio;
        // Not fscd's log pipe: nobody reads it once fscd has gone.
        cmd.args([AFTER, &pid]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        match cmd.spawn() {
            Ok(_) => crate::platform::exit_now(0),
            Err(e) => e,
        }
    }
}

/// Run `open`, and see that it worked. If it takes long, that's whether the
/// new fscd is there: `open` may be waiting for it, and it for this one.
fn opened(mut cmd: Command) -> std::io::Result<()> {
    let mut child = cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).spawn()?;
    for _ in 0..50 {
        match child.try_wait()? {
            Some(s) if s.success() => return Ok(()),
            Some(s) => return Err(std::io::Error::other(format!("open: {s}"))),
            None => std::thread::sleep(std::time::Duration::from_millis(100)),
        }
    }
    let ours = format!("fscd {AFTER} {}", std::process::id());
    if Command::new("/usr/bin/pgrep").args(["-f", &ours]).stdout(std::process::Stdio::null()).status()?.success() {
        return Ok(());
    }
    let _ = child.kill();
    let _ = child.wait();
    Err(std::io::Error::other("open took too long"))
}

/// The macOS app `program` is in, if it is in one.
fn bundle(program: &Path) -> Option<&Path> {
    let app = program.ancestors().nth(3)?;
    let inside = program.parent()?.ends_with("Contents/MacOS");
    (cfg!(target_os = "macos") && inside && app.extension().is_some_and(|e| e == "app")).then_some(app)
}

/// Have every file but the standard three closed by `exec`. Rust's own are
/// anyway, but a library's might not be, and a graphics driver's would keep
/// the memory it stands for.
#[cfg(unix)]
fn close_the_rest() {
    #[cfg(target_os = "linux")]
    // SAFETY: only sets close-on-exec. An older kernel (before 5.11) says no,
    // and nothing is changed.
    unsafe {
        const CLOSE_RANGE_CLOEXEC: libc::c_uint = 4;
        libc::syscall(libc::SYS_close_range, 3 as libc::c_uint, libc::c_uint::MAX, CLOSE_RANGE_CLOEXEC);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_macos_app_is_opened_by_the_system() {
        let app = bundle(Path::new("/Applications/CustardFish.app/Contents/MacOS/fscd"));
        assert_eq!(app, cfg!(target_os = "macos").then_some(Path::new("/Applications/CustardFish.app")));
        assert_eq!(bundle(Path::new("/usr/bin/fscd")), None);
        assert_eq!(bundle(Path::new("/src/target/release/fscd")), None);
    }
}
