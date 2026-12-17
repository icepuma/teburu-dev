// Exercise the no-default-feature module independently of the full npm facade.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const dir = path.join(import.meta.dir, '../pkg-core');
const core = await import(pathToFileURL(path.join(dir, 'teburu_wasm.js')).href);
core.initSync({ module: fs.readFileSync(path.join(dir, 'teburu_wasm_bg.wasm')) });
const bytes = fs.readFileSync(path.join(import.meta.dir, '../../../crates/teburu-wasm/tests/fixtures/quote.xlsx'));
const book = core.Workbook.fromBytes(bytes);
try {
  assert.deepEqual(Buffer.from(book.emit()), bytes);
  const graph = book.graph();
  assert.ok(graph.nodeCount > 0 && graph.edgeCount > 0);
  assert.equal(graph.nodeCount, graph.nodes.length);
  assert.equal(graph.edgeCount, graph.edges.length);
  assert.deepEqual(book.nodes(), graph.nodes);
  assert.deepEqual(book.edges(), graph.edges);
  for (const node of graph.nodes) assert.deepEqual(book.nodeById(node.id), node);
  const restored = core.Workbook.fromBundleZip(book.exportBundleZip());
  try {
    assert.deepEqual(Buffer.from(restored.emit()), bytes);
    assert.equal(restored.setFormula('Sheet1', 'D1', '=6*7').applied, true);
    restored.recalculate();
    assert.equal(restored.computedValue('Sheet1', 'D1').value, 42);
  } finally {
    restored.free();
  }
} finally {
  book.free();
}
console.log('[teburu-wasm] core import, bundle, emit and calculation OK');
