# Teburu VBA Wire Schemas — `vba-v1`

- **Status:** Normative for VBA protocol, session snapshot, execution report, and inventory JSON documents (schema family version `1`).
- **Implementation:** `crates/teburu-wire/src/vba` (`teburu_wire::vba`), with domain types in `crates/teburu-vba` and facade helpers in `crates/teburu`.
- **Related:** [runtime-v1.md](./runtime-v1.md), [bundle-v1.md](./bundle-v1.md), [invoking-macros.md](../vba/invoking-macros.md), [runtime-capabilities.md](../vba/runtime-capabilities.md), [diagnostics.md](../vba/diagnostics.md), [ADR-0007](../adr/0007-vba-sandbox-and-coverage.md), [ADR-0009](../adr/0009-input-and-capability-api.md), [ADR-0014](../adr/0014-vba-capability-sandbox.md), [ADR-0018](../adr/0018-vba-resumable-interpreter.md), [ADR-0022](../adr/0022-vba-language-and-runtime-semantics.md).
- **Storage scope:** These are pure export/import values owned by the host application (ADR-0011). They are not stored inside workbook packages or `WorkbookBundle`; `vbaProject.bin` bytes remain read-only and are never rewritten by these codecs.

---

## 1. Schema identifiers and versioning

| Schema identifier | Constant | Document |
|---|---|---|
| `teburu.vba.protocol.v1` | `PROTOCOL_SCHEMA_ID` | Standalone protocol envelope wrapping pending interactions, interaction replies, capability requests/results, form specs, messages, and execution events |
| `teburu.vba.session-snapshot.v1` | `SESSION_SNAPSHOT_SCHEMA_ID` | `VbaSessionSnapshotDto` (observable resumable session state plus limits/host configuration) |
| `teburu.vba.execution-report.v1` | `EXECUTION_REPORT_SCHEMA_ID` | `VbaExecutionReportDocumentDto` wrapping `VbaExecutionReportDto` |
| `teburu.vba.inventory.v1` | `INVENTORY_SCHEMA_ID` | `VbaInventoryDto` (modules, procedures, macros, UDFs, event procedures, forms, diagnostics) |

All documents use `VBA_SCHEMA_VERSION = 1` for `schema_version`. No other schema family version is accepted in v1.

### 1.1 Canonical encoding

Canonical output is produced through `teburu_wire::json::to_canonical_string_exact`:

- Compact UTF-8 JSON with no insignificant whitespace and no trailing newline.
- Object keys sorted by UTF-8 byte order (`serde_json::Map` backed by `BTreeMap`).
- Finite IEEE-754 numbers only: `NaN` and `±Infinity` are rejected when encoding VBA values, reports, or snapshots. Floating zero is emitted as `0.0`; negative zero is normalized to `0.0`.
- UTF-8 strings with standard RFC 8259 escaping by `serde_json`.
- Byte payloads use strict standard padded Base64 (RFC 4648): `VbaHttpRequestDto.body_base64`, `VbaHttpResponseDto.body_base64`, `VbaVfsOperationDto` `data_base64`, `VbaVfsResultDto::Data.data_base64`, `VbaClipboardOperationDto::WriteBytes.data_base64`, `VbaClipboardDataDto.bytes_base64`, and `VbaCapabilityResultDto::ExternalData.payload_base64`. Padding is mandatory and non-canonical/residue-bit Base64 is rejected on decode with `RuntimeWireError::Base64`.
- Encoding the same domain value twice yields identical bytes. Decoding then re-encoding canonical input is byte-stable.

Rust helpers:

