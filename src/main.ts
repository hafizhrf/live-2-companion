import "@fontsource-variable/fredoka"; // the speech bubble's rounded, playful font (OFL)
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { currentMonitor, getCurrentWindow } from "@tauri-apps/api/window";
import { CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu } from "@tauri-apps/api/menu";
import { ipc, type WidgetSettings } from "./ipc";
import { Stage } from "./live2d/stage";
import { AlphaHitTester } from "./live2d/hittest";
import { MOOD_NAMES, PROPS, PROP_NAMES, isMood } from "./live2d/moods";
import { attachDragAndClick } from "./interaction/drag";
import { attachWheelResize, resetSize, resizeBy } from "./interaction/resize";
import { brain, isBusy, type BrainStatus } from "./brain";
import type { Mood } from "./live2d/moods";
import { Bubble } from "./bubble";
import { ApprovalCard } from "./approval";
import {
  DIZZY_LINES,
  LINES,
  ShakeDetector,
  SpinDetector,
  StareDetector,
  PatDetector,
  TapStreak,
  greetingLines,
  chatterLines,
  CHATTER,
  localize,
  pick,
  startSleepiness,
  type Line,
  type SubtitleLang,
} from "./easter";
import { Voice, tts } from "./voice";
import { ALL_GAME_LINES, Games } from "./games";
import { ASLEEP_AFTER_MS, Zzz, isNight } from "./sleep";

const canvas = document.getElementById("stage") as HTMLCanvasElement;
const IS_MAC = navigator.userAgent.includes("Mac");

/** Open hand (pat cursor) shown over her head. */
const HAND_CURSOR = `url("data:image/svg+xml,${encodeURIComponent(
  `<svg xmlns='http://www.w3.org/2000/svg' width='32' height='32' viewBox='0 0 32 32'>
    <path d='M11 17V7.5a1.8 1.8 0 0 1 3.6 0V15V5.5a1.8 1.8 0 0 1 3.6 0V15V6.8a1.8 1.8 0 0 1 3.6 0V16V10a1.8 1.8 0 0 1 3.6 0v9c0 5.2-3.6 9-8.4 9h-1.2c-3 0-4.9-1.4-6.6-3.8L5.1 18.9a1.8 1.8 0 0 1 2.8-2.2z'
      fill='#ffffff' stroke='#1f2937' stroke-width='1.6' stroke-linejoin='round'/>
  </svg>`,
)}") 16 16, grab`;
/** Strokes for "that tickles", and for hiding from too many pats. */
const PAT_SHY_AT = 4;
const PAT_HIDE_AT = 16;
const errorBox = document.getElementById("error") as HTMLDivElement;

function showError(message: string): void {
  errorBox.textContent = message;
  errorBox.hidden = false;
}

async function buildPropItems(stage: Stage, settings: WidgetSettings): Promise<CheckMenuItem[]> {
  return Promise.all(
    PROP_NAMES.map(async (name) => {
      let shown = settings.props[name] ?? false;
      const item: CheckMenuItem = await CheckMenuItem.new({
        text: `Show ${PROPS[name].label.toLowerCase()}`,
        checked: shown,
        action: () => {
          shown = !shown;
          void item.setChecked(shown);
          stage.setProp(name, shown);
          void ipc.setProp(name, shown);
        },
      });
      return item;
    }),
  );
}

async function buildVoiceMenu(voice: Voice): Promise<Submenu> {
  if (!voice.settings.available) {
    return Submenu.new({
      text: "Voice",
      items: [await MenuItem.new({ text: "Not set up (see README)", enabled: false })],
    });
  }
  const mute: CheckMenuItem = await CheckMenuItem.new({
    text: "Mute",
    checked: voice.settings.muted,
    action: () => void tts.set({ muted: !voice.settings.muted }).then((s) => mute.setChecked(s.muted)),
  });
  const volumes = await Promise.all(
    [25, 50, 75, 100].map((pct) =>
      MenuItem.new({ text: `Volume ${pct}%`, action: () => void tts.set({ volume: pct / 100, muted: false }) }),
    ),
  );
  return Submenu.new({ text: "Voice", items: [mute, ...volumes] });
}

