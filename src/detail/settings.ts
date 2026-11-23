// Settings tab of the conversation window. Every control saves on change (a partial config patch)
// and the core applies it right away: hotkeys re-register, Claude restarts with new models, the
// voice engine restarts with a new setup, the widget updates its FPS/size/pillow live.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { claudeRow, type ClaudeStatus } from "./welcome";

/** The parts of config.json the settings touch (camelCase, as stored). */
interface Config {
  window: { height: number };
  hotkeys: { gamingMode: string; chat: string; look: string; snip: string; translate: string; pushToTalk: string; dictate: string };
  gaming: { autoDetect: boolean; anyFullscreen: boolean; gameExes: string[]; ignoreExes: string[] };
  render: { maxFps: number; props: Record<string, boolean> };
  brain: {
    fastModel: string;
    fastEffort: string;
    deepModel: string;
    deepEffort: string;
    addDirs: string[];
    idleTimeoutMins: number;
    askPermission: boolean;
    rotateIdleMins: number;
    rotatePromptTokens: number;
    language: "en" | "id" | "auto";
    dailyBudgetUsd: number;
    answerCache: boolean;
  };
  tts: {
    enabled: boolean;
    engineDir: string | null;
    refAudio: string | null;
    refText: string;
    streamingMode: number;
    volume: number;
    muted: boolean;
    params: Record<string, unknown>;
  };
  idle: {
    enabled: boolean;
    minMinutes: number;
    maxMinutes: number;
    greetOnStart: boolean;
    greetSource: RemarkSource;
    chatterSource: RemarkSource;
  };
  palette: { position: "top" | "bottom" };
  spotify: { clientId: string };
  translate: { model: string; language: string };
  listen: { enabled: boolean; model: string; language: string };
}

type RemarkSource = "ready" | "ai" | "aiScreen";
const REMARK_SOURCES = [
  { value: "ready", label: "Ready-made lines (free)" },
  { value: "ai", label: "AI, no screenshot" },
  { value: "aiScreen", label: "AI with a screenshot (costs most)" },
];

interface SettingsView {
  config: Config;
  version: string;
  configDir: string;
  dev: boolean;
  autostart: boolean;
}

type Patch = Record<string, unknown>;

type Row =
  | { kind: "toggle"; label: string; desc?: string; get: (c: Config) => boolean; set: (v: boolean) => Patch }
  | { kind: "autostart"; label: string; desc?: string }
  | {
      kind: "slider";
      label: string;
      desc?: string;
      min: number;
      max: number;
      step: number;
      format: (v: number) => string;
      get: (c: Config) => number;
      set: (v: number) => Patch;
    }
  | { kind: "number"; label: string; desc?: string; min: number; max: number; unit: string; get: (c: Config) => number; set: (v: number) => Patch }
  | { kind: "choice"; label: string; desc?: string; options: { value: string; label: string }[]; get: (c: Config) => string; set: (v: string) => Patch }
  | { kind: "text"; label: string; desc?: string; placeholder?: string; mono?: boolean; get: (c: Config) => string; set: (v: string) => Patch }
  | { kind: "list"; label: string; desc?: string; placeholder?: string; get: (c: Config) => string[]; set: (v: string[]) => Patch }
  | { kind: "shortcut"; label: string; desc?: string; get: (c: Config) => string; set: (v: string) => Patch }
  | { kind: "buttons"; label: string; desc?: string; buttons: { label: string; run: () => Promise<unknown> }[] }
  | { kind: "engine"; label: string }
  | { kind: "ears"; label: string }
  | { kind: "claude" }
  | { kind: "usage" }
  | { kind: "spotify" }
  | { kind: "memory" };

/** Usage meter (usage.rs): today's totals and the latest turns. */
interface UsageTotals {
  turns: number;
  prompt: number;
  cacheRead: number;
  output: number;
  costUsd: number;
}
interface UsageTurn {
  ts: number;
  job: string;
  backend: string;
  model: string;
  input: number;
  cacheRead: number;
  cacheWrite: number;
  output: number;
  costUsd: number;
  totalMs: number;
  firstTokenMs: number | null;
  firstLineMs: number | null;
  firstAudioMs: number | null;
  playbackMs: number | null;
  error: boolean;
}
interface UsageSummary {
  today: UsageTotals;
  byJob: Record<string, UsageTotals>;
  byModel: Record<string, UsageTotals>;
  recent: UsageTurn[];
}

/** Voice engine install state (voice_setup.rs). */
interface EngineState {
  phase: "idle" | "checking" | "downloading" | "extracting" | "ready" | "error" | "unsupported";
  received: number;
  total: number;
  message: string | null;
  gpu: string | null;
  engineDir: string;
}

/** Voice input ("her ears") setup state (listen.rs). */
interface EarsState {
  phase: "missing" | "downloading" | "ready" | "error";
  percent: number;
  message: string | null;
  downloadMb: number;
  model: string;
}

interface Section {
  title: string;
  rows: Row[];
}

const isMac = navigator.userAgent.includes("Mac");
const EFFORTS = [
  { value: "", label: "Default" },
  { value: "low", label: "Low" },
  { value: "medium", label: "Medium" },
  { value: "high", label: "High" },
];
const open = (what: string) => invoke("settings_open", { what });

