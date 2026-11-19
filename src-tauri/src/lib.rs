mod brain;
mod clickthrough;
mod config;
mod gamedetect;
mod hibernate;
mod mcp;
mod protocol;
mod screen;
mod tray;
mod window;

use brain::Brain;
use clickthrough::Geometry;
use config::{BrainMode, Config, ConfigState, PermissionProfile};
use hibernate::{Action, Hibernation, Mode, Reason};
use serde::Serialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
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
    geometry.track(&window); // starts the cursor poller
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
    app.state::<Brain>().send(&app, text)
}

#[tauri::command]
async fn brain_attach_screen(app: AppHandle) -> Result<String, String> {
    app.state::<Brain>().attach_screen(&app)
}

#[tauri::command]
async fn brain_clear_attachment(app: AppHandle) {
    app.state::<Brain>().clear_attachment(&app);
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
    if let Some(w) = app.get_webview_window(window::MAIN) {
        window::remember_position(app, &w);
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
}

fn hotkeys(cfg: &Config) -> [(Hotkey, &str); 3] {
    [
        (Hotkey::GamingMode, cfg.hotkeys.gaming_mode.as_str()),
        (Hotkey::Chat, cfg.hotkeys.chat.as_str()),
        (Hotkey::Look, cfg.hotkeys.look.as_str()),
    ]
}

fn register_hotkeys(app: &AppHandle) {
    let cfg = app.state::<ConfigState>().snapshot();
    for (_, accelerator) in hotkeys(&cfg) {
        match accelerator.parse::<Shortcut>() {
            Ok(shortcut) => {
                if let Err(e) = app.global_shortcut().register(shortcut) {
                    eprintln!("[hotkey] could not register {accelerator}: {e}");
                }
            }
            Err(e) => eprintln!("[hotkey] invalid shortcut {accelerator:?}: {e}"),
        }
    }
}

fn on_hotkey(app: &AppHandle, shortcut: &Shortcut) {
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
        Hotkey::GamingMode => {}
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
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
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
            let hibernation = Hibernation::new();
            // Suspended in reverse order: Claude first, then the windows.
            hibernation.register(Arc::new(window::WindowService));
            hibernation.register(Arc::new(brain::BrainService));
            // Phase 2: the TTS service registers here.
            app.manage(hibernation);

            tray::create(&handle)?;
            window::create(&handle)?;
            register_hotkeys(&handle);
            clickthrough::spawn(handle.clone());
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
                    if let Ok(scale) = window.scale_factor() {
                        let logical = pos.to_logical::<f64>(scale);
                        window.app_handle().state::<ConfigState>().update(|c| {
                            c.window.x = Some(logical.x);
                            c.window.y = Some(logical.y);
                        });
                    }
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
            brain_attach_screen,
            brain_clear_attachment,
            brain_set_mode,
            brain_set_permissions,
            brain_new_chat,
            brain_stop,
            toggle_palette,
            close_palette,
            open_detail,
            close_detail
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
