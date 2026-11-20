//! Laptop controls she can use directly: system volume and the media player (play / pause /
//! next / previous / what's playing).
//!
//! - Windows: Core Audio (`IAudioEndpointVolume`) for the volume; the system media session
//!   (SMTC, works with any player that shows in the volume flyout) for media, media keys as a
//!   fallback.
//! - macOS: AppleScript (`osascript`): `set volume` for the volume; Spotify / Music for media
//!   (macOS has no public "now playing" API for other players).
//!
//! Used two ways: as MCP tools (`volume`, `media`) Claude can call, and by the fast path
//! ([`parse_command`]): simple commands like "volume 30", "next", "pause" run here at once,
//! without Claude.

use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Media {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
}

/// What is playing (if anything could be found).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub app: String,
}

// ---------------------------------------------------------------- volume

/// (level 0–100, muted)
pub fn volume() -> Result<(u8, bool), String> {
    imp::volume()
}

pub fn set_volume(level: u8) -> Result<(), String> {
    imp::set_volume(level.min(100))
}

pub fn set_muted(muted: bool) -> Result<(), String> {
    imp::set_muted(muted)
}

/// Change the volume by `delta` points (unmutes when turning it up). Returns the new level.
pub fn nudge_volume(delta: i32) -> Result<u8, String> {
    let (level, muted) = volume()?;
    let new = (level as i32 + delta).clamp(0, 100) as u8;
    set_volume(new)?;
    if muted && delta > 0 {
        set_muted(false)?;
    }
    Ok(new)
}

// ---------------------------------------------------------------- media

pub fn media(action: Media) -> Result<(), String> {
    imp::media(action)
}

pub fn now_playing() -> Result<Option<NowPlaying>, String> {
    imp::now_playing()
}

// ---------------------------------------------------------------- fast path

/// A simple command handled without Claude.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    SetVolume(u8),
    VolumeBy(i32),
    Mute(bool),
    Media(Media),
    NowPlaying,
}

/// Recognize a short, unambiguous command (English or Indonesian). Anything longer or vaguer is
/// left to Claude.
pub fn parse_command(text: &str) -> Option<Command> {
    let t = text
        .trim()
        .trim_end_matches(['.', '!', '?'])
        .to_lowercase()
        .replace(['’', '\''], "");
    let t = t.trim_start_matches("huohuo").trim_start_matches([',', ' ']).trim();
    let t = t
        .trim_start_matches("please ")
        .trim_start_matches("tolong ")
        .trim_end_matches(" please")
        .trim_end_matches(" dong")
        .trim_end_matches(" ya")
        .trim();
    if t.split_whitespace().count() > 6 {
        return None;
    }
    let number = t
        .split(|c: char| !c.is_ascii_digit())
        .find(|n| !n.is_empty())
        .and_then(|n| n.parse::<u32>().ok());
    let has = |words: &[&str]| words.iter().any(|w| t.contains(w));
    let is = |phrases: &[&str]| phrases.contains(&t);

    if has(&["volume", "vol ", "suara", "volum"]) || t.starts_with("vol") {
        if let Some(n) = number.filter(|n| *n <= 100) {
            return Some(Command::SetVolume(n as u8));
        }
        if has(&["up", "louder", "naik", "besar", "kencang", "keras", "gedein", "gedhein"]) {
            return Some(Command::VolumeBy(10));
        }
        if has(&["down", "lower", "quieter", "turun", "kecil", "pelan", "pelanin"]) {
            return Some(Command::VolumeBy(-10));
        }
        if has(&["unmute", "nyalain", "nyalakan"]) {
            return Some(Command::Mute(false));
        }
        if has(&["mute", "matiin", "matikan", "bisu"]) {
            return Some(Command::Mute(true));
        }
        return None;
    }
    if is(&["mute", "mute it", "bisu"]) {
        return Some(Command::Mute(true));
    }
    if is(&["unmute", "unmute it"]) {
        return Some(Command::Mute(false));
    }
    if is(&["louder", "turn it up", "keras in", "kerasin", "gedein", "besarin"]) {
        return Some(Command::VolumeBy(10));
    }
    if is(&["quieter", "turn it down", "pelanin", "kecilin", "kecilin dikit"]) {
        return Some(Command::VolumeBy(-10));
    }
    if is(&["next", "next song", "next track", "skip", "skip song", "skip this", "lagu selanjutnya", "lagu berikutnya", "ganti lagu", "next lagu", "skip lagu"]) {
        return Some(Command::Media(Media::Next));
    }
    if is(&["previous", "previous song", "previous track", "prev", "back", "lagu sebelumnya", "balik lagu", "lagu tadi"]) {
        return Some(Command::Media(Media::Previous));
    }
    if is(&["pause", "pause it", "pause the music", "pause music", "stop the music", "stop music", "jeda", "pause lagu", "pause lagunya", "stop lagu", "stop lagunya", "berhentiin lagu"]) {
        return Some(Command::Media(Media::Pause));
    }
    if is(&["play", "resume", "play music", "resume music", "lanjut", "lanjutin", "lanjutin lagu", "lanjutin lagunya", "play lagu", "putar lagu", "puter lagu"]) {
        return Some(Command::Media(Media::Play));
    }
    if is(&["whats playing", "what song is this", "whats this song", "what song is playing", "lagu apa ini", "ini lagu apa", "lagu apa yang diputar", "judul lagunya apa"]) {
        return Some(Command::NowPlaying);
    }
    None
}

