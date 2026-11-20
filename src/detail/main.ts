// Conversation window (light): full history with tool activity and the long-form `@detail`
// answers rendered as markdown, a composer to ask from here, and the laptop access picker.
import DOMPurify from "dompurify";
import { marked } from "marked";
import { getCurrentWindow, LogicalSize } from "@tauri-apps/api/window";

const SETUP_MIN_W = 460;
const SETUP_MIN_H = 640;
import { mountSettings, refreshSettings } from "./settings";
import { showWelcome } from "./welcome";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { attachImage, imageFrom, IMAGE_EXTENSIONS } from "../attach";
import { brain, isBusy, type Approval, type AttachmentKind, type BrainMode, type BrainStatus, type Entry, type PermissionProfile } from "../brain";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const log = $<HTMLElement>("log");
const empty = $<HTMLElement>("empty");
const dot = $<HTMLElement>("dot");
const stateText = $<HTMLElement>("state");
const access = $<HTMLElement>("access");
const accessButton = $<HTMLButtonElement>("access-button");
const accessMenu = $<HTMLElement>("access-menu");
const input = $<HTMLTextAreaElement>("input");
const send = $<HTMLButtonElement>("send");
const look = $<HTMLButtonElement>("look");
const attach = $<HTMLElement>("attach");
const thumb = $<HTMLImageElement>("thumb");
const attachLabel = $<HTMLElement>("attach-label");
const pick = $<HTMLButtonElement>("pick");
const notice = $<HTMLElement>("notice");
const noticeText = $<HTMLElement>("notice-text");
const noticeActions = $<HTMLElement>("notice-actions");

const isMac = navigator.userAgent.includes("Mac");
$<HTMLElement>("ask-key").textContent = isMac ? "⌘⇧Space" : "Ctrl+Shift+Space";
pick.title = `Attach an image from a folder (or paste one with ${isMac ? "⌘V" : "Ctrl+V"})`;

let status: BrainStatus | null = null;
const rendered = new Map<number, HTMLElement>();
let noticeTimer: number | undefined;

marked.setOptions({ gfm: true, breaks: false });

function el(tag: string, cls?: string, text?: string): HTMLElement {
  const node = document.createElement(tag);
  if (cls) node.className = cls;
  if (text !== undefined) node.textContent = text;
  return node;
}

/** Pending permission requests and the last version of each entry (to re-render on changes). */
let approvals: Approval[] = [];
const entries = new Map<number, Entry>();

function approvalCard(a: Approval): HTMLElement {
  const card = el("div", "approval");
  card.append(el("div", "approval-title", `May I use ${a.tool}?`), el("div", "approval-desc", a.description));
  if (a.detail && a.detail !== a.description) card.append(el("pre", "approval-detail", a.detail));
  const actions = el("div", "approval-actions");
  for (const [label, allow] of [["Deny", false], ["Allow", true]] as const) {
    const b = el("button", allow ? "btn allow" : "btn", label) as HTMLButtonElement;
    b.onclick = () => {
      approvals = approvals.filter((x) => x.id !== a.id);
      rerender(a.entryId);
      void brain.approve(a.id, allow);
    };
    actions.append(b);
  }
  card.append(actions);
  return card;
}

function rerender(entryId: number | null): void {
  const entry = entryId !== null ? entries.get(entryId) : undefined;
  if (entry) upsert(entry);
}

function renderEntry(entry: Entry): HTMLElement {
  const box = el("div", `msg ${entry.role}`);
  if (entry.role === "user") {
    if (entry.image) {
      const img = document.createElement("img");
      img.src = `data:image/jpeg;base64,${entry.image}`;
      img.alt = "Screenshot";
      box.append(img);
    }
    box.append(document.createTextNode(entry.text));
    return box;
  }
  if (entry.tools.length) {
    const tools = el("div", "tools");
    entry.tools.forEach((t) => tools.append(el("div", "tool", t)));
    box.append(tools);
  }
  const says = entry.says.filter((s) => s.en.trim());
  if (says.length) {
    const wrap = el("div", "says");
    says.forEach((s) => {
      // *Roleplay actions* in italics, without the asterisks.
      const p = el("p");
      s.en.split(/(\*[^*]+\*)/).forEach((seg) => {
        if (/^\*[^*]+\*$/.test(seg)) p.append(el("em", "act", seg.slice(1, -1)));
        else if (seg) p.append(seg);
      });
      wrap.append(p);
    });
    box.append(wrap);
  }
  if (entry.detail.trim()) {
    const detail = el("div", "detail");
    detail.innerHTML = DOMPurify.sanitize(marked.parse(entry.detail, { async: false }) as string);
    box.append(detail);
  }
  if (entry.denied.length) {
    box.append(el("div", "denied", `Not allowed with the current laptop access: ${[...new Set(entry.denied)].join(", ")}`));
  }
  if (entry.error) box.append(el("div", "error", entry.error));
  approvals.filter((a) => a.entryId === entry.id).forEach((a) => box.append(approvalCard(a)));
  if (!entry.done && !says.length && !entry.detail.trim()) {
    const typing = el("div", "typing");
    typing.append(el("span"), el("span"), el("span"));
    box.append(typing);
  }
  return box;
}

