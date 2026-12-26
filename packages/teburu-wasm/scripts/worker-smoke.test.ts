import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { test } from 'bun:test';
import { fileURLToPath } from 'node:url';
import { Worker } from 'node:worker_threads';

const here = path.dirname(fileURLToPath(import.meta.url));
const packageDir = path.resolve(here, '..');
const packageVersion = JSON.parse(fs.readFileSync(path.join(packageDir, 'package.json'), 'utf8')).version;
const root = path.resolve(packageDir, '../..');
const fixtures = path.join(root, 'crates/teburu-wasm/tests/fixtures');
const wasmPath = path.join(packageDir, 'pkg/teburu_wasm_bg.wasm');
const workerUrl = new URL('../worker.js', import.meta.url);

const quoteBytes = fs.readFileSync(path.join(fixtures, 'quote.xlsx'));
const manifest = JSON.parse(fs.readFileSync(path.join(fixtures, 'quote-manifest.json'), 'utf8'));
const golden = JSON.parse(fs.readFileSync(path.join(fixtures, 'golden.json'), 'utf8'));

interface PendingCall {
  resolve: (value: any) => void;
  reject: (error: any) => void;
}

function sha256(bytes: crypto.BinaryLike): string {
  return crypto.createHash('sha256').update(bytes).digest('hex');
}
function transferable(bytes: Uint8Array): ArrayBuffer {
  return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;
}
function toBytes(value: any): Uint8Array {
  if (value instanceof Uint8Array) return value;
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  return Uint8Array.from(value);
}

class WorkerClient {
  worker: Worker;
  nextId: number;
  pending: Map<number, PendingCall>;

  constructor() {
    this.worker = new Worker(workerUrl);
    this.nextId = 1;
    this.pending = new Map();
    this.worker.on('message', (message: any) => {
      const entry = this.pending.get(message.id);
      if (!entry) return;
      this.pending.delete(message.id);
      if (message.ok) entry.resolve(message.result);
      else entry.reject(message.error);
    });
    this.worker.on('error', (error: Error) => {
      for (const entry of this.pending.values()) entry.reject(error);
      this.pending.clear();
    });
  }
  call<T = any>(op: string, payload: Record<string, any> = {}, transfer: Transferable[] = []): Promise<T> {
    const id = this.nextId++;
    return new Promise<T>((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.worker.postMessage({ ...payload, id, op }, transfer as any);
    });
  }
  async close(): Promise<void> {
    await this.worker.terminate();
  }
}

async function assertWorkerError(promise: Promise<unknown>, expectedCode?: string): Promise<any> {
  let thrown: any = null;
  try {
    await promise;
  } catch (error) {
    thrown = error;
  }
  assert.ok(thrown, 'expected worker error');
  assert.equal(typeof thrown.code, 'string');
  assert.equal(typeof thrown.message, 'string');
  assert.equal(typeof thrown.details, 'object');
  if (expectedCode !== undefined) assert.equal(thrown.code, expectedCode);
  return thrown;
}

