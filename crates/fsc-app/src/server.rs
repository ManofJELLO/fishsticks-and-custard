//! Control server used by the `fsc` CLI (and desktop shortcuts), over the
//! platform's local IPC (`fsc_core::ipc::Listener`).

use anyhow::Result;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::oneshot;

use fsc_core::ipc::{Command, Conn, Listener, Reply};

use crate::{AppEvent, Capture};

/// Bind the control socket, refusing to start if another fscd is listening.
pub async fn bind() -> Result<Listener> {
    Listener::bind().await
}

pub async fn serve(mut listener: Listener, tx: async_channel::Sender<AppEvent>) {
    loop {
        match listener.accept().await {
            Ok(stream) => {
                let tx = tx.clone();
                tokio::spawn(async move {
                    if let Err(e) = handle(stream, tx).await {
                        eprintln!("fsc: client error: {e}");
                    }
                });
            }
            Err(e) => {
                eprintln!("fsc: accept failed: {e}");
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    }
}

async fn handle(stream: Conn, tx: async_channel::Sender<AppEvent>) -> Result<()> {
    let (r, mut w) = tokio::io::split(stream);
    let mut lines = BufReader::new(r).lines();
    while let Some(line) = lines.next_line().await? {
        let asked = crate::Asked::now("fsc command");
        let mut shot_file = None;
        let mut restart = false;
        let reply = match serde_json::from_str::<Command>(&line) {
            Ok(Command::Quit) => {
                // Answer before handing over: once the UI quits, the runtime
                // (and this task) may be gone before a reply could be written.
                w.write_all(b"{\"ok\":true}\n").await?;
                w.flush().await?;
                tx.send(AppEvent::Command(Command::Quit, None, asked)).await?;
                return Ok(());
            }
            Ok(Command::Look) => match look(tx.clone()).await {
                Ok(()) => Reply::ok(),
                Err(e) => Reply::err(e),
            },
            Ok(Command::Capture { pick }) => match begin_capture(&tx, true).await {
                Ok(was_up) => {
                    let area = if pick { crate::screen::Area::Pick } else { crate::screen::Area::Screen };
                    let shot = crate::screen::capture(area).await;
                    let _ = tx.send(AppEvent::Capture(Capture::Restore(was_up))).await;
                    match shot {
                        Ok(Some(png)) => match save_shot(&png) {
                            Ok(path) => {
                                shot_file = Some(path.clone());
                                Reply::state(path)
                            }
                            Err(e) => Reply::err(format!("couldn't keep the screenshot: {e}")),
                        },
                        Ok(None) => Reply::state(""),
                        Err(e) => Reply::err(format!("{e:#}")),
                    }
                }
                Err(e) => Reply::err(e),
            },
            Ok(cmd) => {
                restart = cmd == Command::Restart;
                let (otx, orx) = oneshot::channel();
                tx.send(AppEvent::Command(cmd, Some(otx), asked)).await?;
                match tokio::time::timeout(Duration::from_secs(3), orx).await {
                    Ok(Ok(r)) => r,
                    _ => Reply::err("no reply from UI"),
                }
            }
            Err(e) => Reply::err(format!("bad command: {e}")),
        };
        let mut out = serde_json::to_string(&reply)?;
        out.push('\n');
        if let Err(e) = w.write_all(out.as_bytes()).await {
            // The agent gave up waiting: no one is left to delete it.
            if let Some(path) = shot_file {
                let _ = std::fs::remove_file(path);
            }
            return Err(e.into());
        }
        // It can be done, and the answer is out: do it (as with Quit, above).
        if restart && reply.ok {
            w.flush().await?;
            tx.send(AppEvent::Command(Command::Restart, None, asked)).await?;
            return Ok(());
        }
    }
    Ok(())
}

/// `fsc look`: hide the popup, then let the user pick a part of the screen
/// to attach to their next question. Returns once the picking has started.
pub async fn look(tx: async_channel::Sender<AppEvent>) -> Result<(), String> {
    begin_capture(&tx, false).await?;
    // The picking takes as long as it takes: don't hold the caller.
    tokio::spawn(async move {
        let shot = crate::screen::capture(crate::screen::Area::Pick).await.map_err(|e| format!("{e:#}"));
        let _ = tx.send(AppEvent::Capture(Capture::Attach(shot))).await;
    });
    Ok(())
}

/// Hide the popup for a screenshot. `Ok(was_up)`, or why not. `ask`: wait
/// for the user to allow it (the agent's tool).
async fn begin_capture(tx: &async_channel::Sender<AppEvent>, ask: bool) -> Result<bool, String> {
    let (otx, orx) = oneshot::channel();
    tx.send(AppEvent::Capture(Capture::Begin { ask, reply: otx })).await.map_err(|e| e.to_string())?;
    let wait = Duration::from_secs(if ask { 180 } else { 3 });
    let was_up = match tokio::time::timeout(wait, orx).await {
        Ok(Ok(r)) => r?,
        Ok(Err(_)) => return Err("the question wasn't answered".into()),
        Err(_) => return Err("no answer in time".into()),
    };
    if was_up {
        // Give the compositor a moment to take it off the screen.
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Ok(was_up)
}

/// A screenshot for `fsc mcp`, in a file only this user can read.
fn save_shot(png: &[u8]) -> std::io::Result<String> {
    let dir = fsc_core::ipc::private_dir();
    std::fs::create_dir_all(&dir)?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let path = dir.join(format!("fsc-screenshot-{stamp}.png"));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    use std::io::Write;
    opts.open(&path)?.write_all(png)?;
    Ok(path.display().to_string())
}

pub fn cleanup() {
    fsc_core::ipc::cleanup();
}
