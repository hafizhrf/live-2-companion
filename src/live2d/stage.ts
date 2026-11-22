// PixiJS stage + Live2D model: creation, fitting, moods, props, eye tracking.
import * as PIXI from "pixi.js";
import {
  Live2DModel,
  MotionPriority,
  type Cubism4InternalModel,
} from "pixi-live2d-display-lipsyncpatch/cubism4";
import { MOODS, PROPS, type Mood, type MoodSpec, type PropName } from "./moods";
import { Rig, type Box, type MotionJson } from "./rig";
import type { WidgetSettings } from "../ipc";

// Drive model updates from PIXI's shared ticker (the same one that renders, capped by maxFPS).
Live2DModel.registerTicker(PIXI.Ticker);

/** Cursor distance (as a fraction of her height) at which she looks fully that way. */
const LOOK_RADIUS = 0.4;
/** Length of the `qizi` (talisman flag) motion: the pillow stays hidden meanwhile. */
const FLAG_MOTION_MS = 8000;
/** Drowsiness from which she hugs her pillow (~23:00). */
const SLEEPY_PILLOW_AT = 0.6;
/** Leave a little air around the measured art (physics sway is not part of the measurement). */
const FIT_MARGIN = 0.97;

/** Fetch every motion file the model registers (deduplicated; Idle reuses Scene1). */
async function loadMotions(internal: Cubism4InternalModel): Promise<MotionJson[]> {
  const settings = internal.settings;
  const files = new Set<string>();
  for (const group of Object.values(settings.motions ?? {})) {
    for (const motion of group) files.add(settings.resolveURL(motion.File));
  }
  const results = await Promise.allSettled(
    [...files].map((url) => fetch(url).then((r) => r.json() as Promise<MotionJson>)),
  );
  return results.flatMap((r) => (r.status === "fulfilled" ? [r.value] : []));
}

type Content = { rest: Box; all: Box };

/**
 * Measuring every motion pose takes ~0.5 s, so the result is cached per model in localStorage
 * (it survives hibernation, which recreates the webview). The key includes a cheap signature of
 * the motions so re-importing a different model invalidates it.
 */
async function measureContentCached(rig: Rig, internal: Cubism4InternalModel, modelUrl: string): Promise<Content> {
  const motions = await loadMotions(internal);
  const signature = [
    internal.originalWidth,
    internal.originalHeight,
    ...motions.map((m) => `${m.Meta.Duration}:${m.Curves.length}`),
  ].join("|");
  const key = `l2c:content:${modelUrl}`;
  try {
    const cached = JSON.parse(localStorage.getItem(key) ?? "null") as { signature: string; content: Content } | null;
    if (cached?.signature === signature) return cached.content;
  } catch {
    // storage unavailable or corrupt: measure again
  }
  const started = performance.now();
  const content = rig.measureContent(motions);
  if (import.meta.env.DEV) {
    const r = (b: Box) => [b.x0, b.y0, b.x1, b.y1].map(Math.round).join(",");
    console.warn(`[stage] content rest=${r(content.rest)} all=${r(content.all)} (${Math.round(performance.now() - started)} ms)`);
  }
  try {
    localStorage.setItem(key, JSON.stringify({ signature, content }));
  } catch {
    // ignore: we simply measure again next time
  }
  return content;
}

export class Stage {
  private moodTimer: number | undefined;
  /** Pillow wanted by the user (menu / settings) and by sleepiness; hidden while the flag is out. */
  private userPillow = false;
  private sleepyPillow = false;
  private asleepPillow = false;
  private flagOutUntil = 0;
  private flagTimer: number | undefined;
  /** Eye center in window CSS px — the origin for head/eye tracking. */
  private head = { x: 0, y: 0 };
  private lookRadius = 1;

  private constructor(
    readonly app: PIXI.Application,
    readonly model: Live2DModel,
    private readonly rig: Rig,
    private readonly eyeCenter: { x: number; y: number } | null,
    private readonly content: { rest: Box; all: Box },
    private readonly settings: WidgetSettings,
  ) {}

