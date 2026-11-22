//! Minimal MCP server (stdio, newline-delimited JSON-RPC) exposing the companion's "eyes" to the
//! Claude CLI. The CLI starts this same binary with `--mcp` (see `brain.rs`), so Claude can call
//! `capture_screen` / `active_window_info` on its own when the user asks about their screen, and
//! `memory_search` / `memory_save` (memory.rs) to reach her long-term memory.
//! Runs before any Tauri setup and exits when stdin closes.

use crate::screen;
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::OnceLock;

/// The app's data folder (`--data-dir`), where her memory lives.
static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();

const DEFAULT_PROTOCOL: &str = "2025-06-18";

pub fn run() {
    // `--app-pid <pid>`: the companion app's own windows are excluded from "active window".
    let args: Vec<String> = std::env::args().collect();
    if let Some(pid) = args.iter().position(|a| a == "--app-pid").and_then(|i| args.get(i + 1)) {
        if let Ok(pid) = pid.parse() {
            screen::set_app_pid(pid);
        }
    }
    if let Some(id) = args.iter().position(|a| a == "--spotify-client").and_then(|i| args.get(i + 1)) {
        crate::spotify::set_client_id(id);
    }
    if let Some(dir) = args.iter().position(|a| a == "--data-dir").and_then(|i| args.get(i + 1)) {
        let _ = DATA_DIR.set(PathBuf::from(dir));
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
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or_default();
            let args = params.get("arguments").cloned().unwrap_or(Value::Null);
            Ok(call_tool(name, &args))
        }
        _ => Err((-32601, format!("method not found: {method}"))),
    }
}

fn tools() -> Vec<Value> {
    let mut tools = vec![
            json!({
                "name": "capture_screen",
                "description": "Take a screenshot of what the user is working on. Use it whenever \
                    the user asks about something on their screen. By default only their focused \
                    window (smaller, cheaper); use `scope: \"monitor\"` for the whole screen when \
                    the question is about something outside that window, or the window shot was \
                    not enough. The floating anime girl in a corner is you, the companion widget \
                    — ignore her.",
                "inputSchema": {
                    "type": "object",
                    "properties": { "scope": { "type": "string", "enum": ["window", "monitor"], "description": "window (default) or monitor" } },
                    "additionalProperties": false,
                },
            }),
            json!({
                "name": "active_window_info",
                "description": "Get the app name, window title, process id and bounds of the \
                    user's focused window. Cheaper than a screenshot when the title is enough.",
                "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            }),
    ];
    tools.extend(crate::system::tool_definitions());
    if crate::spotify::available() {
        tools.extend(crate::spotify::tool_definitions());
    }
    if DATA_DIR.get().is_some() {
        tools.extend(crate::memory::tool_definitions());
    }
    tools
}

fn call_tool(name: &str, args: &Value) -> Value {
    if let Some(result) = crate::system::call_tool(name, args).or_else(|| crate::spotify::call_tool(name, args)) {
        return match result {
            Ok(text) => json!({ "content": [{ "type": "text", "text": text }] }),
            Err(e) => tool_error(&e),
        };
    }
    if let Some(dir) = DATA_DIR.get() {
        if let Some(result) = crate::memory::call_tool(dir, name, args) {
            return match result {
                Ok(text) => json!({ "content": [{ "type": "text", "text": text }] }),
                Err(e) => tool_error(&e),
            };
        }
    }
    match name {
        "capture_screen" => {
            let whole = args.get("scope").and_then(Value::as_str) == Some("monitor");
            let shot = if whole { screen::capture_active_monitor() } else { screen::capture_active_window() };
            match shot {
                Ok(shot) => {
                    let window = screen::active_window()
                        .map(|w| format!(" Focused window: {} — \"{}\".", w.app, w.title))
                        .unwrap_or_default();
                    json!({ "content": [
                        { "type": "image", "data": shot.jpeg_b64, "mimeType": "image/jpeg" },
                        { "type": "text", "text": format!(
                            "Screenshot of {} ({}x{} after downscaling).{window}",
                            shot.monitor, shot.width, shot.height) },
                    ]})
                }
                Err(e) => tool_error(&e),
            }
        }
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
