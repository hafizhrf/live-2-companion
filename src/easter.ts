// Little easter eggs that run entirely in the widget (no Claude, no quota).
//
// - Spin the cursor around her head a few times → she gets dizzy (white swirl eyes, wobbling
//   head) and complains, with her voice.
// - The later it gets, the sleepier she looks; deep in the night she nods off now and then.
import type { Say } from "./brain";

// ---------------------------------------------------------------- dizzy

/** Net turns around her head, in one direction, within the window below. */
const SPIN_TURNS = 2.5;
const SPIN_WINDOW_MS = 3000;
/** Ring around her eyes that counts as "around her head" (× her look radius). */
const RING_MIN = 0.1;
const RING_MAX = 1.0;
/** A sample that jumps further than this (radians) is the cursor leaving, not circling. */
const MAX_STEP = 1.2;
const COOLDOWN_MS = 25_000;

export const DIZZY_LINES: Say[] = [
  { en: "W-whoa… everything is spinning…", jp: "わ、わわ…目が回ります…" },
  { en: "Please stop… my head is going round and round…", jp: "や、やめてください…頭がぐるぐるします…" },
  { en: "Tail, is the room spinning, or is it just me…?", jp: "尻尾さん、部屋が回ってるの…それとも私…？" },
  { en: "Ugh… I can see three of you now…", jp: "うう…あなたが三人に見えます…" },
];

export class SpinDetector {
  private prevAngle: number | null = null;
  private steps: { t: number; d: number }[] = [];
  private lastFired = -Infinity;

  constructor(private readonly onSpin: () => void) {}

  /** Feed every cursor position (window CSS px) with her head area. */
  feed(x: number, y: number, head: { x: number; y: number; radius: number }): void {
    const dx = x - head.x;
    const dy = y - head.y;
    const dist = Math.hypot(dx, dy);
    const now = performance.now();
    if (dist < head.radius * RING_MIN || dist > head.radius * RING_MAX) {
      this.prevAngle = null; // left the ring: the next sample starts a new arc
      return;
    }
    const angle = Math.atan2(dy, dx);
    if (this.prevAngle !== null) {
      let d = angle - this.prevAngle;
      if (d > Math.PI) d -= 2 * Math.PI;
      if (d < -Math.PI) d += 2 * Math.PI;
      if (Math.abs(d) <= MAX_STEP) this.steps.push({ t: now, d });
    }
    this.prevAngle = angle;

    this.steps = this.steps.filter((s) => now - s.t <= SPIN_WINDOW_MS);
    const turns = Math.abs(this.steps.reduce((sum, s) => sum + s.d, 0)) / (2 * Math.PI);
    if (turns >= SPIN_TURNS && now - this.lastFired > COOLDOWN_MS) {
      this.lastFired = now;
      this.steps = [];
      this.onSpin();
    }
  }
}

export function pick<T>(items: T[]): T {
  return items[Math.floor(Math.random() * items.length)];
}

// ---------------------------------------------------------------- sleepy at night

/** 0 = awake … 1 = very sleepy, from the local time (smooth between the hours). */
export function drowsinessAt(date = new Date()): number {
  const h = date.getHours() + date.getMinutes() / 60;
  // [hour, level] keyframes over a day, linear in between.
  const keys: [number, number][] = [
    [0, 0.85], [2, 1], [4, 1], [5, 0.7], [6.5, 0.15], [8, 0],
    [21, 0], [22, 0.3], [23, 0.6], [24, 0.85],
  ];
  for (let i = 1; i < keys.length; i++) {
    const [h0, v0] = keys[i - 1];
    const [h1, v1] = keys[i];
    if (h >= h0 && h <= h1) return v0 + ((h - h0) / (h1 - h0)) * (v1 - v0);
  }
  return 0;
}

/**
 * Update her sleepiness every minute; when very sleepy and quiet, nod off now and then
 * (every 3–7 minutes).
 */
export function startSleepiness(opts: {
  setDrowsiness: (level: number) => void;
  doze: () => void;
  busy: () => boolean;
}): void {
  let nextDoze = performance.now() + 3 * 60_000;
  const tick = () => {
    const level = drowsinessAt();
    opts.setDrowsiness(level);
    if (level >= 0.7 && !opts.busy() && performance.now() >= nextDoze) {
      opts.doze();
      nextDoze = performance.now() + (3 + Math.random() * 4) * 60_000;
    }
  };
  tick();
  window.setInterval(tick, 60_000);
}
