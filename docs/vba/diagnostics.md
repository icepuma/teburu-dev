# VBA error codes and diagnostic reference

Diagnostics are stable, typed, and deterministic. There are three main error surfaces:

1. **Engine/API errors** (`VbaError`, `ParseError`, `LexError`, `CompressionError`, `VfsError`, `NetworkError`, `FormDesignerError`, `SessionError`, `CoverageError`, `RuntimeError::Denied/Unsupported/limits`) return structured variants with stable `.code()` strings or error kinds.
2. **Catchable VBA runtime errors** (`RuntimeError::Vba { number, description, .. }` / `Err.Number`) flow through `On Error Resume Next`/`GoTo`/`0` and `Resume`; `RuntimeError::vba_number()` returns the number.
3. **Uncatchable sandbox/capability/limit/unsupported errors** stop execution with typed diagnostics; they are never swallowed by `On Error`.

## VBA runtime error numbers used by the engine

| Number | Meaning / typical source |
|---:|---|
| 3 | Return without GoSub |
| 5 | Invalid procedure call or argument (invalid Format/byte/validation values, unsupported StrConv flags, bad codepage, etc.) |
| 6 | Overflow (integer/currency overflow, out-of-range conversion/argument) |
| 7 | Out of memory / object/array resource limit |
| 9 | Subscript out of range (arrays, collections, object indexes, missing name/table/comment) |
| 11 | Division by zero (arithmetic, `SLN` zero life, `NPV` rate `-1`) |
| 13 | Type mismatch (bad conversions, array shape mismatch, wrong object/value types) |
| 20 | Resume without error |
| 28 | Out of stack space / call depth |
| 35 | Sub or Function not defined |
| 52–76 | VFS/file errors (bad file name/mode/number, file not found, path/disk/permission/too many files) |
| 91 | Object variable or With block variable not set (`Nothing` dereference) |
| 92 | For loop not initialized |
| 93 | Invalid pattern string (`Like`) |
| 94 | Invalid use of Null |
| 424 | Object required |
| 438 | Object doesn't support this property or method |
| 448 | Named argument not found |
| 449 | Argument not obligatory / argument not optional |
| 450 | Wrong number of arguments or invalid property assignment |
| 457 | Collection/Dictionary key already exists |
| 1004 | Host-defined Excel/object error (bad reference/value/name/password/host invalid argument mapped through objects) |
| 2007/2015/2023/2029/2036/2042/2045 | `CVErr`/Excel errors `#DIV/0!`, `#VALUE!`, `#REF!`, `#NAME?`, `#NUM!`, `#N/A`, `#GETTING_DATA` |

`value::vba_error_description(number)` and the `Error(n)` runtime function map numbers to deterministic English descriptions.

## Sandbox denial codes (`RuntimeError::Denied`)

| Code | Construct |
|---|---|
| `vba.sandbox.declare_blocked` | External `Declare`/DLL call |
| `vba.sandbox.address_of_blocked` | `AddressOf` native function pointer |
| `vba.sandbox.shell_blocked` | `Shell` |
| `vba.sandbox.createobject_blocked` | Arbitrary/remote `CreateObject` (allowlist required) |
| `vba.sandbox.getobject_blocked` | `GetObject` (always denied) |
| `vba.sandbox.registry_blocked` | `SaveSetting`/`GetSetting`/`DeleteSetting`/`GetAllSettings` |
| `vba.sandbox.ui_automation_blocked` | `SendKeys`/`AppActivate`/UI automation |
| `vba.sandbox.os_platform_blocked` | `IMEStatus`/`MacID`/`MacScript` |
| `vba.sandbox.quit_blocked` | `Application.Quit` |

## Capability and output codes (`RuntimeError::Unsupported`)