test('worker protocol: load/graph/edit/recalc/emit/bundle/runtime/workflows/vba', async () => {
  const client = new WorkerClient();
  try {
    const wasmCopy = fs.readFileSync(wasmPath);
    const wasmBuffer = transferable(wasmCopy);
    const init = await client.call('init', { wasmBytes: wasmBuffer }, [wasmBuffer]);
    assert.equal(init.version, packageVersion);
    assert.equal(wasmBuffer.byteLength, 0); // transferred
    assert.equal((await client.call('init')).initialized, true);

    const quoteBuffer = transferable(quoteBytes);
    const loaded = await client.call('load', { bytes: quoteBuffer }, [quoteBuffer]);
    assert.equal(quoteBuffer.byteLength, 0);
    assert.equal(loaded.snapshot.f0Eligible, true);
    assert.deepEqual(loaded.snapshot.sheetNames, ['Sheet1']);
    assert.equal(loaded.info.capabilities.ooxml.hasCustomXml, true);
    assert.equal((await client.call('graph')).nodeCount, golden.workbook.graph.nodeCount);
    assert.equal((await client.call('recalculate', {})).evaluatedCells, 4);
    assert.deepEqual(await client.call('getValue', { sheet: 'Sheet1', cell: 'A3' }), golden.workbook.recalc.A3);
    assert.deepEqual(await client.call('getValue', { sheet: 'Sheet1', cell: 'C1' }), golden.workbook.recalc.C1);
    assert.equal(await client.call('getFormula', { sheet: 'Sheet1', cell: 'A3' }), '=A1*A2');
    const cellNode = await client.call('cellNode', { sheet: 'Sheet1', cell: 'A3' });
    assert.ok(cellNode.id);
    assert.ok(Array.isArray(await client.call('directPrecedents', { nodeId: cellNode.id })));

    // Edit + emit transferable bytes + bundle round-trip.
    assert.equal((await client.call('setValue', { sheet: 'Sheet1', cell: 'A1', value: 5 })).applied, true);
    await client.call('recalculate', {});
    const emitted = toBytes(await client.call('emitWorkbook'));
    assert.equal(sha256(emitted), golden.workbook.edit.emitSha256);
    assert.equal(await client.call('emissionReport', {}).then((r) => r.f0ByteIdentical), false);
    // Reload the unmodified workbook for canonical bundle goldens.
    await client.call('load', { bytes: transferable(quoteBytes) });
    const bundleJson = await client.call('exportBundle', { format: 'json' });
    assert.equal(sha256(Buffer.from(bundleJson, 'utf8')), golden.workbook.bundle.jsonSha256);
    const imported = await client.call('importBundle', { format: 'json', data: bundleJson });
    assert.equal(imported.snapshot.revision, 0);
    const zip = toBytes(await client.call('exportBundle', { format: 'zip' }));
    assert.ok(zip.length > 0);
    const importedZip = await client.call('importBundle', { format: 'zip', data: transferable(zip) }, [transferable(zip)]);
    assert.equal(importedZip.snapshot.revision, 0);
    const ndjson = await client.call('exportBundle', { format: 'ndjson' });
    assert.ok(ndjson['manifest.json'] instanceof Uint8Array);
    assert.equal(sha256(toBytes(await client.call('emitWorkbook'))), golden.workbook.bundle.restoreEmitSha256);

    // Runtime flow.
    const runtimeInfo = await client.call('runtimeCreate', {
      bytes: transferable(quoteBytes),
      manifest,
    });
    assert.equal(runtimeInfo.state, 'ready');
    assert.ok(runtimeInfo.workflows.includes('prompt'));
    assert.equal(runtimeInfo.dateSystem, '1900');
    assert.equal((await client.call('runtimeSetInputs', { inputs: { quantity: 5, price: 4 } })).applied, 2);
    const run = await client.call('runtimeRun');
    assert.equal(run.evaluated, golden.runtime.base.recalc.evaluated);
    assert.deepEqual(await client.call('runtimeOutputs'), golden.runtime.base.outputs);
    const validation = await client.call('runtimeValidate', { options: { mode: 'full' } });
    assert.equal(validation.ok, golden.runtime.base.validation.ok);
    assert.deepEqual(validation.diagnostics.map((d) => d.code), golden.runtime.base.validation.codes);
    const explained = await client.call('runtimeExplainOutput', { output: 'broken' });
    assert.equal(explained.error, golden.runtime.base.explainOutput.error);
    assert.deepEqual(explained.affected_outputs, golden.runtime.base.explainOutput.affectedOutputs);
    assert.equal((await client.call('runtimeSnapshot')).schema, 'teburu.runtime.session-snapshot.v1');

    // Workflow suspend/resume: prompt, form, message, capability.
    let wf = await client.call('runtimeRunWorkflow', { name: 'prompt' });
    assert.equal(wf.state, 'input_required');
    assert.equal(wf.pendingInputs[0].spec.kind.kind, 'prompt');
    assert.ok((await client.call('runtimeMessages')).length >= 1);
    wf = await client.call('runtimeProvideInputs', { responses: { ask: 'Ada' } });
    assert.equal(wf.state, 'completed');
    assert.equal(wf.workflowOutputs.value.value, 'Ada');

    wf = await client.call('runtimeRunWorkflow', { name: 'form' });
    assert.equal(wf.state, 'input_required');
    const forms = await client.call('runtimeForms');
    assert.equal(forms.length, 1);
    assert.equal(forms[0].spec.kind.kind, 'form');
    assert.equal(forms[0].spec.kind.form.fields[0].name, 'name');
    wf = await client.call('runtimeProvideInputs', {
      responses: {
        details: { kind: 'form', fields: { name: { kind: 'text', value: 'Grace' } } },
      },
    });
    assert.equal(wf.state, 'completed');
    assert.equal(wf.workflowOutputs.name.value, 'Grace');

    wf = await client.call('runtimeRunWorkflow', { name: 'message' });
    assert.equal(wf.state, 'input_required');
    assert.equal(wf.messages[0].text, 'Proceed?');
    assert.equal(wf.pendingInputs[0].spec.kind.kind, 'message_button');
    wf = await client.call('runtimeProvideInputs', { responses: { choice: 'yes' } });
    assert.equal(wf.state, 'completed');
    assert.equal(wf.workflowOutputs.choice.value, 'yes');

    wf = await client.call('runtimeRunWorkflow', { name: 'capability' });
    assert.equal(wf.state, 'capability_required');
    assert.equal((await client.call('runtimePending')).capabilities.length, 1);
    wf = await client.call('runtimeProvideCapabilities', {
      results: { cap: { kind: 'environment_lookup', value: 'prod' } },
    });
    assert.equal(wf.state, 'completed');
    assert.equal(wf.workflowOutputs.mode.value, 'prod');

    // Runtime from bundle and reset/decline paths.
    const rtBundle = await client.call('runtimeFromBundle', { format: 'json', data: bundleJson, manifest });
    assert.equal(rtBundle.state, 'ready');
    assert.equal((await client.call('runtimeReset')), true);
    const suspended = await client.call('runtimeRunWorkflow', { name: 'prompt' });
    const declined = await client.call('runtimeDeclineInput', { requestId: suspended.pendingInputs[0].id });
    assert.equal(declined.state, 'failed');
    assert.equal(declined.diagnostics[0].code, 'DECLINED');

    // VBA macros, input suspension, capability/env helper, workbook VBA extraction.
    const vbaBytes = fs.readFileSync(path.join(fixtures, 'macro-vba.bin'));
    const vbaInfo = await client.call(
      'vbaLoad',
      { bytes: transferable(vbaBytes) },
      [transferable(vbaBytes)],
    );
    assert.equal(vbaInfo.summary.name, golden.vba.summary.name);
    assert.deepEqual(
      (await client.call('vbaProcedures')).map((procedure) => `${procedure.module}.${procedure.name}`),
      golden.vba.procedures,
    );
    const vbaSessionInfo = await client.call('vbaCreateSession', {
      options: { host: { environment: { MODE: 'prod' }, vfs: {}, deferInputs: true } },
    });
    assert.equal(vbaSessionInfo.state, 'ready');
    assert.equal((await client.call('vbaRunMacro', { procedure: 'Add', args: [2, 3] })).result.value, 5);
    assert.equal((await client.call('vbaRunMacro', { procedure: 'UseEnv' })).result.value, 'prod');
    const write = await client.call('vbaRunMacro', { procedure: 'WriteFile' });
    assert.equal(write.fileEffects[0].path, 'sandbox/out.txt');
    assert.equal(write.fileEffects[0].bytes, 7);
    let ask = await client.call('vbaRunMacro', { procedure: 'Ask' });
    assert.equal(ask.state, 'input_required');
    assert.equal(ask.pending.kind, 'input');
    const askId = ask.pending.id;
    ask = await client.call('vbaProvideInput', { requestId: askId, value: 'Ada' });
    assert.equal(ask.state, 'completed');
    assert.equal(ask.result.value, 'Hello Ada');
    await client.call('vbaRunMacro', { procedure: 'WriteFile' });
    assert.deepEqual((await client.call('vbaFileEffects')).map((effect) => effect.path), ['sandbox/out.txt']);

    const macroXlsm = fs.readFileSync(path.join(fixtures, 'macro.xlsm'));
    await client.call('load', { bytes: transferable(macroXlsm) });
    const workbookVba = await client.call('workbookVbaProject');
    assert.equal(workbookVba.summary.name, 'Fixtures');
    await client.call('vbaCreateSession', { options: {} });
    assert.equal((await client.call('vbaRunMacro', { procedure: 'Add', args: [4, 6] })).result.value, 10);
    await client.call('vbaDispose');

    // Typed worker error serialization.
    await assertWorkerError(client.call('doesNotExist'), 'teburu.invalid_argument');
    const badLoad = await assertWorkerError(
      client.call('load', { bytes: Uint8Array.from([1, 2, 3]) }),
      'teburu.ooxml',
    );
    assert.equal(badLoad.details.variant, 'not_zip');
    await client.call('disposeAll');
  } finally {
    await client.close();
  }
});

