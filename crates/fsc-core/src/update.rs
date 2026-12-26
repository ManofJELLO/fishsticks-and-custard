//! Updates for the Windows app. pacman, Nix and Homebrew keep FSC up to date
//! on Linux and macOS; the Windows zip has no package manager (unless Scoop
//! installed it), so fscd looks for a newer release itself and, when asked,
//! swaps the files in its folder for the new ones:
//!
//! 1. `latest`: GitHub's newest release and its Windows zip.
//! 2. `fetch`: download the zip into the state folder and check its SHA-256.
//! 3. `unpack`: extract it beside the zip.
//! 4. fscd starts the new version's `fsc.exe apply-update` from there and
//!    quits. That waits for fscd to exit, then `apply` copies the new files
//!    over the old ones (moving those aside first, and back if anything
//!    fails) and starts the new fscd. The new version does the swap, so
//!    the swap always knows the files it brings.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};

/// The newest release, as GitHub's API says.
const LATEST: &str = "https://api.github.com/repos/ManofJELLO/custard-fish/releases/latest";

/// The folder the Windows zip keeps its files in.
pub const ZIP_FOLDER: &str = "CustardFish";

/// The Windows zip of `version`, as the release workflow names it.
pub fn zip_name(version: &str) -> String {
    format!("CustardFish-{version}-windows-x64.zip")
}

/// A release with a Windows zip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// "0.16.5" (the tag without its "v").
    pub version: String,
    pub url: String,
    pub size: u64,
    /// The zip's SHA-256 (lowercase hex), as GitHub has it, or else where
    /// the release's `.sha256` file is.
    sha256: Option<String>,
    sha256_url: Option<String>,
}

/// The release in GitHub's JSON `json`, if it has a Windows zip: a release
/// is published before its Windows zip is built, so for a while it has none.
pub fn parse_release(json: &[u8]) -> Result<Option<Release>> {
    let v: serde_json::Value = serde_json::from_slice(json).context("GitHub's reply isn't JSON")?;
    let tag = v["tag_name"].as_str().ok_or_else(|| anyhow!("GitHub's reply has no release tag"))?;
    if v["draft"].as_bool() == Some(true) || v["prerelease"].as_bool() == Some(true) {
        return Ok(None);
    }
    let version = tag.trim_start_matches('v').to_string();
    let assets = v["assets"].as_array().map(Vec::as_slice).unwrap_or_default();
    let named = |name: &str| assets.iter().find(|a| a["name"].as_str() == Some(name));
    let zip = zip_name(&version);
    let Some(asset) = named(&zip) else { return Ok(None) };
    let url = asset["browser_download_url"].as_str().ok_or_else(|| anyhow!("{zip} has no download link"))?;
    let sha256 = asset["digest"]
        .as_str()
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|h| is_sha256(h))
        .map(str::to_lowercase);
    let sha256_url = named(&format!("{zip}.sha256")).and_then(|a| a["browser_download_url"].as_str()).map(String::from);
    Ok(Some(Release {
        version,
        url: url.to_string(),
        size: asset["size"].as_u64().unwrap_or(0),
        sha256,
        sha256_url,
    }))
}

fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// "0.16.5" or "v0.16.5-beta.2" as numbers to compare: a pre-release comes
/// before its release.
fn version_key(v: &str) -> Option<(u64, u64, u64, bool, String)> {
    let v = v.trim().trim_start_matches('v');
    let (core, pre) = match v.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (v, None),
    };
    let mut n = core.split('.').map(|p| p.parse::<u64>().ok());
    let key = (n.next()??, n.next()??, n.next().unwrap_or(Some(0))?);
    Some((key.0, key.1, key.2, pre.is_none(), pre.unwrap_or_default().to_string()))
}

/// `other` is a later version than `current`. False if either can't be read.
pub fn newer(current: &str, other: &str) -> bool {
    matches!((version_key(current), version_key(other)), (Some(c), Some(o)) if o > c)
}

/// The newest release with a Windows zip (`None`: the newest has none yet).
pub fn latest() -> Result<Option<Release>> {
    let mut resp = ureq::get(LATEST)
        // GitHub refuses requests without one; it names the program only.
        .header("User-Agent", concat!("custard-fish/", env!("CARGO_PKG_VERSION")))
        .header("Accept", "application/vnd.github+json")
        .config()
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .call()
        .context("asking GitHub for the newest release")?;
    let body = resp.body_mut().read_to_vec().context("reading GitHub's reply")?;
    parse_release(&body)
}

