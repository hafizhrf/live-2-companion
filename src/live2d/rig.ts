// Runtime fixes on top of pixi-live2d-display's update loop. Per frame the library runs:
//   beforeMotionUpdate → motions → saveParameters → expressions → eye blink (only if NO motion
//   ran) → focus → breath → PHYSICS → pose → beforeModelUpdate → draw → loadParameters
// Problems this solves:
//  1. Parameters set by a finished motion are saved and never reset (e.g. the pillow from
//     `zhentou` / `linghun` stays forever). → relax saved params back to their defaults.
//  2. The idle motion is always playing, so the library never blinks. → blink during idle.
//  3. Toggleable props (pillow) need the final say over motions and expressions → pin their
//     params right before physics (so anything physics derives from them follows too).
//  4. Motions can draw outside the model canvas (the `linghun` spirit rises ~18% above it).
//     → measure the real art bounds over every motion so the widget can fit them.
import { MotionPriority, type Cubism4InternalModel } from "pixi-live2d-display-lipsyncpatch/cubism4";

/** Seconds for a leftover parameter to relax ~63% of the way back to its default. */
const RELAX_TAU_S = 0.35;

type RawModel = ReturnType<Cubism4InternalModel["coreModel"]["getModel"]>;

/** InternalModel is a PIXI EventEmitter, but the library's .d.ts never imports `utils`. */
interface Emitter {
  on(event: "beforeMotionUpdate" | "beforeModelUpdate", fn: () => void): unknown;
}

interface EyeBlinkLike {
  updateParameters(model: unknown, deltaTimeSeconds: number): void;
}

interface PhysicsLike {
  evaluate(model: unknown, deltaTimeSeconds: number): void;
}

export interface PropSpec {
  /** Parameter values while the prop is shown; while hidden they are held at their defaults. */
  params: Record<string, number>;
}

/** Axis-aligned box in model pixel space (origin top-left of the model canvas, y down). */
export interface Box {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

/** The subset of a .motion3.json we need for sampling poses. */
export interface MotionJson {
  Meta: { Duration: number };
  Curves: { Target: string; Id: string; Segments: number[] }[];
}

export class Rig {
  private readonly raw: RawModel;
  private readonly paramIndex = new Map<string, number>();
  private readonly forced = new Map<number, number>(); // param index → value
  private lastRelax = performance.now();
  private lastLateFrame = performance.now();

  constructor(private readonly internal: Cubism4InternalModel) {
    this.raw = internal.coreModel.getModel();
    this.raw.parameters.ids.forEach((id, i) => this.paramIndex.set(id, i));

    const events = internal as unknown as Emitter;
    events.on("beforeMotionUpdate", () => this.relaxLeftovers());

    // Hook in right before physics; fall back to just before drawing if the model has none.
    const physics = (internal as unknown as { physics?: PhysicsLike }).physics;
    if (physics) {
      const evaluate = physics.evaluate.bind(physics);
      physics.evaluate = (model, dt) => {
        this.beforePhysics(dt);
        evaluate(model, dt);
      };
    } else {
      events.on("beforeModelUpdate", () => {
        const now = performance.now();
        this.beforePhysics(Math.min((now - this.lastLateFrame) / 1000, 0.1));
        this.lastLateFrame = now;
      });
    }
  }

  /** Show or hide a prop by pinning its parameters (overrides motions and expressions). */
  setProp(prop: PropSpec, shown: boolean): void {
    const { defaultValues, minimumValues, maximumValues } = this.raw.parameters;
    for (const [id, value] of Object.entries(prop.params)) {
      const i = this.paramIndex.get(id);
      if (i === undefined) continue;
      const target = shown ? Math.min(Math.max(value, minimumValues[i]), maximumValues[i]) : defaultValues[i];
      this.forced.set(i, target);
    }
  }

