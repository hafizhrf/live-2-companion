// Pixel-accurate hit test: read the alpha of the 1 pixel under the cursor right after PIXI renders
// (same frame, so no preserveDrawingBuffer needed). Used to toggle click-through.
import * as PIXI from "pixi.js";

export class AlphaHitTester {
  private readonly pixel = new Uint8Array(4);
  private pending: { x: number; y: number } | null = null;
  private current = false;

  /** Extra clickable DOM areas (e.g. the speech bubble when it offers details). */
  extraHit: (x: number, y: number) => boolean = () => false;
  /** Keep catching the mouse everywhere (e.g. during a head pat) regardless of pixels. */
  hold = false;

  constructor(
    private readonly app: PIXI.Application,
    private readonly onChange: (hit: boolean) => void,
    private readonly threshold = 16,
  ) {
    // UTILITY priority runs after the Application's render callback (LOW).
    PIXI.Ticker.shared.add(this.sample, this, PIXI.UPDATE_PRIORITY.UTILITY);
  }

  /** Queue a test at window CSS px; evaluated after the next render. */
  request(x: number, y: number): void {
    this.pending = { x, y };
  }

  get hit(): boolean {
    return this.current;
  }

  private sample(): void {
    if (!this.pending) return;
    const { x, y } = this.pending;
    this.pending = null;

    const { width, height } = this.app.screen;
    let hit = this.hold || this.extraHit(x, y);
    if (!hit && x >= 0 && y >= 0 && x < width && y < height) {
      const renderer = this.app.renderer as PIXI.Renderer;
      const gl = renderer.gl;
      const res = renderer.resolution;
      const px = Math.floor(x * res);
      const py = gl.drawingBufferHeight - Math.floor(y * res) - 1; // GL origin is bottom-left
      gl.readPixels(px, py, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, this.pixel);
      hit = this.pixel[3] > this.threshold;
    }
    if (hit !== this.current) {
      this.current = hit;
      this.onChange(hit);
    }
  }

  destroy(): void {
    PIXI.Ticker.shared.remove(this.sample, this);
  }
}