/// How this copy of FSC was installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Install {
    /// Unzipped into this folder by hand: ours to update.
    Folder(PathBuf),
    /// By Scoop, which updates it (`scoop update`); replacing its files
    /// behind its back would confuse it. By the name it has there: the
    /// package was `fishsticks-and-custard` up to 0.31.
    Scoop(String),
}

/// How the running program was installed.
pub fn install() -> Result<Install> {
    let exe = std::env::current_exe().context("finding the running program")?;
    let dir = exe.parent().ok_or_else(|| anyhow!("{} has no folder", exe.display()))?;
    Ok(install_of(dir))
}

fn install_of(dir: &Path) -> Install {
    // Scoop leaves these two in every app folder it installs.
    if dir.join("install.json").is_file() && dir.join("manifest.json").is_file() {
        // apps\custard-fish\current, or its version in place of "current".
        let name = dir.parent().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned());
        Install::Scoop(name.unwrap_or_else(|| "custard-fish".into()))
    } else {
        Install::Folder(dir.to_path_buf())
    }
}

/// `dir` can have files written in it (not, say, under Program Files).
pub fn writable(dir: &Path) -> bool {
    let probe = dir.join(".fsc-write-test");
    let ok = std::fs::File::create(&probe).and_then(|mut f| f.write_all(b"ok")).is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

/// Where updates are downloaded and unpacked.
pub fn staging_dir() -> Option<PathBuf> {
    crate::paths::state_dir().map(|d| d.join("update"))
}

/// Download `rel`'s zip into `dir` and check it against the SHA-256 the
/// release publishes. `progress(done, total)` is called as it goes.
pub fn fetch(rel: &Release, dir: &Path, mut progress: impl FnMut(u64, u64)) -> Result<PathBuf> {
    use sha2::{Digest, Sha256};
    let want = match (&rel.sha256, &rel.sha256_url) {
        (Some(h), _) => h.clone(),
        (None, Some(url)) => {
            let text = download_request(url).call().and_then(|mut r| r.body_mut().read_to_string()).context("downloading the checksum")?;
            let h = text.split_whitespace().next().unwrap_or_default().to_lowercase();
            if !is_sha256(&h) {
                bail!("the release's checksum file doesn't hold a SHA-256");
            }
            h
        }
        (None, None) => bail!("the release publishes no checksum for its zip, so it isn't installed"),
    };
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let path = dir.join(zip_name(&rel.version));
    let part = path.with_extension("part");
    let resp = download_request(&rel.url).call().with_context(|| format!("downloading {}", rel.url))?;
    let total = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .unwrap_or(rel.size);
    let mut body = resp.into_body().into_with_config().limit(u64::MAX).reader();
    let mut out = std::fs::File::create(&part).with_context(|| format!("creating {}", part.display()))?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    let mut done = 0u64;
    loop {
        let n = body.read(&mut buf).context("downloading the update")?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        hash.update(&buf[..n]);
        done += n as u64;
        progress(done, total);
    }
    out.flush()?;
    drop(out);
    let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if got != want {
        let _ = std::fs::remove_file(&part);
        bail!("the downloaded zip doesn't match the release's checksum (SHA-256 {got}, expected {want}); it wasn't used");
    }
    std::fs::rename(&part, &path)?;
    Ok(path)
}

/// A GET for a download that gives up when the connection stalls (no
/// limit on the whole: a slow line takes a while over 80 MB).
fn download_request(url: &str) -> ureq::RequestBuilder<ureq::typestate::WithoutBody> {
    ureq::get(url)
        .config()
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(60)))
        .build()
}

/// Extract `zip` into `dest` (emptied first). Returns the folder holding
/// the new fscd.exe and fsc.exe.
pub fn unpack(zip: &Path, dest: &Path) -> Result<PathBuf> {
    if dest.exists() {
        std::fs::remove_dir_all(dest).with_context(|| format!("clearing {}", dest.display()))?;
    }
    std::fs::create_dir_all(dest)?;
    let file = std::fs::File::open(zip).with_context(|| format!("opening {}", zip.display()))?;
    // `extract` keeps every entry inside `dest` (it refuses "../" names).
    zip::ZipArchive::new(file)
        .and_then(|mut a| a.extract(dest))
        .with_context(|| format!("unpacking {}", zip.display()))?;
    let root = [dest.join(ZIP_FOLDER), dest.to_path_buf()]
        .into_iter()
        .find(|d| d.join("fscd.exe").is_file())
        .ok_or_else(|| anyhow!("the update has no fscd.exe"))?;
    if !root.join("fsc.exe").is_file() {
        bail!("the update has no fsc.exe");
    }
    Ok(root)
}

