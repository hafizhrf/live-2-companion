//! Voice input: hold the push-to-talk hotkey, speak, let go — the speech is transcribed locally
//! and goes to her like a typed question (fast-path commands included). The dictation hotkey
//! records the same way, but the words are typed into the window the user is in (typing.rs).
//!
//! - Mic: `cpal` (CoreAudio / WASAPI), default input device, mixed to mono while recording.
//! - Speech-to-text: whisper.cpp's `whisper-server`, run as a local sidecar on 127.0.0.1 (like
//!   the voice engine). macOS uses Homebrew's `whisper-cpp`.
//! - Setup ("her ears"): nothing is downloaded behind the user's back. The first push-to-talk
//!   opens Settings → Voice input with a Download button (the official CUDA build on an NVIDIA
//!   PC, plus the `ggml-<name>.bin` model), like the voice and Claude setup.
//! - Nothing leaves the computer. The server stops after a few idle minutes and on Gaming Mode.

use crate::config::{ConfigState, ListenCfg};
use crate::hibernate::Service;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use serde::Serialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

const RATE: u32 = 16_000;
const MAX_RECORDING: Duration = Duration::from_secs(60);
const IDLE_STOP: Duration = Duration::from_secs(5 * 60);
const MODEL_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main";
/// A pinned release with Windows builds, downloaded directly: no GitHub API (rate-limited to
/// 60 requests an hour), and the newest release does not always ship binaries.
#[cfg(windows)]
const RELEASE: &str = "https://github.com/ggml-org/whisper.cpp/releases/download/v1.8.4";
/// Download sizes (MB) for the setup prompt.
const ENGINE_MB_CUDA: u64 = 436;
const ENGINE_MB_CPU: u64 = 4;

/// What a recording is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Push-to-talk: a message to her.
    Talk,
    /// Dictation: typed into the window that was in front when the key was pressed.
    Dictate,
}

struct Recording {
    kind: Kind,
    /// Dictation: the window to type into.
    target: Option<crate::typing::Target>,
    stop: mpsc::Sender<()>,
    done: mpsc::Receiver<Result<(Vec<f32>, u32), String>>,
}

struct Server {
    child: Child,
    port: u16,
    model: String,
}

#[derive(Default)]
pub struct Listen {
    recording: Mutex<Option<Recording>>,
    server: Mutex<Option<Server>>,
    last_used: Mutex<Option<Instant>>,
    /// Ears setup: a download is running, its progress, and the last error.
    installing: AtomicBool,
    percent: AtomicU64,
    failed: Mutex<Option<String>>,
}

/// Ears setup state for Settings → Voice input (`listen:setup` event).
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EarsState {
    /// missing / downloading / ready / error
    phase: &'static str,
    percent: u64,
    message: Option<String>,
    /// What a download still needs (MB): engine (when missing) + model.
    download_mb: u64,
    model: String,
}

/// Tell the widget what the ear is doing (her status text): listening / transcribing /
/// downloading, or idle.
fn state(app: &AppHandle, state: &str) {
    let _ = app.emit("listen:state", json!({ "state": state }));
}

/// An NVIDIA GPU (CUDA build of the engine), checked once.
fn has_nvidia() -> bool {
    static NVIDIA: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *NVIDIA.get_or_init(|| {
        let mut cmd = Command::new("nvidia-smi");
        cmd.arg("-L");
        cfg!(windows) && hidden(cmd).status().is_ok_and(|s| s.success())
    })
}

fn model_mb(model: &str) -> u64 {
    match model {
        "tiny" => 75,
        "base" => 142,
        "small" => 466,
        "medium" => 1500,
        _ => 3000,
    }
}

fn whisper_dir(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join("whisper"))
}

/// The engine and the model on disk, if both are there.
fn installed_paths(app: &AppHandle, cfg: &ListenCfg) -> Option<(PathBuf, PathBuf)> {
    let dir = whisper_dir(app).ok()?;
    let exe = find_server(&dir, cfg.server_path.as_deref())?;
    let model = dir.join(format!("ggml-{}.bin", cfg.model));
    model.is_file().then_some((exe, model))
}

