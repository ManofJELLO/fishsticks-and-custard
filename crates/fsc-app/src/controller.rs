//! What the popup does, without any toolkit: the assistant's state, the
//! commands, and the agent's and audio engine's events. The Qt side
//! (`qt::bridge`) shows the result: it mirrors `history` through its ops,
//! carries out the `Effect`s, and draws the parts in `draw`.
//!
//! What the popup shows comes from three independent activities, combined by
//! `State::phase()`: voice capture (listening, then transcribing), the agent's
//! turn (thinking, working, responding), and speech playback (speaking).

use std::collections::VecDeque;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

use fsc_audio::{AudioEvent, AudioHandle};
use fsc_core::Phase;
use fsc_core::commands::{self, SpokenCommand};
use fsc_core::agent::{AgentEvent, AgentHandle, Choices, Setting, pretty_model, pretty_tool};
use fsc_core::config::{self as config, Anchor, AgentKind, Config, OnlyMyVoice, PaletteSource, SpeakMode, Style, Surface};
use fsc_core::ipc::{Command, Reply};
use fsc_core::lang::{self, Language, Spoken};
use fsc_core::permission::{self, Answer, PermissionAsk};
use fsc_core::timings::{self, Step};
use fsc_core::ui_text::{fill, tr, upper};

mod asides;
mod reports;
mod updates;
pub use reports::ReportEvent;
#[cfg(test)]
pub(crate) use reports::REPORT_BUTTONS;
pub use updates::UpdateEvent;

use crate::{AppEvent, Asked};
use crate::draw::{Canvas, Frame, dotfont, panel, viz::Viz};
use crate::history::{Card, History, Kind};
use crate::icon::IconState;
use crate::outside;
use crate::platform::notify;
use crate::speech_text::SentenceBuffer;
use crate::style::{self, Palette, Rgb, SystemColors, ThemeMode};
use crate::tray_menu::{self as tray, TrayUpdate};
use crate::wait::Wait;

const MAX_EXCHANGES: usize = 20;

/// How long a spoken question may go without a sound, while the agent looks
/// something up, before fscd says that's what is happening.
const CHECKING_AFTER: Duration = Duration::from_secs(4);

/// Ids of fscd's own questions about the agent's screen tool.
const SCREEN_ASK: &str = "fsc-screen-";
/// What agents call that tool, in lower case.
const SCREEN_TOOL: [&str; 3] = ["look_at_screen", "look at screen", "look at the screen"];

/// The agent's question is about the screen tool (`fsc mcp`'s). By what the
/// tool is called: a command that only mentions it isn't it, or allowing
/// that would allow looking at the screen.
fn is_screen_tool(ask: &PermissionAsk) -> bool {
    if ask.kind != lang::AskKind::Tool {
        // An agent that calls every tool a command: just its name, then.
        let name = ask.detail.as_deref().unwrap_or_default().trim();
        let name = name.strip_prefix("Tool: ").unwrap_or(name);
        return name.ends_with("look_at_screen") && name.chars().all(|c| c.is_ascii_alphanumeric() || "_-./:".contains(c));
    }
    if ask.tool == "Screen" && ask.action == "look at your screen" {
        return true;
    }
    [&ask.tool, &ask.action].iter().any(|t| {
        asides::names_screen_tool(t)
    })
}

/// Before a question in the conversation: whether it was said or typed.
fn prompt_mark(voice: bool) -> &'static str {
    if voice { "󰍬" } else { "›" }
}

pub const STATUS_PITCH: f64 = 3.0;
const STATUS_DOT: f64 = 1.15;
/// A push-to-talk release sooner than this after the press counts as a
/// tap: keep listening and let the VAD decide when you've finished.
const TAP: Duration = Duration::from_millis(350);
/// How long the marker shows a short note ("NOTHING SELECTED"), and one to
/// act on ("COPIED · CTRL+V PASTES").
const MARKER_NOTE: Duration = Duration::from_secs(2);
const MARKER_LONG: Duration = Duration::from_secs(5);
/// Follow-ups in a row that hear nothing before a conversation hangs up.
const MAX_EMPTY_FOLLOW_UPS: u32 = 3;
/// Spoken answers to a permission question that can't be understood before
/// we stop listening for one (the buttons still work).
const MAX_ANSWER_TRIES: u32 = 3;
/// How long "CONVERSATION ENDED" shows before the popup closes itself.
const HANG_UP_CLOSE: Duration = Duration::from_secs(3);
/// The longest a quit waits for the memory save.
const QUIT_WAIT: Duration = Duration::from_secs(30);

/// The status line's height: the dot font's rows, plus a pixel each side.
pub fn status_height() -> f64 {
    ((dotfont::ROWS as f64 * STATUS_PITCH).ceil() + 2.0).round()
}

/// The room the status line keeps for its widest word in the language shown
/// (and the record dot), so a long message beside it can't cut a word off.
pub fn status_width() -> f64 {
    let drawn = dotfont::draws_status();
    let letters = Phase::ALL.iter().map(|p| if drawn { tr(p.label()) } else { p.label() }.chars().count()).max().unwrap_or(0);
    let dots = (letters * (dotfont::COLS + 1)).saturating_sub(1) as f64;
    (STATUS_DOT + 14.0 + dots * STATUS_PITCH + STATUS_DOT + 1.0).ceil()
}

/// Something for the view to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// What the popup's own words are in (`ui_text`): its code.
    Language(&'static str),
    /// Put the popup up; `focus`: and type in its text field.
    Show { focus: bool },
    Hide,
    /// Quit, and start again if `again` (`fsc restart`).
    Quit { again: bool },
    /// The status line's text.
    Meta(String),
    /// The colours changed.
    Palette,
    /// `[ui] anchor` changed: move the popup there.
    Place,
    /// Whether the conversation area shows (it doesn't until there's one).
    HistoryShown(bool),
    /// Show the newest text. `force`: even if you've scrolled up to read.
    Scroll { force: bool },
    /// Drop the highlight in the line last clicked.
    ClearPick,
    Copy(String),
    /// A screenshot is (or isn't) waiting to go with the next question.
    Attached(bool),
    /// What's being said, as it's said, in the text field's place ("": none).
    LiveText(String),
    /// Show the saved conversations in the conversation's place: the list
    /// (empty), or the one in this file.
    Past(String),
    /// The marker (dictating, reading aloud) says this; "" hides it.
    /// `live`: the mic is recording.
    Marker { text: String, live: bool },
    /// Windows, macOS: keep what's on the clipboard, then have the copy keys
    /// pressed (`Controller::press_copy`).
    SaveClipboard,
    /// Windows, macOS: take what the copy keys put on the clipboard, put
    /// back what was there, and read it (`Controller::selection`).
    TakeCopied { serial: i64, allowed: bool },
}

/// A timer the controller set, come due (`AppEvent::Timer`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Timer {
    /// A flashed status message's time is up (unless a newer one replaced it).
    Meta(u64),
    /// "CONVERSATION ENDED" has shown long enough.
    HangUp,
    /// Quit even though the memory save hasn't reported back.
    QuitAnyway,
    /// Windows: time to look for a newer version.
    UpdateCheck,
    /// `CHECKING_AFTER` has passed for this group's question.
    Checking(u64),
    /// A message in the marker has shown long enough (unless replaced).
    Marker(u64),
    /// What kept a waiting prompt is over.
    Waiting,
}

/// Dictating into another app.
struct Dictation {
    started: Instant,
    /// The window it began in (`outside::focused`): it's typed only there.
    target: Option<String>,
    /// It's been heard, and is being made into text.
    heard: bool,
}

/// `State::reading` when it's the selected text being read aloud.
const SELECTION: u64 = u64::MAX;

/// Learning the user's voice (`fsc my-voice learn`).
struct Learning {
    /// The popup line with what to read.
    item: u64,
    /// The speaker model is downloading first.
    fetching: bool,
}

/// "Louder" and "quieter": how much each changes the voice's volume (about
/// 3 dB), and how far it goes.
const VOLUME_STEP: f32 = 1.4;
const VOLUME_RANGE: (f32, f32) = (0.25, 2.5);
/// "Faster" and "slower", likewise for how fast it talks.
const SPEED_STEP: f32 = 1.15;
const SPEED_RANGE: (f32, f32) = (0.5, 2.0);

/// `v` for the config file: 0.87, not 0.8700000047683716.
fn two_places(v: f32) -> f64 {
    format!("{v:.2}").parse().unwrap_or(1.0)
}

/// `v` a step up or down, within `range`, to two places.
fn step(v: f32, up: bool, by: f32, range: (f32, f32)) -> f32 {
    let v = if up { v * by } else { v / by };
    ((v * 100.0).round() / 100.0).clamp(range.0, range.1)
}

/// A permission card's buttons, by their English names.
pub(crate) const BUTTONS: [(&str, Answer); 3] = [("ALLOW", Answer::Once), ("ALWAYS", Answer::Always), ("DENY", Answer::Deny)];

/// What the popup asks the user to read while it learns their voice.
pub(crate) const LEARN_TEXT: &str = "Learning your voice. Read this aloud in your usual voice, from where you usually talk to FSC, \
or say anything you like, in any language, for about 20 seconds:\n\n\
“Every morning I make a cup of tea and look out of the window. Some days the garden is full of birds, and some days \
it rains so hard that I can barely see the fence. I like to plan the day before anyone else is awake: what to cook, \
who to call, and which jobs can wait until tomorrow. When the kettle clicks off, the house starts to wake up too.”\n\n\
Esc stops.";

/// A permission question on screen.
struct OpenAsk {
    ask: PermissionAsk,
    /// Its card in the history.
    card: u64,
}

struct Exchange {
    /// What was asked, and when.
    question: String,
    since: Instant,
    /// Its group in the history, and its reply line.
    group: u64,
    reply: u64,
    text: String,
    /// The most recent "⚙ TOOL" line, so a permission card for the same
    /// tool can replace it instead of repeating it.
    last_tool: Option<(String, u64)>,
    /// `text` has grown since it was last put in the reply line. Streamed
    /// text is shown at most once per pass of the event loop rather than on
    /// every chunk, since each change lays out the whole reply again.
    stale: bool,
    /// The agent started it by itself: no question goes with it.
    unprompted: bool,
    /// The question again, should it have to wait for what the asides do.
    again: Option<Waiting>,
    /// It has waited for them: there's nothing more to wait for.
    waited: bool,
    /// The tool that looks at the screen was called, and hasn't asked yet.
    looks: bool,
    /// Its session has ended meanwhile.
    left: bool,
}

#[derive(Default, Clone, Copy)]
struct Voice {
    stt: bool,
    tts: bool,
    loaded: bool,
}

struct State {
    /// The agent side: Idle / Thinking / Working / Responding / Error.
    claude: Phase,
    listening: Option<Instant>,
    /// What's being listened to has started: someone is talking.
    speech_started: bool,
    transcribing: bool,
    /// The wake phrase was spotted in what's being said, before it's all
    /// been heard: shown as listening, then transcribing.
    spot: Spot,
    /// That spot opened the popup (closed again if it wasn't the phrase).
    spot_opened: bool,
    speaking: bool,

    palette: Palette,
    /// Light/dark from the desktop (tray icon, and the palette fallback).
    theme: ThemeMode,
    /// The desktop's accent colour, when it sets one.
    desktop_accent: Option<Rgb>,
    /// The toolkit palette's colours.
    system: SystemColors,
    /// The GTK theme's colours (Linux, while `palette_source` is GTK).
    gtk: SystemColors,
    /// Where the popup's colours come from (`[ui] palette`).
    palette_source: PaletteSource,
    muted: bool,
    /// `voice.wake_phrase`, as changed by `fsc wake`.
    wake_phrase: String,
    /// `voice.input_device` and `voice.speak`, as changed from the tray.
    mic: String,
    /// That mic is named but not connected (it's waited for).
    mic_missing: bool,
    speak: SpeakMode,
    /// `voice.language` as set (empty: the locale's) and what it comes to.
    language: String,
    spoken: Spoken,
    /// `voice.piper_voice` as set (empty: the language's usual one).
    piper_voice: String,
    /// The voice the audio engine speaks with (when the language changed
    /// and its voice is still downloading, that voice: silent meanwhile).
    voice_name: String,
    /// A voice being switched to once it's downloaded.
    wanted: Option<String>,
    /// A voice chosen that isn't in the list, saved once its download
    /// works (with the `piper_voice` to go back to if it doesn't).
    unsaved: Option<(String, String)>,
    /// The voice in use being downloaded, and how far (percent).
    fetching: Option<(String, u32)>,
    /// Learning the user's voice: the popup line that says what to do, and
    /// whether the speaker model is still downloading first.
    learning: Option<Learning>,
    /// The user's voice is learned.
    my_voice: bool,
    /// The speaker model is downloading (`fetch_speaker`): one at a time.
    speaker_fetching: bool,
    /// What's being said, as the live-text model hears it, while it's shown.
    live: String,
    /// The live-text model is being downloaded: how far.
    live_fetching: Option<u32>,
    /// Windows: a newer version found, or being installed.
    updates: updates::Updates,
    /// The performance report being shown or sent, and how many today.
    reports: reports::Reports,
    /// The audio engine is finding out how fast this PC is.
    analyzing: bool,
    /// That's asked for, but something said is still being written out.
    analyze_waits: bool,
    /// Every voice download running (one per voice: two would write the
    /// same file).
    downloads: Vec<String>,
    /// Say a sample when this voice has loaded (it was just chosen).
    sample_for: Option<String>,
    /// Tell the agent about a language change with the next prompt (its
    /// session started with the old one).
    language_note: Option<String>,
    /// The user talked over the spoken reply: the sentence it was cut off
    /// in, for the agent with the next prompt.
    cut_off: Option<String>,
    model: String,
    /// The agent answering, and which are installed (`AgentKind::ALL` order).
    agent: AgentKind,
    agents: [bool; AgentKind::ALL.len()],
    /// The models and modes the agent offers.
    choices: Choices,
    /// The running session keeps long-term memory.
    memory_on: bool,
    menu_sent: Option<tray::MenuState>,
    voice: Voice,
    viz: Viz,
    /// Seconds of animation shown (the status line's blink keeps time by it).
    clock: f64,
    current: Option<Exchange>,
    /// Where the wait for the answer goes, for the log.
    wait: Option<Wait>,
    /// When the last thing said had been heard, and was to be transcribed.
    heard_at: Option<Instant>,
    /// The current prompt was spoken, so the reply should be too.
    voice_turn: bool,
    sentences: SentenceBuffer,
    /// A two-way voice conversation is open: the mic stays live (headset in
    /// its two-way profile) and we listen again after each reply, until the
    /// popup is closed.
    conversation: bool,
    /// Speech handed to the engine that hasn't finished playing yet.
    speech_pending: bool,
    /// The reply being read aloud because its speaker was clicked, or
    /// `SELECTION`. Other speech waits until it's done or stopped.
    reading: Option<u64>,
    dictating: Option<Dictation>,
    /// Counts the marker's messages (`Timer::Marker`).
    marker_gen: u64,
    /// Stops sent to the audio engine and not yet carried out. Until they
    /// are, its speaking events are about the speech being cut off.
    stops_out: u32,
    /// Cancelled listens likewise: until the engine has carried them out,
    /// what it hears is what was called off.
    cancels_out: u32,
    /// The current listen was started automatically after a reply.
    follow_up: bool,
    /// Consecutive follow-ups that heard nothing (stops runaway re-listening).
    empty_follow_ups: u32,
    /// The agent session has exchanges since it started (worth saving).
    session_dirty: bool,
    /// The session's conversation, as it's saved (`[history] save`).
    saved: Option<fsc_core::conversations::Conversation>,
    /// A screenshot (`fsc look`) waiting to go with the next question.
    attached: Option<fsc_core::agent::Image>,
    /// The popup was taken off the screen for a screenshot.
    hid_for_capture: bool,
    /// The agent's tool waits for this question about looking at the screen.
    screen_ask: Option<(String, tokio::sync::oneshot::Sender<Result<bool, String>>)>,
    /// When the user last allowed the agent's own question about that tool.
    screen_allowed_at: Option<Instant>,
    next_screen_ask: u64,
    /// `[context] window`: the window the user was in, and the text they'd
    /// selected, as the popup opened.
    outside: (Option<crate::screen::Window>, Option<String>),
    last_activity: Option<Instant>,
    /// A session's memory update was requested and hasn't reported back.
    memory_saving: bool,
    /// Quit requested; waiting for the memory save to finish.
    quitting: bool,
    /// It's quitting to start again.
    restarting: bool,
    /// Prompts that arrived while the agent was busy, oldest first. Each is
    /// sent once the turn before it, and its speech, are over.
    waiting: VecDeque<Waiting>,
    /// The last few given to the agent as part of its work, should it be too
    /// late for that (`AgentEvent::NotAdded`).
    added: VecDeque<Waiting>,
    /// Questions worked on beside the main one (`asides`), oldest first, and
    /// how many there have been.
    asides: Vec<asides::Aside>,
    asides_made: u64,
    /// What they need permission for, to be asked when it can be.
    aside_asks: VecDeque<PermissionAsk>,
    /// Their answers still to be told.
    ready: VecDeque<asides::Ready>,
    /// What the voice was given since it last fell silent, in order.
    told: Vec<asides::Told>,
    /// The main reply's sentences held back while an aside asks for
    /// permission, with its place in the history.
    held: Vec<(String, u64)>,
    /// The reply last heard (or shown, if it wasn't spoken): "say that again".
    last_told: Option<u64>,
    /// The aside that wants to look at the screen (`screen_ask`), if one does.
    screen_from: Option<u64>,
    /// What's being spoken began with one of those, not the main reply.
    beside_speaks: bool,
    /// Questions and answers: the last few, for the asides, and theirs the
    /// main session doesn't know of yet.
    recent: VecDeque<(String, String)>,
    beside: Vec<(String, String)>,
    /// How often in a row it couldn't listen while the agent works.
    deaf: u32,
    /// What's being listened to (or transcribed) began while the agent was
    /// at work: it's more for the agent, not an answer or an interruption.
    along: bool,
    /// The turn under way has been told to stop.
    stopping: bool,
    /// Permission questions waiting for an answer, oldest first.
    asks: Vec<OpenAsk>,
    /// Spoken replies to the current question that weren't yes/always/no.
    answer_tries: u32,
    /// Last state sent to the tray, to skip redundant re-renders.
    tray_sent: Option<IconState>,
    /// A flashed message is showing; its timer is the latest `meta_gen`.
    meta_flashing: bool,
    meta_gen: u64,
}

impl State {
    /// It would hear the user, but what it's doing is the agent's work.
    fn ear_open(&self) -> bool {
        self.listening.is_some() && self.along && self.follow_up && !self.speech_started
    }

    fn phase(&self) -> Phase {
        // Learning the user's voice records them too: the tray's red dot.
        let dictating = self.dictating.as_ref().map(|d| d.heard);
        if (self.listening.is_some() && !self.ear_open())
            || self.spot == Spot::Hearing
            || self.learning.as_ref().is_some_and(|l| !l.fetching)
            || dictating == Some(false)
        {
            Phase::Listening
        } else if self.transcribing || self.spot == Spot::Finishing || dictating == Some(true) {
            Phase::Transcribing
        } else if self.speaking {
            Phase::Speaking
        } else if !self.claude.busy() && self.asides_running() > 0 {
            Phase::Working
        } else {
            self.claude
        }
    }
}

/// A line across the conversation, with the time.
fn divider(text: &str) -> String {
    format!("— {text} · {} —", crate::log::now("%H:%M"))
}

/// A prompt waiting for the agent.
#[derive(Clone)]
struct Waiting {
    text: String,
    voice: bool,
    /// Said in a conversation (or outside one) that's still going on, so
    /// the reply is spoken.
    speak: bool,
    /// The user said it over a reply, which got this far.
    cut: Option<String>,
    image: Option<fsc_core::agent::Image>,
    /// Where it's shown, and the note there that it's waiting.
    group: u64,
    note: Option<u64>,
    /// It needs what's before it to be done: the agent's turn, and the
    /// asides up to this one. Not to be asked beside those.
    in_turn: Option<u64>,
}

