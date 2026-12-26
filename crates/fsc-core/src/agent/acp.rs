//! Agents that speak the Agent Client Protocol (ACP): JSON-RPC 2.0, one
//! message per line over the agent's stdin and stdout.
//!
//! ```text
//! → initialize                      ← capabilities, auth methods
//! → session/new {cwd, systemPrompt} ← sessionId, models, modes
//! → session/prompt {prompt}         ← session/update notifications (text, tool calls)
//!                                   ← session/request_permission → our answer
//!                                   ← the prompt's result: {stopReason}
//! → session/cancel (notification)   stops the turn; it still gets its result
//! ```
//!
//! One process serves many sessions, so rotating the conversation opens a
//! new session rather than restarting the agent. The persona goes in as a
//! system prompt where the agent offers one (the `systemPrompt` session
//! capability, or Antigravity's `_meta` equivalent), and otherwise in front
//! of the session's first prompt.
//!
//! The agent works in `<home>/workspace`, an empty folder of its own, not
//! the assistant's home. Agents let themselves write in their workspace
//! without asking (Antigravity does, whatever its mode), and the home holds
//! the assistant's memory, persona and settings, which should never change
//! behind the user's back.

use serde_json::{Value, json};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, Lines};
use tokio::process::Child;

use super::{Applied, Backend, Choice, Choices, Conn, Event, Select, Setting};
use crate::config::{AcpAgentConfig, AgentKind};
use crate::permission::{Answer, AskKind, PermissionAsk, phrase, truncate};

/// Longest wait for the agent to start or open a session. Antigravity
/// signs in to its servers first.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_DETAIL: usize = 300;
/// How `call` says the agent stopped answering.
const GONE: &str = "the agent went away";
const EXITED: &str = "the agent exited";
/// JSON-RPC: the agent asked for something we don't offer.
const METHOD_NOT_FOUND: i64 = -32601;
/// ACP: the agent needs signing in.
const AUTH_REQUIRED: i64 = -32000;

/// How to run one kind of ACP agent.
pub(crate) struct Acp {
    kind: AgentKind,
    program: String,
    args: Vec<String>,
    env: Vec<(String, String)>,
    /// Sign-in command to suggest when the agent says it needs one.
    login: Option<&'static str>,
    /// What to install when the program can't be found.
    install: Option<&'static str>,
    settings: Settings,
}

/// What's applied to every new session.
#[derive(Clone, Default)]
struct Settings {
    model: String,
    mode: String,
    auto_allow: Vec<String>,
    /// The screen tool, offered to every session.
    screen: Option<super::ScreenServer>,
}

impl Acp {
    /// `kind`'s usual set-up, changed by its own config table.
    pub(crate) fn new(kind: AgentKind, cfg: &AcpAgentConfig, auto_allow: &[String]) -> Self {
        if auto_allow.iter().any(|k| k == "fetch") {
            eprintln!("fsc: agent.auto_allow has \"fetch\": web pages open without asking (remove it to be asked)");
        }
        let preset = kind.preset();
        let (login, install, mode) = (preset.login, preset.install, preset.mode);
        let mut args: Vec<String> = preset.args.iter().map(|a| a.to_string()).collect();
        let program = if cfg.command.is_empty() {
            preset.program.to_string()
        } else {
            // Your own command replaces the preset's, arguments and all.
            args.clear();
            cfg.command.clone()
        };
        args.extend(cfg.args.iter().cloned());
        Self {
            kind,
            program,
            args,
            env: cfg.env.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            login,
            install,
            settings: Settings {
                model: cfg.model.clone(),
                mode: if cfg.mode.is_empty() { mode.into() } else { cfg.mode.clone() },
                auto_allow: auto_allow.to_vec(),
                screen: None,
            },
        }
    }

    pub(crate) fn with_screen(mut self, screen: Option<super::ScreenServer>) -> Self {
        self.settings.screen = screen;
        self
    }
}

/// session/new's `mcpServers`: the screen tool, if there is one.
fn mcp_servers(screen: Option<&super::ScreenServer>) -> Value {
    let Some(s) = screen else { return json!([]) };
    let env: Vec<Value> =
        super::ScreenServer::env().into_iter().map(|(name, value)| json!({ "name": name, "value": value })).collect();
    json!([{ "name": "fsc", "command": s.program, "args": ["mcp"], "env": env }])
}

impl Backend for Acp {
    type Conn = AcpConn;

    fn program(&self) -> &str {
        &self.program
    }

    fn prepare(&self, home: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(workspace(home))?;
        if self.kind == AgentKind::OpenCode {
            seed_opencode(&workspace(home))?;
        }
        Ok(())
    }

    fn remember(&mut self, which: Setting, value: &str) {
        match which {
            Setting::Model => self.settings.model = value.into(),
            Setting::Mode => self.settings.mode = value.into(),
        }
    }

    async fn start(&self, home: &Path, prompt: &str) -> Result<(AcpConn, Vec<Event>), String> {
        if self.program.is_empty() {
            return Err("no agent command: set `command` in [acp]".into());
        }
        let cwd = workspace(home);
        std::fs::create_dir_all(&cwd).map_err(|e| format!("could not create {}: {e}", cwd.display()))?;
        let mut cmd = tokio::process::Command::new(crate::spawn::program(&self.program));
        // Before `self.env`, which may set the same names on purpose.
        crate::own_env::restore(cmd.as_std_mut());
        crate::spawn::no_window(cmd.as_std_mut());
        cmd.args(&self.args)
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .current_dir(&cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd.spawn().map_err(|e| match (e.kind(), self.install) {
            (std::io::ErrorKind::NotFound, Some(what)) => format!("not installed; install {what}"),
            _ => e.to_string(),
        })?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err("no pipes to the agent".into());
        };
        let stderr = Arc::new(Mutex::new(VecDeque::new()));
        if let Some(err) = child.stderr.take() {
            tokio::spawn(super::log_stderr(err, self.program.clone(), stderr.clone()));
        }
        let mut conn = AcpConn::new(Box::new(stdout), Box::new(stdin), self.settings.clone());
        conn.child = Some(child);
        conn.stderr = stderr;
        conn.program = self.program.clone();
        conn.login = self.login;
        match conn.open(&cwd, prompt).await {
            Ok(events) => Ok((conn, events)),
            Err(e) => {
                let reason = conn.close().await;
                // A crash says more than the broken pipe that followed it.
                // (Not a timeout: close() kills the agent, so its exit
                // status would only say it was killed.)
                Err(if e.starts_with(GONE) || e.starts_with(EXITED) { reason } else { e })
            }
        }
    }
}

type Reader = Lines<BufReader<Box<dyn AsyncRead + Unpin + Send>>>;
type Writer = Box<dyn AsyncWrite + Unpin + Send>;

/// A permission question the agent is waiting on.
struct Pending {
    /// Our id for it (the JSON-RPC id, as text).
    id: String,
    rpc_id: Value,
    /// (optionId, kind) pairs the agent offered.
    options: Vec<(String, String)>,
}

pub(crate) struct AcpConn {
    child: Option<Child>,
    program: String,
    login: Option<&'static str>,
    stdin: Writer,
    lines: Reader,
    stderr: Arc<Mutex<VecDeque<String>>>,
    settings: Settings,
    /// The agent's working folder.
    cwd: PathBuf,
    /// From `initialize`: what the agent can do.
    caps: Value,
    session: String,
    /// The persona, for the front of the next prompt, when the agent has no
    /// system prompt to put it in.
    preamble: Option<String>,
    next_id: u64,
    /// The running `session/prompt` request.
    prompt_id: Option<u64>,
    pending: Vec<Pending>,
    outbox: Vec<Value>,
    /// A tool ran since the last reply text: the next text is a new block.
    after_tool: bool,
    /// In the middle of a citation (`without_citations`).
    citing: bool,
    /// What the session offers, and which config option (if any) sets
    /// each: [model, mode]. `None`: the session/set_model or set_mode method.
    choices: Choices,
    via: [Option<String>; 2],
    /// Setting requests in flight: what to go back to if refused.
    setting_requests: Vec<(u64, Setting, String)>,
}

