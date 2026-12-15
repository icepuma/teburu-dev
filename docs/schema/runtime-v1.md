# Teburu Runtime Wire Schemas — `runtime-v1`

- **Status:** Normative for runtime manifest, input/capability protocol, session, and validation JSON documents (schema family versions `1`).
- **Implementation:** `crates/teburu-wire/src/runtime` (`teburu_wire::runtime`), with domain types in `crates/teburu-runtime` and facade helpers in `crates/teburu`.
- **Related:** [ADR-0009](../adr/0009-input-and-capability-api.md), [ADR-0011](../adr/0011-export-import-only.md), [ADR-0015](../adr/0015-foundation-crates-and-module-ownership.md), [ADR-0021](../adr/0021-workbook-runtime-sessions-and-bindings.md), [bundle-v1.md](./bundle-v1.md), [graph-v1.md](./graph-v1.md), [binding-manifest.schema.json](./binding-manifest.schema.json), [input-request.schema.json](./input-request.schema.json).
- **Storage scope:** These are pure export/import values owned by the host application. There is no database, storage adapter, ORM, SQL DDL, or persistence client in this schema family (ADR-0011). Bindings and sessions are stored beside app data, never inside the workbook package or `WorkbookBundle`.

---

## 1. Schema identifiers and versioning

| Schema identifier | Constant | Document |
|---|---|---|
| `teburu.runtime.manifest.v1` | `MANIFEST_SCHEMA_ID`, `MANIFEST_SCHEMA_VERSION = 1` | Binding manifest (`BindingManifestDto`) |
| `teburu.runtime.protocol.v1` | `PROTOCOL_SCHEMA_ID` | Standalone protocol envelope (`InputSpec`, `InputRequest`, `InputResponse`, `CapabilityRequest`, `CapabilityResult`, `MessageEvent`, `FormSpec`) |
| `teburu.runtime.input-value.v1` | `INPUT_VALUE_SCHEMA_ID` | Standalone `InputValue` envelope |
| `teburu.runtime.output-value.v1` | `OUTPUT_VALUE_SCHEMA_ID` | Standalone `OutputValue` envelope |
| `teburu.runtime.inputs.v1` | `INPUTS_SCHEMA_ID` | Named + direct-cell input-values document (`InputValuesDocumentDto`) |
| `teburu.runtime.session-export.v1` | `SESSION_EXPORT_SCHEMA_ID` | `SessionExportDto` |
| `teburu.runtime.session-snapshot.v1` | `SESSION_SNAPSHOT_SCHEMA_ID` | `SessionSnapshotDto` (reproducible observable session state) |
| `teburu.runtime.session-summary.v1` | `SESSION_SUMMARY_SCHEMA_ID` | `SessionSummaryDto` |
| `teburu.runtime.validation.v1` | `VALIDATION_SCHEMA_ID` | `ValidationReportDto` |
| `teburu.runtime.diagnostics.v1` | `DIAGNOSTICS_SCHEMA_ID` | `DiagnosticsDocumentDto` |
| `teburu.runtime.error-analysis.v1` | `ERROR_ANALYSIS_SCHEMA_ID` | Versioned envelope with `ErrorAnalysisDto` payload |
| `teburu.runtime.error-explanation.v1` | `ERROR_EXPLANATION_SCHEMA_ID` | Versioned envelope with `ErrorExplanationDto` payload |

All current documents use `RUNTIME_SCHEMA_VERSION = 1` for their `schema_version` field. The binding manifest additionally carries `"version": 1` matching `teburu_runtime::BINDING_MANIFEST_VERSION`.

### 1.1 Canonical encoding

Canonical output is produced through `teburu_wire::json::to_canonical_string_exact`:

- Compact UTF-8 JSON, no insignificant whitespace, no trailing newline.
- Object keys sorted by UTF-8 byte order (`serde_json::Map` backed by `BTreeMap`).
- Finite IEEE-754 numbers only (`NaN`/`±Infinity` rejected). Floating zero is emitted as `0.0` and negative zero is normalized to `0.0`; integer zero is `0`.
- UTF-8 strings with standard RFC 8259 escaping by `serde_json`.
- Strict standard padded Base64 (RFC 4648) for embedded bytes: `InputValue::Blob.data_base64`, `VfsOperation::Write.data_base64`, `HttpRequestSpec.body_base64`, `VfsResult::Data.data_base64`, `HttpResponse.body_base64`, `CapabilityResult::Clipboard.bytes_base64`, `CapabilityResult::ExternalData.payload_base64`.
- No trailing newline for single-document JSON; CLI writes one trailing `\n` on stdout.

