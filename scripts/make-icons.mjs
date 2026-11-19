#!/usr/bin/env node
// Generate the app + tray icons: a minimal talisman mark on white — original art, no model assets.
// Usage: pnpm make-icons   (also runs `tauri icon` to build the bundle icon set)

import path from "node:path";
import { fileURLToPath } from "node:url";
import sharp from "sharp";

const ICONS = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "src-tauri", "icons");

const TEAL = "#1f9e8f";
const GREY = "#9aa1ab";
const MOON = "#4b5563";

/**
 * The mark: a talisman outline (tilted), a dot and a short stroke. `weight` thickens the lines
 * for tiny tray sizes; `badge` adds a crescent moon (hibernating).
 */
const svg = ({ ink, weight = 1, badge = false, inset = 0, scale = 1 }) => {
  const w = (n) => n * weight;
  return `
<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">
  <rect x="${32 + inset}" y="${32 + inset}" width="${960 - 2 * inset}" height="${960 - 2 * inset}" rx="${230 - inset / 2}"
        fill="#ffffff" stroke="#e3e7ec" stroke-width="12"/>
  <g transform="translate(512 512) scale(${scale}) translate(-512 -512) rotate(-10 512 512)" fill="none" stroke="${ink}" stroke-linecap="round" stroke-linejoin="round">
    <rect x="${372 - w(10)}" y="${214 - w(10)}" width="${280 + w(20)}" height="${596 + w(20)}" rx="${46}" stroke-width="${w(44)}"/>
    <circle cx="512" cy="${404}" r="${62}" stroke-width="${w(40)}"/>
    <path d="M512 ${520 + w(10)} V ${664}" stroke-width="${w(40)}"/>
  </g>
  ${
    badge
      ? `<circle cx="790" cy="790" r="196" fill="#ffffff"/>
         <path d="M850 690 a130 130 0 1 0 40 170 a104 104 0 1 1 -40 -170 z" fill="${MOON}"/>`
      : ""
  }
</svg>`;
};

const app = svg({ ink: TEAL });
// Tray icons are tiny (16–32 px): a bigger, bolder mark with less padding.
const trayActive = svg({ ink: TEAL, weight: 1.35, scale: 1.3 });
const trayHibernated = svg({ ink: GREY, weight: 1.35, scale: 1.3, badge: true });

await sharp(Buffer.from(app)).png().toFile(path.join(ICONS, "source.png"));
await sharp(Buffer.from(trayActive)).resize(64, 64).png().toFile(path.join(ICONS, "tray-active.png"));
await sharp(Buffer.from(trayHibernated)).resize(64, 64).png().toFile(path.join(ICONS, "tray-hibernated.png"));
if (process.argv.includes("--preview")) {
  const out = process.argv[process.argv.indexOf("--preview") + 1];
  const tile = (s, size) => sharp(Buffer.from(s)).resize(size, size).png().toBuffer();
  const bg = { r: 32, g: 32, b: 36, alpha: 1 };
  const parts = [
    { input: await tile(app, 256), left: 24, top: 24 },
    { input: await tile(trayActive, 32), left: 312, top: 24 },
    { input: await tile(trayHibernated, 32), left: 360, top: 24 },
    { input: await tile(trayActive, 16), left: 312, top: 80 },
    { input: await tile(trayHibernated, 16), left: 360, top: 80 },
    { input: await tile(trayActive, 64), left: 312, top: 120 },
    { input: await tile(trayHibernated, 64), left: 392, top: 120 },
  ];
  await sharp({ create: { width: 480, height: 304, channels: 4, background: bg } }).composite(parts).png().toFile(out);
  console.log(`✓ preview: ${out}`);
}
console.log("✓ icons: source.png, tray-active.png, tray-hibernated.png");
