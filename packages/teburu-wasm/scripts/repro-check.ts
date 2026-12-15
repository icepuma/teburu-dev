#!/usr/bin/env bun
// Verifies deterministic WASM release output by building the package twice
// with the same pinned toolchain/inputs and comparing the emitted wasm hash.
import { spawnSync } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const packageDir = path.resolve(here, '..');
const buildScript = path.join(here, 'build.ts');
const wasmPath = path.join(packageDir, 'pkg/teburu_wasm_bg.wasm');
const bun = process.versions.bun ? process.execPath : 'bun';

function buildAndHash(): string {
  const result = spawnSync(bun, [buildScript], { cwd: packageDir, stdio: 'inherit' });
  if (result.status !== 0) {
    process.exit(result.status ?? 1);
  }
  if (!fs.existsSync(wasmPath)) {
    console.error(`[teburu-wasm] reproducible build missing ${wasmPath}`);
    process.exit(1);
  }
  return crypto.createHash('sha256').update(fs.readFileSync(wasmPath)).digest('hex');
}

const first = buildAndHash();
const second = buildAndHash();
if (first !== second) {
  console.error(`[teburu-wasm] reproducible build mismatch:\n  first:  ${first}\n  second: ${second}`);
  process.exit(1);
}
console.log(`[teburu-wasm] reproducible build OK (sha256 ${first})`);
