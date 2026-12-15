// Typed public surface for @teburu/wasm.
//
// The runtime JavaScript glue, wasm module, and generated `pkg/teburu_wasm.d.ts`
// are produced by wasm-pack/wasm-bindgen from crates/teburu-wasm. This file
// documents the versioned DTOs and narrows the generated `any` boundaries for
// TypeScript consumers without hand-editing generated files.

/** Stable structured error thrown by every fallible export. */
export interface TeburuError extends Error {
  name: 'TeburuError';
  /** Stable machine-readable code, e.g. `teburu.ooxml`, `teburu.runtime.invalid_state`. */
  code: string;
  /** Structured JSON-compatible diagnostic metadata. */
  details: Record<string, unknown>;
}

export type JsonPrimitive = string | number | boolean | null;
export type JsonValue = JsonPrimitive | JsonValue[] | { [key: string]: JsonValue };

/** Canonical typed host/Excel boundary value (runtime-v1). */
export type InputValueDto =
  | { kind: 'empty' }
  | { kind: 'number'; value: number }
  | { kind: 'integer'; value: number }
  | { kind: 'bool'; value: boolean }
  | { kind: 'text'; value: string }
  | { kind: 'date'; year: number; month: number; day: number }
  | {
      kind: 'date_time';
      year: number;
      month: number;
      day: number;
      hour: number;
      minute: number;
      second: number;
      nanosecond: number;
    }
  | { kind: 'error'; value: string }
  | { kind: 'matrix'; rows: number; cols: number; values: InputValueDto[] }
  | { kind: 'form'; fields: Record<string, InputValueDto> }
  | { kind: 'blob'; name: string; media_type: string | null; data_base64: string };

/** Canonical typed output value (runtime-v1); Excel errors are data. */
export type OutputValueDto =
  | { kind: 'empty' }
  | { kind: 'number'; value: number }
  | { kind: 'integer'; value: number }
  | { kind: 'bool'; value: boolean }
  | { kind: 'text'; value: string }
  | { kind: 'date'; year: number; month: number; day: number }
  | {
      kind: 'date_time';
      year: number;
      month: number;
      day: number;
      hour: number;
      minute: number;
      second: number;
      nanosecond: number;
    }
  | { kind: 'error'; value: string }
  | { kind: 'matrix'; rows: number; cols: number; values: OutputValueDto[] };

/** Primitive, matrix, or typed-envelope host input accepted by facade methods. */
export type HostInput =
  | null
  | boolean
  | number
  | string
  | HostInput[]
  | InputValueDto
  | { year: number; month: number; day: number; hour?: number; minute?: number; second?: number };

export type BindingTypeDto =
  | { kind: 'number' }
  | { kind: 'integer' }
  | { kind: 'bool' }
  | { kind: 'text' }
  | { kind: 'date' }
  | { kind: 'any' }
  | { kind: 'matrix'; element: BindingTypeDto };

export type BindingShapeDto =
  | { kind: 'scalar' }
  | { kind: 'matrix'; rows: number | null; cols: number | null };

export interface BindingConstraintsDto {
  min: number | null;
  max: number | null;
  min_length: number | null;
  max_length: number | null;
  allowed_values: string[];
}

export type BindingTargetDto =
  | { kind: 'cell'; sheet: string; cell: string }
  | { kind: 'range'; sheet: string; range: string }
  | { kind: 'defined_name'; name: string; sheet: string | null }
  | { kind: 'table_region'; table: string; region: 'all' | 'data' | 'headers' | 'totals' }
  | { kind: 'spill'; sheet: string; anchor: string }
  | { kind: 'workflow_argument'; workflow: string; parameter: string; position: number | null }
  | { kind: 'procedure_argument'; procedure: string; parameter: string; position: number | null }
  | { kind: 'prompt_field'; name: string; title: string | null; message: string | null }
  | { kind: 'form_field'; form: string; field: string }
  | { kind: 'message_response'; name: string; title: string | null }
  | { kind: 'host_input'; name: string; capability: string | null }
  | { kind: 'file_input'; name: string; media_types: string[]; max_bytes: number | null }
  | { kind: 'workflow_return'; workflow: string }
  | { kind: 'procedure_return'; procedure: string }
  | { kind: 'message_event'; name: string };

