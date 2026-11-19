//! Global cursor poller for dynamic click-through and eye tracking.
//!
//! While the window ignores cursor events the webview gets no mouse input, so the core polls the
//! global cursor (30 Hz) and sends its window-local CSS position to the frontend. The frontend
//! samples the pixel alpha under it and toggles `setIgnoreCursorEvents` accordingly.
//!
//! The window's position/scale are cached in [`Geometry`] (updated from window events) so each
//! tick costs a single `cursor_position()` call. While there is no visible widget (hibernated or
//! still loading) the loop idles at 4 Hz doing nothing.

use crate::window::MAIN;
use serde::Serialize;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewWindow};

#[derive(Clone, Copy)]
struct Geo {
    x: f64,
    y: f64,
    scale: f64,
}

/// Cached outer position + scale factor of the visible widget window.
#[derive(Default)]
pub struct Geometry(Mutex<Option<Geo>>);

impl Geometry {
    /// Read the window's geometry and start tracking (call once it is visible).
    pub fn track(&self, window: &WebviewWindow) {
        if let (Ok(pos), Ok(scale)) = (window.outer_position(), window.scale_factor()) {
            *self.0.lock().unwrap() = Some(Geo { x: pos.x as f64, y: pos.y as f64, scale });
        }
    }

    pub fn moved(&self, pos: PhysicalPosition<i32>) {
        if let Some(geo) = self.0.lock().unwrap().as_mut() {
            geo.x = pos.x as f64;
            geo.y = pos.y as f64;
        }
    }

    pub fn rescaled(&self, scale: f64) {
        if let Some(geo) = self.0.lock().unwrap().as_mut() {
            geo.scale = scale;
        }
    }

    pub fn clear(&self) {
        *self.0.lock().unwrap() = None;
    }

    fn get(&self) -> Option<Geo> {
        *self.0.lock().unwrap()
    }
}

#[derive(Clone, Copy, PartialEq, Serialize)]
struct CursorPayload {
    x: i32,
    y: i32,
}

pub fn spawn(app: AppHandle) {
    std::thread::Builder::new()
        .name("cursor-poller".into())
        .spawn(move || {
            let mut last: Option<CursorPayload> = None;
            loop {
                let Some(geo) = app.state::<Geometry>().get() else {
                    last = None;
                    std::thread::sleep(Duration::from_millis(250));
                    continue;
                };
                if let Ok(cursor) = app.cursor_position() {
                    let payload = CursorPayload {
                        x: ((cursor.x - geo.x) / geo.scale).round() as i32,
                        y: ((cursor.y - geo.y) / geo.scale).round() as i32,
                    };
                    if last != Some(payload) {
                        let _ = app.emit_to(MAIN, "cursor", payload);
                        last = Some(payload);
                    }
                }
                std::thread::sleep(Duration::from_millis(33));
            }
        })
        .expect("spawn cursor poller");
}
