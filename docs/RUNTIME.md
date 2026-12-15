# Workbook runtime, bindings, requests, validation, and diagnostics guide

This guide covers the application runtime in `teburu-runtime`, the `teburu` facade `Runtime`, its JSON wire schemas ([runtime-v1](schema/runtime-v1.md)), and CLI commands ([CLI.md](CLI.md)).

## 1. Runtime model

`WorkbookRuntime` wraps an immutable base `WorkbookDocument` snapshot, an app-owned `BindingManifest`, options (`RecalcMode::Auto`/`Manual`, limits, environment), and runtime-owned **overlays**. What-if inputs never mutate the committed workbook/document; explicit document commits/emission are separate. A session state is:

- `Ready` — can accept inputs / run workflows / recalculate.
- `InputRequired` — suspended waiting for typed input/prompt/form responses (`pending_inputs()`).
- `CapabilityRequired` — suspended waiting for VFS/HTTP(S)/environment/clipboard/host-object/other capability results (`pending_capabilities()`).
- `Completed` — workflow/run completed with outputs/messages.
- `Failed` — run failed with typed diagnostics/errors.

`set_input`/`set_inputs` validate name/type/shape/constraints atomically, update overlays, mark results stale/dirty, and either recalculate (auto) or wait for `recalculate()` (manual). `read_output`/`read_outputs` enforce shape/type and return freshness metadata (`fresh`, revision/dirty info). `reset()` restores base state and invalidates pending requests; `revert_input(name)` removes one overlay; `snapshot()/restore()` provide in-memory checkpoints (restoring cancels active runs/pending requests); `export_session()`/wire session helpers produce reproducibility data.

## 2. Binding manifests

Manifests are versioned (`BINDING_MANIFEST_VERSION = 1`, schema `teburu.runtime.manifest.v1`) and stored beside app data—not inside the workbook package. See [runtime-v1 §2](schema/runtime-v1.md) for JSON shapes.

- **Inputs:** `name`, target (`cell`, `range`, `defined_name` with optional sheet scope, `table_region` with header/data/totals/all region, `workflow_argument`, `procedure_argument`, `prompt_field`, `form_field`, `message_response`, `host_input`, `file_input`), element type (`Number`, `Integer`, `Bool`, `Text`, `Date`, `Any`), shape (scalar or matrix/fixed rows×cols), constraints (min/max, min/max length, allowed values), default input value, overwrite policy (reject overwriting formula cells unless explicit overwrite policy allows), description.
- **Outputs:** `name`, target (`cell`, `range`, `defined_name`, `table_region`, `spill` anchor, `workflow_return`, `procedure_return`, `message_event`), type/shape, description; outputs may read spilled matrices and are validated/freshness-tracked. Non-workbook outputs read named workflow outputs/messages. Output Excel errors are values (`OutputValue::Error`), not `Err`.
- **Validation:** duplicate/reserved names, invalid defaults/constraints/shapes, target role compatibility (`TB-BIND-013..015`), missing sheets/names/tables, out-of-bounds ranges, ambiguous targets, formula-protected inputs, blank outputs, overlapping input/output targets, unused inputs, unbounded ranges, file-input media/size defaults, and form/prompt/argument schemas. Field-level diagnostics have stable codes.
- **Wire/serialization:** Rust builders (`BindingManifest::new().with_input(...)` + extended `BindingTarget` builders) and JSON encode/decode (`teburu_wire::runtime` / facade helpers) with canonical JSON, unknown-field rejection, newer-version refusal, and ordered migration framework. Extended target kinds are additive within manifest v1; old v1 manifests decode unchanged.

## 3. Typed values and conversions

- Input values: number, integer, bool, text, date, matrix of scalars, empty, blob/file handle; structured form responses arrive through form requests. Output values: numbers, integers, bools, text, dates, matrices, empty, blobs, and Excel errors (`#DIV/0!`, `#REF!`, `#NAME?`, `#VALUE!`, `#N/A`, `#SPILL!`, ...).
- Dates convert between typed civil dates and workbook Excel serials using the workbook's date system (1900 incl. fake leap day serial 60, or 1904).
- Overflow/shape/type/constraint/coercion failures return typed `ConversionError`/`RuntimeError` API errors; Excel-evaluated errors remain data in outputs and analysis.
- No `NaN`/`Infinity` in workbook values; matrices/arrays are bounded by limits.

## 4. Every input and capability is a typed request

Protocol schema version `REQUEST_PROTOCOL_VERSION = 1` (schema `teburu.runtime.protocol.v1`):

