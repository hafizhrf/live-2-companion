//! Translate an area of the screen (manga, games, anything in a foreign language) and cover each
//! text block with its translation in a click-through overlay.
//!
//! - The translate hotkey starts a snip (snip.rs) in translate mode; the selected area goes to a
//!   one-shot vision call (`claude -p`, no tools, no session, its own tiny system prompt — never
//!   her chat session) that returns JSON boxes in image pixels plus the translations.
//! - The overlay is a transparent, click-through, always-on-top window over that area, left out
//!   of screen captures. Esc closes it; the hotkey again translates the same area afresh (next
//!   page); when the content under it changes (scrolling, page turn) it closes by itself.

use crate::config::ConfigState;
use crate::{screen, usage, window};
use image::RgbaImage;
use serde::Serialize;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Shortcut};

pub const OVERLAY: &str = "translate";
/// Claude scales images down to this long edge anyway: send it at that size so the pixel boxes
/// it returns are in the image we know.
const MAX_EDGE: u32 = 1568;
const TIMEOUT: Duration = Duration::from_secs(90);
/// Content change check: a grid of cells, a cell counts as changed past this brightness
/// difference, the page counts as changed once this share of cells did.
const GRID: u32 = 24;
const CELL_DIFF: i32 = 18;
const CHANGED_SHARE: f64 = 0.3;

const PROMPT: &str = "You translate text found in images (manga, comics, games, screenshots) for an overlay that \
covers the original text.\n\
Find every block of text that is not already in {LANG}: speech bubbles, captions, narration boxes, signs. Include \
sound effects only if they are clearly readable words.\n\
Reply with ONLY a JSON object, no prose and no code fence:\n\
{\"blocks\":[{\"box\":[x0,y0,x1,y1],\"original\":\"...\",\"translation\":\"...\",\"vertical\":true|false}]}\n\
- box: the area covered by that block's text (not the whole bubble outline) in pixels of the image (its size is \
given with the request), x0<x1, y0<y1.\n\
- One entry per bubble/box; read vertical Japanese top-to-bottom, right-to-left.\n\
- translation: natural, fluent {LANG} that keeps the speaker's tone; short enough to fit the box.\n\
- If there is no such text, reply {\"blocks\":[]}.";

/// The screen area being translated (physical px).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Region {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

/// One text block, as fractions (0..1) of the region.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Block {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub original: String,
    pub translation: String,
    pub vertical: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct View {
    /// loading / ready / error
    pub status: &'static str,
    pub message: Option<String>,
    pub blocks: Vec<Block>,
    /// Where the translated area is inside the overlay window, in physical px: [left, top,
    /// width, height]. The OS may place or size the window a little differently than asked
    /// (menu bar, Dock), so the page positions blocks from this, not from its own size.
    pub area: Option<[f64; 4]>,
}

