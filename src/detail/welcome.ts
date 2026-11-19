// First-run setup (in the conversation window):
// 1. Claude (her brain): installed and signed in? One click to install or sign in.
// 2. Her voice: install it (choosing where), use a GPT-SoVITS folder you already have, or go
//    without a voice on a weaker PC. Everything can be changed later in Settings.
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";

interface Probe {
  gpu: string | null;
  dir: string;
  defaultDir: string;
  free: number | null;
  needed: number;
}

export interface ClaudeStatus {
  installed: boolean;
  path: string | null;
  version: string | null;
  loggedIn: boolean;
}

type VoiceChoice = "install" | "existing" | "none";

const gb = (n: number) => `${(n / 1e9).toFixed(n >= 1e10 ? 0 : 1)} GB`;

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls?: string, text?: string): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (cls) node.className = cls;
  if (text !== undefined) node.textContent = text;
  return node;
}

function button(label: string, onClick: () => void, cls = "btn"): HTMLButtonElement {
  const b = el("button", cls, label);
  b.addEventListener("click", (e) => {
    e.stopPropagation();
    onClick();
  });
  return b;
}

/** "Claude: ✓ signed in" row with install / sign-in / re-check actions. Shared with Settings. */
export function claudeRow(status: ClaudeStatus | null, recheck: () => void): HTMLElement {
  const row = el("div", "claude-row");
  const text = el("div", "claude-text");
  const actions = el("div", "claude-actions");
  if (!status) {
    text.append(el("span", "claude-state", "Checking Claude…"));
  } else if (status.installed && status.loggedIn) {
    text.append(el("span", "claude-state ok", "✓ Claude Code is ready"), el("span", "claude-sub", status.version ?? ""));
  } else if (status.installed) {
    text.append(
      el("span", "claude-state warn", "Claude Code is installed, but not signed in"),
      el("span", "claude-sub", "Sign in with your Claude account. A terminal opens; come back and press Check again."),
    );
    actions.append(button("Sign in", () => void invoke("claude_login"), "btn allow"), button("Check again", recheck));
  } else {
    text.append(
      el("span", "claude-state bad", "Claude Code is not installed"),
      el("span", "claude-sub", "I think with Claude Code on your account. Install it (PowerShell opens the official installer), then sign in."),
    );
    actions.append(button("Install Claude Code", () => void invoke("claude_install"), "btn allow"), button("Check again", recheck));
  }
  row.append(text, actions);
  return row;
}