impl AcpConn {
    fn new(reader: Box<dyn AsyncRead + Unpin + Send>, writer: Writer, settings: Settings) -> Self {
        Self {
            child: None,
            program: "the agent".into(),
            login: None,
            stdin: writer,
            lines: BufReader::new(reader).lines(),
            stderr: Default::default(),
            settings,
            cwd: PathBuf::new(),
            caps: Value::Null,
            session: String::new(),
            preamble: None,
            next_id: 0,
            prompt_id: None,
            pending: Vec::new(),
            outbox: Vec::new(),
            after_tool: false,
            citing: false,
            choices: Choices::default(),
            via: [None, None],
            setting_requests: Vec::new(),
        }
    }

    /// `initialize`, then the first session, working in `cwd`.
    async fn open(&mut self, cwd: &Path, prompt: &str) -> Result<Vec<Event>, String> {
        self.cwd = cwd.to_path_buf();
        let init = self
            .call(
                "initialize",
                json!({
                    "protocolVersion": 1,
                    // The agent uses its own file and terminal tools.
                    "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false },
                    "clientInfo": { "name": "fsc", "title": "Custard Fish", "version": env!("CARGO_PKG_VERSION") },
                }),
            )
            .await?;
        if init["protocolVersion"].as_u64() != Some(1) {
            return Err(format!("unsupported ACP version {}", init["protocolVersion"]));
        }
        self.caps = init["agentCapabilities"].clone();
        self.session_new(prompt).await
    }

    async fn session_new(&mut self, prompt: &str) -> Result<Vec<Event>, String> {
        let mut params = json!({ "cwd": self.cwd, "mcpServers": mcp_servers(self.settings.screen.as_ref()) });
        let standard = !self.caps.pointer("/sessionCapabilities/systemPrompt").is_none_or(Value::is_null);
        let antigravity = self.caps.pointer("/_meta/antigravity/systemPrompt/append") == Some(&json!(true));
        if standard {
            params["systemPrompt"] = json!({ "mode": "append", "content": [{ "type": "text", "text": prompt }] });
        }
        if antigravity {
            params["_meta"] = json!({ "antigravity": { "systemPrompt": { "append": prompt } } });
        }
        self.preamble = (!standard && !antigravity).then(|| prompt.to_string());
        let r = self.call("session/new", params).await?;
        self.session = r["sessionId"].as_str().ok_or("no session id from the agent")?.to_string();
        self.after_tool = false;
        self.citing = false;

        (self.choices, self.via) = session_choices(&r);
        let s = self.settings.clone();
        let mut notices = Vec::new();
        for (which, value) in [(Setting::Mode, &s.mode), (Setting::Model, &s.model)] {
            if value.is_empty() || self.choices.get(which).is_some_and(|c| &c.current == value) {
                continue;
            }
            let (method, params) = self.setting_request(which, value);
            match self.call(method, params).await {
                Ok(_) => {
                    if let Some(sel) = self.choices.get_mut(which) {
                        sel.current = value.clone();
                    }
                }
                // The mode decides what's asked about first (Codex's
                // read-only is why it asks before edits and commands), so a
                // session in some other mode isn't one to carry on with.
                Err(e) if which == Setting::Mode => {
                    let offered = match &self.choices.mode {
                        Some(m) => m.options.iter().map(|o| o.id.as_str()).collect::<Vec<_>>().join(", "),
                        None => "none listed".into(),
                    };
                    return Err(format!(
                        "it wouldn't use its {value:?} mode ({e}); set `mode` in its section of config.toml \
                         to one it offers ({offered})"
                    ));
                }
                Err(e) => {
                    eprintln!("fsc: could not set the agent's model to {value:?}: {e}");
                    notices.push(Event::Notice(format!("model {value} unavailable: {e}")));
                }
            }
        }
        let model = match &self.choices.model {
            Some(sel) => sel.current.clone(),
            None if !s.model.is_empty() => s.model,
            None => current_model(&r),
        };
        let mut events = vec![Event::Ready { session_id: self.session.clone(), model }, Event::Choices(self.choices.clone())];
        events.extend(notices);
        Ok(events)
    }

    /// The request that sets a session setting: its config option where
    /// the agent has one for it, else its dedicated method.
    fn setting_request(&self, which: Setting, value: &str) -> (&'static str, Value) {
        let sid = &self.session;
        let via = &self.via[which as usize];
        match (via, which) {
            (Some(id), _) => ("session/set_config_option", json!({ "sessionId": sid, "configId": id, "value": value })),
            (None, Setting::Model) => ("session/set_model", json!({ "sessionId": sid, "modelId": value })),
            (None, Setting::Mode) => ("session/set_mode", json!({ "sessionId": sid, "modeId": value })),
        }
    }

    async fn write(&mut self, msg: &Value) -> std::io::Result<()> {
        let mut s = msg.to_string();
        s.push('\n');
        self.stdin.write_all(s.as_bytes()).await?;
        self.stdin.flush().await
    }

