//! Local voice: a GPT-SoVITS `api_v2.py` server, managed as a child process.
//!
//! - Lazy: started when the user asks something (`warm`), so the model loads while Claude thinks,
//!   or on the first synthesis. Killed on hibernate (frees all its VRAM) and on quit.
//! - On Windows the child is put in a kill-on-close Job object, so it never outlives the app
//!   (crash, Ctrl+C in dev) and keeps holding GPU memory.
//! - `synthesize` returns WAV bytes for one sentence; the widget plays them with lip-sync.

use crate::config::{ConfigState, TtsCfg};
use crate::hibernate::Service;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

/// Streams the widget is playing right now; background pre-rendering yields to them.
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PRERENDERING: AtomicBool = AtomicBool::new(false);
/// Pre-rendering gives up after this long (e.g. Gaming Mode all evening); next start resumes.
const PRERENDER_MAX: Duration = Duration::from_secs(30 * 60);

/// Held while a widget stream runs (see [`Tts::live_stream`]).
pub struct LiveStream(());

impl Drop for LiveStream {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Ordering::SeqCst);
    }
}
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

#[derive(Debug, Clone, PartialEq)]
enum Phase {
    Off,
    Starting,
    Ready,
    Failed(String),
}

struct State {
    child: Option<Child>,
    phase: Phase,
}

pub struct Tts {
    state: Mutex<State>,
    changed: Condvar,
    /// Bumped on every start/stop so stale watcher threads give up.
    generation: AtomicU64,
}

