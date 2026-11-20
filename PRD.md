# PRD — Live2Companion: Local Live2D Claude Companion

> Revision 2 (2026-11-19). Changes from rev 1: the brain is the locally logged-in **`claude` CLI**
> (Ollama removed), the companion speaks **Japanese** with **English** subtitles, and all
> companion text is English. Progress is tracked in [CHECKLIST.md](CHECKLIST.md).

## 1. Summary
A Live2D desktop companion that floats over Windows (always-on-top, transparent, click-through
except on the character). You can ask it about what is on your screen and about things on your
laptop. Its answers come from the local `claude` CLI, limited to what that CLI is allowed to do.
It reads the screen when asked, replies with expressions and motions, and speaks in a local
Japanese voice with English subtitles. **Gaming Mode** shuts everything heavy down so games get the
full GPU.

## 2. Target hardware & resource budget
- **Run:** Lenovo Legion 5i (i7-13700HX, RTX 5050 8 GB, 24 GB RAM, Windows 11).
- **Develop:** macOS (Intel). The code is cross-platform. Windows-only features are verified on the Legion.

| State | VRAM (RTX 5050) | RAM | CPU | Notes |
|---|---|---|---|---|
| Active | ≈ 2.2 GB (TTS only) | widget ≈ 60–250 MB + Claude CLI ≈ 200 MB | low | Live2D renders on the Intel iGPU. The AI runs in the cloud via the CLI, so it uses no local GPU. |
| Gaming / hibernated | **0 MB** | **< 50 MB** | **< 1 %** | Only the Rust core + tray icon remain. |

## 3. Features

### F1. Transparent Live2D floating widget
- The window is frameless, transparent, always-on-top, and hidden from the taskbar. It shows on all
  macOS Spaces.
- **Dynamic click-through:** only the character's opaque pixels catch the mouse. Everything else
  clicks through to the app behind it.
- Drag the character to move her (the position is remembered). Click her for a reaction.
  Right-click opens a menu.
- Supports Cubism 4/5 `.moc3` models, with idle motion, eye blink, breathing, physics, and eyes that
  follow the global cursor.
- **Expressions and motions are driven by mood tags** in the AI response. Lip-sync comes from the
  TTS audio.
- Textures are downscaled at import (8192² → 2048²). This cuts GPU memory from about 1 GiB to 64 MB.

### F2. Claude brain & screen awareness
- **Interaction:** kept deliberately simple.
  - **Ask palette:** a light input bar at the top center of the screen, like VS Code's Cmd+P or
    Spotlight. Open it with `Cmd/Ctrl+Shift+Space` or by clicking Huohuo. `Enter` sends the question
    and closes the palette; `Esc` or clicking elsewhere also closes it. On macOS it is a
    non-activating NSPanel, so it takes keyboard focus without activating the app.
  - **Answers arrive in Huohuo's speech bubble.** The bubble sits above her head with a tail
    pointing at her. It pops in with a spring, reveals words one by one, and glides between lines.
    A status pill above her head shows "Thinking" or the current tool.
  - **Conversation window (light):** opened only on demand, from "Details ›" on the bubble, from
    the palette, or from the right-click menu. It shows the full history, tool activity and
    markdown details, plus the laptop-access setting.
- **Brain:** the user's locally installed, already logged-in `claude` CLI. It runs as a persistent
  child process (`claude -p --input-format stream-json --output-format stream-json
  --include-partial-messages`). There is no per-turn startup cost, and tokens stream in.
- **Two modes:**
  - **Fast** (`--model haiku --effort low`): casual chat and quick screen reactions.
  - **Deep** (`--model opus`): code analysis and debugging.
  - Switching modes respawns the process with `--resume <session_id>`, so the conversation is kept.
- **Memory:** the `session_id` is persisted. The session resumes after an app restart or after
  hibernation.
- **Screen reading on request:**
  1. The "Look" hotkey captures the active monitor (≤ 1568 px long edge, JPEG) and attaches it as an
     image to the next message.
  2. A built-in MCP bridge (the app binary started in `--mcp` mode) exposes `capture_screen` and
     `active_window_info`. Claude can then look on its own when asked something like "what's on my
     screen?".
  - The app keeps screenshots in memory only and never writes them to disk. The Claude CLI may
    keep them in its own local session transcript, like any Claude Code conversation.
  - Passive interval watching is optional and **off by default**, because it uses subscription quota.
