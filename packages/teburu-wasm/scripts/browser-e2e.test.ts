#!/usr/bin/env bun
// Real-browser Playwright smoke/e2e for the packed package, worker demo, Bun
// bundle, synthetic fixtures, and selected wild-corpus fixtures.
//
// Run after `bun run build` (and optionally `bun run test:bundler`):
//   bun run test:e2e
// Uses system Chrome via Playwright `channel: 'chrome'` by default (override
// with PLAYWRIGHT_CHANNEL or PLAYWRIGHT_EXECUTABLE). If no browser is
// available the test is skipped with an explicit message rather than failing
// unrelated local environments.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import { test } from 'bun:test';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright';

const here = path.dirname(fileURLToPath(import.meta.url));
const packageDir = path.resolve(here, '..');
const packageVersion = JSON.parse(fs.readFileSync(path.join(packageDir, 'package.json'), 'utf8')).version;
const root = path.resolve(packageDir, '../..');
const fixtures = path.join(root, 'crates/teburu-wasm/tests/fixtures');

const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.wasm': 'application/wasm',
  '.css': 'text/css; charset=utf-8',
  '.xlsx': 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
  '.xlsm': 'application/vnd.ms-excel.sheet.macroEnabled.12',
  '.bin': 'application/octet-stream',
  '.tgz': 'application/gzip',
};