const SECTIONS: Section[] = [
  {
    title: "General",
    rows: [
      { kind: "autostart", label: "Start with Windows", desc: "Huohuo appears when you log in." },
      {
        kind: "toggle",
        label: "Greet me when she starts",
        desc: "A hello that fits the time of day and how long you were away.",
        get: (c) => c.idle.greetOnStart,
        set: (v) => ({ idle: { greetOnStart: v } }),
      },
      {
        kind: "choice",
        label: "Greeting written by",
        desc: "Ready-made lines cost nothing and their voice is cached; AI ones use your Claude limits.",
        options: REMARK_SOURCES,
        get: (c) => c.idle.greetSource,
        set: (v) => ({ idle: { greetSource: v } }),
      },
      {
        kind: "toggle",
        label: "Idle chatter",
        desc: "Now and then she says something on her own while you are at the PC.",
        get: (c) => c.idle.enabled,
        set: (v) => ({ idle: { enabled: v } }),
      },
      {
        kind: "choice",
        label: "Chatter written by",
        desc: "Ready-made lines fit the time and the app you are in. AI with a screenshot lets her react to your screen, and costs the most.",
        options: REMARK_SOURCES,
        get: (c) => c.idle.chatterSource,
        set: (v) => ({ idle: { chatterSource: v } }),
      },
      {
        kind: "number",
        label: "Chatter after",
        desc: "Minutes of quiet before she says something.",
        min: 5,
        max: 240,
        unit: "min",
        get: (c) => c.idle.minMinutes,
        set: (v) => ({ idle: { minMinutes: v, maxMinutes: v } }),
      },
    ],
  },
  {
    title: "Gaming Mode",
    rows: [
      {
        kind: "toggle",
        label: "Hibernate during games",
        desc: "She frees all RAM and GPU while a game runs, and comes back after it closes.",
        get: (c) => c.gaming.autoDetect,
        set: (v) => ({ gaming: { autoDetect: v } }),
      },
      {
        kind: "toggle",
        label: "Any fullscreen app counts",
        desc: "Off: only the games listed below.",
        get: (c) => c.gaming.anyFullscreen,
        set: (v) => ({ gaming: { anyFullscreen: v } }),
      },
      {
        kind: "list",
        label: "Games",
        desc: "Executable names, one per line.",
        placeholder: "valorant.exe",
        get: (c) => c.gaming.gameExes,
        set: (v) => ({ gaming: { gameExes: v } }),
      },
      {
        kind: "list",
        label: "Never counts as a game",
        desc: "Fullscreen tools like screenshot or recording apps.",
        get: (c) => c.gaming.ignoreExes,
        set: (v) => ({ gaming: { ignoreExes: v } }),
      },
    ],
  },
  {
    title: "Claude",
    rows: [
      { kind: "claude" },
      {
        kind: "choice",
        label: "Conversation language",
        desc: "What she writes: subtitles, details and her ready-made lines. Her voice stays Japanese. Auto answers in the language you wrote in. Changing it starts a fresh session (her memory stays).",
        options: [
          { value: "en", label: "English" },
          { value: "id", label: "Bahasa Indonesia" },
          { value: "auto", label: "Auto" },
        ],
        get: (c) => c.brain.language,
        set: (v) => ({ brain: { language: v } }),
      },
      {
        kind: "text",
        label: "Fast model",
        desc: "haiku, sonnet, opus or a full model id.",
        placeholder: "haiku",
        mono: true,
        get: (c) => c.brain.fastModel,
        set: (v) => ({ brain: { fastModel: v.trim() || "haiku" } }),
      },
      { kind: "choice", label: "Fast effort", options: EFFORTS, get: (c) => c.brain.fastEffort, set: (v) => ({ brain: { fastEffort: v } }) },
      {
        kind: "text",
        label: "Deep model",
        placeholder: "opus",
        mono: true,
        get: (c) => c.brain.deepModel,
        set: (v) => ({ brain: { deepModel: v.trim() || "opus" } }),
      },
      { kind: "choice", label: "Deep effort", options: EFFORTS, get: (c) => c.brain.deepEffort, set: (v) => ({ brain: { deepEffort: v } }) },
      {
        kind: "toggle",
        label: "Ask before blocked actions",
        desc: "Shows Allow / Deny for anything your laptop access does not cover. Off: she just can't. Deleting stays blocked either way in Assistant.",
        get: (c) => c.brain.askPermission,
        set: (v) => ({ brain: { askPermission: v } }),
      },
      {
        kind: "list",
        label: "Extra folders",
        desc: "Besides your home folder, one per line.",
        placeholder: "D:\\Projects",
        get: (c) => c.brain.addDirs,
        set: (v) => ({ brain: { addDirs: v } }),
      },
      {
        kind: "number",
        label: "Rest after",
        desc: "Stop Claude after this much quiet to save memory (0 = never). Your chat continues.",
        min: 0,
        max: 240,
        unit: "min",
        get: (c) => c.brain.idleTimeoutMins,
        set: (v) => ({ brain: { idleTimeoutMins: v } }),
      },
      {
        kind: "number",
        label: "Fresh session after",
        desc: "When you come back after this long (or restart the app), she starts a new Claude session with a short memory brief instead of resending the whole history. 0 = never.",
        min: 0,
        max: 1440,
        unit: "min",
        get: (c) => c.brain.rotateIdleMins,
        set: (v) => ({ brain: { rotateIdleMins: v } }),
      },
      {
        kind: "number",
        label: "…or when a turn sends more than",
        desc: "Thousands of tokens. Smaller keeps your Claude limits longer; she can still search everything she has heard.",
        min: 0,
        max: 500,
        unit: "k",
        get: (c) => Math.round(c.brain.rotatePromptTokens / 1000),
        set: (v) => ({ brain: { rotatePromptTokens: v * 1000 } }),
      },
      {
        kind: "choice",
        label: "Daily budget",
        desc: "A soft cap on today's Claude use (list prices, see Usage). Past it she answers with the fast model and uses ready-made remarks until tomorrow.",
        options: [
          { value: "0", label: "Off" },
          { value: "0.5", label: "$0.50" },
          { value: "1", label: "$1" },
          { value: "2", label: "$2" },
          { value: "5", label: "$5" },
          { value: "10", label: "$10" },
        ],
        get: (c) => String(c.brain.dailyBudgetUsd),
        set: (v) => ({ brain: { dailyBudgetUsd: Number(v) } }),
      },
      {
        kind: "toggle",
        label: "Reuse answers",
        desc: "The exact same general question (\"what is a monad?\") gets her saved answer instead of asking Claude again, for a week. Never for personal, screen, laptop or time-sensitive questions. Ask again right away for a fresh answer.",
        get: (c) => c.brain.answerCache,
        set: (v) => ({ brain: { answerCache: v } }),
      },
    ],
  },
  {
    title: "Memory",
    rows: [{ kind: "memory" }],
  },
  {
    title: "Voice",
    rows: [
      { kind: "engine", label: "Voice engine" },
      { kind: "toggle", label: "Voice", desc: "Off: silent subtitles only.", get: (c) => c.tts.enabled, set: (v) => ({ tts: { enabled: v } }) },
      { kind: "toggle", label: "Mute", get: (c) => c.tts.muted, set: (v) => ({ tts: { muted: v } }) },
      {
        kind: "slider",
        label: "Volume",
        min: 0,
        max: 100,
        step: 5,
        format: (v) => `${v}%`,
        get: (c) => Math.round(c.tts.volume * 100),
        set: (v) => ({ tts: { volume: v / 100 } }),
      },
      {
        kind: "choice",
        label: "Response speed",
        desc: "How soon she starts talking vs. how polished it sounds.",
        options: [
          { value: "0", label: "Best quality" },
          { value: "2", label: "Balanced" },
          { value: "3", label: "Fastest" },
        ],
        get: (c) => String(c.tts.streamingMode === 1 ? 0 : c.tts.streamingMode),
        set: (v) => ({ tts: { streamingMode: Number(v) } }),
      },
      {
        kind: "slider",
        label: "Speaking speed",
        min: 0.8,
        max: 1.3,
        step: 0.05,
        format: (v) => `${v.toFixed(2)}×`,
        get: (c) => Number(c.tts.params.speed_factor ?? 1),
        set: (v) => ({ tts: { params: { speed_factor: Number(v.toFixed(2)) } } }),
      },
      {
        kind: "text",
        label: "GPT-SoVITS folder",
        desc: "Leave empty for the default (installed automatically).",
        placeholder: "Default",
        mono: true,
        get: (c) => c.tts.engineDir ?? "",
        set: (v) => ({ tts: { engineDir: v.trim() || null } }),
      },
      {
        kind: "text",
        label: "Reference clip",
        desc: "3–10 s of her voice (WAV). Empty: the clip that comes with the app.",
        placeholder: "Bundled clip",
        mono: true,
        get: (c) => c.tts.refAudio ?? "",
        set: (v) => ({ tts: { refAudio: v.trim() || null } }),
      },
      {
        kind: "text",
        label: "Clip transcript",
        desc: "Exactly what is said in the clip.",
        get: (c) => c.tts.refText,
        set: (v) => ({ tts: { refText: v.trim() } }),
      },
      {
        kind: "buttons",
        label: "Check",
        buttons: [
          { label: "Test voice", run: () => invoke("voice_test") },
          { label: "Open voice log", run: () => open("ttsLog") },
        ],
      },
    ],
  },
  {
    title: "Appearance",
    rows: [
      {
        kind: "slider",
        label: "Size",
        desc: "Also: Ctrl + scroll over her.",
        min: 240,
        max: 1200,
        step: 20,
        format: (v) => `${v}px`,
        get: (c) => c.window.height,
        set: (v) => ({ window: { height: v } }),
      },
      {
        kind: "choice",
        label: "Ask palette",
        desc: "Where the Ctrl+Shift+Space box opens.",
        options: [
          { value: "top", label: "Top" },
          { value: "bottom", label: "Bottom" },
        ],
        get: (c) => c.palette.position,
        set: (v) => ({ palette: { position: v } }),
      },
      {
        kind: "choice",
        label: "Frame rate",
        desc: "Lower saves battery.",
        options: [
          { value: "24", label: "24 fps" },
          { value: "30", label: "30 fps" },
          { value: "60", label: "60 fps" },
        ],
        get: (c) => String(c.render.maxFps),
        set: (v) => ({ render: { maxFps: Number(v) } }),
      },
      {
        kind: "toggle",
        label: "Show pillow",
        get: (c) => c.render.props.pillow ?? false,
        set: (v) => ({ render: { props: { pillow: v } } }),
      },
    ],
  },
  {
    title: "Shortcuts",
    rows: [
      { kind: "shortcut", label: "Ask Huohuo", get: (c) => c.hotkeys.chat, set: (v) => ({ hotkeys: { chat: v } }) },
      { kind: "shortcut", label: "Show her your screen", get: (c) => c.hotkeys.look, set: (v) => ({ hotkeys: { look: v } }) },
      {
        kind: "shortcut",
        label: "Snip an area",
        desc: "Select part of the screen, then add context before sending.",
        get: (c) => c.hotkeys.snip,
        set: (v) => ({ hotkeys: { snip: v } }),
      },
      {
        kind: "shortcut",
        label: "Talk to her (hold)",
        desc: "Hold, speak, let go: she hears it like a typed message.",
        get: (c) => c.hotkeys.pushToTalk,
        set: (v) => ({ hotkeys: { pushToTalk: v } }),
      },
      {
        kind: "shortcut",
        label: "Type by voice (hold)",
        desc: "Hold, speak, let go: she types it where your cursor is, without pressing Enter. On macOS she needs Accessibility permission the first time.",
        get: (c) => c.hotkeys.dictate,
        set: (v) => ({ hotkeys: { dictate: v } }),
      },
      {
        kind: "shortcut",
        label: "Translate an area",
        desc: "Select text (manga, a game…) and she covers it with a translation. Press again for the next page; Esc closes it.",
        get: (c) => c.hotkeys.translate,
        set: (v) => ({ hotkeys: { translate: v } }),
      },
      { kind: "shortcut", label: "Gaming Mode / Hide", get: (c) => c.hotkeys.gamingMode, set: (v) => ({ hotkeys: { gamingMode: v } }) },
    ],
  },
  {
    title: "Voice input",
    rows: [
      {
        kind: "toggle",
        label: "Talk with the microphone",
        desc: "Speech is turned into text on this computer (Whisper); nothing is uploaded.",
        get: (c) => c.listen.enabled,
        set: (v) => ({ listen: { enabled: v } }),
      },
      { kind: "ears", label: "Her ears" },
      {
        kind: "choice",
        label: "Speech model",
        desc: "Bigger understands more but takes longer. Small suits a GPU; Base is fine on a laptop CPU.",
        options: [
          { value: "tiny", label: "Tiny (75 MB)" },
          { value: "base", label: "Base (142 MB)" },
          { value: "small", label: "Small (466 MB)" },
          { value: "medium", label: "Medium (1.5 GB)" },
        ],
        get: (c) => c.listen.model,
        set: (v) => ({ listen: { model: v } }),
      },
      {
        kind: "choice",
        label: "You speak",
        options: [
          { value: "auto", label: "Detect automatically" },
          { value: "id", label: "Indonesian" },
          { value: "en", label: "English" },
          { value: "ja", label: "Japanese" },
        ],
        get: (c) => c.listen.language,
        set: (v) => ({ listen: { language: v } }),
      },
    ],
  },
  {
    title: "Translate",
    rows: [
      {
        kind: "choice",
        label: "Model",
        desc: "Sonnet reads manga and handwriting well (a page costs about as much as a short chat). Haiku is cheaper but misses more.",
        options: [
          { value: "sonnet", label: "Sonnet" },
          { value: "haiku", label: "Haiku" },
          { value: "opus", label: "Opus" },
        ],
        get: (c) => c.translate.model,
        set: (v) => ({ translate: { model: v } }),
      },
      {
        kind: "choice",
        label: "Translate into",
        options: [
          { value: "English", label: "English" },
          { value: "Indonesian", label: "Indonesian" },
        ],
        get: (c) => c.translate.language,
        set: (v) => ({ translate: { language: v } }),
      },
    ],
  },
  { title: "Spotify", rows: [{ kind: "spotify" }] },
  { title: "Usage", rows: [{ kind: "usage" }] },
];

