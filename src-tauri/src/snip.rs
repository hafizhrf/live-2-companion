//! Snip (Ctrl+Shift+S): freeze the monitor under the cursor, let the user drag a rectangle on a
//! fullscreen overlay, then attach that area to the next question and open the ask palette so
//! they can add context before sending. The frozen frame lives only in memory.
//! In translate mode (translate.rs) the selected area is translated in place instead.

use crate::brain::Brain;
use crate::screen;
use crate::window;
use image::RgbaImage;
use std::sync::Mutex;
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Shortcut};

/// Esc cancels from anywhere while the overlay is open (the overlay may not have focus after
/// the user touched Huohuo, who stays usable on top of it).
fn escape() -> Shortcut {
    Shortcut::new(None, Code::Escape)
}

pub fn is_active(app: &AppHandle) -> bool {
    app.get_webview_window(SNIP).is_some()
}

/// The global Esc pressed: cancel if a snip is open. Returns true when it was handled.
pub fn on_shortcut(app: &AppHandle, shortcut: &Shortcut) -> bool {
    if *shortcut != escape() || !is_active(app) {
        return false;
    }
    FROZEN.lock().unwrap().take();
    close_overlay(app);
    true
}

pub const SNIP: &str = "snip";

/// The frozen screenshot the overlay shows (full resolution of its monitor).
static FROZEN: Mutex<Option<RgbaImage>> = Mutex::new(None);
/// The snipped monitor's origin and size (physical px), and whether this snip translates.
static MONITOR: Mutex<(i32, i32, u32, u32)> = Mutex::new((0, 0, 1, 1));
static TRANSLATE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Pick an area to translate (the translate hotkey).
pub fn start_translate(app: &AppHandle) -> Result<(), String> {
    start_mode(app, true)
}

/// Start a snip: capture the monitor under the cursor and cover it with the selection overlay.
pub fn start(app: &AppHandle) -> Result<(), String> {
    start_mode(app, false)
}

fn start_mode(app: &AppHandle, translate: bool) -> Result<(), String> {
    if app.get_webview_window(SNIP).is_some() {
        return Ok(()); // already selecting
    }
    // One overlay at a time (they share the global Esc).
    crate::translate::close(app);
    TRANSLATE.store(translate, std::sync::atomic::Ordering::SeqCst);
    let cursor = app.cursor_position().map_err(|e| e.to_string())?;
    let (cx, cy) = (cursor.x.round() as i32, cursor.y.round() as i32);
    let image = window::with_ui_hidden(app, || {
        xcap::Monitor::from_point(cx, cy)
            .and_then(|m| m.capture_image())
            .map_err(|e| format!("Screen capture failed ({e})."))
    })?;
    *FROZEN.lock().unwrap() = Some(image);

    // The overlay covers exactly that monitor (physical px: correct with mixed scaling).
    let monitor = app
        .monitor_from_point(cursor.x, cursor.y)
        .map_err(|e| e.to_string())?
        .or(app.primary_monitor().map_err(|e| e.to_string())?)
        .ok_or("No monitor found.")?;
    *MONITOR.lock().unwrap() = (monitor.position().x, monitor.position().y, monitor.size().width, monitor.size().height);
    let page = if translate { "snip.html?translate" } else { "snip.html" };
    let builder = WebviewWindowBuilder::new(app, SNIP, WebviewUrl::App(page.into()))
        .title("Snip")
        .decorations(false)
        .shadow(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(true)
        .visible(false); // shown by the page once the frozen frame is drawn
    #[cfg(windows)]
    let builder = builder.additional_browser_args(&window::browser_args(app));
    let overlay = builder.build().map_err(|e| e.to_string())?;
    let _ = overlay.set_position(PhysicalPosition::new(monitor.position().x, monitor.position().y));
    let _ = overlay.set_size(PhysicalSize::new(monitor.size().width, monitor.size().height));
    Ok(())
}

/// The frozen frame for the overlay (JPEG bytes).
#[tauri::command]
pub fn snip_image() -> Result<tauri::ipc::Response, String> {
    let frozen = FROZEN.lock().unwrap();
    let image = frozen.as_ref().ok_or("Nothing to snip.")?;
    screen::jpeg_bytes(image, 92).map(tauri::ipc::Response::new)
}

/// The page has drawn the frame: show the overlay and take focus.
#[tauri::command]
pub fn snip_ready(app: AppHandle) {
    if let Some(overlay) = app.get_webview_window(SNIP) {
        let _ = overlay.show();
        let _ = overlay.set_focus();
        // Huohuo stays alive above the overlay: animated, draggable, clickable — even when the
        // overlay is clicked (and activated) to start a selection.
        window::raise_widget(&app);
        if let Some(widget) = app.get_webview_window(window::MAIN) {
            window::stay_below_window(&overlay.as_ref().window(), &widget.as_ref().window());
        }
        let _ = app.global_shortcut().register(escape());
    }
}

/// Attach the selected area (fractions 0..1 of the frame) and open the palette for context.
#[tauri::command]
pub async fn snip_finish(app: AppHandle, x: f64, y: f64, w: f64, h: f64) -> Result<(), String> {
    let image = FROZEN.lock().unwrap().take().ok_or("Nothing to snip.")?;
    close_overlay(&app);
    let (iw, ih) = (image.width() as f64, image.height() as f64);
    let left = (x.clamp(0.0, 1.0) * iw).floor() as u32;
    let top = (y.clamp(0.0, 1.0) * ih).floor() as u32;
    let width = ((w.clamp(0.0, 1.0) * iw).ceil() as u32).clamp(1, image.width() - left.min(image.width() - 1));
    let height = ((h.clamp(0.0, 1.0) * ih).ceil() as u32).clamp(1, image.height() - top.min(image.height() - 1));
    let crop = image::imageops::crop_imm(&image, left, top, width, height).to_image();
    if TRANSLATE.load(std::sync::atomic::Ordering::SeqCst) {
        // The area on screen (physical px): the frame may differ in size from the monitor.
        let (mx, my, mw, _) = *MONITOR.lock().unwrap();
        let scale = mw as f64 / iw.max(1.0);
        let region = crate::translate::Region {
            x: mx + (left as f64 * scale).round() as i32,
            y: my + (top as f64 * scale).round() as i32,
            w: (width as f64 * scale).round() as u32,
            h: (height as f64 * scale).round() as u32,
        };
        crate::translate::run(&app, crop, region);
        return Ok(());
    }
    let (jpeg_b64, thumb_b64) = screen::attachment_from(crop)?;
    app.state::<Brain>().set_attachment(&app, jpeg_b64, thumb_b64, crate::brain::ATTACH_SCREENSHOT);
    window::open_palette(&app).map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn snip_cancel(app: AppHandle) {
    FROZEN.lock().unwrap().take();
    close_overlay(&app);
}

fn close_overlay(app: &AppHandle) {
    let _ = app.global_shortcut().unregister(escape());
    if let Some(overlay) = app.get_webview_window(SNIP) {
        let _ = overlay.destroy();
    }
}
