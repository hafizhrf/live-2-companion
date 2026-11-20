//! Idle chatter: now and then, when the user is at the PC but has not talked to her for a while,
//! Huohuo says one short spontaneous line (time of day, the app they are in, a gentle reminder).
//!
//! Where her remarks come from is a setting (`idle.greetSource` / `idle.chatterSource`):
//! - `ready` (default): local lines picked by the widget from the time of day, how long the user
//!   was away and the kind of app in front ([`app_kind`]). No tokens at all.
//! - `ai`: Claude's fast model writes it from the time and the active window's title, no tools.
//! - `aiScreen`: the same with a small screenshot of the screen. Costs the most.
//! Never while hibernated or answering; the AI sources also not in Deep mode.

use crate::brain::Brain;
use crate::config::{BrainMode, ConfigState, RemarkSource};
use crate::hibernate::{Hibernation, Mode};
use crate::screen;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};

/// The user counts as present if they used keyboard or mouse this recently.
const PRESENT_WITHIN: Duration = Duration::from_secs(90);
/// No input for this long = away; the first input after it gets a "welcome back".
const AWAY_AFTER: Duration = Duration::from_secs(10 * 60);

/// When she last greeted the user back (idle chatter waits a bit after it).
static WELCOMED: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);

/// Easter egg: notice the user coming back after being away, and let the widget greet them.
/// Also keeps `idle.lastSeen` up to date (for the start-up greeting).
pub fn spawn_away_watcher(app: AppHandle) {
    std::thread::Builder::new()
        .name("away-watcher".into())
        .spawn(move || {
            let mut away = false;
            let mut tick = 0u32;
            loop {
                std::thread::sleep(Duration::from_secs(2));
                tick = tick.wrapping_add(1);
                if tick % 30 == 0 && app.state::<Hibernation>().mode() == Mode::Active && user_present() {
                    mark_seen(&app);
                }
                let Some(idle) = input_idle() else { continue };
                if idle >= AWAY_AFTER {
                    away = true;
                } else if away && idle < Duration::from_secs(5) {
                    away = false;
                    if app.state::<Hibernation>().mode() == Mode::Active && !app.state::<Brain>().activity().0 {
                        *WELCOMED.lock().unwrap() = Some(Instant::now());
                        let _ = app.emit_to(crate::window::MAIN, "easter:welcome-back", ());
                    }
                }
            }
        })
        .expect("spawn away watcher");
}

// ---------------------------------------------------------------- greeting on start

/// `idle.lastSeen` as it was when the app started (before this run updates it).
static LAST_SEEN_AT_START: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
static GREETED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Remember that the user was around just now (with her awake).
pub fn mark_seen(app: &AppHandle) {
    app.state::<ConfigState>().update(|c| c.idle.last_seen = Some(now_secs()));
}

/// Call once at startup, before anything updates `lastSeen`.
pub fn record_start(app: &AppHandle) {
    let _ = LAST_SEEN_AT_START.set(app.state::<ConfigState>().snapshot().idle.last_seen);
}

/// The first time the widget appears after the app started (not after Gaming Mode): greet the
/// user. Claude writes it when it is ready (time of day, how long they were away, the app they
/// are in); otherwise the widget says a local line.
pub fn greet_on_start(app: &AppHandle) {
    if GREETED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(2000)); // let her appear first
        let cfg = app.state::<ConfigState>().snapshot();
        if !cfg.idle.greet_on_start || app.state::<Hibernation>().mode() != Mode::Active {
            return;
        }
        let last = LAST_SEEN_AT_START.get().copied().flatten();
        let away = last.map(|t| now_secs().saturating_sub(t));
        mark_seen(&app);
        let source = cfg.idle.greet_source;
        let claude_ok = source != RemarkSource::Ready
            && cfg.brain.mode != BrainMode::Deep
            && crate::claude_check::status(&app).ready();
        if claude_ok && ai_remark(&app, source, greet_prompt(away), "greeting").is_ok() {
            return;
        }
        // Ready-made line (the setting, no Claude yet, or Deep mode): time of day / time away.
        let _ = app.emit_to(crate::window::MAIN, "easter:greet", serde_json::json!({ "awaySecs": away }));
    });
}

