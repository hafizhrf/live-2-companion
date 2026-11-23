//! The floating widget window: created at startup and on restore, destroyed on hibernate so the
//! webview processes (WebView2 / WebKit) exit and release RAM + GPU.

use crate::clickthrough::Geometry;
use crate::config::ConfigState;
use crate::hibernate::Service;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

pub const MAIN: &str = "main";

pub fn create(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    if let Some(existing) = app.get_webview_window(MAIN) {
        return Ok(existing);
    }
    let cfg = app.state::<ConfigState>().snapshot();
    let (width, height) = (cfg.window.width, cfg.window.height);
    let (x, y) = match (cfg.window.x, cfg.window.y) {
        (Some(x), Some(y)) if on_some_monitor(app, x, y, width, height) => (x, y),
        _ => default_position(app, width, height),
    };

    #[allow(unused_mut)]
    let mut builder = WebviewWindowBuilder::new(app, MAIN, WebviewUrl::App("index.html".into()))
        .title("Live2Companion")
        .inner_size(width, height)
        .position(x, y)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        // Shown by the frontend (`widget_ready`) once the model is on screen — no blank flash.
        .visible(false);

    #[cfg(target_os = "macos")]
    {
        builder = builder.accept_first_mouse(true);
    }
    #[cfg(windows)]
    {
        builder = builder.additional_browser_args(&browser_args(app));
    }

    let window = builder.build()?;
    // Back on the monitor she was on (still hidden, so this does not flash).
    if let Some(pos) = saved_on_monitor(app, &cfg.window) {
        let _ = window.set_position(pos);
    }
    // Click-through until the frontend's hit-test says the cursor is over the character.
    let _ = window.set_ignore_cursor_events(true);
    Ok(window)
}

/// WebView2 browser arguments. Every window must use exactly the same ones: WebView2 shares one
/// browser process per user-data folder and refuses to create a webview with different options
/// (HRESULT 0x8007139F).
#[cfg(windows)]
pub(crate) fn browser_args(app: &AppHandle) -> String {
    let base = app.state::<ConfigState>().snapshot().render.webview_args;
    // Her voice starts without a click on the page (hotkey questions): allow autoplay.
    format!("{base} --autoplay-policy=no-user-gesture-required").trim().to_string()
}

/// Keep the widget right below the taskbar in the z-order. Both are topmost windows, so whichever
/// was clicked last would win and clicking or dragging her would cover the taskbar.
///
/// On Windows the window is subclassed: every z-order change (click/activation, drag, topmost
/// refresh) is rewritten *before* it happens to "insert right below the taskbar", so she never
/// shows above it, not even for a frame. Must run on the thread that owns the window (main).
pub fn stay_below_taskbar(window: &tauri::Window) {
    stay_below(window, None);
}

/// Like [`stay_below_taskbar`], but right below another window (`above`), e.g. the snip
/// overlay stays below Huohuo even when clicked.
pub fn stay_below_window(window: &tauri::Window, above: &tauri::Window) {
    #[cfg(windows)]
    if let Ok(h) = above.hwnd() {
        stay_below(window, Some(h.0 as usize));
    }
    #[cfg(not(windows))]
    let _ = (window, above);
}

fn stay_below(window: &tauri::Window, above: Option<usize>) {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::Shell::SetWindowSubclass;
        use windows::Win32::UI::WindowsAndMessaging::{
            SetWindowPos, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE,
        };
        let Ok(hwnd) = window.hwnd() else { return };
        let hwnd = HWND(hwnd.0);
        let data = above.unwrap_or(0);
        unsafe {
            // Same id again just updates the existing subclass (and its target).
            let _ = SetWindowSubclass(hwnd, Some(taskbar::below_taskbar_proc), taskbar::SUBCLASS_ID, data);
            if let Some(target) = taskbar::target(data) {
                let _ = SetWindowPos(
                    hwnd,
                    Some(target),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                );
            }
        }
    }
    #[cfg(not(windows))]
    let _ = (window, above);
}