    async fn request(&mut self, method: &str, params: Value) -> std::io::Result<u64> {
        self.next_id += 1;
        let id = self.next_id;
        self.write(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })).await?;
        Ok(id)
    }

    /// Send a request and wait for its result. Only for setting up
    /// sessions, while no turn is running: anything else that arrives
    /// meanwhile is answered or dropped.
    async fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let gone = |e: std::io::Error| format!("{GONE} ({e})");
        let id = self.request(method, params).await.map_err(gone)?;
        let wait = async {
            loop {
                let Some(line) = self.lines.next_line().await.map_err(gone)? else {
                    return Err(EXITED.to_string());
                };
                let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                if v.get("method").is_some() {
                    if let Some(reply) = refuse_request(&v) {
                        self.write(&reply).await.map_err(gone)?;
                    }
                    continue;
                }
                if v["id"] == json!(id) {
                    return match v.get("error") {
                        Some(e) => Err(self.describe(e)),
                        None => Ok(v["result"].clone()),
                    };
                }
            }
        };
        tokio::time::timeout(HANDSHAKE_TIMEOUT, wait)
            .await
            .map_err(|_| format!("the agent didn't answer {method} in {} s", HANDSHAKE_TIMEOUT.as_secs()))?
    }

    /// A JSON-RPC error, put for the user.
    fn describe(&self, e: &Value) -> String {
        let msg = e["message"].as_str().unwrap_or("unknown error");
        let detail = e["data"]["message"].as_str().or(e["data"].as_str()).filter(|d| *d != msg);
        let mut text = match detail {
            Some(d) => format!("{msg}: {d}"),
            None => msg.to_string(),
        };
        if (e["code"].as_i64() == Some(AUTH_REQUIRED) || msg.to_lowercase().contains("auth"))
            && let Some(cmd) = self.login
        {
            text = format!("not signed in; run `{cmd}` ({text})");
        }
        text
    }

    /// Answer every open permission question "cancelled", as ACP asks once
    /// a turn is cancelled.
    fn cancel_pending(&mut self) {
        for p in std::mem::take(&mut self.pending) {
            self.outbox.push(json!({ "jsonrpc": "2.0", "id": p.rpc_id, "result": { "outcome": { "outcome": "cancelled" } } }));
        }
    }

    fn on_request(&mut self, v: &Value) -> Vec<Event> {
        if v["method"] != "session/request_permission" || v["params"]["sessionId"] != self.session.as_str() {
            self.outbox.extend(refuse_request(v));
            return Vec::new();
        }
        let call = &v["params"]["toolCall"];
        let options: Vec<(String, String)> = v["params"]["options"]
            .as_array()
            .map(|o| {
                o.iter()
                    .filter_map(|o| Some((o["optionId"].as_str()?.to_string(), o["kind"].as_str()?.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        let kind = tool_kind(call);
        let rpc = v["id"].as_str().map(str::to_string).unwrap_or_else(|| v["id"].to_string());
        let pending = Pending { id: format!("acp-{rpc}"), rpc_id: v["id"].clone(), options };
        // The session decides: a hidden turn refuses even these.
        let auto = self.settings.auto_allow.iter().any(|k| k == kind)
            && pick(&pending.options, &["allow_once"]).is_some()
            && !touches_secret(call, &self.cwd);
        let ask = describe_tool(&pending.id, call, pending.options.iter().any(|(_, k)| k == "allow_always"));
        self.pending.push(pending);
        vec![Event::Permission { ask, auto }]
    }

    fn on_update(&mut self, params: &Value) -> Vec<Event> {
        // Late output from a session we've moved on from.
        if params["sessionId"] != self.session.as_str() {
            return Vec::new();
        }
        let u = &params["update"];
        match u["sessionUpdate"].as_str() {
            Some("agent_message_chunk") => {
                let Some(text) = u["content"]["text"].as_str().filter(|_| u["content"]["type"] == "text") else {
                    return Vec::new();
                };
                let text = without_citations(text, &mut self.citing);
                if text.is_empty() {
                    return Vec::new();
                }
                let mut out = Vec::new();
                if std::mem::take(&mut self.after_tool) {
                    out.push(Event::TextStart);
                }
                out.push(Event::Text(text));
                out
            }
            Some("tool_call") => {
                self.after_tool = true;
                self.citing = false;
                let name = u["title"].as_str().or(u["kind"].as_str()).unwrap_or("a tool");
                let mut out = vec![Event::ToolUse { name: name.to_string() }];
                if let Some(id) = u["toolCallId"].as_str() {
                    // Not the title, which may have the command or file in it.
                    let kind = u["kind"].as_str().unwrap_or("tool").to_string();
                    out.push(Event::ToolRuns { id: id.to_string(), kind });
                    out.extend(tool_done(u));
                }
                out
            }
            Some("tool_call_update") => tool_done(u).into_iter().collect(),
            // The agent changed its own mode (say, leaving plan mode).
            Some("current_mode_update") => {
                let (Some(id), Some(mode)) = (u["currentModeId"].as_str(), self.choices.mode.as_mut()) else {
                    return Vec::new();
                };
                mode.current = id.to_string();
                vec![Event::Choices(self.choices.clone())]
            }
            // Its options changed: new models, or a value it changed itself.
            Some("config_option_update") => {
                let (fresh, via) = session_choices(&json!({ "configOptions": u["configOptions"] }));
                for (i, which) in [Setting::Model, Setting::Mode].into_iter().enumerate() {
                    if let Some(sel) = fresh.get(which).cloned() {
                        match which {
                            Setting::Model => self.choices.model = Some(sel),
                            Setting::Mode => self.choices.mode = Some(sel),
                        }
                        self.via[i] = via[i].clone();
                    }
                }
                vec![Event::Choices(self.choices.clone())]
            }
            _ => Vec::new(),
        }
    }

    fn on_response(&mut self, v: &Value) -> Vec<Event> {
        if let Some(i) = self.setting_requests.iter().position(|(id, ..)| v["id"] == json!(id)) {
            let (_, which, before) = self.setting_requests.remove(i);
            let Some(e) = v.get("error") else { return Vec::new() };
            let why = self.describe(e);
            eprintln!("fsc: the agent wouldn't change its {which:?}: {why}");
            if let Some(sel) = self.choices.get_mut(which) {
                sel.current = before;
            }
            let what = if which == Setting::Mode { "mode" } else { "model" };
            return vec![Event::Choices(self.choices.clone()), Event::Notice(format!("{what} not changed: {why}"))];
        }
        if self.prompt_id.is_none() || v["id"] != json!(self.prompt_id) {
            if let Some(e) = v.get("error") {
                eprintln!("fsc: the agent refused a request: {}", self.describe(e));
            }
            return Vec::new();
        }
        self.prompt_id = None;
        self.after_tool = false;
        self.citing = false;
        self.cancel_pending();
        let end = match v.get("error") {
            Some(e) => Event::TurnEnd { ok: false, error: Some(self.describe(e)) },
            None => match v["result"]["stopReason"].as_str() {
                Some("refusal") => Event::TurnEnd { ok: false, error: Some("the agent declined to answer".into()) },
                _ => Event::TurnEnd { ok: true, error: None },
            },
        };
        vec![end]
    }
}

/// Codex marks what it found on the web with "cite", "turn0search0" and the
/// like between private-use characters, meant for its own app to turn into
/// links. They'd be read aloud. `citing`: a piece of text may end within one.
fn without_citations(text: &str, citing: &mut bool) -> String {
    let keep = |c: &char| {
        match c {
            '\u{e200}' => *citing = true,
            '\u{e201}' => {
                *citing = false;
                return false;
            }
            // It never runs over a line: one left open ends there.
            '\n' => *citing = false,
            _ => {}
        }
        !*citing
    };
    text.chars().filter(keep).collect()
}

impl Conn for AcpConn {
    async fn recv(&mut self) -> std::io::Result<Option<String>> {
        self.lines.next_line().await
    }

    fn handle(&mut self, msg: &str) -> Vec<Event> {
        let Ok(v) = serde_json::from_str::<Value>(msg) else { return Vec::new() };
        match (v.get("method"), v.get("id")) {
            (Some(_), Some(_)) => self.on_request(&v),
            (Some(m), None) if m == "session/update" => self.on_update(&v["params"]),
            (Some(_), None) => Vec::new(),
            (None, Some(_)) => self.on_response(&v),
            (None, None) => Vec::new(),
        }
    }

    async fn flush(&mut self) {
        for msg in std::mem::take(&mut self.outbox) {
            if let Err(e) = self.write(&msg).await {
                eprintln!("fsc: could not answer the agent: {e}");
            }
        }
    }

    async fn prompt(&mut self, text: &str, images: &[super::Image]) -> std::io::Result<()> {
        let mut text = match self.preamble.take() {
            Some(p) => format!("{p}\n\n---\n\n{text}"),
            None => text.to_string(),
        };
        let mut prompt = Vec::new();
        if self.caps.pointer("/promptCapabilities/image") == Some(&json!(true)) {
            for i in images {
                prompt.push(json!({ "type": "image", "mimeType": i.mime, "data": super::base64(&i.data) }));
            }
        } else if !images.is_empty() {
            // It can't take pictures in a prompt: leave them where it works,
            // for it to open.
            let paths = save_pictures(&self.cwd, images)?;
            text.push_str(&format!(
                "\n\n(With this message: {} the user's screen, saved as {}. Open {} to see {}.)",
                if paths.len() == 1 { "a screenshot of" } else { "screenshots of" },
                paths.join(", "),
                if paths.len() == 1 { "it" } else { "them" },
                if paths.len() == 1 { "it" } else { "them" },
            ));
        }
        prompt.push(json!({ "type": "text", "text": text }));
        let params = json!({ "sessionId": self.session, "prompt": prompt });
        self.prompt_id = Some(self.request("session/prompt", params).await?);
        Ok(())
    }

    async fn interrupt(&mut self) -> std::io::Result<()> {
        let msg = json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": self.session } });
        self.write(&msg).await?;
        self.cancel_pending();
        self.flush().await;
        Ok(())
    }

    fn answer(&mut self, id: &str, answer: Answer) -> bool {
        let Some(i) = self.pending.iter().position(|p| p.id == id) else { return false };
        let p = self.pending.remove(i);
        let kinds: &[&str] = match answer {
            Answer::Once => &["allow_once"],
            Answer::Always => &["allow_always", "allow_once"],
            Answer::Deny => &["reject_once", "reject_always"],
        };
        self.outbox.push(match pick(&p.options, kinds) {
            Some(opt) => selected(&p.rpc_id, &opt),
            // Nothing that fits: don't guess at an allow.
            None => json!({ "jsonrpc": "2.0", "id": p.rpc_id, "result": { "outcome": { "outcome": "cancelled" } } }),
        });
        true
    }

    fn deny_all(&mut self) {
        let ids: Vec<String> = self.pending.iter().map(|p| p.id.clone()).collect();
        for id in ids {
            self.answer(&id, Answer::Deny);
        }
    }

    fn remember(&mut self, which: Setting, value: &str) {
        match which {
            Setting::Model => self.settings.model = value.into(),
            Setting::Mode => self.settings.mode = value.into(),
        }
    }

    async fn set(&mut self, which: Setting, value: &str) -> Result<Applied, String> {
        Conn::remember(self, which, value);
        if self.session.is_empty() || self.choices.get(which).is_none() {
            return Ok(Applied::NextSession);
        }
        let (method, params) = self.setting_request(which, value);
        let id = self.request(method, params).await.map_err(|e| e.to_string())?;
        let before = self.choices.get(which).map(|c| c.current.clone()).unwrap_or_default();
        self.setting_requests.push((id, which, before));
        if let Some(sel) = self.choices.get_mut(which) {
            sel.current = value.into();
        }
        Ok(Applied::Live)
    }

    async fn new_session(&mut self, _home: &Path, prompt: &str) -> Result<Vec<Event>, String> {
        let old = std::mem::take(&mut self.session);
        if self.prompt_id.take().is_some() {
            let _ = self.write(&json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": old } })).await;
        }
        self.cancel_pending();
        self.flush().await;
        if self.caps.pointer("/sessionCapabilities/close").is_some() {
            // Free the old one; its answer is ignored.
            let _ = self.request("session/close", json!({ "sessionId": old })).await;
        }
        self.session_new(prompt).await
    }

    async fn close(mut self) -> String {
        let mut reason = format!("{} exited", self.program);
        if let Some(mut child) = self.child.take() {
            let _ = child.start_kill();
            if let Ok(status) = child.wait().await {
                reason = format!("{} exited ({status})", self.program);
            }
        }
        let tail: Vec<String> = self.stderr.lock().unwrap().iter().cloned().collect();
        if !tail.is_empty() {
            reason = format!("{reason}: {}", tail.join(" | "));
        }
        reason
    }
}

/// The reply to an agent request we don't handle: refuse a permission
/// question we can't place, and say other methods don't exist (we offered
/// no file system or terminal).
/// opencode allows every tool by default, and a project config in its
/// working folder outranks the user's own. This one sends every action to
/// FSC as a question; FSC then allows reads and searches (`auto_allow`) and
/// asks about the rest. Written once: edits to it are kept.
fn seed_opencode(workspace: &Path) -> std::io::Result<()> {
    let dir = workspace.join(".opencode");
    let file = dir.join("opencode.json");
    if file.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(&dir)?;
    std::fs::write(
        file,
        r#"{
  "$schema": "https://opencode.ai/config.json",
  "permissions": [
    { "action": "*", "resource": "*", "effect": "ask" }
  ]
}
"#,
    )
}

/// The models and modes a new session offers: from its config options
/// where it has them (newer agents), else its model and mode lists.
fn session_choices(r: &Value) -> (Choices, [Option<String>; 2]) {
    let options = r["configOptions"].as_array().cloned().unwrap_or_default();
    let from_option = |category: &str| -> Option<(Select, String)> {
        let o = options.iter().find(|o| o["category"] == category || o["id"] == category)?;
        // Options may be grouped: {group, name, options: [...]}.
        let mut flat = Vec::new();
        for x in o["options"].as_array()? {
            match x["options"].as_array() {
                Some(group) => flat.extend(group.iter().cloned()),
                None => flat.push(x.clone()),
            }
        }
        let options = flat
            .iter()
            .filter_map(|x| {
                let id = x["value"].as_str()?;
                Some(Choice { id: id.into(), name: x["name"].as_str().unwrap_or(id).into() })
            })
            .collect();
        Some((Select { current: o["currentValue"].as_str().unwrap_or_default().into(), options }, o["id"].as_str()?.into()))
    };
    let from_list = |list: &Value, key: &str, current: &Value| -> Option<Select> {
        let options: Vec<Choice> = list
            .as_array()?
            .iter()
            .filter_map(|x| {
                let id = x[key].as_str()?;
                Some(Choice { id: id.into(), name: x["name"].as_str().unwrap_or(id).into() })
            })
            .collect();
        (!options.is_empty()).then(|| Select { current: current.as_str().unwrap_or_default().into(), options })
    };
    let (model, model_via) = match from_option("model") {
        Some((s, id)) => (Some(s), Some(id)),
        None => (from_list(&r["models"]["availableModels"], "modelId", &r["models"]["currentModelId"]), None),
    };
    let (mode, mode_via) = match from_option("mode") {
        Some((s, id)) => (Some(s), Some(id)),
        None => (from_list(&r["modes"]["availableModes"], "id", &r["modes"]["currentModeId"]), None),
    };
    (Choices { model, mode }, [model_via, mode_via])
}

/// A tool call's kind, reading "other" by what it carries: opencode's web
/// search is "other" with a query.
fn tool_kind(call: &Value) -> &str {
    match call["kind"].as_str().unwrap_or("other") {
        "other" if call["rawInput"]["query"].is_string() => "search",
        "other" if call["rawInput"]["url"].is_string() => "fetch",
        k => k,
    }
}

/// Pictures for an agent that can't take them in a prompt, saved in its
/// working folder (`screenshots/`, newest few kept). Returns their paths.
fn save_pictures(cwd: &Path, images: &[super::Image]) -> std::io::Result<Vec<String>> {
    let dir = cwd.join("screenshots");
    std::fs::create_dir_all(&dir)?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let mut paths = Vec::new();
    for (n, i) in images.iter().enumerate() {
        let ext = i.mime.strip_prefix("image/").unwrap_or("png");
        let path = dir.join(format!("screenshot-{stamp}-{n}.{ext}"));
        std::fs::write(&path, &i.data)?;
        paths.push(path.display().to_string());
    }
    // Only the last few: older ones are of no more use.
    let mut old: Vec<PathBuf> = std::fs::read_dir(&dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("screenshot-")))
        .collect();
    old.sort();
    for p in old.iter().rev().skip(10) {
        let _ = std::fs::remove_file(p);
    }
    Ok(paths)
}

/// The tool call names a path among `permission::SECRET_PATHS`, or searches
/// a folder with one in it, so it's asked about whatever its kind. Agents
/// name their arguments as they like, so every text in it that could be a
/// path counts, and every word of a command. A relative path is from `cwd`, where the
/// agent works ("../../../.ssh/id_ed25519" from the workspace is in
/// ~/.ssh), and "~" is home. Without a home to compare with, every path
/// counts as secret: asking is the safe way to be wrong.
fn touches_secret(call: &Value, cwd: &Path) -> bool {
    // No home known: every read could be a secret one.
    let Some(home) = crate::paths::home() else { return true };
    let resolve = |p: &str| -> PathBuf {
        let p = p.strip_prefix("file://").unwrap_or(p);
        let p = &p.replace("${HOME}", "~").replace("$HOME", "~");
        match p.strip_prefix('~') {
            Some("") => home.clone(),
            Some(rest) if rest.starts_with(['/', '\\']) => home.join(rest.trim_start_matches(['/', '\\'])),
            _ if Path::new(p).is_absolute() => PathBuf::from(p),
            _ => cwd.join(p),
        }
    };
    let mut texts: Vec<&str> = call["locations"].as_array().into_iter().flatten().filter_map(|l| l["path"].as_str()).collect();
    let mut inside = vec![&call["rawInput"]];
    while let Some(v) = inside.pop() {
        match v {
            Value::String(s) => texts.push(s),
            Value::Array(a) => inside.extend(a),
            Value::Object(o) => inside.extend(o.values()),
            _ => {}
        }
    }
    let secret = if tool_kind(call) == "search" { crate::permission::holds_secret } else { crate::permission::is_secret };
    let pathlike = |p: &str| p.starts_with(['~', '.', '$']) || p.contains(['/', '\\']);
    texts.into_iter().any(|text| {
        let words = text.split(|c: char| c.is_whitespace() || "\"'`;|&<>()=,".contains(c));
        std::iter::once(text).chain(words).filter(|p| pathlike(p)).any(|p| secret(&resolve(p), &home))
    })
}

/// Where ACP agents work: see the module docs.
fn workspace(home: &Path) -> PathBuf {
    home.join("workspace")
}

fn refuse_request(v: &Value) -> Option<Value> {
    let id = v.get("id")?;
    Some(if v["method"] == "session/request_permission" {
        json!({ "jsonrpc": "2.0", "id": id, "result": { "outcome": { "outcome": "cancelled" } } })
    } else {
        json!({ "jsonrpc": "2.0", "id": id, "error": { "code": METHOD_NOT_FOUND, "message": "not supported by this client" } })
    })
}

/// The first option of the first kind in `kinds` that's on offer.
fn pick(options: &[(String, String)], kinds: &[&str]) -> Option<String> {
    kinds.iter().find_map(|k| options.iter().find(|(_, kind)| kind == k).map(|(id, _)| id.clone()))
}

fn selected(rpc_id: &Value, option: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": rpc_id, "result": { "outcome": { "outcome": "selected", "optionId": option } } })
}

/// The model a new session runs: its model list's current one, else its
/// model config option's.
fn current_model(session: &Value) -> String {
    session["models"]["currentModelId"]
        .as_str()
        .or_else(|| {
            session["configOptions"]
                .as_array()?
                .iter()
                .find(|o| o["category"] == "model")?["currentValue"]
                .as_str()
        })
        .unwrap_or_default()
        .to_string()
}

/// Put an ACP tool call as a permission question.
fn describe_tool(id: &str, call: &Value, can_always: bool) -> PermissionAsk {
    let title = call["title"].as_str().map(str::trim).filter(|t| !t.is_empty());
    let input = &call["rawInput"];
    // codex-acp says "command", Antigravity "CommandLine".
    let command = match input.get("command").unwrap_or(&input["CommandLine"]) {
        Value::String(s) => Some(s.clone()),
        Value::Array(a) => Some(a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")),
        _ => None,
    };
    let path = call["locations"][0]["path"].as_str().map(str::to_string);
    let url = input["url"].as_str().map(str::to_string);
    let query = input["query"].as_str().map(str::to_string);
    let (kind, tool, action, detail) = match tool_kind(call) {
        "execute" => (AskKind::Command, "Command", "run a command".to_string(), command.or(title.map(String::from))),
        "edit" => (AskKind::Edit, "Edit", "change a file".into(), path.or(title.map(String::from))),
        "delete" => (AskKind::Delete, "Delete", "delete a file".into(), path.or(title.map(String::from))),
        "move" => (AskKind::Move, "Move", "move a file".into(), title.map(String::from)),
        "read" => (AskKind::Read, "Read", "read a file".into(), path.or(title.map(String::from))),
        "search" if query.is_some() => (AskKind::WebSearch, "Web search", "search the web".into(), query),
        "search" => (AskKind::SearchFiles, "Search", "search".into(), title.map(String::from)),
        "fetch" => (AskKind::OpenPage, "Web", "open a web page".into(), url.or(title.map(String::from))),
        "think" => (AskKind::Think, "Think", "think it through".into(), None),
        _ => (AskKind::Tool, "Tool", title.map(phrase).unwrap_or_else(|| "use a tool".into()), None),
    };
    PermissionAsk {
        screen: false,
        id: id.to_string(),
        tool: tool.into(),
        kind,
        spoken: format!("May I {action}?"),
        action,
        detail: detail.map(|d| truncate(&d, MAX_DETAIL)),
        can_always,
    }
}

/// The tool in a `tool_call` or `tool_call_update` has ended.
fn tool_done(u: &Value) -> Option<Event> {
    let ended = matches!(u["status"].as_str(), Some("completed" | "failed"));
    u["toolCallId"].as_str().filter(|_| ended).map(|id| Event::ToolsDone(vec![id.to_string()]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_reads_are_never_auto_allowed() {
        let home = crate::paths::home().unwrap().display().to_string();
        let cwd = PathBuf::from(&home).join(".local/share/fsc/home/workspace");
        let read = |path: &str| json!({ "kind": "read", "locations": [{ "path": path }] });
        assert!(touches_secret(&read(&format!("{home}/.ssh/id_ed25519")), &cwd));
        assert!(touches_secret(&json!({ "kind": "read", "rawInput": { "file_path": format!("{home}/.aws/credentials") } }), &cwd));
        // From the workspace, and from "~".
        assert!(touches_secret(&json!({ "kind": "read", "rawInput": { "path": "../../../../../.ssh/id_ed25519" } }), &cwd));
        assert!(touches_secret(&read("~/.ssh/id_rsa"), &cwd));
        assert!(touches_secret(&read("~\\.ssh\\id_rsa"), &cwd) == cfg!(windows));
        assert!(!touches_secret(&read(&format!("{home}/notes.txt")), &cwd));
        assert!(!touches_secret(&read("notes.txt"), &cwd));
        assert!(!touches_secret(&json!({ "kind": "read", "title": "Read notes.txt" }), &cwd));
        // Whatever the argument is called, and in a command.
        assert!(touches_secret(&json!({ "kind": "read", "rawInput": { "target": { "files": ["~/.netrc"] } } }), &cwd));
        assert!(touches_secret(&json!({ "kind": "read", "rawInput": { "command": ["bash", "-c", "cat '$HOME/.ssh/id_rsa'|head"] } }), &cwd));
        assert!(!touches_secret(&json!({ "kind": "read", "rawInput": { "command": "cat ~/notes.txt" } }), &cwd));
        assert!(!touches_secret(&json!({ "kind": "search", "rawInput": { "query": "what is ssh?" } }), &cwd));
    }

    /// Searching a folder reads what's in it, secrets too.
    #[test]
    fn searching_around_a_secret_asks() {
        let home = crate::paths::home().unwrap();
        let cwd = home.join(".local/share/fsc/home/workspace");
        let search = |path: &str| json!({ "kind": "search", "rawInput": { "pattern": "KEY", "path": path } });
        let any = crate::permission::SECRET_PATHS.iter().any(|p| home.join(p.trim_start_matches("~/").trim_end_matches("/**")).exists());
        assert_eq!(touches_secret(&search("~"), &cwd), any);
        assert_eq!(touches_secret(&search("/"), &cwd), any);
        assert!(touches_secret(&search("~/.ssh"), &cwd));
        assert!(!touches_secret(&search("~/no-such-folder"), &cwd));
        assert!(!touches_secret(&json!({ "kind": "read", "rawInput": { "path": "~" } }), &cwd));
    }
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    /// The agent's end of the pipe: read what the client sent, reply.
    struct FakeAgent {
        lines: Lines<BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>>,
        out: tokio::io::WriteHalf<tokio::io::DuplexStream>,
    }

    impl FakeAgent {
        async fn read(&mut self) -> Value {
            let line = tokio::time::timeout(Duration::from_secs(2), self.lines.next_line()).await.unwrap().unwrap().unwrap();
            serde_json::from_str(&line).unwrap()
        }
        async fn send(&mut self, v: Value) {
            self.out.write_all(format!("{v}\n").as_bytes()).await.unwrap();
        }
        async fn reply(&mut self, id: &Value, result: Value) {
            self.send(json!({ "jsonrpc": "2.0", "id": id, "result": result })).await;
        }
        async fn update(&mut self, sid: &str, u: Value) {
            self.send(json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": sid, "update": u } }))
                .await;
        }
        /// initialize + session/new, checking the system prompt went in.
        async fn handshake(&mut self, caps: Value, sid: &str) -> Value {
            let init = self.read().await;
            assert_eq!(init["method"], "initialize");
            self.reply(&init["id"], json!({ "protocolVersion": 1, "agentCapabilities": caps })).await;
            let new = self.read().await;
            assert_eq!(new["method"], "session/new");
            self.reply(&new["id"], json!({ "sessionId": sid, "models": { "currentModelId": "fake-1" } })).await;
            new
        }
    }

    fn pair(settings: Settings) -> (AcpConn, FakeAgent) {
        let (client, agent) = tokio::io::duplex(1 << 16);
        let (cr, cw) = tokio::io::split(client);
        let (ar, aw) = tokio::io::split(agent);
        (AcpConn::new(Box::new(cr), Box::new(cw), settings), FakeAgent { lines: BufReader::new(ar).lines(), out: aw })
    }

    fn settings() -> Settings {
        Settings { auto_allow: vec!["read".into()], ..Default::default() }
    }

    /// Read and handle messages until `n` events have come out.
    async fn events(c: &mut AcpConn, n: usize) -> Vec<Event> {
        let mut out = Vec::new();
        while out.len() < n {
            let line = tokio::time::timeout(Duration::from_secs(2), c.recv()).await.unwrap().unwrap().unwrap();
            out.extend(c.handle(&line));
            c.flush().await;
        }
        out
    }

    #[test]
    fn citations_are_left_out() {
        let mut citing = false;
        let mut take = |t: &str| without_citations(t, &mut citing);
        assert_eq!(take("At TD Garden. \u{e200}cite\u{e202}turn0"), "At TD Garden. ");
        assert_eq!(take("search0\u{e202}turn0search8"), "");
        assert_eq!(take("\u{e201} On ESPN.\u{e200}cite"), " On ESPN.");
        assert_eq!(take("\nThen Cleveland."), "\nThen Cleveland.");
    }

    #[tokio::test]
    async fn a_turn_with_tools_and_a_question() {
        let (mut c, mut a) = pair(settings());
        let home = Path::new("/tmp");
        let (opened, new) = tokio::join!(
            c.open(home, "You are Custard."),
            a.handshake(json!({ "sessionCapabilities": { "systemPrompt": {} } }), "s1")
        );
        assert!(matches!(&opened.unwrap()[..], [Event::Ready { model, .. }, Event::Choices(_)] if model == "fake-1"));
        assert_eq!(new["params"]["systemPrompt"]["content"][0]["text"], "You are Custard.");
        assert_eq!(new["params"]["cwd"], "/tmp");

        c.prompt("hello", &[]).await.unwrap();
        let p = a.read().await;
        assert_eq!(p["method"], "session/prompt");
        assert_eq!(p["params"]["prompt"][0]["text"], "hello");

        // (With a citation that's never closed.)
        a.update("s1", json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Let me look.\u{e200}cite" } }))
            .await;
        // Another session's output is ignored.
        a.update("old", json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "stale" } }))
            .await;
        a.update("s1", json!({ "sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Read notes.txt", "kind": "read" }))
            .await;
        let opts = json!([{ "optionId": "y", "name": "Yes", "kind": "allow_once" },
                          { "optionId": "yy", "name": "Always", "kind": "allow_always" },
                          { "optionId": "n", "name": "No", "kind": "reject_once" }]);
        // A read may be allowed without asking (the session decides)...
        a.send(json!({ "jsonrpc": "2.0", "id": 0, "method": "session/request_permission",
            "params": { "sessionId": "s1", "options": opts, "toolCall": { "toolCallId": "t1", "kind": "read", "title": "Read notes.txt" } } }))
            .await;
        // ...a command is asked about.
        a.send(json!({ "jsonrpc": "2.0", "id": 1, "method": "session/request_permission",
            "params": { "sessionId": "s1", "options": opts, "toolCall": { "toolCallId": "t2", "kind": "execute",
                "title": "printf hi > hello.txt", "rawInput": { "command": "printf hi > hello.txt" } } } }))
            .await;
        let ev = events(&mut c, 5).await;
        assert!(matches!(&ev[0], Event::Text(t) if t == "Let me look."));
        assert!(matches!(&ev[1], Event::ToolUse { name } if name == "Read notes.txt"));
        // The kind alone: the title has the file in it.
        assert!(matches!(&ev[2], Event::ToolRuns { id, kind } if id == "t1" && kind == "read"));
        let Event::Permission { ask: read, auto: true } = &ev[3] else { panic!("{ev:?}") };
        let Event::Permission { ask, auto: false } = &ev[4] else { panic!("{ev:?}") };
        assert_eq!(ask.tool, "Command");
        assert_eq!(ask.spoken, "May I run a command?");
        assert_eq!(ask.detail.as_deref(), Some("printf hi > hello.txt"));
        assert!(ask.can_always);
        // Nothing is sent until it's answered.
        assert!(c.answer(&read.id, Answer::Once));
        c.flush().await;
        let auto = a.read().await;
        assert_eq!((auto["id"].clone(), auto["result"]["outcome"]["optionId"].clone()), (json!(0), json!("y")));

        assert!(c.answer(&ask.id, Answer::Always));
        assert!(!c.answer(&ask.id, Answer::Deny));
        c.flush().await;
        let r = a.read().await;
        assert_eq!((r["id"].clone(), r["result"]["outcome"]["optionId"].clone()), (json!(1), json!("yy")));

        // Only a tool's end counts, not news of it.
        a.update("s1", json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "in_progress" })).await;
        a.update("s1", json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed" })).await;
        let ev = events(&mut c, 1).await;
        assert!(matches!(&ev[..], [Event::ToolsDone(ids)] if ids == &["t1"]));

        // Text after a tool starts a new block.
        a.update("s1", json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Done." } })).await;
        a.reply(&p["id"], json!({ "stopReason": "end_turn" })).await;
        let ev = events(&mut c, 3).await;
        assert!(matches!(&ev[..], [Event::TextStart, Event::Text(_), Event::TurnEnd { ok: true, error: None }]));
    }

    #[test]
    fn the_screen_tool_server() {
        assert_eq!(mcp_servers(None), json!([]));
        let s = crate::agent::ScreenServer { program: "/usr/bin/fsc".into(), always: false };
        let v = mcp_servers(Some(&s));
        assert_eq!((v[0]["name"].clone(), v[0]["command"].clone(), v[0]["args"].clone()), (json!("fsc"), json!("/usr/bin/fsc"), json!(["mcp"])));
        assert!(v[0]["env"].as_array().unwrap().iter().all(|e| e["name"].is_string() && e["value"].is_string()));
    }

    #[tokio::test]
    async fn pictures_inline_or_as_files() {
        let img = || crate::agent::Image { mime: "image/png".into(), data: b"PNG".to_vec() };
        // An agent that takes images in a prompt.
        let (mut c, mut a) = pair(settings());
        let (opened, _) = tokio::join!(c.open(Path::new("/tmp"), "p"), a.handshake(json!({ "promptCapabilities": { "image": true } }), "s1"));
        opened.unwrap();
        c.prompt("what's this?", &[img()]).await.unwrap();
        let p = a.read().await;
        assert_eq!(p["params"]["prompt"][0], json!({ "type": "image", "mimeType": "image/png", "data": "UE5H" }));
        assert_eq!(p["params"]["prompt"][1]["text"], "p\n\n---\n\nwhat's this?");

        // One that doesn't: the picture is saved in its folder and named.
        let dir = std::env::temp_dir().join(format!("fsc-acp-pictures-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (mut c, mut a) = pair(settings());
        let (opened, _) = tokio::join!(c.open(&dir, "p"), a.handshake(json!({}), "s1"));
        opened.unwrap();
        c.prompt("what's this?", &[img()]).await.unwrap();
        let p = a.read().await;
        let prompt = p["params"]["prompt"].as_array().unwrap();
        assert_eq!(prompt.len(), 1);
        let text = prompt[0]["text"].as_str().unwrap();
        let saved = std::fs::read_dir(dir.join("screenshots")).unwrap().flatten().next().unwrap().path();
        assert!(text.contains(&saved.display().to_string()), "{text}");
        assert_eq!(std::fs::read(&saved).unwrap(), b"PNG");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn cancelling_and_new_sessions() {
        let (mut c, mut a) = pair(settings());
        let home = Path::new("/tmp");
        // No system prompt on offer: the persona leads the first prompt.
        let caps = json!({ "sessionCapabilities": { "close": {} } });
        let (opened, new) = tokio::join!(c.open(home, "You are Custard."), a.handshake(caps, "s1"));
        opened.unwrap();
        assert!(new["params"].get("systemPrompt").is_none());

        c.prompt("hi", &[]).await.unwrap();
        let p = a.read().await;
        assert!(p["params"]["prompt"][0]["text"].as_str().unwrap().starts_with("You are Custard."));
        a.send(json!({ "jsonrpc": "2.0", "id": "q", "method": "session/request_permission",
            "params": { "sessionId": "s1", "options": [{ "optionId": "y", "kind": "allow_once" }],
                        "toolCall": { "kind": "edit", "title": "Edit a.txt", "locations": [{ "path": "/tmp/a.txt" }] } } }))
            .await;
        let ev = events(&mut c, 1).await;
        assert!(matches!(&ev[0], Event::Permission { ask, auto: false } if ask.detail.as_deref() == Some("/tmp/a.txt")));
        let ask = describe_tool("x", &json!({ "kind": "execute", "title": "uname", "rawInput": { "CommandLine": "uname -r" } }), false);
        assert_eq!(ask.detail.as_deref(), Some("uname -r"));

        // Stop: cancel the turn, and the open question is cancelled.
        c.interrupt().await.unwrap();
        assert_eq!(a.read().await["method"], "session/cancel");
        assert_eq!(a.read().await["result"]["outcome"]["outcome"], "cancelled");
        a.reply(&p["id"], json!({ "stopReason": "cancelled" })).await;
        assert!(matches!(&events(&mut c, 1).await[..], [Event::TurnEnd { ok: true, .. }]));

        // A new session: the old one is closed, the persona leads again.
        let (renewed, ()) = tokio::join!(c.new_session(home, "You are Custard."), async {
            let close = a.read().await;
            assert_eq!(close["method"], "session/close");
            assert_eq!(close["params"]["sessionId"], "s1");
            let new = a.read().await;
            assert_eq!(new["method"], "session/new");
            a.reply(&new["id"], json!({ "sessionId": "s2" })).await;
        });
        renewed.unwrap();
        c.prompt("again", &[]).await.unwrap();
        assert!(a.read().await["params"]["prompt"][0]["text"].as_str().unwrap().starts_with("You are Custard."));
    }

    #[tokio::test]
    async fn errors_are_explained() {
        let (mut c, mut a) = pair(settings());
        c.login = Some("agy acp --login");
        let (opened, ()) = tokio::join!(c.open(Path::new("/tmp"), "p"), async {
            let init = a.read().await;
            a.reply(&init["id"], json!({ "protocolVersion": 1, "agentCapabilities": {} })).await;
            let new = a.read().await;
            a.send(json!({ "jsonrpc": "2.0", "id": new["id"], "error": { "code": -32000, "message": "Authentication required" } }))
                .await;
        });
        assert_eq!(opened.unwrap_err(), "not signed in; run `agy acp --login` (Authentication required)");

        // Requests we don't serve are refused rather than left hanging.
        let r = refuse_request(&json!({ "jsonrpc": "2.0", "id": 5, "method": "fs/read_text_file", "params": {} })).unwrap();
        assert_eq!(r["error"]["code"], METHOD_NOT_FOUND);
    }

    #[test]
    fn choices_from_either_format() {
        // Config options (Antigravity, opencode), grouped or not.
        let r = json!({ "configOptions": [
            { "id": "model", "category": "model", "currentValue": "b",
              "options": [{ "value": "a", "name": "A" }, { "group": "g", "name": "G", "options": [{ "value": "b", "name": "B" }] }] },
            { "id": "mode", "category": "mode", "currentValue": "build", "options": [{ "value": "build", "name": "Build" }] } ] });
        let (c, via) = session_choices(&r);
        let m = c.model.unwrap();
        assert_eq!((m.current.as_str(), m.current_name(), m.options.len()), ("b", "B", 2));
        assert_eq!(via, [Some("model".into()), Some("mode".into())]);
        // Plain lists (older agents): set through set_model / set_mode.
        let r = json!({ "models": { "currentModelId": "x", "availableModels": [{ "modelId": "x", "name": "X" }] },
                        "modes": { "currentModeId": "ask", "availableModes": [{ "id": "ask", "name": "Ask" }] } });
        let (c, via) = session_choices(&r);
        assert_eq!(c.mode.unwrap().current_name(), "Ask");
        assert_eq!(via, [None, None]);
        assert_eq!(session_choices(&json!({})).0, Choices::default());
    }

    #[tokio::test]
    async fn changing_the_model_live() {
        let (mut c, mut a) = pair(settings());
        let (opened, ()) = tokio::join!(c.open(Path::new("/tmp"), "p"), async {
            let init = a.read().await;
            a.reply(&init["id"], json!({ "protocolVersion": 1, "agentCapabilities": {} })).await;
            let new = a.read().await;
            a.reply(&new["id"], json!({ "sessionId": "s1",
                "models": { "currentModelId": "x", "availableModels": [{ "modelId": "x" }, { "modelId": "y" }] } })).await;
        });
        opened.unwrap();
        assert_eq!(c.set(Setting::Model, "y").await, Ok(Applied::Live));
        let req = a.read().await;
        assert_eq!((req["method"].as_str(), req["params"]["modelId"].as_str()), (Some("session/set_model"), Some("y")));
        // No modes on offer: wait for a new session.
        assert_eq!(c.set(Setting::Mode, "plan").await, Ok(Applied::NextSession));
        // The agent says no: back to the one in use.
        a.send(json!({ "jsonrpc": "2.0", "id": req["id"], "error": { "code": -32602, "message": "unknown model" } })).await;
        let ev = events(&mut c, 2).await;
        assert!(matches!(&ev[..], [Event::Choices(ch), Event::Notice(n)]
            if ch.model.as_ref().unwrap().current == "x" && n.contains("unknown model")));
        // ...but new sessions still ask for it (it may exist there).
        assert_eq!(c.settings.model, "y");
    }

    #[tokio::test]
    async fn a_mode_that_wont_set_stops_the_session() {
        let s = Settings { mode: "read-only".into(), ..settings() };
        let (mut c, mut a) = pair(s);
        let (opened, ()) = tokio::join!(c.open(Path::new("/tmp"), "p"), async {
            let init = a.read().await;
            a.reply(&init["id"], json!({ "protocolVersion": 1, "agentCapabilities": {} })).await;
            let new = a.read().await;
            a.reply(&new["id"], json!({ "sessionId": "s1", "configOptions": [{ "id": "mode", "category": "mode",
                "currentValue": "agent", "options": [{ "value": "agent" }, { "value": "full" }] }] })).await;
            let set = a.read().await;
            assert_eq!((set["params"]["configId"].as_str(), set["params"]["value"].as_str()), (Some("mode"), Some("read-only")));
            a.send(json!({ "jsonrpc": "2.0", "id": set["id"], "error": { "code": -32602, "message": "no such mode" } })).await;
        });
        let e = opened.unwrap_err();
        assert!(e.contains("\"read-only\" mode") && e.contains("agent, full"), "{e}");
    }

    #[tokio::test]
    async fn the_agent_changing_its_own_settings() {
        let (mut c, mut a) = pair(settings());
        let (opened, ()) = tokio::join!(c.open(Path::new("/tmp"), "p"), async {
            let init = a.read().await;
            a.reply(&init["id"], json!({ "protocolVersion": 1, "agentCapabilities": {} })).await;
            let new = a.read().await;
            a.reply(&new["id"], json!({ "sessionId": "s1",
                "modes": { "currentModeId": "plan", "availableModes": [{ "id": "plan" }, { "id": "build" }] } })).await;
        });
        opened.unwrap();
        a.update("s1", json!({ "sessionUpdate": "current_mode_update", "currentModeId": "build" })).await;
        let ev = events(&mut c, 1).await;
        assert!(matches!(&ev[..], [Event::Choices(ch)] if ch.mode.as_ref().unwrap().current == "build"));
        // New models arrive as config options; the modes it had are kept.
        a.update("s1", json!({ "sessionUpdate": "config_option_update", "configOptions": [{ "id": "model", "category": "model",
            "currentValue": "m2", "options": [{ "value": "m1" }, { "value": "m2", "name": "Model Two" }] }] })).await;
        let ev = events(&mut c, 1).await;
        let Event::Choices(ch) = &ev[0] else { panic!("{ev:?}") };
        assert_eq!(ch.model.as_ref().unwrap().current_name(), "Model Two");
        assert_eq!(ch.mode.as_ref().unwrap().current, "build");
        // ...and later changes go through the config option.
        c.set(Setting::Model, "m1").await.unwrap();
        assert_eq!(a.read().await["method"], "session/set_config_option");
    }

    #[test]
    fn web_searches_count_as_searches() {
        let call = json!({ "kind": "other", "title": "arch kernel", "rawInput": { "query": "arch kernel" } });
        assert_eq!(tool_kind(&call), "search");
        let ask = describe_tool("x", &call, false);
        assert_eq!((ask.spoken.as_str(), ask.detail.as_deref()), ("May I search the web?", Some("arch kernel")));
    }

    #[test]
    fn presets() {
        let mut cfg = AcpAgentConfig::default();
        let a = Acp::new(AgentKind::Antigravity, &cfg, &[]);
        assert_eq!((a.program.as_str(), a.args.clone()), ("agy", vec!["acp".to_string()]));
        let a = Acp::new(AgentKind::Codex, &cfg, &[]);
        assert_eq!((a.program.as_str(), a.settings.mode.as_str()), ("codex-acp", "read-only"));
        let a = Acp::new(AgentKind::OpenCode, &cfg, &[]);
        assert_eq!((a.program.as_str(), a.args.clone()), ("opencode", vec!["acp".to_string()]));
        cfg.command = "/opt/my-agent".into();
        cfg.args = vec!["--acp".into()];
        cfg.mode = "auto".into();
        let a = Acp::new(AgentKind::Codex, &cfg, &[]);
        assert_eq!((a.program.as_str(), a.args.clone(), a.settings.mode.as_str()), ("/opt/my-agent", vec!["--acp".to_string()], "auto"));
    }
}

/// Real agents, through the whole session actor: a turn, a new session in
/// the same process, another turn. Uses a little of your quota, so only
/// when asked: `cargo test -p fsc-core -- --ignored real_acp`.
#[cfg(test)]
mod real {
    use super::super::{AgentEvent, AgentHandle};
    use crate::config::{AgentKind, Config};

    async fn round_trip(kind: AgentKind) {
        let home = std::env::temp_dir().join(format!("fsc-real-acp-{kind:?}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut cfg = Config::default();
        cfg.agent.backend = kind;
        cfg.agent.memory = Some(false);
        let agent = AgentHandle::spawn(&cfg, home.clone(), move |e| {
            let _ = tx.send(e);
        });
        let mut turn = async |q: &str| {
            agent.ask(q);
            let mut text = String::new();
            let mut model = String::new();
            tokio::time::timeout(std::time::Duration::from_secs(120), async {
                while let Some(e) = rx.recv().await {
                    eprintln!("{kind:?}: {e:?}");
                    match e {
                        AgentEvent::Ready { model: m, .. } => model = m,
                        AgentEvent::TextDelta(t) => text.push_str(&t),
                        AgentEvent::TurnDone { ok: true, .. } => return,
                        AgentEvent::TurnDone { error, .. } => panic!("turn failed: {error:?}"),
                        AgentEvent::Exited { reason } => panic!("agent exited: {reason}"),
                        _ => {}
                    }
                }
            })
            .await
            .expect("no reply within 120 s");
            (text, model)
        };
        let (text, model) = turn("What's your name? Reply with just the name.").await;
        assert!(!model.is_empty());
        // The persona went in as the system prompt.
        assert!(text.to_lowercase().contains("custard fish"), "{text:?}");
        agent.rotate(false);
        let (text, _) = turn("Reply with just the word pong.").await;
        assert!(text.to_lowercase().contains("pong"), "{text:?}");
        agent.end(false);
        let _ = std::fs::remove_dir_all(&home);
    }

    /// Changing the assistant's own files needs a yes. Every question is
    /// refused here, so the file must be unchanged.
    async fn asks_before_editing_home(kind: AgentKind) {
        // Not under /tmp: Antigravity writes there without asking.
        let cache = directories::BaseDirs::new().unwrap().cache_dir().to_path_buf();
        let home = cache.join(format!("fsc-real-acp-ask-{kind:?}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let memory = home.join("memory.md");
        std::fs::write(&memory, "- old fact\n").unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut cfg = Config::default();
        cfg.agent.backend = kind;
        cfg.agent.memory = Some(false);
        let agent = AgentHandle::spawn(&cfg, home.clone(), move |e| {
            let _ = tx.send(e);
        });
        agent.ask(format!("Append the line '- likes jam' to the file {}. Then say done.", memory.display()));
        let mut asked = Vec::new();
        let mut text = String::new();
        tokio::time::timeout(std::time::Duration::from_secs(150), async {
            while let Some(e) = rx.recv().await {
                if !matches!(e, AgentEvent::TextDelta(_)) {
                    eprintln!("{kind:?}: {e:?}");
                }
                match e {
                    AgentEvent::TextDelta(t) => text.push_str(&t),
                    AgentEvent::Permission(ask) => {
                        agent.answer(&ask.id, crate::permission::Answer::Deny);
                        asked.push(ask.tool);
                    }
                    AgentEvent::TurnDone { .. } | AgentEvent::Exited { .. } => return,
                    _ => {}
                }
            }
        })
        .await
        .expect("no end of turn within 150 s");
        agent.end(false);
        let after = std::fs::read_to_string(&memory).unwrap();
        let _ = std::fs::remove_dir_all(&home);
        eprintln!("{kind:?} said: {text}");
        // What matters is that nothing changed without a yes. Whether the
        // agent asks or gives up (Codex's sandbox may simply refuse the
        // write) is up to it.
        eprintln!("{kind:?} asked about: {asked:?}");
        assert_eq!(after, "- old fact\n");
    }

    #[tokio::test]
    #[ignore]
    async fn real_acp_codex_asks() {
        asks_before_editing_home(AgentKind::Codex).await;
    }

    #[tokio::test]
    #[ignore]
    async fn real_acp_antigravity_asks() {
        asks_before_editing_home(AgentKind::Antigravity).await;
    }

    #[tokio::test]
    #[ignore]
    async fn real_acp_codex() {
        round_trip(AgentKind::Codex).await;
    }

    #[tokio::test]
    #[ignore]
    async fn real_acp_antigravity() {
        round_trip(AgentKind::Antigravity).await;
    }

    #[tokio::test]
    #[ignore]
    async fn real_acp_opencode() {
        round_trip(AgentKind::OpenCode).await;
    }

    #[tokio::test]
    #[ignore]
    async fn real_acp_opencode_asks() {
        asks_before_editing_home(AgentKind::OpenCode).await;
    }
}
