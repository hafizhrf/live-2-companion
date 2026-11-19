#!/usr/bin/env node
// Generate original app + tray icons (a talisman on a teal disc) — no model art involved.
// Usage: pnpm make-icons   (also runs `tauri icon` to build the bundle icon set)

import path from "node:path";
import { fileURLToPath } from "node:url";
import sharp from "sharp";

const ICONS = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "src-tauri", "icons");

const svg = ({ disc, paper, ink }) => `
<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">
  <circle cx="512" cy="512" r="480" fill="${disc}"/>
  <g transform="rotate(-8 512 512)">
    <rect x="352" y="170" width="320" height="684" rx="28" fill="${paper}"/>
    <rect x="392" y="214" width="240" height="596" rx="14" fill="none" stroke="${ink}" stroke-width="22"/>
    <circle cx="512" cy="372" r="70" fill="none" stroke="${ink}" stroke-width="26"/>
    <path d="M512 470 L512 760 M444 560 L580 560 M456 660 L568 660" stroke="${ink}" stroke-width="28" stroke-linecap="round"/>
  </g>
</svg>`;

const active = svg({ disc: "#1f9e8f", paper: "#f6d66b", ink: "#c0392b" });
const hibernated = svg({ disc: "#6b7280", paper: "#d1d5db", ink: "#4b5563" });

await sharp(Buffer.from(active)).png().toFile(path.join(ICONS, "source.png"));
await sharp(Buffer.from(active)).resize(64, 64).png().toFile(path.join(ICONS, "tray-active.png"));
await sharp(Buffer.from(hibernated)).resize(64, 64).png().toFile(path.join(ICONS, "tray-hibernated.png"));
console.log("✓ icons: source.png, tray-active.png, tray-hibernated.png");
