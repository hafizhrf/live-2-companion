// Mini-games she runs on her own once Claude starts them (`@game …` in her answer): exact
// timing and live reactions to the cursor, which a language model can't do second by second.
// No tokens; every line is a ready-made one (subtitle EN/ID, recorded JP voice).
//
// - hideseek: she hides behind her flag and counts down from 10, the user hides the mouse
//   cursor somewhere on the screen, then her eyes search the screen and find it.
// - countdown <seconds>: a timer in her status text; she calls out "ten seconds left" and the end.
import type { Mood } from "./live2d/moods";
import { pick, type Line } from "./easter";

// The numbers themselves are not spoken: the voice engine garbles one-word inputs ("に", "ご",
// even "ふたつ"), and it is only reliable on whole sentences. The count ticks in her status
// text instead, and she speaks full lines around it.
export const GAME_LINES = {
  countStart: [{ en: "I'll count to ten… go hide!", id: "Aku hitung sampai sepuluh… cepat sembunyi!", jp: "十まで数えますね…早く隠れてください！" }],
  tenLeft: [{ en: "Ten seconds left!", id: "Sepuluh detik lagi!", jp: "あと十秒です！" }],
  ready: [{ en: "Ready or not, here I come!", id: "Siap nggak siap, aku datang!", jp: "もういいかい？行きますよ！" }],
  search: [
    { en: "Hmm… over here?", id: "Hmm… di sini?", jp: "うーん…ここかな？" },
    { en: "Not here…", id: "Nggak ada…", jp: "ここじゃない…" },
    { en: "Where did you go…?", id: "Kamu ke mana…?", jp: "どこに行ったの…？" },
  ],
  warmer: [{ en: "I can feel it… you're close!", id: "Kerasa nih… kamu dekat!", jp: "近い気がします…！" }],
  found: [
    { en: "Found you!", id: "Ketemu!", jp: "見つけた！" },
    { en: "Gotcha! You can't hide from me~", id: "Ketangkap! Nggak bisa sembunyi dariku~", jp: "見つけましたよ〜！" },
  ],
  tooEasy: [{ en: "Too easy! You're right on top of me!", id: "Gampang banget! Kamu ada di atasku!", jp: "簡単すぎます！すぐそこじゃないですか！" }],
  moved: [{ en: "Hey! No moving while I look!", id: "Hei! Jangan gerak pas aku nyari!", jp: "あっ！動いちゃだめです！" }],
  giveUp: [{ en: "I give up… where are you? Wiggle your cursor!", id: "Aku nyerah… kamu di mana? Goyangin kursornya!", jp: "降参です…どこですか？" }],
  thereYouAre: [{ en: "There you are!", id: "Nah, itu dia!", jp: "あ、そこにいた！" }],
  timeUp: [{ en: "Time's up!", id: "Waktu habis!", jp: "時間です！" }],
} satisfies Record<string, Line[]>;

/** Every line of the games, for the reserved-voice recording. */
export const ALL_GAME_LINES: Line[] = Object.values(GAME_LINES).flat();

/** Longest timer (seconds). */
const MAX_COUNTDOWN = 600;
/** How long each glance of her search lasts (ms). */
const GLANCE_MS = 1100;
/** The cursor counts as moved (during the search) past this distance (CSS px). */
const MOVED_PX = 120;
/** A cursor this close to a screen edge is hard to spot: she may give up. */
const EDGE_PX = 80;

export interface GameHost {
  /** Say a ready-made line (subtitle in the current language, cached voice). */
  say(line: Line): void;
  /** Resolves once everything said so far has been heard to the end. */
  spoken(): Promise<void>;
  /** Subtitle language right now (for the status text). */
  lang(): "en" | "id";
  lookAt(x: number, y: number): void;
  playMood(mood: Mood, holdMs: number): void;
  clearMood(): void;
  /** The cursor in window CSS px (may be outside the window), or null if unknown. */
  cursor(): { x: number; y: number } | null;
  /** A status text over her head (null hides it), with a number that updates in place. */
  status(label: string | null, count?: string | null): void;
}

export class Games {
  /** While a game runs it steers her eyes (the cursor does not). */
  ownsEyes = false;
  private timers: number[] = [];
  private token = 0;

  constructor(private readonly host: GameHost) {}

  start(name: string, arg: string | null): void {
    this.stop();
    if (name === "hideseek" || name === "hide-and-seek" || name === "petakumpet") void this.hideSeek(this.token);
    else if (name === "countdown" || name === "timer") void this.countdown(this.token, Number(arg) || 10);
    else console.warn("[games] unknown game", name);
  }

  /** End whatever runs (a new answer, a reset). */
  stop(): void {
    this.token++;
    this.timers.forEach((t) => window.clearTimeout(t));
    this.timers = [];
    if (this.ownsEyes) this.host.clearMood();
    this.ownsEyes = false;
    this.host.status(null);
  }

  private wait(ms: number, token: number): Promise<boolean> {
    return new Promise((resolve) => {
      this.timers.push(window.setTimeout(() => resolve(token === this.token), ms));
    });
  }

  private say(lines: Line[]): void {
    this.host.say(pick(lines));
  }

  /**
   * Say a line, wait until it has been heard to the end, then a beat of `beatMs`. False when
   * the game was stopped meanwhile.
   */
  private async sayThen(lines: Line[], token: number, beatMs: number): Promise<boolean> {
    this.say(lines);
    if (!(await this.heard(token))) return false;
    return this.wait(beatMs, token);
  }