/// Run a fast-path command; returns her (subtitle, JP, mood) reply. `id`: the subtitle in
/// Indonesian (the conversation language); the JP voice line is the same either way.
pub fn run_command(cmd: Command, id: bool) -> (String, String, &'static str) {
    let pick = |en: String, ind: String| if id { ind } else { en };
    let ok = |text: String, jp: &str| (text, jp.to_string(), "happy");
    let failed = |e: String| {
        eprintln!("[system] {e}");
        (
            pick(format!("Hmm… I couldn't do that. {e}"), format!("Hmm… aku nggak bisa melakukannya. {e}")),
            "ごめんなさい、うまくできませんでした…".to_string(),
            "sad",
        )
    };
    match cmd {
        Command::SetVolume(n) => match set_volume(n).and_then(|_| if n > 0 { set_muted(false) } else { Ok(()) }) {
            Ok(()) => ok(pick(format!("Volume set to {n}%."), format!("Volume jadi {n}%.")), "音量を変えました。"),
            Err(e) => failed(e),
        },
        Command::VolumeBy(d) => match nudge_volume(d) {
            Ok(n) if d > 0 => ok(pick(format!("A little louder: {n}%."), format!("Sedikit lebih keras: {n}%.")), "少し大きくしました。"),
            Ok(n) => ok(pick(format!("A little quieter: {n}%."), format!("Sedikit lebih pelan: {n}%.")), "少し小さくしました。"),
            Err(e) => failed(e),
        },
        Command::Mute(true) => match set_muted(true) {
            Ok(()) => ok(pick("Muted. Shh…".into(), "Udah di-mute. Ssst…".into()), "ミュートしました。しーっ…"),
            Err(e) => failed(e),
        },
        Command::Mute(false) => match set_muted(false) {
            Ok(()) => ok(pick("Sound's back on!".into(), "Suaranya udah nyala lagi!".into()), "音を戻しました！"),
            Err(e) => failed(e),
        },
        Command::Media(action) => match media(action) {
            Ok(()) => match action {
                Media::Next => ok(pick("Next song!".into(), "Lagu berikutnya!".into()), "次の曲です！"),
                Media::Previous => ok(pick("Going back one song.".into(), "Balik ke lagu sebelumnya.".into()), "前の曲に戻ります。"),
                Media::Pause => ok(pick("Paused.".into(), "Dijeda dulu.".into()), "一時停止しました。"),
                Media::Play => ok(pick("Playing!".into(), "Diputar!".into()), "再生します！"),
                Media::Toggle => ok(pick("Done!".into(), "Sudah!".into()), "はい！"),
            },
            Err(e) => failed(e),
        },
        Command::NowPlaying => match now_playing() {
            Ok(Some(np)) if !np.title.is_empty() => {
                let text = if id {
                    let by = if np.artist.is_empty() { String::new() } else { format!(" dari {}", np.artist) };
                    let state = if np.playing { "" } else { " (lagi dijeda)" };
                    format!("Ini \"{}\"{by}{state}.", np.title)
                } else {
                    let by = if np.artist.is_empty() { String::new() } else { format!(" by {}", np.artist) };
                    let state = if np.playing { "" } else { " (paused)" };
                    format!("It's \"{}\"{by}{state}.", np.title)
                };
                ok(text, "今流れているのはこの曲です。")
            }
            Ok(_) => ok(
                pick("Nothing seems to be playing right now.".into(), "Kayaknya lagi nggak ada lagu yang diputar.".into()),
                "今は何も流れていないみたいです。",
            ),
            Err(e) => failed(e),
        },
    }
}

