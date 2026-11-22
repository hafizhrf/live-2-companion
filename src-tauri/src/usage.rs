//! Usage meter: what each brain turn cost and how fast it was, so token use can be measured
//! (and trimmed) instead of guessed.
//!
//! - One JSON line per turn in `<app data>/usage.jsonl` (`kind: "turn"`): tokens (input, cache
//!   read, cache write, output), the turn's cost at list price (the CLI only reports a running
//!   total per process, so the brain passes the difference), model, backend and job
//!   (chat / greeting / chatter), plus latency: input → first token → first spoken line.
//! - The widget reports the first audio chunk and the start of playback (`usage_mark`); those
//!   land as a second line (`kind: "audio"`) for the same turn.
//! - `usage_summary` adds up today per job and per model, and lists the latest turns.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager};

/// Audio marks later than this after the turn started belong to something else.
const AUDIO_WINDOW: Duration = Duration::from_secs(90);
const RECENT_TURNS: usize = 12;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TurnRecord {
    /// Unix time (ms) the turn started.
    pub ts: u64,
    pub turn: u64,
    pub backend: String,
    /// chat / greeting / chatter
    pub job: String,
    pub model: String,
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: u64,
    pub cost_usd: f64,
    pub total_ms: u64,
    pub first_token_ms: Option<u64>,
    pub first_line_ms: Option<u64>,
    pub error: bool,
    /// Filled from the matching audio line when summarizing.
    pub first_audio_ms: Option<u64>,
    pub playback_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct AudioRecord {
    turn: u64,
    first_audio_ms: Option<u64>,
    playback_ms: Option<u64>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Line {
    Turn(TurnRecord),
    Audio(AudioRecord),
}

/// A turn whose voice has not started yet.
struct AudioWait {
    started: Instant,
    record: AudioRecord,
}

#[derive(Default)]
pub struct Usage {
    audio: Mutex<Option<AudioWait>>,
    file: Mutex<()>,
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

/// Start of the local day (midnight) as unix ms.
pub fn local_midnight_ms() -> u64 {
    let now = now_ms();
    #[cfg(windows)]
    let since_midnight = {
        use windows::Win32::System::SystemInformation::GetLocalTime;
        let t = unsafe { GetLocalTime() };
        ((t.wHour as u64 * 60 + t.wMinute as u64) * 60 + t.wSecond as u64) * 1000 + t.wMilliseconds as u64
    };
    #[cfg(not(windows))]
    let since_midnight = std::process::Command::new("date")
        .arg("+%H %M %S")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| {
            let p: Vec<u64> = s.split_whitespace().filter_map(|n| n.parse().ok()).collect();
            (p.len() == 3).then(|| ((p[0] * 60 + p[1]) * 60 + p[2]) * 1000)
        })
        .unwrap_or(now % 86_400_000);
    now.saturating_sub(since_midnight)
}

fn log_path(app: &AppHandle) -> Option<PathBuf> {
    let dir = app.path().app_data_dir().ok()?;
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir.join("usage.jsonl"))
}

impl Usage {
    /// A turn started: its voice marks (if any) are measured from now.
    pub fn begin_turn(&self, app: &AppHandle, turn: u64) {
        let previous = self.audio.lock().unwrap().replace(AudioWait {
            started: Instant::now(),
            record: AudioRecord { turn, ..Default::default() },
        });
        // Audio arrived but playback never started (cleared): keep what was measured.
        if let Some(wait) = previous.filter(|w| w.record.first_audio_ms.is_some()) {
            self.append(app, &Line::Audio(wait.record));
        }
    }

    pub fn record_turn(&self, app: &AppHandle, record: TurnRecord) {
        eprintln!(
            "[usage] {} {} {}: in {} + cache read {} + cache write {}, out {}, ${:.4}, first token {:?} ms, first line {:?} ms",
            record.backend, record.job, record.model, record.input, record.cache_read, record.cache_write,
            record.output, record.cost_usd, record.first_token_ms, record.first_line_ms
        );
        self.append(app, &Line::Turn(record));
    }

    /// The widget's voice: `audio` = first audio chunk arrived, `playback` = it started playing.
    pub fn mark(&self, app: &AppHandle, stage: &str) {
        let mut audio = self.audio.lock().unwrap();
        let Some(wait) = audio.as_mut() else { return };
        let elapsed = wait.started.elapsed();
        if elapsed > AUDIO_WINDOW {
            *audio = None;
            return;
        }
        let ms = Some(elapsed.as_millis() as u64);
        match stage {
            "audio" if wait.record.first_audio_ms.is_none() => wait.record.first_audio_ms = ms,
            "playback" => {
                wait.record.playback_ms = ms;
                let done = audio.take().map(|w| w.record);
                drop(audio);
                if let Some(record) = done {
                    eprintln!("[usage] turn {}: first audio {:?} ms, playback {:?} ms", record.turn, record.first_audio_ms, record.playback_ms);
                    self.append(app, &Line::Audio(record));
                }
            }
            _ => {}
        }
    }

    fn append(&self, app: &AppHandle, line: &Line) {
        let Some(path) = log_path(app) else { return };
        let Ok(json) = serde_json::to_string(line) else { return };
        let _guard = self.file.lock().unwrap();
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut f| writeln!(f, "{json}"));
        if let Err(e) = written {
            eprintln!("[usage] could not write {}: {e}", path.display());
        }
    }

    /// What Claude cost today so far (USD at list price).
    pub fn spent_today(&self, app: &AppHandle) -> f64 {
        summarize(&self.read(app), local_midnight_ms()).today.cost_usd
    }

    fn read(&self, app: &AppHandle) -> Vec<TurnRecord> {
        let Some(path) = log_path(app) else { return Vec::new() };
        let text = {
            let _guard = self.file.lock().unwrap();
            std::fs::read_to_string(path).unwrap_or_default()
        };
        parse(&text)
    }
}

