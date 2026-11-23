# Live2Companion — Progress Checklist

**Status:** Phase 0 done · Phase 1 verified on macOS · Phase 3 (Claude brain + screen) working on
macOS and Windows. Phase 2 (voice) done on the Legion. Phase 4 polish done. Phase 5 (real assistant) is planned,
starting with the 5f quick wins (token diet), then 5a (system / Spotify control). Items marked 🔍 still need a hands-on check, and items marked 🪟
still need verifying on the Legion.
**Last updated:** 2026-11-23

Legend:
- `[x]` = done and verified
- `[ ]` = not done or not verified yet
- 🔍 = built, waiting for a hands-on check (click, drag, visuals)
- 🪟 = verify on the Windows Legion 5i

Spec: [PRD.md](PRD.md) · Setup and run: [README.md](README.md)

---

## Phase 0 — Setup & assets
- [x] `git init` + `.gitignore` (model files, Cubism Core, build output are never committed)
- [x] Scaffold Tauri v2 + Vite + TypeScript (pnpm)
- [x] `pnpm fetch-core`: downloads `live2dcubismcore.min.js` → `public/lib/`
- [x] `pnpm prepare-model`: unzips `huohuo2.zip` → `public/models/huohuo/`
  - [x] Textures downscaled 8192² → 2048². The folder went from 50 MB to 11 MB, and texture GPU memory from about 1 GiB to 64 MB.
  - [x] `model3.json` patched: 6 expressions, 7 motions + `Idle` (Scene1), `EyeBlink=[ParamEyeLOpen, ParamEyeROpen]`, `LipSync=[ParamMouthOpenY]`
- [x] `pnpm make-icons`: original app and tray icons (active / hibernated)
- [x] README setup for macOS (dev) + Windows (run)

## Phase 1 — Widget & hibernation core
Window and rendering:
- [x] Transparent, frameless, always-on-top, skip-taskbar, all Spaces (`macOSPrivateApi`, `shadow:false`)
- [x] Huohuo renders bottom-right with transparency over other apps
- [x] Idle motion, eye blink, breathing, and physics all animate (confirmed by user on Windows)
- [x] 30 FPS cap (`render.maxFps`)
- [x] Renders on the Intel iGPU. WebGL `low-power` + `--force_low_power_gpu` are set; check the GPU engine column in Task Manager. (confirmed by user on Windows)

Interaction:
- [x] Dynamic click-through: empty areas pass clicks to the app behind, the character catches them (confirmed by user)
- [x] Drag the character to move the window (> 4 px = drag) (confirmed by user)
- [x] Position saved to config and restored after a restart or hibernation
- [x] Click reactions: head pat → `happy`, body → `no` (a click also opens the ask palette) (confirmed by user on Windows)
- [x] Gaze is measured from her **eyes** (found automatically from the eye meshes) and scales with distance. Before, the library measured from the canvas center near her waist, so pointing at her body made her look up. Head turn checked: `ParamAngleX` −22 → −30 for a far-left cursor.
- [x] Gaze tracking feels natural (`LOOK_RADIUS` in [stage.ts](src/live2d/stage.ts)) (confirmed by user on Windows)
- [x] Right-click menu: Ask / Conversation / Gaming Mode / Preview mood / Show pillow / Reset position / Quit
- [x] Resize the widget: Ctrl+scroll over her or right-click → Size. Her feet stay put, the size is saved (confirmed by user on Windows)
- [x] While the speech bubble is up she looks at the user: cursor ignored, eyeballs centered and head turns damped even during mood motions (confirmed by user)
- [x] Mood map checked by eye: right-click → Preview mood → each of the 11 moods looks right ([moods.ts](src/live2d/moods.ts)) (confirmed by user on Windows)

Model rig fixes ([rig.ts](src/live2d/rig.ts)):
- [x] Parameters left behind by finished motions drift back to their defaults (τ 0.35 s), so the pillow and flag no longer stick
- [x] **Pillow toggle**: right-click → Show pillow, saved in `render.props.pillow`. When OFF, it stays hidden even during the `shy` motion (checked by screenshot: ON / OFF + shy / idle).
- [x] Eye blink during idle. The library skipped blinking whenever any motion ran, and the idle motion is always running. (confirmed by user on Windows)
- [x] The window fits the art of every motion, not just the model canvas. The `thinking` spirit rises 1573 px above the canvas and is no longer cropped (checked by screenshot). The measurement takes about 0.6 s and is cached in localStorage.

Gaming Mode / hibernation:
- [x] System tray icon + menu (status, Gaming Mode, auto-detect toggle, reset position, quit)
- [x] Tray icon and status switch between Active and Hibernated
- [x] Global hotkey `CmdOrCtrl+Shift+M` toggles Gaming Mode (tested both ways)
- [x] Hard hibernation via the `Service` registry: the widget webview is destroyed and its WebContent process exits (macOS: hibernate in 33 ms)
- [x] Restore < 3 s at the same position (macOS: 94–119 ms + model load)
- [ ] 🪟 Alt+F4 on the widget → hibernates instead of quitting (built; macOS has no close shortcut here)
- [x] Single instance: launching again exits and restores the running (hibernated) app
- [x] Auto-detect code for Windows: D3D fullscreen / borderless fullscreen / `gameExes`, with debounce, auto-restore, and suppression after a manual restore (type-checked for the Windows target)
- [ ] 🪟 Auto-detect works with a real fullscreen game and restores ~6 s after exit
- [ ] 🪟 Hibernated: app < 50 MB RAM, CPU < 1 %, no WebView2 processes left, nothing from the app in `nvidia-smi`

