//! The floating widget window: created at startup and on restore, destroyed on hibernate so the
//! webview processes (WebView2 / WebKit) exit and release RAM + GPU.

use crate::clickthrough::Geometry;
use crate::config::ConfigState;
use crate::hibernate::Service;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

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

pub struct WindowService;

impl Service for WindowService {
    fn name(&self) -> &'static str {
        "widget-window"
    }

    fn suspend(&self, app: &AppHandle) -> Result<(), String> {
        app.state::<Geometry>().clear(); // stops the cursor poller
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
