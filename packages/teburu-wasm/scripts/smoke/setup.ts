import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import init from '../../index.js';

const here = path.dirname(fileURLToPath(import.meta.url));
const packageDir = path.resolve(here, '../..');
export const packageVersion = JSON.parse(fs.readFileSync(path.join(packageDir, 'package.json'), 'utf8')).version;
const root = path.resolve(packageDir, '../..');
const fixtures = path.join(root, 'crates/teburu-wasm/tests/fixtures');
const wasmPath = path.join(packageDir, 'pkg/teburu_wasm_bg.wasm');

const wasmBytes = fs.readFileSync(wasmPath);
await init({ module_or_path: wasmBytes });

export function sha256(bytesOrText) {
  return crypto.createHash('sha256').update(bytesOrText).digest('hex');
}
export function readFixture(name) {
  return fs.readFileSync(path.join(fixtures, name));
}
export const golden = JSON.parse(readFixture('golden.json').toString('utf8'));
export const quoteBytes = readFixture('quote.xlsx');
export const kernelBytes = readFixture('kernels.xlsx');
export const manifestJson = readFixture('quote-manifest.json').toString('utf8');
export const manifest = JSON.parse(manifestJson);

export function assertTeburuError(fn, expectedCode) {
  let thrown = null;
  try {
    fn();
  } catch (error) {
    thrown = error;
  }
  assert.ok(thrown, 'expected a thrown TeburuError');
  assert.equal(thrown.name, 'TeburuError');
  assert.equal(typeof thrown.code, 'string');
  assert.equal(typeof thrown.message, 'string');
  assert.equal(typeof thrown.details, 'object');
  if (expectedCode !== undefined) {
    assert.equal(thrown.code, expectedCode, `unexpected error code: ${thrown.code}: ${thrown.message}`);
  }
  return thrown;
}

export function outcomeShape(outcome) {
  return {
    state: outcome.state,
    pendingInputs: outcome.pendingInputs.map((request) => ({
      id: request.id,
      name: request.spec.name,
      kind: reduceInputKind(request.spec),
    })),
    pendingCapabilities: outcome.pendingCapabilities.map((request) => ({
      id: request.id,
      kind: reduceCapabilityKind(request.kind),
    })),
    messages: outcome.messages.map((message) => ({
      text: message.text,
      title: message.title,
      severity: message.severity,
    })),
    workflowOutputs: outcome.workflowOutputs,
    diagnostics: outcome.diagnostics.map((diagnostic) => diagnostic.code),
  };
}

function reduceInputKind(spec) {
  if (spec.kind.kind === 'prompt') {
    return { kind: 'prompt', message: spec.kind.message };
  }
  if (spec.kind.kind === 'message_button') {
    return { kind: 'message_button', message: spec.kind.message };
  }
  if (spec.kind.kind === 'form') {
    return {
      kind: 'form',
      title: spec.kind.form.title,
      fields: spec.kind.form.fields.map((field) => field.name),
    };
  }
  return { kind: spec.kind.kind };
}

function reduceCapabilityKind(kind) {
  if (kind.kind === 'environment_lookup') {
    return { kind: 'environment_lookup', name: kind.name };
  }
  return { kind: kind.kind };
}

export function scalarType(kind) {
  return { kind };
}
export function emptyConstraints() {
  return { min: null, max: null, min_length: null, max_length: null, allowed_values: [] };
}
export function scalarShape() {
  return { kind: 'scalar' };
}
