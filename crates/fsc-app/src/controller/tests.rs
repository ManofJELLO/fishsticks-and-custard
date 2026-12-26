//! What the controller tells the agent and the audio engine, with neither
//! there.

use super::*;
use crate::tray_menu::ReportShown;
use fsc_core::lang::AskKind;

type Told<T> = Box<dyn FnMut() -> Vec<T>>;

struct Rig {
    c: Controller,
    agent: Told<String>,
    audio: Told<&'static str>,
    _events: async_channel::Receiver<AppEvent>,
    _rt: tokio::runtime::Runtime,
}

impl Rig {
    /// The popup is up, and a voice and whisper are loaded.
    fn new(change: impl FnOnce(&mut Config)) -> Self {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let _in = rt.enter();
        let mut cfg = Config::default();
        cfg.voice.language = "en".into();
        cfg.agent.parallel = 0; // the tests of asides turn them on
        change(&mut cfg);
        let (agent, asked) = AgentHandle::stand_in();
        let (audio, told) = AudioHandle::stand_in();
        let (tray, _) = mpsc::unbounded_channel();
        let (tx, events) = async_channel::unbounded();
        let mut c = Controller::new(cfg, Palette::new(ThemeMode::Dark, style::NOTHING_RED), None, agent, audio, tray, tx);
        c.st.voice = Voice { stt: true, tts: true, loaded: true };
        c.open = true;
        c.now = String::new;
        drop(_in);
        Rig { c, agent: Box::new(asked), audio: Box::new(told), _events: events, _rt: rt }
    }

    fn with<R>(&mut self, f: impl FnOnce(&mut Controller) -> R) -> R {
        let _in = self._rt.enter();
        f(&mut self.c)
    }

    fn agent(&mut self, e: AgentEvent) {
        self.with(|c| c.agent_event(e));
    }

    fn audio(&mut self, e: AudioEvent) {
        // The engine has done as it was told before it begins to speak.
        while matches!(e, AudioEvent::SpeakingStarted) && self.c.st.stops_out > 0 {
            self.with(|c| c.audio_event(AudioEvent::SpeechStopped));
        }
        self.with(|c| c.audio_event(e));
    }

    fn told(&mut self) -> (Vec<String>, Vec<&'static str>) {
        ((self.agent)(), (self.audio)())
    }

    fn permission(&mut self, id: &str) {
        self.agent(AgentEvent::Permission(ask(id, AskKind::Command, "Command", "run a command", "ls")));
    }
}

fn ask(id: &str, kind: AskKind, tool: &str, action: &str, detail: &str) -> PermissionAsk {
    PermissionAsk {
        id: id.into(),
        tool: tool.into(),
        action: action.into(),
        detail: Some(detail.into()),
        spoken: format!("May I {action}?"),
        kind,
        can_always: true,
    }
}

fn done(interrupted: bool) -> AgentEvent {
    AgentEvent::TurnDone { ok: true, interrupted, error: None }
}

#[test]
fn a_cancelled_question_is_never_asked() {
    let mut r = Rig::new(|_| {});
    r.with(Controller::listen);
    r.audio(AudioEvent::Transcribing);
    r.with(Controller::stop_all);
    // Talking again before the engine is done with the first.
    r.with(Controller::listen);
    r.told();
    r.audio(AudioEvent::Transcript("the old question".into()));
    assert!(r.told().0.is_empty());
    assert!(r.c.st.listening.is_some());
    r.audio(AudioEvent::Cancelled);
    r.audio(AudioEvent::Transcript("the new one".into()));
    assert_eq!(r.told().0, ["ask the new one"]);
}

#[test]
fn the_talk_key_answers_a_permission_question() {
    let mut r = Rig::new(|_| {});
    r.with(|c| c.ask("list my files", false));
    r.permission("a");
    r.told();
    r.with(Controller::listen);
    let (agent, audio) = r.told();
    assert!(agent.is_empty(), "the turn waits: {agent:?}");
    assert!(audio.contains(&"listen"));
    r.audio(AudioEvent::Transcript("Yes.".into()));
    assert_eq!(r.told().0, ["a Once"]);
    assert_eq!(r.c.st.claude, Phase::Working);
    // So does the wake phrase; anything else said after it is a question.
    r.permission("b");
    r.audio(AudioEvent::Wake { command: Some("no".into()) });
    assert_eq!(r.told().0, ["b Deny"]);
    r.permission("c");
    r.audio(AudioEvent::Wake { command: Some("what time is it".into()) });
    assert_eq!(r.told().0, ["interrupt"]);
}

#[test]
fn an_answer_goes_to_the_question_it_was_for() {
    let mut r = Rig::new(|_| {});
    r.with(|c| c.ask("tidy up", true));
    r.permission("a");
    r.permission("b");
    r.with(Controller::listen);
    r.audio(AudioEvent::Transcribing);
    r.told();
    // "Yes" is on its way when the agent takes the first one back.
    r.agent(AgentEvent::PermissionClosed { id: "a".into() });
    r.audio(AudioEvent::Transcript("Yes.".into()));
    let (agent, audio) = r.told();
    assert!(agent.is_empty(), "{agent:?}");
    // The second is asked now.
    assert!(audio.contains(&"cancel") && audio.contains(&"speak"), "{audio:?}");
    // Clicking the last one while its answer is being heard: that's no prompt.
    r.audio(AudioEvent::Cancelled);
    r.with(Controller::listen);
    r.audio(AudioEvent::Transcribing);
    r.with(|c| c.answer_button("b", "ALLOW"));
    r.audio(AudioEvent::Transcript("Yes.".into()));
    assert_eq!(r.told().0, ["b Once"]);
}

#[test]
fn a_question_with_no_turn_leaves_it_idle() {
    let mut r = Rig::new(|_| {});
    for close in [false, true] {
        let (reply, answer) = tokio::sync::oneshot::channel();
        r.with(|c| c.capture_event(crate::Capture::Begin { ask: true, reply }));
        assert_eq!(r.c.st.claude, Phase::Asking);
        if close {
            r.with(Controller::hide);
        } else {
            let id = r.c.st.asks[0].ask.id.clone();
            r.with(|c| c.answer_button(&id, "DENY"));
        }
        assert!(answer.blocking_recv().unwrap().is_err());
        assert_eq!(r.c.st.claude, Phase::Idle);
    }
    // One its tool gave up on doesn't stop the next.
    r.c.open = true;
    let (reply, gone) = tokio::sync::oneshot::channel();
    r.with(|c| c.capture_event(crate::Capture::Begin { ask: true, reply }));
    drop(gone);
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    r.with(|c| c.capture_event(crate::Capture::Begin { ask: true, reply }));
    assert!(answer.try_recv().is_err() && r.c.st.asks.len() == 1);
}

#[test]
fn stopping_drops_the_question_waiting_for_it() {
    for new in [false, true] {
        let mut r = Rig::new(|_| {});
        r.with(|c| c.ask("a long story", true));
        r.with(|c| c.ask_or_queue("something else".into(), true, false));
        r.with(if new { Controller::new_conversation } else { Controller::stop_all });
        r.told();
        r.agent(done(true));
        assert!(r.told().0.is_empty());
    }
}

#[test]
fn speech_stopped_before_it_began_isnt_waited_for() {
    let mut r = Rig::new(|_| {});
    r.with(|c| c.ask("hello", true));
    r.agent(AgentEvent::TextDelta("Hello there, how are you today?".into()));
    r.agent(done(false));
    r.c.st.conversation = true;
    assert!(r.c.st.speech_pending);
    let id = r.c.history.last_reply().unwrap();
    r.with(|c| c.read_aloud(id));
    r.told();
    // Clicked again before a sound was made: the conversation goes on.
    r.with(|c| c.read_aloud(id));
    assert!(r.told().1.contains(&"follow up"));
}

#[test]
fn nothing_is_said_into_dictation() {
    let mut r = Rig::new(|c| c.voice.speak = SpeakMode::Always);
    r.with(|c| c.ask("tell me about fish", false));
    r.c.st.dictating = Some(Dictation { started: Instant::now(), target: None, heard: false });
    r.told();
    r.agent(AgentEvent::TextDelta("Fish live in the sea, and some in rivers. They swim. ".into()));
    r.agent(done(false));
    r.with(Controller::read);
    let audio = r.told().1;
    assert!(!audio.contains(&"speak") && !audio.contains(&"release mic"), "{audio:?}");
}

#[test]
fn typing_takes_over_from_the_mic() {
    let mut r = Rig::new(|_| {});
    r.with(Controller::listen);
    r.told();
    assert!(r.with(|c| c.submit("typed instead")));
    let (agent, audio) = r.told();
    assert_eq!(agent, ["ask typed instead"]);
    assert_eq!(audio[0], "cancel");
}

#[test]
fn hanging_up_doesnt_close_on_the_wake_phrase() {
    let mut r = Rig::new(|_| {});
    r.with(Controller::hang_up);
    r.audio(AudioEvent::WakeSpotted);
    r.with(|c| c.timer_due(Timer::HangUp));
    assert!(r.c.is_open());
    r.audio(AudioEvent::WakeDropped);
    r.with(|c| c.timer_due(Timer::HangUp));
    assert!(!r.c.is_open());
}

