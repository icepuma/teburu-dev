# VBA runtime capabilities, resumable bridge, events, forms, and protection

> **Status:** Implemented slice overview (updated 2026-12-15) for `crates/teburu-vba`, `teburu-runtime`, `teburu-wire`, and the `teburu` facade (including runtime/facade integration and runtime-library gap closure).
> **See also:** [runtime-library-coverage.md](runtime-library-coverage.md) (Format/byte-string/host-control/gap closure), [object-model-matrix.md](object-model-matrix.md) (V3 formatting/validation/CF/comments/protection/tables/sort/filter/shapes/charts/windows + representability matrix), [forms-inputs-messages.md](forms-inputs-messages.md), [events-trust.md](events-trust.md), [capabilities-security.md](capabilities-security.md), [diagnostics.md](diagnostics.md), [invoking-macros.md](invoking-macros.md). Coverage inventories/dashboards: [runtime-library-dashboard.md](../../crates/teburu-vba/data/runtime-library-dashboard.md), [object-model-dashboard.md](../../crates/teburu-vba/data/object-model-dashboard.md), [language-dashboard.md](../../crates/teburu-vba/data/language-dashboard.md).
> **Related:** [ADR-0007](../adr/0007-vba-sandbox-and-coverage.md), [ADR-0009](../adr/0009-input-and-capability-api.md), [ADR-0014](../adr/0014-vba-capability-sandbox.md), [ADR-0018](../adr/0018-vba-resumable-interpreter.md), [ADR-0022](../adr/0022-vba-language-and-runtime-semantics.md), [UNVERIFIED-PARITY.md](../UNVERIFIED-PARITY.md), [object-model-matrix.md](./object-model-matrix.md).

## 1. Typed capability requests and sandbox host

All host-dependent VBA interactions flow through typed values in
`teburu_vba::capability`:

- `CapabilityKind`: `Vfs(VfsOperation)`, `Http(HttpRequest)`,
  `EnvironmentLookup`, `Clipboard(ClipboardOperation)`,
  `FilePicker(FilePickerRequest)`, `FormShow { name, spec }`,
  `HostObject(HostObjectRequest)`, `ExternalData`.
- `CapabilityPolicy`: allowlist, `require_consent`, `max_bytes`, `timeout_ms`,
  `allow_redirects`, `max_redirects`.
- `CapabilityRequest { id, kind, policy, description, origin }` and
  `CapabilityResult` (`Vfs`, `Http`, `Environment`, `Clipboard`,
  `FilePicker`, `Form`, `HostObject`, `ExternalData`, `Denied`, `Failed`,
  `Timeout`, `Cancelled`).
- `HostServices::resolve_capability(&mut self, &CapabilityRequest) ->
  HostReply<CapabilityResult>` (default: environment falls back to the legacy
  `environ` map; everything else is denied).

`SandboxHost` (`teburu_vba::SandboxHost`) is the deterministic in-crate
provider: `VirtualFileSystem`, `NetworkRuntime<MockTransport>`,
`EnvironmentMap`, `ClipboardStore`, picker/form queues, allowlisted external
host objects, fixed clock/RNG/locale, and prompt/message queues. Capability
features are opt-in (`with_default_vfs`, `with_network`, `with_environment`,
`with_picker_selection`, `with_form_response`, `with_external_object`); the
default denies everything.

## 2. Resumable execution (`VbaSession`)

`VbaSession` wraps an `Interpreter` and exposes:

- `start(procedure, args) -> SessionOutcome` (procedure tasks) and
  `trigger_event(WorkbookEvent) -> SessionOutcome` (event tasks).
- `resume(InteractionReply)` plus typed helpers `provide_input`,
  `provide_message`, `provide_capability(request_id, result)`, `decline`,
  `cancel_pending`, `timeout`.
- `reset`, `cancel`, `snapshot() -> ExecutionSnapshot`,
  `restore_snapshot(snapshot)`, and serializable `export_state() ->
  SessionStateSnapshot` / `from_state(interpreter, snapshot)` for wire
  snapshots (`teburu.vba.session-snapshot.v1`).
- `state() -> SessionState` (`Ready`, `InputRequired`, `Completed`, `Failed`,
  `Cancelled`), `pending() -> Option<PendingInteraction>`, `report()` and
  `journal_len()`.