export interface InputBindingDto {
  name: string;
  target: BindingTargetDto;
  value_type: BindingTypeDto;
  shape: BindingShapeDto;
  constraints: BindingConstraintsDto;
  default: InputValueDto | null;
  overwrite: 'reject_formulas' | 'allow_formula_overwrite';
  description: string;
}

export interface OutputBindingDto {
  name: string;
  target: BindingTargetDto;
  value_type: BindingTypeDto;
  shape: BindingShapeDto;
  constraints: BindingConstraintsDto;
  description: string;
}

export interface BindingManifestDto {
  schema: 'teburu.runtime.manifest.v1';
  schema_version: 1;
  version: 1;
  inputs: InputBindingDto[];
  outputs: OutputBindingDto[];
}

/** JS object manifests passed to facade methods may omit schema headers/defaults. */
export type BindingManifestInput = string | {
  schema?: 'teburu.runtime.manifest.v1';
  schema_version?: 1;
  version?: 1;
  inputs: Array<Partial<InputBindingDto> & Pick<InputBindingDto, 'name' | 'target' | 'value_type'>>;
  outputs: Array<Partial<OutputBindingDto> & Pick<OutputBindingDto, 'name' | 'target' | 'value_type'>>;
};

export interface BindingConstraintsInput {
  min?: number | null;
  max?: number | null;
  min_length?: number | null;
  max_length?: number | null;
  allowed_values?: string[];
}

export interface DiagnosticDto {
  code: string;
  severity: 'error' | 'warning' | 'info';
  category: string;
  message: string;
  primary: Record<string, unknown>;
  related: Record<string, unknown>[];
  notes: string[];
}

export interface GraphValueMap {
  [key: string]: JsonValue;
}

export interface GraphNode {
  id: string;
  kind: string;
  label: string;
  properties: GraphValueMap;
}

export interface GraphEdge {
  id: string;
  from: string;
  to: string;
  kind: string;
  ordinal: number;
  properties: GraphValueMap;
}

export interface GraphSnapshot {
  nodes: GraphNode[];
  edges: GraphEdge[];
  diagnostics: DiagnosticDto[];
  nodeCount: number;
  edgeCount: number;
}

export interface WorkbookCapabilities {
  hasVbaProject: boolean;
  hasExternalLinks: boolean;
  hasTables: boolean;
  hasDefinedNames: boolean;
  hasSharedFormulas: boolean;
  hasArrayFormulas: boolean;
  hasDynamicArrayFormulas: boolean;
  hasDataTableFormulas: boolean;
  hasNonWorksheetSheets: boolean;
  hasHiddenSheets: boolean;
  ooxml?: Record<string, JsonValue>;
}

export interface FidelityReport {
  opaqueFeatures: string[];
  editBlockers: string[];
  notes: string[];
  blocksEdits: boolean;
}

export interface WorkbookInfo {
  format: {
    kind: 'xlsx' | 'xlsm' | 'xltx' | 'xltm';
    namespace: 'transitional' | 'strict' | 'unknown';
    extension: string;
    workbookPart: string;
    contentType: string;
  } | null;
  revision: number;
  workbookId: string;
  f0Eligible: boolean;
  readiness: 'pass_through' | 'modified';
  capabilities: WorkbookCapabilities;
  fidelity: FidelityReport;
  diagnostics: DiagnosticDto[];
  sheetCount: number;
  cellCount: number;
  hasVbaProject: boolean;
  sheets: Array<{
    id: string;
    name: string;
    kind: string;
    visibility: string;
    cellCount: number;
  }>;
}

