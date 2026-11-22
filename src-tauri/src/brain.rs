//! The companion's brain: the user's locally logged-in `claude` CLI, run as a persistent child
//! process in stream-json mode.
//!
//! - Started lazily on the first message, stopped after `idleTimeoutMins`, on hibernation, and
//!   when the mode/permissions change. The conversation continues via `--resume <session_id>`.
//! - Streamed text is parsed with [`protocol::Parser`] into moods, spoken lines (EN subtitle +
//!   JP voice) and markdown detail, then broadcast to the widget, palette and detail windows as events:
//!   `brain:entry`, `brain:say`, `brain:mood`, `brain:motion`, `brain:status`,
//!   `brain:attachment`, `brain:reset`.

use crate::config::{BrainCfg, BrainMode, ConfigState, Language, PermissionProfile};
use crate::hibernate::Service;
use crate::protocol::{Parser, Piece};
use crate::{screen, window};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

const PERSONA: &str = include_str!("../resources/persona.md");
const MAX_ENTRIES: usize = 200;
const MCP_TOOLS: &[&str] = &[
    "mcp__companion__capture_screen",
    "mcp__companion__active_window_info",
    "mcp__companion__memory_search",
    "mcp__companion__memory_save",
    "mcp__companion__volume",
    "mcp__companion__media",
    "mcp__companion__spotify",
];

/// Built-in tools available in the Safe profile (`--restricted` removes the rest).
#[cfg(not(windows))]
const SAFE_TOOLS: &[&str] = &["Read", "Glob", "Grep", "WebSearch", "WebFetch", "Bash"];
#[cfg(windows)]
const SAFE_TOOLS: &[&str] = &["Read", "Glob", "Grep", "WebSearch", "WebFetch", "Bash", "PowerShell"];

/// Built-in tools in the Assistant and Full profiles (`--tools`). Every other built-in tool
/// (agents, todo lists, notebooks, …) would only add its definition to every request: about
/// 15k of the 21k tokens a "hi" cost before this list.
#[cfg(not(windows))]
const ASSISTANT_TOOLS: &[&str] = &["Read", "Glob", "Grep", "WebSearch", "WebFetch", "Edit", "Write", "Bash"];
#[cfg(windows)]
const ASSISTANT_TOOLS: &[&str] = &["Read", "Glob", "Grep", "WebSearch", "WebFetch", "Edit", "Write", "Bash", "PowerShell"];

/// Assistant profile: everything is allowed except what [`ASSISTANT_DENIED`] lists.
const ASSISTANT_ALLOWED: &[&str] = &[
    "Read", "Glob", "Grep", "WebSearch", "WebFetch", "Edit", "Write", "Bash", "PowerShell",
];

/// Assistant profile: deleting files and dangerous system changes. Deny rules win over allow
/// rules and Claude Code checks each part of a compound command (`a && b`, pipes) against them.
/// A guardrail against mistakes, not a sandbox: the persona also tells her never to do these.
pub const ASSISTANT_DENIED: &[&str] = &[
    // Deleting / wiping files.
    "Bash(rm:*)", "Bash(rmdir:*)", "Bash(del:*)", "Bash(erase:*)", "Bash(rd:*)", "Bash(unlink:*)",
    "Bash(shred:*)", "Bash(srm:*)", "Bash(trash:*)", "Bash(git clean:*)", "Bash(git reset --hard:*)",
    "Bash(git push --force:*)", "Bash(git push -f:*)", "Bash(cipher:*)",
    "PowerShell(Remove-Item:*)", "PowerShell(rm:*)", "PowerShell(del:*)", "PowerShell(erase:*)",
    "PowerShell(rd:*)", "PowerShell(rmdir:*)", "PowerShell(ri:*)", "PowerShell(Clear-Content:*)",
    "PowerShell(clc:*)", "PowerShell(Clear-Item:*)", "PowerShell(cli:*)", "PowerShell(Clear-RecycleBin:*)",
    "PowerShell(Remove-ItemProperty:*)", "PowerShell(rp:*)", "PowerShell(cmd /c del:*)",
    "PowerShell(cmd /c rd:*)", "PowerShell(cmd /c rmdir:*)", "PowerShell(cmd.exe /c del:*)",
    "PowerShell(git clean:*)", "PowerShell(git reset --hard:*)", "PowerShell(git push --force:*)",
    "PowerShell(git push -f:*)",
    // Disks, boot, power, system security.
    "Bash(dd:*)", "Bash(mkfs:*)", "Bash(format:*)", "Bash(diskpart:*)", "Bash(fdisk:*)",
    "Bash(diskutil:*)", "Bash(bcdedit:*)", "Bash(shutdown:*)", "Bash(reboot:*)", "Bash(poweroff:*)",
    "Bash(halt:*)", "Bash(sudo:*)", "Bash(su:*)", "Bash(chmod:*)", "Bash(chown:*)", "Bash(takeown:*)",
    "Bash(icacls:*)", "Bash(reg delete:*)", "Bash(reg add:*)", "Bash(vssadmin:*)", "Bash(net user:*)",
    "Bash(sc delete:*)", "Bash(csrutil:*)",
    "PowerShell(Format-Volume:*)", "PowerShell(Clear-Disk:*)", "PowerShell(Initialize-Disk:*)",
    "PowerShell(Remove-Partition:*)", "PowerShell(diskpart:*)", "PowerShell(format:*)",
    "PowerShell(bcdedit:*)", "PowerShell(Stop-Computer:*)", "PowerShell(Restart-Computer:*)",
    "PowerShell(shutdown:*)", "PowerShell(Set-ExecutionPolicy:*)", "PowerShell(Remove-LocalUser:*)",
    "PowerShell(Remove-AppxPackage:*)", "PowerShell(Uninstall-Package:*)", "PowerShell(Remove-Service:*)",
    "PowerShell(Disable-ComputerRestore:*)", "PowerShell(vssadmin:*)", "PowerShell(reg delete:*)",
    "PowerShell(reg add:*)", "PowerShell(takeown:*)", "PowerShell(icacls:*)", "PowerShell(Set-Acl:*)",
    "PowerShell(net user:*)", "PowerShell(sc.exe delete:*)", "PowerShell(cipher:*)",
];

/// Pre-approved in the Safe profile. Anything else would prompt → denied (`--permission-prompts none`).
const SAFE_ALLOWED: &[&str] = &[
    "Read", "Glob", "Grep", "WebSearch", "WebFetch",
    // Read-only system inspection.
    "Bash(ls:*)", "Bash(pwd)", "Bash(whoami)", "Bash(date:*)", "Bash(uname:*)", "Bash(uptime:*)",
    "Bash(df:*)", "Bash(du:*)", "Bash(ps:*)", "Bash(which:*)", "Bash(file:*)", "Bash(wc:*)",
    "Bash(sw_vers:*)", "Bash(system_profiler:*)", "Bash(vm_stat:*)", "Bash(pmset:*)", "Bash(sysctl:*)",
    "Bash(tasklist:*)", "Bash(systeminfo:*)",
    "PowerShell(Get-Process:*)", "PowerShell(Get-PSDrive:*)", "PowerShell(Get-ChildItem:*)",
    "PowerShell(Get-CimInstance:*)", "PowerShell(Get-ComputerInfo:*)",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
}

#[derive(Debug, Clone, Serialize)]
pub struct Say {
    pub en: String,
    pub jp: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: u64,
    pub role: Role,
    /// User message text.
    pub text: String,
    /// Thumbnail (base64 JPEG) of a screenshot attached to a user message.
    pub image: Option<String>,
    pub mood: Option<String>,
    pub says: Vec<Say>,
    pub detail: String,
    pub tools: Vec<String>,
    pub denied: Vec<String>,
    pub done: bool,
    pub error: Option<String>,
}

