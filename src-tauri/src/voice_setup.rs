//! Voice engine setup: find, download and install GPT-SoVITS so she can talk out of the box.
//!
//! - Where it lives: dev builds use `<repo>/engine/gpt-sovits` (gitignored), the installed app
//!   `%LOCALAPPDATA%\dev.live2companion.app\gpt-sovits`. `tts.engineDir` overrides both.
//! - The reference clip and its transcript ship with the app (`resources/voice`).
//! - First run without an engine: detect the NVIDIA GPU, pick the matching official Windows
//!   package (RTX 50 → the CUDA 12.8 "nvidia50" build), download it (~8–9 GB, resumable),
//!   extract it (Windows `tar`, or 7-Zip's standalone `7zr.exe` as a fallback), write the
//!   companion inference config, and start the engine. Progress: `voice:setup` events.

use crate::config::{ConfigState, TtsCfg};
use crate::tts::Tts;
use serde::Serialize;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

const PACKAGE_BASE: &str = "https://huggingface.co/lj1995/GPT-SoVITS-windows-package/resolve/main";
/// RTX 50 series need the CUDA 12.8 build.
const PACKAGE_RTX50: &str = "GPT-SoVITS-v2pro-20250604-nvidia50.7z";
const PACKAGE_DEFAULT: &str = "GPT-SoVITS-v2pro-20250604.7z";
const SEVEN_ZR: &str = "https://www.7-zip.org/a/7zr.exe";
/// Download + extracted engine need about this many times the archive size, free.
const SPACE_FACTOR: f64 = 2.3;
/// Inference config the app writes into the engine (v2Pro on the GPU, half precision).
pub const ENGINE_CONFIG: &str = "GPT_SoVITS/configs/companion_infer.yaml";
const ENGINE_CONFIG_YAML: &str = "custom:
  bert_base_path: GPT_SoVITS/pretrained_models/chinese-roberta-wwm-ext-large
  cnhuhbert_base_path: GPT_SoVITS/pretrained_models/chinese-hubert-base
  device: cuda
  is_half: true
  t2s_weights_path: GPT_SoVITS/pretrained_models/s1v3.ckpt
  version: v2Pro
  vits_weights_path: GPT_SoVITS/pretrained_models/v2Pro/s2Gv2Pro.pth
";

#[derive(Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SetupState {
    /// idle · checking · downloading · extracting · ready · error · unsupported
    pub phase: &'static str,
    pub received: u64,
    pub total: u64,
    pub message: Option<String>,
    pub gpu: Option<String>,
    pub engine_dir: String,
    /// First run: the user still has to choose (install the voice or not).
    pub needs_choice: bool,
}

#[derive(Default)]
pub struct VoiceSetup {
    state: Mutex<SetupState>,
    running: AtomicBool,
    cancel: AtomicBool,
}

// ---------------------------------------------------------------- paths

/// The engine folder: `tts.engineDir`, or the default for this build.
pub fn engine_dir(app: &AppHandle, cfg: &TtsCfg) -> PathBuf {
    match cfg.engine_dir.as_deref().filter(|d| !d.trim().is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => default_engine_dir(app),
    }
}

pub fn default_engine_dir(app: &AppHandle) -> PathBuf {
    if cfg!(debug_assertions) {
        // Dev: inside the repo, next to src-tauri (gitignored).
        tidy(&Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("engine").join("gpt-sovits"))
    } else {
        app.path().app_local_data_dir().unwrap_or_else(|_| std::env::temp_dir()).join("gpt-sovits")
    }
}