- **InputSpec/InputRequest/InputResponse** cover typed values, prompts, message-button responses, form fields, and file/blob handles. Requests carry stable id, kind, schema/type/shape/constraints, prompt/label, default, and policy/allowlist metadata. Responses are validated atomically; invalid/extra/mismatched/duplicate responses are rejected without corrupting state; decline/cancel are explicit.
- **CapabilityRequest/CapabilityResult** cover `VfsOperation` (read/write/list/delete/mkdir/etc. with path/value), `HttpRequestSpec`/`HttpResponse` (method/URL/headers/body/timeout/redirect policy and response status/headers/body), environment lookup, clipboard read/write, host object factory, external data, and custom capabilities. `CapabilityPolicy` carries domain allowlist/consent/max bytes/timeout/redirect metadata.
- **Messages and forms are outputs**, ordered and bounded: `MessageEvent` (title/text/buttons/icon/severity) and structured `FormSpec`/`FormFieldSpec` (control/type/defaults/validation/options). The library never renders UI; MsgBox/form button submissions come back as input responses/capability results.
- **Workflow execution:** Rust `Workflow`/`RuntimeTask` handlers register with `register_workflow`/`register_workflow_simple`; `run_workflow` runs until completion or suspension. Host loop: `run → inspect pending inputs/capabilities/messages → provide_input(s)/provide_capability_result(s) or decline → resume`. Pre-filled inputs/capabilities (`prefill_*`) must produce the same outcome as paused/resumed execution. Multiple sequential requests are supported; reset/cancel invalidates pending state; no hidden blocking waits.
- **Host providers/mocks:** `HostProvider` is the host registration hook; `HostProvider::descriptor()` exposes `HostProviderDescriptor` (sync input/capability flags, explicit suspend/resume support, input/capability byte limits, allowed capability families, declared input names). Returning `Some(response)` resolves synchronously; returning `None` is the explicit asynchronous suspend path (`InputRequired`/`CapabilityRequired`) and never blocks. `MockHost` provides deterministic in-memory VFS (confinement/read-only/quota), HTTP routes (allowlist/consent/error/timeout/redirect/size policy), environment map, clipboard, external data, host objects, file-picker selections (`with_file_picker_selection`), and scripted inputs for tests/offline runs; it never grants ambient filesystem/network access. `teburu-vba` capability requests map onto the same request/response concepts in the VBA bridge (`docs/vba/runtime-capabilities.md`).

## 5. Recalculation, freshness, and performance

- Batch `set_inputs` + auto recalc triggers at most one recalculation pass; manual mode collects changes until `recalculate()`. Fuel/limits are per call (`recalculate_with_limits`, restored after the call); recalculation is deterministic. `WorkbookRuntime` now drives calc's incremental `WorkbookSession` engine: unchanged formulas are not re-evaluated, dirty-subgraph results equal a fresh full recalculation (tested), spill/dynamic stabilization is handled by the engine, and full-evaluation fallback occurs when a session must be rebuilt (base replacement/reset/restore). `RecalcSummary` reports `evaluated` (cached values), `evaluated_this_pass`, `dirty_cells`, `changed`, `spill_count`, `error_cells`, `diagnostics`, `generation`, `epoch`, `full`, `fresh`, and `working_revision`; `WorkbookRuntime::last_recalc_summary()` exposes the latest summary. Spill-aware matrix outputs work for cell/range/spill bindings.
- Output metadata reports freshness (`fresh: true/false`, dirty/revision); stale reads return typed errors or surface staleness per options. Non-workbook outputs (`workflow_return`, `message_event`) are read from workflow outputs/messages and report freshness from completion/output presence.
- **Calculation provenance & persistence (M7-01/M7-02):** each recalculation produces a deterministic `GraphComputationOverlay` (`WorkbookRuntime::calculation_overlay()`) and calc-aware graph (`calculation_graph()`) merging authored/computed provenance, dirty flags, calc revision/epoch, computed scalar values, resolved dynamic `INDIRECT`/`OFFSET` edges, spill anchor→range/child relationships, and volatile/capability/host/external/unresolved markers. Bundle export with `persist_computed_values` stores this state (`document.computation` + manifest flag) plus enriched graph properties; restoring a bundle with persisted values restores a fresh runtime without recomputation (`restore_computation_state`), while omitting values retains markers/provenance and requires recalculation. Graph-only bundles preserve enriched graph records read-only.
- Performance/capacity guidance: use named batch bindings (`set_inputs`) rather than per-cell calls in loops, reuse runtime/session snapshots for what-if sweeps, bound matrices/requests/messages via options/limits, and avoid `export_session` on hot paths. See [PERFORMANCE.md](PERFORMANCE.md) for budgets and follow-ups.

## 6. Static validation, lints, and error attribution

