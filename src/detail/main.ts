// Conversation detail window (light): full history with tool activity and the long-form
// `@detail` answers rendered as markdown. Questions are asked through the palette.
import DOMPurify from "dompurify";
import { marked } from "marked";
import { brain, isBusy, type BrainStatus, type Entry, type PermissionProfile } from "../brain";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const log = $<HTMLElement>("log");
const empty = $<HTMLElement>("empty");
const dot = $<HTMLElement>("dot");
const stateText = $<HTMLElement>("state");
const perm = $<HTMLSelectElement>("perm");
const notice = $<HTMLElement>("notice");
const noticeText = $<HTMLElement>("notice-text");
const noticeActions = $<HTMLElement>("notice-actions");

const isMac = navigator.userAgent.includes("Mac");
$<HTMLElement>("ask-key").textContent = isMac ? "⌘⇧Space" : "Ctrl+Shift+Space";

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
    says.forEach((s) => wrap.append(el("p", "", s.en)));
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
  if (!entry.done && !says.length && !entry.detail.trim()) {
    const typing = el("div", "typing");
    typing.append(el("span"), el("span"), el("span"));
    box.append(typing);
  }
  return box;
}

function upsert(entry: Entry): void {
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
  const mode = next.mode === "deep" ? "Deep" : "Fast";
  stateText.textContent =
    next.state === "tool" ? `${next.label ?? "Working"}…`
    : next.state === "thinking" ? "Thinking…"
    : next.state === "idle" ? `Ready · ${mode}`
    : `Resting · ${mode} (wakes on your next question)`;
  perm.value = next.permissions;
  $<HTMLElement>("perm-row").classList.toggle("full", next.permissions === "full");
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

perm.addEventListener("change", () => {
  const next = perm.value as PermissionProfile;
  if (status) perm.value = status.permissions; // applied once confirmed
  if (next === "full") {
    showNotice(
      "Full access lets Claude run any command and edit any file without asking.",
      [
        { label: "Enable", run: () => void brain.setPermissions("full") },
        { label: "Cancel", run: () => {} },
      ],
      0,
    );
  } else {
    void brain.setPermissions(next);
  }
});

$<HTMLButtonElement>("ask").addEventListener("click", () => void brain.togglePalette());
$<HTMLButtonElement>("new").addEventListener("click", () => void brain.newChat());
window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") void brain.closeDetail();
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

async function boot(): Promise<void> {
  await brain.on.entry(upsert);
  await brain.on.status(applyStatus);
  await brain.on.reset(clearLog);
  const snapshot = await brain.snapshot();
  snapshot.entries.forEach(upsert);
  applyStatus(snapshot.status);
}

void boot();