/// A console program without a console window (the app has none, so Windows would open one).
fn hidden(mut cmd: Command) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    cmd
}

fn notice(app: &AppHandle, text: String) {
    eprintln!("[listen] {text}");
    let _ = app.emit("brain:notice", json!({ "text": text }));
}

impl Listen {
    /// Push-to-talk / dictation pressed: start recording.
    pub fn press(&self, app: &AppHandle, kind: Kind) {
        let cfg = app.state::<ConfigState>().snapshot().listen;
        if !cfg.enabled {
            return;
        }
        // Ears not set up yet: ask first (Settings → Voice input), never download on our own.
        if installed_paths(app, &cfg).is_none() {
            if self.installing.load(Ordering::SeqCst) {
                let p = self.percent.load(Ordering::SeqCst);
                notice(app, format!("Still downloading my ears… {p}%. Try again when it's done!"));
            } else {
                open_setup(app);
            }
            return;
        }
        let mut rec = self.recording.lock().unwrap();
        if rec.is_some() {
            return;
        }
        // Dictation: tell them now (before they speak) if the window in front can't be typed into.
        let target = match kind {
            Kind::Talk => None,
            Kind::Dictate => match crate::typing::check_target() {
                Ok(target) => target,
                Err(e) => return notice(app, e),
            },
        };
        let (stop_tx, stop_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = done_tx.send(record(stop_rx));
        });
        *rec = Some(Recording { kind, target, stop: stop_tx, done: done_rx });
        state(app, if kind == Kind::Dictate { "dictating" } else { "listening" });
        // Warm the engine meanwhile: by the time they let go it is ready.
        let app2 = app.clone();
        std::thread::spawn(move || {
            let listen = app2.state::<Listen>();
            if let Err(e) = listen.ensure_server(&app2) {
                eprintln!("[listen] warm-up: {e}");
                if listen.recording.lock().unwrap().is_none() {
                    notice(&app2, e); // released already: nobody else reports it
                }
            }
        });
    }

    /// Push-to-talk released: stop, transcribe, send to her (dictation: type it).
    pub fn release(&self, app: &AppHandle, kind: Kind) {
        let rec = {
            let mut slot = self.recording.lock().unwrap();
            if slot.as_ref().is_none_or(|r| r.kind != kind) {
                return; // the other hotkey's recording
            }
            slot.take()
        };
        let Some(rec) = rec else { return };
        let _ = rec.stop.send(());
        let app = app.clone();
        std::thread::spawn(move || {
            let result = rec.done.recv().map_err(|e| e.to_string()).and_then(|r| r);
            let text = result.and_then(|(samples, rate)| {
                let speech = trim_silence(&resample(&samples, rate, RATE));
                if speech.len() < (RATE as usize) / 4 {
                    return Ok(String::new()); // a tap, or nothing said
                }
                state(&app, "transcribing");
                app.state::<Listen>().transcribe(&app, &wav(&speech))
            });
            state(&app, "idle");
            match text {
                Ok(text) if !text.is_empty() && rec.kind == Kind::Dictate => dictated(&app, rec.target, &text),
                Ok(text) if !text.is_empty() => {
                    eprintln!("[listen] heard: {text}");
                    if let Err(e) = app.state::<crate::brain::Brain>().send(&app, text) {
                        notice(&app, e);
                    }
                }
                Ok(_) => notice(&app, "I didn't catch that… hold the key while you speak.".into()),
                Err(e) => notice(&app, e),
            }
        });
    }

    /// Speech to text. With "Detect automatically", Whisper can pick any of ~100 languages and,
    /// on short or unclear speech, lands on one nobody spoke (and then invents a sentence in it,
    /// e.g. French "Merci beaucoup pour votre attention."). Only Indonesian, English and
    /// Japanese are accepted: anything else is transcribed again in the conversation language.
    fn transcribe(&self, app: &AppHandle, wav: &[u8]) -> Result<String, String> {
        let spoken = app.state::<ConfigState>().snapshot().listen.language;
        if spoken.trim() != "auto" {
            return Ok(self.inference(app, wav, None)?.0);
        }
        let (text, detected) = self.inference(app, wav, None)?;
        if detected.as_deref().map_or(true, |l| ["en", "english", "id", "indonesian", "ja", "japanese"].contains(&l)) {
            return Ok(text);
        }
        let fallback = crate::brain::subtitle_language(app);
        eprintln!("[listen] heard {detected:?} ({text:?}); again as {fallback}");
        Ok(self.inference(app, wav, Some(fallback))?.0)
    }

    /// One request to the engine: the transcript and the language it detected.
    fn inference(&self, app: &AppHandle, wav: &[u8], language: Option<&str>) -> Result<(String, Option<String>), String> {
        let port = self.ensure_server(app)?;
        *self.last_used.lock().unwrap() = Some(Instant::now());
        let boundary = "----huohuo-ear-7f3a";
        let mut body = Vec::with_capacity(wav.len() + 512);
        let field = |body: &mut Vec<u8>, name: &str, value: &str| {
            body.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes());
        };
        field(&mut body, "response_format", "verbose_json");
        field(&mut body, "temperature", "0.0");
        if let Some(language) = language {
            field(&mut body, "language", language);
        }
        body.extend(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n")
                .as_bytes(),
        );
        body.extend_from_slice(wav);
        body.extend(format!("\r\n--{boundary}--\r\n").as_bytes());
        let agent: ureq::Agent =
            ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(120))).build().into();
        let mut resp = agent
            .post(&format!("http://127.0.0.1:{port}/inference"))
            .header("Content-Type", &format!("multipart/form-data; boundary={boundary}"))
            .send(&body[..])
            .map_err(|e| format!("The speech engine did not answer: {e}"))?;
        let text = resp.body_mut().read_to_string().unwrap_or_default();
        let v: Value = serde_json::from_str(&text).map_err(|_| format!("The speech engine said: {text}"))?;
        let detected = v["language"].as_str().map(|l| l.trim().to_lowercase()).filter(|l| !l.is_empty());
        Ok((clean_transcript(v["text"].as_str().unwrap_or_default()), detected))
    }

    /// The running server's port, starting it if necessary (the ears must be set up).
    fn ensure_server(&self, app: &AppHandle) -> Result<u16, String> {
        let cfg = app.state::<ConfigState>().snapshot().listen;
        let mut server = self.server.lock().unwrap();
        if let Some(s) = server.as_mut() {
            if s.model == cfg.model && matches!(s.child.try_wait(), Ok(None)) {
                return Ok(s.port);
            }
            let _ = s.child.kill();
            *server = None;
        }
        let (exe, model) =
            installed_paths(app, &cfg).ok_or("My ears are not downloaded yet: Settings → Voice input.")?;
        let port = std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map_err(|e| e.to_string())?.port();
        let threads = std::thread::available_parallelism().map(|n| n.get().min(8)).unwrap_or(4).to_string();
        let mut cmd = Command::new(&exe);
        cmd.args(["-m", &model.display().to_string(), "--host", "127.0.0.1", "--port", &port.to_string()])
            .args(["-l", cfg.language.trim(), "-t", &threads])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(parent) = exe.parent() {
            cmd.current_dir(parent); // Windows: its DLLs sit next to it
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = cmd.spawn().map_err(|e| format!("Could not start the speech engine: {e}"))?;
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if ureq::get(&format!("http://127.0.0.1:{port}/")).call().is_ok() {
                break;
            }
            if Instant::now() > deadline || !matches!(child.try_wait(), Ok(None)) {
                let _ = child.kill();
                return Err("The speech engine did not start.".into());
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        eprintln!("[listen] speech engine up ({}, port {port})", cfg.model);
        *server = Some(Server { child, port, model: cfg.model });
        *self.last_used.lock().unwrap() = Some(Instant::now());
        Ok(port)
    }

    /// Ears setup state for Settings.
    pub fn status(&self, app: &AppHandle) -> EarsState {
        let cfg = app.state::<ConfigState>().snapshot().listen;
        let engine_missing = whisper_dir(app).ok().and_then(|d| find_server(&d, cfg.server_path.as_deref())).is_none();
        let model_missing = whisper_dir(app).map_or(true, |d| !d.join(format!("ggml-{}.bin", cfg.model)).is_file());
        let engine_mb = if !engine_missing { 0 } else if has_nvidia() { ENGINE_MB_CUDA } else { ENGINE_MB_CPU };
        let download_mb = engine_mb + if model_missing { model_mb(&cfg.model) } else { 0 };
        let failed = self.failed.lock().unwrap().clone();
        let phase = if self.installing.load(Ordering::SeqCst) {
            "downloading"
        } else if !engine_missing && !model_missing {
            "ready"
        } else if failed.is_some() {
            "error"
        } else {
            "missing"
        };
        EarsState { phase, percent: self.percent.load(Ordering::SeqCst), message: failed, download_mb, model: cfg.model }
    }

    fn emit_status(&self, app: &AppHandle) {
        let _ = app.emit("listen:setup", self.status(app));
    }

    /// Download what the ears still need, in the background (Settings → Download).
    pub fn start_install(&self, app: &AppHandle) {
        if self.installing.swap(true, Ordering::SeqCst) {
            return;
        }
        *self.failed.lock().unwrap() = None;
        self.percent.store(0, Ordering::SeqCst);
        self.emit_status(app);
        let app = app.clone();
        std::thread::spawn(move || {
            let listen = app.state::<Listen>();
            let cfg = app.state::<ConfigState>().snapshot().listen;
            let result = install(&app, &cfg, &|p| {
                listen.percent.store(p, Ordering::SeqCst);
                listen.emit_status(&app);
                let _ = app.emit("listen:state", json!({ "state": "downloading", "percent": p }));
            });
            listen.installing.store(false, Ordering::SeqCst);
            state(&app, "idle");
            match result {
                Ok(()) => {
                    let key = app.state::<ConfigState>().snapshot().hotkeys.push_to_talk.replace("CmdOrCtrl", "Ctrl");
                    notice(&app, format!("My ears are ready! Hold {key} and talk to me."));
                }
                Err(e) => {
                    eprintln!("[listen] setup: {e}");
                    *listen.failed.lock().unwrap() = Some(e);
                }
            }
            listen.emit_status(&app);
        });
    }

    pub fn stop_server(&self) {
        if let Some(mut s) = self.server.lock().unwrap().take() {
            let _ = s.child.kill();
            let _ = s.child.wait();
            eprintln!("[listen] speech engine stopped");
        }
    }

    /// Called periodically: free the engine's memory after a while without speech.
    pub fn reap_idle(&self) {
        let idle = self.last_used.lock().unwrap().is_some_and(|t| t.elapsed() > IDLE_STOP);
        if idle && self.recording.lock().unwrap().is_none() {
            self.stop_server();
        }
    }
}

/// Dictation finished: type the words where the user is, and show them in her bubble so they
/// can check before pressing Enter. If they can't be typed, they go to the clipboard.
fn dictated(app: &AppHandle, target: Option<crate::typing::Target>, text: &str) {
    // Only the length: dictation goes into any app, its words stay out of the log.
    eprintln!("[listen] dictated {} characters", text.chars().count());
    match crate::typing::type_into(target, text) {
        Ok(()) => {
            let _ = app.emit("listen:typed", json!({ "text": text }));
        }
        Err(why) => {
            eprintln!("[listen] could not type: {why}");
            let paste = if cfg!(target_os = "macos") { "Cmd+V" } else { "Ctrl+V" };
            notice(
                app,
                match crate::typing::copy(text) {
                    Ok(()) => format!("{why} It's on your clipboard: paste it with {paste}."),
                    Err(_) => format!("{why} You said: \u{201c}{text}\u{201d}"),
                },
            );
        }
    }
}

/// Download the engine and the model where missing.
fn install(app: &AppHandle, cfg: &ListenCfg, on_progress: &dyn Fn(u64)) -> Result<(), String> {
    let dir = whisper_dir(app)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let engine_mb = if has_nvidia() { ENGINE_MB_CUDA } else { ENGINE_MB_CPU };
    let need_engine = find_server(&dir, cfg.server_path.as_deref()).is_none();
    let model = dir.join(format!("ggml-{}.bin", cfg.model));
    let need_model = !model.is_file();
    // One progress bar over both downloads, weighted by size.
    let (a, b) = (if need_engine { engine_mb } else { 0 }, if need_model { model_mb(&cfg.model) } else { 0 });
    let total = (a + b).max(1);
    if need_engine {
        install_server(&dir, &|p| on_progress(p * a / total))?;
    }
    if need_model {
        download(&format!("{MODEL_URL}/ggml-{}.bin", cfg.model), &model, &|p| on_progress((a * 100 + p * b) / total))?;
    }
    Ok(())
}

/// First push-to-talk without ears: open Settings → Voice input with the download prompt.
fn open_setup(app: &AppHandle) {
    let open = app.get_webview_window(crate::window::DETAIL).is_some();
    if !open {
        // A new window reads this once it has loaded.
        *crate::voice_setup::STARTUP_GUIDE.lock().unwrap() = Some("ears");
    }
    if let Err(e) = crate::window::open_detail(app) {
        eprintln!("[listen] could not open the setup: {e}");
        return;
    }
    if open {
        let _ = app.emit_to(crate::window::DETAIL, "detail:guide", "ears");
    }
}

#[tauri::command]
pub fn listen_setup_status(app: AppHandle) -> EarsState {
    app.state::<Listen>().status(&app)
}

#[tauri::command]
pub fn listen_setup_start(app: AppHandle) {
    app.state::<Listen>().start_install(&app);
}

/// Gaming Mode: the engine goes away (VRAM); it starts again on the next push-to-talk.
pub struct ListenService;

impl Service for ListenService {
    fn name(&self) -> &'static str {
        "listen"
    }

    fn suspend(&self, app: &AppHandle) -> Result<(), String> {
        app.state::<Listen>().stop_server();
        Ok(())
    }

    fn resume(&self, _app: &AppHandle) -> Result<(), String> {
        Ok(())
    }
}

