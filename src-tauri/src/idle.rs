//! Idle chatter: now and then, when the user is at the PC but has not talked to her for a while,
//! Huohuo says one short spontaneous line (time of day, the app they are in, a gentle reminder).
//!
//! Cheap and private by design: Fast mode only, no tools, no screenshot — just the time and the
//! active window's title. Never while hibernated, answering, or in Deep mode.

use crate::brain::Brain;
use crate::config::{BrainMode, ConfigState};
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
pub fn spawn_away_watcher(app: AppHandle) {
    std::thread::Builder::new()
        .name("away-watcher".into())
        .spawn(move || {
            let mut away = false;
            loop {
                std::thread::sleep(Duration::from_secs(2));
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
                if !cfg.idle.enabled || cfg.brain.mode == BrainMode::Deep {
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
                if let Err(e) = app.state::<Brain>().remark(&app, prompt()) {
                    eprintln!("[idle] {e}");
                }
                last_remark = Some(Instant::now());
                wait = next_wait(&app);
            }
        })
        .expect("spawn idle chatter");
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

/// Keyboard/mouse used recently. Unknown (not Windows): assume present.
fn user_present() -> bool {
    input_idle().is_none_or(|idle| idle < PRESENT_WITHIN)
}

/// Time since the last keyboard/mouse input anywhere (Windows), or None if unknown.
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
    #[cfg(not(windows))]
    None
}
