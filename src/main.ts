import { getCurrentWindow } from "@tauri-apps/api/window";
import { CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu } from "@tauri-apps/api/menu";
import { ipc, type WidgetSettings } from "./ipc";
import { Stage } from "./live2d/stage";
import { AlphaHitTester } from "./live2d/hittest";
import { MOOD_NAMES, PROPS, PROP_NAMES } from "./live2d/moods";
import { attachDragAndClick } from "./interaction/drag";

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
      await MenuItem.new({ text: "Gaming Mode / Hide", action: () => void ipc.setGamingMode(true) }),
      moods,
      ...(await buildPropItems(stage, settings)),
      await MenuItem.new({ text: "Reset position", action: () => void ipc.resetPosition() }),
      await PredefinedMenuItem.new({ item: "Separator" }),
      await MenuItem.new({ text: "Quit", action: () => void ipc.quit() }),
    ],
  });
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

  await ipc.onCursor(({ x, y }) => {
    tester.request(x, y);
    stage.lookAt(x, y);
  });

  attachDragAndClick(canvas, (x, y) => stage.react(x, y));

  const menu = await buildContextMenu(stage, settings);
  window.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    void menu.popup();
  });

  await ipc.ready();
}

boot().catch((err) => showError(String(err)));
