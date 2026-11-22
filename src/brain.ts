// Typed bridge to the Rust brain (the local `claude` CLI). Shared by the widget, palette and detail windows.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type BrainMode = "fast" | "deep" | "auto";
export type PermissionProfile = "safe" | "assistant" | "inherit" | "full";

export interface Say {
  en: string;
  jp: string | null;
}

export interface Entry {
  id: number;
  role: "user" | "assistant";
  text: string;
  image: string | null;
  mood: string | null;
  says: Say[];
  detail: string;
  tools: string[];
  denied: string[];
  done: boolean;
  error: string | null;
}

export interface BrainStatus {
  state: "offline" | "idle" | "thinking" | "tool";
  label: string | null;
  mode: BrainMode;
  permissions: PermissionProfile;
  /** A spontaneous remark (idle chatter) is being written: no visible "thinking". */
  quiet: boolean;
  /** Auto mode: the model the last message was routed to. */
  route: "fast" | "deep" | null;
}

/** Claude asks before using a tool the laptop access does not pre-approve. */
export interface Approval {
  id: string;
  tool: string;
  description: string;
  detail: string;
  entryId: number | null;
}

/** A pending attachment: a screenshot (Screen / snip) or an image the user pasted or picked. */
export type AttachmentKind = "screenshot" | "image";

export interface Snapshot {
  entries: Entry[];
  status: BrainStatus;
  attachment: string | null;
  attachmentKind: AttachmentKind | null;
  approvals: Approval[];
}

const on = <T>(event: string) => (cb: (payload: T) => void): Promise<UnlistenFn> =>
  listen<T>(event, (e) => cb(e.payload));

export const brain = {
  snapshot: () => invoke<Snapshot>("brain_snapshot"),
  send: (text: string) => invoke<void>("brain_send", { text }),
  attachScreen: () => invoke<string>("brain_attach_screen"),
  clearAttachment: () => invoke<void>("brain_clear_attachment"),
  /** Attach a pasted/picked image (PNG bytes) to the next question; returns its thumbnail. */
  attachImage: (png: Uint8Array) => invoke<string>("brain_attach_image", png),
  setMode: (mode: BrainMode) => invoke<void>("brain_set_mode", { mode }),
  setPermissions: (permissions: PermissionProfile) => invoke<void>("brain_set_permissions", { permissions }),
  newChat: () => invoke<void>("brain_new_chat"),
  approve: (id: string, allow: boolean) => invoke<void>("brain_approve", { id, allow }),
  stop: () => invoke<void>("brain_stop"),
  togglePalette: () => invoke<void>("toggle_palette"),
  closePalette: () => invoke<void>("close_palette"),
  openDetail: () => invoke<void>("open_detail"),
  closeDetail: () => invoke<void>("close_detail"),
  on: {
    entry: on<Entry>("brain:entry"),
    say: on<Say>("brain:say"),
    mood: on<{ mood: string }>("brain:mood"),
    motion: on<{ motion: string }>("brain:motion"),
    pause: on<{ ms: number }>("brain:pause"),
    game: on<{ name: string; arg: string | null }>("brain:game"),
    status: on<BrainStatus>("brain:status"),
    attachment: on<{ thumb: string | null; kind?: AttachmentKind }>("brain:attachment"),
    reset: on<null>("brain:reset"),
    notice: on<{ text: string }>("brain:notice"),
    approval: on<Approval>("brain:approval"),
    approvalDone: on<{ id: string; allowed: boolean }>("brain:approval-done"),
  },
};

export const isBusy = (s: BrainStatus) => s.state === "thinking" || s.state === "tool";