#[cfg(windows)]
mod taskbar {
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::Shell::DefSubclassProc;
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SWP_NOZORDER, WINDOWPOS, WM_WINDOWPOSCHANGING};

    pub const SUBCLASS_ID: usize = 0x4C32_4354; // "L2CT"

    pub fn find() -> Option<HWND> {
        unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).ok() }
    }

    /// The window to stay right below: the one in the subclass data, or else the taskbar.
    pub fn target(data: usize) -> Option<HWND> {
        if data != 0 { Some(HWND(data as *mut core::ffi::c_void)) } else { find() }
    }

    pub unsafe extern "system" fn below_taskbar_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        data: usize,
    ) -> LRESULT {
        if msg == WM_WINDOWPOSCHANGING && lparam.0 != 0 {
            let pos = unsafe { &mut *(lparam.0 as *mut WINDOWPOS) };
            if (pos.flags & SWP_NOZORDER).0 == 0 {
                if let Some(target) = target(data) {
                    if target != hwnd {
                        pos.hwndInsertAfter = target; // still in the topmost band, just under it
                    }
                }
            }
        }
        unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
    }
}

/// Whether a saved position still shows her: the middle of the window is on some monitor (e.g.
/// not after that monitor was unplugged). Parking her low, partly behind the taskbar, is fine.
fn on_some_monitor(app: &AppHandle, x: f64, y: f64, width: f64, height: f64) -> bool {
    let (cx, cy) = (x + width / 2.0, y + height / 2.0);
    app.available_monitors().unwrap_or_default().iter().any(|m| {
        let s = m.scale_factor();
        let (mx, my) = (m.position().x as f64 / s, m.position().y as f64 / s);
        let (mw, mh) = (m.size().width as f64 / s, m.size().height as f64 / s);
        cx >= mx && cx <= mx + mw && cy >= my && cy <= my + mh
    })
}

/// Bottom-right corner of the primary monitor's work area (logical px).
pub fn default_position(app: &AppHandle, width: f64, height: f64) -> (f64, f64) {
    match app.primary_monitor() {
        Ok(Some(monitor)) => {
            let scale = monitor.scale_factor();
            let area = monitor.work_area();
            let x = (area.position.x as f64 + area.size.width as f64) / scale - width - 16.0;
            let y = (area.position.y as f64 + area.size.height as f64) / scale - height;
            (x.max(0.0), y.max(0.0))
        }
        _ => (100.0, 100.0),
    }
}

/// Store the window's current logical position in the config (flushed later).
pub fn remember_position(app: &AppHandle, window: &tauri::Window) {
    let (Ok(pos), Ok(scale)) = (window.outer_position(), window.scale_factor()) else { return };
    let logical = pos.to_logical::<f64>(scale);
    let monitor = window.current_monitor().ok().flatten().map(|m| {
        let s = m.scale_factor();
        let name = m.name().cloned().unwrap_or_default();
        (name, (pos.x - m.position().x) as f64 / s, (pos.y - m.position().y) as f64 / s)
    });
    app.state::<ConfigState>().update(|c| {
        c.window.x = Some(logical.x);
        c.window.y = Some(logical.y);
        if let Some((name, rx, ry)) = monitor {
            c.window.monitor = Some(name);
            c.window.rel_x = Some(rx);
            c.window.rel_y = Some(ry);
        }
    });
}

/// The saved spot on the saved monitor, in physical px, if that monitor is still connected and
/// the middle of the window would be on it.
fn saved_on_monitor(app: &AppHandle, w: &crate::config::WindowCfg) -> Option<tauri::PhysicalPosition<i32>> {
    let (name, rx, ry) = (w.monitor.as_ref()?, w.rel_x?, w.rel_y?);
    let monitors = app.available_monitors().ok()?;
    let m = monitors.iter().find(|m| m.name() == Some(name))?;
    let s = m.scale_factor();
    let (mx, my) = (m.position().x as f64, m.position().y as f64);
    let (x, y) = (mx + rx * s, my + ry * s);
    let (cx, cy) = (x + w.width * s / 2.0, y + w.height * s / 2.0);
    let (mw, mh) = (m.size().width as f64, m.size().height as f64);
    (cx >= mx && cx <= mx + mw && cy >= my && cy <= my + mh)
        .then(|| tauri::PhysicalPosition::new(x.round() as i32, y.round() as i32))
}