Equal logical values always produce identical canonical bytes regardless of input key order or number spelling. Duplicate JSON object keys follow `serde_json` semantics (last value wins); structural DTOs deny unknown fields (`#[serde(deny_unknown_fields)]`) and unknown enum tags.

### 1.2 Fail-closed decoding and limits

- Decoding uses `teburu_wire::json` (`parse_str`/`parse_bytes`) with configurable `RuntimeWireLimits { json: JsonLimits, base64: Base64Limits }`; defaults are `JsonLimits::DEFAULT` (256 MiB input, nesting depth 128; serde_json recursion limit 128 also applies) and `Base64Limits::DEFAULT` (512 MiB encoded / 384 MiB decoded).
- The schema header (`schema` and `schema_version`) is validated **before** payload deserialization. Missing/mistyped headers, wrong `schema`, zero versions, newer versions, and unsupported older versions return typed `RuntimeWireError` values.
- Structural decode is atomic: no partially converted domain value is returned on error.
- Non-finite numbers, invalid dates/times, unknown Excel error literals, non-canonical cell/range addresses, invalid sheet ids, malformed Base64, invalid matrix dimensions, inconsistent validation summaries, invalid binding constraints/defaults, reserved/duplicate binding names, and invalid input/capability spec definitions are rejected with `RuntimeWireError::InvalidValue`, `Base64`, `Validation`, `NonFiniteNumber`, or `Json`.
- Invalid domain manifests return `RuntimeWireError::Validation { context, diagnostics }` carrying the deterministic `Diagnostic` values from `teburu_runtime::validate_manifest_structure`.

### 1.3 Evolution and migration policy

- **Additive changes require a new schema version and identifier** (for example `teburu.runtime.manifest.v2`). Unknown structural fields are never ignored in v1.
- **Newer versions are refused** with `RuntimeWireError::UnsupportedSchemaVersion { schema, found, supported }`.
- **Downgrades are not supported**: exporters always emit the current version.
- **Manifest migration framework:** `RuntimeSchemaMigration { from_version, to_version, apply: fn(JsonValue) -> Result<JsonValue, RuntimeWireError> }`; `MANIFEST_MIGRATIONS` is ordered and currently empty (v1 is the initial schema). `manifest_schema_version(&JsonValue)` validates the header; `migrate_manifest_to_current(JsonValue)` verifies the schema id, applies ordered one-step migrations, and validates the resulting `schema_version`. Protocol, session, validation, and value documents have no migration path in v1; version zero/older/newer are rejected.
- Reserved binding names starting with `teburu.` (case-insensitive) are permanently rejected to avoid colliding with future runtime-defined names.
- Diagnostic codes are permanent once emitted; meanings are never reused.

---

## 2. Binding manifest (`teburu.runtime.manifest.v1`)

App-owned, versioned declaration of named inputs and outputs (ADR-0021). It is never stored inside the workbook package.

### 2.1 Top-level shape

| Field | Type | Required | Meaning |
|---|---|---|---|
| `schema` | string | yes | Must equal `"teburu.runtime.manifest.v1"`. |
| `schema_version` | integer | yes | Must equal `1` (`MANIFEST_SCHEMA_VERSION`). |
| `version` | integer | yes | Must equal `1` (`BINDING_MANIFEST_VERSION`); newer/other values are rejected with `UnsupportedSchemaVersion`. |
| `inputs` | array of `InputBindingDto` | yes | Input bindings in manifest order. |
| `outputs` | array of `OutputBindingDto` | yes | Output bindings in manifest order. |

### 2.2 Bindings

`InputBindingDto`:

