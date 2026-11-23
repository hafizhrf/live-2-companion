# Live2Companion

A floating Live2D desktop companion (Huohuo) that will be powered by your locally logged-in
`claude` CLI. It renders on the iGPU and hibernates completely while you game.

- Spec: [PRD.md](PRD.md)
- Progress: [CHECKLIST.md](CHECKLIST.md)

## Prerequisites
| | macOS (dev) | Windows 11 (Legion, daily use) |
|---|---|---|
| Node.js ≥ 20 + pnpm | ✓ | ✓ |
| Rust (stable) | ✓ | ✓ + **MSVC Build Tools** ("Desktop development with C++") |
| WebView | built in (WKWebView) | WebView2 Runtime (preinstalled on Windows 11) |
| `claude` CLI, logged in | required (run `claude` once and log in) | required |
| Model zip | `~/Downloads/huohuo2.zip` | `%USERPROFILE%\Downloads\huohuo2.zip` |

## Setup
```bash
pnpm install
pnpm fetch-core        # downloads Live2D Cubism Core (you accept the Live2D license)
pnpm prepare-model     # imports ~/Downloads/huohuo2.zip → public/models/huohuo (gitignored)
#   options: --zip <path>  --size 2048|4096  --idle Scene1
```

## Run
```bash
pnpm tauri dev                      # development
pnpm tauri build --no-bundle        # release binary → src-tauri/target/release/
pnpm tauri build                    # installer (Windows: per-user NSIS setup .exe, no admin; macOS: .app/.dmg)
```

## Installer (Windows)
`pnpm tauri build` produces `src-tauri/target/release/bundle/nsis/Live2Companion_<version>_x64-setup.exe`.
It installs for the current user (no admin) and bundles the Huohuo model and her voice clip.
Two extra installer pages set her up: **Claude Code** (checks it is installed and signed in, with
Install / Sign in / Check again) and **Voice** (install it into a folder of your choice, use an
existing GPT-SoVITS folder, or no voice; shows the GPU and free space). The app applies that
choice on first start, downloads the voice in the background, and opens its setup guide while the
voice is not ready yet. The pages live in `src-tauri/nsis/companion.nsh`; `src-tauri/nsis/installer.nsi`
is Tauri's template with two added lines (re-copy it when upgrading Tauri). Share it only
with people you trust: the model is © miHoYo, personal use only.
Quit the dev app before starting the installed one: only one instance runs at a time.

