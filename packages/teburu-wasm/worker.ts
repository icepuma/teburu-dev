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
  VbaSession,
} from './index.js';

interface SerializedError {
  name: string;
  code: string;
  message: string;
  details: Record<string, unknown>;
}

interface WorkerPort {
  post(message: unknown, transfer?: Transferable[]): void;
  listen(onMessage: (message: any) => void): void;
}

let initialized = false;
let initPromise: Promise<{ version: string; initialized: true }> | null = null;
let workbook: Workbook | null = null;
let runtime: WorkbookRuntime | null = null;
let vbaProject: VbaProject | null = null;
let vbaSession: VbaSession | null = null;

function toBytes(value: unknown, name = 'bytes'): Uint8Array {
  if (value instanceof Uint8Array) return value;
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  if (ArrayBuffer.isView(value)) return new Uint8Array(value.buffer, value.byteOffset, value.byteLength);
  if (Array.isArray(value)) {
    if (value.length > 0 && (!(0 in value) || !((value.length - 1) in value))) {
      throw Object.assign(new Error(`${name} must not be a sparse array`), {
        code: 'teburu.invalid_argument',
        details: { field: name },
      });
    }
    const bytes = new Uint8Array(value.length);
    for (let i = 0; i < value.length; i += 1) {
      const item = value[i];
      if (typeof item !== 'number' || !Number.isInteger(item) || item < 0 || item > 255) {
        throw Object.assign(new Error(`${name}[${i}] must be an integer in 0..=255`), {
          code: 'teburu.invalid_argument',
          details: { field: name, index: i },
        });
      }
      bytes[i] = item;
    }
    return bytes;
  }
  throw Object.assign(new Error(`${name} must be a binary buffer`), {
    code: 'teburu.invalid_argument',
    details: { field: name },
  });
}

function replaceHandle<T extends { free?: () => void }, R>(
  create: () => T,
  inspect: (handle: T) => R,
  commit: (handle: T) => void,
): R {
  const next = create();
  try {
    const result = inspect(next);
    commit(next);
    return result;
  } catch (error) {
    freeQuietly(next);
    throw error;
  }
}

