//! Spotify Web API: search and play specific songs, albums and playlists, queue, devices.
//!
//! Security:
//! - OAuth Authorization Code + **PKCE**: no client secret exists anywhere. The Client ID (a
//!   public identifier) is a setting.
//! - The one-shot callback server listens on **127.0.0.1 only** (port 43821), accepts one
//!   request whose `state` matches a fresh random value (CSRF), and stops after it or 3 minutes.
//! - The **refresh token lives in the OS credential store** (macOS Keychain / Windows Credential
//!   Manager), never in config files or logs. Access tokens stay in memory.
//! - Only the MCP server process uses the tokens; its tools return song names and URIs, never a
//!   token, so nothing secret reaches Claude.
//! - Minimal scopes: read and control playback. No library, playlist or account data.

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const AUTH_URL: &str = "https://accounts.spotify.com/authorize";
const TOKEN_URL: &str = "https://accounts.spotify.com/api/token";
const API: &str = "https://api.spotify.com/v1";
const SCOPES: &str = "user-read-playback-state user-modify-playback-state user-read-currently-playing";
const KEYRING_SERVICE: &str = "Live2Companion Spotify";
const KEYRING_USER: &str = "refresh-token";
const LOGIN_TIMEOUT: Duration = Duration::from_secs(180);
/// Callback: `http://127.0.0.1:43821/callback`. Spotify refuses `localhost` (only the loopback IP
/// literal may use plain http). A fixed port matches whether the dashboard entry has this port or
/// no port at all (loopback IPs may then use any port).
pub const CALLBACK_PORT: u16 = 43821;

// ---------------------------------------------------------------- small helpers

fn b64url(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn random_token(bytes: usize) -> Result<String, String> {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).map_err(|e| e.to_string())?;
    Ok(b64url(&buf))
}

/// PKCE S256 challenge of a verifier.
fn challenge(verifier: &str) -> String {
    use sha2::{Digest, Sha256};
    b64url(&Sha256::digest(verifier.as_bytes()))
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'+', _) => out.push(b' '),
            (b'%', Some(b)) => {
                out.push(b);
                i += 2;
            }
            (b, _) => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn query_param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then(|| decode(v))
    })
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .into()
}

/// Open a URL in the default browser.
fn open_url(url: &str) -> Result<(), String> {
    #[cfg(windows)]
    let result = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn();
    #[cfg(not(windows))]
    let result = std::process::Command::new("open").arg(url).spawn();
    result.map(|_| ()).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- credential store

fn entry() -> Result<keyring::Entry, String> {
    keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER).map_err(|e| e.to_string())
}

fn load_refresh() -> Option<String> {
    entry().ok()?.get_password().ok().filter(|t| !t.is_empty())
}

fn store_refresh(token: &str) -> Result<(), String> {
    entry()?.set_password(token).map_err(|e| format!("Could not save to the credential store: {e}"))
}

/// Whether a login is stored (reads the credential store: may prompt for Keychain access).
pub fn has_login() -> bool {
    load_refresh().is_some()
}

/// Forget the login (the user can also revoke the app at spotify.com/account/apps).
pub fn disconnect() -> Result<(), String> {
    match entry()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

// ---------------------------------------------------------------- login (app process)

/// Run the whole login: open the browser, wait for the callback, exchange the code, store the
/// refresh token. Blocking (call from a worker thread).
pub fn login(client_id: &str) -> Result<(), String> {
    let client_id = client_id.trim();
    if client_id.is_empty() || !client_id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("Enter your app's Client ID first (Spotify Developer Dashboard).".into());
    }
    let listener = TcpListener::bind(("127.0.0.1", CALLBACK_PORT))
        .map_err(|e| format!("Port {CALLBACK_PORT} is in use by another app; close it and try again ({e})."))?;
    let redirect = format!("http://127.0.0.1:{CALLBACK_PORT}/callback");
    let verifier = random_token(64)?;
    let state = random_token(24)?;
    let url = format!(
        "{AUTH_URL}?response_type=code&client_id={}&scope={}&redirect_uri={}&state={}&code_challenge_method=S256&code_challenge={}",
        encode(client_id),
        encode(SCOPES),
        encode(&redirect),
        encode(&state),
        challenge(&verifier)
    );
    open_url(&url)?;
    let code = wait_for_code(&listener, &state)?;
    drop(listener);

    let mut resp = agent()
        .post(TOKEN_URL)
        .send_form([
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", redirect.as_str()),
            ("client_id", client_id),
            ("code_verifier", verifier.as_str()),
        ])
        .map_err(|e| format!("Could not reach Spotify: {e}"))?;
    let ok = resp.status().is_success();
    let body: Value = serde_json::from_str(&resp.body_mut().read_to_string().unwrap_or_default()).unwrap_or(Value::Null);
    if !ok {
        return Err(format!("Spotify refused the login: {}", body["error_description"].as_str().unwrap_or("unknown error")));
    }
    let refresh = body["refresh_token"].as_str().ok_or("Spotify sent no refresh token.")?;
    store_refresh(refresh)?;
    eprintln!("[spotify] connected");
    Ok(())
}

