#!/usr/bin/env bun
// Verifies `bun pm pack` contents and runs an ESM smoke test against the
// unpacked tarball (no network required).
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const packageDir = path.resolve(here, '..');
const root = path.resolve(packageDir, '../..');
const fixtures = path.join(root, 'crates/teburu-wasm/tests/fixtures');
const bun = process.versions.bun ? process.execPath : 'bun';

if (!fs.existsSync(path.join(packageDir, 'pkg/teburu_wasm_bg.wasm'))) {
  execFileSync(bun, [path.join(here, 'build.ts'), '--if-missing'], {
    cwd: packageDir,
    stdio: 'inherit',
  });
}

const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'teburu-wasm-pack-'));
try {
  execFileSync(
    bun,
    ['pm', 'pack', '--ignore-scripts', '--destination', temp],
    { cwd: packageDir, stdio: 'inherit' },
  );
  const tarballName = fs.readdirSync(temp).find((name) => name.endsWith('.tgz'));
  if (!tarballName) {
    throw new Error('bun pm pack did not produce a .tgz tarball');
  }
  const tarball = path.join(temp, tarballName);
  const entries = execFileSync('tar', ['-tzf', tarball], { encoding: 'utf8' })
    .split('\n')
    .map((entry) => entry.trim())
    .filter(Boolean)
    .map((entry) => entry.replace(/^package\//, ''));
  const files = new Set(entries);
  for (const required of [
    'package.json',
    'index.js',
    'index.d.ts',
    'worker.js',
    'worker.d.ts',
    'README.md',
    'LICENSE',
    'pkg/teburu_wasm.js',
    'pkg/teburu_wasm.d.ts',
    'pkg/teburu_wasm_bg.wasm',
    'pkg/teburu_wasm_bg.wasm.d.ts',
  ]) {
    if (!files.has(required)) {
      throw new Error(`packed tarball is missing required artifact ${required}`);
    }
  }
  const installRoot = path.join(temp, 'consumer');
  const scopeDir = path.join(installRoot, 'node_modules/@teburu/wasm');
  fs.mkdirSync(scopeDir, { recursive: true });
  execFileSync('tar', ['-xzf', tarball, '-C', scopeDir, '--strip-components=1']);
  fs.writeFileSync(
    path.join(installRoot, 'package.json'),
    JSON.stringify({ name: 'pack-smoke-consumer', private: true, type: 'module' }),
  );
  fs.copyFileSync(path.join(fixtures, 'quote.xlsx'), path.join(installRoot, 'quote.xlsx'));
  fs.copyFileSync(
    path.join(fixtures, 'quote-manifest.json'),
    path.join(installRoot, 'quote-manifest.json'),
  );
  fs.writeFileSync(
    path.join(installRoot, 'smoke.ts'),
    `import fs from 'node:fs';
import assert from 'node:assert/strict';
import init, { Workbook, WorkbookRuntime } from '@teburu/wasm';
const wasmUrl = new URL(import.meta.resolve('@teburu/wasm'));
const wasmBytes = fs.readFileSync(new URL('./pkg/teburu_wasm_bg.wasm', wasmUrl).pathname);
await init({ module_or_path: wasmBytes });
const wb = new Workbook(fs.readFileSync('quote.xlsx'));
wb.recalculate();
assert.deepEqual(wb.getValue('Sheet1', 'A3'), { kind: 'number', value: 19 });
const bundle = wb.exportBundleJson();
const restored = Workbook.fromBundleJson(bundle);
assert.equal(restored.emitWorkbook().length, fs.readFileSync('quote.xlsx').length);
const manifest = JSON.parse(fs.readFileSync('quote-manifest.json', 'utf8'));
const rt = WorkbookRuntime.fromBytes(fs.readFileSync('quote.xlsx'), manifest);
rt.setInputs({ quantity: 5, price: 4 });
rt.run();
assert.equal(rt.output('total').value, 20);
restored.free(); wb.free(); rt.free();
console.log('packed ESM smoke OK');
`,
  );
  const result = execFileSync(bun, ['smoke.ts'], {
    cwd: installRoot,
    encoding: 'utf8',
  });
  process.stdout.write(result);
  const output = process.env.TEBURU_PACK_OUTPUT;
  if (output) {
    fs.mkdirSync(output, { recursive: true });
    fs.copyFileSync(tarball, path.join(output, tarballName));
  }
  console.log(
    `[teburu-wasm] bun pack OK: ${tarballName} (${fs.statSync(tarball).size} bytes, ${entries.length} entries)`,
  );
} finally {
  fs.rmSync(temp, { recursive: true, force: true });
}