  /** Everything said so far has been heard (at most ~12 s, e.g. when the voice was cleared). */
  private async heard(token: number): Promise<boolean> {
    await Promise.race([this.host.spoken(), new Promise((r) => this.timers.push(window.setTimeout(r, 12_000)))]);
    return token === this.token;
  }

  // ---------------------------------------------------------------- hide-and-seek

  private async hideSeek(token: number): Promise<void> {
    const h = this.host;
    this.ownsEyes = true;
    // Hides behind her flag (eyes covered) and counts down: 10 … 1 over her head.
    h.playMood("scared", 16_000);
    if (!(await this.sayThen(GAME_LINES.countStart, token, 400))) return;
    const label = h.lang() === "id" ? "Menghitung" : "Counting";
    for (let n = 10; n >= 1; n--) {
      h.status(label, String(n));
      if (!(await this.wait(1000, token))) return;
    }
    h.status(null);
    h.clearMood();
    // "Here I come!" is said in full, then a beat, before she starts looking.
    if (!(await this.sayThen(GAME_LINES.ready, token, 800))) return;

    let spot = h.cursor();
    if (!spot) return this.finish(token);
    // Right on her (inside her window): no need to search.
    if (spot.x >= 0 && spot.y >= 0 && spot.x <= window.innerWidth && spot.y <= window.innerHeight) {
      h.lookAt(spot.x, spot.y);
      h.playMood("excited", 4000);
      this.say(GAME_LINES.tooEasy);
      return this.finish(token);
    }

    const screenRect = monitorRect();
    const nearEdge =
      spot.x - screenRect.x < EDGE_PX ||
      spot.y - screenRect.y < EDGE_PX ||
      screenRect.x + screenRect.w - spot.x < EDGE_PX ||
      screenRect.y + screenRect.h - spot.y < EDGE_PX;
    const glances = 3 + Math.floor(Math.random() * 3);
    h.playMood("curious", glances * GLANCE_MS);
    for (let i = 0; i < glances; i++) {
      // Glances wander first, then close in on the hiding spot ("warmer").
      const closer = i / glances;
      const rx = screenRect.x + Math.random() * screenRect.w;
      const ry = screenRect.y + Math.random() * screenRect.h;
      h.lookAt(rx + (spot.x - rx) * closer, ry + (spot.y - ry) * closer);
      if (i === 1) this.say(GAME_LINES.search);
      else if (i === glances - 1) this.say(GAME_LINES.warmer);
      if (!(await this.wait(GLANCE_MS, token))) return;
      const now = h.cursor();
      if (now && Math.hypot(now.x - spot.x, now.y - spot.y) > MOVED_PX) {
        // They moved it: caught in the act.
        spot = now;
        h.lookAt(spot.x, spot.y);
        h.playMood("angry", 3000);
        this.say(GAME_LINES.moved);
        return this.finish(token, 2600);
      }
    }

    if (nearEdge && Math.random() < 0.35) {
      // A good hiding place: she gives up and asks them to wiggle the cursor.
      h.playMood("sad", 4000);
      this.say(GAME_LINES.giveUp);
      for (let waited = 0; waited < 15_000; waited += 250) {
        if (!(await this.wait(250, token))) return;
        const now = h.cursor();
        if (now && Math.hypot(now.x - spot.x, now.y - spot.y) > 30) {
          h.lookAt(now.x, now.y);
          h.playMood("happy", 4000);
          this.say(GAME_LINES.thereYouAre);
          return this.finish(token, 2600);
        }
      }
      return this.finish(token);
    }

    // Her last "warmer…" finishes first, then a beat of suspense, then she spots it.
    if (!(await this.heard(token)) || !(await this.wait(600, token))) return;
    h.lookAt(spot.x, spot.y);
    h.playMood("excited", 4000);
    this.say(GAME_LINES.found);
    return this.finish(token, 2600);
  }

  /** Give her eyes back to the cursor (after a moment of looking at what she found). */
  private async finish(token: number, holdMs = 0): Promise<void> {
    if (holdMs > 0 && !(await this.wait(holdMs, token))) return;
    if (token === this.token) this.ownsEyes = false;
  }

  // ---------------------------------------------------------------- countdown

  private async countdown(token: number, seconds: number): Promise<void> {
    const total = Math.min(Math.max(Math.round(seconds), 1), MAX_COUNTDOWN);
    const label = "Timer";
    const start = performance.now();
    for (let left = total; left >= 1; left--) {
      const mmss = left >= 60 ? `${Math.floor(left / 60)}:${String(left % 60).padStart(2, "0")}` : `${left}`;
      this.host.status(label, mmss);
      if (left === 10 && total > 10) this.say(GAME_LINES.tenLeft);
      // Each tick is scheduled from the start, so the timer does not drift.
      const next = start + (total - left + 1) * 1000;
      if (!(await this.wait(Math.max(0, next - performance.now()), token))) return;
    }
    this.host.status(null);
    this.host.playMood("surprised", 3000);
    this.say(GAME_LINES.timeUp);
  }
}

/** The monitor she is on, in window CSS px (Chromium exposes the available area's origin). */
function monitorRect(): { x: number; y: number; w: number; h: number } {
  const s = window.screen as Screen & { availLeft?: number; availTop?: number };
  return {
    x: (s.availLeft ?? 0) - window.screenX,
    y: (s.availTop ?? 0) - window.screenY,
    w: s.availWidth,
    h: s.availHeight,
  };
}