/// Serve the single callback: only `GET /callback` with the expected `state` counts.
fn wait_for_code(listener: &TcpListener, state: &str) -> Result<String, String> {
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + LOGIN_TIMEOUT;
    loop {
        if Instant::now() > deadline {
            return Err("The Spotify login timed out.".into());
        }
        let (mut stream, _) = match listener.accept() {
            Ok(conn) => conn,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(150));
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut buf = [0u8; 8192];
        let n = stream.read(&mut buf).unwrap_or(0);
        let request = String::from_utf8_lossy(&buf[..n]);
        let target = request.lines().next().and_then(|l| l.strip_prefix("GET ")).and_then(|l| l.split(' ').next());
        let Some(query) = target.and_then(|t| t.strip_prefix("/callback?")) else {
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            continue; // e.g. /favicon.ico
        };
        let reply = |stream: &mut std::net::TcpStream, text: &str| {
            let html = format!(
                "<!doctype html><meta charset=utf-8><title>Huohuo</title>\
                 <body style=\"font:16px system-ui;text-align:center;padding:60px\">{text}</body>"
            );
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{html}",
                html.len()
            );
        };
        if query_param(query, "state").as_deref() != Some(state) {
            reply(&mut stream, "This login link is not valid. Please start again from Huohuo's settings.");
            continue; // not ours: keep waiting for the real one
        }
        if let Some(err) = query_param(query, "error") {
            reply(&mut stream, "Spotify was not connected. You can close this tab.");
            return Err(if err == "access_denied" { "The Spotify login was cancelled.".into() } else { format!("Spotify: {err}") });
        }
        let code = query_param(query, "code").ok_or("Spotify sent no code.")?;
        reply(&mut stream, "Spotify is connected to Huohuo! You can close this tab.");
        return Ok(code);
    }
}

// ---------------------------------------------------------------- API (MCP process)