| Code | Meaning |
|---|---|
| `vba.capability.unavailable` | Host did not implement the requested capability |
| `vba.capability.clock_unavailable` / `random_unavailable` | Injected clock/RNG seed missing |
| `vba.capability.input_unavailable` / `message_unavailable` | No host input/message provider |
| `vba.capability.environment_unavailable` | Host environment map disabled/entry absent |
| `vba.capability.host_control_unavailable` / `host_control_failed` / `host_control_denied` | `DoEvents`/`Beep`/`Wait` denied or failed by host |
| `vba.capability.picker_unavailable` / `picker_denied` / `picker_failed` | File picker capability unavailable/denied/failed |
| `vba.capability.form_unavailable` / `form_denied` / `form_failed` | UserForm capability unavailable/denied/failed |
| `vba.capability.timeout` | Host interaction/capability timed out |
| `vba.capability.cancelled` / `declined` | Host/user cancelled/declined interaction |
| `vba.capability.reply_mismatch` | Host reply kind/id/type did not match pending request |
| `vba.capability.capability_required` | Builtin requires capability bridge |
| `vba.capability.vfs_denied` / `vfs_unavailable` | VFS policy/mount failure |
| `vba.capability.file_unavailable` / `file_statement_gated` / `file_statement_unsupported` | File operation unavailable/unsupported |
| `vba.capability.file_handle_unavailable` | `FileAttr(file, 2)` OS file-handle query (sandbox has no ambient OS handles) |
| `vba.capability.http_denied` | Network policy denial (`vba.network.*` detail) |
| `vba.capability.clipboard_denied` | Clipboard capability denial |
| `vba.capability.external_data_unavailable` | External data source missing |
| `vba.runtime.function_not_implemented` | Inventoried `not_started` runtime function (reserved; currently 0 entries — `CallByName`, `FileAttr`, `Loc`, `Spc`, `Tab`, `Erl` are supported) |
| `vba.runtime.unsupported_format` | Explicitly unsupported `Format` pattern (DBNum, `*`/`_`, unknown tags, unmatched condition, >4 sections) |
| `vba.runtime.unsupported_host_object` / `unsupported_object_member` / `unsupported_feature` | Unsupported language/host object feature |
| `vba.runtime.fuel_exhausted` / `call_depth_exceeded` / `stack_depth_exceeded` / `value_depth_exceeded` / `array_limit_exceeded` / `string_limit_exceeded` / `object_limit_exceeded` / `memory_limit_exceeded` | Resource limits |
| `vba.runtime.undefined_name` | `Option Explicit` unresolved identifier |
| `vba.runtime.vba_error` | Catchable `RuntimeError::Vba` wrapper code (use `vba_number()` for number) |
| `vba.runtime.suspended` | Suspension pending host interaction |

## Runtime/facade integration and wire protocol codes

- **Facade error surfaces:** `FacadeError::Vba` (project parse/protection/password), `FacadeError::VbaParse` (source compile/static diagnostics), `FacadeError::VbaRuntime` (malformed synthetic designer streams while attaching surface as `VbaRuntimeError::Unsupported { feature: "UserForm designer", code: ... }`; wasm compatibility keeps `FacadeError` exhaustive), `FacadeError::RuntimeWire` (VBA wire JSON codec/decode validation), and `FacadeError::Runtime` (duplicate attach, no project attached, invalid snapshot/host mismatch/runtime state).
- **Protocol/session codes (`RuntimeError::Unsupported` / `ExecutionReport` diagnostics):**
  - `vba.protocol.input_type_mismatch` — runtime response kind does not match pending `InputBox`/`MsgBox`/UserForm (invalid responses are rejected atomically before resuming).
  - `vba.protocol.invalid_button` — MsgBox button id/index is not one of the offered buttons.
  - `vba.protocol.input_mismatch` / `vba.protocol.form_requires_input` / `vba.protocol.invalid_form_response` — input response supplied for a non-form capability request, form capability not supplied via structured `InputValue::Form`, unknown form fields, or invalid field encoding.
  - `vba.protocol.capability_mismatch` / `vba.protocol.invalid_custom_result` — capability result kind/request mismatch or malformed custom capability result payload (for example `vba.vfs.append`/`vba.vfs.stat`/`vba.file_picker`/`vba.host_control`).
  - `vba.protocol.unsupported_http_method` — HTTP capability request uses a method outside `GET`/`POST`/`PUT`/`DELETE`/`PATCH`/`HEAD`.
  - `vba.protocol.invalid_state` / `vba.protocol.no_task` / `vba.protocol.not_attached` / `vba.protocol.missing_response` — internal bridge workflow state inconsistencies or a resumed run without a pending response (defensive fail-closed codes).
  - `vba.capability.denied` / `vba.vfs.failed` — protocol-level decline/fallback denial details.
  - `vba.session.invalid_snapshot` — restored snapshot failed session state validation.
