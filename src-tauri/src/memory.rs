//! Her long-term memory, kept locally so Claude never has to carry the whole history.
//!
//! The approach follows Hermes Agent:
//! - **Archive**: every exchange goes into SQLite (`<app data>/memory/memory.db`) with an FTS5
//!   index. Nothing of it is sent to Claude unless she searches it (`memory_search`, plain
//!   full-text search — no LLM call).
//! - **Notes**: two small files she curates herself with `memory_save` (add / replace / remove):
//!   `notes.md` (facts, projects, things to remember) and `user.md` (who the user is, how they
//!   like things). Both have a hard size limit, so they stay a few hundred tokens.
//! - **Brief**: a new Claude session starts with the notes plus the last few exchanges, appended
//!   to her system prompt (see `brain.rs`). Frozen for the session, so the prompt cache holds.
//!
//! Sessions themselves stay short (brain.rs rotates them), so a turn costs a few thousand tokens
//! instead of the whole conversation since day one.
//!
//! The MCP server (`--mcp`, a separate process) opens the same files; SQLite's WAL mode lets it
//! read while the app writes.

use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Hard limits of the two note files (characters), like Hermes' MEMORY.md / USER.md.
pub const NOTES_LIMIT: usize = 2200;
pub const USER_LIMIT: usize = 1400;
const ENTRY_SEP: &str = "\n§\n";
/// Exchanges carried into a new session's brief, and how much of each.
const BRIEF_MESSAGES: usize = 8;
const BRIEF_CHARS: usize = 280;
const ARCHIVE_CHARS: usize = 6000;
const SEARCH_LIMIT: usize = 8;
const SNIPPET_CHARS: usize = 360;

pub fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join("memory")
}

fn open(data_dir: &Path) -> rusqlite::Result<Connection> {
    let dir = dir(data_dir);
    let _ = std::fs::create_dir_all(&dir);
    let db = Connection::open(dir.join("memory.db"))?;
    db.busy_timeout(Duration::from_secs(3))?;
    db.execute_batch(
        "PRAGMA journal_mode = WAL;
         CREATE TABLE IF NOT EXISTS messages (
             id INTEGER PRIMARY KEY,
             session TEXT NOT NULL,
             ts INTEGER NOT NULL,
             role TEXT NOT NULL,
             job TEXT NOT NULL DEFAULT 'chat',
             text TEXT NOT NULL
         );
         CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
             text, content = 'messages', content_rowid = 'id', tokenize = 'unicode61 remove_diacritics 2'
         );
         CREATE TRIGGER IF NOT EXISTS messages_ai AFTER INSERT ON messages BEGIN
             INSERT INTO messages_fts (rowid, text) VALUES (new.id, new.text);
         END;
         CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT);
         CREATE TABLE IF NOT EXISTS answers (
             question TEXT PRIMARY KEY,
             ts INTEGER NOT NULL,
             answer TEXT NOT NULL
         );",
    )?;
    migrate(&db, &dir)?;
    Ok(db)
}

/// Schema version (`PRAGMA user_version`) this build expects.
const SCHEMA_VERSION: i64 = 1;

/// Bring an older database up to date. The app and the MCP server may both open it, so the
/// check is repeated inside a write transaction.
fn migrate(db: &Connection, dir: &Path) -> rusqlite::Result<()> {
    let version = |db: &Connection| db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0));
    if version(db)? >= SCHEMA_VERSION {
        return Ok(());
    }
    // A copy of the old database first (consistent, also with the WAL), unless it is empty.
    let rows: i64 = db.query_row("SELECT count(*) FROM messages", [], |r| r.get(0))?;
    let backup = dir.join("memory.db.bak");
    if rows > 0 && !backup.exists() {
        db.execute("VACUUM INTO ?1", [backup.display().to_string()])?;
    }
    db.execute_batch("BEGIN IMMEDIATE")?;
    let result = (|| {
        if version(db)? >= 1 {
            return Ok(());
        }
        // v1: each message's language (Indonesian / English), and a trigram index so Indonesian
        // words are found inside their affixed forms ("makan" in "dimakan", "makanannya").
        let has_lang = db.prepare("SELECT lang FROM messages LIMIT 0").is_ok();
        if !has_lang {
            db.execute_batch("ALTER TABLE messages ADD COLUMN lang TEXT NOT NULL DEFAULT ''")?;
        }
        let old: Vec<(i64, String)> = db
            .prepare("SELECT id, text FROM messages WHERE lang = ''")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let mut set = db.prepare("UPDATE messages SET lang = ?1 WHERE id = ?2")?;
        for (id, text) in old {
            set.execute(params![detect_lang(&text), id])?;
        }
        db.execute_batch(
            "CREATE VIRTUAL TABLE IF NOT EXISTS messages_tri USING fts5(
                 text, content = 'messages', content_rowid = 'id', tokenize = 'trigram'
             );
             INSERT INTO messages_tri (messages_tri) VALUES ('rebuild');
             CREATE TRIGGER IF NOT EXISTS messages_ai_tri AFTER INSERT ON messages BEGIN
                 INSERT INTO messages_tri (rowid, text) VALUES (new.id, new.text);
             END;
             PRAGMA user_version = 1;",
        )
    })();
    match result {
        Ok(()) => db.execute_batch("COMMIT"),
        Err(e) => {
            let _ = db.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

// ---------------------------------------------------------------- language

/// Small, frequent words that tell Indonesian and English apart (casual Indonesian included).
const ID_WORDS: &[&str] = &[
    "yang", "dan", "aku", "saya", "kamu", "gak", "nggak", "ngga", "enggak", "tidak", "apa", "ini",
    "itu", "bisa", "tolong", "dong", "sih", "kok", "udah", "sudah", "belum", "mau", "buat", "untuk",
    "gimana", "bagaimana", "kenapa", "mengapa", "di", "ke", "dari", "ya", "juga", "lagi", "ada",
    "jadi", "karena", "kalau", "kalo", "banget", "aja", "saja", "deh", "nih", "tuh", "dengan",
    "sama", "kita", "kami", "mereka", "akan", "harus", "coba", "terus", "tapi", "atau", "berapa",
    "siapa", "kapan", "mana", "makasih", "kasih", "nya", "pas", "abis", "habis", "lho", "kan",
    // Short commands ("kecilin dikit", "lagu berikutnya") have few function words.
    "lagu", "putar", "puter", "lanjut", "lanjutin", "kecilin", "gedein", "kerasin", "pelanin",
    "matiin", "nyalain", "ganti", "suara", "dikit", "jeda", "berikutnya", "sebelumnya",
];
const EN_WORDS: &[&str] = &[
    "the", "a", "an", "is", "are", "was", "were", "what", "how", "why", "you", "i", "my", "to",
    "of", "and", "in", "on", "it", "this", "that", "can", "do", "does", "for", "with", "please",
    "me", "your", "be", "have", "will", "just", "so", "but", "not", "im", "its", "there", "about",
];

/// "id" when the text reads as Indonesian, else "en" (a word count, no model).
pub fn detect_lang(text: &str) -> &'static str {
    let (mut id, mut en) = (0, 0);
    for w in text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        let w = w.to_lowercase();
        if ID_WORDS.contains(&w.as_str()) {
            id += 1;
        }
        if EN_WORDS.contains(&w.as_str()) {
            en += 1;
        }
    }
    if id > en { "id" } else { "en" }
}