function upsert(entry: Entry): void {
  entries.set(entry.id, entry);
  const nearBottom = log.scrollHeight - log.scrollTop - log.clientHeight < 80;
  const node = renderEntry(entry);
  const existing = rendered.get(entry.id);
  if (existing) {
    node.style.animation = "none"; // only animate new messages
    existing.replaceWith(node);
  } else {
    log.append(node);
  }
  rendered.set(entry.id, node);
  empty.hidden = rendered.size > 0;
  if (nearBottom || !existing) log.scrollTop = log.scrollHeight;
}

function clearLog(): void {
  rendered.forEach((node) => node.remove());
  rendered.clear();
  empty.hidden = false;
}

function applyStatus(next: BrainStatus): void {
  status = next;
  const busy = isBusy(next);
  dot.className = `dot ${busy ? "busy" : next.state === "idle" ? "idle" : ""}`;
  const mode =
    next.mode === "auto" ? `Auto${next.route ? ` → ${next.route === "deep" ? "Deep" : "Fast"}` : ""}`
    : next.mode === "deep" ? "Deep"
    : "Fast";
  stateText.textContent =
    next.state === "tool" ? `${next.label ?? "Working"}…`
    : next.state === "thinking" ? "Thinking…"
    : next.state === "idle" ? `Ready · ${mode}`
    : `Resting · ${mode} (wakes on your next question)`;
  showAccess(next.permissions);
  document.querySelectorAll<HTMLButtonElement>("#mode button").forEach((b) =>
    b.classList.toggle("on", b.dataset.mode === next.mode),
  );
  updateSend();
}

function showNotice(text: string, actions: { label: string; run: () => void }[] = [], ms = 6000): void {
  window.clearTimeout(noticeTimer);
  noticeText.textContent = text;
  noticeActions.replaceChildren(
    ...actions.map(({ label, run }) => {
      const b = el("button", "", label) as HTMLButtonElement;
      b.onclick = () => {
        notice.hidden = true;
        run();
      };
      return b;
    }),
  );
  notice.hidden = false;
  if (ms > 0) noticeTimer = window.setTimeout(() => (notice.hidden = true), ms);
}

// ---------------------------------------------------------------- laptop access dropdown

const ICONS = {
  shield: '<path d="M12 3l7 3v6c0 4.5-3 7.5-7 9-4-1.5-7-4.5-7-9V6z"/>',
  spark: '<path d="M12 3l1.8 5.2L19 10l-5.2 1.8L12 17l-1.8-5.2L5 10l5.2-1.8z"/>',
  gear: '<circle cx="12" cy="12" r="3"/><path d="M12 2v3M12 19v3M2 12h3M19 12h3M4.9 4.9l2.1 2.1M17 17l2.1 2.1M4.9 19.1L7 17M17 7l2.1-2.1"/>',
  bolt: '<path d="M13 2L4 14h7l-1 8 9-12h-7z"/>',
};

const PROFILES: { id: PermissionProfile; name: string; desc: string; icon: keyof typeof ICONS }[] = [
  { id: "safe", name: "Safe", desc: "Reads files and the web on her own; asks you before anything else.", icon: "shield" },
  { id: "assistant", name: "Assistant", desc: "Opens apps, runs commands, edits files. Never deletes.", icon: "spark" },
  { id: "inherit", name: "My Claude Code settings", desc: "Your Claude Code rules; asks you where they would ask.", icon: "gear" },
  { id: "full", name: "Full access", desc: "Runs anything without asking, including deleting.", icon: "bolt" },
];