struct State {
    region: Region,
    view: View,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// Bumped for every translation / close, so stale workers and watchers stop.
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn escape() -> Shortcut {
    Shortcut::new(None, Code::Escape)
}

pub fn is_open(app: &AppHandle) -> bool {
    app.get_webview_window(OVERLAY).is_some()
}

/// The translate hotkey: translate the open area again (e.g. the next page), or pick an area.
pub fn hotkey(app: &AppHandle) -> Result<(), String> {
    let region = STATE.lock().unwrap().as_ref().map(|s| s.region);
    match region.filter(|_| is_open(app)) {
        Some(region) => {
            // The overlay out of the way while the page is captured (newer macOS ignores
            // "exclude from capture" for some capture APIs: it would see its own translation).
            let overlay = app.get_webview_window(OVERLAY);
            if let Some(w) = &overlay {
                let _ = w.hide();
                std::thread::sleep(Duration::from_millis(120));
            }
            let image = capture(app, region, true);
            if let Some(w) = &overlay {
                let _ = w.show();
            }
            run(app, image?, region);
            Ok(())
        }
        None => crate::snip::start_translate(app),
    }
}

/// Global Esc while the overlay is open. Returns true when handled.
pub fn on_shortcut(app: &AppHandle, shortcut: &Shortcut) -> bool {
    if *shortcut != escape() || !is_open(app) {
        return false;
    }
    close(app);
    true
}

/// The area under the overlay, as it is now (the overlay itself is not in captures). With
/// `hide_ui`, her palette / conversation windows are hidden for the shot.
fn capture(app: &AppHandle, region: Region, hide_ui: bool) -> Result<RgbaImage, String> {
    let (monitor, (ox, oy)) = monitor_at(region.x + region.w as i32 / 2, region.y + region.h as i32 / 2)?;
    let full = if hide_ui {
        window::with_ui_hidden(app, || monitor.capture_image())
    } else {
        monitor.capture_image()
    }
    .map_err(|e| format!("Screen capture failed ({e})."))?;
    let left = (region.x - ox).max(0) as u32;
    let top = (region.y - oy).max(0) as u32;
    let w = region.w.min(full.width().saturating_sub(left)).max(1);
    let h = region.h.min(full.height().saturating_sub(top)).max(1);
    Ok(image::imageops::crop_imm(&full, left, top, w, h).to_image())
}

/// The monitor containing a point in physical px, and its origin in physical px. (xcap works in
/// points on macOS, so its bounds are scaled first.)
fn monitor_at(px: i32, py: i32) -> Result<(xcap::Monitor, (i32, i32)), String> {
    let monitors = xcap::Monitor::all().map_err(|e| e.to_string())?;
    let rect = |m: &xcap::Monitor| -> Option<(i32, i32, i32, i32)> {
        let s = if cfg!(target_os = "macos") { m.scale_factor().ok()? as f64 } else { 1.0 };
        let (x, y) = ((m.x().ok()? as f64 * s) as i32, (m.y().ok()? as f64 * s) as i32);
        Some((x, y, (m.width().ok()? as f64 * s) as i32, (m.height().ok()? as f64 * s) as i32))
    };
    let index = monitors
        .iter()
        .position(|m| rect(m).is_some_and(|(x, y, w, h)| px >= x && px < x + w && py >= y && py < y + h))
        .unwrap_or(0);
    let monitor = monitors.into_iter().nth(index).ok_or("No monitor found.")?;
    let (x, y, _, _) = rect(&monitor).ok_or("No monitor found.")?;
    Ok((monitor, (x, y)))
}

/// Translate `image` (the content of `region`) and show the result over it.
pub fn run(app: &AppHandle, image: RgbaImage, region: Region) {
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    *STATE.lock().unwrap() = Some(State { region, view: View { status: "loading", ..Default::default() } });
    let area = match open_overlay(app, region) {
        Ok(area) => Some(area),
        Err(e) => {
            eprintln!("[translate] overlay: {e}");
            None
        }
    };
    if let Some(state) = STATE.lock().unwrap().as_mut() {
        state.view.area = area;
    }
    emit(app);
    let app = app.clone();
    std::thread::spawn(move || {
        let result = translate(&app, image);
        if GENERATION.load(Ordering::SeqCst) != generation {
            return; // closed or replaced meanwhile
        }
        let ok = result.is_ok();
        if let Some(state) = STATE.lock().unwrap().as_mut() {
            let area = state.view.area;
            state.view = match result {
                Ok(blocks) if blocks.is_empty() => View { status: "error", message: Some("No foreign text found here.".into()), blocks, area },
                Ok(blocks) => View { status: "ready", message: None, blocks, area },
                Err(e) => View { status: "error", message: Some(e), blocks: Vec::new(), area },
            };
        }
        emit(&app);
        if ok {
            watch(&app, generation, region);
        }
    });
}

fn emit(app: &AppHandle) {
    let view = STATE.lock().unwrap().as_ref().map(|s| s.view.clone()).unwrap_or_default();
    let _ = app.emit_to(OVERLAY, "translate:update", &view);
}

#[tauri::command]
pub fn translate_state() -> View {
    STATE.lock().unwrap().as_ref().map(|s| s.view.clone()).unwrap_or_default()
}

#[tauri::command]
pub fn translate_close(app: AppHandle) {
    close(&app);
}

pub fn close(app: &AppHandle) {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    STATE.lock().unwrap().take();
    let _ = app.global_shortcut().unregister(escape());
    if let Some(w) = app.get_webview_window(OVERLAY) {
        let _ = w.destroy();
    }
}

// ---------------------------------------------------------------- the vision call

fn translate(app: &AppHandle, image: RgbaImage) -> Result<Vec<Block>, String> {
    let cfg = app.state::<ConfigState>().snapshot().translate;
    let fitted = screen::fit(image, MAX_EDGE);
    let (iw, ih) = (fitted.width(), fitted.height());
    let jpeg = screen::encode_jpeg(&fitted)?;

    let (mut cmd, _) = crate::brain::claude_command(app)?;
    let system = PROMPT.replace("{LANG}", cfg.language.trim());
    cmd.args([
        "-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose",
        "--no-session-persistence", "--strict-mcp-config", "--disable-slash-commands", "--tools", "",
        "--model", cfg.model.trim(), "--effort", "low", "--system-prompt", &system,
    ]);
    let started = Instant::now();
    let started_ms = usage::now_ms();
    let mut child = cmd.spawn().map_err(|e| format!("Could not start Claude: {e}"))?;
    let message = json!({ "type": "user", "message": { "role": "user", "content": [
        { "type": "image", "source": { "type": "base64", "media_type": "image/jpeg", "data": jpeg } },
        { "type": "text", "text": format!("Translate the text in this image. It is {iw} x {ih} pixels.") },
    ]}});
    {
        let mut stdin = child.stdin.take().ok_or("no stdin")?;
        writeln!(stdin, "{message}").map_err(|e| e.to_string())?;
    } // closing stdin ends the conversation after this one answer
    let stdout = child.stdout.take().ok_or("no stdout")?;

    // Kill it if it hangs.
    let pid_child = std::sync::Arc::new(Mutex::new(Some(child)));
    let watchdog = pid_child.clone();
    std::thread::spawn(move || {
        std::thread::sleep(TIMEOUT);
        if let Some(mut c) = watchdog.lock().unwrap().take() {
            let _ = c.kill();
        }
    });
    let result = BufReader::new(stdout)
        .lines()
        .map_while(Result::ok)
        .filter_map(|l| serde_json::from_str::<Value>(&l).ok())
        .find(|v| v["type"] == "result");
    if let Some(mut c) = pid_child.lock().unwrap().take() {
        let _ = c.wait();
    }
    let result = result.ok_or("Claude did not answer (timed out or stopped).")?;
    record_usage(app, &result, started, started_ms);
    if result["is_error"] == true {
        return Err(format!("Claude: {}", result["result"].as_str().unwrap_or("error")));
    }
    parse_blocks(result["result"].as_str().unwrap_or_default(), iw, ih)
}

fn record_usage(app: &AppHandle, result: &Value, started: Instant, started_ms: u64) {
    let u = &result["usage"];
    let t = |k: &str| u[k].as_u64().unwrap_or_default();
    let model = result["modelUsage"].as_object().and_then(|m| m.keys().next().cloned()).unwrap_or_default();
    app.state::<usage::Usage>().record_turn(
        app,
        usage::TurnRecord {
            ts: started_ms,
            backend: "claude".into(),
            job: "translate".into(),
            model,
            input: t("input_tokens"),
            cache_read: t("cache_read_input_tokens"),
            cache_write: t("cache_creation_input_tokens"),
            output: t("output_tokens"),
            cost_usd: result["total_cost_usd"].as_f64().unwrap_or_default(),
            total_ms: started.elapsed().as_millis() as u64,
            error: result["is_error"] == true,
            ..Default::default()
        },
    );
}

/// The model's JSON → blocks as fractions of the image (tolerates prose or a code fence around it).
fn parse_blocks(text: &str, iw: u32, ih: u32) -> Result<Vec<Block>, String> {
    let start = text.find('{').ok_or("The translation came back empty.")?;
    let end = text.rfind('}').ok_or("The translation came back cut off.")?;
    let v: Value = serde_json::from_str(&text[start..=end]).map_err(|_| "The translation was not readable.".to_string())?;
    let (fw, fh) = (iw.max(1) as f64, ih.max(1) as f64);
    Ok(v["blocks"]
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|b| {
                    let r: Vec<f64> = b["box"].as_array()?.iter().filter_map(Value::as_f64).collect();
                    let [x0, y0, x1, y1] = r[..] else { return None };
                    let (x0, x1) = (x0.min(x1).clamp(0.0, fw), x0.max(x1).clamp(0.0, fw));
                    let (y0, y1) = (y0.min(y1).clamp(0.0, fh), y0.max(y1).clamp(0.0, fh));
                    let translation = b["translation"].as_str()?.trim().to_string();
                    (x1 - x0 >= 2.0 && y1 - y0 >= 2.0 && !translation.is_empty()).then(|| Block {
                        x: x0 / fw,
                        y: y0 / fh,
                        w: (x1 - x0) / fw,
                        h: (y1 - y0) / fh,
                        original: b["original"].as_str().unwrap_or_default().to_string(),
                        translation,
                        vertical: b["vertical"] == true,
                    })
                })
                .collect()
        })
        .unwrap_or_default())
}