function startServer(): Promise<{ server: http.Server; baseUrl: string }> {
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

test('browser e2e: main thread API, worker demo, Bun bundle, wild fixtures', async () => {
  const { server, baseUrl } = await startServer();
  let browser = null;
  try {
    browser = await launchBrowser();
    if (browser.launchError) {
      console.log(`browser e2e: skipped (Playwright browser unavailable: ${browser.launchError.message.split('\n')[0]})`);
      return;
    }
    const context = await browser.newContext();
    const page = await context.newPage();
    const pageErrors: string[] = [];
    page.on('pageerror', (error) => pageErrors.push(error.message));

    // 1. Main-thread browser API against synthetic fixtures + goldens.
    await page.goto(`${baseUrl}/examples/wasm-worker/`);
    const mainResult = await page.evaluate(async () => {
      const wasmPath = '/packages/teburu-wasm/index.js';
      const wasm: any = await import(wasmPath);
      await wasm.default();
      const quote = new Uint8Array(await (await fetch('/crates/teburu-wasm/tests/fixtures/quote.xlsx')).arrayBuffer());
      const manifest: any = await (await fetch('/crates/teburu-wasm/tests/fixtures/quote-manifest.json')).json();
      const golden: any = await (await fetch('/crates/teburu-wasm/tests/fixtures/golden.json')).json();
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
      runtime.registerWorkflow('browser_capability', [], (ctx) => {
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
      const capabilitySuspended = runtime.runWorkflow('browser_capability');
      const capabilityCompleted = runtime.provideCapabilityResults({
        env_cap: { kind: 'environment_lookup', value: 'prod' },
      });
      runtime.registerWorkflow('browser_form', [], (ctx) => {
        if (!ctx.inputs.details) {
          return {
            kind: 'suspend',
            messages: [{ text: 'browser form requested' }],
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
                      value_type: { kind: 'text' },
                      shape: { kind: 'scalar' },
                      constraints: { min: null, max: null, min_length: null, max_length: null, allowed_values: [] },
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
        return {
          kind: 'completed',
          outputs: { name: { kind: 'text', value: ctx.inputs.details.fields.name.value } },
          messages: [{ text: 'browser form done' }],
        };
      });
      const formSuspended = runtime.runWorkflow('browser_form');
      const formPendingCount = runtime.pendingForms().length;
      const formCompleted = runtime.provideInputs({
        details: { kind: 'form', fields: { name: { kind: 'text', value: 'Grace' } } },
      });
      const explanation = runtime.explainOutput('broken');

      // VBA macro + resumable input/capability/form/network + VFS effect in browser.
      const vbaBytes = new Uint8Array(await (await fetch('/crates/teburu-wasm/tests/fixtures/macro-vba.bin')).arrayBuffer());
      const project = wasm.VbaProject.parse(vbaBytes);
      const session = project.createSession({ host: { environment: { MODE: 'browser' }, vfs: {}, deferInputs: true } });
      const add = session.runMacro('Add', [2, 3]);
      const env = session.runMacro('UseEnv');
      const write = session.runMacro('WriteFile');
      let ask = session.runMacro('Ask');
      const promptText = ask.pending?.request?.prompt;
      ask = session.provideInput(ask.pending.id, 'Ada');
      const httpSession = project.createSession({
        host: {
          http: {
            allowedDomains: ['example.com'],
            routes: [{ method: 'GET', url: 'https://example.com/data', status: 200, body: 'pong' }],
          },
        },
      });
      const http = httpSession.runMacro('DoHttp');
      const formBytes = new Uint8Array(await (await fetch('/crates/teburu-wasm/tests/fixtures/form-vba.bin')).arrayBuffer());
      const formProject = wasm.VbaProject.parse(formBytes);
      const vbaFormSession = formProject.createSession({ host: { deferForms: true } });
      let vbaForm = vbaFormSession.runMacro('AskForm');
      const vbaFormSuspendedKind = vbaForm.pending?.kind;
      vbaForm = vbaFormSession.provideCapability(vbaForm.pending.id, {
        kind: 'form',
        values: { Name: 'Ada' },
      });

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

      // Typed error object and limit failure in browser.
      let errorShape = null;
      try {
        wasm.Workbook.fromBytes(new Uint8Array([1, 2, 3]));
      } catch (error) {
        errorShape = { name: error.name, code: error.code, hasMessage: typeof error.message === 'string', hasDetails: typeof error.details === 'object' };
      }
      let limitError = null;
      try {
        wasm.Workbook.fromBytes(quote, { limits: { maxArchiveBytes: 10 } });
      } catch (error) {
        limitError = { name: error.name, code: error.code };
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
        capabilitySuspendedState: capabilitySuspended.state,
        capabilityPendingKind: capabilitySuspended.pendingCapabilities[0]?.kind?.kind,
        capabilityCompletedState: capabilityCompleted.state,
        capabilityOutput: capabilityCompleted.workflowOutputs.mode,
        formSuspendedState: formSuspended.state,
        formPendingCount,
        formSuspendedMessages: formSuspended.messages.map((m) => m.text),
        formCompletedState: formCompleted.state,
        formOutput: formCompleted.workflowOutputs.name,
        formCompletedMessages: formCompleted.messages.map((m) => m.text),
        explanation: explanation ? {
          error: explanation.error,
          targetKind: explanation.target,
          rootCauseCount: explanation.root_causes.length,
          rootCauseFormula: explanation.root_causes[0]?.formula,
          affectedOutputs: explanation.affected_outputs,
        } : null,
        add: add.result,
        env: env.result,
        writeEffects: write.fileEffects.map((e) => ({ path: e.path, bytes: e.bytes })),
        promptText,
        ask: ask.result,
        http: {
          type: http.result?.type,
          value: http.result?.value,
          networkEffects: http.networkEffects.map((effect) => ({
            method: effect.method,
            url: effect.url,
            status: effect.status,
            responseBytes: effect.responseBytes,
          })),
        },
        vbaFormSuspendedKind,
        vbaForm: {
          state: vbaForm.state,
          type: vbaForm.result?.type,
          value: vbaForm.result?.value,
          events: vbaForm.events.map((event) => event.type),
        },
        wild,
        errorShape,
        limitError,
      };
      for (const handle of [workbook, restored, runtime, project, session, httpSession, formProject, vbaFormSession]) handle.free();
      return { summary, golden };
    });

    const { summary, golden } = mainResult;
    assert.equal(summary.version, packageVersion);
    assert.equal(summary.f0Eligible, golden.workbook.info.f0Eligible);
    assert.deepEqual(summary.a3, golden.workbook.recalc.A3);
    assert.equal(summary.graphNodes, golden.workbook.graph.nodeCount);
    assert.equal(summary.f0Exact, true);
    assert.deepEqual(summary.editedA3, golden.workbook.edit.A3);
    assert.equal(summary.editedSha, golden.workbook.edit.emitSha256);
    assert.deepEqual(summary.restoredA3, golden.workbook.edit.A3);
    assert.deepEqual(summary.outputs, golden.runtime.base.outputs);
    assert.equal(summary.validationOk, golden.runtime.base.validation.ok);
    assert.deepEqual(summary.validationCodes, golden.runtime.base.validation.codes);
    assert.equal(summary.suspendedState, 'input_required');
    assert.deepEqual(summary.suspendedMessages, ['browser prompt']);
    assert.equal(summary.completedState, 'completed');
    assert.equal(summary.completedOutput.value, 'Hi Ada');
    assert.equal(summary.capabilitySuspendedState, golden.runtime.workflows.capability.suspended.state);
    assert.equal(summary.capabilityPendingKind, 'environment_lookup');
    assert.equal(summary.capabilityCompletedState, golden.runtime.workflows.capability.completed.state);
    assert.deepEqual(summary.capabilityOutput, golden.runtime.workflows.capability.completed.workflowOutputs.mode);
    assert.equal(summary.formSuspendedState, golden.runtime.workflows.form.suspended.state);
    assert.equal(summary.formPendingCount, 1);
    assert.deepEqual(summary.formSuspendedMessages, ['browser form requested']);
    assert.equal(summary.formCompletedState, golden.runtime.workflows.form.completed.state);
    assert.deepEqual(summary.formOutput, golden.runtime.workflows.form.completed.workflowOutputs.name);
    assert.deepEqual(summary.formCompletedMessages, ['browser form requested', 'browser form done']);
    assert.deepEqual(summary.explanation, golden.runtime.base.explainOutput);
    assert.deepEqual(summary.add, golden.vba.macros.Add);
    assert.deepEqual(summary.env, { type: 'String', value: 'browser' });
    assert.deepEqual(summary.writeEffects, [{ path: 'sandbox/out.txt', bytes: 7 }]);
    assert.equal(summary.promptText, 'Name?');
    assert.deepEqual(summary.ask, golden.vba.macros.Ask.type ? { type: golden.vba.macros.Ask.type, value: golden.vba.macros.Ask.value } : null);
    assert.deepEqual(summary.http, golden.vba.macros.DoHttp);
    assert.equal(summary.vbaFormSuspendedKind, golden.vba.macros.AskForm.suspendedKind);
    assert.deepEqual(summary.vbaForm, {
      state: 'completed',
      type: golden.vba.macros.AskForm.type,
      value: golden.vba.macros.AskForm.value,
      events: golden.vba.macros.AskForm.events.map((event) => event.type),
    });
    assert.ok(summary.wild.every((entry) => entry.sheets >= 1 && entry.graphNodes > 0 && entry.f0 === true));
    assert.deepEqual(summary.errorShape, { name: 'TeburuError', code: 'teburu.ooxml', hasMessage: true, hasDetails: true });
    assert.deepEqual(summary.limitError, { name: 'TeburuError', code: 'teburu.ooxml' });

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

    // 3. Bun production bundle smoke page (if built).
    const bundleIndex = path.join(packageDir, 'tests/bundler-smoke/dist/index.html');
    if (fs.existsSync(bundleIndex)) {
      await page.goto(`${baseUrl}/packages/teburu-wasm/tests/bundler-smoke/dist/index.html`);
      await page.waitForFunction(() => document.getElementById('status')?.textContent?.includes('bundled'));
      const status = await page.textContent('#status');
      assert.equal(status, `teburu-wasm ${packageVersion} bundled`);
      const bundleSmoke = await page.evaluate(() => Boolean((globalThis as any).__TEBURU_BUNDLER_SMOKE__?.Workbook));
      assert.equal(bundleSmoke, true);
    } else {
      console.log('browser e2e: bundler smoke dist not built; run `bun run test:bundler` before e2e');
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

// Use a local copy of UCI Online Retail II. Keep the 44 MiB archive outside Git.
const retail = process.env.TEBURU_RETAIL_XLSX;
if (retail) test('browser e2e: read both ends of Online Retail II without a graph', async () => {
  const { server, baseUrl } = await startServer();
  const browser = await launchBrowser();
  try {
    if (browser.launchError) throw browser.launchError;
    const page = await browser.newPage();
    await page.goto(`${baseUrl}/packages/teburu-wasm/package.json`);
    await page.setContent('<input type="file"><table></table>');
    await page.locator('input').setInputFiles(retail);
    const count = await page.evaluate(async () => {
      const modulePath = '/packages/teburu-wasm/index.js';
      const wasm: typeof import('../index.js') = await import(modulePath);
      await wasm.default();
      const bytes = await document.querySelector('input').files[0].arrayBuffer();
      const book = new wasm.Workbook(new Uint8Array(bytes), {
        limits: {
          maxArchiveBytes: 48 * 1024 ** 2, maxEntryBytes: 160 * 1024 ** 2,
          maxUncompressedBytes: 320 * 1024 ** 2, maxCells: 8300000,
        },
      });
      try {
        const styles = book.cellStyles();
        const table = document.querySelector('table');
        for (const [sheet, last] of [['Year 2009-2010', 525462], ['Year 2010-2011', 541911]] as const) {
          for (const row of [2, last]) {
            const tr = table.insertRow();
            for (const col of 'ABCDEFGH') {
              const { value, styleIndex } = book.cell(sheet, col + row);
              const code = styles.formats[styleIndex ?? 0]?.number;
              tr.insertCell().textContent = code === 22 && value.kind === 'number'
                ? book.formatNumber(value.value, 'm/d/yy h:mm') : String(value.value ?? '');
            }
          }
        }
        return book.info().cellCount;
      } finally {
        book.free();
      }
    });
    assert.equal(count, 8291595);
    assert.deepEqual(await page.locator('td:nth-child(5)').allTextContents(),
      ['12/1/09 7:45', '12/9/10 20:01', '12/1/10 8:26', '12/9/11 12:50']);
  } finally {
    if (!browser.launchError) await browser.close();
    server.closeAllConnections();
    server.close();
  }
});
