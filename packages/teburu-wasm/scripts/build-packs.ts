#!/usr/bin/env bun
// Builds the feature-pack matrix measured by `xtask wasm size`:
//   pkg-core       workbook facade core (no function families, no runtime/VBA)
//   pkg-functions  core + full worksheet function families
//   pkg-runtime    full functions + runtime bindings
//   pkg            full package (functions + runtime + VBA/forms; default)
//
// All packs use the pinned wasm-pack. Core uses the smaller Rust profile.
// `pkg/` is the distributable package; `pkg-*` directories are measurement
// artifacts and are ignored by git.
import { build } from './build.ts';

const packs = [
  { name: 'core', outDir: 'pkg-core', features: '' },
  { name: 'functions', outDir: 'pkg-functions', features: 'full-functions' },
  { name: 'runtime', outDir: 'pkg-runtime', features: 'full-functions,runtime' },
  // Full pack uses crate default features (full-functions + runtime + vba) so
  // `bun run build` and `bun run build:packs` produce the same distributable pkg.
  { name: 'full', outDir: 'pkg', features: undefined },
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
  build(pack.outDir, pack.features);
  if (pack.name === 'core') await import('./core-smoke.ts');
}