- `ExecutionReport`: `state`, `result`, `error`, `steps`, ordered `events`
  (`Message`, `Prompt`, `FormShown`, `FormResult`, `File`, `Network`,
  `EnvironmentLookup`, `Clipboard`, `FilePicker`, `HostObjectCreated`,
  `PolicyDenied`), `pending`, `resumes`; helpers `messages()`,
  `file_effects()`, `network_effects()`, `diagnostic_code()`.

### Resume strategy and limitations

When a prompt/message/capability suspends, the session snapshots the
**pre-run baseline** of interpreter state (module globals, `Static` locals,
class/collection objects with alias-preserving deep clones, `Err`, RNG,
fuel/step counter, host objects, object-model/workbook bridge state, open VBA
file buffers, `Dir` iteration, event sinks/event limits) and records a
deterministic journal of resolved interactions (clock/timer/RNG seed, prompts,
messages, capabilities including their effects). On resume it restores the
pre-run baseline and deterministically replays the task from its start;
journaled interactions are answered without re-invoking the host and the
logical fuel counter is restored to its pre-suspension value at the journal
boundary. Consequences:

- Paused/resumed execution has exact result/fuel/effect parity with pre-filled
  execution for deterministic hosts (covered by tests).
- Locals, call stack, module/class state, event handling state, and open file
  buffers are preserved *semantically* by replay; frames are not serialized
  natively. Hosts must be deterministic for the first resolution of each
  interaction (the journal freezes subsequent replays).
- Invalid requests/responses are rejected atomically (wrong id, wrong reply
  kind) leaving the session suspended with unchanged pending/journal state.
- Deterministic mapping: cancel of `InputBox` returns `""`; cancel of `MsgBox`
  returns `vbCancel` (2); cancelled forms keep values set by `Initialize` and
  skip change events; decline yields typed `vba.capability.*` denial
  diagnostics; timeout yields typed `vba.capability.timeout` (or
  `vba.network.timeout` for HTTP). Resume count is bounded
  (`with_max_resumes`, default 1024).

## 3. Events

- Explicit host triggers only: `Workbook_Open`, `Workbook_BeforeClose`
  (`Cancel` capture), `Workbook_BeforeSave(save_as_ui)` (`Cancel` capture),
  `SheetChange { sheet, range }` (`Workbook_SheetChange` then
  `Worksheet_Change`, then `Worksheet_Calculate` for
  `SheetCalculate { sheet }`), `Application { name }` ->
  `Application_<name>`, and `Custom { name }` -> document/form procedures.
- Handler ordering: workbook-level handlers in document modules named
  `ThisWorkbook`/`Workbook` first, then other document modules; worksheet
  handlers in a document module named after the sheet first, then other
  non-workbook document modules.
- `Application.EnableEvents = False` suppresses dispatch
  (`skipped_reason = events_disabled`).
- Automatic events from macro mutations (`Range.Value/Formula` writes,
  `Clear`/`ClearContents`, `Calculate`) are non-reentrant: nested automatic
  events are suppressed while a handler runs. Explicit/custom event nesting is
  bounded by `EventLimits { max_depth (default 16), max_handlers (default 64) }`
  with typed `vba.events.depth_limit` / `vba.events.handler_limit`.
- Custom events: class `Public Event` + `RaiseEvent`. Module and class-field
  `WithEvents` variables bind to class instances on `Set` (also cleared on
  reassignment/`Nothing`); handlers `<variable>_<event>` run in sink binding
  order. `Implements Interface` falls back to `Interface_Member` methods.
- Form/control events: `UserForm_Initialize` on `Load`/first `Show`,
  `<Control>_Change` for changed fields after submission, `UserForm_Click`,
  `UserForm_Terminate` on `Unload`.
- Handlers that suspend are resumable through `VbaSession::trigger_event` or
  session `start`.
- Limitations: automatic chart events, ActiveX control events, and interface assignment checks remain open.
  `TypeOf` recognizes declared interfaces. Automatic `SheetChange` triggers only for object-model
  mutations made by the host-bridge object model.

## 4. UserForms / designer support