export interface WorkbookSnapshot {
  revision: number;
  workbookId: string;
  sheetNames: string[];
  sheetCount: number;
  cellCount: number;
  f0Eligible: boolean;
  dirty: boolean;
  readiness: 'pass_through' | 'modified';
  hasVbaProject: boolean;
  evaluated: boolean;
  evaluatedCells: number;
}

export interface CellSnapshot {
  sheet: string;
  cell: string;
  content: 'empty' | 'value' | 'formula';
  value: OutputValueDto;
  formula: string | null;
  formulaKind: string | null;
  cached: OutputValueDto | null;
}

export interface CellEditOutcome {
  applied: boolean;
  unchanged: boolean;
  revision: number;
}

export interface EmitReport {
  bytes: number;
  f0ByteIdentical: boolean;
  outputEqualsOriginal: boolean;
  passThrough: boolean;
  originalArchiveSha256: string | null;
  outputSha256: string;
  modifiedParts: Array<{
    part: string;
    kind: string;
    beforeSha256: string | null;
    afterSha256: string | null;
  }>;
  removedParts: string[];
  changedCells: string[];
  preservedOpaqueFeatures: string[];
  notes: string[];
  warnings: string[];
  vbaProjectPreserved: boolean;
  vbaProjectSha256: string | null;
  calcMetadataUpdated: boolean;
  calcChainRemoved: boolean;
  recalcMarked: boolean;
  excelAcceptanceVerified: boolean;
}

export interface LimitsOptions {
  maxArchiveBytes?: number;
  maxArchiveEntries?: number;
  maxEntryBytes?: number;
  maxUncompressedBytes?: number;
  maxXmlDepth?: number;
  maxCells?: number;
  maxFormulaDepth?: number;
  maxFormulaAstNodes?: number;
  maxArrayCells?: number;
  maxEvalSteps?: number;
  maxVbaSteps?: number;
  maxInputs?: number;
  maxInputBytes?: number;
  maxNetworkRequests?: number;
  maxNetworkRequestBytes?: number;
  maxNetworkResponseBytes?: number;
  maxFileBytes?: number;
  maxVfsTotalBytes?: number;
  maxExportBytes?: number;
}

export interface ImportOptions {
  limits?: LimitsOptions;
}

export interface CalcEnvironmentOptions {
  year?: number;
  month?: number;
  day?: number;
  hour?: number;
  minute?: number;
  second?: number;
  seed?: number;
  locale?: string;
  capabilities?: Record<string, string>;
}

export interface HostProviderCallbacks {
  onInput?: (request: InputRequestDto) => HostInput | { value: HostInput } | null | undefined;
  onCapability?: (request: CapabilityRequestDto) => CapabilityResultDto | null | undefined;
}

export interface RuntimeOptions {
  recalcMode?: 'manual' | 'auto';
  validationPolicy?: 'strict' | 'lenient';
  maxMessages?: number;
  maxWorkflowIterations?: number;
  allowDirectFormulaOverwrite?: boolean;
  lints?: 'recommended' | 'none';
  limits?: LimitsOptions;
  environment?: CalcEnvironmentOptions;
  prefilledInputs?: Record<string, HostInput>;
  prefilledCapabilities?: Record<string, CapabilityResultDto>;
  hostProvider?: HostProviderCallbacks;
}

export interface InputSpecDto {
  name: string;
  kind:
    | { kind: 'typed_value' }
    | { kind: 'prompt'; title: string | null; message: string }
    | {
        kind: 'message_button';
        message: string;
        title: string | null;
        buttons: Array<{ id: string; label: string }>;
        icon: 'none' | 'information' | 'warning' | 'error' | 'question';
        default_button: string | null;
      }
    | { kind: 'form'; form: FormSpecDto }
    | { kind: 'form_field'; field: FormFieldSpecDto }
    | { kind: 'file_blob'; media_types: string[]; max_bytes: number | null };
  value_type: BindingTypeDto;
  shape: BindingShapeDto;
  constraints: BindingConstraintsDto;
  default: InputValueDto | null;
  required: boolean;
  description: string;
}

