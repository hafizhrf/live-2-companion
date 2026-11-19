import "@fontsource-variable/fredoka"; // the speech bubble's rounded, playful font (OFL)
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu } from "@tauri-apps/api/menu";
import { ipc, type WidgetSettings } from "./ipc";
import { Stage } from "./live2d/stage";
import { AlphaHitTester } from "./live2d/hittest";
import { MOOD_NAMES, PROPS, PROP_NAMES, isMood } from "./live2d/moods";
import { attachDragAndClick } from "./interaction/drag";
import { attachWheelResize, resetSize, resizeBy } from "./interaction/resize";
import { brain, type BrainStatus } from "./brain";
import { Bubble } from "./bubble";
import { ApprovalCard } from "./approval";
import { DIZZY_LINES, SpinDetector, pick, startSleepiness } from "./easter";
import { Voice, tts } from "./voice";

const canvas = document.getElementById("stage") as HTMLCanvasElement;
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
  let placing = false;
  await getCurrentWindow().onMoved(() => {
    if (placing) return;
    placing = true;
    requestAnimationFrame(() => {
      placing = false;
      bubble.place(stage.headTop);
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
  // Easter egg: circle the cursor around her head and she gets dizzy (wired up below).
  let onSpin = () => {};
  const spinner = new SpinDetector(() => onSpin());
  await ipc.onCursor(({ x, y }) => {
    tester.request(x, y);
    cursor = { x, y };
    if (!talking) stage.lookAt(x, y);
    spinner.feed(x, y, stage.headArea);
  });

  // Click her: a little reaction + open/close the ask palette.
  attachDragAndClick(canvas, (x, y) => {
    stage.react(x, y);
    void brain.togglePalette();
  });

  attachWheelResize(canvas);

  const { bubble, voice, ask } = await wireBrain(stage, tester);

  onSpin = () => {
    if (talking || ask.showing) return; // not while she is answering or asking
    stage.dizzy();
    voice.speak(pick(DIZZY_LINES));
  };
  // Easter egg: sleepier the later it gets; nods off now and then deep in the night.
  startSleepiness({
    setDrowsiness: (level) => stage.setDrowsiness(level),
    doze: () => stage.doze(),
    busy: () => talking || ask.showing,
  });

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
