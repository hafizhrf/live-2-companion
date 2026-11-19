mod clickthrough;
mod config;
mod gamedetect;
mod hibernate;
mod tray;
mod window;

use clickthrough::Geometry;
use config::ConfigState;
use hibernate::{Action, Hibernation, Reason};
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::Arc;
use tauri::{AppHandle, Manager, RunEvent, WebviewWindow, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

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

#[tauri::command]
fn quit_app(app: AppHandle) {
    quit(&app);
}

/// Save state and exit (tray "Quit", context menu "Quit").
pub fn quit(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(window::MAIN) {
        window::remember_position(app, &w);
    }
    app.state::<ConfigState>().flush();
    app.exit(0);
}

fn register_hotkeys(app: &AppHandle) {
    let cfg = app.state::<ConfigState>().snapshot();
    match cfg.hotkeys.gaming_mode.parse::<Shortcut>() {
        Ok(shortcut) => {
            if let Err(e) = app.global_shortcut().register(shortcut) {
                eprintln!("[hotkey] could not register {}: {e}", cfg.hotkeys.gaming_mode);
            }
        }
        Err(e) => eprintln!("[hotkey] invalid shortcut {:?}: {e}", cfg.hotkeys.gaming_mode),
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        // Must be first: a second launch restores the running instance instead.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            hibernate::dispatch(app, Action::Restore(Reason::Manual));
        }))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    if event.state() != ShortcutState::Pressed {
                        return;
                    }
                    let cfg = app.state::<ConfigState>().snapshot();
                    if cfg.hotkeys.gaming_mode.parse::<Shortcut>().ok().as_ref() == Some(shortcut) {
                        hibernate::dispatch(app, Action::Toggle);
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
            let hibernation = Hibernation::new();
            hibernation.register(Arc::new(window::WindowService));
            // Phase 2/3: TTS + Claude services register here.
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
            quit_app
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