test('worker failed replacements preserve existing state', async () => {
  const client = new WorkerClient();
  try {
    const wasmCopy = fs.readFileSync(wasmPath);
    const wasmBuffer = transferable(wasmCopy);
    await client.call('init', { wasmBytes: wasmBuffer }, [wasmBuffer]);

    await client.call('load', { bytes: transferable(quoteBytes) });
    const snapshotBefore = await client.call('snapshot');
    await assertWorkerError(client.call('load', { bytes: Uint8Array.from([1, 2, 3]) }));
    assert.deepEqual(await client.call('snapshot'), snapshotBefore);
    await assertWorkerError(client.call('importBundle', { format: 'json', data: '{bad' }));
    assert.deepEqual(await client.call('snapshot'), snapshotBefore);
    await assertWorkerError(client.call('importBundle', { format: 'bogus', data: '' }));
    assert.deepEqual(await client.call('snapshot'), snapshotBefore);

    await client.call('runtimeCreate', { bytes: transferable(quoteBytes), manifest });
    assert.equal(await client.call('runtimeState'), 'ready');
    await assertWorkerError(client.call('runtimeCreate', { bytes: Uint8Array.from([1, 2, 3]), manifest }));
    assert.equal(await client.call('runtimeState'), 'ready');
    await assertWorkerError(client.call('runtimeFromBundle', { format: 'json', data: '{bad', manifest }));
    assert.equal(await client.call('runtimeState'), 'ready');

    const vbaBytes = fs.readFileSync(path.join(fixtures, 'macro-vba.bin'));
    await client.call('vbaLoad', { bytes: transferable(vbaBytes) });
    await client.call('vbaCreateSession', { options: {} });
    await assertWorkerError(client.call('vbaLoad', { bytes: Uint8Array.from([1, 2, 3]) }));
    assert.equal((await client.call('vbaSummary')).name, golden.vba.summary.name);
    assert.equal((await client.call('vbaRunMacro', { procedure: 'Add', args: [2, 3] })).result.value, 5);
    await assertWorkerError(client.call('vbaCreateSession', { options: { eventMaxDepth: 'bad' } }));
    assert.equal((await client.call('vbaRunMacro', { procedure: 'Add', args: [2, 3] })).result.value, 5);
    await client.call('disposeAll');
  } finally {
    await client.close();
  }
});