  static async create(canvas: HTMLCanvasElement, settings: WidgetSettings): Promise<Stage> {
    PIXI.Ticker.shared.maxFPS = settings.maxFps;
    const app = new PIXI.Application({
      view: canvas,
      resizeTo: window,
      backgroundAlpha: 0,
      antialias: true,
      autoDensity: true,
      resolution: window.devicePixelRatio || 1,
      powerPreference: "low-power", // keep rendering on the iGPU
      sharedTicker: true,
    });

    // The window is usually click-through, so focus and taps are driven manually.
    const model = await Live2DModel.from(settings.modelUrl, { autoHitTest: false, autoFocus: false });
    app.stage.addChild(model);

    const internal = model.internalModel as Cubism4InternalModel;
    const rig = new Rig(internal);
    const content = await measureContentCached(rig, internal, settings.modelUrl);

    const stage = new Stage(app, model, rig, rig.findEyeCenter(), content, settings);
    for (const [name, shown] of Object.entries(settings.props)) {
      if (name in PROPS) stage.setProp(name as PropName, shown);
    }
    stage.fit();
    window.addEventListener("resize", () => stage.fit());
    return stage;
  }

  /**
   * Fit the art of every motion (not just the model canvas — the `thinking` spirit rises above
   * it) inside the window: centered horizontally, feet on the bottom edge.
   */
  fit(): void {
    const { model, content } = this;
    const { width, height } = this.app.screen;
    const local = model.internalModel.localTransform;
    const p0 = local.apply(new PIXI.Point(content.all.x0, content.all.y0));
    const p1 = local.apply(new PIXI.Point(content.all.x1, content.all.y1));
    const scale =
      Math.min(width / (p1.x - p0.x), height / (p1.y - p0.y)) * FIT_MARGIN * this.settings.modelScale;
    model.anchor.set(0, 0);
    model.scale.set(scale);
    model.position.set(width / 2 - ((p0.x + p1.x) / 2) * scale, height - p1.y * scale);

    const restHeight = (content.rest.y1 - content.rest.y0) * local.d * scale;
    this.lookRadius = Math.max(restHeight * LOOK_RADIUS, 40);
    const eye = this.eyeCenter ?? {
      x: (content.rest.x0 + content.rest.x1) / 2,
      y: content.rest.y0 + (content.rest.y1 - content.rest.y0) * 0.15,
    };
    const p = model.toGlobal(local.apply(new PIXI.Point(eye.x, eye.y)));
    this.head = { x: p.x, y: p.y };
    // Top of her head (hat) in the rest pose, straight above the eyes: where speech bubbles point.
    const top = model.toGlobal(local.apply(new PIXI.Point(eye.x, content.rest.y0)));
    this.headTop = { x: top.x, y: top.y };
  }

  /** Window CSS px of the top of her head — the anchor for the speech bubble's tail. */
  headTop = { x: 0, y: 0 };

  /**
   * Make the eyes/head follow a point in window CSS px. The direction is measured from her eyes
   * (not the canvas center) and scales with distance, so pointing at her own body makes her look
   * down right away, and a cursor near her face only moves her gaze a little.
   */
  lookAt(x: number, y: number): void {
    let fx = (x - this.head.x) / this.lookRadius;
    let fy = (this.head.y - y) / this.lookRadius;
    const len = Math.hypot(fx, fy);
    if (len > 1) {
      fx /= len;
      fy /= len;
    }
    this.model.internalModel.focusController.focus(fx, fy);
  }

  /**
   * Look straight out of the screen at the user (while talking to them), even when a mood
   * motion turns her head/eyes away. `false` returns control to the cursor and motions.
   */
  setLookAtViewer(on: boolean): void {
    if (on) this.model.internalModel.focusController.focus(0, 0);
    this.rig.setAttention(on);
  }

  setProp(name: PropName, shown: boolean): void {
    if (name === "pillow") {
      this.userPillow = shown;
      this.updatePillow();
      return;
    }
    this.rig.setProp(PROPS[name], shown);
  }

  /** Apply a mood: optional expression (held for `holdMs`) + optional one-shot motion. */
  /**
   * Apply a mood: expression overlay + face + optional one-shot motion. The face/expression are
   * held for `holdMs`, or until the next mood / `clearMood()` when `holdMs` is 0.
   */
  /** The pillow and the talisman flag share her hands: never both at once. */
  private get flagOut(): boolean {
    return performance.now() < this.flagOutUntil;
  }

  private get pillowShown(): boolean {
    return (this.userPillow || this.sleepyPillow || this.asleepPillow) && !this.flagOut;
  }

  private updatePillow(): void {
    this.rig.setProp(PROPS.pillow, this.pillowShown);
  }

  /**
   * The motion to actually play for a mood, resolving pillow ↔ flag conflicts: holding the
   * pillow, she hides behind it instead of pulling out the flag; while the flag is out, no
   * pillow hug.
   */
  private resolveMotion(motion: string | undefined): string | undefined {
    if (motion === "qizi" && this.pillowShown) return "zhentou";
    if (motion === "zhentou" && this.flagOut) return undefined;
    return motion;
  }

