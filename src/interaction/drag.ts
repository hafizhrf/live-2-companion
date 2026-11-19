// Pointer gestures on the character:
// - body: moving > 4 px with the left button starts a native window drag; releasing without
//   moving is a click.
// - head: rubbing back and forth with the button held is a head pat (she does not move);
//   releasing without moving is still a click.
import { getCurrentWindow } from "@tauri-apps/api/window";

const DRAG_THRESHOLD_PX = 4;

export interface Gestures {
  onClick: (x: number, y: number) => void;
  /** Is this point on her head (pat zone)? */
  isHead: (x: number, y: number) => boolean;
  /** Head pat: every move while rubbing, then the end of the pat. */
  onPatMove: (x: number, y: number) => void;
  onPatEnd: () => void;
}

export function attachDragAndClick(el: HTMLElement, g: Gestures): void {
  let down: { x: number; y: number; head: boolean } | null = null;
  let patting = false;

  const endPat = (e?: PointerEvent) => {
    if (e && el.hasPointerCapture(e.pointerId)) el.releasePointerCapture(e.pointerId);
    if (patting) g.onPatEnd();
    patting = false;
  };

  el.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) {
      down = null;
      return;
    }
    const head = g.isHead(e.clientX, e.clientY);
    down = { x: e.clientX, y: e.clientY, head };
    // Keep receiving moves while rubbing, even over transparent pixels.
    if (head) el.setPointerCapture(e.pointerId);
  });

  el.addEventListener("pointermove", (e) => {
    if (!down || (e.buttons & 1) === 0) return;
    const moved = Math.hypot(e.clientX - down.x, e.clientY - down.y) > DRAG_THRESHOLD_PX;
    if (down.head) {
      if (moved) patting = true;
      if (patting) g.onPatMove(e.clientX, e.clientY);
    } else if (moved) {
      down = null;
      void getCurrentWindow().startDragging();
    }
  });

  el.addEventListener("pointerup", (e) => {
    if (down && e.button === 0 && !patting) g.onClick(e.clientX, e.clientY);
    endPat(e);
    down = null;
  });

  el.addEventListener("pointercancel", (e) => {
    endPat(e);
    down = null;
  });

  window.addEventListener("blur", () => {
    endPat();
    down = null;
  });
}
