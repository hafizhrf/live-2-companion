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
/** Gap kept between the bubble and the edge of the screen/window (CSS px). */
const EDGE_MARGIN = 10;

export interface Anchor {
  x: number;
  y: number;
}

/** The screen's usable area (work area) horizontally, in window CSS px. */
export interface ScreenSpan {
  left: number;
  width: number;
}

/** A line to show; `voicedMs` = length of its audio (the words are revealed along with it). */
interface Line {
  text: string;
  voicedMs?: number;
}

export class Bubble {
  private queue: Line[] = [];
  /** The line on screen is voiced: the next voiced line replaces it as soon as it is revealed. */
  private currentVoiced = false;
  private timers: number[] = [];
  /** Moves on to the next line (or hides); kept apart so re-scheduling never stops a reveal. */
  private advanceTimer: number | undefined;
  /** When the current line's last word appears (performance.now() ms). */
  private revealEnd = 0;
  private showing = false;
  private moreWanted = false;
  private anchor: Anchor | null = null;
  /** Where the screen is relative to the window (from the core, see `setScreen`). */
  private screen: ScreenSpan | null = null;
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

    // Keep the bubble on the visible part of the display: the window may hang off the left or
    // right edge of the screen when she is dragged against it.
    const span = this.screen ?? domScreenSpan();
    const visLeft = Math.max(0, span.left) + EDGE_MARGIN;
    const visRight = Math.min(window.innerWidth, span.left + span.width) - EDGE_MARGIN;
    const w = Math.max(Math.min(340 * ui, visRight - visLeft), 120);
    const left = Math.min(Math.max(anchor.x - w / 2, visLeft), visRight - w);

    // The tail points at her head but stays on the straight part of the bottom edge, clear of
    // the rounded corners (radius 1.2em of a 13.5px font, plus half the tail's width).
    const inset = (13.5 * 1.2 + 13.5 * 0.52 + 4) * ui;
    const tailX = Math.min(Math.max(anchor.x - left, inset), w - inset);