| Field | Type | Meaning |
|---|---|---|
| `name` | string | Binding name: non-empty, at most 255 characters, starts with ASCII letter or `_`, contains only ASCII letters/digits/`_`/`-`/`.`, must not start with reserved `teburu.` prefix (case-insensitive). Names are unique case-insensitively across inputs and outputs. |
| `target` | `BindingTargetDto` | Cell/range/defined-name/table-region target (Section 2.3). |
| `value_type` | `BindingTypeDto` | Element or matrix scalar type (Section 2.4). |
| `shape` | `BindingShapeDto` | Scalar or matrix shape (Section 2.4). |
| `constraints` | `BindingConstraintsDto` | Numeric/length/allowed-value constraints (Section 2.5). |
| `default` | `InputValueDto` \| null | Optional validated default input value. |
| `overwrite` | string | `"reject_formulas"` (default) or `"allow_formula_overwrite"`. |
| `description` | string | Human-readable description (may be empty). |

`OutputBindingDto` has `name`, `target`, `value_type`, `shape`, `constraints`, `description` (no `default` or `overwrite`).

### 2.3 Targets (`BindingTargetDto`, tagged by `kind`)

| `kind` | Fields | Meaning |
|---|---|---|
| `cell` | `sheet: string`, `cell: string` | Canonical uppercase A1 address (no `$`) on `sheet`. |
| `range` | `sheet: string`, `range: string` | Canonical `RangeRef` display string (for example `"B2:C3"`) on `sheet`. |
| `defined_name` | `name: string`, `sheet: string \| null` | Workbook-scoped name, or sheet-scoped name when `sheet` is present. |
| `table_region` | `table: string`, `region: "all" \| "data" \| "headers" \| "totals"` | Table region. |
| `spill` | `sheet: string`, `anchor: "<canonical A1>"` | Output-only dynamic-array spill anchor (matrix output reads the spilled grid when spilled). |
| `workflow_argument` | `workflow: string`, `parameter: string`, `position: u32 \| null` | Input-only workflow argument supplied through the API. |
| `procedure_argument` | `procedure: string`, `parameter: string`, `position: u32 \| null` | Input-only VBA procedure/macro argument. |
| `prompt_field` | `name: string`, `title: string \| null`, `message: string \| null` | Input-only declared prompt (`InputBox`/API prompt) response field. |
| `form_field` | `form: string`, `field: string` | Input-only declared structured form field. |
| `message_response` | `name: string`, `title: string \| null` | Input-only message-button response input. |
| `host_input` | `name: string`, `capability: string \| null` | Input-only host-capability/host-provided input value. |
| `file_input` | `name: string`, `media_types: [string]`, `max_bytes: u64 \| null` | Input-only file/blob picker input (`max_bytes > 0` when present). |
| `workflow_return` | `workflow: string` | Output-only workflow return value. |
| `procedure_return` | `procedure: string` | Output-only VBA procedure/macro return value. |
| `message_event` | `name: string` | Output-only message event matched by title/name. |

Rust builders on `BindingTarget` include `spill`, `workflow_argument`, `workflow_argument_at`, `procedure_argument`, `prompt_field`, `form_field`, `message_response`, `host_input`, `file_input`, `workflow_return`, `procedure_return`, and `message_event`. Input/output role compatibility is enforced (`spill`/return/message-event targets are output-only; workflow/prompt/form/message-response/host/file targets are input-only) with `TB-BIND-014`; malformed target fields produce `TB-BIND-015` and malformed target definitions `TB-BIND-013`. File-input defaults must be `InputValue::Blob` matching declared `media_types`/`max_bytes`; form/prompt/argument defaults use type/shape/constraints validation. `spill` output targets resolve to their anchor cell for shape validation and allow matrix shapes on the single anchor cell while reading the actual spilled grid. Non-workbook output values are read from named workflow outputs (`workflow_outputs`) or message events after workflow runs.

Target existence, worksheet kind, bounds, formula-protection, overlap, blank-output warnings, and unused-input warnings are checked against a workbook by `teburu_runtime::validate_manifest_with_limits` / `WorkbookRuntime::new`. Non-workbook targets skip workbook resolution and are validated structurally plus against defaults/constraints. Manifest wire decoding checks structural validity and canonical addresses only (no workbook is available).

**Additive v1 compatibility and migration:** existing v1 target variants, field names, canonical JSON for existing manifests, and the `teburu.runtime.manifest.v1` schema tag/version remain unchanged. The extended target variants above are additive within v1 (old readers fail closed on unknown tagged variants; new readers accept legacy v1 documents with no migration needed and validate canonical spill addresses). `MANIFEST_MIGRATIONS` stays empty because no legacy structural version needs rewriting; defaults/absent optional behavior are filled by the DTO decoder. `RuntimeWireError::Validation` carries field-level diagnostics for malformed extended targets.

