# VBA events, trust model, and no-auto-run policy

## Trust model

- **Macros are never auto-run.** Importing/opening a workbook parses `vbaProject.bin` read-only and initializes no procedures/events. The host must explicitly call `Interpreter::run`, `VbaSession::start`, or `VbaSession::trigger_event`/`dispatch_event`.
- **Read-only VBA project.** `vbaProject.bin` bytes are never rewritten; module/source additions, removals, edits, and recompression are unsupported. Structural document edits require the host/emission path and fail closed in the VBA bridge.
- **Protected projects.** Execution requires successful password verification when protection is present: `VbaProject::verify_password`, `ensure_executable_with_password`, or `ensure_executable_with_verifier` (e.g. `MsOvbaPasswordVerifier`). Verification decodes the MS-OVBA `DPB` password hash (null-encoding bitfields, 4-byte key, 20-byte SHA-1) and computes in-house SHA-1 over `password_mbcs || key` using the project code page, comparing in constant time. Missing/wrong passwords return `VbaError::ProtectedProject`; no cracking/brute force, no byte changes.
- **Object model and factories are opt-in.** `Interpreter::enable_object_model`/`set_workbook_host`; `Interpreter::enable_default_object_factories`/`allow_factory` for sandbox-safe `CreateObject` ProgIDs. Without opt-in, legacy placeholder diagnostics remain.
- **Sandbox:** `Declare` (Win32/DLL), `Shell`, arbitrary `CreateObject`/`GetObject`, registry, UI automation/IME/OS platform calls, and arbitrary ActiveX are denied statically where applicable and at runtime with stable diagnostic codes. `GetObject` is always denied (no shared running-object model). Host capabilities are deny-by-default (ADR-0014).
- **Determinism:** no ambient clock/RNG/locale/filesystem/network/clipboard/environment; injected services and deterministic mocks are required. Inputs/UI are typed requests, never blocking OS dialogs.

## Supported event families

Events are dispatched by `teburu_vba::events` and `Interpreter`/`VbaSession::trigger_event`:

| Family | Trigger / handler | Notes |
|---|---|---|
| Workbook explicit | `WorkbookEvent::WorkbookOpen` -> `Workbook_Open` / `ThisWorkbook_Open` (document modules named `ThisWorkbook`/`Workbook`, then other document modules) | Never fires on import; host triggers explicitly. |
| Workbook close/save | `WorkbookBeforeClose` (`Cancel` capture), `WorkbookBeforeSave(save_as_ui)` | Document module handlers; `Cancel` argument captured in `EventDispatchReport`. |
| Sheet change | `WorkbookEvent::SheetChange { sheet, range }` -> `Workbook_SheetChange` then `Worksheet_Change` | Handler ordering: workbook-level handlers first, then document module named after sheet, then other non-workbook document modules. Automatic triggers from object-model `Range.Value`/`Formula` writes and `Clear`/`ClearContents` are non-reentrant. |
| Sheet calculate | `WorkbookEvent::SheetCalculate { sheet }` -> `Worksheet_Calculate` | Triggered by object-model `Calculate`/`CalculateFull` and recalc notifications; non-reentrant. |
| Application | `WorkbookEvent::Application { name }` -> `Application_<name>` | Explicit host trigger. |
| Custom | `WorkbookEvent::Custom { name }` -> document/form procedures | Explicit host trigger. |
| Class custom events | `Public Event` in class modules + `RaiseEvent`; module variables and individual class fields receive events through `WithEvents` | Sinks bind on `Set`; cleared on reassignment/`Nothing`; handlers `<variable>_<event>` run in sink binding order. |
| `Implements` | Dispatch by the declared interface | A class that implements methods cannot supply the interface events. A failed `WithEvents` assignment returns [error 459](https://learn.microsoft.com/en-us/office/vba/language/reference/user-interface-help/this-component-doesn-t-support-this-set-of-events-error-459) and keeps the previous subscription. |
| UserForm / controls | `UserForm_Initialize` on `Load`/first `Show`; `<Control>_Change` after form submission; `UserForm_Click`; `UserForm_Terminate` on `Unload` | See [forms-inputs-messages.md](forms-inputs-messages.md). |
| Chart events | Explicit dispatch | Call `Interpreter::trigger_chart_event` with a document module, event and integer arguments. The interpreter checks the argument count and EnableEvents. It has no desktop event source. |

### `EnableEvents`, ordering, and limits

- `Application.EnableEvents = False` suppresses automatic event dispatch and returns `skipped_reason = events_disabled` in `EventDispatchReport`.
- Automatic events from macro mutations are non-reentrant: nested automatic events are suppressed while a handler runs.
- Errors, denials and suspensions in an automatic handler reach the statement that made the change. `On Error` in that macro can catch VBA errors.
- Explicit/custom event nesting is bounded by `EventLimits { max_depth (default 16), max_handlers (default 64) }`; exceeding limits returns `vba.events.depth_limit`/`vba.events.handler_limit`.
- Event handlers that suspend (`InputBox`, `MsgBox`, form, capability) are resumable through `VbaSession::trigger_event` / `start`; event context, sinks, and depths are part of the session snapshot/replay baseline.
- Handler side effects and `Cancel` capture are reported in `EventDispatchReport { handlers, cancelled, skipped_reason, ... }`.

## Events in object model / security review

- Event dispatch is explicit or non-reentrant; infinite event recursion is bounded by depth/handler limits.
- Event sinks resolve module variables and class fields and parsed class/document/form modules; no host reflection or arbitrary COM event connection exists.
- Event handler diagnostics never expose ambient host data; messages/prompts/forms route through the capability bridge and can be denied.
- Chart/ActiveX events are unsupported/fail-closed per object-model inventory (ActiveX is `sandbox_blocked_by_adr`).

## Example: invoking an event explicitly

```rust
use teburu_vba::{Interpreter, Program, ExecutionLimits, SandboxHost, WorkbookEvent, events};
let program = Program::from_source(
    "Public Sub Workbook_Open()\n    Sheet1.Range(\"A1\").Value = \"opened\"\nEnd Sub\n",
)?;
let mut interpreter = Interpreter::with_host(program, ExecutionLimits::default(), Box::new(SandboxHost::new()));
interpreter.enable_object_model();
let report = events::dispatch_event_interpreter(&mut interpreter, &WorkbookEvent::WorkbookOpen, &[])?;
assert_eq!(report.handlers.len(), 1);
```

Use `VbaSession::trigger_event(WorkbookEvent::...)` when handlers may suspend and resume.

## Tests

`crates/teburu-vba/tests/vba_events.rs`, `vba_resume.rs`, `vba_capabilities.rs`, `vba_security.rs`, `vba_protection.rs`.