/// The root-ish part of an Indonesian word for substring search: particles, possessives and
/// common affixes cut off ("makanannya" → "makan", "dimakan" → "makan", "menulis" → "ulis",
/// which still sits inside "tulis"). None when nothing was cut or too little is left.
fn id_stem(word: &str) -> Option<String> {
    let mut w = word.to_lowercase();
    let original = w.clone();
    let strip_suffix = |w: &mut String, s: &str| {
        if w.len() >= s.len() + 4 && w.ends_with(s) {
            w.truncate(w.len() - s.len());
            true
        } else {
            false
        }
    };
    for s in ["lah", "kah", "pun"] {
        if strip_suffix(&mut w, s) {
            break;
        }
    }
    for s in ["nya", "ku", "mu"] {
        if strip_suffix(&mut w, s) {
            break;
        }
    }
    for s in ["kan", "an"] {
        if strip_suffix(&mut w, s) {
            break;
        }
    }
    for p in ["meng", "meny", "mem", "men", "me", "peng", "peny", "pem", "pen", "pe", "ber", "ter", "per", "di", "ke", "se"] {
        if w.len() >= p.len() + 4 && w.starts_with(p) {
            w.drain(..p.len());
            break;
        }
    }
    (w != original && w.chars().count() >= 4).then_some(w)
}

/// One archived message.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub session: String,
    pub ts_ms: u64,
    /// "user" or "huohuo"
    pub role: String,
    pub job: String,
    pub text: String,
}

/// Store finished messages (errors are only logged: memory must never break a turn).
pub fn archive(data_dir: &Path, messages: &[Message]) {
    let result = open(data_dir).and_then(|mut db| {
        let tx = db.transaction()?;
        for m in messages.iter().filter(|m| !m.text.trim().is_empty()) {
            let text = clip(m.text.trim(), ARCHIVE_CHARS);
            tx.execute(
                "INSERT INTO messages (session, ts, role, job, text, lang) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![m.session, m.ts_ms as i64, m.role, m.job, text, detect_lang(&text)],
            )?;
        }
        tx.commit()
    });
    if let Err(e) = result {
        eprintln!("[memory] archive failed: {e}");
    }
}

/// The last `n` messages, oldest first.
pub fn recent(data_dir: &Path, n: usize) -> Vec<Message> {
    let read = || -> rusqlite::Result<Vec<Message>> {
        let db = open(data_dir)?;
        let mut stmt =
            db.prepare("SELECT session, ts, role, job, text FROM messages ORDER BY id DESC LIMIT ?1")?;
        let rows = stmt.query_map([n as i64], row_to_message)?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows.into_iter().rev().collect())
    };
    read().unwrap_or_default()
}

fn row_to_message(row: &rusqlite::Row) -> rusqlite::Result<Message> {
    Ok(Message {
        session: row.get(0)?,
        ts_ms: row.get::<_, i64>(1)? as u64,
        role: row.get(2)?,
        job: row.get(3)?,
        text: row.get(4)?,
    })
}

/// Words of a free-text query as an FTS5 "any of these words" match (prefix match per word).
fn fts_query(query: &str) -> Option<String> {
    let words: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 2)
        .take(12)
        .map(|w| format!("\"{}\"*", w.to_lowercase()))
        .collect();
    (!words.is_empty()).then(|| words.join(" OR "))
}