### 2.4 Types and shapes (tagged by `kind`)

`BindingTypeDto`:

```json
{"kind":"number"}
{"kind":"integer"}
{"kind":"bool"}
{"kind":"text"}
{"kind":"date"}
{"kind":"any"}
{"kind":"matrix","element":{"kind":"number"}}
```

Nested matrices (`matrix.matrix`) and matrix types paired with a scalar shape are rejected.

`BindingShapeDto`:

```json
{"kind":"scalar"}
{"kind":"matrix","rows":2,"cols":3}
{"kind":"matrix","rows":null,"cols":null}
```

Matrix dimensions must be greater than zero.

### 2.5 Constraints

`BindingConstraintsDto`:

```json
{"min":null,"max":100.0,"min_length":null,"max_length":32,"allowed_values":["low","high"]}
```

All fields are required (nullable). `min`/`max` must be finite, `min <= max`, `min_length <= max_length`, and `allowed_values` must not contain empty strings. Numeric bounds apply to number/integer/date serial values; length bounds apply to text in Unicode scalar values.

### 2.6 Example

```json
{"inputs":[{"constraints":{"allowed_values":[],"max":null,"max_length":null,"min":1.0,"min_length":null},"default":{"kind":"number","value":2.0},"description":"order quantity","name":"quantity","overwrite":"reject_formulas","shape":{"kind":"scalar"},"target":{"cell":"A1","kind":"cell","sheet":"Sheet1"},"value_type":{"kind":"number"}}],"outputs":[{"constraints":{"allowed_values":[],"max":null,"max_length":null,"min":null,"min_length":null},"description":"","name":"total","shape":{"kind":"scalar"},"target":{"cell":"A3","kind":"cell","sheet":"Sheet1"},"value_type":{"kind":"number"}}],"schema":"teburu.runtime.manifest.v1","schema_version":1,"version":1}
```

Rust helpers: `encode_manifest_json`, `decode_manifest_json`, `encode_manifest_json_bytes`, `decode_manifest_json_bytes`, `decode_manifest_json_with_limits`, `BindingManifestDto::{from_manifest,to_manifest,from_json_str,to_canonical_json_string}`.

---

## 3. Standalone protocol documents (`teburu.runtime.protocol.v1`)

Standalone protocol values use a versioned envelope:

```json
{"schema":"teburu.runtime.protocol.v1","schema_version":1,"payload":{...}}
```

Standalone input/output values use the same envelope shape with schema `teburu.runtime.input-value.v1` / `teburu.runtime.output-value.v1`. Nested payloads inside session/validation documents omit the envelope wrapper.

Codecs: `encode_input_spec_json` / `decode_input_spec_json` (and `_json_bytes`), `encode_input_request_json`, `encode_input_response_json`, `encode_capability_request_json`, `encode_capability_result_json`, `encode_message_event_json`, `encode_form_spec_json`, `encode_input_value_json`, `encode_output_value_json` and matching decoders. DTO conversion methods are available on each `*Dto` type.

### 3.1 Boundary values (`InputValueDto`, `OutputValueDto`)

Values are tagged by `kind`:

| `kind` | Fields | Notes |
|---|---|---|
| `empty` | none | Blank value. |
| `number` | `value: number` | Finite f64; `-0.0` normalized to `0.0`. |
| `integer` | `value: integer (i64)` | Signed 64-bit integer. |
| `bool` | `value: bool` | |
| `text` | `value: string` | UTF-8. |
| `date` | `year: i32`, `month: u8`, `day: u8` | Validated proleptic Gregorian date (`1..=9999`; `1900-02-29` invalid). |
| `date_time` | `year`, `month`, `day`, `hour: 0..=23`, `minute: 0..=59`, `second: 0..=59`, `nanosecond: 0..=999_999_999` | Validated civil date + time of day. |
| `error` | `value: string` | Exact canonical `ExcelError` literal (`#DIV/0!`, `#SPILL!`, `#PYTHON!`, ...). |
| `matrix` | `rows: u32`, `cols: u32`, `values: [InputValueDto]` | Row-major, `rows > 0`, `cols > 0`, `values.len() == rows * cols`. |
| `form` | `fields: { string: InputValueDto }` | Structured form response (input only). |
| `blob` | `name: string`, `media_type: string \| null`, `data_base64: string` | File/blob handle (input only); strict padded Base64. |

