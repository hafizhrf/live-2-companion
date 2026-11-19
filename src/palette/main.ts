// Ask palette: a Cmd+P / Spotlight-like input bar. Enter sends the question and closes the
// palette; Huohuo answers in her speech bubble. Esc or clicking elsewhere closes it.
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { brain, isBusy, type BrainStatus } from "../brain";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const box = $<HTMLElement>("box");
const input = $<HTMLInputElement>("input");
const look = $<HTMLButtonElement>("look");
const attach = $<HTMLElement>("attach");
const thumb = $<HTMLImageElement>("thumb");
const statusRow = $<HTMLElement>("status");
const statusText = $<HTMLElement>("status-text");
const errorRow = $<HTMLElement>("error");

const win = getCurrentWindow();
const isMac = navigator.userAgent.includes("Mac");
$<HTMLElement>("look-key").textContent = isMac ? "⌘⇧L" : "Ctrl+Shift+L";

let status: BrainStatus | null = null;
let capturing = false;
let closing = false;

/** Fit the (transparent) window to the box so nothing invisible blocks clicks. */
function fitWindow(): void {
  const height = Math.ceil(document.body.getBoundingClientRect().height);
  // The core resizes it and keeps it at its edge (top, or above the taskbar at the bottom).
  void invoke("palette_fit", { height });
}
new ResizeObserver(fitWindow).observe(document.body);

async function close(): Promise<void> {
  if (closing) return;
  closing = true;
  box.classList.add("leaving");
  await new Promise((r) => setTimeout(r, 120));
  await brain.closePalette();
}

/** The palette is reused (hidden, not destroyed): reset it every time it is shown again. */
async function reset(): Promise<void> {
  closing = false;
  box.classList.remove("leaving");
  box.style.animation = "none";
  void box.offsetWidth; // restart the enter animation
  box.style.animation = "";
  input.value = "";
  showError(null);
  const snapshot = await brain.snapshot();
  applyStatus(snapshot.status);
  showAttachment(snapshot.attachment);
  fitWindow();
  input.focus();
}

function showError(text: string | null): void {
  errorRow.hidden = !text;
  errorRow.textContent = text ?? "";
}

function showAttachment(thumbB64: string | null): void {
  attach.hidden = !thumbB64;
  look.classList.toggle("on", !!thumbB64);
  if (thumbB64) thumb.src = `data:image/jpeg;base64,${thumbB64}`;
}

function applyStatus(next: BrainStatus): void {
  status = next;
  const busy = isBusy(next);
  statusRow.hidden = !busy;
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
  if (!attach.hidden) {
    await brain.clearAttachment();
    return;
  }
  capturing = true; // the palette is hidden during the capture; don't treat that as "blur → close"
  try {
    showAttachment(await brain.attachScreen());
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

async function boot(): Promise<void> {
  await brain.on.status(applyStatus);
  await brain.on.attachment(({ thumb: t }) => showAttachment(t));
  await brain.on.notice(({ text }) => showError(text));
  const snapshot = await brain.snapshot();
  applyStatus(snapshot.status);
  showAttachment(snapshot.attachment);
  fitWindow();

  // Like Spotlight: clicking anywhere else dismisses the palette.
  await win.onFocusChanged(({ payload: focused }) => {
    if (focused) input.focus();
    else if (!capturing) void close();
  });
  await listen("palette:show", () => void reset());
  input.focus();
}

void boot();
