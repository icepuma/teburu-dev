# VBA capabilities, host hooks, and sandbox security

The engine implements **sandboxed capabilities, not ambient OS access** (ADR-0014, ADR-0007). Everything that fits the WASM execution model goes through explicit deny-by-default host contracts; OS-specific Win32/DLL/COM/ActiveX/UI automation remains unsupported with typed diagnostics.

## 1. Host boundary traits

- **`HostServices`** (`teburu_vba::host`): injected clock (`now_serial`, `timer_seconds`), deterministic `locale`/localized name/separator/pattern helpers, `code_page` for `*B`/`StrConv` (default UTF-8 65001), RNG seed, `MsgBox` `respond_message`/`emit_message`, `InputBox` `request_input`, `environ`, and `resolve_capability(CapabilityRequest) -> HostReply<CapabilityResult>`. Default implementations deny capabilities, messages, and inputs; `DoEvents` is acknowledged, `Beep`/`Wait` denied.
- **`WorkbookHost`** (`teburu_vba::object_model`): all workbook reads/writes/metadata. Implementations: `MemoryWorkbook` (deterministic test/headless host with in-memory V3 metadata and effect log), `CoreWorkbookHost` (`teburu_core::Workbook`), `DocumentWorkbookHost` (`teburu_core::WorkbookDocument` with lossless edit guardrails). New V3 metadata mutations default to `HostError::Unrepresentable` (`vba.object.unrepresentable`) on hosts without persistence, never silently dropping edits.
- **`Transport`/`NetworkRuntime`** (`teburu_vba::network`): host-mediated HTTP(S) policy enforcement; `MockTransport` deterministic routes.
- **`VirtualFileSystem`** (`teburu_vba::vfs`): confined in-memory mounts/quotas with snapshot/restore effect commit/discard.

## 2. Typed capabilities (`CapabilityKind`)

| Kind | Requests/results | VBA APIs |
|---|---|---|
| `Vfs(VfsOperation)` | Read/Write/Append/Exists/List/CreateDir/Remove/Stat/ChDir/CurrentDir/RemoveDir -> `VfsResult` | `Open`/`Close`/`Print #`/`Write #`/`Input #`/`Line Input #`/`Get`/`Put`/`Seek`/`Kill`/`MkDir`/`RmDir`/`ChDir`/`ChDrive`/`FileCopy`/`Name`/`Reset`, `Dir`/`FileLen`/`FileDateTime`/`FreeFile`/`EOF`/`LOF`/`Seek`/`Input`/`GetAttr`/`CurDir`; `Scripting.FileSystemObject`/`TextStream`; `ADODB.Stream` VFS load/save |
| `Http(HttpRequest)` | Method/URL/headers/body/timeout/redirect policy -> `HttpResponse` | `WEBSERVICE`, `MSXML2.XMLHTTP`/`ServerXMLHTTP`, `WinHttp.WinHttpRequest`; `Send` suspendable |
| `EnvironmentLookup { name }` | Bounded map lookup -> `Environment(Option<String>)` | `Environ` |
| `Clipboard(ClipboardOperation)` | Read/Write text/bytes -> `ClipboardData` | `CreateObject("Teburu.Clipboard")` / `Clipboard` host object |
| `FilePicker(FilePickerRequest)` | Open/Save/Folder selection -> `FilePicker(Vec<String>)` | `Application.GetOpenFilename`/`GetSaveAsFilename` |
| `FormShow { name, spec }` | Structured `FormSpec` -> `Form(FormResponse)` | `Load`/`Show` UserForms |
| `HostObject(HostObjectRequest)` | ProgID/args -> `HostObject { handle, properties }` | `CreateObject` only for host-registered allowlisted factories |
| `ExternalData { source, query }` | Source payload -> `ExternalData(Vec<u8>)` | Host external data hooks |
| `HostControl(HostControlOperation)` | `DoEvents`/`Beep`/`Wait { ms }` -> `HostControl` | `DoEvents`, `Beep`, `Wait` |

`CapabilityRequest` carries a correlation `id`, `CapabilityPolicy { allowlist, require_consent, max_bytes, timeout_ms, allow_redirects, max_redirects }`, description, and optional origin. `CapabilityResult` variants include success payloads plus `Denied`, `Failed`, `Timeout`, `Cancelled`.

## 3. VFS security

- Mount table with first path component selecting a mount; optional read-only and case-insensitive mounts; quotas (`max_file_bytes`, `max_files`, `max_total_bytes`); snapshot/restore to discard effects; operation effects (`FileEffect`) logged for host commit/discard.
- Path validation rejects absolute paths, drive letters, UNC/device prefixes (`\\?\`, `\\.\`), `:`, NUL/control/bidi-override characters, `..` traversal, trailing `.`/space components, reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1..9`, `LPT1..9`), and overlong paths.
- No ambient filesystem access exists. Unmounted/denied operations map to typed VBA error numbers (52, 53, 54, 55, 58, 61, 62, 67, 68, 70, 75, 76) or `vba.capability.*` diagnostics.
- `SetAttr` changes flags on files in writable mounts. `Dir` checks the metadata for each matching name. Locks apply to VBA handles for the same virtual path in one interpreter. They do not synchronize separate processes.

## 4. Network security

