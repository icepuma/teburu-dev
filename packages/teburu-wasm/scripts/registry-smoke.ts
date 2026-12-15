#!/usr/bin/env bun
// Post-publish smoke test: installs @teburu/wasm from the npm registry into a
// clean temporary project and runs a minimal import/calc/runtime/bundle/emit
// smoke. Usage: bun scripts/registry-smoke.ts [version]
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
const version =
  process.argv[2] || JSON.parse(fs.readFileSync(path.join(packageDir, 'package.json'), 'utf8')).version;

const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'teburu-wasm-registry-'));
try {
  fs.writeFileSync(
    path.join(temp, 'package.json'),
    JSON.stringify({ name: 'teburu-wasm-registry-smoke', private: true, type: 'module' }),
  );
  execFileSync(
    bun,
    ['add', `@teburu/wasm@${version}`, '--ignore-scripts'],
    { cwd: temp, stdio: 'inherit' },
  );
  fs.copyFileSync(path.join(fixtures, 'quote.xlsx'), path.join(temp, 'quote.xlsx'));
  fs.copyFileSync(
    path.join(fixtures, 'quote-manifest.json'),
    path.join(temp, 'quote-manifest.json'),
  );
  fs.writeFileSync(
    path.join(temp, 'smoke.ts'),
    `import fs from 'node:fs';
import assert from 'node:assert/strict';
import init, { VERSION, Workbook, WorkbookRuntime } from '@teburu/wasm';
const wasmUrl = new URL(import.meta.resolve('@teburu/wasm'));
const wasmBytes = fs.readFileSync(new URL('./pkg/teburu_wasm_bg.wasm', wasmUrl).pathname);
await init({ module_or_path: wasmBytes });
assert.equal(VERSION(), ${JSON.stringify(version)});
const bytes = fs.readFileSync('quote.xlsx');
const wb = new Workbook(bytes);
wb.recalculate();
assert.deepEqual(wb.getValue('Sheet1', 'A3'), { kind: 'number', value: 19 });
const emitted = wb.emitWorkbook();
assert.equal(emitted.length, bytes.length);
const bundle = wb.exportBundleJson();
const restored = Workbook.fromBundleJson(bundle);
assert.equal(restored.emitWorkbook().length, bytes.length);
const manifest = JSON.parse(fs.readFileSync('quote-manifest.json', 'utf8'));
const rt = WorkbookRuntime.fromBytes(bytes, manifest);
rt.setInputs({ quantity: 5, price: 4 });
rt.run();
assert.equal(rt.output('total').value, 20);
restored.free(); wb.free(); rt.free();
console.log('registry ESM smoke OK');
`,
  );
  const result = execFileSync(bun, ['smoke.ts'], { cwd: temp, encoding: 'utf8' });
  process.stdout.write(result);
  console.log(`[teburu-wasm] registry smoke OK for @teburu/wasm@${version}`);
} finally {
  fs.rmSync(temp, { recursive: true, force: true });
}
