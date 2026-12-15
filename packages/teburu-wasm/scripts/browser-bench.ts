#!/usr/bin/env bun
// Real-browser/WASM performance benchmark harness (M1-23 / M11-19).
//
// Measures cold WASM init, import, graph build, recalc, runtime input loop,
// input-request resume, VBA prompt/form resume, bundle export/import, F0 emit,
// and Worker round-trips in Chromium via Playwright. Reports median/p95/min/max
// latency (ms) and JS heap proxies where the browser exposes them.
//
// Usage:
//   bun run bench:browser -- --output docs/benchmarks/browser-baseline.json
//   bun run bench:browser -- --check   # compare against checked-in baseline
//   bun run bench:browser -- --record-baseline
// Requires a built package (`bun run build`) and Chrome/Chromium (skips
// cleanly with a message if no browser can launch).
import assert from 'node:assert/strict';
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright';

const here = path.dirname(fileURLToPath(import.meta.url));
const packageDir = path.resolve(here, '..');
const root = path.resolve(packageDir, '../..');
const baselinePath = path.join(root, 'docs/benchmarks/browser-baseline.json');
const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.wasm': 'application/wasm',
  '.xlsx': 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
  '.xlsm': 'application/vnd.ms-excel.sheet.macroEnabled.12',
  '.bin': 'application/octet-stream',
};

function startServer(): Promise<{ server: http.Server; baseUrl: string }> {
  const server = http.createServer((request, response) => {
    try {
      const url = new URL(request.url, 'http://localhost');
      const relative = decodeURIComponent(url.pathname).replace(/^\/+/, '');
      const filePath = path.resolve(root, relative || 'examples/wasm-worker/index.html');
      if (!filePath.startsWith(root)) {
        response.writeHead(403).end('forbidden');
        return;
      }
      const stat = fs.statSync(filePath);
      if (stat.isDirectory()) {
        const data = fs.readFileSync(path.join(filePath, 'index.html'));
        response.writeHead(200, { 'content-type': MIME['.html'] }).end(data);
        return;
      }
      const data = fs.readFileSync(filePath);
      response
        .writeHead(200, {
          'content-type': MIME[path.extname(filePath)] ?? 'application/octet-stream',
          'cache-control': 'no-store',
        })
        .end(data);
    } catch (error) {
      response.writeHead(404).end(String(error));
    }
  });
  return new Promise((resolve) => {
    server.listen(0, '127.0.0.1', () => {
      const address = server.address();
      const port = typeof address === 'object' && address ? address.port : 0;
      resolve({ server, baseUrl: `http://127.0.0.1:${port}` });
    });
  });
}

async function launchBrowser(): Promise<any> {
  const executablePath = process.env.PLAYWRIGHT_EXECUTABLE;
  const channel = process.env.PLAYWRIGHT_CHANNEL || 'chrome';
  const attempts = [
    executablePath ? { executablePath, headless: true } : null,
    executablePath ? null : { channel, headless: true },
    executablePath ? null : { headless: true },
  ].filter(Boolean);
  let lastError = null;
  for (const options of attempts) {
    try {
      return await chromium.launch(options);
    } catch (error) {
      lastError = error;
    }
  }
  return { launchError: lastError ?? new Error('no browser launch attempt succeeded') };
}

function parseArgs(argv: string[]) {
  const args: { output: string | null; check: boolean; record: boolean; iterations: number } = { output: null, check: false, record: false, iterations: 7 };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === '--output') args.output = argv[++index] ?? null;
    else if (arg === '--check') args.check = true;
    else if (arg === '--record-baseline') args.record = true;
    else if (arg === '--iterations') args.iterations = Number.parseInt(argv[++index], 10);
    else if (arg === '--help' || arg === '-h') {
      console.log('usage: bun scripts/browser-bench.ts [--output <json>] [--check] [--record-baseline] [--iterations N]');
      process.exit(0);
    } else throw new Error(`unknown browser-bench option: ${arg}`);
  }
  return args;
}

function summarize(samples: number[]) {
  const sorted = [...samples].sort((a, b) => a - b);
  const pick = (q: number) => sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))];
  const mean = sorted.reduce((sum, value) => sum + value, 0) / sorted.length;
  return {
    iterations: sorted.length,
    min_ms: Number(sorted[0].toFixed(4)),
    median_ms: Number(pick(0.5).toFixed(4)),
    p95_ms: Number(pick(0.95).toFixed(4)),
    max_ms: Number(sorted[sorted.length - 1].toFixed(4)),
    mean_ms: Number(mean.toFixed(4)),
  };
}

