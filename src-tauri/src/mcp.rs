//! Minimal MCP server (stdio, newline-delimited JSON-RPC) exposing the companion's "eyes" to the
//! Claude CLI. The CLI starts this same binary with `--mcp` (see `brain.rs`), so Claude can call
//! `capture_screen` / `active_window_info` on its own when the user asks about their screen.
//! Runs before any Tauri setup and exits when stdin closes.

use crate::screen;
use serde_json::{json, Value};
use std::io::{BufRead, Write};

const DEFAULT_PROTOCOL: &str = "2025-06-18";

pub fn run() {
    // `--app-pid <pid>`: the companion app's own windows are excluded from "active window".
    let args: Vec<String> = std::env::args().collect();
    if let Some(pid) = args.iter().position(|a| a == "--app-pid").and_then(|i| args.get(i + 1)) {
        if let Ok(pid) = pid.parse() {
            screen::set_app_pid(pid);
        }
    }
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(id) = msg.get("id").cloned() else { continue }; // notifications need no reply
        let method = msg.get("method").and_then(Value::as_str).unwrap_or_default();
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let reply = match handle(method, &params) {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, message)) => {
                json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
            }
        };
        if writeln!(stdout, "{reply}").and_then(|_| stdout.flush()).is_err() {
            break;
        }
    }
}

fn handle(method: &str, params: &Value) -> Result<Value, (i64, String)> {
    match method {
        "initialize" => Ok(json!({
            "protocolVersion": params.get("protocolVersion").and_then(Value::as_str).unwrap_or(DEFAULT_PROTOCOL),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "live2companion", "version": env!("CARGO_PKG_VERSION") },
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": [
            {
                "name": "capture_screen",
                "description": "Take a screenshot of the monitor the user is currently working on \
                    (the one with the focused window). Use it whenever the user asks about \
                    something on their screen. The floating anime girl in a corner is you, the \
                    companion widget — ignore her.",
                "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            },
            {
                "name": "active_window_info",
                "description": "Get the app name, window title, process id and bounds of the \
                    user's focused window. Cheaper than a screenshot when the title is enough.",
                "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            },
        ]})),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or_default();
            Ok(call_tool(name))
        }
        _ => Err((-32601, format!("method not found: {method}"))),
    }
}

fn call_tool(name: &str) -> Value {
    match name {
        "capture_screen" => match screen::capture_active_monitor() {
            Ok(shot) => {
                let window = screen::active_window()
                    .map(|w| format!(" Focused window: {} — \"{}\".", w.app, w.title))
                    .unwrap_or_default();
                json!({ "content": [
                    { "type": "image", "data": shot.jpeg_b64, "mimeType": "image/jpeg" },
                    { "type": "text", "text": format!(
                        "Screenshot of monitor \"{}\" ({}x{} after downscaling).{window}",
                        shot.monitor, shot.width, shot.height) },
                ]})
            }
            Err(e) => tool_error(&e),
        },
        "active_window_info" => match screen::active_window() {
            Some(w) => json!({ "content": [
                { "type": "text", "text": serde_json::to_string_pretty(&w).unwrap_or_default() }
            ]}),
            None => tool_error("No focused window is visible to the companion."),
        },
        other => tool_error(&format!("unknown tool: {other}")),
    }
}

fn tool_error(message: &str) -> Value {
    json!({ "isError": true, "content": [{ "type": "text", "text": message }] })
}
