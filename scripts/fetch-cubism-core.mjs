#!/usr/bin/env node
// Download the Live2D Cubism Core for Web (proprietary — not redistributable, so it is
// fetched instead of committed). By running this you accept the Live2D Proprietary
// Software License: https://www.live2d.com/eula/live2d-proprietary-software-license-agreement_en.html
//
// Usage: pnpm fetch-core [--force]

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const URL = "https://cubism.live2d.com/sdk-web/cubismcore/live2dcubismcore.min.js";
const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const out = path.join(ROOT, "public", "lib", "live2dcubismcore.min.js");

if (fs.existsSync(out) && !process.argv.includes("--force")) {
  console.log(`✓ Cubism Core already present: ${path.relative(ROOT, out)} (use --force to re-download)`);
  process.exit(0);
}

console.log(`• Downloading ${URL}`);
const res = await fetch(URL);
if (!res.ok) throw new Error(`Download failed: HTTP ${res.status}`);
const body = Buffer.from(await res.arrayBuffer());
if (!body.toString("utf8", 0, 4096).includes("Live2DCubismCore")) {
  throw new Error("Downloaded file does not look like Live2D Cubism Core");
}
fs.mkdirSync(path.dirname(out), { recursive: true });
fs.writeFileSync(out, body);
console.log(`✓ Saved ${path.relative(ROOT, out)} (${(body.length / 1024).toFixed(0)} KiB)`);
