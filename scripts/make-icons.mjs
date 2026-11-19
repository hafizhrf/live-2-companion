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

// ---------------------------------------------------------------- NSIS installer images
// White with the teal mark, like the icons. NSIS wants 24-bit BMP, which sharp cannot write,
// so the pixels are rendered by sharp and wrapped in a BMP header here.

/** 24-bit bottom-up BMP from raw RGB pixels. */
function bmp(rgb, width, height) {
  const row = Math.ceil((width * 3) / 4) * 4;
  const size = 54 + row * height;
  const out = Buffer.alloc(size);
  out.write("BM", 0);
  out.writeUInt32LE(size, 2);
  out.writeUInt32LE(54, 10);
  out.writeUInt32LE(40, 14);
  out.writeInt32LE(width, 18);
  out.writeInt32LE(height, 22);
  out.writeUInt16LE(1, 26);
  out.writeUInt16LE(24, 28);
  out.writeUInt32LE(row * height, 34);
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const src = ((height - 1 - y) * width + x) * 3;
      const dst = 54 + y * row + x * 3;
      out[dst] = rgb[src + 2];
      out[dst + 1] = rgb[src + 1];
      out[dst + 2] = rgb[src];
    }
  }
  return out;
}

async function writeBmp(svgText, width, height, file) {
  const rgb = await sharp(Buffer.from(svgText)).resize(width, height).flatten({ background: "#ffffff" }).removeAlpha().raw().toBuffer();
  const { writeFile } = await import("node:fs/promises");
  await writeFile(path.join(ICONS, file), bmp(rgb, width, height));
}

const mark = (x, y, s) => `
  <g transform="translate(${x} ${y}) scale(${s}) rotate(-10 512 512)" fill="none" stroke="${TEAL}" stroke-linecap="round" stroke-linejoin="round">
    <rect x="362" y="204" width="300" height="616" rx="46" stroke-width="44"/>
    <circle cx="512" cy="404" r="62" stroke-width="40"/>
    <path d="M512 530 V 664" stroke-width="40"/>
  </g>`;

// Welcome / finish page sidebar (164×314).
await writeBmp(
  `<svg xmlns="http://www.w3.org/2000/svg" width="164" height="314" viewBox="0 0 164 314">
    <rect width="164" height="314" fill="#ffffff"/>
    <rect x="0" y="0" width="164" height="314" fill="#f3fbfa"/>
    ${mark(32, 70, 0.098)}
    <text x="82" y="214" text-anchor="middle" font-family="Segoe UI, sans-serif" font-size="20" font-weight="600" fill="#1d2430">Huohuo</text>
    <text x="82" y="236" text-anchor="middle" font-family="Segoe UI, sans-serif" font-size="11" fill="#6b7280">your desktop companion</text>
    <rect x="0" y="310" width="164" height="4" fill="${TEAL}"/>
  </svg>`,
  164,
  314,
  "installer-sidebar.bmp",
);
// Header strip on the other pages (150×57).
await writeBmp(
  `<svg xmlns="http://www.w3.org/2000/svg" width="150" height="57" viewBox="0 0 150 57">
    <rect width="150" height="57" fill="#ffffff"/>
    ${mark(96, 1, 0.054)}
  </svg>`,
  150,
  57,
  "installer-header.bmp",
);
console.log("✓ installer images: installer-sidebar.bmp, installer-header.bmp");