// ---------------------------------------------------------------- recording

/// Record the default input device (mono f32) until `stop` fires or MAX_RECORDING passes.
fn record(stop: mpsc::Receiver<()>) -> Result<(Vec<f32>, u32), String> {
    let device = cpal::default_host().default_input_device().ok_or("No microphone found.")?;
    let supported = device.default_input_config().map_err(|e| format!("Microphone: {e}"))?;
    let channels = supported.channels().max(1) as usize;
    let rate = supported.sample_rate();
    let format = supported.sample_format();
    let buffer: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::new()));
    let err = |e: cpal::Error| eprintln!("[listen] mic: {e}");
    macro_rules! stream {
        ($t:ty, $to:expr) => {{
            let buf = buffer.clone();
            device.build_input_stream::<$t, _, _>(
                supported.config(),
                move |data: &[$t], _| {
                    let mut b = buf.lock().unwrap();
                    for frame in data.chunks(channels) {
                        b.push(frame.iter().map(|s| $to(*s)).sum::<f32>() / frame.len() as f32);
                    }
                },
                err,
                None,
            )
        }};
    }
    let stream = match format {
        cpal::SampleFormat::F32 => stream!(f32, |s: f32| s),
        cpal::SampleFormat::I16 => stream!(i16, |s: i16| s as f32 / 32768.0),
        cpal::SampleFormat::U16 => stream!(u16, |s: u16| (s as f32 - 32768.0) / 32768.0),
        cpal::SampleFormat::I32 => stream!(i32, |s: i32| s as f32 / 2_147_483_648.0),
        other => return Err(format!("Unsupported microphone format {other:?}.")),
    }
    .map_err(|e| format!("Could not open the microphone: {e}"))?;
    stream.play().map_err(|e| format!("Could not start the microphone: {e}"))?;
    let _ = stop.recv_timeout(MAX_RECORDING);
    drop(stream);
    let samples = std::mem::take(&mut *buffer.lock().unwrap());
    Ok((samples, rate))
}

