//! User config persisted as JSON in the app config dir
//! (macOS: ~/Library/Application Support/dev.live2companion.app/config.json,
//!  Windows: %APPDATA%\dev.live2companion.app\config.json).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WindowCfg {
    /// Logical position of the widget's top-left corner. `None` = bottom-right of the primary monitor.
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: f64,
    pub height: f64,
    /// Monitor she was last on, and her position relative to its top-left corner (in that
    /// monitor's logical px). Restored in physical px, so mixed scaling and a rearranged or
    /// missing monitor do not throw her somewhere else.
    pub monitor: Option<String>,
    pub rel_x: Option<f64>,
    pub rel_y: Option<f64>,
}

impl Default for WindowCfg {
    fn default() -> Self {
        Self { x: None, y: None, width: 380.0, height: 600.0, monitor: None, rel_x: None, rel_y: None }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HotkeyCfg {
    /// Toggle Gaming Mode (hard hibernation).
    pub gaming_mode: String,
    /// Open / close the ask palette (Cmd+P-like input bar).
    pub chat: String,
    /// Screenshot the active monitor and attach it to the next chat message.
    pub look: String,
    /// Select an area of the screen (snipping) and attach it to the next chat message.
    pub snip: String,
    /// Translate an area of the screen in place (again: the same area afresh).
    pub translate: String,
    /// Hold to talk to her (voice input).
    pub push_to_talk: String,
    /// Hold to dictate: what you say is typed into the window you are in (no Enter).
    pub dictate: String,
}

impl Default for HotkeyCfg {
    fn default() -> Self {
        Self {
            gaming_mode: "CmdOrCtrl+Shift+M".into(),
            chat: "CmdOrCtrl+Shift+Space".into(),
            look: "CmdOrCtrl+Shift+L".into(),
            snip: "CmdOrCtrl+Shift+S".into(),
            translate: "CmdOrCtrl+Shift+Y".into(),
            push_to_talk: "CmdOrCtrl+Shift+H".into(),
            dictate: "CmdOrCtrl+Shift+D".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BrainMode {
    /// Casual chat and quick screen reactions.
    Fast,
    /// Code analysis, debugging, complex questions.
    Deep,
    /// Pick Fast or Deep per message (route.rs), switching the model inside the session.
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PermissionProfile {
    /// `--restricted`: read-only file tools, web, a few read-only shell commands.
    Safe,
    /// A real assistant: runs commands, opens apps/terminals, creates and edits files; deleting
    /// and dangerous system commands are denied (see `brain::ASSISTANT_DENIED`).
    Assistant,
    /// Whatever the user's own Claude Code settings allow.
    Inherit,
    /// `--dangerously-skip-permissions`. Explicit opt-in only.
    Full,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BrainCfg {
    pub mode: BrainMode,
    pub fast_model: String,
    pub fast_effort: String,
    pub deep_model: String,
    pub deep_effort: String,
    pub permissions: PermissionProfile,
    /// Extra directories Claude may access (besides the home directory).
    pub add_dirs: Vec<String>,
    /// Explicit path to the `claude` executable; auto-detected when empty.
    pub claude_path: Option<String>,
    /// Conversation to resume (persisted so memory survives restarts and hibernation).
    pub session_id: Option<String>,
    /// Stop the idle Claude process after this many minutes (it resumes on the next message).
    pub idle_timeout_mins: u64,
    /// Ask the user (Allow / Deny card) for anything the profile does not pre-approve, instead
    /// of refusing it.
    pub ask_permission: bool,
    /// Start a fresh Claude session (memory brief instead of the whole history) when the user
    /// comes back after this many minutes, or right after the app starts.
    pub rotate_idle_mins: u64,
    /// …or once a turn's prompt grows past this many tokens.
    pub rotate_prompt_tokens: u64,
    /// The language she answers in (subtitles and detail). Her voice stays Japanese.
    pub language: Language,
    /// Soft daily cap (USD at list price, local day); 0 = off. Past it she uses the fast model
    /// and ready-made remarks for the rest of the day.
    pub daily_budget_usd: f64,
    /// Repeat a saved answer for the exact same general question (no tools, nothing personal
    /// or time-sensitive) instead of asking Claude again.
    pub answer_cache: bool,
}

/// Conversation language: what the user reads. `Auto` follows the user's latest message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    En,
    Id,
    Auto,
}

impl Default for BrainCfg {
    fn default() -> Self {
        Self {
            mode: BrainMode::Auto,
            fast_model: "haiku".into(),
            fast_effort: "low".into(),
            deep_model: "opus".into(),
            deep_effort: String::new(),
            permissions: PermissionProfile::Safe,
            add_dirs: Vec::new(),
            claude_path: None,
            session_id: None,
            idle_timeout_mins: 15,
            ask_permission: true,
            rotate_idle_mins: 30,
            rotate_prompt_tokens: 40_000,
            language: Language::En,
            daily_budget_usd: 0.0,
            answer_cache: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct GamingCfg {
    /// Auto-hibernate when a fullscreen app / listed game is in the foreground (Windows).
    pub auto_detect: bool,
    /// Treat any fullscreen foreground app as a game (not only `game_exes`).
    pub any_fullscreen: bool,
    pub poll_ms: u64,
    /// Consecutive positive polls before auto-hibernating.
    pub trigger_ticks: u32,
    /// Consecutive negative polls before auto-restoring.
    pub restore_ticks: u32,
    /// Executable names (case-insensitive), e.g. "valorant.exe".
    pub game_exes: Vec<String>,
    /// Fullscreen overlays that are not games (screenshot/recording tools, Task View, Start…).
    pub ignore_exes: Vec<String>,
}

impl Default for GamingCfg {
    fn default() -> Self {
        Self {
            auto_detect: true,
            any_fullscreen: true,
            poll_ms: 2000,
            trigger_ticks: 2,
            restore_ticks: 3,
            game_exes: Vec::new(),
            ignore_exes: [
                "snippingtool.exe", "screenclippinghost.exe", "screensketch.exe", "explorer.exe",
                "shellexperiencehost.exe", "startmenuexperiencehost.exe", "searchhost.exe",
                "searchapp.exe", "textinputhost.exe", "lockapp.exe", "gamebar.exe",
                "gamebarftserver.exe", "sharex.exe", "greenshot.exe", "lightshot.exe",
                "live2companion.exe",
            ]
            .map(String::from)
            .to_vec(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RenderCfg {
    pub max_fps: u32,
    /// Model path relative to the frontend root (`public/`).
    pub model: String,
    /// Extra zoom applied after fitting the model into the window.
    pub model_scale: f64,
    /// WebView2 browser args (Windows only). Must keep Tauri's default `--disable-features` list.
    pub webview_args: String,
    /// Toggleable model props (see `PROPS` in src/live2d/moods.ts), e.g. `{ "pillow": false }`.
    pub props: BTreeMap<String, bool>,
}

impl Default for RenderCfg {
    fn default() -> Self {
        Self {
            max_fps: 30,
            model: "models/huohuo/huohuo.model3.json".into(),
            model_scale: 1.0,
            webview_args:
                "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --force_low_power_gpu"
                    .into(),
            props: BTreeMap::from([("pillow".to_string(), false)]),
        }
    }
}

/// Local voice: a GPT-SoVITS `api_v2.py` server the app starts on demand and kills on hibernate.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TtsCfg {
    pub enabled: bool,
    /// GPT-SoVITS folder (contains `api_v2.py`). Empty = the default location (dev: the repo's
    /// `engine/gpt-sovits`; installed: the app's local data folder), see voice_setup.rs.
    pub engine_dir: Option<String>,
    /// The first-run choice was made (install the voice, or no voice for weaker PCs).
    pub setup_done: bool,
    /// Python to run it with; default `<engineDir>/runtime/python.exe` (the Windows package).
    pub python: Option<String>,
    pub port: u16,
    /// Inference config, relative to `engineDir`.
    pub engine_config: String,
    /// Reference clip of her voice (empty = the clip bundled with the app) and its exact
    /// transcript. Clip of her voice (3–10 s) and its exact transcript.
    pub ref_audio: Option<String>,
    pub ref_text: String,
    pub ref_lang: String,
    pub text_lang: String,
    /// GPT-SoVITS streaming: 0 = off (whole sentence), 1 = per sentence, 2 = medium (~0.5 s to
    /// first audio on an RTX 5050), 3 = fastest (~0.35 s, lower quality).
    pub streaming_mode: u8,
    /// Extra `/tts` parameters, e.g. { "speed_factor": 1.0, "top_k": 15 }.
    pub params: BTreeMap<String, serde_json::Value>,
    /// How long the first start (model load) may take.
    pub startup_timeout_secs: u64,
    pub volume: f64,
    pub muted: bool,
}

impl Default for TtsCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            engine_dir: None,
            setup_done: false,
            python: None,
            port: 9880,
            engine_config: "GPT_SoVITS/configs/tts_infer.yaml".into(),
            ref_audio: None,
            ref_text: "私が一息つくとき、静寂も休憩してる。".into(), // the bundled clip
            ref_lang: "ja".into(),
            text_lang: "ja".into(),
            streaming_mode: 2,
            params: BTreeMap::new(),
            startup_timeout_secs: 120,
            volume: 0.8,
            muted: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PalettePosition {
    /// Top center of the screen, like Spotlight / Cmd+P.
    #[default]
    Top,
    /// Bottom center, just above the taskbar.
    Bottom,
}

/// The ask palette (Ctrl+Shift+Space).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PaletteCfg {
    pub position: PalettePosition,
}

/// Idle chatter: a short spontaneous line now and then (see idle.rs).
/// Voice input (listen.rs).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ListenCfg {
    pub enabled: bool,
    /// Whisper model: tiny / base / small / medium (bigger = better, slower; small on a GPU).
    pub model: String,
    /// Spoken language code ("auto", "id", "en", "ja"…).
    pub language: String,
    /// Explicit `whisper-server` path; found automatically when empty.
    pub server_path: Option<String>,
}

impl Default for ListenCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            model: if cfg!(windows) { "small".into() } else { "base".into() },
            language: "auto".into(),
            server_path: None,
        }
    }
}

/// Translating an area of the screen (translate.rs).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TranslateCfg {
    /// Claude model for the vision call ("sonnet" reads manga far better than "haiku").
    pub model: String,
    /// Language to translate into.
    pub language: String,
}

impl Default for TranslateCfg {
    fn default() -> Self {
        Self { model: "sonnet".into(), language: "English".into() }
    }
}

/// Spotify Web API (spotify.rs). The login itself is in the OS credential store, not here.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SpotifyCfg {
    /// The user's own app's Client ID (Spotify Developer Dashboard). A public identifier.
    pub client_id: String,
    /// A login was saved (the token itself is in the credential store). Checking this instead of
    /// reading the store avoids a Keychain prompt on every Claude start.
    pub connected: bool,
}

/// Who writes her own remarks (greeting, idle chatter).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RemarkSource {
    /// Local lines picked by time of day / time away / the app in front. No tokens.
    #[default]
    Ready,
    /// Claude (fast model), from the time and the active window's title.
    Ai,
    /// Claude with a small screenshot of the screen. Costs the most.
    AiScreen,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct IdleCfg {
    pub enabled: bool,
    /// Where the start-up greeting comes from.
    pub greet_source: RemarkSource,
    /// Where idle chatter comes from.
    pub chatter_source: RemarkSource,
    /// Quiet time before a remark, randomized between these (minutes).
    pub min_minutes: u64,
    pub max_minutes: u64,
    /// Greet the user when the app starts (Claude-written when available).
    pub greet_on_start: bool,
    /// When the user was last around with her awake (unix seconds), for "welcome back after
    /// three days" greetings.
    pub last_seen: Option<u64>,
}

impl Default for IdleCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            greet_source: RemarkSource::Ready,
            chatter_source: RemarkSource::Ready,
            min_minutes: 5,
            max_minutes: 5,
            greet_on_start: true,
            last_seen: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub window: WindowCfg,
    pub hotkeys: HotkeyCfg,
    pub gaming: GamingCfg,
    pub render: RenderCfg,
    pub brain: BrainCfg,
    pub tts: TtsCfg,
    pub idle: IdleCfg,
    pub palette: PaletteCfg,
    pub spotify: SpotifyCfg,
    pub translate: TranslateCfg,
    pub listen: ListenCfg,
}

pub struct ConfigState {
    inner: Mutex<Config>,
    path: PathBuf,
    dirty: AtomicBool,
}

impl ConfigState {
    pub fn load(app: &AppHandle) -> Self {
        let dir = app
            .path()
            .app_config_dir()
            .unwrap_or_else(|_| std::env::temp_dir().join("live2companion"));
        let path = dir.join("config.json");
        let config = match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                eprintln!("[config] {} is invalid ({e}); using defaults", path.display());
                let _ = std::fs::rename(&path, path.with_extension("json.bak"));
                Config::default()
            }),
            Err(_) => Config::default(),
        };
        let state = Self { inner: Mutex::new(config), path, dirty: AtomicBool::new(true) };
        // Write once so the user can find and edit the file.
        state.flush();
        state
    }

    pub fn snapshot(&self) -> Config {
        self.inner.lock().unwrap().clone()
    }

    pub fn update(&self, f: impl FnOnce(&mut Config)) {
        f(&mut self.inner.lock().unwrap());
        self.dirty.store(true, Ordering::Release);
    }

    /// Write to disk if anything changed since the last flush.
    pub fn flush(&self) {
        if !self.dirty.swap(false, Ordering::AcqRel) {
            return;
        }
        let text = serde_json::to_string_pretty(&self.snapshot()).expect("config serializes");
        let tmp = self.path.with_extension("json.tmp");
        let result = std::fs::create_dir_all(self.path.parent().unwrap())
            .and_then(|_| std::fs::write(&tmp, text))
            .and_then(|_| std::fs::rename(&tmp, &self.path));
        if let Err(e) = result {
            eprintln!("[config] failed to save {}: {e}", self.path.display());
            self.dirty.store(true, Ordering::Release);
        }
    }
}