/// Back to the bottom-right corner of the monitor she is on now.
pub fn reset_position(app: &AppHandle) {
    let Some(window) = app.get_webview_window(MAIN) else {
        app.state::<ConfigState>().update(|c| {
            c.window.x = None;
            c.window.y = None;
            c.window.monitor = None;
        });
        return;
    };
    let size = app.state::<ConfigState>().snapshot().window;
    match window.current_monitor() {
        Ok(Some(m)) => {
            let (s, a) = (m.scale_factor(), m.work_area());
            let x = a.position.x as f64 + a.size.width as f64 - (size.width + 16.0) * s;
            let y = a.position.y as f64 + a.size.height as f64 - size.height * s;
            let _ = window.set_position(tauri::PhysicalPosition::new(x.round() as i32, y.round() as i32));
        }
        _ => {
            let (x, y) = default_position(app, size.width, size.height);
            let _ = window.set_position(tauri::LogicalPosition::new(x, y));
        }
    }
}

/// Default widget size (logical px); the aspect ratio is kept when resizing.
const BASE_WIDTH: f64 = 380.0;
const BASE_HEIGHT: f64 = 600.0;
const MIN_HEIGHT: f64 = 240.0;

/// Resize the widget to `height` logical px (width follows the default aspect ratio), keeping
/// her feet where they are: the bottom-center of the window stays put. `None` = default size.
/// Returns the applied height.
pub fn resize_widget(app: &AppHandle, height: Option<f64>) -> tauri::Result<f64> {
    let Some(window) = app.get_webview_window(MAIN) else {
        return Ok(app.state::<ConfigState>().snapshot().window.height);
    };
    let scale = window.scale_factor()?;
    let pos = window.outer_position()?.to_logical::<f64>(scale);
    let size = window.inner_size()?.to_logical::<f64>(scale);
    // Work area (screen minus taskbar) of her monitor, in logical px.
    let area = window.current_monitor()?.map(|m| {
        let (s, a) = (m.scale_factor(), m.work_area());
        (
            a.position.x as f64 / s,
            a.position.y as f64 / s,
            a.size.width as f64 / s,
            a.size.height as f64 / s,
        )
    });
    let max_height = area.map_or(2000.0, |(_, _, _, h)| h).max(MIN_HEIGHT);
    let height = height.unwrap_or(BASE_HEIGHT).clamp(MIN_HEIGHT, max_height).round();
    let width = (height * BASE_WIDTH / BASE_HEIGHT).round();

    // Feet stay where they are (bottom-center)...
    let mut x = pos.x + (size.width - width) / 2.0;
    let mut y = pos.y + size.height - height;
    // ...but never sink behind the taskbar / off the bottom (shrinking her near the bottom would
    // otherwise hide her completely), and at least half of her stays on screen sideways.
    if let Some((ax, ay, aw, ah)) = area {
        y = y.min(ay + ah - height).max(ay);
        x = x.clamp(ax - width / 2.0, ax + aw - width / 2.0);
    }
    window.set_size(tauri::LogicalSize::new(width, height))?;
    window.set_position(tauri::LogicalPosition::new(x, y))?;
    app.state::<ConfigState>().update(|c| {
        c.window.width = width;
        c.window.height = height;
        c.window.x = Some(x);
        c.window.y = Some(y);
    });
    Ok(height)
}

// ---------------------------------------------------------------- palette + detail windows
//
// - palette: a light, Spotlight/Cmd+P-like input bar at the top-center of the screen. Huohuo
//   answers in her speech bubble; the palette closes after sending.
// - detail:  the conversation history with the long-form answers (markdown), opened on demand.

pub const PALETTE: &str = "palette";
pub const DETAIL: &str = "detail";
/// Logical width of the palette window (the frontend resizes the height to its content).
const PALETTE_WIDTH: f64 = 640.0;

// macOS: the app has no Dock icon (Accessory policy), so a regular window can't reliably take
// keyboard focus from the active app (macOS 14+ ignores activateIgnoringOtherApps). Like
// Spotlight/Raycast, the palette becomes a non-activating NSPanel that can still be key.
#[cfg(target_os = "macos")]
mod mac {
    tauri_nspanel::tauri_panel! {
        panel!(PalettePanel {
            config: {
                can_become_key_window: true,
                is_floating_panel: true
            }
        })
    }
}

/// Give the palette keyboard focus (see `mac` above).
/// AppKit panel calls must run on the main thread (callers are often worker threads).
fn focus_palette(app: &AppHandle, palette: &WebviewWindow) {
    #[cfg(target_os = "macos")]
    {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            use tauri_nspanel::ManagerExt;
            if let Ok(panel) = handle.get_webview_panel(PALETTE) {
                panel.show_and_make_key();
            } else if let Some(window) = handle.get_webview_window(PALETTE) {
                let _ = window.show();
                let _ = window.set_focus();
            }
        });
        let _ = palette;
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        let _ = palette.show();
        let _ = palette.set_focus();
    }
}

