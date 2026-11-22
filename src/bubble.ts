// Speech bubble above Huohuo's head + a small status pill.
//
// - Anchored to the top of her head (from Stage.headTop) and grows upwards: one soft white puddle
//   with a slowly rippling edge (cloud.ts), as wide as its text.
// - Fluid motion: springy pop-in from the tail, letters pop in one by one (like the status text), the
//   bubble's height glides between lines, and the status pill floats above the bubble.
// - When an answer has more (markdown detail, an error, denied tools) the bubble offers
//   "Details ›" and becomes clickable (the widget's hit-test then lets clicks through to it).
// Phase 2 will drive the line timing from the TTS audio instead of reading-speed estimates.
import type { BrainStatus, Say } from "./brain";
import { CloudShape } from "./cloud";

/** Letters pop in one by one like the status text (style.css: ch-in): this far apart… */
const LETTER_MS = 28;
/** …but a long line is fully there within this long. */
const REVEAL_MAX_MS = 1600;
const LETTER_IN_MS = 460;
const HOLD_MIN_MS = 2200;
const HOLD_MAX_MS = 8000;
const HOLD_PER_CHAR_MS = 38;
const MORE_HOLD_MS = 8000;
/** After a voiced line's audio ended: time to finish reading it, by its length (ms). */
const LINGER_MIN_MS = 1200;
const LINGER_MAX_MS = 3500;
const LINGER_PER_CHAR_MS = 15;
const SWAP_MS = 140;
const HEIGHT_MS = 380;
/** Gap kept between the bubble and the edge of the screen/window (CSS px). */
const EDGE_MARGIN = 10;
/** Floating status text: longest label (letters are animated, not ellipsized) and its exit timing. */
const PILL_MAX_CHARS = 32;
/** Cloud exit: the words fade first (style.css: .leaving .clip), then the cloud shrinks. */
const CLOUD_TEXT_OUT_MS = 90;
const PILL_OUT_MS = 260; // one letter's exit (style.css: ch-out)
const PILL_OUT_STAGGER_MS = 18; // delay between letters (style.css: --i × 18ms)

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
  /** The line on screen (trimmed subtitle text). */
  private currentText = "";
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
  private readonly cloud = new CloudShape();

  constructor(
    private readonly bubble: HTMLElement,
    private readonly pill: HTMLElement,
    private readonly pillText: HTMLElement,
    onDetails: () => void,
  ) {
    this.clip = bubble.querySelector(".clip") as HTMLElement;
    this.text = bubble.querySelector(".text") as HTMLElement;
    bubble.prepend(this.cloud.svg);
    bubble.addEventListener("click", () => {
      if (!bubble.classList.contains("has-more")) return;
      onDetails();
      this.hide();
    });
    new ResizeObserver(() => {
      // "Details ›", a new line or the height glide: the cloud follows the bubble's real size.
      if (this.showing) {
        this.cloud.resize(bubble.offsetWidth, bubble.offsetHeight);
        bubble.style.setProperty("--cloud-below", `${this.cloud.reach.toFixed(1)}px`);
      }
      this.liftPill();
    }).observe(bubble);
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
    this.ui = ui;

    const css = document.documentElement.style;
    css.setProperty("--ui", ui.toFixed(3));
    css.setProperty("--anchor-bottom", `${Math.max(window.innerHeight - anchor.y + 6, 0)}px`);
    this.visible = { left: visLeft, right: visRight, x: anchor.x };
    css.setProperty("--pill-max", `${Math.max(visRight - visLeft, 80)}px`);
    this.positionPill();
    css.setProperty("--bubble-w", `${w}px`);
    css.setProperty("--bubble-max-h", `${Math.max(anchor.y - 30, 80)}px`);
    this.positionBubble();
  }

  private ui = 1;

  /**
   * Center the bubble over her head using its real width (the cloud is only as wide as its
   * text), keeping all of it on the visible part of the screen. It pops out of her head.
   */
  private positionBubble(): void {
    const { left: visLeft, right: visRight, x } = this.visible;
    const w = this.bubble.offsetWidth;
    const left = Math.min(Math.max(x - w / 2, visLeft), Math.max(visRight - w, visLeft));
    const css = document.documentElement.style;
    css.setProperty("--bubble-left", `${left}px`);
    css.setProperty("--tail-x", `${Math.min(Math.max(x - left, 0), w)}px`);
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
   * The audio of `text` has ended. If it is the last line on screen, the bubble closes after a
   * short linger, instead of the length estimated when the line started (which runs long for
   * long lines, e.g. when the audio came in slowly). "Details ›" keeps its own hold.
   */
  heard(text: string): void {
    if (!this.showing || !this.currentVoiced || this.currentText !== text.trim()) return;
    if (this.queue.length > 0 || this.moreWanted || this.bubble.classList.contains("has-more")) return;
    const linger = Math.min(LINGER_MAX_MS, Math.max(LINGER_MIN_MS, text.length * LINGER_PER_CHAR_MS));
    // The reveal may still be running (a short line): never close before it is all there.
    this.advanceIn(Math.max(linger, this.revealEnd - performance.now() + LINGER_MIN_MS));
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

  /**
   * Voice input (listen.rs): "Listening…" while the key is held, then "Transcribing…".
   * `count` (e.g. "34%") sits after the label and changes in place: only its digits update,
   * the label's letters stay put.
   */
  ear(label: string | null, count: string | null = null): void {
    this.earLabel = label;
    this.earCount = label ? count : null;
    this.updatePill();
  }

  private earLabel: string | null = null;
  private earCount: string | null = null;
  private pillCount: HTMLElement | null = null;

  /** Update the number after the label without touching the letters. */
  private setPillCount(count: string | null): void {
    if (!this.pillCount) return;
    const text = count ? ` ${count}` : "";
    if (this.pillCount.textContent === text) return;
    this.pillCount.textContent = text;
    this.positionPill(); // the width changed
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

  /** The label on screen (null = hidden), and the timer of a running exit. */
  private pillLabel: string | null = null;
  private pillTimer: number | undefined;

  /**
   * Show / swap / hide the floating status text. Letters come in one by one, wave while it is
   * up, and leave one by one; a new label waits until the old letters have left.
   */
  private updatePill(): void {
    let label = this.earLabel ?? this.brainLabel ?? (this.voiceBusy ? "Thinking" : null);
    if (label && label.length > PILL_MAX_CHARS) label = `${label.slice(0, PILL_MAX_CHARS - 1)}…`;
    const count = this.earLabel !== null ? this.earCount : null;
    if (label === this.pillLabel) {
      this.setPillCount(count);
      return;
    }
    const leaving = this.pillLabel !== null;
    const outMs = PILL_OUT_MS + (this.pillLabel?.length ?? 0) * PILL_OUT_STAGGER_MS;
    this.pillLabel = label;
    window.clearTimeout(this.pillTimer);

    if (label === null) {
      this.pill.classList.add("leaving");
      this.pillTimer = window.setTimeout(() => this.pill.classList.remove("show", "leaving"), outMs);
      return;
    }
    const enter = () => {
      this.pill.classList.remove("leaving", "show");
      this.pillText.replaceChildren(
        ...[...label].map((ch, i) => {
          const span = document.createElement("span");
          span.className = "ch";
          span.textContent = ch === " " ? " " : ch; // an inline-block space would collapse
          span.style.setProperty("--i", String(i));
          return span;
        }),
      );
      this.pillCount = document.createElement("span");
      this.pillCount.className = "count";
      this.pillCount.style.setProperty("--i", String(label.length));
      this.pillText.append(this.pillCount);
      // The latest number (it may have changed while the old label was leaving).
      this.setPillCount(this.earLabel !== null ? this.earCount : null);
      this.positionPill();
      void this.pill.offsetWidth; // restart the letters' entrance
      this.pill.classList.add("show");
    };
    if (leaving && this.pill.classList.contains("show")) {
      this.pill.classList.add("leaving");
      this.pillTimer = window.setTimeout(enter, outMs);
    } else {
      enter();
    }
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
    this.currentText = line.trim();
    const from = wasShowing ? this.clip.offsetHeight : 0;

    // Build the letters (invisible) so the final height is known before revealing them. Words
    // stay unbreakable boxes, so lines still wrap between words.
    this.text.classList.remove("swap", "on");
    this.bubble.classList.remove("has-more");
    this.text.replaceChildren();
    const letters: HTMLElement[] = [];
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
        const word = document.createElement("span");
        word.className = act ? "w act" : "w";
        for (const ch of part) {
          const letter = document.createElement("span");
          letter.className = "c";
          letter.textContent = ch;
          letters.push(letter);
          word.append(letter);
        }
        this.text.append(word);
      });
    });

    // While the bubble is up it only ever grows: a shorter next line keeps the size (centred in
    // it), so switching lines never makes the cloud shrink and swell again.
    this.bubble.style.minWidth = "";
    const naturalW = this.bubble.offsetWidth;
    const width = wasShowing ? Math.max(naturalW, this.lockedWidth) : naturalW;
    this.lockedWidth = width;
    this.bubble.style.minWidth = `${width}px`;
    this.positionBubble();
    this.clip.style.height = "auto";
    const naturalH = this.clip.offsetHeight;
    const to = wasShowing ? Math.max(naturalH, from) : naturalH;
    // The cloud follows the new size (glides there), or swells in around the first line.
    this.cloud.ui = this.ui;
    if (wasShowing) this.cloud.resize(this.bubble.offsetWidth, to);
    else this.cloud.show(this.bubble.offsetWidth, to);
    this.bubble.style.setProperty("--cloud-below", `${this.cloud.reach.toFixed(1)}px`);
    if (wasShowing && from !== to) {
      this.clip.style.height = `${from}px`;
      void this.clip.offsetHeight;
      this.clip.style.height = `${to}px`;
      this.later(() => (this.clip.style.height = to === naturalH ? "auto" : `${to}px`), HEIGHT_MS);
    } else if (to !== naturalH) {
      this.clip.style.height = `${to}px`; // kept taller than this line needs
    }

    if (!wasShowing) {
      window.clearTimeout(this.leaveTimer); // a new line while the cloud is still leaving
      this.bubble.classList.remove("leaving");
      this.showing = true;
      this.bubble.classList.add("show");
      this.onShowChange(true);
    }

    // Reveal letter by letter, like the status text: one class starts it, each letter's delay
    // staggers it (style.css: .text.on .c). Quick, and not stretched over the voice.
    const start = wasShowing ? 40 : 140;
    const step = letters.length > 0 ? Math.min(LETTER_MS, REVEAL_MAX_MS / letters.length) : 0;
    letters.forEach((letter, i) => letter.style.setProperty("--d", `${Math.round(start + i * step)}ms`));
    void this.text.offsetWidth; // restart the entrance
    this.text.classList.add("on");
    const t = start + letters.length * step + LETTER_IN_MS * 0.5;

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
    const wasShowing = this.showing;
    if (wasShowing) this.onShowChange(false);
    this.showing = false;
    this.bubble.classList.remove("has-more");
    if (wasShowing) {
      // The words fade (style.css: .leaving), then the cloud shrinks away, then it goes.
      this.bubble.classList.add("leaving");
      window.clearTimeout(this.leaveTimer);
      this.leaveTimer = window.setTimeout(
        // "leaving" stays until the next line: removing it here would bring the words back for
        // a blink while the bubble fades out.
        () => this.cloud.hide(() => this.bubble.classList.remove("show")),
        CLOUD_TEXT_OUT_MS,
      );
    }
    this.liftPill();
  }

  /** Width the bubble keeps while it is up (it only grows; see present). */
  private lockedWidth = 0;

  /** Starts the cloud's exit once the words have faded (see hide). */
  private leaveTimer: number | undefined;

  /** Float the status pill above the bubble while it is visible. */
  private liftPill(): void {
    const below = parseFloat(this.bubble.style.getPropertyValue("--cloud-below")) || 0;
    const lift = this.showing ? this.bubble.offsetHeight + below + this.cloud.reach + 8 : 0;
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
