//! Typing text into the window the user is in (dictation: hold the dictation hotkey, speak, let
//! go — the words appear where the cursor is). Enter is never pressed: the user reads it first.
//!
//! - Windows: `SendInput` with `KEYEVENTF_UNICODE` (any character, independent of the keyboard
//!   layout). A window of an elevated (administrator) process can't receive it from us (UIPI)
//!   and Windows drops the input silently, so that case is detected first and the user is told.
//! - macOS: `CGEventKeyboardSetUnicodeString` key events, which need the Accessibility
//!   permission (without it they are dropped silently, so it is checked first).
//!
//! Focus is never taken from the target window: the window in front when the key was pressed is
//! remembered, and if another one is in front when the words are ready, nothing is typed.
//! Whenever typing is not possible the text goes to the clipboard instead.

use std::time::{Duration, Instant};

/// The window (Windows) or app (macOS) in front when dictation started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target(isize);

/// Dictation is about to start: the window to type into, or why typing there won't work.
pub fn check_target() -> Result<Option<Target>, String> {
    imp::check_permission()?;
    let target = imp::foreground();
    if let Some(t) = target {
        imp::check_reachable(t)?;
    }
    Ok(target)
}

/// Type `text` into `target` (the window from `check_target`), as the user's own typing.
pub fn type_into(target: Option<Target>, text: &str) -> Result<(), String> {
    let text = clean(text);
    if text.is_empty() {
        return Ok(());
    }
    imp::check_permission()?;
    wait_for_keys_up()?;
    if target.is_some() && imp::foreground() != target {
        return Err("You switched windows, so I didn't type it.".into());
    }
    imp::type_text(&text)
}

/// Put `text` on the clipboard (when it could not be typed).
pub fn copy(text: &str) -> Result<(), String> {
    imp::copy(text)
}

/// One line of plain text: no line breaks or control characters (a newline could send a
/// half-finished message or run a command).
fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The user may still hold Ctrl/Shift/Cmd from the hotkey: typed letters would become
/// shortcuts in the target app. Wait (briefly) until they are up.
fn wait_for_keys_up() -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(3);
    while imp::modifiers_held() {
        if Instant::now() > deadline {
            return Err("You were still holding a key, so I didn't type it.".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

// ---------------------------------------------------------------- Windows

#[cfg(windows)]
mod imp {
    use super::Target;
    use windows::Win32::Foundation::{CloseHandle, GlobalFree, HANDLE};
    use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
        VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

    /// Clipboard format for UTF-16 text.
    const CF_UNICODETEXT: u32 = 13;

    pub fn check_permission() -> Result<(), String> {
        Ok(()) // SendInput needs no permission
    }

    pub fn foreground() -> Option<Target> {
        let hwnd = unsafe { GetForegroundWindow() };
        (!hwnd.is_invalid()).then(|| Target(hwnd.0 as isize))
    }

    /// Elevated: a process token we may not read is treated as elevated too (a normal process
    /// of the same user can always be read).
    fn elevated(process: HANDLE) -> bool {
        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(process, TOKEN_QUERY, &mut token).is_err() {
                return true;
            }
            let mut info = TOKEN_ELEVATION::default();
            let mut len = 0u32;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                Some(&mut info as *mut _ as *mut _),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            )
            .is_ok();
            let _ = CloseHandle(token);
            !ok || info.TokenIsElevated != 0
        }
    }

    /// UIPI: an app running as administrator ignores input sent from a normal one.
    pub fn check_reachable(target: Target) -> Result<(), String> {
        unsafe {
            if elevated(GetCurrentProcess()) {
                return Ok(());
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(windows::Win32::Foundation::HWND(target.0 as _), Some(&mut pid));
            if pid == 0 {
                return Ok(());
            }
            let blocked = match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                Ok(process) => {
                    let e = elevated(process);
                    let _ = CloseHandle(process);
                    e
                }
                Err(_) => true,
            };
            if blocked {
                return Err("That window runs as administrator, so Windows won't let me type into it.".into());
            }
        }
        Ok(())
    }

    pub fn modifiers_held() -> bool {
        [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN]
            .iter()
            .any(|vk| unsafe { GetAsyncKeyState(vk.0 as i32) } as u16 & 0x8000 != 0)
    }

    pub fn type_text(text: &str) -> Result<(), String> {
        let key = |unit: u16, up: bool| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: unit,
                    dwFlags: if up { KEYEVENTF_UNICODE | KEYEVENTF_KEYUP } else { KEYEVENTF_UNICODE },
                    ..Default::default()
                },
            },
        };
        let inputs: Vec<INPUT> = text.encode_utf16().flat_map(|u| [key(u, false), key(u, true)]).collect();
        let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
        if (sent as usize) < inputs.len() {
            return Err("Windows blocked my typing.".into());
        }
        Ok(())
    }

    pub fn copy(text: &str) -> Result<(), String> {
        let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            OpenClipboard(None).map_err(|e| format!("Clipboard: {e}"))?;
            let result = (|| {
                EmptyClipboard().map_err(|e| e.to_string())?;
                let mem = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2).map_err(|e| e.to_string())?;
                let ptr = GlobalLock(mem) as *mut u16;
                if ptr.is_null() {
                    let _ = GlobalFree(Some(mem));
                    return Err("Clipboard: out of memory".to_string());
                }
                std::ptr::copy_nonoverlapping(units.as_ptr(), ptr, units.len());
                let _ = GlobalUnlock(mem);
                // The clipboard owns the memory once this succeeds.
                if let Err(e) = SetClipboardData(CF_UNICODETEXT, Some(HANDLE(mem.0))) {
                    let _ = GlobalFree(Some(mem));
                    return Err(e.to_string());
                }
                Ok(())
            })();
            let _ = CloseClipboard();
            result
        }
    }
}