impl Tts {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(State { child: None, phase: Phase::Off }),
            changed: Condvar::new(),
            generation: AtomicU64::new(0),
        }
    }

    /// Whether a voice is ready (otherwise the widget shows silent subtitles): enabled, engine
    /// installed, reference clip present.
    pub fn configured(app: &AppHandle, cfg: &TtsCfg) -> bool {
        cfg.enabled
            && crate::voice_setup::installed(&crate::voice_setup::engine_dir(app, cfg))
            && crate::voice_setup::ref_audio(app, cfg).is_file()
    }

    /// Start the server in the background if it is not running (no-op when not configured).
    pub fn warm(&self, app: &AppHandle) {
        let cfg = app.state::<ConfigState>().snapshot().tts;
        if !Self::configured(app, &cfg) || cfg.muted {
            return;
        }
        let mut st = self.state.lock().unwrap();
        self.reap_locked(&mut st);
        if matches!(st.phase, Phase::Off | Phase::Failed(_)) {
            self.start_locked(app, &cfg, &mut st);
        }
    }

    /// Synthesize one sentence, streaming the WAV (header, then PCM chunks) to `on_chunk` as it is
    /// generated. `on_chunk` returns false to cancel. Blocks until the server is up (first time:
    /// model load).
    pub fn synthesize(
        &self,
        app: &AppHandle,
        text: &str,
        on_chunk: &mut dyn FnMut(&[u8]) -> bool,
    ) -> Result<(), String> {
        let cfg = app.state::<ConfigState>().snapshot().tts;
        if !Self::configured(app, &cfg) {
            return Err("Voice is not set up.".into());
        }
        {
            let mut st = self.state.lock().unwrap();
            self.reap_locked(&mut st);
            if matches!(st.phase, Phase::Off | Phase::Failed(_)) {
                self.start_locked(app, &cfg, &mut st);
            }
            let deadline = Instant::now() + Duration::from_secs(cfg.startup_timeout_secs);
            while st.phase == Phase::Starting {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err("The voice engine is still starting.".into());
                }
                st = self.changed.wait_timeout(st, left).unwrap().0;
            }
            if let Phase::Failed(e) = &st.phase {
                return Err(e.clone());
            }
            if st.phase != Phase::Ready {
                return Err("The voice engine is stopped.".into());
            }
        }

        let ref_audio = crate::voice_setup::ref_audio(app, &cfg);
        let result = request(&cfg, &ref_audio, text, on_chunk);
        if let Err(e) = &result {
            if e.starts_with("connect:") {
                // The server went away (crash / killed): start fresh next time.
                let mut st = self.state.lock().unwrap();
                self.kill_locked(&mut st);
            }
        }
        result
    }

    /// Like [`Self::synthesize`], but kept on disk: a ready-made line is synthesized once and
    /// played from its file afterwards (no GPU). The key covers the text and every voice setting,
    /// so a new voice simply misses the cache.
    ///
    /// Ready-made lines are her *reserved* voice: they never wait for the engine to start (that
    /// takes ~45 s after boot). A line not rendered yet while the engine is still starting is
    /// skipped (subtitle only); [`Self::prerender`] fills the cache in the background.
    pub fn synthesize_cached(
        &self,
        app: &AppHandle,
        text: &str,
        on_chunk: &mut dyn FnMut(&[u8]) -> bool,
    ) -> Result<(), String> {
        let cfg = app.state::<ConfigState>().snapshot().tts;
        let Some(file) = cache_file(app, &cfg, text) else {
            return self.synthesize(app, text, on_chunk);
        };
        if let Ok(bytes) = std::fs::read(&file) {
            for chunk in bytes.chunks(32 * 1024) {
                if !on_chunk(chunk) {
                    break;
                }
            }
            return Ok(());
        }
        if !self.is_ready() {
            self.warm(app);
            return Err("This line has no recorded voice yet (the voice engine is starting).".into());
        }
        let dir = file.parent().map(PathBuf::from).unwrap_or_default();
        let mut all = Vec::new();
        let mut complete = true;
        let result = self.synthesize(app, text, &mut |chunk: &[u8]| {
            all.extend_from_slice(chunk);
            let go_on = on_chunk(chunk);
            complete &= go_on;
            go_on
        });
        // Only a whole line is kept (not one cut off by a cancel).
        if result.is_ok() && complete && all.len() > 44 {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(&file, &all);
        }
        result
    }

    /// Mark a widget stream as running until the guard drops.
    pub fn live_stream(&self) -> LiveStream {
        LIVE.fetch_add(1, Ordering::SeqCst);
        LiveStream(())
    }

    fn is_ready(&self) -> bool {
        let mut st = self.state.lock().unwrap();
        self.reap_locked(&mut st);
        st.phase == Phase::Ready
    }

    /// Record her ready-made lines (greetings, welcome back, easter eggs…) in the background, so
    /// they play from disk right away later, even straight after Windows starts. Only while the
    /// engine is already up, and never while she is actually talking. Once per app run.
    pub fn prerender(app: &AppHandle, texts: Vec<String>) {
        if PRERENDERING.swap(true, Ordering::SeqCst) {
            return;
        }
        let app = app.clone();
        std::thread::spawn(move || {
            let tts = app.state::<Tts>();
            let started = Instant::now();
            let mut recorded = 0;
            'lines: for text in texts {
                loop {
                    let cfg = app.state::<ConfigState>().snapshot().tts;
                    if started.elapsed() > PRERENDER_MAX || !Self::configured(&app, &cfg) || cfg.muted {
                        break 'lines;
                    }
                    if cache_file(&app, &cfg, &text).is_none_or(|f| f.is_file()) {
                        continue 'lines; // recorded already
                    }
                    if tts.is_ready() && LIVE.load(Ordering::SeqCst) == 0 {
                        break;
                    }
                    std::thread::sleep(Duration::from_secs(3));
                }
                // Give way to her real speech: a cut-off line is not kept and comes back later.
                let ok = tts.synthesize_cached(&app, &text, &mut |_| LIVE.load(Ordering::SeqCst) == 0);
                if ok.is_ok() {
                    recorded += 1;
                }
            }
            if recorded > 0 {
                eprintln!("[tts] recorded {recorded} ready-made lines");
            }
            PRERENDERING.store(false, Ordering::SeqCst);
        });
    }

    /// Kill the server (hibernate, quit, voice turned off).
    pub fn stop(&self) {
        let mut st = self.state.lock().unwrap();
        self.kill_locked(&mut st);
    }

    fn kill_locked(&self, st: &mut State) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if let Some(mut child) = st.child.take() {
            let _ = child.kill();
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        st.phase = Phase::Off;
        self.changed.notify_all();
    }

    /// Notice a server that exited on its own.
    fn reap_locked(&self, st: &mut State) {
        let exited = st.child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(Some(_))));
        if exited {
            st.child = None;
            if st.phase == Phase::Ready {
                st.phase = Phase::Off;
            }
        }
    }

    fn start_locked(&self, app: &AppHandle, cfg: &TtsCfg, st: &mut State) {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        if healthy(cfg.port) {
            // Someone (a previous run, or the user by hand) already serves on this port.
            st.phase = Phase::Ready;
            self.changed.notify_all();
            return;
        }
        match spawn(app, cfg) {
            Ok(child) => {
                st.child = Some(child);
                st.phase = Phase::Starting;
            }
            Err(e) => {
                eprintln!("[tts] {e}");
                st.phase = Phase::Failed(e);
                self.changed.notify_all();
                return;
            }
        }
        let app = app.clone();
        let (port, timeout) = (cfg.port, Duration::from_secs(cfg.startup_timeout_secs));
        std::thread::spawn(move || {
            let tts = app.state::<Tts>();
            let started = Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(500));
                if tts.generation.load(Ordering::SeqCst) != generation {
                    return;
                }
                let up = healthy(port);
                let mut st = tts.state.lock().unwrap();
                if tts.generation.load(Ordering::SeqCst) != generation {
                    return;
                }
                let exited = st.child.as_mut().is_none_or(|c| matches!(c.try_wait(), Ok(Some(_))));
                let next = if up {
                    Some(Phase::Ready)
                } else if exited {
                    Some(Phase::Failed(format!("The voice engine exited. See {}", log_path(&app).display())))
                } else if started.elapsed() > timeout {
                    Some(Phase::Failed("The voice engine took too long to start.".into()))
                } else {
                    None
                };
                if let Some(phase) = next {
                    eprintln!("[tts] {phase:?} after {:.1}s", started.elapsed().as_secs_f32());
                    if phase != Phase::Ready {
                        if let Some(mut c) = st.child.take() {
                            let _ = c.kill();
                        }
                    }
                    st.phase = phase;
                    tts.changed.notify_all();
                    return;
                }
            }
        });
    }
}