struct Session {
    client_id: String,
    access: Option<(String, Instant)>,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

/// The MCP server learns the Client ID from its arguments.
pub fn set_client_id(client_id: &str) {
    *SESSION.lock().unwrap() = Some(Session { client_id: client_id.to_string(), access: None });
}

pub fn available() -> bool {
    SESSION.lock().unwrap().is_some()
}

fn access_token(force: bool) -> Result<String, String> {
    let mut guard = SESSION.lock().unwrap();
    let session = guard.as_mut().ok_or("Spotify is not set up.")?;
    if let Some((token, until)) = &session.access {
        if !force && Instant::now() < *until {
            return Ok(token.clone());
        }
    }
    let refresh = load_refresh().ok_or("Spotify isn't connected yet. The user can connect it in Settings → Spotify.")?;
    let mut resp = agent()
        .post(TOKEN_URL)
        .send_form([("grant_type", "refresh_token"), ("refresh_token", refresh.as_str()), ("client_id", session.client_id.as_str())])
        .map_err(|e| format!("Could not reach Spotify: {e}"))?;
    let ok = resp.status().is_success();
    let body: Value = serde_json::from_str(&resp.body_mut().read_to_string().unwrap_or_default()).unwrap_or(Value::Null);
    if !ok {
        if body["error"] == "invalid_grant" {
            let _ = disconnect();
            return Err("The Spotify login expired or was revoked. The user needs to connect again in Settings → Spotify.".into());
        }
        return Err(format!("Spotify: {}", body["error_description"].as_str().unwrap_or("could not refresh the login")));
    }
    // Spotify may rotate the refresh token: keep the newest one.
    if let Some(new) = body["refresh_token"].as_str() {
        store_refresh(new)?;
    }
    let token = body["access_token"].as_str().ok_or("Spotify sent no access token.")?.to_string();
    let secs = body["expires_in"].as_u64().unwrap_or(3600).saturating_sub(60);
    session.access = Some((token.clone(), Instant::now() + Duration::from_secs(secs)));
    Ok(token)
}

/// One Web API call; refreshes the token once on 401. Returns (status, JSON body or Null).
fn api(method: &str, path: &str, body: Option<Value>) -> Result<(u16, Value), String> {
    for attempt in 0..2 {
        let token = access_token(attempt > 0)?;
        let url = format!("{API}{path}");
        let auth = format!("Bearer {token}");
        let agent = agent();
        let result = match (method, &body) {
            ("GET", _) => agent.get(&url).header("Authorization", &auth).call(),
            ("POST", Some(b)) => agent.post(&url).header("Authorization", &auth).header("Content-Type", "application/json").send(b.to_string()),
            ("POST", None) => agent.post(&url).header("Authorization", &auth).send_empty(),
            ("PUT", Some(b)) => agent.put(&url).header("Authorization", &auth).header("Content-Type", "application/json").send(b.to_string()),
            ("PUT", None) => agent.put(&url).header("Authorization", &auth).send_empty(),
            _ => return Err("bad method".into()),
        };
        let mut resp = result.map_err(|e| format!("Could not reach Spotify: {e}"))?;
        let status = resp.status().as_u16();
        if status == 401 && attempt == 0 {
            continue;
        }
        let text = resp.body_mut().read_to_string().unwrap_or_default();
        return Ok((status, serde_json::from_str(&text).unwrap_or(Value::Null)));
    }
    Err("Spotify rejected the login.".into())
}

fn api_ok(method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
    let (status, v) = api(method, path, body)?;
    if (200..300).contains(&status) {
        return Ok(v);
    }
    let msg = v["error"]["message"].as_str().unwrap_or("request failed");
    Err(match (status, v["error"]["reason"].as_str()) {
        (403, Some("PREMIUM_REQUIRED")) => "Controlling playback needs Spotify Premium.".into(),
        (404, _) if path.starts_with("/me/player") => "No active Spotify device.".into(),
        _ => format!("Spotify ({status}): {msg}"),
    })
}

struct Item {
    name: String,
    by: String,
    uri: String,
}

fn search(query: &str, kind: &str, limit: u32) -> Result<Vec<Item>, String> {
    let kind = match kind {
        "album" | "playlist" | "artist" => kind,
        _ => "track",
    };
    let v = api_ok("GET", &format!("/search?type={kind}&limit={}&q={}", limit.clamp(1, 10), encode(query)), None)?;
    let items = v[format!("{kind}s")]["items"].as_array().cloned().unwrap_or_default();
    Ok(items
        .iter()
        .filter(|i| !i.is_null())
        .map(|i| Item {
            name: i["name"].as_str().unwrap_or_default().to_string(),
            by: match kind {
                "playlist" => i["owner"]["display_name"].as_str().unwrap_or_default().to_string(),
                "artist" => String::new(),
                _ => i["artists"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|x| x["name"].as_str()).collect::<Vec<_>>().join(", "))
                    .unwrap_or_default(),
            },
            uri: i["uri"].as_str().unwrap_or_default().to_string(),
        })
        .collect())
}

/// A device to play on: the active one, else the first available (moved there), else open the
/// Spotify app and wait for it to show up.
fn ensure_device() -> Result<Option<String>, String> {
    let list = |_: ()| -> Result<Vec<Value>, String> {
        Ok(api_ok("GET", "/me/player/devices", None)?["devices"].as_array().cloned().unwrap_or_default())
    };
    let mut devices = list(())?;
    if devices.iter().any(|d| d["is_active"] == true) {
        return Ok(None);
    }
    if devices.is_empty() {
        #[cfg(windows)]
        let _ = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", "spotify:"]).spawn();
        #[cfg(not(windows))]
        let _ = std::process::Command::new("open").args(["-a", "Spotify"]).spawn();
        let deadline = Instant::now() + Duration::from_secs(20);
        while devices.is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1200));
            devices = list(())?;
        }
    }
    let device = devices
        .iter()
        .find(|d| d["type"] == "Computer")
        .or_else(|| devices.first())
        .and_then(|d| d["id"].as_str())
        .ok_or("Spotify did not start. Open it once and try again.")?
        .to_string();
    Ok(Some(device))
}

fn play(uri: &str) -> Result<(), String> {
    let device = ensure_device()?;
    let body = if uri.starts_with("spotify:track:") { json!({ "uris": [uri] }) } else { json!({ "context_uri": uri }) };
    let path = match &device {
        Some(id) => format!("/me/player/play?device_id={}", encode(id)),
        None => "/me/player/play".into(),
    };
    api_ok("PUT", &path, Some(body)).map(|_| ())
}

/// A URI from `uri`, or the best search hit for `query`.
fn resolve(args: &Value) -> Result<(String, String), String> {
    let s = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or_default().trim().to_string();
    let uri = s("uri");
    if uri.starts_with("spotify:") {
        return Ok((uri.clone(), uri));
    }
    let query = s("query");
    if query.is_empty() {
        return Err("Give a `query` (or a `uri` from a search).".into());
    }
    let hit = search(&query, &s("type"), 1)?.into_iter().next().ok_or(format!("Nothing found for \"{query}\"."))?;
    let label = if hit.by.is_empty() { hit.name } else { format!("{} — {}", hit.name, hit.by) };
    Ok((hit.uri, label))
}