// ---------------------------------------------------------------- rendering

let view: SettingsView | null = null;
let engine: EngineState | null = null;
let ears: EarsState | null = null;
let claude: ClaudeStatus | null = null;
let usage: UsageSummary | null = null;
let spotify: { connected: boolean; callback: string } | null = null;
let spotifyBusy = false;

async function loadSpotify(): Promise<void> {
  spotify = await invoke<{ connected: boolean; callback: string }>("spotify_status").catch(() => null);
}

/** Spotify: the Client ID of the user's own app, and connect / disconnect (login in the browser). */
function spotifyRows(c: Config): HTMLElement[] {
  const idRow = el("div", "row wide");
  const idText = el("div", "row-text");
  idText.append(
    el("div", "row-label", "Client ID"),
    el(
      "div",
      "row-desc",
      `From your app in the Spotify Developer Dashboard (Web API). Its Redirect URI must be ${spotify?.callback ?? "http://127.0.0.1:43821/callback"}. Your login is kept in the system's credential store, never in a file.`,
    ),
  );
  const input = el("input", "text-input mono");
  input.value = c.spotify.clientId;
  input.placeholder = "32 letters and digits";
  input.spellcheck = false;
  input.addEventListener("change", () => void save({ spotify: { clientId: input.value.trim() } }));
  idRow.append(idText, input);

  const conn = el("div", "row");
  const text = el("div", "row-text");
  const on = spotify?.connected ?? false;
  text.append(
    el("div", "row-label", on ? "Connected" : "Not connected"),
    el("div", "row-desc", on ? "She can search and play songs on your Spotify." : "Opens Spotify in your browser to allow Huohuo."),
  );
  const btn = el("button", on ? "btn" : "btn allow", spotifyBusy ? "Waiting for the browser…" : on ? "Disconnect" : "Connect");
  btn.disabled = spotifyBusy;
  btn.addEventListener("click", async () => {
    spotifyBusy = !on;
    render();
    try {
      if (on) await invoke("spotify_disconnect");
      else await invoke("spotify_connect", { clientId: input.value.trim() });
      toast(on ? "Disconnected" : "Spotify connected!");
    } catch (err) {
      toast(String(err), true);
    }
    spotifyBusy = false;
    await loadSpotify();
    render();
  });
  conn.append(text, btn);
  return [idRow, conn];
}