/// `d:\src-tauri\..\engine` → `D:\engine` (for display and comparisons; no disk access).
fn tidy(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            Component::Prefix(prefix) => {
                let p = prefix.as_os_str().to_string_lossy();
                out.push(match p.split_once(':') {
                    Some((drive, rest)) if drive.len() == 1 => format!("{}:{rest}", drive.to_ascii_uppercase()),
                    _ => p.into_owned(),
                });
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// The reference clip: `tts.refAudio`, or the one bundled with the app.
pub fn ref_audio(app: &AppHandle, cfg: &TtsCfg) -> PathBuf {
    match cfg.ref_audio.as_deref().filter(|d| !d.trim().is_empty()) {
        Some(path) => PathBuf::from(path),
        None => bundled_ref(app),
    }
}

fn bundled_ref(app: &AppHandle) -> PathBuf {
    let bundled = app.path().resource_dir().map(|d| d.join("voice").join("huohuo_ref.wav"));
    match bundled {
        Ok(p) if p.is_file() => p,
        // Dev before the first bundle copy: straight from the repo.
        _ => Path::new(env!("CARGO_MANIFEST_DIR")).join("resources").join("voice").join("huohuo_ref.wav"),
    }
}

pub fn installed(dir: &Path) -> bool {
    dir.join("api_v2.py").is_file() && (cfg!(not(windows)) || dir.join("runtime").join("python.exe").is_file())
}

/// Make sure the engine has the companion's inference config (v2Pro, CUDA, half precision).
pub fn ensure_engine_config(dir: &Path) -> std::io::Result<()> {
    let path = dir.join(ENGINE_CONFIG);
    if !path.is_file() {
        std::fs::create_dir_all(path.parent().unwrap_or(dir))?;
        std::fs::write(path, ENGINE_CONFIG_YAML)?;
    }
    Ok(())
}

// ---------------------------------------------------------------- setup

impl VoiceSetup {
    pub fn status(&self, app: &AppHandle) -> SetupState {
        let mut st = self.state.lock().unwrap().clone();
        let cfg = app.state::<ConfigState>().snapshot().tts;
        let dir = engine_dir(app, &cfg);
        st.engine_dir = dir.display().to_string();
        st.needs_choice = needs_choice(app);
        if !self.running.load(Ordering::SeqCst) && st.phase != "error" && st.phase != "unsupported" {
            st.phase = if installed(&dir) { "ready" } else { "idle" };
        }
        st
    }

    fn set(&self, app: &AppHandle, f: impl FnOnce(&mut SetupState)) {
        let snapshot = {
            let mut st = self.state.lock().unwrap();
            f(&mut st);
            st.clone()
        };
        let _ = app.emit("voice:setup", self.status_from(app, snapshot));
    }

    fn status_from(&self, app: &AppHandle, mut st: SetupState) -> SetupState {
        let cfg = app.state::<ConfigState>().snapshot().tts;
        st.engine_dir = engine_dir(app, &cfg).display().to_string();
        st.needs_choice = needs_choice(app);
        st
    }

    /// At startup: apply the installer's choice (first start after installing), resume an
    /// interrupted download, and say which guide the conversation window should open with:
    /// "setup" (the setup screen), "voice" (Settings → Voice with the download progress), or none.
    pub fn on_startup(&self, app: &AppHandle) -> Option<&'static str> {
        let fresh = apply_installer_choice(app);
        let config = app.state::<ConfigState>();
        let cfg = config.snapshot().tts;
        if installed(&engine_dir(app, &cfg)) {
            if !cfg.setup_done {
                config.update(|c| c.tts.setup_done = true);
            }
            return None;
        }
        if !cfg.setup_done {
            return Some("setup");
        }
        let pending = engine_dir(app, &cfg).parent().is_some_and(|p| p.join(".voice-setup").is_dir());
        if cfg.enabled && (pending || fresh) {
            self.start(app); // the installer's "install her voice", or resume a download
            return fresh.then_some("voice");
        }
        // Just installed without a voice: show the guide once (Claude status, add a voice later).
        fresh.then_some("setup")
    }

    pub fn start(&self, app: &AppHandle) {
        if self.running.swap(true, Ordering::SeqCst) {
            return;
        }
        // Installing means: voice on, choice made.
        app.state::<ConfigState>().update(|c| {
            c.tts.enabled = true;
            c.tts.setup_done = true;
        });
        app.state::<ConfigState>().flush();
        self.cancel.store(false, Ordering::SeqCst);
        let app = app.clone();
        std::thread::Builder::new()
            .name("voice-setup".into())
            .spawn(move || {
                let setup = app.state::<VoiceSetup>();
                let result = setup.run(&app);
                setup.running.store(false, Ordering::SeqCst);
                match result {
                    Ok(()) => {
                        setup.set(&app, |s| {
                            s.phase = "ready";
                            s.message = None;
                        });
                        let _ = app.emit("tts:settings", crate::tts_settings_of(&app, &app.state::<ConfigState>().snapshot()));
                        app.state::<Tts>().warm(&app);
                    }
                    Err(Outcome::Cancelled) => setup.set(&app, |s| {
                        s.phase = "idle";
                        s.message = Some("Paused. The download continues where it stopped.".into());
                    }),
                    Err(Outcome::Unsupported(msg)) => setup.set(&app, |s| {
                        s.phase = "unsupported";
                        s.message = Some(msg);
                    }),
                    Err(Outcome::Failed(msg)) => {
                        eprintln!("[voice-setup] {msg}");
                        setup.set(&app, |s| {
                            s.phase = "error";
                            s.message = Some(msg);
                        });
                    }
                }
            })
            .expect("spawn voice setup");
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    fn run(&self, app: &AppHandle) -> Result<(), Outcome> {
        let cfg = app.state::<ConfigState>().snapshot().tts;
        let dir = engine_dir(app, &cfg);
        if installed(&dir) {
            ensure_engine_config(&dir).map_err(fail)?;
            return Ok(());
        }
        self.set(app, |s| {
            *s = SetupState { phase: "checking", ..Default::default() };
        });
        if !cfg!(windows) {
            return Err(Outcome::Unsupported("Automatic setup is Windows-only. Point Settings → Voice to a GPT-SoVITS folder.".into()));
        }
        let gpu = nvidia_gpu().ok_or_else(|| {
            Outcome::Unsupported("Her voice needs an NVIDIA graphics card. She will use subtitles only.".into())
        })?;
        let package = if is_rtx50(&gpu) { PACKAGE_RTX50 } else { PACKAGE_DEFAULT };
        self.set(app, |s| s.gpu = Some(gpu.clone()));

        let parent = dir.parent().map(Path::to_path_buf).unwrap_or_else(|| dir.clone());
        let work = parent.join(".voice-setup");
        std::fs::create_dir_all(&work).map_err(fail)?;
        let archive = work.join(package);

        // Download (resumable).
        let url = format!("{PACKAGE_BASE}/{package}");
        let total = remote_size(&url).map_err(fail)?;
        if let Some(free) = free_space(&parent) {
            let have = archive.metadata().map(|m| m.len()).unwrap_or(0);
            let need = (total as f64 * SPACE_FACTOR) as u64 - have;
            if free < need {
                return Err(Outcome::Failed(format!(
                    "Not enough disk space on {}: {:.1} GB free, about {:.1} GB needed.",
                    parent.display(),
                    free as f64 / 1e9,
                    need as f64 / 1e9
                )));
            }
        }
        self.download(app, &url, &archive, total)?;

        // Extract next to the engine folder, then move the package folder into place.
        self.set(app, |s| {
            s.phase = "extracting";
            s.message = Some("Unpacking… this takes a few minutes.".into());
        });
        let out = work.join("extract");
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).map_err(fail)?;
        extract(&archive, &out, &work).map_err(Outcome::Failed)?;
        let engine = find_engine(&out).ok_or_else(|| Outcome::Failed("The package did not contain GPT-SoVITS.".into()))?;
        if dir.exists() {
            let _ = std::fs::remove_dir_all(&dir); // an incomplete earlier attempt
        }
        std::fs::create_dir_all(&parent).map_err(fail)?;
        std::fs::rename(&engine, &dir).map_err(fail)?;
        ensure_engine_config(&dir).map_err(fail)?;
        let _ = std::fs::remove_dir_all(&work);
        Ok(())
    }

    fn download(&self, app: &AppHandle, url: &str, path: &Path, total: u64) -> Result<(), Outcome> {
        let mut have = path.metadata().map(|m| m.len()).unwrap_or(0);
        if have > total {
            let _ = std::fs::remove_file(path);
            have = 0;
        }
        self.set(app, |s| {
            s.phase = "downloading";
            s.received = have;
            s.total = total;
            s.message = None;
        });
        if have == total {
            return Ok(());
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(30)))
            .timeout_recv_body(Some(Duration::from_secs(60)))
            .build()
            .into();
        let resp = agent
            .get(url)
            .header("Range", &format!("bytes={have}-"))
            .call()
            .map_err(|e| Outcome::Failed(format!("Download failed: {e}")))?;
        if resp.status() == 200 {
            have = 0; // the server ignored the range: start over
        }
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(have > 0)
            .truncate(have == 0)
            .open(path)
            .map_err(fail)?;
        let mut body = resp.into_body();
        let mut reader = body.as_reader();
        let mut buf = vec![0u8; 1 << 20];
        let mut last_emit = Instant::now();
        loop {
            if self.cancel.load(Ordering::SeqCst) {
                return Err(Outcome::Cancelled);
            }
            let n = reader.read(&mut buf).map_err(|e| Outcome::Failed(format!("Download interrupted: {e}")))?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n]).map_err(fail)?;
            have += n as u64;
            if last_emit.elapsed() > Duration::from_millis(500) {
                last_emit = Instant::now();
                self.set(app, |s| s.received = have);
            }
        }
        file.flush().map_err(fail)?;
        if have < total {
            return Err(Outcome::Failed("Download ended early. Try again to resume.".into()));
        }
        self.set(app, |s| s.received = have);
        Ok(())
    }
}