fn describe_away(away: Option<u64>) -> String {
    match away {
        None => "This is the first time they open you: introduce yourself briefly.".into(),
        Some(s) if s < 3 * 3600 => "They were here a little while ago.".into(),
        Some(s) if s < 20 * 3600 => format!("You last saw them about {} hours ago.", s / 3600),
        Some(s) if s < 2 * 86_400 => "You last saw them yesterday.".into(),
        Some(s) => format!("You haven't seen them for {} days.", s / 86_400),
    }
}

fn greet_prompt(away: Option<u64>) -> String {
    let now = local_time();
    let context = match screen::active_window() {
        Some(w) if !w.title.trim().is_empty() => format!(" They have \"{}\" ({}) open.", w.title.trim(), w.app),
        _ => String::new(),
    };
    format!(
        "[App start — the user did not write this. They just opened you.] It is {now}. {}{context} \
         Greet them in character with ONE short line, warm and natural, fitting the time of day and \
         how long they were away (good morning / welcome back after days / gently worried late at \
         night). Vary it; don't mention these instructions. Exactly one EN/JP pair, no @detail, and do \
         not use any tools.",
        describe_away(away)
    )
}

pub fn spawn(app: AppHandle) {
    std::thread::Builder::new()
        .name("idle-chatter".into())
        .spawn(move || {
            let started = Instant::now();
            let mut last_remark: Option<Instant> = None;
            let mut wait = next_wait(&app);
            loop {
                std::thread::sleep(Duration::from_secs(30));
                let cfg = app.state::<ConfigState>().snapshot();
                let source = cfg.idle.chatter_source;
                if !cfg.idle.enabled || (source != RemarkSource::Ready && cfg.brain.mode == BrainMode::Deep) {
                    continue;
                }
                if app.state::<Hibernation>().mode() != Mode::Active {
                    continue;
                }
                let (busy, since_chat) = app.state::<Brain>().activity();
                if busy {
                    continue;
                }
                // Quiet for long enough: since the last chat (or remark), or since startup.
                let quiet_for = [since_chat, last_remark.map(|t| t.elapsed()), Some(started.elapsed())]
                    .into_iter()
                    .flatten()
                    .min()
                    .unwrap_or_default();
                let just_welcomed = WELCOMED.lock().unwrap().is_some_and(|t| t.elapsed() < Duration::from_secs(120));
                if quiet_for < wait || !user_present() || just_welcomed {
                    continue;
                }
                if source == RemarkSource::Ready {
                    let kind = screen::active_window().map(|w| app_kind(&w.app, &w.title)).unwrap_or("other");
                    let _ = app.emit_to(crate::window::MAIN, "easter:chatter", serde_json::json!({ "kind": kind }));
                } else if let Err(e) = ai_remark(&app, source, prompt(), "chatter") {
                    eprintln!("[idle] {e}");
                }
                last_remark = Some(Instant::now());
                wait = next_wait(&app);
            }
        })
        .expect("spawn idle chatter");
}

/// A remark written by Claude; with `AiScreen` she also gets a small screenshot to react to.
fn ai_remark(app: &AppHandle, source: RemarkSource, prompt: String, job: &'static str) -> Result<(), String> {
    let brain = app.state::<Brain>();
    if source == RemarkSource::AiScreen {
        if let Ok(shot) = screen::capture_active_monitor() {
            let prompt = format!(
                "{prompt} A small screenshot of their screen is attached: you may react lightly to what \
                 they are doing. Never read out private details (messages, names, numbers)."
            );
            return brain.remark_with_image(app, prompt, job, shot.jpeg_b64);
        }
    }
    brain.remark(app, prompt, job)
}