export interface FormFieldSpecDto {
  name: string;
  label: string;
  value_type: BindingTypeDto;
  shape: BindingShapeDto;
  constraints: BindingConstraintsDto;
  required: boolean;
  default: InputValueDto | null;
  options: string[];
  multiline: boolean;
  description: string;
}

export interface FormSpecDto {
  title: string;
  description: string;
  fields: FormFieldSpecDto[];
  submit_label: string;
  cancel_label: string;
}

export interface MessageEventDto {
  title: string | null;
  text: string;
  buttons: Array<{ id: string; label: string }>;
  icon: 'none' | 'information' | 'warning' | 'error' | 'question';
  severity: 'error' | 'warning' | 'info';
  render_hint: string | null;
}

export interface InputRequestDto {
  id: string;
  spec: InputSpecDto;
  origin: string | null;
}

export interface CapabilityPolicyDto {
  allowlist: string[];
  require_consent: boolean;
  max_bytes: number | null;
  timeout_ms: number | null;
  allow_redirects: boolean;
}

export type CapabilityKindDto =
  | { kind: 'vfs'; operation: Record<string, unknown> }
  | { kind: 'http'; request: Record<string, unknown> }
  | { kind: 'environment_lookup'; name: string }
  | { kind: 'clipboard'; operation: Record<string, unknown> }
  | { kind: 'host_object'; class: string; arguments: InputValueDto[] }
  | { kind: 'external_data'; source: string; query: string | null }
  | { kind: 'custom'; name: string; parameters: Record<string, string> };

export interface CapabilityRequestDto {
  id: string;
  kind: CapabilityKindDto;
  policy: CapabilityPolicyDto;
  description: string;
  origin: string | null;
}

export type CapabilityResultDto =
  | { kind: 'vfs'; result: Record<string, unknown> }
  | { kind: 'http'; response: { status: number; headers: Record<string, string>; body_base64: string; final_url: string | null } }
  | { kind: 'environment_lookup'; value: string | null }
  | { kind: 'clipboard'; text: string | null; bytes_base64: string | null }
  | { kind: 'host_object'; handle: string; properties: Record<string, string> }
  | { kind: 'external_data'; payload_base64: string }
  | { kind: 'custom'; value: InputValueDto }
  | { kind: 'denied'; reason: string }
  | { kind: 'failed'; message: string }
  | { kind: 'timeout'; message: string };

export interface InputResponseDto {
  id: string;
  value: InputValueDto;
}

export interface RunOutcome {
  state: 'ready' | 'input_required' | 'capability_required' | 'completed' | 'failed';
  pendingInputs: InputRequestDto[];
  pendingCapabilities: CapabilityRequestDto[];
  messages: MessageEventDto[];
  workflowOutputs: Record<string, OutputValueDto>;
  diagnostics: DiagnosticDto[];
  waiting: boolean;
  completed: boolean;
  failed: boolean;
}

export interface WorkflowStepContext {
  inputs: Record<string, InputValueDto>;
  capabilities: Record<string, CapabilityResultDto>;
  declined: string[];
}

export interface WorkflowStepDescriptor {
  kind: 'suspend' | 'request' | 'completed' | 'failed';
  inputs?: InputRequestDto[];
  capabilities?: CapabilityRequestDto[];
  messages?: Array<MessageEventDto | { text: string; title?: string | null; severity?: 'error' | 'warning' | 'info' }>;
  outputs?: Record<string, OutputValueDto | HostInput>;
  code?: string;
  message?: string;
}

export interface RecalcSummary {
  evaluated: number;
  changed: number;
  errorCells: number;
  state: string;
  generation: number;
  workingRevision: number;
  outputs: Record<string, OutputValueDto>;
  diagnostics: DiagnosticDto[];
}

export interface ValidationOptions {
  mode?: 'full' | 'static' | 'static_only';
  policy?: 'strict' | 'lenient';
  lints?: 'recommended' | 'none';
}