/** Settings → Memory (settings.rs memory_*). */
interface MemoryOverview {
  user: string[];
  notes: string[];
  userLimit: number;
  notesLimit: number;
  messages: number;
  answers: number;
  bytes: number;
}
let memory: MemoryOverview | null = null;

async function loadMemory(): Promise<void> {
  memory = await invoke<MemoryOverview>("memory_overview").catch(() => null);
}

function memoryRows(): HTMLElement[] {
  const m = memory;
  if (!m) return [];
  const kb = (n: number) => (n >= 1e6 ? `${(n / 1e6).toFixed(1)} MB` : `${Math.max(1, Math.round(n / 1e3))} KB`);
  const action = (label: string, run: () => Promise<void>, primary = false) => {
    const b = el("button", primary ? "btn allow" : "btn", label);
    b.addEventListener("click", () => void run().catch((err) => toast(String(err), true)));
    return b;
  };

  const top = el("div", "row");
  const text = el("div", "row-text");
  text.append(
    el("div", "row-label", `${m.messages} message${m.messages === 1 ? "" : "s"} remembered (${kb(m.bytes)})`),
    el("div", "row-desc", `Everything said, searchable by her, only on this computer. ${m.answers} saved answer${m.answers === 1 ? "" : "s"}.`),
  );
  const buttons = el("div", "buttons");
  buttons.append(
    action("Export…", async () => {
      const path = await invoke<string | null>("memory_export");
      if (path) toast(`Saved to ${path}`);
    }),
    action("Open folder", () => open("memory").then(() => {})),
    action("Clear saved answers", async () => {
      memory = await invoke<MemoryOverview>("memory_clear_answers");
      toast("Saved answers cleared");
      render();
    }),
  );
  top.append(text, buttons);

  const noteRows = (file: "user" | "notes", title: string, list: string[], limit: number) => {
    const row = el("div", "row wide");
    const head = el("div", "row-text");
    const used = list.join("\n§\n").length;
    head.append(
      el("div", "row-label", title),
      el("div", "row-desc", `${used} / ${limit} characters. She writes these herself; edits apply from her next session.`),
    );
    const store = async (entries: string[]) => {
      try {
        memory = await invoke<MemoryOverview>("memory_set_entries", { file, entries });
        toast("Saved");
      } catch (err) {
        toast(String(err), true);
      }
      render();
    };
    const box = el("div", "mem-list");
    list.forEach((entry, i) => {
      const line = el("div", "mem-entry");
      const input = el("input", "text-input");
      input.value = entry;
      input.spellcheck = false;
      input.addEventListener("change", () => void store(list.map((e, j) => (j === i ? input.value : e))));
      input.addEventListener("keydown", (e) => {
        if (e.key === "Enter") input.blur();
      });
      const del = el("button", "btn", "Delete");
      del.addEventListener("click", () => void store(list.filter((_, j) => j !== i)));
      line.append(input, del);
      box.append(line);
    });
    const add = el("input", "text-input");
    add.placeholder = list.length ? "Add an entry…" : "Nothing yet. Add an entry…";
    add.spellcheck = false;
    add.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && add.value.trim()) void store([...list, add.value.trim()]);
    });
    box.append(add);
    row.append(head, box);
    return row;
  };

  return [
    top,
    noteRows("user", "About you (user.md)", m.user, m.userLimit),
    noteRows("notes", "Her notes (notes.md)", m.notes, m.notesLimit),
  ];
}