## Phase 2 — Voice & lip-sync (JP voice, EN subtitles)
- [x] GPT-SoVITS on the Legion: official `v2pro-20250604-nvidia50` Windows package (RTX 50 / CUDA 12.8) in `D:\Kerja\Kyou\gpt-sovits`, own config `companion_infer.yaml` (v2Pro, cuda, half)
- [x] Huohuo JP reference clip: first sentence of `VO_JA_Archive_Huohuo_15` (4.9 s), transcript from faster-whisper: 私が一息つくとき、静寂も休憩してる。
- [x] Rust `TtsService` ([tts.rs](src-tauri/src/tts.rs)): spawns `api_v2.py`, health check, warmed when the widget appears and when a question is sent, Job object so it never outlives the app; registered with hibernation
- [x] Silent fallback: no voice configured, muted, or any synthesis/playback error → subtitles at reading pace
- [x] Voice off or muted: she still "says" each line: a speaking time per line (65 ms/char + 0.9 s pause), syllable-like mouth movement meanwhile, and the next line with its mood waits until she is done, like with audio (verified on macOS with a 40-frame sequence: mouth closed while thinking, moving per line, mood change on line 2)
- [x] Sentence queue ([voice.ts](src/voice.ts)): each `JP:` line is synthesized as it arrives (overlapping playback of the previous one), played in order
- [x] Streamed synthesis (`tts.streamingMode`, default 2): playback starts with the first chunk. Measured on the RTX 5050 (warm): first audio 0.5–0.6 s (mode 2), 0.3–0.4 s (mode 3) vs 1.7–2.8 s whole-sentence; generation stays ahead of playback, no buffering needed
- [x] End-to-end first-audio latency in the app (from the `JP:` line arriving) (confirmed by user on Windows)
- [x] Audio-driven lip-sync: gapless WebAudio playback of the PCM stream ([audio.ts](src/audio.ts)) → analyser → `ParamMouthOpenY`
- [x] EN subtitle revealed along with its audio; the next voiced line follows without a reading pause
- [x] `@mood` tags drive expressions and motions; faces composed from brows/eyes/mouth/blush; moods may change per line and apply when that line is spoken
- [x] Mute + volume: right-click → Voice (saved in `tts.muted` / `tts.volume`; mute also frees the VRAM)
- [x] Listen check: voice quality, lip-sync, subtitle timing (confirmed by user on Windows)
- [ ] 🪟 Hibernate kills TTS → `nvidia-smi` shows 0 MB used by it

## Phase 3 — Claude brain & screen awareness
Brain ([brain.rs](src-tauri/src/brain.rs), [protocol.rs](src-tauri/src/protocol.rs)):
- [x] Persistent `claude -p` stream-json process using the logged-in CLI. It starts on the first question (verified on macOS).
- [ ] 🔍 Idle stop after `brain.idleTimeoutMins` (15) and lazy restart on the next question (implemented, not yet observed)
- [x] Clean environment for the child: parent `CLAUDECODE` / `CLAUDE_CODE_*` vars stripped, `PATH` extended for GUI launches
- [x] Friendly errors: CLI not found, not logged in, crash output, resume failure (starts a fresh session)
- [x] Windows `claude.exe` / `claude.cmd` resolution and `CREATE_NO_WINDOW` (code in place) (confirmed by user on Windows)
- [x] `persona.md` (Huohuo persona, English text + JP voice line, output protocol) via `--append-system-prompt-file`. A user override in `<config dir>/persona.md` takes precedence.
- [x] Streaming line parser for `@mood` / `EN:` / `JP:` / `@detail`, with fallbacks for untagged text and code fences (6 unit tests)
- [x] `session_id` persisted; `--resume` after restart, hibernation or a mode change (verified: answers continue after a dev restart)
- [x] Hibernate stops Claude and the MCP bridge (both processes gone, verified); the session resumes on the next question
- [x] Working state: `tool_use` events → status pill label ("Looking at your screen") + `thinking` motion (Tail appears)
- [x] Permission profiles. Safe = `--restricted` + read-only allowlist: verified `ls` allowed, `touch` denied. Inherit = user's own settings. Full = `--dangerously-skip-permissions` behind a confirm. All profiles use `--permission-prompts none`.
- [x] Switching the permission profile in the conversation window (confirmed by user on Windows)
- [x] Fast / Deep manual toggle (haiku · low effort vs opus), applied with a `--resume` respawn
- [x] Deep mode answer check (confirmed by user on Windows)
- [x] Auto mode (default): per-message Fast/Deep routing (keyword heuristic, EN + ID, route.rs), switching the model inside the session with `set_model` (no restart, verified on the CLI); status shows "Auto → Deep"