impl Entry {
    fn new(id: u64, role: Role) -> Self {
        Self {
            id,
            role,
            text: String::new(),
            image: None,
            mood: None,
            says: Vec::new(),
            detail: String::new(),
            tools: Vec::new(),
            denied: Vec::new(),
            done: false,
            error: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// "offline" (no process) · "idle" · "thinking" · "tool"
    pub state: &'static str,
    pub label: Option<String>,
    pub mode: BrainMode,
    pub permissions: PermissionProfile,
    /// A spontaneous remark (idle chatter) is being written: no "Thinking" pill or motion.
    pub quiet: bool,
    /// Auto mode: the model the last message was routed to.
    pub route: Option<BrainMode>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    entries: Vec<Entry>,
    status: Status,
    attachment: Option<String>,
    /// `screenshot` (screen / snip) or `image` (pasted or picked by the user).
    attachment_kind: Option<&'static str>,
    approvals: Vec<Approval>,
}

/// Claude asks before using a tool the laptop access does not pre-approve. Shown as a card in
/// the widget and the conversation window; answered with `brain_approve`.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Approval {
    /// The CLI's control request id.
    pub id: String,
    pub tool: String,
    /// What Claude says it wants to do ("Create notes.txt in Documents").
    pub description: String,
    /// The exact command / path / URL.
    pub detail: String,
    /// The assistant entry it belongs to.
    pub entry_id: Option<u64>,
    #[serde(skip)]
    input: Value,
}

/// Unanswered requests are denied after this long.
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(120);

struct Attachment {
    jpeg_b64: String,
    thumb_b64: String,
    /// `screenshot` or `image` (only for the UI label).
    kind: &'static str,
}

/// What a pending attachment is, for the UI.
pub const ATTACH_SCREENSHOT: &str = "screenshot";
pub const ATTACH_IMAGE: &str = "image";

struct Proc {
    child: Child,
}

#[derive(Default)]
struct Inner {
    proc: Option<Proc>,
    /// Bumped on every spawn/kill so stale reader threads are ignored.
    generation: u64,
    busy: bool,
    state: &'static str,
    label: Option<String>,
    last_activity: Option<Instant>,
    /// The current turn is a hidden prompt (idle remark).
    quiet: bool,
    /// Auto mode: which model the running process is currently set to.
    routed: Option<BrainMode>,
    /// Permission requests waiting for the user.
    approvals: Vec<Approval>,
    entries: Vec<Entry>,
    next_id: u64,
    current: Option<u64>,
    parser: Parser,
    text_blocks: HashSet<u64>,
    tool_slots: HashMap<String, usize>,
    restart_after_turn: bool,
    attachment: Option<Attachment>,
    /// The current turn, for the usage meter.
    meter: Meter,
    /// The CLI reports cost as a running total per process (overall and per model): what had
    /// been reported before this turn.
    cost_seen: f64,
    model_cost_seen: HashMap<String, f64>,
    /// A resumed process starts its totals with the whole old session's cost, so the first
    /// result only sets the baseline (its own cost comes from the price table).
    cost_baseline: bool,
    /// Prompt size of the last turn (tokens): a big one starts a fresh session next time.
    last_prompt_tokens: u64,
    /// What the user said this turn (None for hidden prompts) and the job, for the archive.
    archive_user: Option<String>,
    archive_job: &'static str,
    /// Last time the user (not a hidden prompt) talked to her, and when the process started:
    /// idle chatter alone does not keep the Claude process alive.
    last_user_activity: Option<Instant>,
    spawned_at: Option<Instant>,
    /// The day (local midnight, ms) the user was told the daily budget is used up.
    budget_noticed: u64,
    /// This turn's answer may be saved for the same question later (answer cache key).
    answer_key: Option<String>,
}

/// Timing of the turn in progress (usage meter).
#[derive(Default)]
struct Meter {
    job: &'static str,
    started: Option<Instant>,
    started_ms: u64,
    first_token_ms: Option<u64>,
    first_line_ms: Option<u64>,
    /// The model this turn was sent to, as configured ("haiku", "opus", or a full id).
    model: String,
}

impl Meter {
    fn since_start(&self) -> Option<u64> {
        self.started.map(|t| t.elapsed().as_millis() as u64)
    }
}

pub struct Brain {
    inner: Mutex<Inner>,
    stdin: Mutex<Option<ChildStdin>>,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
}

impl Brain {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner { state: "offline", ..Default::default() }),
            stdin: Mutex::new(None),
            stderr_tail: Arc::new(Mutex::new(VecDeque::new())),
        }
    }

    // ---------------------------------------------------------------- public API (commands)

    pub fn snapshot(&self, app: &AppHandle) -> Snapshot {
        let inner = self.inner.lock().unwrap();
        Snapshot {
            entries: inner.entries.clone(),
            status: status(app, &inner),
            attachment: inner.attachment.as_ref().map(|a| a.thumb_b64.clone()),
            attachment_kind: inner.attachment.as_ref().map(|a| a.kind),
            approvals: inner.approvals.clone(),
        }
    }

    /// Answer a permission request (from the widget card or the conversation window).
    pub fn approve(&self, app: &AppHandle, id: &str, allow: bool) {
        let mut inner = self.inner.lock().unwrap();
        let reason = if allow { "" } else { "The user declined this. Do not retry it or try another way; ask what they would like instead." };
        self.answer_locked(app, &mut inner, id, allow, reason);
        let st = status(app, &inner);
        drop(inner);
        let _ = app.emit("brain:status", &st);
    }

    fn answer_locked(&self, app: &AppHandle, inner: &mut Inner, id: &str, allow: bool, reason: &str) {
        let Some(pos) = inner.approvals.iter().position(|a| a.id == id) else { return };
        let approval = inner.approvals.remove(pos);
        let response = if allow {
            json!({ "behavior": "allow", "updatedInput": approval.input })
        } else {
            json!({ "behavior": "deny", "message": reason })
        };
        let line = json!({ "type": "control_response",
                           "response": { "subtype": "success", "request_id": approval.id, "response": response } });
        if let Some(stdin) = self.stdin.lock().unwrap().as_mut() {
            let _ = writeln!(stdin, "{line}").and_then(|_| stdin.flush());
        }
        if inner.approvals.is_empty() && inner.busy {
            inner.state = "thinking";
            inner.label = None;
        }
        let _ = app.emit("brain:approval-done", json!({ "id": id, "allowed": allow }));
    }

    fn on_permission_request(&self, app: &AppHandle, inner: &mut Inner, msg: &Value) {
        let id = msg["request_id"].as_str().unwrap_or_default().to_string();
        let req = &msg["request"];
        let tool = req["display_name"].as_str().or(req["tool_name"].as_str()).unwrap_or("a tool").to_string();
        let input = req["input"].clone();
        let detail = ["command", "file_path", "path", "url", "pattern", "query"]
            .iter()
            .find_map(|k| input[*k].as_str().map(str::to_string))
            .unwrap_or_else(|| input.to_string());
        let detail: String = if detail.chars().count() > 400 { detail.chars().take(400).chain("…".chars()).collect() } else { detail };
        let description = req["description"]
            .as_str()
            .or(input["description"].as_str())
            .map(str::to_string)
            .unwrap_or_else(|| describe_tool(&tool, &input));
        let approval = Approval { id: id.clone(), tool, description, detail, entry_id: inner.current, input };
        inner.approvals.push(approval.clone());
        if inner.quiet {
            // Idle chatter never gets to use tools.
            self.answer_locked(app, inner, &id, false, "Not now: this was a spontaneous remark, no tools.");
            return;
        }
        inner.state = "tool";
        inner.label = Some("Waiting for your OK".into());
        let _ = app.emit("brain:approval", &approval);
        let _ = app.emit("brain:status", status(app, inner));

        let app = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(APPROVAL_TIMEOUT);
            let brain = app.state::<Brain>();
            let mut inner = brain.inner.lock().unwrap();
            if inner.approvals.iter().any(|a| a.id == id) {
                brain.answer_locked(&app, &mut inner, &id, false, "The user did not answer in time. Do not retry; say they can ask again.");
                let _ = app.emit("brain:status", status(&app, &inner));
            }
        });
    }

    pub fn send(&self, app: &AppHandle, text: String) -> Result<(), String> {
        // Fast path: "volume 30", "next", "pause"… run right here, no Claude (instant, no quota).
        let plain = self.inner.lock().unwrap().attachment.is_none();
        if let Some(cmd) = plain.then(|| crate::system::parse_command(&text)).flatten() {
            return self.local_reply(app, text, cmd);
        }
        // The same general question as before: her saved answer, no Claude. Asking it again
        // right after (not happy with it?) goes to Claude.
        let key = if plain { self.answer_key_for(app, &text) } else { None };
        if let (Some(key), Ok(data)) = (&key, app.path().app_data_dir()) {
            let repeat = self.last_user_text().is_some_and(|t| self.answer_key_for(app, &t).as_ref() == Some(key));
            let saved = (!repeat).then(|| {
                crate::memory::saved_answer(&data, key, crate::usage::now_ms(), crate::memory::ANSWER_MAX_AGE_MS)
            });
            if let Some(answer) = saved.flatten() {
                return self.replay_answer(app, text, answer);
            }
        }
        self.send_turn(app, text, false, "chat", None)
    }

    /// The answer-cache key of a question, when the cache is on and the question qualifies.
    fn answer_key_for(&self, app: &AppHandle, text: &str) -> Option<String> {
        let cfg = app.state::<ConfigState>().snapshot().brain;
        if !cfg.answer_cache {
            return None;
        }
        let lang = match cfg.language {
            Language::En => "en",
            Language::Id => "id",
            Language::Auto => crate::memory::detect_lang(text),
        };
        crate::memory::answer_key(text, lang)
    }

    /// Answer from the cache: shows up like any answer (and in her memory), costs nothing.
    fn replay_answer(&self, app: &AppHandle, text: String, answer: crate::memory::SavedAnswer) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap();
        if inner.busy {
            return Err("Huohuo is still answering…".into());
        }
        let mut user = Entry::new(next_id(&mut inner), Role::User);
        user.text = text.trim().to_string();
        user.done = true;
        push_entry(&mut inner, user.clone());
        let mut entry = Entry::new(next_id(&mut inner), Role::Assistant);
        entry.mood = answer.mood.clone();
        entry.says = answer.says.iter().map(|(en, jp)| Say { en: en.clone(), jp: jp.clone() }).collect();
        entry.detail = answer.detail.clone();
        entry.done = true;
        push_entry(&mut inner, entry.clone());
        inner.last_user_activity = Some(Instant::now());
        drop(inner);
        let _ = app.emit("brain:entry", &user);
        if let Some(mood) = &answer.mood {
            let _ = app.emit("brain:mood", json!({ "mood": mood }));
        }
        for say in &entry.says {
            let _ = app.emit("brain:say", say);
        }
        let _ = app.emit("brain:entry", &entry);
        eprintln!("[brain] answered from the cache");
        if let Ok(data) = app.path().app_data_dir() {
            let session = app.state::<ConfigState>().snapshot().brain.session_id.unwrap_or_default();
            let said = entry.says.iter().map(|s| s.en.trim()).collect::<Vec<_>>().join(" ");
            let answer_text = if entry.detail.trim().is_empty() { said } else { format!("{said}\n{}", entry.detail.trim()) };
            let now = crate::usage::now_ms();
            let messages = vec![
                crate::memory::Message { session: session.clone(), ts_ms: now, role: "user".into(), job: "cache".into(), text: user.text },
                crate::memory::Message { session, ts_ms: now, role: "huohuo".into(), job: "cache".into(), text: answer_text },
            ];
            std::thread::spawn(move || crate::memory::archive(&data, &messages));
        }
        Ok(())
    }

    /// What the user wrote last in this session (hidden prompts are not entries).
    pub fn last_user_text(&self) -> Option<String> {
        let inner = self.inner.lock().unwrap();
        inner.entries.iter().rev().find(|e| matches!(e.role, Role::User) && !e.text.trim().is_empty()).map(|e| e.text.clone())
    }

    /// The conversation language changed: the next message starts a fresh session (the rule
    /// is part of the system prompt, which a resumed session keeps). Memory carries over.
    pub(crate) fn start_fresh_session(&self, app: &AppHandle) {
        let session = app.state::<ConfigState>().snapshot().brain.session_id.filter(|s| !s.is_empty());
        if let (Some(session), Ok(data), Ok(home)) = (session, app.path().app_data_dir(), app.path().home_dir()) {
            let claude_home = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from).unwrap_or(home.join(".claude"));
            crate::memory::import_once(&data, &claude_home, &session);
        }
        app.state::<ConfigState>().update(|c| c.brain.session_id = None);
        self.restart_for_new_settings(app);
    }

    /// Answer a fast-path command locally: it shows up in the history like any answer.
    fn local_reply(&self, app: &AppHandle, text: String, cmd: crate::system::Command) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap();
        if inner.busy {
            return Err("Huohuo is still answering…".into());
        }
        let mut user = Entry::new(next_id(&mut inner), Role::User);
        user.text = text.trim().to_string();
        user.done = true;
        push_entry(&mut inner, user.clone());
        let answer = Entry::new(next_id(&mut inner), Role::Assistant);
        let answer_id = answer.id;
        push_entry(&mut inner, answer.clone());
        drop(inner);
        let _ = app.emit("brain:entry", &user);
        let _ = app.emit("brain:entry", &answer);

        // Her reply in the user's language (Auto: the language of this very command).
        let indonesian = match app.state::<ConfigState>().snapshot().brain.language {
            Language::Id => true,
            Language::En => false,
            Language::Auto => crate::memory::detect_lang(&text) == "id",
        };
        let app = app.clone();
        std::thread::spawn(move || {
            let (en, jp, mood) = crate::system::run_command(cmd, indonesian);
            let brain = app.state::<Brain>();
            let mut inner = brain.inner.lock().unwrap();
            let Some(entry) = inner.entries.iter_mut().rev().find(|e| e.id == answer_id) else { return };
            let say = Say { en, jp: Some(jp) };
            entry.mood = Some(mood.to_string());
            entry.says.push(say.clone());
            entry.done = true;
            let entry = entry.clone();
            drop(inner);
            let _ = app.emit("brain:mood", json!({ "mood": mood }));
            let _ = app.emit("brain:say", &say);
            let _ = app.emit("brain:entry", &entry);
        });
        Ok(())
    }

    /// A prompt the user does not see (idle chatter): only her answer shows up in the history,
    /// and a pending screenshot attachment stays for the user's next question.
    /// `job` names it in the usage meter ("greeting", "chatter").
    pub fn remark(&self, app: &AppHandle, prompt: String, job: &'static str) -> Result<(), String> {
        self.send_turn(app, prompt, true, job, None)
    }

    /// A hidden prompt with a screenshot (JPEG, base64) for her to react to.
    pub fn remark_with_image(&self, app: &AppHandle, prompt: String, job: &'static str, jpeg_b64: String) -> Result<(), String> {
        self.send_turn(app, prompt, true, job, Some(jpeg_b64))
    }

    /// (busy, time since the last turn ended or started; None = nothing yet this run).
    pub fn activity(&self) -> (bool, Option<std::time::Duration>) {
        let inner = self.inner.lock().unwrap();
        (inner.busy, inner.last_activity.map(|t| t.elapsed()))
    }

    fn send_turn(
        &self,
        app: &AppHandle,
        text: String,
        hidden: bool,
        job: &'static str,
        image: Option<String>,
    ) -> Result<(), String> {
        // Daily budget (soft cap): past it, her own remarks use ready-made lines (the caller
        // falls back on this error) and answers use the fast model.
        let cfg = app.state::<ConfigState>().snapshot().brain;
        let over_budget = cfg.daily_budget_usd > 0.0
            && app.state::<crate::usage::Usage>().spent_today(app) >= cfg.daily_budget_usd;
        if over_budget && hidden {
            return Err("Today's Claude budget is used up.".into());
        }
        let mut inner = self.inner.lock().unwrap();
        if inner.busy {
            return Err("Huohuo is still answering…".into());
        }
        if over_budget && inner.budget_noticed != crate::usage::local_midnight_ms() {
            inner.budget_noticed = crate::usage::local_midnight_ms();
            let text = format!(
                "Today's Claude budget (${:.2}) is used up: I'll answer with the fast model until tomorrow. (Settings → Claude)",
                cfg.daily_budget_usd
            );
            let _ = app.emit("brain:notice", json!({ "text": text }));
        }
        // A hidden prompt brings its own image (if any) and leaves the user's pending one alone.
        let attachment = if hidden {
            image.map(|jpeg_b64| Attachment { jpeg_b64, thumb_b64: String::new(), kind: ATTACH_SCREENSHOT })
        } else {
            inner.attachment.take()
        };
        let mut text = text.trim().to_string();
        if text.is_empty() {
            match &attachment {
                Some(a) if a.kind == ATTACH_IMAGE => text = "Take a look at this image.".into(),
                Some(_) => text = "Take a look at my screen.".into(),
                None => return Err("Type a message first.".into()),
            }
        }
        self.rotate_if_due(app, &mut inner);
        if inner.proc.is_none() {
            if let Err(e) = self.spawn(app, &mut inner) {
                if !hidden {
                    inner.attachment = attachment;
                }
                return Err(e);
            }
        }

        let user = (!hidden).then(|| {
            let mut user = Entry::new(next_id(&mut inner), Role::User);
            user.text = text.clone();
            user.image = attachment.as_ref().map(|a| a.thumb_b64.clone());
            user.done = true;
            push_entry(&mut inner, user.clone());
            user
        });
        let assistant_id = next_id(&mut inner);
        push_entry(&mut inner, Entry::new(assistant_id, Role::Assistant));
        inner.current = Some(assistant_id);
        inner.parser.reset();
        inner.text_blocks.clear();
        inner.tool_slots.clear();
        // Auto mode: switch the model inside the session when this message needs the other one
        // (no restart). Idle remarks always use the fast model, and so does everything once the
        // daily budget is used up (also in Deep mode; it switches back the next day).
        let mut route_lines = Vec::new();
        let want = if over_budget || (cfg.mode == BrainMode::Auto && hidden) {
            BrainMode::Fast
        } else if cfg.mode == BrainMode::Auto {
            crate::route::route(&text, attachment.is_some())
        } else {
            cfg.mode
        };
        {
            // A process started in Fast / Deep mode runs that model until switched.
            let current = inner.routed.unwrap_or(cfg.mode);
            if current != want {
                let (model, effort) = match want {
                    BrainMode::Deep => (&cfg.deep_model, &cfg.deep_effort),
                    _ => (&cfg.fast_model, &cfg.fast_effort),
                };
                route_lines.push(
                    json!({ "type": "control_request", "request_id": format!("route-{}", inner.next_id),
                            "request": { "subtype": "set_model", "model": model } })
                    .to_string(),
                );
                // Best effort: the CLI has no set_effort control; this flag setting is accepted.
                let effort = if effort.is_empty() { Value::Null } else { json!(effort) };
                route_lines.push(
                    json!({ "type": "control_request", "request_id": format!("effort-{}", inner.next_id),
                            "request": { "subtype": "apply_flag_settings", "settings": { "effortLevel": effort } } })
                    .to_string(),
                );
                inner.routed = Some(want);
            }
        }
        inner.busy = true;
        inner.quiet = hidden;
        // Only a plain question (no picture) may be saved for later.
        inner.answer_key = if hidden || attachment.is_some() { None } else { self.answer_key_for(app, &text) };
        inner.archive_user = (!hidden).then(|| text.clone());
        if !hidden {
            inner.last_user_activity = Some(Instant::now());
        }
        inner.archive_job = job;
        let model = match inner.routed.unwrap_or(cfg.mode) {
            BrainMode::Deep => cfg.deep_model.clone(),
            _ => cfg.fast_model.clone(),
        };
        inner.meter = Meter { job, model, started: Some(Instant::now()), started_ms: crate::usage::now_ms(), ..Default::default() };
        app.state::<crate::usage::Usage>().begin_turn(app, assistant_id);
        inner.state = "thinking";
        inner.label = None;
        inner.last_activity = Some(Instant::now());
        let assistant = inner.entries.last().cloned();
        let st = status(app, &inner);
        drop(inner);

        if let Some(user) = &user {
            let _ = app.emit("brain:entry", user);
            let _ = app.emit("brain:attachment", json!({ "thumb": null }));
        }
        let _ = app.emit("brain:entry", &assistant);
        let _ = app.emit("brain:status", &st);

        let content = match attachment {
            Some(a) => json!([
                { "type": "image", "source": { "type": "base64", "media_type": "image/jpeg", "data": a.jpeg_b64 } },
                { "type": "text", "text": text },
            ]),
            None => json!(text),
        };
        let mut lines = route_lines;
        lines.push(json!({ "type": "user", "message": { "role": "user", "content": content } }).to_string());
        let written = match self.stdin.lock().unwrap().as_mut() {
            Some(stdin) => lines
                .iter()
                .try_for_each(|line| writeln!(stdin, "{line}"))
                .and_then(|_| stdin.flush())
                .map_err(|e| e.to_string()),
            None => Err("Claude is not running".into()),
        };
        if let Err(e) = written {
            self.fail_turn(app, format!("Could not talk to Claude: {e}"));
        }
        Ok(())
    }

    /// Screenshot the active monitor (hiding the palette/detail windows meanwhile) for the next message.
    pub fn attach_screen(&self, app: &AppHandle) -> Result<String, String> {
        let shot = window::with_ui_hidden(app, screen::capture_active_monitor)?;
        let thumb = shot.thumb_b64.clone();
        self.set_attachment(app, shot.jpeg_b64, shot.thumb_b64, ATTACH_SCREENSHOT);
        Ok(thumb)
    }

    /// Attach an image to the next question: a snipped area (`ATTACH_SCREENSHOT`) or a picture
    /// the user pasted / picked (`ATTACH_IMAGE`).
    pub fn set_attachment(&self, app: &AppHandle, jpeg_b64: String, thumb_b64: String, kind: &'static str) {
        let thumb = thumb_b64.clone();
        self.inner.lock().unwrap().attachment = Some(Attachment { jpeg_b64, thumb_b64, kind });
        let _ = app.emit("brain:attachment", json!({ "thumb": thumb, "kind": kind }));
    }

    pub fn clear_attachment(&self, app: &AppHandle) {
        self.inner.lock().unwrap().attachment = None;
        let _ = app.emit("brain:attachment", json!({ "thumb": null }));
    }

    /// Stop the Claude process (the session is kept and resumes on the next message).
    pub fn stop(&self, app: &AppHandle) {
        let mut inner = self.inner.lock().unwrap();
        self.kill_locked(app, &mut inner, "Stopped.");
        let st = status(app, &inner);
        drop(inner);
        let _ = app.emit("brain:status", &st);
    }

    pub fn set_mode(&self, app: &AppHandle, mode: BrainMode) {
        app.state::<ConfigState>().update(|c| c.brain.mode = mode);
        self.restart_for_new_settings(app);
    }

    pub fn set_permissions(&self, app: &AppHandle, profile: PermissionProfile) {
        app.state::<ConfigState>().update(|c| c.brain.permissions = profile);
        self.restart_for_new_settings(app);
    }

    pub fn new_chat(&self, app: &AppHandle) {
        let mut inner = self.inner.lock().unwrap();
        self.kill_locked(app, &mut inner, "Stopped.");
        inner.entries.clear();
        inner.attachment = None;
        app.state::<ConfigState>().update(|c| c.brain.session_id = None);
        let st = status(app, &inner);
        drop(inner);
        let _ = app.emit("brain:reset", ());
        let _ = app.emit("brain:status", &st);
    }

    /// Called periodically: stop an idle process to free its memory.
    pub fn reap_idle(&self, app: &AppHandle) {
        let timeout = app.state::<ConfigState>().snapshot().brain.idle_timeout_mins;
        let mut inner = self.inner.lock().unwrap();
        // Since the user last talked to her (hidden remarks don't count), or since it started.
        let idle_for = inner.last_user_activity.max(inner.spawned_at).map(|t| t.elapsed()).unwrap_or_default();
        if timeout > 0 && inner.proc.is_some() && !inner.busy && idle_for > Duration::from_secs(timeout * 60) {
            self.kill_locked(app, &mut inner, "Stopped.");
            let st = status(app, &inner);
            drop(inner);
            let _ = app.emit("brain:status", &st);
        }
    }

    // ---------------------------------------------------------------- process management

    pub(crate) fn restart_for_new_settings(&self, app: &AppHandle) {
        let mut inner = self.inner.lock().unwrap();
        if inner.busy {
            inner.restart_after_turn = true;
        } else {
            self.kill_locked(app, &mut inner, "Stopped.");
        }
        let st = status(app, &inner);
        drop(inner);
        let _ = app.emit("brain:status", &st);
    }

    fn spawn(&self, app: &AppHandle, inner: &mut Inner) -> Result<(), String> {
        let cfg = app.state::<ConfigState>().snapshot().brain;
        let (mut cmd, exe) = claude_command(app)?;
        let (persona, mcp_config) = prepare_files(app)?;
        cmd.args(build_args(&cfg, &persona, &mcp_config));

        let mut child = cmd.spawn().map_err(|e| format!("Could not start {}: {e}", exe.display()))?;
        inner.generation += 1;
        let generation = inner.generation;
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");
        *self.stdin.lock().unwrap() = child.stdin.take();
        inner.proc = Some(Proc { child });
        inner.routed = (cfg.mode == BrainMode::Auto).then_some(BrainMode::Fast);
        inner.spawned_at = Some(Instant::now());
        inner.cost_seen = 0.0;
        inner.model_cost_seen.clear();
        inner.cost_baseline = false;
        self.stderr_tail.lock().unwrap().clear();
        eprintln!("[brain] started {} ({:?}, {:?})", exe.display(), cfg.mode, cfg.permissions);

        let reader_app = app.clone();
        std::thread::Builder::new()
            .name("claude-stdout".into())
            .spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    reader_app.state::<Brain>().handle_line(&reader_app, generation, &line);
                }
                reader_app.state::<Brain>().on_exit(&reader_app, generation);
            })
            .map_err(|e| e.to_string())?;
        let tail = self.stderr_tail.clone();
        std::thread::Builder::new()
            .name("claude-stderr".into())
            .spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    eprintln!("[claude] {line}");
                    let mut tail = tail.lock().unwrap();
                    tail.push_back(line);
                    if tail.len() > 20 {
                        tail.pop_front();
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn kill_locked(&self, app: &AppHandle, inner: &mut Inner, reason: &str) {
        inner.generation += 1;
        for approval in std::mem::take(&mut inner.approvals) {
            let _ = app.emit("brain:approval-done", json!({ "id": approval.id, "allowed": false }));
        }
        *self.stdin.lock().unwrap() = None;
        if let Some(mut proc) = inner.proc.take() {
            let _ = proc.child.kill();
            std::thread::spawn(move || {
                let _ = proc.child.wait();
            });
            eprintln!("[brain] stopped");
        }
        if inner.busy {
            self.finish_turn(app, inner, Some(reason.to_string()));
        }
        inner.restart_after_turn = false;
        inner.state = "offline";
        inner.label = None;
    }

    fn on_exit(&self, app: &AppHandle, generation: u64) {
        let mut inner = self.inner.lock().unwrap();
        if inner.generation != generation {
            return; // we killed it on purpose
        }
        let proc = inner.proc.take();
        *self.stdin.lock().unwrap() = None;
        let tail: Vec<String> = self.stderr_tail.lock().unwrap().iter().cloned().collect();
        let tail = tail.join("\n");
        if tail.contains("No conversation found") {
            // The saved session is gone (e.g. deleted); start fresh next time.
            app.state::<ConfigState>().update(|c| c.brain.session_id = None);
        }
        if inner.busy {
            let hint = if tail.contains("No conversation found") {
                "The previous conversation could not be resumed, so a new one will start. Please send that again.".to_string()
            } else if tail.is_empty() {
                "Claude stopped unexpectedly.".to_string()
            } else {
                format!("Claude stopped unexpectedly:\n{tail}")
            };
            self.finish_turn(app, &mut inner, Some(hint));
        }
        inner.state = "offline";
        inner.label = None;
        let st = status(app, &inner);
        drop(inner);
        if let Some(mut proc) = proc {
            let _ = proc.child.wait();
        }
        let _ = app.emit("brain:status", &st);
    }

    fn fail_turn(&self, app: &AppHandle, error: String) {
        let mut inner = self.inner.lock().unwrap();
        if inner.busy {
            self.finish_turn(app, &mut inner, Some(error));
        }
        let st = status(app, &inner);
        drop(inner);
        let _ = app.emit("brain:status", &st);
    }

    /// Close the in-progress assistant entry.
    fn finish_turn(&self, app: &AppHandle, inner: &mut Inner, error: Option<String>) {
        let pieces = inner.parser.finish();
        self.apply(app, inner, pieces);
        if let Some(entry) = current_entry(inner) {
            entry.done = true;
            if error.is_some() {
                entry.error = error;
            }
            let _ = app.emit("brain:entry", &*entry);
        }
        inner.current = None;
        if !inner.quiet {
            inner.last_user_activity = Some(Instant::now());
        }
        inner.busy = false;
        inner.quiet = false;
        inner.state = if inner.proc.is_some() { "idle" } else { "offline" };
        inner.label = None;
        inner.last_activity = Some(Instant::now());
    }

    // ---------------------------------------------------------------- stream handling

    fn handle_line(&self, app: &AppHandle, generation: u64, line: &str) {
        let Ok(msg) = serde_json::from_str::<Value>(line) else { return };
        let mut inner = self.inner.lock().unwrap();
        if inner.generation != generation {
            return;
        }
        match msg["type"].as_str() {
            Some("system") if msg["subtype"] == "init" => {
                if let Some(id) = msg["session_id"].as_str() {
                    let config = app.state::<ConfigState>();
                    if config.snapshot().brain.session_id.as_deref() != Some(id) {
                        config.update(|c| c.brain.session_id = Some(id.to_string()));
                    }
                }
            }
            Some("stream_event") => self.on_stream_event(app, &mut inner, &msg["event"]),
            Some("assistant") => self.on_assistant_message(app, &mut inner, &msg["message"]),
            Some("user") => {
                // Tool results came back; Claude is thinking again.
                if inner.busy && inner.state == "tool" {
                    inner.state = "thinking";
                    inner.label = None;
                    let _ = app.emit("brain:status", status(app, &inner));
                }
            }
            Some("result") => self.on_result(app, &mut inner, &msg),
            Some("control_request") if msg["request"]["subtype"] == "can_use_tool" => {
                self.on_permission_request(app, &mut inner, &msg)
            }
            Some("control_cancel_request") => {
                if let Some(id) = msg["request_id"].as_str() {
                    inner.approvals.retain(|a| a.id != id);
                    let _ = app.emit("brain:approval-done", json!({ "id": id, "allowed": false }));
                }
            }
            _ => {}
        }
    }

    fn on_stream_event(&self, app: &AppHandle, inner: &mut Inner, event: &Value) {
        let index = event["index"].as_u64().unwrap_or_default();
        match event["type"].as_str() {
            Some("message_start") => inner.text_blocks.clear(),
            Some("content_block_start") => {
                let block = &event["content_block"];
                match block["type"].as_str() {
                    Some("text") => {
                        inner.text_blocks.insert(index);
                    }
                    Some("tool_use") => {
                        let name = block["name"].as_str().unwrap_or("a tool");
                        let label = describe_tool(name, &Value::Null);
                        if let Some(entry) = current_entry(inner) {
                            entry.tools.push(label.clone());
                            let slot = entry.tools.len() - 1;
                            let entry = entry.clone();
                            if let Some(id) = block["id"].as_str() {
                                inner.tool_slots.insert(id.to_string(), slot);
                            }
                            let _ = app.emit("brain:entry", &entry);
                        }
                        inner.state = "tool";
                        inner.label = Some(label);
                        let _ = app.emit("brain:status", status(app, inner));
                    }
                    _ => {}
                }
            }
            Some("content_block_delta") => {
                if event["delta"]["type"] == "text_delta" {
                    if inner.meter.first_token_ms.is_none() {
                        inner.meter.first_token_ms = inner.meter.since_start();
                    }
                    let text = event["delta"]["text"].as_str().unwrap_or_default();
                    let pieces = inner.parser.push(text);
                    self.apply(app, inner, pieces);
                }
            }
            Some("content_block_stop") if inner.text_blocks.remove(&index) => {
                let pieces = inner.parser.end_line();
                self.apply(app, inner, pieces);
            }
            _ => {}
        }
    }

    /// Complete assistant messages carry the full tool inputs → nicer tool labels.
    fn on_assistant_message(&self, app: &AppHandle, inner: &mut Inner, message: &Value) {
        let Some(blocks) = message["content"].as_array() else { return };
        let mut changed = false;
        let mut latest = None;
        for block in blocks.iter().filter(|b| b["type"] == "tool_use") {
            let (Some(id), Some(name)) = (block["id"].as_str(), block["name"].as_str()) else { continue };
            let label = describe_tool(name, &block["input"]);
            if let Some(&slot) = inner.tool_slots.get(id) {
                if let Some(entry) = current_entry(inner) {
                    if let Some(existing) = entry.tools.get_mut(slot) {
                        *existing = label.clone();
                        changed = true;
                    }
                }
            }
            latest = Some(label);
        }
        if changed {
            if let Some(entry) = current_entry(inner) {
                let _ = app.emit("brain:entry", &*entry);
            }
        }
        if let (Some(label), "tool") = (latest, inner.state) {
            inner.label = Some(label);
            let _ = app.emit("brain:status", status(app, inner));
        }
    }

    fn on_result(&self, app: &AppHandle, inner: &mut Inner, msg: &Value) {
        if !inner.busy {
            return;
        }
        let result_text = msg["result"].as_str().unwrap_or_default().to_string();
        let error = msg["is_error"].as_bool().unwrap_or(false).then(|| friendly_error(&result_text, msg));
        let denied: Vec<String> = msg["permission_denials"]
            .as_array()
            .map(|list| list.iter().filter_map(|d| d["tool_name"].as_str().map(String::from)).collect())
            .unwrap_or_default();

        // Safety net: if nothing streamed (no partial messages), parse the final text.
        let streamed_nothing =
            current_entry(inner).map(|e| e.says.is_empty() && e.detail.is_empty()).unwrap_or(false);
        if streamed_nothing && error.is_none() && !result_text.is_empty() {
            inner.parser.reset();
            let mut pieces = inner.parser.push(&result_text);
            pieces.extend(inner.parser.finish());
            self.apply(app, inner, pieces);
        }
        if let Some(entry) = current_entry(inner) {
            entry.denied = denied;
        }
        self.record_usage(app, inner, msg, error.is_some());
        let entry_id = inner.current;
        let failed = error.is_some();
        self.finish_turn(app, inner, error);
        if !failed {
            self.archive_turn(app, inner, entry_id);
        }
        if inner.restart_after_turn {
            self.kill_locked(app, inner, "Stopped.");
        }
        let _ = app.emit("brain:status", status(app, inner));
    }

    /// Start a fresh session instead of resuming the old one when it is due: after the app
    /// starts, after a long pause, or when the last prompt got big. She keeps her memory (notes,
    /// the last exchanges, searchable archive) through the brief in her system prompt.
    fn rotate_if_due(&self, app: &AppHandle, inner: &mut Inner) {
        let cfg = app.state::<ConfigState>().snapshot().brain;
        let Some(session) = cfg.session_id.clone().filter(|s| !s.is_empty()) else { return };
        let idle = inner.last_activity.map(|t| t.elapsed());
        let reason = match idle {
            None => "app started".to_string(),
            Some(d) if cfg.rotate_idle_mins > 0 && d > Duration::from_secs(cfg.rotate_idle_mins * 60) => {
                format!("idle {} min", d.as_secs() / 60)
            }
            _ if cfg.rotate_prompt_tokens > 0 && inner.last_prompt_tokens > cfg.rotate_prompt_tokens => {
                format!("prompt {} tokens", inner.last_prompt_tokens)
            }
            _ => return,
        };
        // What was said before the archive existed stays searchable.
        if let (Ok(data), Ok(home)) = (app.path().app_data_dir(), app.path().home_dir()) {
            let claude_home = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from).unwrap_or(home.join(".claude"));
            crate::memory::import_once(&data, &claude_home, &session);
        }
        self.kill_locked(app, inner, "Stopped.");
        app.state::<ConfigState>().update(|c| c.brain.session_id = None);
        inner.last_prompt_tokens = 0;
        eprintln!("[brain] fresh session ({reason})");
    }

    /// Keep the finished exchange in her long-term memory (memory.rs).
    fn archive_turn(&self, app: &AppHandle, inner: &mut Inner, entry_id: Option<u64>) {
        let Ok(data) = app.path().app_data_dir() else { return };
        let session = app.state::<ConfigState>().snapshot().brain.session_id.unwrap_or_default();
        let job = inner.archive_job;
        let user = inner.archive_user.take();
        let answer_key = inner.answer_key.take();
        let Some(entry) = entry_id.and_then(|id| inner.entries.iter().rev().find(|e| e.id == id)) else { return };
        let said = entry.says.iter().map(|s| s.en.trim()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
        let detail = entry.detail.trim();
        let answer = if detail.is_empty() { said } else { format!("{said}\n{detail}") };
        let now = crate::usage::now_ms();
        // A general answer that needed no tools (no web, screen or laptop) can be reused.
        if let Some(key) = answer_key.filter(|_| entry.tools.is_empty() && entry.denied.is_empty() && !entry.says.is_empty()) {
            let saved = crate::memory::SavedAnswer {
                mood: entry.mood.clone(),
                says: entry.says.iter().map(|s| (s.en.clone(), s.jp.clone())).collect(),
                detail: entry.detail.clone(),
            };
            let data = data.clone();
            std::thread::spawn(move || crate::memory::save_answer(&data, &key, &saved, now));
        }
        let mut messages = Vec::new();
        if let Some(text) = user {
            messages.push(crate::memory::Message { session: session.clone(), ts_ms: now, role: "user".into(), job: job.into(), text });
        }
        messages.push(crate::memory::Message { session, ts_ms: now, role: "huohuo".into(), job: job.into(), text: answer });
        std::thread::spawn(move || crate::memory::archive(&data, &messages));
    }

    /// Log the finished turn's tokens, cost and latency (usage meter).
    fn record_usage(&self, app: &AppHandle, inner: &mut Inner, msg: &Value, error: bool) {
        let usage = &msg["usage"];
        let tokens = |key: &str| usage[key].as_u64().unwrap_or_default();
        let meter = std::mem::take(&mut inner.meter);
        // The CLI's running totals (overall and per model) → this turn's share and model. Exact,
        // except right after a (re)start, when they still include the resumed session's cost.
        let total = msg["total_cost_usd"].as_f64().unwrap_or(inner.cost_seen);
        let delta = (total - inner.cost_seen).max(0.0);
        inner.cost_seen = total;
        let mut grown: Option<(String, f64)> = None;
        if let Some(models) = msg["modelUsage"].as_object() {
            for (name, m) in models {
                let now = m["costUSD"].as_f64().unwrap_or_default();
                let grew = now - inner.model_cost_seen.insert(name.clone(), now).unwrap_or_default();
                if grew > 0.0 && grown.as_ref().is_none_or(|(_, g)| grew > *g) {
                    grown = Some((name.clone(), grew));
                }
            }
        }
        let tokens_of = crate::usage::Tokens {
            input: tokens("input_tokens"),
            cache_read: tokens("cache_read_input_tokens"),
            cache_write_5m: usage["cache_creation"]["ephemeral_5m_input_tokens"].as_u64().unwrap_or_default(),
            cache_write_1h: usage["cache_creation"]["ephemeral_1h_input_tokens"]
                .as_u64()
                .unwrap_or_else(|| tokens("cache_creation_input_tokens")),
            output: tokens("output_tokens"),
        };
        let (model, cost) = match grown {
            Some((name, _)) if inner.cost_baseline => (name, delta),
            _ => (meter.model.clone(), crate::usage::list_price(&meter.model, &tokens_of).unwrap_or_default()),
        };
        inner.cost_baseline = true;
        inner.last_prompt_tokens =
            tokens_of.input + tokens_of.cache_read + tokens_of.cache_write_5m + tokens_of.cache_write_1h;
        let record = crate::usage::TurnRecord {
            ts: meter.started_ms,
            turn: inner.current.unwrap_or_default(),
            backend: "claude".into(),
            job: meter.job.into(),
            model,
            input: tokens_of.input,
            cache_read: tokens_of.cache_read,
            cache_write: tokens_of.cache_write_5m + tokens_of.cache_write_1h,
            output: tokens_of.output,
            cost_usd: cost,
            total_ms: meter.since_start().unwrap_or_default(),
            first_token_ms: meter.first_token_ms,
            first_line_ms: meter.first_line_ms,
            error,
            ..Default::default()
        };
        app.state::<crate::usage::Usage>().record_turn(app, record);
    }

    fn apply(&self, app: &AppHandle, inner: &mut Inner, pieces: Vec<Piece>) {
        if pieces.is_empty() {
            return;
        }
        if inner.meter.first_line_ms.is_none() && pieces.iter().any(|p| matches!(p, Piece::Say { .. })) {
            inner.meter.first_line_ms = inner.meter.since_start();
        }
        // A mini-game is not part of a saved answer: replaying the words alone would promise
        // a timer that never starts.
        if pieces.iter().any(|p| matches!(p, Piece::Game { .. })) {
            inner.answer_key = None;
        }
        let Some(entry) = current_entry(inner) else { return };
        for piece in pieces {
            match piece {
                Piece::Mood { mood } => {
                    entry.mood = Some(mood.clone());
                    let _ = app.emit("brain:mood", json!({ "mood": mood }));
                }
                Piece::Motion { motion } => {
                    let _ = app.emit("brain:motion", json!({ "motion": motion }));
                }
                Piece::Say { en, jp } => {
                    let say = Say { en, jp };
                    let _ = app.emit("brain:say", &say);
                    entry.says.push(say);
                }
                Piece::Detail { line } => entry.detail.push_str(&line),
                // Queued in the widget with the spoken lines, so they land in order.
                Piece::Pause { secs } => {
                    let _ = app.emit("brain:pause", json!({ "ms": (secs * 1000.0).round() as u64 }));
                }
                Piece::Game { name, arg } => {
                    let _ = app.emit("brain:game", json!({ "name": name, "arg": arg }));
                }
            }
        }
        let _ = app.emit("brain:entry", &*entry);
    }
}

