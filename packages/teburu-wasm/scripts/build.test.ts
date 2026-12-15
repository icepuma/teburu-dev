import { expect, test } from 'bun:test';
import fs from 'node:fs';
import path from 'node:path';
import { build } from './build.ts';

test('rejects outputs outside the package or at its root', () => {
  for (const dir of ['..', '.']) expect(() => build(dir)).toThrow('Invalid WASM output');
});

test('a failed optimizer preserves the previous pack and unrelated files', () => {
  const dir = fs.mkdtempSync(path.resolve(import.meta.dir, '../.wasm-test-'));
  try {
    fs.symlinkSync(dir, path.join(dir, 'link'), 'dir');
    expect(() => build(path.join(dir, 'link', 'nested'))).toThrow('Invalid WASM output');
    expect(fs.existsSync(path.join(dir, 'nested'))).toBe(false);

    const binary = path.join(dir, 'teburu_wasm_bg.wasm');
    const tool = path.join(dir, 'wasm-pack');
    fs.writeFileSync(binary, 'previous');
    fs.writeFileSync(tool, '#!/usr/bin/env bun\nconsole.log("wasm-pack 0.15.0");\n', { mode: 0o755 });
    const result = Bun.spawnSync([process.execPath, path.join(import.meta.dir, 'build.ts'), '--if-missing'], {
      env: { ...process.env, TEBURU_WASM_OUT_DIR: dir, TEBURU_WASM_PROFILE: 'release',
        WASM_PACK: tool, WASM_OPT: path.join(dir, 'missing-optimizer') },
    });
    expect(result.exitCode).not.toBe(0);
    expect(result.stderr.toString()).toContain('missing-optimizer');
    expect(fs.readFileSync(binary, 'utf8')).toBe('previous');
    expect(fs.existsSync(tool)).toBe(true);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