- `NetworkPolicy`: exact/`*.suffix`/`*` domain allowlists, `require_consent`, request/response byte limits, timeout, redirect controls, max requests, allowed methods/ports, and `allow_private_network` (default **false**).
- URL validation rejects non-http(s) schemes, userinfo (`@`), percent-encoded hosts, backslashes, whitespace/control chars, invalid ports, overlong URLs.
- SSRF protection blocks `localhost`, `*.localhost`, loopback, private, link-local, CGNAT, multicast, unspecified, and IPv4-mapped private IPv6 targets even if allowlisted unless `allowing_private_network()` is explicitly set. `NetworkRuntime` applies the same rule to the addresses that `Transport::resolve` returns for a host name, before the request and every redirect. Hosts that answer pending HTTP requests must do this check themselves.
- Header validation rejects CR/LF/NUL, invalid names, too many headers, and restricted headers (`Host`, `Content-Length`, `Transfer-Encoding`, `Connection`, `Upgrade`).
- Redirects are revalidated per hop (allowlist, SSRF, loop detection, max redirects); 303/301/302 POST switches to GET.
- No raw sockets/DNS/TLS in the engine: TLS/proxy/DNS/sockets are host-side; host adapters must enforce their own policy in addition to engine metadata. `responseXML` is unsupported.

## 5. Environment, clipboard, pickers

- `EnvironmentMap` bounds name/value bytes/entries and optional allowlist; disabled host denies `Environ` with `vba.capability.environment_unavailable`; missing entries return `""` when enabled.
- `ClipboardStore` bounded text/blob (`ClipboardLimits`); over-limit returns `vba.clipboard.limit_exceeded`; `Teburu.Clipboard` host object (`SetText`/`GetText`/`SetData`/`GetData`/`Clear`) is opt-in allowlisted.
- Pickers via `FilePickerPolicy` and queued selections; cancellation returns `False`/`""`; `defer_pickers` suspends; unavailable pickers return `vba.capability.picker_unavailable`.

## 6. Host object factories and external objects

- Allowlisted sandbox-safe factories only: `Scripting.Dictionary`, `Scripting.FileSystemObject` (VFS-backed), `ADODB.Stream` (blob-backed), `MSXML2.XMLHTTP`/`XMLHTTP.6.0`/`ServerXMLHTTP`/`ServerXMLHTTP.6.0`, `WinHttp.WinHttpRequest`/`5.1`, `Teburu.Clipboard`/`Clipboard`/`New:{...}`.
- Factories are opt-in (`enable_default_object_factories` or `allow_factory`); without allowlist or host capability `CreateObject` returns `vba.sandbox.createobject_blocked`; remote-server ProgIDs and `GetObject` are denied (`vba.sandbox.getobject_blocked`).
- Host-registered external objects (`SandboxHost::with_external_object` or custom `resolve_capability`) expose opaque handles + string properties; method calls fail typed (`vba.object.unsupported_member`).
- Limits: host-object creation count (1024), Dictionary entries (10,000), ADODB.Stream payload (1 MiB), TextStream/Clipboard/VFS bounds.

## 7. Sandbox limitations / blocked calls

- **Blocked by ADR:** Win32/DLL `Declare` (`vba.sandbox.declare_blocked`), `Shell` (`vba.sandbox.shell_blocked`), arbitrary COM/ActiveX (`vba.sandbox.createobject_blocked`/`getobject_blocked`), registry (`vba.sandbox.registry_blocked`), UI automation (`vba.sandbox.ui_automation_blocked`), OS/IME platform (`vba.sandbox.os_platform_blocked`), Application.Quit (`vba.sandbox.quit_blocked`), Excel 4.0 macro/XLL/DDE calls (sandbox-blocked/unsupported in object model inventory).
- **No ambient access:** clock, RNG, locale, filesystem, network, environment, clipboard, threading, or UI. `Wait` never sleeps; `DoEvents`/`Beep`/`Wait` are explicit host-control capabilities/events.
- **Workbook output** requires a separate grant for each action. Validate destinations and arguments on the host. A queued snapshot has no authority to open files, read external pictures or print. Discard all requests on error, cancellation or replay. See [local edits and output requests](object-model-matrix.md#local-edits-and-output-requests).
- **Local edits** use a private range clipboard. Structural file changes remain blocked. Core and Document hosts return `vba.object.unrepresentable` for metadata they cannot preserve.
- **Resource limits:** fuel/steps, call depth, recursion, array/string/object limits, event depth/handlers, resume count, input/designer/form/VFS/network limits; exhaustion returns deterministic typed diagnostics.

## 8. Security test coverage

Adversarial tests cover malformed CFB/OVBA/projects, password verification failure without byte modification, VFS traversal/device/prefix/quota/read-only rejection, network SSRF/allowlist/redirect/header/size/rate/consent rejection, malformed host capability replies, form designer overflow/depth/binary rejection, sandbox denial diagnostics, hostile object-model values/member names, fuel/recursion bounds, and random source/expression fuzzers (no panics). See `tests/vba_security.rs`, `vba_vfs.rs`, `vba_network.rs`, `vba_protection.rs`, `vba_resume.rs`, `vba_capabilities.rs`, `vba_runtime_gaps.rs`, `vba_coverage.rs`, and `vba_language.rs` pseudo-fuzz tests.