/** Today's usage (since local midnight). */
async function loadUsage(): Promise<void> {
  const midnight = new Date();
  midnight.setHours(0, 0, 0, 0);
  usage = await invoke<UsageSummary>("usage_summary", { sinceMs: midnight.getTime() }).catch(() => null);
}

const JOBS: Record<string, string> = { chat: "Your questions", greeting: "Greetings", chatter: "Idle chatter" };
const tokens = (n: number) => (n >= 10_000 ? `${Math.round(n / 1000)}k` : n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n));
const dollars = (n: number) => `$${n < 0.01 && n > 0 ? n.toFixed(4) : n.toFixed(2)}`;
const secs = (ms: number | null) => (ms === null ? "–" : `${(ms / 1000).toFixed(1)} s`);

/** A small table: header row + body rows (first column left-aligned, the rest right). */
function usageTable(head: string[], rows: string[][]): HTMLElement {
  const table = el("table", "usage-table");
  const tr = el("tr");
  head.forEach((h) => tr.append(el("th", "", h)));
  table.append(tr);
  for (const row of rows) {
    const line = el("tr");
    row.forEach((cell) => line.append(el("td", "", cell)));
    table.append(line);
  }
  return table;
}

function usageRows(): HTMLElement[] {
  const refresh = el("button", "btn", "Refresh");
  refresh.addEventListener("click", () => void loadUsage().then(render));
  const top = el("div", "row");
  const text = el("div", "row-text");
  top.append(text, refresh);
  if (!usage || usage.today.turns === 0) {
    text.append(el("div", "row-label", "Today"), el("div", "row-desc", "Nothing sent to Claude yet today."));
    return [top];
  }
  const t = usage.today;
  const cached = t.prompt > 0 ? Math.round((t.cacheRead / t.prompt) * 100) : 0;
  text.append(
    el("div", "row-label", `Today: ${t.turns} turn${t.turns === 1 ? "" : "s"}, ${dollars(t.costUsd)}`),
    el(
      "div",
      "row-desc",
      `${tokens(t.prompt)} tokens sent (${cached}% read from cache), ${tokens(t.output)} written. ` +
        "Cost at API list prices; on a Claude plan it shows the share of your limits, not a bill.",
    ),
  );
  const totalsRows = (group: Record<string, UsageTotals>, name: (k: string) => string) =>
    Object.entries(group).map(([k, v]) => [name(k), String(v.turns), tokens(v.prompt), tokens(v.output), dollars(v.costUsd)]);
  const groups = el("div", "row wide");
  groups.append(
    usageTable(["Job", "Turns", "Sent", "Out", "Cost"], totalsRows(usage.byJob, (k) => JOBS[k] ?? k)),
    usageTable(["Model", "Turns", "Sent", "Out", "Cost"], totalsRows(usage.byModel, (k) => k)),
  );
  const recent = el("div", "row wide");
  const text2 = el("div", "row-text");
  text2.append(
    el("div", "row-label", "Latest turns"),
    el("div", "row-desc", "Time to her first token, first spoken line and first sound, from when the message was sent."),
  );
  recent.append(
    text2,
    usageTable(
      ["Time", "Job", "Sent", "Out", "Token", "Line", "Voice"],
      usage.recent.map((r) => [
        new Date(r.ts).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }),
        (JOBS[r.job] ?? r.job) + (r.error ? " (error)" : ""),
        tokens(r.input + r.cacheRead + r.cacheWrite),
        tokens(r.output),
        secs(r.firstTokenMs),
        secs(r.firstLineMs),
        secs(r.playbackMs),
      ]),
    ),
  );
  return [top, groups, recent];
}

