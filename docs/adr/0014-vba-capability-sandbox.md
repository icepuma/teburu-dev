# ADR-0014: Sandboxed VBA host capabilities

- **Status:** Accepted
- **Date:** 2026-12-14
- **Deciders:** Teburu project owner (@icepuma), accepted in M0
- **Related:** [docs/plan/README.md §1 VBA sandboxed capabilities, §2.6](../plan/README.md) · [CHECKLIST.md](../plan/CHECKLIST.md) `M0-06`, `M0-07`, `M0-21`, `M10`, `G0-03`

## Context

VBA code commonly uses files, HTTP requests, environment variables, clipboard, prompts/forms, and COM-style objects. In a browser/WASM or embedded native runtime these cannot be granted ambient OS access without breaking the sandbox and determinism. Blanket-blocking all such calls would drop legitimate WASM-compatible automation, while arbitrary OS access (Win32/DLL, COM/ActiveX, shell, registry) cannot exist in the WASM execution model.

## Decision

Everything that fits the WASM execution model is **supported through explicit, deny-by-default host capabilities**; no ambient access exists. OS-specific calls remain unsupported with typed diagnostics (ADR-0007).

- **Virtual filesystem (VFS):** `Open`/`Close`/`Input`/`Print`/`Write`/`Dir`/`FileLen`/`FileDateTime`/`FileCopy`/`Kill`/`MkDir`/`Chdir`, `Scripting.FileSystemObject`, and file pickers operate on host-provided sandbox mounts (in-memory, workspace-scoped, or host-backed roots). Paths are normalized and confined to configured roots (no traversal/device escapes); quotas, read-only mounts, size limits, and operation logs apply. Macro writes are explicit effects the host can commit or discard. Pickers use the input API.
- **Network transport:** HTTP(S) requests (`XMLHTTP`/`ServerXMLHTTP`/`WinHttp.WinHttpRequest`, `WEBSERVICE`/web queries) go through a host-injected transport capability. The host enforces domain allowlists/consent, TLS/proxy policy, redirects, timeouts, request/response size limits, and rate limits. No raw sockets, DNS, or process spawning occur in the engine.
- **Environment and clipboard:** `Environ` reads a bounded host-supplied map; clipboard access is a bounded host capability (text/blob).
- **Host objects:** `CreateObject`/`GetObject` resolve only host-registered, sandbox-safe factories (for example `Scripting.Dictionary`, VFS-backed `FileSystemObject`, blob-backed `ADODB.Stream`, capability-backed HTTP objects) — never arbitrary COM/ActiveX. V3 external object capabilities follow the same allowlist/limit model.
- **UI and inputs:** prompts, messages, forms, and dialogs use ADR-0009 typed `InputSpec`/`InputRequest`/`InputResponse`/`CapabilityRequest` and message events; the engine never opens OS dialogs.
- **Suspend/resume:** asynchronous or blocked capabilities (network fetch, host object resolution, file picker) suspend execution through `InputRequired`/capability-request states and resume when the host resolves them; local state, call stack, event context, and fuel are preserved. Timeouts/limits remain deterministic.
- **Effects and mocks:** capability operations are explicit, observable effects (logs, quotas, host commit/discard checkpoints). Deterministic mock transports/hosts drive tests and offline runs; missing or denied capabilities produce typed diagnostics/Excel-compatible errors, never fabricated values.

## Consequences

- Capability traits and host-service abstractions are part of `teburu-core`/`teburu-runtime` and mirrored through the WASM facade.
- Sandbox boundary tests (path escape, allowlist bypass, quota/fuel exhaustion, malicious host responses) are required security tests; escapes are handled under `SECURITY.md`.
- Hosts must supply policies/allowlists; secure defaults deny access unless explicitly granted.

## Alternatives considered

- **Block all file/network/UI VBA functions:** rejected; reduces WASM-compatible VBA coverage contrary to the confirmed contract.
- **Ambient OS access:** rejected; unsafe, non-deterministic, and impossible in WASM.