/// macOS: turn the freshly built palette window (still hidden, never key) into a
/// non-activating, key-capable NSPanel, then show it.
#[cfg(target_os = "macos")]
fn make_palette_panel(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        use tauri_nspanel::objc2_app_kit::NSWindowStyleMask;
        use tauri_nspanel::{CollectionBehavior, WebviewWindowExt};
        let Some(window) = handle.get_webview_window(PALETTE) else { return };
        match window.to_panel::<mac::PalettePanel>() {
            Ok(panel) => {
                if let Err(e) = panel.add_style_mask(NSWindowStyleMask::NonactivatingPanel) {
                    eprintln!("[palette] non-activating style failed: {e:?}");
                }
                panel.set_collection_behavior(
                    CollectionBehavior::new().can_join_all_spaces().full_screen_auxiliary().value(),
                );
                panel.show_and_make_key();
            }
            Err(e) => {
                eprintln!("[palette] could not convert to NSPanel: {e}");
                let _ = window.show();
                let _ = window.set_focus();
            }
        }
    });
}
const DETAIL_SIZE: (f64, f64) = (460.0, 640.0);

/// Work area (logical x, y, w, h) of the monitor under the cursor, else the primary monitor.
fn active_work_area(app: &AppHandle) -> Option<(f64, f64, f64, f64)> {
    let monitor = app
        .cursor_position()
        .ok()
        .and_then(|p| app.monitor_from_point(p.x, p.y).ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten())?;
    let s = monitor.scale_factor();
    let area = monitor.work_area();
    Some((
        area.position.x as f64 / s,
        area.position.y as f64 / s,
        area.size.width as f64 / s,
        area.size.height as f64 / s,
    ))
}

/// Work area (logical px) of the monitor the palette was opened on; it stays there while open.
static PALETTE_AREA: std::sync::Mutex<Option<(f64, f64, f64, f64)>> = std::sync::Mutex::new(None);
/// Gap between a bottom palette and the taskbar.
const PALETTE_BOTTOM_GAP: f64 = 24.0;

/// Where the palette goes for a given height: top center (Spotlight-like) or just above the
/// taskbar, per `palette.position`.
fn palette_spot(app: &AppHandle, height: f64) -> (f64, f64) {
    let area = *PALETTE_AREA.lock().unwrap();
    let Some((ax, ay, aw, ah)) = area else { return (200.0, 160.0) };
    let x = ax + (aw - PALETTE_WIDTH) / 2.0;
    let y = match app.state::<ConfigState>().snapshot().palette.position {
        crate::config::PalettePosition::Top => ay + ah * 0.18,
        crate::config::PalettePosition::Bottom => ay + ah - height - PALETTE_BOTTOM_GAP,
    };
    (x, y.max(ay))
}

/// The palette page reports its content height: resize it, growing away from its anchored edge
/// (downward at the top, upward at the bottom).
pub fn fit_palette(app: &AppHandle, height: f64) {
    let Some(palette) = app.get_webview_window(PALETTE) else { return };
    let _ = palette.set_size(tauri::LogicalSize::new(PALETTE_WIDTH, height));
    let (x, y) = palette_spot(app, height);
    let _ = palette.set_position(tauri::LogicalPosition::new(x, y));
}

/// Current logical height of the palette window (for placing it before the page resizes it).
fn palette_height(palette: &WebviewWindow) -> f64 {
    match (palette.inner_size(), palette.scale_factor()) {
        (Ok(size), Ok(scale)) => size.to_logical::<f64>(scale).height,
        _ => 120.0,
    }
}