async function checkClaude(): Promise<void> {
  claude = null;
  render();
  claude = await invoke<ClaudeStatus>("claude_check");
  render();
}

/** Point the app at a GPT-SoVITS folder the user already has. */
async function useExistingEngine(): Promise<void> {
  const picked = await openDialog({ directory: true, title: "Your GPT-SoVITS folder (with api_v2.py)" });
  if (typeof picked !== "string") return;
  try {
    await invoke("voice_setup_use_existing", { dir: picked });
    toast("Saved");
  } catch (err) {
    toast(String(err), true);
  }
}
let root: HTMLElement;
let toastEl: HTMLElement;
let toastTimer: number | undefined;

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls?: string, text?: string): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (cls) node.className = cls;
  if (text !== undefined) node.textContent = text;
  return node;
}

function toast(text: string, error = false): void {
  window.clearTimeout(toastTimer);
  toastEl.textContent = text;
  toastEl.className = `settings-toast show${error ? " error" : ""}`;
  toastTimer = window.setTimeout(() => toastEl.classList.remove("show"), error ? 5000 : 1400);
}

async function save(patch: Patch): Promise<void> {
  try {
    view = await invoke<SettingsView>("settings_update", { patch });
    toast("Saved");
  } catch (err) {
    toast(String(err), true);
  }
  render(); // show what was actually stored (clamped values, rejected changes)
}

/** Humanize "CmdOrCtrl+Shift+Space" for display. */
function prettyShortcut(accel: string): string {
  return accel.replace(/CmdOrCtrl|CommandOrControl/gi, isMac ? "⌘" : "Ctrl").replace(/\+/g, " + ");
}

/** Accelerator string from a keydown, or null for a lone modifier. */
function accelerator(e: KeyboardEvent): string | null {
  if (["Control", "Shift", "Alt", "Meta"].includes(e.key)) return null;
  const parts: string[] = [];
  if (e.ctrlKey || e.metaKey) parts.push("CmdOrCtrl");
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");
  let key = e.code.startsWith("Key") ? e.code.slice(3) : e.code.startsWith("Digit") ? e.code.slice(5) : e.code;
  if (key === " ") key = "Space";
  parts.push(key);
  return parts.length > 1 ? parts.join("+") : null; // require a modifier for a global shortcut
}

/** One line about the voice engine for the Settings row. */
function engineText(): string {
  const e = engine;
  if (!e) return "";
  const gb = (n: number) => `${(n / 1e9).toFixed(1)} GB`;
  switch (e.phase) {
    case "ready":
      return `Ready in ${e.engineDir}`;
    case "checking":
      return "Checking your graphics card…";
    case "downloading":
      return `Downloading ${gb(e.received)} of ${gb(e.total)}${e.gpu ? ` for ${e.gpu}` : ""}. She uses subtitles until it is done.`;
    case "extracting":
      return e.message ?? "Unpacking…";
    case "unsupported":
      return e.message ?? "Not available on this PC.";
    case "error":
      return e.message ?? "Setup failed.";
    default:
      return e.message ?? "Not installed yet (about 9 GB download, NVIDIA GPU needed).";
  }
}

