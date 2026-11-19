//! Is the Claude CLI (her brain) installed and signed in? For the first-run screen and Settings,
//! with one-click helpers that open a terminal for installing or signing in.

use crate::brain::{extended_path, resolve_claude};
use crate::config::ConfigState;
use serde::Serialize;
use serde_json::Value;
use std::process::Command;
use tauri::{AppHandle, Manager};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeStatus {
    installed: bool,
    path: Option<String>,
    version: Option<String>,
    logged_in: bool,
}

#[cfg(windows)]
fn hidden(cmd: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000) // CREATE_NO_WINDOW
}
#[cfg(not(windows))]
fn hidden(cmd: &mut Command) -> &mut Command {
    cmd
}

impl ClaudeStatus {
    /// Installed and signed in: she can think.
    pub fn ready(&self) -> bool {
        self.installed && self.logged_in
    }
}

#[tauri::command]
pub async fn claude_check(app: AppHandle) -> ClaudeStatus {
    status(&app)
}

/// The check itself (blocking: runs the CLI twice).
pub fn status(app: &AppHandle) -> ClaudeStatus {
    let cfg = app.state::<ConfigState>().snapshot().brain;
    let Ok(home) = app.path().home_dir() else {
        return ClaudeStatus { installed: false, path: None, version: None, logged_in: false };
    };
    let Some(exe) = resolve_claude(&cfg, &home) else {
        return ClaudeStatus { installed: false, path: None, version: None, logged_in: false };
    };
    let run = |args: &[&str]| {
        hidden(Command::new(&exe).args(args).env("PATH", extended_path(&home, &exe)).env_remove("CLAUDECODE"))
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let version = run(&["--version"]);
    // Only the sign-in flag is read; no account details leave the CLI.
    let logged_in = run(&["auth", "status", "--json"])
        .and_then(|out| serde_json::from_str::<Value>(&out).ok())
        .and_then(|v| v["loggedIn"].as_bool())
        .unwrap_or(false);
    ClaudeStatus { installed: true, path: Some(exe.display().to_string()), version, logged_in }
}

/// Open a terminal that signs in (`claude auth login`).
#[tauri::command]
pub fn claude_login(app: AppHandle) -> Result<(), String> {
    let cfg = app.state::<ConfigState>().snapshot().brain;
    let home = app.path().home_dir().map_err(|e| e.to_string())?;
    let exe = resolve_claude(&cfg, &home).ok_or("Claude Code is not installed yet.")?;
    open_terminal(&format!("& '{}' auth login", exe.display()))
}

/// Open PowerShell running the official Claude Code installer.
#[tauri::command]
pub fn claude_install() -> Result<(), String> {
    open_terminal("irm https://claude.ai/install.ps1 | iex")
}

fn open_terminal(script: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        Command::new("cmd")
            .args(["/c", "start", "Claude", "powershell", "-NoExit", "-Command", script])
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    {
        let _ = script;
        Err("Open a terminal and run the command shown.".into())
    }
}
