// The palette's player strip: what is playing (cover, title, artist, app, progress) with
// previous / play-pause / next. Polled only while the palette is open (system.rs: player_card).
// Windows: any player in the media flyout; macOS: Spotify or Music.
import { invoke } from "@tauri-apps/api/core";

export interface PlayerCard {
  title: string;
  artist: string;
  app: string;
  playing: boolean;
  positionMs: number | null;
  durationMs: number | null;
  art: string | null;
}

const POLL_MS = 1500;
/** A track changed: the new title and cover fade in. */
const SWAP_MS = 240;

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

export class NowPlaying {
  private readonly strip = $<HTMLElement>("np");
  private readonly bar = $<HTMLElement>("np-progress");
  private readonly artBox = $<HTMLElement>("np-art-box");
  private readonly art = $<HTMLImageElement>("np-art");
  private readonly info = $<HTMLElement>("np-info");
  private readonly title = $<HTMLElement>("np-title");
  private readonly sub = $<HTMLElement>("np-sub");

  private card: PlayerCard | null = null;
  /** performance.now() when `card.positionMs` was true. */
  private cardAt = 0;
  private running = false;
  /** Bumped on stop: answers to older polls are dropped. */
  private generation = 0;
  private timer: number | undefined;
  private frame: number | undefined;
  private polling = false;

  /** `setRow` shows / hides the strip (animated once the palette is visible). */
  constructor(private readonly setRow: (el: HTMLElement, shown: boolean) => void) {
    const button = (id: string, action: string) => {
      const b = $<HTMLButtonElement>(id);
      b.addEventListener("mousedown", (e) => e.preventDefault()); // the input keeps the focus
      b.addEventListener("click", () => void this.control(action));
    };
    button("np-prev", "previous");
    button("np-toggle", "toggle");
    button("np-next", "next");
  }

  /** The palette is shown: poll now and every POLL_MS. Resolves after the first answer. */
  start(): Promise<void> {
    if (this.running) return Promise.resolve();
    this.running = true;
    this.timer = window.setInterval(() => void this.poll(), POLL_MS);
    this.tick();
    return this.poll();
  }

  /** The palette is closing: no more polling (the last card stays for the next open). */
  stop(): void {
    this.running = false;
    this.generation++;
    window.clearInterval(this.timer);
    if (this.frame !== undefined) cancelAnimationFrame(this.frame);
    this.frame = undefined;
  }

  private async poll(): Promise<void> {
    if (this.polling) return; // macOS: an osascript can take a moment
    this.polling = true;
    const gen = this.generation;
    try {
      const card = await invoke<PlayerCard | null>("media_now");
      if (gen === this.generation) this.render(card);
    } catch {
      // no player, or no permission: the strip stays hidden
    } finally {
      this.polling = false;
    }
  }

  private async control(action: string): Promise<void> {
    if (action === "toggle" && this.card) {
      // The icon flips at once; the player's answer follows.
      this.render({ ...this.card, playing: !this.card.playing, positionMs: this.position() });
    }
    const gen = this.generation;
    try {
      const card = await invoke<PlayerCard | null>("media_control", { action });
      if (gen === this.generation) this.render(card);
    } catch {
      void this.poll();
    }
  }

  private render(card: PlayerCard | null): void {
    const before = this.card;
    this.card = card;
    this.cardAt = performance.now();
    this.setRow(this.strip, !!card);
    if (!card) return;
    const changed = !before || before.title !== card.title || before.artist !== card.artist || before.app !== card.app;
    this.strip.classList.toggle("playing", card.playing);
    this.strip.classList.toggle("no-time", !card.durationMs);
    if (changed) {
      this.title.textContent = card.title;
      this.title.title = card.title;
      this.sub.textContent = [card.artist, card.app].filter(Boolean).join(" · ");
      if (before && !this.strip.hidden) {
        const rise = [
          { opacity: 0, transform: "translateY(4px)" },
          { opacity: 1, transform: "none" },
        ];
        this.info.animate(rise, { duration: SWAP_MS, easing: "ease-out" });
        this.artBox.animate([{ opacity: 0.3 }, { opacity: 1 }], { duration: SWAP_MS, easing: "ease-out" });
      }
    }
    if (card.art !== (before?.art ?? null) || changed) {
      if (card.art) this.art.src = card.art;
      this.art.hidden = !card.art;
      this.artBox.classList.toggle("has-art", !!card.art);
    }
    this.paintProgress();
  }

  /** The position now: the last answer moved on by the time since, while playing. */
  private position(): number | null {
    const c = this.card;
    if (!c || c.positionMs === null) return null;
    const moved = c.playing ? performance.now() - this.cardAt : 0;
    return Math.min(c.positionMs + moved, c.durationMs ?? Infinity);
  }

  private paintProgress(): void {
    const at = this.position();
    const length = this.card?.durationMs;
    const share = at !== null && length ? Math.max(0, Math.min(1, at / length)) : 0;
    this.bar.style.transform = `scaleX(${share})`;
  }

  /** Progress moves smoothly between polls (only while open and playing). */
  private tick(): void {
    if (!this.running) return;
    if (this.card?.playing) this.paintProgress();
    this.frame = requestAnimationFrame(() => this.tick());
  }
}