export interface ValidationReportDto {
  schema: 'teburu.runtime.validation.v1';
  schema_version: 1;
  mode: 'static_only' | 'full';
  policy: 'strict' | 'lenient';
  ok: boolean;
  outputs_allowed: boolean;
  exit_code: number;
  diagnostics: DiagnosticDto[];
  summary: Record<string, number>;
  error_analysis: Record<string, unknown> | null;
  pending_inputs: InputRequestDto[];
  pending_capabilities: CapabilityRequestDto[];
}

export interface SessionSnapshotDto {
  schema: 'teburu.runtime.session-snapshot.v1';
  schema_version: 1;
  state: string;
  base_revision: number;
  working_revision: number;
  recalc_generation: number;
  dirty: boolean;
  inputs: Record<string, InputValueDto>;
  direct_inputs: Array<{ sheet_id: string; cell: string; value: InputValueDto }>;
  outputs: Record<string, OutputValueDto> | null;
  pending_inputs: InputRequestDto[];
  pending_capabilities: CapabilityRequestDto[];
  messages: MessageEventDto[];
  workflow_outputs: Record<string, OutputValueDto>;
  diagnostics: DiagnosticDto[];
  error_analysis: Record<string, unknown> | null;
}

export interface BatchOutcome {
  applied: number;
  unchanged: number;
  workingRevision: number;
}

export interface EmitOptionsVba {
  maxSteps?: number;
  maxCallDepth?: number;
  maxArrayCells?: number;
  maxStringBytes?: number;
  maxCollectionItems?: number;
  maxObjects?: number;
}

export interface VbaHostOptions {
  nowSerial?: number;
  timerSeconds?: number;
  locale?: string;
  codePage?: number;
  rngSeed?: number;
  environment?: Record<string, string>;
  inputs?: string[];
  messageResponses?: number[];
  acceptMessages?: boolean;
  deferInputs?: boolean;
  deferMessages?: boolean;
  deferForms?: boolean;
  deferHttp?: boolean;
  deferPickers?: boolean;
  vfs?: { defaultMount?: boolean; readOnly?: boolean; files?: Record<string, string> };
  clipboard?: { text?: string; bytesBase64?: string };
  pickers?: string[][];
  forms?: Array<{ values: Record<string, string>; cancelled?: boolean }>;
  http?: {
    allowedDomains?: string[];
    requireConsent?: boolean;
    allowPrivateNetwork?: boolean;
    defaultResponse?: { method: string; url: string; status?: number; headers?: Record<string, string>; body?: string; timeoutMs?: number; fail?: string };
    routes?: Array<{ method: string; url: string; status?: number; headers?: Record<string, string>; body?: string; timeoutMs?: number; fail?: string }>;
  };
  externalObjects?: Record<string, Record<string, string>>;
  externalData?: Record<string, string>;
}

export interface VbaSessionOptions {
  password?: string;
  limits?: EmitOptionsVba;
  host?: VbaHostOptions;
  enableObjectModel?: boolean;
  enableDefaultFactories?: boolean;
  initEventsEnabled?: boolean;
  eventMaxDepth?: number;
  eventMaxHandlers?: number;
  maxResumes?: number;
  onInput?: (request: { prompt: string; title: string; defaultValue: string; kind: number }) => string | null | undefined;
  onMessage?: (message: { prompt: string; title: string; buttons: number; kind: number }) => number | null | undefined;
  onCapability?: (request: Record<string, unknown>) => Record<string, unknown> | null | undefined;
}