// ---------------------------------------------------------------- macOS

#[cfg(target_os = "macos")]
mod imp {
    use super::Target;
    use std::ffi::{c_ulong, c_void};
    use std::time::Duration;

    type CGEventRef = *mut c_void;

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventCreateKeyboardEvent(source: *const c_void, keycode: u16, key_down: bool) -> CGEventRef;
        fn CGEventKeyboardSetUnicodeString(event: CGEventRef, length: c_ulong, string: *const u16);
        fn CGEventSetFlags(event: CGEventRef, flags: u64);
        fn CGEventPost(tap: u32, event: CGEventRef);
        fn CGEventSourceFlagsState(state: i32) -> u64;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        static kCFBooleanTrue: *const c_void;
        // Only their addresses are used (CFDictionaryKeyCallBacks / CFDictionaryValueCallBacks).
        static kCFTypeDictionaryKeyCallBacks: u8;
        static kCFTypeDictionaryValueCallBacks: u8;
        fn CFDictionaryCreate(
            allocator: *const c_void,
            keys: *const *const c_void,
            values: *const *const c_void,
            count: isize,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> *const c_void;
        fn CFRelease(cf: *const c_void);
    }

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        static kAXTrustedCheckOptionPrompt: *const c_void;
        fn AXIsProcessTrusted() -> bool;
        fn AXIsProcessTrustedWithOptions(options: *const c_void) -> bool;
    }

    /// kCGHIDEventTap: the events enter where real key presses do.
    const HID_EVENT_TAP: u32 = 0;
    /// kCGEventSourceStateHIDSystemState
    const HID_SYSTEM_STATE: i32 = 1;
    /// Shift, Control, Option, Command (kCGEventFlagMask…).
    const MODIFIERS: u64 = 0x0002_0000 | 0x0004_0000 | 0x0008_0000 | 0x0010_0000;

    /// Accessibility permission. The first time, macOS shows its own prompt (which also adds
    /// the app to the list in System Settings, unticked).
    pub fn check_permission() -> Result<(), String> {
        if unsafe { AXIsProcessTrusted() } {
            return Ok(());
        }
        unsafe {
            let keys = [kAXTrustedCheckOptionPrompt];
            let values = [kCFBooleanTrue];
            let options = CFDictionaryCreate(
                std::ptr::null(),
                keys.as_ptr(),
                values.as_ptr(),
                1,
                &kCFTypeDictionaryKeyCallBacks as *const u8 as *const c_void,
                &kCFTypeDictionaryValueCallBacks as *const u8 as *const c_void,
            );
            let trusted = AXIsProcessTrustedWithOptions(options);
            if !options.is_null() {
                CFRelease(options);
            }
            if trusted {
                return Ok(());
            }
        }
        Err("To type for you I need Accessibility: System Settings → Privacy & Security → Accessibility, \
             turn me on, then try again."
            .into())
    }

    /// The frontmost app (macOS only says which app is in front, not which window).
    pub fn foreground() -> Option<Target> {
        use tauri_nspanel::objc2_app_kit::NSWorkspace;
        let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
        Some(Target(app.processIdentifier() as isize))
    }

    pub fn check_reachable(_target: Target) -> Result<(), String> {
        Ok(()) // no UIPI equivalent; secure text fields drop synthetic input on their own
    }

    pub fn modifiers_held() -> bool {
        unsafe { CGEventSourceFlagsState(HID_SYSTEM_STATE) & MODIFIERS != 0 }
    }

    /// One key event per character (some apps only read the first character of a longer
    /// event string), with the modifier flags cleared.
    pub fn type_text(text: &str) -> Result<(), String> {
        let mut buf = [0u16; 2];
        for c in text.chars() {
            let units = c.encode_utf16(&mut buf);
            for down in [true, false] {
                unsafe {
                    let event = CGEventCreateKeyboardEvent(std::ptr::null(), 0, down);
                    if event.is_null() {
                        return Err("macOS would not let me type.".into());
                    }
                    CGEventKeyboardSetUnicodeString(event, units.len() as c_ulong, units.as_ptr());
                    CGEventSetFlags(event, 0);
                    CGEventPost(HID_EVENT_TAP, event);
                    CFRelease(event);
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    }

    pub fn copy(text: &str) -> Result<(), String> {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let mut child = Command::new("pbcopy").stdin(Stdio::piped()).spawn().map_err(|e| format!("Clipboard: {e}"))?;
        child.stdin.take().ok_or("Clipboard: no input")?.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
        child.wait().map_err(|e| e.to_string())?;
        Ok(())
    }
}

// ---------------------------------------------------------------- elsewhere

#[cfg(not(any(windows, target_os = "macos")))]
mod imp {
    use super::Target;

    pub fn check_permission() -> Result<(), String> {
        Err("Typing for you works on Windows and macOS only.".into())
    }
    pub fn foreground() -> Option<Target> {
        None
    }
    pub fn check_reachable(_target: Target) -> Result<(), String> {
        Ok(())
    }
    pub fn modifiers_held() -> bool {
        false
    }
    pub fn type_text(_text: &str) -> Result<(), String> {
        check_permission()
    }
    pub fn copy(_text: &str) -> Result<(), String> {
        check_permission()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictation_is_one_plain_line() {
        assert_eq!(clean(" Hello,\n world.\r\n"), "Hello, world.");
        assert_eq!(clean("tab\there"), "tab here");
        assert_eq!(clean("Halo, apa kabar? 日本語も"), "Halo, apa kabar? 日本語も");
        assert_eq!(clean("\u{7}"), "");
    }
}
