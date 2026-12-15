#!/usr/bin/env bun
// Builds the feature-pack matrix measured by `xtask wasm size`:
//   pkg-core       workbook facade core (no function families, no runtime/VBA)
//   pkg-functions  core + full worksheet function families
//   pkg-runtime    full functions + runtime bindings
//   pkg            full package (functions + runtime + VBA/forms; default)
//
// Each pack uses the same pinned wasm-pack/release profile as `bun run build`.
// `pkg/` is the distributable package; `pkg-*` directories are measurement
// artifacts and are ignored by git.
import { spawnSync } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const packageDir = path.resolve(here, '..');
const buildScript = path.join(here, 'build.ts');

const packs = [
  { name: 'core', outDir: 'pkg-core', features: '' },
  { name: 'functions', outDir: 'pkg-functions', features: 'full-functions' },
  { name: 'runtime', outDir: 'pkg-runtime', features: 'full-functions,runtime' },
  // Full pack uses crate default features (full-functions + runtime + vba) so
  // `bun run build` and `bun run build:packs` produce the same distributable pkg.
  { name: 'full', outDir: 'pkg', features: null },
];

// Validate the full request before writing any output. Keep the full pack last.
const requested = new Set(process.argv.slice(2));
for (const name of requested) {
  if (!packs.some((pack) => pack.name === name)) {
    console.error(`[teburu-wasm] unknown pack: ${name}`);
    process.exit(1);
  }
}

for (const pack of packs) {
  if (requested.size && !requested.has(pack.name)) continue;
  console.log(`[teburu-wasm] building ${pack.name} pack -> ${pack.outDir}/`);
  const env: NodeJS.ProcessEnv = { ...process.env, TEBURU_WASM_OUT_DIR: pack.outDir };
  if (pack.features === null) {
    delete env.TEBURU_WASM_FEATURES;
  } else {
    env.TEBURU_WASM_FEATURES = pack.features;
  }
  const result = spawnSync(process.versions.bun ? process.execPath : 'bun', [buildScript], {
    cwd: packageDir,
    stdio: 'inherit',
    env,
  });
  if (result.status !== 0) {
    process.exit(result.status ?? 1);
  }
}
