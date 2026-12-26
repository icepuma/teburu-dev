import assert from 'node:assert/strict';
import { test } from 'bun:test';
import {
  VERSION,
  Workbook,
  encodeManifestJson,
  parseManifest,
  schemaInfo,
} from '../../index.js';
import {
  sha256,
  golden,
  quoteBytes,
  kernelBytes,
  manifestJson,
  manifest,
  assertTeburuError,
  packageVersion,
} from './setup.ts';

test('facade metadata and manifest helpers', () => {
  assert.equal(VERSION(), packageVersion);
  const schema = schemaInfo();
  assert.equal(schema.manifestSchema, 'teburu.runtime.manifest.v1');
  assert.equal(schema.bundleSchema, 'teburu.bundle.v2');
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
      // Unchanged edits must preserve cached evaluation and session state.
      assert.deepEqual(
        {
          applied: editWorkbook.setFormula('Sheet1', 'D1', '=A1+1').applied,
          unchanged: editWorkbook.setFormula('Sheet1', 'D1', '=A1+1').unchanged,
          evaluated: editWorkbook.snapshot().evaluated,
        },
        { applied: false, unchanged: true, evaluated: true },
      );
      assert.equal(editWorkbook.clearCell('Sheet1', 'D1').applied, true);
      assert.equal(editWorkbook.cell('Sheet1', 'D1').content, 'empty');
      editWorkbook.recalculate();
      assert.equal(editWorkbook.clearCell('Sheet1', 'D1').applied, false);
      assert.equal(editWorkbook.snapshot().evaluated, true);
      assertTeburuError(() => editWorkbook.setFormula('Sheet1', 'D1', '   '), 'teburu.invalid_argument');
      assertTeburuError(() => editWorkbook.setValue('Missing', 'A1', 1), 'teburu.not_found');
      const sparse: number[] = [];
      sparse.length = 0x7fffffff;
      assertTeburuError(
        () => Workbook.fromBundleNdjson({ 'manifest.json': sparse }),
        'teburu.invalid_argument',
      );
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
    assert.ok(graphOnly.includes('teburu.bundle.v2'));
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

test('host values reject non-finite numbers and excessive nesting', () => {
  const book = Workbook.fromBytes(quoteBytes);
  try {
    book.setValue('Sheet1', 'A1', 5);
    for (const value of [NaN, Infinity, -Infinity, [[1, NaN]]])
      assertTeburuError(() => book.setValue('Sheet1', 'A1', value as never), 'teburu.invalid_argument');
    const cycle: unknown[] = [];
    cycle.push(cycle);
    assertTeburuError(() => book.setValue('Sheet1', 'A1', cycle as never), 'teburu.invalid_argument');
    assert.equal(book.revision(), 1);
    assert.deepEqual(book.getValue('Sheet1', 'A1'), { kind: 'number', value: 5 });
  } finally {
    book.free();
  }
});

test('profiled scalar edits preserve full results and reset after structural changes', () => {
  const book = Workbook.fromBytes(quoteBytes);
  const reference = Workbook.fromBytes(quoteBytes);
  function compare(incremental: boolean) {
    const { profile, ...summary } = book.recalculateProfiled({ incremental: true });
    assert.equal(profile.incremental, incremental);
    assert.deepEqual(summary, reference.recalculate());
    assert.deepEqual(book.readCells('Sheet1', 'A1:F10'), reference.readCells('Sheet1', 'A1:F10'));
    assert.equal(profile.passStats.length, profile.passes);
    assert.doesNotMatch(JSON.stringify(profile), /Sheet1|A3|high|low/);
    return profile;
  }
  try {
    compare(false);
    assert.throws(() => book.setValue('Missing', 'A1', 42));
    for (const n of [5, 6, 2]) {
      for (const b of [book, reference]) b.setValue('Sheet1', 'A1', n);
      assert.equal(book.snapshot().evaluated, false);
      const profile = compare(true);
      assert.ok(profile.evaluatedFormulas > 0 && profile.evaluatedFormulas < profile.formulas);
      assert.equal(profile.prepareMs, 0);
      assert.equal(profile.parseMs, 0);
      assert.equal(profile.graphMs, 0);
      const stages = [profile.invalidationMs, profile.schedulingMs, profile.evaluationMs, profile.mergeMs];
      assert.ok(stages.every(ms => Number.isFinite(ms) && ms >= 0));
      assert.ok(Math.abs(stages.reduce((a, b) => a + b) - profile.totalMs) < 0.001);
    }
    for (const b of [book, reference]) {
      b.setValue('Sheet1', 'A1', 3);
      b.setValue('Sheet1', 'A2', 7);
    }
    compare(true);
    // Repeated incremental recalc with no pending edits reuses the warm session.
    const noop = book.recalculateProfiled({ incremental: true });
    assert.equal(noop.profile.incremental, true);
    assert.equal(noop.profile.dirtyCells, 0);
    assert.equal(noop.profile.evaluatedFormulas, 0);
    for (const b of [book, reference]) b.setFormula('Sheet1', 'D1', '=A3+1');
    compare(false);
    for (const b of [book, reference]) b.setValue('Sheet1', 'D1', 22);
    compare(false);
    for (const b of [book, reference]) b.clearCell('Sheet1', 'D1');
    compare(true);
    for (const b of [book, reference]) b.clearCell('Sheet1', 'A1');
    const cleared = compare(true);
    assert.ok(cleared.evaluatedFormulas > 0 && cleared.evaluatedFormulas < cleared.formulas);
    assert.equal(book.recalculateProfiled({ incremental: true, environment: { year: 2020 } }).profile.incremental, false);
    for (const b of [book, reference]) b.setValue('Sheet1', 'A1', 8);
    compare(false);
    for (const formula of ['=RAND()', '=SEQUENCE(A1,1)']) {
      for (const b of [book, reference]) b.setFormula('Sheet1', 'D1', formula);
      compare(false);
      for (const n of [3, 4, 2]) {
        for (const b of [book, reference]) b.setValue('Sheet1', 'A1', n);
        compare(true);
      }
    }
    // A blocked spill needs a full calculation, also for the edit that releases it.
    for (const b of [book, reference]) b.setValue('Sheet1', 'D2', 1);
    compare(false);
    for (const b of [book, reference]) b.clearCell('Sheet1', 'D2');
    compare(false);
    for (const b of [book, reference]) b.setValue('Sheet1', 'A1', 3);
    compare(true);
    for (const b of [book, reference]) b.setFormula('Sheet1', 'D1', '=RANDARRAY(2,1)');
    compare(false);
    for (const b of [book, reference]) b.setValue('Sheet1', 'A1', 4);
    compare(false);
  } finally {
    reference.free();
    book.free();
  }
});