/// The same words (and their Indonesian stems) as substrings for the trigram index, which finds
/// a word inside affixed forms. Trigrams need at least 3 characters.
fn trigram_query(query: &str) -> Option<String> {
    let mut terms: Vec<String> = Vec::new();
    for w in query.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 3).take(12) {
        let w = w.to_lowercase();
        if let Some(stem) = id_stem(&w) {
            terms.push(stem);
        }
        terms.push(w);
    }
    terms.dedup();
    (!terms.is_empty()).then(|| terms.iter().map(|t| format!("\"{t}\"")).collect::<Vec<_>>().join(" OR "))
}

/// The message last written by the user (for the conversation language in Auto mode).
pub fn last_user_text(data_dir: &Path) -> Option<String> {
    let db = open(data_dir).ok()?;
    db.query_row("SELECT text FROM messages WHERE role = 'user' ORDER BY id DESC LIMIT 1", [], |r| r.get(0)).ok()
}

/// Full-text search over everything ever said; best matches first, each with the message before
/// and after it for context. No LLM involved. Whole-word hits rank first; substring hits
/// (Indonesian affixes, parts of words) fill up the rest.
pub fn search(data_dir: &Path, query: &str, limit: usize) -> rusqlite::Result<Vec<Vec<Message>>> {
    let Some(q) = fts_query(query) else { return Ok(Vec::new()) };
    let db = open(data_dir)?;
    let mut stmt = db.prepare(
        "SELECT m.id, m.session FROM messages_fts f JOIN messages m ON m.id = f.rowid
         WHERE messages_fts MATCH ?1 ORDER BY bm25(messages_fts) LIMIT ?2",
    )?;
    let mut hits: Vec<(i64, String)> =
        stmt.query_map(params![q, limit as i64], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    if hits.len() < limit {
        if let Some(tq) = trigram_query(query) {
            let mut tri = db.prepare(
                "SELECT m.id, m.session FROM messages_tri t JOIN messages m ON m.id = t.rowid
                 WHERE messages_tri MATCH ?1 ORDER BY bm25(messages_tri) LIMIT ?2",
            )?;
            let more: Vec<(i64, String)> =
                tri.query_map(params![tq, limit as i64], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
            for hit in more {
                if hits.len() >= limit {
                    break;
                }
                if !hits.iter().any(|(id, _)| *id == hit.0) {
                    hits.push(hit);
                }
            }
        }
    }
    let mut around = db.prepare(
        "SELECT session, ts, role, job, text FROM messages
         WHERE session = ?1 AND id BETWEEN ?2 - 1 AND ?2 + 1 ORDER BY id",
    )?;
    let mut groups = Vec::new();
    for (id, session) in hits {
        groups.push(around.query_map(params![session, id], row_to_message)?.collect::<Result<_, _>>()?);
    }
    Ok(groups)
}

// ---------------------------------------------------------------- answer cache

/// Saved answers are reused this long.
pub const ANSWER_MAX_AGE_MS: u64 = 7 * 24 * 3600 * 1000;

/// Words that make a question personal, about the screen or laptop, or time-sensitive: those
/// are never answered from the cache (whole words, English and Indonesian).
const NOT_CACHEABLE: &[&str] = &[
    // personal / about her / deictic
    "i", "im", "me", "my", "mine", "we", "our", "you", "your", "yours", "this", "that", "these",
    // ("itu" stays allowed: "apa itu docker?" is the usual general question.)
    "those", "here", "aku", "saya", "ku", "kamu", "mu", "kita", "kami", "ini", "sini",
    // screen, laptop, files, actions
    "screen", "layar", "laptop", "computer", "pc", "file", "files", "folder", "open", "buka",
    "run", "jalankan", "install", "play", "putar", "remind", "ingatkan", "window", "app",
    // time-sensitive
    "now", "today", "tonight", "tomorrow", "yesterday", "latest", "current", "currently",
    "recent", "news", "price", "prices", "weather", "time", "date", "score", "sekarang", "hari",
    "besok", "kemarin", "terbaru", "berita", "harga", "cuaca", "jam", "tanggal", "skor",
    // mini-games and timers (a replay would say the words but start nothing)
    "count", "countdown", "timer", "hitung", "hitungan", "game", "games", "main", "hide",
    "seek", "petak", "umpet", "menit", "minute", "minutes", "detik", "second", "seconds",
];

/// The cache key of a general question (normalized text + subtitle language), or None when
/// it must go to Claude: too short or long, personal, about the screen/laptop, or about now.
pub fn answer_key(question: &str, lang: &str) -> Option<String> {
    let words: Vec<String> = question
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    if words.len() < 3 || words.len() > 30 || words.iter().any(|w| NOT_CACHEABLE.contains(&w.as_str())) {
        return None;
    }
    Some(format!("{}|{lang}", words.join(" ")))
}

/// A saved answer: her mood, spoken lines (subtitle, Japanese) and detail.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SavedAnswer {
    pub mood: Option<String>,
    pub says: Vec<(String, Option<String>)>,
    pub detail: String,
}

pub fn save_answer(data_dir: &Path, key: &str, answer: &SavedAnswer, now_ms: u64) {
    let result = open(data_dir).and_then(|db| {
        db.execute(
            "INSERT OR REPLACE INTO answers (question, ts, answer) VALUES (?1, ?2, ?3)",
            params![key, now_ms as i64, serde_json::to_string(answer).unwrap_or_default()],
        )
    });
    if let Err(e) = result {
        eprintln!("[memory] could not save the answer: {e}");
    }
}

/// The saved answer for `key` if it is younger than `max_age_ms`.
pub fn saved_answer(data_dir: &Path, key: &str, now_ms: u64, max_age_ms: u64) -> Option<SavedAnswer> {
    let db = open(data_dir).ok()?;
    let (ts, json): (i64, String) =
        db.query_row("SELECT ts, answer FROM answers WHERE question = ?1", [key], |r| Ok((r.get(0)?, r.get(1)?))).ok()?;
    (now_ms.saturating_sub(ts as u64) <= max_age_ms).then(|| serde_json::from_str(&json).ok()).flatten()
}

/// Forget every saved answer; returns how many there were.
pub fn clear_answers(data_dir: &Path) -> Result<usize, String> {
    open(data_dir).and_then(|db| db.execute("DELETE FROM answers", [])).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- note files

#[derive(Clone, Copy)]
pub enum Notes {
    Notes,
    User,
}

impl Notes {
    fn parse(name: &str) -> Option<Self> {
        match name {
            "notes" => Some(Self::Notes),
            "user" => Some(Self::User),
            _ => None,
        }
    }

    fn file(self, data_dir: &Path) -> PathBuf {
        dir(data_dir).join(match self {
            Self::Notes => "notes.md",
            Self::User => "user.md",
        })
    }

    fn limit(self) -> usize {
        match self {
            Self::Notes => NOTES_LIMIT,
            Self::User => USER_LIMIT,
        }
    }
}

pub fn entries(data_dir: &Path, which: Notes) -> Vec<String> {
    std::fs::read_to_string(which.file(data_dir))
        .unwrap_or_default()
        .split(ENTRY_SEP.trim())
        .map(|e| e.trim().to_string())
        .filter(|e| !e.is_empty())
        .collect()
}

fn write_entries(data_dir: &Path, which: Notes, entries: &[String]) -> Result<(), String> {
    let text = entries.join(ENTRY_SEP);
    let _ = std::fs::create_dir_all(dir(data_dir));
    std::fs::write(which.file(data_dir), text).map_err(|e| e.to_string())
}

/// add / replace / remove one entry. Refuses to grow past the file's limit, so she has to
/// consolidate (Hermes does the same) instead of the notes silently piling up.
pub fn save(data_dir: &Path, which: Notes, action: &str, text: &str, old: &str) -> Result<String, String> {
    let mut list = entries(data_dir, which);
    let text = text.trim().replace('§', "");
    let old = old.trim();
    let find = |list: &[String]| -> Result<usize, String> {
        if old.is_empty() {
            return Err("Give `old_text`: a unique part of the entry to change.".into());
        }
        let found: Vec<usize> = list.iter().enumerate().filter(|(_, e)| e.contains(old)).map(|(i, _)| i).collect();
        match found.as_slice() {
            [i] => Ok(*i),
            [] => Err(format!("No entry contains \"{old}\".")),
            _ => Err(format!("\"{old}\" matches several entries; quote more of the one you mean.")),
        }
    };
    match action {
        "add" => {
            if text.is_empty() {
                return Err("Nothing to add.".into());
            }
            if list.iter().any(|e| e == &text) {
                return Ok("Already remembered.".into());
            }
            list.push(text);
        }
        "replace" => {
            if text.is_empty() {
                return Err("Give the new `text` (use remove to delete).".into());
            }
            let i = find(&list)?;
            list[i] = text;
        }
        "remove" => {
            let i = find(&list)?;
            list.remove(i);
        }
        _ => return Err("action must be add, replace or remove.".into()),
    }
    let size = list.join(ENTRY_SEP).chars().count();
    if size > which.limit() {
        return Err(format!(
            "That would make the file {size} characters (limit {}). Merge or remove older entries first.",
            which.limit()
        ));
    }
    write_entries(data_dir, which, &list)?;
    Ok(format!("Saved. The file is now {size}/{} characters; it is used from the next session on.", which.limit()))
}

/// Replace a note file's entries (Settings → Memory edits), within its size limit.
pub fn set_entries(data_dir: &Path, which: Notes, entries: &[String]) -> Result<(), String> {
    let list: Vec<String> =
        entries.iter().map(|e| e.trim().replace('§', "")).filter(|e| !e.is_empty()).collect();
    let size = list.join(ENTRY_SEP).chars().count();
    if size > which.limit() {
        return Err(format!("Too long: {size} of {} characters. Shorten or remove an entry.", which.limit()));
    }
    write_entries(data_dir, which, &list)
}

/// What Settings → Memory shows: both note files and the archive's size.
pub fn overview(data_dir: &Path) -> Value {
    let (messages, answers) = open(data_dir)
        .and_then(|db| {
            let count = |sql: &str| db.query_row(sql, [], |r| r.get::<_, i64>(0));
            Ok((count("SELECT count(*) FROM messages")?, count("SELECT count(*) FROM answers")?))
        })
        .unwrap_or_default();
    let bytes = std::fs::metadata(dir(data_dir).join("memory.db")).map(|m| m.len()).unwrap_or_default();
    json!({
        "user": entries(data_dir, Notes::User),
        "notes": entries(data_dir, Notes::Notes),
        "userLimit": USER_LIMIT,
        "notesLimit": NOTES_LIMIT,
        "messages": messages,
        "answers": answers,
        "bytes": bytes,
    })
}

/// Everything she remembers as one JSON file: both note files and every archived message.
pub fn export(data_dir: &Path, to: &Path) -> Result<usize, String> {
    let db = open(data_dir).map_err(|e| e.to_string())?;
    let mut stmt = db
        .prepare("SELECT session, ts, role, job, text, lang FROM messages ORDER BY id")
        .map_err(|e| e.to_string())?;
    let messages: Vec<Value> = stmt
        .query_map([], |r| {
            Ok(json!({ "session": r.get::<_, String>(0)?, "ts": r.get::<_, i64>(1)?, "role": r.get::<_, String>(2)?,
                       "job": r.get::<_, String>(3)?, "text": r.get::<_, String>(4)?, "lang": r.get::<_, String>(5)? }))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    let count = messages.len();
    let out = json!({
        "exported": crate::usage::now_ms(),
        "user": entries(data_dir, Notes::User),
        "notes": entries(data_dir, Notes::Notes),
        "messages": messages,
    });
    std::fs::write(to, serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    Ok(count)
}

pub fn parse_notes(name: &str) -> Option<Notes> {
    Notes::parse(name)
}

// ---------------------------------------------------------------- the brief

/// Appended to her system prompt when a new session starts: her notes and the last exchanges.
pub fn brief(data_dir: &Path, now_ms: u64) -> String {
    let mut out = String::from(
        "\n\n# Your memory\n\nSessions are kept short to save tokens, so you do not see earlier \
         conversations directly. What you know about them is below; use `memory_search` to look \
         up anything else from the past, and `memory_save` to keep what matters for later.\n\
         Past conversations are in English and Indonesian: search with keywords in both \
         languages (e.g. \"birthday ulang tahun\"). Write your notes in English, whatever \
         language you are talking in.\n",
    );
    let section = |out: &mut String, title: &str, list: Vec<String>| {
        if !list.is_empty() {
            out.push_str(&format!("\n## {title}\n"));
            for e in list {
                out.push_str(&format!("- {}\n", e.replace('\n', "\n  ")));
            }
        }
    };
    section(&mut out, "About the user (user.md)", entries(data_dir, Notes::User));
    section(&mut out, "Your notes (notes.md)", entries(data_dir, Notes::Notes));
    let recent = recent(data_dir, BRIEF_MESSAGES);
    if !recent.is_empty() {
        out.push_str("\n## The last things said (from earlier sessions, oldest first)\n");
        for m in recent {
            let who = if m.role == "user" { "User" } else { "You" };
            out.push_str(&format!("- [{}] {who}: {}\n", ago(now_ms, m.ts_ms), clip(&m.text, BRIEF_CHARS).replace('\n', " ")));
        }
    }
    out
}

fn ago(now_ms: u64, ts_ms: u64) -> String {
    let mins = now_ms.saturating_sub(ts_ms) / 60_000;
    match mins {
        0..=1 => "just now".into(),
        2..=59 => format!("{mins} min ago"),
        60..=1439 => format!("{} h ago", mins / 60),
        _ => format!("{} days ago", mins / 1440),
    }
}

fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max - 1).collect();
    format!("{}…", cut.trim_end())
}

// ---------------------------------------------------------------- import

/// Once: copy the conversation of an existing Claude session (its transcript file) into the
/// archive, so what was said before memory existed can still be searched.
pub fn import_once(data_dir: &Path, claude_home: &Path, session: &str) {
    let run = || -> Result<usize, String> {
        let db = open(data_dir).map_err(|e| e.to_string())?;
        let key = format!("imported:{session}");
        let done: Option<String> =
            db.query_row("SELECT value FROM meta WHERE key = ?1", [&key], |r| r.get(0)).ok();
        if done.is_some() {
            return Ok(0);
        }
        let file = std::fs::read_dir(claude_home.join("projects"))
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
            .map(|d| d.path().join(format!("{session}.jsonl")))
            .find(|p| p.is_file());
        let messages = match file {
            Some(f) => parse_transcript(&std::fs::read_to_string(f).map_err(|e| e.to_string())?, session),
            None => Vec::new(),
        };
        drop(db);
        archive(data_dir, &messages);
        let db = open(data_dir).map_err(|e| e.to_string())?;
        db.execute("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, '1')", [&key]).map_err(|e| e.to_string())?;
        Ok(messages.len())
    };
    match run() {
        Ok(0) => {}
        Ok(n) => eprintln!("[memory] imported {n} messages from session {session}"),
        Err(e) => eprintln!("[memory] import failed: {e}"),
    }
}

/// User and assistant text from a Claude Code transcript (JSON lines). Tool calls, tool results,
/// images and the app's own hidden prompts are skipped.
fn parse_transcript(text: &str, session: &str) -> Vec<Message> {
    let mut out = Vec::new();
    // A hidden prompt (greeting / idle chatter) starts a new answer; tool results do not.
    let mut new_answer = true;
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let role = match v["type"].as_str() {
            Some("user") => "user",
            Some("assistant") => "huohuo",
            _ => continue,
        };
        let content = &v["message"]["content"];
        let text = match content {
            Value::String(s) => s.clone(),
            Value::Array(blocks) => blocks
                .iter()
                .filter(|b| b["type"] == "text")
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            _ => continue,
        };
        let text = if role == "huohuo" { spoken(&text) } else { text };
        if is_hidden_prompt(&text) {
            new_answer = true;
            continue;
        }
        if text.trim().is_empty() {
            continue;
        }
        let ts_ms = v["timestamp"].as_str().and_then(parse_rfc3339_ms).unwrap_or_default();
        // A streamed answer is split over several assistant lines: join them.
        if role == "huohuo" && !new_answer {
            if let Some(last) = out.last_mut().filter(|m: &&mut Message| m.role == "huohuo") {
                last.text.push(' ');
                last.text.push_str(text.trim());
                continue;
            }
        }
        new_answer = role == "user";
        out.push(Message { session: session.into(), ts_ms, role: role.into(), job: "chat".into(), text: text.trim().into() });
    }
    out
}

/// The app's own prompts for greetings / idle chatter (idle.rs) are not the user speaking.
pub fn is_hidden_prompt(text: &str) -> bool {
    let t = text.trim_start();
    t.starts_with('[') && t.contains("the user did not write this")
}

/// Her raw answer format (`@mood`, `EN:` / `JP:` lines, `@detail`): keep what was said in English
/// and the detail text, drop the markup and the Japanese voice lines.
pub fn spoken(raw: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for line in raw.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with("JP:") || (l.starts_with('@') && !l.starts_with("@detail")) {
            continue;
        }
        if let Some(en) = l.strip_prefix("EN:") {
            out.push(en.trim().to_string());
        } else if l.starts_with("@detail") {
            continue;
        } else {
            out.push(l.to_string());
        }
    }
    out.join(" ")
}

/// "2026-11-20T08:43:12.345Z" → unix ms (UTC only; good enough for "how long ago").
fn parse_rfc3339_ms(s: &str) -> Option<u64> {
    let (date, time) = s.split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let time = time.trim_end_matches('Z');
    let mut t = time.split(':');
    let (hh, mm) = (t.next()?.parse::<i64>().ok()?, t.next()?.parse::<i64>().ok()?);
    let ss: f64 = t.next()?.parse().ok()?;
    // Days since 1970-01-01 (civil-from-days inverse, Howard Hinnant).
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let ms = (days * 86_400 + hh * 3600 + mm * 60) as f64 * 1000.0 + ss * 1000.0;
    (ms >= 0.0).then_some(ms as u64)
}

// ---------------------------------------------------------------- MCP tools

pub fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "memory_search",
            "description": "Search everything you and the user have ever said to each other \
                (all past sessions, stored locally). Use it when the user refers to something \
                from before that is not in this conversation or your notes (\"remember when…\", \
                \"what was that app I told you about\", \"what did we talk about yesterday\"). \
                Give a few distinctive words, in English and Indonesian together (the past talk \
                is in both), e.g. \"cat kucing vet dokter hewan\". Returns the best matching \
                messages with what was said right before and after. Free and instant.",
            "inputSchema": {
                "type": "object",
                "properties": { "query": { "type": "string", "description": "Words to look for, in English and Indonesian." } },
                "required": ["query"],
                "additionalProperties": false,
            },
        }),
        json!({
            "name": "memory_save",
            "description": "Keep something for future sessions in one of your two small note \
                files (they are shown to you at the start of every session). `user`: who the \
                user is and what they like (name, job, preferences, routines). `notes`: \
                anything else worth remembering (their projects, plans, promises, things you \
                learned). Save durable facts, not chit-chat; keep each entry one short line, in \
                English (also when you talk in Indonesian). \
                Actions: add (text), replace (old_text → text), remove (old_text). The files \
                have a size limit; when full, merge or remove old entries.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "enum": ["user", "notes"] },
                    "action": { "type": "string", "enum": ["add", "replace", "remove"] },
                    "text": { "type": "string", "description": "The new entry (add / replace)." },
                    "old_text": { "type": "string", "description": "A unique part of the entry to change (replace / remove)." },
                },
                "required": ["file", "action"],
                "additionalProperties": false,
            },
        }),
    ]
}