- **VBA capabilities custom names** (runtime `CapabilityKind::Custom`): `vba.vfs.append`, `vba.vfs.stat`, `vba.vfs.chdir`, `vba.vfs.curdir`, `vba.vfs.rmdir`, `vba.file_picker`, `vba.host_control`.
- **Wire errors (`RuntimeWireError`):** `Json`, `MalformedDocument`, `UnsupportedSchema`, `UnsupportedSchemaVersion`, `Base64`, `NonFiniteNumber`, `InvalidValue` (also `Validation`/`InvalidSchema` for runtime-v1 documents). Schema envelopes and fail-closed rules are normative in [docs/schema/vba-v1.md](../schema/vba-v1.md).
- **Output grants** leave the default print and export denials in place until the host grants the exact operation. An invalid request queues no snapshot. A fifth pending snapshot raises error 7.
- **Runtime host failures:** `RuntimeWorkbookHost` maps document edit errors (unknown sheet, invalid reference/formula, edit blocked on signed/opaque workbooks, resource limits) through `HostError`; unrepresentable V3 metadata/table/name mutations and `Clear` with format removal use `HostError::Unrepresentable` -> `vba.object.unrepresentable`.

## VFS/network/form/event/object codes

- **VFS:** `vba.vfs.*` (invalid path, mount not found, not found, quota exceeded, read-only, etc. — see `VfsError::code()`); maps to VBA file errors for VBA statements.
- **Network:** `vba.network.*` (`invalid_url`, `scheme_not_allowed`, `host_not_allowed`, `private_address_blocked`, `port_not_allowed`, `method_not_allowed`, `consent_required`, `request_too_large`, `response_too_large`, `too_many_headers`, `invalid_header`, `too_many_redirects`, `rate_limited`, `timeout`, `transport_failed`, `transport_unavailable`, `url_too_long`).
- **Forms:** `vba.forms.*` (`binary_designer_unsupported`, `malformed_designer`, `missing_designer`, `invalid_field_type`, `invalid_validation`, `too_deep`, `too_large`, `too_many_controls`, `unknown_form`, `unknown_field`, `required_field_missing`, `invalid_field_value`, `invalid_choice`, `response_too_large`).
- **Events:** `vba.events.depth_limit`, `vba.events.handler_limit`.
- **Object model (`HostError::code` / `ObjectError`):**
  - `vba.object.unknown_sheet`, `vba.object.invalid_reference`, `vba.object.unsupported_operation`, `vba.object.invalid_argument`, `vba.object.range_too_large`, `vba.object.edit_blocked`, `vba.object.evaluation_failed`, `vba.object.unrepresentable` (new V3 metadata persistence fail-closed).
  - `vba.object.unsupported_member`, `vba.object.format_condition_type_unsupported`, `vba.object.search_unsupported`, `vba.object.special_cells_unsupported`, `vba.object.worksheet_function_unavailable`, FSO `vba.object.fso_member_unsupported`, picker/run/XMLHTTP/Clipboard/Form bridge-required codes.
- **Session:** `vba.session.not_waiting`, `vba.session.mismatched_reply`, `vba.session.mismatched_id`, `vba.session.resume_limit_exceeded`, `vba.session.replay_diverged`, `vba.session.invalid_snapshot`.
- **Coverage validation:** `CoverageError` variants (`InvalidJson`, `InvalidField`, `UnknownStatus`, `InvalidReason`, `DuplicateName`, `UnknownAdr`, `InvalidSource`, `SchemaMismatch`, `UnaccountedBuiltin`, `UnknownSupportedBuiltin`, `DuplicateBuiltinName`, `MissingRequired`, `DashboardDrift`, `Io`).

## Project/container/compression diagnostics

- CFB/MS-OVBA parse errors are typed `VbaProjectError`/`VbaError` variants (`Container`, `Compression`, `DirParse`, `ProjectText`, `UnsupportedCodepage`, `ProtectedProject`, `ModuleMissing`, etc.) with bounds checks and no panics on hostile input.
- Lexer/parser/compiler diagnostics are listed in [language-coverage.md](language-coverage.md) (`vba.lex.*`, `vba.parse.*`, `vba.compile.*`) with source spans.
- Diagnostic codes are stable strings; do not match on human descriptions. `ExecutionReport::diagnostic_code()` returns the code for a failed session; `RuntimeError::vba_number()` returns catchable VBA numbers.
