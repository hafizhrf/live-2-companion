// Her voice: each spoken line's JP text is synthesized by the local GPT-SoVITS server (via the
// Rust core) and *streamed*: playback starts with the first chunk (~0.5 s), while the rest is
// still being generated. Lines play in order with lip-sync, the bubble shows the matching EN
// subtitle when its audio starts, and any failure falls back to a silent subtitle.
import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { PcmPlayer } from "./audio";
import type { Say } from "./brain";
import type { Bubble } from "./bubble";

export interface TtsSettings {
  /** A voice is configured; otherwise everything is silent subtitles. */
  available: boolean;
  volume: number;
  muted: boolean;
}

export const tts = {
  settings: () => invoke<TtsSettings>("tts_settings"),
  set: (change: { volume?: number; muted?: boolean }) => invoke<TtsSettings>("tts_set", change),
};

/** Longest wait for a line's first audio (the first one may include loading the model). */
const FIRST_AUDIO_TIMEOUT_MS = 45_000;
/** Without a voice she still "talks": this long per character of the subtitle… */
const SILENT_MS_PER_CHAR = 65;
const SILENT_MIN_MS = 800;
const SILENT_MAX_MS = 9000;
/** …and pauses this long before the next line, so it can be read. */
const SILENT_GAP_MS = 900;
/** Bytes of the streamed WAV header; anything beyond it is audio. */
const HEADER_BYTES = 44;
/** A breath between two voiced lines, so sentences don't run into each other. */
const LINE_GAP_MS = 450;
/** Longest wait, after the stream ended, for chunks still on their way to the page. */
const DELIVERY_TIMEOUT_MS = 5000;

let nextStreamId = 1;

/** One line's audio stream from the core; chunks are kept so playback can start any time. */
class Download {
  readonly id = nextStreamId++;
  readonly chunks: ArrayBuffer[] = [];
  bytes = 0;
  finished = false;
  private wake: (() => void)[] = [];

  /** `cache`: a ready-made line, kept on disk after its first synthesis. */
  constructor(
    private readonly text: string,
    private readonly cache = false,
  ) {}

  /** Runs the stream to completion (never rejects). */
  async run(): Promise<void> {
    const channel = new Channel<ArrayBuffer>((chunk) => {
      const first = !this.hasAudio;
      this.chunks.push(chunk);
      this.bytes += chunk.byteLength;
      if (first && this.hasAudio) void invoke("usage_mark", { stage: "audio" }); // latency meter
      this.notify();
    });
    try {
      const total = await invoke<number>("tts_stream", { id: this.id, text: this.text, channel, cache: this.cache });
      // The command can return before its larger chunks arrive (a line read from disk is sent
      // all at once): without this wait the line looked silent and showed only its subtitle.
      const deadline = performance.now() + DELIVERY_TIMEOUT_MS;
      while (this.bytes < total && performance.now() < deadline) {
        await Promise.race([this.changed(), sleep(deadline - performance.now())]);
      }
    } catch (err) {
      console.warn("[voice]", err);
    }
    this.finished = true;
    this.notify();
  }

  get hasAudio(): boolean {
    return this.bytes > HEADER_BYTES;
  }

  /** Resolves on the next chunk or the end of the stream. */
  changed(): Promise<void> {
    return new Promise((r) => this.wake.push(r));
  }

  private notify(): void {
    const wake = this.wake;
    this.wake = [];
    wake.forEach((r) => r());
  }
}

/**
 * Lip-sync without audio (voice off or muted): a syllable-like rhythm for as long as she "says"
 * a line, so she still moves her mouth while the subtitle appears.
 */
class SilentMouth {
  private until = 0;
  private mouth = 0;
  private target = 0;
  private nextSyllable = 0;

  speak(ms: number): void {
    this.until = performance.now() + ms;
  }

  stop(): void {
    this.until = 0;
  }