/// Open (or focus) the palette.
pub fn open_palette(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    *PALETTE_AREA.lock().unwrap() = active_work_area(app);
    if let Some(palette) = app.get_webview_window(PALETTE) {
        // Reused (macOS keeps the panel alive): move it to the active screen and reset its UI.
        let (x, y) = palette_spot(app, palette_height(&palette));
        let _ = palette.set_position(tauri::LogicalPosition::new(x, y));
        let _ = palette.emit_to(PALETTE, "palette:show", ());
        focus_palette(app, &palette);
        return Ok(palette);
    }
    let (x, y) = palette_spot(app, 120.0);
    #[allow(unused_mut)]
    let mut builder = WebviewWindowBuilder::new(app, PALETTE, WebviewUrl::App("palette.html".into()))
        .title("Ask Huohuo")
        .inner_size(PALETTE_WIDTH, 120.0)
        .position(x, y)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .skip_taskbar(true)
        .resizable(false)
        .focused(true);
    #[cfg(windows)]
    {
        builder = builder.additional_browser_args(&browser_args(app));
    }
    // Windows: hidden until the page has drawn itself (`palette_ready`), so its entrance animation
    // plays on a visible window instead of before WebView2's first paint.
    #[cfg(not(target_os = "macos"))]
    {
        builder = builder.visible(false);
    }
    // macOS: hidden and unfocused until it has become an NSPanel. A window that was already key
    // is observed by AppKit (Touch Bar responder tracking, KVO); swapping its class afterwards
    // breaks that observation, and the exception AppKit then throws inside the display cycle
    // freezes every window of the app while WebKit keeps queueing frames (tens of GB of GPU
    // memory within minutes).
    #[cfg(target_os = "macos")]
    {
        builder = builder.visible(false).focused(false);
    }
    let palette = builder.build()?;
    #[cfg(target_os = "macos")]
    make_palette_panel(app);
    #[cfg(not(target_os = "macos"))]
    {
        // Safety net: shown anyway if the page never reports in.
        let app = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            if let Some(p) = app.get_webview_window(PALETTE) {
                if !p.is_visible().unwrap_or(true) {
                    eprintln!("[palette] page did not report ready; showing it anyway");
                    focus_palette(&app, &p);
                }
            }
        });
    }
    Ok(palette)
}

/// The palette page is ready to be seen. Windows: show and focus it now (it was built hidden).
/// macOS: the NSPanel is already shown by `open_palette` (showing it from here could race the
/// panel conversion, see above).
pub fn palette_ready(app: &AppHandle) {
    #[cfg(not(target_os = "macos"))]
    if let Some(palette) = app.get_webview_window(PALETTE) {
        focus_palette(app, &palette);
    }
    #[cfg(target_os = "macos")]
    let _ = app;
}

pub fn toggle_palette(app: &AppHandle) -> tauri::Result<()> {
    let visible = app
        .get_webview_window(PALETTE)
        .map(|p| p.is_visible().unwrap_or(false))
        .unwrap_or(false);
    if visible {
        close_palette(app);
        Ok(())
    } else {
        open_palette(app).map(|_| ())
    }
}

/// Close the palette. On macOS the NSPanel is only hidden (destroying a window whose class was
/// swapped to NSPanel raises an AppKit exception); it is reused on the next open.
pub fn close_palette(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            use tauri_nspanel::ManagerExt;
            match handle.get_webview_panel(PALETTE) {
                Ok(panel) => panel.hide(),
                Err(_) => {
                    if let Some(palette) = handle.get_webview_window(PALETTE) {
                        let _ = palette.hide();
                    }
                }
            }
        });
    }
    #[cfg(not(target_os = "macos"))]
    if let Some(palette) = app.get_webview_window(PALETTE) {
        let _ = palette.destroy();
    }
}

/// Open (or focus) the conversation detail window next to the widget.
pub fn open_detail(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    if let Some(detail) = app.get_webview_window(DETAIL) {
        let _ = detail.show();
        let _ = detail.set_focus();
        return Ok(detail);
    }
    let (w, h) = DETAIL_SIZE;
    let (x, y) = beside_widget(app, w, h);
    #[allow(unused_mut)]
    let mut builder = WebviewWindowBuilder::new(app, DETAIL, WebviewUrl::App("detail.html".into()))
        .title("Huohuo — Conversation")
        .inner_size(w, h)
        .min_inner_size(340.0, 320.0)
        .position(x, y)
        .resizable(true)
        .focused(true);
    #[cfg(windows)]
    {
        builder = builder.additional_browser_args(&browser_args(app));
    }
    let detail = builder.build()?;
    // `inner_size` excludes the title bar and borders: now that the real outer size is known,
    // place it again so the whole window clears the taskbar.
    if let (Ok(outer), Ok(scale)) = (detail.outer_size(), detail.scale_factor()) {
        let outer = outer.to_logical::<f64>(scale);
        let (x, y) = beside_widget(app, outer.width, outer.height);
        let _ = detail.set_position(tauri::LogicalPosition::new(x, y));
    }
    let _ = detail.set_focus();
    Ok(detail)
}

