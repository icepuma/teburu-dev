#!/usr/bin/env bun
// Reproducible wasm-pack build for @teburu/wasm (run with Bun).
//
// - Pins wasm-pack 0.15.x (set TEBURU_ALLOW_UNPINNED_TOOL=1 to bypass).
// - Uses the wasm-bindgen `web` target (ESM + JS glue + .d.ts), which works
//   unchanged in module Web Workers and Node ESM via initSync/init.
// - Generated files live in packages/teburu-wasm/pkg (ignored by git).
// - Release profile is workspace speed-first (LTO fat, codegen-units=1,
//   panic=abort); wasm-pack applies wasm-opt -O3 when available.
// - Set TEBURU_WASM_SIZE=1 to run with wasm-opt -Oz after the build (or pass
//   TEBURU_WASM_FEATURES="full-functions,runtime" / "" for feature packs).
// - Set TEBURU_WASM_OUT_DIR to write a pack to another directory under the
//   package (for example `pkg-core`); `bun run build:packs` builds all packs.
// - TypeScript entrypoints (`index.ts`, `worker.ts`) and `examples/wasm-worker/main.ts`
//   are transpiled with Bun's bundler (`--no-bundle`) into the JS artifacts.
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const packageDir = path.resolve(here, '..');
const root = path.resolve(packageDir, '../..');
const crateDir = path.join(root, 'crates/teburu-wasm');
const outDirName = process.env.TEBURU_WASM_OUT_DIR || 'pkg';
const outDir = path.resolve(packageDir, outDirName);
const relativeOut = path.relative(packageDir, outDir);
if (!relativeOut || relativeOut.startsWith('..') || path.isAbsolute(relativeOut)) {
  console.error(`[teburu-wasm] TEBURU_WASM_OUT_DIR must stay under ${packageDir}: ${outDirName}`);
  process.exit(1);
}
const ifMissing = process.argv.includes('--if-missing');

transpileTypeScript();

if (ifMissing && fs.existsSync(path.join(outDir, 'teburu_wasm.js')) && fs.existsSync(path.join(outDir, 'teburu_wasm_bg.wasm'))) {
  console.log(`[teburu-wasm] ${relativeOut}/ already present; skipping rebuild`);
  copyLicense();
  process.exit(0);
}

const wasmPack = process.env.WASM_PACK || 'wasm-pack';
const version = spawnSync(wasmPack, ['--version'], { encoding: 'utf8' });
if (version.status !== 0) {
  console.error(`[teburu-wasm] failed to run ${wasmPack}; install wasm-pack 0.15.0 or set WASM_PACK.`);
  process.exit(1);
}
const versionText = version.stdout.trim();
if (!versionText.startsWith('wasm-pack 0.15.') && process.env.TEBURU_ALLOW_UNPINNED_TOOL !== '1') {
  console.error(`[teburu-wasm] expected pinned wasm-pack 0.15.x, found "${versionText}". Set TEBURU_ALLOW_UNPINNED_TOOL=1 to override.`);
  process.exit(1);
}

fs.rmSync(outDir, { recursive: true, force: true });

const cargoArgs = ['--locked'];
if (process.env.TEBURU_WASM_FEATURES !== undefined) {
  cargoArgs.push('--no-default-features');
  const features = process.env.TEBURU_WASM_FEATURES.trim();
  if (features.length > 0) {
    cargoArgs.push('--features', features);
  }
}
const profile = process.env.TEBURU_WASM_PROFILE || 'release';
const args = [
  'build',
  crateDir,
  '--target',
  'web',
  profile === 'release' ? '--release' : '--profile',
  ...(profile === 'release' ? [] : [profile]),
  '--out-dir',
  outDir,
  '--',
  ...cargoArgs,
];
console.log(`[teburu-wasm] ${wasmPack} ${args.join(' ')}`);
const result = spawnSync(wasmPack, args, { stdio: 'inherit', cwd: root });
if (result.status !== 0) {
  process.exit(result.status ?? 1);
}