## Controls
| Action | How |
|---|---|
| Ask Huohuo | `Cmd+Shift+Space` (macOS) / `Ctrl+Shift+Space` (Windows), or click her. A light palette appears at the top center; `Enter` sends, `Esc` closes. |
| Show her your screen | `Cmd/Ctrl+Shift+L` (attaches a screenshot to your next question) or the palette's "Screen" chip. You can also just ask "what's on my screen?" and she will look herself. |
| Snip an area | `Ctrl+Shift+S` / `Cmd+Shift+S`: the screen freezes, drag a rectangle (Esc cancels). The area is attached and the ask palette opens so you can add context before sending. |
| Show her an image | Paste one (`Cmd/Ctrl+V`) into the ask palette or the conversation window, or click **Image** in the conversation window to pick a file. It goes with your next question (one image at a time; it replaces a pending screenshot). |
| Now playing | While music or a video plays, the bottom of the ask palette shows it (cover, title, artist, progress) with ⏮ ⏯ ⏭. Windows: any player in the volume flyout (Spotify, YouTube in a browser…); macOS: Spotify or Music. It is only checked while the palette is open. |
| Talk to her | Hold `Cmd/Ctrl+Shift+H`, speak, let go: your words are transcribed on this computer (Whisper) and sent like a typed question. The first time, Settings → Voice input downloads her "ears" (Windows). macOS: `brew install whisper-cpp` on Apple Silicon; on an Intel Mac Homebrew compiles LLVM for hours, so build `whisper-server` from [whisper.cpp](https://github.com/ggml-org/whisper.cpp) v1.8.4 instead (`cmake -B build -DBUILD_SHARED_LIBS=OFF -DGGML_METAL=OFF && cmake --build build --target whisper-server`) and copy `build/bin/whisper-server` to `~/Library/Application Support/dev.live2companion.app/whisper/engine/`; the model is downloaded from Settings. |
| Type by voice | Hold `Cmd/Ctrl+Shift+D`, speak, let go: she types what you said where your cursor is (any app) without pressing Enter, and shows it in her bubble so you can check it first. If she can't type there (an administrator window on Windows, or you switched windows meanwhile), the text goes to the clipboard. macOS asks for Accessibility permission the first time. |
| Answers | Spoken lines appear in her speech bubble. If there is more (code, steps, errors), the bubble shows "Details ›"; click it to open the conversation window. |
| Voice | She speaks each line in Japanese (GPT-SoVITS, local GPU) with lip-sync while the English subtitle appears. Right-click → Voice: mute / volume. Voice off or muted: she still mouths each line and her expressions follow the lines, with subtitles only. |
| Fast / Deep | Palette toggle. Fast = Haiku (quick chat), Deep = Opus (code, hard questions). |
| Laptop access | Conversation window. Safe (default): read files, web, basic system info. Same as my Claude Code settings. Full: run anything (asks for confirmation). |
| Move | Drag the character |
| Menu | Right-click the character (Ask, Conversation, Gaming Mode, Preview mood, Show pillow, Reset position, Quit) |
| Gaming Mode / Hide | `Ctrl+Shift+M` (Windows) / `Cmd+Shift+M` (macOS), the tray menu, or Alt+F4 on the widget |
| Auto Gaming Mode | Windows: any fullscreen game (or one listed in `gameExes`) hibernates her. She comes back about 6 s after the game is gone. Toggle in the tray. |
| Games & timers | Ask her to play hide-and-seek ("let's play hide and seek", "ayo main petak umpet"): she counts down from 10 behind her flag (the count is over her head), you hide the mouse cursor somewhere, then she searches the screen for it. She also keeps timers ("give me 3 minutes", "count to 5"): the time left is over her head, and she calls out the last ten seconds and the end. |
| Asleep at night | After midnight she gets sleepier, and once nobody has paid her attention for 5 minutes (also while you keep using the PC) she falls asleep: eyes closed, head drooping, hugging her pillow, "z"s floating up from her head, no longer following the cursor. Click or pat her to wake her (she is a bit startled); moving her, a message or push-to-talk wakes her too. |
| Idle chatter | After 5 min of quiet (`idle.minMinutes` / `idle.maxMinutes`), only while you are at the PC, she says one short line about the time or the app you are in. Fast mode only, no screenshot. Tray → Idle chatter to turn it off. |
| Hibernation status | The tray icon turns grey with a moon while she hibernates; hover it for the reason (Gaming Mode or a detected game). |
| Multiple monitors | She remembers which monitor she is on (also with mixed scaling). If it is gone at startup she appears on the primary one. Tray → Reset position puts her in the corner of her current monitor. |
| Quit | Tray → Quit |

## Config
The config file is created on first run:
- macOS: `~/Library/Application Support/dev.live2companion.app/config.json`
- Windows: `%APPDATA%\dev.live2companion.app\config.json`

```jsonc
{
  "window":  { "x": 1412, "y": 584, "width": 380, "height": 600 },
  "hotkeys": { "gamingMode": "CmdOrCtrl+Shift+M" },
  "gaming":  { "autoDetect": true, "anyFullscreen": true, "pollMs": 2000,
               "triggerTicks": 2, "restoreTicks": 3, "gameExes": ["valorant.exe"] },
  "render":  { "maxFps": 30, "model": "models/huohuo/huohuo.model3.json", "modelScale": 1.0,
               "webviewArgs": "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --force_low_power_gpu",
               "props": { "pillow": false } },
  "brain":   { "mode": "fast", "fastModel": "haiku", "fastEffort": "low", "deepModel": "opus",
               "permissions": "safe", "addDirs": [], "claudePath": null, "sessionId": "…",
               "idleTimeoutMins": 15 },
  "tts":     { "enabled": true, "engineDir": "D:\Kerja\Kyou\gpt-sovits", "python": null, "port": 9880,
               "engineConfig": "GPT_SoVITS/configs/tts_infer.yaml",
               "refAudio": "D:\Kerja\Kyou\gpt-sovits\huohuo_ref.wav", "refText": "…", "refLang": "ja",
               "textLang": "ja", "params": {}, "startupTimeoutSecs": 120, "volume": 0.8, "muted": false }
}
```
`hotkeys` also has `chat` (`CmdOrCtrl+Shift+Space`) and `look` (`CmdOrCtrl+Shift+L`). To change
Huohuo's personality, put a `persona.md` next to `config.json`; it replaces the built-in
[persona](src-tauri/resources/persona.md). Keep the output-format section intact.
The model is fitted to the art of *all* its motions, so she leaves headroom for the `thinking`
spirit. To make her bigger, raise `window.height` and/or `modelScale` (a value above 1 crops that
spirit again).
Edit the file only while the app is closed (Tray → Quit). The app keeps the config in memory and
writes it back, for example when you move the widget, so edits made while it runs are overwritten.

## Voice (GPT-SoVITS)
She talks with a local [GPT-SoVITS](https://github.com/RVC-Boss/GPT-SoVITS) v2Pro server that the
app manages: started when she appears, killed on Gaming Mode or Quit (frees its ~2 GB of VRAM).
Her reference clip and its transcript ship with the app (`src-tauri/resources/voice`).

**Setup is automatic.** On first run the conversation window opens on a setup screen:
- **Claude (her brain)**: checks that Claude Code is installed and signed in
  (`claude auth status`), with one-click **Install Claude Code** (PowerShell runs the official
  installer) and **Sign in** (`claude auth login`). Also in Settings → Claude.
- **Install my voice**: checks the NVIDIA GPU, lets you pick the folder (default below), then
  downloads the official Windows package in the background (RTX 50 series: the CUDA 12.8
  `nvidia50` build, others: the standard build; about 9 GB, resumable), unpacks it, writes the
  inference config and starts her voice. She uses subtitles until it is ready.
- **I already have GPT-SoVITS**: pick your folder (the Windows package, with `api_v2.py`);
  nothing is downloaded. Also in Settings → Voice → Use existing….
- **No voice (lighter)**: subtitles only, nothing downloaded. For weaker laptops.

Either way, **Settings → Voice** can install it later, show the download progress (pause and
resume), change the folder, or turn the voice off.

| | Engine folder (default) |
|---|---|
| `pnpm tauri dev` | `<repo>/engine/gpt-sovits` (gitignored) |
| Installed app | `%LOCALAPPDATA%\dev.live2companion.app\gpt-sovits` |

Needs: Windows 10/11, an NVIDIA GPU with a current driver, ~20 GB free while installing
(~10 GB after). Without an NVIDIA GPU she simply uses subtitles.

Manual install (optional): extract a package from
[lj1995/GPT-SoVITS-windows-package](https://huggingface.co/lj1995/GPT-SoVITS-windows-package)
into the engine folder (or set it in Settings → Voice); the app adds its config on start.

Tuning: `tts.streamingMode` trades quality for speed (`2` default, ~0.5 s to first audio on an
RTX 5050; `3` faster; `0` whole sentence), extra `/tts` parameters such as `speed_factor` go in
`tts.params`. Server log: `%LOCALAPPDATA%\dev.live2companion.app	ts.log`.

## Windows: keeping Live2D on the Intel iGPU
1. The default `webviewArgs` already pass `--force_low_power_gpu`, and the WebGL context requests
   `low-power`.
2. Check: Task Manager → Details → right-click a column header → add **GPU engine**. The
   `msedgewebview2.exe` processes of the app should show **GPU 0 (Intel)**.
3. If they still use the RTX, go to Settings → System → Display → Graphics → add `live2companion.exe`
   → **Power saving**.
4. Last resort: add `--use-adapter-luid=<Intel adapter LUID>` to `webviewArgs`.

## Project layout
```
scripts/            prepare-model, fetch-cubism-core, make-icons
index.html          widget page · palette.html ask palette · detail.html conversation window
src/                frontend
  main.ts             widget boot: stage, click-through, brain events → moods + bubble
  bubble.ts           speech bubble + status pill (animations, "Details ›")
  brain.ts            typed IPC/events for the Claude brain
  voice.ts            TTS queue: stream JP lines, play in order, moods per line, pace the bubble
  audio.ts            gapless WebAudio playback of streamed PCM + loudness for lip-sync
  palette/            ask palette (Cmd+P-like)
  detail/             conversation window (markdown)
  live2d/stage.ts     model load / fit / moods / eye tracking
  live2d/hittest.ts   1-px alpha hit test → click-through
  live2d/moods.ts     mood → expression/motion map (shared with the AI protocol) + props (pillow)
  live2d/rig.ts       runtime fixes: leftover-param reset, idle blink, prop pinning, art bounds
  interaction/drag.ts click vs. drag
src-tauri/src/      Rust core
  brain.rs            `claude` CLI process, stream-json events, transcript, permission profiles
  tts.rs              GPT-SoVITS server process (lazy start, Job object, killed on hibernate)
  protocol.rs         streaming parser for @mood / EN: / JP: / @detail
  screen.rs           screen capture + active window (xcap)
  mcp.rs              `--mcp` stdio server: capture_screen / active_window_info for Claude
  hibernate.rs        Service registry + Gaming Mode state machine
  window.rs           widget window (WindowService), ask palette (NSPanel on macOS), conversation window
  clickthrough.rs     global cursor poller
  gamedetect.rs       fullscreen/game detection (Windows) + config flush
  tray.rs, config.rs, lib.rs
```

## Licensing
- The **huohuo model** is © miHoYo / HoYoverse. Personal use only, no redistribution. The prepared
  copy (`public/models/huohuo`: downscaled textures, patched `model3.json` and motions) is committed
  only because this repository is **private**. Do not make the repository public with it in the
  history. Other models in `public/models/` stay gitignored.
- **Live2D Cubism Core** is proprietary. It is fetched locally and never committed.
- The app code and icons are original to this project.
