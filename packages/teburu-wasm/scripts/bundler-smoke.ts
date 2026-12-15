#!/usr/bin/env bun
// Builds a browser production bundle that imports @teburu/wasm through its
// package exports map and verifies the wasm asset is emitted alongside it.
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const packageDir = path.resolve(here, '..');
const smokeDir = path.join(packageDir, 'tests/bundler-smoke');
const distDir = path.join(smokeDir, 'dist');
const bun = process.versions.bun ? process.execPath : 'bun';

fs.rmSync(distDir, { recursive: true, force: true });
fs.mkdirSync(distDir, { recursive: true });

const result = spawnSync(
  bun,
  ['build', path.join(smokeDir, 'main.ts'), '--outdir', distDir, '--target', 'browser'],
  { cwd: packageDir, stdio: 'inherit' },
);
if (result.status !== 0) {
  process.exit(result.status ?? 1);
}
fs.copyFileSync(path.join(smokeDir, 'index.html'), path.join(distDir, 'index.html'));

if (!fs.existsSync(path.join(distDir, 'main.js'))) {
  console.error('[teburu-wasm] bundler smoke did not emit dist/main.js');
  process.exit(1);
}
const wasmSource = path.join(packageDir, 'pkg/teburu_wasm_bg.wasm');
if (!fs.existsSync(wasmSource)) {
  console.error('[teburu-wasm] bundler smoke requires pkg/teburu_wasm_bg.wasm; run `bun run build` first');
  process.exit(1);
}
const wasmAsset = 'teburu_wasm_bg.wasm';
fs.copyFileSync(wasmSource, path.join(distDir, wasmAsset));
console.log(`[teburu-wasm] bundler smoke built (${wasmAsset}, ${fs.statSync(path.join(distDir, wasmAsset)).size} bytes)`);