/// Runs a memory tool for the MCP server; None if `name` is not one of them.
pub fn call_tool(data_dir: &Path, name: &str, args: &Value) -> Option<Result<String, String>> {
    let s = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or_default();
    Some(match name {
        "memory_search" => search(data_dir, s("query"), SEARCH_LIMIT).map_err(|e| e.to_string()).map(|groups| {
            if groups.is_empty() {
                return "Nothing found in past conversations.".to_string();
            }
            let now = crate::usage::now_ms();
            groups
                .iter()
                .map(|group| {
                    group
                        .iter()
                        .map(|m| {
                            let who = if m.role == "user" { "User" } else { "You" };
                            format!("[{}] {who}: {}", ago(now, m.ts_ms), clip(&m.text, SNIPPET_CHARS).replace('\n', " "))
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .collect::<Vec<_>>()
                .join("\n---\n")
        }),
        "memory_save" => match Notes::parse(s("file")) {
            Some(which) => save(data_dir, which, s("action"), s("text"), s("old_text")),
            None => Err("file must be \"user\" or \"notes\".".into()),
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("l2c-memory-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn msg(session: &str, ts: u64, role: &str, text: &str) -> Message {
        Message { session: session.into(), ts_ms: ts, role: role.into(), job: "chat".into(), text: text.into() }
    }

    #[test]
    fn archive_search_and_brief() {
        let dir = temp_dir("search");
        archive(&dir, &[
            msg("a", 1000, "user", "I'm building a Flutter app called Sakura"),
            msg("a", 2000, "huohuo", "Ooh, Sakura sounds pretty!"),
            msg("b", 3000, "user", "what's the weather"),
            msg("b", 4000, "huohuo", "Sunny, I think."),
        ]);
        let hits = search(&dir, "what was my flutter app", 5).unwrap();
        assert_eq!(hits[0][0].text, "I'm building a Flutter app called Sakura");
        assert_eq!(hits[0].len(), 2, "the hit comes with the next message of its session");
        assert!(search(&dir, "?!", 5).unwrap().is_empty());
        assert_eq!(recent(&dir, 2).iter().map(|m| m.ts_ms).collect::<Vec<_>>(), [3000, 4000]);
        let b = brief(&dir, 4000 + 3 * 60_000);
        assert!(b.contains("You: Sunny, I think.") && b.contains("[3 min ago]"));
    }

    #[test]
    fn notes_have_a_limit_and_unique_edits() {
        let dir = temp_dir("notes");
        assert!(save(&dir, Notes::User, "add", "Name: Hafizh", "").is_ok());
        assert!(save(&dir, Notes::User, "add", "Likes green tea", "").is_ok());
        assert_eq!(save(&dir, Notes::User, "add", "Likes green tea", "").unwrap(), "Already remembered.");
        assert!(save(&dir, Notes::User, "replace", "Likes matcha", "green tea").is_ok());
        assert!(save(&dir, Notes::User, "remove", "", "Likes").is_ok());
        assert_eq!(entries(&dir, Notes::User), ["Name: Hafizh"]);
        assert!(save(&dir, Notes::User, "add", &"x".repeat(USER_LIMIT), "").unwrap_err().contains("limit"));
        assert!(brief(&dir, 0).contains("- Name: Hafizh"));
    }

    #[test]
    fn transcript_import_keeps_speech_and_skips_prompts() {
        let jsonl = [
            r#"{"type":"user","timestamp":"2026-11-20T08:00:00.000Z","message":{"role":"user","content":"[App start — the user did not write this. They just opened you.] Greet them"}}"#,
            r#"{"type":"user","timestamp":"2026-11-20T08:01:00.000Z","message":{"role":"user","content":"what's on my screen?"}}"#,
            r#"{"type":"assistant","timestamp":"2026-11-20T08:01:02.000Z","message":{"content":[{"type":"text","text":"@mood happy\nEN: Let me look!\nJP: 見てみるね"}]}}"#,
            r#"{"type":"assistant","timestamp":"2026-11-20T08:01:03.000Z","message":{"content":[{"type":"tool_use","name":"x"}]}}"#,
            r#"{"type":"user","timestamp":"2026-11-20T08:01:04.000Z","message":{"content":[{"type":"tool_result","content":"..."}]}}"#,
            r#"{"type":"assistant","timestamp":"2026-11-20T08:01:05.000Z","message":{"content":[{"type":"text","text":"EN: It's VS Code."}]}}"#,
        ]
        .join("\n");
        let m = parse_transcript(&jsonl, "s");
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].text, "what's on my screen?");
        assert_eq!(m[1].text, "Let me look! It's VS Code.");
        assert_eq!(m[0].ts_ms, 1_795_161_660_000);

        let two = [
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"EN: Margherita!"}]}}"#,
            r#"{"type":"user","message":{"content":"[Idle chatter — the user did not write this.] Say one line"}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"EN: Welcome back!"}]}}"#,
        ]
        .join("\n");
        assert_eq!(parse_transcript(&two, "s").len(), 2, "a hidden prompt separates two answers");
    }

    #[test]
    fn only_general_questions_are_cached() {
        assert_eq!(answer_key("What is a monad in Haskell?", "en").as_deref(), Some("what is a monad in haskell|en"));
        assert_eq!(answer_key("apa itu docker compose?", "id").as_deref(), Some("apa itu docker compose|id"));
        assert_ne!(answer_key("what is rust", "en"), answer_key("what is rust", "id"), "one per language");
        assert_eq!(answer_key("count to 5", "en"), None, "a game is never replayed");
        assert_eq!(answer_key("ayo main petak umpet", "id"), None);
        for q in [
            "what's on my screen?",        // screen, personal
            "what time is it in Tokyo?",   // time-sensitive
            "how are you today?",          // about her, today
            "buka folder downloads dong",  // laptop action
            "berapa harga bitcoin sekarang", // price, now
            "hi",                          // too short
        ] {
            assert_eq!(answer_key(q, "en"), None, "{q}");
        }
    }

    #[test]
    fn saved_answers_expire_and_clear() {
        let dir = temp_dir("answers");
        let a = SavedAnswer { mood: Some("happy".into()), says: vec![("Hi!".into(), Some("やあ".into()))], detail: String::new() };
        save_answer(&dir, "k|en", &a, 1_000);
        assert_eq!(saved_answer(&dir, "k|en", 2_000, 5_000), Some(a));
        assert_eq!(saved_answer(&dir, "k|en", 10_000, 5_000), None, "too old");
        assert_eq!(clear_answers(&dir).unwrap(), 1);
        assert_eq!(overview(&dir)["answers"], 0);
    }

    #[test]
    fn notes_can_be_edited_as_a_list() {
        let dir = temp_dir("set");
        set_entries(&dir, Notes::Notes, &["Project: Sakura".into(), "  ".into(), "Likes § tea".into()]).unwrap();
        assert_eq!(entries(&dir, Notes::Notes), ["Project: Sakura", "Likes  tea"]);
        assert!(set_entries(&dir, Notes::User, &["x".repeat(USER_LIMIT + 1)]).is_err());
        let out = dir.join("export.json");
        assert_eq!(export(&dir, &out).unwrap(), 0);
        assert!(std::fs::read_to_string(out).unwrap().contains("Project: Sakura"));
    }

    #[test]
    fn language_is_detected() {
        assert_eq!(detect_lang("aku mau nanya, yang tadi udah kedownload dihapus kah?"), "id");
        assert_eq!(detect_lang("kenapa npm install gagal terus?"), "id");
        assert_eq!(detect_lang("what's on my screen?"), "en");
        assert_eq!(detect_lang("Let me look! It's VS Code."), "en");
        assert_eq!(detect_lang(""), "en");
    }

    #[test]
    fn indonesian_words_are_found_inside_affixes() {
        let dir = temp_dir("affix");
        archive(&dir, &[
            msg("a", 1000, "user", "kemarin aku dimarahin karena makanannya kepedesan"),
            msg("a", 2000, "huohuo", "Aduh… semoga nggak sakit perut ya."),
            msg("b", 3000, "user", "tolong tuliskan pengingat buat besok"),
            msg("b", 4000, "huohuo", "I'll remind you tomorrow!"),
        ]);
        let first = |q: &str| search(&dir, q, 5).unwrap().first().map(|g| g[0].text.clone());
        assert_eq!(first("makan").as_deref(), Some("kemarin aku dimarahin karena makanannya kepedesan"));
        assert_eq!(first("marah").as_deref(), Some("kemarin aku dimarahin karena makanannya kepedesan"));
        assert_eq!(first("menulis ingat").as_deref(), Some("tolong tuliskan pengingat buat besok"));
        // Bilingual keywords reach an English message too.
        assert!(search(&dir, "besok tomorrow", 5).unwrap().iter().any(|g| g.iter().any(|m| m.text.contains("tomorrow"))));
    }

    #[test]
    fn old_database_is_migrated_with_a_backup() {
        let dir = temp_dir("migrate");
        let mem = super::dir(&dir);
        std::fs::create_dir_all(&mem).unwrap();
        {
            // The schema before v1: no `lang`, no trigram index.
            let db = Connection::open(mem.join("memory.db")).unwrap();
            db.execute_batch(
                "CREATE TABLE messages (id INTEGER PRIMARY KEY, session TEXT NOT NULL, ts INTEGER NOT NULL,
                     role TEXT NOT NULL, job TEXT NOT NULL DEFAULT 'chat', text TEXT NOT NULL);
                 CREATE VIRTUAL TABLE messages_fts USING fts5(text, content = 'messages', content_rowid = 'id',
                     tokenize = 'unicode61 remove_diacritics 2');
                 CREATE TRIGGER messages_ai AFTER INSERT ON messages BEGIN
                     INSERT INTO messages_fts (rowid, text) VALUES (new.id, new.text); END;
                 INSERT INTO messages (session, ts, role, text) VALUES ('s', 1, 'user', 'aku suka kucing oren');
                 INSERT INTO messages (session, ts, role, text) VALUES ('s', 2, 'huohuo', 'Orange cats are the best!');",
            )
            .unwrap();
        }
        assert_eq!(search(&dir, "kucingnya", 5).unwrap().len(), 1, "old rows are in the new index");
        assert!(mem.join("memory.db.bak").is_file());
        let db = open(&dir).unwrap();
        let langs: Vec<String> =
            db.prepare("SELECT lang FROM messages ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(langs, ["id", "en"]);
        assert_eq!(db.query_row("SELECT count(*) FROM messages", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
    }

    /// Dev check on a copy of a real database: `L2C_MIGRATE_DATA=<dir with memory/memory.db>
    /// cargo test migrate_copy -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn migrate_copy() {
        let data = PathBuf::from(std::env::var("L2C_MIGRATE_DATA").unwrap());
        let count = |db: &Connection| db.query_row("SELECT count(*) FROM messages", [], |r| r.get::<_, i64>(0)).unwrap();
        let before = count(&Connection::open(super::dir(&data).join("memory.db")).unwrap());
        let db = open(&data).unwrap();
        let langs: Vec<(String, i64)> = db
            .prepare("SELECT lang, count(*) FROM messages GROUP BY lang")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        println!("rows before {before}, after {}, by language {langs:?}", count(&db));
        assert_eq!(before, count(&db));
        for q in ["spotify", "voice suara", "huohuo"] {
            println!("{q}: {} hits", search(&data, q, 5).unwrap().len());
        }
    }

    /// Dev helper: `L2C_IMPORT_DATA=<app data dir> L2C_IMPORT_SESSION=<id> cargo test reimport -- --ignored`
    #[test]
    #[ignore]
    fn reimport() {
        let data = PathBuf::from(std::env::var("L2C_IMPORT_DATA").unwrap());
        let session = std::env::var("L2C_IMPORT_SESSION").unwrap();
        let home = PathBuf::from(std::env::var("HOME").unwrap()).join(".claude");
        import_once(&data, &home, &session);
        open(&data).unwrap().execute_batch("INSERT INTO messages_fts(messages_fts) VALUES('rebuild');").unwrap();
        assert!(!search(&data, "margherita", 3).unwrap().is_empty());
    }
}