  /** Mouth openness 0..1 (call once per frame). */
  value(): number {
    const now = performance.now();
    if (now >= this.until) {
      this.target = 0;
    } else if (now >= this.nextSyllable) {
      // A syllable every ~90–170 ms, now and then a short close (consonants, word gaps).
      this.target = Math.random() < 0.2 ? 0.05 : 0.35 + Math.random() * 0.55;
      this.nextSyllable = now + 90 + Math.random() * 80;
    }
    // Open fast, close a little slower (like the audio-driven mouth).
    this.mouth += (this.target - this.mouth) * (this.target > this.mouth ? 0.5 : 0.35);
    return this.mouth;
  }
}

/**
 * A spoken line, a mood change that takes effect right before the next line, a beat of
 * silence, or an action (a mini-game) that starts once everything before it was said.
 */
type Item =
  | { kind: "line"; line: Say; download: Download | null }
  | { kind: "mood"; mood: string }
  | { kind: "pause"; ms: number }
  | { kind: "action"; run: () => void };

export class Voice {
  private queue: Item[] = [];
  private running = false;
  private generation = 0;
  private idleCallbacks: (() => void)[] = [];
  /** Streams run one after another (the engine works on one sentence at a time anyway). */
  private downloads: Promise<void> = Promise.resolve();
  private readonly player = new PcmPlayer();
  private readonly silent = new SilentMouth();
  /** Learned speaking rate, to pace the subtitle before a line's total length is known. */
  private msPerChar = 170;
  /** Applies a mood (expression/face/motion) at the moment its line starts. */
  onMood: (mood: string) => void = () => {};

  private constructor(
    private readonly bubble: Bubble,
    public settings: TtsSettings,
  ) {}

  static async create(bubble: Bubble): Promise<Voice> {
    const voice = new Voice(bubble, await tts.settings());
    await listen<TtsSettings>("tts:settings", (e) => {
      voice.settings = e.payload;
      voice.player.setVolume(e.payload.volume);
      if (e.payload.muted) voice.player.stopAll();
    });
    return voice;
  }

  get active(): boolean {
    return this.settings.available && !this.settings.muted;
  }

  /** Mouth openness 0..1 for lip-sync (call once per frame). */
  mouthOpen(): number {
    return Math.max(this.player.mouthOpen(), this.silent.value());
  }

  /**
   * Queue a line. Its stream starts as soon as the previous line's stream has finished.
   * `cache`: a ready-made line (fixed text): its voice is kept on disk after the first time.
   */
  speak(line: Say, cache = false): void {
    const jp = line.jp?.trim();
    let download: Download | null = null;
    if (this.active && jp) {
      const dl = new Download(jp, cache);
      download = dl;
      this.downloads = this.downloads.then(() => dl.run());
    }
    this.queue.push({ kind: "line", line, download });
    if (!this.running) void this.pump();
  }

  /** Queue a mood change: it applies when the lines before it have been spoken. */
  mood(mood: string): void {
    this.queue.push({ kind: "mood", mood });
    if (!this.running) void this.pump();
  }

  /** Queue a beat of silence between lines (the next line waits). */
  pause(ms: number): void {
    this.queue.push({ kind: "pause", ms });
    if (!this.running) void this.pump();
  }

  /** Queue an action: it runs when the lines before it have been spoken (and played). */
  afterLines(run: () => void): void {
    this.queue.push({ kind: "action", run });
    if (!this.running) void this.pump();
  }

  /** Run `fn` once every queued line has been handed to the bubble (now, if idle). */
  whenDone(fn: () => void): void {
    if (!this.running && this.queue.length === 0) fn();
    else this.idleCallbacks.push(fn);
  }

  clear(): void {
    this.generation++;
    this.queue = [];
    this.idleCallbacks = [];
    this.running = false;
    void invoke("tts_cancel", { below: nextStreamId });
    this.player.stopAll();
    this.silent.stop();
  }