// ---------------------------------------------------------------- overlay window

/// Show the overlay over `region`; returns where the region is inside the window as placed.
fn open_overlay(app: &AppHandle, region: Region) -> Result<[f64; 4], String> {
    let area = |w: &tauri::WebviewWindow| -> [f64; 4] {
        let pos = w.inner_position().map(|p| (p.x, p.y)).unwrap_or((region.x, region.y));
        let area = [(region.x - pos.0) as f64, (region.y - pos.1) as f64, region.w as f64, region.h as f64];
        if area[0] != 0.0 || area[1] != 0.0 {
            eprintln!("[translate] window placed {pos:?}, area at {area:?} inside it");
        }
        area
    };
    if let Some(w) = app.get_webview_window(OVERLAY) {
        let _ = w.set_position(PhysicalPosition::new(region.x, region.y));
        let _ = w.set_size(PhysicalSize::new(region.w, region.h));
        return Ok(area(&w));
    }
    let builder = WebviewWindowBuilder::new(app, OVERLAY, WebviewUrl::App("translate.html".into()))
        .title("Translation")
        .transparent(true)
        .decorations(false)
        .shadow(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .visible(false);
    #[cfg(windows)]
    let builder = builder.additional_browser_args(&window::browser_args(app));
    let overlay = builder.build().map_err(|e| e.to_string())?;
    let _ = overlay.set_position(PhysicalPosition::new(region.x, region.y));
    let _ = overlay.set_size(PhysicalSize::new(region.w, region.h));
    let _ = overlay.set_ignore_cursor_events(true);
    exclude_from_capture(app, &overlay);
    let _ = overlay.show();
    window::raise_widget(app); // Huohuo stays above it
    let _ = app.global_shortcut().register(escape());
    Ok(area(&overlay))
}

/// Keep the overlay out of screenshots (ours and everyone's), so re-capturing and the change
/// check see the page underneath.
fn exclude_from_capture(app: &AppHandle, overlay: &tauri::WebviewWindow) {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE};
        if let Ok(hwnd) = overlay.hwnd() {
            let _ = unsafe { SetWindowDisplayAffinity(HWND(hwnd.0), WDA_EXCLUDEFROMCAPTURE) };
        }
        let _ = app;
    }
    #[cfg(target_os = "macos")]
    {
        let overlay = overlay.clone();
        let _ = app.run_on_main_thread(move || {
            use tauri_nspanel::objc2_app_kit::{NSWindow, NSWindowSharingType};
            if let Ok(ptr) = overlay.ns_window() {
                let ns: &NSWindow = unsafe { &*(ptr as *const NSWindow) };
                ns.setSharingType(NSWindowSharingType::None);
            }
        });
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = (app, overlay);
}