- Synthetic textual designer streams live in the `<Form>/f` CFB stream
  (generated by `FixtureModule::with_designer`). Format: `VERSION 5.00`,
  nested `Begin {GUID} ControlType ... End` blocks with `Property = Value`
  lines. Parsed by `parse_form_designer` / `parse_project_forms`.
- Controls map to `FormSpec` fields (`TextBox`, `ComboBox`, `ListBox`,
  `CheckBox`, `OptionButton`, `ToggleButton`, `SpinButton`, `ScrollBar`,
  `DTPicker`, `RefEdit`) with types (`Text`, `MultilineText`, `Integer`,
  `Number`, `Bool`, `Date`, `Choice`), defaults, `Required`, `MinValue`/
  `MaxValue`, `MinLength`/`MaxLength`, `AllowedValues`, `RequiredPrefix`,
  options, and control events. `Label`/`CommandButton`/`Frame` remain controls
  but not input fields. Malformed/oversized/too-deep/duplicate-control
  streams return deterministic `FormDesignerError` codes.
- `OrderForm.Show` / `Load OrderForm` / `Unload OrderForm` / `OrderForm.Hide`
  use the capability bridge (`CapabilityKind::FormShow`), suspend when the
  host defers forms, and validate submissions atomically (unknown fields,
  required fields, type/range/length/choice/prefix violations, response size).
- The [MS-OFORMS](https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-oforms/219bef34-8932-4287-853d-f8e1dd73edb1) reader accepts flat built-in sites in the binary `f` stream. It reads names and control types. Nested and custom controls are unsupported. It does not import control values from the companion `o` stream or modify the project.

## 5. Virtual filesystem (`teburu_vba::vfs`)

- `VirtualFileSystem` mount table (`VfsMountConfig`: per-mount read-only,
  case-insensitive lookup, `VfsQuotas { max_file_bytes, max_files,
  max_total_bytes }`). Paths use `/` or `\`; first component selects a mount.
- Rejections (`VfsError::InvalidPath`): absolute paths, drive letters,
  UNC/device prefixes (`\\?\`, `\\.\`), `:`, NUL/control/bidirectional-override
  characters, `..` traversal, trailing `.`/space components, reserved device
  names (`CON`, `PRN`, `AUX`, `NUL`, `COM1..9`, `LPT1..9`), overlong paths.
- Mutations are atomic against quotas, produce `FileEffect` records, and can
  be discarded by `snapshot()`/`restore_snapshot()`. The VFS is in-memory
  only; no ambient OS filesystem access exists.
- VBA file statements: `Open For Input/Output/Append/Binary/Random`,
  `Access`, `Len =`, `Close`, `Print #` (numeric leading space, `;`/`,` zones,
  newline), `Write #` (quoted strings, `#TRUE#`/`#FALSE#`, `#date#`), `Input #`,
  `Line Input #`, `Get`/`Put`/`Seek`, `Kill`, `MkDir`, `RmDir`, `ChDir`,
  `ChDrive`, `FileCopy`, `Name`, `Reset`. Files are buffered and flushed via
  VFS `Write` on `Close`/`Reset`; errors map to VBA error numbers (52, 53, 54,
  55, 58, 61, 62, 67, 68, 70, 75, 76).
- Functions: `Dir` (wildcards, iteration), `FileLen`, `FileDateTime`,
  `FreeFile`, `EOF`, `LOF`, `Seek`, `Input`, `GetAttr`, `CurDir`; `SetAttr`
  and `Dir(attributes)` return typed unsupported diagnostics.
- `CreateObject("Scripting.FileSystemObject")` maps to VFS (`FileExists`,
  `FolderExists`, `CreateFolder`, `DeleteFile`, `DeleteFolder`, `CopyFile`,
  `MoveFile`, `BuildPath`, path-component helpers, `OpenTextFile`,
  `CreateTextFile`); `TextStream` supports `ReadAll`, `ReadLine`, `Read`,
  `Write`, `WriteLine`, `WriteBlankLines`, `Skip`, `SkipLine`, `AtEndOfStream`,
  `AtEndOfLine`, `Line`, `Close` (flushes through VFS).