`OutputValueDto` supports `empty`, `number`, `integer`, `bool`, `text`, `date`, `date_time`, `error`, and `matrix` of `OutputValueDto`.

Dates are typed civil values, not ambiguous numbers; conversion to Excel serials uses the workbook's 1900/1904 date system at the domain boundary.

### 3.2 Input specs, forms, and messages

`InputSpecDto`:

| Field | Type | Meaning |
|---|---|---|
| `name` | string | Non-empty logical input name. |
| `kind` | `InputKindDto` | Prompt/form/message/file/typed payload (below). |
| `value_type` | `BindingTypeDto` | Expected response type schema. |
| `shape` | `BindingShapeDto` | Expected response shape. |
| `constraints` | `BindingConstraintsDto` | Response constraints. |
| `default` | `InputValueDto` \| null | Optional validated default. |
| `required` | bool | Whether a response must be supplied (defaults to `true` in builders). |
| `description` | string | Human-readable description. |

`InputKindDto` is tagged by `kind`:

| `kind` | Fields |
|---|---|
| `typed_value` | none |
| `prompt` | `title: string \| null`, `message: string` |
| `message_button` | `message: string`, `title: string \| null`, `buttons: [MessageButtonDto]`, `icon: MessageIconDto`, `default_button: string \| null` |
| `form` | `form: FormSpecDto` |
| `form_field` | `field: FormFieldSpecDto` |
| `file_blob` | `media_types: [string]`, `max_bytes: u64 \| null` (zero rejected) |

Message button: `{"id":"yes","label":"Yes"}`. Icon values: `none`, `information`, `warning`, `error`, `question`.

`FormSpecDto`: `title`, `description`, `fields: [FormFieldSpecDto]`, `submit_label`, `cancel_label`.

`FormFieldSpecDto`: `name`, `label`, `value_type`, `shape`, `constraints`, `required`, `default: InputValueDto | null`, `options: [string]`, `multiline: bool`, `description`. Form field names must be non-empty and unique; defaults must validate against field type/shape/constraints/options.

`MessageEventDto`: `title: string | null`, `text: string`, `buttons: [MessageButtonDto]`, `icon`, `severity: "error" | "warning" | "info"`, `render_hint: string | null`. The library never renders UI; hosts render these events.

`InputRequestDto`: `id: string` (non-empty), `spec: InputSpecDto`, `origin: string | null`.

`InputResponseDto`: `id: string` (non-empty), `value: InputValueDto`.

All `InputSpec` definitions are validated with `InputSpec::validate_definition` on encode and decode (using the 1900 date system structurally; response validation against a runtime uses the workbook date system).

### 3.3 Host providers and suspend/resume constraints

Hosts register `HostProvider` (or `MockHost` for deterministic tests/offline runs). `HostProvider::descriptor()` returns a `HostProviderDescriptor { name, sync_inputs, sync_capabilities, suspend_resume, max_input_bytes, max_capability_bytes, allowed_capabilities, declared_inputs }`. Returning `Some(response)` resolves synchronously; returning `None` is the explicit asynchronous/suspend constraint and leaves a typed pending request for `provide_inputs`/`provide_capability_results` (no blocking waits, no ambient filesystem/network access). Invalid or oversized responses are rejected atomically with `TB-REQ-*`/`TB-CAP-*` diagnostics or typed `RuntimeError` API errors; `MockHost` adds deterministic file-picker selection via `with_file_picker_selection` for the `vba.file_picker` custom capability plus VFS mounts/HTTP routes/environment/clipboard/host-object/external-data mocks.

### 3.4 Capability requests and results

`CapabilityRequestDto`: `id` (non-empty), `kind: CapabilityKindDto`, `policy: CapabilityPolicyDto`, `description`, `origin: string | null`. Validation enforces: policy bounds non-zero and non-empty allowlist entries; HTTP URLs `http://`/`https://` with URL length within `Limits::default().max_network_request_bytes`; non-empty VFS path; request payload size within the request-size limit.

`CapabilityPolicyDto`: `allowlist: [string]`, `require_consent: bool`, `max_bytes: u64 | null`, `timeout_ms: u64 | null`, `allow_redirects: bool`. Empty allowlist denies by default.

`CapabilityKindDto` is tagged by `kind`:

