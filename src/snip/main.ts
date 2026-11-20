// Snip overlay: shows the frozen screenshot of this monitor; drag a rectangle to attach that
// area to the next question (the ask palette opens for context). Esc / right-click cancels.
// Huohuo is not in the frame (excluded from the capture) and stays live above this overlay.
import { invoke } from "@tauri-apps/api/core";

const frame = document.getElementById("frame") as HTMLImageElement;
const sel = document.getElementById("sel") as HTMLElement;
const size = document.getElementById("size") as HTMLElement;

/** Smaller than this (CSS px) is treated as a stray click, not a selection. */
const MIN_SIZE = 8;

let start: { x: number; y: number } | null = null;
let done = false;

const cancel = () => {
  if (done) return;
  done = true;
  void invoke("snip_cancel");
};

function rect(e: MouseEvent) {
  const x = Math.min(start!.x, e.clientX);
  const y = Math.min(start!.y, e.clientY);
  return { x, y, w: Math.abs(e.clientX - start!.x), h: Math.abs(e.clientY - start!.y) };
}

window.addEventListener("mousedown", (e) => {
  if (e.button === 2) return cancel();
  if (e.button !== 0) return;
  start = { x: e.clientX, y: e.clientY };
  document.body.classList.add("selecting");
});

window.addEventListener("mousemove", (e) => {
  if (!start) return;
  const r = rect(e);
  Object.assign(sel.style, { left: `${r.x}px`, top: `${r.y}px`, width: `${r.w}px`, height: `${r.h}px` });
  sel.hidden = false;
  // Real pixels of the frame, not CSS px.
  const scale = frame.naturalWidth / window.innerWidth;
  size.textContent = `${Math.round(r.w * scale)} × ${Math.round(r.h * scale)}`;
  size.style.top = r.y < 30 ? "4px" : "-26px";
});

window.addEventListener("mouseup", (e) => {
  if (!start || e.button !== 0 || done) return;
  const r = rect(e);
  start = null;
  if (r.w < MIN_SIZE || r.h < MIN_SIZE) {
    sel.hidden = true;
    document.body.classList.remove("selecting");
    return;
  }
  done = true;
  const { innerWidth: W, innerHeight: H } = window;
  void invoke("snip_finish", { x: r.x / W, y: r.y / H, w: r.w / W, h: r.h / H }).catch(cancel);
});

window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") cancel();
});
window.addEventListener("contextmenu", (e) => e.preventDefault());
// No cancel on blur: touching Huohuo (who stays usable above the overlay) moves the focus to
// her. Esc works anyway: the core registers it globally while the overlay is open.

// Translate mode (translate hotkey): same selection, different hint.
if (location.search.includes("translate")) {
  (document.getElementById("hint") as HTMLElement).innerHTML = "Drag over the text to translate · <kbd>Esc</kbd> to cancel";
}

async function boot(): Promise<void> {
  const bytes = await invoke<ArrayBuffer>("snip_image");
  frame.src = URL.createObjectURL(new Blob([bytes], { type: "image/jpeg" }));
  await frame.decode();
  await invoke("snip_ready");
}

boot().catch(cancel);
