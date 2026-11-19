#!/usr/bin/env node
// Prepare a Live2D model zip for the widget:
//   1. extract the zip into a temp dir
//   2. copy the model into public/models/<name>/ with a clean layout
//   3. downscale textures (default 2048px — the source 8192² textures cost ~1 GiB of GPU memory)
//   4. patch model3.json: register Expressions + Motions, fill the EyeBlink / LipSync groups
//
// Usage: pnpm prepare-model [--zip <path>] [--size 2048] [--idle Scene1]
// The output is gitignored: model assets are copyrighted and must never be committed.

import { parseArgs } from "node:util";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import extract from "extract-zip";
import sharp from "sharp";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

const { values: args } = parseArgs({
  options: {
    zip: { type: "string", default: path.join(os.homedir(), "Downloads", "huohuo2.zip") },
    size: { type: "string", default: "2048" },
    idle: { type: "string", default: "Scene1" },
    out: { type: "string", default: path.join(ROOT, "public", "models") },
  },
});

const textureSize = Number.parseInt(args.size, 10);
if (!Number.isFinite(textureSize) || textureSize < 256) {
  throw new Error(`--size must be a number >= 256 (got ${args.size})`);
}
const zipPath = path.resolve(args.zip);
if (!fs.existsSync(zipPath)) throw new Error(`Model zip not found: ${zipPath}`);

const slug = (s) => s.replace(/[^A-Za-z0-9_-]+/g, "_");
const stem = (file, ext) => path.basename(file).slice(0, -ext.length);

function findFile(dir, suffix) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      const hit = findFile(p, suffix);
      if (hit) return hit;
    } else if (entry.name.endsWith(suffix)) {
      return p;
    }
  }
  return null;
}

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "l2c-model-"));
try {
  console.log(`• Extracting ${zipPath}`);
  await extract(zipPath, { dir: tmp });

  const model3Path = findFile(tmp, ".model3.json");
  if (!model3Path) throw new Error("No *.model3.json found in the zip");
  const srcDir = path.dirname(model3Path);
  const name = stem(model3Path, ".model3.json");
  const model = JSON.parse(fs.readFileSync(model3Path, "utf8"));
  const refs = model.FileReferences;

  const outDir = path.join(path.resolve(args.out), name);
  fs.rmSync(outDir, { recursive: true, force: true });
  fs.mkdirSync(path.join(outDir, "textures"), { recursive: true });
  fs.mkdirSync(path.join(outDir, "expressions"), { recursive: true });
  fs.mkdirSync(path.join(outDir, "motions"), { recursive: true });

  // Core files keep their names.
  for (const key of ["Moc", "Physics", "Pose", "DisplayInfo", "UserData"]) {
    if (refs[key]) fs.copyFileSync(path.join(srcDir, refs[key]), path.join(outDir, path.basename(refs[key])));
    if (refs[key]) refs[key] = path.basename(refs[key]);
  }

  // Textures: downscale (never upscale), keep alpha.
  refs.Textures = await Promise.all(
    refs.Textures.map(async (tex, i) => {
      const rel = `textures/texture_${String(i).padStart(2, "0")}.png`;
      const meta = await sharp(path.join(srcDir, tex)).metadata();
      await sharp(path.join(srcDir, tex))
        .resize({ width: textureSize, height: textureSize, fit: "inside", withoutEnlargement: true })
        .png({ compressionLevel: 9 })
        .toFile(path.join(outDir, rel));
      console.log(`• Texture ${tex} ${meta.width}x${meta.height} → ${rel} (max ${textureSize}px)`);
      return rel;
    }),
  );

  // Expressions: every *.exp3.json next to the model.
  const files = fs.readdirSync(srcDir);
  refs.Expressions = files
    .filter((f) => f.endsWith(".exp3.json"))
    .sort()
    .map((f) => {
      const exprName = stem(f, ".exp3.json");
      const rel = `expressions/${slug(exprName)}.exp3.json`;
      fs.copyFileSync(path.join(srcDir, f), path.join(outDir, rel));
      return { Name: exprName, File: rel };
    });

  // Motions: one group per motion file, plus an Idle group.
  const motions = {};
  for (const f of files.filter((f) => f.endsWith(".motion3.json")).sort()) {
    const motionName = stem(f, ".motion3.json");
    const rel = `motions/${slug(motionName)}.motion3.json`;
    fs.copyFileSync(path.join(srcDir, f), path.join(outDir, rel));
    motions[motionName] = [{ File: rel, FadeInTime: 0.5, FadeOutTime: 0.5 }];
    if (motionName === args.idle) motions.Idle = [{ File: rel, FadeInTime: 0.5, FadeOutTime: 0.5 }];
  }
  refs.Motions = motions;

  // Groups: EyeBlink / LipSync are empty in many VTube Studio exports.
  const cdi = refs.DisplayInfo ? JSON.parse(fs.readFileSync(path.join(outDir, refs.DisplayInfo), "utf8")) : null;
  const params = new Set((cdi?.Parameters ?? []).map((p) => p.Id));
  const has = (id) => params.size === 0 || params.has(id);
  const groups = new Map((model.Groups ?? []).map((g) => [g.Name, g]));
  const fill = (groupName, ids) => {
    const g = groups.get(groupName) ?? { Target: "Parameter", Name: groupName, Ids: [] };
    if (!g.Ids?.length) g.Ids = ids.filter(has);
    groups.set(groupName, g);
  };
  fill("EyeBlink", ["ParamEyeLOpen", "ParamEyeROpen"]);
  fill("LipSync", ["ParamMouthOpenY"]);
  model.Groups = [...groups.values()];

  fs.writeFileSync(path.join(outDir, `${name}.model3.json`), JSON.stringify(model, null, 2));
  fs.writeFileSync(
    path.join(outDir, "LICENSE-NOTE.txt"),
    [
      `Source: ${path.basename(zipPath)}`,
      "Character copyright belongs to its owner (for huohuo: miHoYo / HoYoverse).",
      "Personal, non-commercial use only. No redistribution. Do not commit or share these files.",
      "",
    ].join("\n"),
  );

  console.log(`\n✓ ${name}: ${refs.Expressions.length} expressions, ${Object.keys(motions).length} motion groups`);
  console.log(`  EyeBlink=${JSON.stringify(groups.get("EyeBlink").Ids)} LipSync=${JSON.stringify(groups.get("LipSync").Ids)}`);
  console.log(`  → ${path.relative(ROOT, path.join(outDir, `${name}.model3.json`))}`);
} finally {
  fs.rmSync(tmp, { recursive: true, force: true });
}