/** Opaque wasm-bindgen `Workbook` handle. Always call `free()` (or use `using`). */
export declare class Workbook {
  constructor(bytes: Uint8Array, options?: ImportOptions | null);
  static import(bytes: Uint8Array, options?: ImportOptions | null): Workbook;
  static fromBytes(bytes: Uint8Array, options?: ImportOptions | null): Workbook;
  static fromBundleJson(json: string): Workbook;
  static fromBundleZip(bytes: Uint8Array): Workbook;
  static fromBundleBytes(bytes: Uint8Array, format?: 'json' | 'zip' | null): Workbook;
  static fromBundleNdjson(entries: Record<string, Uint8Array | number[] | string>): Workbook;
  free(): void;
  [Symbol.dispose](): void;
  info(): WorkbookInfo;
  capabilities(): WorkbookCapabilities;
  fidelity(): FidelityReport;
  warnings(): DiagnosticDto[];
  diagnostics(): DiagnosticDto[];
  isF0Eligible(): boolean;
  revision(): number;
  sheetNames(): string[];
  snapshot(): WorkbookSnapshot;
  cell(sheet: string, cell: string): CellSnapshot;
  getValue(sheet: string, cell: string): OutputValueDto;
  getFormula(sheet: string, cell: string): string | undefined;
  setValue(sheet: string, cell: string, value: HostInput): CellEditOutcome;
  setFormula(sheet: string, cell: string, formula: string): CellEditOutcome;
  clearCell(sheet: string, cell: string): CellEditOutcome;
  recalculate(options?: { environment?: CalcEnvironmentOptions } | null): { evaluatedCells: number; spills: number; diagnostics: DiagnosticDto[] };
  computedValue(sheet: string, cell: string): OutputValueDto;
  graph(): GraphSnapshot;
  nodes(): GraphNode[];
  edges(): GraphEdge[];
  nodeById(id: string): GraphNode | null;
  cellNode(sheet: string, cell: string): GraphNode | null;
  directPrecedents(id: string): string[];
  directDependents(id: string): string[];
  transitivePrecedents(id: string): string[];
  transitiveDependents(id: string): string[];
  impactSet(ids: string[]): string[];
  cycles(): string[][];
  topologicalOrder(): string[];
  exportBundleJson(): string;
  exportBundleJsonBytes(): Uint8Array;
  exportBundleZip(): Uint8Array;
  exportBundleBytes(format?: 'json' | 'zip' | null): Uint8Array;
  exportBundleNdjson(): Record<string, Uint8Array>;
  exportGraphOnlyJson(): string;
  emitWorkbook(): Uint8Array;
  emit(): Uint8Array;
  emissionReport(): EmitReport | null;
  runtime(manifest: BindingManifestInput, options?: RuntimeOptions | null): WorkbookRuntime;
  vbaProject(): VbaProject | undefined;
}