  /**
   * Center of the eyes in model pixel space, found by toggling ParamEyeLOpen/ROpen and seeing
   * which meshes move. Works for any rig with the standard eye parameters.
   */
  findEyeCenter(): { x: number; y: number } | null {
    const { values, minimumValues, maximumValues } = this.raw.parameters;
    const eyeParams = ["ParamEyeLOpen", "ParamEyeROpen"]
      .map((id) => this.paramIndex.get(id))
      .filter((i): i is number => i !== undefined);
    if (eyeParams.length === 0) return null;

    const saved = Float32Array.from(values);
    const snapshot = () => this.raw.drawables.vertexPositions.map((v) => Float32Array.from(v));
    eyeParams.forEach((i) => (values[i] = minimumValues[i]));
    this.raw.update();
    const closed = snapshot();
    eyeParams.forEach((i) => (values[i] = maximumValues[i]));
    this.raw.update();
    const open = snapshot();
    values.set(saved);
    this.raw.update();

    const box = emptyBox();
    open.forEach((verts, d) => {
      const before = closed[d];
      for (let k = 0; k < verts.length; k++) {
        if (Math.abs(verts[k] - before[k]) > 1e-4) {
          growBox(box, verts);
          return;
        }
      }
    });
    if (!Number.isFinite(box.x0)) return null;
    const c = this.toModelPx(box);
    return { x: (c.x0 + c.x1) / 2, y: (c.y0 + c.y1) / 2 };
  }

  /**
   * Visible art bounds (model px): `rest` = the default pose, `all` = union over every pose of
   * the given motions, sampled every `step` seconds. Physics sway is not simulated.
   */
  measureContent(motions: MotionJson[], step = 0.25): { rest: Box; all: Box } {
    const { values, defaultValues } = this.raw.parameters;
    const saved = Float32Array.from(values);

    values.set(defaultValues);
    this.raw.update();
    const rest = this.visibleBounds();
    const all = { ...rest };

    for (const motion of motions) {
      const curves = motion.Curves.filter((c) => c.Target === "Parameter")
        .map((c) => ({ index: this.paramIndex.get(c.Id), points: curvePoints(c.Segments) }))
        .filter((c): c is { index: number; points: [number, number][] } => c.index !== undefined);
      for (let t = 0; t <= motion.Meta.Duration + 1e-6; t += step) {
        values.set(defaultValues);
        for (const curve of curves) values[curve.index] = valueAt(curve.points, t);
        this.raw.update();
        const b = this.visibleBounds();
        all.x0 = Math.min(all.x0, b.x0);
        all.y0 = Math.min(all.y0, b.y0);
        all.x1 = Math.max(all.x1, b.x1);
        all.y1 = Math.max(all.y1, b.y1);
      }
    }

    values.set(saved);
    this.raw.update();
    return { rest: this.toModelPx(rest), all: this.toModelPx(all) };
  }

  /** Bounds of drawables visible right now, in model units (y up). */
  private visibleBounds(): Box {
    const { vertexPositions, opacities } = this.raw.drawables;
    const box = emptyBox();
    vertexPositions.forEach((verts, d) => {
      if (opacities[d] >= 0.01) growBox(box, verts);
    });
    return box;
  }

  /** Model units (y up, origin center) → model pixel space (same as getDrawableVertices). */
  private toModelPx(b: Box): Box {
    const { pixelsPerUnit: ppu, originalWidth: w, originalHeight: h } = this.internal;
    return { x0: b.x0 * ppu + w / 2, x1: b.x1 * ppu + w / 2, y0: -b.y1 * ppu + h / 2, y1: -b.y0 * ppu + h / 2 };
  }

  private relaxLeftovers(): void {
    const now = performance.now();
    const dt = Math.min((now - this.lastRelax) / 1000, 0.1);
    this.lastRelax = now;
    // Values here are what the last motions saved. Anything not driven by a currently playing
    // motion drifts back to its default; playing motions overwrite their own params right after.
    const k = 1 - Math.exp(-dt / RELAX_TAU_S);
    const { values, defaultValues } = this.raw.parameters;
    for (let i = 0; i < values.length; i++) values[i] += (defaultValues[i] - values[i]) * k;
  }

  private beforePhysics(dt: number): void {
    // The library skips blinking whenever a motion updated — including the endless idle loop.
    const mm = this.internal.motionManager;
    const eyeBlink = (this.internal as unknown as { eyeBlink?: EyeBlinkLike }).eyeBlink;
    if (eyeBlink && !mm.isFinished() && mm.state.currentPriority <= MotionPriority.IDLE) {
      eyeBlink.updateParameters(this.internal.coreModel, dt);
    }

    const { values } = this.raw.parameters;
    this.applyAttention(values, dt);
    this.applyDrowsiness(values, dt);
    this.applyFace(values, dt);
    this.applyDizzy(values, dt);
    this.applyMouth(values);
    for (const [i, value] of this.forced) values[i] = value;
  }