| `kind` | Fields |
|---|---|
| `vfs` | `operation: VfsOperationDto` |
| `http` | `request: HttpRequestSpecDto` |
| `environment_lookup` | `name: string` |
| `clipboard` | `operation: ClipboardOperationDto` |
| `host_object` | `class: string`, `arguments: [InputValueDto]` |
| `external_data` | `source: string`, `query: string \| null` |
| `custom` | `name: string`, `parameters: { string: string }` |

`VfsOperationDto` tagged `kind`: `read {path}`, `write {path, data_base64}`, `exists {path}`, `list {path}`, `create_dir {path}`, `remove {path}`.

`ClipboardOperationDto` tagged `kind`: `read_text`, `write_text {text}`, `read_bytes`, `write_bytes {data_base64}`.

`HttpRequestSpecDto`: `method` (`GET`/`POST`/`PUT`/`DELETE`/`PATCH`/`HEAD`), `url`, `headers: {string: string}`, `body_base64: string | null`, `timeout_ms: u64 | null` (zero rejected), `follow_redirects: bool`.

`CapabilityResultDto` is tagged by `kind`:

| `kind` | Fields |
|---|---|
| `vfs` | `result: VfsResultDto` |
| `http` | `response: HttpResponseDto` |
| `environment_lookup` | `value: string \| null` |
| `clipboard` | `text: string \| null`, `bytes_base64: string \| null` |
| `host_object` | `handle: string`, `properties: {string: string}` |
| `external_data` | `payload_base64: string` |
| `custom` | `value: InputValueDto` |
| `denied` | `reason: string` |
| `failed` | `message: string` |
| `timeout` | `message: string` |

`VfsResultDto` tagged `kind`: `data {data_base64}`, `exists {exists: bool}`, `listing {entries: [string]}`, `written {bytes: u64}`, `created`, `removed`, `ok`.

`HttpResponseDto`: `status: u16`, `headers: {string: string}`, `body_base64: string`, `final_url: string | null`.

Kind compatibility, redirect policy, and response size limits are validated by the runtime against the pending `CapabilityRequest` and active `Limits` before any state changes.

---

## 4. Input-values document (`teburu.runtime.inputs.v1`)

Used by CLI/facade JSON input automation:

```json
{"schema":"teburu.runtime.inputs.v1","schema_version":1,"inputs":{"quantity":{"kind":"number","value":5.0}},"cells":[{"sheet":"Sheet1","cell":"A1","value":{"kind":"number","value":7.0}}]}
```

| Field | Type | Meaning |
|---|---|---|
| `schema` | string | Must equal `"teburu.runtime.inputs.v1"`. |
| `schema_version` | integer | Must equal `1`. |
| `inputs` | `{ string: InputValueDto }` | Named binding inputs (deterministic key order). |
| `cells` | array of `{sheet, cell, value}` | Optional direct cell overlays; `cell` must be canonical A1, `sheet` non-empty. Missing `cells` defaults to `[]`; encoding always emits it. |

Use `InputValuesDocumentDto::named_inputs()` and `cell_inputs()` to convert to runtime values; both are validated atomically before returning.

---

## 5. Session documents

### 5.1 Session export (`teburu.runtime.session-export.v1`)

Mirrors `teburu_runtime::SessionExport` and requires fresh calculation results (`WorkbookRuntime::export_session` fails with `EvaluationStale` when dirty).

| Field | Type | Meaning |
|---|---|---|
| `schema`, `schema_version` | string, integer | Header. |
| `state` | `"ready" \| "input_required" \| "capability_required" \| "completed" \| "failed"` | Session state. |
| `inputs` | `{string: InputValueDto}` | Named inputs. |
| `outputs` | `{string: OutputValueDto}` | Fresh typed outputs. |
| `pending_inputs` | `[string]` | Pending input request ids. |
| `pending_capabilities` | `[string]` | Pending capability request ids. |
| `messages` | `[MessageEventDto]` | Ordered bounded message events. |
| `workflow_outputs` | `{string: OutputValueDto}` | Named workflow outputs. |
| `diagnostics` | `[DiagnosticDto]` | Session diagnostics. |
| `base_revision` | u64 | Committed base document revision. |
| `working_revision` | u64 | Session working revision. |
| `dirty` | bool | Whether cached results are stale. |

