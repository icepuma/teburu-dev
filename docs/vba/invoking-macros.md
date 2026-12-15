# Invoking VBA macros from Rust (and future TypeScript/WASM notes)

Macros are **never auto-run**. The host explicitly parses the read-only project, verifies protection if needed, constructs an interpreter/session with injected host services, and invokes a procedure/UDF or explicit event.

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
- `WorkbookHost` adapters: `MemoryWorkbook` (in-memory V3 metadata + effect log), `CoreWorkbookHost` (core `Workbook`), `DocumentWorkbookHost` (`WorkbookDocument` lossless edits). A facade/runtime recalculation adapter is a follow-up; current `WorksheetFunction`/`Evaluate` hooks delegate to the host.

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

- V3 formatting/validation/CF/comments/protection/properties/table/sort/filter/window/shape/chart metadata is persisted on `MemoryWorkbook` with deterministic `ObjectEffect` logs; `CoreWorkbookHost`/`DocumentWorkbookHost` fail closed with `vba.object.unrepresentable` where document/emission persistence is not yet available.
- `Workbook.Save`/`SaveAs`/`Close` are host-controlled; emission/persistence belongs to the host document layer, never the VBA engine, and `vbaProject.bin` is never rewritten.

## 6. Future TypeScript/WASM facade notes

The eventual `teburu-wasm` facade should remain a thin `wasm-bindgen` mirror of the same Rust API (no business logic):

- Expose workbook import/parse plus `Program::from_project`/session creation as opaque handles.
- Mirror `InputSpec`/`InputRequest`/`InputResponse`, `CapabilityRequest`/`CapabilityResult`, `ExecutionReport` events/effects, and resumable `VbaSession` calls synchronously in JS/Worker (async transport/UI is host-side; call `start`/`resume`/`provide_*` from worker message loop).
- Supply a browser `HostServices` adapter (fetch with allowlist/consent, IndexedDB/memory VFS, DOM form/message renderer, Clipboard API capability, environment map, deterministic clock/RNG for tests) honoring all policy/limits.
- Serialize requests/responses/events through `teburu-wire` DTOs (follow-up; workspace schemas in `docs/schema/runtime-v1.md`).
- Do not auto-run macros on load; expose explicit procedure/event invocation and pending-request lifecycle to JS; never expose arbitrary filesystem/network/COM/ActiveX/UI automation (only typed capabilities).
- Keep `teburu-vba` dependency graph unchanged and WASM-compatible; avoid ambient browser globals in Rust (inject via host adapter).

## 7. Tests and references

- `crates/teburu-vba/tests/runtime_smoke.rs`, `vba_capabilities.rs`, `vba_resume.rs`, `vba_object_model.rs`, `vba_object_model_v3.rs`, `vba_events.rs`, `vba_protection.rs`.
- API docs: `cargo doc -p teburu-vba --no-deps --all-features`.