  // ---------------------------------------------------------------- drowsiness (late at night)

  private drowsyTarget = 0;
  private drowsy = 0;
  /** Suspends drowsiness (e.g. while the white "shocked" eyes are shown). */
  awake = false;

  /** 0 = awake … 1 = very sleepy: heavier eyelids and lower brows, under any mood face. */
  setDrowsiness(level: number): void {
    this.drowsyTarget = Math.min(Math.max(level, 0), 1);
  }

  private sleepTarget = 0;
  private sleep = 0;

  /** Asleep (late at night, user away): eyes closed, head drooping. Eases in and out. */
  setAsleep(on: boolean): void {
    this.sleepTarget = on ? 1 : 0;
  }

  private applyDrowsiness(values: Float32Array, dt: number): void {
    this.drowsy += (this.drowsyTarget - this.drowsy) * (1 - Math.exp(-dt / 2)); // drifts slowly
    // Falls asleep slowly, wakes up quicker.
    const tau = this.sleepTarget > this.sleep ? 2.5 : 0.6;
    this.sleep += (this.sleepTarget - this.sleep) * (1 - Math.exp(-dt / tau));
    // Wide awake while startled/dizzy: the round white eyes must not be half closed.
    const d = this.dizzy || this.awake ? 0 : this.drowsy;
    const s = this.dizzy || this.awake ? 0 : this.sleep;
    if (d < 0.01 && s < 0.01) return;
    const set = (id: string, f: (v: number) => number) => {
      const i = this.paramIndex.get(id);
      if (i !== undefined) values[i] = f(values[i]);
    };
    // Multiplicative: blinking still works while drowsy; asleep closes them completely.
    const open = (1 - 0.5 * d) * (1 - s);
    set("ParamEyeLOpen", (v) => v * open);
    set("ParamEyeROpen", (v) => v * open);
    set("ParamBrowLY", (v) => v - 0.4 * d - 0.2 * s);
    set("ParamBrowRY", (v) => v - 0.4 * d - 0.2 * s);
    set("ParamMouthForm", (v) => v - 0.15 * d);
    // Asleep: the head droops and leans a little to one side.
    set("ParamAngleY", (v) => v - 14 * s);
    set("ParamAngleZ", (v) => v + 7 * s);
  }

  // ---------------------------------------------------------------- dizzy (spun around)

  private dizzy: { t: number; duration: number } | null = null;

  /** Head and body sway in circles, fading out over `seconds`. */
  startDizzy(seconds: number): void {
    this.dizzy = { t: 0, duration: seconds };
  }

  private applyDizzy(values: Float32Array, dt: number): void {
    if (!this.dizzy) return;
    const d = this.dizzy;
    d.t += dt;
    if (d.t >= d.duration) {
      this.dizzy = null;
      return;
    }
    const p = d.t / d.duration;
    // Quick ease-in, long fade-out.
    const amp = Math.min(p / 0.08, 1) * Math.pow(1 - p, 1.4);
    const a = d.t * Math.PI * 2 * 1.1;
    const add = (id: string, v: number) => {
      const i = this.paramIndex.get(id);
      if (i !== undefined) values[i] += v * amp;
    };
    add("ParamAngleX", 20 * Math.cos(a));
    add("ParamAngleZ", 14 * Math.sin(a));
    add("ParamAngleY", 7 * Math.sin(2 * a));
    add("ParamBodyAngleX", 6 * Math.cos(a));
    add("ParamBodyAngleZ", 6 * Math.sin(a));
  }

  // ---------------------------------------------------------------- lip-sync

  /** Mouth openness 0..1 from the voice (null = no voice): opens the mouth on top of motions. */
  mouthSource: (() => number) | null = null;

  private applyMouth(values: Float32Array): void {
    const open = this.mouthSource?.() ?? 0;
    const i = this.paramIndex.get("ParamMouthOpenY");
    if (i !== undefined && open > 0.01) values[i] = Math.max(values[i], open);
  }

  // ---------------------------------------------------------------- face (mood expressions)

  /** Per parameter: blend weight toward a target value, both eased every frame. */
  private readonly face = new Map<number, { value: number; goal: number; w: number; wGoal: number; mul: boolean }>();