/// Linear resampling to `to` Hz (speech only; good enough for Whisper).
fn resample(samples: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || samples.is_empty() {
        return samples.to_vec();
    }
    let ratio = from as f64 / to as f64;
    let n = (samples.len() as f64 / ratio) as usize;
    (0..n)
        .map(|i| {
            let pos = i as f64 * ratio;
            let j = pos as usize;
            let frac = (pos - j as f64) as f32;
            let a = samples[j];
            let b = *samples.get(j + 1).unwrap_or(&a);
            a + (b - a) * frac
        })
        .collect()
}

/// Cut leading / trailing silence (20 ms windows under a level relative to the loudest part),
/// keeping a little margin. Empty when nothing was said.
fn trim_silence(samples: &[f32]) -> Vec<f32> {
    let win = (RATE / 50) as usize;
    let levels: Vec<f32> = samples.chunks(win).map(|c| (c.iter().map(|s| s * s).sum::<f32>() / c.len() as f32).sqrt()).collect();
    let peak = levels.iter().cloned().fold(0.0, f32::max);
    if peak < 0.01 {
        return Vec::new(); // only background noise
    }
    let gate = (peak * 0.12).max(0.006);
    let first = levels.iter().position(|l| *l > gate).unwrap_or(0);
    let last = levels.iter().rposition(|l| *l > gate).unwrap_or(levels.len().saturating_sub(1));
    let start = first.saturating_sub(10) * win; // 200 ms margin
    let end = ((last + 15) * win).min(samples.len()); // 300 ms margin
    samples[start..end.max(start)].to_vec()
}