- **Laptop access is limited by the CLI's permissions.** The process runs with the user's home
  directory as its working directory, plus any configured `--add-dir` paths. It always runs with
  `--permission-prompts none`, so anything that would need a prompt is denied automatically.
  Three profiles:
  - **Safe** (default): Read / Glob / Grep / WebSearch and read-only Bash.
  - **Inherit:** exactly what the user's own `~/.claude/settings.json` allows.
  - **Full:** explicit opt-in, shown with a warning.
- **Working state:** while Claude uses a tool, she plays a "thinking" motion and the bubble says what
  she is doing (e.g. "Reading file…").

### F3. Local low-latency TTS (Japanese voice, English subtitles)
- **Engine:** GPT-SoVITS v2 `api_v2.py` (`is_half=True`), cloning a Huohuo JP reference clip. It runs
  as a child process managed by the app.
- **Sentence streaming:** each `JP:` line is synthesized as soon as it is complete and queued for
  playback. Target: audio starts < 0.5 s after the first sentence arrives.
- **Lip-sync:** a WebAudio analyser drives `ParamMouthOpenY`. The matching `EN:` line is shown in
  the subtitle bubble.
- Only 1–3 short sentences are spoken. Code and long answers go to the conversation window.
- Includes a silent fallback adapter, plus mute and volume controls.

### F4. Gaming Mode (zero-footprint hibernation)
- **Triggers:**
  - tray menu
  - right-click menu
  - global hotkey `CmdOrCtrl+Shift+M`
  - **auto-detect** on Windows: exclusive D3D fullscreen, a caption-less window covering the
    monitor, or a configured game `.exe` in the foreground
  - Auto-detect polls every 2 s and needs 2 positive polls in a row before it acts.
- **What hibernation does:**
  - The widget webview is **destroyed**, so the WebView2 / WebKit processes exit and their RAM and
    iGPU usage go with them.
  - The Claude CLI process is killed. Its session id is kept so the session can resume.
  - The TTS process is killed, which frees its VRAM completely.
- **Restore:**
  - Manual hibernation is restored only by a manual action.
  - Auto hibernation restores itself after the game has been gone for about 6 s.
  - A manual restore during a game suppresses auto-hibernation until that game ends.
  - Restore takes < 3 s, at the same position.
- **Tray:** the app stays in the tray with an Active / Hibernated icon and status.

### F5. Real assistant (planned, Phase 5)
All of this stays in Tauri: the OS-level work runs in the Rust core, the webview only draws.
- **System control:** MCP tools for the system volume and media playback (Windows Core Audio and
  SMTC), plus the Spotify Web API (owner has Premium; OAuth PKCE with a loopback `127.0.0.1`
  redirect) to search and play a specific song, queue, and switch devices. Simple commands
  ("volume 30", "next") are handled locally: instant and without quota.
- **Translation overlay:** select a manga page or any foreign-language text; Claude vision returns
  the text boxes and translations; a click-through overlay puts tidy bubbles over the original text.
  Later, local text detection + manga OCR on the GPU for exact boxes.
- **Voice input:** push-to-talk (hold a hotkey), mic captured in Rust, local Whisper speech-to-text
  (GPU on the Legion, unloaded on Gaming Mode). A wake word is optional and off by default.
- **Dictation & coding agents:** type dictated text into the focused app (preview first), and answer
  Claude Code's permission questions by voice through its hooks.
- **Memory & token diet:** a local SQLite memory (full transcript archive, facts, episode summaries,
  response cache) built the mem0 way without the mem0 library: single-pass fact extraction per session
  by the local model, newer facts replace old ones, hybrid keyword + optional vector search without an
  LLM, and MCP tools (`memory_search`, `memory_add`) so any backend pulls memory only when needed. Short sessions that start from a small memory
  brief replace the one endless session. Huohuo's Claude session is isolated from the user's own
  Claude Code setup (strict MCP config, no skills/CLAUDE.md), screen questions run in throwaway
  sessions, and a usage meter plus a daily soft budget show and cap what Claude costs. Her own
  remarks (start-up greeting, idle chatter) are a setting each: ready-made lines with cached voice
  (default, free), AI without a screenshot, or AI that glances at the screen.
- **Brain switching:** one backend interface with adapters for the Claude CLI, the Codex CLI, the
  Antigravity CLI (`agy`) and a local LLM (Ollama). Default routing keeps Claude for laptop actions
  and hard tasks only: local rules and the local model handle commands, chatter and memory
  housekeeping; Codex/agy handle general questions, web and vision (e.g. manga). A chip overrides it
  per message, a fallback chain covers limits and errors, and every backend shares the same memory.
