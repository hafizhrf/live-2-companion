//! Screen capture for the brain: the monitor the user is working on, downscaled for Claude
//! (≤ 1568 px on the long edge, JPEG). Used by the "Look" hotkey and the MCP bridge.

use base64::Engine;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, RgbaImage};
use serde::Serialize;
use std::sync::OnceLock;
use xcap::{Monitor, Window};

/// Claude's recommended maximum image edge; larger images are downscaled server-side anyway.
const MAX_EDGE: u32 = 1568;
/// The focused window alone is enough for most questions, and smaller (an image costs about
/// width × height / 750 tokens, and it stays in the session).
const WINDOW_EDGE: u32 = 1280;
/// A window crop smaller than this (either side, px) is not worth it: the whole monitor instead.
const MIN_CROP: u32 = 200;
const JPEG_QUALITY: u8 = 78;
const THUMB_EDGE: u32 = 320;

pub struct Shot {
    pub jpeg_b64: String,
    pub thumb_b64: String,
    pub width: u32,
    pub height: u32,
    pub monitor: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveWindow {
    pub app: String,
    pub title: String,
    pub pid: u32,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Process id of the companion app itself; its windows (widget, chat) are never "the user's
/// window". The MCP bridge runs in a child process and receives the app's pid via `--app-pid`.
static APP_PID: OnceLock<u32> = OnceLock::new();

pub fn set_app_pid(pid: u32) {
    let _ = APP_PID.set(pid);
}

fn app_pid() -> u32 {
    APP_PID.get().copied().unwrap_or_else(std::process::id)
}

/// Shell/system surfaces that are never the window the user is working in.
const IGNORED_APPS: &[&str] = &[
    "Window Server", "Dock", "Control Center", "SystemUIServer", "Notification Center",
    "Spotlight", "WindowManager", "Wallpaper",
];

/// The user's focused window: frontmost window of the active app, skipping the companion's own
/// windows and system surfaces. If the companion itself is active (e.g. the user just clicked
/// her), falls back to the frontmost regular window of another app.
fn pick_active_window() -> Option<Window> {
    let windows = Window::all().ok()?;
    let own = app_pid();
    let usable = |w: &Window| {
        let app = w.app_name().unwrap_or_default();
        w.pid().map(|pid| pid != own).unwrap_or(false)
            && !app.is_empty()
            && !IGNORED_APPS.contains(&app.as_str())
            && !w.is_minimized().unwrap_or(false)
            && w.width().unwrap_or(0) >= 200
            && w.height().unwrap_or(0) >= 150
    };
    let focused = windows.iter().position(|w| usable(w) && w.is_focused().unwrap_or(false));
    let index = focused.or_else(|| windows.iter().position(usable))?;
    windows.into_iter().nth(index)
}

pub fn active_window() -> Option<ActiveWindow> {
    let w = pick_active_window()?;
    Some(ActiveWindow {
        app: w.app_name().unwrap_or_default(),
        title: w.title().unwrap_or_default(),
        pid: w.pid().unwrap_or_default(),
        x: w.x().unwrap_or_default(),
        y: w.y().unwrap_or_default(),
        width: w.width().unwrap_or_default(),
        height: w.height().unwrap_or_default(),
    })
}

/// Monitor of the user's active window, else the primary monitor.
fn active_monitor() -> Result<Monitor, String> {
    if let Some(m) = pick_active_window().and_then(|w| w.current_monitor().ok()) {
        return Ok(m);
    }
    let monitors = Monitor::all().map_err(|e| e.to_string())?;
    monitors
        .iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .or(monitors.first())
        .cloned()
        .ok_or_else(|| "no monitor found".to_string())
}

pub fn capture_active_monitor() -> Result<Shot, String> {
    let monitor = active_monitor()?;
    let name = monitor.friendly_name().or_else(|_| monitor.name()).unwrap_or_default();
    let image = monitor.capture_image().map_err(|e| {
        format!("screen capture failed ({e}). On macOS, allow Screen Recording for this app in System Settings → Privacy & Security.")
    })?;
    let full = fit(image, MAX_EDGE);
    let thumb = fit(full.clone(), THUMB_EDGE);
    Ok(Shot {
        width: full.width(),
        height: full.height(),
        jpeg_b64: encode_jpeg(&full)?,
        thumb_b64: encode_jpeg(&thumb)?,
        monitor: format!("monitor \"{name}\""),
    })
}

/// Just the user's focused window (≤ 1280 px), cut from its monitor's image, so windows above it
/// and GPU-drawn content look as on screen. Falls back to the whole monitor when the window is
/// not found or barely visible. `Shot.monitor` then says which it is.
pub fn capture_active_window() -> Result<Shot, String> {
    let Some(window) = pick_active_window() else { return capture_active_monitor() };
    let Ok(monitor) = window.current_monitor() else { return capture_active_monitor() };
    let image = monitor.capture_image().map_err(|e| format!("screen capture failed ({e})"))?;
    let (mx, my) = (monitor.x().unwrap_or_default(), monitor.y().unwrap_or_default());
    // The window's rectangle on this monitor's image (maximized windows reach a little past it).
    let (wx, wy) = (window.x().unwrap_or_default() - mx, window.y().unwrap_or_default() - my);
    let (ww, wh) = (window.width().unwrap_or_default() as i32, window.height().unwrap_or_default() as i32);
    let (iw, ih) = (image.width() as i32, image.height() as i32);
    let (left, top) = (wx.clamp(0, iw), wy.clamp(0, ih));
    let (right, bottom) = ((wx + ww).clamp(0, iw), (wy + wh).clamp(0, ih));
    let (cw, ch) = ((right - left).max(0) as u32, (bottom - top).max(0) as u32);
    if cw < MIN_CROP || ch < MIN_CROP {
        return capture_active_monitor();
    }
    let crop = image::imageops::crop_imm(&image, left as u32, top as u32, cw, ch).to_image();
    let full = fit(crop, WINDOW_EDGE);
    let thumb = fit(full.clone(), THUMB_EDGE);
    let name = format!("{} — window \"{}\"", window.app_name().unwrap_or_default(), window.title().unwrap_or_default());
    Ok(Shot {
        width: full.width(),
        height: full.height(),
        jpeg_b64: encode_jpeg(&full)?,
        thumb_b64: encode_jpeg(&thumb)?,
        monitor: name,
    })
}

/// An attachment (JPEG ≤ MAX_EDGE + thumbnail, base64) from any image, e.g. a snipped area.
pub fn attachment_from(image: RgbaImage) -> Result<(String, String), String> {
    let full = fit(image, MAX_EDGE);
    let thumb = fit(full.clone(), THUMB_EDGE);
    Ok((encode_jpeg(&full)?, encode_jpeg(&thumb)?))
}

/// Raw JPEG bytes at the given quality (the snip overlay's frozen frame).
pub fn jpeg_bytes(image: &RgbaImage, quality: u8) -> Result<Vec<u8>, String> {
    let rgb = DynamicImage::ImageRgba8(image.clone()).to_rgb8();
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, quality).encode_image(&rgb).map_err(|e| e.to_string())?;
    Ok(bytes)
}

pub(crate) fn fit(image: RgbaImage, max_edge: u32) -> RgbaImage {
    let (w, h) = image.dimensions();
    let long = w.max(h);
    if long <= max_edge {
        return image;
    }
    let scale = max_edge as f64 / long as f64;
    let (nw, nh) = (((w as f64) * scale).round() as u32, ((h as f64) * scale).round() as u32);
    image::imageops::resize(&image, nw.max(1), nh.max(1), FilterType::Triangle)
}

pub(crate) fn encode_jpeg(image: &RgbaImage) -> Result<String, String> {
    let rgb = DynamicImage::ImageRgba8(image.clone()).to_rgb8();
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, JPEG_QUALITY)
        .encode_image(&rgb)
        .map_err(|e| e.to_string())?;
    Ok(base64::engine::general_purpose::STANDARD.encode(bytes))
}