enum Outcome {
    Cancelled,
    Unsupported(String),
    Failed(String),
}

fn fail(e: impl std::fmt::Display) -> Outcome {
    Outcome::Failed(e.to_string())
}

fn remote_size(url: &str) -> Result<u64, String> {
    let resp = ureq::get(url)
        .header("Range", "bytes=0-0")
        .call()
        .map_err(|e| format!("Could not reach the download server: {e}"))?;
    let range = resp.headers().get("content-range").and_then(|v| v.to_str().ok()).unwrap_or_default();
    range
        .rsplit('/')
        .next()
        .and_then(|n| n.parse().ok())
        .or_else(|| resp.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse().ok()))
        .ok_or_else(|| "The download server did not report the file size.".into())
}

#[cfg(windows)]
fn hidden(cmd: &mut std::process::Command) -> &mut std::process::Command {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000) // CREATE_NO_WINDOW
}
#[cfg(not(windows))]
fn hidden(cmd: &mut std::process::Command) -> &mut std::process::Command {
    cmd
}

/// Name of the NVIDIA GPU, if any (via nvidia-smi, which ships with the driver).
fn nvidia_gpu() -> Option<String> {
    let out = hidden(std::process::Command::new("nvidia-smi").args(["--query-gpu=name", "--format=csv,noheader"]))
        .output()
        .ok()?;
    let name = String::from_utf8_lossy(&out.stdout).lines().next()?.trim().to_string();
    (out.status.success() && !name.is_empty()).then_some(name)
}

