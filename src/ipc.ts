// Typed wrappers around the Rust core's commands and events.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export interface WidgetSettings {
  maxFps: number;
  modelUrl: string;
  modelScale: number;
  /** Toggleable model props, e.g. { pillow: false }. */
  props: Record<string, boolean>;
}

/** Global cursor position relative to the widget window, in CSS px (may be outside the window). */
export interface CursorPos {
  x: number;
  y: number;
}

export const ipc = {
  settings: () => invoke<WidgetSettings>("get_widget_settings"),
  ready: () => invoke<void>("widget_ready"),
  setGamingMode: (on: boolean) => invoke<void>("set_gaming_mode", { on }),
  resetPosition: () => invoke<void>("reset_position"),
  setProp: (name: string, shown: boolean) => invoke<void>("set_prop", { name, shown }),
  /** Resize the widget to `height` logical px (`null` = default); returns the applied height. */
  resize: (height: number | null) => invoke<number>("resize_widget", { height }),
  quit: () => invoke<void>("quit_app"),
  onCursor: (cb: (pos: CursorPos) => void): Promise<UnlistenFn> =>
    listen<CursorPos>("cursor", (e) => cb(e.payload)),
};