/// Where `apply` moves the files it replaces, in the app's folder.
const OLD: &str = ".fsc-old";

/// Copy every file in `from` into `to`, replacing what's there. The files
/// replaced are first moved aside (a running program's can be moved, not
/// overwritten); if anything fails, the new ones are taken out and the old
/// ones put back. `log` hears what's done.
pub fn apply(from: &Path, to: &Path, mut log: impl FnMut(&str)) -> Result<()> {
    let old = to.join(OLD);
    if old.exists() {
        let _ = std::fs::remove_dir_all(&old);
    }
    let files = files_in(from)?;
    let mut moved: Vec<&Path> = Vec::new();
    let mut placed: Vec<&Path> = Vec::new();
    let result = (|| -> Result<()> {
        for rel in &files {
            let dst = to.join(rel);
            if dst.exists() {
                let aside = old.join(rel);
                if let Some(p) = aside.parent() {
                    std::fs::create_dir_all(p)?;
                }
                retry(|| std::fs::rename(&dst, &aside)).with_context(|| format!("moving {} aside", dst.display()))?;
                moved.push(rel);
            }
        }
        for rel in &files {
            let dst = to.join(rel);
            if let Some(p) = dst.parent() {
                std::fs::create_dir_all(p)?;
            }
            placed.push(rel);
            retry(|| std::fs::copy(from.join(rel), &dst).map(drop)).with_context(|| format!("copying {}", dst.display()))?;
        }
        Ok(())
    })();
    match result {
        Ok(()) => {
            log(&format!("replaced {} files in {}", files.len(), to.display()));
            // Best effort: one still open (by a virus scanner, say) goes next time (`cleanup`).
            let _ = std::fs::remove_dir_all(&old);
            Ok(())
        }
        Err(e) => {
            log(&format!("update failed ({e:#}); putting the old files back"));
            for rel in placed {
                let _ = std::fs::remove_file(to.join(rel));
            }
            for rel in moved {
                if let Err(e) = retry(|| std::fs::rename(old.join(rel), to.join(rel))) {
                    log(&format!("couldn't put back {}: {e}", rel.display()));
                }
            }
            Err(e)
        }
    }
}

/// Every file under `dir`, relative to it.
fn files_in(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut todo = vec![PathBuf::new()];
    while let Some(rel) = todo.pop() {
        for e in std::fs::read_dir(dir.join(&rel)).with_context(|| format!("reading {}", dir.join(&rel).display()))? {
            let e = e?;
            let path = rel.join(e.file_name());
            if e.file_type()?.is_dir() {
                todo.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}

const RETRY_FOR: Duration = if cfg!(test) { Duration::from_millis(600) } else { Duration::from_secs(10) };

/// `f`, tried again for a few seconds while it fails: Windows keeps a
/// program's files locked a moment after it exits (and a virus scanner may
/// be reading a new one).
fn retry<T>(mut f: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let start = Instant::now();
    loop {
        match f() {
            Ok(v) => return Ok(v),
            Err(e) if start.elapsed() > RETRY_FOR => return Err(e),
            Err(_) => std::thread::sleep(Duration::from_millis(250)),
        }
    }
}

/// What an earlier update left: the staging folder and the old files moved
/// aside in `app_dir`. For fscd's start, once the update is done.
pub fn cleanup(app_dir: &Path) {
    if let Some(dir) = staging_dir()
        && dir.exists()
    {
        let _ = std::fs::remove_dir_all(dir);
    }
    let old = app_dir.join(OLD);
    if old.exists() {
        let _ = std::fs::remove_dir_all(old);
    }
}

/// Windows: an update from the tray replaces the files the installer put
/// there, but Settings' list of apps has the version the installer wrote.
/// Put `version` there, if the app in `app_dir` is the installed one. (A copy
/// from the zip has no entry.) Whether it changed anything.
#[cfg(windows)]
pub fn note_version(app_dir: &Path, version: &str) -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegGetValueW, RegSetKeyValueW};
    // Inno Setup's key: AppId in fsc.iss, then _is1.
    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\FishsticksAndCustard_is1";
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let key = wide(KEY);
    let read = |name: &str| -> Option<String> {
        let mut buf = [0u16; 1024];
        let mut bytes = std::mem::size_of_val(&buf) as u32;
        // SAFETY: both strings end in NUL, and `bytes` is the buffer's size.
        let r = unsafe {
            let out = buf.as_mut_ptr().cast();
            RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), wide(name).as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), out, &mut bytes)
        };
        let end = buf.iter().position(|&c| c == 0)?;
        (r == 0).then(|| String::from_utf16_lossy(&buf[..end]))
    };
    let plain = |p: &str| p.trim_end_matches('\\').to_lowercase();
    let ours = read("InstallLocation").is_some_and(|at| plain(&at) == plain(&app_dir.to_string_lossy()));
    if !ours || read("DisplayVersion").as_deref() == Some(version) {
        return false;
    }
    let value = wide(version);
    let bytes = std::mem::size_of_val(value.as_slice()) as u32;
    // SAFETY: as above.
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), wide("DisplayVersion").as_ptr(), REG_SZ, value.as_ptr().cast(), bytes) == 0 }
}