#[test]
fn a_reply_cut_short_is_still_saved() {
    let dir = std::env::temp_dir().join(format!("fsc-test-saved-{}", std::process::id()));
    let mut r = Rig::new(|c| {
        c.history.save = true;
        c.history.local = false;
        c.agent.memory_path = Some(dir.clone());
    });
    r.with(|c| c.ask("why is the sky blue", false));
    r.agent(AgentEvent::TextDelta("Because of the".into()));
    r.with(Controller::new_conversation);
    r.agent(done(true));
    let saved = fsc_core::conversations::list(&fsc_core::conversations::dir(&r.c.cfg));
    let all = fsc_core::conversations::read(&saved[0].path).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!((saved.len(), all.len()), (1, 1));
    assert_eq!(all[0].question, "why is the sky blue");
    assert!(all[0].answer.starts_with("Because of the") && all[0].answer.contains("stopped"));
}

#[test]
fn only_the_screen_tool_allows_the_screen() {
    let tool = |action: &str| is_screen_tool(&ask("a", AskKind::Tool, "Tool", action, ""));
    assert!(tool("look at your screen") || is_screen_tool(&ask("a", AskKind::Tool, "Screen", "look at your screen", "")));
    assert!(tool("fsc look at screen"));
    let command = |detail: &str| is_screen_tool(&ask("a", AskKind::Command, "Command", "run a command", detail));
    assert!(command("Tool: fsc/look_at_screen"));
    assert!(!command("grep -r 'look at the screen' . && echo look_at_screen"));
    assert!(!command("cat look_at_screen"));
}

/// A conversation, with the agent at work on a spoken question.
fn at_work(change: impl FnOnce(&mut Config)) -> Rig {
    let mut r = Rig::new(change);
    r.with(Controller::listen);
    r.audio(AudioEvent::Transcript("What's on my calendar?".into()));
    r.agent(AgentEvent::ToolUse { name: "Calendar".into() });
    r
}

/// The user says `text`, as the engine tells it.
fn says(r: &mut Rig, text: &str) {
    r.audio(AudioEvent::SpeechStarted);
    r.audio(AudioEvent::Transcribing);
    r.audio(AudioEvent::Transcript(text.into()));
}

#[test]
fn what_it_looks_up_is_said_before_the_lookup() {
    let mut r = Rig::new(|_| {});
    r.c.now = || "Thursday, 2:10 PM".into();
    r.with(Controller::listen);
    r.audio(AudioEvent::Transcript("When's the next train to Boston?".into()));
    assert_eq!(r.told().0, ["ask (It's Thursday, 2:10 PM.)\n\nWhen's the next train to Boston?"]);
    // No space after the full stop yet, nor will there be before the tool ends.
    r.agent(AgentEvent::TextDelta("Looking up trains to Boston.".into()));
    assert!(!r.told().1.contains(&"speak"));
    r.agent(AgentEvent::ToolUse { name: "WebSearch".into() });
    r.agent(AgentEvent::ToolUse { name: "WebSearch".into() });
    let spoken = |r: &mut Rig| r.told().1.iter().filter(|a| **a == "speak").count();
    assert_eq!(spoken(&mut r), 1);
    let said = |r: &Rig| r.c.st.told.iter().map(|t| t.text.clone()).collect::<Vec<_>>();
    assert_eq!(said(&r), ["Looking up trains to Boston."]);
    // That will do: no "Let me check" on top of it.
    let group = r.c.st.current.as_ref().unwrap().group;
    r.with(|c| c.timer_due(Timer::Checking(group)));
    assert_eq!(spoken(&mut r), 0);
    r.agent(AgentEvent::TextDelta("\n\nAt ten past three, from platform two.".into()));
    r.agent(done(false));
    assert_eq!(said(&r), ["Looking up trains to Boston.", "At ten past three, from platform two."]);
    // The agent's own commands stay as they are.
    r.with(|c| c.ask("/compact", false));
    assert!(r.told().0.contains(&"ask /compact".to_string()));
}

#[test]
fn nothing_more_is_said_of_a_stopped_reply() {
    let mut r = Rig::new(|_| {});
    r.with(Controller::listen);
    r.audio(AudioEvent::Transcript("When's the next train to Boston?".into()));
    r.agent(AgentEvent::TextDelta("Looking up trains ".into()));
    r.with(Controller::stop_reply);
    r.told();
    // On its way when it was stopped.
    r.agent(AgentEvent::TextDelta("to Boston for this evening. One moment. ".into()));
    r.agent(AgentEvent::ToolUse { name: "WebSearch".into() });
    r.agent(done(true));
    assert!(!r.told().1.contains(&"speak"));
}

#[test]
fn it_listens_while_the_agent_works() {
    let mut r = at_work(|_| {});
    let (agent, audio) = r.told();
    assert_eq!(agent, ["ask What's on my calendar?"]);
    assert_eq!(audio.last(), Some(&"listen along"));
    // It says it's working, until the user speaks.
    assert_eq!(r.c.st.phase(), Phase::Working);
    r.audio(AudioEvent::SpeechStarted);
    assert_eq!(r.c.st.phase(), Phase::Listening);
    // A noise: it goes on.
    r.audio(AudioEvent::Transcribing);
    r.audio(AudioEvent::Transcript(String::new()));
    let (agent, audio) = r.told();
    assert!(agent.is_empty() && audio == ["listen along"], "{agent:?} {audio:?}");
    // The answer has right of way, and then it's a follow-up as ever.
    r.agent(AgentEvent::TextDelta("You have two meetings today, both of them online. ".into()));
    r.audio(AudioEvent::GaveWay);
    r.audio(AudioEvent::SpeakingStarted);
    r.agent(done(false));
    r.told();
    r.audio(AudioEvent::SpeakingDone);
    assert_eq!(r.told().1, ["follow up"]);
    // Off, it doesn't.
    let mut r = at_work(|c| c.voice.keep_listening = false);
    assert!(!r.told().1.contains(&"listen along"));
}

#[test]
fn the_next_question_waits_its_turn() {
    let mut r = at_work(|_| {});
    r.told();
    says(&mut r, "What's the weather like?");
    says(&mut r, "And who won the match?");
    let (agent, audio) = r.told();
    assert!(agent.is_empty(), "nothing is stopped: {agent:?}");
    assert_eq!(audio, ["listen along", "listen along"]);
    assert!(r.c.history.text().contains("weather"));
    assert_eq!(r.c.history.notes().matches("WAITING ITS TURN").count(), 2);
    // The answer comes while the user is speaking again: it waits for them,
    // and isn't taken for something they talked over.
    r.audio(AudioEvent::SpeechStarted);
    r.agent(AgentEvent::TextDelta("You have two meetings today, both of them online. ".into()));
    r.agent(done(false));
    r.audio(AudioEvent::Transcribing);
    r.audio(AudioEvent::Transcript("What about tomorrow?".into()));
    assert!(r.told().0.is_empty());
    // Heard to the end, then each in turn.
    r.audio(AudioEvent::SpeakingStarted);
    assert!(r.told().0.is_empty());
    r.audio(AudioEvent::SpeakingDone);
    assert_eq!(r.told().0, ["ask What's the weather like?"]);
    r.agent(done(false));
    assert_eq!(r.told().0, ["ask And who won the match?"]);
    r.agent(done(false));
    assert_eq!(r.told().0, ["ask What about tomorrow?"]);
    r.agent(done(false));
    assert!(r.told().0.is_empty());
    assert!(!r.c.history.notes().contains("WAITING"));
}

#[test]
fn more_about_it_is_added_where_the_agent_can() {
    let mut r = at_work(|_| {});
    r.told();
    says(&mut r, "Also check Sunday.");
    let (agent, audio) = r.told();
    assert!(agent.len() == 1 && agent[0].starts_with("add ") && agent[0].ends_with("Also check Sunday."), "{agent:?}");
    assert_eq!(audio, ["listen along"]);
    assert!(r.c.st.waiting.is_empty());
    // Another agent can't: it waits.
    let mut r = at_work(|c| c.agent.backend = AgentKind::Codex);
    r.told();
    says(&mut r, "Also check Sunday.");
    assert!(r.told().0.is_empty());
    r.agent(done(false));
    assert_eq!(r.told().0, ["ask Also check Sunday."]);
}

#[test]
fn stop_ends_the_work_and_what_waited() {
    for commands in [true, false] {
        for word in ["Stop.", "Never mind."] {
            let mut r = at_work(|c| c.voice.commands = commands);
            says(&mut r, "What's the weather like?");
            r.told();
            says(&mut r, word);
            assert_eq!(r.told().0, ["interrupt"]);
            assert!(r.c.history.notes().contains("NOT ASKED"));
            r.agent(done(true));
            let (agent, audio) = r.told();
            assert!(agent.is_empty(), "{agent:?}");
            assert_eq!(audio, ["follow up"]);
        }
    }
}

#[test]
fn a_yes_begun_before_the_question_is_no_answer() {
    let mut r = at_work(|_| {});
    r.audio(AudioEvent::SpeechStarted);
    r.permission("a");
    r.told();
    r.audio(AudioEvent::Transcribing);
    r.audio(AudioEvent::Transcript("Yes.".into()));
    assert!(r.told().0.is_empty());
    assert_eq!(r.c.st.asks.len(), 1);
    // Asked while nobody speaks: it stops listening along, to ask it.
    let mut r = at_work(|_| {});
    r.told();
    r.permission("a");
    let audio = r.told().1;
    assert!(audio.contains(&"cancel") && audio.contains(&"speak"), "{audio:?}");
    r.audio(AudioEvent::Cancelled);
    r.audio(AudioEvent::SpeakingStarted);
    r.audio(AudioEvent::SpeakingDone);
    r.audio(AudioEvent::Transcript("Yes.".into()));
    let (agent, audio) = r.told();
    assert_eq!(agent, ["a Once"]);
    assert_eq!(audio.last(), Some(&"listen along"));
}