- **Watch-together mode:** an event-driven observer (1 fps window buffer, per-application video
  audio → Whisper transcript, a rule-based scheduler that decides when to speak or stay silent) sends
  short timestamped context packets to a cheap backend, so she follows a video and comments now and
  then. The user's voice always takes priority; fullscreen video doesn't trigger Gaming Mode.
- **Deferred:** "Huohuo's hands" (her own pastel-green cursor + computer use) is postponed as too
  advanced for now.

## 4. Architecture & tech stack

| Layer | Tech | Notes |
|---|---|---|
| Widget | Tauri v2 + Vite + TypeScript + PixiJS 7 + `pixi-live2d-display-lipsyncpatch` | 30 FPS cap. WebGL `powerPreference: low-power`. |
| Core | Rust (Tauri) | Tray, hotkeys, cursor poller, game detection, a `Service` registry for hibernation, and child-process management. |
| Brain | `claude` CLI (stream-json) | Persona and output protocol are supplied via `--append-system-prompt-file`. |
| Screen | `xcap` + MCP bridge (`rmcp`) | Hotkey attachment, or a tool Claude calls itself. |
| TTS | GPT-SoVITS v2 API | Managed child process. Unloaded on hibernate. |

**Hibernation design:** every heavy component implements
`Service { suspend(), resume() }`. Hibernate suspends services in reverse registration order;
restore resumes them in order. Transitions run on a worker thread, never on the UI thread.

## 5. AI output protocol
The protocol is line-based so it can be parsed while the response streams in:
```
@mood curious
@motion haoqi            (optional)
EN: Ooh, a Rust compile error!
JP: あ、Rustのコンパイルエラーだ！
EN: You forgot a semicolon on line 42.
JP: 42行目にセミコロンを忘れています。
@detail
<markdown / code — shown in the conversation window, never spoken>
```
- Each `EN:` line is shown as a subtitle while its `JP:` line is spoken.
- If Claude does not use the tags, all text is treated as subtitle with a neutral mood.
- Valid moods: `neutral, happy, curious, sleepy, no, shy, excited, thinking, angry, sad, shocked`.
  They map to the model's real expressions and motions in [src/live2d/moods.ts](src/live2d/moods.ts).

## 6. Milestones
| Phase | Scope |
|---|---|
| 0 | Project setup, asset pipeline (Cubism Core fetch, model import + patch + downscale) |
| 1 | Widget & hibernation core (window, model, click-through, tray, hotkey, Gaming Mode, auto-detect) |
| 2 | Voice & lip-sync (GPT-SoVITS service, sentence streaming, subtitles, mood tags) |
| 3 | Claude brain & screen awareness (CLI service, protocol parser, chat UI, screen capture, MCP bridge, permissions, fast/deep) |
| 4 | Polish (interactive permission approval, settings window, autostart, installer) |
| 5 | Real assistant (planned): token diet + local memory first, then system/media/Spotify control, translation overlay, push-to-talk voice input, dictation + coding-agent help, brain switching (Claude / Codex / agy / local LLM), and a watch-together mode; computer use deferred |

Detailed tasks and status: [CHECKLIST.md](CHECKLIST.md).

## 7. Constraints
- **Model license:** the huohuo model is © miHoYo / HoYoverse. It is for personal, non-commercial use
  only, with no redistribution. Model files are imported locally by `pnpm prepare-model` and
  **gitignored**.
- **Cubism Core** is proprietary (Live2D license). It is downloaded by `pnpm fetch-core` and never
  committed.
- **Claude usage:** every message and screenshot uses the user's Claude subscription quota.
  Passive features are therefore opt-in.

## 8. Risks / open questions
| Risk | Mitigation |
|---|---|
| WebView2 may not pick the iGPU | Three steps, in order: `--force_low_power_gpu` + WebGL low-power, then Windows Graphics Settings, then `--use-adapter-luid`. Verify in Task Manager. |
| WebView2 helper processes may linger after the window is destroyed | Measure on the Legion. If they linger, force WebView2 environment teardown. |
| GPT-SoVITS first-sentence latency on an RTX 5050 | Keep the model warm while active. Use short sentences. Fall back to silent subtitles. |
| Claude CLI first-token latency (~1–3 s) | Persistent process, Haiku for casual turns, and a "thinking" motion as immediate feedback. |
