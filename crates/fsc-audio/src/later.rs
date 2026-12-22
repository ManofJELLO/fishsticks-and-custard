//! Work done on a thread of its own (a transcription, the end-of-turn model,
//! loading a model), whose answer the engine takes up when it's in.
//!
//! When that is depends on the machine, which made the engine's decisions
//! hard to test: a pause after "um" was cut short only when the computer was
//! busy. So tests choose (`pace`): the work is done at once on the caller's
//! thread, and its answer held back for so many looks, as a slow PC would.

use std::sync::mpsc::{self, TryRecvError};

/// An answer on its way.
pub(crate) struct Later<T> {
    rx: mpsc::Receiver<T>,
    /// Looks still to come before the answer may be seen (tests only).
    held: u32,
}

impl<T: Send + 'static> Later<T> {
    /// `work` on a thread named `name`.
    pub(crate) fn spawn(name: &str, work: impl FnOnce() -> T + Send + 'static) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        if let Some(held) = paced(name) {
            let _ = tx.send(work());
            return Ok(Self { rx, held });
        }
        let run = move || {
            let _ = tx.send(work());
        };
        std::thread::Builder::new().name(name.into()).spawn(run)?;
        Ok(Self { rx, held: 0 })
    }

    /// One already in, for tests that make their own.
    #[cfg(test)]
    pub(crate) fn ready(answer: T) -> Self {
        let (tx, rx) = mpsc::channel();
        let _ = tx.send(answer);
        Self { rx, held: 0 }
    }

    /// The answer, waiting for it if need be; none if the work died.
    pub(crate) fn wait(self) -> Option<T> {
        self.rx.recv().ok()
    }

    /// The answer, if it's in: `Empty` while it's on its way, `Disconnected`
    /// if the work died without one.
    pub(crate) fn try_recv(&mut self) -> Result<T, TryRecvError> {
        if self.held > 0 {
            self.held -= 1;
            return Err(TryRecvError::Empty);
        }
        self.rx.try_recv()
    }
}

/// How late each kind of work's answer comes, by its thread's name.
#[cfg(test)]
pub(crate) type Pace = fn(&str) -> u32;

#[cfg(test)]
thread_local! {
    static PACE: std::cell::Cell<Option<Pace>> = const { std::cell::Cell::new(None) };
}

/// On this thread, from now on: do background work at once, and show each
/// answer only after `looks(name)` more looks (`None`: on threads, as when
/// running). A slow PC, say, is quick with the end-of-turn model
/// ("fsc-turn") and slow with transcriptions ("fsc-stt", "fsc-wake-stt").
#[cfg(test)]
pub(crate) fn pace(looks: Option<Pace>) {
    PACE.with(|p| p.set(looks));
}

#[cfg(test)]
fn paced(name: &str) -> Option<u32> {
    PACE.with(std::cell::Cell::get).map(|looks| looks(name))
}

#[cfg(not(test))]
fn paced(_: &str) -> Option<u32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paced_answer_comes_after_so_many_looks() {
        pace(Some(|_| 2));
        let mut later = Later::spawn("test", || 7).unwrap();
        assert_eq!(later.try_recv(), Err(TryRecvError::Empty));
        assert_eq!(later.try_recv(), Err(TryRecvError::Empty));
        assert_eq!(later.try_recv(), Ok(7));
        pace(None);
        let mut later = Later::spawn("test", || 8).unwrap();
        let got = loop {
            match later.try_recv() {
                Err(TryRecvError::Empty) => std::thread::yield_now(),
                got => break got,
            }
        };
        assert_eq!(got, Ok(8));
    }
}
