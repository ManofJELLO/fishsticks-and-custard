//! fscd's log: everything written to stderr (our messages, Qt's, the
//! speech libraries', panics) goes to `fscd.log` in the state folder
//! (`~/.local/state/fsc` on Linux) with a time on each line, so a bug
//! report has something to show even when fscd was started by Hyprland
//! with its output thrown away. When stderr is a terminal, it still shows
//! there too.
//!
//! The previous run's log is kept as `fscd.log.old`, since a freeze or crash
//! is only reported after the restart that would otherwise wipe it. Lines are
//! synced to disk as they come, so a hard freeze loses as little as
//! possible. The log restarts if it grows past `MAX_BYTES`.
//!
//! stderr is swapped for a pipe whose other end a thread copies to the file:
//! file descriptor 2 on Unix; on Windows the process's standard error handle
//! (Rust's `eprintln!`) and the C runtime's descriptor 2 (Qt, espeak-ng).

use std::fs::File;
use std::io::{BufRead, BufReader, Seek, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

const MAX_BYTES: u64 = 8 << 20;

/// Where the log goes: `<state dir>/fscd.log` (`fsc_core::paths::state_dir`).
pub fn path() -> Option<PathBuf> {
    Some(fsc_core::paths::state_dir()?.join("fscd.log"))
}

/// The local time as `fmt` (strftime) has it.
pub fn now(fmt: &str) -> String {
    jiff::ZonedDateTime::now().strftime(fmt).to_string()
}

/// The copying thread is running.
static STARTED: AtomicBool = AtomicBool::new(false);
/// How many `MARK` lines the copying thread has reached.
static MARKS: AtomicU64 = AtomicU64::new(0);
/// A line `drain` sends through the pipe; it never reaches the log.
const MARK: &[u8] = b"\x1bfsc-drain\x1b";

/// Wait (a second at most) until everything written to stderr is in the
/// log: before exiting, and after a panic's message, which would otherwise
/// die in the pipe with the process. A mark is sent down the pipe and waited
/// for: lines are copied in order, so all before it are written by then.
/// (Not asking the pipe what's left: on Windows that waits behind the
/// copying thread's read, which only ends when something more is written,
/// so fscd hung at quit until its watchdog wrote a line.)
pub fn drain() {
    if !STARTED.load(Ordering::Acquire) {
        return;
    }
    let seen = MARKS.load(Ordering::Acquire);
    let mut line = MARK.to_vec();
    line.push(b'\n');
    if std::io::stderr().write_all(&line).is_err() {
        return;
    }
    let until = std::time::Instant::now() + std::time::Duration::from_secs(1);
    while MARKS.load(Ordering::Acquire) == seen && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// Give stderr back what it was before `start`, for the fscd that takes this
/// one's place (`restart`): the log's pipe ends with this one.
#[cfg(unix)]
pub fn undo() {
    if STARTED.swap(false, Ordering::AcqRel) {
        sys::undo();
    }
}

/// Send stderr to the log from now on. Call it once, early, from the
/// running daemon only (a second launch must not rotate the first one's
/// log). On failure stderr is left as it was.
pub fn start() -> Option<PathBuf> {
    match open() {
        Ok(path) => Some(path),
        Err(e) => {
            eprintln!("fsc: no log file: {e}");
            None
        }
    }
}

fn open() -> std::io::Result<PathBuf> {
    let path = path().ok_or_else(|| std::io::Error::other("no home directory"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if path.exists() {
        // Windows won't rename over a file that's there.
        let old = path.with_extension("log.old");
        let _ = std::fs::remove_file(&old);
        std::fs::rename(&path, old)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    // Only you can read it: it names the tools the agent used and any errors.
    // (On Windows the state folder, in your own AppData, is already yours.)
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(&path)?;

    let (read, write) = std::io::pipe()?;
    let terminal = sys::redirect(write)?;
    let read = sys::into_file(read);
    std::thread::Builder::new().name("fsc-log".into()).spawn(move || copy(read, file, terminal))?;
    STARTED.store(true, Ordering::Release);
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        report(info);
        drain();
    }));
    eprintln!("fscd {} started {}", env!("CARGO_PKG_VERSION"), now("%Y-%m-%d %H:%M:%S %:z"));
    eprintln!("system: {}", fsc_core::system::describe());
    Ok(path)
}

/// Copy stderr's lines to the log (and the terminal), each with the time.
fn copy(read: File, mut file: File, mut terminal: Option<File>) {
    let mut reader = BufReader::new(read);
    let mut line = Vec::new();
    let mut written = 0u64;
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        // After what was written before it, if that didn't end its line.
        let mark = line.trim_ascii_end().strip_suffix(MARK).map(<[u8]>::len);
        if let Some(rest) = mark {
            line.truncate(rest);
        }
        if mark == Some(0) {
            MARKS.fetch_add(1, Ordering::AcqRel);
            continue;
        }
        if let Some(t) = terminal.as_mut() {
            let _ = t.write_all(&line);
        }
        // One line ending, whatever the writer used (Qt on Windows: "\r\n").
        while line.last().is_some_and(|b| *b == b'\n' || *b == b'\r') {
            line.pop();
        }
        line.extend_from_slice(if cfg!(windows) { b"\r\n" } else { b"\n" });
        if written > MAX_BYTES && file.set_len(0).is_ok() && file.rewind().is_ok() {
            written = 0;
            let _ = file.write_all(b"(log restarted: it passed 8 MB)\n");
        }
        let time = format!("{} ", now("%H:%M:%S"));
        if file.write_all(time.as_bytes()).and_then(|()| file.write_all(&line)).is_ok() {
            written += (time.len() + line.len()) as u64;
        }
        // Sync once the burst is over, not after every line of it.
        if reader.buffer().is_empty() {
            let _ = file.sync_data();
        }
        if mark.is_some() {
            MARKS.fetch_add(1, Ordering::AcqRel);
        }
    }
}

#[cfg(unix)]
mod sys {
    use std::fs::File;
    use std::io::{PipeReader, PipeWriter};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    pub fn into_file(read: PipeReader) -> File {
        File::from(OwnedFd::from(read))
    }

    /// Point descriptor 2 at `write`. Returns the terminal stderr was, if it was one.
    pub fn redirect(write: PipeWriter) -> std::io::Result<Option<File>> {
        let write = OwnedFd::from(write);
        // SAFETY: plain libc calls on descriptors we own; fd 2 is replaced
        // atomically by dup2, so no write to stderr is lost or misdirected.
        unsafe {
            let fd = libc::fcntl(2, libc::F_DUPFD_CLOEXEC, 3);
            let before = (fd >= 0).then(|| File::from(OwnedFd::from_raw_fd(fd)));
            let terminal = if libc::isatty(2) == 1 { before.as_ref().and_then(|f| f.try_clone().ok()) } else { None };
            if libc::dup2(write.as_raw_fd(), 2) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            let _ = BEFORE.set(before);
            Ok(terminal)
        }
    }

    /// What stderr was before `redirect` (`None`: closed).
    static BEFORE: std::sync::OnceLock<Option<File>> = std::sync::OnceLock::new();

    /// Point descriptor 2 back at what it was.
    pub fn undo() {
        let null = || std::fs::OpenOptions::new().write(true).open("/dev/null").ok();
        let Some(before) = BEFORE.get() else { return };
        let Some(file) = before.as_ref().and_then(|f| f.try_clone().ok()).or_else(null) else { return };
        // SAFETY: as in `redirect`.
        unsafe { libc::dup2(file.as_raw_fd(), 2) };
    }
}

#[cfg(windows)]
mod sys {
    use std::fs::File;
    use std::io::{PipeReader, PipeWriter};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, IntoRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Console::{GetConsoleMode, GetStdHandle, STD_ERROR_HANDLE, SetStdHandle};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    // The C runtime's descriptors (the UCRT, which Rust, Qt and the C
    // libraries built here share).
    unsafe extern "C" {
        fn _open_osfhandle(osfhandle: isize, flags: i32) -> i32;
        fn _dup2(from: i32, to: i32) -> i32;
        fn _close(fd: i32) -> i32;
    }
    const O_BINARY: i32 = 0x8000;

    pub fn into_file(read: PipeReader) -> File {
        File::from(OwnedHandle::from(read))
    }

    /// Point standard error, and the C runtime's descriptor 2, at `write`.
    /// Returns the console stderr was, if it was one.
    pub fn redirect(write: PipeWriter) -> std::io::Result<Option<File>> {
        let write = OwnedHandle::from(write);
        // SAFETY: Win32 and UCRT calls on handles we own or the process's
        // own standard handle, which is only read here.
        unsafe {
            let before = GetStdHandle(STD_ERROR_HANDLE);
            let mut mode = 0;
            let terminal = if !before.is_null() && before != INVALID_HANDLE_VALUE && GetConsoleMode(before, &mut mode) != 0 {
                duplicate(before).map(File::from)
            } else {
                None
            };
            // The C runtime gets a handle of its own, which it closes with fd 2.
            if let Some(crt) = duplicate(write.as_raw_handle()) {
                let fd = _open_osfhandle(crt.into_raw_handle() as isize, O_BINARY);
                if fd >= 0 {
                    _dup2(fd, 2);
                    _close(fd);
                }
            }
            // Kept open for the rest of the run: standard error now.
            if SetStdHandle(STD_ERROR_HANDLE, write.into_raw_handle()) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(terminal)
        }
    }

    /// A handle of our own to the same thing, not inherited by programs we start.
    unsafe fn duplicate(handle: HANDLE) -> Option<OwnedHandle> {
        let mut out: HANDLE = std::ptr::null_mut();
        // SAFETY: `handle` is open; the copy is ours to own.
        unsafe {
            let me = GetCurrentProcess();
            (DuplicateHandle(me, handle, me, &mut out, 0, 0, DUPLICATE_SAME_ACCESS) != 0).then(|| OwnedHandle::from_raw_handle(out))
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn times_read_as_before() {
        // "2026-12-22 09:05:01 -08:00": the log's start line, as chrono wrote it.
        let started = super::now("%Y-%m-%d %H:%M:%S %:z");
        let b = started.as_bytes();
        assert_eq!(b.len(), 26, "{started}");
        assert!(b[19] == b' ' && (b[20] == b'+' || b[20] == b'-') && b[23] == b':', "{started}");
        assert_eq!(super::now("%H:%M:%S").len(), 8);
    }
}