// ---------------------------------------------------------------- helpers

fn status(app: &AppHandle, inner: &Inner) -> Status {
    let cfg = app.state::<ConfigState>().snapshot().brain;
    Status {
        state: inner.state,
        label: inner.label.clone(),
        mode: cfg.mode,
        permissions: cfg.permissions,
        quiet: inner.quiet,
        route: if cfg.mode == BrainMode::Auto { inner.routed } else { None },
    }
}

fn next_id(inner: &mut Inner) -> u64 {
    inner.next_id += 1;
    inner.next_id
}

fn push_entry(inner: &mut Inner, entry: Entry) {
    inner.entries.push(entry);
    if inner.entries.len() > MAX_ENTRIES {
        let excess = inner.entries.len() - MAX_ENTRIES;
        inner.entries.drain(..excess);
    }
}

fn current_entry(inner: &mut Inner) -> Option<&mut Entry> {
    let id = inner.current?;
    inner.entries.iter_mut().rev().find(|e| e.id == id)
}

fn build_args(cfg: &BrainCfg, persona: &Path, mcp_config: &Path) -> Vec<String> {
    let (model, effort) = match cfg.mode {
        BrainMode::Fast => (&cfg.fast_model, &cfg.fast_effort),
        BrainMode::Deep => (&cfg.deep_model, &cfg.deep_effort),
        // Auto starts on the fast model and effort; a message that needs Deep switches both
        // (`apply_flag_settings` overrides `--effort`, checked against the CLI).
        BrainMode::Auto => (&cfg.fast_model, &cfg.fast_effort),
    };
    let mut args: Vec<String> = [
        "-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose",
        "--include-partial-messages",
    ]
    .map(String::from)
    .to_vec();
    // Anything the profile does not pre-approve is asked over stream-json (`can_use_tool`) and
    // shown as Allow / Deny; deny rules still refuse without asking.
    if cfg.ask_permission {
        args.extend(["--permission-prompts", "host", "--permission-prompt-tool", "stdio"].map(String::from));
    } else {
        args.extend(["--permission-prompts", "none"].map(String::from));
    }
    args.extend(["--model".into(), model.clone()]);
    if !effort.is_empty() {
        args.extend(["--effort".into(), effort.clone()]);
    }
    args.extend(["--append-system-prompt-file".into(), persona.display().to_string()]);
    args.extend(["--mcp-config".into(), mcp_config.display().to_string()]);
    // Token diet: only her own MCP server (not the user's servers and claude.ai connectors) and
    // no skills / slash commands. The Inherit profile keeps the user's whole setup.
    if cfg.permissions != PermissionProfile::Inherit {
        args.extend(["--strict-mcp-config", "--disable-slash-commands"].map(String::from));
    }

    let mut allowed: Vec<&str> = MCP_TOOLS.to_vec();
    match cfg.permissions {
        PermissionProfile::Safe => {
            args.extend(["--restricted".into(), "--tools".into(), SAFE_TOOLS.join(",")]);
            allowed.extend_from_slice(SAFE_ALLOWED);
        }
        PermissionProfile::Assistant => {
            args.extend(["--tools".into(), ASSISTANT_TOOLS.join(",")]);
            allowed.extend_from_slice(ASSISTANT_ALLOWED);
            args.extend(["--disallowedTools".into(), ASSISTANT_DENIED.join(",")]);
        }
        PermissionProfile::Inherit => {}
        PermissionProfile::Full => {
            args.extend(["--tools".into(), ASSISTANT_TOOLS.join(",")]);
            args.push("--dangerously-skip-permissions".into());
        }
    }
    args.extend(["--allowedTools".into(), allowed.join(",")]);
    for dir in cfg.add_dirs.iter().filter(|d| !d.trim().is_empty()) {
        args.extend(["--add-dir".into(), dir.clone()]);
    }
    if let Some(session) = cfg.session_id.as_deref().filter(|s| !s.is_empty()) {
        args.extend(["--resume".into(), session.to_string()]);
    }
    args
}