async function buildContextMenu(stage: Stage, settings: WidgetSettings, voice: Voice): Promise<Menu> {
  const moods = await Submenu.new({
    text: "Preview mood",
    items: await Promise.all(
      MOOD_NAMES.map((mood) => MenuItem.new({ text: mood, action: () => stage.playMood(mood) })),
    ),
  });
  return Menu.new({
    items: [
      await MenuItem.new({ text: "Ask Huohuo…", action: () => void brain.togglePalette() }),
      await MenuItem.new({ text: "Conversation", action: () => void brain.openDetail() }),
      await MenuItem.new({ text: "Gaming Mode / Hide", action: () => void ipc.setGamingMode(true) }),
      moods,
      await buildVoiceMenu(voice),
      await Submenu.new({
        text: "Size (Ctrl+Scroll)",
        items: [
          await MenuItem.new({ text: "Bigger", action: () => resizeBy(2) }),
          await MenuItem.new({ text: "Smaller", action: () => resizeBy(-2) }),
          await MenuItem.new({ text: "Default size", action: resetSize }),
        ],
      }),
      ...(await buildPropItems(stage, settings)),
      await MenuItem.new({ text: "Reset position", action: () => void ipc.resetPosition() }),
      await PredefinedMenuItem.new({ item: "Separator" }),
      await MenuItem.new({ text: "Quit", action: () => void ipc.quit() }),
    ],
  });
}

/** Brain → widget: moods drive expressions/motions, spoken lines are voiced + subtitled. */
async function wireBrain(stage: Stage, tester: AlphaHitTester): Promise<{ bubble: Bubble; voice: Voice; ask: ApprovalCard }> {
  const bubble = new Bubble(
    document.getElementById("bubble") as HTMLElement,
    document.getElementById("pill") as HTMLElement,
    document.getElementById("pill-text") as HTMLElement,
    () => void brain.openDetail(),
  );
  bubble.place(stage.headTop);
  window.addEventListener("resize", () => bubble.place(stage.headTop));
  // Dragged against a screen edge: keep the bubble on the visible part (once per frame).
  // Windows: the DOM knows where the window is (WebView2). macOS: WKWebView's window.screenX is
  // not the real position, so the window's position and monitor come from the core instead.
  const win = getCurrentWindow();
  const trackScreen = async (): Promise<void> => {
    const [pos, scale, monitor] = await Promise.all([win.innerPosition(), win.scaleFactor(), currentMonitor()]);
    if (!monitor) return;
    const area = monitor.workArea;
    bubble.setScreen({ left: (area.position.x - pos.x) / scale, width: area.size.width / scale });
  };
  if (IS_MAC) void trackScreen().catch(() => {});
  let placing = false;
  await win.onMoved(() => {
    if (placing) return;
    placing = true;
    requestAnimationFrame(() => {
      placing = false;
      if (IS_MAC) void trackScreen().catch(() => {});
      else bubble.place(stage.headTop);
    });
  });
  const ask = new ApprovalCard(document.getElementById("ask") as HTMLElement);
  tester.extraHit = (x, y) => bubble.hits(x, y) || ask.hits(x, y);
  // Asking for permission: the card takes the bubble's place, she looks at you, a bit nervous.
  ask.onShowChange = (shown) => {
    document.body.classList.toggle("asking", shown);
    stage.setLookAtViewer(shown);
    if (shown) stage.playMood("nervous", 0);
    else stage.clearMood();
  };
  await ask.start();
  let lastState: BrainStatus["state"] = "offline";
  const voice = await Voice.create(bubble);
  stage.setMouthSource(() => voice.mouthOpen());

  await brain.on.say((line) => voice.speak(line));
  await brain.on.entry((entry) => {
    if (entry.role !== "assistant" || !entry.done) return;
    const spoke = entry.says.some((s) => s.en.trim());
    // After the voice has handed its last line to the bubble, so "Details ›" lands on it.
    if (entry.error) {
      voice.whenDone(() => bubble.offerDetails(spoke ? undefined : "Oh no… something went wrong. Tap for details."));
    } else if (entry.detail.trim() || entry.denied.length) {
      voice.whenDone(() => bubble.offerDetails(spoke ? undefined : "I wrote it all down for you!"));
    }
  });
  // Moods are queued with the lines, so each face change lands when its line is spoken, and
  // holds until the next mood or until she stops talking.
  voice.onMood = (mood) => {
    if (isMood(mood)) stage.playMood(mood, 0);
  };
  await brain.on.mood(({ mood }) => voice.mood(mood));
  // A beat of silence between her lines (`@pause` in her answer).
  await brain.on.pause(({ ms }) => voice.pause(ms));
  // Notices ("My ears are ready!", the daily budget, a failed screenshot) show in her bubble
  // as a subtitle, also when the palette is closed.
  await brain.on.notice(({ text }) => voice.speak({ en: text, jp: null }));
  await brain.on.status((status) => {
    bubble.status(status);
    const wasBusy = lastState === "thinking" || lastState === "tool";
    // Tail shows up while she thinks (not for a spontaneous idle remark).
    if (status.state === "thinking" && !wasBusy && !status.quiet) stage.playMood("thinking");
    if (status.state === "tool" && status.label === "Looking at your screen") stage.playMood("curious");
    lastState = status.state;
  });
  await brain.on.reset(() => {
    voice.clear();
    bubble.clear();
  });

  // Restore state after hibernation (the window was recreated mid-conversation).
  const snapshot = await brain.snapshot();
  bubble.status(snapshot.status);
  lastState = snapshot.status.state;
  return { bubble, voice, ask };
}

