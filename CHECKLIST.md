# Live2Companion — Progress Checklist

**Status:** Phase 0 done · Phase 1 verified on macOS · Phase 3 (Claude brain + screen) working on
macOS and Windows. Phase 2 (voice) done on the Legion. Phase 4 polish is next. Items marked 🔍 still need a
hands-on check, and items marked 🪟 still need verifying on the Legion.
**Last updated:** 2026-11-19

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
- [x] **Ask palette**: light, at the top center like Cmd+P, opened with `CmdOrCtrl+Shift+Space` or a click on Huohuo. `Enter` sends and closes; `Esc` or a blur closes. On macOS it is a non-activating NSPanel and gets keyboard focus straight from the hotkey (verified).
- [x] **Speech bubble** anchored above her head with a tail. It pops in with a spring, reveals words one by one, glides between lines, and the status pill floats above it (verified with a frame sequence).
- [x] Bubble size follows the resolution of the display she is on (1080 px tall = 1×)
- [x] Fix: the word reveal no longer freezes mid-line when the answer finishes while the last line is still appearing
- [x] Fix: a reply wrapped in a ``` fence (copied from the persona example) is still parsed as protocol instead of all going to detail
- [x] Bubble "Details ›" (clickable) → conversation window (confirmed by user on Windows)
- [x] Conversation window (light): history, tool activity, markdown details, laptop access, new conversation (confirmed by user on Windows)
- [x] Palette and conversation window on Windows (regular windows there) (confirmed by user on Windows)

## Phase 4 — Polish (stretch)
- [x] Permission approval: `--permission-prompts host --permission-prompt-tool stdio`; `can_use_tool` requests become an Allow / Deny card above her head and in the conversation window (verified allow + deny on the CLI); auto-deny after 2 min; deny rules still refuse without asking
- [x] Settings tab in the conversation window (gear): general, Gaming Mode lists, Claude models/effort/folders, voice (volume, speed, response speed, engine + reference, test), appearance (size, FPS, pillow), shortcut recorder, start with Windows; saves on change and applies live
- [x] Start with Windows (HKCU Run key; installed app only)
- [x] Multi-monitor support: remembers the monitor + position relative to it (physical px, mixed scaling), falls back to the primary monitor, Reset position uses the current monitor; bubble/pill/resize clamp to the visible area
- [x] Idle chatter: one short line after 5 min of quiet (configurable) while the user is at the PC (time + active window title, Fast mode, no tools); hidden prompt; tray toggle
- [x] Windows installer: per-user NSIS setup (`tauri.windows.conf.json`)
- [x] Tray shows hibernation: grey icon with a moon badge, tooltip with the reason
- [x] Minimal icons: teal talisman mark on white (app + tray)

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

---

## Measurements
| Date | Machine | Build | State | App RAM | App CPU | WebKit / WebView | Notes |
|---|---|---|---|---|---|---|---|
| 2026-11-19 | MacBook (Intel) | release | Active | 40 MB | 5 % | WebContent 216 MB / 25 %, GPU 29 MB / 16 % | 30 FPS, 2048² textures |
| 2026-11-19 | MacBook (Intel) | release | Hibernated | 37 MB | 0 % | WebContent gone; GPU 10 MB + Network 4 MB at 0 % CPU | WebKit's shared helpers stay alive on macOS |
| — | Legion 5i | release | Active / Hibernated | 🪟 | 🪟 | 🪟 | Task Manager + `nvidia-smi` |