// ---------------------------------------------------------------- MCP tools

pub fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "volume",
            "description": "Read or change the laptop's system volume. Actions: get, set (level \
                0-100), up / down (by `step`, default 10), mute, unmute.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["get", "set", "up", "down", "mute", "unmute"] },
                    "level": { "type": "integer", "minimum": 0, "maximum": 100 },
                    "step": { "type": "integer", "minimum": 1, "maximum": 100 },
                },
                "required": ["action"],
                "additionalProperties": false,
            },
        }),
        json!({
            "name": "media",
            "description": "Control the music / video player that is playing on the laptop, or \
                see what is playing. Actions: play, pause, toggle, next, previous, now_playing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["play", "pause", "toggle", "next", "previous", "now_playing"] },
                },
                "required": ["action"],
                "additionalProperties": false,
            },
        }),
    ]
}

/// Runs a system tool for the MCP server; None if `name` is not one of them.
pub fn call_tool(name: &str, args: &Value) -> Option<Result<String, String>> {
    let action = args.get("action").and_then(Value::as_str).unwrap_or_default();
    let int = |key: &str| args.get(key).and_then(Value::as_i64);
    Some(match name {
        "volume" => (|| -> Result<String, String> {
            match action {
                "get" => {}
                "set" => {
                    let level = int("level").ok_or("Give a level (0-100).")?.clamp(0, 100) as u8;
                    set_volume(level)?;
                }
                "up" => {
                    nudge_volume(int("step").unwrap_or(10) as i32)?;
                }
                "down" => {
                    nudge_volume(-(int("step").unwrap_or(10) as i32))?;
                }
                "mute" => set_muted(true)?,
                "unmute" => set_muted(false)?,
                _ => return Err("Unknown action.".into()),
            }
            let (level, muted) = volume()?;
            Ok(format!("Volume is {level}%{}.", if muted { " (muted)" } else { "" }))
        })(),
        "media" => (|| -> Result<String, String> {
            let act = match action {
                "play" => Media::Play,
                "pause" => Media::Pause,
                "toggle" => Media::Toggle,
                "next" => Media::Next,
                "previous" => Media::Previous,
                "now_playing" => {
                    return Ok(match now_playing()? {
                        Some(np) if !np.title.is_empty() => format!(
                            "{} \"{}\" by {} in {}.",
                            if np.playing { "Playing" } else { "Paused:" },
                            np.title,
                            if np.artist.is_empty() { "an unknown artist" } else { &np.artist },
                            np.app
                        ),
                        _ => "Nothing is playing.".into(),
                    });
                }
                _ => return Err("Unknown action.".into()),
            };
            media(act)?;
            Ok("Done.".into())
        })(),
        _ => return None,
    })
}