/** One line about the speech engine + model for the Settings row. */
function earsText(): string {
  const e = ears;
  if (!e) return "";
  const size = e.downloadMb >= 1000 ? `${(e.downloadMb / 1000).toFixed(1)} GB` : `${e.downloadMb} MB`;
  switch (e.phase) {
    case "ready":
      return `Ready (${e.model} model). Hold the push-to-talk key and speak.`;
    case "downloading":
      return `Downloading… ${e.percent}%`;
    case "error":
      return e.message ?? "The download failed.";
    default:
      return `Not downloaded yet: about ${size}, once. Needed for push-to-talk.`;
  }
}

function control(row: Row, c: Config): HTMLElement {
  switch (row.kind) {
    case "toggle":
    case "autostart": {
      const on = row.kind === "toggle" ? row.get(c) : (view?.autostart ?? false);
      const sw = el("button", `switch${on ? " on" : ""}`);
      sw.setAttribute("role", "switch");
      sw.setAttribute("aria-checked", String(on));
      if (row.kind === "autostart" && view?.dev) {
        sw.disabled = true;
        sw.title = "Available in the installed app";
      }
      sw.addEventListener("click", async () => {
        if (row.kind === "toggle") return save(row.set(!on));
        try {
          view = await invoke<SettingsView>("settings_set_autostart", { enabled: !on });
          toast("Saved");
        } catch (err) {
          toast(String(err), true);
        }
        render();
      });
      return sw;
    }
    case "slider": {
      const wrap = el("div", "slider");
      const input = el("input");
      Object.assign(input, { type: "range", min: String(row.min), max: String(row.max), step: String(row.step) });
      input.value = String(row.get(c));
      const out = el("span", "slider-value", row.format(row.get(c)));
      const paint = () => {
        const pct = ((Number(input.value) - row.min) / (row.max - row.min)) * 100;
        input.style.setProperty("--fill", `${pct}%`);
        out.textContent = row.format(Number(input.value));
      };
      paint();
      input.addEventListener("input", paint);
      input.addEventListener("change", () => void save(row.set(Number(input.value))));
      wrap.append(input, out);
      return wrap;
    }
    case "number": {
      const wrap = el("div", "number");
      const input = el("input");
      Object.assign(input, { type: "number", min: String(row.min), max: String(row.max) });
      input.value = String(row.get(c));
      input.addEventListener("change", () => {
        const v = Math.min(Math.max(Math.round(Number(input.value) || 0), row.min), row.max);
        void save(row.set(v));
      });
      wrap.append(input, el("span", "unit", row.unit));
      return wrap;
    }
    case "choice": {
      const seg = el("div", "seg");
      const current = row.get(c);
      for (const opt of row.options) {
        const b = el("button", opt.value === current ? "on" : "", opt.label);
        b.addEventListener("click", () => {
          if (opt.value !== current) void save(row.set(opt.value));
        });
        seg.append(b);
      }
      return seg;
    }
    case "text": {
      const input = el("input", `text-input${row.mono ? " mono" : ""}`);
      input.type = "text";
      input.spellcheck = false;
      input.placeholder = row.placeholder ?? "";
      input.value = row.get(c);
      input.addEventListener("change", () => void save(row.set(input.value)));
      input.addEventListener("keydown", (e) => {
        if (e.key === "Enter") input.blur();
      });
      return input;
    }
    case "list": {
      const area = el("textarea", "text-input mono");
      area.rows = Math.min(Math.max(row.get(c).length, 2), 6);
      area.spellcheck = false;
      area.placeholder = row.placeholder ?? "";
      area.value = row.get(c).join("\n");
      area.addEventListener("change", () =>
        void save(row.set(area.value.split(/\r?\n/).map((s) => s.trim()).filter(Boolean))),
      );
      return area;
    }
    case "shortcut": {
      const b = el("button", "shortcut", prettyShortcut(row.get(c)));
      b.title = "Click, then press the new shortcut (Esc cancels)";
      let recording = false;
      const stop = () => {
        recording = false;
        b.classList.remove("recording");
        b.textContent = prettyShortcut(row.get(c));
      };
      b.addEventListener("click", () => {
        recording = true;
        b.classList.add("recording");
        b.textContent = "Press keys…";
      });
      b.addEventListener("blur", stop);
      b.addEventListener("keydown", (e) => {
        if (!recording) return;
        e.preventDefault();
        e.stopPropagation();
        if (e.key === "Escape") return stop();
        const accel = accelerator(e);
        if (!accel) return;
        recording = false;
        void save(row.set(accel));
      });
      return b;
    }
    case "claude":
    case "usage":
    case "spotify":
    case "memory":
      return claudeRow(claude, () => void checkClaude());
    case "engine": {
      const wrap = el("div", "engine");
      const e = engine;
      if (!e) return wrap;
      const button = (label: string, cmd: string, primary = false) => {
        const b = el("button", primary ? "btn allow" : "btn", label);
        b.addEventListener("click", () => void invoke(cmd).catch((err) => toast(String(err), true)));
        return b;
      };
      if (e.phase === "downloading" || e.phase === "checking" || e.phase === "extracting") {
        const bar = el("div", "progress");
        const fill = el("div", "progress-fill");
        const pct = e.total > 0 ? (e.received / e.total) * 100 : 0;
        fill.style.width = e.phase === "extracting" ? "100%" : `${pct}%`;
        if (e.phase !== "downloading") bar.classList.add("busy");
        bar.append(fill);
        wrap.append(bar);
        if (e.phase === "downloading") wrap.append(button("Pause", "voice_setup_cancel"));
      } else if (e.phase === "ready") {
        wrap.append(el("span", "engine-ok", "Installed"));
      } else if (e.phase !== "unsupported") {
        wrap.append(button(e.phase === "error" ? "Retry" : e.message ? "Resume" : "Install", "voice_setup_start", true));
      }
      if (e.phase !== "downloading" && e.phase !== "extracting" && e.phase !== "checking") {
        const existing = el("button", "btn", e.phase === "ready" ? "Change…" : "Use existing…");
        existing.title = "Use a GPT-SoVITS folder you already have";
        existing.addEventListener("click", () => void useExistingEngine());
        wrap.append(existing);
      }
      return wrap;
    }
    case "ears": {
      const wrap = el("div", "engine");
      const e = ears;
      if (!e) return wrap;
      if (e.phase === "downloading") {
        const bar = el("div", "progress");
        const fill = el("div", "progress-fill");
        fill.style.width = `${e.percent}%`;
        bar.append(fill);
        wrap.append(bar);
      } else if (e.phase === "ready") {
        wrap.append(el("span", "engine-ok", "Installed"));
      } else {
        const b = el("button", "btn allow", e.phase === "error" ? "Retry" : "Download");
        b.addEventListener("click", () => void invoke("listen_setup_start").catch((err) => toast(String(err), true)));
        wrap.append(b);
      }
      return wrap;
    }
    case "buttons": {
      const wrap = el("div", "buttons");
      for (const { label, run } of row.buttons) {
        const b = el("button", "btn", label);
        b.addEventListener("click", async () => {
          try {
            await run();
          } catch (err) {
            toast(String(err), true);
          }
        });
        wrap.append(b);
      }
      return wrap;
    }
  }
}

