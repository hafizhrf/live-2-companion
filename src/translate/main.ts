// Translation overlay: shows "reading…" while the area is translated, then one bubble per text
// block (positions are fractions of this window, which covers exactly the translated area).
// The window is click-through; Esc / the content changing closes it (translate.rs).
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

interface Block {
  x: number;
  y: number;
  w: number;
  h: number;
  original: string;
  translation: string;
  vertical: boolean;
}

interface View {
  status: "loading" | "ready" | "error" | "";
  message: string | null;
  blocks: Block[];
  /** The translated area inside this window, physical px: [left, top, width, height]. */
  area: [number, number, number, number] | null;
}

const statusEl = document.getElementById("status") as HTMLElement;
const blocksEl = document.getElementById("blocks") as HTMLElement;
const MIN_FONT = 8;
let closeTimer: number | undefined;

/** The largest font size (px) at which the text fits the box. */
function fit(el: HTMLElement, max: number): void {
  let lo = MIN_FONT;
  let hi = Math.max(max, MIN_FONT);
  for (let i = 0; i < 8; i++) {
    const mid = (lo + hi) / 2;
    el.style.fontSize = `${mid}px`;
    const fits = el.scrollHeight <= el.clientHeight + 1 && el.scrollWidth <= el.clientWidth + 1;
    if (fits) lo = mid;
    else hi = mid;
  }
  el.style.fontSize = `${lo}px`;
}

function render(view: View): void {
  window.clearTimeout(closeTimer);
  document.body.classList.toggle("loading", view.status === "loading");
  statusEl.hidden = view.status === "ready" || view.status === "";
  statusEl.classList.toggle("error", view.status === "error");
  statusEl.textContent = view.status === "loading" ? "Huohuo is reading…" : (view.message ?? "");
  blocksEl.replaceChildren();
  if (view.status === "error") {
    closeTimer = window.setTimeout(() => void invoke("translate_close"), 3500);
    return;
  }
  // Blocks are placed in the translated area as the core measured it (CSS px), which may not be
  // exactly this window (the OS can nudge or trim a window).
  const dpr = window.devicePixelRatio || 1;
  const [ax, ay, aw, ah] = view.area ? view.area.map((v) => v / dpr) : [0, 0, window.innerWidth, window.innerHeight];
  const W = window.innerWidth;
  view.blocks.forEach((b, i) => {
    let w = b.w * aw;
    const h = b.h * ah;
    let x = ax + b.x * aw;
    // Vertical Japanese makes tall, narrow boxes: widen them so horizontal text fits.
    if (w < h * 0.75) {
      const wider = Math.min(h * 0.75, w * 2.4, W);
      x = Math.min(Math.max(x - (wider - w) / 2, 0), W - wider);
      w = wider;
    }
    const el = document.createElement("div");
    el.className = "block";
    el.textContent = b.translation;
    el.title = b.original;
    el.style.setProperty("--i", String(i));
    Object.assign(el.style, { left: `${x}px`, top: `${ay + b.y * ah}px`, width: `${w}px`, height: `${h}px` });
    blocksEl.append(el);
    fit(el, Math.min(28, h * 0.6));
  });
}

async function boot(): Promise<void> {
  await listen<View>("translate:update", (e) => render(e.payload));
  render(await invoke<View>("translate_state"));
}

void boot();
