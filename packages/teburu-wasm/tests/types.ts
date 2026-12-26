// Compile-only typed API smoke test; run with `bun run typecheck`.
import init, {
  VERSION,
  Workbook,
  WorkbookRuntime,
  VbaProject,
  VbaSession,
  encodeManifestJson,
  parseManifest,
  schemaInfo,
  type BindingManifestDto,
  type BindingManifestInput,
  type CapabilityResultDto,
  type InputRequestDto,
  type OutputValueDto,
  type TeburuError,
  type ValidationReportDto,
  type VbaExecutionReport,
  type WorkflowStepDescriptor,
} from '@teburu/wasm';

async function main(): Promise<void> {
  const wasmUrl = new URL('../pkg/teburu_wasm_bg.wasm', import.meta.url);
  await init({ module_or_path: wasmUrl });
  const version: string = VERSION();
  const schema = schemaInfo();
  const schemaVersion: number = schema.runtimeSchemaVersion;

  const manifestInput: BindingManifestInput = {
    inputs: [{
      name: 'quantity',
      target: { kind: 'cell', sheet: 'Sheet1', cell: 'A1' },
      value_type: { kind: 'number' },
    }],
    outputs: [{
      name: 'total',
      target: { kind: 'cell', sheet: 'Sheet1', cell: 'A3' },
      value_type: { kind: 'number' },
    }],
  };
  const manifest: BindingManifestDto = parseManifest(manifestInput);
  const manifestJson: string = encodeManifestJson(manifest);

  const bytes = new Uint8Array([0x50, 0x4b, 0x03, 0x04]);
  try {
    const workbook: Workbook = Workbook.import(bytes, { limits: { maxCells: 1000 } });
    const runtime: WorkbookRuntime = workbook.runtime(manifestJson);
    const inputRequest: InputRequestDto | undefined = runtime.pendingInputs()[0];
    if (inputRequest) {
      const id: string = inputRequest.id;
      const step: WorkflowStepDescriptor = {
        kind: 'suspend',
        inputs: [{ id: 'ask', spec: {
          name: 'ask',
          kind: { kind: 'prompt', title: null, message: 'hi' },
          value_type: { kind: 'text' },
          shape: { kind: 'scalar' },
          constraints: { min: null, max: null, min_length: null, max_length: null, allowed_values: [] },
          default: null,
          required: true,
          description: '',
        }, origin: null }],
      };
      runtime.registerWorkflow('typed', [], (_context) => step);
      runtime.provideInput(id, 'Ada');
      const result: OutputValueDto = runtime.output('total');
      const report: ValidationReportDto = runtime.validate({ mode: 'full', policy: 'lenient' });
      void result;
      void report;
    }
    const output: Record<string, OutputValueDto> = runtime.readOutputs();
    runtime.setInputs([['quantity', 2], ['price', 3]]);
    const capability: CapabilityResultDto = { kind: 'environment_lookup', value: 'prod' };
    runtime.provideCapabilityResults({ cap: capability });
    const bytesOut: Uint8Array = workbook.emitWorkbook();
    workbook.setValue('Sheet1', 'A1', 42);
    workbook.setValue('Sheet1', 'A1', { year: 2026, month: 1, day: 1 });
    workbook.setValue('Sheet1', 'A1', { kind: 'text', value: 'ok' });
    // @ts-expect-error Workbook.setValue rejects matrices at runtime
    workbook.setValue('Sheet1', 'A1', [[1, 2]]);
    // @ts-expect-error Workbook.setValue rejects matrix envelopes at runtime
    workbook.setValue('Sheet1', 'A1', { kind: 'matrix', rows: 1, cols: 1, values: [] });
    // @ts-expect-error Workbook.setValue rejects form envelopes at runtime
    workbook.setValue('Sheet1', 'A1', { kind: 'form', fields: {} });
    // @ts-expect-error Workbook.setValue rejects blob envelopes at runtime
    workbook.setValue('Sheet1', 'A1', { kind: 'blob', name: 'a', media_type: null, data_base64: '' });
    const ndjsonFromViews: Workbook = Workbook.fromBundleNdjson({
      'manifest.json': new DataView(new ArrayBuffer(2)),
      'nodes.ndjson': new ArrayBuffer(0),
    });
    ndjsonFromViews.free();
    const bundle: string = workbook.exportBundleJson();
    const restored: Workbook = Workbook.fromBundleJson(bundle);
    using _scopedWorkbook = restored;
    void bytesOut;
    void output;
    runtime.free();
    workbook.free();
  } catch (error) {
    const teburuError = error as TeburuError;
    const code: string = teburuError.code;
    const details: Record<string, unknown> = teburuError.details;
    void code;
    void details;
  }

  const project: VbaProject = VbaProject.parse(bytes);
  const session: VbaSession = project.createSession({
    host: { deferInputs: true, environment: { MODE: 'prod' }, vfs: { files: {} } },
    onInput: () => 'Ada',
  });
  const vbaReport: VbaExecutionReport = session.runMacro('Ask', [1, 'x']);
  const vbaState: VbaExecutionReport['state'] = session.state();
  const vbaVersion: number = Number(version) + schemaVersion;
  void vbaReport;
  void vbaState;
  void vbaVersion;
  session.free();
  project.free();
}

void main;