/// A `claude` command ready to configure: found on this machine, piped stdio, run from the home
/// folder, without a parent Claude Code session's environment and with a PATH that has `node`.
pub(crate) fn claude_command(app: &AppHandle) -> Result<(Command, PathBuf), String> {
    let cfg = app.state::<ConfigState>().snapshot().brain;
    let home = app.path().home_dir().map_err(|e| e.to_string())?;
    let exe = resolve_claude(&cfg, &home).ok_or_else(|| {
        "Claude CLI not found. Install Claude Code and log in (run `claude` once in a terminal), \
         or set brain.claudePath in config.json."
            .to_string()
    })?;
    let mut cmd = Command::new(&exe);
    cmd.current_dir(&home).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    for (key, _) in std::env::vars_os() {
        let key = key.to_string_lossy();
        if key == "CLAUDECODE"
            || key.starts_with("CLAUDE_CODE_")
            || matches!(key.as_ref(), "CLAUDE_PID" | "CLAUDE_EFFORT" | "CLAUDE_AGENT_SDK_VERSION")
        {
            cmd.env_remove(key.as_ref());
        }
    }
    // GUI apps get a minimal PATH; npm-installed `claude` needs `node` on it.
    cmd.env("PATH", extended_path(&home, &exe));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    Ok((cmd, exe))
}