    const css = document.documentElement.style;
    css.setProperty("--ui", ui.toFixed(3));
    css.setProperty("--anchor-bottom", `${Math.max(window.innerHeight - anchor.y + 6, 0)}px`);
    this.visible = { left: visLeft, right: visRight, x: anchor.x };
    css.setProperty("--pill-max", `${Math.max(visRight - visLeft, 80)}px`);
    this.positionPill();
    css.setProperty("--bubble-left", `${left}px`);
    css.setProperty("--bubble-w", `${w}px`);
    css.setProperty("--tail-x", `${tailX}px`);
    css.setProperty("--bubble-max-h", `${Math.max(anchor.y - 30, 80)}px`);
  }

  /**
   * Where the screen's work area is relative to the window (window CSS px), from the window's
   * real position and monitor. Re-places the bubble if it moved.
   */
  setScreen(span: ScreenSpan): void {
    const same = this.screen && this.screen.left === span.left && this.screen.width === span.width;
    this.screen = span;
    if (!same && this.anchor) this.place(this.anchor);
  }

  /** Queue a spoken line. With `voicedMs` the reveal follows the audio of that length. */
  say(line: Say, voicedMs?: number): void {
    const en = line.en.trim();
    if (!en) return;
    // She may have been dragged to another monitor since the last line.
    if (!this.showing && this.anchor) this.place(this.anchor);
    this.queue.push({ text: en, voicedMs });
    if (!this.showing) this.next();
    // The voice paces the lines: its next line replaces the previous one as soon as the previous
    // audio has ended (which is when the voice hands it over), without a reading pause.
    else if (voicedMs !== undefined && this.currentVoiced && this.queue.length === 1) this.next();
  }

  /**
   * The finished answer has more to read. Shows "Details ›" on the last line, or `fallback`
   * when nothing was spoken at all.
   */
  offerDetails(fallback?: string): void {
    this.moreWanted = true;
    if (fallback && !this.showing && this.queue.length === 0) this.queue.push({ text: fallback });
    if (!this.showing) this.next();
    else if (this.queue.length === 0) {
      // The answer finished while the last line is still appearing: let it finish first.
      this.later(() => this.markMore(), Math.max(0, this.revealEnd - performance.now()));
    }
  }

  status(status: BrainStatus): void {
    const busy = !status.quiet && (status.state === "thinking" || status.state === "tool");
    this.brainLabel = busy ? (status.state === "tool" && status.label ? status.label : "Thinking") : null;
    this.updatePill();
  }

  /** The voice for the next line is not ready yet: keep showing that she is busy. */
  voiceLoading(on: boolean): void {
    this.voiceBusy = on;
    this.updatePill();
  }

  private brainLabel: string | null = null;
  private voiceBusy = false;

  /** Visible horizontal range of the screen in window px, and the head's x (set by place()). */
  private visible = { left: 0, right: window.innerWidth, x: window.innerWidth / 2 };

  /** Center the pill over her head, but keep all of it on the visible part of the screen. */
  private positionPill(): void {
    const { left, right, x } = this.visible;
    const w = this.pill.offsetWidth;
    const pillLeft = Math.min(Math.max(x - w / 2, left), Math.max(right - w, left));
    document.documentElement.style.setProperty("--pill-left", `${pillLeft}px`);
  }

  private updatePill(): void {
    const label = this.brainLabel ?? (this.voiceBusy ? "Thinking" : null);
    if (label) {
      this.pillText.textContent = label;
      this.positionPill();
    }
    this.pill.classList.toggle("show", label !== null);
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

  private present({ text: line, voicedMs }: Line): void {
    const wasShowing = this.showing;
    this.currentVoiced = voicedMs !== undefined;
    const from = wasShowing ? this.clip.offsetHeight : 0;

    // Build the words (invisible) so the final height is known before revealing them.
    this.text.classList.remove("swap");
    this.bubble.classList.remove("has-more");
    this.text.replaceChildren();
    const words: HTMLElement[] = [];
    // *Roleplay actions* read as narration: italic, softer, without the asterisks.
    line.split(/(\*[^*]+\*)/).forEach((segment) => {
      const act = /^\*[^*]+\*$/.test(segment);
      const text = act ? segment.slice(1, -1) : segment;
      text.split(/(\s+)/).forEach((part) => {
        if (!part) return;
        if (/^\s+$/.test(part)) {
          this.text.append(part);
          return;
        }
        const span = document.createElement("span");
        span.className = act ? "w act" : "w";
        span.textContent = part;
        words.push(span);
        this.text.append(span);
      });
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

    // Reveal word by word: at a speaking pace, or spread over the voice line while it plays.
    const start = wasShowing ? 60 : 160;
    const cost = (w: HTMLElement) => WORD_GAP_MS + w.textContent!.length * WORD_MS;
    const natural = words.reduce((sum, w) => sum + cost(w), 0);
    const pace = voicedMs !== undefined && natural > 0 ? (voicedMs * 0.85) / natural : 1;
    let t = start;
    words.forEach((word) => {
      this.later(() => word.classList.add("on"), t);
      t += cost(word) * pace;
    });

    this.revealEnd = performance.now() + t;
    const isLast = this.queue.length === 0;
    if (isLast && this.moreWanted) this.later(() => this.markMore(), t);
    const readHold = Math.min(HOLD_MAX_MS, Math.max(HOLD_MIN_MS, line.length * HOLD_PER_CHAR_MS));
    this.advanceIn(Math.max(t + readHold, (voicedMs ?? 0) + HOLD_MIN_MS));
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

/**
 * Fallback until the core has reported the real position: the DOM's idea of it. Accurate in
 * WebView2, but WKWebView (macOS) does not report the window's screen position.
 */
function domScreenSpan(): ScreenSpan {
  const scr = window.screen as Screen & { availLeft?: number };
  return { left: (scr.availLeft ?? 0) - window.screenX, width: scr.availWidth };
}