/** Opaque wasm-bindgen `WorkbookRuntime` handle. Always call `free()` (or use `using`). */
export declare class WorkbookRuntime {
  private constructor();
  static fromBytes(bytes: Uint8Array, manifest: BindingManifestInput, options?: RuntimeOptions | null): WorkbookRuntime;
  static fromBundleJson(json: string, manifest: BindingManifestInput, options?: RuntimeOptions | null): WorkbookRuntime;
  static fromBundleZip(bytes: Uint8Array, manifest: BindingManifestInput, options?: RuntimeOptions | null): WorkbookRuntime;
  static fromBundleBytes(bytes: Uint8Array, format: string | null | undefined, manifest: BindingManifestInput, options?: RuntimeOptions | null): WorkbookRuntime;
  free(): void;
  [Symbol.dispose](): void;
  registerWorkflow(
    name: string,
    declaredInputs: InputSpecDto[],
    stepFn: (context: WorkflowStepContext) => WorkflowStepDescriptor,
  ): void;
  workflows(): string[];
  sessionState(): 'ready' | 'input_required' | 'capability_required' | 'completed' | 'failed';
  manifestJson(): string;
  manifest(): BindingManifestDto;
  manifestDiagnostics(): DiagnosticDto[];
  dateSystem(): '1900' | '1904';
  setInput(name: string, value: HostInput): BatchOutcome;
  setInputs(inputs: Record<string, HostInput>): BatchOutcome;
  setCellInputs(inputs: Array<{ sheet: string; cell: string; value: HostInput }>): BatchOutcome;
  setCellInput(sheet: string, cell: string, value: HostInput): BatchOutcome;
  applyInputDefaults(): BatchOutcome;
  revertInput(name: string): boolean;
  prefillInput(key: string, value: HostInput): void;
  prefillCapability(key: string, result: CapabilityResultDto): void;
  run(): RecalcSummary;
  recalculate(): RecalcSummary;
  output(name: string): OutputValueDto;
  readOutput(name: string): OutputValueDto;
  readOutputs(): Record<string, OutputValueDto>;
  outputMetadata(name: string): { fresh: boolean; recalcGeneration: number; workingRevision: number };
  workflowOutputs(): Record<string, OutputValueDto>;
  pendingInputs(): InputRequestDto[];
  pendingForms(): InputRequestDto[];
  pendingCapabilities(): CapabilityRequestDto[];
  messages(): MessageEventDto[];
  sessionDiagnostics(): DiagnosticDto[];
  runWorkflow(name: string): RunOutcome;
  provideInputs(responses: InputResponseDto[] | Record<string, HostInput>): RunOutcome;
  provideInput(id: string, value: HostInput): RunOutcome;
  provideCapabilityResults(results: Array<{ id: string; result: CapabilityResultDto }> | Record<string, CapabilityResultDto>): RunOutcome;
  provideCapabilityResult(id: string, result: CapabilityResultDto): RunOutcome;
  declineInput(id: string): RunOutcome;
  declineCapability(id: string): RunOutcome;
  cancel(): RunOutcome;
  reset(): void;
  validate(options?: ValidationOptions | null): ValidationReportDto;
  explainError(sheet: string, cell: string): Record<string, unknown> | null;
  explainOutput(output: string): Record<string, unknown> | null;
  errorAnalysis(): Record<string, unknown> | null;
  inputToOutputDependencies(): Record<string, string[]>;
  outputsAffectedByInput(input: string): string[];
  errorToAffectedOutputs(): Record<string, string[]>;
  graph(): { nodes: GraphNode[]; edges: GraphEdge[]; nodeCount: number; edgeCount: number };
  snapshot(): SessionSnapshotDto;
  snapshotJson(): string;
  exportSession(): Record<string, unknown>;
  exportSessionJson(): string;
  summary(): Record<string, unknown>;
  summaryJson(): string;
}

export interface VbaProcedureSummary {
  module: string;
  moduleKind: string;
  name: string;
  kind: string;
  visibility: string;
  isDefault: boolean;
  isStatic: boolean;
  isEvent: boolean;
  isUdf: boolean;
  isMacro: boolean;
  returnType: string | null;
  parameters: Array<{
    name: string;
    passMode: string | null;
    optional: boolean;
    paramArray: boolean;
    isArray: boolean;
    typeName: string | null;
  }>;
}

export interface VbaProjectSummary {
  name: string | null;
  protected: boolean;
  executable: boolean;
  modules: Array<{ name: string; kind: string; streamName: string; readOnly: boolean; private: boolean; procedureCount: number }>;
  warningCount: number;
  referenceCount: number;
  codepage: number;
  programParsed: boolean;
  programError: string | null;
}

export interface VbaExecutionReport {
  state: 'ready' | 'input_required' | 'completed' | 'failed' | 'cancelled';
  result: { type: string; value: JsonValue } | null;
  error: { code: string; message: string; vbaNumber: number | null; catchable: boolean } | null;
  steps: number;
  resumes: number;
  pending: Record<string, unknown> | null;
  events: Array<Record<string, unknown>>;
  messages: Array<Record<string, unknown>>;
  fileEffects: Array<{ kind: string; path: string; source: string | null; bytes: number }>;
  networkEffects: Array<Record<string, unknown>>;
  diagnosticCode: string | null;
  completed?: boolean;
  waiting?: boolean;
  failed?: boolean;
  eventReport?: { event: string; handlers: string[]; cancelled: boolean; skippedReason: string | null };
}