/// The conversation-language rule, added after the persona (also a user's own `persona.md`).
/// Only the subtitle and the detail change; `JP:` stays her Japanese voice.
fn language_rule(language: Language) -> String {
    const SUBTITLE: &str = "- The tag stays `EN:`: it is simply the subtitle line the user reads.\n\
         - Roleplay actions in asterisks are in Indonesian too, never English: *memiringkan kepala*, \
         *pipinya memerah*, *sembunyi di balik ekor* (not *tilts my head*, *blushes*).\n\
         - Everything under `@detail` is in that language too (code, commands, paths and names stay as they are).\n\
         - `JP:` lines do not change: always natural Japanese with the same meaning, for your voice.\n\
         - Your Indonesian sounds like you: warm, casual-polite, aku / kamu, a little shy (\"A-anu…\", \"m-maaf…\").\n";
    let lead = match language {
        Language::En => return String::new(),
        Language::Id => {
            "The user chose Bahasa Indonesia. This replaces \"All text the user reads is English\" \
             above: every `EN:` line is natural Indonesian, also for the app's own prompts \
             (greeting, idle chatter)."
        }
        Language::Auto => {
            "Answer in the language of the user's latest message: Indonesian when they write \
             Indonesian (also casual or mixed with English: \"gimana\", \"dong\", \"udah\"), \
             otherwise English. This replaces \"All text the user reads is English\" above. For the \
             app's own prompts (greeting, idle chatter: \"the user did not write this\"), use the \
             language the user wrote in last (see \"The last things said\" below), or English if \
             unclear. When you answer in Indonesian:"
        }
    };
    format!("\n\n# Language\n\n{lead}\n{SUBTITLE}")
}