pub fn close_detail(app: &AppHandle) {
    if let Some(detail) = app.get_webview_window(DETAIL) {
        let _ = detail.destroy();
    }
}

/// Left of the widget (or right if there is no room), bottoms aligned, kept inside the work area
/// of the widget's monitor (the widget itself may hang off-screen).
fn beside_widget(app: &AppHandle, w: f64, h: f64) -> (f64, f64) {
    let Some(main) = app.get_webview_window(MAIN) else { return (100.0, 100.0) };
    let (Ok(pos), Ok(size), Ok(scale)) = (main.outer_position(), main.outer_size(), main.scale_factor()) else {
        return (100.0, 100.0);
    };
    let pos = pos.to_logical::<f64>(scale);
    let size = size.to_logical::<f64>(scale);
    let (mut left, mut top, mut right, mut bottom) = (0.0, 0.0, f64::MAX, f64::MAX);
    if let Ok(Some(monitor)) = main.current_monitor() {
        let s = monitor.scale_factor();
        let area = monitor.work_area();
        left = area.position.x as f64 / s;
        top = area.position.y as f64 / s;
        right = left + area.size.width as f64 / s;
        bottom = top + area.size.height as f64 / s;
    }
    let x = if pos.x - w - 8.0 >= left { pos.x - w - 8.0 } else { pos.x + size.width + 8.0 };
    // Bottoms aligned with her feet, but a little above the taskbar.
    let y = (pos.y + size.height).min(bottom - 8.0) - h;
    (x.clamp(left, (right - w).max(left)), y.clamp(top, (bottom - 8.0 - h).max(top)))
}

/// Run `f` (a screen capture) with the palette/detail windows hidden so they are not in the shot.
/// Leave the widget out of screen captures (it stays visible on screen), Windows 10 2004+.
fn exclude_widget_from_capture(app: &AppHandle, exclude: bool) -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE};
        let Some(Ok(hwnd)) = app.get_webview_window(MAIN).map(|w| w.hwnd()) else { return false };
        let affinity = if exclude { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
        unsafe { SetWindowDisplayAffinity(HWND(hwnd.0), affinity) }.is_ok()
    }
    #[cfg(not(windows))]
    {
        let _ = (app, exclude);
        false
    }
}

/// Put the widget back on top of other always-on-top windows (e.g. the snip overlay), still
/// right below the taskbar.
pub fn raise_widget(app: &AppHandle) {
    if let Some(widget) = app.get_webview_window(MAIN) {
        stay_below_taskbar(&widget.as_ref().window());
    }
}

pub fn with_ui_hidden<T>(app: &AppHandle, f: impl FnOnce() -> T) -> T {
    let hidden: Vec<WebviewWindow> = [PALETTE, DETAIL]
        .iter()
        .filter_map(|label| app.get_webview_window(label))
        .filter(|w| w.is_visible().unwrap_or(false))
        .collect();
    for w in &hidden {
        let _ = w.hide();
    }
    // She stays on screen (no flicker) but is left out of our own screenshots.
    let excluded = exclude_widget_from_capture(app, true);
    if !hidden.is_empty() {
        std::thread::sleep(std::time::Duration::from_millis(200));
    } else if excluded {
        std::thread::sleep(std::time::Duration::from_millis(80)); // let DWM apply it
    }
    let out = f();
    if excluded {
        exclude_widget_from_capture(app, false);
    }
    for w in hidden.iter().rev() {
        let _ = w.show();
    }
    if let Some(palette) = hidden.iter().find(|w| w.label() == PALETTE) {
        focus_palette(app, palette);
    }
    out
}

pub struct WindowService;

impl Service for WindowService {
    fn name(&self) -> &'static str {
        "widget-window"
    }

    fn suspend(&self, app: &AppHandle) -> Result<(), String> {
        app.state::<Geometry>().clear(); // stops the cursor poller
        close_palette(app);
        close_detail(app);
        if let Some(window) = app.get_webview_window(MAIN) {
            remember_position(app, &window.as_ref().window());
            window.destroy().map_err(|e| e.to_string())?;
        }
        app.state::<ConfigState>().flush();
        Ok(())
    }

    fn resume(&self, app: &AppHandle) -> Result<(), String> {
        create(app).map(|_| ()).map_err(|e| e.to_string())
    }
}