test('worker init guard, pipelined init, prototype safety, and strict byte arrays', async () => {
  const client = new WorkerClient();
  try {
    // Ops before init fail with typed invalid_state, not an untyped crash.
    await assertWorkerError(client.call('snapshot'), 'teburu.invalid_state');
    // Prototype properties must never be dispatched as ops.
    await assertWorkerError(client.call('toString'), 'teburu.invalid_argument');
    await assertWorkerError(client.call('constructor'), 'teburu.invalid_argument');
    await assertWorkerError(client.call('valueOf'), 'teburu.invalid_argument');

    // Pipelined init + concurrent init + load resolve cleanly.
    const wasmCopy = fs.readFileSync(wasmPath);
    const wasmBuffer1 = transferable(wasmCopy);
    const wasmBuffer2 = transferable(wasmCopy);
    const quoteBuffer = transferable(quoteBytes);
    const [init1, init2, loaded] = await Promise.all([
      client.call('init', { wasmBytes: wasmBuffer1 }, [wasmBuffer1]),
      client.call('init', { wasmBytes: wasmBuffer2 }, [wasmBuffer2]),
      client.call('load', { bytes: quoteBuffer }, [quoteBuffer]),
    ]);
    assert.equal(init1.initialized, true);
    assert.equal(init2.initialized, true);
    assert.equal(loaded.snapshot.f0Eligible, true);

    // Invalid byte array values are rejected instead of silently wrapped.
    for (const badBytes of [[256], [-1], [1.5], [Number.NaN], ['x']]) {
      await assertWorkerError(client.call('load', { bytes: badBytes }), 'teburu.invalid_argument');
    }
    await client.call('disposeAll');
  } finally {
    await client.close();
  }
});

test('worker cancellation via limits and worker termination', async () => {
  const client = new WorkerClient();
  try {
    const wasmCopy = fs.readFileSync(wasmPath);
    const wasmBuffer = transferable(wasmCopy);
    await client.call('init', { wasmBytes: wasmBuffer }, [wasmBuffer]);
    const vbaBytes = fs.readFileSync(path.join(fixtures, 'macro-vba.bin'));
    await client.call('vbaLoad', { bytes: transferable(vbaBytes) });
    await client.call('vbaCreateSession', { options: { limits: { maxSteps: 2 } } });
    const limited = await client.call('vbaRunMacro', { procedure: 'Add', args: [1, 2] });
    assert.equal(limited.state, 'failed');
    assert.equal(limited.diagnosticCode, 'vba.runtime.fuel_exhausted');
    await client.call('disposeAll');
  } finally {
    await client.close();
  }
  // Terminate while a worker exists (no SharedArrayBuffer needed).
  const worker = new Worker(workerUrl);
  const terminated = await worker.terminate();
  assert.equal(typeof terminated, 'number');
});