// ---------------------------------------------------------------- MCP tool

pub fn tool_definitions() -> Vec<Value> {
    vec![json!({
        "name": "spotify",
        "description": "Spotify (the user's account, Premium). Actions: search (query, type = \
            track | album | playlist | artist, up to 10 results with URIs), play (a `uri` from a \
            search, or a `query` to play the best match; opens Spotify if no device is active), \
            queue (uri or query, tracks only), devices, transfer (device_id), volume (level 0-100, \
            Spotify's own volume). For plain pause / next / previous / what's playing use the \
            `media` tool instead.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["search", "play", "queue", "devices", "transfer", "volume"] },
                "query": { "type": "string" },
                "type": { "type": "string", "enum": ["track", "album", "playlist", "artist"] },
                "uri": { "type": "string" },
                "device_id": { "type": "string" },
                "level": { "type": "integer", "minimum": 0, "maximum": 100 },
            },
            "required": ["action"],
            "additionalProperties": false,
        },
    })]
}

pub fn call_tool(name: &str, args: &Value) -> Option<Result<String, String>> {
    if name != "spotify" {
        return None;
    }
    let s = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    Some((|| -> Result<String, String> {
        match s("action").as_str() {
            "search" => {
                let items = search(&s("query"), &s("type"), 10)?;
                if items.is_empty() {
                    return Ok("No results.".into());
                }
                Ok(items
                    .iter()
                    .enumerate()
                    .map(|(i, it)| {
                        let by = if it.by.is_empty() { String::new() } else { format!(" — {}", it.by) };
                        format!("{}. {}{by} ({})", i + 1, it.name, it.uri)
                    })
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
            "play" => {
                let (uri, label) = resolve(args)?;
                play(&uri)?;
                Ok(format!("Playing {label}."))
            }
            "queue" => {
                let (uri, label) = resolve(args)?;
                if !uri.starts_with("spotify:track:") {
                    return Err("Only tracks can be queued.".into());
                }
                api_ok("POST", &format!("/me/player/queue?uri={}", encode(&uri)), None)?;
                Ok(format!("Queued {label}."))
            }
            "devices" => {
                let v = api_ok("GET", "/me/player/devices", None)?;
                let list: Vec<String> = v["devices"]
                    .as_array()
                    .map(|d| {
                        d.iter()
                            .map(|d| {
                                format!(
                                    "{} ({}){} id={}",
                                    d["name"].as_str().unwrap_or("?"),
                                    d["type"].as_str().unwrap_or("?"),
                                    if d["is_active"] == true { " [active]" } else { "" },
                                    d["id"].as_str().unwrap_or("")
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                Ok(if list.is_empty() { "No Spotify devices are open.".into() } else { list.join("\n") })
            }
            "transfer" => {
                let id = s("device_id");
                if id.is_empty() {
                    return Err("Give a device_id from `devices`.".into());
                }
                api_ok("PUT", "/me/player", Some(json!({ "device_ids": [id], "play": true })))?;
                Ok("Moved playback.".into())
            }
            "volume" => {
                let level = args.get("level").and_then(Value::as_i64).ok_or("Give a level (0-100).")?.clamp(0, 100);
                api_ok("PUT", &format!("/me/player/volume?volume_percent={level}"), None)?;
                Ok(format!("Spotify volume {level}%."))
            }
            _ => Err("Unknown action.".into()),
        }
    })())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_matches_rfc7636() {
        assert_eq!(challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        let a = random_token(64).unwrap();
        assert!(a.len() >= 43 && a != random_token(64).unwrap());
    }

    #[test]
    fn url_encoding_round_trips() {
        assert_eq!(encode("http://127.0.0.1:5/callback"), "http%3A%2F%2F127.0.0.1%3A5%2Fcallback");
        assert_eq!(decode("a%20b+c%2F"), "a b c/");
        assert_eq!(query_param("code=AB%2Dc&state=xyz", "code").as_deref(), Some("AB-c"));
        assert_eq!(query_param("code=1", "state"), None);
    }

    #[test]
    fn callback_server_rejects_a_wrong_state() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let client = std::thread::spawn(move || {
            let get = |path: &str| {
                let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
                write!(s, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
                let mut out = String::new();
                let _ = s.read_to_string(&mut out);
                out
            };
            assert!(get("/favicon.ico").starts_with("HTTP/1.1 404"));
            assert!(get("/callback?code=evil&state=wrong").contains("not valid"));
            get("/callback?code=good&state=right")
        });
        assert_eq!(wait_for_code(&listener, "right").unwrap(), "good");
        assert!(client.join().unwrap().contains("connected"));
    }
}
