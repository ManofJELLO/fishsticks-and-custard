//! "Send performance report…" in the tray menu: gather one
//! (`fsc_core::perf`), show all of it in the popup, and send it if the user
//! clicks SEND. Nothing goes without that click: not by voice, which anyone
//! in earshot has, and not with the popup closed.

use std::time::Duration;

use fsc_core::ipc::Reply;
use fsc_core::perf::{self, Here, Outcome, Report, Sent};
use fsc_core::ui_text::tr;

use super::{Controller, Effect};
use crate::AppEvent;
use crate::history::Card;
use crate::tray_menu::ReportShown;

/// The card's buttons, by their English names; the first sends.
pub(crate) const REPORT_BUTTONS: [&str; 2] = ["SEND", "DON'T SEND"];

/// Its question's id begins with this (no agent's does).
const REPORT_ASK: &str = "fsc-report-";

/// How long to wait for what kind the microphone and speaker are.
const SOUND_WAIT: Duration = Duration::from_secs(1);

/// News from the threads that gather and send one.
#[derive(Debug)]
pub enum ReportEvent {
    /// What would be sent (`Report::json`).
    Gathered(String),
    /// It went, or didn't; the card it was on.
    Done(u64, Result<Outcome, String>),
}

/// A report on screen, waiting for a click.
struct Pending {
    ask: String,
    card: u64,
    json: String,
}

pub(super) struct Reports {
    sent: Sent,
    pending: Option<Pending>,
    /// One is being gathered or sent.
    busy: bool,
    asked: u64,
}

impl Reports {
    pub fn new() -> Self {
        // (Tests leave this PC's own count alone.)
        Self { sent: if cfg!(test) { Sent::default() } else { Sent::read() }, pending: None, busy: false, asked: 0 }
    }

    pub fn shown(&self) -> ReportShown {
        match () {
            () if self.sent.enough() => ReportShown::Enough,
            () if self.busy => ReportShown::Busy,
            () => ReportShown::Ready,
        }
    }

    /// One is on screen, to be read.
    pub fn waiting(&self) -> bool {
        self.pending.is_some()
    }
}

impl Controller {
    pub(super) fn send_report(&mut self) -> Reply {
        if self.headless() {
            return Reply::err("headless mode has no popup to show the report in first");
        }
        match self.st.reports.shown() {
            ReportShown::Enough => return Reply::err(format!("{} reports a day is the most that can be sent", perf::PER_DAY)),
            ReportShown::Busy => return Reply::err("a report is already on its way"),
            ReportShown::Ready => {}
        }
        self.st.reports.busy = true;
        self.push_tray();
        let (tx, mic) = (self.events.clone(), self.st.mic.clone());
        // Off this thread: it asks the sound system what the devices are.
        std::thread::spawn(move || {
            let log = crate::log::path().and_then(|p| std::fs::read(p).ok()).unwrap_or_default();
            // A sound system that doesn't answer isn't waited for.
            let (say, said) = std::sync::mpsc::channel();
            std::thread::spawn(move || say.send(fsc_audio::device_kinds(&mic)));
            let (microphone, speaker) = said.recv_timeout(SOUND_WAIT).unwrap_or(("unknown", "unknown"));
            let here = Here { version: env!("CARGO_PKG_VERSION"), microphone, speaker };
            let json = Report::new(&here, &String::from_utf8_lossy(&log)).json();
            let _ = tx.send_blocking(AppEvent::Report(ReportEvent::Gathered(json)));
        });
        Reply::state("the popup shows the report, and asks whether to send it")
    }

    pub(super) fn report_event(&mut self, ev: ReportEvent) {
        self.st.reports.busy = false;
        match ev {
            ReportEvent::Gathered(json) => {
                self.drop_report();
                // Asked for, so it stays up (see `Command::Show`).
                self.st.spot_opened = false;
                // Opened together with the card, not when it was asked for:
                // what's added while the popup is still coming up may not be
                // drawn. (Open but off the screen for a screenshot, it comes
                // back once that's taken.)
                if !self.is_open() {
                    self.show(false);
                }
                self.st.reports.asked += 1;
                let ask = format!("{REPORT_ASK}{}", self.st.reports.asked);
                let card = Card {
                    ask_id: ask.clone(),
                    action: tr("Send this to FSC's developer? This is all of it: nothing you said, and no device names.").into(),
                    below: true,
                    detail: perf::shown(&json),
                    buttons: REPORT_BUTTONS.map(tr).join(","),
                    answered: false,
                    note: String::new(),
                };
                // Above a reply that's still coming, as permission cards are:
                // below it, every line would push the buttons down.
                let reply = self.st.current.as_ref().map(|c| c.reply);
                let id = self.history.insert_card(reply, tr("PERFORMANCE REPORT"), card);
                self.st.reports.pending = Some(Pending { ask, card: id, json });
                self.effects.push(Effect::HistoryShown(true));
                // Not past a permission question: its buttons stay put, and
                // this one comes into view once it's answered.
                self.scroll_to_end(self.st.asks.is_empty());
            }
            ReportEvent::Done(card, result) => {
                if let Ok(outcome) = &result {
                    self.st.reports.sent.note(outcome);
                }
                let note = match &result {
                    Ok(Outcome::Sent) => format!("󰄬 {}", tr("SENT · THANK YOU")),
                    Ok(Outcome::Limit) => format!("󰅖 {}", tr("NOT SENT · TODAY'S LIMIT IS REACHED")),
                    Err(e) => {
                        eprintln!("fsc: couldn't send the performance report: {e}");
                        format!("󰅖 {}", tr("COULDN'T SEND IT · TRY AGAIN LATER"))
                    }
                };
                self.close_report(card, &note);
            }
        }
        self.push_tray();
    }

    /// A click on a card's button, if it's a report's.
    pub(super) fn answer_report(&mut self, ask: &str, label: &str) -> bool {
        if !ask.starts_with(REPORT_ASK) {
            return false;
        }
        let Some(p) = self.st.reports.pending.take_if(|p| p.ask == ask) else { return true };
        if label != REPORT_BUTTONS[0] && label != tr(REPORT_BUTTONS[0]) {
            self.close_report(p.card, &format!("󰅖 {}", tr("NOT SENT")));
            return true;
        }
        self.st.reports.busy = true;
        self.close_report(p.card, tr("SENDING…"));
        self.push_tray();
        let tx = self.events.clone();
        std::thread::spawn(move || {
            // (Never from a test.)
            let result = if cfg!(test) { Err("a test".into()) } else { perf::send(&p.json).map_err(|e| format!("{e:#}")) };
            let _ = tx.send_blocking(AppEvent::Report(ReportEvent::Done(p.card, result)));
        });
        true
    }

    /// The popup is closing, the user has gone on to ask something, or another
    /// report is taking its place: a no.
    pub(super) fn drop_report(&mut self) {
        if let Some(p) = self.st.reports.pending.take() {
            self.close_report(p.card, &format!("󰅖 {}", tr("NOT SENT")));
        }
    }

    fn close_report(&mut self, card: u64, note: &str) {
        self.history.update(card, |b| {
            b.card.buttons.clear();
            b.card.answered = true;
            b.card.note = note.to_string();
        });
    }
}