/// The language her subtitles are in right now: "en" or "id". Auto follows the user's latest
/// message (this session, else the memory archive), English when there is none.
pub fn subtitle_language(app: &AppHandle) -> &'static str {
    match app.state::<ConfigState>().snapshot().brain.language {
        Language::En => "en",
        Language::Id => "id",
        Language::Auto => {
            let last = app.state::<Brain>().last_user_text().or_else(|| {
                app.path().app_data_dir().ok().and_then(|d| crate::memory::last_user_text(&d))
            });
            last.map_or("en", |t| crate::memory::detect_lang(&t))
        }
    }
}

/// Persona + memory brief, and the MCP bridge config.
fn prepare_files(app: &AppHandle) -> Result<(PathBuf, PathBuf), String> {
    let paths = app.path();
    let config_dir = paths.app_config_dir().map_err(|e| e.to_string())?;
    let cache_dir = paths.app_cache_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&cache_dir).map_err(|e| e.to_string())?;

    let data_dir = paths.app_data_dir().map_err(|e| e.to_string())?;
    // Her persona (user override: `<config dir>/persona.md`) + her memory brief (notes and the
    // last exchanges). A resumed session keeps the prompt it started with (the CLI records it).
    let user_persona = config_dir.join("persona.md");
    let base = std::fs::read_to_string(&user_persona).unwrap_or_else(|_| PERSONA.to_string());
    let persona = cache_dir.join("persona.md");
    let language = language_rule(app.state::<ConfigState>().snapshot().brain.language);
    let full = format!("{base}{language}{}", crate::memory::brief(&data_dir, crate::usage::now_ms()));
    std::fs::write(&persona, full).map_err(|e| e.to_string())?;

    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut mcp = json!({ "mcpServers": { "companion": {
        "type": "stdio",
        "command": exe.display().to_string(),
        "args": ["--mcp", "--app-pid", std::process::id().to_string(), "--data-dir", data_dir.display().to_string()],
    }}});
    // Spotify tools only once it is connected (the login itself stays in the credential store).
    let mut spotify = app.state::<ConfigState>().snapshot().spotify;
    // Once, for a login saved before the `connected` flag existed.
    if !spotify.client_id.trim().is_empty() && !spotify.connected && crate::spotify::has_login() {
        app.state::<ConfigState>().update(|c| c.spotify.connected = true);
        spotify.connected = true;
    }
    let client_id = spotify.client_id;
    if !client_id.trim().is_empty() && spotify.connected {
        if let Some(args) = mcp["mcpServers"]["companion"]["args"].as_array_mut() {
            args.extend([json!("--spotify-client"), json!(client_id.trim())]);
        }
    }
    let mcp_path = cache_dir.join("mcp.json");
    std::fs::write(&mcp_path, mcp.to_string()).map_err(|e| e.to_string())?;
    Ok((persona, mcp_path))
}