- `CreateObject("ADODB.Stream")` is blob-backed (`Open`, `Close`, `WriteText`,
  `ReadText`, `Write`, `Read`, `Position`, `Size`, `Type`, `Charset`, `State`,
  `SaveToFile`, `LoadFromFile` via VFS).
- Limitations: `Get`/`Put` serialize strings/bytes/numerics, not arbitrary
  UDTs; append/text modes are UTF-8-lossy for non-UTF-8 bytes; `Name`/`FileCopy`
  are not transactional across separate capability calls; `TextStream.Line`/
  `Column` assignment and FSO `DriveExists`/file-object metadata are
  unimplemented; unsupported FSO members return `vba.object.fso_member_unsupported`.

## 6. Network transport

- `NetworkPolicy`: `allowed_domains` (exact, `*.suffix`, `*`; suffix-safe),
  `require_consent`, `max_request_bytes`, `max_response_bytes`, `timeout_ms`,
  `max_redirects`, `follow_redirects`, `max_requests`, `allow_private_network`
  (default false), `allowed_methods`, `allowed_ports`.
- URL validation rejects non-http(s), userinfo (`@`), percent-encoded host,
  backslashes, whitespace/control chars, invalid ports, overlong URLs.
  SSRF protection blocks `localhost`, `*.localhost`, loopback, private,
  link-local, CGNAT, multicast, unspecified, and IPv4-mapped private IPv6
  targets even when allowlisted unless `allowing_private_network()` is set.
- `NetworkRuntime` also calls `Transport::resolve` for each host name, before the
  request and every redirect. It blocks the request if any returned address is
  private. A transport must implement `resolve` and connect only to an address
  that it returned. Without it, requests to host names fail.
- A host that answers a pending HTTP request itself, including JavaScript hosts
  with `deferHttp`, must resolve the name, check the address and repeat the check
  for redirects. Rust hosts can use `teburu_vba::is_private_address`.
- Header validation rejects CR/LF/NUL, invalid names, too many headers, and
  restricted headers (`Host`, `Content-Length`, `Transfer-Encoding`,
  `Connection`, `Upgrade`). Redirects are revalidated per hop (host allowlist,
  SSRF, loop detection, max redirects); 303/301/302 POST switches to GET.
- `NetworkRuntime<T: Transport>` enforces policy/limits and returns
  `NetworkEffect`; `MockTransport` provides deterministic routes
  (`MockResponse::Respond`/`Timeout`/`Fail`). TLS/proxy/DNS/sockets are entirely
  host-side.
- VBA: `WEBSERVICE(url)` GET capability; `CreateObject` ProgIDs
  `MSXML2.XMLHTTP`, `MSXML2.XMLHTTP.6.0`, `MSXML2.ServerXMLHTTP`,
  `MSXML2.ServerXMLHTTP.6.0`, `WinHttp.WinHttpRequest`,
  `WinHttp.WinHttpRequest.5.1`; methods `Open` (credentials rejected),
  `setRequestHeader`, `Send` (suspends when host returns Pending),
  `Abort`, `getResponseHeader`, `getAllResponseHeaders`, `waitForResponse`,
  properties `Status`, `StatusText`, `ResponseText`, `ResponseBody`,
  `ReadyState`, `Timeout`. `responseXML` is unsupported.
- Async suspension resumes through `VbaSession::provide_capability` with a
  typed `CapabilityResult::Http`; malformed/mismatched responses are rejected.
- Limitations: no engine-side TLS/proxy/DNS; real host adapters must enforce
  their own transport policy in addition to engine policy metadata.

## 7. Environment, clipboard, file picker

- `EnvironmentMap` bounds (name/value bytes, entries, optional allowlist) and
  disabled mode; `Environ` returns `""` for missing entries when the host map
  is enabled, and typed `vba.capability.environment_unavailable` when disabled.
- `ClipboardStore` bounded text/blob with `ClipboardLimits`; host object
  `CreateObject("Teburu.Clipboard")` (also `Clipboard`,
  `New:{1C3B4210-F441-11CE-B9EA-00AA006B1A69}`) with `SetText`/`GetText`/
  `SetData`/`GetData`/`Clear`; over-limit returns `vba.clipboard.limit_exceeded`.
- `Application.GetOpenFilename` / `GetSaveAsFilename` raise
  `CapabilityKind::FilePicker` with `FilePickerPolicy`/queues; cancellation
  returns `False`/`""`; pickers can suspend (`defer_pickers`).

