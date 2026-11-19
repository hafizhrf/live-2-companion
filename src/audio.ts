// Gapless playback of streamed 16-bit PCM WAV (a 44-byte header, then raw chunks as they are
// generated) through WebAudio, with an analyser for lip-sync.

const HEADER_BYTES = 44;
/** Delay before the first chunk of a line plays, to absorb network/IPC jitter. */
const START_LEAD_S = 0.08;

export class PcmPlayer {
  private ctx: AudioContext | null = null;
  private gain!: GainNode;
  private analyser!: AnalyserNode;
  private samples!: Float32Array<ArrayBuffer>;
  private lines = new Set<PcmLine>();
  private mouth = 0;

  private context(): AudioContext {
    if (!this.ctx) {
      this.ctx = new AudioContext();
      this.gain = this.ctx.createGain();
      this.analyser = this.ctx.createAnalyser();
      this.analyser.fftSize = 1024;
      this.samples = new Float32Array(this.analyser.fftSize);
      this.gain.connect(this.analyser);
      this.analyser.connect(this.ctx.destination);
    }
    if (this.ctx.state === "suspended") void this.ctx.resume();
    return this.ctx;
  }

  setVolume(volume: number): void {
    if (this.ctx) this.gain.gain.value = volume;
  }

  /** Start a new line; feed it with `push`, then `end`. */
  begin(volume: number): PcmLine {
    const ctx = this.context();
    this.gain.gain.value = volume;
    const line = new PcmLine(ctx, this.gain, () => this.lines.delete(line));
    this.lines.add(line);
    return line;
  }

  stopAll(): void {
    for (const line of [...this.lines]) line.stop();
  }

  /** Mouth openness 0..1 from the current output loudness (call once per frame). */
  mouthOpen(): number {
    if (!this.ctx || this.lines.size === 0) {
      this.mouth *= 0.8;
      return this.mouth;
    }
    this.analyser.getFloatTimeDomainData(this.samples);
    let sum = 0;
    for (const v of this.samples) sum += v * v;
    const rms = Math.sqrt(sum / this.samples.length);
    const target = Math.min(Math.max((rms - 0.012) * 9, 0), 1);
    // Open fast, close a little slower: reads as speech instead of flicker.
    this.mouth += (target - this.mouth) * (target > this.mouth ? 0.6 : 0.3);
    return this.mouth;
  }
}

export class PcmLine {
  private pending = new Uint8Array(0);
  private rate = 0;
  private next = 0;
  private sources: AudioBufferSourceNode[] = [];
  private ended = false;
  private stopped = false;
  private resolveDone!: () => void;
  /** Resolves when the last scheduled audio has finished playing (or on stop). */
  readonly done = new Promise<void>((r) => (this.resolveDone = r));
  /** Called once, with the delay (ms) until the first audio is heard. */
  onStart: (delayMs: number) => void = () => {};

  constructor(
    private readonly ctx: AudioContext,
    private readonly out: AudioNode,
    private readonly onFinish: () => void,
  ) {}

  get started(): boolean {
    return this.sources.length > 0;
  }

  push(chunk: ArrayBuffer): void {
    if (this.stopped) return;
    const bytes = new Uint8Array(this.pending.length + chunk.byteLength);
    bytes.set(this.pending);
    bytes.set(new Uint8Array(chunk), this.pending.length);
    let offset = 0;
    if (this.rate === 0) {
      if (bytes.length < HEADER_BYTES) {
        this.pending = bytes;
        return;
      }
      const view = new DataView(bytes.buffer);
      this.rate = view.getUint32(24, true) || 32000;
      offset = HEADER_BYTES;
    }
    const frames = Math.floor((bytes.length - offset) / 2);
    this.pending = bytes.slice(offset + frames * 2);
    if (frames > 0) this.schedule(new DataView(bytes.buffer, offset, frames * 2), frames);
  }

  /** No more chunks: `done` resolves after the scheduled audio. */
  end(): void {
    this.ended = true;
    // Nothing scheduled, or everything already played before the stream closed.
    if (this.sources.length === 0 || this.ctx.currentTime >= this.next) this.finish();
  }

  stop(): void {
    this.stopped = true;
    for (const s of this.sources) {
      try {
        s.stop();
      } catch {
        // not started yet
      }
    }
    this.finish();
  }

  private schedule(pcm: DataView, frames: number): void {
    const buffer = this.ctx.createBuffer(1, frames, this.rate);
    const data = buffer.getChannelData(0);
    for (let i = 0; i < frames; i++) data[i] = pcm.getInt16(i * 2, true) / 32768;
    const source = this.ctx.createBufferSource();
    source.buffer = buffer;
    source.connect(this.out);

    const first = this.sources.length === 0;
    this.next = Math.max(this.next, this.ctx.currentTime + (first ? START_LEAD_S : 0.01));
    source.start(this.next);
    if (first) this.onStart(Math.max(0, (this.next - this.ctx.currentTime) * 1000));
    this.next += buffer.duration;

    this.sources.push(source);
    source.onended = () => {
      if (this.ended && source === this.sources[this.sources.length - 1]) this.finish();
    };
  }

  private finish(): void {
    this.onFinish();
    this.resolveDone();
  }
}