/// How the old fscd went, for `fsc apply-update`.
#[derive(Debug, PartialEq, Eq)]
pub enum Gone {
    /// It quit by itself.
    Quit,
    /// It was still running after the wait, so it was ended (Windows).
    Ended,
    /// It's still running.
    Stuck,
}

/// Wait up to `grace` for process `pid` to exit; on Windows, end it if it
/// hasn't by then. fscd 0.16.7 and 0.16.8 said they were quitting and then
/// hung in Windows' own exit, so an update never installed; the new
/// version's fsc does this wait, so it helps them too.
pub fn wait_or_end(pid: u32, grace: Duration) -> Gone {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
        };
        let ms = |d: Duration| d.as_millis().min(u32::MAX as u128 - 1) as u32;
        // SAFETY: plain Win32 calls; the handle is closed before returning.
        // One handle throughout, so the pid can't be another process's by
        // the time it's ended.
        unsafe {
            let mut h = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, 0, pid);
            if h.is_null() {
                h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            }
            if h.is_null() {
                return Gone::Quit; // gone already
            }
            let gone = if WaitForSingleObject(h, ms(grace)) == WAIT_OBJECT_0 {
                Gone::Quit
            } else if TerminateProcess(h, 0) != 0 && WaitForSingleObject(h, ms(Duration::from_secs(10))) == WAIT_OBJECT_0 {
                Gone::Ended
            } else {
                Gone::Stuck
            };
            CloseHandle(h);
            gone
        }
    }
    #[cfg(not(windows))]
    {
        let start = Instant::now();
        while Path::new(&format!("/proc/{pid}")).exists() {
            if start.elapsed() > grace {
                return Gone::Stuck;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Gone::Quit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("fsc-update-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn versions() {
        assert!(newer("0.16.4", "0.16.5"));
        assert!(newer("0.16.9", "0.17.0"));
        assert!(newer("0.16.4", "v1.0.0"));
        assert!(!newer("0.16.5", "0.16.5"));
        assert!(!newer("0.17.0", "0.16.9"));
        assert!(newer("0.10.0-beta.2", "0.10.0"));
        assert!(!newer("0.10.0", "0.10.0-beta.7"));
        assert!(!newer("0.16.4", "nonsense"));
    }

    #[test]
    fn releases_from_github() {
        let zip = "CustardFish-0.16.5-windows-x64.zip";
        let digest = "7fd09389960a9219d8a53363a734b1539607622ff550058e7e3e322790ed3a04";
        let json = serde_json::json!({
            "tag_name": "v0.16.5", "draft": false, "prerelease": false,
            "assets": [
                { "name": "CustardFish-0.16.5.zip", "browser_download_url": "https://x/mac.zip", "size": 1 },
                { "name": zip, "browser_download_url": "https://x/win.zip", "size": 80, "digest": format!("sha256:{digest}") },
                { "name": format!("{zip}.sha256"), "browser_download_url": "https://x/win.zip.sha256", "size": 1 },
            ]
        });
        let rel = parse_release(json.to_string().as_bytes()).unwrap().unwrap();
        assert_eq!((rel.version.as_str(), rel.url.as_str(), rel.size), ("0.16.5", "https://x/win.zip", 80));
        assert_eq!(rel.sha256.as_deref(), Some(digest));
        assert_eq!(rel.sha256_url.as_deref(), Some("https://x/win.zip.sha256"));

        // Published before its Windows zip was built.
        let early = serde_json::json!({ "tag_name": "v0.16.6", "assets": [] });
        assert_eq!(parse_release(early.to_string().as_bytes()).unwrap(), None);
        assert!(parse_release(b"{}").is_err());
    }

    #[test]
    fn scoop_installs_are_told_apart() {
        let d = temp("scoop").join("fishsticks-and-custard/current");
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(install_of(&d), Install::Folder(d.clone()));
        std::fs::write(d.join("install.json"), "{}").unwrap();
        std::fs::write(d.join("manifest.json"), "{}").unwrap();
        assert_eq!(install_of(&d), Install::Scoop("fishsticks-and-custard".into()));
        assert!(writable(&d));
        std::fs::remove_dir_all(d.ancestors().nth(2).unwrap()).unwrap();
    }

    #[test]
    fn unpack_finds_the_app_folder() {
        let d = temp("unpack");
        let zip_path = d.join("u.zip");
        {
            let mut w = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
            let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            for (name, body) in [("CustardFish/fscd.exe", "new fscd"), ("CustardFish/fsc.exe", "new fsc"), ("CustardFish/platforms/qwindows.dll", "dll")] {
                w.start_file(name, opts).unwrap();
                w.write_all(body.as_bytes()).unwrap();
            }
            w.finish().unwrap();
        }
        let root = unpack(&zip_path, &d.join("out")).unwrap();
        assert_eq!(root, d.join("out").join(ZIP_FOLDER));
        assert_eq!(std::fs::read_to_string(root.join("platforms/qwindows.dll")).unwrap(), "dll");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn apply_replaces_files_and_keeps_the_rest() {
        let d = temp("apply");
        let (from, to) = (d.join("new"), d.join("app"));
        for (dir, files) in [(&from, &[("fscd.exe", "2"), ("fsc.exe", "2"), ("platforms/q.dll", "2"), ("added.dll", "2")][..]),
                             (&to, &[("fscd.exe", "1"), ("fsc.exe", "1"), ("platforms/q.dll", "1"), ("mine.txt", "1")][..])] {
            for (f, body) in files {
                let p = dir.join(f);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, body).unwrap();
            }
        }
        let mut said = Vec::new();
        apply(&from, &to, |s| said.push(s.to_string())).unwrap();
        for f in ["fscd.exe", "fsc.exe", "platforms/q.dll", "added.dll"] {
            assert_eq!(std::fs::read_to_string(to.join(f)).unwrap(), "2", "{f}");
        }
        assert_eq!(std::fs::read_to_string(to.join("mine.txt")).unwrap(), "1");
        assert!(!to.join(OLD).exists());
        assert!(said[0].starts_with("replaced 4 files"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_apply_puts_the_old_files_back() {
        use std::os::unix::fs::PermissionsExt;
        let d = temp("rollback");
        let (from, to) = (d.join("new"), d.join("app"));
        std::fs::create_dir_all(from.join("sub")).unwrap();
        std::fs::create_dir_all(to.join("sub")).unwrap();
        std::fs::write(from.join("fscd.exe"), "2").unwrap();
        std::fs::write(from.join("sub/x.dll"), "2").unwrap();
        std::fs::write(to.join("fscd.exe"), "1").unwrap();
        // The new sub/x.dll can't be read: copying it fails after fscd.exe went in.
        std::fs::set_permissions(from.join("sub/x.dll"), std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::read(from.join("sub/x.dll")).is_ok() {
            return; // running as root: permissions don't stop it
        }
        let started = Instant::now();
        assert!(apply(&from, &to, |_| {}).is_err());
        assert!(started.elapsed() >= RETRY_FOR, "retried before giving up");
        assert_eq!(std::fs::read_to_string(to.join("fscd.exe")).unwrap(), "1");
        assert!(!to.join("sub/x.dll").exists());
        std::fs::set_permissions(from.join("sub/x.dll"), std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Downloads, checks and unpacks the real newest Windows zip (80 MB):
    /// `cargo test -p fsc-core -- --ignored real_zip`.
    #[test]
    #[ignore]
    fn real_zip_downloads_and_unpacks() {
        let rel = latest().unwrap().expect("the newest release has a Windows zip");
        let d = temp("real");
        let mut last = 0;
        let zip = fetch(&rel, &d, |done, total| {
            let pct = done * 100 / total.max(1);
            if pct >= last + 25 {
                last = pct;
                eprintln!("{pct}%");
            }
        })
        .unwrap();
        let root = unpack(&zip, &d.join(&rel.version)).unwrap();
        let files = files_in(&root).unwrap();
        eprintln!("{} files, e.g. {:?}", files.len(), &files[..files.len().min(5)]);
        assert!(files.iter().any(|f| f.ends_with("qwindows.dll")));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Asks the real GitHub (`cargo test -- --ignored latest_release`).
    #[test]
    #[ignore]
    fn latest_release() {
        let rel = latest().unwrap();
        eprintln!("{rel:?}");
    }
}