const svg = (icon: keyof typeof ICONS) => `<svg viewBox="0 0 24 24" aria-hidden="true">${ICONS[icon]}</svg>`;
let activeIndex = 0;

const options = PROFILES.map((p, i) => {
  const option = el("button", `dd-option${p.id === "full" ? " danger" : ""}`) as HTMLButtonElement;
  option.setAttribute("role", "option");
  option.dataset.value = p.id;
  option.innerHTML =
    `<span class="dd-icon tone-${p.id}">${svg(p.icon)}</span>` +
    `<span class="name"></span>` +
    `<svg class="check" viewBox="0 0 24 24" aria-hidden="true"><path d="M5 12l5 5 9-10"/></svg>` +
    `<span class="desc"></span>`;
  (option.querySelector(".name") as HTMLElement).textContent = p.name;
  (option.querySelector(".desc") as HTMLElement).textContent = p.desc;
  option.addEventListener("click", () => chooseAccess(p.id));
  option.addEventListener("mousemove", () => setActive(i));
  accessMenu.append(option);
  return option;
});

function showAccess(id: PermissionProfile): void {
  const profile = PROFILES.find((p) => p.id === id) ?? PROFILES[0];
  const icon = $<HTMLElement>("access-icon");
  icon.className = `dd-icon tone-${profile.id}`;
  icon.innerHTML = svg(profile.icon);
  $<HTMLElement>("access-label").textContent = profile.name;
  accessButton.title = `Laptop access: ${profile.name}. ${profile.desc}`;
  access.classList.toggle("full", id === "full");
  options.forEach((o) => o.setAttribute("aria-selected", String(o.dataset.value === id)));
}

function setActive(i: number): void {
  activeIndex = (i + options.length) % options.length;
  options.forEach((o, k) => o.classList.toggle("active", k === activeIndex));
}

function openMenu(open: boolean): void {
  accessMenu.hidden = !open;
  access.classList.toggle("open", open);
  accessButton.setAttribute("aria-expanded", String(open));
  if (open) setActive(Math.max(0, PROFILES.findIndex((p) => p.id === status?.permissions)));
}

function chooseAccess(next: PermissionProfile): void {
  openMenu(false);
  accessButton.focus();
  if (next === status?.permissions) return;
  if (next === "full") {
    showNotice(
      "Full access lets Huohuo run any command and delete files without asking.",
      [
        { label: "Enable", run: () => void brain.setPermissions("full") },
        { label: "Cancel", run: () => {} },
      ],
      0,
    );
  } else {
    void brain.setPermissions(next);
  }
}

accessButton.addEventListener("click", () => openMenu(accessMenu.hidden));
accessButton.addEventListener("keydown", (e) => {
  if (accessMenu.hidden && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
    e.preventDefault();
    openMenu(true);
  } else if (!accessMenu.hidden) {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      setActive(activeIndex + (e.key === "ArrowDown" ? 1 : -1));
    } else if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      chooseAccess(PROFILES[activeIndex].id);
    } else if (e.key === "Escape") {
      e.stopPropagation();
      openMenu(false);
    }
  }
});
document.addEventListener("mousedown", (e) => {
  if (!access.contains(e.target as Node)) openMenu(false);
});
window.addEventListener("blur", () => openMenu(false));

// ---------------------------------------------------------------- composer

let capturing = false;

function autosize(): void {
  input.style.height = "auto";
  input.style.height = `${Math.min(input.scrollHeight, 150)}px`;
}

function updateSend(): void {
  const busy = status ? isBusy(status) : false;
  send.classList.toggle("stop", busy);
  send.title = busy ? "Stop" : "Send (Enter)";
  send.disabled = !busy && !input.value.trim() && attach.hidden;
}

function showAttachment(thumbB64: string | null, kind?: AttachmentKind | null): void {
  const isImage = !!thumbB64 && kind === "image";
  attach.hidden = !thumbB64;
  look.classList.toggle("on", !!thumbB64 && !isImage);
  pick.classList.toggle("on", isImage);
  attachLabel.textContent = isImage ? "Image attached" : "Screenshot attached";
  if (thumbB64) thumb.src = `data:image/jpeg;base64,${thumbB64}`;
  updateSend();
}

let attaching = false;

