#!/usr/bin/env node
// Real-browser Playwright smoke/e2e for the packed package, worker demo, Vite
// bundle, synthetic fixtures, and selected wild-corpus fixtures.
//
// Run after `npm run build` (and optionally `npm run test:bundler`):
//   npm run test:e2e
// Uses system Chrome via Playwright `channel: 'chrome'` by default (override
// with PLAYWRIGHT_CHANNEL or PLAYWRIGHT_EXECUTABLE). If no browser is
// available the test is skipped with an explicit message rather than failing
// unrelated local environments.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright';

const here = path.dirname(fileURLToPath(import.meta.url));
const packageDir = path.resolve(here, '..');
const root = path.resolve(packageDir, '../..');
const fixtures = path.join(root, 'crates/teburu-wasm/tests/fixtures');

const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.wasm': 'application/wasm',
  '.css': 'text/css; charset=utf-8',
  '.xlsx': 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
  '.xlsm': 'application/vnd.ms-excel.sheet.macroEnabled.12',
  '.bin': 'application/octet-stream',
  '.tgz': 'application/gzip',
};

function startServer() {
  const server = http.createServer((request, response) => {
    try {
      const url = new URL(request.url, 'http://localhost');
      const relative = decodeURIComponent(url.pathname).replace(/^\/+/, '');
      const filePath = path.resolve(root, relative || 'index.html');
      if (!filePath.startsWith(root)) {
        response.writeHead(403).end('forbidden');
        return;
      }
      const stat = fs.statSync(filePath);
      if (stat.isDirectory()) {
        const indexPath = path.join(filePath, 'index.html');
        const data = fs.readFileSync(indexPath);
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
      resolve({ server, baseUrl: `http://127.0.0.1:${address.port}` });
    });
  });
}

async function launchBrowser() {
  const executablePath = process.env.PLAYWRIGHT_EXECUTABLE;
  const channel = process.env.PLAYWRIGHT_CHANNEL || 'chrome';
  try {
    return await chromium.launch({ channel: executablePath ? undefined : channel, executablePath, headless: true });
  } catch (error) {
    return { launchError: error };
  }
}