/// Turns from the log, with their audio marks merged in (oldest first).
fn parse(text: &str) -> Vec<TurnRecord> {
    let mut turns: Vec<TurnRecord> = Vec::new();
    let mut audio: BTreeMap<u64, AudioRecord> = BTreeMap::new();
    for line in text.lines() {
        match serde_json::from_str::<Line>(line) {
            Ok(Line::Turn(t)) => turns.push(t),
            Ok(Line::Audio(a)) => {
                audio.insert(a.turn, a);
            }
            Err(_) => {}
        }
    }
    // Turn ids restart with the app, so match each audio line to the latest turn with its id.
    for t in turns.iter_mut().rev() {
        if let Some(a) = audio.remove(&t.turn) {
            t.first_audio_ms = a.first_audio_ms;
            t.playback_ms = a.playback_ms;
        }
    }
    turns
}

/// One turn's tokens, for pricing.
pub struct Tokens {
    pub input: u64,
    pub cache_read: u64,
    pub cache_write_5m: u64,
    pub cache_write_1h: u64,
    pub output: u64,
}

/// API list price of a turn (USD) by model family, for when the CLI's running totals can't
/// give it (the first turn after a resume). $ per million tokens: (input, output, cache read);
/// cache writes cost 1.25× input (5 min) or 2× (1 h). Cached 2026-11; Haiku is dearer once the
/// prompt passes 100k tokens.
pub fn list_price(model: &str, t: &Tokens) -> Option<f64> {
    let m = model.to_lowercase();
    let prompt = t.input + t.cache_read + t.cache_write_5m + t.cache_write_1h;
    let (input, output, read) = if m.contains("haiku") {
        if prompt > 100_000 { (0.50, 2.50, 0.05) } else { (0.10, 0.50, 0.01) }
    } else if m.contains("sonnet") {
        (2.0, 10.0, 0.10)
    } else if m.contains("opus") {
        (4.0, 20.0, 0.20)
    } else if m.contains("fable") || m.contains("mythos") {
        (8.0, 40.0, 0.20)
    } else {
        return None;
    };
    let per = |n: u64, price: f64| n as f64 * price / 1_000_000.0;
    Some(
        per(t.input, input)
            + per(t.cache_read, read)
            + per(t.cache_write_5m, input * 1.25)
            + per(t.cache_write_1h, input * 2.0)
            + per(t.output, output),
    )
}