- Protocol codecs (`*_json` / `*_json_bytes`, encode/decode): `encode_vba_pending_interaction_json`, `encode_vba_interaction_reply_json`, `encode_vba_capability_request_json`, `encode_vba_capability_result_json`, `encode_vba_form_spec_json`, `encode_vba_message_json`, `encode_vba_execution_event_json`, plus matching `decode_vba_*` functions and byte variants.
- Session snapshot: `encode_vba_session_snapshot_json`, `encode_vba_session_snapshot_dto_json`, `decode_vba_session_snapshot_json`, `decode_vba_session_snapshot_json_with_limits`, `decode_vba_session_snapshot_json_bytes`, `decode_vba_session_state_json`.
- Execution report: `encode_vba_execution_report_json`, `decode_vba_execution_report_json`, `decode_vba_execution_report_json_with_limits`.
- Inventory: `encode_vba_inventory_json`, `decode_vba_inventory_json`, `decode_vba_inventory_json_with_limits`.
- Form spec domain shortcut: `encode_vba_form_spec_domain_json`, `decode_vba_form_spec_domain_json`.
- DTO methods: `validate()`, `validate_with_limits(limits)`, `to_canonical_json_string()`, `from_json_str()`, `from_json_str_with_limits()` (where applicable), and `VbaInventoryDto::{to_inventory, from_inventory}`.
- Explicit conversions are public in `teburu_wire::vba::convert`: `pending_interaction_to_dto`, `pending_interaction_from_dto`, `interaction_reply_to_dto`, `interaction_reply_from_dto`, `capability_request_to_dto`, `capability_request_from_dto`, `capability_result_to_dto`, `capability_result_from_dto`, `form_spec_to_dto`, `form_spec_from_dto`, `message_to_dto`, `message_from_dto`, `execution_event_to_dto`, `execution_event_from_dto`, `execution_report_to_dto`, `execution_report_from_dto`, `session_snapshot_to_dto`, `session_snapshot_from_dto`, `vba_value_to_dto`, `vba_value_from_dto`.

### 1.2 Fail-closed decoding and limits