fn log_path(app: &AppHandle) -> PathBuf {
    app.path().app_cache_dir().unwrap_or_else(|_| std::env::temp_dir()).join("tts.log")
}

fn spawn(app: &AppHandle, cfg: &TtsCfg) -> Result<Child, String> {
    let dir = crate::voice_setup::engine_dir(app, cfg);
    let _ = crate::voice_setup::ensure_engine_config(&dir);
    if !dir.join("api_v2.py").is_file() {
        return Err(format!("api_v2.py not found in {}", dir.display()));
    }
    let python = match &cfg.python {
        Some(p) => PathBuf::from(p),
        None if cfg!(windows) => dir.join("runtime").join("python.exe"),
        None => PathBuf::from("python3"),
    };
    let log = log_path(app);
    if let Some(parent) = log.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let out = std::fs::File::create(&log).map_err(|e| format!("Could not write {}: {e}", log.display()))?;
    let err = out.try_clone().map_err(|e| e.to_string())?;

    let mut cmd = Command::new(&python);
    cmd.current_dir(&dir)
        .args(["api_v2.py", "-a", "127.0.0.1", "-p", &cfg.port.to_string(), "-c", &cfg.engine_config])
        .env("PYTHONIOENCODING", "utf-8")
        .stdin(Stdio::null())
        .stdout(Stdio::from(out))
        .stderr(Stdio::from(err));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let child = cmd.spawn().map_err(|e| format!("Could not start {}: {e}", python.display()))?;
    #[cfg(windows)]
    job::adopt(&child);
    eprintln!("[tts] starting GPT-SoVITS (pid {}), log: {}", child.id(), log.display());
    Ok(child)
}

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(timeout))
        .build()
        .into()
}

fn healthy(port: u16) -> bool {
    agent(Duration::from_millis(800))
        .get(&format!("http://127.0.0.1:{port}/docs"))
        .call()
        .is_ok_and(|r| r.status().is_success())
}