// ---------------------------------------------------------------- page change check

/// Brightness of a GRID × GRID downscale.
fn fingerprint(image: &RgbaImage) -> Vec<u8> {
    let small = image::imageops::resize(image, GRID, GRID, image::imageops::FilterType::Triangle);
    small.pixels().map(|p| ((p[0] as u32 * 3 + p[1] as u32 * 6 + p[2] as u32) / 10) as u8).collect()
}

/// Share of cells whose brightness changed noticeably.
fn changed_share(a: &[u8], b: &[u8]) -> f64 {
    if a.len() != b.len() || a.is_empty() {
        return 1.0;
    }
    let changed = a.iter().zip(b).filter(|(x, y)| (**x as i32 - **y as i32).abs() > CELL_DIFF).count();
    changed as f64 / a.len() as f64
}

/// While the translation shows: close it once the content underneath clearly changed (scroll,
/// next page). Small changes (a cursor, Huohuo moving over a corner) don't count. The baseline
/// is taken with the translation already on screen, in case the capture includes the overlay.
fn watch(app: &AppHandle, generation: u64, region: Region) {
    std::thread::sleep(Duration::from_millis(700)); // let the blocks finish appearing
    let Ok(first) = capture(app, region, false) else { return };
    let baseline = fingerprint(&first);
    while GENERATION.load(Ordering::SeqCst) == generation {
        std::thread::sleep(Duration::from_millis(900));
        if GENERATION.load(Ordering::SeqCst) != generation {
            return;
        }
        // Without hiding her windows: no flicker every second.
        let Ok(now) = capture(app, region, false) else { continue };
        if changed_share(&baseline, &fingerprint(&now)) > CHANGED_SHARE {
            if GENERATION.load(Ordering::SeqCst) == generation {
                close(app);
            }
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_from_the_model_reply() {
        let reply = r#"Here you go: {"blocks":[{"box":[100,120,180,230],"original":"どこへ行くの？","translation":"Where are you going?","vertical":true},{"box":[0,0,1,1],"translation":"too small"},{"box":[900,10,700,50],"translation":"swapped and clipped"}]}"#;
        let b = parse_blocks(reply, 800, 600).unwrap();
        assert_eq!(b.len(), 2);
        assert_eq!((b[0].x, b[0].y, b[0].w), (0.125, 0.2, 0.1));
        assert!(b[0].vertical);
        assert_eq!((b[1].x, b[1].w), (0.875, 0.125)); // 700..800 after clipping
        assert!(parse_blocks("no json", 10, 10).is_err());
        assert!(parse_blocks(r#"{"blocks":[]}"#, 10, 10).unwrap().is_empty());
    }

    #[test]
    fn page_change_needs_a_big_change() {
        let page = RgbaImage::from_fn(200, 200, |x, y| image::Rgba([((x * 7 + y * 3) % 255) as u8, 90, 40, 255]));
        let mut corner = page.clone();
        for x in 0..30 {
            for y in 0..30 {
                corner.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
            }
        }
        let other = RgbaImage::from_pixel(200, 200, image::Rgba([250, 250, 250, 255]));
        let base = fingerprint(&page);
        assert!(changed_share(&base, &fingerprint(&page)) < 0.01);
        assert!(changed_share(&base, &fingerprint(&corner)) < CHANGED_SHARE);
        assert!(changed_share(&base, &fingerprint(&other)) > CHANGED_SHARE);
    }
}