- **Static validation (no recalc):** parse/opaque formulas, unknown names/functions, missing sheets/reversed 3D refs, invalid structured/table refs, unresolved external links, duplicate symbols/names/tables, cycles vs iterative settings, static spill conflicts, huge/unbounded ranges, volatile/dynamic/capability-function warnings, legacy array/data-table limitations, unused/overlapping bindings, formula-protected/blank/wrong-shaped outputs.
- **Reference-consistency lints** (configurable enable/disable, severity/confidence, false-positive controls): references to empty cells inside formulas, references outside used range/table bounds, inconsistent adjacent formula patterns (relative-reference fingerprint), self-references, suspicious hard-coded constants next to formula runs.
- **Full validation (`ValidationMode::Full`)** recalcs then builds `ErrorAnalysis`: all error-valued cells, error kinds, root causes vs propagated errors, cycle/spill/capability/limit causes, per-output `OutputErrorState`, affected outputs, bounded `ErrorExplanation` (`root_causes`, precedent path/traces, affected outputs/cells, dynamic edges, explanation text). `ValidationPolicy::Strict` blocks outputs on errors; `Lenient` surfaces errors alongside outputs. Reports and explanations have versioned JSON DTOs (`teburu.runtime.validation.v1`, `teburu.runtime.error-analysis.v1`, `teburu.runtime.error-explanation.v1`).
- **Introspection:** list bindings, current inputs/outputs, dirty/freshness state, `input_to_output_dependencies`, `outputs_affected_by_input`, `error_to_affected_outputs`; used by UI tooling and what-if impact displays.

## 7. Error-handling policy

1. **Excel error values** are data: returned in `OutputValue::Error`, error analysis, and diagnostics provenance. They never become `Err(...)` from `read_output`.
2. **API/conversion errors** (`RuntimeError`/`ConversionError`) are returned as `Err` for invalid manifests/bindings, bad host conversions, shape/constraint violations, unknown names, invalid state transitions, invalid/stale outputs in strict mode, exhausted limits/fuel, and invalid request responses.
3. **Missing host responses** are ordinary `Ok` sessions in `InputRequired`/`CapabilityRequired` with pending request lists (never hangs).
4. **Diagnostics** are structured findings with stable codes (prefixes `TB-BIND-*` including `TB-BIND-013..015` for extended target definitions/roles/fields, `TB-REQ-*`, `TB-CAP-*`, `TB-VAL-*`, `TB-LINT-*`, `TB-ERR-*`, `TB-LIMIT-*`), categories, severities, locations, related locations, and JSON serialization. `teburu_runtime::codes` is the source of truth; `docs/vba/diagnostics.md` covers VBA codes and `docs/functions/PARITY-NOTES.md` covers calculation parity notes.

## 8. CLI and JSON automation

`teburu validate`, `teburu run`, `teburu explain`, `teburu info`, `teburu emit`, and `teburu bundle export|import` expose these flows with JSON manifests/inputs/responses and deterministic exit codes (`0` success; `1` validation/model/workflow-failed/explanation-not-found; `2` usage/IO/schema/API/bundle error; `3` suspended `InputRequired`/`CapabilityRequired`). See [CLI.md](CLI.md) for schemas, response-plan automation (`teburu.cli.responses.v1`), and built-in prompt/form/message/VFS/HTTP/environment/clipboard/host-object/external/custom workflows.

## 9. Code example

```rust
use teburu::prelude::*;

// Construct runtime from imported workbook bytes + manifest JSON via facade helpers:
// let imported = ImportedWorkbook::from_bytes(&xlsx_bytes)?;
// let mut runtime = imported.runtime_from_manifest_json(&manifest_json)?;
// runtime.set_inputs_json(&inputs_json)?;
// let report = runtime.validate_json(/* mode/policy */)?;
// let outputs = runtime.read_outputs_json()?;
// runtime.reset();
```

See `crates/teburu/src/runtime.rs` and `crates/teburu-runtime/src/lib.rs` for runnable doctests and exact method signatures, `crates/teburu/RUST-EMBEDDING.md` for the full native embedding guide (long-lived service, bindings, batch/incremental loops, suspend/resume, validation, bundles, VBA, host providers, limits), and `crates/teburu/examples/` for runnable examples.

## 10. Synthetic end-to-end scenarios (M9-27)

`teburu-testkit::scenarios` catalogs five deterministic app scenarios used by native acceptance tests (`crates/teburu/tests/e2e_scenarios.rs`) and CLI parity tests:

- `quote-calculator` — cell inputs, subtotal/total/tier formulas; broken manifest/formula/cycle variants diagnosed by validation.
- `loan-model` — multi-sheet PMT/total formulas; broken variants cover error-valued outputs, error explanation, and invalid defaults.
- `unit-converter` — numeric/text inputs and label formula; broken variants cover shape/constraint violations.
- `inventory-rollup` — range matrix inputs, SUM/COUNTIF roll-ups; broken variants cover shape mismatch and blank-output warnings.
- `prompt-form-workflow` — cell + prompt/form/workflow/procedure/message-response/host/file input bindings, cell/workflow-return/message-event outputs, and a suspend/resume workflow emitting messages and named outputs.

Each scenario carries canonical manifest and input JSON documents validated by testkit tests; facade tests build synthetic `.xlsx` bytes from the cell specs, run inputs → recalc → validate → outputs, and exercise lossless bundle computation persistence/restore and typed construction errors.
