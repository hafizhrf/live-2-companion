// Speech bubble above Huohuo's head + a small status pill.
//
// - Anchored to the top of her head (from Stage.headTop) and grows upwards; the tail points at her.
// - Fluid motion: springy pop-in from the tail, words fade in one by one at a speaking pace, the
//   bubble's height glides between lines, and the status pill floats above the bubble.
// - When an answer has more (markdown detail, an error, denied tools) the bubble offers
//   "Details ›" and becomes clickable (the widget's hit-test then lets clicks through to it).
// Phase 2 will drive the line timing from the TTS audio instead of reading-speed estimates.
import type { BrainStatus, Say } from "./brain";

const WORD_MS = 30; // per character of a word while revealing
const WORD_GAP_MS = 45;
const HOLD_MIN_MS = 2200;
const HOLD_MAX_MS = 8000;
const HOLD_PER_CHAR_MS = 38;
const MORE_HOLD_MS = 12000;
const SWAP_MS = 140;
const HEIGHT_MS = 380;

export interface Anchor {
  x: number;
  y: number;
}

export class Bubble {
  private queue: string[] = [];
  private timers: number[] = [];
  /** Moves on to the next line (or hides); kept apart so re-scheduling never stops a reveal. */
  private advanceTimer: number | undefined;
  /** When the current line's last word appears (performance.now() ms). */
  private revealEnd = 0;
  private showing = false;
  private moreWanted = false;
  private anchor: Anchor | null = null;
  /** Called when the bubble appears (true) or goes away (false). */
  onShowChange: (shown: boolean) => void = () => {};
  private readonly clip: HTMLElement;
  private readonly text: HTMLElement;

  constructor(
    private readonly bubble: HTMLElement,
    private readonly pill: HTMLElement,
    private readonly pillText: HTMLElement,
    onDetails: () => void,
  ) {
    this.clip = bubble.querySelector(".clip") as HTMLElement;
    this.text = bubble.querySelector(".text") as HTMLElement;
    bubble.addEventListener("click", () => {
      if (!bubble.classList.contains("has-more")) return;
      onDetails();
      this.hide();
    });
    new ResizeObserver(() => this.liftPill()).observe(bubble);
  }

  /** Position everything relative to the top of her head (window CSS px). */
  place(anchor: Anchor): void {
    this.anchor = anchor;
    // Follow the resolution of the display she is on (1080 px tall = 1), not her own size.
    const ui = Math.min(Math.max(window.screen.height / 1080, 0.85), 2);
    const w = Math.min(340 * ui, window.innerWidth - 24);
    const left = Math.min(Math.max(anchor.x - w / 2, 12), window.innerWidth - 12 - w);
    const css = document.documentElement.style;
    css.setProperty("--ui", ui.toFixed(3));
    css.setProperty("--anchor-bottom", `${Math.max(window.innerHeight - anchor.y + 6, 0)}px`);
    css.setProperty("--anchor-x", `${anchor.x}px`);
    css.setProperty("--bubble-left", `${left}px`);
    css.setProperty("--bubble-w", `${w}px`);
    css.setProperty("--tail-x", `${anchor.x - left}px`);
    css.setProperty("--bubble-max-h", `${Math.max(anchor.y - 30, 80)}px`);
  }

  /** Queue a spoken line. */
  say(line: Say): void {
    const en = line.en.trim();
    if (!en) return;
    // She may have been dragged to another monitor since the last line.
    if (!this.showing && this.anchor) this.place(this.anchor);
    this.queue.push(en);
    if (!this.showing) this.next();
  }

  /**
   * The finished answer has more to read. Shows "Details ›" on the last line, or `fallback`
   * when nothing was spoken at all.
   */
  offerDetails(fallback?: string): void {
    this.moreWanted = true;
    if (fallback && !this.showing && this.queue.length === 0) this.queue.push(fallback);
    if (!this.showing) this.next();
    else if (this.queue.length === 0) {
      // The answer finished while the last line is still appearing: let it finish first.
      this.later(() => this.markMore(), Math.max(0, this.revealEnd - performance.now()));
    }
  }

