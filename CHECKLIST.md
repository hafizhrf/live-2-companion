# Live2Companion — Progress Checklist

**Status:** Phase 0 done · Phase 1 built and verified on macOS. Some items still need a
hands-on check (🔍), and the Windows-only items (🪟) still need verifying on the Legion.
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
- [ ] 🔍 Idle motion, eye blink, breathing, and physics all animate
- [x] 30 FPS cap (`render.maxFps`)
- [ ] 🪟 Renders on the Intel iGPU. WebGL `low-power` + `--force_low_power_gpu` are set; check the GPU engine column in Task Manager.

Interaction:
- [ ] 🔍 Dynamic click-through: empty areas pass clicks to the app behind, the character catches them
- [ ] 🔍 Drag the character to move the window (> 4 px = drag)
- [x] Position saved to config and restored after a restart or hibernation
- [ ] 🔍 Click reactions: head pat → `happy`, body → `no`
- [x] Gaze is measured from her **eyes** (found automatically from the eye meshes) and scales with distance. Before, the library measured from the canvas center near her waist, so pointing at her body made her look up. Head turn checked: `ParamAngleX` −22 → −30 for a far-left cursor.
- [ ] 🔍 Gaze tracking feels natural (`LOOK_RADIUS` in [stage.ts](src/live2d/stage.ts))
- [ ] 🔍 Right-click menu: Gaming Mode / Preview mood / Show pillow / Reset position / Quit
- [ ] 🔍 Mood map checked by eye: right-click → Preview mood → each of the 11 moods looks right ([moods.ts](src/live2d/moods.ts))

Model rig fixes ([rig.ts](src/live2d/rig.ts)):
- [x] Parameters left behind by finished motions drift back to their defaults (τ 0.35 s), so the pillow and flag no longer stick
- [x] **Pillow toggle**: right-click → Show pillow, saved in `render.props.pillow`. When OFF, it stays hidden even during the `shy` motion (checked by screenshot: ON / OFF + shy / idle).
- [ ] 🔍 Eye blink during idle. The library skipped blinking whenever any motion ran, and the idle motion is always running.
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
- [ ] Set up GPT-SoVITS v2 on the Legion (`is_half=True`) + Huohuo JP reference clip + its transcript
- [ ] Rust `TtsService`: spawn and kill `api_v2.py`, health check, lazy start; registered with hibernation
- [ ] TTS adapter interface (GPT-SoVITS first, silent fallback)
- [ ] Sentence streaming: synthesize each `JP:` line → playback queue; first audio < 0.5 s after the first sentence
- [ ] Audio-driven lip-sync (WebAudio analyser → `ParamMouthOpenY`)
- [ ] EN subtitle bubble synced to each spoken segment
- [ ] `@mood` / `@motion` tags drive expressions and motions
- [ ] Mute + volume controls
- [ ] 🪟 Hibernate kills TTS → `nvidia-smi` shows 0 MB used by it

## Phase 3 — Claude brain & screen awareness
- [ ] `ClaudeService`: persistent `claude -p --input-format stream-json --output-format stream-json --include-partial-messages`
  - auto-restart with backoff
  - login check
  - Windows `claude.exe` / `claude.cmd` path resolution
- [ ] `persona.md` (Huohuo persona, English text + JP voice line, output protocol) via `--append-system-prompt-file`
- [ ] Streaming line parser → subtitles / TTS queue / mood (falls back to plain subtitles)
- [ ] Chat input (click character or `CmdOrCtrl+Shift+Space`) + history panel rendering `@detail` markdown
- [ ] Persist `session_id`; `--resume` after restart or hibernation
- [ ] Screen capture with `xcap`: active monitor, ≤ 1568 px, JPEG, temp file deleted after sending
- [ ] "Look" hotkey attaches the screenshot as an image block (fallback: temp path + Read tool)
- [ ] MCP bridge: app binary in `--mcp` mode (`rmcp`), with tools `capture_screen` and `active_window_info`
- [ ] Permission profiles Safe / Inherit / Full, always with `--permission-prompts none`
- [ ] Fast / Deep routing (haiku vs opus) with manual toggle + keyword heuristic, via `--resume` respawn
- [ ] Working state: `tool_use` stream events → `thinking` motion + bubble text such as "Reading file…"
- [ ] Hibernate stops Claude; restore resumes the session
- [ ] Optional passive screen watch (interval, **off by default**, uses quota)

## Phase 4 — Polish (stretch)
- [ ] Interactive permission approval bubble (`--permission-prompt-tool` via the MCP bridge)
- [ ] Settings window (hotkeys, game list, permission profile, voice, FPS)
- [ ] Autostart on login
- [ ] Multi-monitor support (remember the monitor, clamp to visible area)
- [ ] Opt-in proactive idle remarks
- [ ] Windows installer (`pnpm tauri build`)

---

## Measurements
| Date | Machine | Build | State | App RAM | App CPU | WebKit / WebView | Notes |
|---|---|---|---|---|---|---|---|
| 2026-11-19 | MacBook (Intel) | release | Active | 40 MB | 5 % | WebContent 216 MB / 25 %, GPU 29 MB / 16 % | 30 FPS, 2048² textures |
| 2026-11-19 | MacBook (Intel) | release | Hibernated | 37 MB | 0 % | WebContent gone; GPU 10 MB + Network 4 MB at 0 % CPU | WebKit's shared helpers stay alive on macOS |
| — | Legion 5i | release | Active / Hibernated | 🪟 | 🪟 | 🪟 | Task Manager + `nvidia-smi` |
