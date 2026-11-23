mod brain;
mod claude_check;
mod clickthrough;
mod config;
mod gamedetect;
mod hibernate;
mod idle;
mod listen;
mod mcp;
mod memory;
mod protocol;
mod route;
mod screen;
mod settings;
mod snip;
mod speech;
mod spotify;
mod system;
mod translate;
mod tray;
mod tts;
mod typing;
mod usage;
mod voice_setup;
mod window;

use brain::Brain;
use clickthrough::Geometry;
use config::{BrainMode, Config, ConfigState, PermissionProfile};
use hibernate::{Action, Hibernation, Mode, Reason};
use serde::Serialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use tts::Tts;
use tauri::{AppHandle, Emitter, Manager, RunEvent, WebviewWindow, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

/// Entry point for `live2companion --mcp`: the stdio MCP server the Claude CLI starts.
pub fn run_mcp() {
    mcp::run();
}

/// Settings the widget frontend needs at boot.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WidgetSettings {
    max_fps: u32,
    model_url: String,
    model_scale: f64,
    props: BTreeMap<String, bool>,
}

#[tauri::command]
fn get_widget_settings(config: tauri::State<'_, ConfigState>) -> WidgetSettings {
    let render = config.snapshot().render;
    WidgetSettings {
        max_fps: render.max_fps,
        model_url: format!("/{}", render.model.trim_start_matches('/')),
        model_scale: render.model_scale,
        props: render.props,
    }
}

/// Persist a model prop toggle (e.g. the pillow) from the context menu.
#[tauri::command]
fn set_prop(config: tauri::State<'_, ConfigState>, name: String, shown: bool) {
    config.update(|c| {
        c.render.props.insert(name, shown);
    });
    config.flush();
}

/// Called by the frontend once the model is rendered: now it is safe to show the window.
#[tauri::command]
fn widget_ready(window: WebviewWindow, geometry: tauri::State<'_, Geometry>) -> Result<(), String> {
    window.show().map_err(|e| e.to_string())?;
    window::stay_below_taskbar(&window.as_ref().window());
    geometry.track(&window); // starts the cursor poller
    idle::greet_on_start(window.app_handle()); // once per app start
    // Load the voice now (~45 s cold start) so her first answer is not silent for that long.
    let app = window.app_handle().clone();
    std::thread::spawn(move || app.state::<Tts>().warm(&app));
    Ok(())
}

#[tauri::command]
fn set_gaming_mode(app: AppHandle, on: bool) {
    let action = if on { Action::Hibernate(Reason::Manual) } else { Action::Restore(Reason::Manual) };
    hibernate::dispatch(&app, action);
}

#[tauri::command]
fn reset_position(app: AppHandle) {
    window::reset_position(&app);
}

/// Resize the widget (Ctrl+scroll / "Size" menu). `height: null` restores the default size.
#[tauri::command]
fn resize_widget(app: AppHandle, height: Option<f64>) -> Result<f64, String> {
    window::resize_widget(&app, height).map_err(|e| e.to_string())
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    quit(&app);
}

// ---------------------------------------------------------------- brain + palette/detail commands
// Async so they run off the main thread (process spawn, pipe writes, screen capture).

#[tauri::command]
async fn brain_snapshot(app: AppHandle) -> brain::Snapshot {
    app.state::<Brain>().snapshot(&app)
}

#[tauri::command]
async fn brain_send(app: AppHandle, text: String) -> Result<(), String> {
    app.state::<Tts>().warm(&app); // load the voice while Claude thinks
    app.state::<Brain>().send(&app, text)
}

// ---------------------------------------------------------------- voice

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TtsSettings {
    /// A voice is configured (otherwise: silent subtitles).
    available: bool,
    volume: f64,
    muted: bool,
}

pub(crate) fn tts_settings_of(app: &AppHandle, cfg: &Config) -> TtsSettings {
    TtsSettings { available: Tts::configured(app, &cfg.tts), volume: cfg.tts.volume, muted: cfg.tts.muted }
}

#[tauri::command]
fn tts_settings(app: AppHandle) -> TtsSettings {
    tts_settings_of(&app, &app.state::<ConfigState>().snapshot())
}

