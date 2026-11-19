// Widget resizing: Ctrl+scroll over the character, or the "Size" context submenu.
// The core keeps her feet anchored and saves the size to the config.
import { ipc } from "../ipc";

/** Each step scales the window by this factor. */
const STEP = 1.1;

let target: number | null = null;
let busy = false;

/** Resize by `steps` (positive = bigger). Rapid wheel ticks coalesce into one IPC call. */
export function resizeBy(steps: number): void {
  target = Math.round((target ?? window.innerHeight) * STEP ** steps);
  void flush();
}

export function resetSize(): void {
  target = null;
  void ipc.resize(null);
}

async function flush(): Promise<void> {
  if (busy || target === null) return;
  busy = true;
  const height = target;
  let applied = height;
  try {
    applied = await ipc.resize(height);
  } finally {
    busy = false;
  }
  if (target === height) target = applied; // clamped by the core: don't grow past the limit
  else void flush(); // more wheel ticks arrived meanwhile
}

export function attachWheelResize(el: HTMLElement): void {
  el.addEventListener(
    "wheel",
    (e) => {
      if (!e.ctrlKey) return;
      e.preventDefault(); // no page zoom
      resizeBy(e.deltaY < 0 ? 1 : -1);
    },
    { passive: false },
  );
}
