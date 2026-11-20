// The speech bubble's shape: one soft white puddle around the text, with an irregular, slowly
// rippling edge (not a box, not a bunch of circles).
//
// - The outline is a plump oval (a superellipse, between an ellipse and a rounded box) around the
//   text box, pushed in/out by two broad, slow waves, so the edge breathes gently and never quite
//   repeats. Drawn as one smooth SVG path (Catmull-Rom → Bézier).
// - Its size glides after the bubble's box (critically damped, no wobble); it swells in with a
//   bounce when shown and shrinks away when hidden.
// - Runs on requestAnimationFrame only while visible.

const SVG_NS = "http://www.w3.org/2000/svg";

interface Spring {
  x: number;
  v: number;
}

/** One step of a damped spring towards `target` (dt in seconds). */
function step(s: Spring, target: number, stiffness: number, damping: number, dt: number): void {
  const a = stiffness * (target - s.x) - damping * s.v;
  s.v += a * dt;
  s.x += s.v * dt;
}

interface Wave {
  /** Whole waves around the outline (keeps it closed). */
  k: number;
  amp: number;
  phase: number;
  /** rad/s */
  speed: number;
}

export class CloudShape {
  readonly svg: SVGSVGElement;
  private readonly path: SVGPathElement;
  private readonly w: Spring = { x: 0, v: 0 };
  private readonly h: Spring = { x: 0, v: 0 };
  private readonly grow: Spring = { x: 0, v: 0 };
  private target = { w: 0, h: 0 };
  private waves: Wave[] = [];
  private frame = 0;
  private last = 0;
  private leaving: (() => void) | null = null;
  private visible = false;
  private readonly still = window.matchMedia("(prefers-reduced-motion: reduce)");

  /** `ui`: the bubble's UI scale (wave size and corner radius follow it). */
  ui = 1;

  constructor() {
    this.svg = document.createElementNS(SVG_NS, "svg");
    this.svg.classList.add("cloud-shape");
    this.svg.setAttribute("aria-hidden", "true");
    this.path = document.createElementNS(SVG_NS, "path");
    this.svg.append(this.path);
  }

  /** How far the edge can reach below/above the text box (px): for lifting it clear of her head. */
  get reach(): number {
    return this.semi(this.target.w, this.target.h)[1] - this.target.h / 2 + this.amplitude() + 2;
  }

  /** The text box is now w × h (it springs there). */
  resize(w: number, h: number): void {
    this.setBox(w, h);
    if (!this.visible) return;
    this.run();
  }

  /** Swell in from nothing. */
  show(w: number, h: number): void {
    this.leaving = null;
    this.setBox(w, h);
    if (!this.visible || this.grow.x < 0.05) {
      // Start at full size but zero scale: the swell is the `grow` spring.
      this.w.x = w;
      this.h.x = h;
      this.w.v = this.h.v = 0;
      this.grow.x = 0;
      this.grow.v = 0;
      const [A, B] = this.semi(w, h);
      this.waves = makeWaves(2 * Math.PI * Math.sqrt((A * A + B * B) / 2));
    }
    this.visible = true;
    this.run();
  }

  /** Shrink away, then call `done`. */
  hide(done: () => void): void {
    if (!this.visible) {
      done();
      return;
    }
    this.leaving = done;
    this.run();
  }

  /** The SVG covers the final text box, anchored at the bubble's bottom (see style.css). */
  private setBox(w: number, h: number): void {
    this.target = { w, h };
    this.svg.style.width = `${w}px`;
    this.svg.style.height = `${h}px`;
  }

  private amplitude(): number {
    // Gentle on a small cloud, a little deeper on a big one.
    return (2 + Math.min(Math.min(this.target.w, this.target.h) * 0.035, 4)) * this.ui;
  }

  /** Semi-axes of the oval around a w × h box: a little wider, and taller, than the box. */
  private semi(w: number, h: number): [number, number] {
    return [w / 2 + h * 0.08 + 12 * this.ui, h / 2 + h * 0.12 + 8 * this.ui];
  }

  private run(): void {
    if (this.frame) return;
    this.last = performance.now();
    this.frame = requestAnimationFrame((t) => this.tick(t));
  }