  status(status: BrainStatus): void {
    const busy = status.state === "thinking" || status.state === "tool";
    if (busy) this.pillText.textContent = status.state === "tool" && status.label ? status.label : "Thinking";
    this.pill.classList.toggle("show", busy);
  }

  clear(): void {
    this.queue = [];
    this.moreWanted = false;
    this.hide();
  }

  // ---------------------------------------------------------------- internals

  private later(fn: () => void, ms: number): void {
    this.timers.push(window.setTimeout(fn, ms));
  }

  private cancelTimers(): void {
    this.timers.forEach((t) => window.clearTimeout(t));
    this.timers = [];
    window.clearTimeout(this.advanceTimer);
  }

  private advanceIn(ms: number): void {
    window.clearTimeout(this.advanceTimer);
    this.advanceTimer = window.setTimeout(() => this.next(), ms);
  }

  private next(): void {
    this.cancelTimers();
    const line = this.queue.shift();
    if (line === undefined) {
      this.hide();
      return;
    }
    if (this.showing) {
      // Fade the old words out, then glide to the new line.
      this.text.classList.add("swap");
      this.later(() => this.present(line), SWAP_MS);
    } else {
      this.present(line);
    }
  }

  private present(line: string): void {
    const wasShowing = this.showing;
    const from = wasShowing ? this.clip.offsetHeight : 0;

    // Build the words (invisible) so the final height is known before revealing them.
    this.text.classList.remove("swap");
    this.bubble.classList.remove("has-more");
    this.text.replaceChildren();
    const words: HTMLElement[] = [];
    line.split(/(\s+)/).forEach((part) => {
      if (!part) return;
      if (/^\s+$/.test(part)) {
        this.text.append(part);
        return;
      }
      const span = document.createElement("span");
      span.className = "w";
      span.textContent = part;
      words.push(span);
      this.text.append(span);
    });

    this.clip.style.height = "auto";
    const to = this.clip.offsetHeight;
    if (wasShowing && from !== to) {
      this.clip.style.height = `${from}px`;
      void this.clip.offsetHeight;
      this.clip.style.height = `${to}px`;
      this.later(() => (this.clip.style.height = "auto"), HEIGHT_MS);
    }

    if (!wasShowing) {
      this.showing = true;
      this.bubble.classList.add("show");
      this.onShowChange(true);
    }

    // Reveal word by word at a speaking pace.
    let t = wasShowing ? 60 : 160;
    words.forEach((word) => {
      this.later(() => word.classList.add("on"), t);
      t += WORD_GAP_MS + word.textContent!.length * WORD_MS;
    });

    this.revealEnd = performance.now() + t;
    const isLast = this.queue.length === 0;
    if (isLast && this.moreWanted) this.later(() => this.markMore(), t);
    this.advanceIn(t + Math.min(HOLD_MAX_MS, Math.max(HOLD_MIN_MS, line.length * HOLD_PER_CHAR_MS)));
    this.liftPill();
  }

  /** Show "Details ›" and keep the bubble up a while longer (without stopping the reveal). */
  private markMore(): void {
    if (!this.showing || this.queue.length > 0) return; // more lines came: the last one gets it
    this.bubble.classList.add("has-more");
    this.moreWanted = false;
    this.advanceIn(MORE_HOLD_MS);
  }

  private hide(): void {
    this.cancelTimers();
    if (this.showing) this.onShowChange(false);
    this.showing = false;
    this.bubble.classList.remove("show", "has-more");
    this.liftPill();
  }

  /** Float the status pill above the bubble while it is visible. */
  private liftPill(): void {
    const lift = this.showing ? this.bubble.offsetHeight + 12 : 0;
    this.pill.style.setProperty("--lift", `${lift}px`);
  }

  /** True when (x, y) is on a clickable bubble — used by the widget's click-through hit-test. */
  hits(x: number, y: number): boolean {
    if (!this.bubble.classList.contains("has-more")) return false;
    const r = this.bubble.getBoundingClientRect();
    return x >= r.left && x <= r.right && y >= r.top && y <= r.bottom + 8;
  }
}
