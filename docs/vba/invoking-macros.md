# Invoking VBA macros from Rust (and future TypeScript/WASM notes)

Macros are **never auto-run**. The host explicitly parses the read-only project, verifies protection if needed, constructs an interpreter/session with injected host services, and invokes a procedure/UDF or explicit event. Hosts using the workbook/runtime facade should prefer the integrated `teburu::Runtime` surface in [§6](#6-runtimefacade-integration-teburu-runtime); the lower-level `teburu_vba` API in §1–§5 remains available for custom hosts and tests.

> **Wire schemas:** versioned `teburu.vba.*.v1` codecs live in `teburu_wire::vba` and are specified in [docs/schema/vba-v1.md](../schema/vba-v1.md).

## 1. Parse and verify a project

```rust
use teburu_vba::{ParserLimits, Program, VbaProject};

// bytes = read-only vbaProject.bin extracted by the host/OOXML layer
let project = VbaProject::parse(&bytes)?;
// If the project is protected, verify password first (no cracking/no byte changes):
if project.is_protected() {
    project.ensure_executable_with_password(Some(host_supplied_password))?;
} else {
    project.ensure_executable()?;
}
let program = Program::from_project(&project, &ParserLimits::default())?;
```

- `VbaProject::parse` never modifies input bytes.
- `ensure_executable_with_password` / `ensure_executable_with_verifier` return `VbaError::ProtectedProject` on missing/wrong password. `VbaProject::verify_password` returns `Ok(false)` for unverifiable placeholder DPB values; hosts can supply a custom `ProjectPasswordVerifier`.
- `Program::from_source` is convenient for tests/UDF snippets; `Program::from_project` compiles all modules with a symbol index and diagnostics (`program.diagnostics()`).

## 2. Configure host services and object model

```rust
use teburu_vba::{
    ExecutionLimits, Interpreter, SandboxHost, WorkbookHost, MemoryWorkbook,
};

let mut host = SandboxHost::new()
    .with_clock(43831.5, 43200.0)      // deterministic VBA date serial + timer
    .with_locale("en-US")
    .with_code_page(1252)              // optional legacy byte-string policy
    .with_input("Ada")                 // pre-filled InputBox
    .with_message_response(1);         // pre-filled MsgBox vbOK
let mut interpreter = Interpreter::with_host(
    program,
    ExecutionLimits::default(),
    Box::new(host),
);
// Opt-in object model backed by a deterministic or document host:
interpreter.set_workbook_host(Box::new(MemoryWorkbook::new("Book1").with_sheet("Data")));
// Opt-in sandbox-safe CreateObject factories (never arbitrary COM):
interpreter.enable_default_object_factories();
```

- `DefaultHost` denies clock/input/message/environment/file/network capabilities.
- `FixedHost` provides fixed clock/RNG/env/input/message queue helpers.
- `SandboxHost` provides in-memory VFS/network mock/environment/clipboard/pickers/forms/external object factories; default deny-by-default unless configured.
- Implement `HostServices::resolve_capability` for native/browser adapters (workspace filesystem, fetch/HTTP transport, editor UI prompts/forms, clipboard). All requests carry policy/limits and return typed results.
- `WorkbookHost` adapters: `MemoryWorkbook` (in-memory V3 metadata + effect log), `CoreWorkbookHost` (core `Workbook`), `DocumentWorkbookHost` (`WorkbookDocument` lossless edits), and `RuntimeWorkbookHost` (lossless `WorkbookDocument` edits + `teburu-calc` evaluation/recalculation for the runtime/facade bridge). `WorksheetFunction`/`Evaluate` hooks delegate to the host; with `RuntimeWorkbookHost`, unknown worksheet functions fail closed with `vba.object.worksheet_function_unavailable` and formula results read from the runtime evaluation cache/overlays.

## 3. Run a procedure or UDF

```rust
use teburu_vba::Value;

match interpreter.run("Main", &[Value::Long(3)]) {
    Ok(value) => println!("result: {value:?}"),
    Err(error) => eprintln!("failed: code={} detail={error:?}", error.code()),
}
```

- Procedure lookup is deterministic and case-insensitive; `Application.Run` can call `"Proc"`, `"Module.Proc"`, `"'Module'.Proc"` with positional/named/omitted args (bounded by `max_call_depth`).
- Host-callable macros/UDFs are ordinary `Sub`/`Function` procedures; `Public` visibility/`Option Explicit` and symbol diagnostics apply. `Program::diagnostics()` exposes static symbol errors/warnings (including sandbox denials).
- `Interpreter::steps_used()` reports fuel consumed; `execution_events()` exposes messages/prompts/forms/file/network/host-control effects and denials for direct runs.

## 4. Resumable run with `VbaSession`

Use `VbaSession` when prompts/messages/forms/capabilities may suspend:

```rust
use teburu_vba::{SessionOutcome, VbaSession};

let mut session = VbaSession::new(interpreter);
match session.start("Main", &[]) {
    SessionOutcome::Completed(report) => {
        let value = report.result.clone();
        let events = report.events.clone();
    }
    SessionOutcome::InputRequired { pending, report } => {
        match &pending.kind {
            teburu_vba::PendingInteractionKind::Input(_) => {
                session.provide_input(&pending.id, "answer")?;
            }
            teburu_vba::PendingInteractionKind::Message(_) => {
                session.provide_message(&pending.id, 1)?;
            }
            teburu_vba::PendingInteractionKind::Capability(_) => {
                // resolve with CapabilityResult per request kind
            }
        }
    }
    SessionOutcome::Failed(report) => {
        eprintln!("{}", report.diagnostic_code().unwrap_or("unknown"));
    }
}
```

- Events: `session.trigger_event(WorkbookEvent::WorkbookOpen)` (never auto-run).
- Snapshots: `let snap = session.snapshot();` / `session.restore_snapshot(snap)?` for host-side pause/continue.
- Cancel/timeout/decline helpers map deterministically; see [forms-inputs-messages.md](forms-inputs-messages.md).
- Resume uses deterministic journal replay from the pre-run baseline, not native serialized VM frames; hosts must be deterministic for the first resolution of each interaction.

## 5. Object-model example (V3)

```rust
let program = Program::from_source(r#"
Function Main() As String
    Sheet1.Range("A1").Value = 10
    Sheet1.Range("A1").Interior.Color = RGB(255, 0, 0)
    Sheet1.Range("A1").NumberFormat = "0.00"
    Main = CStr(Sheet1.Range("A1").Value)
End Function
"#)?;
let mut interpreter = Interpreter::with_host(program, ExecutionLimits::default(), Box::new(SandboxHost::new()));
interpreter.set_workbook_host(Box::new(MemoryWorkbook::new("Book1")));
let value = interpreter.run("Main", &[])?;
```

- V3 formatting/validation/CF/comments/protection/properties/table/sort/filter/window/shape/chart metadata is persisted on `MemoryWorkbook` with deterministic `ObjectEffect` logs; `CoreWorkbookHost`/`DocumentWorkbookHost`/`RuntimeWorkbookHost` fail closed with `vba.object.unrepresentable` where document/emission persistence is not yet available.
- `RuntimeWorkbookHost` commits cell value/formula writes and `ClearContents` through `WorkbookDocument` lossless edits/revision tracking; `Clear` with format removal and V3 metadata/table/name mutations fail closed. Structural sheet/row/column edits remain unsupported until F3.
- `Workbook.Save`/`SaveAs`/`Close` are host-controlled; emission/persistence belongs to the host document layer, never the VBA engine, and `vbaProject.bin` is never rewritten.

## 6. Runtime/facade integration (`teburu::Runtime`)

`teburu::Runtime` owns an optional `VbaRuntimeBridge` (`teburu_vba::VbaRuntimeBridge`) that registers an internal runtime workflow (`teburu.vba.macro`) and maps VBA interactions into the existing runtime `InputRequest`/`CapabilityRequest` state machine. VBA project bytes are parsed read-only, attached explicitly, and never modify the workbook package.

### 6.1 Attach and run

```rust
use teburu::runtime::Runtime;
use teburu::teburu_runtime::{BindingManifest, RuntimeOptions};
use teburu::teburu_vba::VbaAttachOptions;

let mut runtime = Runtime::from_document(
    document, // committed WorkbookDocument (for example from ImportedWorkbook)
    BindingManifest::new(),
    RuntimeOptions::default(),
)?;
runtime.attach_vba(
    &project_bytes, // vbaProject.bin bytes; never mutated
    VbaAttachOptions::default()
        .with_password("secret") // only for protected projects; no cracking
        .with_events_enabled(true),
)?;

// Explicit invocation only; Sub/Functions return RunOutcome.
let outcome = runtime.run_macro("Module1.Main", &[])?;
match outcome.state {
    teburu::teburu_runtime::SessionState::Completed => {
        // outcome.outputs["result"], runtime.vba_report(), runtime.vba_result()
    }
    teburu::teburu_runtime::SessionState::InputRequired => {
        // answer via runtime::Runtime::provide_inputs / decline_input
    }
    teburu::teburu_runtime::SessionState::CapabilityRequired => {
        // answer via runtime::Runtime::provide_capability_results / decline_capability
    }
    _ => {}
}
```

Key facade methods:

- `attach_vba(bytes, VbaAttachOptions)`, `has_vba()`, `vba_inventory()`, `vba_inventory_json()`.
- `run_macro(proc, &[Value])`, `run_macro_with_options`, `run_macro_with_input_values` (runtime `InputValue` arguments converted using the document date system).
- `trigger_vba_event(WorkbookEvent)` plus `trigger_vba_workbook_open`, `trigger_vba_before_close`, `trigger_vba_before_save(save_as_ui)`, `trigger_vba_sheet_change(sheet, range)`, `trigger_vba_sheet_calculate(sheet)`, `trigger_vba_application_event(name)`, `trigger_vba_custom_event(name)`.
- `vba_report()`, `vba_result()`, `vba_session_state()`, `vba_event_report()`, `vba_report_json()`, `pending_forms()`.
- `vba_snapshot_dto()` / `vba_snapshot_json()` and `restore_vba_snapshot_dto()` / `restore_vba_snapshot_json()` for the versioned session snapshot (`teburu.vba.session-snapshot.v1`).

### 6.2 Interaction protocol mapping

- `InputBox` maps to runtime `InputSpec::Prompt`; respond with `provide_inputs([InputResponse::new(id, InputValue::Text(...))])`.
- `MsgBox` maps to runtime `InputSpec::MessageButton` and emits runtime `MessageEvent` values; respond with a button id (`"ok"`, `"cancel"`, ...) or 1-based button index.
- UserForms (`Show` / `Load`) map to runtime `InputSpec::Form`; `pending_forms()` exposes structured specs and responses use `InputValue::Form({field: value})` with validation/default/required rules enforced by the runtime (invalid responses are rejected atomically, leaving the pending request intact).
- Standard runtime capabilities are used where a direct shape exists: VFS `Read`/`Write`/`Exists`/`List`/`CreateDir`/`Remove` and HTTP/environment/clipboard/host-object/external-data requests. VBA-only extensions use runtime `CapabilityKind::Custom` with documented names: `vba.vfs.append`, `vba.vfs.stat`, `vba.vfs.chdir`, `vba.vfs.curdir`, `vba.vfs.rmdir`, `vba.file_picker`, and `vba.host_control`. Paths translate backslash separators to `/` and collapse repeated segments deterministically.
- Decline/cancel/timeout follow the runtime session semantics and produce typed `vba.capability.*`, `vba.network.timeout`, or `vba.protocol.*` diagnostics; runtime response validation errors occur before the VBA bridge sees the reply.

### 6.3 Events, recalculation, and transactional edits

- Events are explicit only (`Workbook_Open` is never auto-run). `WorkbookEvent` dispatch reports (`handlers`, `cancelled`, `skipped_reason`) are available through `vba_event_report()`; `Application.EnableEvents = False` yields `skipped_reason = "events_disabled"`.
- `RuntimeWorkbookHost` uses `teburu-calc` for `Evaluate`, `WorksheetFunction`, formula reads, automatic/manual calculation modes, and recalculation. Before each run the bridge reloads the committed runtime document, input overlays, and runtime-evaluated formula cache; macro cell/formula writes update the working document and recalculate according to the document calculation mode.
- **Transactional edits:** suspended runs do not commit. On `Completed`, the bridge commits the host document to the runtime base via `WorkbookRuntime::replace_base_document` and recalculates in auto mode; on failure/cancel/decline/timeout it reloads the committed base document, so failed runs leave no partial edits. Signed or edit-blocked documents fail closed without mutation.
- Lateral runtime/resume calls (`provide_inputs`, `provide_capability_results`, `decline_*`, `cancel`, `reset`, `restore`) synchronize the VBA bridge through the normal runtime state machine.

### 6.4 Snapshots and wire JSON

- `vba_snapshot_json()` emits canonical `teburu.vba.session-snapshot.v1` JSON (state, task, resolved interaction journal, pending request, limits/host config, report). `restore_vba_snapshot_json()` requires an attached bridge with a matching host configuration and validated limits; waiting snapshots resume through the normal runtime response APIs with identical results/fuel/effects, while completed/failed snapshots are surfaced without re-execution.
- `vba_report_json()` emits `teburu.vba.execution-report.v1`; `vba_inventory_json()` emits `teburu.vba.inventory.v1`.
- Standalone protocol DTO codecs (`teburu.vba.protocol.v1`) live in `teburu_wire::vba` and can be used by native/TypeScript/browser host adapters for pending interactions, replies, capability requests/results, form specs, messages, and execution events. See [docs/schema/vba-v1.md](../schema/vba-v1.md).

### 6.5 Verification coverage

- `crates/teburu-vba/tests/runtime_integration.rs`: `RuntimeWorkbookHost`, `DeferAllHost`, protocol mapping, session state snapshots, bridge attach/password paths.
- `crates/teburu-vba/tests/vba_runtime_gaps.rs`: runtime-library gap closure (`CallByName`, `FileAttr`, `Loc`, `Spc`, `Tab`, `Erl`, `Format`, byte strings, host controls).
- `crates/teburu-wire/tests/vba_wire.rs`: canonical codecs, validation, limits, fail-closed malformed-input fuzzing.
- `crates/teburu/tests/vba_runtime_integration.rs`: facade attach/invoke/forms/prompts/messages/capabilities/events/recalc/rollback/snapshots/emit/reimport.

## 7. Future TypeScript/WASM facade notes

The eventual `teburu-wasm` facade should remain a thin `wasm-bindgen` mirror of the same Rust API (no business logic):

- Expose workbook import/parse plus `Program::from_project`/session creation as opaque handles.
- Mirror `InputSpec`/`InputRequest`/`InputResponse`, `CapabilityRequest`/`CapabilityResult`, `ExecutionReport` events/effects, and resumable `VbaSession` calls synchronously in JS/Worker (async transport/UI is host-side; call `start`/`resume`/`provide_*` from worker message loop).
- Supply a browser `HostServices` adapter (fetch with allowlist/consent, IndexedDB/memory VFS, DOM form/message renderer, Clipboard API capability, environment map, deterministic clock/RNG for tests) honoring all policy/limits.
- Serialize requests/responses/events through `teburu-wire::vba` DTOs (`teburu.vba.*.v1`; see [docs/schema/vba-v1.md](../schema/vba-v1.md)) and runtime `teburu-wire::runtime` DTOs (`docs/schema/runtime-v1.md`). The existing `teburu-wasm` bindings are not changed by this slice; mapping these Rust wire schemas into worker/JS APIs remains follow-up work.
- Do not auto-run macros on load; expose explicit procedure/event invocation and pending-request lifecycle to JS; never expose arbitrary filesystem/network/COM/ActiveX/UI automation (only typed capabilities).
- Keep `teburu-vba` dependency graph unchanged and WASM-compatible; avoid ambient browser globals in Rust (inject via host adapter).

## 8. Tests and references

- `crates/teburu-vba/tests/runtime_smoke.rs`, `vba_capabilities.rs`, `vba_resume.rs`, `vba_object_model.rs`, `vba_object_model_v3.rs`, `vba_events.rs`, `vba_protection.rs`, `vba_runtime_gaps.rs`, `vba_coverage.rs`, `runtime_integration.rs`.
- `crates/teburu-wire/tests/vba_wire.rs` and `crates/teburu/tests/vba_runtime_integration.rs`.
- Wire schemas: [docs/schema/vba-v1.md](../schema/vba-v1.md).
- API docs: `cargo doc -p teburu-vba -p teburu-wire -p teburu --no-deps --all-features`.
