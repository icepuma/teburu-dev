// Module Web Worker adapter for @teburu/wasm.
//
// Protocol: JSON-compatible request/response messages `{id, op, ...}` with
// transferable ArrayBuffers; errors serialize as `{code, message, details}`.
// No SharedArrayBuffer, COOP/COEP headers, threads, or eval are required.
// Always initialize the wasm module before other ops:
//   { id, op: 'init', wasmBytes?: ArrayBuffer }  // or default browser fetch
// Cancellation: pass limits in options or terminate the worker.
import init, {
  initSync,
  VERSION,
  Workbook,
  WorkbookRuntime,
  VbaProject,
} from './index.js';

let initialized = false;
let workbook = null;
let runtime = null;
let vbaProject = null;
let vbaSession = null;

function toBytes(value, name = 'bytes') {
  if (value instanceof Uint8Array) return value;
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  if (ArrayBuffer.isView(value)) return new Uint8Array(value.buffer, value.byteOffset, value.byteLength);
  if (Array.isArray(value)) return Uint8Array.from(value);
  throw Object.assign(new Error(`${name} must be a binary buffer`), {
    code: 'teburu.invalid_argument',
    details: { field: name },
  });
}

function freeQuietly(handle) {
  if (handle && typeof handle.free === 'function') {
    try {
      handle.free();
    } catch {
      // Ignore double-free/disposed handle errors during teardown.
    }
  }
}

function disposeWorkbook() {
  freeQuietly(workbook);
  workbook = null;
}

function disposeRuntime() {
  freeQuietly(runtime);
  runtime = null;
}

function disposeVbaSession() {
  freeQuietly(vbaSession);
  vbaSession = null;
}

function disposeVbaProject() {
  disposeVbaSession();
  freeQuietly(vbaProject);
  vbaProject = null;
}

function disposeAll() {
  disposeRuntime();
  disposeVbaProject();
  disposeWorkbook();
}

function serializeError(error) {
  if (error && typeof error === 'object') {
    return {
      name: error.name || 'TeburuError',
      code: typeof error.code === 'string' ? error.code : 'teburu.worker_error',
      message: typeof error.message === 'string' ? error.message : String(error),
      details: error.details && typeof error.details === 'object' ? error.details : {},
    };
  }
  return { name: 'TeburuError', code: 'teburu.worker_error', message: String(error), details: {} };
}

function collectTransferables(value, seen = new Set(), list = []) {
  if (!value || typeof value !== 'object') return list;
  if (ArrayBuffer.isView(value)) {
    if (value.buffer && (typeof SharedArrayBuffer === 'undefined' || !(value.buffer instanceof SharedArrayBuffer)) && !seen.has(value.buffer)) {
      seen.add(value.buffer);
      list.push(value.buffer);
    }
    return list;
  }
  if (seen.has(value)) return list;
  seen.add(value);
  if (Array.isArray(value)) {
    for (const item of value) collectTransferables(item, seen, list);
  } else {
    for (const child of Object.values(value)) collectTransferables(child, seen, list);
  }
  return list;
}

function requireWorkbook() {
  if (!workbook) {
    throw Object.assign(new Error('no workbook loaded; call op "load" first'), {
      code: 'teburu.invalid_state',
      details: { resource: 'workbook' },
    });
  }
  return workbook;
}

function requireRuntime() {
  if (!runtime) {
    throw Object.assign(new Error('no runtime created; call op "runtimeCreate" first'), {
      code: 'teburu.invalid_state',
      details: { resource: 'runtime' },
    });
  }
  return runtime;
}

function requireVbaProject() {
  if (!vbaProject) {
    throw Object.assign(new Error('no VBA project loaded; call op "vbaLoad" first'), {
      code: 'teburu.invalid_state',
      details: { resource: 'vbaProject' },
    });
  }
  return vbaProject;
}

function requireVbaSession() {
  if (!vbaSession) {
    throw Object.assign(new Error('no VBA session; call op "vbaCreateSession" first'), {
      code: 'teburu.invalid_state',
      details: { resource: 'vbaSession' },
    });
  }
  return vbaSession;
}

function textInputSpec(name, message) {
  return {
    name,
    kind: { kind: 'prompt', title: null, message },
    value_type: { kind: 'text' },
    shape: { kind: 'scalar' },
    constraints: { min: null, max: null, min_length: null, max_length: null, allowed_values: [] },
    default: null,
    required: true,
    description: '',
  };
}