const args = parseArgs(process.argv.slice(2));
const { server, baseUrl } = await startServer();
let browser = null;
try {
  browser = await launchBrowser();
  if (browser.launchError) {
    console.log(`browser-bench: skipped (Playwright browser unavailable: ${browser.launchError.message.split('\n')[0]})`);
    process.exit(0);
  }
  const context = await browser.newContext();
  const page = await context.newPage();
  const pageErrors: string[] = [];
  page.on('pageerror', (error) => pageErrors.push(error.message));
  await page.goto(`${baseUrl}/examples/wasm-worker/`);

  const result = await page.evaluate(async ({ iterations }) => {
    const fixturesBase = '/crates/teburu-wasm/tests/fixtures';
    async function loadFixture(name) {
      return new Uint8Array(await (await fetch(`${fixturesBase}/${name}`)).arrayBuffer());
    }
    function summarizeLocal(samples) {
      const sorted = [...samples].sort((a, b) => a - b);
      const pick = (q: number) => sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))];
      const mean = sorted.reduce((sum, value) => sum + value, 0) / sorted.length;
      return {
        iterations: sorted.length,
        min_ms: Number(sorted[0].toFixed(4)),
        median_ms: Number(pick(0.5).toFixed(4)),
        p95_ms: Number(pick(0.95).toFixed(4)),
        max_ms: Number(sorted[sorted.length - 1].toFixed(4)),
        mean_ms: Number(mean.toFixed(4)),
      };
    }
    async function bench(name, fn, count = iterations) {
      // Warm up once, then measure.
      await fn();
      const samples = [];
      for (let index = 0; index < count; index += 1) {
        const start = performance.now();
        await fn();
        samples.push(performance.now() - start);
      }
      return [name, summarizeLocal(samples)];
    }
    function heapBytes() {
      const memory = (performance as any).memory;
      return typeof performance !== 'undefined' && memory
        ? memory.usedJSHeapSize
        : null;
    }

    const heapStart = heapBytes();
    const t0 = performance.now();
    const wasmPath = '/packages/teburu-wasm/index.js';
    const wasm: any = await import(wasmPath);
    await wasm.default();
    const initMs = performance.now() - t0;

    const quote = await loadFixture('quote.xlsx');
    const manifest: any = await (await fetch(`${fixturesBase}/quote-manifest.json`)).json();
    const macroVba = await loadFixture('macro-vba.bin');
    const formVba = await loadFixture('form-vba.bin');

    const results: Record<string, any> = {};
    results.coldInit = { iterations: 1, min_ms: Number(initMs.toFixed(4)), median_ms: Number(initMs.toFixed(4)), p95_ms: Number(initMs.toFixed(4)), max_ms: Number(initMs.toFixed(4)), mean_ms: Number(initMs.toFixed(4)) };

    const wb = wasm.Workbook.fromBytes(quote);
    try {
      for (const [name, value] of [
        await bench('importQuote', () => {
          const temp = wasm.Workbook.fromBytes(quote);
          temp.free();
        }),
        await bench('graphQuote', () => {
          const graph = wb.graph();
          if (graph.nodeCount === 0) throw new Error('empty graph');
        }),
        await bench('recalcQuote', () => {
          wb.recalculate();
        }),
        await bench('emitF0', () => {
          const bytes = wb.emitWorkbook();
          if (bytes.length !== quote.length) throw new Error('F0 length mismatch');
        }),
      ]) {
        results[name] = value;
      }
      let bundleJson = '';
      const [bundleExportName, bundleExportValue] = await bench('bundleExportJson', () => {
        bundleJson = wb.exportBundleJson();
      });
      results[bundleExportName] = bundleExportValue;
      const [bundleImportName, bundleImportValue] = await bench('bundleImportJson', () => {
        const restored = wasm.Workbook.fromBundleJson(bundleJson);
        restored.free();
      });
      results[bundleImportName] = bundleImportValue;
    } finally {
      wb.free();
    }

    const runtime = wasm.WorkbookRuntime.fromBytes(quote, manifest);
    try {
      const [inputLoopName, inputLoopValue] = await bench('runtimeInputLoop', () => {
        runtime.setInputs({ quantity: 5, price: 4 });
        runtime.run();
        const outputs = runtime.readOutputs();
        if (outputs.total.value !== 20) throw new Error('unexpected runtime total');
      });
      results[inputLoopName] = inputLoopValue;
      results.runtimeValidate = (
        await bench('runtimeValidate', () => {
          runtime.validate({ mode: 'full', policy: 'lenient' });
        })
      )[1];
      runtime.registerWorkflow('bench_prompt', [], (ctx) => {
        if (!ctx.inputs.ask) {
          return {
            kind: 'suspend',
            messages: [{ text: 'bench prompt' }],
            inputs: [{
              id: 'ask',
              spec: {
                name: 'answer',
                kind: { kind: 'prompt', title: null, message: 'Name?' },
                value_type: { kind: 'text' },
                shape: { kind: 'scalar' },
                constraints: { min: null, max: null, min_length: null, max_length: null, allowed_values: [] },
                default: null,
                required: true,
                description: '',
              },
              origin: null,
            }],
          };
        }
        return { kind: 'completed', outputs: { greeting: { kind: 'text', value: `Hi ${ctx.inputs.ask.value}` } } };
      });
      results.runtimeInputResume = (
        await bench('runtimeInputResume', () => {
          const suspended = runtime.runWorkflow('bench_prompt');
          if (suspended.state !== 'input_required') throw new Error('expected input_required');
          const completed = runtime.provideInputs({ ask: 'Ada' });
          if (completed.state !== 'completed') throw new Error('expected completed');
        })
      )[1];
    } finally {
      runtime.free();
    }

    const project = wasm.VbaProject.parse(macroVba);
    try {
      results.vbaPromptResume = (
        await bench('vbaPromptResume', () => {
          const session = project.createSession({ host: { environment: { MODE: 'bench' }, vfs: {}, deferInputs: true } });
          try {
            let report = session.runMacro('Ask');
            if (report.state !== 'input_required') throw new Error('expected VBA input_required');
            report = session.provideInput(report.pending.id, 'Ada');
            if (report.result?.value !== 'Hello Ada') throw new Error('unexpected VBA prompt result');
          } finally {
            session.free();
          }
        })
      )[1];
      results.vbaWriteFile = (
        await bench('vbaWriteFile', () => {
          const session = project.createSession({ host: { environment: { MODE: 'bench' }, vfs: {} } });
          try {
            const report = session.runMacro('WriteFile');
            if (report.fileEffects.length !== 1) throw new Error('expected one VFS effect');
          } finally {
            session.free();
          }
        })
      )[1];
    } finally {
      project.free();
    }

    const formProject = wasm.VbaProject.parse(formVba);
    try {
      results.vbaFormResume = (
        await bench('vbaFormResume', () => {
          const session = formProject.createSession({ host: { deferForms: true } });
          try {
            let report = session.runMacro('AskForm');
            if (report.state !== 'input_required') throw new Error('expected form request');
            report = session.provideCapability(report.pending.id, { kind: 'form', values: { Name: 'Ada' } });
            if (report.state !== 'completed') throw new Error('expected form completion');
          } finally {
            session.free();
          }
        })
      )[1];
    } finally {
      formProject.free();
    }

    // Worker path: cold init + load/graph/recalc/emit/bundle/runtime round-trips.
    const worker = new Worker('/packages/teburu-wasm/worker.js', { type: 'module' });
    let nextId = 1;
    const pending = new Map<number, { resolve: (value: any) => void; reject: (error: any) => void }>();
    worker.onmessage = (event) => {
      const message = event.data;
      const entry = pending.get(message.id);
      if (!entry) return;
      pending.delete(message.id);
      if (message.ok) entry.resolve(message.result);
      else entry.reject(Object.assign(new Error(message.error?.message ?? 'worker error'), message.error));
    };
    worker.onerror = (event) => {
      for (const entry of pending.values()) entry.reject(new Error(event.message || 'worker error'));
      pending.clear();
    };
    const call = (op: string, payload: Record<string, any> = {}, transfer: Transferable[] = []): Promise<any> => new Promise((resolve, reject) => {
      const id = nextId++;
      pending.set(id, { resolve, reject });
      worker.postMessage({ ...payload, id, op }, transfer);
    });
    try {
      const workerInitStart = performance.now();
      await call('init');
      const workerInitMs = performance.now() - workerInitStart;
      results.workerInit = { iterations: 1, min_ms: Number(workerInitMs.toFixed(4)), median_ms: Number(workerInitMs.toFixed(4)), p95_ms: Number(workerInitMs.toFixed(4)), max_ms: Number(workerInitMs.toFixed(4)), mean_ms: Number(workerInitMs.toFixed(4)) };
      const quoteCopy = quote.slice();
      await call('load', { bytes: quoteCopy.buffer.slice(0) }, []);
      results.workerLoad = (
        await bench('workerLoad', async () => {
          const copy = quote.slice();
          await call('load', { bytes: copy.buffer }, [copy.buffer]);
        }, Math.max(3, Math.floor(iterations / 2)))
      )[1];
      results.workerGraph = (
        await bench('workerGraph', () => call('graph'), Math.max(3, Math.floor(iterations / 2)))
      )[1];
      results.workerRecalc = (
        await bench('workerRecalc', () => call('recalculate'), Math.max(3, Math.floor(iterations / 2)))
      )[1];
      results.workerEmitF0 = (
        await bench('workerEmitF0', () => call('emitWorkbook'), Math.max(3, Math.floor(iterations / 2)))
      )[1];
      results.workerBundleRoundtrip = (
        await bench('workerBundleRoundtrip', async () => {
          const json = await call('exportBundle', { format: 'json' });
          const bytes = new TextEncoder().encode(json);
          await call('importBundle', { format: 'json', data: bytes }, [bytes.buffer]);
        }, Math.max(3, Math.floor(iterations / 2)))
      )[1];
      results.workerRuntimeRun = (
        await bench('workerRuntimeRun', async () => {
          const copy = quote.slice();
          await call('runtimeCreate', { bytes: copy.buffer, manifest }, [copy.buffer]);
          await call('runtimeSetInputs', { inputs: { quantity: 5, price: 4 } });
          await call('runtimeRun');
          const outputs = await call('runtimeOutputs');
          if (outputs.total.value !== 20) throw new Error('unexpected worker runtime total');
        }, Math.max(3, Math.floor(iterations / 2)))
      )[1];
    } finally {
      worker.terminate();
    }

    const heapEnd = heapBytes();
    return {
      results,
      memory: {
        js_heap_start_bytes: heapStart,
        js_heap_end_bytes: heapEnd,
        js_heap_delta_bytes: heapStart !== null && heapEnd !== null ? heapEnd - heapStart : null,
      },
      userAgent: navigator.userAgent,
      hardwareConcurrency: navigator.hardwareConcurrency ?? null,
    };
  }, { iterations: args.iterations });

  assert.deepEqual(pageErrors, []);

  const document: Record<string, any> = {
    schema: 'teburu.browser-bench.v1',
    generated_at: new Date().toISOString(),
    environment: {
      browser: result.userAgent,
      hardware_concurrency: result.hardwareConcurrency,
      iterations: args.iterations,
    },
    results: result.results,
    memory: result.memory,
  };

  console.log('| Benchmark | Median (ms) | p95 (ms) | Min (ms) | Max (ms) |');
  console.log('|---|---:|---:|---:|---:|');
  for (const [name, stats] of Object.entries(document.results) as Array<[string, any]>) {
    console.log(`| \`${name}\` | ${stats.median_ms} | ${stats.p95_ms} | ${stats.min_ms} | ${stats.max_ms} |`);
  }

  if (args.record) {
    if (fs.existsSync(baselinePath)) {
      const existing = JSON.parse(fs.readFileSync(baselinePath, 'utf8'));
      if (existing.budgets) document.budgets = existing.budgets;
    }
    fs.mkdirSync(path.dirname(baselinePath), { recursive: true });
    fs.writeFileSync(baselinePath, JSON.stringify(document, null, 2) + '\n');
    console.log(`browser-bench: recorded baseline to ${path.relative(root, baselinePath)}`);
  }
  if (args.output) {
    const outputPath = path.resolve(process.cwd(), args.output);
    fs.mkdirSync(path.dirname(outputPath), { recursive: true });
    fs.writeFileSync(outputPath, JSON.stringify(document, null, 2) + '\n');
    console.log(`browser-bench: wrote ${outputPath}`);
  }
  if (args.check) {
    if (!fs.existsSync(baselinePath)) {
      console.error(`browser-bench: --check requires baseline ${baselinePath}`);
      process.exit(1);
    }
    const baseline = JSON.parse(fs.readFileSync(baselinePath, 'utf8'));
    const failures: string[] = [];
    for (const [name, stats] of Object.entries(document.results) as Array<[string, any]>) {
      const base: any = baseline.results?.[name];
      if (!base) continue;
      // Noise-aware gate: fail only on large regressions (5x + 25ms) or sanity loss.
      const limit = Math.max(base.median_ms * 5 + 25, base.median_ms + 10);
      if (stats.median_ms > limit) {
        failures.push(`${name}: median ${stats.median_ms} ms > limit ${limit.toFixed(3)} ms (baseline ${base.median_ms} ms)`);
      }
    }
    for (const [name, budget] of Object.entries(baseline.budgets ?? {}) as Array<[string, any]>) {
      const stats = document.results[name];
      if (!stats) {
        failures.push(`budgeted metric ${name} was not measured`);
        continue;
      }
      for (const field of ['median_ms', 'p95_ms', 'max_ms']) {
        const limit = budget[field];
        if (typeof limit !== 'number') continue;
        if (stats[field] > limit) {
          failures.push(`${name}: ${field} ${stats[field]} ms > budget ${limit} ms`);
        }
      }
    }
    if (failures.length > 0) {
      for (const failure of failures) console.error(`browser-bench regression: ${failure}`);
      process.exit(1);
    }
    console.log('browser-bench: check OK (noise-aware thresholds and budgets vs browser-baseline.json)');
  }
} finally {
  if (browser && !browser.launchError) await browser.close();
  server.closeAllConnections?.();
  server.close();
}