fn request(
    cfg: &TtsCfg,
    ref_audio: &std::path::Path,
    text: &str,
    on_chunk: &mut dyn FnMut(&[u8]) -> bool,
) -> Result<(), String> {
    let text = crate::speech::speakable_ja(text);
    if text.is_empty() {
        return Ok(()); // nothing speakable: the widget shows a silent subtitle
    }
    // Natural phrasing: split only at 。 (cut5 also breaks at 、 and every ".", with a pause each
    // time), and shorter gaps between fragments. `tts.params` can override both.
    let mut params: std::collections::BTreeMap<String, String> = [
        ("text_split_method", "cut3"),
        ("fragment_interval", "0.2"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    for (key, value) in &cfg.params {
        let value = match value {
            serde_json::Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        params.insert(key.clone(), value);
    }
    let mut req = agent(Duration::from_secs(60))
        .get(&format!("http://127.0.0.1:{}/tts", cfg.port))
        .query("text", &text)
        .query("text_lang", &cfg.text_lang)
        .query("ref_audio_path", &ref_audio.display().to_string())
        .query("prompt_text", &cfg.ref_text)
        .query("prompt_lang", &cfg.ref_lang)
        .query("media_type", "wav")
        // 0 = whole sentence at once; 1–3 = chunked (3 = fastest first audio, lower quality).
        .query("streaming_mode", &cfg.streaming_mode.min(3).to_string());
    for (key, value) in &params {
        req = req.query(key, value);
    }
    let resp = req.call().map_err(|e| format!("connect: {e}"))?;
    let status = resp.status();
    let mut body = resp.into_body();
    if !status.is_success() {
        let msg = body.read_to_string().unwrap_or_default();
        return Err(format!("Voice engine error {status}: {msg}"));
    }
    let mut reader = body.as_reader();
    let mut buf = vec![0u8; 32 * 1024];
    loop {
        use std::io::Read;
        let n = reader.read(&mut buf).map_err(|e| format!("connect: {e}"))?;
        if n == 0 {
            return Ok(());
        }
        if !on_chunk(&buf[..n]) {
            return Ok(()); // cancelled: dropping the connection stops the generation
        }
    }
}

#[cfg(windows)]
mod job {
    //! A kill-on-close Job object: children in it die when the app's last handle closes.
    use std::os::windows::io::AsRawHandle;
    use std::sync::OnceLock;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    static JOB: OnceLock<Option<usize>> = OnceLock::new();

    fn job() -> Option<HANDLE> {
        let raw = JOB.get_or_init(|| unsafe {
            let job = CreateJobObjectW(None, windows::core::PCWSTR::null()).ok()?;
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const core::ffi::c_void,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
            .ok()?;
            Some(job.0 as usize)
        });
        raw.map(|h| HANDLE(h as *mut core::ffi::c_void))
    }

    pub fn adopt(child: &std::process::Child) {
        if let Some(job) = job() {
            let process = HANDLE(child.as_raw_handle());
            if let Err(e) = unsafe { AssignProcessToJobObject(job, process) } {
                eprintln!("[tts] could not tie the voice engine to the app's lifetime: {e}");
            }
        }
    }
}

/// Hibernation: kill the server so it frees all VRAM; it starts again on demand.
pub struct TtsService;

impl Service for TtsService {
    fn name(&self) -> &'static str {
        "tts"
    }

    fn suspend(&self, app: &AppHandle) -> Result<(), String> {
        app.state::<Tts>().stop();
        Ok(())
    }

    fn resume(&self, _app: &AppHandle) -> Result<(), String> {
        Ok(())
    }
}

/// Where a ready-made line's recording lives (it may not exist yet).
fn cache_file(app: &AppHandle, cfg: &TtsCfg, text: &str) -> Option<PathBuf> {
    let dir = app.path().app_cache_dir().ok()?.join("voice-lines");
    Some(dir.join(format!("{:016x}.wav", cache_key(cfg, &crate::voice_setup::ref_audio(app, cfg), text))))
}

/// Cache key of a synthesized line: the text and everything that changes how it sounds.
fn cache_key(cfg: &TtsCfg, ref_audio: &impl std::fmt::Debug, text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    format!("{ref_audio:?}").hash(&mut h);
    cfg.ref_text.hash(&mut h);
    cfg.ref_lang.hash(&mut h);
    cfg.text_lang.hash(&mut h);
    cfg.engine_config.hash(&mut h);
    serde_json::to_string(&cfg.params).unwrap_or_default().hash(&mut h);
    h.finish()
}
