//! System tray: stays alive while hibernated; shows Active / Hibernated status.

use crate::config::ConfigState;
use crate::hibernate::{self, Action, Mode, Reason};
use crate::window;
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager, Wry};

const TRAY_ID: &str = "main";
const ICON_ACTIVE: &[u8] = include_bytes!("../icons/tray-active.png");
const ICON_HIBERNATED: &[u8] = include_bytes!("../icons/tray-hibernated.png");

struct TrayHandles {
    status: MenuItem<Wry>,
    gaming: CheckMenuItem<Wry>,
    auto: CheckMenuItem<Wry>,
    chatter: CheckMenuItem<Wry>,
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let cfg = app.state::<ConfigState>().snapshot();
    let status = MenuItem::with_id(app, "status", "Huohuo is awake", false, None::<&str>)?;
    let gaming = CheckMenuItem::with_id(
        app,
        "gaming",
        format!("Gaming Mode / Hide  ({})", cfg.hotkeys.gaming_mode),
        true,
        false,
        None::<&str>,
    )?;
    let auto = CheckMenuItem::with_id(
        app,
        "auto",
        "Auto-hibernate on fullscreen / games",
        true,
        cfg.gaming.auto_detect,
        None::<&str>,
    )?;
    let chatter = CheckMenuItem::with_id(
        app,
        "chatter",
        "Idle chatter (a remark now and then)",
        true,
        cfg.idle.enabled,
        None::<&str>,
    )?;
    let reset = MenuItem::with_id(app, "reset", "Reset position", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &status,
            &PredefinedMenuItem::separator(app)?,
            &gaming,
            &auto,
            &chatter,
            &reset,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )?;

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(Image::from_bytes(ICON_ACTIVE)?)
        .tooltip("Huohuo — awake")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "gaming" => hibernate::dispatch(app, Action::Toggle),
            "auto" => toggle_auto_detect(app),
            "chatter" => toggle_chatter(app),
            "reset" => window::reset_position(app),
            "quit" => crate::quit(app),
            _ => {}
        })
        .build(app)?;

    app.manage(TrayHandles { status, gaming, auto, chatter });
    Ok(())
}

fn toggle_auto_detect(app: &AppHandle) {
    let cfg = app.state::<ConfigState>();
    cfg.update(|c| c.gaming.auto_detect = !c.gaming.auto_detect);
    cfg.flush();
    let enabled = cfg.snapshot().gaming.auto_detect;
    if let Some(handles) = app.try_state::<TrayHandles>() {
        let _ = handles.auto.set_checked(enabled);
    }
}

fn toggle_chatter(app: &AppHandle) {
    let cfg = app.state::<ConfigState>();
    cfg.update(|c| c.idle.enabled = !c.idle.enabled);
    cfg.flush();
    let enabled = cfg.snapshot().idle.enabled;
    if let Some(handles) = app.try_state::<TrayHandles>() {
        let _ = handles.chatter.set_checked(enabled);
    }
}

/// Reflect the hibernation mode in the tray (icon, tooltip, menu).
pub fn update(app: &AppHandle, mode: Mode) {
    // Shown on hover in the taskbar / hidden icons, and as the first menu line.
    let (tooltip, status, icon) = match mode {
        Mode::Active => ("Huohuo — awake", "Huohuo is awake", ICON_ACTIVE),
        Mode::Hibernated(Reason::Manual) => (
            "Huohuo — hibernating (Gaming Mode)\nEverything is stopped. Wake her from this menu or with the hotkey.",
            "Hibernating (Gaming Mode)",
            ICON_HIBERNATED,
        ),
        Mode::Hibernated(Reason::Auto) => (
            "Huohuo — hibernating (game detected)\nShe wakes up ~6 s after the game closes.",
            "Hibernating (game detected)",
            ICON_HIBERNATED,
        ),
    };
    if let Some(handles) = app.try_state::<TrayHandles>() {
        let _ = handles.status.set_text(status);
        let _ = handles.gaming.set_checked(mode != Mode::Active);
    }
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_tooltip(Some(tooltip));
        if let Ok(image) = Image::from_bytes(icon) {
            let _ = tray.set_icon(Some(image));
        }
    }
}
