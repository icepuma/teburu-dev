import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { test } from 'bun:test';
import { fileURLToPath } from 'node:url';

import init, {
  VERSION,
  Workbook,
  WorkbookRuntime,
  VbaProject,
  encodeManifestJson,
  parseManifest,
  schemaInfo,
} from '../index.js';

const here = path.dirname(fileURLToPath(import.meta.url));
const packageDir = path.resolve(here, '..');
const packageVersion = JSON.parse(fs.readFileSync(path.join(packageDir, 'package.json'), 'utf8')).version;
const root = path.resolve(packageDir, '../..');
const fixtures = path.join(root, 'crates/teburu-wasm/tests/fixtures');
const wasmPath = path.join(packageDir, 'pkg/teburu_wasm_bg.wasm');

const wasmBytes = fs.readFileSync(wasmPath);
await init({ module_or_path: wasmBytes });

function sha256(bytesOrText) {
  return crypto.createHash('sha256').update(bytesOrText).digest('hex');
}
function readFixture(name) {
  return fs.readFileSync(path.join(fixtures, name));
}
const golden = JSON.parse(readFixture('golden.json').toString('utf8'));
const quoteBytes = readFixture('quote.xlsx');
const kernelBytes = readFixture('kernels.xlsx');
const manifestJson = readFixture('quote-manifest.json').toString('utf8');
const manifest = JSON.parse(manifestJson);