fn is_rtx50(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    ["RTX 50", "RTX50", "RTX PRO 6000 BLACKWELL", "RTX 5090", "RTX 5080", "RTX 5070", "RTX 5060", "RTX 5050"]
        .iter()
        .any(|k| n.contains(k))
}

/// Extract a .7z: Windows' own tar (libarchive) first, else 7-Zip's standalone 7zr.exe.
fn extract(archive: &Path, out: &Path, work: &Path) -> Result<(), String> {
    let tar = hidden(std::process::Command::new("tar").arg("-xf").arg(archive).arg("-C").arg(out)).status();
    if tar.is_ok_and(|s| s.success()) && find_engine(out).is_some() {
        return Ok(());
    }
    let seven = work.join("7zr.exe");
    if !seven.is_file() {
        let mut body = ureq::get(SEVEN_ZR).call().map_err(|e| format!("Could not get 7zr.exe: {e}"))?.into_body();
        let bytes = body.read_to_vec().map_err(|e| e.to_string())?;
        std::fs::write(&seven, bytes).map_err(|e| e.to_string())?;
    }
    let status = hidden(std::process::Command::new(&seven).arg("x").arg("-y").arg(format!("-o{}", out.display())).arg(archive))
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() { Ok(()) } else { Err("Unpacking the voice engine failed.".into()) }
}

/// The extracted folder that contains api_v2.py (the package has one top-level folder).
fn find_engine(out: &Path) -> Option<PathBuf> {
    if out.join("api_v2.py").is_file() {
        return Some(out.to_path_buf());
    }
    std::fs::read_dir(out).ok()?.flatten().map(|e| e.path()).find(|p| p.join("api_v2.py").is_file())
}

fn free_space(path: &Path) -> Option<u64> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let mut probe = path.to_path_buf();
        while !probe.exists() {
            probe = probe.parent()?.to_path_buf();
        }
        let wide: Vec<u16> = probe.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut free = 0u64;
        unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut free), None, None) }.ok()?;
        Some(free)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}