async function boot(): Promise<void> {
  const win = getCurrentWindow();
  const settings = await ipc.settings();

  let stage: Stage;
  try {
    stage = await Stage.create(canvas, settings);
  } catch (err) {
    showError(
      `Could not load the Live2D model (${settings.modelUrl}).\n` +
        `Run "pnpm fetch-core" and "pnpm prepare-model", then restart.\n\n${String(err)}`,
    );
    await win.setIgnoreCursorEvents(false);
    await ipc.ready();
    return;
  }

  // Dynamic click-through: only pixels of the character catch the mouse.
  let ignoring = true;
  const tester = new AlphaHitTester(stage.app, (hit) => {
    const ignore = !hit;
    if (ignore !== ignoring) {
      ignoring = ignore;
      void win.setIgnoreCursorEvents(ignore);
    }
  });

  // Eyes follow the cursor, except while she talks: then she looks at the user.
  let talking = false;
  let cursor: { x: number; y: number } | null = null;
  // A running mini-game steers her eyes instead of the cursor (set up below).
  let games: Games | null = null;
  // Asleep (late at night, the user away): eyes closed, she does not follow the cursor.
  let asleep = false;
  // Easter egg: circle the cursor around her head and she gets dizzy (wired up below).
  let onSpin = () => {};
  let onStare = () => {};
  const spinner = new SpinDetector(() => onSpin());
  const starer = new StareDetector(() => onStare());
  let cursorMovedAt = performance.now();
  await ipc.onCursor(({ x, y }) => {
    tester.request(x, y);
    cursor = { x, y };
    if (!talking && !games?.ownsEyes && !asleep) stage.lookAt(x, y);
    spinner.feed(x, y, stage.headArea);
    starer.feed(x, y, stage.headArea);
    cursorMovedAt = performance.now();
  });

  // Her head: above the eyes (with a little margin below), not too far to the sides.
  const onHead = (x: number, y: number) => {
    const h = stage.headArea;
    return y < h.y + h.radius * 0.15 && Math.abs(x - h.x) < h.radius * 0.75;
  };
  // A hand cursor over her head: she can be patted there.
  canvas.addEventListener("pointermove", (e) => {
    canvas.style.cursor = onHead(e.clientX, e.clientY) ? HAND_CURSOR : "";
  });

  // Click: a little reaction + the ask palette. Quick repeated clicks on her body are pokes;
  // rubbing her head is a pat. Both build up to easter eggs (wired up below).
  const taps = new TapStreak();
  let onRepeatPoke = (_n: number) => {};
  let onPat = (_x: number, _y: number) => {};
  let onPatEnd = () => {};
  // Interacting with her keeps her awake late at night (and wakes her: wired up below).
  let touched = (_startled: boolean) => {};
  attachDragAndClick(canvas, {
    isHead: onHead,
    onClick: (x, y) => {
      if (asleep) {
        touched(true); // a click only wakes her up
        return;
      }
      touched(false);
      const zone = onHead(x, y) ? "head" : "body";
      const n = taps.tap(zone);
      if (n === 1) {
        stage.react(x, y);
        void brain.togglePalette();
        return;
      }
      if (n === 2) void brain.closePalette(); // a repeat, not a question
      if (zone === "body") onRepeatPoke(n);
      else stage.playMood("happy");
    },
    onPatMove: (x, y) => {
      tester.hold = true; // keep the mouse while rubbing, even over transparent pixels
      touched(asleep);
      onPat(x, y);
    },
    onPatEnd: () => {
      tester.hold = false;
      onPatEnd();
    },
  });

  attachWheelResize(canvas);

  const { bubble, voice, ask } = await wireBrain(stage, tester);

  // ---------------------------------------------------------------- easter eggs
  // All local (her voice, no Claude). Never while Claude answers or a permission card is up.
  let brainBusy = false;
  await brain.on.status((s) => (brainBusy = isBusy(s) && !s.quiet));
  const eggBusy = () => brainBusy || ask.showing;
  // Subtitle language of her ready-made lines (the conversation language; Auto follows what the
  // user wrote last). The Japanese voice line is the same in both, so its recording is shared.
  let subtitleLang: SubtitleLang = "en";
  const refreshLang = () =>
    void invoke<SubtitleLang>("subtitle_language").then((l) => (subtitleLang = l)).catch(() => {});
  refreshLang();
  await listen("settings:changed", refreshLang);
  await brain.on.entry((entry) => {
    if (entry.role === "user") refreshLang();
  });
  const sayReady = (lines: Line[]) => voice.speak(localize(pick(lines), subtitleLang), true); // voice cached on disk

  // Mini-games (`@game …` in her answer): they start once the lines before them are spoken.
  const gameHost = new Games({
    say: (line) => voice.speak(localize(line, subtitleLang), true),
    lang: () => subtitleLang,
    spoken: () => voice.spoken(),
    lookAt: (x, y) => {
      stage.setLookAtViewer(false); // "look at the user" would hold her eyes in the middle
      stage.lookAt(x, y);
    },
    playMood: (mood, holdMs) => stage.playMood(mood, holdMs),
    clearMood: () => stage.clearMood(),
    cursor: () => cursor,
    status: (label, count) => bubble.ear(label, count ?? null),
  });
  games = gameHost;
  await brain.on.game(({ name, arg }) => voice.afterLines(() => gameHost.start(name, arg)));
  await brain.on.reset(() => gameHost.stop());
  await brain.on.entry((entry) => {
    if (entry.role === "user") gameHost.stop(); // the user said something: the game is over
  });
  const eggSay = (lines: Line[], mood?: Mood) => {
    if (eggBusy() || asleep) return; // asleep: no chatter, no "welcome back"
    if (mood) stage.playMood(mood, 7000);
    sayReady(lines);
  };

  onSpin = () => {
    if (talking || eggBusy()) return;
    stage.dizzy();
    sayReady(DIZZY_LINES);
  };
  const shaker = new ShakeDetector(() => {
    if (eggBusy()) return;
    stage.dizzy();
    sayReady(LINES.shaken);
  });
  await getCurrentWindow().onMoved(({ payload }) => shaker.feed(payload.x));
  onStare = () => {
    if (!talking) eggSay(LINES.stare, "blush");
  };
  onRepeatPoke = (n) => {
    if (n === 3) eggSay(LINES.pokeNervous, "nervous");
    else if (n === 6) eggSay(LINES.pokeAngry, "angry");
    else if (n < 6) stage.playMood("no");
  };

  // Head pats: eyes closed and blushing while rubbed; a few strokes → "that tickles", a long
  // pat → she hides (behind her pillow or flag).
  const pats = new PatDetector();
  let patIdle: number | undefined;
  onPat = (x, y) => {
    const stroke = pats.feed(x, y);
    if (pats.strokes === 0) return; // not a real stroke yet
    window.clearTimeout(patIdle);
    if (stroke && pats.strokes === 1) stage.patFace();
    if (stroke && pats.strokes === PAT_SHY_AT && !eggBusy()) sayReady(LINES.patShy);
    if (stroke && pats.strokes === PAT_HIDE_AT) {
      pats.reset();
      eggSay(LINES.patHide, "scared"); // hides behind her pillow or flag
      return;
    }
    patIdle = window.setTimeout(onPatEnd, 1200); // hand resting: the pat is over
  };
  onPatEnd = () => {
    window.clearTimeout(patIdle);
    if (pats.strokes > 0 && !talking) stage.clearMood();
    pats.reset();
  };
  // Late at night (after midnight) she gets sleepier (drowsiness above) and, after 5 minutes in
  // which nobody paid her any attention, falls asleep — also while the user works on the PC.
  // "z"s float up from her head. Clicking, patting or moving her, a message or push-to-talk
  // wakes her; a click or pat startles her awake with a line.
  let lastWithHer = performance.now();
  let wokeAt = -Infinity;
  const zzz = new Zzz(() => stage.headTop);
  const setAsleep = (on: boolean, startled = false) => {
    if (on === asleep) return;
    asleep = on;
    stage.setAsleep(on);
    if (on) {
      zzz.start();
      stage.setLookAtViewer(false);
      stage.lookAt(stage.headArea.x, stage.headArea.y); // eyes straight ahead, then closed
    } else {
      zzz.stop();
      wokeAt = performance.now();
      if (cursor) stage.lookAt(cursor.x, cursor.y);
      if (startled) eggSay(LINES.wakeUp, "shy");
    }
  };
  touched = (startled) => {
    lastWithHer = performance.now();
    setAsleep(false, startled);
  };
  window.setTimeout(() => setAsleep(true), 3000); // TEMP: force her asleep once to preview it — remove
  window.setInterval(() => {
    const quiet = performance.now() - lastWithHer >= ASLEEP_AFTER_MS;
    const free = !talking && !eggBusy() && !games?.ownsEyes;
    if (!isNight()) setAsleep(false);
    else if (quiet && free) setAsleep(true);
  }, 15_000);
  // Talking with her wakes her without the startled line (her answer is on its way).
  await brain.on.entry((entry) => {
    if (entry.role === "user") touched(false);
  });
  await brain.on.status((s) => {
    if (isBusy(s) && !s.quiet) touched(false);
  });
  await listen<{ state: string }>("listen:state", ({ payload }) => {
    if (payload.state === "listening") touched(false);
  });
  await getCurrentWindow().onMoved(() => touched(false)); // dragged around

  // Waking up already greets them: no second "welcome back" right after.
  await listen("easter:welcome-back", () => {
    if (performance.now() - wokeAt > 10_000) eggSay(LINES.welcomeBack, "happy");
  });
  // Start-up greeting when Claude is not ready (otherwise Claude writes it).
  await listen<{ awaySecs: number | null }>("easter:greet", ({ payload }) => {
    const lines = greetingLines(payload.awaySecs);
    eggSay(lines, lines === LINES.greetNight ? "sleepy" : "happy");
  });
  // Voice input: her status text while she listens to / transcribes the user (listen.rs).
  const EAR: Record<string, string> = {
    listening: "Listening…",
    dictating: "Dictating…",
    transcribing: "Transcribing…",
    downloading: "Getting my ears ready…",
  };
  await listen<{ state: string; percent?: number }>("listen:state", ({ payload }) => {
    bubble.ear(EAR[payload.state] ?? null, payload.percent !== undefined ? `${payload.percent}%` : null);
  });
  // Dictation: the words she just typed into the user's window, to check before pressing Enter.
  await listen<{ text: string }>("listen:typed", ({ payload }) => {
    voice.speak({ en: `\u201c${payload.text}\u201d`, jp: null });
  });
  // Ready-made idle chatter (idle.chatterSource = ready): about the app in front, or care.
  await listen<{ kind: string }>("easter:chatter", ({ payload }) => {
    const lines = chatterLines(payload.kind);
    eggSay(lines, lines === CHATTER.lateNight ? "sleepy" : undefined);
  });
  // Easter egg: sleepier the later it gets; nods off now and then deep in the night.
  startSleepiness({
    setDrowsiness: (level) => stage.setDrowsiness(level),
    doze: () => stage.doze(),
    busy: () => talking || eggBusy() || asleep,
    // Only if they are actually still up (moved the mouse in the last few minutes).
    bedtime: () => {
      if (performance.now() - cursorMovedAt < 3 * 60_000) eggSay(LINES.bedtime, "sleepy");
    },
  });

  // Her reserved voice: record every ready-made line once in the background (greetings and
  // welcome-back first), so they play from disk right away, even straight after Windows starts.
  if (voice.active) {
    const { greetMorning, greetDay, greetEvening, greetNight, greetLongAway, greetFirst, welcomeBack, ...rest } = LINES;
    const reserved = [
      [greetMorning, greetDay, greetEvening, greetNight, greetLongAway, greetFirst, welcomeBack],
      Object.values(rest),
      [DIZZY_LINES],
      Object.values(CHATTER),
      [ALL_GAME_LINES],
    ].flat(2);
    const texts = [...new Set(reserved.map((s) => s.jp?.trim()).filter((t): t is string => !!t))];
    void invoke("tts_prerender", { texts }).catch(() => {});
  }

  // Settings tab: render options apply live; "Test voice" speaks a sample line.
  await listen<{ maxFps: number; props: Record<string, boolean> }>("widget:render", ({ payload }) => {
    stage.setMaxFps(payload.maxFps);
    for (const name of PROP_NAMES) stage.setProp(name, payload.props[name] ?? false);
  });
  await listen<{ en: string; jp: string }>("voice:test", ({ payload }) => {
    voice.mood("happy");
    voice.speak(payload);
  });
  bubble.onShowChange = (shown) => {
    talking = shown;
    if (games?.ownsEyes) return; // a game: her eyes search the screen while she talks
    stage.setLookAtViewer(shown);
    if (!shown) stage.clearMood(); // done talking: relax the face
    if (!shown && cursor) stage.lookAt(cursor.x, cursor.y);
  };

  const menu = await buildContextMenu(stage, settings, voice);
  window.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    void menu.popup();
  });

  await ipc.ready();

  if (import.meta.env.DEV) {
    await document.fonts.load('16px "Fredoka Variable"');
    console.warn(`[font] bubble font loaded: ${document.fonts.check('16px "Fredoka Variable"')}`);
  }
}

boot().catch((err) => showError(String(err)));