Eyes ([screen.rs](src-tauri/src/screen.rs), [mcp.rs](src-tauri/src/mcp.rs)):
- [x] Screen capture with `xcap`: monitor of the user's active window, ≤ 1568 px, JPEG in memory only (never on disk)
- [x] "Active window" skips the companion's own windows and macOS system surfaces (verified: reports VS Code, not Huohuo)
- [x] MCP bridge: the same binary in `--mcp` mode exposes `capture_screen` + `active_window_info`. Verified over stdio and live: Claude looked at the screen on its own and described an Edge page.
- [x] Look hotkey `CmdOrCtrl+Shift+L` / palette "Screen" chip attaches a screenshot to the next question (confirmed by user on Windows)
- [x] Snip (`CmdOrCtrl+Shift+S`, configurable): freeze the monitor under the cursor, drag a rectangle on a fullscreen overlay, the area (full resolution, ≤ 1568 px) is attached and the palette opens for context; Huohuo is excluded from the capture (WDA_EXCLUDEFROMCAPTURE, also for the Screen chip) and stays live and draggable above the overlay; Esc is global while snipping ([snip.rs](src-tauri/src/snip.rs))
- [x] Ask palette position setting: top (default) or bottom above the taskbar (`palette.position`); it grows away from its anchored edge
- [x] Voice engine in the repo (`engine/gpt-sovits`, gitignored) and the reference clip bundled (`src-tauri/resources/voice`); paths resolve to defaults
- [x] Voice setup ([voice_setup.rs](src-tauri/src/voice_setup.rs)): first-run screen (install with folder choice, or no voice for weaker PCs); GPU detection picks the nvidia50 / standard package; resumable download with progress, `tar` / `7zr` extraction, config written, engine started; Settings → Voice to install later, pause/resume (online test: sizes, HTTP 206 resume, 7zr)
- [x] Setup screen also checks Claude Code (installed + `claude auth status` loggedIn) with Install / Sign in / Check again, and offers "I already have GPT-SoVITS" (folder validated: api_v2.py + runtime\python.exe); both also in Settings
- [x] Installer pages (custom NSIS template + `companion.nsh`): Claude Code check / install / sign in, and the voice choice (install + folder + free space, existing folder validated, or none); saved to install-setup.json (UTF-16) and applied on first start, which opens the setup guide (or Settings → Voice with the download) while the voice is not ready
- [x] Start-up greeting: Claude-written (time of day, how long since last seen, active app; Fast, no tools) or a local line without Claude; Settings → General toggle
- [x] Roleplay `*actions*`: never spoken (stripped from JP), shown in italics
- [ ] Optional passive screen watch (interval-based, **off by default**, uses quota)

