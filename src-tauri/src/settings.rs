//! Settings (the conversation window's Settings tab): read the whole config, apply a partial
//! update, and make every change take effect right away — no restart, no hand-editing JSON.

use crate::brain::Brain;
use crate::config::{Config, ConfigState};
use crate::tts::Tts;
use crate::window;
use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    config: Config,
    version: String,
    config_dir: String,
    /// Dev build (`pnpm tauri dev`): "start with Windows" would register a binary that needs the
    /// dev server, so it is only offered in the installed app.
    dev: bool,
    autostart: bool,
}

pub(crate) fn view_of(app: &AppHandle) -> SettingsView {
    view(app)
}

fn view(app: &AppHandle) -> SettingsView {
    SettingsView {
        config: app.state::<ConfigState>().snapshot(),
        version: app.package_info().version.to_string(),
        config_dir: app.path().app_config_dir().map(|p| p.display().to_string()).unwrap_or_default(),
        dev: cfg!(debug_assertions),
        autostart: autostart::enabled(),
    }
}

#[tauri::command]
pub fn settings_get(app: AppHandle) -> SettingsView {
    view(&app)
}

/// Merge `patch` (a partial config, camelCase like config.json) into the config and apply it.
#[tauri::command]
pub async fn settings_update(app: AppHandle, patch: Value) -> Result<SettingsView, String> {
    let state = app.state::<ConfigState>();
    let before = state.snapshot();
    let mut merged = serde_json::to_value(&before).map_err(|e| e.to_string())?;
    merge(&mut merged, patch);
    let mut after: Config = serde_json::from_value(merged).map_err(|e| format!("Invalid setting: {e}"))?;
    validate(&mut after)?;

    // Size goes through the resize logic (keeps her feet in place, clamps to the screen).
    let new_height = (after.window.height != before.window.height).then_some(after.window.height);
    after.window = before.window.clone();
    state.update(|c| *c = after.clone());
    state.flush();

    let changed = |f: fn(&Config) -> Value| f(&before) != f(&after);

    if changed(|c| json!(c.hotkeys)) {
        let _ = app.global_shortcut().unregister_all();
        let errors = crate::register_hotkeys(&app);
        if !errors.is_empty() {
            return Err(errors.join("\n"));
        }
    }
    if changed(|c| {
        let b = &c.brain;
        json!([b.mode, b.fast_model, b.fast_effort, b.deep_model, b.deep_effort, b.permissions, b.add_dirs, b.claude_path, b.ask_permission])
    }) {
        app.state::<Brain>().restart_for_new_settings(&app);
    }
    if before.brain.language != after.brain.language {
        // The language rule lives in the system prompt: a fresh session picks it up.
        app.state::<Brain>().start_fresh_session(&app);
    }
    if changed(|c| {
        let t = &c.tts;
        json!([t.enabled, t.engine_dir, t.python, t.port, t.engine_config, t.ref_audio, t.ref_text, t.ref_lang])
    }) {
        // New engine setup: restart it in the background (a cold start takes a while).
        let tts_app = app.clone();
        std::thread::spawn(move || {
            let tts = tts_app.state::<Tts>();
            tts.stop();
            tts.warm(&tts_app);
        });
    }
    if changed(|c| json!([c.tts.enabled, c.tts.volume, c.tts.muted, c.tts.engine_dir, c.tts.ref_audio])) {
        if after.tts.muted {
            app.state::<Tts>().stop();
        }
        let _ = app.emit("tts:settings", crate::tts_settings_of(&app, &after));
    }
    if changed(|c| json!([c.render.max_fps, c.render.props])) {
        let _ = app.emit_to(window::MAIN, "widget:render", json!({ "maxFps": after.render.max_fps, "props": after.render.props }));
    }
    if let Some(height) = new_height {
        let resize_app = app.clone();
        // Window calls must not block the async runtime thread on Windows.
        let _ = app.run_on_main_thread(move || {
            let _ = window::resize_widget(&resize_app, Some(height));
        });
    }

    let v = view(&app);
    let _ = app.emit("settings:changed", &v);
    Ok(v)
}

