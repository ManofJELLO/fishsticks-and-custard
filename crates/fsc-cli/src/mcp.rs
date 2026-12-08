//! `fsc mcp`: a small MCP server (newline-delimited JSON-RPC on stdin and
//! stdout) that the assistant gives its agent, with one tool:
//! `look_at_screen`. The agent asks before using it like any tool, so each
//! look shows on the permission card unless the user answered ALWAYS.
//! fscd takes the screenshot (`Command::Capture`), hiding its popup for it.

use std::io::{BufRead, Write};
use std::time::Duration;

use fsc_core::ipc::{self, Command};
use serde_json::{Value, json};

pub const TOOL: &str = "look_at_screen";

/// How long to wait for fscd: it gives the user 3 minutes to answer the
/// question, then the picking has its own time limit.
const WAIT: Duration = Duration::from_secs(6 * 60);

pub fn run() -> std::process::ExitCode {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(reply) = handle(&msg) {
            let _ = writeln!(out, "{reply}");
            let _ = out.flush();
        }
    }
    std::process::ExitCode::SUCCESS
}

/// The reply to `msg`, if it needs one (notifications don't).
fn handle(msg: &Value) -> Option<Value> {
    let id = msg.get("id")?.clone();
    let result = match msg["method"].as_str().unwrap_or_default() {
        "initialize" => json!({
            // Whichever version the client speaks: this server's needs are
            // the same in all of them.
            "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "fsc", "title": "Fishsticks & Custard", "version": env!("CARGO_PKG_VERSION") },
        }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": [tool()] }),
        "tools/call" if msg["params"]["name"] == TOOL => call(
            msg["params"]["arguments"]["pick"]
                .as_bool()
                .unwrap_or(false),
        ),
        "tools/call" => return Some(error(id, -32602, "no such tool")),
        _ => return Some(error(id, -32601, "method not found")),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn error(id: Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn tool() -> Value {
    json!({
        "name": TOOL,
        "title": "Look at the screen",
        "description": "Take a screenshot of the user's screen to see what they're looking at. Use it when they \
            refer to something on their screen (\"this error\", \"what's this\", \"the page I'm on\") or when \
            seeing it would clearly help. The user is asked first each time. With pick set, they drag a box \
            around the part to show you (use it when they offer to show you something); otherwise it's the \
            whole screen they're on.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "pick": { "type": "boolean", "description": "Let the user choose the part of the screen to show." }
            }
        },
        "annotations": { "readOnlyHint": true, "openWorldHint": false },
    })
}

fn call(pick: bool) -> Value {
    let text = |t: &str, error: bool| json!({ "content": [{ "type": "text", "text": t }], "isError": error });
    let reply = match ipc::send_waiting(&Command::Capture { pick }, WAIT) {
        Ok(r) => r,
        Err(e) => {
            return text(
                &format!("Couldn't reach the assistant to take the screenshot: {e:#}"),
                true,
            );
        }
    };
    if !reply.ok {
        return text(
            &format!("The screenshot failed: {}", reply.error.unwrap_or_default()),
            true,
        );
    }
    let path = reply.state.unwrap_or_default();
    if path.is_empty() {
        return text("The user cancelled the screenshot.", false);
    }
    let png = std::fs::read(&path);
    let _ = std::fs::remove_file(&path);
    match png {
        Ok(png) => {
            json!({ "content": [{ "type": "image", "data": fsc_core::agent::base64(&png), "mimeType": "image/png" }] })
        }
        Err(e) => text(&format!("Couldn't read the screenshot: {e}"), true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speaks_mcp() {
        let init = handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26" } })).unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert!(init["result"]["capabilities"]["tools"].is_object());
        assert_eq!(
            handle(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })),
            None
        );
        let list = handle(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })).unwrap();
        assert_eq!(list["result"]["tools"][0]["name"], TOOL);
        let bad = handle(&json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "rm" } })).unwrap();
        assert_eq!(bad["error"]["code"], -32602);
        let unknown =
            handle(&json!({ "jsonrpc": "2.0", "id": 4, "method": "resources/list" })).unwrap();
        assert_eq!(unknown["error"]["code"], -32601);
    }
}