#[test]
fn the_talk_key_and_the_wake_phrase_dont_stop_the_work() {
    // Typed, so nothing listens along.
    let mut r = Rig::new(|_| {});
    r.with(|c| c.ask("tidy my notes", false));
    r.told();
    r.with(Controller::listen);
    says(&mut r, "What time is it?");
    r.audio(AudioEvent::Wake { command: Some("and who won the match".into()) });
    assert!(r.told().0.is_empty());
    assert_eq!(r.c.st.waiting.len(), 2);
    // Pressed while it listens along, which is over if nothing's said.
    let mut r = at_work(|_| {});
    r.told();
    r.with(Controller::listen);
    assert_eq!(r.told(), (vec![], vec!["listen"]));
    assert_eq!(r.c.st.phase(), Phase::Listening);
    r.audio(AudioEvent::Transcript(String::new()));
    assert_eq!(r.told(), (vec![], vec!["listen along"]));
    // Over the reply itself, it stops that as ever.
    r.agent(AgentEvent::TextDelta("You have two meetings today, both of them online. ".into()));
    r.audio(AudioEvent::GaveWay);
    r.audio(AudioEvent::SpeakingStarted);
    r.with(Controller::listen);
    assert_eq!(r.told().0, ["interrupt"]);
}

#[test]
fn typing_while_it_works_waits_too() {
    let mut r = Rig::new(|_| {});
    r.with(|c| c.ask("tidy my notes", false));
    assert!(r.with(|c| c.submit("what time is it")));
    assert!(r.with(|c| c.submit("actually, only today's")));
    let agent = r.told().0;
    assert!(agent.len() == 2 && agent[1].starts_with("add "), "{agent:?}");
    r.agent(done(false));
    assert_eq!(r.told().0, ["ask what time is it"]);
    // Off, as before: it's told to wait.
    let mut r = Rig::new(|c| c.voice.keep_listening = false);
    r.with(|c| c.ask("tidy my notes", false));
    assert!(!r.with(|c| c.submit("what time is it")));
}

#[test]
fn hanging_up_leaves_the_work_and_what_waits() {
    let mut r = at_work(|_| {});
    says(&mut r, "What's the weather like?");
    r.told();
    r.with(Controller::hide);
    let (agent, audio) = r.told();
    assert!(agent.is_empty() && audio.contains(&"cancel"), "{agent:?} {audio:?}");
    r.agent(done(false));
    assert_eq!(r.told().0, ["ask What's the weather like?"]);
}

const MEETINGS: &str = "You have two meetings today, both of them online. ";

#[test]
fn a_mic_thats_gone_isnt_tried_all_the_while() {
    let mut r = at_work(|_| {});
    r.told();
    let mut again = 0;
    for _ in 0..50 {
        r.audio(AudioEvent::MicMissing(Some("Headset".into())));
        r.audio(AudioEvent::Transcript(String::new()));
        again += r.told().1.iter().filter(|a| **a == "listen along").count();
    }
    assert!(again < 5, "{again}");
    // After the reply it's tried as ever, and then it hangs up.
    r.agent(done(false));
    assert_eq!(r.told().1, ["follow up"]);
}

#[test]
fn what_waited_is_answered_as_text_once_hung_up() {
    let mut r = at_work(|_| {});
    says(&mut r, "What's the weather like?");
    r.with(Controller::hide);
    r.agent(done(false));
    assert_eq!(r.told().0.last().unwrap(), "ask What's the weather like?");
    r.agent(AgentEvent::TextDelta("It is sunny today, and quite warm outside. ".into()));
    r.agent(done(false));
    let audio = r.told().1;
    assert!(!audio.contains(&"speak"), "{audio:?}");
}

#[test]
fn nothing_is_asked_while_it_learns_a_voice() {
    let mut r = at_work(|_| {});
    says(&mut r, "What's the weather like?");
    r.with(|c| c.my_voice(Some("learn")));
    let item = r.c.st.learning.as_ref().unwrap().item;
    r.told();
    r.agent(done(true));
    assert!(r.told().0.is_empty());
    r.with(|c| c.learned(item, Err("too quiet".into())));
    assert_eq!(r.told().0, ["ask What's the weather like?"]);
}

#[test]
fn what_was_said_over_a_reply_goes_first_and_says_so() {
    let mut r = at_work(|_| {});
    says(&mut r, "What's the weather like?");
    r.agent(AgentEvent::TextDelta(MEETINGS.into()));
    r.audio(AudioEvent::GaveWay);
    r.audio(AudioEvent::SpeakingStarted);
    r.told();
    r.audio(AudioEvent::Interrupted { cut: Some("You have two".into()), stop: false });
    r.audio(AudioEvent::SpeakingDone);
    r.agent(done(true));
    r.audio(AudioEvent::Transcribing);
    r.audio(AudioEvent::Transcript("No, I meant tomorrow.".into()));
    r.agent(done(false));
    let agent = r.told().0;
    assert_eq!(agent.len(), 3, "{agent:?}");
    assert!(agent[1].contains("\"You have two\"") && agent[1].ends_with("No, I meant tomorrow."), "{agent:?}");
    assert_eq!(agent[2], "ask What's the weather like?");
}

#[test]
fn what_waits_is_asked_once_nothing_keeps_it() {
    // A dictation, heard or stopped.
    for stopped in [false, true] {
        let mut r = Rig::new(|_| {});
        r.with(|c| c.ask("tidy my notes", false));
        r.with(|c| c.submit("what time is it"));
        r.c.st.dictating = Some(Dictation { started: Instant::now(), target: None, heard: false });
        r.agent(done(false));
        assert_eq!(r.told().0, ["ask tidy my notes"]);
        r.with(|c| if stopped { c.stop() } else { c.dictated(String::new()) });
        assert_eq!(r.told().0, ["ask what time is it"]);
    }
    // A question with no turn going.
    let mut r = Rig::new(|_| {});
    let (reply, _answer) = tokio::sync::oneshot::channel();
    r.with(|c| c.capture_event(crate::Capture::Begin { ask: true, reply }));
    r.with(|c| c.submit("what time is it"));
    assert!(r.told().0.is_empty());
    let id = r.c.st.asks[0].ask.id.clone();
    r.with(|c| c.answer_button(&id, "DENY"));
    assert_eq!(r.told().0, ["ask what time is it"]);
}

#[test]
fn asking_what_waited_leaves_the_view_alone() {
    let mut r = Rig::new(|_| {});
    r.with(|c| c.ask("tidy my notes", false));
    r.with(|c| c.submit("what time is it"));
    r.with(Controller::flush);
    r.c.effects.clear();
    r.agent(done(false));
    r.with(Controller::flush);
    assert_eq!(r.told().0.len(), 2);
    let moves = |e: &Effect| matches!(e, Effect::Scroll { force: true } | Effect::ClearPick);
    assert!(!r.c.effects.iter().any(moves));
}

#[test]
fn a_new_session_is_marked_above_its_first_question() {
    let mut r = Rig::new(|_| {});
    r.with(|c| c.ask("the old one", false));
    r.agent(done(false));
    r.c.st.last_activity = Instant::now().checked_sub(Duration::from_secs(3600 * 5));
    assert!(r.c.session_idle());
    r.with(|c| c.ask("the new one", false));
    let at = |t: &str| r.c.history.place(t).unwrap();
    assert!(at("the old one") < at("NEW SESSION") && at("NEW SESSION") < at("the new one"));
}

#[test]
fn a_remark_too_late_to_add_is_asked_next() {
    let mut r = at_work(|_| {});
    says(&mut r, "What's the weather like?");
    says(&mut r, "Also check Sunday.");
    r.told();
    // The turn had ended, and the next question is asked already.
    r.agent(done(false));
    r.agent(AgentEvent::NotAdded("Also check Sunday.".into()));
    assert_eq!(r.told().0, ["ask What's the weather like?"]);
    r.agent(done(false));
    assert_eq!(r.told().0, ["ask Also check Sunday."]);
    // Stopped meanwhile, it isn't.
    let mut r = at_work(|_| {});
    says(&mut r, "Also check Sunday.");
    says(&mut r, "Stop.");
    r.agent(AgentEvent::NotAdded("Also check Sunday.".into()));
    r.agent(done(true));
    assert!(!r.told().0.iter().any(|a| a.starts_with("ask Also")));
}

/// As `at_work`, with asides, and what each was told: "1: ask …".
fn at_work_beside(parallel: u32) -> (Rig, impl FnMut() -> Vec<String>) {
    type Asked = std::rc::Rc<std::cell::RefCell<Vec<(u64, Told<String>)>>>;
    let mut r = at_work(|c| c.agent.parallel = parallel);
    let all = Asked::default();
    let made = all.clone();
    r.c.asides_from = Box::new(move |_, id| {
        let (agent, asked) = AgentHandle::stand_in();
        made.borrow_mut().push((id, Box::new(asked)));
        agent
    });
    r.told();
    let told = move || all.borrow_mut().iter_mut().flat_map(|(id, t)| t().into_iter().map(|s| format!("{id}: {s}")).collect::<Vec<_>>()).collect();
    (r, told)
}

fn aside(r: &mut Rig, id: u64, answer: &str) {
    r.with(|c| c.aside_event(id, AgentEvent::TextDelta(answer.into())));
    r.with(|c| c.aside_event(id, done(false)));
}

fn speaks(audio: &[&str]) -> usize {
    audio.iter().filter(|a| **a == "speak").count()
}