// Remove nested package metadata to keep the npm artifact clean.
for (const extra of ['package.json', '.gitignore', 'README.md']) {
  fs.rmSync(path.join(outDir, extra), { force: true });
}
for (const required of ['teburu_wasm.js', 'teburu_wasm_bg.wasm', 'teburu_wasm.d.ts', 'teburu_wasm_bg.wasm.d.ts']) {
  if (!fs.existsSync(path.join(outDir, required))) {
    console.error(`[teburu-wasm] missing generated artifact ${required}`);
    process.exit(1);
  }
}

// Run wasm-opt ourselves with explicit Wasm feature flags for modern rustc
// output. Speed profile: -O3; size profile (TEBURU_WASM_SIZE=1): -Oz.
const wasmPath = path.join(outDir, 'teburu_wasm_bg.wasm');
const wasmOpt = findWasmOpt();
if (wasmOpt && profile === 'release') {
  const optFlag = process.env.TEBURU_WASM_SIZE === '1' ? '-Oz' : '-O3';
  const featureFlags = [
    '--enable-bulk-memory',
    '--enable-nontrapping-float-to-int',
    '--enable-sign-ext',
    '--enable-mutable-globals',
    '--enable-reference-types',
    '--enable-multivalue',
    '--enable-extended-const',
  ];
  const opt = spawnSync(wasmOpt, [optFlag, ...featureFlags, wasmPath, '-o', wasmPath], {
    stdio: 'inherit',
  });
  if (opt.status !== 0) {
    console.warn(`[teburu-wasm] ${optFlag} wasm-opt failed; keeping wasm-bindgen output`);
  }
} else if (profile === 'release') {
  console.warn('[teburu-wasm] wasm-opt not found; keeping wasm-bindgen release output (set WASM_OPT to enable -O3/-Oz)');
}

copyLicense();
if (fs.existsSync(wasmPath)) {
  const bytes = fs.statSync(wasmPath).size;
  console.log(`[teburu-wasm] built ${path.relative(root, wasmPath)} (${bytes} bytes)`);
}

function findWasmOpt() {
  if (process.env.WASM_OPT && fs.existsSync(process.env.WASM_OPT)) {
    return process.env.WASM_OPT;
  }
  const pathProbe = spawnSync(process.env.WASM_OPT || 'wasm-opt', ['--version'], { encoding: 'utf8' });
  if (!pathProbe.error && pathProbe.status === 0) {
    return process.env.WASM_OPT || 'wasm-opt';
  }
  const home = process.env.HOME || '';
  const candidates = [
    path.join(home, 'Library/Caches/.wasm-pack'),
    path.join(home, '.cache/.wasm-pack'),
    path.join(process.env.LOCALAPPDATA || '', '.wasm-pack'),
  ];
  for (const base of candidates) {
    if (!base || !fs.existsSync(base)) continue;
    for (const entry of fs.readdirSync(base)) {
      if (!entry.startsWith('wasm-opt-')) continue;
      const candidate = path.join(base, entry, 'bin', process.platform === 'win32' ? 'wasm-opt.exe' : 'wasm-opt');
      if (fs.existsSync(candidate)) {
        return candidate;
      }
    }
  }
  return null;
}

function transpileTypeScript() {
  const bun = process.versions.bun ? process.execPath : 'bun';
  const packageResult = spawnSync(
    bun,
    ['build', 'index.ts', 'worker.ts', '--no-bundle', '--outdir', '.', '--target', 'browser'],
    { cwd: packageDir, stdio: 'inherit' },
  );
  if (packageResult.status !== 0) {
    process.exit(packageResult.status ?? 1);
  }
  const exampleDir = path.join(root, 'examples/wasm-worker');
  const exampleResult = spawnSync(
    bun,
    ['build', 'main.ts', '--no-bundle', '--outdir', '.', '--target', 'browser'],
    { cwd: exampleDir, stdio: 'inherit' },
  );
  if (exampleResult.status !== 0) {
    process.exit(exampleResult.status ?? 1);
  }
}

function copyLicense() {
  const source = path.join(root, 'LICENSE');
  if (fs.existsSync(source)) {
    fs.copyFileSync(source, path.join(packageDir, 'LICENSE'));
  }
}