fn candidate_dirs(home: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> =
        std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    dirs.extend([
        home.join(".local").join("bin"),
        home.join(".claude").join("local"),
        home.join(".npm-global").join("bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/opt/homebrew/bin"),
    ]);
    if let Some(appdata) = std::env::var_os("APPDATA") {
        dirs.push(PathBuf::from(appdata).join("npm"));
    }
    dirs
}

pub(crate) fn resolve_claude(cfg: &BrainCfg, home: &Path) -> Option<PathBuf> {
    if let Some(path) = cfg.claude_path.as_deref().filter(|p| !p.trim().is_empty()) {
        let path = PathBuf::from(path);
        return path.is_file().then_some(path);
    }
    let names: &[&str] = if cfg!(windows) { &["claude.exe", "claude.cmd"] } else { &["claude"] };
    let dirs = candidate_dirs(home);
    names.iter().find_map(|name| dirs.iter().map(|d| d.join(name)).find(|p| p.is_file()))
}

pub(crate) fn extended_path(home: &Path, exe: &Path) -> std::ffi::OsString {
    let mut dirs = candidate_dirs(home);
    if let Some(parent) = exe.parent() {
        dirs.insert(0, parent.to_path_buf());
    }
    std::env::join_paths(dirs).unwrap_or_default()
}

