# VBA runtime capabilities, resumable bridge, events, forms, and protection

> **Status:** Implemented slice overview (updated 2026-12-15) for `crates/teburu-vba`.
> **See also:** [runtime-library-coverage.md](runtime-library-coverage.md) (Format/byte-string/host-control/gap closure), [object-model-matrix.md](object-model-matrix.md) (V3 formatting/validation/CF/comments/protection/tables/sort/filter/shapes/charts/windows + representability matrix), [forms-inputs-messages.md](forms-inputs-messages.md), [events-trust.md](events-trust.md), [capabilities-security.md](capabilities-security.md), [diagnostics.md](diagnostics.md), [invoking-macros.md](invoking-macros.md). Coverage inventories/dashboards: [runtime-library-dashboard.md](runtime-library-dashboard.md), [object-model-dashboard.md](object-model-dashboard.md), [language-dashboard.md](language-dashboard.md).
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
  `restore_snapshot(snapshot)`.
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
- Custom events: class `Public Event` + `RaiseEvent`; module-level
  `WithEvents` variables bind to class instances on `Set` (also cleared on
  reassignment/`Nothing`); handlers `<variable>_<event>` run in sink binding
  order. `Implements Interface` falls back to `Interface_Member` methods.
- Form/control events: `UserForm_Initialize` on `Load`/first `Show`,
  `<Control>_Change` for changed fields after submission, `UserForm_Click`,
  `UserForm_Terminate` on `Unload`.
- Handlers that suspend are resumable through `VbaSession::trigger_event` or
  session `start`.
- Limitations: chart events, ActiveX control events, class-field/local
  `WithEvents` (only module-level variables), and full `Implements` interface
  type identity (`TypeOf ... Is Interface`/assignment checking) are not
  implemented. Automatic `SheetChange` triggers only for object-model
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
  but not input fields. Malformed/binary/oversized/too-deep/duplicate-control
  streams return deterministic `FormDesignerError` codes.
- `OrderForm.Show` / `Load OrderForm` / `Unload OrderForm` / `OrderForm.Hide`
  use the capability bridge (`CapabilityKind::FormShow`), suspend when the
  host defers forms, and validate submissions atomically (unknown fields,
  required fields, type/range/length/choice/prefix violations, response size).
- Binary VB6 designer streams (`f` with NUL bytes/non-UTF-8) are rejected with
  `vba.forms.binary_designer_unsupported`; the real binary designer format is
  out of scope for this slice.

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
  format, not real binary designers); `Implements`/events corners; VFS path
  case/Unicode rules; object-model formula/formula2 semantics and R1C1 scope.
- Follow-ups for facade/runtime integration: wire DTO conversions for
  `CapabilityRequest`/`Result` in `teburu-wire`; `WorkbookHost` adapter backed
  by `teburu-runtime`/`teburu-calc` (recalculation/evaluation, formatting/
  validation/comment/shape metadata, table/name mutations); native/browser
  `HostServices` adapters; real binary UserForm designer support; chart/control
  event families; coverage dashboard CI gate wired to the inventories.

## 11. Slice updates (2026-12-15)

- **Runtime library gaps:** `Format`/`Format*` now cover named/user-defined numeric/date/time/string patterns, scientific, `?`/`@`/`&`, conditional sections, four sections/Null, color/currency brackets, locale-injected month/weekday/separator/currency patterns, and explicit typed `vba.runtime.unsupported_format` for DBNum/fill/elapsed/unknown patterns. `*B` functions and `StrConv` use an injected deterministic code page (`HostServices::code_page`, default UTF-8 `65001`, `FixedHost::with_code_page`/`SandboxHost::with_code_page`) with safe UTF-8 lossy boundaries. Financial/date/conversion/collection edges and typed `not_started` diagnostics are covered in [runtime-library-coverage.md](runtime-library-coverage.md).
- **Host controls:** `DoEvents`/`Beep`/`Wait` are `CapabilityKind::HostControl` requests with `CapabilityResult::HostControl` and `ExecutionEvent::HostControl` effects; default `DoEvents` is acknowledged while `Beep`/`Wait` deny unless host provides them; no sleeping/ambient clock.
- **V3 wave A:** `WorkbookHost` hooks + `MemoryWorkbook` metadata/effect log for Interior/Font/Borders/NumberFormat, Validation, FormatConditions/FormatCondition, Comment, sheet/workbook Protection, BuiltinDocumentProperties, sheet view/tab-color/visibility. Core/Document hosts fail closed with `vba.object.unrepresentable`.
- **V3 wave B:** Tables (`ListObjects.Add/Delete/Resize/rename/showHeader/showTotals`), scoped/hidden Names, `Range.Sort`, `Range.AutoFilter`/`Worksheet.ShowAllData`, Windows/Panes, shapes/charts metadata (`AddShape`, `ChartObjects.Add`, geometry/visibility/title/text/ChartTitle, Delete). Explicit representability/round-trip matrix and unsupported-member diagnostics are in [object-model-matrix.md](object-model-matrix.md).
- **Coverage inventories:** checked-in JSON + deterministic dashboards under `docs/vba/`, embedded/validated by `teburu_vba::coverage`; CLI `vba-inventory check|render|summary`; see [docs/VBA.md](../VBA.md).
