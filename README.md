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
| `claude` CLI, logged in | needed from Phase 3 | needed from Phase 3 |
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
pnpm tauri build                    # installer (.msi/.exe on Windows, .app/.dmg on macOS)
```

## Controls
| Action | How |
|---|---|
| Move | Drag the character |
| React | Click her: head pat vs. body poke |
| Menu | Right-click the character (Gaming Mode, Preview mood, Show pillow, Reset position, Quit) |
| Gaming Mode / Hide | `Ctrl+Shift+M` (Windows) / `Cmd+Shift+M` (macOS), the tray menu, or Alt+F4 on the widget |
| Auto Gaming Mode | Windows: any fullscreen game (or one listed in `gameExes`) hibernates her. She comes back about 6 s after the game is gone. Toggle in the tray. |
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
               "props": { "pillow": false } }
}
```
The model is fitted to the art of *all* its motions, so she leaves headroom for the `thinking`
spirit. To make her bigger, raise `window.height` and/or `modelScale` (a value above 1 crops that
spirit again).
Edit the file only while the app is closed (Tray → Quit). The app keeps the config in memory and
writes it back, for example when you move the widget, so edits made while it runs are overwritten.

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
src/                widget frontend (PixiJS + Live2D)
  live2d/stage.ts     model load / fit / moods / eye tracking
  live2d/hittest.ts   1-px alpha hit test → click-through
  live2d/moods.ts     mood → expression/motion map (shared with the AI protocol) + props (pillow)
  live2d/rig.ts       runtime fixes: leftover-param reset, idle blink, prop pinning, art bounds
  interaction/drag.ts click vs. drag
src-tauri/src/      Rust core
  hibernate.rs        Service registry + Gaming Mode state machine
  window.rs           widget window create/destroy (WindowService)
  clickthrough.rs     global cursor poller
  gamedetect.rs       fullscreen/game detection (Windows) + config flush
  tray.rs, config.rs, lib.rs
```

## Licensing
- The **huohuo model** is © miHoYo / HoYoverse. Personal use only, no redistribution. It is never
  committed (`public/models/` is gitignored).
- **Live2D Cubism Core** is proprietary. It is fetched locally and never committed.
- The app code and icons are original to this project.