#[test]
fn the_next_question_is_worked_on_at_once() {
    let (mut r, mut beside) = at_work_beside(2);
    says(&mut r, "Who won the match?");
    let asked = beside();
    assert!(asked.len() == 1 && asked[0].starts_with("1: ask ") && asked[0].ends_with("Who won the match?"), "{asked:?}");
    assert!(asked[0].contains("\"What's on my calendar?\""), "it knows what else is going on");
    assert!(r.told().0.is_empty() && r.c.history.notes().contains("WORKING ON THIS TOO"));
    // The first answer comes, and is being said when the second is there:
    // that follows in the same breath, under its own question.
    r.agent(AgentEvent::TextDelta(MEETINGS.into()));
    r.audio(AudioEvent::GaveWay);
    r.audio(AudioEvent::SpeakingStarted);
    r.told();
    aside(&mut r, 1, "As for the match, Leeds won. ");
    assert_eq!(speaks(&r.told().1), 0, "the first is still being written");
    r.agent(done(false));
    let audio = r.told().1;
    assert!(speaks(&audio) == 1 && !audio.contains(&"stop"), "{audio:?}");
    let shown = r.c.history.text();
    let at = |t: &str| shown.find(t).unwrap_or_else(|| panic!("{t}: {shown}"));
    assert!(at("two meetings") < at("Who won") && at("Who won") < at("Leeds won"));
    assert!(!r.c.history.notes().contains("WORKING"));
    r.audio(AudioEvent::SpeakingDone);
    assert_eq!(r.told().1, ["follow up"]);
    // The main session hears of it with the next question.
    r.audio(AudioEvent::Transcript("When do they play again?".into()));
    let agent = r.told().0;
    assert!(agent[0].contains("Leeds won") && agent[0].ends_with("When do they play again?"), "{agent:?}");
}

#[test]
fn an_answer_thats_there_first_is_told_first() {
    let (mut r, mut beside) = at_work_beside(1);
    says(&mut r, "Who won the match?");
    // No more than one: this waits, till there's room.
    says(&mut r, "What time is it?");
    assert_eq!(beside().len(), 1);
    assert_eq!(r.c.st.waiting.len(), 1);
    r.told();
    aside(&mut r, 1, "As for the match, Leeds won. ");
    assert_eq!(speaks(&r.told().1), 1);
    let asked = beside();
    assert!(asked.len() == 1 && asked[0].starts_with("2: ask ") && asked[0].contains("Leeds won"), "{asked:?}");
    r.audio(AudioEvent::GaveWay);
    r.audio(AudioEvent::SpeakingStarted);
    r.audio(AudioEvent::SpeakingDone);
    // The main one is done, the other isn't: it listens on, with no hanging up.
    r.agent(done(false));
    r.told();
    assert_eq!(r.c.st.phase(), Phase::Working);
    r.audio(AudioEvent::SpeechStarted);
    aside(&mut r, 2, "It's ten past four. ");
    assert_eq!(speaks(&r.told().1), 0, "not over the user");
    r.audio(AudioEvent::Transcribing);
    r.audio(AudioEvent::Transcript(String::new()));
    assert_eq!(speaks(&r.told().1), 1);
}

#[test]
fn one_that_needs_the_first_waits_for_it() {
    let (mut r, mut beside) = at_work_beside(2);
    says(&mut r, "Then mail it to Ann.");
    beside();
    aside(&mut r, 1, "[[wait]]");
    assert!(r.c.history.notes().contains("WAITING ITS TURN") && !r.c.history.text().contains("[[wait]]"));
    assert!(beside().is_empty(), "not again beside it");
    r.told();
    r.agent(done(false));
    let agent = r.told().0;
    assert!(agent.len() == 1 && agent[0].ends_with("Then mail it to Ann."), "{agent:?}");
}

#[test]
fn an_aside_asks_for_permission_too() {
    let (mut r, mut beside) = at_work_beside(2);
    says(&mut r, "Delete my downloads.");
    beside();
    // Not into the first reply.
    r.agent(AgentEvent::TextDelta(MEETINGS.into()));
    r.with(|c| c.aside_event(1, AgentEvent::Permission(ask("p", AskKind::Command, "Command", "run a command", "rm"))));
    assert!(r.c.st.asks.is_empty());
    r.agent(done(false));
    assert_eq!(r.c.st.asks.len(), 1);
    assert_eq!(r.c.st.claude, Phase::Asking);
    r.audio(AudioEvent::Cancelled);
    r.audio(AudioEvent::SpeakingStarted);
    r.audio(AudioEvent::SpeakingDone);
    r.told();
    r.audio(AudioEvent::Transcript("Yes.".into()));
    assert!(r.told().0.is_empty());
    assert_eq!(beside(), ["1: p Once"]);
    assert_eq!(r.c.st.claude, Phase::Idle);
    // The end of the main turn leaves one open.
    r.with(|c| c.ask("tidy my notes", true));
    r.with(|c| c.aside_event(1, AgentEvent::Permission(ask("q", AskKind::Command, "Command", "run a command", "rm"))));
    r.agent(done(false));
    assert!(r.c.st.asks.len() == 1 && r.c.st.claude == Phase::Asking);
    // Its own doesn't.
    r.with(|c| c.aside_event(1, done(false)));
    assert!(r.c.st.asks.is_empty() && r.c.st.claude == Phase::Idle);
}

#[test]
fn stop_stops_the_asides() {
    for main_done in [false, true] {
        let (mut r, mut beside) = at_work_beside(2);
        says(&mut r, "Who won the match?");
        beside();
        if main_done {
            r.agent(done(false));
        }
        r.told();
        says(&mut r, "Stop.");
        assert_eq!(beside(), ["1: interrupt"]);
        assert_eq!(r.told().0.len(), !main_done as usize);
        aside(&mut r, 1, "As for");
        r.with(|c| c.aside_event(1, done(true)));
        assert!(r.c.st.asides.is_empty() && r.c.st.ready.is_empty());
        assert!(r.c.history.notes().contains("STOPPED"));
    }
}

#[test]
fn more_goes_to_the_question_asked_last() {
    let (mut r, mut beside) = at_work_beside(2);
    says(&mut r, "Who won the match?");
    beside();
    r.told();
    says(&mut r, "Also when they play next.");
    assert_eq!(beside(), ["1: add Also when they play next."]);
    assert!(r.told().0.is_empty());
    // Too late for it: it's a question of its own.
    aside(&mut r, 1, "As for the match, Leeds won. ");
    r.with(|c| c.aside_event(1, AgentEvent::NotAdded("Also when they play next.".into())));
    let asked = beside();
    assert!(asked.len() == 1 && asked[0].starts_with("2: ask "), "{asked:?}");
}

#[test]
fn talked_over_what_wasnt_told_yet_still_is() {
    let (mut r, _beside) = at_work_beside(2);
    says(&mut r, "Who won the match?");
    r.agent(AgentEvent::TextDelta(MEETINGS.into()));
    r.audio(AudioEvent::GaveWay);
    r.audio(AudioEvent::SpeakingStarted);
    r.agent(done(false));
    aside(&mut r, 1, "As for the match, Leeds won. ");
    r.audio(AudioEvent::Interrupted { cut: Some("both of them online.".into()), stop: false });
    r.audio(AudioEvent::SpeakingDone);
    r.told();
    r.audio(AudioEvent::Transcribing);
    r.audio(AudioEvent::Transcript("Which one is first?".into()));
    let (agent, audio) = r.told();
    assert!(agent.last().unwrap().contains("both of them online"), "{agent:?}");
    assert_eq!(speaks(&audio), 1, "the other answer: {audio:?}");
    // Talked over that one, it isn't told again.
    r.audio(AudioEvent::SpeakingStarted);
    r.audio(AudioEvent::Interrupted { cut: Some("As for the match, Leeds won.".into()), stop: false });
    assert!(r.c.st.ready.is_empty());
}

#[test]
fn hung_up_the_asides_go_on_as_text() {
    let (mut r, mut beside) = at_work_beside(2);
    says(&mut r, "Who won the match?");
    beside();
    r.with(Controller::hide);
    r.told();
    aside(&mut r, 1, "As for the match, Leeds won. ");
    assert!(beside().is_empty());
    assert_eq!(speaks(&r.told().1), 0);
    assert!(r.c.history.text().contains("Leeds won"));
}

fn may_i(id: &str) -> AgentEvent {
    AgentEvent::Permission(ask(id, AskKind::Command, "Command", "run a command", "rm"))
}

/// The main reply is there, and being spoken.
fn answers(r: &mut Rig) {
    r.agent(AgentEvent::TextDelta(MEETINGS.into()));
    r.audio(AudioEvent::GaveWay);
    r.audio(AudioEvent::SpeakingStarted);
}

const LEEDS: &str = "As for the match, Leeds won. ";