  private tick(now: number): void {
    this.frame = 0;
    const dt = Math.min((now - this.last) / 1000, 1 / 20);
    this.last = now;
    // Bouncy size (jelly), a springy swell in and a quicker shrink out.
    // Size changes glide without overshoot (critically damped): no bounce between lines.
    step(this.w, this.target.w, 220, 30, dt);
    step(this.h, this.target.h, 220, 30, dt);
    if (this.leaving) step(this.grow, 0, 260, 30, dt);
    else step(this.grow, 1, 190, 17, dt);

    if (this.leaving && this.grow.x < 0.03) {
      const done = this.leaving;
      this.leaving = null;
      this.visible = false;
      this.path.setAttribute("d", "");
      done();
      return;
    }
    this.draw(this.still.matches ? 0 : now / 1000);
    this.frame = requestAnimationFrame((t) => this.tick(t));
  }

  private draw(time: number): void {
    const [A, B] = this.semi(Math.max(this.w.x, 1), Math.max(this.h.x, 1));
    const amp = this.amplitude();
    // Centred on the final box, which sits at the bubble's bottom: a new size grows upwards.
    const box = this.target;
    const cx = box.w / 2;
    const cy = box.h - Math.max(this.h.x, 1) / 2;
    const g = Math.max(this.grow.x, 0);
    const N = 96;
    const E = 2.5; // superellipse exponent: 2 = ellipse, higher = boxier
    const pts: [number, number][] = [];
    for (let i = 0; i < N; i++) {
      const u = i / N;
      const t = 2 * Math.PI * u;
      const c = Math.cos(t);
      const sn = Math.sin(t);
      const ex = Math.sign(c) * Math.abs(c) ** (2 / E);
      const ey = Math.sign(sn) * Math.abs(sn) ** (2 / E);
      // Outward normal of the superellipse at this point.
      let nx = (Math.sign(ex) * Math.abs(ex) ** (E - 1)) / A;
      let ny = (Math.sign(ey) * Math.abs(ey) ** (E - 1)) / B;
      const len = Math.hypot(nx, ny) || 1;
      nx /= len;
      ny /= len;
      let off = 0;
      for (const wave of this.waves) off += wave.amp * Math.sin(2 * Math.PI * wave.k * u + wave.phase + wave.speed * time);
      const x = ex * A + nx * off * amp;
      const y = ey * B + ny * off * amp;
      // Swell from (and shrink into) the bottom centre, where her head is.
      pts.push([cx + x * g, box.h + (cy + y - box.h) * g]);
    }
    this.path.setAttribute("d", smoothPath(pts));
  }
}

/** Two broad, slow waves around an outline of length L (whole numbers keep it closed): a
 *  gentle, irregular swell rather than a ripple. Sum of amplitudes = 1. */
function makeWaves(L: number): Wave[] {
  const rnd = (a: number, b: number) => a + Math.random() * (b - a);
  const dir = () => (Math.random() < 0.5 ? -1 : 1);
  const k1 = Math.min(Math.max(Math.round(L / 140), 4), 6); // a swell every ~140 px
  return [
    { k: k1, amp: 0.6, phase: rnd(0, 6.3), speed: rnd(0.35, 0.55) * dir() },
    { k: k1 + 3, amp: 0.4, phase: rnd(0, 6.3), speed: rnd(0.5, 0.75) * dir() },
  ];
}

/** A smooth closed curve through the points (Catmull-Rom as cubic Béziers). */
function smoothPath(p: [number, number][]): string {
  const n = p.length;
  const f = (v: number) => v.toFixed(1);
  let d = `M${f(p[0][0])},${f(p[0][1])}`;
  for (let i = 0; i < n; i++) {
    const p0 = p[(i - 1 + n) % n];
    const p1 = p[i];
    const p2 = p[(i + 1) % n];
    const p3 = p[(i + 2) % n];
    d +=
      `C${f(p1[0] + (p2[0] - p0[0]) / 6)},${f(p1[1] + (p2[1] - p0[1]) / 6)} ` +
      `${f(p2[0] - (p3[0] - p1[0]) / 6)},${f(p2[1] - (p3[1] - p1[1]) / 6)} ${f(p2[0])},${f(p2[1])}`;
  }
  return `${d}Z`;
}
