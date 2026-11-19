// Her voice: each spoken line's JP text is synthesized by the local GPT-SoVITS server (via the
// Rust core) as soon as it arrives, then the lines play in order with lip-sync while the bubble
// reveals the matching EN subtitle. Any failure falls back to a silent subtitle.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Live2DModel } from "pixi-live2d-display-lipsyncpatch/cubism4";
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
  speak: (text: string) => invoke<ArrayBuffer>("tts_speak", { text }),
};

/** Longest wait for one line's audio (the first one may include loading the model). */
const AUDIO_TIMEOUT_MS = 45_000;

/** A spoken line, or a mood change that takes effect right before the next line. */
type Item =
  | { kind: "line"; line: Say; audio: Promise<ArrayBuffer | null> | null }
  | { kind: "mood"; mood: string };

export class Voice {
  private queue: Item[] = [];
  private running = false;
  private generation = 0;
  private idleCallbacks: (() => void)[] = [];
  /** Applies a mood (expression/face/motion) at the moment its line starts. */
  onMood: (mood: string) => void = () => {};

  private constructor(
    private readonly model: Live2DModel,
    private readonly bubble: Bubble,
    public settings: TtsSettings,
  ) {}

  static async create(model: Live2DModel, bubble: Bubble): Promise<Voice> {
    const voice = new Voice(model, bubble, await tts.settings());
    await listen<TtsSettings>("tts:settings", (e) => {
      voice.settings = e.payload;
      if (e.payload.muted) voice.model.stopSpeaking();
    });
    return voice;
  }

  get active(): boolean {
    return this.settings.available && !this.settings.muted;
  }

  /** Queue a line. Synthesis starts right away, so it overlaps with earlier lines playing. */
  speak(line: Say): void {
    const jp = line.jp?.trim();
    const audio = this.active && jp
      ? tts.speak(jp).catch((err) => {
          console.warn("[voice]", err);
          return null;
        })
      : null;
    this.queue.push({ kind: "line", line, audio });
    if (!this.running) void this.pump();
  }

  /** Queue a mood change: it applies when the lines before it have been spoken. */
  mood(mood: string): void {
    this.queue.push({ kind: "mood", mood });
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
    this.model.stopSpeaking();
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
      const { line, audio } = item;
      // Waiting for the audio: show "Thinking" so she does not look stuck.
      if (audio) this.bubble.voiceLoading(true);
      const wav = audio ? await withTimeout(audio, AUDIO_TIMEOUT_MS) : null;
      this.bubble.voiceLoading(false);
      if (generation !== this.generation) return; // cleared meanwhile
      const durationMs = wav ? wavDurationMs(wav) : null;
      if (!wav || !durationMs || !this.active) {
        this.bubble.say(line); // silent subtitle at reading pace
        continue;
      }
      this.bubble.say(line, durationMs);
      await this.play(wav, durationMs);
      if (generation !== this.generation) return;
    }
    this.running = false;
    const callbacks = this.idleCallbacks;
    this.idleCallbacks = [];
    callbacks.forEach((fn) => fn());
  }

  private play(wav: ArrayBuffer, durationMs: number): Promise<void> {
    const url = URL.createObjectURL(new Blob([wav], { type: "audio/wav" }));
    return new Promise<void>((resolve) => {
      let done = false;
      const finish = () => {
        if (done) return;
        done = true;
        window.clearTimeout(guard);
        URL.revokeObjectURL(url);
        resolve();
      };
      // Never hang the queue if the audio element misbehaves.
      const guard = window.setTimeout(finish, durationMs + 3000);
      this.model
        .speak(url, {
          volume: this.settings.volume,
          resetExpression: false, // keep the mood's expression
          onFinish: finish,
          onError: (e) => {
            console.warn("[voice] playback failed", e);
            finish();
          },
        })
        .then((playing) => {
          if (!playing) finish();
        })
        .catch(finish);
    });
  }
}

function withTimeout<T>(promise: Promise<T>, ms: number): Promise<T | null> {
  return Promise.race([promise, new Promise<null>((r) => window.setTimeout(() => r(null), ms))]);
}

/** Duration of a PCM WAV from its header (`fmt ` byte rate + `data` size), or null. */
export function wavDurationMs(buf: ArrayBuffer): number | null {
  const view = new DataView(buf);
  if (buf.byteLength < 12 || view.getUint32(0, false) !== 0x52494646 /* RIFF */) return null;
  let byteRate = 0;
  let offset = 12;
  while (offset + 8 <= buf.byteLength) {
    const id = view.getUint32(offset, false);
    let size = view.getUint32(offset + 4, true);
    if (id === 0x666d7420 /* "fmt " */) byteRate = view.getUint32(offset + 16, true);
    if (id === 0x64617461 /* "data" */) {
      // Streamed WAVs may leave the size unset (0 / 0xFFFFFFFF): use what is there.
      if (size === 0 || offset + 8 + size > buf.byteLength) size = buf.byteLength - offset - 8;
      return byteRate > 0 ? (size / byteRate) * 1000 : null;
    }
    offset += 8 + size + (size & 1);
  }
  return null;
}