/// 16-bit PCM mono WAV.
fn wav(samples: &[f32]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend(b"RIFF");
    out.extend((36 + data_len).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes()); // PCM
    out.extend(1u16.to_le_bytes()); // mono
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 2).to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(data_len.to_le_bytes());
    for s in samples {
        out.extend(((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    out
}

/// Whisper's output without its bracketed noise tags ("[BLANK_AUDIO]", "(music)") and the
/// phrases it invents on near-silence.
fn clean_transcript(text: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in text.chars() {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = out.to_lowercase();
    // Subtitle credits and outros from its training videos, in the languages it drifts into.
    let invented = [
        "thank you.",
        "thanks for watching!",
        "thank you for watching.",
        "you",
        ".",
        "merci beaucoup pour votre attention.",
        "merci d'avoir regardé cette vidéo.",
        "merci.",
        "terima kasih.",
        "terima kasih telah menonton.",
        "terima kasih sudah menonton.",
        "ご視聴ありがとうございました",
        "ご視聴ありがとうございました。",
        "untertitel im auftrag des zdf, 2017",
        "untertitel der amara.org-community",
        "sous-titres réalisés par la communauté d'amara.org",
        "sottotitoli creati dalla comunità amara.org",
    ];
    if invented.contains(&lower.as_str()) || lower.contains("amara.org") {
        return String::new();
    }
    out
}

// ---------------------------------------------------------------- the engine

/// `whisper-server`: configured path, our own download, or an installed one (Homebrew, PATH).
fn find_server(dir: &Path, configured: Option<&str>) -> Option<PathBuf> {
    let name = if cfg!(windows) { "whisper-server.exe" } else { "whisper-server" };
    if let Some(p) = configured.map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    let mut candidates = vec![dir.join("engine").join(name)];
    if let Ok(found) = find_in(&dir.join("engine"), name) {
        candidates.push(found);
    }
    candidates.extend(std::env::var_os("PATH").map(|p| std::env::split_paths(&p).map(|d| d.join(name)).collect::<Vec<_>>()).unwrap_or_default());
    candidates.extend([PathBuf::from("/opt/homebrew/bin").join(name), PathBuf::from("/usr/local/bin").join(name)]);
    candidates.into_iter().find(|p| p.is_file())
}

fn find_in(dir: &Path, name: &str) -> Result<PathBuf, String> {
    for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Ok(found) = find_in(&path, name) {
                return Ok(found);
            }
        } else if path.file_name().is_some_and(|n| n.eq_ignore_ascii_case(name)) {
            return Ok(path);
        }
    }
    Err("not found".into())
}

/// Download `url` to `to` (via a `.part` file), reporting whole percents to `on_progress`.
fn download(url: &str, to: &Path, on_progress: &dyn Fn(u64)) -> Result<(), String> {
    use std::io::{Read, Write};
    eprintln!("[listen] downloading {url}");
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_recv_body(Some(Duration::from_secs(1800)))
        .build()
        .into();
    let mut resp = agent.get(url).call().map_err(|e| format!("Could not download my ears: {e}"))?;
    let total: u64 = resp.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse().ok()).unwrap_or(0);
    let part = to.with_extension("part");
    let mut file = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut reader = resp.body_mut().with_config().limit(u64::MAX).reader();
    let mut buf = vec![0u8; 256 * 1024];
    let (mut done, mut shown) = (0u64, u64::MAX);
    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("Could not download my ears: {e}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        let percent = if total > 0 { done * 100 / total } else { 0 };
        if percent != shown {
            shown = percent;
            on_progress(percent);
        }
    }
    drop(file);
    std::fs::rename(&part, to).map_err(|e| e.to_string())
}

/// Windows: fetch the official whisper.cpp build (CUDA when an NVIDIA GPU is present) into
/// `<dir>/engine`. Elsewhere: explain how to install it.
fn install_server(dir: &Path, on_progress: &dyn Fn(u64)) -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        let asset = if has_nvidia() { "whisper-cublas-12.4.0-bin-x64.zip" } else { "whisper-bin-x64.zip" };
        let zip = dir.join("engine.zip");
        download(&format!("{RELEASE}/{asset}"), &zip, on_progress)?;
        let engine = dir.join("engine");
        let _ = std::fs::remove_dir_all(&engine);
        std::fs::create_dir_all(&engine).map_err(|e| e.to_string())?;
        // Windows' own tar (bsdtar) unpacks zip files.
        let mut tar = Command::new("tar");
        tar.arg("-xf").arg(&zip).arg("-C").arg(&engine);
        let status = hidden(tar).status().map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(&zip);
        if !status.success() {
            return Err("Could not unpack my ears (the speech engine).".into());
        }
        find_in(&engine, "whisper-server.exe")
    }
    #[cfg(not(windows))]
    {
        let _ = (dir, on_progress);
        Err("The speech engine is not installed. On macOS: brew install whisper-cpp".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_is_trimmed_and_noise_is_empty() {
        let mut s = vec![0.001f32; RATE as usize]; // 1 s of hiss
        s.extend((0..RATE as usize / 2).map(|i| (i as f32 * 0.05).sin() * 0.4)); // 0.5 s of "speech"
        s.extend(vec![0.001f32; RATE as usize]);
        let t = trim_silence(&s);
        assert!(t.len() > RATE as usize / 2 && t.len() < RATE as usize, "{}", t.len());
        assert!(trim_silence(&vec![0.002f32; RATE as usize]).is_empty());
    }

    #[test]
    fn resample_and_wav() {
        let s: Vec<f32> = (0..48_000).map(|i| (i as f32 / 48.0).sin()).collect();
        assert_eq!(resample(&s, 48_000, 16_000).len(), 16_000);
        let w = wav(&[0.0, 1.0]);
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(w.len(), 48);
        assert_eq!(&w[46..], &32767i16.to_le_bytes());
    }

    #[test]
    fn transcript_cleanup() {
        assert_eq!(clean_transcript(" [BLANK_AUDIO] "), "");
        assert_eq!(clean_transcript(" Thank you."), "");
        assert_eq!(clean_transcript(" Merci beaucoup pour votre attention."), "");
        assert_eq!(clean_transcript(" (music) Volume 30, please."), "Volume 30, please.");
    }
}