/// For the agent: where the user cut its speech off.
fn cut_note(cut: &str) -> String {
    format!(
        "(The user talked over your spoken reply, which stopped it while it was saying: \"{}\". \
         They haven't heard the rest.)\n\n",
        cut.trim()
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Spot {
    #[default]
    None,
    /// Still being said.
    Hearing,
    /// Said; being heard in full.
    Finishing,
    /// The popup was closed while it was heard: a "no". The audio engine
    /// still finishes it (Transcribing, then Wake or WakeDropped), and none
    /// of that may show or reopen the popup.
    Closed,
}

pub struct Controller {
    pub cfg: Config,
    claude: AgentHandle,
    asides_from: asides::StartAside,
    /// The time, for the agent.
    now: fn() -> String,
    audio: AudioHandle,
    tray_tx: mpsc::UnboundedSender<TrayUpdate>,
    /// For work done off the UI thread (timers, downloads) to report back.
    events: async_channel::Sender<AppEvent>,
    st: State,
    pub history: History,
    effects: Vec<Effect>,
    /// The accent pinned in the config (hex), overriding the desktop's.
    accent_pin: Option<Rgb>,
    /// The tray icon sits on a bar that's black in light mode too (GNOME's),
    /// and the config doesn't say which icon it wants.
    black_bar: bool,
    /// The popup is up, or, headless, a voice session is running.
    open: bool,
    /// The text field is empty (the view says when that changes).
    entry_empty: bool,
    /// A flush of streamed text is on its way; `scroll_force`: and it should
    /// scroll even if you've scrolled up.
    flush_pending: bool,
    scroll_force: bool,
    /// The status line's text, to say again when a flash is over.
    meta: String,
    /// The command being carried out: when and where it was asked.
    asked: Option<Asked>,
    /// The popup was asked to come up, and isn't on screen yet.
    showing: Option<Asked>,
}

impl Controller {
    pub fn new(
        cfg: Config,
        palette: Palette,
        accent_pin: Option<Rgb>,
        claude: AgentHandle,
        audio: AudioHandle,
        tray_tx: mpsc::UnboundedSender<TrayUpdate>,
        events: async_channel::Sender<AppEvent>,
    ) -> Self {
        let model = pretty_model(&cfg.model_hint());
        let (agent, agents) = (cfg.agent.backend, AgentKind::ALL.map(|k| cfg.available(k)));
        let memory_on = cfg.memory();
        let palette_source = if cfg!(target_os = "linux") { cfg.ui.palette } else { PaletteSource::Qt };
        let wake_phrase = cfg.voice.wake_phrase.clone();
        // Muted is the wake word turned off in the config, so it lasts.
        let muted = !cfg.voice.wake_word;
        let (mic, speak) = (cfg.voice.input_device.clone(), cfg.voice.speak);
        let (language, spoken, piper_voice, voice_name) =
            (cfg.voice.language.clone(), cfg.voice.spoken(), cfg.voice.piper_voice.clone(), cfg.voice.voice());
        let mut sentences = SentenceBuffer::default();
        sentences.set_language(spoken.language());
        fsc_core::ui_text::set_language(spoken.code);
        let viz = Viz::new(&cfg.ui);
        #[cfg(target_os = "linux")]
        let black_bar = cfg.ui.theme == fsc_core::config::ThemePref::Auto
            && crate::theme::black_bar(&std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default());
        #[cfg(not(target_os = "linux"))]
        let black_bar = false;
        let tx = events.clone();
        let asides_from: asides::StartAside = Box::new(move |cfg, id| {
            let tx = tx.clone();
            AgentHandle::spawn(cfg, cfg.home(), move |e| {
                let _ = tx.try_send(AppEvent::Aside(id, e));
            })
        });
        let mut c = Controller {
            cfg,
            claude,
            asides_from,
            now: || jiff::ZonedDateTime::now().strftime("%A, %B %-d, %Y, %-I:%M %p %Z").to_string(),
            audio,
            tray_tx,
            events,
            st: State {
                claude: Phase::Idle,
                listening: None,
                speech_started: false,
                transcribing: false,
                spot: Spot::None,
                spot_opened: false,
                speaking: false,
                theme: palette.mode,
                palette,
                desktop_accent: None,
                system: SystemColors::default(),
                gtk: SystemColors::default(),
                palette_source,
                muted,
                wake_phrase,
                mic,
                mic_missing: false,
                speak,
                language,
                spoken,
                piper_voice,
                voice_name,
                fetching: None,
                learning: None,
                my_voice: fsc_audio::voice_learned().is_some(),
                speaker_fetching: false,
                live: String::new(),
                live_fetching: None,
                updates: updates::Updates::default(),
                reports: reports::Reports::new(),
                analyzing: false,
                analyze_waits: false,
                wanted: None,
                unsaved: None,
                downloads: Vec::new(),
                sample_for: None,
                language_note: None,
                cut_off: None,
                model,
                agent,
                agents,
                choices: Choices::default(),
                memory_on,
                menu_sent: None,
                voice: Voice::default(),
                viz,
                clock: 0.0,
                current: None,
                wait: None,
                heard_at: None,
                voice_turn: false,
                sentences,
                conversation: false,
                speech_pending: false,
                reading: None,
                dictating: None,
                marker_gen: 0,
                stops_out: 0,
                cancels_out: 0,
                follow_up: false,
                empty_follow_ups: 0,
                session_dirty: false,
                saved: None,
                attached: None,
                hid_for_capture: false,
                screen_ask: None,
                screen_allowed_at: None,
                next_screen_ask: 0,
                outside: (None, None),
                last_activity: None,
                memory_saving: false,
                quitting: false,
                restarting: false,
                waiting: VecDeque::new(),
                added: VecDeque::new(),
                asides: Vec::new(),
                asides_made: 0,
                aside_asks: VecDeque::new(),
                ready: VecDeque::new(),
                told: Vec::new(),
                held: Vec::new(),
                last_told: None,
                screen_from: None,
                beside_speaks: false,
                recent: VecDeque::new(),
                beside: Vec::new(),
                deaf: 0,
                along: false,
                stopping: false,
                asks: Vec::new(),
                answer_tries: 0,
                tray_sent: None,
                meta_flashing: false,
                meta_gen: 0,
            },
            history: History::default(),
            effects: Vec::new(),
            accent_pin,
            black_bar,
            open: false,
            entry_empty: true,
            flush_pending: false,
            scroll_force: false,
            meta: String::new(),
            asked: None,
            showing: None,
        };
        c.restore_meta();
        c.use_palette_source();
        c.start_updates();
        c
    }

    /// What the view has to do since it last asked.
    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    pub fn palette(&self) -> Palette {
        self.st.palette
    }

    pub fn meta(&self) -> &str {
        &self.meta
    }

    /// A prompt is out and its reply not yet finished.
    pub fn in_turn(&self) -> bool {
        self.st.current.is_some()
    }

    /// A voice is loaded, so a reply's speaker can read it.
    pub fn can_speak(&self) -> bool {
        self.st.voice.tts
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    fn headless(&self) -> bool {
        self.cfg.ui.surface == Surface::Headless
    }

    /// Wait `after`, then come back with `t` (as `AppEvent::Timer`).
    fn timer(&self, after: Duration, t: Timer) {
        let tx = self.events.clone();
        tokio::spawn(async move {
            tokio::time::sleep(after).await;
            let _ = tx.send(AppEvent::Timer(t)).await;
        });
    }

    // --- events -----------------------------------------------------------

    pub fn handle(&mut self, ev: AppEvent) {
        match ev {
            AppEvent::Command(cmd, reply, asked) => {
                // `fsc restart` is only asked about here: `server` sends it
                // again once the answer is out.
                let r = if cmd == Command::Restart && reply.is_some() { self.may_restart() } else { self.command_from(cmd, asked) };
                if let Some(tx) = reply {
                    let _ = tx.send(r);
                }
            }
            AppEvent::Agent(e) => self.agent_event(e),
            AppEvent::Aside(id, e) => self.aside_event(id, e),
            AppEvent::Capture(c) => self.capture_event(c),
            AppEvent::Audio(e) => self.audio_event(e),
            AppEvent::VoiceFetch { voice, progress } => self.voice_fetch(voice, progress),
            AppEvent::SpeakerFetch(progress) => self.speaker_fetch(progress),
            AppEvent::LiveFetch(progress) => self.live_fetch(progress),
            AppEvent::Dictation(outcome, text) => self.dictation_done(outcome, text),
            AppEvent::Selection(r) => self.selection(r),
            AppEvent::Copied { serial, allowed } => self.effects.push(Effect::TakeCopied { serial, allowed }),
            AppEvent::Update(e) => self.update_event(e),
            AppEvent::Report(e) => self.report_event(e),
            AppEvent::Theme(mode) => self.set_theme(mode),
            AppEvent::Accent(c) => {
                self.st.desktop_accent = c;
                self.refresh_palette();
            }
            AppEvent::GtkColors(c) => {
                self.st.gtk = c;
                self.refresh_palette();
            }
            AppEvent::Timer(t) => self.timer_due(t),
            AppEvent::IdleTick => self.tick_idle(),
            AppEvent::MicName(name) => self.flash_meta(&short_meta(&fill("MIC: {name}", &[("name", &name.to_uppercase())]))),
            AppEvent::Flush => self.flush(),
            // The Qt tray's, taken by the bridge before they get here.
            AppEvent::Tray(_) | AppEvent::TrayMics(_) => {}
        }
    }

    fn timer_due(&mut self, t: Timer) {
        match t {
            Timer::Meta(n) => {
                if n == self.st.meta_gen {
                    self.st.meta_flashing = false;
                    self.restore_meta();
                }
            }
            Timer::Marker(n) => {
                if n == self.st.marker_gen {
                    self.marker("", false);
                }
            }
            Timer::Waiting => _ = self.send_waiting(),
            Timer::HangUp => {
                let st = &self.st;
                let idle = !st.conversation
                    && st.listening.is_none()
                    && st.learning.is_none()
                    && !st.transcribing
                    && !st.claude.busy()
                    && st.asides_running() == 0
                    && !st.speaking
                    && !st.speech_pending
                    // The wake phrase being said, or a screenshot to ask about.
                    && !matches!(st.spot, Spot::Hearing | Spot::Finishing)
                    && st.attached.is_none()
                    && !st.hid_for_capture
                    && !st.reports.waiting();
                if idle && self.entry_empty && self.is_open() {
                    self.hide();
                }
            }
            Timer::QuitAnyway => self.effects.push(Effect::Quit { again: self.st.restarting }),
            Timer::UpdateCheck => self.update_timer(),
            Timer::Checking(group) => {
                if self.st.current.as_ref().is_some_and(|c| c.group == group)
                    && let Some(w) = &mut self.st.wait
                {
                    w.due = true;
                    self.say_checking();
                }
            }
        }
    }

    /// `command`, for the log's timings knowing when and where it was asked.
    pub fn command_from(&mut self, cmd: Command, asked: Asked) -> Reply {
        self.asked = Some(asked);
        let r = self.command(cmd);
        self.asked = None;
        r
    }

    pub fn command(&mut self, cmd: Command) -> Reply {
        match cmd {
            // Headless has nothing to show: the tray click talks or hangs up.
            Command::Toggle if self.headless() => {
                if self.is_open() { self.hide() } else { self.listen() }
            }
            Command::Toggle => {
                if self.is_open() { self.hide() } else { self.show(true) }
            }
            Command::Show => {
                self.st.spot_opened = false; // asked for: it stays
                self.show(false);
            }
            Command::Hide => self.hide(),
            Command::Type if self.headless() => {
                return Reply::err("headless mode has no text field: use `fsc ask \"…\"` or talk");
            }
            Command::Type => {
                self.st.spot_opened = false;
                self.show(true);
            }
            Command::Listen => self.listen(),
            Command::Stop => self.stop(),
            Command::Release => self.release(),
            Command::Dictate => self.dictate(),
            Command::Read => self.read(),
            Command::Ask { text } => {
                if !self.ask(&text, false) {
                    return Reply::err("busy: a reply is still in progress (fsc stop to interrupt)");
                }
            }
            Command::Allow { .. } | Command::Deny => {
                let Some(id) = self.st.asks.first().map(|a| a.ask.id.clone()) else {
                    return Reply::err("nothing is waiting for permission");
                };
                let answer = match cmd {
                    Command::Allow { always: true } => Answer::Always,
                    Command::Allow { always: false } => Answer::Once,
                    _ => Answer::Deny,
                };
                self.answer_ask(&id, answer);
            }
            Command::New => self.new_conversation(),
            Command::Mute { on } => {
                self.st.muted = on.unwrap_or(!self.st.muted);
                let muted = self.st.muted;
                self.audio.set_wake_enabled(!muted);
                self.cfg.voice.wake_word = !muted;
                self.flash_meta(if muted { tr("WAKE WORD MUTED") } else { tr("WAKE WORD ON") });
                self.push_tray();
                let said = if muted { "wake word muted" } else { "wake word on" };
                if let Err(e) = Config::save_value("voice", "wake_word", !muted) {
                    return Reply::state(format!("{said} until fscd restarts (not saved: {e:#})"));
                }
            }
            Command::Wake { phrase: None } => return Reply::state(self.st.wake_phrase.clone()),
            Command::Wake { phrase: Some(phrase) } => return self.set_wake_phrase(&phrase),
            Command::Status => {
                let mut s = self.st.phase().label().to_lowercase();
                if self.st.muted {
                    s.push_str(" (muted)");
                }
                return Reply::state(s);
            }
            Command::Memory => {
                let dir = self.cfg.memory_dir();
                let path = fsc_core::memory::path(&dir);
                let facts = fsc_core::memory::load(&dir);
                return Reply::state(if facts.is_empty() {
                    "(nothing remembered yet)".to_string()
                } else {
                    format!("{}\n({})", facts.join("\n"), path.display())
                });
            }
            Command::Forget => {
                // They know what's to be forgotten.
                self.stop_asides();
                self.leave_asides(false);
                self.claude.forget();
                self.add_divider(tr("MEMORY CLEARED"));
                let st = &mut self.st;
                st.session_dirty = false;
                st.last_activity = None;
                // Forgetting cancels any save in flight; it won't report back.
                st.memory_saving = false;
            }
            Command::Agent { backend: None } => return Reply::state(self.st.agent.key()),
            Command::Agent { backend: Some(name) } => {
                let Some(kind) = AgentKind::from_key(&name) else {
                    return Reply::err(format!("no agent called {name:?}: try {}", AgentKind::all_keys()));
                };
                return self.switch_agent(kind);
            }
            Command::Model { value } => return self.set_choice(Setting::Model, value),
            Command::Mode { value } => return self.set_choice(Setting::Mode, value),
            Command::Mic { name } => return self.set_mic(name),
            Command::Speak { mode } => return self.set_speak(mode),
            Command::LiveText { on } => return self.set_live_text(on),
            Command::Palette { source } => return self.set_palette(source),
            Command::Style { name } => return self.set_style(name),
            Command::Position { anchor } => return self.set_position(anchor),
            Command::Settings => return self.open_settings(),
            // The server takes these (they wait on the screenshot).
            Command::Look | Command::Capture { .. } => return Reply::err("send it over the control socket (`fsc look`)"),
            Command::Past { .. } if self.headless() => return Reply::err("headless mode has no popup: use `fsc history`"),
            Command::Past { number } => {
                let all = fsc_core::conversations::list(&fsc_core::conversations::dir(&self.cfg));
                if all.is_empty() && !self.cfg.history.save {
                    return Reply::err("conversations aren't being saved: set `save = true` in [history] and restart");
                }
                let path = match number {
                    None => String::new(),
                    Some(n) => match n.checked_sub(1).and_then(|i| all.get(i)) {
                        Some(c) => c.path.display().to_string(),
                        None => return Reply::err(format!("there's no conversation {n}; `fsc history` lists {}", all.len())),
                    },
                };
                self.show(false);
                self.effects.push(Effect::Past(path));
            }
            Command::Language { code } => return self.set_language(code),
            Command::Voice { name } => return self.set_voice(name),
            Command::MyVoice { action } => return self.my_voice(action.as_deref()),
            Command::Update { install } => return self.update_command(install),
            Command::SendReport => return self.send_report(),
            Command::Analyze => return self.analyze(),
            Command::Speed { percent } => return self.set_speed(percent),
            Command::Restart => return self.restart(),
            Command::Quit => {
                self.st.restarting = false; // asked for after a restart, it's this that counts
                self.quit();
            }
        }
        Reply::ok()
    }

    fn agent_event(&mut self, e: AgentEvent) {
        match e {
            AgentEvent::Ready { model, .. } => {
                if !model.is_empty() {
                    self.st.model = pretty_model(&model);
                    self.restore_meta();
                }
            }
            AgentEvent::TurnStarted => self.unprompted_turn(),
            AgentEvent::NotAdded(text) => self.not_added(&text),
            AgentEvent::TextDelta(t) => {
                // (An aside's question goes first.)
                if self.st.claude != Phase::Responding && !self.aside_asking() {
                    self.set_claude(Phase::Responding);
                }
                // (What still comes of a reply that was stopped isn't spoken.)
                let speak = self.should_speak() && !self.st.stopping;
                let st = &mut self.st;
                st.viz.kick(0.25 + t.len() as f32 * 0.03);
                if let Some(cur) = st.current.as_mut() {
                    cur.text.push_str(&t);
                    cur.stale = true;
                }
                let ready = if speak { st.sentences.push(&t) } else { Vec::new() };
                if !ready.is_empty() || (!speak && !t.trim().is_empty()) {
                    self.answer_begins(speak);
                }
                if let Some(reply) = self.st.current.as_ref().map(|c| c.reply) {
                    for s in ready {
                        self.say(s, reply);
                    }
                }
                self.scroll_to_end(false);
            }
            AgentEvent::ToolUse { name } => {
                // What it said it's about to do is to be heard now, not once
                // it's done: nothing more comes to end that sentence with.
                if self.should_speak()
                    && let Some(reply) = self.st.current.as_ref().map(|c| c.reply)
                    && let Some(rest) = self.st.sentences.flush()
                {
                    self.answer_begins(true);
                    self.say(rest, reply);
                }
                if self.st.asks.is_empty() {
                    self.set_claude(Phase::Working);
                }
                if let Some(cur) = self.st.current.as_mut() {
                    cur.looks |= asides::names_screen_tool(&name);
                }
                if let Some(reply) = self.st.current.as_ref().map(|c| c.reply) {
                    let tool = pretty_tool(&name);
                    let id = self.history.insert_before(reply, Kind::Tool, &format!("󰒓  {}", tool.to_uppercase()));
                    if let (Some(cur), Some(id)) = (self.st.current.as_mut(), id) {
                        cur.last_tool = Some((tool, id));
                    }
                }
                self.say_checking();
                self.scroll_to_end(false);
            }
            AgentEvent::ToolRuns { id, kind } => {
                if let Some(w) = &mut self.st.wait {
                    w.tool_runs(id, kind, Instant::now());
                }
            }
            AgentEvent::ToolsDone(ids) => {
                if let Some(w) = &mut self.st.wait {
                    ids.iter().for_each(|id| w.tool_ends(id, Instant::now()));
                }
            }
            AgentEvent::Permission(ask) => self.on_permission(ask),
            AgentEvent::PermissionClosed { id } => {
                if self.close_ask(&id, &format!("— {}", tr("WITHDRAWN"))) {
                    self.next_ask();
                }
            }
            AgentEvent::TurnDone { ok, interrupted, error } => {
                // Questions still open when the turn ends were never answered.
                let open: Vec<String> = self.st.asks.iter().map(|a| a.ask.id.clone()).filter(|id| self.aside_of(id).is_none()).collect();
                let mut next = false;
                for id in open {
                    next |= self.close_ask(&id, &format!("— {}", tr("NOT ANSWERED")));
                }
                let rest = if ok && !interrupted { self.st.sentences.flush() } else { None };
                self.st.sentences.clear();
                if !ok || interrupted {
                    self.st.held.clear();
                }
                if let Some(cur) = self.st.current.as_mut().filter(|c| c.waited && asides::waits(&c.text)) {
                    // There's nothing to wait for: that's no answer.
                    cur.text = asides::unmarked(&cur.text).to_string();
                    cur.stale = true;
                }
                self.show_current();
                let mut cur = self.st.current.take();
                if ok && !interrupted && let Some(waits) = cur.take_if(|c| c.again.is_some() && asides::waits(&c.text)) {
                    self.wait_for_asides(waits);
                }
                if let Some(rest) = rest
                    && let Some(cur) = &cur
                    && self.should_speak()
                {
                    self.answer_begins(true);
                    self.say(rest, cur.reply);
                }
                if let Some(w) = &mut self.st.wait {
                    w.ends(Instant::now());
                }
                self.log_wait();
                if let Some(cur) = &cur {
                    let note = if interrupted { Some(format!("({})", tr("stopped"))) } else { error.as_ref().map(|e| format!("! {e}")) };
                    self.record_answer(&cur.text, note, cur.unprompted);
                    if !cur.text.trim().is_empty() {
                        self.st.last_told = Some(cur.reply);
                        if !cur.unprompted && !cur.left {
                            self.remember(&cur.question, &cur.text);
                        }
                    }
                    self.history.update(cur.reply, |b| b.finished = true);
                    if cur.text.trim().is_empty() {
                        self.history.set_visible(cur.reply, false);
                    }
                    if interrupted {
                        self.history.append_to_group(cur.group, Kind::Note, &format!("— {}", tr("STOPPED")));
                    } else if ok && cur.text.trim().is_empty() && !cur.unprompted {
                        // Some agents end a turn silently, e.g. after a refusal.
                        self.history.append_to_group(cur.group, Kind::Note, &format!("— {}", tr("NO REPLY")));
                    }
                    if let Some(err) = &error {
                        self.history.append_to_group(cur.group, Kind::Error, &format!("! {err}"));
                    }
                }
                self.st.stopping = false;
                // (An aside may still be asking.)
                self.set_claude(match (self.st.asks.is_empty(), ok) {
                    (false, _) => Phase::Asking,
                    (_, true) => Phase::Idle,
                    _ => Phase::Error,
                });
                if next && !self.st.asks.is_empty() {
                    self.next_ask();
                }
                // Not `session_dirty`: that's set when a prompt is sent, since
                // a rotation also ends (interrupts) the turn it cuts short.
                self.st.last_activity = Some(Instant::now());
                self.scroll_to_end(false);

                let spoken = self.st.voice_turn && self.should_speak();
                self.maybe_release_mic();
                if ok
                    && !interrupted
                    && !spoken
                    && (!self.is_open() || self.headless())
                    && self.cfg.ui.notify_when_hidden
                    && let Some(cur) = cur
                {
                    notify(&cur.text);
                }
                self.maybe_follow_up();
            }
            AgentEvent::Exited { reason } => {
                eprintln!("fsc: {reason}");
            }
            AgentEvent::MemorySaved { ok, facts, error } => {
                self.st.memory_saving = false;
                if ok {
                    self.flash_meta(&fill("MEMORY UPDATED · {n} FACTS", &[("n", &facts.to_string())]));
                } else {
                    eprintln!("fsc: memory not updated: {}", error.unwrap_or_default());
                    self.flash_meta(tr("MEMORY NOT UPDATED"));
                }
                if self.st.quitting {
                    self.effects.push(Effect::Quit { again: self.st.restarting });
                }
            }
            AgentEvent::Forgotten => self.flash_meta(tr("MEMORY CLEARED")),
            AgentEvent::Notice(text) => {
                eprintln!("fsc: {text}");
                self.flash_meta_for(&text.to_uppercase(), Duration::from_secs(6));
            }
            AgentEvent::Choices(c) => {
                if let Some(m) = &c.model
                    && !m.current.is_empty()
                {
                    let name = m.current_name();
                    self.st.model = if name == m.current { pretty_model(name) } else { name.to_uppercase() };
                }
                self.st.choices = c;
                if !self.st.meta_flashing {
                    self.restore_meta();
                }
                self.push_tray();
            }
        }
    }

    fn audio_event(&mut self, e: AudioEvent) {
        self.heard_event(e);
        self.begin_analysis();
    }

    fn heard_event(&mut self, e: AudioEvent) {
        if let AudioEvent::Cancelled = e {
            self.st.cancels_out = self.st.cancels_out.saturating_sub(1);
            if self.st.cancels_out == 0 {
                self.send_waiting();
            }
            return;
        }
        // Heard before a cancel reached the engine: not what's listened to
        // now (it can be seconds late on a slow PC, transcribing).
        if self.st.cancels_out > 0
            && matches!(
                e,
                AudioEvent::Transcribing
                    | AudioEvent::Transcript(_)
                    | AudioEvent::Dictated(_)
                    | AudioEvent::NobodySpoke
                    | AudioEvent::Live(_)
                    | AudioEvent::MicLive
                    | AudioEvent::MicWaiting
                    | AudioEvent::SpeechStarted
                    | AudioEvent::TooQuiet
                    | AudioEvent::OtherVoice
                    | AudioEvent::GaveWay
            )
        {
            return;
        }
        // Dictating: the popup isn't part of it, only the marker.
        if let Some(d) = self.st.dictating.as_mut() {
            match e {
                AudioEvent::MicWaiting => return self.marker(tr("WAITING FOR MIC…"), true),
                AudioEvent::MicLive => return self.marker(tr("DICTATING"), true),
                AudioEvent::Transcribing => {
                    d.heard = true;
                    self.marker(tr("TYPING…"), false);
                    return self.refresh();
                }
                AudioEvent::Spectrum(_) | AudioEvent::SpeechStarted | AudioEvent::TooQuiet | AudioEvent::OtherVoice => return,
                _ => {}
            }
        }
        match e {
            AudioEvent::Cancelled => {} // above
            AudioEvent::Dictated(text) => self.dictated(text),
            AudioEvent::Ready { stt, tts, missing_models, cpu_fallback } => {
                self.st.voice = Voice { stt, tts, loaded: true };
                self.fetch_live();
                let voice = self.st.voice_name.clone();
                if missing_models && !fsc_core::models::has_voice(&voice) && stt {
                    // Only the voice is missing (a new language, or the
                    // locale's after an update): fetch it now.
                    self.fetch_voice(&voice);
                } else if missing_models {
                    self.flash_meta(tr("MODELS MISSING · FSC FETCH-MODELS"));
                } else if cpu_fallback {
                    self.flash_meta_for(tr("NO FAST GPU · USING A SMALLER SPEECH MODEL"), Duration::from_secs(10));
                }
            }
            AudioEvent::Analyzed(on_gpu) => {
                self.st.analyzing = false;
                self.st.voice.stt = on_gpu.is_some();
                let said = match on_gpu {
                    Some(true) => tr("ANALYZED · SPEECH RUNS ON THE GPU"),
                    Some(false) => tr("ANALYZED · SPEECH RUNS ON THE PROCESSOR"),
                    None => tr("MODELS MISSING · FSC FETCH-MODELS"),
                };
                self.flash_meta_for(said, Duration::from_secs(10));
                self.push_tray();
            }
            AudioEvent::Voice { voice, ok } => {
                let st = &mut self.st;
                if voice != st.voice_name {
                    return; // superseded by another choice
                }
                st.voice.tts = ok;
                let sample = (ok && st.sample_for.as_deref() == Some(voice.as_str())).then(|| {
                    st.sample_for = None;
                    st.spoken.language().phrases.sample
                });
                if let Some(sample) = sample {
                    // Just chosen: let it say hello, whatever `speak` is set to.
                    self.audio.speak(sample);
                } else if !ok && self.st.fetching.is_none() {
                    self.flash_meta_for(&fill("VOICE {name} UNAVAILABLE", &[("name", &voice.to_uppercase())]), Duration::from_secs(6));
                }
                self.push_tray();
            }
            AudioEvent::Spectrum(bands) => {
                self.st.viz.set_spectrum(Some(bands));
            }
            AudioEvent::MicWaiting | AudioEvent::MicLive if self.st.ear_open() => {}
            AudioEvent::MicWaiting => self.flash_meta_for(tr("WAITING FOR MIC…"), Duration::from_secs(15)),
            AudioEvent::MicLive => {
                if !self.st.asks.is_empty() {
                    self.flash_meta_for(choices(lang::english()).1, Duration::from_secs(8));
                } else if self.st.follow_up {
                    self.flash_meta_for(tr("GO AHEAD · ESC ENDS CONVERSATION"), Duration::from_secs(5));
                } else {
                    self.flash_meta(tr("SPEAK NOW"));
                }
            }
            AudioEvent::SpeechStarted => {
                self.st.speech_started = true;
                self.st.deaf = 0;
                if self.st.along {
                    self.refresh();
                }
            }
            AudioEvent::GaveWay => {
                // (With the talk key pressed meanwhile, it's listening again.)
                if self.st.listening.is_some() && self.st.follow_up {
                    self.st.listening = None;
                    self.st.along = false;
                    self.st.viz.set_spectrum(None);
                    self.refresh();
                }
            }
            // Someone else in the room, while the agent works: no news.
            AudioEvent::TooQuiet | AudioEvent::OtherVoice if self.st.along && self.st.follow_up => {
                self.st.speech_started = false;
                self.refresh();
            }
            AudioEvent::Live(text) => {
                let hearing = self.st.listening.is_some() || self.st.spot == Spot::Hearing;
                if hearing && text != self.st.live {
                    self.st.live = text.clone();
                    self.effects.push(Effect::LiveText(text));
                }
            }
            // Or someone else is talking; the user can't tell which it took
            // them for otherwise.
            AudioEvent::TooQuiet => {
                self.st.speech_started = false;
                self.flash_meta_for(tr("IGNORING A QUIET VOICE · SPEAK UP"), Duration::from_secs(5));
            }
            AudioEvent::OtherVoice => {
                self.st.speech_started = false;
                self.flash_meta_for(tr("IGNORING ANOTHER VOICE"), Duration::from_secs(5));
            }
            AudioEvent::Learning(id, pct) => {
                if self.st.learning.as_ref().is_some_and(|l| l.item == id) {
                    self.flash_meta_for(&fill("LEARNING YOUR VOICE · {pct}%", &[("pct", &pct.to_string())]), Duration::from_secs(60));
                }
            }
            AudioEvent::Learned(id, result) => self.learned(id, result),
            AudioEvent::Transcribing if self.st.spot == Spot::Closed => {}
            AudioEvent::Transcribing if self.st.spot == Spot::Hearing => {
                self.st.spot = Spot::Finishing;
                self.st.heard_at = Some(Instant::now());
                self.st.viz.set_spectrum(None);
                self.refresh();
            }
            AudioEvent::Transcribing => {
                let st = &mut self.st;
                st.listening = None;
                st.transcribing = true;
                st.heard_at = Some(Instant::now());
                st.viz.set_spectrum(None);
                self.refresh();
            }
            AudioEvent::Transcript(text) => {
                let st = &mut self.st;
                let was_capturing = st.listening.is_some() || st.transcribing;
                st.listening = None;
                st.transcribing = false;
                let along = std::mem::take(&mut st.along);
                st.viz.set_spectrum(None);
                self.refresh();
                if !was_capturing {
                    return; // cancelled meanwhile
                }
                // (Begun before the question was asked, it's no answer to it.)
                if let Some(id) = self.st.asks.first().map(|a| a.ask.id.clone()).filter(|_| !along) {
                    self.spoken_answer(&id, &text);
                    return;
                }
                // Only where it's for FSC: "go ahead" or "cancel" with nothing
                // playing answers the agent.
                if let Some(c) = self.command_in(&text).filter(|c| self.takes(*c, false)) {
                    self.spoken_command(c, false);
                    return;
                }
                if text.trim().is_empty() && along {
                    // A noise, while the agent works: it's still listening.
                    // Not even that: the mic may be gone. A few tries, and
                    // then not until the reply.
                    if !self.st.speech_started {
                        self.st.deaf += 1;
                    }
                    if !self.st.follow_up {
                        self.flash_meta(tr("DIDN'T CATCH THAT"));
                    }
                    self.maybe_follow_up();
                } else if text.trim().is_empty() {
                    self.st.empty_follow_ups += 1;
                    let gave_up = self.st.conversation && self.st.empty_follow_ups >= MAX_EMPTY_FOLLOW_UPS;
                    if gave_up {
                        // Nobody's talking: hang up so the wake word works again.
                        self.hang_up();
                    } else {
                        self.flash_meta(tr("DIDN'T CATCH THAT"));
                        self.maybe_follow_up();
                    }
                } else {
                    self.st.empty_follow_ups = 0;
                    self.ask_or_queue(text, true, along);
                }
            }
            AudioEvent::NobodySpoke => {
                let st = &mut self.st;
                st.listening = None;
                st.along = false;
                st.transcribing = false;
                st.viz.set_spectrum(None);
                self.refresh();
                self.hang_up();
            }
            AudioEvent::SpeechStopped => {
                self.st.stops_out = self.st.stops_out.saturating_sub(1);
                // Speech that was stopped before it began has no other end.
                self.send_waiting();
            }
            AudioEvent::SpeakingStarted => {
                self.st.speaking = true;
                if !self.st.beside_speaks {
                    if let Some(w) = &mut self.st.wait {
                        w.speaks(Instant::now());
                    }
                    self.log_wait();
                }
                self.refresh();
            }
            AudioEvent::SpeakingDone => {
                if self.st.reading.is_some() {
                    if self.st.stops_out > 0 {
                        // What the reading cut off, ending: the reading is
                        // still to come, so nothing else may start yet.
                        self.st.speaking = false;
                        self.refresh();
                        return;
                    }
                    // Read to the end (or it couldn't be: no output, say).
                    self.end_reading();
                }
                // What was cut off, ending: something else has been given to
                // the voice since, and is still to come.
                if self.st.stops_out > 0 && !self.st.told.is_empty() {
                    self.st.speaking = false;
                    return self.refresh();
                }
                // It may never have been heard (no output, say).
                self.silence_wait();
                self.heard_to(self.st.told.len());
                let st = &mut self.st;
                st.speaking = false;
                st.speech_pending = false;
                st.told.clear();
                st.viz.set_spectrum(None);
                self.refresh();
                self.maybe_release_mic();
                self.maybe_follow_up();
            }
            AudioEvent::WakeSpotted => self.on_wake_spotted(),
            AudioEvent::WakeDropped => self.on_wake_dropped(),
            AudioEvent::Wake { command } => self.on_wake(command),
            AudioEvent::Interrupted { cut, stop } => self.on_interrupted(cut, stop),
            AudioEvent::Command(c) => self.spoken_command(c, true),
            AudioEvent::MicMissing(name) => {
                let was = std::mem::replace(&mut self.st.mic_missing, name.is_some());
                match name {
                    Some(n) => {
                        // By the name it's listed under, if it's an id.
                        let shown = if fsc_audio::is_device_id(&n) {
                            tr("MIC NOT CONNECTED").to_string()
                        } else {
                            fill("MIC {name} NOT CONNECTED", &[("name", &n.to_uppercase())])
                        };
                        self.flash_meta_for(&short_meta(&shown), Duration::from_secs(8));
                    }
                    None if was => self.flash_meta(tr("MIC CONNECTED")),
                    None => {}
                }
                self.push_tray();
            }
            AudioEvent::Error(err) => {
                eprintln!("fsc: {err}");
                self.flash_meta(&short_meta(&err.to_uppercase()));
            }
        }
    }

    // --- from the view ------------------------------------------------------

    /// Enter in the text field. Returns whether to clear it.
    pub fn submit(&mut self, text: &str) -> bool {
        // "y" / "yes" / "always" / "no" answers an open permission question.
        let open = self.st.asks.first().map(|a| a.ask.id.clone());
        let lang = self.st.spoken.language();
        if let (Some(id), Some(answer)) = (open, permission::parse_answer(text, lang)) {
            self.answer_ask(&id, answer);
            return true;
        }
        if self.cfg.voice.keep_listening && !text.trim().is_empty() && (self.st.claude.busy() || self.st.asides_running() > 0 || !self.st.waiting.is_empty()) {
            self.ask_or_queue(text.trim().to_string(), false, false);
            return true;
        }
        self.ask(text, false)
    }

    /// A card's button.
    pub fn answer_button(&mut self, ask_id: &str, label: &str) {
        if self.answer_report(ask_id, label) {
            return;
        }
        // In the language shown, or English's (a card shown before a change of language).
        let answer = BUTTONS
            .into_iter()
            .find(|(t, _)| label == *t || label == tr(t))
            .map_or(Answer::Deny, |(_, a)| a);
        self.answer_ask(ask_id, answer);
    }

    /// Ctrl+C with nothing highlighted: stop everything, like a terminal.
    pub fn stop_all(&mut self) {
        self.cancel_listen();
        self.stop_reply();
    }

    /// A reply's speaker: read that reply aloud, or stop if it's the one
    /// being read. Whatever else was being said stops first.
    pub fn read_aloud(&mut self, id: u64) {
        if self.st.reading == Some(id) {
            return self.stop_reading();
        }
        if !self.st.voice.tts {
            self.flash_meta(tr("NO VOICE · FSC FETCH-MODELS"));
            return;
        }
        let Some(text) = self.history.get(id).filter(|b| b.kind == Kind::Reply).map(|b| b.text.clone()) else {
            return;
        };
        // Its own speech mustn't be heard as a question.
        self.cancel_listen();
        self.stop_speaking();
        // A reply still streaming isn't spoken over this one.
        self.st.sentences.clear();
        let mut buf = SentenceBuffer::default();
        buf.set_language(self.st.spoken.language());
        let mut parts = buf.push(&text);
        parts.extend(buf.flush());
        if parts.is_empty() {
            self.flash_meta(tr("NOTHING TO READ"));
            return;
        }
        self.st.reading = Some(id);
        self.history.update(id, |b| b.reading = true);
        for part in parts {
            self.speak(part);
        }
    }

    // --- dictation and reading aloud (`outside`) --------------------------

    /// The dictate key: start dictating into the app in use, or (pressed
    /// again) end it.
    fn dictate(&mut self) {
        if let Some(d) = &self.st.dictating {
            if !d.heard {
                self.audio.finish();
            }
            return;
        }
        let voice = self.st.voice;
        if self.st.analyzing {
            return self.marker_for(tr("ANALYZING YOUR PC · ONE MOMENT"), MARKER_NOTE);
        }
        if !voice.loaded {
            return self.marker_for(tr("VOICE MODELS STILL LOADING"), MARKER_NOTE);
        }
        if !voice.stt {
            return self.marker_for(tr("NO SPEECH MODEL · FSC FETCH-MODELS"), MARKER_NOTE);
        }
        if self.st.learning.is_some() {
            return;
        }
        // Not a question, nor an answer to one; and its own voice mustn't
        // be what's dictated. A reply on its way still arrives, as text.
        self.cancel_listen();
        if self.st.conversation {
            self.end_conversation();
        }
        self.hush();
        self.st.voice_turn = false;
        self.st.dictating = Some(Dictation { started: Instant::now(), target: outside::focused(), heard: false });
        self.audio.dictate();
        self.marker(tr("DICTATING"), true);
        self.refresh();
    }

    /// The dictation, as heard: typed where the user is, off this thread.
    fn dictated(&mut self, text: String) {
        let Some(d) = self.st.dictating.take() else { return }; // stopped meanwhile
        self.refresh();
        self.send_waiting();
        if text.trim().is_empty() {
            return self.marker_for(tr("DIDN'T CATCH THAT"), MARKER_NOTE);
        }
        let same = d.target.is_none() || outside::focused() == d.target;
        let tx = self.events.clone();
        std::thread::spawn(move || {
            let outcome = outside::deliver(&text, same);
            let _ = tx.send_blocking(AppEvent::Dictation(outcome, text));
        });
    }

    fn dictation_done(&mut self, outcome: outside::Outcome, text: String) {
        let paste = if cfg!(target_os = "macos") { "CMD+V" } else { "CTRL+V" };
        match outcome {
            outside::Outcome::Typed => {
                // A newer dictation's marker stays.
                if self.st.dictating.is_none() {
                    self.marker("", false);
                }
            }
            outside::Outcome::Copied(why) | outside::Outcome::CopyHere(why) => {
                if matches!(outcome, outside::Outcome::CopyHere(_)) {
                    self.effects.push(Effect::Copy(text));
                }
                eprintln!("fsc: dictation copied, not typed: {why}");
                self.marker_for(&fill("COPIED · {keys} PASTES", &[("keys", paste)]), MARKER_LONG);
                if !outside::has_marker() {
                    let keys = paste.replace("CTRL", "Ctrl").replace("CMD", "Cmd");
                    notify(&fill("Dictation copied ({why}): paste it with {keys}.", &[("why", why), ("keys", &keys)]));
                }
            }
            outside::Outcome::Failed(e) => {
                eprintln!("fsc: dictation: {e}");
                self.marker_for(tr("COULDN'T TYPE OR COPY IT"), MARKER_LONG);
                if !outside::has_marker() {
                    notify(&fill("Dictation: {e}", &[("e", &e.to_string())]));
                }
            }
        }
    }

    /// The read key: read the selected text aloud, or stop reading it.
    fn read(&mut self) {
        if self.st.reading == Some(SELECTION) {
            return self.stop_reading();
        }
        // It would be heard, and typed.
        if self.st.dictating.is_some() {
            return;
        }
        if !self.st.voice.tts {
            return self.marker_for(tr("NO VOICE · FSC FETCH-MODELS"), MARKER_NOTE);
        }
        if cfg!(target_os = "linux") {
            let tx = self.events.clone();
            std::thread::spawn(move || {
                let _ = tx.send_blocking(AppEvent::Selection(outside::selection()));
            });
        } else {
            self.effects.push(Effect::SaveClipboard);
        }
    }

    /// Windows, macOS: the clipboard is kept (`serial`); press the copy keys
    /// for the user, off this thread, and give them time to work.
    pub fn press_copy(&mut self, serial: i64) {
        let tx = self.events.clone();
        std::thread::spawn(move || {
            let allowed = outside::press_copy();
            if allowed {
                std::thread::sleep(outside::COPY_WAIT);
            }
            let _ = tx.send_blocking(AppEvent::Copied { serial, allowed });
        });
    }

    /// The selected text, or why there's none: read it aloud.
    pub fn selection(&mut self, r: Result<Option<String>, &'static str>) {
        if self.st.dictating.is_some() {
            return; // begun since
        }
        let text = match r {
            Err(why) => {
                eprintln!("fsc: can't read the selection: {why}");
                if !outside::has_marker() {
                    notify(&fill("Can't read the selection aloud: {why}.", &[("why", why)]));
                }
                return self.marker_for(tr("CAN'T READ THE SELECTION"), MARKER_LONG);
            }
            Ok(None) => return self.marker_for(tr("NOTHING SELECTED"), MARKER_NOTE),
            Ok(Some(text)) => outside::clip(text),
        };
        // Its own speech mustn't be heard as a question.
        self.cancel_listen();
        self.stop_speaking();
        self.st.sentences.clear();
        let mut buf = SentenceBuffer::default();
        buf.set_language(self.st.spoken.language());
        let mut parts = buf.push(&text);
        parts.extend(buf.flush());
        if parts.is_empty() {
            return self.marker_for(tr("NOTHING TO READ"), MARKER_NOTE);
        }
        self.st.reading = Some(SELECTION);
        self.marker(tr("READING ALOUD"), false);
        for part in parts {
            self.speak(part);
        }
    }

    /// Show `text` in the marker until told otherwise ("" hides it).
    fn marker(&mut self, text: &str, live: bool) {
        self.st.marker_gen += 1;
        self.effects.push(Effect::Marker { text: text.to_string(), live });
    }

    /// Show `text` in the marker for `dur`.
    fn marker_for(&mut self, text: &str, dur: Duration) {
        self.marker(text, false);
        self.timer(dur, Timer::Marker(self.st.marker_gen));
    }

    pub fn set_entry_empty(&mut self, empty: bool) {
        self.entry_empty = empty;
    }

    /// Ctrl+Shift+C: every question and reply shown, as plain text.
    pub fn copy_history(&mut self) {
        self.show_current();
        let text = self.history.text();
        if text.is_empty() {
            self.flash_meta(tr("NOTHING TO COPY"));
            return;
        }
        self.effects.push(Effect::Copy(text));
        self.flash_meta(tr("CONVERSATION COPIED"));
    }

    pub fn set_system_colors(&mut self, sys: SystemColors) {
        self.st.system = sys;
        self.refresh_palette();
    }

    // --- actions ----------------------------------------------------------

    /// The agent began a reply by itself (Claude reporting on a background
    /// task it started): show it like any other, with no question above it.
    fn unprompted_turn(&mut self) {
        if self.st.current.is_some() {
            return;
        }
        let group = self.history.new_group();
        let reply = self.history.push(group, Kind::Reply, "");
        self.history.set_visible(reply, false);
        self.history.trim(MAX_EXCHANGES);
        self.effects.push(Effect::HistoryShown(true));
        let st = &mut self.st;
        st.current = Some(Exchange {
            question: String::new(),
            since: Instant::now(),
            group,
            reply,
            text: String::new(),
            last_tool: None,
            stale: false,
            unprompted: true,
            again: None,
            waited: false,
            looks: false,
            left: false,
        });
        st.sentences.clear();
        self.set_claude(if self.st.asks.is_empty() { Phase::Thinking } else { Phase::Asking });
        self.scroll_to_end(false);
    }

    /// Send a prompt. `voice`: it came from speech, so speak the reply.
    fn ask(&mut self, text: &str, voice: bool) -> bool {
        let text = text.trim();
        if text.is_empty() {
            return true;
        }
        if self.st.claude.busy() {
            self.flash_meta(tr("BUSY · CTRL+C TO STOP"));
            return false;
        }
        let w = self.show_prompt(text, voice);
        self.send(w, true);
        true
    }

    /// Put a prompt in the conversation, with the screenshot that's attached.
    fn show_prompt(&mut self, text: &str, voice: bool) -> Waiting {
        self.drop_report();
        let image = self.st.attached.take();
        if image.is_some() {
            self.effects.push(Effect::Attached(false));
        }
        let group = self.history.new_group();
        let shot = if image.is_some() { crate::history::SHOT_MARK } else { "" };
        self.history.push(group, Kind::Prompt, &format!("{} {shot}{text}", prompt_mark(voice)));
        self.effects.push(Effect::HistoryShown(true));
        Waiting { text: text.to_string(), voice, speak: voice, cut: self.st.cut_off.take(), image, group, note: None, in_turn: None }
    }

    /// What goes with `question`: the time, so that it needn't be looked up,
    /// and what window the user is in (`[context] window`).
    fn context_note(&self, question: &str) -> String {
        // A command of the agent's own ("/compact") has to come first.
        let now = if question.starts_with('/') { String::new() } else { (self.now)() };
        let mut s = if now.is_empty() { now } else { format!("(It's {now}.)\n\n") };
        let note = self.cfg.context.window.then(|| crate::screen::context_note(self.st.outside.0.as_ref(), self.st.outside.1.as_deref()));
        if let Some(n) = note.flatten() {
            s.push_str(&format!("{n}\n\n"));
        }
        s
    }

    /// Send a prompt that's in the conversation. The agent is free. `now`:
    /// the user has just asked it; or else it waited, and what they may be
    /// reading or have selected stays as it is.
    fn send(&mut self, w: Waiting, now: bool) {
        // (If it already waited for what it needs, it needn't again.)
        // (0: there were none to wait for.)
        let waited = w.in_turn.is_some_and(|last| last > 0);
        let again = (self.st.asides_running() > 0 && w.in_turn.is_none()).then(|| Waiting { cut: None, note: None, in_turn: Some(self.st.asides_made), ..w.clone() });
        let Waiting { text, voice, speak, mut cut, image, group, note, in_turn: _ } = w;
        // Typed instead of said: the mic isn't waited on for it. (In a
        // conversation it opens again after the reply.)
        if !voice && self.st.listening.is_some() {
            self.cancel_listen();
        }
        self.stop_speaking();
        // A highlight from before is done with: Ctrl+C during this reply stops it.
        if now {
            self.effects.push(Effect::ClearPick);
        }
        // Been a while? Start a fresh session (saving memory) before this
        // prompt; the session actor holds the prompt until it's ready.
        if self.session_idle() {
            eprintln!("fsc: session idle, rotating");
            self.end_session(false);
            cut = None; // the old session's reply
            self.history.insert_item_before(group, Kind::Note, &divider(tr("NEW SESSION")));
        }
        self.st.session_dirty = true;
        let recorded = if image.is_some() { format!("[screenshot] {text}") } else { text.clone() };
        self.record_question(&recorded, voice);

        self.show_current();
        if let Some(note) = note {
            self.history.remove(note);
        }
        // (Its own place is gone if the conversation shown was cleared.)
        let reply = self.history.append_to_group(group, Kind::Reply, "").unwrap_or_else(|| self.history.push(group, Kind::Reply, ""));
        self.history.set_visible(reply, false);
        self.history.trim(MAX_EXCHANGES);
        self.effects.push(Effect::HistoryShown(true));

        let st = &mut self.st;
        st.current = Some(Exchange {
            question: text.clone(),
            since: Instant::now(),
            group,
            reply,
            text: String::new(),
            last_tool: None,
            stale: false,
            unprompted: false,
            again,
            waited,
            looks: false,
            left: false,
        });
        st.voice_turn = speak;
        st.stopping = false;
        st.deaf = 0;
        st.sentences.clear();
        let sent_at = Instant::now();
        st.wait = Some(Wait::new(st.heard_at.take().filter(|_| voice).unwrap_or(sent_at), sent_at));
        if speak {
            self.timer(CHECKING_AFTER, Timer::Checking(group));
        }
        let can_wait = self.st.current.as_ref().is_some_and(|c| c.again.is_some());
        self.set_claude(if self.st.asks.is_empty() { Phase::Thinking } else { Phase::Asking });
        let mut sent = self.context_note(&text);
        sent.push_str(&self.meanwhile(can_wait));
        if let Some(note) = self.st.language_note.take() {
            sent.push_str(&format!("({note})\n\n"));
        }
        if let Some(cut) = cut {
            sent.push_str(&cut_note(&cut));
        }
        if waited {
            sent.push_str("(This waited for what came before it. That's done now, so answer this one.)\n\n");
        }
        sent.push_str(&text);
        self.claude.ask(fsc_core::agent::Prompt { text: sent, images: image.into_iter().collect() });
        self.scroll_to_end(now);
        self.tell_ready();
        if self.listen_along() {
            let stop = upper(fsc_core::commands::say(SpokenCommand::Stop, self.st.spoken.code));
            self.flash_meta_for(&fill("STILL LISTENING · SAY {stop} TO STOP IT", &[("stop", &stop)]), Duration::from_secs(5));
        }
    }

    /// Tell what the asides have found, or else send the next prompt that's
    /// waiting, if it's its turn: the reply before it is over, and heard,
    /// and the user isn't speaking. Whether one was sent.
    fn send_waiting(&mut self) -> bool {
        self.tell_ready();
        let st = &self.st;
        let theirs = st.transcribing || (st.listening.is_some() && (st.speech_started || !st.follow_up));
        let ours = st.speaking || st.speech_pending || st.reading.is_some();
        if theirs || ours || st.claude.busy() || !st.asks.is_empty() || st.dictating.is_some() || st.learning.is_some() || st.quitting {
            return false;
        }
        let its_turn = |w: &Waiting| w.in_turn.is_none_or(|last| !st.asides.iter().any(|a| a.runs() && a.id() <= last));
        let Some(w) = st.waiting.iter().position(its_turn).and_then(|i| self.st.waiting.remove(i)) else { return false };
        self.send(w, false);
        true
    }

    /// Add `text` to what the agent is doing.
    fn add_remark(&mut self, text: &str, voice: bool) {
        let shown = format!("{} {text}", prompt_mark(voice));
        let group = if let Some(group) = self.last_aside().and_then(|id| self.add_to_aside(id, text, voice)) {
            self.history.append_to_group(group, Kind::Prompt, &shown);
            group
        } else {
            let Some(cur) = &mut self.st.current else { return };
            cur.question.push_str(&format!("\n\n{text}"));
            let (group, reply) = (cur.group, cur.reply);
            // Like tool lines: above the reply text.
            self.history.insert_before(reply, Kind::Prompt, &shown);
            if let Some(q) = self.st.saved.as_mut().and_then(|c| c.exchanges.last_mut()) {
                q.question.push_str(&format!("\n\n{text}"));
            }
            self.st.voice_turn |= voice;
            self.claude.add(text);
            group
        };
        let w = Waiting { text: text.into(), voice, speak: voice, cut: None, image: None, group, note: None, in_turn: None };
        self.st.added.push_back(w);
        if self.st.added.len() > 8 {
            self.st.added.pop_front();
        }
        self.st.heard_at = None;
        self.flash_meta(tr("ADDED TO WHAT IT'S DOING"));
        self.scroll_to_end(true);
    }

    /// It was too late to add that: it's asked next, where it's shown.
    fn not_added(&mut self, text: &str) {
        let Some(i) = self.st.added.iter().position(|w| w.text == text) else { return };
        let Some(mut w) = self.st.added.remove(i) else { return };
        let end = format!("\n\n{text}");
        if let Some(q) = self.st.saved.as_mut().and_then(|c| c.exchanges.iter_mut().rev().find(|q| q.question.ends_with(&end))) {
            q.question.truncate(q.question.len() - end.len());
        }
        w.note = self.history.append_to_group(w.group, Kind::Note, &format!("— {}", tr("WAITING ITS TURN")));
        self.st.waiting.push_front(w);
        self.maybe_follow_up();
    }

    /// The saved conversations, newest first, for the popup (JSON).
    pub fn past_list(&self) -> String {
        let list: Vec<serde_json::Value> = fsc_core::conversations::list(&fsc_core::conversations::dir(&self.cfg))
            .into_iter()
            .map(|c| {
                serde_json::json!({
                    "path": c.path.display().to_string(),
                    "title": c.title,
                    "started": c.started,
                    "computer": c.computer,
                    "agent": c.agent,
                })
            })
            .collect();
        serde_json::Value::Array(list).to_string()
    }

    /// One saved conversation, for the popup (JSON), if `path` is one of
    /// them: the view can't read just any file.
    pub fn past_read(&self, path: &str) -> String {
        let all = fsc_core::conversations::list(&fsc_core::conversations::dir(&self.cfg));
        let Some(c) = all.iter().find(|c| c.path.display().to_string() == path) else { return "null".into() };
        let Ok(exchanges) = fsc_core::conversations::read(&c.path) else { return "null".into() };
        let exchanges: Vec<serde_json::Value> = exchanges
            .into_iter()
            .map(|e| serde_json::json!({ "question": e.question, "spoken": e.spoken, "answer": e.answer }))
            .collect();
        serde_json::json!({
            "title": c.title,
            "started": c.started,
            "computer": c.computer,
            "agent": c.agent,
            "exchanges": exchanges,
        })
        .to_string()
    }

    /// A step of taking a screenshot (`fsc look`, or the agent's tool).
    fn capture_event(&mut self, c: crate::Capture) {
        use crate::Capture;
        match c {
            Capture::Begin { ask, reply } => {
                use fsc_core::config::ScreenTool;
                // One nobody answered, that its tool has stopped waiting for.
                if let Some((id, _)) = self.st.screen_ask.as_ref().filter(|(_, waiting)| waiting.is_closed()) {
                    let id = id.clone();
                    self.st.aside_asks.retain(|a| a.id != id);
                    if self.close_ask(&id, &format!("— {}", tr("NOT ANSWERED"))) {
                        self.next_ask();
                    }
                }
                let from = if ask { self.looking() } else { None };
                let allowed = !ask
                    || self.cfg.context.screen_tool == ScreenTool::Always
                    || self.st.screen_allowed_at.is_some_and(|t| t.elapsed() < Duration::from_secs(60));
                if allowed {
                    self.st.screen_allowed_at = None;
                    let _ = reply.send(Ok(self.hide_for_capture()));
                } else if self.cfg.context.screen_tool == ScreenTool::Off {
                    let _ = reply.send(Err("the screen tool is turned off ([context] screen_tool)".into()));
                } else if self.st.screen_ask.is_some() {
                    let _ = reply.send(Err("another look at the screen is waiting for an answer".into()));
                } else {
                    self.st.next_screen_ask += 1;
                    let id = format!("{SCREEN_ASK}{}", self.st.next_screen_ask);
                    self.st.screen_ask = Some((id.clone(), reply));
                    self.st.screen_from = from;
                    let ask = PermissionAsk {
                        id,
                        tool: "Screen".into(),
                        action: "look at your screen".into(),
                        detail: None,
                        spoken: tr("May I look at your screen?").into(),
                        kind: fsc_core::lang::AskKind::Tool,
                        can_always: true,
                    };
                    if self.st.screen_from.is_some() {
                        self.st.aside_asks.push_back(ask);
                        self.put_aside_asks();
                    } else {
                        self.on_permission(ask);
                    }
                }
            }
            Capture::Attach(Ok(Some(png))) => {
                self.st.attached = Some(fsc_core::agent::Image { mime: "image/png".into(), data: png });
                self.st.hid_for_capture = false;
                self.effects.push(Effect::Attached(true));
                self.show(true);
                self.flash_meta(tr("SCREENSHOT ATTACHED"));
            }
            Capture::Attach(Ok(None)) => {
                // Cancelled: back as it was.
                if std::mem::take(&mut self.st.hid_for_capture) && self.open {
                    self.effects.push(Effect::Show { focus: false });
                }
            }
            Capture::Attach(Err(e)) => {
                eprintln!("fsc: screenshot failed: {e}");
                self.st.hid_for_capture = false;
                self.show(false);
                self.flash_meta_for(tr("SCREENSHOT FAILED · SEE LOG"), Duration::from_secs(6));
            }
            Capture::Restore(up) => {
                self.st.hid_for_capture = false;
                if up && self.open {
                    self.effects.push(Effect::Show { focus: false });
                }
            }
        }
    }

    /// Take the popup off the screen for a screenshot (only that: a question
    /// on it stays open, a voice conversation goes on). Whether it was up.
    fn hide_for_capture(&mut self) -> bool {
        let up = self.open && !self.headless();
        if up {
            self.effects.push(Effect::Hide);
        }
        self.st.hid_for_capture = up;
        up
    }

    /// Send the answer to a permission question: to the agent, or, for
    /// fscd's own question about the screen tool, to the tool waiting on it.
    fn send_answer(&mut self, id: &str, answer: Answer) {
        if id.starts_with(SCREEN_ASK) {
            let Some((_, reply)) = self.st.screen_ask.take_if(|(waiting, _)| waiting == id) else { return };
            // The tool stopped waiting (it was too long): nothing to take.
            if reply.is_closed() {
                return;
            }
            if answer == Answer::Deny {
                let _ = reply.send(Err("the user said no".into()));
                return;
            }
            if answer == Answer::Always {
                self.always_look();
            }
            let up = self.hide_for_capture();
            let _ = reply.send(Ok(up));
            return;
        }
        // The agent's own question about the screen tool (an ACP agent may
        // ask too): allowed, fscd won't ask again for it.
        if self.st.asks.iter().any(|a| a.ask.id == id && is_screen_tool(&a.ask)) {
            self.may_look(id, answer);
        }
        if !self.answer_aside(id, answer) {
            self.claude.answer(id, answer);
        }
    }

    /// ALWAYS to looking at the screen: don't ask again (`[context] screen_tool`).
    fn always_look(&mut self) {
        self.cfg.context.screen_tool = fsc_core::config::ScreenTool::Always;
        if let Err(e) = Config::save_value("context", "screen_tool", "always") {
            eprintln!("fsc: could not save [context] screen_tool: {e:#}");
        }
    }

    /// With `[history] save` on, add a question to the conversation being
    /// saved (starting one at the session's first question).
    fn record_question(&mut self, text: &str, voice: bool) {
        if !self.cfg.history.save {
            return;
        }
        let name = self.st.agent.name();
        let model = self.st.model.as_str();
        let agent = if model.is_empty() || model.eq_ignore_ascii_case(name) {
            name.to_string()
        } else {
            format!("{name} ({model})")
        };
        let conv = self.st.saved.get_or_insert_with(|| {
            fsc_core::conversations::Conversation::new(
                crate::log::now("%Y-%m-%d %H:%M:%S"),
                fsc_core::system::computer_name(),
                agent,
            )
        });
        conv.exchanges.push(fsc_core::conversations::Exchange {
            question: text.to_string(),
            spoken: voice,
            answer: String::new(),
        });
    }

    /// The reply to the last recorded question has ended: save the file.
    /// `more`: the agent added it unprompted, after that reply.
    fn record_answer(&mut self, text: &str, note: Option<String>, more: bool) {
        let Some(conv) = self.st.saved.as_mut() else { return };
        let Some(last) = conv.exchanges.last_mut() else { return };
        let answer = match note {
            Some(note) if text.trim().is_empty() => note,
            Some(note) => format!("{}\n\n{note}", text.trim()),
            None => text.trim().to_string(),
        };
        if !more {
            last.answer = answer;
        } else if answer.is_empty() {
            return;
        } else {
            if !last.answer.is_empty() {
                last.answer.push_str("\n\n");
            }
            last.answer.push_str(&answer);
        }
        self.save_conversation();
    }

    /// Add an exchange that went on beside the one under way (whose answer
    /// goes to the last question).
    fn record_aside(&mut self, question: &str, voice: bool, text: &str, note: Option<String>) {
        self.record_question(question, voice);
        self.record_answer(text, note, false);
        let under_way = self.st.current.is_some();
        if let Some(conv) = self.st.saved.as_mut().filter(|c| under_way && c.exchanges.len() > 1) {
            let last = conv.exchanges.len() - 1;
            conv.exchanges.swap(last - 1, last);
        }
    }

    fn save_conversation(&mut self) {
        let Some(conv) = self.st.saved.as_mut() else { return };
        let dir = fsc_core::conversations::dir(&self.cfg);
        if let Err(e) = fsc_core::conversations::save(&dir, conv, self.cfg.history.keep) {
            eprintln!("fsc: could not save the conversation in {}: {e}", dir.display());
        }
    }

    /// The conversation being saved ends here. A reply cut short by that
    /// won't be recorded when it ends, so what there is of it is now, and
    /// its question with it.
    fn close_saved(&mut self) {
        if let Some(cur) = self.st.current.as_ref().filter(|c| !c.unprompted || !c.text.trim().is_empty()) {
            let (text, unprompted) = (cur.text.clone(), cur.unprompted);
            self.record_answer(&text, Some(format!("({})", tr("stopped"))), unprompted);
        }
        self.st.saved = None;
    }

    /// Bring the current reply line up to date with its text.
    fn show_current(&mut self) {
        if let Some(cur) = self.st.current.as_mut()
            && std::mem::take(&mut cur.stale)
        {
            let id = cur.reply;
            let text = if cur.again.is_some() || cur.waited { asides::unmarked(&cur.text) } else { &cur.text };
            let text = text.trim_start().to_string();
            self.history.set_text(id, &text);
            self.history.set_visible(id, !text.is_empty());
        }
    }

    fn should_speak(&self) -> bool {
        self.speaks(self.st.voice_turn)
    }

    /// Whether what answers a question is spoken. `spoken`: that was.
    fn speaks(&self, spoken: bool) -> bool {
        let st = &self.st;
        st.voice.tts
            && st.reading.is_none()
            && st.dictating.is_none()
            && match st.speak {
                SpeakMode::Voice => spoken,
                SpeakMode::Always => true,
                SpeakMode::Never => false,
            }
    }

    fn session_idle(&self) -> bool {
        let mins = self.cfg.session_idle_minutes();
        let st = &self.st;
        mins > 0
            && st.session_dirty
            && st.asides_running() == 0
            && st.last_activity.is_some_and(|t| t.elapsed() >= Duration::from_secs(mins as u64 * 60))
    }

    /// End the agent session (saving memory) and mark it in the history.
    fn rotate_session(&mut self) {
        eprintln!("fsc: session idle, rotating");
        self.end_session(false);
        self.add_divider(tr("NEW SESSION"));
    }

    /// End the agent session, saving memory from it if it had any
    /// exchanges. A fresh session is started unless `quitting`.
    fn end_session(&mut self, quitting: bool) {
        self.leave_asides(true);
        self.close_saved();
        let st = &mut self.st;
        let save = st.session_dirty;
        if quitting {
            self.claude.end(save);
        } else {
            self.claude.rotate(save);
        }
        st.memory_saving |= save && st.memory_on;
        st.session_dirty = false;
        // Where the old session's reply was cut off isn't the new one's.
        st.cut_off = None;
        for w in &mut st.waiting {
            w.cut = None;
        }
        st.last_activity = None;
    }

    /// Listen for `phrase` from now on, and save it as `voice.wake_phrase`.
    fn set_wake_phrase(&mut self, phrase: &str) -> Reply {
        let phrase = match fsc_audio::check_wake_phrase(phrase) {
            Ok(p) => p,
            Err(e) => return Reply::err(e),
        };
        self.audio.set_wake_phrase(phrase.clone());
        self.st.wake_phrase = phrase.clone();
        self.push_tray();
        self.flash_meta(&fill("WAKE PHRASE: {phrase}", &[("phrase", &phrase.to_uppercase())]));
        match Config::save_value("voice", "wake_phrase", &phrase) {
            Ok(()) => Reply::state(format!("listening for {phrase:?}")),
            Err(e) => Reply::state(format!("listening for {phrase:?} until fscd restarts (not saved: {e:#})")),
        }
    }

    /// `fsc mic` and the tray's Microphone menu: list the mics, or listen
    /// with another (saved as `voice.input_device`).
    fn set_mic(&mut self, name: Option<String>) -> Reply {
        let current = self.st.mic.clone();
        let is_default = |s: &str| s.trim().is_empty() || s.trim().eq_ignore_ascii_case("default");
        // A device id (what the tray sends) needs no lookup, so the mic list
        // isn't asked for here on the UI thread: a stuck PipeWire would
        // freeze the popup.
        if let Some(id) = name.as_deref().map(str::trim).filter(|n| fsc_audio::is_device_id(n)) {
            return self.use_mic(id.to_string(), id.to_string());
        }
        let mics = fsc_audio::microphones();
        let Some(name) = name else {
            let chosen = fsc_audio::which_mic(&current, &mics);
            let mark = |on: bool| if on { "*" } else { " " };
            let mut lines = vec![format!("{} default  (the system's)", mark(is_default(&current)))];
            lines.extend(mics.iter().map(|m| format!("{} {}  ({})", mark(chosen.is_some_and(|c| c.id == m.id)), m.name, m.id)));
            if !is_default(&current) && chosen.is_none() {
                lines.push(format!("* {current}  (not connected: waiting for it)"));
            }
            return Reply::state(lines.join("\n"));
        };
        let name = name.trim();
        if name.contains('\n') {
            return Reply::err("a microphone name is one line");
        }
        // A mic's full name, as listed, is saved as its id: that one mic and
        // no other. Part of a name, or one not connected, is saved as typed.
        let (setting, shown) = if is_default(name) {
            (String::new(), "the system's default microphone".to_string())
        } else {
            match mics.iter().find(|m| m.name.eq_ignore_ascii_case(name) || m.id == name) {
                Some(m) => (fsc_audio::device_setting(&m.id), m.name.clone()),
                None => (name.to_string(), name.to_string()),
            }
        };
        self.use_mic(setting, shown)
    }

    /// Listen with `setting` (saved as `voice.input_device`). `shown`: its
    /// name; a device id is looked up off the UI thread for the flash.
    fn use_mic(&mut self, setting: String, shown: String) -> Reply {
        if fsc_audio::is_device_id(&setting) {
            let tx = self.events.clone();
            let id = setting.clone();
            tokio::spawn(async move {
                let mics = tokio::task::spawn_blocking(fsc_audio::microphones).await.unwrap_or_default();
                if let Some(m) = fsc_audio::which_mic(&id, &mics) {
                    let _ = tx.send(AppEvent::MicName(m.name.clone())).await;
                }
            });
        }
        self.audio.set_input_device(setting.clone());
        self.st.mic = setting.clone();
        // The audio thread says if the new one is missing.
        self.st.mic_missing = false;
        self.push_tray();
        let flash = if setting.is_empty() { tr("SYSTEM DEFAULT").to_string() } else { shown.to_uppercase() };
        self.flash_meta(&short_meta(&fill("MIC: {name}", &[("name", &flash)])));
        match Config::save_value("voice", "input_device", &setting) {
            Ok(()) => Reply::state(format!("listening with {shown}")),
            Err(e) => Reply::state(format!("listening with {shown} until fscd restarts (not saved: {e:#})")),
        }
    }

    /// `fsc speak` and the tray's Speak replies menu (saved as `voice.speak`).
    fn set_speak(&mut self, mode: Option<String>) -> Reply {
        let Some(mode) = mode else { return Reply::state(self.st.speak.key()) };
        let Some(mode) = SpeakMode::from_key(&mode) else {
            return Reply::err(format!("speak {mode:?}? Use voice (replies to spoken prompts), always or never"));
        };
        self.st.speak = mode;
        self.push_tray();
        if mode == SpeakMode::Never {
            // Quiet now, not after the reply being read.
            self.stop_reading();
        }
        self.flash_meta(&fill("SPEAK REPLIES: {mode}", &[("mode", &upper(tr(mode.name())))]));
        match Config::save_value("voice", "speak", mode.key()) {
            Ok(()) => Reply::state(format!("speaking replies: {}", mode.name().to_lowercase())),
            Err(e) => Reply::state(format!("speaking replies: {} until fscd restarts (not saved: {e:#})", mode.name().to_lowercase())),
        }
    }

    fn set_palette(&mut self, source: Option<String>) -> Reply {
        if !cfg!(target_os = "linux") {
            return Reply::err("the popup follows the system's colours here; the palette setting is for Linux");
        }
        let Some(source) = source else { return Reply::state(self.st.palette_source.key()) };
        let Some(source) = PaletteSource::from_key(&source) else {
            return Reply::err(format!("palette {source:?}? Use qt (the Qt theme), gtk (the GTK theme) or app (its own)"));
        };
        self.st.palette_source = source;
        self.use_palette_source();
        self.push_tray();
        self.flash_meta(&fill("COLOURS: {name}", &[("name", &upper(tr(source.name())))]));
        let name = source.name().to_lowercase();
        match Config::save_value("ui", "palette", source.key()) {
            Ok(()) => Reply::state(format!("colours: {name}")),
            Err(e) => Reply::state(format!("colours: {name} until fscd restarts (not saved: {e:#})")),
        }
    }

    /// `fsc speed` and the tray's Speech speed menu.
    fn set_speed(&mut self, percent: Option<u32>) -> Reply {
        let Some(percent) = percent else { return Reply::state(format!("{}%", tray::percent(self.cfg.voice.speech_rate))) };
        let rate = percent as f32 / 100.0;
        if !(SPEED_RANGE.0..=SPEED_RANGE.1).contains(&rate) {
            return Reply::err(format!("speed {percent}%? Use {:.0} to {:.0}", SPEED_RANGE.0 * 100.0, SPEED_RANGE.1 * 100.0));
        }
        let saved = self.talk_at(rate);
        self.flash_meta(&fill("SPEECH SPEED: {pct}%", &[("pct", &percent.to_string())]));
        // Let it be heard, whatever `speak` is set to, unless it's talking
        // already or the mic would hear it.
        let st = &self.st;
        let mic = st.listening.is_some() || st.dictating.is_some() || st.learning.is_some();
        if st.voice.tts && !(st.speaking || st.speech_pending || mic) {
            self.speak(self.st.spoken.language().phrases.sample.to_string());
        }
        match saved {
            Ok(()) => Reply::state(format!("speech speed: {percent}%")),
            Err(e) => Reply::state(format!("speech speed: {percent}% until fscd restarts (not saved: {e:#})")),
        }
    }

    /// Talk at `rate` from now on, and save it.
    fn talk_at(&mut self, rate: f32) -> anyhow::Result<()> {
        self.cfg.voice.speech_rate = rate;
        self.audio.set_speed(rate);
        self.push_tray();
        Config::save_value("voice", "speech_rate", two_places(rate))
    }

    fn set_style(&mut self, name: Option<String>) -> Reply {
        let Some(name) = name else { return Reply::state(self.cfg.ui.style.key()) };
        let Some(style) = Style::from_key(&name) else {
            return Reply::err(format!("style {name:?}? Use original, neumorphic, neubrutalism or acrylic"));
        };
        self.cfg.ui.style = style;
        self.refresh_palette();
        // Redrawn with the colours: the panel, and the shapes in QML.
        self.effects.push(Effect::Palette);
        self.push_tray();
        self.flash_meta(&fill("STYLE: {name}", &[("name", &upper(tr(style.name())))]));
        let name = style.name().to_lowercase();
        match Config::save_value("ui", "style", style.key()) {
            Ok(()) => Reply::state(format!("style: {name}")),
            Err(e) => Reply::state(format!("style: {name} until fscd restarts (not saved: {e:#})")),
        }
    }

    /// `fsc position` and the tray's Position menu: where the popup sits.
    /// An open popup moves there now (you asked for it).
    fn set_position(&mut self, anchor: Option<String>) -> Reply {
        if !self.cfg.ui.placed() {
            return Reply::err(
                "the desktop places the popup here; a position is for macOS, and surface = \"layer\" on Linux",
            );
        }
        let Some(anchor) = anchor else { return Reply::state(self.cfg.ui.anchor.key()) };
        let Some(anchor) = Anchor::from_key(&anchor) else {
            let keys: Vec<_> = Anchor::ALL.iter().map(|a| a.key()).collect();
            return Reply::err(format!("position {anchor:?}? Use {}", keys.join(", ")));
        };
        self.cfg.ui.anchor = anchor;
        self.effects.push(Effect::Place);
        self.push_tray();
        self.flash_meta(&fill("POSITION: {name}", &[("name", &upper(tr(anchor.name())))]));
        // 0.5.x files may still call it `position`: two names would clash.
        let key = if Config::file_has("ui", "position") { "position" } else { "anchor" };
        match Config::save_value("ui", key, anchor.key()) {
            Ok(()) => Reply::state(format!("position: {}", anchor.key())),
            Err(e) => Reply::state(format!("position: {} until fscd restarts (not saved: {e:#})", anchor.key())),
        }
    }

    /// Start or stop reading GTK's colours, and recolour.
    fn use_palette_source(&mut self) {
        #[cfg(target_os = "linux")]
        crate::gtk_colors::WANTED.store(self.st.palette_source == PaletteSource::Gtk, std::sync::atomic::Ordering::Relaxed);
        self.refresh_palette();
    }

    /// The tray's Settings…: HyprCustard (whose FSC page covers everything)
    /// when it's installed, else config.toml in the desktop's editor.
    fn open_settings(&self) -> Reply {
        let (prog, args, what) = if fsc_core::config::find_program("hyprcustard").is_some() {
            ("hyprcustard", vec![], "HyprCustard".to_string())
        } else {
            match Config::ensure_file() {
                Ok(path) => {
                    let (prog, args) = crate::platform::text_opener(&path);
                    (prog, args, path.display().to_string())
                }
                Err(e) => return Reply::err(format!("no config file: {e:#}")),
            }
        };
        match crate::platform::spawn_detached(prog, &args) {
            Ok(()) => Reply::state(format!("opened {what}")),
            Err(e) => {
                let msg = format!("could not run {prog}: {e}");
                let path = Config::path().map(|p| p.display().to_string()).unwrap_or_default();
                notify(&fill("Couldn't open the settings ({e}). They are in {path}", &[("e", &e.to_string()), ("path", &path)]));
                Reply::err(msg)
            }
        }
    }

    /// `fsc language` and the tray's Language menu: list the languages, or
    /// speak and listen in another (saved as `voice.language`). Its usual
    /// voice comes with it unless the chosen one is already for it.
    fn set_language(&mut self, code: Option<String>) -> Reply {
        let Some(code) = code else {
            let st = &self.st;
            let mut lines: Vec<String> = lang::LANGUAGES
                .iter()
                .map(|l| {
                    let mark = if l.code == st.spoken.code && st.spoken.whisper == l.code { "*" } else { " " };
                    format!("{mark} {}  {} ({})", l.code, l.native, l.name)
                })
                .collect();
            lines.push(format!(
                "{} default  your desktop's language{}",
                if st.language.trim().is_empty() { "*" } else { " " },
                if st.language.trim().is_empty() { format!(" ({})", st.spoken.language().name) } else { String::new() }
            ));
            if st.spoken.whisper != st.spoken.code {
                lines.push(format!("* {}  (heard as is; spoken prompts in English)", st.spoken.whisper));
            }
            return Reply::state(lines.join("\n"));
        };
        let code = code.trim().to_lowercase();
        let setting = if code.is_empty() || code == "default" { String::new() } else { code };
        if !setting.is_empty() && lang::find(&setting).is_none() && setting != "auto" {
            return Reply::err(format!(
                "no language {setting:?} in the list (`fsc language` shows it); set `voice.language` in config.toml for whisper's others"
            ));
        }
        let spoken = lang::resolve(&setting);
        let lang = spoken.language();
        // A voice chosen for the old language doesn't carry over. Saved by
        // name (not left empty) so tools reading the config, like
        // HyprCustard, see which files it needs.
        let piper_voice = config::voice_for(&spoken, &self.st.piper_voice);
        let saved = Config::save_value("voice", "language", &setting)
            .and_then(|()| Config::save_value("voice", "piper_voice", &piper_voice));
        let st = &mut self.st;
        let changed = st.spoken != spoken;
        st.language = setting;
        st.spoken = spoken.clone();
        st.piper_voice = piper_voice;
        st.sentences.set_language(lang);
        fsc_core::ui_text::set_language(spoken.code);
        self.effects.push(Effect::Language(spoken.code));
        self.restore_meta();
        if changed {
            let instruction = spoken.instruction();
            let note = instruction.clone().unwrap_or_else(|| "The user now speaks English. Reply in English.".into());
            // Sessions from now on are told in their instructions; the one
            // running started with the old language, so it's told with the
            // next prompt.
            self.claude.set_language(instruction);
            self.st.language_note = Some(note);
        }
        let what = if spoken.whisper == spoken.code {
            format!("speaking {}", lang.name)
        } else {
            format!("listening for {} (its own questions in English)", if spoken.whisper == "auto" { "any language" } else { &spoken.whisper })
        };
        let name = if spoken.whisper == spoken.code { upper(lang.native) } else { spoken.whisper.to_uppercase() };
        self.flash_meta(&fill("LANGUAGE: {name}", &[("name", &name)]));
        self.apply_voice(true);
        self.fetch_live();
        match saved {
            Ok(()) => Reply::state(what),
            Err(e) => Reply::state(format!("{what} until fscd restarts (not saved: {e:#})")),
        }
    }

    /// `fsc voice` and the tray's Voice menu: list the language's voices, or
    /// speak with another (saved as `voice.piper_voice`; downloaded first
    /// if need be).
    fn set_voice(&mut self, name: Option<String>) -> Reply {
        let (code, current) = (self.st.spoken.code, self.st.voice_name.clone());
        let Some(name) = name else {
            let mut lines: Vec<String> = fsc_core::voices::for_language(code)
                .map(|v| {
                    let mark = if v.key == current { "*" } else { " " };
                    let have = if fsc_core::models::has_voice(v.key) { String::new() } else { format!(", {} MB to download", v.mb) };
                    let terms = if v.terms.is_empty() { String::new() } else { format!(", {}", v.terms) };
                    format!("{mark} {}  ({}{terms}{have})", v.key, v.label)
                })
                .collect();
            if fsc_core::voices::find(&current).is_none() {
                lines.push(format!("* {current}"));
            }
            return Reply::state(lines.join("\n"));
        };
        let name = name.trim().to_string();
        let setting = if name.is_empty() || name == "default" {
            let st = &self.st;
            st.spoken.language().voice(&st.spoken.region).to_string()
        } else {
            name
        };
        if !setting.is_empty() {
            if setting.split('-').count() != 3 {
                return Reply::err(format!("{setting:?} isn't a voice's name (like de_DE-thorsten-medium; `fsc voice` lists them)"));
            }
            if config::voice_language(&setting) != code && self.st.spoken.whisper == code {
                return Reply::err(format!(
                    "{setting} speaks another language; change the language first (`fsc language {}`)",
                    config::voice_language(&setting)
                ));
            }
        }
        // A voice from the list exists; any other is saved only once its
        // download shows it does, so a misspelt name isn't kept.
        let known = fsc_core::voices::find(&setting).is_some() || fsc_core::models::has_voice(&setting);
        let saved = {
            let st = &mut self.st;
            let previous = std::mem::replace(&mut st.piper_voice, setting.clone());
            if known {
                st.unsaved = None;
                Some(Config::save_value("voice", "piper_voice", &setting))
            } else {
                st.unsaved = Some((setting.clone(), previous));
                None
            }
        };
        let voice = self.apply_voice(true);
        let label = fsc_core::voices::find(&voice).map(|v| v.label).unwrap_or(&voice);
        let coming = self.st.wanted.is_some();
        match saved {
            None => Reply::state(format!("downloading {label}; it's saved as your voice once it's here")),
            Some(Ok(())) if coming => Reply::state(format!("downloading {label}; the current voice speaks until then")),
            Some(Ok(())) => Reply::state(format!("speaking with {label}")),
            Some(Err(e)) => Reply::state(format!("speaking with {label} until fscd restarts (not saved: {e:#})")),
        }
    }

    /// Point the audio engine at the language and voice now set, fetching
    /// the voice first if it isn't here. `sample`: say hello in it once
    /// it's loaded. Returns the voice.
    fn apply_voice(&mut self, sample: bool) -> String {
        let here = |v: &str| fsc_core::models::has_voice(v);
        let (whisper, voice, speak_with) = {
            let st = &mut self.st;
            let voice = config::voice_for(&st.spoken, &st.piper_voice);
            if sample && voice != st.voice_name {
                st.sample_for = Some(voice.clone());
            }
            if here(&voice) {
                st.wanted = None;
                st.voice_name = voice.clone();
            } else {
                // Until it's here, the voice in use carries on if it speaks
                // this language; otherwise speech pauses.
                st.wanted = Some(voice.clone());
                let fits = config::voice_language(&st.voice_name) == st.spoken.code && here(&st.voice_name);
                if !fits {
                    st.voice_name = voice.clone();
                }
            }
            (st.spoken.whisper.clone(), voice, st.voice_name.clone())
        };
        self.audio.set_language(whisper, speak_with);
        if here(&voice) {
            let label = fsc_core::voices::find(&voice).map(|v| v.label).unwrap_or(&voice);
            self.flash_meta(&fill("VOICE: {name}", &[("name", &label.to_uppercase())]));
        } else {
            self.fetch_voice(&voice);
        }
        self.push_tray();
        voice
    }

    /// Download `voice` in the background (once at a time per voice).
    fn fetch_voice(&mut self, voice: &str) {
        {
            let st = &mut self.st;
            if st.downloads.iter().any(|v| fsc_core::models::same_download(v, voice)) {
                // Already coming: just show its progress again.
                if st.fetching.as_ref().is_none_or(|(v, _)| v != voice) {
                    st.fetching = Some((voice.to_string(), 0));
                }
                return;
            }
            st.downloads.push(voice.to_string());
            st.fetching = Some((voice.to_string(), 0));
        }
        self.flash_meta_for(tr("DOWNLOADING VOICE…"), Duration::from_secs(60));
        self.push_tray();
        let tx = self.events.clone();
        let voice = voice.to_string();
        std::thread::spawn(move || {
            let files = fsc_core::models::voice_files(&voice);
            let size = |m: &fsc_core::models::ModelFile| m.path.metadata().map_or(0, |f| f.len());
            // All its files together. A voice that isn't listed is nearly all
            // in its first, whose size comes with it.
            let all = fsc_core::voices::find(&voice).map(|v| v.mb as u64 * 1_000_000);
            let mut last = u32::MAX;
            let mut result = Ok(None);
            for (i, m) in files.iter().enumerate() {
                if m.path.exists() {
                    continue;
                }
                let before: u64 = files.iter().map(size).sum();
                let r = fsc_core::models::download(m, |done, total| {
                    let pct = match all.or(total.filter(|_| i == 0)) {
                        Some(t) => ((before + done) * 100 / t.max(1)).min(99) as u32,
                        None => 99,
                    };
                    if pct != last && pct % 5 == 0 {
                        last = pct;
                        let _ = tx.send_blocking(AppEvent::VoiceFetch { voice: voice.clone(), progress: Ok(Some(pct)) });
                    }
                });
                if let Err(e) = r {
                    result = Err(format!("{e:#}"));
                    break;
                }
            }
            let _ = tx.send_blocking(AppEvent::VoiceFetch { voice, progress: result });
        });
    }

    fn voice_fetch(&mut self, voice: String, progress: Result<Option<u32>, String>) {
        // Another may have been picked since that comes in the same download.
        let voice = self.st.wanted.clone().filter(|w| fsc_core::models::same_download(w, &voice)).unwrap_or(voice);
        let current = self.st.wanted.as_deref() == Some(voice.as_str()) || self.st.voice_name == voice;
        match progress {
            Ok(Some(pct)) => {
                let st = &mut self.st;
                if current && st.fetching.is_none() {
                    st.fetching = Some((voice.clone(), pct));
                }
                if let Some(f) = st.fetching.as_mut().filter(|(v, _)| *v == voice) {
                    f.1 = pct;
                }
                if current {
                    self.flash_meta_for(&fill("DOWNLOADING VOICE · {pct}%", &[("pct", &pct.to_string())]), Duration::from_secs(60));
                }
            }
            Ok(None) => {
                eprintln!("fsc: downloaded voice {voice}");
                self.end_fetch(&voice);
                if current {
                    let st = &mut self.st;
                    st.wanted = None;
                    st.voice_name = voice.clone();
                    let unsaved = st.unsaved.take_if(|(v, _)| *v == voice);
                    if unsaved.is_some()
                        && let Err(e) = Config::save_value("voice", "piper_voice", &voice)
                    {
                        eprintln!("fsc: could not save the voice: {e:#}");
                    }
                    let whisper = self.st.spoken.whisper.clone();
                    self.audio.set_language(whisper, voice);
                    self.restore_meta();
                }
            }
            Err(e) => {
                eprintln!("fsc: could not download voice {voice}: {e}");
                self.end_fetch(&voice);
                // Back to what was there: the voice in use speaks on.
                let st = &mut self.st;
                if st.wanted.as_deref() == Some(voice.as_str()) {
                    st.wanted = None;
                }
                if let Some((_, previous)) = st.unsaved.take_if(|(v, _)| *v == voice) {
                    st.piper_voice = previous;
                }
                if current {
                    self.flash_meta_for(tr("VOICE DOWNLOAD FAILED"), Duration::from_secs(8));
                    notify(&fill("Couldn't download the voice {voice}: {e}", &[("voice", &voice), ("e", &e.to_string())]));
                }
            }
        }
        self.push_tray();
    }

    /// `voice`'s download is over (another may have started since).
    fn end_fetch(&mut self, voice: &str) {
        let st = &mut self.st;
        st.downloads.retain(|v| !fsc_core::models::same_download(v, voice));
        if st.fetching.as_ref().is_some_and(|(v, _)| fsc_core::models::same_download(v, voice)) {
            st.fetching = None;
        }
    }

    /// `fsc my-voice`: learn the user's voice, forget it, or say whether it's known.
    fn my_voice(&mut self, action: Option<&str>) -> Reply {
        match action {
            None => match fsc_audio::voice_learned() {
                Some(secs) => Reply::state(format!(
                    "FSC knows your voice (learned from {secs:.0} s of speech): {}",
                    match self.cfg.voice.only_my_voice {
                        OnlyMyVoice::All => "only it wakes FSC and goes on with a conversation",
                        OnlyMyVoice::FollowUps => "only it goes on with a conversation",
                        OnlyMyVoice::Off => "but anyone's goes, as only_my_voice is \"off\"",
                    }
                )),
                None => Reply::state("FSC doesn't know your voice: `fsc my-voice learn` teaches it"),
            },
            Some("forget") => {
                if self.st.learning.is_some() {
                    self.stop_learning();
                }
                let known = fsc_audio::voice_learned().is_some();
                self.audio.forget_voice();
                self.st.my_voice = false;
                self.push_tray();
                self.flash_meta(tr("VOICE FORGOTTEN"));
                Reply::state(if known { "forgot your voice: anyone's goes again" } else { "FSC didn't know your voice" })
            }
            Some("learn") => {
                if self.st.learning.is_some() {
                    return Reply::state("already learning your voice: read the passage in the popup aloud");
                }
                if !self.st.voice.loaded || self.st.analyzing {
                    return Reply::err("the voice models are still loading: try again in a moment");
                }
                if !self.st.voice.stt {
                    return Reply::err("speech recognition isn't working (run `fsc fetch-models`)");
                }
                self.cancel_listen();
                self.end_conversation();
                self.interrupt();
                self.show(false);
                let item = self.history.push_item(Kind::Reply, tr(LEARN_TEXT));
                self.history.trim(MAX_EXCHANGES);
                self.effects.push(Effect::HistoryShown(true));
                self.scroll_to_end(true);
                let have = fsc_core::models::verified(&fsc_core::models::speaker_file())
                    && fsc_core::models::speaker_path().exists();
                self.st.learning = Some(Learning { item, fetching: !have });
                if have {
                    self.audio.learn_voice(item);
                    self.flash_meta_for(tr("LEARNING YOUR VOICE · READ ALOUD"), Duration::from_secs(60));
                } else if self.st.speaker_fetching {
                    // Still downloading from a try that was stopped: learning starts when it's done.
                    self.flash_meta_for(tr("DOWNLOADING VOICE RECOGNITION…"), Duration::from_secs(60));
                } else {
                    self.fetch_speaker();
                }
                self.refresh();
                Reply::state(if have {
                    "learning your voice: read the passage in the popup aloud (Esc stops)"
                } else {
                    "downloading the voice recognition model (28 MB); then read the passage in the popup aloud (Esc stops)"
                })
            }
            Some(other) => Reply::err(format!("unknown: {other:?} (learn or forget)")),
        }
    }

    /// `fsc analyze` and the tray's Analyze PC: find out afresh which speech
    /// models this PC is fast enough for. It can't hear anyone meanwhile.
    fn analyze(&mut self) -> Reply {
        if !self.st.voice.loaded {
            return Reply::err("the voice models are still loading: try again in a moment");
        }
        if self.st.analyzing {
            return Reply::state("already analyzing this PC");
        }
        self.st.analyzing = true;
        self.st.analyze_waits = true;
        self.push_tray();
        // Only now, at the click, not when it begins: it may have been closed
        // since. (Nor over the app that a dictation is being typed into.)
        if !self.headless() && !self.st.dictating.as_ref().is_some_and(|d| d.heard) {
            self.st.spot_opened = false; // it stays, wake phrase or not
            self.show(false);
        }
        self.begin_analysis();
        Reply::state("analyzing this PC: it can't hear you for up to half a minute (`fsc log` says what it chose)")
    }

    /// Start the analysis that's asked for, once what's been said is written
    /// out: that isn't to be lost.
    fn begin_analysis(&mut self) {
        let st = &self.st;
        let hearing = st.transcribing || matches!(st.spot, Spot::Hearing | Spot::Finishing);
        if !st.analyze_waits || hearing || st.dictating.as_ref().is_some_and(|d| d.heard) {
            return;
        }
        self.st.analyze_waits = false;
        if self.st.dictating.is_some() {
            self.stop();
        }
        self.cancel_listen();
        self.end_conversation();
        // A reply on its way still arrives, as text.
        self.hush();
        self.st.voice_turn = false;
        self.audio.analyze();
        self.flash_meta_for(tr("ANALYZING YOUR PC · ONE MOMENT"), Duration::from_secs(120));
    }

    fn stop_learning(&mut self) {
        if let Some(l) = self.st.learning.take() {
            self.history.set_text(l.item, tr("Stopped learning your voice."));
            if !l.fetching {
                self.audio.stop_learning();
            }
            self.restore_meta();
            self.refresh();
            // (Not at once: this may be to make way for something else.)
            self.timer(Duration::ZERO, Timer::Waiting);
        }
    }

    /// `fsc live-text` and the tray's Live text: show what's being said as
    /// it's said (saved as `voice.live_text`), downloading the language's
    /// model first if need be.
    fn set_live_text(&mut self, on: Option<bool>) -> Reply {
        let on = on.unwrap_or(!self.cfg.voice.live_text);
        self.cfg.voice.live_text = on;
        let saved = Config::save_value("voice", "live_text", on);
        let code = self.live_language();
        let said = match code {
            _ if !on => {
                self.audio.set_live_text(false);
                self.flash_meta(tr("LIVE TEXT OFF"));
                "live text off".to_string()
            }
            Some(code) if fsc_core::models::has_live(code) => {
                self.audio.set_live_text(true);
                self.flash_meta(tr("LIVE TEXT ON"));
                "live text on".to_string()
            }
            Some(_) => {
                self.fetch_live();
                "live text on, once its model is downloaded".to_string()
            }
            None => {
                let name = upper(self.st.spoken.language().native);
                self.flash_meta_for(&fill("NO LIVE TEXT IN {name} YET", &[("name", &name)]), Duration::from_secs(6));
                format!(
                    "live text on, but there's none in {} yet: only English, German, Spanish, Chinese and Vietnamese",
                    self.st.spoken.language().name
                )
            }
        };
        self.push_tray();
        match saved {
            Ok(()) => Reply::state(said),
            Err(e) => Reply::state(format!("{said} until fscd restarts (not saved: {e:#})")),
        }
    }

    /// The language live text would be in, if it can be: the one spoken
    /// (not "auto"), where there's a model for it.
    fn live_language(&self) -> Option<&'static str> {
        let sp = &self.st.spoken;
        (sp.whisper == sp.code).then_some(sp.code).filter(|c| fsc_core::models::LIVE_LANGUAGES.contains(c))
    }

    /// With live text on, download the language's model if it isn't here
    /// (once at a time); the audio side takes it up once it's in.
    fn fetch_live(&mut self) {
        let Some(code) = self.live_language().filter(|c| self.cfg.voice.live_text && !fsc_core::models::has_live(c)) else { return };
        if self.st.live_fetching.is_some() {
            return;
        }
        self.st.live_fetching = Some(0);
        self.flash_meta_for(tr("DOWNLOADING LIVE TEXT…"), Duration::from_secs(60));
        self.push_tray();
        let tx = self.events.clone();
        std::thread::spawn(move || {
            let files = fsc_core::models::live_files(code);
            let mut result = Ok(None);
            let mut last = u32::MAX;
            for (i, m) in files.iter().enumerate() {
                if m.path.exists() {
                    continue;
                }
                let r = fsc_core::models::download(m, |done, total| {
                    // Mostly the decoder: count by files, and within the big ones.
                    let within = total.map_or(0, |t| done * 100 / t.max(1)) as usize;
                    let pct = ((i * 100 + within) / files.len()).min(99) as u32;
                    if pct != last && pct.is_multiple_of(5) {
                        last = pct;
                        let _ = tx.send_blocking(AppEvent::LiveFetch(Ok(Some(pct))));
                    }
                });
                if let Err(e) = r {
                    result = Err(format!("{e:#}"));
                    break;
                }
            }
            let _ = tx.send_blocking(AppEvent::LiveFetch(result));
        });
    }

    fn live_fetch(&mut self, progress: Result<Option<u32>, String>) {
        match progress {
            Ok(Some(pct)) => {
                self.st.live_fetching = Some(pct);
                self.flash_meta_for(&fill("DOWNLOADING LIVE TEXT · {pct}%", &[("pct", &pct.to_string())]), Duration::from_secs(60));
            }
            Ok(None) => {
                eprintln!("fsc: downloaded the live-text model");
                self.st.live_fetching = None;
                let on = self.cfg.voice.live_text;
                self.audio.set_live_text(on);
                self.flash_meta_for(tr(if on { "LIVE TEXT ON" } else { "LIVE TEXT OFF" }), Duration::from_secs(4));
                // The language may have changed meanwhile.
                self.fetch_live();
            }
            Err(e) => {
                eprintln!("fsc: could not download the live-text model: {e}");
                self.st.live_fetching = None;
                self.flash_meta_for(tr("LIVE TEXT: DOWNLOAD FAILED"), Duration::from_secs(8));
            }
        }
        self.push_tray();
    }

    /// The speaker model isn't here: download it, then start learning.
    fn fetch_speaker(&mut self) {
        self.flash_meta_for(tr("DOWNLOADING VOICE RECOGNITION…"), Duration::from_secs(60));
        self.st.speaker_fetching = true;
        if cfg!(test) {
            return; // it would go in the user's own folder
        }
        let tx = self.events.clone();
        std::thread::spawn(move || {
            let m = fsc_core::models::speaker_file();
            let mut last = u32::MAX;
            let r = fsc_core::models::download(&m, |done, total| {
                let pct = total.map_or(0, |t| (done * 100 / t.max(1)).min(99) as u32);
                if pct != last && pct % 5 == 0 {
                    last = pct;
                    let _ = tx.send_blocking(AppEvent::SpeakerFetch(Ok(Some(pct))));
                }
            });
            let _ = tx.send_blocking(AppEvent::SpeakerFetch(r.map(|_| None).map_err(|e| format!("{e:#}"))));
        });
    }

    fn speaker_fetch(&mut self, progress: Result<Option<u32>, String>) {
        if !matches!(progress, Ok(Some(_))) {
            self.st.speaker_fetching = false;
        }
        let Some(l) = self.st.learning.as_mut().filter(|l| l.fetching) else { return };
        match progress {
            Ok(Some(pct)) => self.flash_meta_for(&fill("DOWNLOADING VOICE RECOGNITION · {pct}%", &[("pct", &pct.to_string())]), Duration::from_secs(60)),
            Ok(None) => {
                eprintln!("fsc: downloaded the voice recognition model");
                l.fetching = false;
                self.audio.learn_voice(l.item);
                self.flash_meta_for(tr("LEARNING YOUR VOICE · READ ALOUD"), Duration::from_secs(60));
                self.refresh();
            }
            Err(e) => {
                eprintln!("fsc: could not download the voice recognition model: {e}");
                let item = l.item;
                self.st.learning = None;
                self.history.set_text(item, &fill("Couldn't download the voice recognition model: {e}", &[("e", &e.to_string())]));
                self.flash_meta_for(tr("DOWNLOAD FAILED"), Duration::from_secs(8));
                self.send_waiting();
            }
        }
    }

    /// Learning the user's voice ended.
    fn learned(&mut self, id: u64, result: Result<f32, String>) {
        // One that was stopped, ending after another began.
        if self.st.learning.as_ref().is_none_or(|l| l.item != id) {
            if result.is_ok() {
                self.st.my_voice = true;
                self.push_tray();
            }
            return;
        }
        let Some(l) = self.st.learning.take() else { return };
        self.st.viz.set_spectrum(None);
        let text = match &result {
            Ok(secs) => {
                self.st.my_voice = true;
                self.push_tray();
                self.flash_meta_for(tr("VOICE LEARNED"), Duration::from_secs(6));
                let how = match self.cfg.voice.only_my_voice {
                    OnlyMyVoice::All => tr("From now on only your voice wakes FSC and goes on with a conversation."),
                    OnlyMyVoice::FollowUps => tr("From now on only your voice goes on with a conversation."),
                    OnlyMyVoice::Off => tr("It isn't used yet: only_my_voice is \"off\" in the settings."),
                };
                fill(
                    "Learned your voice from {secs} seconds of speech. {how} The talk key still works for anyone. My voice ▸ Forget it in the tray (or fsc my-voice forget) undoes this.",
                    &[("secs", &format!("{secs:.0}")), ("how", how)],
                )
            }
            Err(e) if e == "stopped" => tr("Stopped learning your voice.").to_string(),
            Err(e) => {
                self.flash_meta_for(tr("VOICE NOT LEARNED"), Duration::from_secs(8));
                fill("Couldn't learn your voice: {e}.", &[("e", e)])
            }
        };
        self.history.set_text(l.item, &text);
        self.scroll_to_end(true);
        self.refresh();
        self.send_waiting();
    }

    /// Hand the conversation to another agent: this session ends (saving
    /// memory) and the next prompt goes to `kind`. Remembered in the config.
    fn switch_agent(&mut self, kind: AgentKind) -> Reply {
        // Reread the config so edits to the agent's own table count.
        let mut cfg = Config::load().unwrap_or_else(|e| {
            eprintln!("fsc: {e:#}; using the settings fscd started with");
            self.cfg.clone()
        });
        self.st.agents = AgentKind::ALL.map(|k| cfg.available(k));
        if kind == self.st.agent {
            self.push_tray();
            return Reply::state(format!("already using {}", kind.name()));
        }
        if !cfg.available(kind) {
            self.push_tray();
            let prog = cfg.program(kind);
            return Reply::err(if prog.is_empty() {
                "set `command` in the [acp] section of config.toml first".to_string()
            } else {
                format!("{} isn't installed (no `{prog}` found)", kind.name())
            });
        }
        cfg.agent.backend = kind;
        let saved = Config::save_backend(kind);
        if let Err(e) = &saved {
            eprintln!("fsc: could not save the agent choice: {e:#}");
        }
        self.leave_asides(true);
        self.close_saved();
        // The asides start with these. (The home stays as it was.)
        let home = self.cfg.agent.home.take();
        self.cfg.agent = fsc_core::config::AgentConfig { home, ..cfg.agent.clone() };
        self.cfg.claude = cfg.claude.clone();
        self.cfg.codex = cfg.codex.clone();
        self.cfg.antigravity = cfg.antigravity.clone();
        self.cfg.opencode = cfg.opencode.clone();
        self.cfg.acp = cfg.acp.clone();
        {
            let st = &mut self.st;
            self.claude.switch(&cfg, st.session_dirty);
            // Whether this session saves follows the setting it started
            // with; the next one goes by the config as it is now.
            st.memory_saving |= st.session_dirty && st.memory_on;
            st.memory_on = cfg.memory();
            st.session_dirty = false;
            st.cut_off = None;
            for w in &mut st.waiting {
                w.cut = None;
            }
            st.last_activity = None;
            st.agent = kind;
            st.model = pretty_model(&cfg.model_hint());
            // The new agent says what it offers once it's up.
            st.choices = Choices::default();
        }
        self.add_divider(&fill("NOW {name}", &[("name", &upper(tr(kind.name())))]));
        self.flash_meta(&fill("AGENT: {name}", &[("name", &upper(tr(kind.name())))]));
        self.push_tray();
        match saved {
            Ok(()) => Reply::state(format!("switched to {}", kind.name())),
            Err(e) => Reply::state(format!("switched to {} for now (not saved: {e:#})", kind.name())),
        }
    }

    /// Called every minute: rotate an idle session in the background so the
    /// next question doesn't wait for the memory save.
    pub fn tick_idle(&mut self) {
        let st = &self.st;
        let quiet = !st.claude.busy() && st.asides_running() == 0 && !st.conversation && st.listening.is_none() && !st.speaking && !st.transcribing;
        if quiet && self.session_idle() {
            self.rotate_session();
        }
        timings::keep();
        // A new day: reports can be sent again.
        self.push_tray();
    }

    fn add_divider(&mut self, text: &str) {
        if self.history.is_empty() {
            return;
        }
        self.history.push_item(Kind::Note, &divider(text));
        self.history.trim(MAX_EXCHANGES);
    }

    /// Quit, saving memory first if this session had any exchanges (or
    /// waiting for a save already under way).
    /// `fsc restart` and the tray's Restart: quit as Quit does, saving what's
    /// to be remembered, and start again.
    fn restart(&mut self) -> Reply {
        let r = self.may_restart();
        if r.ok && !self.st.quitting {
            self.st.restarting = true;
            self.quit();
        }
        r
    }

    /// Whether to restart. Not if that would fail: then there'd be nothing
    /// left to say why.
    fn may_restart(&mut self) -> Reply {
        if self.st.quitting {
            return if self.st.restarting { Reply::state("already restarting") } else { Reply::err("it's quitting") };
        }
        if let Err(e) = crate::restart::possible() {
            let e = format!("{e:#}");
            eprintln!("fsc: not restarted: {e}");
            let said = fill("Couldn't restart: {e}", &[("e", e.trim())]);
            notify(&said);
            if !self.headless() {
                self.st.spot_opened = false;
                self.show(false);
                self.history.push_item(Kind::Error, &format!("! {said}"));
                self.effects.push(Effect::Scroll { force: true });
            }
            self.flash_meta_for(tr("COULDN'T RESTART"), Duration::from_secs(8));
            return Reply::err(format!("not restarted: {e}"));
        }
        Reply::state("restarting")
    }

    fn quit(&mut self) {
        self.leave_asides(true);
        self.close_saved();
        let st = &mut self.st;
        let wait = (st.memory_on && st.session_dirty || st.memory_saving) && !st.quitting;
        st.quitting = true;
        if !wait {
            self.effects.push(Effect::Quit { again: self.st.restarting });
            return;
        }
        // Also when a save is already running (from an idle rotation), so
        // no new session is started after it.
        self.end_session(true);
        self.flash_meta_for(tr("SAVING MEMORY…"), QUIT_WAIT);
        // Don't hang forever if the save stalls.
        self.timer(QUIT_WAIT, Timer::QuitAnyway);
    }

    /// The wake phrase was spotted while it's still being said: show it's
    /// listening now, rather than once all of it has been heard.
    fn on_wake_spotted(&mut self) {
        if self.st.listening.is_some() || self.st.transcribing || self.st.spot != Spot::None {
            return;
        }
        self.st.spot = Spot::Hearing;
        self.st.spot_opened = !self.open;
        self.st.viz.set_spectrum(None);
        self.asked = Some(Asked::now("wake phrase"));
        self.show(false);
        self.asked = None;
        self.refresh();
    }

    /// What was spotted wasn't the wake phrase: back to how things were.
    fn on_wake_dropped(&mut self) {
        if self.st.spot == Spot::None {
            return;
        }
        self.st.spot = Spot::None;
        self.st.viz.set_spectrum(None);
        // Not while it's in use: something typed, a reply, a question.
        let st = &self.st;
        let idle = st.listening.is_none()
            && !st.transcribing
            && !st.claude.busy()
            && !st.speaking
            && st.asks.is_empty()
            && self.entry_empty;
        if std::mem::take(&mut self.st.spot_opened) && idle {
            self.hide();
        }
        self.refresh();
    }

    /// The wake phrase was heard ("custard fish[, <command>]").
    fn on_wake(&mut self, command: Option<String>) {
        if std::mem::take(&mut self.st.spot) == Spot::Closed {
            return; // closed while it was being said
        }
        self.st.spot_opened = false;
        self.asked = Some(Asked::now("wake phrase"));
        self.show(false);
        self.asked = None;
        // (Not while this PC is analyzed: nobody would be listening.)
        let start_conversation = self.cfg.voice.conversation && !self.st.conversation && !self.st.analyzing;
        self.st.empty_follow_ups = 0;
        if start_conversation {
            self.st.conversation = true;
            self.audio.set_conversation(true);
        }
        // "Custard fish, yes" to a permission question.
        if let (Some(id), Some(c)) = (self.st.asks.first().map(|a| a.ask.id.clone()), &command)
            && permission::parse_answer(c, self.st.spoken.language()).is_some()
        {
            self.stop_speaking();
            return self.spoken_answer(&id, c);
        }
        match command {
            // Replying? Saying the name is talking over it: stop it and send
            // this once it has stopped.
            Some(c) => match self.command_in(&c).filter(|cmd| self.takes(*cmd, true)) {
                Some(cmd) => self.spoken_command(cmd, false),
                None => {
                    // Over "Let me check…", or an aside's answer, it goes on.
                    let cut = self.audio.saying();
                    let along = self.goes_on(cut.as_deref());
                    if along {
                        let rest = self.make_way(cut.as_deref());
                        self.say_rest(rest);
                    }
                    self.ask_or_queue(c, true, along);
                }
            },
            None => self.listen_inner(false, false),
        }
    }

    /// Whether a command heard as a whole transcript is one for FSC now, not
    /// an answer to the agent: "continue" or "cancel" are only FSC's while
    /// it's speaking (or "stop", the agent working; or after the wake phrase).
    fn takes(&self, c: SpokenCommand, woken: bool) -> bool {
        let speaking = self.st.speaking || self.st.speech_pending;
        match c {
            SpokenCommand::Resume => speaking,
            SpokenCommand::Stop => woken || speaking || self.st.claude.busy() || self.st.asides_running() > 0,
            _ => true,
        }
    }

    /// The short command `text` is, if it's one and they're on.
    fn command_in(&self, text: &str) -> Option<SpokenCommand> {
        self.cfg.voice.commands.then(|| commands::heard(text, self.st.spoken.language().code)).flatten()
    }

    /// A short command said to the assistant itself, not the agent. `over`:
    /// said over its speech, which the engine has held, resumed or left
    /// paused as the command needs.
    fn spoken_command(&mut self, c: SpokenCommand, over: bool) {
        eprintln!("fsc: spoken command: {c:?}");
        self.st.empty_follow_ups = 0;
        let speaking = self.st.speaking || self.st.speech_pending;
        match c {
            SpokenCommand::Stop if !speaking && !self.st.claude.busy() && self.st.asides_running() == 0 => self.flash_meta(tr("NOTHING TO STOP")),
            SpokenCommand::Stop => {
                self.stop_reply();
                self.flash_meta(tr("STOPPED"));
            }
            SpokenCommand::Pause if speaking => {
                if !over {
                    self.audio.hold_speech(true);
                }
                // Outside a conversation nothing hears a plain "go on".
                let go_on = upper(fsc_core::commands::say(SpokenCommand::Resume, self.st.spoken.code));
                let say = if self.st.conversation {
                    fill("WAITING · SAY {go_on}", &[("go_on", &go_on)])
                } else {
                    fill("WAITING · SAY {phrase}, {go_on}", &[("phrase", &self.st.wake_phrase.to_uppercase()), ("go_on", &go_on)])
                };
                self.flash_meta_for(&say, Duration::from_secs(10));
            }
            SpokenCommand::Pause => self.flash_meta(tr("NOTHING TO PAUSE")),
            SpokenCommand::Resume => {
                self.audio.hold_speech(false);
                if speaking {
                    self.flash_meta(tr("GOING ON"));
                }
            }
            // Read again now, the rest of a reply still coming wouldn't be
            // spoken (`reading`); over speech, that carries on.
            SpokenCommand::Repeat if self.st.claude.busy() => self.flash_meta(tr("STILL ANSWERING · ASK AGAIN WHEN IT'S DONE")),
            SpokenCommand::Repeat => match self.last_heard() {
                Some(id) => {
                    if self.st.reading == Some(id) {
                        self.stop_speaking(); // else reading it again stops it
                    }
                    return self.read_aloud(id);
                }
                None => self.flash_meta(tr("NOTHING TO REPEAT")),
            },
            SpokenCommand::Louder | SpokenCommand::Quieter => {
                let up = c == SpokenCommand::Louder;
                let v = step(self.cfg.voice.volume, up, VOLUME_STEP, VOLUME_RANGE);
                self.cfg.voice.volume = v;
                self.audio.set_volume(v);
                if let Err(e) = Config::save_value("voice", "volume", two_places(v)) {
                    eprintln!("fsc: volume {v} until fscd restarts (not saved: {e:#})");
                }
                let at_end = v == if up { VOLUME_RANGE.1 } else { VOLUME_RANGE.0 };
                let pct = format!("{:.0}", v * 100.0);
                let pct = [("pct", pct.as_str())];
                self.flash_meta(&match (up, at_end) {
                    (true, true) => fill("VOICE AS LOUD AS IT GOES · {pct}%", &pct),
                    (false, true) => fill("VOICE AS QUIET AS IT GOES · {pct}%", &pct),
                    (true, false) => fill("VOICE LOUDER · {pct}%", &pct),
                    (false, false) => fill("VOICE QUIETER · {pct}%", &pct),
                });
                if !speaking {
                    self.speak(self.st.spoken.language().phrases.sample.to_string());
                }
            }
            SpokenCommand::Faster | SpokenCommand::Slower => {
                let up = c == SpokenCommand::Faster;
                let v = step(self.cfg.voice.speech_rate, up, SPEED_STEP, SPEED_RANGE);
                if let Err(e) = self.talk_at(v) {
                    eprintln!("fsc: speech rate {v} until fscd restarts (not saved: {e:#})");
                }
                let pct = format!("{:.0}", v * 100.0);
                let pct = [("pct", pct.as_str())];
                self.flash_meta(&if up { fill("TALKING FASTER · {pct}%", &pct) } else { fill("TALKING SLOWER · {pct}%", &pct) });
                if !speaking {
                    self.speak(self.st.spoken.language().phrases.sample.to_string());
                }
            }
            SpokenCommand::NewConversation => self.new_conversation(),
            SpokenCommand::HangUp => return self.hang_up(),
            SpokenCommand::Mute => {
                let _ = self.command(Command::Mute { on: Some(true) });
                return self.hang_up();
            }
        }
        self.refresh();
        self.maybe_follow_up();
    }

    /// In a conversation, the user talked over the reply: it's stopped (the
    /// agent's turn too, if it's still going), and what they're saying is
    /// already being listened to.
    fn on_interrupted(&mut self, cut: Option<String>, stop: bool) {
        // Something read aloud isn't the agent's reply.
        let reading = self.st.reading.is_some();
        let asking = !self.st.asks.is_empty();
        let goes_on = self.goes_on(cut.as_deref());
        // What's being said may be an aside's answer.
        let beside = self.over_aside(cut.as_deref());
        let stop = stop && !asking && !reading;
        let mut rest = Vec::new();
        if stop {
            self.stop_reply();
            self.flash_meta(tr("STOPPED"));
        } else if goes_on || asking {
            // Talking over a permission question answers it: the turn waits.
            // Over "Let me check", the work goes on.
            rest = self.make_way(cut.as_deref());
        } else {
            self.keep_unheard(cut.as_deref());
            self.interrupt();
        }
        if !self.st.conversation {
            // Ended meanwhile: the engine is listening for nobody.
            self.cancel_audio();
            return;
        }
        self.st.cut_off = cut.filter(|_| !reading && !stop && (!goes_on || beside) && !asking);
        self.st.empty_follow_ups = 0;
        self.listen_inner(true, goes_on && !stop && !asking);
        self.say_rest(rest);
        self.st.speech_started = true;
        self.refresh();
    }

    /// The agent is at work, and hasn't begun its answer: what the user says
    /// now isn't said over that, and doesn't stop the work.
    fn works(&self) -> bool {
        let st = &self.st;
        self.cfg.voice.keep_listening && !st.stopping
            && (matches!(st.claude, Phase::Thinking | Phase::Working)
                // Only an aside is asking for permission.
                || (st.claude == Phase::Asking && st.asks.iter().all(|a| self.aside_of(&a.ask.id).is_some())))
    }

    /// Something new to ask. While the agent works on something else (it
    /// was, when the user began saying this: `along`) it's added to that, or
    /// waits its turn. Over a reply, that's stopped first. Nothing said is
    /// thrown away as "busy".
    fn ask_or_queue(&mut self, text: String, voice: bool, along: bool) {
        let adds = self.st.cut_off.is_none() && self.adds(&text);
        // More about what's being done, but the agent can't take it now.
        let after = !adds && self.st.cut_off.is_none() && self.is_more(&text);
        let after = after.then_some(self.st.asides_made);
        // (With the main one done, "stop" and "also…" are about the asides.)
        if !self.st.claude.busy() && self.st.asides_running() > 0 && self.st.cut_off.is_none() {
            let code = self.st.spoken.language().code;
            if commands::heard(&text, code) == Some(SpokenCommand::Stop) {
                return self.spoken_command(SpokenCommand::Stop, false);
            }
            if adds {
                self.add_remark(&text, voice);
                return self.maybe_follow_up();
            }
        }
        let waits = after.is_some() && self.st.asides_running() > 0;
        if !self.st.claude.busy() && self.st.waiting.is_empty() && !waits {
            // The reply may still be being spoken: stop it, and forget any
            // speech still owed to it. Unless it only waited for this.
            if !along || !(self.st.speaking || self.st.speech_pending) {
                self.interrupt();
                self.ask(&text, voice);
                return;
            }
        }
        let busy = self.st.claude.busy();
        if busy && !(self.cfg.voice.keep_listening && !self.st.stopping && (along || !voice || self.works())) {
            let w = self.show_prompt(&text, voice);
            self.enqueue(w);
            self.interrupt();
            self.flash_meta(tr("STOPPING · THEN ASKING"));
            return;
        }
        // Even with spoken commands off: nothing else said would stop it.
        if busy && commands::heard(&text, self.st.spoken.language().code) == Some(SpokenCommand::Stop) {
            return self.spoken_command(SpokenCommand::Stop, false);
        }
        if busy && adds {
            self.add_remark(&text, voice);
        } else {
            let mut w = self.show_prompt(&text, voice);
            // Worked on right away, beside what's going on, unless others
            // wait already.
            w.in_turn = after;
            if after.is_none() && self.aside_free() && self.st.waiting.is_empty() {
                self.st.heard_at = None;
                self.start_aside(w);
                self.scroll_to_end(true);
                if !busy && !along {
                    self.hush();
                }
                return self.maybe_follow_up();
            }
            w.note = self.history.append_to_group(w.group, Kind::Note, &format!("— {}", tr("WAITING ITS TURN")));
            self.enqueue(w);
            self.st.heard_at = None;
            self.flash_meta(tr("WAITING ITS TURN"));
            self.scroll_to_end(true);
            if !busy && !along {
                self.hush(); // done with the reply before it
            }
        }
        self.maybe_follow_up();
    }

    /// Whether `text` is to be added to what's being done: it's more about
    /// that, and the agent can be told while it works.
    fn adds(&self, text: &str) -> bool {
        self.st.agent.takes_more() && self.st.attached.is_none() && self.is_more(text)
    }

    /// Whether `text` is more about the last question ("also…").
    fn is_more(&self, text: &str) -> bool {
        (self.st.current.is_some() || self.last_aside().is_some())
            && fsc_core::remarks::adds(text, self.st.spoken.language().code)
    }

    /// Last in line, but for what was said over a reply: it's about that.
    fn enqueue(&mut self, w: Waiting) {
        if w.cut.is_some() { self.st.waiting.push_front(w) } else { self.st.waiting.push_back(w) }
    }

    /// Without a conversation, the mic was only held for this reply: let it
    /// go once the turn and its speech are both finished.
    fn maybe_release_mic(&self) {
        let st = &self.st;
        let quiet = !st.speaking && !st.speech_pending && st.listening.is_none() && st.dictating.is_none();
        if !st.conversation && !st.claude.busy() && st.waiting.is_empty() && quiet {
            self.audio.release_mic();
        }
    }

    /// Stop all speech, a reading among it. Asides' answers that weren't
    /// begun are told later.
    fn stop_speaking(&mut self) {
        let cut = self.audio.saying();
        self.keep_unheard(cut.as_deref());
        self.audio.stop_speaking();
        self.st.stops_out += 1;
        // Speech that hadn't begun ends without a word from the engine.
        self.st.speech_pending = false;
        self.end_reading();
        self.silence_wait();
    }

    /// Stop speaking, and say no more of what's written so far.
    fn hush(&mut self) {
        self.stop_speaking();
        self.st.sentences.clear();
        self.st.held.clear();
    }

    /// Stop speaking because the user asked for just that: the conversation
    /// goes on (once the engine says it's done, if it was speaking).
    fn stop_reading(&mut self) {
        self.st.told.clear();
        self.stop_speaking();
        self.maybe_release_mic();
        self.maybe_follow_up();
    }

    /// A spoken question, nothing heard back yet, and the agent is off
    /// looking something up: say so, once, or it seems not to have heard.
    fn say_checking(&mut self) {
        let st = &self.st;
        let quiet = st.wait.as_ref().is_some_and(|w| w.due && !w.said)
            && st.current.as_ref().is_some_and(|c| c.text.trim().is_empty())
            && !st.speaking
            && !st.speech_pending
            && !st.transcribing
            && (st.listening.is_none() || st.ear_open());
        if quiet && st.voice_turn && st.claude == Phase::Working && st.asks.is_empty() && self.should_speak() {
            self.speak(self.st.spoken.language().phrases.checking.to_string());
        }
    }

    /// The first words of the answer are here: shown, or about to be spoken.
    fn answer_begins(&mut self, spoken: bool) {
        let to_voice = spoken && !self.st.speaking;
        if let Some(w) = &mut self.st.wait {
            w.answers(to_voice, Instant::now());
        }
    }

    fn silence_wait(&mut self) {
        if std::mem::take(&mut self.st.beside_speaks) {
            return; // not its answer
        }
        if let Some(w) = &mut self.st.wait {
            w.silenced();
        }
        self.log_wait();
    }

    /// Log where the wait for the answer went, once that's all known.
    fn log_wait(&mut self) {
        if let Some(w) = self.st.wait.take_if(|w| w.known()) {
            w.time();
            eprintln!("fsc: {}", w.line(self.st.agent.name()));
        }
    }

    /// The reading (if any) is over: its speaker goes back to the start.
    fn end_reading(&mut self) {
        match self.st.reading.take() {
            Some(SELECTION) => self.marker("", false),
            Some(id) => self.history.update(id, |b| b.reading = false),
            None => {}
        }
    }

    fn speak(&mut self, text: String) {
        self.st.speech_pending = true;
        if let Some(w) = &mut self.st.wait {
            w.said = true;
        }
        self.st.told.push(asides::Told { text: text.clone(), reply: None, aside: None });
        self.audio.speak(text);
    }

    /// Speak a sentence of the agent's reply (`reply` in the history): once
    /// an aside's permission question is answered, if one is open.
    fn say(&mut self, text: String, reply: u64) {
        if asides::waits(&text) {
            return; // that's for us
        }
        if self.aside_asking() {
            return self.st.held.push((text, reply));
        }
        self.speak(text);
        if let Some(t) = self.st.told.last_mut() {
            t.reply = Some(reply);
        }
    }

    /// In a conversation, start listening again once the reply is fully
    /// done: the agent's turn finished and nothing left to say. Before that,
    /// anything that waited for it; while the agent works, along with that.
    fn maybe_follow_up(&mut self) {
        self.put_aside_asks();
        if self.send_waiting() {
            return;
        }
        self.fill_asides();
        let st = &self.st;
        // With asides at work it goes on listening along, with no hanging up.
        let beside = self.cfg.voice.keep_listening && st.asides_running() > 0 && st.by_voice();
        // A permission question asked by voice: listen for the answer.
        let answering = st.asks.first().is_some_and(|a| self.asked_by_voice(&a.ask.id)) && st.answer_tries < MAX_ANSWER_TRIES;
        let next_question = st.conversation && !st.claude.busy() && !beside && st.empty_follow_ups < MAX_EMPTY_FOLLOW_UPS;
        let ready = (answering || next_question)
            && !st.speaking
            && !st.speech_pending
            && st.listening.is_none()
            && !st.transcribing;
        if ready && self.is_open() {
            let along = self.works() && self.st.asks.is_empty();
            self.listen_inner(true, along);
        } else if next_question && st.along && st.listening.is_some() && st.follow_up && !st.speaking && !st.speech_pending {
            // Listening since the agent began: from now on it's for a
            // follow-up, and hangs up if there's none.
            self.st.along = false;
            self.audio.listen_follow_up();
            if !self.st.speech_started {
                self.flash_meta_for(tr("GO AHEAD · ESC ENDS CONVERSATION"), Duration::from_secs(5));
            }
            self.refresh();
        } else {
            self.listen_along();
        }
    }

    /// In a conversation, go on listening while the agent works, for more
    /// about that, the next question, or "stop". Its speech has right of
    /// way, unless the user is speaking. Whether it has begun to.
    fn listen_along(&mut self) -> bool {
        let st = &self.st;
        let ready = self.cfg.voice.keep_listening
            && st.conversation
            && st.by_voice()
            && st.voice.stt
            && (st.claude.busy() || st.asides_running() > 0)
            && !st.stopping
            && st.deaf < MAX_EMPTY_FOLLOW_UPS
            && st.asks.is_empty()
            && !st.speaking
            && !st.speech_pending
            && (st.listening.is_none() || (st.follow_up && !st.along))
            && !st.transcribing
            && st.dictating.is_none()
            && st.learning.is_none()
            && st.reading.is_none()
            && st.spot == Spot::None;
        if !ready || !self.is_open() {
            return false;
        }
        let st = &mut self.st;
        if st.listening.is_none() {
            st.listening = Some(Instant::now());
            st.speech_started = false;
            st.viz.set_spectrum(None);
        }
        st.follow_up = true;
        st.along = true;
        self.audio.listen_along();
        self.refresh();
        true
    }

    /// User-initiated listening (hotkey, tray, `fsc listen`).
    fn listen(&mut self) {
        self.st.empty_follow_ups = 0;
        self.st.answer_tries = 0;
        self.listen_inner(false, false);
    }

    /// `along`: what's said now isn't said over the reply, which goes on (not
    /// a follow-up: found out here).
    fn listen_inner(&mut self, follow_up: bool, mut along: bool) {
        // The mic is taking dictation (letting go of the talk key ends that).
        if self.st.dictating.is_some() {
            return;
        }
        let voice = self.st.voice;
        self.show(false);
        if self.st.analyzing {
            return self.flash_meta(tr("ANALYZING YOUR PC · ONE MOMENT"));
        }
        if !voice.loaded {
            self.flash_meta(tr("VOICE MODELS STILL LOADING"));
            return;
        }
        if !voice.stt {
            self.flash_meta(tr("NO SPEECH MODEL · FSC FETCH-MODELS"));
            return;
        }
        if self.st.learning.is_some() {
            self.flash_meta(tr("LEARNING YOUR VOICE · ESC STOPS"));
            return;
        }
        if self.st.listening.is_some() {
            // The talk key, with a follow-up waited for: from now on it
            // counts however quietly it's said.
            if !follow_up && (self.st.follow_up || self.st.along) {
                self.audio.listen();
                if self.st.along {
                    self.st.follow_up = false;
                    self.refresh();
                }
                if !self.st.speech_started {
                    // This press is a tap or a hold of its own.
                    self.st.listening = Some(Instant::now());
                    self.flash_meta(tr("SPEAK NOW"));
                }
            }
            return;
        }
        // Barge-in: talking over a reply stops it. A permission question is
        // answered instead: the turn waits. Nor does it stop the agent's work.
        let mut rest = Vec::new();
        if !follow_up {
            let cut = self.audio.saying();
            along = self.goes_on(cut.as_deref()) && self.st.asks.is_empty();
            if self.st.asks.is_empty() && !along { self.interrupt() } else { rest = self.make_way(cut.as_deref()) }
        }
        let start_conversation = self.cfg.voice.conversation && !self.st.conversation;
        let st = &mut self.st;
        st.listening = Some(Instant::now());
        st.speech_started = false;
        st.transcribing = false;
        st.spot = Spot::None;
        st.spot_opened = false;
        st.follow_up = follow_up;
        st.along = along;
        st.viz.set_spectrum(None);
        if start_conversation {
            st.conversation = true;
            self.audio.set_conversation(true);
        }
        if follow_up && along {
            self.audio.listen_along();
        } else if follow_up {
            self.audio.listen_follow_up();
        } else {
            self.audio.listen();
        }
        self.say_rest(rest);
        self.refresh();
    }

    /// `fsc stop` / push-to-talk release.
    fn stop(&mut self) {
        if self.st.dictating.take().is_some() {
            self.cancel_audio();
            self.marker("", false);
            self.send_waiting();
            return self.refresh();
        }
        match self.st.listening {
            // A quick tap: keep listening, the VAD ends the utterance.
            Some(_) if self.st.ear_open() => self.stop_reply(),
            Some(t) if t.elapsed() < TAP => {}
            Some(_) => self.audio.finish(),
            None => self.stop_reply(),
        }
    }

    /// Push-to-talk released. Only ends a recording: if the VAD already ended
    /// it (you paused before letting go), the question is on its way and must
    /// not be interrupted.
    fn release(&mut self) {
        if let Some(d) = &self.st.dictating {
            if !d.heard && d.started.elapsed() >= TAP {
                self.audio.finish();
            }
            return;
        }
        if let Some(t) = self.st.listening
            && !self.st.ear_open()
            && t.elapsed() >= TAP
        {
            self.audio.finish();
        }
    }

    /// Stop the reply: the agent's turn and any speech.
    fn interrupt(&mut self) {
        self.hush();
        if self.st.claude.busy() {
            self.st.stopping = true;
            self.claude.interrupt();
        }
    }

    /// Stop the reply because the user asked for just that: what was to be
    /// asked once it stopped isn't.
    fn stop_reply(&mut self) {
        self.st.added.clear();
        self.stop_asides();
        for w in std::mem::take(&mut self.st.waiting) {
            let text = format!("— {}", tr("NOT ASKED"));
            match w.note {
                Some(note) => self.history.set_text(note, &text),
                None => _ = self.history.append_to_group(w.group, Kind::Note, &text),
            }
        }
        self.interrupt();
    }

    fn cancel_audio(&mut self) {
        self.audio.cancel();
        self.st.cancels_out += 1;
    }

    fn cancel_listen(&mut self) {
        if self.st.learning.is_some() {
            self.stop_learning();
        }
        let st = &mut self.st;
        // Also abandon a transcription in progress: its transcript is then
        // dropped when it arrives instead of being sent.
        let was = st.listening.take().is_some() | std::mem::take(&mut st.transcribing);
        st.along = false;
        if was {
            st.viz.set_spectrum(None);
            self.cancel_audio();
            self.refresh();
        }
    }

    pub fn new_conversation(&mut self) {
        self.cancel_listen();
        // A reply under way belongs to the conversation being left, and so
        // does a question waiting for it to stop. The stop is answered with
        // the turn's end even if the agent has lost track of it, so a new
        // question is always taken.
        self.stop_reply();
        self.end_session(false);
        self.drop_report();
        self.history.clear();
        self.effects.push(Effect::HistoryShown(false));
        self.flash_meta(tr("NEW CONVERSATION"));
    }

    fn show(&mut self, focus: bool) {
        if !self.open && !self.headless() {
            // Timed until it's on screen (`on_screen`), from when it was asked.
            self.showing = Some(self.asked.unwrap_or(Asked::now("")));
        }
        if !self.open && self.cfg.context.window {
            // Before the popup takes focus: what the user was looking at.
            self.st.outside = crate::screen::outside();
        }
        self.open = true;
        if self.headless() {
            self.push_tray();
            return;
        }
        self.effects.push(Effect::Show { focus });
    }

    /// The popup's first frame since it was asked to come up is on screen:
    /// how long that took goes in the log (`fsc report` gathers it).
    pub fn on_screen(&mut self) {
        if let Some(a) = self.showing.take() {
            let by = if a.by.is_empty() { String::new() } else { format!(" ({})", a.by) };
            let step = match a.by {
                "wake phrase" => Step::PopupWake,
                "key" => Step::PopupKey,
                _ => Step::PopupOther,
            };
            timings::took(step, a.at.elapsed());
            eprintln!("fsc: popup on screen after {:.3}s{by}", a.at.elapsed().as_secs_f32());
        }
    }

    pub fn hide(&mut self) {
        // Closing the popup is a "no" to anything still waiting for permission.
        let open: Vec<String> = self.st.asks.iter().map(|a| a.ask.id.clone()).collect();
        for id in open {
            self.send_answer(&id, Answer::Deny);
            self.close_ask(&id, &format!("󰅖 {}", tr("DENIED (CLOSED)")));
        }
        self.drop_report();
        self.cancel_listen();
        self.end_conversation();
        if self.st.spot != Spot::None {
            self.st.spot = Spot::Closed;
        }
        self.st.spot_opened = false;
        self.open = false;
        self.showing = None;
        self.st.outside = (None, None);
        if self.st.attached.take().is_some() {
            self.effects.push(Effect::Attached(false));
        }
        if !self.headless() {
            self.effects.push(Effect::Hide);
        }
        self.next_ask();
    }

    /// The agent wants to use a tool that needs your OK: show a card with
    /// buttons and, in a voice turn, ask out loud and listen for the answer.
    fn on_permission(&mut self, ask: PermissionAsk) {
        if !self.is_open() || self.headless() {
            self.show(false);
            let how = if self.headless() { " (fsc allow / fsc deny)" } else { "" };
            let shown = fsc_core::ui_text::language();
            let agent = tr(self.st.agent.name());
            if shown.is_english() {
                notify(&format!("{agent} wants to {}.{how}", ask.action));
            } else {
                let question = if ask.id.starts_with(SCREEN_ASK) {
                    ask.spoken.clone()
                } else {
                    shown.question(ask.kind, ask.tool.split(" · ").next().unwrap_or(&ask.tool))
                };
                notify(&format!("{agent}: {question}{how}"));
            }
        }
        let buttons: Vec<&str> = BUTTONS
            .into_iter()
            .filter(|(_, a)| *a != Answer::Always || ask.can_always)
            .map(|(t, _)| tr(t))
            .collect();
        let card = Card {
            ask_id: ask.id.clone(),
            action: sentence(&ask.action),
            below: false,
            detail: ask.detail.clone().unwrap_or_default(),
            buttons: buttons.join(","),
            answered: false,
            note: String::new(),
        };
        // The card names the tool itself; drop the plain line just shown for it.
        let beside = self.aside_group(&ask.id);
        if beside.is_none()
            && let Some(cur) = self.st.current.as_mut()
            && cur.last_tool.as_ref().is_some_and(|(t, _)| *t == ask.tool)
            && let Some((_, line)) = cur.last_tool.take()
        {
            self.history.remove(line);
        }
        // Like tool lines: above the reply text.
        let reply = self.st.current.as_ref().map(|c| c.reply);
        let title = format!("󰒓  {} · {}", ask.tool.to_uppercase(), tr("ALLOW?"));
        let id = match beside.and_then(|g| self.history.append_to_group(g, Kind::Ask, &title)) {
            Some(id) => {
                self.history.update(id, |b| b.card = card);
                id
            }
            None => self.history.insert_card(reply, &title, card),
        };
        self.effects.push(Effect::HistoryShown(true));
        self.st.asks.push(OpenAsk { ask: ask.clone(), card: id });
        self.audio.set_asking(true);
        if let Some(w) = &mut self.st.wait {
            w.asks(true, Instant::now());
        }
        let first = self.st.asks.len() == 1;
        if self.st.listening.is_some() && self.st.along && !self.st.speech_started {
            if self.asked_by_voice(&ask.id) {
                self.cancel_listen(); // it listens for the answer next
            } else if !self.st.follow_up {
                self.st.along = false; // the talk key: what's said is the answer
            }
        }
        self.set_claude(Phase::Asking);
        self.scroll_to_end(false);
        if first {
            self.put_question(&ask);
        }
    }

    /// Read the question aloud (when replies are spoken) and listen for the answer.
    fn put_question(&mut self, ask: &PermissionAsk) {
        self.st.answer_tries = 0;
        if self.speaks(self.asked_by_voice(&ask.id)) {
            // Finish the sentence in progress first.
            // (Not before what's held back of that reply.)
            if self.should_speak()
                && !self.aside_asking()
                && self.st.held.is_empty()
                && let Some(rest) = self.st.sentences.flush()
            {
                self.speak(rest);
            }
            let lang = self.st.spoken.language();
            // The screen's question is already in the language shown, which is this one.
            let question = if lang.is_english() || ask.id.starts_with(SCREEN_ASK) {
                ask.spoken.clone()
            } else {
                // "Google Calendar · create event" -> "Google Calendar".
                lang.question(ask.kind, ask.tool.split(" · ").next().unwrap_or(&ask.tool))
            };
            self.speak(format!("{question} {}", choices(lang).0));
        }
        self.maybe_follow_up();
    }

    /// An answer heard on the mic. "Always" counts as a plain yes: anything
    /// within earshot (a video, a call on speaker) can say it, and a saved
    /// rule outlives the moment. ALWAYS takes a click, or typing it.
    fn spoken_answer(&mut self, id: &str, text: &str) {
        let lang = self.st.spoken.language();
        if let Some(answer) = permission::parse_answer(text, lang) {
            if answer == Answer::Always {
                self.answer_ask_noted(id, Answer::Once, &format!("󰄬 {}", tr("ALLOWED ONCE · ALWAYS NEEDS A CLICK")));
            } else {
                self.answer_ask(id, answer);
            }
            return;
        }
        self.st.answer_tries += 1;
        if self.st.answer_tries < MAX_ANSWER_TRIES {
            let (spoken, meta) = choices(lang);
            self.flash_meta(meta);
            if !text.trim().is_empty() && self.speaks(self.asked_by_voice(id)) {
                self.speak(format!("{} {spoken}", lang.phrases.sorry));
            }
            self.maybe_follow_up();
        } else {
            self.flash_meta_for(tr("ANSWER WITH THE BUTTONS"), Duration::from_secs(8));
        }
    }

    fn answer_ask(&mut self, id: &str, answer: Answer) {
        // Nothing can be saved for this request: an "always" is a plain allow.
        let can_always = self.st.asks.iter().find(|a| a.ask.id == id).is_some_and(|a| a.ask.can_always);
        let answer = if answer == Answer::Always && !can_always { Answer::Once } else { answer };
        let note = match answer {
            Answer::Once => format!("󰄬 {}", tr("ALLOWED")),
            Answer::Always => format!("󰄬 {}", tr("ALLOWED · WON'T ASK AGAIN")),
            Answer::Deny => format!("󰅖 {}", tr("DENIED")),
        };
        self.answer_ask_noted(id, answer, &note);
    }

    /// Send `answer`, mark the card with `note`, and move on to the next question.
    fn answer_ask_noted(&mut self, id: &str, answer: Answer, note: &str) {
        self.send_answer(id, answer);
        if self.close_ask(id, note) {
            self.next_ask();
        }
    }

    /// The question being asked is closed: ask the next one, or carry on.
    fn next_ask(&mut self) {
        match self.st.asks.first().map(|a| a.ask.clone()) {
            Some(ask) => self.put_question(&ask),
            None if self.st.claude == Phase::Asking => {
                // fscd's own question may come with no turn going (another
                // program's agent uses `fsc mcp`).
                let held = std::mem::take(&mut self.st.held);
                self.set_claude(match self.st.current {
                    Some(_) if held.is_empty() => Phase::Working,
                    Some(_) => Phase::Responding,
                    None => Phase::Idle,
                });
                for (text, reply) in held {
                    if self.should_speak() {
                        self.say(text, reply);
                    }
                }
                self.maybe_follow_up();
            }
            None => {}
        }
    }

    /// Replace a question's buttons with what became of it. Whether it was
    /// the one being asked (the first).
    fn close_ask(&mut self, id: &str, note: &str) -> bool {
        // Closed without an answer: the screen tool waiting on it is refused.
        if let Some((_, reply)) = self.st.screen_ask.take_if(|(waiting, _)| waiting == id) {
            let _ = reply.send(Err("the question wasn't answered".into()));
        }
        let Some(i) = self.st.asks.iter().position(|a| a.ask.id == id) else { return false };
        let open = self.st.asks.remove(i);
        self.st.answer_tries = 0;
        let none_left = self.st.asks.is_empty();
        if none_left {
            self.audio.set_asking(false);
        }
        if let Some(w) = &mut self.st.wait {
            w.asks(!none_left, Instant::now());
        }
        self.history.update(open.card, |b| {
            b.card.buttons.clear();
            b.card.answered = true;
            b.card.note = note.to_string();
        });
        // Was hearing the answer to it: that isn't a new prompt, nor the
        // answer to the next question.
        let hearing = self.st.listening.is_some() || self.st.transcribing;
        if i == 0 && hearing && !self.st.along && self.st.claude.busy() {
            self.cancel_listen();
        }
        i == 0
    }

    /// Nobody spoke: end the conversation and, like ending a call, put the
    /// popup away shortly after, unless you've started something meanwhile.
    fn hang_up(&mut self) {
        self.end_conversation();
        self.flash_meta_for(tr("CONVERSATION ENDED"), HANG_UP_CLOSE);
        self.timer(HANG_UP_CLOSE, Timer::HangUp);
    }

    /// "Hang up": stop speaking and release the mic so the headset can go
    /// back to its high-quality playback profile. A reply still streaming
    /// finishes as text (with a notification, since the popup is hidden).
    fn end_conversation(&mut self) {
        let st = &mut self.st;
        st.cut_off = None;
        let was = st.conversation;
        st.conversation = false;
        st.follow_up = false;
        if was {
            st.voice_turn = false;
            for w in st.waiting.iter_mut().chain(&mut st.added).chain(st.asides.iter_mut().map(|a| &mut a.w)) {
                w.speak = false;
            }
            st.speech_pending = false;
            st.sentences.clear();
            st.held.clear();
            self.stop_speaking();
            for r in &mut self.st.ready {
                r.hung_up = true;
            }
            self.audio.set_conversation(false);
        }
    }

    // --- drawing --------------------------------------------------------------

    /// One animation frame: `dt` seconds since the last, the visualiser `w` wide.
    pub fn frame(&mut self, dt: f64, viz_w: f64) {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.016 };
        self.st.clock += dt;
        self.st.viz.tick(dt as f32, viz_w);
    }

    /// Nothing drawn here moves until something happens. (The status line
    /// only does while listening, when the visualiser does too.)
    pub fn still(&self) -> bool {
        self.st.viz.still()
    }

    pub fn draw_viz(&self, w: f64, h: f64, scale: f64) -> Option<Frame> {
        let mut c = Canvas::new(w, h, scale)?;
        self.st.viz.draw(&mut c, w, h, &self.st.palette);
        Some(c.frame())
    }

    /// The dot-matrix status line, with a blinking record dot while listening.
    pub fn draw_status(&self, w: f64, h: f64, scale: f64) -> Option<Frame> {
        let mut c = Canvas::new(w, h, scale)?;
        let st = &self.st;
        let p = &st.palette;
        let phase = st.phase();
        let y = (h - (dotfont::ROWS - 1) as f64 * STATUS_PITCH) / 2.0;
        let mut x = STATUS_DOT;
        // Also while it works, if it would hear the user then.
        if phase == Phase::Listening || st.ear_open() {
            let a = 0.55 + 0.45 * (st.clock * 4.0).sin().abs();
            c.fill_circle(4.0, h / 2.0, 4.0, p.accent, a);
            x += 14.0;
        }
        let on = if matches!(phase, Phase::Error | Phase::Asking) { p.accent } else { p.fg };
        // In the language shown where the dot font has all its words' letters, else English.
        let label = if dotfont::draws_status() { tr(phase.label()) } else { phase.label() };
        dotfont::draw(&mut c, label, x, y, STATUS_PITCH, STATUS_DOT, (on, 1.0), (p.fg, 0.10), Some((p.bg, 0.5)));
        Some(c.frame())
    }

    pub fn draw_panel(&self, w: f64, h: f64, regions: panel::Regions, scale: f64) -> Option<Frame> {
        let mut c = Canvas::new(w, h, scale)?;
        panel::draw(&mut c, w, h, &self.st.palette, regions, self.panel_look());
        Some(c.frame())
    }

    pub fn panel_look(&self) -> panel::Look {
        let ui = &self.cfg.ui;
        let (style, frost) = (ui.style, acrylic_tint(ui.opacity));
        // Neubrutalism's flat faces are solid, whatever the opacity.
        let solid = style == Style::Neubrutalism;
        let look = |framed, opacity: f64, gradient: bool, edge| panel::Look {
            framed,
            opacity: if solid { 1.0 } else { opacity },
            gradient: gradient && !solid,
            edge,
            style,
            frost,
            layer: ui.surface == Surface::Layer && cfg!(target_os = "linux"),
            corner: panel::RADIUS,
        };
        match ui.surface {
            Surface::Layer => look(true, ui.opacity, ui.gradient, true),
            // macOS: rounded, over the system's glass, tinted by `opacity`
            // (none by default, like the system's own launcher). With
            // `glass = false`, or a style whose shapes need a solid ground,
            // a solid panel.
            Surface::Window if cfg!(target_os = "macos") => match self.glass() {
                true => look(true, ui.opacity, ui.gradient, false),
                false => look(true, 1.0, false, true),
            },
            // Windows: nothing rounds or fades the window for us, so it's
            // drawn as the layer is, on a window with an alpha channel
            // (`alpha_windows`). Over the system's blur, the window is the
            // system's shape, so the panel takes its corners.
            Surface::Window if cfg!(windows) => panel::Look {
                corner: if self.glass() { panel::WINDOWS_RADIUS } else { panel::RADIUS },
                ..look(true, ui.opacity, ui.gradient, true)
            },
            // Opaque: Hyprland's `opacity` window rule makes it see-through.
            Surface::Window | Surface::Headless => look(false, 1.0, false, false),
        }
    }

    pub fn style(&self) -> Style {
        self.cfg.ui.style
    }

    pub fn styled_caret(&self) -> bool {
        self.cfg.ui.caret
    }

    /// macOS: the system's glass behind the panel. Not under neumorphic
    /// and neubrutalism, whose shapes are drawn on a solid ground.
    /// Windows 11 (22H2 and later): the system's acrylic, under acrylic
    /// only. Elsewhere the compositor blurs, or not, by its own rules.
    pub fn glass(&self) -> bool {
        let ui = &self.cfg.ui;
        if cfg!(windows) {
            ui.glass && ui.style == Style::Acrylic && crate::platform::window_backdrop()
        } else {
            ui.glass && matches!(ui.style, Style::Original | Style::Acrylic)
        }
    }

    // --- state helpers --------------------------------------------------------

    fn set_claude(&mut self, p: Phase) {
        self.st.claude = p;
        self.refresh();
    }

    /// Re-derive the displayed phase and push it everywhere.
    fn refresh(&mut self) {
        self.st.viz.phase = self.st.phase();
        // Live text shows until what was said is in the conversation.
        let st = &self.st;
        let still = st.listening.is_some() || st.transcribing || matches!(st.spot, Spot::Hearing | Spot::Finishing);
        if !st.live.is_empty() && !still {
            self.st.live.clear();
            self.effects.push(Effect::LiveText(String::new()));
        }
        self.push_tray();
    }

    fn set_theme(&mut self, mode: ThemeMode) {
        self.st.theme = mode;
        self.push_tray();
        self.refresh_palette();
    }

    /// Re-read colours from the desktop palette and accent.
    fn refresh_palette(&mut self) {
        let st = &self.st;
        let accent = self.accent_pin.or(st.desktop_accent);
        let mut palette = match st.palette_source {
            PaletteSource::Qt => Palette::from_system(st.system, accent, st.theme),
            // Until the files are read: the app's own, not Qt's.
            PaletteSource::Gtk if st.gtk == SystemColors::default() => Palette::new(st.theme, style::NOTHING_RED),
            PaletteSource::Gtk => Palette::from_system(st.gtk, accent, st.theme),
            // The app's own: only a pinned accent changes it.
            PaletteSource::App => Palette::new(st.theme, self.accent_pin.unwrap_or(style::NOTHING_RED)),
        };
        let look = self.panel_look();
        palette.bg = panel::ground(palette.bg, look.style, look.layer);
        if self.st.palette != palette {
            self.st.palette = palette;
            self.effects.push(Effect::Palette);
        }
    }

    fn push_tray(&mut self) {
        let st = &mut self.st;
        let state = IconState {
            phase: st.phase(),
            theme: if self.black_bar { ThemeMode::Dark } else { st.theme },
            muted: st.muted,
            accent: style::NOTHING_RED,
            shape: self.cfg.ui.tray_icon,
        };
        // Each update re-renders the icon at 6 sizes and signals the tray host.
        if st.tray_sent != Some(state) {
            st.tray_sent = Some(state);
            let _ = self.tray_tx.send(TrayUpdate::Icon(state));
        }
        let menu = tray::MenuState {
            wake_phrase: st.wake_phrase.clone(),
            agent: st.agent,
            agents: st.agents,
            choices: st.choices.clone(),
            mic: st.mic.clone(),
            mic_missing: st.mic_missing,
            speak: st.speak,
            palette: st.palette_source,
            style: self.cfg.ui.style,
            anchor: self.cfg.ui.anchor,
            placed: self.cfg.ui.placed(),
            language: st.spoken.code,
            voice: st.wanted.clone().unwrap_or_else(|| st.voice_name.clone()),
            fetching: st.fetching.clone(),
            speed: tray::percent(self.cfg.voice.speech_rate),
            my_voice: st.my_voice,
            live_text: self.cfg.voice.live_text,
            live_fetching: st.live_fetching,
            update: st.updates.shown.clone(),
            report: st.reports.shown(),
            analyzing: st.analyzing,
        };
        if st.menu_sent.as_ref() != Some(&menu) {
            st.menu_sent = Some(menu.clone());
            let _ = self.tray_tx.send(TrayUpdate::Menu(Box::new(menu)));
        }
    }

    fn set_meta(&mut self, text: String) {
        if self.meta != text {
            self.meta = text.clone();
            self.effects.push(Effect::Meta(text));
        }
    }

    fn restore_meta(&mut self) {
        let st = &self.st;
        let mode = st.choices.mode.as_ref().map(|m| format!("{}  ·  ", m.current_name().to_uppercase())).unwrap_or_default();
        let text = format!("{}  ·  {mode}󰌑 {}  ·  ESC", st.model, tr("SEND"));
        self.set_meta(text);
    }

    /// `fsc model` / `fsc mode` and the tray's Model and Mode menus: list
    /// what the agent offers, or switch (saved in the agent's config table).
    fn set_choice(&mut self, which: Setting, value: Option<String>) -> Reply {
        let (agent, sel) = (self.st.agent, self.st.choices.get(which).cloned());
        let what = if which == Setting::Mode { "mode" } else { "model" };
        let Some(value) = value else {
            let Some(sel) = sel else {
                return Reply::err(format!("{} hasn't offered any {what}s (it does once its session is up)", agent.name()));
            };
            let lines: Vec<String> = sel
                .options
                .iter()
                .map(|o| {
                    let mark = if o.id == sel.current { "*" } else { " " };
                    if o.name == o.id { format!("{mark} {}", o.id) } else { format!("{mark} {}  ({})", o.id, o.name) }
                })
                .collect();
            return Reply::state(lines.join("\n"));
        };
        let name = match &sel {
            Some(sel) => match sel.options.iter().find(|o| o.id == value) {
                Some(o) => o.name.clone(),
                None => return Reply::err(format!("{} has no {what} {value:?} (`fsc {what}` lists them)", agent.name())),
            },
            None => value.clone(),
        };
        self.claude.set(which, &value);
        self.cfg.set_choice(agent, which == Setting::Mode, &value);
        let (table, key) = Config::setting_key(agent, which == Setting::Mode);
        let saved = Config::save_value(table, key, &value);
        if let Err(e) = &saved {
            eprintln!("fsc: could not save the {what}: {e:#}");
        }
        let shown = name.to_uppercase();
        let shown = [("name", shown.as_str())];
        self.flash_meta(&if which == Setting::Mode { fill("MODE: {name}", &shown) } else { fill("MODEL: {name}", &shown) });
        match saved {
            Ok(()) => Reply::state(format!("{what} is now {name}")),
            Err(e) => Reply::state(format!("{what} is now {name} (not saved: {e:#})")),
        }
    }

    pub fn flash_meta(&mut self, text: &str) {
        self.flash_meta_for(text, Duration::from_millis(3000));
    }

    fn flash_meta_for(&mut self, text: &str, dur: Duration) {
        self.set_meta(text.to_string());
        self.st.meta_gen += 1;
        self.st.meta_flashing = true;
        self.timer(dur, Timer::Meta(self.st.meta_gen));
    }

    /// Show streamed text and the newest of it, once this pass of the event
    /// loop is over: repeated calls before then share that one flush.
    /// `force`: scroll even if you've scrolled up to read something.
    fn scroll_to_end(&mut self, force: bool) {
        self.scroll_force |= force;
        if !std::mem::replace(&mut self.flush_pending, true) {
            let _ = self.events.try_send(AppEvent::Flush);
        }
    }

    fn flush(&mut self) {
        self.flush_pending = false;
        self.show_current();
        let force = std::mem::take(&mut self.scroll_force);
        self.effects.push(Effect::Scroll { force });
    }
}

/// What fits the panel's status line.
fn short_meta(s: &str) -> String {
    const MAX: usize = 44;
    if s.chars().count() <= MAX {
        return s.to_string();
    }
    let mut out: String = s.chars().take(MAX - 1).collect();
    out.push('…');
    out
}

/// "search the web" -> "Search the web."
fn sentence(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => format!("{}{}.", f.to_uppercase(), c.as_str()),
        None => String::new(),
    }
}

/// How to ask for an answer: (spoken, status line). "Always" is never
/// offered by voice: see `spoken_answer`.
fn choices(lang: &Language) -> (&'static str, &'static str) {
    (lang.phrases.yes_no, tr("SAY YES OR NO"))
}

/// How opaque acrylic's panel is, from `[ui] opacity`: that, as in
/// HyprCustard, so one value looks the same in both. Left at its default,
/// which suits the solid styles, the panel is frosted all the same.
fn acrylic_tint(opacity: f64) -> f64 {
    let default = fsc_core::config::UiConfig::default().opacity;
    if (opacity - default).abs() < 1e-6 {
        return if cfg!(target_os = "macos") { 0.22 } else { 0.66 };
    }
    opacity.clamp(0.3, 0.95)
}

#[cfg(test)]
mod tests;