/** Attach a pasted or picked image (see attach.ts); the core's event updates the row. */
async function addImage(file: Blob): Promise<void> {
  if (attaching) return;
  attaching = true;
  pick.classList.add("busy");
  try {
    await attachImage(file);
    input.focus();
  } catch (err) {
    showNotice(err instanceof Error ? err.message : String(err));
  } finally {
    attaching = false;
    pick.classList.remove("busy");
  }
}

async function submit(): Promise<void> {
  if (status && isBusy(status)) return;
  const text = input.value.trim();
  if (!text && attach.hidden) return;
  input.value = "";
  autosize();
  updateSend();
  try {
    await brain.send(text);
  } catch (err) {
    input.value = text; // keep what they typed
    autosize();
    updateSend();
    showNotice(String(err));
  }
}

input.addEventListener("input", () => {
  autosize();
  updateSend();
});
input.addEventListener("keydown", (e) => {
  if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
    e.preventDefault();
    void submit();
  }
});
send.addEventListener("click", () => {
  if (status && isBusy(status)) void brain.stop();
  else void submit();
  input.focus();
});
// Paste an image anywhere in the window (text pastes into the box as usual).
document.addEventListener("paste", (e) => {
  const image = imageFrom(e.clipboardData);
  if (!image || $<HTMLElement>("composer").offsetParent === null) return;
  e.preventDefault();
  void addImage(image);
});
// Pick an image from a folder. The native dialog (not <input type=file>): it is attached to this
// window and always shows in front, even when the app is not the active one (macOS).
pick.addEventListener("click", async () => {
  try {
    const path = await openDialog({
      title: "Attach an image",
      multiple: false,
      directory: false,
      filters: [{ name: "Images", extensions: IMAGE_EXTENSIONS }],
    });
    if (typeof path !== "string") return; // cancelled
    const bytes = await invoke<ArrayBuffer>("read_image_file", { path });
    await addImage(new Blob([bytes]));
  } catch (err) {
    showNotice(err instanceof Error ? err.message : String(err));
  }
});
look.addEventListener("click", async () => {
  if (!attach.hidden && look.classList.contains("on")) {
    await brain.clearAttachment(); // the screenshot chip toggles; over an image it replaces it
    return;
  }
  capturing = true; // this window is hidden for the capture
  try {
    showAttachment(await brain.attachScreen(), "screenshot");
  } catch (err) {
    showNotice(String(err));
  } finally {
    capturing = false;
    await getCurrentWindow().setFocus();
    input.focus();
  }
});
$<HTMLButtonElement>("unattach").addEventListener("click", () => void brain.clearAttachment());
document.querySelectorAll<HTMLButtonElement>("#mode button").forEach((button) =>
  button.addEventListener("click", () => {
    void brain.setMode(button.dataset.mode as BrainMode);
    input.focus();
  }),
);

// ---------------------------------------------------------------- chat / settings views

const gear = $<HTMLButtonElement>("gear");
const settingsPane = $<HTMLElement>("settings");
let settingsMounted = false;

async function showSettings(on: boolean): Promise<void> {
  document.body.classList.toggle("settings-view", on);
  gear.setAttribute("aria-pressed", String(on));
  gear.title = on ? "Back to chat" : "Settings";
  settingsPane.hidden = !on;
  if (on) {
    if (!settingsMounted) {
      settingsMounted = true;
      await mountSettings(settingsPane);
    } else {
      await refreshSettings();
    }
  } else {
    input.focus();
  }
}
gear.addEventListener("click", () => void showSettings(settingsPane.hidden));
$<HTMLButtonElement>("back").addEventListener("click", () => void showSettings(false));

$<HTMLButtonElement>("new").addEventListener("click", () => {
  void brain.newChat();
  input.focus();
});
window.addEventListener("keydown", (e) => {
  // Esc closes the window, unless it is clearing a draft or closing the menu.
  if (e.key !== "Escape" || capturing) return;
  if (!accessMenu.hidden) openMenu(false);
  else if (!settingsPane.hidden) {
    if (!settingsPane.contains(document.activeElement) || document.activeElement === document.body) void showSettings(false);
  }
  else if (document.activeElement === input && input.value) {
    input.value = "";
    autosize();
    updateSend();
  } else void brain.closeDetail();
});

