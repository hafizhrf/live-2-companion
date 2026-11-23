// Ask palette: a Cmd+P / Spotlight-like input bar. Enter sends the question and closes the
// palette; Huohuo answers in her speech bubble. Esc or clicking elsewhere closes it.
//
// Appearing: the page draws itself first (box invisible), then asks the core to show the window
// (`palette_ready`; on Windows it is built hidden), and only then plays the entrance, so the
// animation is always seen. Rows (status, attachment, error, the player strip) slide open and
// closed; the window grows before a row opens and shrinks after it has closed.
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { attachImage, imageFrom } from "../attach";
import { brain, isBusy, type AttachmentKind, type BrainStatus } from "../brain";
import { NowPlaying } from "./nowplaying";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const box = $<HTMLElement>("box");
const input = $<HTMLInputElement>("input");
const look = $<HTMLButtonElement>("look");
const attach = $<HTMLElement>("attach");
const thumb = $<HTMLImageElement>("thumb");
const attachLabel = $<HTMLElement>("attach-label");
const statusRow = $<HTMLElement>("status");
const statusText = $<HTMLElement>("status-text");
const errorRow = $<HTMLElement>("error");

const win = getCurrentWindow();
const isMac = navigator.userAgent.includes("Mac");
$<HTMLElement>("look-key").textContent = isMac ? "⌘⇧L" : "Ctrl+Shift+L";
$<HTMLElement>("paste-key").textContent = isMac ? "⌘V" : "Ctrl+V";

let status: BrainStatus | null = null;
let capturing = false;
let closing = false;
/** On screen with its entrance played (rows animate only then; blur closes it only then). */
let revealed = false;

const LEAVE_MS = 160;
const ROW_OPEN_MS = 230;
const ROW_CLOSE_MS = 180;

/** Rows sliding open / closed right now (the window is fitted once they are done). */
const rowAnimations = new Map<HTMLElement, Animation>();

/** Fit the (transparent) window to the box so nothing invisible blocks clicks. */
function fitWindow(): void {
  const pad = getComputedStyle(document.body);
  const height = Math.ceil(box.offsetHeight + parseFloat(pad.paddingTop) + parseFloat(pad.paddingBottom));
  // The core resizes it and keeps it at its edge (top, or above the taskbar at the bottom).
  void invoke("palette_fit", { height });
}
new ResizeObserver(() => {
  if (rowAnimations.size === 0) fitWindow();
}).observe(box);

/**
 * Show or hide an optional row. Before the palette is on screen it just switches; afterwards
 * it slides open (the window grows first) or closed (the window shrinks afterwards).
 */
function setRow(el: HTMLElement, shown: boolean): void {
  const visible = !el.hidden && el.dataset.leaving !== "1";
  if (shown === visible) return;
  rowAnimations.get(el)?.cancel();
  rowAnimations.delete(el);
  delete el.dataset.leaving;
  el.style.overflow = "";
  if (!revealed) {
    el.hidden = !shown;
    fitWindow();
    return;
  }
  el.hidden = false;
  const cs = getComputedStyle(el);
  const open: Keyframe = {
    height: `${el.offsetHeight}px`,
    paddingTop: cs.paddingTop,
    paddingBottom: cs.paddingBottom,
    borderTopWidth: cs.borderTopWidth,
    opacity: 1,
  };
  const closed: Keyframe = { height: "0px", paddingTop: "0px", paddingBottom: "0px", borderTopWidth: "0px", opacity: 0 };
  el.style.overflow = "hidden";
  if (shown) fitWindow(); // its full height is laid out now: grow the window first
  else el.dataset.leaving = "1";
  const animation = shown
    ? el.animate([closed, open], { duration: ROW_OPEN_MS, easing: "cubic-bezier(0.2, 0.8, 0.2, 1)" })
    : el.animate([open, closed], { duration: ROW_CLOSE_MS, easing: "cubic-bezier(0.4, 0, 0.6, 1)", fill: "forwards" });
  rowAnimations.set(el, animation);
  const done = () => {
    if (rowAnimations.get(el) !== animation) return; // replaced by a newer change
    rowAnimations.delete(el);
    el.style.overflow = "";
    if (!shown) {
      el.hidden = true;
      delete el.dataset.leaving;
      animation.cancel();
    }
    fitWindow();
  };
  animation.onfinish = done;
}

const player = new NowPlaying(setRow);

/** Ask the core to show the window, then play the entrance on its first visible frame. */
async function reveal(): Promise<void> {
  fitWindow();
  try {
    await invoke("palette_ready");
  } catch {
    // older core: it shows the window itself
  }
  requestAnimationFrame(() => {
    box.classList.remove("pre", "enter");
    void box.offsetWidth; // restart the entrance
    box.classList.add("enter");
    revealed = true;
    input.focus();
  });
}