## 8. Host object factories

- Opt-in allowlist: `Interpreter::enable_default_object_factories()` or
  `allow_factory(prog_id)`; without it `CreateObject` (even for built-in safe
  ProgIDs) returns `vba.sandbox.createobject_blocked`.
- Built-ins: `Scripting.Dictionary` (`Add`, `Exists`, `Item` [default/indexed
  assignment], `Keys`, `Items`, `Remove`, `RemoveAll`, `Count`, `CompareMode`,
  `HashKey`; duplicate/missing key errors 457/5), `Scripting.FileSystemObject`,
  `ADODB.Stream`, XMLHTTP/WinHttp objects, `Teburu.Clipboard`.
- Host-registered external objects: `SandboxHost::with_external_object(prog_id,
  properties)` (or custom `HostServices::resolve_capability`) yields
  `HostObject::External` handles with string properties; `CapabilityKind::
  HostObject`/`CapabilityResult::HostObject` carry typed handle/properties.
- Argument binding helper `bind_args` supports positional, named, and omitted
  arguments with deterministic 448/449/450 VBA errors. `GetObject` is always
  denied (`vba.sandbox.getobject_blocked`); remote-server `CreateObject` is
  denied; arbitrary COM/ActiveX is never available.
- Limits: host object creation count (1024), Dictionary entries (10,000),
  ADODB.Stream payload (1 MiB), TextStream/Clipboard/VFS bounds.

## 9. Protected VBA project execution

- `ProjectProtection.password_hash` decodes the 29-byte MS-OVBA Password Hash
  Data Structure from the obfuscated `DPB` (null-encoding bitfields for 4-byte
  key and 20-byte SHA-1 hash, terminator check).
- `verify_password_hash` computes `SHA-1(password_mbcs || Key)` with an
  in-house RFC 3174 SHA-1 (`sha1`) and constant-time compares the digest.
  Password bytes use the project's code page (`encode_mbcs`, metadata
  `codepage`). No cracking/brute force is performed.
- `VbaProject::verify_password`, `ensure_executable_with_password`,
  `MsOvbaPasswordVerifier` (implements `ProjectPasswordVerifier`), and existing
  `ensure_executable_with_verifier` are available. Wrong/missing passwords
  return `VbaError::ProtectedProject`; project bytes are never modified.
- Synthetic fixtures: `FixtureProtection::{PasswordProtected, Locked, Hidden}`
  combined with `VbaProjectBuilder::with_password(password)` emit a real
  MS-OVBA hash (deterministic key derived from the fixture seed); without
  `with_password`, the legacy synthetic placeholder `DPB` is emitted and is
  intentionally unverifiable (`verify_password` returns `Ok(false)`).
- Limitation: nonstandard/synthetic placeholder `DPB` values cannot be
  verified; real-world protected projects with non-`DPB` protection schemes
  (for example host-specific DPB variants) fall back to host-supplied
  `ProjectPasswordVerifier`.

## 10. Parity and follow-ups

- Everything above is implemented from documentation/specs and synthetic
  tests; desktop Excel/VBA cross-validation remains deferred (see
  `docs/UNVERIFIED-PARITY.md`). Parity risks: replay-based suspension vs
  serialized frames; SHA-1/MS-OVBA edge encodings; file error-code mapping;
  network redirect/SSRF policy details; form designer semantics (synthetic
  format and flat binary sites); `Implements`/events corners; VFS path
  case/Unicode rules; object-model formula/formula2 semantics and R1C1 scope.
- Delivered facade/runtime integration: `RuntimeWorkbookHost` backed by
  `WorkbookDocument` + `teburu-calc`, `VbaRuntimeBridge` runtime workflow
  integration, facade `Runtime` VBA methods, and `teburu_wire::vba` DTO
  conversions/codecs for `teburu.vba.*.v1` (see §12).