  private async pump(): Promise<void> {
    this.running = true;
    const generation = this.generation;
    while (this.queue.length > 0) {
      const item = this.queue.shift()!;
      if (item.kind === "mood") {
        this.onMood(item.mood);
        continue;
      }
      if (item.kind === "pause") {
        await sleep(item.ms);
        if (generation !== this.generation) return;
        continue;
      }
      if (item.kind === "action") {
        item.run();
        continue;
      }
      const voiced = await this.playLine(item.line, item.download, generation);
      if (generation !== this.generation) return; // cleared meanwhile
      // A breath before the next voiced line (an explicit `@pause` replaces it).
      const next = this.queue.find((i) => i.kind !== "mood");
      if (voiced && next?.kind === "line") {
        await sleep(LINE_GAP_MS);
        if (generation !== this.generation) return;
      }
    }
    this.running = false;
    const callbacks = this.idleCallbacks;
    this.idleCallbacks = [];
    callbacks.forEach((fn) => fn());
  }

  /** Play (or show) one line; true when it was heard (audio played to the end). */
  private async playLine(line: Say, dl: Download | null, generation: number): Promise<boolean> {
    if (dl && !dl.hasAudio && !dl.finished) {
      // Waiting for the first audio: show "Thinking" so she does not look stuck.
      this.bubble.voiceLoading(true);
      const deadline = performance.now() + FIRST_AUDIO_TIMEOUT_MS;
      while (!dl.hasAudio && !dl.finished && performance.now() < deadline) {
        await Promise.race([dl.changed(), sleep(deadline - performance.now())]);
        if (generation !== this.generation) break;
      }
      this.bubble.voiceLoading(false);
    }
    if (generation !== this.generation) return false;
    if (!this.active) {
      await this.saySilently(line, generation); // paces itself, gap included
      return false;
    }
    if (!dl || !dl.hasAudio) {
      this.bubble.say(line); // the voice is on but this line has no audio: subtitle only
      return false;
    }

    const jpChars = Math.max((line.jp ?? "").length, 1);
    const pcm = this.player.begin(this.settings.volume);
    const started = performance.now();
    pcm.onStart = (delayMs) => {
      window.setTimeout(() => {
        if (generation !== this.generation) return;
        this.bubble.say(line, jpChars * this.msPerChar);
        void invoke("usage_mark", { stage: "playback" }); // latency meter
      }, delayMs);
    };
    let fed = 0;
    const feed = () => {
      while (fed < dl.chunks.length) pcm.push(dl.chunks[fed++]);
    };
    feed();
    while (!dl.finished) {
      await dl.changed();
      if (generation !== this.generation) {
        pcm.stop();
        return false;
      }
      feed();
    }
    feed();
    pcm.end();
    await pcm.done;
    // She finished saying it: the bubble closes soon (if nothing follows).
    if (generation === this.generation) this.bubble.heard(line.en);
    // Learn her pace from this line for the next subtitle (smoothed).
    const ms = performance.now() - started;
    if (generation === this.generation && ms > 500) this.msPerChar += (ms / jpChars - this.msPerChar) * 0.3;
    return generation === this.generation;
  }

  /** Resolves once everything queued so far has been said (and heard). */
  spoken(): Promise<void> {
    return new Promise((resolve) => this.afterLines(resolve));
  }

  /**
   * Voice off or muted: she still "says" the line. The subtitle is revealed over a speaking
   * time, her mouth moves meanwhile, and the next line (with its mood) waits until she is done,
   * just like with audio.
   */
  private async saySilently(line: Say, generation: number): Promise<void> {
    const text = line.en.trim();
    if (!text) return;
    const speakMs = Math.min(Math.max(text.length * SILENT_MS_PER_CHAR, SILENT_MIN_MS), SILENT_MAX_MS);
    this.bubble.say(line, speakMs);
    // *Roleplay actions* are narration, not speech: no mouth movement for those alone.
    if (text.replace(/\*[^*]+\*/g, "").trim()) this.silent.speak(speakMs);
    await sleep(speakMs + SILENT_GAP_MS);
    if (generation !== this.generation) this.silent.stop();
  }
}

function sleep(ms: number): Promise<void> {
  return new Promise((r) => window.setTimeout(r, Math.max(0, ms)));
}