UI ([palette](src/palette/main.ts), [bubble.ts](src/bubble.ts), [conversation](src/detail/main.ts)):
- [x] **Ask palette**: light, at the top center like Cmd+P, opened with `CmdOrCtrl+Shift+Space` or a click on Huohuo. `Enter` sends and closes; `Esc` or a blur closes. On macOS it is a non-activating NSPanel and gets keyboard focus straight from the hotkey (verified). It is built hidden and converted before it is ever key: converting a key window broke AppKit's Touch Bar observation, and the resulting exception froze the app's display while WebKit queued frames (55 GB of GPU memory in ~6 min); fixed and verified (open/type/close, right-click menu, no exception, memory flat).
- [x] **Speech bubble** anchored above her head with a tail. It pops in with a spring, reveals words one by one, glides between lines, and the status pill floats above it (verified with a frame sequence).
- [x] Bubble size follows the resolution of the display she is on (1080 px tall = 1×)
- [x] **Cloud bubble**: one soft white puddle instead of a box with a tail: a plump oval (superellipse) around the text whose edge is pushed in/out by two broad, slow waves, so it breathes gently and never repeats (one SVG path, no blur filter). Its size follows the bubble through a spring (jelly wobble on a new line or "Details ›"), it swells in with a bounce and shrinks away when it goes; as wide as its text, lifted by its own bulge so it clears her head (shape and containment verified in Edge; motion to be judged on macOS)
- [x] **Floating status text**: "Thinking" / tool labels as white Fredoka letters with Huohuo's green outline (no pill box), letters come in one by one, wave while up, and leave one by one; a new label waits for the old one to leave (entrance and wave verified by screenshot)
- [ ] 🔍 Image paste in the ask palette (`Cmd/Ctrl+V`, same code as the conversation window via [attach.ts](src/attach.ts); the core tags attachments `screenshot` / `image` so every window shows the same label)
- [x] Images in the conversation window: paste (`Cmd/Ctrl+V`) or Image → native file dialog (attached to the window, in front even when the app is not active). The page decodes it (PNG/JPEG/GIF/WebP/BMP…, HEIC/TIFF on macOS), scales it to ≤ 1568 px and flattens transparency onto white; the core encodes it like a screenshot. One attachment at a time (verified on macOS: paste, picker, and a question about the image answered correctly)
- [ ] 🪟 Image paste + picker on Windows
- [x] Conversation window holds up from 340 px (its minimum) to wide: code blocks wrap, tables keep whole words (long code in cells breaks, a still-too-wide table scrolls on its own), blockquote/images/hr styled, scrollbars sized both ways; under 420 px the header/composer buttons go icon-only and the laptop-access menu spans the window; settings controls move under their label when they don't fit and the slider no longer pushes its value out of the card (verified with a stub of the IPC in headless Chromium at 340 / 460 / 640 px)
- [x] Fix: the word reveal no longer freezes mid-line when the answer finishes while the last line is still appearing
- [x] Fix: a reply wrapped in a ``` fence (copied from the persona example) is still parsed as protocol instead of all going to detail
- [x] Bubble "Details ›" (clickable) → conversation window (confirmed by user on Windows)
- [x] Conversation window (light): history, tool activity, markdown details, laptop access, new conversation (confirmed by user on Windows)
- [x] Palette and conversation window on Windows (regular windows there) (confirmed by user on Windows)

## Phase 4 — Polish (stretch)
- [x] Permission approval: `--permission-prompts host --permission-prompt-tool stdio`; `can_use_tool` requests become an Allow / Deny card above her head and in the conversation window (verified allow + deny on the CLI); auto-deny after 2 min; deny rules still refuse without asking
- [x] Settings tab in the conversation window (gear): general, Gaming Mode lists, Claude models/effort/folders, voice (volume, speed, response speed, engine + reference, test), appearance (size, FPS, pillow), shortcut recorder, start with Windows; saves on change and applies live
- [x] Start with Windows (HKCU Run key; installed app only)
- [x] Multi-monitor support: remembers the monitor + position relative to it (physical px, mixed scaling), falls back to the primary monitor, Reset position uses the current monitor; bubble/pill/resize clamp to the visible area (macOS: the window position comes from the core, since WKWebView's `window.screenX` is not the real position; verified at the right screen edge)
- [x] Idle chatter: one short line after 5 min of quiet (configurable) while the user is at the PC (time + active window title, Fast mode, no tools); hidden prompt; tray toggle
- [x] Windows installer: per-user NSIS setup (`tauri.windows.conf.json`)
- [x] Tray shows hibernation: grey icon with a moon badge, tooltip with the reason
- [x] Minimal icons: teal talisman mark on white (app + tray)
- [ ] 🔍🪟 Palette appears smoothly ([palette/main.ts](src/palette/main.ts)): the page draws itself first (box invisible), then `palette_ready` shows the window (Windows now builds it hidden, with a 1.5 s safety net) and the entrance plays on its first visible frame: a spring (CSS `linear()`, cubic-bezier fallback) from 16 px away and 96.5 % scale, fading in from a 4 px blur, sections rising in one after another; it enters from below when the palette sits above the taskbar. Leaving: 160 ms. Status / attachment / error / player rows slide open and closed (the window grows before a row opens and shrinks after it has closed, so it is not resized every frame); clicking elsewhere only closes it once it is on screen. Layout checked in a browser with the core mocked; not yet seen in the app

## Easter eggs ([easter.ts](src/easter.ts))
- [x] Spin the cursor around her head (≥ 2.5 turns in 3 s) → dizzy: white swirl eyes, wobbling head/body, a voiced complaint (no Claude); 25 s cooldown
- [x] Sleepier the later it gets (from 22:00, deepest 02:00–04:00, awake by 08:00): heavier eyelids, lower brows; nods off now and then when very sleepy and quiet
- [x] Head pats by rubbing: hand cursor over her head; holding the button and rubbing pats her without moving her (eyes closed, blush, leaning in); 4 strokes → "that tickles", 16 → hides (pillow or flag). A click on her head still opens the palette
- [x] Body pokes: 3 quick clicks → nervous, 6 → angry; the first click still opens the palette, a quick second one closes it
- [x] Shaken while dragged (≥ 5 swings in 1.6 s) → dizzy
- [x] Cursor resting on her face for 4 s → blush, "is there something on my face?" (45 s cooldown)
- [x] Welcome back after ≥ 10 min without keyboard/mouse (GetLastInputInfo, Rust away-watcher); idle chatter waits 2 min after it
- [x] Bedtime nudge once per night after 02:00 if the mouse is still moving
- [x] White "shocked" eyes are always wide open (drowsiness suspended while they show)
- [x] Pillow ↔ flag never clash: holding the pillow, `scared` hides behind the pillow instead of the flag; while the flag is out (8 s) the pillow is hidden and the pillow hug is skipped
- [x] Sleepy (drowsiness ≥ 0.6, ~23:00) → she hugs her pillow automatically; back to the user's pillow setting when awake

## Phase 5 — Real assistant (planned)
Everything here stays in Tauri: the OS work (audio, input, overlays, OCR) runs in the Rust core;
the webview only draws. Goal: use Claude as little as possible. Planned order:
5f quick wins → 5a → 5b → 5c → 5d → 5f memory → 5g → 5h → 5e.

**5a — System control (MCP tools in [mcp.rs](src-tauri/src/mcp.rs))**
- [x] MCP tool `volume` (get / set / up / down / mute / unmute) in [system.rs](src-tauri/src/system.rs): Windows Core Audio (`IAudioEndpointVolume`), macOS `osascript` (verified on macOS; Windows compile-checked with a cross `cargo check`, not run)
- [x] MCP tool `media` (play / pause / toggle / next / previous / now_playing): Windows SMTC (any player in the media flyout) with media keys as fallback; macOS AppleScript to Spotify or Music (no public now-playing API for other players). Not run yet on either OS with a player open
- [x] Spotify Web API ([spotify.rs](src-tauri/src/spotify.rs)): OAuth Authorization Code + PKCE (no client secret), redirect `http://127.0.0.1:43821/callback` (`localhost` is refused; a fixed port matches with or without a port in the dashboard), one-shot callback server on 127.0.0.1 with a random `state` check, refresh token in the OS credential store (Keychain / Credential Manager) — never in files, logs or tool output; scopes: playback read/control only. One MCP tool `spotify`: search, play (opens Spotify when no device is active), queue, devices, transfer, Spotify volume. Settings → Spotify: Client ID + Connect / Disconnect. Unit-tested (PKCE vs RFC 7636, callback server rejects a wrong state); not yet run against Spotify
- [x] No active Spotify device → open the Spotify app, wait for it to appear in `/me/player/devices`, then play on it
- [ ] 🔍🪟 Now playing in the palette: a strip at the very bottom while something is playing or paused: cover, title, artist · app, a thin progress bar (moves smoothly between polls), ⏮ ⏯ ⏭ (the play/pause icon flips at once). Polled every 1.5 s only while the palette is open (`media_now`, `media_control` in [lib.rs](src-tauri/src/lib.rs); `player_card` in [system.rs](src-tauri/src/system.rs)). Windows: the media session (title, artist, timeline extrapolated from `LastUpdatedTime`, thumbnail read once per track and cached as a `data:` URL). macOS: Spotify / Music found in-process (`NSRunningApplication`, so no `osascript` runs when neither is open), then one `osascript` per poll (position and length as whole ms, Spotify's `artwork url`; Music has no cover URL → note icon); the first poll may make macOS ask for Automation permission. Unit-tested (script output, timeline); the Music script compiles; not run with a real player yet
- [x] Fast path: short commands in English or Indonesian ("volume 30", "kecilin volume", "next", "lagu selanjutnya", "pause", "what's playing") run locally without Claude and show in the history like an answer; anything longer or vaguer goes to Claude

**5b — Manga / foreign-text translation overlay**
- [x] Translate hotkey (Cmd/Ctrl+Shift+Y) + the snip selection in translate mode ([translate.rs](src-tauri/src/translate.rs))
- [x] One-shot vision call (`claude -p`, own tiny system prompt, no tools, no session — never her chat session; Sonnet by default, Settings → Translate: model + target language) returns JSON boxes in image pixels (the image is sent at ≤1568 px with its size stated; normalized 0–1000 boxes came back inconsistent in a test, pixels were accurate), mapped back to screen px. Test page: 3 blocks incl. vertical text, 5 s, ≈1.9k prompt tokens, $0.009
- [x] Transparent, click-through, always-on-top overlay window with a white bubble per text block (font fitted to the box, narrow vertical boxes widened), excluded from capture (Windows `WDA_EXCLUDEFROMCAPTURE`, macOS `NSWindowSharingNone`); Esc closes it; it closes by itself when the content underneath changes (scroll / page turn: ≥30% of a 24×24 grid changed)
- [x] Re-translate on demand: the hotkey while the overlay is open translates the same area afresh (next page) without selecting again; usage logged as job "translate". Not done: automatic re-translation on page change (would spend quota on every page turn)
- [ ] v2 (Windows + NVIDIA, optional): a local sidecar like the voice engine, reusing what [MangaTranslator](https://github.com/meangrinch/MangaTranslator) (Apache-2.0) uses — YOLO / RT-DETR bubble + text detection and Manga OCR — for pixel-accurate boxes; Claude then only translates text (no image, far cheaper). Its CLI renders finished images and has no documented JSON output, so take the models, not the app
- [ ] Translation backend selectable (agy/Gemini or Codex vision by default; Claude only if chosen), see 5g

**5c — Voice input**
- [x] Mic capture in Rust (`cpal`, default input, mono) in [listen.rs](src-tauri/src/listen.rs); push-to-talk = hold Cmd/Ctrl+Shift+H (press starts, release sends; max 60 s). Silence trimmed (energy gate), resampled to 16 kHz
- [~] Local speech-to-text: whisper.cpp `whisper-server` as a local sidecar (no compiling in the app): Windows downloads the official build on first use (CUDA when `nvidia-smi` works), macOS uses Homebrew's `whisper-cpp`; model `ggml-<name>.bin` downloaded once (Windows: small, macOS: base); Settings → Voice input (on/off, model, language). Unit-tested (trim, resample, WAV, transcript cleanup), Windows compile-checked. macOS engine verified 2026-11-23 with the app's exact arguments and request (`-l auto`, `verbose_json`, temperature 0): an English and an Indonesian test sentence (macOS `say`, 16 kHz) came back word for word with the right language, ~1.7 s each on the Intel CPU (base model), engine up in ~3 s. Homebrew can't be used on an Intel Mac (no bottles: it compiles LLVM for hours), so `whisper-server` v1.8.4 was built with cmake (static, Metal off, ~2 min) into `<app data>/whisper/engine/` (see README). Still not run from the hotkey with a real microphone on macOS
- [x] Spoken text goes to the brain like a typed question (fast-path commands included); "Listening…" / "Transcribing…" / "Getting my ears ready…" in her status text
- [x] Whisper engine stopped on Gaming Mode and after 5 idle minutes (VRAM budget: Whisper small ~0.9 GB + GPT-SoVITS ~2.2 GB on 8 GB)
- [x] macOS: microphone permission (`NSMicrophoneUsageDescription` in src-tauri/Info.plist)
- [x] Spoken questions follow the same routing as typed ones: simple commands never reach an LLM (5g will add the backend choice)

**5d — Dictation & helping coding agents**
- [ ] 🔍 Dictation mode ([typing.rs](src-tauri/src/typing.rs)): hold Cmd/Ctrl+Shift+D (Settings → Shortcuts → "Type by voice"), speak, let go: the same recording + Whisper as push-to-talk, then the words are typed where the cursor is (Windows `SendInput` with `KEYEVENTF_UNICODE`, layout-independent; macOS one CGEvent per character with `CGEventKeyboardSetUnicodeString`, modifier flags cleared). Enter is never pressed: line breaks become spaces, and her bubble shows “what was typed” so the user checks it before sending. "Dictating…" in her status text; it does not count as attention to her (she stays asleep). The dictated words are not logged (only their length). Compiled on macOS + a Windows cross `cargo check`; not run yet
- [ ] 🪟 Dictation on the Legion: Notepad, a browser text box, Windows Terminal, an Indonesian sentence, an admin window
- [ ] Claude Code integration via hooks (`Notification` when it needs permission/input): Huohuo says what it is asking; the user answers by voice; she types the answer into that terminal
- [ ] 🔍 Never steal focus from the target window while listening/typing (built with dictation): the window in front at the key press is remembered (Windows: its HWND; macOS: the frontmost app); if another one is in front when the words are ready, nothing is typed. Typing waits until Ctrl/Shift/Alt/Win/Cmd are let go (max 3 s), so letters never turn into shortcuts. Elevated (admin) windows (UIPI drops our input silently): detected at the key press from the process token (a token we can't read counts as elevated) and she says so before the user speaks. macOS: Accessibility checked at the key press (the system prompt adds the app to the list). Whenever typing is not possible the words go to the clipboard and she says "paste it with Ctrl+V"

**5f — Memory & token diet**

Found while planning (why tokens are wasted today): `build_args` ([brain.rs](src-tauri/src/brain.rs))
passes no `--strict-mcp-config` / `--disable-slash-commands` and runs in `$HOME`, so Huohuo's session
loads all the user's MCP servers + claude.ai connectors, `~/.claude/CLAUDE.md`, skills, plugins, hooks
and auto-memory on top of Claude Code's full system prompt; one session is resumed forever (screenshots
stay in it); greeting + idle chatter go to Claude, and on macOS chatter fires every ~5 min even when
nobody is there (no idle detection), which also keeps the process from ever being reaped; no usage is
recorded.

Quick wins (do first):
- [x] Usage meter: every turn's tokens (input / cache read / cache write / output), cost at list price, model, backend and job (chat / greeting / chatter) go to `<app data>/usage.jsonl` and Settings → Usage (today per job and per model, latest turns). The CLI only reports running totals per process, which after a resume include the whole old session, so the first turn after a start is priced from a table (matches the CLI's own figures, incl. Haiku's >100k tier) and later turns from the totals' difference (verified on macOS)
- [x] Measured an empty "hi" turn (Haiku, user's real config): 24.7k prompt tokens → **6.2k** with `--strict-mcp-config`, `--disable-slash-commands` and `--tools` limited to the profile's tools (the default tool set alone was ~15k). All profiles except Inherit. Not done, measured as useless: an own working dir (24.8k, and it would break resuming the current session); `--setting-sources ""` (raised it to 41k); `--bare` (refuses OAuth logins). No user CLAUDE.md exists. **Finding:** a real turn today reads ~270k cached tokens, because the one endless session is resumed forever: that is the next big win (short sessions + memory, below)
- [x] Where her own remarks come from is a setting, separately for the start-up greeting and for idle chatter (Settings → General): **ready-made lines** (default, no tokens: time of day / time away for greetings; for chatter the kind of app in front — coding, browser, video, music, chat, work — from the active window, care reminders, sleepy lines late at night; their voice clips are cached on disk after the first synthesis), **AI, no screenshot** (as before) or **AI with a screenshot** (a hidden turn with a small screenshot; it goes into the current session, which the short-session rotation keeps small, rather than a throwaway one). Verified on macOS: no Claude turn at start-up any more. Voice cache untested here (no voice on this Mac)
- [x] Hidden turns don't keep the Claude process alive (it is reaped `idleTimeoutMins` after the user's last message, not the last remark); macOS idle detection (`CGEventSourceSecondsSinceLastEventType`, no permission needed), so chatter stops when nobody is there and "welcome back" works on macOS too
- [x] Auto mode: Fast turns really run at the fast effort (`low`): the process starts with it, and Deep turns raise it through `apply_flag_settings` (checked with `get_settings`: it overrides `--effort`)
- [x] Latency per turn, logged with the usage meter: input → first token → first spoken line (Rust) → first audio chunk → playback start (the widget reports those two; only when the voice is on)

Memory (decision: our own SQLite with Hermes Agent's approach, not the mem0 library. mem0 OSS would
need a Python/Node sidecar + Qdrant and makes one LLM call per add. Hermes keeps two small curated
note files frozen into the system prompt per session, archives every session in SQLite + FTS5 and
gives the agent a search tool that returns real messages without any LLM call):
- [x] Memory DB ([memory.rs](src-tauri/src/memory.rs)): local SQLite (bundled `rusqlite`, WAL) + FTS5 archive of every exchange (user text, her EN lines + detail; hidden prompts are not stored as the user). The current Claude session's transcript is imported once before it is left, so older talk stays searchable (verified with the real 270k session: 127 messages)
- [x] MCP tools in the companion server: `memory_search` (FTS5 BM25, each hit with the message before/after, no LLM) and `memory_save` (add / replace / remove in `user.md` ≤1400 chars and `notes.md` ≤2200 chars; refuses to grow past the limit so she consolidates). Persona tells her when to use them
- [x] Short sessions: a fresh Claude session after the app starts, after `rotateIdleMins` (30) away, or once a turn's prompt passes `rotatePromptTokens` (40k); Settings → Claude. The new session's system prompt carries her notes + the last 8 exchanges (no LLM summary). Greeting after a restart: 13.6k tokens instead of 270k (verified on macOS)
- [ ] Optional vectors (`sqlite-vec` + an Ollama embedding model) and recency weighting in search
- [ ] Single-pass fact extraction per finished session with the local LLM (5g) on top of her own `memory_save`
- [x] Settings → Memory: both note files as editable lists (edit / delete / add, within their limits, used from the next session), archive size, saved answers, Export… (one JSON file: notes + every message), Open folder, Clear saved answers
- [x] Smaller screen images: `capture_screen` takes only the focused window by default (cut from the monitor image, ≤ 1280 px; `scope: "monitor"` for the whole screen, ≤ 1568 px). The Look hotkey still attaches the whole monitor. **Decided against** throwaway sessions for screen questions: an image already in the session is re-read from the cache at ~10 % of its price, and sessions already rotate at 40k tokens, while a fresh session re-writes 6–13k prompt tokens
- [x] Answer cache (Settings → Claude → Reuse answers, on by default): the exact same general question (3–30 words, normalized, per subtitle language) gets the saved answer for 7 days, no Claude. Never for questions with personal / screen / laptop / time words (EN + ID list in memory.rs) or answers that used tools; asking the same thing twice in a row goes to Claude. Saved in the memory DB (`answers` table)
- [x] Daily Claude budget (Settings → Claude, off by default; $0.50–10 at list price, local day): past it answers use the fast model (also in Deep mode, switched back the next day), AI greetings / chatter fall back to ready-made lines, and a notice says so once a day. "Route elsewhere" waits for 5g
- [x] Notices (`brain:notice`: "my ears are ready", budget, failed screenshot) also show in her bubble as a subtitle; before, only the ask palette showed them

**5g — Brain switching: Claude / Codex / agy / local LLM**
- [ ] Backend trait in Rust (`start`, `send(text, image?)`, streamed text + tool status, `done(usage)`, `stop`) feeding the existing `protocol::Parser` + `Brain::apply`; today's Claude code becomes the first adapter
- [ ] Codex adapter: `codex exec --json` per turn + `exec resume <id>`, `-i` for images, persona as instructions, companion MCP server via `-c mcp_servers…`, sandbox mapped from the laptop-access profile (Safe → read-only, …)
- [ ] agy adapter (Google Antigravity CLI): `agy -p --output-format stream-json` + conversation resume. Spike first: run it under a pseudo-terminal if stdout is dropped without a TTY (open upstream reports); check the terms for invoking it from another app
- [ ] Local LLM adapter: Ollama HTTP streaming (configurable small multilingual model), no tools, shortened persona (the parser's plain-text fallback covers format slips), short `keep_alive`, unloaded in Gaming Mode. Legion VRAM: TTS 2.2 GB + Whisper 1.5 GB + 3B model ≈ 6 GB of 8
- [ ] Router tiers (defaults, editable in Settings → Brain): 0 local rules (commands, memory lookups, canned lines) → 1 local LLM (chatter, greetings, chit-chat, memory housekeeping, intent check) → 2 Codex / agy (general Q&A, web, code questions, vision / manga) → 3 Claude only for laptop actions with approval cards, hard tasks, or when picked. A chip in the palette / composer overrides it per message; extends [route.rs](src-tauri/src/route.rs)
- [ ] Health check + fallback chain per backend (installed, signed in, limit reached → next backend, with a note in the bubble); all backends share the same memory brief and DB, so switching keeps the context

**5h — Watch-together mode (nonton bareng)**

An event-driven observer around the brain, so she follows a video and comments now and then without
paying a big model per frame. Needs 5c (Whisper) and 5g (cheap backends).
- [ ] Two modes: normal screen mode (mostly quiet, answers when asked) and watch mode (follows the video, comments sometimes)
- [ ] Capture the chosen window at ~1 fps into a ring buffer of the last ~10–15 s (Windows Graphics Capture if xcap is too slow); Huohuo stays excluded from capture
- [ ] Video audio per application: Windows process loopback (only the player/browser, or everything except Huohuo), macOS ScreenCaptureKit excluding our own audio; small Whisper model → timestamped transcript. Sources kept apart: user mic / video audio / her own voice (never transcribed)
- [ ] Transcript first: dialogue is the main signal; DRM video (Netflix, Disney+, …) captures as black frames but its audio and subtitles still work
- [ ] Scheduler (rules, no extra LLM): the user speaking stops her playback and takes priority; no new spontaneous remark while she talks or while a reply is being written (events are merged, not queued); events expire (no late laughs), questions never do; small changes only update the summary; a short remark only after something notable and a quiet stretch; silence is a valid outcome
- [ ] Context packets instead of "here is a screenshot": rolling summary + timestamped observations + dialogue + her last remark + "comment only if worth it, don't repeat, you may stay silent"; 2–4 small frames only on scene changes
- [ ] Runs on the cheap path: one-shot calls with the rolling summary (frames never pile up in a session), vision on agy/Gemini or Codex; a local VLM (e.g. Qwen2.5-VL-3B) only after measuring cost/latency and the Legion's dedicated VRAM (GB via `nvidia-smi`, not utilization %)
- [ ] Watch mode suppresses auto Gaming Mode (a fullscreen video would otherwise hibernate her)

**5i — Conversation in Bahasa Indonesia**

Goal: the user can ask in Indonesian and read her answers (subtitles, `@detail`) in Indonesian.
Her voice does not change: `JP:` lines, GPT-SoVITS, `speakable_ja` and the voice-line cache stay
as they are (the cache is keyed on the JP text, so recorded lines stay valid).
- [x] Setting `brain.language`: English (default) / Bahasa Indonesia / Auto (answer in the language the user wrote in). Settings → Claude, applies from the next turn (no restart needed if it goes in the per-turn prompt, otherwise a session rotation)
- [x] The language rule is added by `brain.rs` to the system prompt, not written into `persona.md`, so a user's own `persona.md` keeps working. It replaces persona rule "All text the user reads is English" for that session
- [x] Protocol: keep the `EN:` tag as "the subtitle line" (any language) so `protocol.rs`, `Say.en`, the widget and old transcripts need no change. Do not add an `ID:` tag unless there is a reason; if one is added, `protocol.rs`, `memory::parse_transcript` and the archive must accept both
- [x] Ready-made lines (greetings, welcome back, pats/pokes, dizzy, idle chatter, bedtime in [easter.ts](src/easter.ts)) get an `id` subtitle next to `en`; the widget picks it by the setting. `jp` stays the same, so no voice is recorded again
- [x] Local fast-path commands (route.rs: volume, Spotify, open app…) also understand Indonesian phrasing ("kecilin volume", "putar lagu …"), or fall through to Claude cleanly
- [x] Out of scope: app UI strings (Settings, notices, tray) stay English for now
- [x] Memory DB ([memory.rs](src-tauri/src/memory.rs)), mixed English + Indonesian archive:
  - [x] Schema migration with `PRAGMA user_version`: add a `lang` column (`en` / `id`, detected from the setting at the time, or a cheap heuristic for old rows); copy `memory.db` to `memory.db.bak` before migrating; existing rows (incl. the imported 270k session) stay searchable
  - [x] Search recall for Indonesian words: `unicode61` has no stemming, so "makan" does not find "dimakan" / "makanannya" (prefix match only covers suffixes). Add a second FTS5 table with the `trigram` tokenizer (substring match, SQLite ≥ 3.34, bundled rusqlite has it) and merge both result lists, or a small Indonesian affix stripper (Sastrawi-style: me-/di-/ber-/ter-/-kan/-an/-nya) applied at index and query time. Measure on real data before picking
  - [x] Cross-language recall without an LLM: persona tells her to call `memory_search` with keywords in both English and Indonesian (older talk is English); multilingual vectors stay the later optional item in 5f
  - [x] Notes (`user.md` / `notes.md`): decide one language (recommended: English, shorter and the limits are in characters; Indonesian text is ~20 % longer). The persona rule says so, so notes don't end up mixed
  - [x] Session brief (last 8 exchanges) and hidden-prompt detection (`is_hidden_prompt` looks for an English marker in the app's own prompts) keep working with Indonesian messages
  - [x] Tests: Indonesian affixes in search, an Indonesian query finding an English message via the bilingual keywords, migration of a copy of the real DB without losing rows
- [ ] Verify on the Legion: ask in Indonesian by typing and by push-to-talk (`listen.language` = `id` or auto), check subtitles, `@detail`, voice, and that `memory_search` finds an Indonesian conversation from an earlier session

**5j — Livelier talk & mini-games**

Claude writes a whole answer in seconds and can't react second by second, so anything with exact
timing runs in the widget and Claude only starts it.
- [x] Longer talk when it fits: persona allows up to ~12 EN/JP pairs for stories, games, role-play or when asked (everyday answers stay 1–3)
- [x] `@pause <seconds>` (0.1–5) in the protocol: a beat of silence in the voice queue, measured from the end of the previous line's audio; persona tells her to use it like a person (after "Hmm…", before a punchline), not after every line
- [x] `@game <name> [arg]` in the protocol: starts a local mini-game once the lines before it are spoken ([games.ts](src/games.ts)); a new user message or a reset ends it
- [x] Hide-and-seek (`@game hideseek`): she hides behind her flag ("I'll count to ten… go hide!") and the count 10→1 ticks once per second over her head, then her eyes search the monitor (glances closing in on the cursor), finds it ("Found you!"), catches a moving cursor, says "too easy" when it is on her, and near a screen edge may give up and ask for a wiggle
- [x] Timer (`@game countdown <seconds>`, 1–600): drift-free ticks in her status text (m:ss), "Ten seconds left!", "Time's up!"
- [x] Game lines are ready-made (EN/ID subtitles) and recorded with her reserved voice. **Numbers are not spoken**: GPT-SoVITS garbles one-word inputs (tried いーち/にーい and ひとつ/ふたつ, both sounded wrong on the Legion); it is only reliable on whole sentences, so the count is shown, not said
- [x] Asleep at night: after midnight (until 06:00) she gets sleepier, and after 5 min without any attention to her (click, pat, being moved, a message, push-to-talk; using the PC does not count) she falls asleep: eyes fully closed, head drooping and tilted (rig), pillow, cursor no longer followed, no chatter or "welcome back", "z" / "Z" floating up one at a time from her head in the status text's style ([sleep.ts](src/sleep.ts)). A click or pat wakes her startled ("I-I wasn't sleeping!"; the click does not open the palette); a message, push-to-talk or moving her wakes her quietly
- [x] Long lines no longer keep the bubble up for ages: when a voiced line's audio ends, the bubble closes after a short linger (1.2–3.5 s by length) instead of the length estimated at its start (that estimate ran long when audio came in slowly). "Details ›" holds 8 s (was 12)
- [x] Lines no longer run into each other: a 450 ms breath between two voiced lines (`@pause` replaces it), and the games wait until a line has been heard before the next step (e.g. "Here I come!" in full, a beat, then the search; the last "warmer…" and a beat before "Found you!")
- [ ] Verify on the Legion: "ayo main petak umpet", "count to 5", "kasih aku timer 1 menit"; check the count is on time, her eyes sweep the right monitor (multi-monitor, scaling); sleeping after midnight (z's position over her head, waking up)

**5e — Later / optional**
- [ ] Wake word ("Hey Huohuo"): always-on keyword spotter (privacy + CPU cost; off by default)
- [ ] Deferred: "Huohuo's hands": her own pastel-green cursor on a capture-excluded overlay + computer use (screenshot → click/type steps, user input cancels, app allow-list). Postponed by the user as too advanced for now

---

## Measurements
| Date | Machine | Build | State | App RAM | App CPU | WebKit / WebView | Notes |
|---|---|---|---|---|---|---|---|
| 2026-11-19 | MacBook (Intel) | release | Active | 40 MB | 5 % | WebContent 216 MB / 25 %, GPU 29 MB / 16 % | 30 FPS, 2048² textures |
| 2026-11-19 | MacBook (Intel) | release | Hibernated | 37 MB | 0 % | WebContent gone; GPU 10 MB + Network 4 MB at 0 % CPU | WebKit's shared helpers stay alive on macOS |
| — | Legion 5i | release | Active / Hibernated | 🪟 | 🪟 | 🪟 | Task Manager + `nvidia-smi` |