- Remaining follow-ups for automatic runtime integration (see [explicit export](object-model-matrix.md#native-presentation-export)): persisted formatting/validation/comment/shape metadata
  and table/name mutations in `WorkbookDocument` (currently fail closed with
  `vba.object.unrepresentable`), structural sheet/row/column edits until F3,
  native/browser `HostServices` adapters, nested binary UserForm controls, chart/control event families, `teburu-wasm` JS mappings for the new
  Rust VBA facade/wire APIs, and a CI gate wired to the coverage inventories.

## 11. Slice updates (2026-12-15)

- **Runtime library gaps:** `Format`/`Format*` now cover named/user-defined numeric/date/time/string patterns, scientific, `?`/`@`/`&`, conditional sections, four sections/Null, color/currency brackets, locale-injected month/weekday/separator/currency patterns, and explicit typed `vba.runtime.unsupported_format` for DBNum/fill/elapsed/unknown patterns. `*B` functions and `StrConv` use an injected deterministic code page (`HostServices::code_page`, default UTF-8 `65001`, `FixedHost::with_code_page`/`SandboxHost::with_code_page`) with safe UTF-8 lossy boundaries. Financial/date/conversion/collection edges are covered in [runtime-library-coverage.md](runtime-library-coverage.md); the previous six `not_started` entries (`CallByName`, `FileAttr`, `Loc`, `Spc`, `Tab`, `Erl`) are now supported (details below and in §12).
- **Host controls:** `DoEvents`/`Beep`/`Wait` are `CapabilityKind::HostControl` requests with `CapabilityResult::HostControl` and `ExecutionEvent::HostControl` effects; default `DoEvents` is acknowledged while `Beep`/`Wait` deny unless host provides them; no sleeping/ambient clock.
- **V3 wave A:** `WorkbookHost` hooks + `MemoryWorkbook` metadata/effect log for Interior/Font/Borders/NumberFormat, Validation, FormatConditions/FormatCondition, Comment, sheet/workbook Protection, BuiltinDocumentProperties, sheet view/tab-color/visibility. Core/Document hosts fail closed with `vba.object.unrepresentable`.
- **V3 wave B:** Tables (`ListObjects.Add/Delete/Resize/rename/showHeader/showTotals`), scoped/hidden Names, `Range.Sort`, `Range.AutoFilter`/`Worksheet.ShowAllData`, Windows/Panes, shapes/charts metadata (`AddShape`, `ChartObjects.Add`, geometry/visibility/title/text/ChartTitle, Delete). Explicit representability/round-trip matrix and unsupported-member diagnostics are in [object-model-matrix.md](object-model-matrix.md).
- **Coverage inventories:** checked-in JSON + deterministic dashboards under `crates/teburu-vba/data/`, embedded/validated by `teburu_vba::coverage`; CLI `vba-inventory check|render|summary`; see [docs/VBA.md](../VBA.md).

## 12. Runtime/facade integration and wire schemas (2026-12-15)

### Runtime bridge and host adapter

- `teburu_vba::VbaRuntimeBridge` parses/verifies/compiles a project read-only,
  builds a deterministic inventory, and registers a reserved internal runtime
  workflow (`teburu.vba.macro`). Macros are never auto-run during construction
  or attach.
- `teburu::Runtime` owns an optional `VbaRuntimeBridge`. Facade methods:
  `attach_vba`, `has_vba`, `vba_inventory[_json]`, `vba_report[_json]`,
  `vba_result`, `vba_session_state`, `vba_event_report`, `run_macro[_with_options]`,
  `run_macro_with_input_values`, `trigger_vba_event` plus convenience event
  triggers, `pending_forms`, `vba_snapshot_dto/json`, and
  `restore_vba_snapshot_json/dto`.
- `teburu_vba::RuntimeWorkbookHost` implements `WorkbookHost` over a lossless
  `WorkbookDocument` plus `teburu-calc`: cell/range reads, value/formula writes,
  `ClearContents`/clears, automatic/manual calculation modes, `recalculate`,
  `Evaluate`, `WorksheetFunction` (unknown functions fail closed with
  `vba.object.worksheet_function_unavailable`), names/table/sheet metadata
  reads, `checkpoint`/`rollback`, document snapshot/reload, and runtime input
  overlays/evaluated formula values. V3 metadata/table/name mutations and
  `Clear` with format removal fail closed with `HostError::Unrepresentable`
  (`vba.object.unrepresentable`) because the core document cannot persist them
  losslessly; structural edits remain unsupported until F3. `vbaProject.bin` is
  never touched.
- `WorkbookRuntime::replace_base_document` revalidates the manifest and rebuilds
  graph/bound state when a macro run commits; facade methods synchronize the
  bridge after runtime responses/cancel/reset/restore.

### Protocol mapping and transactional semantics

- VBA interactions are translated into the existing runtime
  `InputRequest`/`CapabilityRequest` state machine (`teburu_vba::
  runtime_protocol`): `InputBox` → runtime `InputSpec::Prompt`; `MsgBox` →
  `InputSpec::MessageButton` plus runtime `MessageEvent`s; UserForm `Show`/`Load`
  → `InputSpec::Form` with structured `InputValue::Form` replies and runtime
  validation (invalid responses are rejected atomically, preserving pending
  state); `pending_forms()` returns pending structured form specs.
- Capabilities use standard runtime kinds for VFS read/write/exists/list/mkdir/
  remove, HTTP, environment, clipboard, host object, and external data. VBA-only
  operations use `CapabilityKind::Custom` names `vba.vfs.append`,
  `vba.vfs.stat`, `vba.vfs.chdir`, `vba.vfs.curdir`, `vba.vfs.rmdir`,
  `vba.file_picker`, and `vba.host_control`. VFS backslash paths normalize to
  `/` with repeated segments collapsed. Decline/cancel/timeout map to typed
  `vba.capability.*`/`vba.network.timeout` diagnostics.
- **Transactions:** suspended runs do not commit edits. Only `Completed` commits
  the host document to the runtime base (recalculating in auto mode); failures,
  cancellation, decline, or timeout reload the committed base document, so no
  partial edits survive. Signed/edit-blocked documents fail closed without
  mutation.
- **Events:** explicit triggers only (`Workbook_Open` never auto-runs) via
  `trigger_vba_*`; event dispatch reports are available from
  `vba_event_report()` and include handlers, cancellation, and skipped reason
  (`events_disabled`). Scheduled automatic events from macro mutations use the
  same non-reentrant event machinery and event-limits enforcement. Handlers
  that prompt/suspend resume through runtime response APIs.
- **Snapshots/wire:** sessions export/restore `SessionStateSnapshot`; facade
  snapshot JSON uses `teburu.vba.session-snapshot.v1`, validates host
  configuration/limits/`max_resumes`, and preserves paused/resumed parity.
  `teburu_wire::vba` provides canonical, fail-closed, limit-aware codecs and
  DTO conversions for `teburu.vba.protocol.v1`, `session-snapshot.v1`,
  `execution-report.v1`, and `inventory.v1`; see
  [docs/schema/vba-v1.md](../schema/vba-v1.md).

### Runtime-library gap closure

- **`CallByName`** (`supported`): dynamic dispatch for host-object model
  members (properties/methods/assignment), public class members/properties,
  `Collection` members, and `Err` members; unsupported/private members return
  catchable VBA error 438, non-objects error 424, and `Nothing` error 91.
- **`FileAttr`** (`supported`): `return_type=1` maps open VFS file modes
  (`Input=1`, `Output=2`, `Random=4`, `Append=8`, `Binary=16`);
  `return_type=2` (OS file handle) fails typed with
  `vba.capability.file_handle_unavailable`.
- **`Loc`** (`supported`): deterministic position from buffered VFS handle
  (record number for `Random`/length files; position/128+1 for sequential/binary
  files).
- **`Spc` / `Tab`** (`supported`): printer-independent deterministic spaces
  (`Spc(n)` = `n` spaces; `Tab(n)` = `max(n-1, 0)` spaces), bounded by the
  interpreter string limit with negative/overflow typed VBA errors.
- **`Erl`** (`supported`): numeric line-number labels are tracked in compiled
  operations, recorded on runtime errors, and cleared by `Err.Clear`/`Resume`;
  returns 0 when no numeric line is associated.
- `SetAttr` uses the `vba.vfs.set_attributes` request with a virtual path and an attribute mask.
  all 169 runtime-library inventory entries are now `supported`,
  `input_or_capability_request`, `sandbox_blocked_by_adr`, or `conformance_pending`
  with `not_started` count 0. Dashboards are regenerated deterministically.
