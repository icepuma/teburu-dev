import assert from 'node:assert/strict';
import { test } from 'bun:test';
import {
  Workbook,
  WorkbookRuntime,
} from '../../index.js';
import {
  golden,
  quoteBytes,
  manifest,
  assertTeburuError,
  outcomeShape,
  scalarType,
  emptyConstraints,
  scalarShape,
} from './setup.ts';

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
