#!/usr/bin/env bun
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { build } from './build.ts';

function hash(file: string) {
  return crypto.createHash('sha256').update(fs.readFileSync(file)).digest('hex');
}

// Keep the tested package intact for the size and browser jobs.
const pkg = path.resolve(import.meta.dir, '..');
const first = hash(process.argv.includes('--from-built')
  ? path.join(pkg, 'pkg/teburu_wasm_bg.wasm')
  : build('pkg'));
const dir = fs.mkdtempSync(path.join(pkg, '.wasm-repro-'));
try {
  const second = hash(build(dir));
  if (first !== second) throw new Error(`WASM hash mismatch: ${first} != ${second}`);
  console.log(`[teburu-wasm] reproducible build OK (sha256 ${first})`);
} finally {
  fs.rmSync(dir, { recursive: true, force: true });
}
