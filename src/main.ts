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

async function buildContextMenu(stage: Stage, settings: WidgetSettings): Promise<Menu> {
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

/** Brain → widget: moods drive expressions/motions, spoken lines become subtitles. */
async function wireBrain(stage: Stage, tester: AlphaHitTester): Promise<Bubble> {
  const bubble = new Bubble(
    document.getElementById("bubble") as HTMLElement,
    document.getElementById("pill") as HTMLElement,
    document.getElementById("pill-text") as HTMLElement,
    () => void brain.openDetail(),
  );
  bubble.place(stage.headTop);
  window.addEventListener("resize", () => bubble.place(stage.headTop));
  tester.extraHit = (x, y) => bubble.hits(x, y);
  let lastState: BrainStatus["state"] = "offline";

  await brain.on.say((line) => bubble.say(line));
  await brain.on.entry((entry) => {
    if (entry.role !== "assistant" || !entry.done) return;
    const spoke = entry.says.some((s) => s.en.trim());
    if (entry.error) bubble.offerDetails(spoke ? undefined : "Oh no… something went wrong. Tap for details.");
    else if (entry.detail.trim() || entry.denied.length) {
      bubble.offerDetails(spoke ? undefined : "I wrote it all down for you!");
    }
  });
  await brain.on.mood(({ mood }) => {
    if (isMood(mood)) stage.playMood(mood);
  });
  await brain.on.status((status) => {
    bubble.status(status);
    const wasBusy = lastState === "thinking" || lastState === "tool";
    if (status.state === "thinking" && !wasBusy) stage.playMood("thinking"); // Tail shows up
    if (status.state === "tool" && status.label === "Looking at your screen") stage.playMood("curious");
    lastState = status.state;
  });
  await brain.on.reset(() => bubble.clear());

  // Restore state after hibernation (the window was recreated mid-conversation).
  const snapshot = await brain.snapshot();
  bubble.status(snapshot.status);
  lastState = snapshot.status.state;
  return bubble;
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
  await ipc.onCursor(({ x, y }) => {
    tester.request(x, y);
    cursor = { x, y };
    if (!talking) stage.lookAt(x, y);
  });

  // Click her: a little reaction + open/close the ask palette.
  attachDragAndClick(canvas, (x, y) => {
    stage.react(x, y);
    void brain.togglePalette();
  });

  attachWheelResize(canvas);

  const bubble = await wireBrain(stage, tester);
  bubble.onShowChange = (shown) => {
    talking = shown;
    stage.setLookAtViewer(shown);
    if (!shown && cursor) stage.lookAt(cursor.x, cursor.y);
  };

  const menu = await buildContextMenu(stage, settings);
  window.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    void menu.popup();
  });

  await ipc.ready();
}

boot().catch((err) => showError(String(err)));