function assertTeburuError(fn, expectedCode) {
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

function outcomeShape(outcome) {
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

function scalarType(kind) {
  return { kind };
}
function emptyConstraints() {
  return { min: null, max: null, min_length: null, max_length: null, allowed_values: [] };
}
function scalarShape() {
  return { kind: 'scalar' };
}

test('facade metadata and manifest helpers', () => {
  assert.equal(VERSION(), packageVersion);
  const schema = schemaInfo();
  assert.equal(schema.manifestSchema, 'teburu.runtime.manifest.v1');
  assert.equal(schema.bundleSchema, 'teburu.bundle.v1');
  const parsed = parseManifest(manifestJson);
  assert.equal(parsed.schema, 'teburu.runtime.manifest.v1');
  assert.deepEqual(parsed, manifest);
  const encoded = encodeManifestJson(manifest);
  assert.equal(encoded, JSON.stringify(manifest));
  assertTeburuError(() => parseManifest('{"bad": true}'), 'teburu.runtime_wire');
});

test('anonymous import and full calculation profiles preserve results', () => {
  const book = Workbook.importProfiled(quoteBytes);
  try {
    const timings = book.importProfile();
    assert.equal(timings.worksheetsMs.length, 1);
    assert.ok(timings.zipMs >= 0 && timings.totalMs >= timings.zipMs);
    assert.throws(() => book.cellStylesFor(new Uint32Array(1025)));
    book.cellStylesFor(new Uint32Array(1024));
    const { profile, ...summary } = book.recalculateProfiled();
    assert.equal(profile.formulas, 4);
    assert.equal(profile.functions.IF[0], 1);
    assert.ok(profile.exclusiveMs.IF >= 0 && profile.exclusiveMs.IF <= profile.functions.IF[1]);
    assert.equal(profile.passStats.length, profile.passes);
    assert.ok(profile.parseMs >= 0 && profile.graphMs >= 0);
    assert.ok(timings.compactMs >= 0 && timings.directCells >= 0);
    assert.ok(profile.dependencies > 0);
    assert.deepEqual(summary, book.recalculate());
    assert.doesNotMatch(JSON.stringify([profile, timings]), /Sheet1|A3|high|low/);
  } finally {
    book.free();
  }
});

test('Workbook import, info, graph, recalc, edit, emit, and bundle parity', () => {
  const expected = golden.workbook;
  const workbook = Workbook.fromBytes(new Uint8Array(quoteBytes));
  try {
    const info = workbook.info();
    assert.deepEqual(
      {
        f0Eligible: info.f0Eligible,
        formatKind: info.format.kind,
        namespace: info.format.namespace,
        readiness: info.readiness,
        revision: Number(info.revision),
        sheetNames: workbook.sheetNames(),
        hasOpaqueCustomXml: info.capabilities.ooxml.hasCustomXml,
        inputHasVba: info.hasVbaProject,
        diagnosticCount: info.diagnostics.length,
      },
      expected.info,
    );
    assert.equal(workbook.capabilities().hasDefinedNames, true);
    assert.deepEqual(workbook.fidelity().opaqueFeatures, ['custom_xml']);
    assert.deepEqual(workbook.warnings(), []);
    assert.equal(workbook.isF0Eligible(), true);
    assert.equal(Number(workbook.revision()), 0);

    const first = workbook.readCells('Sheet1', 'A1:C3');
    assert.deepEqual(first.map(([address]) => address), ['A1', 'B1', 'C1', 'A2', 'A3']);
    assert.deepEqual(workbook.readCells('Sheet1', 'A1:C3', 'B1'), first.slice(2));
    assert.deepEqual(workbook.readCells('Sheet1', 'A1:C3', 'A3'), []);
    assert.throws(() => workbook.readCells('Sheet1', 'A1:C3', 'D1'));
    assert.throws(() => workbook.readCells('Sheet1', 'invalid'));
    const graph = workbook.graph();
    const a3 = workbook.cellNode('Sheet1', 'A3');
    assert.ok(a3);
    const precedents = workbook.directPrecedents(a3.id);
    assert.deepEqual(
      {
        nodeCount: graph.nodeCount,
        edgeCount: graph.edgeCount,
        cycles: workbook.cycles().length,
        a3DirectPrecedents: precedents,
        hasVbaProject: workbook.snapshot().hasVbaProject,
      },
      expected.graph,
    );
    assert.deepEqual(workbook.impactSet([a3.id]).slice().sort(), workbook.transitiveDependents(a3.id).slice().sort());
    assert.ok(workbook.topologicalOrder().length > 0);
    assert.equal(workbook.nodeById(a3.id).label, a3.label);

    const recalc = workbook.recalculate();
    assert.deepEqual(workbook.readCells('Sheet1', 'A3:A3')[0][1], { kind: 'number', value: 19 });
    assert.equal(recalc.diagnostics.length, 0);
    assert.deepEqual(
      {
        A3: workbook.getValue('Sheet1', 'A3'),
        A4: workbook.getValue('Sheet1', 'A4'),
        B1: workbook.getValue('Sheet1', 'B1'),
        C1: workbook.getValue('Sheet1', 'C1'),
        diagnosticCount: recalc.diagnostics.length,
      },
      expected.recalc,
    );
    assert.equal(workbook.getFormula('Sheet1', 'A3'), '=A1*A2');
    assert.equal(workbook.computedValue('Sheet1', 'C1').value, '#DIV/0!');

    // Edit + recalc + lossless emit + re-import.
    const editOutcome = workbook.setValue('Sheet1', 'A1', 5);
    assert.equal(editOutcome.applied, true);
    assert.equal(Number(workbook.revision()), 1);
    workbook.recalculate();
    const emitted = workbook.emitWorkbook();
    const report = workbook.emissionReport();
    const reimported = Workbook.fromBytes(emitted);
    try {
      reimported.recalculate();
      assert.deepEqual(
        {
          revision: Number(workbook.revision()),
          A3: workbook.getValue('Sheet1', 'A3'),
          A4: workbook.getValue('Sheet1', 'A4'),
          B1: workbook.getValue('Sheet1', 'B1'),
          emitF0: report.f0ByteIdentical,
          emitLen: emitted.length,
          emitSha256: sha256(emitted),
          reimportRevision: Number(reimported.revision()),
        },
        expected.edit,
      );
      assert.deepEqual(reimported.getValue('Sheet1', 'A3'), expected.edit.A3);
      assert.equal(reimported.getValue('Sheet1', 'A4').value, expected.edit.A4.value);
      assert.deepEqual(reimported.getValue('Sheet1', 'B1'), expected.edit.B1);
    } finally {
      reimported.free();
    }

    // Formula/value/clear API.
    const editWorkbook = new Workbook(quoteBytes);
    try {
      assert.equal(editWorkbook.setFormula('Sheet1', 'D1', '=A1+1').applied, true);
      assert.equal(editWorkbook.getFormula('Sheet1', 'D1'), '=A1+1');
      editWorkbook.recalculate();
      assert.equal(editWorkbook.getValue('Sheet1', 'D1').value, 3);
      assert.equal(editWorkbook.clearCell('Sheet1', 'D1').applied, true);
      assert.equal(editWorkbook.cell('Sheet1', 'D1').content, 'empty');
      assertTeburuError(() => editWorkbook.setFormula('Sheet1', 'D1', '   '), 'teburu.invalid_argument');
      assertTeburuError(() => editWorkbook.setValue('Missing', 'A1', 1), 'teburu.not_found');
    } finally {
      editWorkbook.free();
    }
  } finally {
    workbook.free();
  }

  // Bundle export/import (JSON). Fresh unmodified workbook for canonical bundle.
  const fresh = new Workbook(quoteBytes);
  try {
    const bundleJson = fresh.exportBundleJson();
    const restored = Workbook.fromBundleJson(bundleJson);
    try {
      const restoredEmit = restored.emitWorkbook();
      const restoredBundle = restored.exportBundleJson();
      assert.deepEqual(
        {
          jsonLen: bundleJson.length,
          jsonSha256: sha256(bundleJson),
          restoreRevision: Number(restored.revision()),
          restoreEmitF0: restored.emissionReport().f0ByteIdentical,
          restoreEmitSha256: sha256(restoredEmit),
          restoreBundleSha256: sha256(restoredBundle),
          restoredA3Formula: restored.getFormula('Sheet1', 'A3'),
          restoredA3Cached: restored.getValue('Sheet1', 'A3'),
        },
        expected.bundle,
      );
      assert.equal(Buffer.compare(Buffer.from(restoredEmit), quoteBytes), 0);
    } finally {
      restored.free();
    }
    const zipBytes = fresh.exportBundleZip();
    const fromZip = Workbook.fromBundleZip(zipBytes);
    try {
      assert.equal(fromZip.emitWorkbook().length, quoteBytes.length);
    } finally {
      fromZip.free();
    }
    const fromBytes = Workbook.fromBundleBytes(zipBytes, 'zip');
    try {
      assert.equal(fromBytes.isF0Eligible(), true);
    } finally {
      fromBytes.free();
    }
    const ndjson = fresh.exportBundleNdjson();
    assert.ok(ndjson['manifest.json'] instanceof Uint8Array);
    const fromNdjson = Workbook.fromBundleNdjson(ndjson);
    try {
      assert.equal(fromNdjson.sheetNames()[0], 'Sheet1');
      assert.ok(Array.isArray(fromNdjson.cellStyles().formats));
      assert.equal(fromNdjson.formatNumber(0.125, '0.00%'), '12.50%');
      assert.equal(fromNdjson.formatNumber(45000, 'm/d/yy'), '3/15/23');
      assert.equal(sha256(fromNdjson.emitWorkbook()), sha256(quoteBytes));
    } finally {
      fromNdjson.free();
    }
    const graphOnly = fresh.exportGraphOnlyJson();
    assert.ok(graphOnly.includes('teburu.bundle.v1'));
    const graphOnlyError = assertTeburuError(() => Workbook.fromBundleJson(graphOnly), 'teburu.bundle');
    assert.equal(graphOnlyError.details.variant, 'graph_only_read_only');
  } finally {
    fresh.free();
  }
});

test('New math/ETS/text kernel native-WASM parity', () => {
  const expected = golden.kernels;
  assert.deepEqual(expected.diagnosticCodes, []);
  const workbook = Workbook.fromBytes(new Uint8Array(kernelBytes));
  try {
    const recalc = workbook.recalculate();
    assert.equal(recalc.diagnostics.length, 0);
    for (const cell of expected.formulaCells) {
      const actual = workbook.getValue('Sheet1', cell);
      const goldenValue = expected.values[cell];
      assert.equal(actual.kind, goldenValue.kind, `kernel ${cell} kind`);
      if (goldenValue.kind === 'number') {
        const tolerance = Math.max(1e-12, Math.abs(goldenValue.value) * 1e-12);
        assert.ok(
          Math.abs(actual.value - goldenValue.value) <= tolerance,
          `kernel ${cell}: ${actual.value} vs ${goldenValue.value}`,
        );
      } else {
        assert.deepEqual(actual, goldenValue, `kernel ${cell}`);
      }
    }
  } finally {
    workbook.free();
  }
});

test('Workbook typed errors and lifecycle loops', () => {
  const err = assertTeburuError(() => Workbook.fromBytes(new Uint8Array([1, 2, 3])), 'teburu.ooxml');
  assert.equal(err.details.variant, 'not_zip');
  const invalidJson = assertTeburuError(() => Workbook.fromBundleJson('{'), 'teburu.bundle');
  assert.equal(typeof invalidJson.message, 'string');
  assertTeburuError(() => Workbook.fromBytes(quoteBytes, { limits: { maxCells: 0 } }), 'teburu.invalid_argument');
  for (let i = 0; i < 40; i += 1) {
    const wb = new Workbook(quoteBytes);
    wb.recalculate();
    wb.getValue('Sheet1', 'A3');
    wb.free();
  }
  assertTeburuError(
    () => Workbook.fromBytes(quoteBytes, { limits: { maxArchiveBytes: 10 } }),
    'teburu.ooxml',
  );
});

test('WorkbookRuntime inputs/outputs/validate/explain and exports', () => {
  const expected = golden.runtime.base;
  const runtime = WorkbookRuntime.fromBytes(quoteBytes, manifest);
  try {
    assert.equal(runtime.sessionState(), 'ready');
    assert.equal(runtime.dateSystem(), '1900');
    assert.equal(JSON.parse(runtime.manifestJson()).schema, 'teburu.runtime.manifest.v1');
    assert.equal(runtime.manifest().inputs.length, 2);
    assert.deepEqual(runtime.manifestDiagnostics(), []);
    assertTeburuError(() => runtime.readOutputs(), 'teburu.runtime.output_stale');

    const batch = runtime.setInputs({ quantity: 5, price: 4 });
    assert.equal(batch.applied, 2);
    const recalc = runtime.run();
    assert.deepEqual(
      {
        recalc: {
          evaluated: recalc.evaluated,
          changed: recalc.changed,
          errorCells: recalc.errorCells,
          generation: recalc.generation,
        },
        outputs: runtime.readOutputs(),
        validation: {
          ok: runtime.validate({ mode: 'full', policy: 'strict' }).ok,
          outputsAllowed: runtime.validate({ mode: 'full', policy: 'strict' }).outputs_allowed,
          summary: (() => {
            const report = runtime.validate({ mode: 'full', policy: 'strict' });
            return {
              errors: report.summary.errors,
              warnings: report.summary.warnings,
              errorCells: report.summary.error_cells,
              outputErrors: report.summary.output_errors,
            };
          })(),
          codes: runtime.validate({ mode: 'full', policy: 'strict' }).diagnostics.map((d) => d.code),
        },
        explainOutput: (() => {
          const explain = runtime.explainOutput('broken');
          return {
            error: explain.error,
            targetKind: explain.target,
            rootCauseCount: explain.root_causes.length,
            rootCauseFormula: explain.root_causes[0].formula,
            affectedOutputs: explain.affected_outputs,
          };
        })(),
        snapshotSchema: runtime.snapshot().schema,
      },
      expected,
    );
    const explanation = runtime.explainOutput('broken');
    assert.deepEqual(
      {
        error: explanation.error,
        targetKind: explanation.target,
        rootCauseCount: explanation.root_causes.length,
        rootCauseFormula: explanation.root_causes[0].formula,
        affectedOutputs: explanation.affected_outputs,
      },
      expected.explainOutput,
    );
    assert.ok(runtime.errorAnalysis().error_cells.length >= 1);
    assert.equal(runtime.outputMetadata('total').fresh, true);
    assert.equal(runtime.output('total').value, 20);
    assert.ok(Array.isArray(runtime.outputsAffectedByInput('quantity')));
    assert.ok(runtime.inputToOutputDependencies().quantity.includes('total'));
    assert.ok(runtime.graph().nodeCount > 0);
    assert.equal(typeof runtime.snapshotJson(), 'string');
    assert.equal(JSON.parse(runtime.snapshotJson()).schema, 'teburu.runtime.session-snapshot.v1');
    assert.equal(JSON.parse(runtime.summaryJson()).schema, 'teburu.runtime.session-summary.v1');
    assert.equal(JSON.parse(runtime.exportSessionJson()).schema, 'teburu.runtime.session-export.v1');
    assert.equal(runtime.workflowOutputs() && typeof runtime.workflowOutputs(), 'object');

    runtime.reset();
    assertTeburuError(() => runtime.readOutputs(), 'teburu.runtime.output_stale');
    assert.equal(runtime.revertInput('quantity'), false);
    assert.equal(runtime.setCellInput('Sheet1', 'A1', 3).applied, 1);
    runtime.recalculate();
    assert.equal(runtime.output('total').value, 28.5);

    assertTeburuError(() => runtime.setInput('missing', 1), 'teburu.runtime.unknown_input');
    assertTeburuError(() => runtime.setInput('quantity', 'not a number'), 'teburu.runtime.input_conversion');
    assertTeburuError(() => runtime.output('missing'), 'teburu.runtime.unknown_output');
    assertTeburuError(() => runtime.runWorkflow('missing'), 'teburu.runtime.unknown_workflow');
  } finally {
    runtime.free();
  }
});

test('WorkbookRuntime workflow suspend/resume parity and host callbacks', () => {
  const expected = golden.runtime.workflows;
  const runtime = WorkbookRuntime.fromBytes(quoteBytes, manifest);
  try {
    runtime.registerWorkflow('prompt_golden', [], (ctx) => {
      if (ctx.declined.includes('ask_name')) {
        return { kind: 'failed', code: 'DECLINED', message: 'declined' };
      }
      if (!ctx.inputs.ask_name) {
        return {
          kind: 'suspend',
          messages: [{ text: 'start' }],
          inputs: [{
            id: 'ask_name',
            spec: {
              name: 'full_name',
              kind: { kind: 'prompt', title: null, message: 'Enter your name' },
              value_type: scalarType('text'),
              shape: scalarShape(),
              constraints: { ...emptyConstraints(), min_length: 1 },
              default: null,
              required: true,
              description: '',
            },
            origin: null,
          }],
        };
      }
      return {
        kind: 'completed',
        outputs: { greeting: { kind: 'text', value: `Hello, ${ctx.inputs.ask_name.value}` } },
        messages: [{ text: 'done' }],
      };
    });
    const promptSuspended = runtime.runWorkflow('prompt_golden');
    assert.deepEqual(outcomeShape(promptSuspended), expected.prompt.suspended);
    assert.equal(runtime.sessionState(), 'input_required');
    assert.equal(runtime.pendingInputs().length, 1);
    const promptCompleted = runtime.provideInputs({ ask_name: 'Ada' });
    assert.deepEqual(outcomeShape(promptCompleted), expected.prompt.completed);
    assert.equal(runtime.sessionState(), 'completed');
    assert.equal(runtime.messages().length, 2);

    runtime.registerWorkflow('capability_golden', [], (ctx) => {
      if (!ctx.capabilities.env_cap) {
        return {
          kind: 'suspend',
          capabilities: [{
            id: 'env_cap',
            kind: { kind: 'environment_lookup', name: 'MODE' },
            policy: { allowlist: ['MODE'], require_consent: false, max_bytes: null, timeout_ms: null, allow_redirects: false },
            description: '',
            origin: null,
          }],
        };
      }
      return { kind: 'completed', outputs: { mode: { kind: 'text', value: ctx.capabilities.env_cap.value ?? '' } } };
    });
    const capSuspended = runtime.runWorkflow('capability_golden');
    assert.deepEqual(outcomeShape(capSuspended), expected.capability.suspended);
    assert.equal(runtime.sessionState(), 'capability_required');
    assert.equal(runtime.pendingCapabilities()[0].kind.kind, 'environment_lookup');
    const capCompleted = runtime.provideCapabilityResults({ env_cap: { kind: 'environment_lookup', value: 'prod' } });
    assert.deepEqual(outcomeShape(capCompleted), expected.capability.completed);

    runtime.registerWorkflow('form_golden', [], (ctx) => {
      if (!ctx.inputs.details) {
        return {
          kind: 'suspend',
          inputs: [{
            id: 'details',
            spec: {
              name: 'details',
              kind: {
                kind: 'form',
                form: {
                  title: 'Details',
                  description: 'Enter your details',
                  fields: [{
                    name: 'name',
                    label: 'Name',
                    value_type: scalarType('text'),
                    shape: scalarShape(),
                    constraints: emptyConstraints(),
                    required: false,
                    default: null,
                    options: [],
                    multiline: false,
                    description: '',
                  }],
                  submit_label: 'Submit',
                  cancel_label: 'Cancel',
                },
              },
              value_type: scalarType('text'),
              shape: scalarShape(),
              constraints: emptyConstraints(),
              default: null,
              required: true,
              description: '',
            },
            origin: null,
          }],
        };
      }
      const name = ctx.inputs.details.fields.name.value;
      return { kind: 'completed', outputs: { name: { kind: 'text', value: name } } };
    });
    const formSuspended = runtime.runWorkflow('form_golden');
    assert.deepEqual(outcomeShape(formSuspended), expected.form.suspended);
    assert.equal(runtime.pendingForms().length, 1);
    const formCompleted = runtime.provideInputs({
      details: { kind: 'form', fields: { name: { kind: 'text', value: 'Grace' } } },
    });
    assert.deepEqual(outcomeShape(formCompleted), expected.form.completed);

    // Decline/cancel paths.
    const declined = runtime.runWorkflow('prompt_golden');
    assert.equal(declined.state, 'input_required');
    const declinedOutcome = runtime.declineInput(runtime.pendingInputs()[0].id);
    assert.equal(declinedOutcome.state, 'failed');
    assert.equal(declinedOutcome.diagnostics[0].code, 'DECLINED');
    // Cancel path on a fresh suspended workflow.
    const suspendedAgain = runtime.runWorkflow('prompt_golden');
    assert.equal(suspendedAgain.state, 'input_required');
    const cancelled = runtime.cancel();
    assert.equal(cancelled.state, 'ready');
  } finally {
    runtime.free();
  }

  // Synchronous host callbacks resolve requests without suspension.
  const callbackRuntime = WorkbookRuntime.fromBytes(quoteBytes, manifest, {
    hostProvider: {
      onInput: (request) => (request.spec.name === 'answer' ? 'callback' : null),
      onCapability: (request) => (request.kind.kind === 'environment_lookup' ? { kind: 'environment_lookup', value: 'cb' } : null),
    },
  });
  try {
    callbackRuntime.registerWorkflow('sync_golden', [], (ctx) => {
      if (!ctx.inputs.ask || !ctx.capabilities.cap) {
        return {
          kind: 'suspend',
          inputs: [{
            id: 'ask',
            spec: {
              name: 'answer',
              kind: { kind: 'typed_value' },
              value_type: scalarType('text'),
              shape: scalarShape(),
              constraints: emptyConstraints(),
              default: null,
              required: true,
              description: '',
            },
            origin: null,
          }],
          capabilities: [{
            id: 'cap',
            kind: { kind: 'environment_lookup', name: 'MODE' },
            policy: { allowlist: ['MODE'], require_consent: false, max_bytes: null, timeout_ms: null, allow_redirects: false },
            description: '',
            origin: null,
          }],
        };
      }
      return {
        kind: 'completed',
        outputs: { both: { kind: 'text', value: `${ctx.inputs.ask.value}:${ctx.capabilities.cap.value}` } },
      };
    });
    const outcome = callbackRuntime.runWorkflow('sync_golden');
    assert.equal(outcome.state, 'completed');
    assert.equal(outcome.workflowOutputs.both.value, 'callback:cb');
    // Callback throwing surfaces a typed error.
    const failingRuntime = WorkbookRuntime.fromBytes(quoteBytes, manifest, {
      hostProvider: { onInput: () => { throw new Error('boom'); } },
    });
    try {
      failingRuntime.registerWorkflow('fail_cb', [], (ctx) => {
        if (!ctx.inputs.ask) {
          return {
            kind: 'suspend',
            inputs: [{
              id: 'ask',
              spec: {
                name: 'answer',
                kind: { kind: 'typed_value' },
                value_type: scalarType('text'),
                shape: scalarShape(),
                constraints: emptyConstraints(),
                default: null,
                required: true,
                description: '',
              },
              origin: null,
            }],
          };
        }
        return { kind: 'completed' };
      });
      assertTeburuError(() => failingRuntime.runWorkflow('fail_cb'), 'teburu.host_callback_failed');
    } finally {
      failingRuntime.free();
    }
  } finally {
    callbackRuntime.free();
  }
});

test('WorkbookRuntime from bundles, prefills, and manifest validation errors', () => {
  const workbook = new Workbook(quoteBytes);
  let bundleJson;
  try {
    bundleJson = workbook.exportBundleJson();
  } finally {
    workbook.free();
  }
  const fromJson = WorkbookRuntime.fromBundleJson(bundleJson, manifest);
  try {
    assert.equal(fromJson.sessionState(), 'ready');
    assert.equal(fromJson.setInputs({ quantity: 7, price: 2 }).applied, 2);
    fromJson.recalculate();
    assert.equal(fromJson.output('total').value, 14);
  } finally {
    fromJson.free();
  }
  const fromZip = (() => {
    const wb = new Workbook(quoteBytes);
    try {
      return wb.exportBundleZip();
    } finally {
      wb.free();
    }
  })();
  const viaZip = WorkbookRuntime.fromBundleZip(fromZip, manifest);
  try {
    assert.equal(viaZip.outputMetadata('total').fresh, false);
  } finally {
    viaZip.free();
  }
  const prefilled = WorkbookRuntime.fromBundleJson(bundleJson, manifest, {
    prefilledInputs: { quantity: 4, price: 2.5 },
    recalcMode: 'auto',
  });
  try {
    prefilled.setInput('quantity', 4);
    prefilled.setInput('price', 2.5);
    assert.equal(prefilled.recalculate().outputs.total.value, 10);
  } finally {
    prefilled.free();
  }
  const badManifest = structuredClone(manifest);
  badManifest.inputs[0].name = 'quantity';
  badManifest.outputs[0].name = 'quantity';
  const err = assertTeburuError(
    () => WorkbookRuntime.fromBytes(quoteBytes, badManifest),
    'teburu.runtime.invalid_manifest',
  );
  assert.ok(Array.isArray(err.details.diagnostics) || typeof err.details.diagnostics === 'object');
  const graphOnly = (() => {
    const wb = new Workbook(quoteBytes);
    try {
      return wb.exportGraphOnlyJson();
    } finally {
      wb.free();
    }
  })();
  assertTeburuError(() => WorkbookRuntime.fromBundleJson(graphOnly, manifest), 'teburu.bundle');
});

test('VBA project inspection, macros, resumable input/capabilities/forms, and effects', () => {
  const expected = golden.vba;
  const vbaBytes = readFixture('macro-vba.bin');
  const project = VbaProject.parse(vbaBytes);
  try {
    const summary = project.summary();
    assert.deepEqual(
      {
        name: summary.name,
        protected: summary.protected,
        executable: summary.executable,
        modules: summary.modules.map((module) => module.name),
        warningCount: summary.warningCount,
        referenceCount: summary.referenceCount,
      },
      expected.summary,
    );
    assert.deepEqual(project.procedures().map((procedure) => `${procedure.module}.${procedure.name}`), expected.procedures);
    assert.deepEqual(project.macros().map((macro) => `${macro.module}.${macro.name}`), expected.procedures);
    assert.equal(project.udfs().length, 5);
    assert.equal(project.isProtected(), false);
    assert.equal(project.isExecutable(), true);

    const source = project.moduleSource('Module1');
    assert.match(source, /Add = a \+ b/);
    const lines = source.split(/\r?\n/);
    for (const procedure of project.procedures()) {
      assert.ok(lines[procedure.startLine - 1].includes(procedure.name));
    }
    assertTeburuError(() => project.moduleSource('Missing'), 'teburu.not_found');
    assertTeburuError(() => project.withModuleSource('Module1', 'Function Bad('), 'teburu.vba_parse');
    const edited = project.withModuleSource('Module1', source.replace('Add = a + b', 'Add = a * b'));
    try {
      assert.equal(edited.runMacro('Add', [2, 3]).result.value, 6);
      assert.equal(project.moduleSource('Module1'), source);
      assert.deepEqual(edited.procedures(), project.procedures());
    } finally {
      edited.free();
    }

    const addSession = project.createSession();
    try {
      assert.deepEqual(addSession.runMacro('Add', [2, 3]).result, expected.macros.Add);
      assert.equal(addSession.eventsEnabled(), true);
      addSession.setEventsEnabled(false);
      assert.equal(addSession.eventsEnabled(), false);
      assert.equal(addSession.triggerEvent('Workbook_Open').eventReport.event, 'Workbook_Open');
    } finally {
      addSession.free();
    }

    const session = project.createSession({
      host: {
        nowSerial: 45000.5,
        timerSeconds: 3661.25,
        locale: 'en-US',
        rngSeed: 99,
        environment: { MODE: 'prod' },
        vfs: {},
      },
    });
    try {
      assert.deepEqual(session.runMacro('UseEnv').result, expected.macros.UseEnv);
      const writeReport = session.runMacro('WriteFile');
      assert.deepEqual(
        {
          state: writeReport.state,
          steps: writeReport.steps,
          fileEffects: writeReport.fileEffects.map((effect) => ({
            kind: effect.kind,
            path: effect.path,
            bytes: effect.bytes,
          })),
        },
        expected.macros.WriteFile,
      );
      assert.equal(typeof session.stepsUsed(), 'number');
      assert.equal(typeof session.journalLen(), 'number');
      assert.ok(session.report().events.length > 0);
    } finally {
      session.free();
    }

    const httpSession = project.createSession({
      host: {
        http: {
          allowedDomains: ['example.com'],
          routes: [{ method: 'GET', url: 'https://example.com/data', status: 200, body: 'pong' }],
        },
      },
    });
    try {
      const report = httpSession.runMacro('DoHttp');
      const reducedNetwork = report.networkEffects.map((effect) => ({
        method: effect.method,
        url: effect.url,
        status: effect.status,
        responseBytes: effect.responseBytes,
      }));
      assert.deepEqual(
        {
          type: report.result.type,
          value: report.result.value,
          networkEffects: reducedNetwork,
        },
        expected.macros.DoHttp,
      );
      assert.deepEqual(httpSession.networkEffects(), report.networkEffects);
    } finally {
      httpSession.free();
    }

    const askSession = project.createSession({ host: { deferInputs: true } });
    try {
      let report = askSession.runMacro('Ask');
      assert.equal(report.state, 'input_required');
      assert.equal(report.pending.kind, 'input');
      assert.equal(report.pending.request.prompt, expected.macros.Ask.suspendedPrompt);
      assert.equal(askSession.pending().id, report.pending.id);
      report = askSession.provideInput(report.pending.id, 'Ada');
      assert.deepEqual(
        {
          type: report.result.type,
          value: report.result.value,
          steps: report.steps,
          resumes: report.resumes,
        },
        {
          type: expected.macros.Ask.type,
          value: expected.macros.Ask.value,
          steps: expected.macros.Ask.steps,
          resumes: expected.macros.Ask.resumes,
        },
      );
      assertTeburuError(() => askSession.provideInput('stale-id', 'x'), 'vba.session.not_waiting');
    } finally {
      askSession.free();
    }

    // Host callback for InputBox (no suspension).
    const callbackSession = project.createSession({ onInput: () => 'Ada' });
    try {
      assert.equal(callbackSession.runMacro('Ask').result.value, 'Hello Ada');
    } finally {
      callbackSession.free();
    }

    // Host callback for HTTP capability with deny/cancel/timeout paths.
    const capSession = project.createSession({
      host: { deferHttp: true },
    });
    try {
      const suspended = capSession.runMacro('DoHttp');
      assert.equal(suspended.state, 'input_required');
      assert.equal(suspended.pending.kind, 'capability');
      assert.equal(suspended.pending.request.kind, 'http');
      const resumed = capSession.provideCapability(suspended.pending.id, {
        kind: 'http',
        status: 204,
        headers: {},
        body: '',
        finalUrl: null,
      });
      assert.equal(resumed.state, 'completed');
      assert.equal(resumed.result.value, '204:');
    } finally {
      capSession.free();
    }

    // MsgBox message event + button request/resume (typed Variant result).
    const messageSession = project.createSession({ host: { deferMessages: true } });
    try {
      let messageReport = messageSession.runMacro('Ping');
      assert.equal(messageReport.state, 'input_required');
      assert.equal(messageReport.pending.kind, 'message');
      assert.equal(messageReport.pending.request.prompt, 'Continue?');
      assert.ok(messageReport.events.some((event) => event.type === 'message' && event.prompt === 'Continue?'));
      messageReport = messageSession.provideMessage(messageReport.pending.id, 6);
      assert.equal(messageReport.state, 'completed');
      assert.deepEqual(messageReport.result, { type: 'Long', value: 6 });
      assert.ok(messageReport.messages.some((event) => event.type === 'message' && event.response === 6));
      assert.equal(messageSession.runMacro('Add', [1, 2]).result.value, 3);
      const failed = messageSession.runMacro('DoesNotExist');
      assert.equal(failed.state, 'failed');
      assert.equal(failed.error.code, 'vba.runtime.vba_error');
      assert.equal(failed.error.vbaNumber, 35);
    } finally {
      messageSession.free();
    }
  } finally {
    project.free();
  }

  // Typed Variant arguments.
  const typedProject = VbaProject.parse(vbaBytes);
  try {
    const session = typedProject.createSession();
    try {
      assert.equal(session.runMacro('Add', [{ type: 'long', value: 10 }, { type: 'integer', value: 5 }]).result.value, 15);
    } finally {
      session.free();
    }
  } finally {
    typedProject.free();
  }

  // Protected project: explicit password required, no cracking/auto-run.
  const protectedProject = VbaProject.parse(readFixture('protected-vba.bin'));
  try {
    const summary = protectedProject.summary();
    assert.equal(summary.name, 'Protected');
    assert.equal(summary.protected, true);
    assert.equal(summary.executable, false);
    assert.equal(protectedProject.verifyPassword('secret'), true);
    assert.equal(protectedProject.verifyPassword('wrong'), false);
    const moduleName = summary.modules[0].name;
    assertTeburuError(() => protectedProject.moduleSource(moduleName), 'teburu.vba');
    assertTeburuError(() => protectedProject.withModuleSource(moduleName, '', 'wrong'), 'teburu.vba');
    assert.ok(protectedProject.moduleSource(moduleName, 'secret').length > 0);
    const denied = assertTeburuError(
      () => protectedProject.createSession(),
      'teburu.vba',
    );
    assert.equal(denied.details.variant, 'protected_project');
    assertTeburuError(
      () => protectedProject.createSession({ password: 'wrong' }),
      'teburu.vba',
    );
    const session = protectedProject.createSession({ password: 'secret' });
    try {
      assert.equal(session.runMacro('Greet').result.value, 'protected-ok');
    } finally {
      session.free();
    }
  } finally {
    protectedProject.free();
  }

  // Form project + form-macro workbook extraction.
  const formProject = VbaProject.parse(readFixture('form-vba.bin'));
  try {
    const forms = formProject.forms();
    assert.equal(forms.length, 1);
    assert.equal(forms[0].name, 'Form1');
    assert.equal(forms[0].spec.fields[0].name, 'Name');
    const session = formProject.createSession({ host: { deferForms: true } });
    try {
      let report = session.runMacro('AskForm');
      assert.equal(report.state, 'input_required');
      assert.equal(report.pending.kind, 'capability');
      assert.equal(report.pending.request.kind, 'form');
      report = session.provideCapability(report.pending.id, { kind: 'form', values: { Name: 'Ada' } });
      assert.equal(report.state, 'completed');
      assert.equal(report.result.type, expected.macros.AskForm.type);
      assert.equal(report.result.value, expected.macros.AskForm.value);
      assert.deepEqual(
        report.events.map((event) => event.type),
        expected.macros.AskForm.events.map((event) => event.type),
      );
      assert.equal(session.messages().length, 2);
    } finally {
      session.free();
    }
  } finally {
    formProject.free();
  }

  const macroWorkbook = new Workbook(readFixture('macro.xlsm'));
  try {
    const projectFromWorkbook = macroWorkbook.vbaProject();
    assert.ok(projectFromWorkbook);
    assert.equal(projectFromWorkbook.summary().name, 'Fixtures');
    projectFromWorkbook.free();
    const vbaFallback = VbaProject.fromWorkbookBytes(readFixture('macro.xlsm'));
    assert.equal(vbaFallback.summary().executable, true);
    vbaFallback.free();
    assert.equal(macroWorkbook.vbaProject() !== undefined, true);
  } finally {
    macroWorkbook.free();
  }
  const plainWorkbook = new Workbook(quoteBytes);
  try {
    assert.equal(plainWorkbook.vbaProject(), undefined);
  } finally {
    plainWorkbook.free();
  }
  assertTeburuError(() => VbaProject.parse(new Uint8Array([0, 1, 2])), 'teburu.vba');
});

test('VBA limits/fuel/cancel/decline/timeout/resume paths', () => {
  const project = VbaProject.parse(readFixture('macro-vba.bin'));
  try {
    const limited = project.createSession({ limits: { maxSteps: 2 } });
    try {
      const report = limited.runMacro('Add', [1, 2]);
      assert.equal(report.state, 'failed');
      assert.equal(report.error.code, 'vba.runtime.fuel_exhausted');
    } finally {
      limited.free();
    }
    const session = project.createSession({ host: { deferInputs: true } });
    try {
      let report = session.runMacro('Ask');
      assert.equal(report.state, 'input_required');
      report = session.decline();
      assert.equal(report.state, 'failed');
      assert.equal(report.error.code, 'vba.capability.input_unavailable');

      report = session.runMacro('Ask');
      assert.equal(report.state, 'input_required');
      report = session.cancelPending();
      assert.equal(report.state, 'completed');
      assert.equal(report.result.value, 'Hello ');

      report = session.runMacro('Ask');
      report = session.timeout();
      assert.equal(report.state, 'failed');
      assert.equal(report.error.code, 'vba.capability.timeout');

      report = session.runMacro('Ask');
      report = session.resume({ kind: 'input', value: 'Resumed' });
      assert.equal(report.result.value, 'Hello Resumed');
      session.cancel();
      assert.equal(session.state(), 'cancelled');
      session.reset();
    } finally {
      session.free();
    }
  } finally {
    project.free();
  }
});

test('create/free lifecycle loop for runtimes and VBA handles', () => {
  const vbaBytes = readFixture('macro-vba.bin');
  for (let i = 0; i < 25; i += 1) {
    const runtime = WorkbookRuntime.fromBytes(quoteBytes, manifest);
    runtime.setInputs({ quantity: i + 1, price: 2 });
    runtime.run();
    assert.equal(runtime.output('total').value, (i + 1) * 2);
    runtime.free();
    const project = VbaProject.parse(vbaBytes);
    const session = project.createSession();
    assert.equal(session.runMacro('Add', [i, 1]).result.value, i + 1);
    session.free();
    project.free();
  }
});

test('typed runtime options and environment errors', () => {
  const runtime = WorkbookRuntime.fromBytes(quoteBytes, manifest, {
    recalcMode: 'auto',
    environment: { year: 2026, month: 1, day: 2, hour: 3, minute: 4, second: 5, seed: 7, locale: 'de-DE', capabilities: { MODE: 'x' } },
  });
  try {
    runtime.setInputs({ quantity: 2, price: 3 });
    assert.equal(runtime.output('total').value, 6);
  } finally {
    runtime.free();
  }
  assertTeburuError(
    () => WorkbookRuntime.fromBytes(quoteBytes, manifest, { recalcMode: 'bogus' }),
    'teburu.invalid_argument',
  );
  assertTeburuError(
    () => WorkbookRuntime.fromBytes(quoteBytes, manifest, { environment: { year: 2026, month: 13, day: 1 } }),
    'teburu.invalid_argument',
  );
});
