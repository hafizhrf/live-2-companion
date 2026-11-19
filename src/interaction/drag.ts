// Click vs. drag on the character: moving > 4 px with the left button starts a native window
// drag; releasing without moving is a click.
import { getCurrentWindow } from "@tauri-apps/api/window";

const DRAG_THRESHOLD_PX = 4;

export function attachDragAndClick(
  el: HTMLElement,
  onClick: (x: number, y: number) => void,
): void {
  let down: { x: number; y: number } | null = null;

  el.addEventListener("pointerdown", (e) => {
    down = e.button === 0 ? { x: e.clientX, y: e.clientY } : null;
  });

  el.addEventListener("pointermove", (e) => {
    if (!down || (e.buttons & 1) === 0) return;
    if (Math.hypot(e.clientX - down.x, e.clientY - down.y) > DRAG_THRESHOLD_PX) {
      down = null;
      void getCurrentWindow().startDragging();
    }
  });

  el.addEventListener("pointerup", (e) => {
    if (down && e.button === 0) onClick(e.clientX, e.clientY);
    down = null;
  });

  window.addEventListener("blur", () => (down = null));
}