/** Show the setup screen in `root`; resolves once the user has made their choice. */
export async function showWelcome(root: HTMLElement): Promise<void> {
  let installDir: string | null = null; // null = default location
  let existingDir: string | null = null;
  let existingProblem: string | null = null;
  let probe = await invoke<Probe>("voice_setup_probe", { dir: null });
  let choice: VoiceChoice = probe.gpu ? "install" : "none";
  let claude: ClaudeStatus | null = null;

  return new Promise<void>((resolve) => {
    const recheck = async () => {
      claude = null;
      render();
      claude = await invoke<ClaudeStatus>("claude_check");
      render();
    };

    const option = (value: VoiceChoice, title: string, desc: string, extra: HTMLElement[] = [], disabled = false) => {
      const opt = el("button", `welcome-option${choice === value ? " on" : ""}`);
      opt.disabled = disabled;
      opt.append(el("span", "radio"), el("span", "opt-title", title), el("span", "opt-desc", desc), ...extra);
      opt.addEventListener("click", () => {
        choice = value;
        render();
      });
      return opt;
    };

    const pickFolder = async (title: string, defaultPath?: string) => {
      const picked = await open({ directory: true, defaultPath, title });
      return typeof picked === "string" ? picked : null;
    };

    const render = () => {
      const body = el("div", "welcome-body");
      const mark = el("div", "empty-mark");
      mark.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 3l1.8 5.2L19 10l-5.2 1.8L12 17l-1.8-5.2L5 10l5.2-1.8z" /></svg>';
      body.append(mark, el("h1", "welcome-title", "Hi! I'm Huohuo."), el("p", "welcome-lead", "Two quick things before we start."));

      // 1. Claude
      body.append(el("h2", "welcome-step", "1 · My brain (Claude)"), claudeRow(claude, () => void recheck()));

      // 2. Voice
      body.append(el("h2", "welcome-step", "2 · My voice"));
      const gpu = el("div", `welcome-gpu${probe.gpu ? "" : " none"}`);
      gpu.textContent = probe.gpu ? `Graphics card: ${probe.gpu}` : "No NVIDIA graphics card found. My voice needs one, so I'll use subtitles.";
      body.append(gpu);

      const enough = probe.free === null || probe.free >= probe.needed;
      const installExtra: HTMLElement[] = [];
      if (probe.gpu) {
        const where = el("div", "welcome-where");
        const path = el("code", "", probe.dir);
        path.title = probe.dir;
        where.append(
          path,
          button("Change…", async () => {
            const picked = await pickFolder("Where should Huohuo's voice go?", probe.dir);
            if (!picked) return;
            installDir = /gpt-sovits[\\/]?$/i.test(picked) ? picked : `${picked.replace(/[\\/]$/, "")}\\gpt-sovits`;
            probe = await invoke<Probe>("voice_setup_probe", { dir: installDir });
            choice = "install";
            render();
          }),
        );
        installExtra.push(
          where,
          el("div", `welcome-space${enough ? "" : " low"}`, probe.free === null ? "" : `${gb(probe.free)} free here${enough ? "" : ": not enough, pick another drive"}`),
        );
      }
      body.append(
        option(
          "install",
          "Install my voice",
          `About 9 GB download, about ${gb(probe.needed)} free space needed while unpacking. Downloads in the background; I use subtitles until it's ready.`,
          installExtra,
          !probe.gpu,
        ),
      );

      const existingExtra: HTMLElement[] = [];
      const where = el("div", "welcome-where");
      const chosen = el("code", "", existingDir ?? "No folder chosen");
      chosen.title = existingDir ?? "";
      where.append(
        chosen,
        button("Choose…", async () => {
          const picked = await pickFolder("Your GPT-SoVITS folder (with api_v2.py)", existingDir ?? undefined);
          if (!picked) return;
          existingDir = picked;
          existingProblem = await invoke<string | null>("voice_setup_check_dir", { dir: picked });
          choice = "existing";
          render();
        }),
      );
      existingExtra.push(where);
      if (existingDir) {
        existingExtra.push(el("div", `welcome-space${existingProblem ? " low" : ""}`, existingProblem ?? "✓ GPT-SoVITS found"));
      }
      body.append(
        option(
          "existing",
          "I already have GPT-SoVITS",
          "Use your own GPT-SoVITS folder (the Windows package): nothing is downloaded.",
          existingExtra,
          !probe.gpu,
        ),
      );

      body.append(
        option("none", "No voice (lighter)", "For weaker laptops: subtitles only, no download. You can add my voice later in Settings → Voice."),
      );

      const label = choice === "install" ? "Install and start" : choice === "existing" ? "Use this folder and start" : "Start without voice";
      const go = el("button", "btn allow welcome-go", label);
      go.disabled =
        (choice === "install" && (!probe.gpu || !enough)) || (choice === "existing" && (!existingDir || !!existingProblem));
      go.addEventListener("click", async () => {
        go.disabled = true;
        try {
          if (choice === "existing") await invoke("voice_setup_use_existing", { dir: existingDir });
          else await invoke("voice_setup_choose", { install: choice === "install", dir: installDir });
          resolve();
        } catch (err) {
          existingProblem = String(err);
          render();
        }
      });
      body.append(go);
      if (claude && !(claude.installed && claude.loggedIn)) {
        body.append(el("p", "welcome-note", "You can start now and finish the Claude setup later; I just can't answer until then."));
      }
      root.replaceChildren(body);
    };

    render();
    void recheck();
  });
}
