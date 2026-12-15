//! `fsc fetch-models`: download whatever the configured voice pipeline needs.

use anyhow::{Context, Result};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use fsc_core::config::Config;
use fsc_core::models::{self, ModelFile};

pub fn run(progress: Option<PathBuf>) -> ExitCode {
    let report = progress.map(Report);
    match fetch_all(report.as_ref()) {
        Ok(()) => {
            report.inspect(|r| r.write("done"));
            ExitCode::SUCCESS
        }
        Err(e) => {
            report.inspect(|r| r.write(&format!("failed {}", format!("{e:#}").replace(['\r', '\n'], " "))));
            eprintln!("fsc: {e:#}");
            ExitCode::FAILURE
        }
    }
}

/// How far it is, for the Windows installer (packaging/windows/fsc.iss): a
/// file of one line, replaced about twice a second, that says `get <file>
/// <files> <KB so far> <KB in all>`, then `done` or `failed <why>`. The
/// download stops when there's a file of the same name plus `.stop`, or when
/// the folder is gone (the installer has finished).
struct Report(PathBuf);

impl Report {
    fn write(&self, line: &str) {
        // Renamed into place, so it's never read half written. The reader
        // may have it open just then; the next line does as well.
        let tmp = self.0.with_extension("new");
        let wrote = std::fs::write(&tmp, line).is_ok();
        // Except the last line, which has no next: keep trying a while.
        let tries = if line.starts_with("get ") { 1 } else { 50 };
        for _ in 0..tries {
            if !wrote || std::fs::rename(&tmp, &self.0).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn stopped(&self) -> bool {
        let mut stop = self.0.clone().into_os_string();
        stop.push(".stop");
        PathBuf::from(stop).exists() || !self.0.parent().is_some_and(|d| d.exists())
    }
}

/// `label<TAB>url` for each model the default settings use.
pub fn print_default_urls() -> ExitCode {
    for m in models::required(&Default::default()) {
        if let Some(url) = m.url {
            println!("{}\t{url}", m.label);
        }
    }
    ExitCode::SUCCESS
}

fn fetch_all(report: Option<&Report>) -> Result<()> {
    let cfg = Config::load()?;
    let missing = models::to_fetch(&cfg.voice);
    if missing.is_empty() {
        println!("all models present in {}", models::models_dir().display());
        return Ok(());
    }
    std::fs::create_dir_all(models::models_dir())?;
    for (i, m) in missing.iter().enumerate() {
        fetch(m, |done, total| {
            let Some(r) = report else { return };
            if r.stopped() {
                let _ = std::fs::remove_file(m.path.with_extension("part"));
                std::process::exit(1);
            }
            r.write(&format!("get {} {} {} {}", i + 1, missing.len(), done / 1000, total / 1000));
        })
        .with_context(|| format!("downloading {}", m.url.as_deref().unwrap_or(m.label)))?;
    }
    println!("done. Restart fscd to load them.");
    Ok(())
}

/// `each(bytes so far, bytes in all)` is called about twice a second.
fn fetch(m: &ModelFile, each: impl Fn(u64, u64)) -> Result<()> {
    let name = m.path.file_name().unwrap_or_default().to_string_lossy().to_string();
    let mut last_pct = u64::MAX;
    let mut last_call: Option<Instant> = None;
    models::download(m, |done, total| {
        if last_call.is_none_or(|t| t.elapsed() >= Duration::from_millis(500)) {
            last_call = Some(Instant::now());
            each(done, total.unwrap_or(0));
        }
        if let Some(t) = total {
            let pct = done * 100 / t.max(1);
            if pct != last_pct {
                last_pct = pct;
                eprint!("\r{name} ({}): {pct:>3}% of {:.0} MB", m.label, t as f64 / 1e6);
            }
        }
    })?;
    eprintln!("\r{name} ({}): done{:>20}", m.label, "");
    Ok(())
}