  /**
   * Hold a facial expression made of parameter targets (brows, eye smile, mouth form, blush…),
   * layered over motions. `Eye*Open` values are multipliers so blinking keeps working.
   * `null` relaxes back to whatever the motions do.
   */
  setFace(face: Record<string, number> | null): void {
    for (const entry of this.face.values()) entry.wGoal = 0;
    for (const [id, goal] of Object.entries(face ?? {})) {
      const i = this.paramIndex.get(id);
      if (i === undefined) continue;
      const mul = /^ParamEye[LR]Open$/.test(id);
      const entry = this.face.get(i);
      if (entry) Object.assign(entry, { goal, wGoal: 1 });
      else this.face.set(i, { value: goal, goal, w: 0, wGoal: 1, mul });
    }
  }

  private applyFace(values: Float32Array, dt: number): void {
    const k = 1 - Math.exp(-dt / FACE_TAU_S);
    for (const [i, e] of this.face) {
      e.w += (e.wGoal - e.w) * k;
      e.value += (e.goal - e.value) * k;
      if (e.wGoal === 0 && e.w < 0.002) {
        this.face.delete(i);
        continue;
      }
      values[i] = e.mul ? values[i] * (1 + (e.value - 1) * e.w) : values[i] + (e.value - values[i]) * e.w;
    }
  }

  // ---------------------------------------------------------------- attention (look at the user)

  private attentionTarget = 0;
  private attention = 0;

  /**
   * While talking she looks at the user even if a mood motion turns her head/eyes away:
   * eyeballs go to center, head/body turns are damped (tilt is kept, so gestures still read).
   */
  setAttention(on: boolean): void {
    this.attentionTarget = on ? 1 : 0;
  }

  private applyAttention(values: Float32Array, dt: number): void {
    this.attention += (this.attentionTarget - this.attention) * (1 - Math.exp(-dt / ATTENTION_TAU_S));
    const w = this.attention;
    if (w < 0.001) return;
    for (const [id, keep] of ATTENTION_DAMP) {
      const i = this.paramIndex.get(id);
      if (i === undefined) continue;
      const d = this.raw.parameters.defaultValues[i];
      values[i] = d + (values[i] - d) * (1 - w * (1 - keep));
    }
  }
}

/** Seconds for a facial expression to blend ~63% of the way in / out. */
const FACE_TAU_S = 0.15;
/** Seconds for the gaze to settle ~63% of the way onto / off the user. */
const ATTENTION_TAU_S = 0.18;
/** Parameter → fraction of its motion that remains while fully attentive. */
const ATTENTION_DAMP: [string, number][] = [
  ["ParamEyeBallX", 0],
  ["ParamEyeBallY", 0],
  ["ParamAngleX", 0.3],
  ["ParamAngleY", 0.3],
  ["ParamBodyAngleX", 0.3],
];

function emptyBox(): Box {
  return { x0: Infinity, y0: Infinity, x1: -Infinity, y1: -Infinity };
}

function growBox(box: Box, verts: ArrayLike<number>): void {
  for (let k = 0; k < verts.length; k += 2) {
    box.x0 = Math.min(box.x0, verts[k]);
    box.x1 = Math.max(box.x1, verts[k]);
    box.y0 = Math.min(box.y0, verts[k + 1]);
    box.y1 = Math.max(box.y1, verts[k + 1]);
  }
}

/**
 * Motion3 segments → polyline [time, value]. Bezier control points are kept as polyline
 * points, which bounds the true curve (good enough for sampling extents).
 */
function curvePoints(segments: number[]): [number, number][] {
  const points: [number, number][] = [[segments[0], segments[1]]];
  let i = 2;
  while (i < segments.length) {
    if (segments[i] === 1) {
      points.push([segments[i + 1], segments[i + 2]], [segments[i + 3], segments[i + 4]], [segments[i + 5], segments[i + 6]]);
      i += 7;
    } else {
      points.push([segments[i + 1], segments[i + 2]]); // linear, stepped, inverse stepped
      i += 3;
    }
  }
  return points;
}

function valueAt(points: [number, number][], t: number): number {
  if (t <= points[0][0]) return points[0][1];
  for (let i = 1; i < points.length; i++) {
    const [t1, v1] = points[i];
    if (t <= t1) {
      const [t0, v0] = points[i - 1];
      return t1 > t0 ? v0 + ((v1 - v0) * (t - t0)) / (t1 - t0) : v1;
    }
  }
  return points[points.length - 1][1];
}