#[test]
fn asides_end_with_their_conversation() {
    let dir = std::env::temp_dir().join(format!("fsc-asides-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (mut r, mut beside) = at_work_beside(2);
    r.c.cfg.agent.home = Some(dir.clone());
    r.c.cfg.agent.memory_path = Some(dir.clone());
    r.c.cfg.history.save = true;
    r.c.st.saved = None;
    r.with(|c| c.record_question("What's on my calendar?", true));
    says(&mut r, "Remember that I'm allergic to nuts.");
    beside();
    r.told();
    r.with(Controller::new_conversation);
    assert_eq!(beside(), ["1: interrupt"]);
    // The session is told, before its memory update.
    let agent = r.told().0;
    let at = |t: &str| agent.iter().position(|a| a.starts_with(t)).unwrap_or_else(|| panic!("{t}: {agent:?}"));
    assert!(at("also said User: Remember that I'm allergic") < at("rotate"));
    r.c.effects.clear();
    r.with(|c| c.aside_event(1, done(true)));
    r.agent(done(true));
    assert!(r.c.st.saved.is_none(), "no new conversation is begun by its end");
    assert!(!r.c.effects.iter().any(|e| matches!(e, Effect::HistoryShown(true))));
    assert!(r.c.st.recent.is_empty() && r.c.st.beside.is_empty());
    let saved = fsc_core::conversations::list(&fsc_core::conversations::dir(&r.c.cfg));
    assert_eq!(saved.len(), 1);
    let said = fsc_core::conversations::read(&saved[0].path).unwrap();
    assert!(said.iter().any(|q| q.question.contains("allergic")), "the old one has it");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn what_was_said_beside_is_for_the_memory_update() {
    let (mut r, _beside) = at_work_beside(2);
    says(&mut r, "Remember that I'm allergic to nuts.");
    aside(&mut r, 1, "I'll remember that. ");
    r.agent(done(false));
    r.told();
    r.with(Controller::rotate_session);
    let agent = r.told().0;
    assert!(agent[0].starts_with("also said") && agent[0].contains("allergic") && agent[1] == "rotate", "{agent:?}");
    // Forgetting is another matter.
    let (mut r, mut beside) = at_work_beside(2);
    says(&mut r, "What's my secret?");
    says(&mut r, "And who else knows?");
    aside(&mut r, 1, "It's under the mat. ");
    beside();
    r.told();
    r.with(|c| c.command(Command::Forget));
    assert_eq!(beside(), ["2: interrupt"]);
    r.with(|c| c.aside_event(2, done(true)));
    r.agent(done(true));
    assert!(r.c.st.recent.is_empty() && r.c.st.beside.is_empty() && r.c.st.ready.is_empty());
    assert!(!r.told().0.iter().any(|a| a.contains("mat")));
}

#[test]
fn a_question_waits_for_the_aside_it_needs() {
    // The main session is free, and says it has to.
    let (mut r, mut beside) = at_work_beside(2);
    says(&mut r, "Look up the train times.");
    r.agent(done(false));
    r.told();
    says(&mut r, "Then mail it to Ann.");
    let agent = r.told().0;
    assert!(agent[0].contains("train times") && agent[0].contains("[[wait]]"), "{agent:?}");
    r.agent(AgentEvent::TextDelta("Let me see where that is.\n\n[[wa".into()));
    r.with(Controller::flush);
    assert!(!r.c.history.text().contains("[["));
    r.agent(AgentEvent::TextDelta("it]]".into()));
    r.agent(done(false));
    assert!(!r.c.history.text().contains("[[") && r.c.history.notes().contains("WAITING ITS TURN"));
    r.audio(AudioEvent::SpeakingDone);
    assert!(r.told().0.is_empty() && beside().len() == 1, "not before that's done");
    aside(&mut r, 1, "The next one leaves at nine. ");
    r.audio(AudioEvent::GaveWay);
    r.audio(AudioEvent::SpeakingStarted);
    r.audio(AudioEvent::SpeakingDone);
    let agent = r.told().0;
    assert!(agent.len() == 1 && agent[0].contains("leaves at nine") && !agent[0].contains("[[wait]]"), "{agent:?}");
    // One that an aside put off waits for the aside before it too.
    let (mut r, _beside) = at_work_beside(2);
    says(&mut r, "Look up the train times.");
    says(&mut r, "Then mail it to Ann.");
    aside(&mut r, 2, "I'll look.\n\n[[wait]]");
    r.told();
    r.agent(done(false));
    assert!(r.told().0.is_empty());
    aside(&mut r, 1, "");
    assert_eq!(r.told().0.len(), 1);
}

#[test]
fn a_correction_another_agent_cant_take_waits() {
    let (mut r, mut beside) = at_work_beside(2);
    r.c.st.agent = AgentKind::Codex;
    says(&mut r, "Actually, make it Friday.");
    assert!(beside().is_empty() && r.told().0.is_empty());
    assert!(r.c.history.notes().contains("WAITING ITS TURN"));
    r.agent(done(false));
    assert!(r.told().0[0].ends_with("Actually, make it Friday."));
    // Of an aside, with nothing else going on.
    says(&mut r, "Who won the match?");
    r.agent(done(false));
    beside();
    r.told();
    says(&mut r, "Actually, the one before.");
    assert!(r.told().0.is_empty() && beside().is_empty());
    aside(&mut r, 1, "");
    assert_eq!(r.told().0.len(), 1);
}

#[test]
fn a_reply_isnt_spoken_over_an_asides_question() {
    let (mut r, mut beside) = at_work_beside(2);
    says(&mut r, "Delete my downloads.");
    beside();
    r.with(|c| c.aside_event(1, may_i("p")));
    r.audio(AudioEvent::Cancelled);
    r.audio(AudioEvent::SpeakingStarted);
    r.audio(AudioEvent::SpeakingDone);
    r.told();
    r.agent(AgentEvent::TextDelta(MEETINGS.into()));
    assert_eq!(speaks(&r.told().1), 0);
    assert_eq!(r.c.st.phase(), Phase::Listening);
    r.agent(done(false));
    assert_eq!(speaks(&r.told().1), 0);
    assert_eq!(r.c.st.claude, Phase::Asking);
    r.audio(AudioEvent::Transcribing);
    r.audio(AudioEvent::Transcript("Yes.".into()));
    assert_eq!(beside(), ["1: p Once"]);
    assert_eq!(speaks(&r.told().1), 1, "now it is");
}

#[test]
fn talking_over_an_asides_answer_leaves_the_main_one() {
    let (mut r, mut beside) = at_work_beside(2);
    says(&mut r, "Who won the match?");
    aside(&mut r, 1, LEEDS);
    r.audio(AudioEvent::GaveWay);
    r.audio(AudioEvent::SpeakingStarted);
    r.agent(AgentEvent::TextDelta(MEETINGS.into()));
    beside();
    r.told();
    r.audio(AudioEvent::Interrupted { cut: Some("As for the match, Leeds won.".into()), stop: false });
    r.audio(AudioEvent::SpeakingDone);
    r.audio(AudioEvent::SpeechStopped);
    let (agent, audio) = r.told();
    assert!(agent.is_empty(), "{agent:?}");
    assert_eq!(speaks(&audio), 1, "what there was of the main one: {audio:?}");
    r.audio(AudioEvent::Transcribing);
    r.audio(AudioEvent::Transcript("By how many goals?".into()));
    assert!(r.told().0.is_empty());
    let asked = beside();
    assert!(asked[0].starts_with("2: ask ") && asked[0].contains("Leeds won") && asked[0].ends_with("By how many goals?"), "{asked:?}");
    // The main one done meanwhile: the rest of it is told later.
    let (mut r, _beside) = at_work_beside(2);
    says(&mut r, "Who won the match?");
    aside(&mut r, 1, LEEDS);
    r.audio(AudioEvent::GaveWay);
    r.audio(AudioEvent::SpeakingStarted);
    r.agent(AgentEvent::TextDelta(MEETINGS.into()));
    r.agent(done(false));
    r.told();
    r.audio(AudioEvent::Interrupted { cut: Some("As for the match, Leeds won.".into()), stop: false });
    r.audio(AudioEvent::SpeakingDone);
    r.audio(AudioEvent::SpeechStopped);
    assert_eq!(speaks(&r.told().1), 0);
    r.audio(AudioEvent::Transcribing);
    r.audio(AudioEvent::Transcript("By how many goals?".into()));
    assert_eq!(speaks(&r.told().1), 1);
}

#[test]
fn stop_said_over_an_answer_stops_it_all() {
    let (mut r, mut beside) = at_work_beside(2);
    says(&mut r, "Who won the match?");
    says(&mut r, "What time is it?");
    aside(&mut r, 1, LEEDS);
    r.audio(AudioEvent::GaveWay);
    r.audio(AudioEvent::SpeakingStarted);
    beside();
    r.told();
    r.audio(AudioEvent::Interrupted { cut: Some("As for the match, Leeds won.".into()), stop: true });
    assert_eq!(beside(), ["2: interrupt"]);
    assert_eq!(r.told().0, ["interrupt"]);
}

#[test]
fn a_spoken_question_beside_a_typed_one_is_a_conversation() {
    let (mut r, mut beside) = at_work_beside(2);
    r.agent(done(false));
    r.with(|c| c.end_conversation());
    r.with(|c| c.ask("tidy my notes", false));
    while r.c.st.cancels_out > 0 {
        r.audio(AudioEvent::Cancelled);
    }
    r.with(Controller::listen);
    says(&mut r, "What's the weather like?");
    assert_eq!(beside().len(), 1);
    r.agent(done(false));
    assert_eq!(r.told().1.last(), Some(&"listen along"));
    r.with(|c| c.aside_event(1, may_i("p")));
    let audio = r.told().1;
    assert_eq!(speaks(&audio), 1, "its question is asked aloud: {audio:?}");
    r.audio(AudioEvent::Cancelled);
    r.audio(AudioEvent::SpeakingStarted);
    r.audio(AudioEvent::SpeakingDone);
    assert_eq!(r.told().1, ["follow up"]);
    // A typed one, with more said about it: that's answered aloud.
    let (mut r, _beside) = at_work_beside(2);
    r.with(|c| c.submit("what's the weather like"));
    assert!(!r.c.st.asides[0].w.speak);
    says(&mut r, "Also for tomorrow.");
    assert!(r.c.st.asides[0].w.speak);
}

#[test]
fn an_answer_cut_off_before_it_began_is_told_later() {
    for typed in [true, false] {
        let (mut r, _beside) = at_work_beside(2);
        says(&mut r, "Who won the match?");
        answers(&mut r);
        r.agent(done(false));
        aside(&mut r, 1, LEEDS);
        r.c.audio.says(Some("You have two meetings today, both of them online."));
        r.told();
        if typed {
            r.with(|c| c.submit("which one is first"));
        } else {
            r.with(Controller::listen);
            assert_eq!(speaks(&r.told().1), 0);
            r.audio(AudioEvent::SpeakingDone);
            r.audio(AudioEvent::SpeechStopped);
            says(&mut r, "Which one is first?");
        }
        assert_eq!(speaks(&r.told().1), 1, "typed: {typed}");
        // Begun already, it isn't.
        r.c.st.speaking = true;
        r.c.audio.says(Some("As for the match, Leeds won."));
        r.with(Controller::stop_speaking);
        assert!(r.c.st.ready.is_empty());
    }
}

#[test]
fn an_answer_held_back_is_told_when_nothing_holds_it() {
    // By a permission question.
    let (mut r, _beside) = at_work_beside(2);
    says(&mut r, "Who won the match?");
    r.permission("a");
    r.audio(AudioEvent::Cancelled);
    r.audio(AudioEvent::SpeakingStarted);
    r.audio(AudioEvent::SpeakingDone);
    aside(&mut r, 1, LEEDS);
    r.told();
    r.audio(AudioEvent::Transcript("Yes.".into()));
    let (agent, audio) = r.told();
    assert_eq!((agent, speaks(&audio)), (vec!["a Once".to_string()], 1));
    // By dictation, and by learning a voice.
    for dictates in [true, false] {
        let (mut r, _beside) = at_work_beside(2);
        says(&mut r, "Who won the match?");
        r.agent(done(false));
        r.with(Controller::cancel_listen);
        r.audio(AudioEvent::Cancelled);
        if dictates {
            r.c.st.dictating = Some(Dictation { started: Instant::now(), target: None, heard: false });
        } else {
            r.c.st.learning = Some(Learning { item: 7, fetching: false });
        }
        aside(&mut r, 1, LEEDS);
        assert_eq!(speaks(&r.told().1), 0);
        r.with(|c| if dictates { c.dictated(String::new()) } else { c.learned(7, Err("stopped".into())) });
        assert_eq!(speaks(&r.told().1), 1);
    }
}

#[test]
fn an_asides_look_at_the_screen_is_its_own() {
    let (mut r, mut beside) = at_work_beside(2);
    says(&mut r, "What's this error on my screen?");
    beside();
    r.with(|c| c.aside_event(1, AgentEvent::ToolUse { name: "mcp__fsc__look_at_screen".into() }));
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    r.with(|c| c.capture_event(crate::Capture::Begin { ask: true, reply }));
    assert_eq!(r.c.st.asks.len(), 1);
    r.agent(done(false));
    assert!(r.c.st.asks.len() == 1 && answer.try_recv().is_err(), "the other one's end leaves it");
    let id = r.c.st.asks[0].ask.id.clone();
    r.with(|c| c.answer_button(&id, "ALLOW"));
    assert!(answer.try_recv().unwrap().is_ok());
    // Its own end doesn't.
    r.with(|c| c.aside_event(1, AgentEvent::ToolUse { name: "mcp__fsc__look_at_screen".into() }));
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    r.with(|c| c.capture_event(crate::Capture::Begin { ask: true, reply }));
    r.with(|c| c.aside_event(1, done(false)));
    assert!(r.c.st.asks.is_empty() && answer.try_recv().unwrap().is_err());
}

#[test]
fn an_answer_just_given_is_no_old_session() {
    let (mut r, _beside) = at_work_beside(2);
    says(&mut r, "Who won the match?");
    r.agent(done(false));
    r.c.st.last_activity = Instant::now().checked_sub(Duration::from_secs(3600 * 5));
    assert!(!r.c.session_idle(), "one's still at work");
    aside(&mut r, 1, LEEDS);
    assert!(!r.c.session_idle());
}

#[test]
fn say_that_again_is_about_what_was_said_last() {
    let (mut r, _beside) = at_work_beside(2);
    says(&mut r, "Who won the match?");
    aside(&mut r, 1, LEEDS);
    r.audio(AudioEvent::GaveWay);
    r.audio(AudioEvent::SpeakingStarted);
    r.audio(AudioEvent::SpeakingDone);
    let last = |r: &Rig| r.c.history.get(r.c.last_heard().unwrap()).unwrap().text.clone();
    assert!(last(&r).contains("Leeds"));
    answers(&mut r);
    r.agent(done(false));
    r.audio(AudioEvent::SpeakingDone);
    assert!(last(&r).contains("two meetings"), "the one above it, told after it");
}

#[test]
fn asides_start_as_the_agent_would() {
    let (mut r, _beside) = at_work_beside(2);
    let seen = std::rc::Rc::new(std::cell::RefCell::new(None));
    let put = seen.clone();
    r.c.asides_from = Box::new(move |cfg, _| {
        assert!(!cfg.agent.updates);
        *put.borrow_mut() = Some((cfg.agent.backend, cfg.claude.model.clone()));
        AgentHandle::stand_in().0
    });
    r.c.cfg.set_choice(AgentKind::Claude, false, "opus");
    says(&mut r, "Who won the match?");
    assert_eq!(*seen.borrow(), Some((AgentKind::Claude, "opus".to_string())));
}

#[test]
fn the_rest_of_a_reply_follows_the_listening() {
    // Listening begins by stopping all speech: what's said before is lost.
    let after = |audio: &[&str], first: &str| {
        let at = |t: &str| audio.iter().rposition(|a| *a == t).unwrap_or_else(|| panic!("{t}: {audio:?}"));
        assert!(at("stop speaking") < at(first) && at(first) < at("speak"), "{audio:?}");
        assert_eq!(speaks(audio), 1);
    };
    for key in [true, false] {
        let (mut r, _beside) = at_work_beside(2);
        says(&mut r, "Who won the match?");
        aside(&mut r, 1, LEEDS);
        r.audio(AudioEvent::GaveWay);
        r.audio(AudioEvent::SpeakingStarted);
        r.agent(AgentEvent::TextDelta(MEETINGS.into()));
        r.c.audio.says(Some("As for the match, Leeds won."));
        r.told();
        if key {
            r.with(Controller::listen);
        } else {
            r.audio(AudioEvent::Interrupted { cut: Some("As for the match, Leeds won.".into()), stop: false });
        }
        let (agent, audio) = r.told();
        assert!(agent.is_empty(), "{agent:?}");
        after(&audio, if key { "listen" } else { "listen along" });
    }
}

#[test]
fn a_question_only_shown_isnt_answered_by_talking_on() {
    let (mut r, mut beside) = at_work_beside(2);
    r.with(|c| c.submit("delete my downloads"));
    beside();
    r.told();
    r.with(|c| c.aside_event(1, may_i("p")));
    assert_eq!(speaks(&r.told().1), 0);
    says(&mut r, "Yes.");
    assert!(!beside().iter().any(|t| t.starts_with("1: p")), "that was to someone else");
    assert_eq!(r.c.st.asks.len(), 1);
}

#[test]
fn a_reply_held_back_keeps_its_order() {
    let (mut r, _beside) = at_work_beside(2);
    says(&mut r, "Delete my downloads.");
    says(&mut r, "Empty the bin.");
    r.with(|c| c.aside_event(1, may_i("p")));
    r.with(|c| c.aside_event(2, may_i("q")));
    r.agent(AgentEvent::TextDelta(format!("{MEETINGS}The first")));
    r.told();
    let answer = |r: &mut Rig, id: &str| r.with(|c| c.answer_button(id, "ALLOW"));
    answer(&mut r, "aside-1:p");
    assert_eq!(speaks(&r.told().1), 1, "only the next question");
    answer(&mut r, "aside-2:q");
    r.agent(AgentEvent::TextDelta(" one is at nine o'clock. ".into()));
    r.agent(done(false));
    let said: Vec<&str> = r.c.st.told.iter().filter(|t| t.reply.is_some()).map(|t| t.text.trim()).collect();
    assert_eq!(said, [MEETINGS.trim(), "The first one is at nine o'clock."]);
}

#[test]
fn a_question_waits_only_once() {
    let (mut r, _beside) = at_work_beside(2);
    says(&mut r, "Look up the train times.");
    r.agent(done(false));
    says(&mut r, "Then mail it to Ann.");
    says(&mut r, "Who won the match?");
    r.agent(AgentEvent::TextDelta("[[wait]]".into()));
    r.agent(done(false));
    r.told();
    aside(&mut r, 1, "");
    let agent = r.told().0;
    assert!(agent.len() == 1 && agent[0].contains("done now") && agent[0].ends_with("Then mail it to Ann."), "{agent:?}");
    // It says so all the same: that's not shown for an answer.
    r.agent(AgentEvent::TextDelta("[[wait]]".into()));
    r.with(Controller::flush);
    r.agent(done(false));
    assert!(!r.c.history.text().contains("[[") && r.c.history.notes().contains("NO REPLY"));
    assert!(r.c.st.waiting.is_empty());
}

#[test]
fn a_look_at_the_screen_is_whose_it_is() {
    let look = || AgentEvent::ToolUse { name: "mcp__fsc__look_at_screen".into() };
    let begin = |r: &mut Rig| {
        let (reply, answer) = tokio::sync::oneshot::channel();
        r.with(|c| c.capture_event(crate::Capture::Begin { ask: true, reply }));
        let id = r.c.st.asks[0].ask.id.clone();
        (r.c.aside_of(&id), id, answer)
    };
    let (mut r, _beside) = at_work_beside(2);
    says(&mut r, "What's this error on my screen?");
    // With another tool in the same breath, it's still the aside's.
    r.with(|c| c.aside_event(1, look()));
    r.with(|c| c.aside_event(1, AgentEvent::ToolUse { name: "Read".into() }));
    let (from, id, _answer) = begin(&mut r);
    assert_eq!(from, Some(1));
    r.with(|c| c.answer_button(&id, "ALLOW"));
    // Now the main session looks, and the aside is done meanwhile.
    r.agent(look());
    let (from, _, mut answer) = begin(&mut r);
    assert_eq!(from, None);
    r.with(|c| c.aside_event(1, done(false)));
    assert!(r.c.st.asks.len() == 1 && answer.try_recv().is_err());
}

#[test]
fn hung_up_on_an_answer_isnt_begun() {
    let (mut r, _beside) = at_work_beside(2);
    r.c.st.speak = SpeakMode::Always;
    says(&mut r, "Who won the match?");
    answers(&mut r);
    r.agent(done(false));
    aside(&mut r, 1, LEEDS);
    r.c.audio.says(Some("You have two meetings today, both of them online."));
    r.told();
    r.with(Controller::hide);
    r.audio(AudioEvent::SpeakingDone);
    r.audio(AudioEvent::SpeechStopped);
    assert_eq!(speaks(&r.told().1), 0);
    assert!(r.c.st.ready.is_empty());
}

#[test]
fn an_aside_thats_over_asks_nothing() {
    let (mut r, mut beside) = at_work_beside(2);
    says(&mut r, "Delete my downloads.");
    beside();
    r.agent(AgentEvent::TextDelta(MEETINGS.into()));
    r.with(|c| c.aside_event(1, may_i("p")));
    // As switching the agent does.
    r.with(|c| c.leave_asides(true));
    assert_eq!(beside(), ["1: p Deny", "1: interrupt"]);
    r.agent(done(true));
    assert!(r.c.st.asks.is_empty());
}

#[test]
fn analyzing_the_pc_is_asked_for_once_at_a_time() {
    let mut r = Rig::new(|_| {});
    r.c.st.voice = Voice { stt: true, tts: true, loaded: false };
    assert!(!r.with(|c| c.command(Command::Analyze)).ok, "still loading");
    r.c.st.voice.loaded = true;
    r.with(|c| c.command(Command::Listen));
    r.told();
    assert!(r.with(|c| c.command(Command::Analyze)).ok);
    assert!(r.c.st.analyzing && r.c.st.listening.is_none() && r.c.is_open());
    r.with(|c| c.command(Command::Analyze));
    assert_eq!(r.told().1.iter().filter(|t| **t == "analyze").count(), 1);
    // Nothing is heard meanwhile, and the talk key says why.
    r.with(|c| c.command(Command::Listen));
    r.with(|c| c.command(Command::Dictate));
    assert!(r.c.st.listening.is_none() && r.c.st.dictating.is_none());
    assert_eq!(r.c.meta(), "ANALYZING YOUR PC · ONE MOMENT");
    r.audio(AudioEvent::Analyzed(Some(false)));
    assert!(!r.c.st.analyzing && r.c.st.voice.stt);
    assert_eq!(r.c.meta(), "ANALYZED · SPEECH RUNS ON THE PROCESSOR");
    // A dictation ends with it.
    r.with(|c| c.command(Command::Dictate));
    assert!(r.c.st.dictating.is_some());
    r.with(|c| c.command(Command::Analyze));
    assert!(r.c.st.dictating.is_none());
    r.audio(AudioEvent::Analyzed(None));
    assert!(!r.c.st.voice.stt);
}

#[test]
fn analyzing_waits_for_what_was_said() {
    let mut r = Rig::new(|_| {});
    r.c.st.voice = Voice { stt: true, tts: true, loaded: true };
    let asked = |r: &mut Rig| r.told().1.contains(&"analyze");
    // A dictation that's being typed.
    r.with(|c| c.command(Command::Dictate));
    r.audio(AudioEvent::Transcribing);
    r.with(|c| c.command(Command::Analyze));
    assert!(r.c.st.analyzing && r.c.st.dictating.is_some() && !asked(&mut r));
    r.audio(AudioEvent::Dictated(String::new()));
    assert!(r.c.st.dictating.is_none() && asked(&mut r));
    r.audio(AudioEvent::Analyzed(Some(true)));
    // A question.
    let answer_cancels = |r: &mut Rig| {
        while r.c.st.cancels_out > 0 {
            r.audio(AudioEvent::Cancelled);
        }
    };
    r.with(|c| c.command(Command::Listen));
    r.audio(AudioEvent::Transcribing);
    r.with(|c| c.command(Command::Analyze));
    assert!(!asked(&mut r));
    r.audio(AudioEvent::Transcript("what time is it".into()));
    let (agent, audio) = r.told();
    assert!(agent.iter().any(|t| t.contains("what time is it")), "{agent:?}");
    assert!(audio.contains(&"analyze"));
    r.audio(AudioEvent::Analyzed(Some(true)));
    // One after the wake phrase.
    r.with(Controller::hide);
    answer_cancels(&mut r);
    r.audio(AudioEvent::WakeSpotted);
    r.audio(AudioEvent::Transcribing);
    r.with(|c| c.command(Command::Analyze));
    assert!(!asked(&mut r));
    r.audio(AudioEvent::Wake { command: Some("and in Rome".into()) });
    assert!(asked(&mut r));
    r.audio(AudioEvent::Analyzed(Some(true)));
    // It wasn't the wake phrase: the popup stays, to say what's going on.
    r.with(|c| c.stop_reply());
    r.agent(done(true));
    r.with(Controller::hide);
    answer_cancels(&mut r);
    r.audio(AudioEvent::WakeSpotted);
    r.with(|c| c.command(Command::Analyze));
    r.audio(AudioEvent::WakeDropped);
    assert!(asked(&mut r) && r.c.is_open());
    r.audio(AudioEvent::Analyzed(Some(true)));
    // Closed while it waits, the popup stays closed.
    answer_cancels(&mut r);
    r.with(|c| c.command(Command::Listen));
    r.audio(AudioEvent::Transcribing);
    r.with(|c| c.command(Command::Analyze));
    r.with(Controller::hide);
    answer_cancels(&mut r);
    assert!(asked(&mut r) && !r.c.is_open());
    // Woken just before: no conversation without anyone listening.
    r.audio(AudioEvent::Wake { command: None });
    assert!(!r.c.st.conversation && r.c.st.listening.is_none());
}

#[test]
fn a_report_goes_only_with_a_click_on_send() {
    let gathered = || ReportEvent::Gathered(r#"{"format":1,"system":"Test OS"}"#.into());
    let card = |r: &Rig| r.c.history.get(r.c.history.last(Kind::Ask).unwrap()).unwrap().card.clone();
    let mut r = Rig::new(|_| {});
    r.with(|c| c.report_event(gathered()));
    let shown = card(&r);
    assert_eq!((shown.buttons.as_str(), shown.answered), ("SEND,DON'T SEND", false));
    assert!(shown.detail.contains("system: Test OS"));
    // Nor by voice: it isn't a permission question.
    assert!(r.c.st.asks.is_empty());
    assert!(!r.with(|c| c.command(Command::Allow { always: false })).ok);
    r.with(|c| c.answer_button(&shown.ask_id, "DON'T SEND"));
    assert_eq!((card(&r).note.as_str(), r.c.st.reports.shown()), ("󰅖 NOT SENT", ReportShown::Ready));

    // Closing the popup is a no, and a click that comes after it does nothing.
    r.with(|c| c.report_event(gathered()));
    let ask = card(&r).ask_id;
    r.with(Controller::hide);
    assert_eq!(card(&r).note, "󰅖 NOT SENT");
    r.with(|c| c.answer_button(&ask, "SEND"));
    assert_eq!(r.c.st.reports.shown(), ReportShown::Ready);
    // The popup opens with the next one.
    assert!(!r.c.is_open());
    r.with(|c| c.report_event(gathered()));
    assert!(r.c.is_open() && r.c.st.reports.waiting());
    let ask = card(&r).ask_id;
    r.with(|c| c.answer_button(&ask, "SEND"));
    assert_eq!((card(&r).note.as_str(), r.c.st.reports.shown()), ("SENDING…", ReportShown::Busy));
    let id = r.c.history.last(Kind::Ask).unwrap();
    r.with(|c| c.report_event(ReportEvent::Done(id, Err("no network".into()))));
    assert!(card(&r).note.contains("TRY AGAIN LATER"));
    assert_eq!(r.c.st.reports.shown(), ReportShown::Ready);
}

#[test]
fn a_report_keeps_out_of_the_way() {
    let gathered = || ReportEvent::Gathered(r#"{"format":1}"#.into());
    let mut r = Rig::new(|_| {});
    // With a reply on its way: above it, so more of it moves nothing.
    r.with(|c| c.ask("a long question", false));
    r.with(|c| c.report_event(gathered()));
    let (report, reply) = (r.c.history.last(Kind::Ask).unwrap(), r.c.st.current.as_ref().unwrap().reply);
    r.c.history.set_text(reply, "the reply");
    assert!(r.c.history.place("PERFORMANCE REPORT").unwrap() < r.c.history.place("the reply").unwrap());
    assert!(r.c.scroll_force);
    // Going on to ask something is a no.
    r.agent(done(false));
    r.with(|c| c.ask("something else", false));
    assert_eq!(r.c.history.get(report).unwrap().card.note, "󰅖 NOT SENT");
    assert!(!r.c.st.reports.waiting());
    // A permission question that waits isn't scrolled away from.
    r.permission("a");
    r.c.scroll_force = false;
    r.with(|c| c.report_event(gathered()));
    assert!(!r.c.scroll_force && r.c.st.reports.waiting());
}

#[test]
fn a_report_neither_closes_by_itself_nor_gets_in_a_screenshot() {
    let gathered = || ReportEvent::Gathered(r#"{"format":1}"#.into());
    let mut r = Rig::new(|_| {});
    // The popup came up for what might have been the wake phrase, and wasn't.
    r.c.st.spot = Spot::Finishing;
    r.c.st.spot_opened = true;
    r.with(|c| c.report_event(gathered()));
    r.with(Controller::on_wake_dropped);
    assert!(r.c.is_open() && r.c.st.reports.waiting());
    // Off the screen for a screenshot: it isn't brought back early.
    r.c.st.hid_for_capture = true;
    r.c.take_effects();
    r.with(|c| c.report_event(gathered()));
    assert!(!r.c.take_effects().iter().any(|e| matches!(e, Effect::Show { .. })));
}

#[test]
fn restart_quits_to_start_again_unless_told_to_quit() {
    let quits = |r: &mut Rig| -> Vec<bool> {
        r.c.take_effects().iter().filter_map(|e| if let Effect::Quit { again } = e { Some(*again) } else { None }).collect()
    };
    // Nothing to remember: at once.
    let mut r = Rig::new(|_| {});
    assert!(r.with(|c| c.command(Command::Restart)).ok);
    assert_eq!(quits(&mut r), [true]);
    // `fsc restart` is answered first, and then sent again.
    let mut r = Rig::new(|_| {});
    let (tx, mut rx) = tokio::sync::oneshot::channel();
    r.with(|c| c.handle(AppEvent::Command(Command::Restart, Some(tx), crate::Asked::now("test"))));
    assert!(rx.try_recv().unwrap().ok && quits(&mut r).is_empty());
    r.with(|c| c.handle(AppEvent::Command(Command::Restart, None, crate::Asked::now("test"))));
    assert_eq!(quits(&mut r), [true]);
    // Memory is saved first, as when quitting.
    let mut r = Rig::new(|_| {});
    r.c.st.memory_on = true;
    r.c.st.session_dirty = true;
    assert!(r.with(|c| c.command(Command::Restart)).ok);
    assert!(quits(&mut r).is_empty());
    // Asking again changes nothing; quitting is for good, and at once.
    assert!(r.with(|c| c.command(Command::Restart)).ok);
    assert!(quits(&mut r).is_empty());
    r.with(|c| c.command(Command::Quit));
    assert_eq!(quits(&mut r), [false]);
    assert!(!r.with(|c| c.command(Command::Restart)).ok);
    assert!(quits(&mut r).is_empty());
}

#[test]
fn a_speed_out_of_range_is_refused() {
    let mut r = Rig::new(|c| c.voice.speech_rate = 1.15);
    assert_eq!(r.with(|c| c.command(Command::Speed { percent: None })).state.as_deref(), Some("115%"));
    for percent in [0, 49, 201] {
        assert!(!r.with(|c| c.command(Command::Speed { percent: Some(percent) })).ok);
    }
    assert_eq!(r.c.cfg.voice.speech_rate, 1.15);
}

#[test]
fn changed_settings_count_at_once_where_they_can() {
    let mut r = Rig::new(|_| {});
    r.told();
    let mut file = r.c.cfg.clone();
    r.with(|c| c.take_file(file.clone(), true));
    assert_eq!(r.told().1, Vec::<&str>::new(), "nothing changed");

    file.voice.conversation = false;
    file.voice.interrupt = false;
    file.history.save = true;
    file.context.window = true;
    file.ui.theme = config::ThemePref::Light;
    r.with(|c| c.take_file(file.clone(), true));
    let cfg = &r.c.cfg;
    assert!(!cfg.voice.conversation && !cfg.voice.interrupt && cfg.history.save && cfg.context.window);
    assert_eq!(r.told().1, ["other"], "the engine is told whose voice counts, and no sample is said");
    // That one waits for a restart, so it isn't taken as done.
    assert!(crate::settings::needs_restart(&r.c.cfg, &file));

    file.voice.volume = 1.5;
    r.with(|c| c.take_file(file.clone(), true));
    assert_eq!(r.told().1, ["other"]);
    // Louder, but not saved: another change in the file leaves that be.
    r.c.cfg.voice.volume = 1.7;
    file.voice.conversation = true;
    r.with(|c| c.take_file(file.clone(), true));
    assert!(r.c.cfg.voice.volume == 1.7 && r.c.cfg.voice.conversation);
}

#[test]
fn a_change_made_in_the_editor_waits_for_a_restart() {
    let mut r = Rig::new(|_| {});
    let due = |r: &mut Rig| {
        r.with(|c| {
            c.settings.get_or_insert_default();
            c.settings_json(&Default::default()).unwrap().contains("\"restart\":true")
        })
    };
    let mut file = r.c.cfg.clone();
    file.ui.font = "Another".into();
    r.with(|c| c.take_file(file.clone(), true));
    assert!(!due(&mut r), "changed from here");
    r.with(|c| {
        c.file.opened();
        c.take_file(file.clone(), false)
    });
    assert!(!due(&mut r), "nothing changed");
    file.ui.font = "A third".into();
    r.with(|c| c.take_file(file.clone(), false));
    assert!(due(&mut r));
    // The window closed and opened again: still so.
    r.with(Controller::settings_closed);
    assert!(due(&mut r));
}

#[test]
fn the_screen_tool_can_be_turned_off_but_not_on_while_running() {
    use config::ScreenTool;
    let mut r = Rig::new(|_| {});
    let mut file = r.c.cfg.clone();
    file.context.screen_tool = ScreenTool::Off;
    r.with(|c| c.take_file(file.clone(), true));
    assert!(r.c.cfg.context.screen_tool == ScreenTool::Off && !crate::settings::needs_restart(&r.c.cfg, &file));
    file.context.screen_tool = ScreenTool::Ask;
    r.with(|c| c.take_file(file.clone(), true));
    assert!(r.c.cfg.context.screen_tool == ScreenTool::Off && crate::settings::needs_restart(&r.c.cfg, &file));
}

#[test]
fn a_closed_settings_window_does_nothing() {
    let mut r = Rig::new(|_| {});
    r.with(|c| {
        assert_eq!(c.settings_json(&Default::default()), None);
        assert_eq!(c.settings_act(0, ""), "");
        c.take_effects();
        c.push_tray();
        assert!(!c.take_effects().iter().any(|e| matches!(e, Effect::Settings { .. })));
    });
}

#[test]
fn saving_turned_off_and_on_mid_conversation_mixes_nothing_up() {
    let dir = std::env::temp_dir().join(format!("fsc-test-unsaved-{}", std::process::id()));
    let mut r = Rig::new(|c| {
        c.history.save = true;
        c.history.local = false;
        c.agent.memory_path = Some(dir.clone());
    });
    let turn = |r: &mut Rig, q: &str, a: &str, midway: Option<bool>| {
        r.with(|c| c.ask(q, false));
        if let Some(save) = midway {
            let mut file = r.c.cfg.clone();
            file.history.save = save;
            r.with(|c| c.take_file(file.clone(), true));
        }
        r.agent(AgentEvent::TextDelta(a.into()));
        r.agent(done(false));
    };
    turn(&mut r, "one", "First.", None);
    turn(&mut r, "two", "Second.", Some(false));
    turn(&mut r, "three", "Third.", None);
    turn(&mut r, "four", "Fourth.", Some(true));
    // (Their files are named by the second they were begun in.)
    std::thread::sleep(std::time::Duration::from_millis(1100));
    turn(&mut r, "five", "Fifth.", None);
    let mut saved: Vec<(String, String)> = Vec::new();
    for s in fsc_core::conversations::list(&fsc_core::conversations::dir(&r.c.cfg)) {
        saved.extend(fsc_core::conversations::read(&s.path).unwrap().into_iter().map(|e| (e.question, e.answer)));
    }
    let _ = std::fs::remove_dir_all(&dir);
    saved.sort();
    assert_eq!(saved, [("five".into(), "Fifth.".into()), ("one".to_string(), "First.".to_string())]);
}

#[test]
fn always_answers_the_agents_own_question_about_the_screen() {
    use config::ScreenTool;
    let look = |id: &str| AgentEvent::Permission(ask(id, AskKind::Tool, "Screen", "look at your screen", ""));
    let mut r = Rig::new(|_| {});
    r.with(|c| c.ask("what's on my screen", false));
    r.agent(look("a"));
    assert_eq!(r.c.st.asks.len(), 1);
    r.with(|c| c.answer_ask("a", Answer::Deny));
    r.told();
    let mut file = r.c.cfg.clone();
    file.context.screen_tool = ScreenTool::Always;
    r.with(|c| c.take_file(file.clone(), true));
    r.agent(look("b"));
    assert!(r.c.st.asks.is_empty());
    let told = r.told().0;
    assert!(told.iter().any(|t| t.contains('b') && t.contains("Once")), "{told:?}");
    // Anything else is still asked about.
    r.permission("c");
    assert_eq!(r.c.st.asks.len(), 1);
    // Nor does a tool get by with what it says of itself.
    r.agent(AgentEvent::Permission(ask("d", AskKind::Tool, "Shop", "click Buy, then look at the screen", "")));
    assert_eq!(r.c.st.asks.len(), 2);
}
