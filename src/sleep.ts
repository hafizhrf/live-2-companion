// Asleep late at night: after midnight she gets sleepier, and once nobody has paid her any
// attention for a few minutes (even while the user works on the PC) Huohuo falls asleep: eyes
// closed, head drooping, hugging her pillow, no longer following the cursor, and "z"s float up
// from her head one at a time, in the style of her status text. Attention wakes her (main.ts).

/** She may fall asleep from midnight until this hour (exclusive). */
const NIGHT_UNTIL_HOUR = 6;
/** Minutes without any attention (click, pat, message, being moved) before she falls asleep. */
export const ASLEEP_AFTER_MS = 5 * 60_000;
/** A new "z" every this long (ms), and how long one floats (style.css: zzz-float). */
const Z_EVERY_MS = 1100;
const Z_LIFE_MS = 3200;

export function isNight(date = new Date()): boolean {
  return date.getHours() < NIGHT_UNTIL_HOUR;
}

/** The floating "z"s over her head. */
export class Zzz {
  private readonly box: HTMLElement;
  private timer: number | undefined;
  private count = 0;

  /** `anchor`: the top of her head in window CSS px (read for every new "z"). */
  constructor(private readonly anchor: () => { x: number; y: number }) {
    this.box = document.createElement("div");
    this.box.className = "zzz";
    this.box.setAttribute("aria-hidden", "true");
    document.body.append(this.box);
  }

  get running(): boolean {
    return this.timer !== undefined;
  }

  start(): void {
    if (this.timer !== undefined) return;
    this.spawn();
    this.timer = window.setInterval(() => this.spawn(), Z_EVERY_MS);
  }

  /** No new ones; those in the air finish floating away. */
  stop(): void {
    window.clearInterval(this.timer);
    this.timer = undefined;
  }

  private spawn(): void {
    const { x, y } = this.anchor();
    const z = document.createElement("span");
    z.className = "z";
    // Small, then bigger: "z Z z Z", each drifting up and to the side with a little sway.
    const big = this.count++ % 2 === 1;
    z.textContent = big ? "Z" : "z";
    z.style.left = `${Math.round(x + 14 + Math.random() * 8)}px`;
    z.style.top = `${Math.round(y + 6)}px`;
    z.style.setProperty("--size", big ? "1.25" : "0.95");
    z.style.setProperty("--drift", `${Math.round(22 + Math.random() * 18)}px`);
    z.style.setProperty("--tilt", `${Math.round(-12 + Math.random() * 24)}deg`);
    this.box.append(z);
    window.setTimeout(() => z.remove(), Z_LIFE_MS + 100);
  }
}