#[tauri::command]
pub fn settings_set_autostart(app: AppHandle, enabled: bool) -> Result<SettingsView, String> {
    if cfg!(debug_assertions) {
        return Err("Start with Windows is available in the installed app.".into());
    }
    autostart::set(enabled)?;
    Ok(view(&app))
}

/// Open the config folder, the voice engine log, or the voice engine folder.
#[tauri::command]
pub fn settings_open(app: AppHandle, what: String) -> Result<(), String> {
    let path = match what.as_str() {
        "config" => app.path().app_config_dir().map_err(|e| e.to_string())?,
        "memory" => crate::memory::dir(&app.path().app_data_dir().map_err(|e| e.to_string())?),
        "ttsLog" => app.path().app_cache_dir().map_err(|e| e.to_string())?.join("tts.log"),
        "engine" => crate::voice_setup::engine_dir(&app, &app.state::<ConfigState>().snapshot().tts),
        _ => return Err(format!("Unknown location: {what}")),
    };
    if !path.exists() {
        return Err(format!("{} does not exist yet.", path.display()));
    }
    let opener = if cfg!(windows) { "explorer" } else { "open" };
    std::process::Command::new(opener).arg(&path).spawn().map(|_| ()).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- Settings → Memory

fn data_dir(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    app.path().app_data_dir().map_err(|e| e.to_string())
}

/// Her notes and the size of her archive.
#[tauri::command]
pub fn memory_overview(app: AppHandle) -> Result<Value, String> {
    Ok(crate::memory::overview(&data_dir(&app)?))
}

/// Replace one note file (`user` or `notes`) with the edited list. Used from the next session.
#[tauri::command]
pub fn memory_set_entries(app: AppHandle, file: String, entries: Vec<String>) -> Result<Value, String> {
    let which = crate::memory::parse_notes(&file).ok_or("file must be user or notes")?;
    let dir = data_dir(&app)?;
    crate::memory::set_entries(&dir, which, &entries)?;
    Ok(crate::memory::overview(&dir))
}

/// Forget the saved answers (the answer cache).
#[tauri::command]
pub fn memory_clear_answers(app: AppHandle) -> Result<Value, String> {
    let dir = data_dir(&app)?;
    crate::memory::clear_answers(&dir)?;
    Ok(crate::memory::overview(&dir))
}

/// Save everything she remembers as a JSON file the user picks. Returns the path, or None when
/// the dialog was cancelled.
#[tauri::command]
pub async fn memory_export(app: AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    let dir = data_dir(&app)?;
    let picked = app
        .dialog()
        .file()
        .set_title("Export Huohuo's memory")
        .set_file_name("huohuo-memory.json")
        .add_filter("JSON", &["json"])
        .blocking_save_file();
    let Some(path) = picked.and_then(|p| p.into_path().ok()) else { return Ok(None) };
    let count = tauri::async_runtime::spawn_blocking({
        let path = path.clone();
        move || crate::memory::export(&dir, &path)
    })
    .await
    .map_err(|e| e.to_string())??;
    eprintln!("[memory] exported {count} messages to {}", path.display());
    Ok(Some(path.display().to_string()))
}

/// Let her say a sample line (the widget plays it like any answer).
#[tauri::command]
pub fn voice_test(app: AppHandle) {
    let _ = app.emit_to(
        window::MAIN,
        "voice:test",
        json!({ "en": "Hello! This is how I sound right now.", "jp": "こんにちは！今の私の声は、こんな感じです。" }),
    );
}

fn merge(target: &mut Value, patch: Value) {
    match (target, patch) {
        (Value::Object(t), Value::Object(p)) => {
            for (k, v) in p {
                merge(t.entry(k).or_insert(Value::Null), v);
            }
        }
        (t, p) => *t = p,
    }
}

fn validate(c: &mut Config) -> Result<(), String> {
    let keys = [
        ("Gaming Mode", &c.hotkeys.gaming_mode),
        ("Ask", &c.hotkeys.chat),
        ("Look", &c.hotkeys.look),
        ("Snip", &c.hotkeys.snip),
        ("Translate", &c.hotkeys.translate),
        ("Talk", &c.hotkeys.push_to_talk),
        ("Dictate", &c.hotkeys.dictate),
    ];
    for (name, accel) in keys {
        accel.parse::<Shortcut>().map_err(|e| format!("{name} shortcut \"{accel}\" is not valid: {e}"))?;
    }
    for (i, (a, ka)) in keys.iter().enumerate() {
        if let Some((b, _)) = keys[i + 1..].iter().find(|(_, kb)| kb.eq_ignore_ascii_case(ka)) {
            return Err(format!("{a} and {b} use the same shortcut."));
        }
    }
    c.idle.min_minutes = c.idle.min_minutes.clamp(5, 24 * 60);
    c.idle.max_minutes = c.idle.max_minutes.clamp(c.idle.min_minutes, 24 * 60);
    c.tts.volume = c.tts.volume.clamp(0.0, 1.0);
    c.tts.streaming_mode = c.tts.streaming_mode.min(3);
    c.render.max_fps = c.render.max_fps.clamp(10, 144);
    c.brain.add_dirs.retain(|d| !d.trim().is_empty());
    if !c.brain.daily_budget_usd.is_finite() || c.brain.daily_budget_usd < 0.0 {
        c.brain.daily_budget_usd = 0.0;
    }
    c.gaming.game_exes.retain(|d| !d.trim().is_empty());
    c.gaming.ignore_exes.retain(|d| !d.trim().is_empty());
    for blank in [&mut c.tts.engine_dir, &mut c.tts.ref_audio, &mut c.tts.python, &mut c.brain.claude_path] {
        if blank.as_deref().is_some_and(|s| s.trim().is_empty()) {
            *blank = None;
        }
    }
    Ok(())
}

/// "Start with Windows": a value under HKCU\…\Run pointing at the installed exe.
mod autostart {
    #[cfg(windows)]
    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    #[cfg(windows)]
    const VALUE: &str = "Live2Companion";

    #[cfg(windows)]
    fn reg(args: &[&str]) -> std::io::Result<std::process::Output> {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("reg").args(args).creation_flags(0x0800_0000).output()
    }

    pub fn enabled() -> bool {
        #[cfg(windows)]
        {
            reg(&["query", KEY, "/v", VALUE]).is_ok_and(|o| o.status.success())
        }
        #[cfg(not(windows))]
        false
    }

    pub fn set(on: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            let out = if on {
                let exe = std::env::current_exe().map_err(|e| e.to_string())?;
                reg(&["add", KEY, "/v", VALUE, "/t", "REG_SZ", "/d", &format!("\"{}\"", exe.display()), "/f"])
            } else if enabled() {
                reg(&["delete", KEY, "/v", VALUE, "/f"])
            } else {
                return Ok(());
            }
            .map_err(|e| e.to_string())?;
            if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
        }
        #[cfg(not(windows))]
        {
            let _ = on;
            Err("Start at login is only implemented on Windows.".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_keeps_untouched_fields() {
        let mut base = json!({ "tts": { "volume": 0.8, "muted": false }, "idle": { "enabled": true } });
        merge(&mut base, json!({ "tts": { "volume": 0.5 } }));
        assert_eq!(base, json!({ "tts": { "volume": 0.5, "muted": false }, "idle": { "enabled": true } }));
    }

    #[test]
    fn validate_rejects_duplicate_and_bad_shortcuts() {
        let mut c = Config::default();
        c.hotkeys.chat = c.hotkeys.look.clone();
        assert!(validate(&mut c).is_err());
        let mut c = Config::default();
        c.hotkeys.look = "Ctrl+Nope".into();
        assert!(validate(&mut c).is_err());
        let mut c = Config::default();
        c.idle.min_minutes = 1;
        c.idle.max_minutes = 0;
        validate(&mut c).unwrap();
        assert_eq!((c.idle.min_minutes, c.idle.max_minutes), (5, 5));
    }
}