test('browser e2e: main thread API, worker demo, Vite bundle, wild fixtures', async (t) => {
  const { server, baseUrl } = await startServer();
  let browser = null;
  try {
    browser = await launchBrowser();
    if (browser.launchError) {
      t.skip(`Playwright browser unavailable (${browser.launchError.message.split('\n')[0]})`);
      return;
    }
    const context = await browser.newContext();
    const page = await context.newPage();
    const pageErrors = [];
    page.on('pageerror', (error) => pageErrors.push(error.message));

    // 1. Main-thread browser API against synthetic fixtures + goldens.
    await page.goto(`${baseUrl}/examples/wasm-worker/`);
    const mainResult = await page.evaluate(async () => {
      const wasm = await import('/packages/teburu-wasm/index.js');
      await wasm.default();
      const quote = new Uint8Array(await (await fetch('/crates/teburu-wasm/tests/fixtures/quote.xlsx')).arrayBuffer());
      const manifest = await (await fetch('/crates/teburu-wasm/tests/fixtures/quote-manifest.json')).json();
      const golden = await (await fetch('/crates/teburu-wasm/tests/fixtures/golden.json')).json();
      const workbook = wasm.Workbook.fromBytes(quote);
      const info = workbook.info();
      workbook.recalculate();
      const a3 = workbook.getValue('Sheet1', 'A3');
      const graph = workbook.graph();
      const emittedF0 = workbook.emitWorkbook();
      const f0Exact = emittedF0.length === quote.length && emittedF0.every((byte, index) => byte === quote[index]);
      workbook.setValue('Sheet1', 'A1', 5);
      workbook.recalculate();
      const editedA3 = workbook.getValue('Sheet1', 'A3');
      const editedEmit = workbook.emitWorkbook();
      const bundle = workbook.exportBundleJson();
      const restored = wasm.Workbook.fromBundleJson(bundle);
      const restoredA3 = (() => {
        restored.recalculate();
        return restored.getValue('Sheet1', 'A3');
      })();
      const runtime = wasm.WorkbookRuntime.fromBytes(quote, manifest);
      runtime.setInputs({ quantity: 5, price: 4 });
      runtime.run();
      const outputs = runtime.readOutputs();
      const report = runtime.validate({ mode: 'full', policy: 'lenient' });
      runtime.registerWorkflow('browser_prompt', [], (ctx) => {
        if (!ctx.inputs.ask) {
          return {
            kind: 'suspend',
            messages: [{ text: 'browser prompt' }],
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
      const suspended = runtime.runWorkflow('browser_prompt');
      const completed = runtime.provideInputs({ ask: 'Ada' });

      // VBA macro + resumable input + VFS effect in browser.
      const vbaBytes = new Uint8Array(await (await fetch('/crates/teburu-wasm/tests/fixtures/macro-vba.bin')).arrayBuffer());
      const project = wasm.VbaProject.parse(vbaBytes);
      const session = project.createSession({ host: { environment: { MODE: 'browser' }, vfs: {}, deferInputs: true } });
      const add = session.runMacro('Add', [2, 3]);
      const env = session.runMacro('UseEnv');
      const write = session.runMacro('WriteFile');
      let ask = session.runMacro('Ask');
      const promptText = ask.pending?.request?.prompt;
      ask = session.provideInput(ask.pending.id, 'Ada');

      // Selected wild-corpus fixtures: parse/graph/recalc/F0 emit safely.
      const wildPaths = [
        '/fixtures/wild/demo-set-1/ironcalc/calc_arithmetic.xlsx',
        '/fixtures/wild/demo-set-1/opencalc/minimal.xlsx',
        '/fixtures/wild/demo-set-1/opencalc/openpyxl-formulas.xlsx',
      ];
      const wild = [];
      for (const wildPath of wildPaths) {
        const response = await fetch(wildPath);
        const bytes = new Uint8Array(await response.arrayBuffer());
        const wildBook = wasm.Workbook.fromBytes(bytes);
        const snapshot = wildBook.snapshot();
        const wildGraph = wildBook.graph();
        wildBook.recalculate();
        const wildEmit = wildBook.emitWorkbook();
        const f0 = wildEmit.length === bytes.length && wildEmit.every((byte, index) => byte === bytes[index]);
        wild.push({ path: wildPath, sheets: snapshot.sheetCount, graphNodes: wildGraph.nodeCount, f0 });
        wildBook.free();
      }

      // Typed error object in browser.
      let errorShape = null;
      try {
        wasm.Workbook.fromBytes(new Uint8Array([1, 2, 3]));
      } catch (error) {
        errorShape = { name: error.name, code: error.code, hasMessage: typeof error.message === 'string', hasDetails: typeof error.details === 'object' };
      }

      // Lifecycle loop.
      for (let i = 0; i < 10; i += 1) {
        const wb = new wasm.Workbook(quote);
        wb.recalculate();
        wb.free();
      }

      const summary = {
        version: wasm.VERSION(),
        goldenF0: golden.workbook.info.f0Eligible,
        f0Eligible: info.f0Eligible,
        a3,
        graphNodes: graph.nodeCount,
        f0Exact,
        editedA3,
        editedSha: Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256', editedEmit))).map((b) => b.toString(16).padStart(2, '0')).join(''),
        restoredA3,
        outputs,
        validationOk: report.ok,
        validationCodes: report.diagnostics.map((d) => d.code),
        suspendedState: suspended.state,
        suspendedMessages: suspended.messages.map((m) => m.text),
        completedState: completed.state,
        completedOutput: completed.workflowOutputs.greeting,
        add: add.result,
        env: env.result,
        writeEffects: write.fileEffects.map((e) => ({ path: e.path, bytes: e.bytes })),
        promptText,
        ask: ask.result,
        wild,
        errorShape,
      };
      for (const handle of [workbook, restored, runtime, project, session]) handle.free();
      return { summary, golden };
    });

    const { summary, golden } = mainResult;
    assert.equal(summary.version, '0.1.0');
    assert.equal(summary.f0Eligible, golden.workbook.info.f0Eligible);
    assert.deepEqual(summary.a3, golden.workbook.recalc.A3);
    assert.equal(summary.graphNodes, golden.workbook.graph.nodeCount);
    assert.equal(summary.f0Exact, true);
    assert.deepEqual(summary.editedA3, golden.workbook.edit.A3);
    assert.equal(summary.editedSha, golden.workbook.edit.emitSha256);
    assert.deepEqual(summary.restoredA3, golden.workbook.edit.A3);
    assert.deepEqual(summary.outputs, golden.runtime.base.outputs);
    assert.equal(summary.validationOk, golden.runtime.base.validation.ok);
    assert.equal(summary.suspendedState, 'input_required');
    assert.deepEqual(summary.suspendedMessages, ['browser prompt']);
    assert.equal(summary.completedState, 'completed');
    assert.equal(summary.completedOutput.value, 'Hi Ada');
    assert.deepEqual(summary.add, golden.vba.macros.Add);
    assert.deepEqual(summary.env, { type: 'String', value: 'browser' });
    assert.deepEqual(summary.writeEffects, [{ path: 'sandbox/out.txt', bytes: 7 }]);
    assert.equal(summary.promptText, 'Name?');
    assert.deepEqual(summary.ask, golden.vba.macros.Ask.type ? { type: golden.vba.macros.Ask.type, value: golden.vba.macros.Ask.value } : null);
    assert.ok(summary.wild.every((entry) => entry.sheets >= 1 && entry.graphNodes > 0 && entry.f0 === true));
    assert.deepEqual(summary.errorShape, { name: 'TeburuError', code: 'teburu.ooxml', hasMessage: true, hasDetails: true });

    // 2. Worker demo: load synthetic fixture, run UI-driven runtime/prompt/form/VBA.
    await page.waitForFunction(() => document.getElementById('log').textContent.includes('[init]'));
    await page.setInputFiles('#file', path.join(fixtures, 'quote.xlsx'));
    await page.waitForFunction(() => document.getElementById('log').textContent.includes('quote.xlsx'));
    await page.click('#load');
    await page.waitForFunction(() => document.getElementById('log').textContent.includes('"f0Eligible": true') || document.getElementById('log').textContent.includes('f0Eligible'));
    await page.click('#recalc');
    await page.waitForFunction(() => document.getElementById('log').textContent.includes('evaluatedCells'));
    await page.click('#runtime');
    await page.waitForFunction(() => document.getElementById('log').textContent.includes('"state": "ready"') || document.getElementById('log').textContent.includes('state'));
    await page.click('#run');
    await page.waitForFunction(() => document.getElementById('log').textContent.includes('"total"'));
    await page.click('#prompt');
    await page.waitForFunction(() => document.getElementById('messages').textContent.includes('prompt requested'));
    await page.click('#answer');
    await page.waitForFunction(() => document.getElementById('log').textContent.includes('workflowOutputs'));
    await page.click('#form');
    await page.waitForSelector('#forms fieldset');
    const formInput = page.locator('#forms input[name="name"]');
    await formInput.fill('Grace');
    await page.click('#forms fieldset button');
    await page.waitForFunction(() => document.getElementById('log').textContent.includes('"name"'));
    // Load macro workbook and run Ask via worker demo.
    await page.setInputFiles('#file', path.join(fixtures, 'macro.xlsm'));
    await page.waitForFunction(() => document.getElementById('log').textContent.includes('macro.xlsm'));
    await page.click('#load');
    await page.waitForFunction(() => document.getElementById('log').textContent.includes('"hasVbaProject": true') || document.getElementById('log').textContent.includes('hasVbaProject'));
    await page.click('#vba');
    await page.waitForFunction(() => document.getElementById('log').textContent.includes('Fixtures'));
    await page.click('#macro');
    await page.waitForFunction(() => document.getElementById('log').textContent.includes('input_required'));
    await page.click('#macro-answer');
    await page.waitForFunction(() => document.getElementById('log').textContent.includes('Hello Ada'));

    // 3. Vite production bundle smoke page (if built).
    const viteIndex = path.join(packageDir, 'tests/vite-smoke/dist/index.html');
    if (fs.existsSync(viteIndex)) {
      await page.goto(`${baseUrl}/packages/teburu-wasm/tests/vite-smoke/dist/index.html`);
      await page.waitForFunction(() => document.getElementById('status')?.textContent?.includes('bundled'));
      const status = await page.textContent('#status');
      assert.match(status, /teburu-wasm 0\.1\.0 bundled/);
      const viteSmoke = await page.evaluate(() => Boolean(globalThis.__TEBURU_VITE_SMOKE__?.Workbook));
      assert.equal(viteSmoke, true);
    } else {
      t.diagnostic('Vite smoke dist not built; run `npm run test:bundler` before e2e');
    }
    assert.deepEqual(pageErrors, []);
  } finally {
    if (browser && !browser.launchError) {
      await browser.close();
    }
    server.closeAllConnections?.();
    server.close();
  }
});