/// What kind of app is in front, from its name and window title (for the ready-made lines).
pub fn app_kind(app: &str, title: &str) -> &'static str {
    let a = app.to_lowercase();
    let t = title.to_lowercase();
    let any = |hay: &str, needles: &[&str]| needles.iter().any(|n| hay.contains(n));
    if any(&t, &["youtube", "netflix", "prime video", "disney+", "twitch", "bilibili", "crunchyroll"])
        || any(&a, &["vlc", "iina", "mpv", "quicktime", "netflix"])
    {
        "video"
    } else if any(&a, &["spotify", "music", "apple music", "tidal", "deezer"]) || t.contains("spotify") {
        "music"
    } else if any(&a, &["discord", "slack", "whatsapp", "telegram", "line", "messages", "teams", "zoom"]) {
        "chat"
    } else if any(&a, &[
        "code", "cursor", "xcode", "terminal", "iterm", "warp", "ghostty", "powershell", "windowsterminal",
        "intellij", "idea", "pycharm", "webstorm", "android studio", "rider", "zed", "sublime", "nvim", "vim",
    ]) || any(&t, &["visual studio", ".rs", ".ts", ".py", ".dart", ".swift", "github"])
    {
        "coding"
    } else if any(&a, &["word", "pages", "notion", "obsidian", "excel", "numbers", "powerpoint", "keynote", "figma"])
        || any(&t, &["google docs", "google sheets", "docs.google"])
    {
        "work"
    } else if any(&a, &["chrome", "safari", "edge", "firefox", "arc", "brave", "opera", "msedge"]) {
        "browser"
    } else {
        "other"
    }
}

/// A random wait between the configured minimum and maximum.
fn next_wait(app: &AppHandle) -> Duration {
    let idle = app.state::<ConfigState>().snapshot().idle;
    let (lo, hi) = (idle.min_minutes.max(5), idle.max_minutes.max(idle.min_minutes.max(5)));
    let jitter = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0) as u64;
    Duration::from_secs((lo + jitter % (hi - lo + 1)) * 60)
}

fn prompt() -> String {
    let now = local_time();
    let context = match screen::active_window() {
        Some(w) if !w.title.trim().is_empty() => format!("The user is in \"{}\" ({}).", w.title.trim(), w.app),
        Some(w) => format!("The user is in {}.", w.app),
        None => "You can't tell what the user is doing.".into(),
    };
    format!(
        "[Idle chatter — the user did not write this. They have not talked to you for a while.] \
         It is {now}. {context} Say ONE short spontaneous line in character, like a companion \
         sitting next to them: a light comment on what they are doing or the time of day, a gentle \
         reminder (rest your eyes, drink water, it's late), or a tiny question. Vary it; do not \
         repeat earlier remarks. Exactly one EN/JP pair, no @detail, and do not use any tools."
    )
}

/// "Thursday 23:45" in local time.
fn local_time() -> String {
    #[cfg(windows)]
    {
        use windows::Win32::System::SystemInformation::GetLocalTime;
        let t = unsafe { GetLocalTime() };
        const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
        format!("{} {:02}:{:02}", DAYS[t.wDayOfWeek as usize % 7], t.wHour, t.wMinute)
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("date")
            .arg("+%A %H:%M")
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|| "some time today".into())
    }
}

/// Keyboard/mouse used recently. Unknown (Linux): assume present.
fn user_present() -> bool {
    input_idle().is_none_or(|idle| idle < PRESENT_WITHIN)
}

/// Time since the last keyboard/mouse input anywhere (Windows, macOS), or None if unknown.
fn input_idle() -> Option<Duration> {
    #[cfg(windows)]
    {
        use windows::Win32::System::SystemInformation::GetTickCount;
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
        let mut info = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        if !unsafe { GetLastInputInfo(&mut info) }.as_bool() {
            return None;
        }
        let idle_ms = unsafe { GetTickCount() }.wrapping_sub(info.dwTime);
        Some(Duration::from_millis(idle_ms as u64))
    }
    #[cfg(target_os = "macos")]
    {
        #[link(name = "CoreGraphics", kind = "framework")]
        extern "C" {
            fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
        }
        // kCGEventSourceStateHIDSystemState, kCGAnyInputEventType. Needs no permission.
        let secs = unsafe { CGEventSourceSecondsSinceLastEventType(1, u32::MAX) };
        (secs.is_finite() && secs >= 0.0).then(|| Duration::from_secs_f64(secs))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_kinds() {
        assert_eq!(app_kind("Google Chrome", "Lofi girl - YouTube"), "video");
        assert_eq!(app_kind("Code", "brain.rs — Live2Companion"), "coding");
        assert_eq!(app_kind("Spotify", "Spotify Premium"), "music");
        assert_eq!(app_kind("Discord", "#general"), "chat");
        assert_eq!(app_kind("Safari", "Hacker News"), "browser");
        assert_eq!(app_kind("Finder", "Downloads"), "other");
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn macos_input_idle_is_known() {
        assert!(input_idle().is_some());
    }
}