### 5.2 Reproducible session snapshot (`teburu.runtime.session-snapshot.v1`)

Captures observable session state for reproducibility/automation without copying derived evaluator caches. `SessionSnapshotDto::capture(&WorkbookRuntime)` builds it.

| Field | Type | Meaning |
|---|---|---|
| `schema`, `schema_version` | string, integer | Header. |
| `state` | state string | Session state. |
| `base_revision`, `working_revision` | u64 | Revisions. |
| `recalc_generation` | u64 | Monotonic recalculation counter. |
| `dirty` | bool | Results stale flag. |
| `inputs` | `{string: InputValueDto}` | Named inputs. |
| `direct_inputs` | `[DirectCellInputDto]` | `{sheet_id, cell, value}` in deterministic `(sheet_id, cell)` order; `sheet_id` must parse as `sh_...`. |
| `outputs` | `{string: OutputValueDto} \| null` | Fresh outputs, `null` when dirty. |
| `pending_inputs` | `[InputRequestDto]` | Full pending input requests (id, spec, origin). |
| `pending_capabilities` | `[CapabilityRequestDto]` | Full pending capability requests. |
| `messages` | `[MessageEventDto]` | Ordered bounded messages. |
| `workflow_outputs` | `{string: OutputValueDto}` | Workflow outputs. |
| `diagnostics` | `[DiagnosticDto]` | Session diagnostics (includes `TB-REQ-003`/`TB-CAP-001` pending warnings). |
| `error_analysis` | `ErrorAnalysisDto \| null` | Post-calc error analysis, if calculated. |

A suspended workflow snapshot includes the full pending requests a host needs in order to answer via `provide_inputs` / `provide_capability_results`.

### 5.3 Session summary (`teburu.runtime.session-summary.v1`)

Compact deterministic summary: `schema`, `schema_version`, `state`, `base_revision`, `working_revision`, `recalc_generation`, `dirty`, `input_count`, `output_count`, `pending_input_count`, `pending_capability_count`, `message_count`, `workflow_output_count`, `diagnostic_count`, `error_count`, `warning_count`. Validation rejects waiting states with zero pending requests, `error_count > diagnostic_count`, or `warning_count > diagnostic_count`.

---

## 6. Validation, diagnostics, error analysis, and explanations

### 6.1 Validation report (`teburu.runtime.validation.v1`)

| Field | Type | Meaning |
|---|---|---|
| `schema`, `schema_version` | string, integer | Header. |
| `mode` | `"static_only" \| "full"` | Static validation only vs full validation after recalculation. |
| `policy` | `"strict" \| "lenient"` | Strict blocks outputs on error diagnostics; lenient keeps outputs available alongside errors. |
| `ok` | bool | No error-severity diagnostics. |
| `outputs_allowed` | bool | `ok` under strict; always `true` under lenient. |
| `exit_code` | i32 | `0` when `ok`, otherwise `1`. |
| `diagnostics` | `[DiagnosticDto]` | Sorted, deduplicated diagnostics. |
| `summary` | `ValidationSummaryDto` | Counts: `errors`, `warnings`, `infos`, `error_cells`, `root_cause_cells`, `output_errors` (all u64). |
| `error_analysis` | `ErrorAnalysisDto \| null` | Present in full mode after recalculation. |
| `pending_inputs` | `[InputRequestDto]` | Pending input requests at validation time. |
| `pending_capabilities` | `[CapabilityRequestDto]` | Pending capability requests at validation time. |

Decoding rejects a report whose declared `ok`, `outputs_allowed`, `exit_code`, or `summary` disagrees with the diagnostics/analysis (`WorkbookRuntime`/`ValidationReport::build` recomputation). `mode`/`policy` values are the stable runtime identifiers (`static_only`, not `static`).

### 6.2 Diagnostics (`DiagnosticDto`, `DiagnosticLocationDto`)

Reuses the bundle wire diagnostic DTOs (`teburu_wire::bundle::dto`):

`{"code": string, "severity": "error"|"warning"|"info", "category": string, "message": string, "primary": DiagnosticLocationDto, "related": [DiagnosticLocationDto], "notes": [string]}`.

Categories: `binding`, `formula`, `graph`, `calculation`, `runtime`, `capability`, `vba`, `limit`, `io`, `format`, `validation`, `configuration`, `other`.

