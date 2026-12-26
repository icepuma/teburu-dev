import assert from 'node:assert/strict';
import { test } from 'bun:test';
import {
  Workbook,
  WorkbookRuntime,
  VbaProject,
} from '../../index.js';
import {
  readFixture,
  golden,
  quoteBytes,
  manifest,
  assertTeburuError,
} from './setup.ts';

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

  // Typed Variant arguments and strict MsgBox / numeric boundary validation.
  const typedProject = VbaProject.parse(vbaBytes);
  try {
    const session = typedProject.createSession();
    try {
      assert.equal(session.runMacro('Add', [{ type: 'long', value: 10 }, { type: 'integer', value: 5 }]).result.value, 15);
      assertTeburuError(
        () => session.runMacro('Add', [{ type: 'single', value: 1e308 }, 1]),
        'teburu.invalid_argument',
      );
      assertTeburuError(
        () => session.runMacro('Add', [{ type: 'currency', value: 1e20 }, 1]),
        'teburu.invalid_argument',
      );
    } finally {
      session.free();
    }
    for (const badButton of [Number.NaN, -1, 1.5, 4294967296]) {
      const badMsg = typedProject.createSession({ onMessage: () => badButton });
      try {
        assertTeburuError(() => badMsg.runMacro('Ping'), 'teburu.invalid_argument');
      } finally {
        badMsg.free();
      }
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