/// Streams with an id below this are cancelled (the widget cleared or skipped them).
static TTS_CANCEL_BELOW: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Synthesize one Japanese line, streaming the WAV (header, then PCM chunks) as raw messages on
/// `channel`. Resolves when the stream is complete (or cancelled).
#[tauri::command]
async fn tts_stream(
    app: AppHandle,
    id: u64,
    text: String,
    channel: tauri::ipc::Channel<tauri::ipc::InvokeResponseBody>,
    cache: Option<bool>,
) -> Result<u64, String> {
    use std::sync::atomic::Ordering;
    tauri::async_runtime::spawn_blocking(move || {
        let _live = app.state::<Tts>().live_stream(); // background pre-rendering waits meanwhile
        let mut sent = 0u64;
        let mut on_chunk = |bytes: &[u8]| {
            let ok = id >= TTS_CANCEL_BELOW.load(Ordering::SeqCst)
                && channel.send(tauri::ipc::InvokeResponseBody::Raw(bytes.to_vec())).is_ok();
            if ok {
                sent += bytes.len() as u64;
            }
            ok
        };
        // Ready-made lines (fixed text) are kept on disk after their first synthesis.
        if cache == Some(true) {
            app.state::<Tts>().synthesize_cached(&app, &text, &mut on_chunk)?;
        } else {
            app.state::<Tts>().synthesize(&app, &text, &mut on_chunk)?;
        }
        // The page may get large chunks after this returns: it waits until it has them all.
        Ok(sent)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Cancel every stream with an id below `below`.
// ---------------------------------------------------------------- Spotify

#[tauri::command]
fn spotify_status(app: AppHandle) -> serde_json::Value {
    let connected = app.state::<ConfigState>().snapshot().spotify.connected;
    serde_json::json!({ "connected": connected, "callback": format!("http://127.0.0.1:{}/callback", spotify::CALLBACK_PORT) })
}

/// Save the Client ID and run the browser login; Claude restarts so her tools pick it up.
#[tauri::command]
async fn spotify_connect(app: AppHandle, client_id: String) -> Result<(), String> {
    let id = client_id.trim().to_string();
    app.state::<ConfigState>().update(|c| c.spotify.client_id = id.clone());
    tauri::async_runtime::spawn_blocking(move || spotify::login(&id))
        .await
        .map_err(|e| e.to_string())??;
    app.state::<ConfigState>().update(|c| c.spotify.connected = true);
    app.state::<Brain>().restart_for_new_settings(&app);
    Ok(())
}

#[tauri::command]
fn spotify_disconnect(app: AppHandle) -> Result<(), String> {
    spotify::disconnect()?;
    app.state::<ConfigState>().update(|c| c.spotify.connected = false);
    app.state::<Brain>().restart_for_new_settings(&app);
    Ok(())
}

// ---------------------------------------------------------------- palette player strip

/// What is playing, for the palette's player strip (polled only while it is open). Errors (no
/// player, Automation permission denied on macOS) just hide the strip.
#[tauri::command]
async fn media_now() -> Option<system::PlayerCard> {
    tauri::async_runtime::spawn_blocking(|| system::player_card().ok().flatten()).await.ok().flatten()
}

/// The strip's buttons: previous / toggle / next. Returns the player afterwards.
#[tauri::command]
async fn media_control(action: String) -> Result<Option<system::PlayerCard>, String> {
    let act = match action.as_str() {
        "previous" => system::Media::Previous,
        "toggle" => system::Media::Toggle,
        "next" => system::Media::Next,
        _ => return Err(format!("Unknown player action {action:?}.")),
    };
    tauri::async_runtime::spawn_blocking(move || {
        system::media(act)?;
        // Give the player a moment to switch (title, cover, play state).
        std::thread::sleep(std::time::Duration::from_millis(300));
        Ok(system::player_card().ok().flatten())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The palette page has drawn itself: show it now, so its entrance is seen (Windows).
#[tauri::command]
async fn palette_ready(app: AppHandle) {
    window::palette_ready(&app);
}

/// The language of her subtitles right now ("en" / "id"), for the widget's ready-made lines.
#[tauri::command]
fn subtitle_language(app: AppHandle) -> &'static str {
    brain::subtitle_language(&app)
}

/// Record her ready-made lines in the background (her reserved voice, played from disk).
#[tauri::command]
fn tts_prerender(app: AppHandle, texts: Vec<String>) {
    Tts::prerender(&app, texts);
}

#[tauri::command]
fn tts_cancel(below: u64) {
    TTS_CANCEL_BELOW.fetch_max(below, std::sync::atomic::Ordering::SeqCst);
}

#[tauri::command]
async fn tts_set(app: AppHandle, volume: Option<f64>, muted: Option<bool>) -> TtsSettings {
    let config = app.state::<ConfigState>();
    config.update(|c| {
        if let Some(v) = volume {
            c.tts.volume = v.clamp(0.0, 1.0);
        }
        if let Some(m) = muted {
            c.tts.muted = m;
        }
    });
    config.flush();
    if muted == Some(true) {
        app.state::<Tts>().stop(); // muted: give the VRAM back
    }
    let settings = tts_settings_of(&app, &config.snapshot());
    let _ = app.emit("tts:settings", &settings);
    settings
}

#[tauri::command]
async fn brain_attach_screen(app: AppHandle) -> Result<String, String> {
    app.state::<Brain>().attach_screen(&app)
}

#[tauri::command]
async fn brain_clear_attachment(app: AppHandle) {
    app.state::<Brain>().clear_attachment(&app);
}

/// Attach an image the user pasted or picked from a folder, for the next question. The page sends
/// it as PNG bytes (any format the webview can decode, already scaled down and flattened onto
/// white); it is encoded like a screenshot (JPEG ≤ 1568 px + thumbnail). Returns the thumbnail.
#[tauri::command]
async fn brain_attach_image(app: AppHandle, request: tauri::ipc::Request<'_>) -> Result<String, String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("No image data received.".into());
    };
    let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .map_err(|e| format!("Could not read that image: {e}"))?
        .to_rgba8();
    let (jpeg_b64, thumb_b64) = screen::attachment_from(image)?;
    app.state::<Brain>().set_attachment(&app, jpeg_b64, thumb_b64.clone(), brain::ATTACH_IMAGE);
    Ok(thumb_b64)
}

/// Image files the composer's picker may read (the page decodes them, then `brain_attach_image`).
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "heic", "heif", "tif", "tiff", "avif"];
const IMAGE_FILE_MAX_BYTES: u64 = 50 * 1024 * 1024;

/// Bytes of an image file the user picked in the conversation window's file dialog.
#[tauri::command]
async fn read_image_file(path: String) -> Result<tauri::ipc::Response, String> {
    let path = std::path::PathBuf::from(path);
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    if !IMAGE_EXTENSIONS.contains(&ext.as_str()) {
        return Err("That file is not an image.".into());
    }
    let size = std::fs::metadata(&path).map_err(|e| format!("Could not open that file: {e}"))?.len();
    if size > IMAGE_FILE_MAX_BYTES {
        return Err("That image is too large (over 50 MB).".into());
    }
    std::fs::read(&path).map(tauri::ipc::Response::new).map_err(|e| format!("Could not read that file: {e}"))
}

#[tauri::command]
async fn brain_set_mode(app: AppHandle, mode: BrainMode) {
    app.state::<Brain>().set_mode(&app, mode);
}

#[tauri::command]
async fn brain_set_permissions(app: AppHandle, permissions: PermissionProfile) {
    app.state::<Brain>().set_permissions(&app, permissions);
}

#[tauri::command]
async fn brain_approve(app: AppHandle, id: String, allow: bool) {
    app.state::<Brain>().approve(&app, &id, allow);
}

#[tauri::command]
async fn brain_new_chat(app: AppHandle) {
    app.state::<Brain>().new_chat(&app);
}

#[tauri::command]
async fn brain_stop(app: AppHandle) {
    app.state::<Brain>().stop(&app);
}

#[tauri::command]
async fn toggle_palette(app: AppHandle) -> Result<(), String> {
    window::toggle_palette(&app).map_err(|e| e.to_string())
}

/// The palette page reports its content height (it grows away from its anchored edge).
#[tauri::command]
async fn palette_fit(app: AppHandle, height: f64) {
    window::fit_palette(&app, height);
}

#[tauri::command]
async fn close_palette(app: AppHandle) {
    window::close_palette(&app);
}

#[tauri::command]
async fn open_detail(app: AppHandle) -> Result<(), String> {
    window::open_detail(&app).map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
async fn close_detail(app: AppHandle) {
    window::close_detail(&app);
}

/// Save state and exit (tray "Quit", context menu "Quit").
pub fn quit(app: &AppHandle) {
    app.state::<Brain>().stop(app);
    app.state::<Tts>().stop();
    idle::mark_seen(app);
    if let Some(w) = app.get_webview_window(window::MAIN) {
        window::remember_position(app, &w.as_ref().window());
    }
    app.state::<ConfigState>().flush();
    app.exit(0);
}

// ---------------------------------------------------------------- hotkeys

#[derive(Clone, Copy)]
enum Hotkey {
    GamingMode,
    Chat,
    Look,
    Snip,
    Translate,
    PushToTalk,
    Dictate,
}

fn hotkeys(cfg: &Config) -> [(Hotkey, &str); 7] {
    [
        (Hotkey::GamingMode, cfg.hotkeys.gaming_mode.as_str()),
        (Hotkey::Chat, cfg.hotkeys.chat.as_str()),
        (Hotkey::Look, cfg.hotkeys.look.as_str()),
        (Hotkey::Snip, cfg.hotkeys.snip.as_str()),
        (Hotkey::Translate, cfg.hotkeys.translate.as_str()),
        (Hotkey::PushToTalk, cfg.hotkeys.push_to_talk.as_str()),
        (Hotkey::Dictate, cfg.hotkeys.dictate.as_str()),
    ]
}

/// Register the configured global shortcuts; returns a message per one that failed (e.g. taken
/// by another app).
pub(crate) fn register_hotkeys(app: &AppHandle) -> Vec<String> {
    let cfg = app.state::<ConfigState>().snapshot();
    let mut errors = Vec::new();
    for (_, accelerator) in hotkeys(&cfg) {
        match accelerator.parse::<Shortcut>() {
            Ok(shortcut) => {
                if let Err(e) = app.global_shortcut().register(shortcut) {
                    errors.push(format!("Could not register {accelerator} (another app may use it): {e}"));
                }
            }
            Err(e) => errors.push(format!("Invalid shortcut {accelerator:?}: {e}")),
        }
    }
    errors.iter().for_each(|e| eprintln!("[hotkey] {e}"));
    errors
}

fn on_hotkey(app: &AppHandle, shortcut: &Shortcut) {
    if snip::on_shortcut(app, shortcut) || translate::on_shortcut(app, shortcut) {
        return;
    }
    let cfg = app.state::<ConfigState>().snapshot();
    let Some(action) = hotkeys(&cfg)
        .into_iter()
        .find(|(_, accel)| accel.parse::<Shortcut>().ok().as_ref() == Some(shortcut))
        .map(|(action, _)| action)
    else {
        return;
    };
    if let Hotkey::GamingMode = action {
        hibernate::dispatch(app, Action::Toggle);
        return;
    }
    // Ask / Look also wake her up; window work happens off the main thread.
    if app.state::<Hibernation>().mode() != Mode::Active {
        hibernate::dispatch(app, Action::Restore(Reason::Manual));
    }
    let app = app.clone();
    std::thread::spawn(move || match action {
        Hotkey::Chat => {
            let _ = window::toggle_palette(&app);
        }
        Hotkey::Look => {
            if let Err(e) = app.state::<Brain>().attach_screen(&app) {
                let _ = app.emit("brain:notice", json!({ "text": e }));
            }
            let _ = window::open_palette(&app);
        }
        Hotkey::Snip => {
            if let Err(e) = snip::start(&app) {
                let _ = app.emit("brain:notice", json!({ "text": e }));
            }
        }
        Hotkey::Translate => {
            if let Err(e) = translate::hotkey(&app) {
                let _ = app.emit("brain:notice", json!({ "text": e }));
            }
        }
        Hotkey::GamingMode | Hotkey::PushToTalk | Hotkey::Dictate => {}
    });
}

/// NSPanel support for the palette on macOS; a no-op plugin elsewhere.
fn nspanel_plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    #[cfg(target_os = "macos")]
    {
        tauri_nspanel::init()
    }
    #[cfg(not(target_os = "macos"))]
    {
        tauri::plugin::Builder::new("nspanel-noop").build()
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        // Must be first: a second launch restores the running instance instead.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            hibernate::dispatch(app, Action::Restore(Reason::Manual));
        }))
        .plugin(nspanel_plugin())
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    // Push-to-talk and dictation listen while held: they need the release too.
                    let keys = app.state::<ConfigState>().snapshot().hotkeys;
                    let held = [(keys.push_to_talk, listen::Kind::Talk), (keys.dictate, listen::Kind::Dictate)]
                        .into_iter()
                        .find(|(accel, _)| accel.parse::<Shortcut>().ok().as_ref() == Some(shortcut));
                    if let Some((_, kind)) = held {
                        match event.state() {
                            ShortcutState::Pressed => app.state::<listen::Listen>().press(app, kind),
                            ShortcutState::Released => app.state::<listen::Listen>().release(app, kind),
                        }
                        return;
                    }
                    if event.state() == ShortcutState::Pressed {
                        on_hotkey(app, shortcut);
                    }
                })
                .build(),
        )
        .setup(|app| {
            let handle = app.handle().clone();

            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory); // no Dock icon

            app.manage(ConfigState::load(&handle));
            app.manage(Geometry::default());
            app.manage(Brain::new());
            app.manage(usage::Usage::default());
            app.manage(listen::Listen::default());
            app.manage(Tts::new());
            app.manage(voice_setup::VoiceSetup::default());
            let hibernation = Hibernation::new();
            // Suspended in reverse order: voice, then Claude, then the windows.
            hibernation.register(Arc::new(window::WindowService));
            hibernation.register(Arc::new(brain::BrainService));
            hibernation.register(Arc::new(tts::TtsService));
            hibernation.register(Arc::new(listen::ListenService));
            app.manage(hibernation);

            tray::create(&handle)?;
            window::create(&handle)?;
            let _ = register_hotkeys(&handle);
            clickthrough::spawn(handle.clone());
            // First run: open the conversation window on the voice setup screen (install her
            // voice, or none for weaker PCs). An interrupted install resumes on its own.
            if let Some(guide) = handle.state::<voice_setup::VoiceSetup>().on_startup(&handle) {
                *voice_setup::STARTUP_GUIDE.lock().unwrap() = Some(guide);
                let app = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(1500));
                    let _ = window::open_detail(&app);
                });
            }
            idle::record_start(&handle);
            idle::spawn(handle.clone());
            idle::spawn_away_watcher(handle.clone());
            gamedetect::spawn(handle);
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != window::MAIN {
                return;
            }
            match event {
                // Alt+F4 / Cmd+W on the widget = hibernate instead of losing it.
                WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    hibernate::dispatch(window.app_handle(), Action::Hibernate(Reason::Manual));
                }
                WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                    window.app_handle().state::<Geometry>().rescaled(*scale_factor);
                }
                WindowEvent::Moved(pos) => {
                    window.app_handle().state::<Geometry>().moved(*pos);
                    window::remember_position(window.app_handle(), window);
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_widget_settings,
            widget_ready,
            set_gaming_mode,
            reset_position,
            set_prop,
            resize_widget,
            quit_app,
            brain_snapshot,
            brain_send,
            tts_settings,
            tts_stream,
            settings::settings_get,
            settings::settings_update,
            settings::settings_set_autostart,
            settings::settings_open,
            settings::voice_test,
            voice_setup::voice_setup_status,
            voice_setup::voice_setup_start,
            voice_setup::voice_setup_cancel,
            voice_setup::voice_setup_probe,
            voice_setup::voice_setup_choose,
            voice_setup::voice_setup_check_dir,
            voice_setup::voice_setup_use_existing,
            voice_setup::startup_guide,
            settings::memory_overview,
            settings::memory_set_entries,
            settings::memory_clear_answers,
            settings::memory_export,
            listen::listen_setup_status,
            listen::listen_setup_start,
            claude_check::claude_check,
            claude_check::claude_login,
            claude_check::claude_install,
            snip::snip_image,
            snip::snip_ready,
            snip::snip_finish,
            snip::snip_cancel,
            translate::translate_state,
            translate::translate_close,
            tts_cancel,
            tts_prerender,
            subtitle_language,
            tts_set,
            brain_attach_screen,
            brain_clear_attachment,
            brain_attach_image,
            read_image_file,
            brain_set_mode,
            brain_set_permissions,
            brain_new_chat,
            brain_approve,
            brain_stop,
            toggle_palette,
            close_palette,
            palette_fit,
            palette_ready,
            media_now,
            media_control,
            open_detail,
            close_detail,
            usage::usage_mark,
            spotify_status,
            spotify_connect,
            spotify_disconnect,
            usage::usage_summary
        ])
        .build(tauri::generate_context!())
        .expect("error while building Live2Companion");

    app.run(|_app, event| {
        // Destroying the widget window on hibernate closes the last window, which would quit the
        // app (code == None). Keep the core + tray alive; explicit `app.exit(0)` has a code.
        if let RunEvent::ExitRequested { api, code, .. } = event {
            if code.is_none() {
                api.prevent_exit();
            }
        }
    });
}