Location tags (`kind`): `part {part, offset}`, `sheet {sheet}`, `cell {sheet, cell}`, `range {sheet, range}`, `formula_span {sheet, cell, start, end}`, `input {name}`, `capability {name}`, `vba {module, procedure, line}`. Cell/range strings must be canonical.

Stable runtime diagnostic code prefixes (see `teburu_runtime::codes`): `TB-BIND-001..012` (binding manifest/target/shape/formula/default/unused/overlap), `TB-REQ-001..010` (request protocol/suspend/decline/conflict/cancel/kind), `TB-CAP-001..003` (capability required/invalid/denied), `TB-LIMIT-001` (limits/fuel), `TB-VAL-001..008` (cycles/huge range/dynamic/capability/external/array/duplicate/spill), `TB-LINT-001..005` (reference-consistency lints), `TB-ERR-001..005` (root cause/propagated/cycle/output error/output conversion). Formula/calc diagnostics additionally use `TB-CALC-*` codes.

Standalone diagnostics list: `{"schema":"teburu.runtime.diagnostics.v1","schema_version":1,"diagnostics":[DiagnosticDto...]}` via `encode_diagnostics_json` / `decode_diagnostics_json`.

### 6.3 Error analysis and explanation

`ErrorAnalysisDto` (standalone envelope schema `teburu.runtime.error-analysis.v1`, payload):
`error_cells: [ErrorCellDto]`, `output_errors: [OutputErrorStateDto]`, `output_states: [OutputErrorStateDto]`, `cycle_cells: [CellLocationDto]`, `diagnostics: [DiagnosticDto]`.

- `CellLocationDto`: `sheet_id` (`sh_...`), `sheet_name`, `cell` (canonical A1).
- `ErrorCellDto`: `location`, `error` (Excel literal), `kind: ErrorKindDto`, `is_root_cause`, `in_cycle`, `formula: string | null`, `propagated_from: CellLocationDto | null`, `root_causes: [CellLocationDto]`, `affected_outputs: [string]`, `affected_cells: [CellLocationDto]`.
- `OutputErrorStateDto`: `output`, `fresh`, `excel_error: string | null`, `error_cells`, `root_causes`, `conversion_error: string | null`.
- `ErrorKindDto` values: `null`, `div0`, `value`, `ref`, `name`, `num`, `na`, `spill`, `calc`, `connect`, `blocked`, `field`, `unknown`, `busy`, `getting_data`, `python`, `cycle`.

`ErrorExplanationDto` (standalone envelope schema `teburu.runtime.error-explanation.v1`, payload):
`target: ErrorTargetDto`, `error: string | null`, `kind: ErrorKindDto | null`, `is_root_cause`, `in_cycle`, `root_causes: [ErrorRootCauseDto]`, `precedent_path: [CellLocationDto]`, `affected_outputs: [string]`, `affected_cells: [CellLocationDto]`, `notes: [string]`.
- `ErrorTargetDto` tagged `kind`: `cell {location: CellLocationDto}` or `output {name: string}`.
- `ErrorRootCauseDto`: `location`, `error`, `kind`, `formula: string | null`, `in_cycle`.

Explanations are bounded by `MAX_EXPLAIN_DEPTH = 16`, `MAX_EXPLAIN_ROOTS = 32`, and `MAX_AFFECTED_CELLS = 64`.

---

## 7. Error type (`RuntimeWireError`)

| Variant | Meaning |
|---|---|
| `Json { context, source }` | Parse/serialize failure including limit/depth/non-finite serializer errors. |
| `Base64 { context, source }` | Strict Base64 failure or limit. |
| `UnsupportedSchema { schema, found, expected }` | Wrong schema identifier. |
| `UnsupportedSchemaVersion { schema, found, supported }` | Zero/newer/unsupported older schema version. |
| `MalformedDocument { schema, reason }` | Missing/mistyped schema header or non-object document. |
| `InvalidValue { context, reason }` | Structurally valid JSON violating wire/domain invariants. |
| `Validation { context, diagnostics }` | Domain validation diagnostics (for example reserved/duplicate binding names). |
| `LimitExceeded { limit, actual, maximum }` | Resource limit exceeded. |
| `NonFiniteNumber { context }` | `NaN`/infinity attempted to encode/decode. |

Codec entry points are dependency-free of OOXML/network/filesystem and compile for `wasm32-unknown-unknown`.