/// install-setup.json as the installer wrote it: UTF-16 LE with a BOM (NSIS
/// FileWriteUTF16LE), or UTF-8.
fn decode_text(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&units);
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    String::from_utf8_lossy(bytes).into_owned()
}

/// The installer's voice page writes install-setup.json into the config folder; apply it once.
/// Returns true when there was one (the first start after installing).
fn apply_installer_choice(app: &AppHandle) -> bool {
    let Ok(dir) = app.path().app_config_dir() else { return false };
    let path = dir.join("install-setup.json");
    let Ok(bytes) = std::fs::read(&path) else { return false };
    let _ = std::fs::remove_file(&path);
    let choice: serde_json::Value = serde_json::from_str(&decode_text(&bytes)).unwrap_or_default();
    let field = |k: &str| choice[k].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let config = app.state::<ConfigState>();
    match field("voice").as_deref() {
        Some("install") => {
            let dir = field("installDir").filter(|d| tidy(Path::new(d)) != tidy(&default_engine_dir(app)));
            config.update(|c| {
                c.tts.engine_dir = dir;
                c.tts.enabled = true;
                c.tts.setup_done = true;
            });
        }
        Some("existing") => {
            let usable = field("existingDir").filter(|d| voice_setup_check_dir(d.clone()).is_none());
            if let Some(dir) = &usable {
                let _ = ensure_engine_config(Path::new(dir));
            }
            config.update(|c| {
                c.tts.setup_done = usable.is_some(); // unusable: ask again in the app
                c.tts.enabled = usable.is_some();
                c.tts.engine_dir = usable;
            });
        }
        Some("none") => config.update(|c| {
            c.tts.enabled = false;
            c.tts.setup_done = true;
        }),
        _ => return false,
    }
    config.flush();
    true
}

/// Which guide the conversation window should open with (set at startup, read once).
pub static STARTUP_GUIDE: Mutex<Option<&'static str>> = Mutex::new(None);

#[tauri::command]
pub fn startup_guide() -> Option<&'static str> {
    STARTUP_GUIDE.lock().unwrap().take()
}

fn needs_choice(app: &AppHandle) -> bool {
    let cfg = app.state::<ConfigState>().snapshot().tts;
    !cfg.setup_done && !installed(&engine_dir(app, &cfg))
}

// ---------------------------------------------------------------- commands

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    gpu: Option<String>,
    /// The folder the engine would go to, and the free space there.
    dir: String,
    default_dir: String,
    free: Option<u64>,
    /// Roughly what the download + unpacking needs.
    needed: u64,
}

/// For the setup screen: the GPU and the free space where the engine would go.
#[tauri::command]
pub async fn voice_setup_probe(app: AppHandle, dir: Option<String>) -> Probe {
    let default_dir = default_engine_dir(&app);
    let target = dir.filter(|d| !d.trim().is_empty()).map(PathBuf::from).unwrap_or_else(|| default_dir.clone());
    let gpu = nvidia_gpu();
    let size: u64 = if gpu.as_deref().is_some_and(is_rtx50) { 8_840_000_000 } else { 8_190_000_000 };
    Probe {
        gpu,
        free: free_space(target.parent().unwrap_or(&target)),
        dir: target.display().to_string(),
        default_dir: default_dir.display().to_string(),
        needed: (size as f64 * SPACE_FACTOR) as u64,
    }
}

/// Is `dir` a usable GPT-SoVITS folder? Returns why not, or None when it is fine.
#[tauri::command]
pub fn voice_setup_check_dir(dir: String) -> Option<String> {
    let path = PathBuf::from(&dir);
    if !path.join("api_v2.py").is_file() {
        return Some("This folder has no api_v2.py. Pick the GPT-SoVITS folder itself.".into());
    }
    if cfg!(windows) && !path.join("runtime").join("python.exe").is_file() {
        return Some("No runtime\\python.exe here. Use the Windows package of GPT-SoVITS (or set tts.python in config.json).".into());
    }
    None
}

