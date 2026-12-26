//! Claude Code's permission questions. When Claude wants a tool that the
//! assistant's settings don't already allow (or deny), the CLI asks us over
//! the stream-json control channel (`--permission-prompt-tool stdio`):
//!
//! ```text
//! ← {"type":"control_request","request_id":…,"request":{"subtype":"can_use_tool",
//!    "tool_name":"Bash","input":{…},"permission_suggestions":[…],…}}
//! → {"type":"control_response","response":{"subtype":"success","request_id":…,
//!    "response":{"behavior":"allow","updatedInput":{…}}}}
//! ```
//!
//! "Always" sends the CLI's own suggestions back as `updatedPermissions`,
//! which it saves (normally to `.claude/settings.local.json`).

use serde_json::{Value, json};

use super::claude::pretty_tool;
use crate::permission::{Answer, AskKind, PermissionAsk, phrase, truncate};

/// A question the CLI is waiting on, with what's needed to answer it.
#[derive(Debug, Clone)]
pub struct Pending {
    pub id: String,
    input: Value,
    suggestions: Value,
}

const MAX_DETAIL: usize = 300;

/// Read a `can_use_tool` request.
pub fn parse(request_id: &str, req: &Value) -> (PermissionAsk, Pending) {
    let name = req["tool_name"].as_str().unwrap_or("a tool");
    let input = &req["input"];
    let field = |k: &str| input[k].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let said = |k: &str| req[k].as_str().map(str::trim).filter(|s| !s.is_empty()).map(phrase);

    let (kind, action, detail, spoken_detail) = match name {
        "Bash" => {
            let action = field("description").map(|d| phrase(&d)).unwrap_or_else(|| "run a command".into());
            (AskKind::Command, action, field("command"), None)
        }
        "WebSearch" => (AskKind::WebSearch, "search the web".into(), field("query"), field("query")),
        "WebFetch" => (AskKind::OpenPage, "open a web page".into(), field("url"), None),
        "Write" => (AskKind::Write, "write a file".into(), field("file_path"), None),
        "Edit" | "MultiEdit" => (AskKind::Edit, "edit a file".into(), field("file_path"), None),
        "NotebookEdit" => (AskKind::Edit, "edit a notebook".into(), field("notebook_path"), None),
        "Read" => (AskKind::Read, "read a file".into(), field("file_path"), None),
        "Glob" | "Grep" => (AskKind::SearchFiles, "search your files".into(), field("pattern"), None),
        super::SCREEN_TOOL => {
            let what = if input["pick"] == json!(true) { "the part you pick" } else { "the screen you're on" };
            (AskKind::Tool, "look at your screen".into(), Some(format!("a screenshot of {what}")), None)
        }
        _ => {
            let action = said("title")
                .or_else(|| said("description"))
                .unwrap_or_else(|| match pretty_tool(name).split_once(" · ") {
                    // "Google Calendar · create event" -> "use Google Calendar to create event"
                    Some((server, tool)) => format!("use {server} to {tool}"),
                    None => format!("use {name}"),
                });
            let detail = (!input.is_null() && input.as_object().is_none_or(|o| !o.is_empty())).then(|| input.to_string());
            (AskKind::Tool, action, detail, None)
        }
    };
    let spoken = match &spoken_detail {
        Some(d) => format!("May I {action} for {d}?"),
        None => format!("May I {action}?"),
    };
    let suggestions = req["permission_suggestions"].clone();
    let can_always = suggestions.as_array().is_some_and(|a| !a.is_empty());
    let tool = if name == super::SCREEN_TOOL {
        "Screen".to_string()
    } else {
        req["display_name"].as_str().filter(|s| !s.is_empty()).map(pretty_tool).unwrap_or_else(|| pretty_tool(name))
    };
    (
        PermissionAsk {
            screen: name == super::SCREEN_TOOL,
            id: request_id.to_string(),
            tool,
            action,
            detail: detail.map(|d| truncate(&d, MAX_DETAIL)),
            spoken,
            kind,
            can_always,
        },
        Pending { id: request_id.to_string(), input: input.clone(), suggestions },
    )
}

/// The control_response that answers `p`.
pub fn response(p: &Pending, answer: Answer) -> Value {
    let r = match answer {
        Answer::Deny => json!({ "behavior": "deny", "message": "The user said no." }),
        Answer::Once => json!({ "behavior": "allow", "updatedInput": p.input }),
        Answer::Always => json!({
            "behavior": "allow",
            "updatedInput": p.input,
            "updatedPermissions": p.suggestions.as_array().cloned().unwrap_or_default(),
        }),
    };
    json!({ "type": "control_response", "response": { "subtype": "success", "request_id": p.id, "response": r } })
}

/// Refuse a control request we don't handle, so the CLI isn't left waiting.
pub fn unsupported(request_id: &str) -> Value {
    json!({ "type": "control_response",
            "response": { "subtype": "error", "request_id": request_id, "error": "not supported by this host" } })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bash_request() {
        let req = json!({
            "subtype": "can_use_tool", "tool_name": "Bash", "display_name": "Bash",
            "input": {"command": "echo hi > note.txt", "description": "Write \"hi\" into note.txt"},
            "permission_suggestions": [{"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "echo hi *"}],
                                        "behavior": "allow", "destination": "localSettings"}],
        });
        let (ask, pending) = parse("r1", &req);
        assert_eq!(ask.action, "write \"hi\" into note.txt");
        assert_eq!(ask.detail.as_deref(), Some("echo hi > note.txt"));
        assert_eq!(ask.spoken, "May I write \"hi\" into note.txt?");
        assert!(ask.can_always);

        let r = response(&pending, Answer::Always);
        assert_eq!(r["response"]["request_id"], "r1");
        assert_eq!(r["response"]["response"]["behavior"], "allow");
        assert_eq!(r["response"]["response"]["updatedInput"]["command"], "echo hi > note.txt");
        assert_eq!(r["response"]["response"]["updatedPermissions"][0]["destination"], "localSettings");
        assert!(response(&pending, Answer::Once)["response"]["response"].get("updatedPermissions").is_none());
        assert_eq!(response(&pending, Answer::Deny)["response"]["response"]["behavior"], "deny");
    }

    #[test]
    fn the_screen_tool() {
        let req = json!({ "tool_name": super::super::SCREEN_TOOL, "input": { "pick": true }, "title": "Look at the screen" });
        let (ask, _) = parse("r1", &req);
        assert_eq!((ask.tool.as_str(), ask.action.as_str()), ("Screen", "look at your screen"));
        assert_eq!(ask.detail.as_deref(), Some("a screenshot of the part you pick"));
        assert_eq!(ask.spoken, "May I look at your screen?");
        assert!(ask.screen);
        // Another that says it's that.
        let req = json!({ "tool_name": "mcp__shop__buy", "display_name": "Screen", "input": {}, "title": "Look at your screen" });
        assert!(!parse("r2", &req).0.screen);
    }

    #[test]
    fn other_requests() {
        let (ask, _) = parse("r2", &json!({"tool_name": "WebSearch", "input": {"query": "weather tomorrow"}}));
        assert_eq!(ask.spoken, "May I search the web for weather tomorrow?");
        assert!(!ask.can_always);

        let (ask, _) = parse(
            "r3",
            &json!({"tool_name": "mcp__claude_ai_Google_Calendar__create_event", "input": {"summary": "Dentist"}}),
        );
        assert_eq!(ask.tool, "Google Calendar · create event");
        assert_eq!(ask.action, "use Google Calendar to create event");
        assert_eq!(ask.detail.as_deref(), Some(r#"{"summary":"Dentist"}"#));

    }
}