function registerBuiltinWorkflows(rt) {
  rt.registerWorkflow('prompt', [textInputSpec('value', 'Enter a value')], (ctx) => {
    if (ctx.declined.includes('ask') || ctx.declined.includes('value')) {
      return { kind: 'failed', code: 'DECLINED', message: 'prompt declined' };
    }
    const ask = ctx.inputs.ask ?? ctx.inputs.value;
    if (!ask) {
      return {
        kind: 'suspend',
        messages: [{ text: 'prompt requested' }],
        inputs: [{
          id: 'ask',
          spec: textInputSpec('value', 'Enter a value'),
          origin: 'worker:prompt',
        }],
      };
    }
    return {
      kind: 'completed',
      outputs: { value: ask },
      messages: [{ text: 'prompt answered' }],
    };
  });
  rt.registerWorkflow('form', [{
    name: 'details',
    kind: {
      kind: 'form',
      form: {
        title: 'Details',
        description: 'Worker form example',
        fields: [{
          name: 'name',
          label: 'Name',
          value_type: { kind: 'text' },
          shape: { kind: 'scalar' },
          constraints: { min: null, max: null, min_length: null, max_length: null, allowed_values: [] },
          required: true,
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
  }], (ctx) => {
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
                description: 'Worker form example',
                fields: [{
                  name: 'name',
                  label: 'Name',
                  value_type: { kind: 'text' },
                  shape: { kind: 'scalar' },
                  constraints: { min: null, max: null, min_length: null, max_length: null, allowed_values: [] },
                  required: true,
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
          origin: 'worker:form',
        }],
      };
    }
    const fields = ctx.inputs.details.fields || {};
    const name = fields.name && typeof fields.name.value === 'string' ? fields.name.value : '';
    return { kind: 'completed', outputs: { name: { kind: 'text', value: name } } };
  });
  rt.registerWorkflow('message', [{
    name: 'choice',
    kind: {
      kind: 'message_button',
      message: 'Proceed?',
      title: 'Confirm',
      buttons: [{ id: 'yes', label: 'Yes' }, { id: 'no', label: 'No' }],
      icon: 'question',
      default_button: 'yes',
    },
    value_type: { kind: 'text' },
    shape: { kind: 'scalar' },
    constraints: { min: null, max: null, min_length: null, max_length: null, allowed_values: [] },
    default: null,
    required: true,
    description: '',
  }], (ctx) => {
    if (!ctx.inputs.choice) {
      return {
        kind: 'suspend',
        messages: [{ text: 'Proceed?', title: 'Confirm', severity: 'info' }],
        inputs: [{
          id: 'choice',
          spec: {
            name: 'choice',
            kind: {
              kind: 'message_button',
              message: 'Proceed?',
              title: 'Confirm',
              buttons: [{ id: 'yes', label: 'Yes' }, { id: 'no', label: 'No' }],
              icon: 'question',
              default_button: 'yes',
            },
            value_type: { kind: 'text' },
            shape: { kind: 'scalar' },
            constraints: { min: null, max: null, min_length: null, max_length: null, allowed_values: [] },
            default: null,
            required: true,
            description: '',
          },
          origin: 'worker:message',
        }],
      };
    }
    return { kind: 'completed', outputs: { choice: ctx.inputs.choice } };
  });
  rt.registerWorkflow('capability', [], (ctx) => {
    if (!ctx.capabilities.cap) {
      return {
        kind: 'suspend',
        capabilities: [{
          id: 'cap',
          kind: { kind: 'environment_lookup', name: 'MODE' },
          policy: {
            allowlist: ['MODE'],
            require_consent: false,
            max_bytes: null,
            timeout_ms: null,
            allow_redirects: false,
          },
          description: 'Worker environment lookup example',
          origin: 'worker:capability',
        }],
      };
    }
    const cap = ctx.capabilities.cap;
    return { kind: 'completed', outputs: { mode: { kind: 'text', value: typeof cap?.value === 'string' ? cap.value : '' } } };
  });
}

const ops = {
  async init(msg) {
    if (initialized) return { version: VERSION(), initialized: true };
    if (msg.wasmBytes !== undefined && msg.wasmBytes !== null) {
      const bytes = toBytes(msg.wasmBytes, 'wasmBytes');
      initSync({ module: bytes });
    } else {
      // Browser default: resolves teburu_wasm_bg.wasm relative to the module.
      await init();
    }
    initialized = true;
    return { version: VERSION(), initialized: true };
  },
  disposeAll() {
    disposeAll();
    return true;
  },
  disposeWorkbook() {
    disposeWorkbook();
    return true;
  },
  disposeRuntime() {
    disposeRuntime();
    return true;
  },
  load(msg) {
    const next = new Workbook(toBytes(msg.bytes), msg.options ?? null);
    const result = { info: next.info(), snapshot: next.snapshot() };
    disposeWorkbook();
    workbook = next;
    return result;
  },
  info() { return requireWorkbook().info(); },
  capabilities() { return requireWorkbook().capabilities(); },
  fidelity() { return requireWorkbook().fidelity(); },
  warnings() { return requireWorkbook().warnings(); },
  snapshot() { return requireWorkbook().snapshot(); },
  sheetNames() { return requireWorkbook().sheetNames(); },
  cell(msg) { return requireWorkbook().cell(msg.sheet, msg.cell); },
  getValue(msg) { return requireWorkbook().getValue(msg.sheet, msg.cell); },
  getFormula(msg) { return requireWorkbook().getFormula(msg.sheet, msg.cell) ?? null; },
  setValue(msg) { return requireWorkbook().setValue(msg.sheet, msg.cell, msg.value); },
  setFormula(msg) { return requireWorkbook().setFormula(msg.sheet, msg.cell, msg.formula); },
  clearCell(msg) { return requireWorkbook().clearCell(msg.sheet, msg.cell); },
  recalculate(msg) { return requireWorkbook().recalculate(msg.options ?? null); },
  graph() { return requireWorkbook().graph(); },
  nodes() { return requireWorkbook().nodes(); },
  edges() { return requireWorkbook().edges(); },
  nodeById(msg) { return requireWorkbook().nodeById(msg.nodeId); },
  cellNode(msg) { return requireWorkbook().cellNode(msg.sheet, msg.cell); },
  directPrecedents(msg) { return requireWorkbook().directPrecedents(msg.nodeId); },
  directDependents(msg) { return requireWorkbook().directDependents(msg.nodeId); },
  transitivePrecedents(msg) { return requireWorkbook().transitivePrecedents(msg.nodeId); },
  transitiveDependents(msg) { return requireWorkbook().transitiveDependents(msg.nodeId); },
  impactSet(msg) { return requireWorkbook().impactSet(msg.ids); },
  cycles() { return requireWorkbook().cycles(); },
  topologicalOrder() { return requireWorkbook().topologicalOrder(); },
  emitWorkbook() { return requireWorkbook().emitWorkbook(); },
  emissionReport() { return requireWorkbook().emissionReport(); },
  exportBundle(msg) {
    const wb = requireWorkbook();
    const format = msg.format ?? 'json';
    if (format === 'json') return wb.exportBundleJson();
    if (format === 'jsonBytes') return wb.exportBundleJsonBytes();
    if (format === 'zip') return wb.exportBundleZip();
    if (format === 'ndjson') return wb.exportBundleNdjson();
    if (format === 'graphOnlyJson') return wb.exportGraphOnlyJson();
    throw Object.assign(new Error(`unknown bundle export format ${format}`), {
      code: 'teburu.invalid_argument',
      details: { format },
    });
  },
  importBundle(msg) {
    const format = msg.format ?? 'json';
    let next;
    if (format === 'json') {
      next = Workbook.fromBundleJson(typeof msg.data === 'string' ? msg.data : new TextDecoder().decode(toBytes(msg.data)));
    } else if (format === 'zip') {
      next = Workbook.fromBundleZip(toBytes(msg.data));
    } else if (format === 'jsonBytes') {
      next = Workbook.fromBundleBytes(toBytes(msg.data), 'json');
    } else if (format === 'ndjson') {
      next = Workbook.fromBundleNdjson(msg.entries ?? msg.data);
    } else {
      throw Object.assign(new Error(`unknown bundle import format ${format}`), {
        code: 'teburu.invalid_argument',
        details: { format },
      });
    }
    const result = { info: next.info(), snapshot: next.snapshot() };
    disposeWorkbook();
    workbook = next;
    return result;
  },
  workbookVbaProject() {
    const project = requireWorkbook().vbaProject();
    if (!project) {
      throw Object.assign(new Error('workbook has no vbaProject.bin'), {
        code: 'teburu.not_found',
        details: {},
      });
    }
    disposeVbaProject();
    vbaProject = project;
    return { summary: vbaProject.summary() };
  },
  runtimeCreate(msg) {
    const rt = WorkbookRuntime.fromBytes(toBytes(msg.bytes), msg.manifest, msg.options ?? null);
    if (msg.registerBuiltinWorkflows !== false) registerBuiltinWorkflows(rt);
    const result = {
      state: rt.sessionState(),
      manifestJson: rt.manifestJson(),
      dateSystem: rt.dateSystem(),
      workflows: rt.workflows(),
    };
    disposeRuntime();
    runtime = rt;
    return result;
  },
  runtimeFromBundle(msg) {
    const manifest = msg.manifest;
    const options = msg.options ?? null;
    const format = msg.format ?? 'json';
    let rt;
    if (format === 'json') {
      const json = typeof msg.data === 'string' ? msg.data : new TextDecoder().decode(toBytes(msg.data));
      rt = WorkbookRuntime.fromBundleJson(json, manifest, options);
    } else if (format === 'zip') {
      rt = WorkbookRuntime.fromBundleZip(toBytes(msg.data), manifest, options);
    } else if (format === 'jsonBytes') {
      rt = WorkbookRuntime.fromBundleBytes(toBytes(msg.data), 'json', manifest, options);
    } else {
      throw Object.assign(new Error(`unknown runtime bundle format ${format}`), {
        code: 'teburu.invalid_argument',
        details: { format },
      });
    }
    if (msg.registerBuiltinWorkflows !== false) registerBuiltinWorkflows(rt);
    const result = { state: rt.sessionState(), manifestJson: rt.manifestJson(), workflows: rt.workflows() };
    disposeRuntime();
    runtime = rt;
    return result;
  },
  runtimeState() { return requireRuntime().sessionState(); },
  runtimeSnapshot() { return requireRuntime().snapshot(); },
  runtimeSummary() { return requireRuntime().summary(); },
  runtimeManifest() { return requireRuntime().manifest(); },
  runtimeSetInput(msg) { return requireRuntime().setInput(msg.name, msg.value); },
  runtimeSetInputs(msg) { return requireRuntime().setInputs(msg.inputs); },
  runtimeSetCellInput(msg) { return requireRuntime().setCellInput(msg.sheet, msg.cell, msg.value); },
  runtimeSetCellInputs(msg) { return requireRuntime().setCellInputs(msg.inputs); },
  runtimeRun() { return requireRuntime().run(); },
  runtimeRecalculate() { return requireRuntime().recalculate(); },
  runtimeOutputs() { return requireRuntime().readOutputs(); },
  runtimeOutput(msg) { return requireRuntime().output(msg.name); },
  runtimeValidate(msg) { return requireRuntime().validate(msg.options ?? null); },
  runtimeExplainError(msg) { return requireRuntime().explainError(msg.sheet, msg.cell); },
  runtimeExplainOutput(msg) { return requireRuntime().explainOutput(msg.output); },
  runtimePending() {
    const rt = requireRuntime();
    return {
      state: rt.sessionState(),
      inputs: rt.pendingInputs(),
      capabilities: rt.pendingCapabilities(),
      forms: rt.pendingForms(),
    };
  },
  runtimeMessages() { return requireRuntime().messages(); },
  runtimeForms() { return requireRuntime().pendingForms(); },
  runtimeRunWorkflow(msg) { return requireRuntime().runWorkflow(msg.name); },
  runtimeProvideInputs(msg) { return requireRuntime().provideInputs(msg.responses); },
  runtimeProvideCapabilities(msg) { return requireRuntime().provideCapabilityResults(msg.results); },
  runtimeDeclineInput(msg) { return requireRuntime().declineInput(msg.requestId); },
  runtimeDeclineCapability(msg) { return requireRuntime().declineCapability(msg.requestId); },
  runtimeCancel() { return requireRuntime().cancel(); },
  runtimeReset() { requireRuntime().reset(); return true; },
  runtimeExportSession() { return requireRuntime().exportSession(); },
  runtimeGraph() { return requireRuntime().graph(); },
  vbaLoad(msg) {
    const next = VbaProject.parse(toBytes(msg.bytes));
    const result = { summary: next.summary() };
    disposeVbaProject();
    vbaProject = next;
    return result;
  },
  vbaLoadFromWorkbook() {
    const project = requireWorkbook().vbaProject();
    if (!project) {
      throw Object.assign(new Error('workbook has no vbaProject.bin'), {
        code: 'teburu.not_found',
        details: {},
      });
    }
    disposeVbaProject();
    vbaProject = project;
    return { summary: vbaProject.summary() };
  },
  vbaSummary() { return requireVbaProject().summary(); },
  vbaProcedures() { return requireVbaProject().procedures(); },
  vbaMacros() { return requireVbaProject().macros(); },
  vbaUdfs() { return requireVbaProject().udfs(); },
  vbaForms() { return requireVbaProject().forms(); },
  vbaEventProcedures() { return requireVbaProject().eventProcedures(); },
  vbaWarnings() { return requireVbaProject().warnings(); },
  vbaCreateSession(msg) {
    const next = requireVbaProject().createSession(msg.options ?? null);
    const result = { state: next.state(), report: next.report() };
    disposeVbaSession();
    vbaSession = next;
    return result;
  },
  vbaRunMacro(msg) { return requireVbaSession().runMacro(msg.procedure, msg.args ?? null); },
  vbaInvoke(msg) { return requireVbaSession().invoke(msg.procedure, msg.args ?? null); },
  vbaTriggerEvent(msg) { return requireVbaSession().triggerEvent(msg.event, msg.args ?? null); },
  vbaResume(msg) { return requireVbaSession().resume(msg.reply); },
  vbaProvideInput(msg) { return requireVbaSession().provideInput(msg.requestId, msg.value); },
  vbaProvideMessage(msg) { return requireVbaSession().provideMessage(msg.requestId, msg.button); },
  vbaProvideCapability(msg) { return requireVbaSession().provideCapability(msg.requestId, msg.result); },
  vbaDecline() { return requireVbaSession().decline(); },
  vbaCancelPending() { return requireVbaSession().cancelPending(); },
  vbaCancel() { requireVbaSession().cancel(); return true; },
  vbaReport() { return requireVbaSession().report(); },
  vbaPending() { return requireVbaSession().pending(); },
  vbaMessages() { return requireVbaSession().messages(); },
  vbaFileEffects() { return requireVbaSession().fileEffects(); },
  vbaNetworkEffects() { return requireVbaSession().networkEffects(); },
  vbaDispose() { disposeVbaProject(); return true; },
};

async function dispatch(message) {
  const { id, op, ...rest } = message ?? {};
  if (typeof op !== 'string') {
    throw Object.assign(new Error('worker request missing string `op`'), {
      code: 'teburu.invalid_argument',
      details: {},
    });
  }
  const handler = ops[op];
  if (!handler) {
    throw Object.assign(new Error(`unknown worker op ${op}`), {
      code: 'teburu.invalid_argument',
      details: { op },
    });
  }
  return handler(rest);
}

const port = (() => {
  if (typeof self !== 'undefined' && typeof self.postMessage === 'function') {
    return {
      post(message, transfer) {
        self.postMessage(message, transfer);
      },
      listen(onMessage) {
        self.onmessage = (event) => onMessage(event.data);
      },
    };
  }
  return null;
})();

async function setupNodeWorker() {
  if (port) return port;
  if (typeof process !== 'undefined' && process.versions?.node) {
    const moduleName = 'node:worker_threads';
    const workerThreads = await import(/* @vite-ignore */ moduleName);
    if (!workerThreads.parentPort) return null;
    return {
      post(message, transfer) {
        workerThreads.parentPort.postMessage(message, transfer);
      },
      listen(onMessage) {
        workerThreads.parentPort.on('message', (data) => onMessage(data));
      },
    };
  }
  return null;
}

const activePort = await setupNodeWorker();
if (activePort) {
  activePort.listen((message) => {
    const id = message && message.id;
    dispatch(message).then(
      (result) => {
        try {
          const response = { id, ok: true, result };
          const transfer = collectTransferables(response);
          activePort.post(response, transfer);
        } catch (error) {
          activePort.post({ id, ok: false, error: serializeError(error) });
        }
      },
      (error) => {
        activePort.post({ id, ok: false, error: serializeError(error) });
      },
    );
  });
}