// Links must not navigate this window: copy them instead.
log.addEventListener("click", (e) => {
  const link = (e.target as HTMLElement).closest("a");
  if (link) {
    e.preventDefault();
    void navigator.clipboard?.writeText(link.href);
    showNotice(`Link copied: ${link.href}`);
  }
});

let setupOpen = false;

/** The setup screen needs room: a minimum size while it shows, the chat minimum after. */
async function fitSetupWindow(setup: boolean): Promise<void> {
  const win = getCurrentWindow();
  const [minW, minH] = setup ? [SETUP_MIN_W, SETUP_MIN_H] : [340, 320];
  await win.setMinSize(new LogicalSize(minW, minH));
  if (setup && (window.innerWidth < minW || window.innerHeight < minH)) {
    await win.setSize(new LogicalSize(Math.max(window.innerWidth, minW), Math.max(window.innerHeight, minH)));
  }
}

async function runSetup(): Promise<void> {
  if (setupOpen) return;
  setupOpen = true;
  if (!settingsPane.hidden) await showSettings(false);
  const welcome = $<HTMLElement>("welcome");
  document.body.classList.add("welcome-view");
  welcome.hidden = false;
  await fitSetupWindow(true);
  await showWelcome(welcome);
  welcome.hidden = true;
  document.body.classList.remove("welcome-view");
  await fitSetupWindow(false);
  setupOpen = false;
  const after = await invoke<{ phase: string }>("voice_setup_status");
  if (after.phase !== "idle" && after.phase !== "ready") {
    showNotice("Downloading my voice in the background. Progress: Settings → Voice.", [
      { label: "Show", run: () => void showSettings(true) },
    ], 10000);
  }
}

/**
 * First push-to-talk without her ears (speech engine + model): Settings → Voice input, and ask
 * before downloading anything, like the voice and Claude setup.
 */
async function showEarsSetup(): Promise<void> {
  await showSettings(true);
  [...document.querySelectorAll<HTMLElement>(".settings-title")]
    .find((h) => h.textContent === "Voice input")
    ?.scrollIntoView({ block: "start" });
  const ears = await invoke<{ phase: string; downloadMb: number }>("listen_setup_status");
  if (ears.phase === "ready" || ears.phase === "downloading") return;
  const size = ears.downloadMb >= 1000 ? `${(ears.downloadMb / 1000).toFixed(1)} GB` : `${ears.downloadMb} MB`;
  showNotice(
    `To hear you I need my ears first: a one-time download (about ${size}). Everything stays on this PC.`,
    [{ label: "Download", run: () => void invoke("listen_setup_start") }],
    20000,
  );
}

async function boot(): Promise<void> {
  await brain.on.entry(upsert);
  await brain.on.approval((a) => {
    approvals = [...approvals.filter((x) => x.id !== a.id), a];
    rerender(a.entryId);
  });
  await brain.on.approvalDone(({ id }) => {
    const done = approvals.find((x) => x.id === id);
    approvals = approvals.filter((x) => x.id !== id);
    if (done) rerender(done.entryId);
  });
  await brain.on.status(applyStatus);
  await brain.on.reset(clearLog);
  await brain.on.attachment(({ thumb: t, kind }) => showAttachment(t, kind));
  const snapshot = await brain.snapshot();
  approvals = snapshot.approvals;
  snapshot.entries.forEach(upsert);

  // First run: the setup screen comes first (also from Settings → Run setup again).
  // Right after installing, the core says which guide to open (the installer's choices).
  const guide = await invoke<"setup" | "voice" | "ears" | null>("startup_guide");
  const setup = await invoke<{ needsChoice: boolean; phase: string }>("voice_setup_status");
  if (guide === "ears") await showEarsSetup();
  else if (guide === "setup" || setup.needsChoice) await runSetup();
  else if (guide === "voice") {
    await showSettings(true);
    [...document.querySelectorAll<HTMLElement>(".settings-title")]
      .find((h) => h.textContent === "Voice")
      ?.scrollIntoView({ block: "start" });
    showNotice("Thanks for installing! I'm downloading my voice now: progress is right here. I use subtitles until it's done.", [], 12000);
  }
  window.addEventListener("l2c:run-setup", () => void runSetup());
  await listen<string>("detail:guide", ({ payload }) => {
    if (payload === "ears") void showEarsSetup();
  });
  applyStatus(snapshot.status);
  showAttachment(snapshot.attachment, snapshot.attachmentKind);
  input.focus();
}

void boot();