export type VbaArgument =
  | null
  | boolean
  | number
  | string
  | VbaArgument[]
  | { type: string; value?: JsonValue };

/** Opaque wasm-bindgen `VbaProject` handle (read-only). */
export declare class VbaProject {
  private constructor();
  static parse(bytes: Uint8Array): VbaProject;
  static fromWorkbookBytes(bytes: Uint8Array): VbaProject;
  free(): void;
  [Symbol.dispose](): void;
  summary(): VbaProjectSummary;
  metadata(): Record<string, unknown>;
  modules(): Array<Record<string, unknown>>;
  procedures(): VbaProcedureSummary[];
  macros(): Array<{ module: string; name: string; kind: string; visibility: string }>;
  udfs(): Array<{ module: string; name: string; kind: string; visibility: string }>;
  eventProcedures(): Array<{ module: string; moduleKind: string; name: string; objectName: string; eventName: string }>;
  forms(): Array<{ name: string; spec: Record<string, unknown>; controls: Array<Record<string, unknown>> }>;
  warnings(): Array<{ code: string; message: string; offset: number | null }>;
  isProtected(): boolean;
  isExecutable(): boolean;
  verifyPassword(password: string): boolean;
  createSession(options?: VbaSessionOptions | null): VbaSession;
  runMacro(procedure: string, args?: VbaArgument[] | null, options?: VbaSessionOptions | null): VbaExecutionReport;
  runEvent(event: string | Record<string, unknown>, args?: VbaArgument[] | null, options?: VbaSessionOptions | null): VbaExecutionReport;
}

/** Opaque wasm-bindgen `VbaSession` handle (resumable, explicit invocation only). */
export declare class VbaSession {
  private constructor();
  free(): void;
  [Symbol.dispose](): void;
  runMacro(procedure: string, args?: VbaArgument[] | null): VbaExecutionReport;
  invoke(procedure: string, args?: VbaArgument[] | null): VbaExecutionReport;
  start(procedure: string, args?: VbaArgument[] | null): VbaExecutionReport;
  triggerEvent(event: string | Record<string, unknown>, args?: VbaArgument[] | null): VbaExecutionReport;
  resume(reply: Record<string, unknown>): VbaExecutionReport;
  provideInput(requestId: string, value: string): VbaExecutionReport;
  provideMessage(requestId: string, button: number): VbaExecutionReport;
  provideCapability(requestId: string, result: Record<string, unknown>): VbaExecutionReport;
  decline(): VbaExecutionReport;
  cancelPending(): VbaExecutionReport;
  timeout(): VbaExecutionReport;
  cancel(): void;
  reset(): void;
  state(): string;
  pending(): Record<string, unknown> | null;
  report(): VbaExecutionReport;
  events(): Array<Record<string, unknown>>;
  messages(): Array<Record<string, unknown>>;
  fileEffects(): Array<{ kind: string; path: string; source: string | null; bytes: number }>;
  networkEffects(): Array<Record<string, unknown>>;
  stepsUsed(): number;
  journalLen(): number;
  setEventsEnabled(enabled: boolean): void;
  eventsEnabled(): boolean;
}

export interface SchemaInfo {
  version: string;
  manifestSchema: string;
  runtimeSchemaVersion: number;
  bundleSchema: string;
  bundleSchemaVersion: number;
  requestProtocolVersion: number;
}

export declare const VERSION: () => string;
export declare function initPanicHook(): void;
export declare function parseManifest(manifest: BindingManifestInput): BindingManifestDto;
export declare function encodeManifestJson(manifest: BindingManifestInput): string;
export declare function schemaInfo(): SchemaInfo;

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;
export interface InitOutput {
  readonly memory: WebAssembly.Memory;
  [key: string]: unknown;
}
export declare function initSync(module: { module: InitInput } | InitInput): InitOutput;
export default function __wbg_init(
  module_or_path?: { module_or_path: InitInput | Promise<InitInput> } | InitInput | Promise<InitInput>,
): Promise<InitOutput>;