// ---------------------------------------------------------------- macOS

#[cfg(target_os = "macos")]
mod imp {
    use super::{Media, NowPlaying};

    fn osascript(script: &str) -> Result<String, String> {
        let out = std::process::Command::new("osascript")
            .args(["-e", script])
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }

    pub fn volume() -> Result<(u8, bool), String> {
        let out = osascript("set s to get volume settings\nreturn (output volume of s as text) & \",\" & (output muted of s as text)")?;
        let (level, muted) = out.split_once(',').ok_or("Unexpected volume settings.")?;
        Ok((level.trim().parse().map_err(|_| "No output volume (is audio going to a digital device?)".to_string())?, muted.trim() == "true"))
    }

    pub fn set_volume(level: u8) -> Result<(), String> {
        osascript(&format!("set volume output volume {level}")).map(|_| ())
    }

    pub fn set_muted(muted: bool) -> Result<(), String> {
        osascript(&format!("set volume output muted {muted}")).map(|_| ())
    }

    /// The player to talk to: Spotify if it is running, else Music if it is running.
    fn player() -> Option<&'static str> {
        ["Spotify", "Music"].into_iter().find(|app| {
            osascript(&format!("application \"{app}\" is running")).is_ok_and(|r| r == "true")
        })
    }

    pub fn media(action: Media) -> Result<(), String> {
        let app = player().ok_or("Neither Spotify nor Music is open.")?;
        let verb = match action {
            Media::Play => "play",
            Media::Pause => "pause",
            Media::Toggle => "playpause",
            Media::Next => "next track",
            Media::Previous => "previous track",
        };
        osascript(&format!("tell application \"{app}\" to {verb}")).map(|_| ())
    }

    pub fn now_playing() -> Result<Option<NowPlaying>, String> {
        let Some(app) = player() else { return Ok(None) };
        let out = osascript(&format!(
            "tell application \"{app}\"\nif player state is stopped then return \"\"\n\
             return (name of current track) & \"\\n\" & (artist of current track) & \"\\n\" & (player state as text)\nend tell"
        ))?;
        let mut lines = out.lines();
        let (Some(title), artist, state) = (lines.next(), lines.next(), lines.next()) else { return Ok(None) };
        Ok(Some(NowPlaying {
            title: title.into(),
            artist: artist.unwrap_or_default().into(),
            playing: state == Some("playing"),
            app: app.into(),
        }))
    }
}

// ---------------------------------------------------------------- Windows

