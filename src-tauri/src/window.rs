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
        (Some(x), Some(y)) => (x, y),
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
        builder = builder.additional_browser_args(&cfg.render.webview_args);
    }

    let window = builder.build()?;
    // Click-through until the frontend's hit-test says the cursor is over the character.
    let _ = window.set_ignore_cursor_events(true);
    Ok(window)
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
pub fn remember_position(app: &AppHandle, window: &WebviewWindow) {
    if let (Ok(pos), Ok(scale)) = (window.outer_position(), window.scale_factor()) {
        let logical = pos.to_logical::<f64>(scale);
        app.state::<ConfigState>().update(|c| {
            c.window.x = Some(logical.x);
            c.window.y = Some(logical.y);
        });
    }
}

pub fn reset_position(app: &AppHandle) {
    let cfg = app.state::<ConfigState>();
    cfg.update(|c| {
        c.window.x = None;
        c.window.y = None;
    });
    if let Some(window) = app.get_webview_window(MAIN) {
        let snapshot = cfg.snapshot();
        let (x, y) = default_position(app, snapshot.window.width, snapshot.window.height);
        let _ = window.set_position(tauri::LogicalPosition::new(x, y));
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
    let max_height = window
        .current_monitor()?
        .map(|m| m.work_area().size.height as f64 / m.scale_factor())
        .unwrap_or(2000.0)
        .max(MIN_HEIGHT);
    let height = height.unwrap_or(BASE_HEIGHT).clamp(MIN_HEIGHT, max_height).round();
    let width = (height * BASE_WIDTH / BASE_HEIGHT).round();

    let x = pos.x + (size.width - width) / 2.0;
    let y = pos.y + size.height - height;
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

/// macOS: turn the freshly built palette window into a non-activating, key-capable NSPanel.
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
                let _ = window.set_focus();
            }
        }
    });
}
const DETAIL_SIZE: (f64, f64) = (440.0, 600.0);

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

/// Open (or focus) the palette.
pub fn open_palette(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    if let Some(palette) = app.get_webview_window(PALETTE) {
        // Reused (macOS keeps the panel alive): move it to the active screen and reset its UI.
        if let Some((ax, ay, aw, ah)) = active_work_area(app) {
            let _ = palette.set_position(tauri::LogicalPosition::new(ax + (aw - PALETTE_WIDTH) / 2.0, ay + ah * 0.18));
        }
        let _ = palette.emit_to(PALETTE, "palette:show", ());
        focus_palette(app, &palette);
        return Ok(palette);
    }
    let (x, y) = match active_work_area(app) {
        Some((ax, ay, aw, ah)) => (ax + (aw - PALETTE_WIDTH) / 2.0, ay + ah * 0.18),
        None => (200.0, 160.0),
    };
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
        let args = app.state::<ConfigState>().snapshot().render.webview_args;
        builder = builder.additional_browser_args(&args);
    }
    let palette = builder.build()?;
    #[cfg(target_os = "macos")]
    make_palette_panel(app);
    #[cfg(not(target_os = "macos"))]
    focus_palette(app, &palette);
    Ok(palette)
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
        let args = app.state::<ConfigState>().snapshot().render.webview_args;
        builder = builder.additional_browser_args(&args);
    }
    let detail = builder.build()?;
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
    let y = (pos.y + size.height).min(bottom) - h;
    (x.clamp(left, (right - w).max(left)), y.clamp(top, (bottom - h).max(top)))
}

/// Run `f` (a screen capture) with the palette/detail windows hidden so they are not in the shot.
pub fn with_ui_hidden<T>(app: &AppHandle, f: impl FnOnce() -> T) -> T {
    let hidden: Vec<WebviewWindow> = [PALETTE, DETAIL]
        .iter()
        .filter_map(|label| app.get_webview_window(label))
        .filter(|w| w.is_visible().unwrap_or(false))
        .collect();
    for w in &hidden {
        let _ = w.hide();
    }
    if !hidden.is_empty() {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    let out = f();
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
            remember_position(app, &window);
            window.destroy().map_err(|e| e.to_string())?;
        }
        app.state::<ConfigState>().flush();
        Ok(())
    }

    fn resume(&self, app: &AppHandle) -> Result<(), String> {
        create(app).map(|_| ()).map_err(|e| e.to_string())
    }
}
