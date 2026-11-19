// First-run setup (in the conversation window): install Huohuo's voice — choosing where — or go
// without a voice on a weaker PC. Either way it can be changed later in Settings → Voice.
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";

interface Probe {
  gpu: string | null;
  dir: string;
  defaultDir: string;
  free: number | null;
  needed: number;
}

const gb = (n: number) => `${(n / 1e9).toFixed(n >= 1e10 ? 0 : 1)} GB`;

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls?: string, text?: string): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (cls) node.className = cls;
  if (text !== undefined) node.textContent = text;
  return node;
}

/** Show the setup screen in `root`; resolves once the user has chosen. */
export async function showWelcome(root: HTMLElement): Promise<void> {
  let dir: string | null = null; // null = default location
  let install = true;
  let probe = await invoke<Probe>("voice_setup_probe", { dir });
  if (!probe.gpu) install = false;

  return new Promise<void>((resolve) => {
    const render = () => {
      const body = el("div", "welcome-body");
      const mark = el("div", "empty-mark");
      mark.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 3l1.8 5.2L19 10l-5.2 1.8L12 17l-1.8-5.2L5 10l5.2-1.8z" /></svg>';
      body.append(
        mark,
        el("h1", "welcome-title", "Hi! I'm Huohuo."),
        el("p", "welcome-lead", "Before we start: should I talk out loud? My voice runs on your graphics card."),
      );

      const gpu = el("div", `welcome-gpu${probe.gpu ? "" : " none"}`);
      gpu.textContent = probe.gpu ? `Graphics card: ${probe.gpu}` : "No NVIDIA graphics card found. My voice needs one, so I'll use subtitles.";
      body.append(gpu);

      // Option 1: install
      const enough = probe.free === null || probe.free >= probe.needed;
      const opt1 = el("button", `welcome-option${install ? " on" : ""}`);
      opt1.disabled = !probe.gpu;
      opt1.append(
        el("span", "radio"),
        el("span", "opt-title", "Install my voice"),
        el("span", "opt-desc", `About 9 GB download, about ${gb(probe.needed)} free space needed while unpacking. Downloads in the background; I use subtitles until it's ready.`),
      );
      opt1.addEventListener("click", () => {
        install = true;
        render();
      });
      if (probe.gpu) {
        const where = el("div", "welcome-where");
        const path = el("code", "", probe.dir);
        const change = el("button", "btn", "Change…");
        change.addEventListener("click", async (e) => {
          e.stopPropagation();
          const picked = await open({ directory: true, defaultPath: probe.dir, title: "Where should Huohuo's voice go?" });
          if (typeof picked !== "string") return;
          dir = /gpt-sovits[\\/]?$/i.test(picked) ? picked : `${picked.replace(/[\\/]$/, "")}\\gpt-sovits`;
          probe = await invoke<Probe>("voice_setup_probe", { dir });
          install = true;
          render();
        });
        where.append(path, change);
        const space = el(
          "div",
          `welcome-space${enough ? "" : " low"}`,
          probe.free === null ? "" : `${gb(probe.free)} free here${enough ? "" : " — not enough, pick another drive"}`,
        );
        opt1.append(where, space);
      }

      // Option 2: no voice
      const opt2 = el("button", `welcome-option${install ? "" : " on"}`);
      opt2.append(
        el("span", "radio"),
        el("span", "opt-title", "No voice (lighter)"),
        el("span", "opt-desc", "For weaker laptops: subtitles only, no download. You can install my voice later in Settings → Voice."),
      );
      opt2.addEventListener("click", () => {
        install = false;
        render();
      });

      const go = el("button", "btn allow welcome-go", install ? "Install and start" : "Start without voice");
      go.disabled = install && (!probe.gpu || !enough);
      go.addEventListener("click", async () => {
        go.disabled = true;
        await invoke("voice_setup_choose", { install, dir });
        resolve();
      });

      body.append(opt1, opt2, go);
      root.replaceChildren(body);
    };
    render();
  });
}