async function close(): Promise<void> {
  if (closing) return;
  closing = true;
  revealed = false;
  player.stop();
  box.classList.remove("enter");
  box.classList.add("leaving");
  await new Promise((r) => setTimeout(r, LEAVE_MS));
  await brain.closePalette();
}

/** The palette is reused (hidden, not destroyed): reset it every time it is shown again. */
async function reset(): Promise<void> {
  closing = false;
  revealed = false;
  box.classList.remove("leaving", "enter");
  box.classList.add("pre");
  input.value = "";
  showError(null);
  const snapshot = await brain.snapshot();
  applyStatus(snapshot.status);
  showAttachment(snapshot.attachment, snapshot.attachmentKind);
  void player.start(); // the last song shows at once; the new answer slides in
  await reveal();
}

function showError(text: string | null): void {
  if (text) errorRow.textContent = text;
  setRow(errorRow, !!text);
}

function showAttachment(thumbB64: string | null, kind?: AttachmentKind | null): void {
  const isImage = !!thumbB64 && kind === "image";
  setRow(attach, !!thumbB64);
  look.classList.toggle("on", !!thumbB64 && !isImage);
  attachLabel.textContent = isImage ? "Image attached" : "Screenshot attached";
  if (thumbB64) thumb.src = `data:image/jpeg;base64,${thumbB64}`;
}

// Paste an image (text pastes into the box as usual); the core's event shows it.
document.addEventListener("paste", (e) => {
  const image = imageFrom(e.clipboardData);
  if (!image) return;
  e.preventDefault();
  showError(null);
  attachImage(image).catch((err) => showError(err instanceof Error ? err.message : String(err)));
});

function applyStatus(next: BrainStatus): void {
  status = next;
  const busy = isBusy(next);
  setRow(statusRow, busy);
  if (busy) statusText.textContent = next.state === "tool" && next.label ? `${next.label}…` : "Huohuo is thinking…";
  document.querySelectorAll<HTMLButtonElement>("#mode button").forEach((b) =>
    b.classList.toggle("on", b.dataset.mode === next.mode),
  );
}

async function submit(): Promise<void> {
  if (!input.value.trim() && attach.hidden) return;
  if (status && isBusy(status)) {
    showError("Huohuo is still answering. Stop her first, or wait a moment.");
    return;
  }
  try {
    await brain.send(input.value);
    await close();
  } catch (err) {
    showError(String(err));
  }
}

input.addEventListener("keydown", (e) => {
  if (e.key === "Enter" && !e.isComposing) {
    e.preventDefault();
    void submit();
  }
});
input.addEventListener("input", () => showError(null));
window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") void close();
});

look.addEventListener("click", async () => {
  if (!attach.hidden && look.classList.contains("on")) {
    await brain.clearAttachment(); // the screenshot chip toggles; over an image it replaces it
    return;
  }
  capturing = true; // the palette is hidden during the capture; don't treat that as "blur → close"
  try {
    showAttachment(await brain.attachScreen(), "screenshot");
    showError(null);
  } catch (err) {
    showError(String(err));
  } finally {
    window.setTimeout(() => (capturing = false), 400);
    input.focus();
  }
});
$<HTMLButtonElement>("unattach").addEventListener("click", () => void brain.clearAttachment());
$<HTMLButtonElement>("stop").addEventListener("click", () => void brain.stop());
$<HTMLButtonElement>("history").addEventListener("click", async () => {
  await brain.openDetail();
  await close();
});
document.querySelectorAll<HTMLButtonElement>("#mode button").forEach((button) =>
  button.addEventListener("click", () => {
    void brain.setMode(button.dataset.mode as "fast" | "deep" | "auto");
    input.focus();
  }),
);

/** Top of the screen, or above the taskbar (palette.position): it enters from that side. */
function applyPosition(position: string | undefined): void {
  document.documentElement.dataset.pos = position === "bottom" ? "bottom" : "top";
}

async function boot(): Promise<void> {
  await brain.on.status(applyStatus);
  await brain.on.attachment(({ thumb: t, kind }) => showAttachment(t, kind));
  await brain.on.notice(({ text }) => showError(text));
  type View = { config: { palette: { position: string } } };
  await listen<View>("settings:changed", (e) => applyPosition(e.payload.config.palette.position));
  const [snapshot, view] = await Promise.all([brain.snapshot(), invoke<View>("settings_get").catch(() => null)]);
  applyPosition(view?.config.palette.position);
  applyStatus(snapshot.status);
  showAttachment(snapshot.attachment, snapshot.attachmentKind);

  // Like Spotlight: clicking anywhere else dismisses the palette (not while it is still
  // hidden, on its way to the screen).
  await win.onFocusChanged(({ payload: focused }) => {
    if (focused) input.focus();
    else if (revealed && !capturing) void close();
  });
  await listen("palette:show", () => void reset());
  void player.start();
  await reveal();
}

void boot();
