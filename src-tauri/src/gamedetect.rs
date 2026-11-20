//! Background watcher (every `gaming.pollMs`, default 2 s):
//! - flushes dirty config to disk and stops an idle Claude process,
//! - detects fullscreen apps / listed games and auto-hibernates (Windows),
//! - auto-restores when the game is gone (only if it was auto-hibernated).
//!
//! Detection on Windows is cheap (a few Win32 calls, no process enumeration), so the watcher
//! keeps running while hibernated at ~0% CPU. macOS detection is a stub for now.

use crate::config::{ConfigState, GamingCfg};
use crate::hibernate::{self, Action, Hibernation, Mode, Reason};
use std::sync::atomic::Ordering;
use std::time::Duration;
use tauri::{AppHandle, Manager};

pub fn spawn(app: AppHandle) {
    std::thread::Builder::new()
        .name("game-watcher".into())
        .spawn(move || {
            let mut fs_streak = 0u32;
            let mut clear_streak = 0u32;
            loop {
                let config = app.state::<ConfigState>();
                config.flush();
                app.state::<crate::brain::Brain>().reap_idle(&app);
                app.state::<crate::listen::Listen>().reap_idle();
                let gaming = config.snapshot().gaming;
                let interval = Duration::from_millis(gaming.poll_ms.max(500));
                let hib = app.state::<Hibernation>();

                if !gaming.auto_detect {
                    fs_streak = 0;
                    clear_streak = 0;
                    hib.fullscreen_now.store(false, Ordering::Release);
                    hib.auto_suppressed.store(false, Ordering::Release);
                    std::thread::sleep(interval);
                    continue;
                }

                let fullscreen = detect(&gaming);
                hib.fullscreen_now.store(fullscreen, Ordering::Release);
                if fullscreen {
                    fs_streak += 1;
                    clear_streak = 0;
                } else {
                    clear_streak += 1;
                    fs_streak = 0;
                    hib.auto_suppressed.store(false, Ordering::Release);
                }

                match hib.mode() {
                    Mode::Active
                        if fullscreen
                            && fs_streak == gaming.trigger_ticks.max(1)
                            && !hib.auto_suppressed.load(Ordering::Acquire) =>
                    {
                        hibernate::dispatch(&app, Action::Hibernate(Reason::Auto));
                    }
                    Mode::Hibernated(Reason::Auto)
                        if !fullscreen && clear_streak == gaming.restore_ticks.max(1) =>
                    {
                        hibernate::dispatch(&app, Action::Restore(Reason::Auto));
                    }
                    _ => {}
                }
                std::thread::sleep(interval);
            }
        })
        .expect("spawn game watcher");
}

/// True when the foreground app looks like a game we should get out of the way for.
pub fn detect(gaming: &GamingCfg) -> bool {
    #[cfg(windows)]
    {
        let exe = win::foreground_exe();
        if let Some(exe) = &exe {
            if gaming.game_exes.iter().any(|g| g.eq_ignore_ascii_case(exe)) {
                return true;
            }
            // Screenshot/recording overlays, Task View, Start… cover the screen but are no games.
            if gaming.ignore_exes.iter().any(|g| g.eq_ignore_ascii_case(exe)) {
                return false;
            }
        }
        if gaming.any_fullscreen {
            return win::exclusive_fullscreen() || win::foreground_covers_monitor();
        }
        false
    }
    #[cfg(not(windows))]
    {
        let _ = gaming;
        false
    }
}

#[cfg(windows)]
mod win {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, RECT};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Shell::{
        SHQueryUserNotificationState, QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetDesktopWindow, GetForegroundWindow, GetShellWindow, GetWindowLongW,
        GetWindowRect, GetWindowThreadProcessId, GWL_STYLE, WS_CAPTION,
    };

    /// Exclusive D3D fullscreen, or "busy" (a fullscreen app is running / presentation mode).
    pub fn exclusive_fullscreen() -> bool {
        match unsafe { SHQueryUserNotificationState() } {
            Ok(state) => state == QUNS_RUNNING_D3D_FULL_SCREEN || state == QUNS_BUSY,
            Err(_) => false,
        }
    }

    /// Borderless-fullscreen games: a caption-less foreground window covering its whole monitor.
    pub fn foreground_covers_monitor() -> bool {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_invalid() || hwnd == GetDesktopWindow() || hwnd == GetShellWindow() {
                return false;
            }
            let mut class = [0u16; 64];
            let len = GetClassNameW(hwnd, &mut class).max(0) as usize;
            let class = String::from_utf16_lossy(&class[..len]);
            if class == "WorkerW" || class == "Progman" {
                return false;
            }
            let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            if style & WS_CAPTION.0 == WS_CAPTION.0 {
                return false; // normal (maximized) window with a title bar
            }
            let mut rect = RECT::default();
            if GetWindowRect(hwnd, &mut rect).is_err() {
                return false;
            }
            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(monitor, &mut info).as_bool() {
                return false;
            }
            let m = info.rcMonitor;
            rect.left <= m.left && rect.top <= m.top && rect.right >= m.right && rect.bottom >= m.bottom
        }
    }

    /// Lower-cased executable name of the foreground window's process, e.g. "valorant.exe".
    pub fn foreground_exe() -> Option<String> {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_invalid() {
                return None;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 {
                return None;
            }
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let result =
                QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
            let _ = CloseHandle(process);
            result.ok()?;
            let path = String::from_utf16_lossy(&buf[..len as usize]);
            path.rsplit(['\\', '/']).next().map(|s| s.to_ascii_lowercase())
        }
    }
}