#[cfg(windows)]
mod imp {
    use super::{Media, NowPlaying};
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    };
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_MEDIA_NEXT_TRACK,
        VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
    };

    fn endpoint() -> Result<IAudioEndpointVolume, String> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
            let device = devices.GetDefaultAudioEndpoint(eRender, eConsole).map_err(|e| e.to_string())?;
            device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).map_err(|e| e.to_string())
        }
    }

    pub fn volume() -> Result<(u8, bool), String> {
        let v = endpoint()?;
        unsafe {
            let level = v.GetMasterVolumeLevelScalar().map_err(|e| e.to_string())?;
            let muted = v.GetMute().map_err(|e| e.to_string())?.as_bool();
            Ok(((level * 100.0).round() as u8, muted))
        }
    }

    pub fn set_volume(level: u8) -> Result<(), String> {
        let v = endpoint()?;
        unsafe { v.SetMasterVolumeLevelScalar(level as f32 / 100.0, std::ptr::null()) }.map_err(|e| e.to_string())
    }

    pub fn set_muted(muted: bool) -> Result<(), String> {
        let v = endpoint()?;
        unsafe { v.SetMute(muted, std::ptr::null()) }.map_err(|e| e.to_string())
    }

    fn session() -> Option<Session> {
        Manager::RequestAsync().ok()?.get().ok()?.GetCurrentSession().ok()
    }

    /// A media key press, for players that don't show up as a media session.
    fn media_key(vk: VIRTUAL_KEY) {
        let key = |flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: flags, ..Default::default() } },
        };
        let inputs = [key(Default::default()), key(KEYEVENTF_KEYUP)];
        unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    }

    pub fn media(action: Media) -> Result<(), String> {
        if let Some(s) = session() {
            let op = match action {
                Media::Play => s.TryPlayAsync(),
                Media::Pause => s.TryPauseAsync(),
                Media::Toggle => s.TryTogglePlayPauseAsync(),
                Media::Next => s.TrySkipNextAsync(),
                Media::Previous => s.TrySkipPreviousAsync(),
            };
            if op.and_then(|op| op.get()).unwrap_or(false) {
                return Ok(());
            }
        }
        media_key(match action {
            Media::Next => VK_MEDIA_NEXT_TRACK,
            Media::Previous => VK_MEDIA_PREV_TRACK,
            _ => VK_MEDIA_PLAY_PAUSE,
        });
        Ok(())
    }

    pub fn now_playing() -> Result<Option<NowPlaying>, String> {
        let Some(s) = session() else { return Ok(None) };
        let props = s.TryGetMediaPropertiesAsync().and_then(|op| op.get()).map_err(|e| e.to_string())?;
        let playing = s
            .GetPlaybackInfo()
            .and_then(|info| info.PlaybackStatus())
            .is_ok_and(|st| st == Status::Playing);
        let app = s.SourceAppUserModelId().map(|id| id.to_string()).unwrap_or_default();
        Ok(Some(NowPlaying {
            title: props.Title().map(|t| t.to_string()).unwrap_or_default(),
            artist: props.Artist().map(|t| t.to_string()).unwrap_or_default(),
            playing,
            app: app.rsplit(['\\', '!']).next().unwrap_or(&app).trim_end_matches(".exe").to_string(),
        }))
    }
}

// ---------------------------------------------------------------- elsewhere

#[cfg(not(any(windows, target_os = "macos")))]
mod imp {
    use super::{Media, NowPlaying};
    const NO: &str = "Not supported on this system yet.";
    pub fn volume() -> Result<(u8, bool), String> {
        Err(NO.into())
    }
    pub fn set_volume(_: u8) -> Result<(), String> {
        Err(NO.into())
    }
    pub fn set_muted(_: bool) -> Result<(), String> {
        Err(NO.into())
    }
    pub fn media(_: Media) -> Result<(), String> {
        Err(NO.into())
    }
    pub fn now_playing() -> Result<Option<NowPlaying>, String> {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_path_commands() {
        assert_eq!(parse_command("volume 30"), Some(Command::SetVolume(30)));
        assert_eq!(parse_command("Huohuo, set the volume to 45%"), Some(Command::SetVolume(45)));
        assert_eq!(parse_command("kecilin volume dong"), Some(Command::VolumeBy(-10)));
        assert_eq!(parse_command("volume up"), Some(Command::VolumeBy(10)));
        assert_eq!(parse_command("mute"), Some(Command::Mute(true)));
        assert_eq!(parse_command("next song!"), Some(Command::Media(Media::Next)));
        assert_eq!(parse_command("lagu selanjutnya"), Some(Command::Media(Media::Next)));
        assert_eq!(parse_command("pause"), Some(Command::Media(Media::Pause)));
        assert_eq!(parse_command("lanjutin lagunya ya"), Some(Command::Media(Media::Play)));
        assert_eq!(parse_command("What's playing?"), Some(Command::NowPlaying));
        // Left to Claude: questions and longer requests.
        assert_eq!(parse_command("why is the volume on my laptop so low when I use headphones"), None);
        assert_eq!(parse_command("play something chill"), None);
        assert_eq!(parse_command("hi"), None);
    }
}