- Structural DTOs use `#[serde(deny_unknown_fields)]` and explicit tagged enums with `deny_unknown_fields`; unknown fields, unknown enum tags, missing fields, and wrong JSON types are rejected. Unknown variants are never treated as a fallback.
- The schema header (`schema` and `schema_version`) is checked **before** payload deserialization. Missing/mistyped headers return `RuntimeWireError::MalformedDocument`; wrong schema ids return `RuntimeWireError::UnsupportedSchema`; zero, older, and newer versions return `RuntimeWireError::UnsupportedSchemaVersion`.
- Decoding uses configurable `RuntimeWireLimits { json: JsonLimits, base64: Base64Limits }` through `decode_*_with_limits` or `VbaDto::validate_with_limits`: `JsonLimits::DEFAULT` is 256 MiB input with nesting depth 128 (serde_json's recursion limit also applies); `Base64Limits::DEFAULT` is 512 MiB encoded / 384 MiB decoded.
- Decode/convert is atomic: no partially converted domain value is returned on error.
- Validation rejects non-finite numbers, invalid `Decimal` strings, malformed/negative array dimensions, array element counts that do not match bounds, non-canonical ranges (for example `a1` instead of `A1` or reversed corners), empty required ids/prompts/names, zero `max_bytes`/`timeout_ms`, empty allowlist entries, unsupported HTTP methods, non-`http(s)` URLs, invalid VFS paths (empty or containing NUL), malformed Base64, and inconsistent derived fields (report state/pending mismatch, report diagnostics mismatch, inventory summary counts that do not match the listed entries).
- **Opaque object values:** `VbaValueDto::Object { description }` encodes non-`Nothing` object references as descriptive strings only. Restoring any description other than `"Nothing"` fails with `RuntimeWireError::InvalidValue`; `Nothing` restores to `Value::Object(None)`. Arrays of scalars/UDTs are restored with declared bounds/base type. Object/UDT runtime state that cannot be serialized losslessly must stay inside the journal/replay snapshot rather than being represented as bare values.
- **Static diagnostic codes:** `VbaRuntimeErrorDto::Unsupported { code, .. }` and policy/compat codes are allowlisted. Unknown static `vba.*` code literals fail closed during domain conversion rather than being echoed as trusted error codes.

### 1.3 Evolution and migration policy

- **Additive changes require a new schema version and identifier** (for example `teburu.vba.protocol.v2` / `teburu.vba.session-snapshot.v2`). Unknown fields are never ignored in v1.
- **Newer versions are refused** with `RuntimeWireError::UnsupportedSchemaVersion { schema, found, supported }`. **Downgrades are not supported**: exporters always emit the current version.
- No migration functions are defined for v1 because this is the initial VBA schema family. Future versions must define explicit ordered one-step migrations from the prior `JsonValue` before domain decoding.
- Diagnostic/error codes are permanent once emitted; meanings are never reused. New codes must be added to the allowlist explicitly.
- The schema intentionally mirrors the runtime protocol (`teburu.runtime.protocol.v1`) shapes where possible so hosts can map runtime `InputRequest`/`CapabilityRequest` documents to VBA pending interactions without lossy string parsing.

---

## 2. Standalone protocol documents (`teburu.vba.protocol.v1`)

Standalone protocol values use a versioned envelope:

```json
{"schema":"teburu.vba.protocol.v1","schema_version":1,"payload":{...}}
```

The envelope is validated first; then the payload DTO is validated against the schema/DTO rules and wire limits, and finally converted to/from domain types. Nested payloads inside session snapshots or execution reports omit the envelope wrapper.

### 2.1 Pending interaction (`VbaPendingInteractionDto`)

| Field | Type | Meaning |
|---|---|---|
| `id` | string | Non-empty stable request id; must match `summary.id`. |
| `kind` | tagged by `kind`: `input` / `message` / `capability` | Typed pending request: `input.request` (`VbaInputRequestDto`), `message.message` (`VbaMessageDto`), or `capability.request` (`VbaCapabilityRequestDto`). |
| `summary` | `VbaPendingRequestDto` | `{id, kind: "input"|"message"|"capability", prompt, details}` compact host descriptor. |

`VbaInputRequestDto`: `{prompt, title, default_value, kind}` (`prompt` non-empty; `kind` is the VBA `InputBox` type flags number).
`VbaMessageDto`: `{prompt, buttons, kind, title}` (`prompt` non-empty; `buttons` VBA button flags, `kind` icon/type flags).

Example:

```json
{"payload":{"id":"req-1","kind":{"kind":"input","request":{"default_value":"Ada","kind":0,"prompt":"Name?","title":"Greeting"}},"summary":{"details":"inputbox","id":"req-1","kind":"input","prompt":"Name?"}},"schema":"teburu.vba.protocol.v1","schema_version":1}
```

### 2.2 Interaction reply (`VbaInteractionReplyDto`)

Tagged by `kind`:

| `kind` | Fields | Meaning |
|---|---|---|
| `input` | `value: string` | Text response to an `InputBox`. |
| `message` | `button: u32` | VBA button value (`1` OK, `2` Cancel, `6` Yes, `7` No, ...). |
| `capability` | `result: VbaCapabilityResultDto` | Result for `CapabilityRequest`. |
| `cancelled` | none | Cancelled interaction. |
| `denied` | `code: string`, `detail: string` | Typed denial. |
| `timeout` | `detail: string` | Timed-out interaction. |

Domain mapping: `VbaInteractionReply::Cancelled -> SessionOutcome` cancel semantics (`InputBox` returns `""`; `MsgBox` returns `vbCancel`/`2`), denial yields typed `vba.capability.*` diagnostics, timeout yields `vba.capability.timeout`/`vba.network.timeout` as appropriate.

### 2.3 Capability request and result

`VbaCapabilityRequestDto`: `{id, kind, policy, description, origin}`.

`VbaCapabilityKindDto` (tagged by `kind`):

| `kind` | Payload |
|---|---|
| `vfs` | `operation: VbaVfsOperationDto` (`read`, `write`, `append`, `exists`, `list`, `create_dir`, `remove`, `stat`, `ch_dir`, `current_dir`, `remove_dir`, `set_attributes` (integer `attributes` with bits 1, 2, 4 and 32) with tagged `kind`, `path`, and `data_base64` for write/append) |
| `http` | `request: VbaHttpRequestDto` (`method`, `url`, `headers`, `body_base64`, `timeout_ms`, `follow_redirects`) |
| `environment_lookup` | `name: string` |
| `clipboard` | `operation: VbaClipboardOperationDto` (`read_text`, `write_text{text}`, `read_bytes`, `write_bytes{data_base64}`) |
| `file_picker` | `request: VbaFilePickerRequestDto` (`mode`: `open`/`save`/`folder`, `title`, `initial_dir`, `media_types`, `multi_select`, `max_bytes`) |
| `form_show` | `name: string`, `spec: VbaFormSpecDto` |
| `host_object` | `request: VbaHostObjectRequestDto` (`prog_id`, `arguments`) |
| `external_data` | `source: string`, `query: string \| null` |
| `host_control` | `operation: VbaHostControlOperationDto` (`do_events`, `beep`, `wait{milliseconds}`) |

`VbaCapabilityPolicyDto`: `{allowlist: [string], require_consent: bool, max_bytes: number|null, timeout_ms: number|null, allow_redirects: bool, max_redirects: u32}`. `max_bytes`/`timeout_ms`, when present, must be greater than zero; allowlist entries must be non-empty.

`VbaCapabilityResultDto` (tagged by `kind`): `vfs{result}`, `http{response}`, `environment{value: string|null}`, `clipboard{data}`, `file_picker{selected: [string]}`, `form{response}`, `host_object{handle, properties}`, `external_data{payload_base64}`, `host_control`, `denied{code, detail}`, `failed{detail}`, `timeout{detail}`, `cancelled`.
`VbaVfsResultDto`: `data{data_base64}`, `exists{exists}`, `listing{entries}`, `written{bytes}`, `ok`, `metadata{is_dir, len, modified, attributes} (older inputs default to zero flags)`, `path{path}`.
`VbaHttpResponseDto`: `{status, headers, body_base64, final_url}`.

### 2.4 Form spec and response (`VbaFormSpecDto`, `VbaFormResponseDto`)

`VbaFormSpecDto`: `{name, title, description, fields, submit_label, cancel_label, max_response_bytes}`.
Each `VbaFormFieldSpecDto`: `{name, label, value_type, default_value, required, validation, options, events, control_type}`.
`value_type` is one of `text`, `integer`, `number`, `bool`, `date`, `choice`, `multiline_text`.
`validation` (`VbaFormFieldValidationDto`): `{min, max, min_length, max_length, allowed_values, required_prefix}` (all fields required; nullable bounds, lists non-null).
`VbaFormResponseDto`: `{values: {field: string}, cancelled: bool}`.

### 2.5 Execution events (`VbaExecutionEventDto`)

Tagged by `kind`:

| `kind` | Fields |
|---|---|
| `message` | `prompt`, `buttons`, `message_kind`, `title`, `response: u32\|null` |
| `prompt` | `prompt`, `title`, `default_value` |
| `form_shown` | `form`, `spec` |
| `form_result` | `form`, `cancelled` |
| `file` | `effect: {kind: write|create_dir|remove|copy|rename|set_attributes, path, source, bytes}` |
| `network` | `effect: {method, url, final_url, status, request_bytes, response_bytes, redirects}` |
| `environment_lookup` | `name`, `found` |
| `clipboard` | `operation`, `bytes` |
| `file_picker` | `selected: [string]` |
| `host_object_created` | `prog_id` |
| `host_control` | `operation`, `milliseconds` |
| `policy_denied` | `code`, `detail` |

Note the wire field `message_kind` distinguishes the internal `"kind"` tag field of `ExecutionEvent::Message` from the message type flags value.

---

## 3. Session snapshot (`teburu.vba.session-snapshot.v1`)

Top-level `VbaSessionSnapshotDto` (document, not envelope):

| Field | Type | Meaning |
|---|---|---|
| `schema` | string | Must equal `"teburu.vba.session-snapshot.v1"`. |
| `schema_version` | integer | Must equal `1`. |
| `state` | `"ready" \| "input_required" \| "completed" \| "failed" \| "cancelled"` | Session lifecycle state. |
| `task` | `VbaSessionTaskDto \| null` | Active/restored task: `{kind:"procedure", name, args}` or `{kind:"event", event, args}`. |
| `journal` | `[VbaJournalRecordDto]` | Ordered resolved interactions: `{request, outcome, events}`. |
| `pending` | `VbaPendingInteractionDto \| null` | Pending interaction when suspended. |
| `recorded_steps` | integer | Logical steps at last suspension boundary. |
| `resumes` | integer | Resume count so far. |
| `report` | `VbaExecutionReportDto` | Nested execution report; its `state` must equal `state`, and `report.pending` must be present iff `pending` is present. |
| `execution_limits` | `VbaExecutionLimitsDto` | `{max_steps, max_call_depth, max_array_cells, max_string_bytes, max_collection_items, max_objects}` all greater than zero. |
| `event_limits` | `VbaEventLimitsDto` | `{max_depth, max_handlers}` both greater than zero. |
| `host` | `VbaHostConfigDto` | `{now_serial, timer_seconds, locale, code_page, rng_seed}` deterministic host configuration. |
| `max_resumes` | integer | Maximum resume transitions configured; must fit `usize` on restore. |

`VbaSessionTaskDto`: `{kind:"procedure", name, args: [VbaValueDto]}` or `{kind:"event", event: VbaWorkbookEventDto, args}`. Procedure names must be non-empty. `VbaWorkbookEventDto` is tagged by `kind`: `workbook_open`, `workbook_before_close`, `workbook_before_save{save_as_ui}`, `sheet_change{sheet, range}` (canonical A1 range), `sheet_calculate{sheet}`, `application{name}`, `custom{name}`.

`VbaJournalRecordDto.request` (`VbaInteractionRequestDto`): `prompt{request}`, `message{message}`, `capability{request}`, `clock`, `timer`, `random_seed`.
`VbaJournalRecordDto.outcome` (`VbaJournalOutcomeDto`): `input{value}`, `message{button}`, `capability{result}`, `clock{value}`, `timer{value}`, `random_seed{value}`, `cancelled`, `denied{code, detail}`, `timeout{detail}`.
Validation requires each record's outcome kind to match its request kind (for example `Prompt` -> `Input`, `Capability` -> `Capability`/`Cancelled`/`Denied`/`Timeout`).

### 3.1 Snapshot invariants and restore policy

- `state == "input_required"` requires `pending.is_some()`; any other state requires `pending.is_none()`.
- `pending.id` must equal `pending.summary.id`; `report.state == state`; report pending presence must match snapshot pending presence.
- Host configuration must match the attached host on facade restore (`Runtime::restore_vba_snapshot_*` rejects mismatches with `RuntimeError::InvalidState`). Snapshot execution/event limits and `max_resumes` are applied to the restored interpreter configuration before resuming.
- Waiting snapshots resume through the normal runtime response APIs (`provide_inputs` / `provide_capability_results` / decline) with identical logical result/fuel/events as the original session. Completed/failed snapshots are surfaced without re-executing the task.
- The snapshot is **observable state + deterministic journal replay**, not serialized native VM frames. Hosts must be deterministic for the first resolution of each interaction; journal entries freeze subsequent replay answers.

### 3.2 Example (pending prompt)

```json
{"event_limits":{"max_depth":16,"max_handlers":64},"execution_limits":{"max_array_cells":1000000,"max_call_depth":256,"max_collection_items":100000,"max_objects":100000,"max_steps":10000000,"max_string_bytes":16777216},"host":{"code_page":65001,"locale":"en-US","now_serial":null,"rng_seed":11400714819323198485,"timer_seconds":null},"journal":[],"max_resumes":1024,"pending":{"id":"req-1","kind":{"kind":"input","request":{"default_value":"","kind":0,"prompt":"Q","title":""}},"summary":{"details":"inputbox","id":"req-1","kind":"input","prompt":"Q"}},"recorded_steps":1,"report":{"diagnostics":[],"error":null,"events":[{"default_value":"","kind":"prompt","prompt":"Q","title":""}],"pending":{"id":"req-1","kind":{"kind":"input","request":{"default_value":"","kind":0,"prompt":"Q","title":""}},"summary":{"details":"inputbox","id":"req-1","kind":"input","prompt":"Q"}},"resumes":0,"result":null,"state":"input_required","steps":1},"resumes":0,"schema":"teburu.vba.session-snapshot.v1","schema_version":1,"state":"input_required","task":{"args":[],"kind":"procedure","name":"Ask"}}
```

(Facade encoding emits the actual configured limits/host values; the example shows the shape and canonical key order.)

---

## 4. Execution report (`teburu.vba.execution-report.v1`)

`VbaExecutionReportDocumentDto`: `{schema, schema_version, report: VbaExecutionReportDto}`.

`VbaExecutionReportDto`:

| Field | Type | Meaning |
|---|---|---|
| `state` | session state DTO | Report state. |
| `result` | `VbaValueDto \| null` | Result when completed. |
| `error` | `VbaRuntimeErrorDto \| null` | Failure error when failed. |
| `steps` | integer | Logical fuel/step count. |
| `events` | `[VbaExecutionEventDto]` | Ordered observable events/effects. |
| `pending` | `VbaPendingInteractionDto \| null` | Pending interaction when suspended. |
| `resumes` | integer | Resume count. |
| `diagnostics` | `[DiagnosticDto]` | Derived deterministic diagnostics (in v1, the single error report diagnostic when failed; error analysis diagnostics are stable `DiagnosticDto` values from `teburu-wire::bundle::dto`). |

Validation couples `state` with `pending` (waiting must have pending; non-waiting must not) and validates embedded diagnostics/values/events. Non-finite result `Double`/`Single`/`Date` values fail encoding/decoding.

`VbaRuntimeErrorDto` (tagged by `kind`): `vba{number, description, source}`, `denied{code, construct, detail}`, `unsupported{code, feature, detail}`, `undefined_name{name}`, `fuel_exhausted{limit}`, `call_depth_exceeded{limit}`, `array_limit_exceeded{cells, limit}`, `string_limit_exceeded{bytes, limit}`, `object_limit_exceeded{limit}`, `suspended{request}`.

Example:

```json
{"report":{"diagnostics":[{"category":"limit","code":"vba.runtime.fuel_exhausted","message":"execution exceeded fuel limit 10","notes":["workflow failed"],"primary":{"kind":"input","name":"workflow:teburu.vba.macro"},"related":[],"severity":"error"}],"error":{"kind":"fuel_exhausted","limit":10},"events":[],"pending":null,"resumes":0,"result":null,"state":"failed","steps":10},"schema":"teburu.vba.execution-report.v1","schema_version":1}
```

---

## 5. Inventory (`teburu.vba.inventory.v1`)

Top-level `VbaInventoryDto`:

| Field | Type | Meaning |
|---|---|---|
| `schema` | string | Must equal `"teburu.vba.inventory.v1"`. |
| `schema_version` | integer | Must equal `1`. |
| `project_name` | string \| null | Project name metadata. |
| `codepage` | integer | MS-OVBA project code page. |
| `protected` | bool | Whether the project declares protection. |
| `executable` | bool | Whether execution is permitted after password verification. |
| `summary` | `VbaInventorySummaryDto` | Counts: `module_count`, `procedure_count`, `macro_count`, `udf_count`, `event_procedure_count`, `form_count`, `warning_count`, `error_diagnostic_count`, `warning_diagnostic_count`. |
| `modules` | `[VbaModuleInfoDto]` | `{name, kind: standard|class|document|form, procedure_count, variables, constants, types, enums}`. |
| `procedures` | `[VbaProcedureInfoDto]` | All procedures in deterministic module/procedure order. |
| `macros` | `[VbaProcedureInfoDto]` | Public macro candidates (`is_macro`). |
| `udfs` | `[VbaProcedureInfoDto]` | Public UDF candidates (`is_udf`). |
| `event_procedures` | `[VbaEventProcedureInfoDto]` | `{module, module_kind, name, object_name, event_name, parameters}`. |
| `forms` | `[VbaFormInfoDto]` | `{name, spec}` parsed synthetic UserForm definitions. |
| `warnings` | `[VbaWarningInfoDto]` | `{code, message, offset}` parse warnings. |
| `diagnostics` | `[VbaDiagnosticInfoDto]` | `{code, severity: error|warning|info, message, module, procedure, line, column}` compile/static diagnostics. |

`VbaProcedureInfoDto`: `{module, name, qualified_name, kind: sub|function|property_get|property_let|property_set|event, visibility: public|private|friend, is_macro, is_udf, is_event_procedure, parameters: [{name, pass_mode: byval|byref|null, optional, param_array, is_array, type_name}], return_type, start_line}`.

Validation recomputes the summary counts and verifies macro/UDF/event flags and form specs against the listed records; mismatched summaries or inconsistent records fail closed (`RuntimeWireError::InvalidValue`). Domain conversion reconstructs `VbaInventory` deterministically, including `macro_names()`, `udf_names()`, `form_names()`, and `procedure_names()` helpers.

Example:

```json
{"codepage":1252,"diagnostics":[],"event_procedures":[],"executable":true,"forms":[],"macros":[{"is_event_procedure":false,"is_macro":true,"is_udf":false,"kind":"sub","module":"Module1","name":"RunMe","parameters":[],"qualified_name":"Module1.RunMe","return_type":null,"start_line":2,"visibility":"public"}],"modules":[{"constants":[],"enums":[],"kind":"standard","name":"Module1","procedure_count":1,"types":[],"variables":[]}],"procedures":[{"is_event_procedure":false,"is_macro":true,"is_udf":false,"kind":"sub","module":"Module1","name":"RunMe","parameters":[],"qualified_name":"Module1.RunMe","return_type":null,"start_line":2,"visibility":"public"}],"project_name":null,"protected":false,"schema":"teburu.vba.inventory.v1","schema_version":1,"summary":{"error_diagnostic_count":0,"event_procedure_count":0,"form_count":0,"macro_count":1,"module_count":1,"procedure_count":1,"udf_count":0,"warning_count":0,"warning_diagnostic_count":0},"udfs":[],"warnings":[]}
```

---

## 6. Value encoding (`VbaValueDto`)

Values are tagged by `kind`:

| `kind` | Fields | Notes |
|---|---|---|
| `empty`, `null`, `missing` | none | VBA `Empty`/`Null`/omitted marker. |
| `bool` | `value: bool` | Boolean. |
| `byte` | `value: u8` | Unsigned 8-bit. |
| `integer` | `value: i16` | 16-bit signed. |
| `long` | `value: i32` | 32-bit signed. |
| `long_long` / `long_ptr` | `value: i64` | 64-bit signed. |
| `single` | `value: f32` | Finite. |
| `double` | `value: f64` | Finite; non-finite rejected. |
| `currency` | `value: i64` | Scaled by 10,000. |
| `decimal` | `value: string` | Plain base-10 string parsed by `teburu_vba::Decimal`. |
| `date` | `value: f64` | Finite OLE Automation serial (`1899-12-30` epoch). |
| `string` | `value: string` | UTF-8 text. |
| `error` | `value: i32` | VBA `CVErr` number. |
| `object` | `description: string` | Descriptive only; only `"Nothing"` restores.
| `array` | `dims: [{lower, upper}], base_type: string, values: [VbaValueDto]` | Row-major elements; `product(dims) == values.len()`; non-empty base type. |
| `udt` | `type_name: string, fields: {name: VbaValueDto}` | Deterministic field map; restored field types are `Variant`. |

`VbaValueDto` is used in task arguments, report results, and journal capability/input payloads. Values that cannot be losslessly represented (opaque object references, borrowed runtime arrays/UDTs at encode time) fail closed rather than silently changing meaning.

---

## 7. Error mapping

Wire operations return `teburu_wire::runtime::RuntimeWireError` (shared with runtime-v1 to avoid adding facade error variants):

- `Json { context, source }` — malformed JSON, serde rejection, unknown fields, unknown enum variants, invalid Base64 value shape.
- `MalformedDocument { schema, reason }` — missing/mistyped envelope/schema header.
- `UnsupportedSchema { schema, found, expected }` — schema id mismatch.
- `UnsupportedSchemaVersion { schema, found, supported }` — zero/older/newer schema version.
- `Base64 { context, source }` — non-canonical or malformed/over-limit Base64.
- `NonFiniteNumber { context }` — NaN/±Infinity in numeric/date values.
- `InvalidValue { context, reason }` — domain validation failures (ids, paths, ranges, limits, summaries, opaque object restore, unknown static diagnostic codes, inconsistent snapshot/report state).
- `InvalidSchema` / `Validation` are not used by v1 VBA codecs; facade callers surface wire errors as `FacadeError::RuntimeWire`, and facade restore failures map domain snapshot errors to `RuntimeError::InvalidState`.

---

## 8. Tests and acceptance

- Wire tests in `crates/teburu-wire/tests/vba_wire.rs` cover canonical round-trips for every protocol variant, snapshot/journal/report/inventory DTOs, unknown-field/newer-version/unknown-variant refusal, Base64/limit rejection, invariant validation, opaque object fail-closed restore, static code allowlisting, and deterministic malformed-input/truncation/mutation fuzzing (no panics, fail-closed).
- Runtime integration tests in `crates/teburu/tests/vba_runtime_integration.rs` cover facade attach/invoke/forms/capabilities/events/transactional edits and snapshot JSON round-trip/resume parity.
- Inventory dashboards are generated from `crates/teburu-vba/data/*-inventory.json` and checked by `cargo run --locked -p teburu-vba --bin vba-inventory -- check`.