  playMood(mood: Mood, holdMs = 6000): void {
    const spec: MoodSpec = MOODS[mood];
    const expressions = this.model.internalModel.motionManager.expressionManager;
    window.clearTimeout(this.moodTimer);

    if (spec.expression) void this.model.expression(spec.expression);
    else expressions?.resetExpression();
    this.rig.setFace(spec.face ?? null);
    this.rig.awake = spec.expression === "white eyes";

    const motion = this.resolveMotion(spec.motion);
    if (motion === "qizi") {
      // The flag motion lasts 8 s: the pillow steps aside until it is put away.
      this.flagOutUntil = performance.now() + FLAG_MOTION_MS;
      this.updatePillow();
      window.clearTimeout(this.flagTimer);
      this.flagTimer = window.setTimeout(() => this.updatePillow(), FLAG_MOTION_MS + 50);
    }
    if (motion) void this.model.motion(motion, 0, MotionPriority.FORCE);

    if (holdMs > 0 && (spec.expression || spec.face)) {
      this.moodTimer = window.setTimeout(() => this.clearMood(), holdMs);
    }
  }

  /** Eye center (window CSS px) and the "near her head" radius, for gesture detection. */
  get headArea(): { x: number; y: number; radius: number } {
    return { ...this.head, radius: this.lookRadius };
  }

  /** Easter egg: spun around until dizzy — white swirl eyes and a wobbly head. */
  dizzy(seconds = 4.2): void {
    window.clearTimeout(this.moodTimer);
    void this.model.expression("white eyes");
    this.rig.setFace({
      ParamEyeLOpen: 1.3, // wide open: big round white eyes
      ParamEyeROpen: 1.3,
      ParamBrowLY: 0.6,
      ParamBrowRY: 0.6,
      ParamBrowLAngle: 0.9,
      ParamBrowRAngle: 0.9,
      ParamMouthForm: -0.6,
      Param116: 0.8,
    });
    this.rig.startDizzy(seconds);
    this.moodTimer = window.setTimeout(() => this.clearMood(), seconds * 1000 + 300);
  }

  /** Being patted: eyes closed in a happy smile, blushing, leaning into the hand. */
  patFace(): void {
    window.clearTimeout(this.moodTimer);
    this.rig.awake = false;
    this.model.internalModel.motionManager.expressionManager?.resetExpression();
    this.rig.setFace({
      ParamEyeLSmile: 1,
      ParamEyeRSmile: 1,
      ParamEyeLOpen: 0.15,
      ParamEyeROpen: 0.15,
      ParamMouthForm: 1,
      ParamCheek: 0.7,
      ParamAngleZ: 7,
      Param110: -0.25,
    });
  }

  /** 0 = awake … 1 = very sleepy (late at night). */
  setDrowsiness(level: number): void {
    this.rig.setDrowsiness(level);
    // Sleepy: she hugs her pillow (back to the user's setting once awake).
    const sleepy = level >= SLEEPY_PILLOW_AT;
    if (sleepy !== this.sleepyPillow) {
      this.sleepyPillow = sleepy;
      this.updatePillow();
    }
  }

  /** Asleep (late at night, the user away): eyes closed, head drooping, hugging her pillow. */
  setAsleep(on: boolean): void {
    this.rig.setAsleep(on);
    this.asleepPillow = on;
    this.updatePillow();
  }

  /** Nod off for a moment (the dozing motion). */
  doze(): void {
    void this.model.motion("keshui", 0, MotionPriority.NORMAL);
  }

  setMaxFps(fps: number): void {
    PIXI.Ticker.shared.maxFPS = fps;
  }

  /** Lip-sync: a per-frame mouth openness 0..1 (the voice's loudness). */
  setMouthSource(source: () => number): void {
    this.rig.mouthSource = source;
  }

  /** Relax back to a neutral face. */
  clearMood(): void {
    window.clearTimeout(this.moodTimer);
    this.rig.awake = false;
    this.model.internalModel.motionManager.expressionManager?.resetExpression();
    this.rig.setFace(null);
  }

  /** React to a tap at window CSS px: above the eyes = head pat, below = body poke. */
  react(_x: number, y: number): void {
    this.playMood(y < this.head.y + this.lookRadius * 0.15 ? "happy" : "no");
  }

  destroy(): void {
    window.clearTimeout(this.moodTimer);
    this.app.destroy(false, { children: true, texture: true, baseTexture: true });
  }
}