/// Use a GPT-SoVITS folder the user already has: no download.
#[tauri::command]
pub fn voice_setup_use_existing(app: AppHandle, dir: String) -> Result<(), String> {
    if let Some(problem) = voice_setup_check_dir(dir.clone()) {
        return Err(problem);
    }
    ensure_engine_config(Path::new(&dir)).map_err(|e| e.to_string())?;
    let config = app.state::<ConfigState>();
    config.update(|c| {
        c.tts.engine_dir = Some(dir);
        c.tts.enabled = true;
        c.tts.setup_done = true;
    });
    config.flush();
    let tts = app.state::<Tts>();
    tts.stop();
    tts.warm(&app);
    let setup = app.state::<VoiceSetup>();
    setup.set(&app, |s| {
        s.phase = "ready";
        s.message = None;
    });
    let _ = app.emit("tts:settings", crate::tts_settings_of(&app, &config.snapshot()));
    let _ = app.emit("settings:changed", crate::settings::view_of(&app));
    Ok(())
}

/// The first-run choice (also usable later): install her voice (into `dir`, or the default
/// location), or go without a voice.
#[tauri::command]
pub fn voice_setup_choose(app: AppHandle, install: bool, dir: Option<String>) {
    let config = app.state::<ConfigState>();
    let dir = dir.filter(|d| !d.trim().is_empty() && PathBuf::from(d) != default_engine_dir(&app));
    config.update(|c| {
        c.tts.setup_done = true;
        c.tts.enabled = install;
        if install {
            c.tts.engine_dir = dir;
        }
    });
    config.flush();
    if install {
        app.state::<VoiceSetup>().start(&app);
    } else {
        let setup = app.state::<VoiceSetup>();
        setup.set(&app, |_| {});
        let _ = app.emit("tts:settings", crate::tts_settings_of(&app, &config.snapshot()));
    }
    let _ = app.emit("settings:changed", crate::settings::view_of(&app));
}

#[tauri::command]
pub fn voice_setup_status(app: AppHandle) -> SetupState {
    app.state::<VoiceSetup>().status(&app)
}

#[tauri::command]
pub fn voice_setup_start(app: AppHandle) {
    app.state::<VoiceSetup>().start(&app);
}

#[tauri::command]
pub fn voice_setup_cancel(app: AppHandle) {
    app.state::<VoiceSetup>().cancel();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Network check against the real servers: `cargo test -- --ignored online`.
    #[test]
    #[ignore]
    fn online_package_size_and_resume() {
        println!("gpu: {:?}", nvidia_gpu());
        for package in [PACKAGE_RTX50, PACKAGE_DEFAULT] {
            let url = format!("{PACKAGE_BASE}/{package}");
            let size = remote_size(&url).unwrap();
            println!("{package}: {size} bytes");
            assert!(size > 7_000_000_000);
            let resp = ureq::get(&url).header("Range", "bytes=1000-1999").call().unwrap();
            assert_eq!(resp.status(), 206, "range requests must be honored for resuming");
            assert_eq!(resp.into_body().read_to_vec().unwrap().len(), 1000);
        }
        assert!(ureq::get(SEVEN_ZR).call().unwrap().status().is_success());
    }

    #[test]
    fn decodes_the_installer_choice() {
        let json = r#"{"voice":"install","installDir":"E:\\Ä\\gpt-sovits"}"#;
        let mut utf16 = vec![0xFF, 0xFE];
        utf16.extend(json.encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(decode_text(&utf16), json);
        assert_eq!(decode_text(json.as_bytes()), json);
        let v: serde_json::Value = serde_json::from_str(&decode_text(&utf16)).unwrap();
        assert_eq!(v["installDir"], "E:\\Ä\\gpt-sovits");
    }

    #[test]
    #[cfg(windows)]
    fn tidy_paths() {
        assert_eq!(
            tidy(Path::new(r"d:\Kerja\Kyou\companion\src-tauri\..\engine\gpt-sovits")),
            PathBuf::from(r"D:\Kerja\Kyou\companion\engine\gpt-sovits")
        );
    }

    #[test]
    fn picks_the_cuda_12_8_build_for_rtx_50() {
        assert!(is_rtx50("NVIDIA GeForce RTX 5050 Laptop GPU"));
        assert!(is_rtx50("NVIDIA GeForce RTX 5090"));
        assert!(!is_rtx50("NVIDIA GeForce RTX 4070 Laptop GPU"));
        assert!(!is_rtx50("NVIDIA GeForce RTX 3060"));
    }
}