/// Short human label for the widget bubble / chat, e.g. "Reading ~/notes.txt".
fn describe_tool(name: &str, input: &Value) -> String {
    let arg = |key: &str| input.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    let with = |verb: &str, value: String| {
        if value.is_empty() {
            verb.to_string()
        } else {
            format!("{verb} {}", shorten(&value, 48))
        }
    };
    match name {
        n if n.ends_with("capture_screen") => "Looking at your screen".into(),
        n if n.ends_with("active_window_info") => "Checking your active window".into(),
        "Read" => with("Reading", arg("file_path")),
        "Glob" => with("Looking for", arg("pattern")),
        "Grep" => with("Searching for", arg("pattern")),
        "Bash" | "PowerShell" => with("Running", arg("command")),
        "WebSearch" => with("Searching the web for", arg("query")),
        "WebFetch" => with("Opening", arg("url")),
        "Edit" | "Write" | "NotebookEdit" => with("Editing", arg("file_path")),
        "TodoWrite" => "Planning".into(),
        other => format!("Using {}", other.trim_start_matches("mcp__")),
    }
}

fn shorten(value: &str, max: usize) -> String {
    let value = value.replace('\n', " ");
    if value.chars().count() <= max {
        value
    } else {
        format!("{}…", value.chars().take(max).collect::<String>())
    }
}

fn friendly_error(result: &str, msg: &Value) -> String {
    let text = if result.is_empty() {
        msg["errors"].as_array().map(|e| e.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n")).unwrap_or_default()
    } else {
        result.to_string()
    };
    let lower = text.to_lowercase();
    if lower.contains("/login") || lower.contains("not logged in") || lower.contains("invalid api key") {
        "Claude CLI isn't logged in. Open a terminal, run `claude`, and log in.".into()
    } else if text.is_empty() {
        "Claude reported an error.".into()
    } else {
        text
    }
}

/// Hibernation: stop the Claude process (the session id is kept; resumes lazily).
pub struct BrainService;

impl Service for BrainService {
    fn name(&self) -> &'static str {
        "claude-brain"
    }

    fn suspend(&self, app: &AppHandle) -> Result<(), String> {
        app.state::<Brain>().stop(app);
        Ok(())
    }

    fn resume(&self, _app: &AppHandle) -> Result<(), String> {
        Ok(()) // started on demand by the next message
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_args_restrict_and_resume() {
        let cfg = BrainCfg { mode: BrainMode::Fast, session_id: Some("abc".into()), add_dirs: vec!["/tmp/x".into()], ..Default::default() };
        let args = build_args(&cfg, Path::new("/p.md"), Path::new("/m.json"));
        let joined = args.join(" ");
        assert!(joined.contains("--model haiku --effort low"));
        assert!(joined.contains("--restricted --tools Read,Glob,Grep,WebSearch,WebFetch,Bash"));
        assert!(joined.contains("--permission-prompts host --permission-prompt-tool stdio"));
        assert!(joined.contains("mcp__companion__capture_screen"));
        assert!(joined.contains("--add-dir /tmp/x"));
        assert!(joined.ends_with("--resume abc"));
    }

    #[test]
    fn full_profile_skips_permissions_and_deep_uses_opus() {
        let cfg = BrainCfg { permissions: PermissionProfile::Full, mode: BrainMode::Deep, ..Default::default() };
        let args = build_args(&cfg, Path::new("/p.md"), Path::new("/m.json"));
        assert!(args.contains(&"--dangerously-skip-permissions".to_string()));
        assert!(!args.contains(&"--restricted".to_string()));
        assert!(args.join(" ").contains("--model opus"));
        assert!(!args.contains(&"--effort".to_string()));
    }

    #[test]
    fn assistant_allows_shell_but_denies_deleting() {
        let cfg = BrainCfg { permissions: PermissionProfile::Assistant, ..Default::default() };
        let args = build_args(&cfg, Path::new("/p.md"), Path::new("/m.json"));
        let at = |flag: &str| &args[args.iter().position(|a| a == flag).unwrap() + 1];
        assert!(at("--allowedTools").contains("PowerShell") && at("--allowedTools").contains("Write"));
        let denied = at("--disallowedTools");
        assert!(denied.contains("PowerShell(Remove-Item:*)") && denied.contains("Bash(rm:*)"));
        assert!(!args.contains(&"--restricted".to_string()));
        assert!(!args.contains(&"--dangerously-skip-permissions".to_string()));
        assert!(at("--tools").starts_with("Read,Glob,Grep,WebSearch,WebFetch,Edit,Write,Bash"));
        assert!(args.contains(&"--strict-mcp-config".to_string()));
        assert!(args.contains(&"--disable-slash-commands".to_string()));
    }

    #[test]
    fn inherit_keeps_the_users_setup() {
        let cfg = BrainCfg { permissions: PermissionProfile::Inherit, ..Default::default() };
        let args = build_args(&cfg, Path::new("/p.md"), Path::new("/m.json"));
        for flag in ["--strict-mcp-config", "--disable-slash-commands", "--tools", "--restricted"] {
            assert!(!args.contains(&flag.to_string()), "{flag}");
        }
    }

    #[test]
    fn tool_labels() {
        assert_eq!(describe_tool("Read", &json!({ "file_path": "/a/b.txt" })), "Reading /a/b.txt");
        assert_eq!(describe_tool("mcp__companion__capture_screen", &Value::Null), "Looking at your screen");
        assert_eq!(describe_tool("Bash", &Value::Null), "Running");
    }
}