#[derive(Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Totals {
    pub turns: u64,
    /// Everything sent (input + cache read + cache write).
    pub prompt: u64,
    pub cache_read: u64,
    pub output: u64,
    pub cost_usd: f64,
}

impl Totals {
    fn add(&mut self, t: &TurnRecord) {
        self.turns += 1;
        self.prompt += t.input + t.cache_read + t.cache_write;
        self.cache_read += t.cache_read;
        self.output += t.output;
        self.cost_usd += t.cost_usd;
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub today: Totals,
    pub by_job: BTreeMap<String, Totals>,
    pub by_model: BTreeMap<String, Totals>,
    /// Newest first.
    pub recent: Vec<TurnRecord>,
}

fn summarize(turns: &[TurnRecord], since_ms: u64) -> Summary {
    let mut summary = Summary { today: Totals::default(), by_job: BTreeMap::new(), by_model: BTreeMap::new(), recent: Vec::new() };
    for t in turns.iter().filter(|t| t.ts >= since_ms) {
        summary.today.add(t);
        summary.by_job.entry(t.job.clone()).or_default().add(t);
        summary.by_model.entry(format!("{} · {}", t.backend, t.model)).or_default().add(t);
    }
    summary.recent = turns.iter().rev().take(RECENT_TURNS).cloned().collect();
    summary
}

#[tauri::command]
pub fn usage_mark(app: AppHandle, stage: String) {
    app.state::<Usage>().mark(&app, &stage);
}

/// `since_ms`: start of "today" (local midnight, from the UI) as unix ms.
#[tauri::command]
pub fn usage_summary(app: AppHandle, since_ms: u64) -> Summary {
    let turns = app.state::<Usage>().read(&app);
    summarize(&turns, since_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_price_matches_the_cli() {
        // A long-context Haiku turn the CLI reported as $0.0138.
        let t = Tokens { input: 2, cache_read: 269_768, cache_write_5m: 0, cache_write_1h: 131, output: 71 };
        let cost = list_price("haiku", &t).unwrap();
        assert!((cost - 0.0138).abs() < 0.0002, "{cost}");
        assert!(list_price("gpt", &t).is_none());
    }

    #[test]
    fn audio_lines_merge_into_their_turn_and_today_adds_up() {
        let turn = |turn, ts, job: &str, cost| {
            serde_json::to_string(&Line::Turn(TurnRecord {
                ts, turn, job: job.into(), backend: "claude".into(), model: "haiku".into(),
                input: 2, cache_read: 100, cache_write: 10, output: 5, cost_usd: cost, ..Default::default()
            }))
            .unwrap()
        };
        let audio = serde_json::to_string(&Line::Audio(AudioRecord { turn: 2, first_audio_ms: Some(900), playback_ms: Some(950) })).unwrap();
        let log = [turn(1, 10, "chat", 0.5), turn(2, 2000, "chat", 0.25), audio, turn(3, 3000, "chatter", 0.125), "garbage".into()].join("\n");
        let s = summarize(&parse(&log), 1000);
        assert_eq!(s.today.turns, 2);
        assert_eq!(s.today.prompt, 224);
        assert_eq!(s.today.cost_usd, 0.375);
        assert_eq!(s.by_job["chatter"].turns, 1);
        assert_eq!(s.recent[0].turn, 3);
        assert_eq!(s.recent[1].playback_ms, Some(950));
        assert_eq!(s.recent[2].playback_ms, None);
    }
}