function render(): void {
  if (!view) return;
  // Don't yank a field out from under the user while they type.
  const active = document.activeElement;
  if (active && root.contains(active) && (active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement)) {
    if (active.type !== "range") return;
  }
  const scroll = root.scrollTop;
  const c = view.config;
  const body = el("div", "settings-body");
  for (const section of SECTIONS) {
    body.append(el("h2", "settings-title", section.title));
    const card = el("div", "card");
    for (const row of section.rows) {
      if (row.kind === "claude") {
        card.append(claudeRow(claude, () => void checkClaude()));
        continue;
      }
      if (row.kind === "usage") {
        card.append(...usageRows());
        continue;
      }
      if (row.kind === "spotify") {
        card.append(...spotifyRows(c));
        continue;
      }
      if (row.kind === "memory") {
        card.append(...memoryRows());
        continue;
      }
      const wide = row.kind === "list" || row.kind === "text";
      const line = el("div", `row${wide ? " wide" : ""}`);
      const text = el("div", "row-text");
      text.append(el("div", "row-label", row.label));
      const desc =
        row.kind === "autostart" && view.dev ? "Available in the installed app."
        : row.kind === "engine" ? engineText()
        : row.kind === "ears" ? earsText()
        : row.desc;
      if (desc) text.append(el("div", "row-desc", desc));
      line.append(text, control(row, c));
      card.append(line);
    }
    body.append(card);
  }

  const about = el("div", "about");
  about.append(el("span", "", `Live2Companion ${view.version}${view.dev ? " (dev)" : ""}`));
  const cfgLink = el("button", "link", "Open config folder");
  cfgLink.addEventListener("click", () => void open("config").catch((e) => toast(String(e), true)));
  const pos = el("button", "link", "Reset her position");
  pos.addEventListener("click", () => void invoke("reset_position"));
  const setup = el("button", "link", "Run setup again");
  setup.addEventListener("click", () => window.dispatchEvent(new Event("l2c:run-setup")));
  about.append(cfgLink, pos, setup);
  body.append(about);

  root.replaceChildren(body, toastEl);
  root.scrollTop = scroll;
}

export async function mountSettings(container: HTMLElement): Promise<void> {
  root = container;
  toastEl = el("div", "settings-toast");
  view = await invoke<SettingsView>("settings_get");
  engine = await invoke<EngineState>("voice_setup_status");
  ears = await invoke<EarsState>("listen_setup_status");
  await loadUsage();
  await loadSpotify();
  await loadMemory();
  render();
  void checkClaude();
  await listen<EngineState>("voice:setup", (e) => {
    engine = e.payload;
    render();
  });
  await listen<EarsState>("listen:setup", (e) => {
    ears = e.payload;
    render();
  });
  await listen<SettingsView>("settings:changed", async (e) => {
    view = e.payload;
    ears = await invoke<EarsState>("listen_setup_status"); // another model may need a download
    render();
  });
}

/** Refresh from the core (e.g. size changed with Ctrl+scroll) when the tab is opened. */
export async function refreshSettings(): Promise<void> {
  view = await invoke<SettingsView>("settings_get");
  engine = await invoke<EngineState>("voice_setup_status");
  ears = await invoke<EarsState>("listen_setup_status");
  await loadUsage();
  await loadMemory();
  render();
}