function freeQuietly(handle: { free?: () => void } | null): void {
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

function serializeError(error: unknown): SerializedError {
  if (error && typeof error === 'object') {
    const record = error as {
      name?: unknown;
      code?: unknown;
      message?: unknown;
      details?: unknown;
    };
    return {
      name: typeof record.name === 'string' && record.name ? record.name : 'TeburuError',
      code: typeof record.code === 'string' ? record.code : 'teburu.worker_error',
      message: typeof record.message === 'string' ? record.message : String(error),
      details: record.details && typeof record.details === 'object'
        ? record.details as Record<string, unknown>
        : {},
    };
  }
  return { name: 'TeburuError', code: 'teburu.worker_error', message: String(error), details: {} };
}

function collectTransferables(
  value: unknown,
  seen: Set<object> = new Set<object>(),
  list: ArrayBuffer[] = [],
): ArrayBuffer[] {
  if (!value || typeof value !== 'object') return list;
  if (ArrayBuffer.isView(value)) {
    if (value.buffer instanceof ArrayBuffer && !seen.has(value.buffer)) {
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

function textInputSpec(name: string, message: string) {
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

function registerBuiltinWorkflows(rt: WorkbookRuntime): void {
  rt.registerWorkflow('prompt', [textInputSpec('value', 'Enter a value')], (ctx: any) => {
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
  }], (ctx: any) => {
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
  }], (ctx: any) => {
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
  rt.registerWorkflow('capability', [], (ctx: any) => {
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

const ops: Record<string, (msg: any) => any> = {
  init(msg: any) {
    if (initialized) return { version: VERSION(), initialized: true };
    if (initPromise) return initPromise;
    let failed = false;
    const task = (async () => {
      try {
        if (msg.wasmBytes !== undefined && msg.wasmBytes !== null) {
          const bytes = toBytes(msg.wasmBytes, 'wasmBytes');
          initSync({ module: bytes });
        } else {
          // Browser default: resolves teburu_wasm_bg.wasm relative to the module.
          await init();
        }
        initialized = true;
        return { version: VERSION(), initialized: true as const };
      } catch (error) {
        failed = true;
        initPromise = null;
        throw error;
      }
    })();
    if (!failed) initPromise = task;
    return task;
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
  load(msg: any) {
    return replaceHandle(
      () => new Workbook(toBytes(msg.bytes), msg.options ?? null),
      (next) => ({ info: next.info(), snapshot: next.snapshot() }),
      (next) => {
        disposeWorkbook();
        workbook = next;
      },
    );
  },
  info() { return requireWorkbook().info(); },
  capabilities() { return requireWorkbook().capabilities(); },
  fidelity() { return requireWorkbook().fidelity(); },
  warnings() { return requireWorkbook().warnings(); },
  snapshot() { return requireWorkbook().snapshot(); },
  sheetNames() { return requireWorkbook().sheetNames(); },
  cell(msg: any) { return requireWorkbook().cell(msg.sheet, msg.cell); },
  getValue(msg: any) { return requireWorkbook().getValue(msg.sheet, msg.cell); },
  getFormula(msg: any) { return requireWorkbook().getFormula(msg.sheet, msg.cell) ?? null; },
  setValue(msg: any) { return requireWorkbook().setValue(msg.sheet, msg.cell, msg.value); },
  setFormula(msg: any) { return requireWorkbook().setFormula(msg.sheet, msg.cell, msg.formula); },
  clearCell(msg: any) { return requireWorkbook().clearCell(msg.sheet, msg.cell); },
  recalculate(msg: any) { return requireWorkbook().recalculate(msg.options ?? null); },
  graph() { return requireWorkbook().graph(); },
  nodes() { return requireWorkbook().nodes(); },
  edges() { return requireWorkbook().edges(); },
  nodeById(msg: any) { return requireWorkbook().nodeById(msg.nodeId); },
  cellNode(msg: any) { return requireWorkbook().cellNode(msg.sheet, msg.cell); },
  directPrecedents(msg: any) { return requireWorkbook().directPrecedents(msg.nodeId); },
  directDependents(msg: any) { return requireWorkbook().directDependents(msg.nodeId); },
  transitivePrecedents(msg: any) { return requireWorkbook().transitivePrecedents(msg.nodeId); },
  transitiveDependents(msg: any) { return requireWorkbook().transitiveDependents(msg.nodeId); },
  impactSet(msg: any) { return requireWorkbook().impactSet(msg.ids); },
  cycles() { return requireWorkbook().cycles(); },
  topologicalOrder() { return requireWorkbook().topologicalOrder(); },
  emitWorkbook() { return requireWorkbook().emitWorkbook(); },
  emissionReport() { return requireWorkbook().emissionReport(); },
  exportBundle(msg: any) {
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
  importBundle(msg: any) {
    const format = msg.format ?? 'json';
    return replaceHandle(
      () => {
        if (format === 'json') {
          return Workbook.fromBundleJson(
            typeof msg.data === 'string' ? msg.data : new TextDecoder().decode(toBytes(msg.data)),
          );
        }
        if (format === 'zip') {
          return Workbook.fromBundleZip(toBytes(msg.data));
        }
        if (format === 'jsonBytes') {
          return Workbook.fromBundleBytes(toBytes(msg.data), 'json');
        }
        if (format === 'ndjson') {
          return Workbook.fromBundleNdjson(msg.entries ?? msg.data);
        }
        throw Object.assign(new Error(`unknown bundle import format ${format}`), {
          code: 'teburu.invalid_argument',
          details: { format },
        });
      },
      (next) => ({ info: next.info(), snapshot: next.snapshot() }),
      (next) => {
        disposeWorkbook();
        workbook = next;
      },
    );
  },
  workbookVbaProject() {
    const project = requireWorkbook().vbaProject();
    if (!project) {
      throw Object.assign(new Error('workbook has no vbaProject.bin'), {
        code: 'teburu.not_found',
        details: {},
      });
    }
    return replaceHandle(
      () => project,
      (next) => ({ summary: next.summary() }),
      (next) => {
        disposeVbaProject();
        vbaProject = next;
      },
    );
  },
  runtimeCreate(msg: any) {
    return replaceHandle(
      () => WorkbookRuntime.fromBytes(toBytes(msg.bytes), msg.manifest, msg.options ?? null),
      (rt) => {
        if (msg.registerBuiltinWorkflows !== false) registerBuiltinWorkflows(rt);
        return {
          state: rt.sessionState(),
          manifestJson: rt.manifestJson(),
          dateSystem: rt.dateSystem(),
          workflows: rt.workflows(),
        };
      },
      (rt) => {
        disposeRuntime();
        runtime = rt;
      },
    );
  },
  runtimeFromBundle(msg: any) {
    const manifest = msg.manifest;
    const options = msg.options ?? null;
    const format = msg.format ?? 'json';
    return replaceHandle(
      () => {
        if (format === 'json') {
          const json =
            typeof msg.data === 'string' ? msg.data : new TextDecoder().decode(toBytes(msg.data));
          return WorkbookRuntime.fromBundleJson(json, manifest, options);
        }
        if (format === 'zip') {
          return WorkbookRuntime.fromBundleZip(toBytes(msg.data), manifest, options);
        }
        if (format === 'jsonBytes') {
          return WorkbookRuntime.fromBundleBytes(toBytes(msg.data), 'json', manifest, options);
        }
        throw Object.assign(new Error(`unknown runtime bundle format ${format}`), {
          code: 'teburu.invalid_argument',
          details: { format },
        });
      },
      (rt) => {
        if (msg.registerBuiltinWorkflows !== false) registerBuiltinWorkflows(rt);
        return {
          state: rt.sessionState(),
          manifestJson: rt.manifestJson(),
          workflows: rt.workflows(),
        };
      },
      (rt) => {
        disposeRuntime();
        runtime = rt;
      },
    );
  },
  runtimeState() { return requireRuntime().sessionState(); },
  runtimeSnapshot() { return requireRuntime().snapshot(); },
  runtimeSummary() { return requireRuntime().summary(); },
  runtimeManifest() { return requireRuntime().manifest(); },
  runtimeSetInput(msg: any) { return requireRuntime().setInput(msg.name, msg.value); },
  runtimeSetInputs(msg: any) { return requireRuntime().setInputs(msg.inputs); },
  runtimeSetCellInput(msg: any) { return requireRuntime().setCellInput(msg.sheet, msg.cell, msg.value); },
  runtimeSetCellInputs(msg: any) { return requireRuntime().setCellInputs(msg.inputs); },
  runtimeRun() { return requireRuntime().run(); },
  runtimeRecalculate() { return requireRuntime().recalculate(); },
  runtimeOutputs() { return requireRuntime().readOutputs(); },
  runtimeOutput(msg: any) { return requireRuntime().output(msg.name); },
  runtimeValidate(msg: any) { return requireRuntime().validate(msg.options ?? null); },
  runtimeExplainError(msg: any) { return requireRuntime().explainError(msg.sheet, msg.cell); },
  runtimeExplainOutput(msg: any) { return requireRuntime().explainOutput(msg.output); },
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
  runtimeRunWorkflow(msg: any) { return requireRuntime().runWorkflow(msg.name); },
  runtimeProvideInputs(msg: any) { return requireRuntime().provideInputs(msg.responses); },
  runtimeProvideCapabilities(msg: any) { return requireRuntime().provideCapabilityResults(msg.results); },
  runtimeDeclineInput(msg: any) { return requireRuntime().declineInput(msg.requestId); },
  runtimeDeclineCapability(msg: any) { return requireRuntime().declineCapability(msg.requestId); },
  runtimeCancel() { return requireRuntime().cancel(); },
  runtimeReset() { requireRuntime().reset(); return true; },
  runtimeExportSession() { return requireRuntime().exportSession(); },
  runtimeGraph() { return requireRuntime().graph(); },
  vbaLoad(msg: any) {
    return replaceHandle(
      () => VbaProject.parse(toBytes(msg.bytes)),
      (next) => ({ summary: next.summary() }),
      (next) => {
        disposeVbaProject();
        vbaProject = next;
      },
    );
  },
  vbaLoadFromWorkbook() {
    const project = requireWorkbook().vbaProject();
    if (!project) {
      throw Object.assign(new Error('workbook has no vbaProject.bin'), {
        code: 'teburu.not_found',
        details: {},
      });
    }
    return replaceHandle(
      () => project,
      (next) => ({ summary: next.summary() }),
      (next) => {
        disposeVbaProject();
        vbaProject = next;
      },
    );
  },
  vbaSummary() { return requireVbaProject().summary(); },
  vbaProcedures() { return requireVbaProject().procedures(); },
  vbaMacros() { return requireVbaProject().macros(); },
  vbaUdfs() { return requireVbaProject().udfs(); },
  vbaForms() { return requireVbaProject().forms(); },
  vbaEventProcedures() { return requireVbaProject().eventProcedures(); },
  vbaWarnings() { return requireVbaProject().warnings(); },
  vbaCreateSession(msg: any) {
    return replaceHandle(
      () => requireVbaProject().createSession(msg.options ?? null),
      (next) => ({ state: next.state(), report: next.report() }),
      (next) => {
        disposeVbaSession();
        vbaSession = next;
      },
    );
  },
  vbaRunMacro(msg: any) { return requireVbaSession().runMacro(msg.procedure, msg.args ?? null); },
  vbaInvoke(msg: any) { return requireVbaSession().invoke(msg.procedure, msg.args ?? null); },
  vbaTriggerEvent(msg: any) { return requireVbaSession().triggerEvent(msg.event, msg.args ?? null); },
  vbaResume(msg: any) { return requireVbaSession().resume(msg.reply); },
  vbaProvideInput(msg: any) { return requireVbaSession().provideInput(msg.requestId, msg.value); },
  vbaProvideMessage(msg: any) { return requireVbaSession().provideMessage(msg.requestId, msg.button); },
  vbaProvideCapability(msg: any) { return requireVbaSession().provideCapability(msg.requestId, msg.result); },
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

async function dispatch(message: any): Promise<any> {
  const { id, op, ...rest } = message ?? {};
  if (typeof op !== 'string') {
    throw Object.assign(new Error('worker request missing string `op`'), {
      code: 'teburu.invalid_argument',
      details: {},
    });
  }
  if (!Object.hasOwn(ops, op)) {
    throw Object.assign(new Error(`unknown worker op ${op}`), {
      code: 'teburu.invalid_argument',
      details: { op },
    });
  }
  if (op !== 'init' && !initialized) {
    if (initPromise) {
      await initPromise;
    } else {
      throw Object.assign(new Error('worker not initialized; call op "init" first'), {
        code: 'teburu.invalid_state',
        details: { resource: 'wasm' },
      });
    }
  }
  return ops[op](rest);
}

async function setupWorkerPort(): Promise<WorkerPort | null> {
  if (typeof process !== 'undefined' && process.versions?.node) {
    const workerThreads = await import('node:worker_threads');
    if (workerThreads.parentPort) {
      return {
        post(message, transfer) {
          if (transfer) workerThreads.parentPort!.postMessage(message, transfer as any);
          else workerThreads.parentPort!.postMessage(message);
        },
        listen(onMessage) {
          workerThreads.parentPort!.on('message', (data) => onMessage(data));
        },
      };
    }
  }
  if (typeof self !== 'undefined') {
    const scope = self as unknown as {
      postMessage?: (message: unknown, transfer?: Transferable[]) => void;
      onmessage?: ((event: { data: any }) => void) | null;
    };
    if (typeof scope.postMessage === 'function') {
      return {
        post(message, transfer) {
          if (transfer) scope.postMessage!(message, transfer);
          else scope.postMessage!(message);
        },
        listen(onMessage) {
          scope.onmessage = (event) => onMessage(event.data);
        },
      };
    }
  }
  return null;
}

const activePort = await setupWorkerPort();
if (activePort) {
  activePort.listen((message: any) => {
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
