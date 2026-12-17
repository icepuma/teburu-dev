#!/usr/bin/env bun
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const packageDir = path.resolve(import.meta.dir, '..');
const root = path.resolve(packageDir, '../..');
const binary = 'teburu_wasm_bg.wasm';
const files = ['teburu_wasm.js', binary, 'teburu_wasm.d.ts', binary + '.d.ts'];

function complete(dir: string) {
  return files.every((name) => {
    const stat = fs.lstatSync(path.join(dir, name), { throwIfNoEntry: false });
    return stat?.isFile() && stat.size > 0;
  });
}

export function build(out: string, features?: string, ifMissing = false) {
  const dir = path.resolve(packageDir, out);
  const relative = path.relative(packageDir, dir);
  if (!relative || relative.startsWith('..') || path.isAbsolute(relative)) {
    throw new Error(`Invalid WASM output directory: ${out}`);
  }
  let parent = packageDir;
  for (const component of relative.split(path.sep)) {
    parent = path.join(parent, component);
    const stat = fs.lstatSync(parent, { throwIfNoEntry: false });
    if (!stat) fs.mkdirSync(parent);
    else if (!stat.isDirectory()) throw new Error(`Invalid WASM output directory: ${out}`);
  }

  if (!ifMissing || !complete(dir)) {
    // Publish only verified outputs. Never remove a caller-supplied directory.
    const stage = fs.mkdtempSync(path.join(packageDir, '.wasm-build-'));
    try {
      compile(stage, features);
      if (!complete(stage)) throw new Error('Incomplete wasm-pack output');
      for (const name of files) fs.renameSync(path.join(stage, name), path.join(dir, name));
    } finally {
      fs.rmSync(stage, { recursive: true, force: true });
    }
  }

  if (relative === 'pkg') {
    transpile(packageDir, ['index.ts', 'worker.ts']);
    transpile(path.join(root, 'examples/wasm-worker'), ['main.ts']);
    fs.copyFileSync(path.join(root, 'LICENSE'), path.join(packageDir, 'LICENSE'));
  }
  return path.join(dir, binary);
}

function transpile(cwd: string, inputs: string[]) {
  execFileSync(process.execPath, ['build', ...inputs, '--no-bundle', '--outdir', '.', '--target', 'browser'],
    { cwd, stdio: 'inherit' });
}

function compile(dir: string, features?: string) {
  const wasmPack = process.env.WASM_PACK || 'wasm-pack';
  const version = execFileSync(wasmPack, ['--version'], { encoding: 'utf8' }).trim();
  if (!version.startsWith('wasm-pack 0.15.') && process.env.TEBURU_ALLOW_UNPINNED_TOOL !== '1') {
    throw new Error(`Expected wasm-pack 0.15.x, found ${version}`);
  }
  const profile = process.env.TEBURU_WASM_PROFILE || 'release';
  // Keep the computation-heavy packs on the balanced profile. Core and
  // explicit size builds optimize for download size at both compiler stages.
  const core = features?.trim() === '';
  const small = core || process.env.TEBURU_WASM_SIZE === '1';
  const wasmOpt = profile === 'release' ? findWasmOpt() : null;
  // Merge large specializations in core. Keep small wasm-bindgen
  // descriptors out of this pass. Its interpreter cannot follow the
  // indirect calls LLVM introduces when merging those functions.
  const coreFlags = [
    process.env.CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS,
    '-Cllvm-args=--enable-global-merge-func',
    '-Cllvm-args=--global-merging-min-merges=2',
    '-Cllvm-args=--global-merging-max-params=12',
    '-Cllvm-args=--global-merging-min-instrs=65',
  ].filter(Boolean).join(' ');
  const cargo = ['--locked'];
  if (features !== undefined) {
    cargo.push('--no-default-features');
    if (features.trim()) cargo.push('--features', features.trim());
  }
  execFileSync(wasmPack, [
    'build', 'crates/teburu-wasm', '--target', 'web',
    ...(profile === 'release' ? ['--release'] : ['--profile', profile]),
    '--out-dir', dir, '--', ...cargo,
  ], {
    cwd: root,
    stdio: 'inherit',
    // Keep the smaller release profile local to the WASM build.
    env: profile === 'release' ? {
      ...process.env,
      CARGO_PROFILE_RELEASE_OPT_LEVEL: small ? 'z' : 's',
      // Binaryen needs names to place related functions together for gzip.
      ...(core && wasmOpt ? {
        CARGO_PROFILE_RELEASE_STRIP: 'none',
        CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS: coreFlags,
      } : {}),
    } : process.env,
  });

  if (profile !== 'release') return;
  const wasmPath = path.join(dir, binary);
  if (!wasmOpt) {
    if (process.env.CI || process.env.TEBURU_WASM_SIZE === '1') throw new Error('Install Binaryen or set WASM_OPT');
    console.warn('[teburu-wasm] wasm-opt unavailable, using unoptimized local output');
    return;
  }
  const optFlag = small ? '-Oz' : '-O2';
  const featureFlags = [
    '--enable-bulk-memory',
    '--enable-nontrapping-float-to-int',
    '--enable-sign-ext',
    '--enable-mutable-globals',
    '--enable-reference-types',
    '--enable-multivalue',
    '--enable-extended-const',
  ];
  // Limit inlining in the speed packs and the core size passes.
  const tuning = core || !small ? [
    '--one-caller-inline-max-function-size=10',
    '--flexible-inline-max-function-size=10',
    '--merge-similar-functions',
    '--code-folding',
    '--duplicate-function-elimination',
    '--converge',
  ] : [];
  // Group similar functions for gzip. Restructure control flow before the
  // final size pass on core only. Other packs retain the speed profile.
  const layout = core ? ['--reorder-functions-by-name', '-Oz', '--flatten', '--rereloop', '-Oz'] : [optFlag];
  const strip = core ? ['--strip-debug', '--strip-producers'] : [];
  execFileSync(wasmOpt, [...featureFlags, ...layout, ...tuning, ...strip, wasmPath, '-o', wasmPath], { stdio: 'inherit' });
}

function findWasmOpt() {
  const tool = process.env.WASM_OPT || Bun.which('wasm-opt');
  if (tool) return tool;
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

if (import.meta.main) {
  build(process.env.TEBURU_WASM_OUT_DIR || 'pkg', process.env.TEBURU_WASM_FEATURES,
    process.argv.includes('--if-missing'));
}
