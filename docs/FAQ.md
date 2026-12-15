# Frequently asked questions

### Is Teburu a replacement for Excel or an Excel-compatible engine?

Teburu targets OOXML workbooks and Excel formula/VBA behavior from documentation, but real desktop Excel/VBA acceptance is **unverified/deferred** (no Excel oracle in CI). It aims for high fidelity and explicitly tracks ambiguous behavior in [UNVERIFIED-PARITY.md](UNVERIFIED-PARITY.md) and [EXCEL-ACCEPTANCE.md](EXCEL-ACCEPTANCE.md). Never assume outputs are Excel-validated without running acceptance.

### What formats are supported?

OOXML `.xlsx`, `.xlsm`, `.xltx`, `.xltm` in transitional and strict namespaces. `.xlsb`, `.xls`, ODS, CSV, and encrypted/IRM-encrypted workbooks are out of scope; encrypted/signed/guarded workbooks pass through byte-identically (F0) but edits fail closed. See the format matrix in `docs/plan/README.md` and [FIDELITY.md](FIDELITY.md).

### Does Teburu use a database or storage layer?

No. Export/import is lossless `WorkbookBundle` data (canonical JSON, streaming NDJSON+blobs, deterministic ZIP) plus raw package parts/blobs. There are no DB drivers, SQL schemas, or storage adapter traits. Hosts store bytes/files/manifests themselves.

### Can I use it in the browser?

Yes: `@teburu/wasm` exposes `Workbook`, `WorkbookRuntime`, `VbaProject`, and `VbaSession` handles with typed JS errors, explicit `free()`/`using`, Worker protocol/example, and no SharedArrayBuffer/COOP-COEP requirement. See [WASM.md](WASM.md). Host callbacks are synchronous; async I/O uses suspend/resume requests (`provideInputs`/`provideCapabilityResults` or `provideCapability`).

### Is there a native C/C++/Python/Java FFI?

No native non-Rust FFI/C ABI bindings are in 1.0 scope. Native embedding is via the Rust API (`teburu` facade); browser embedding is TypeScript/WASM; optional CLI and an example-only thin webservice wrapper are provided/planned.

### How do I run VBA macros? Do they auto-run?

They **never auto-run** on import/open/restore. Hosts explicitly attach the project and invoke macros/events/UDFs. VBA runs in a sandboxed interpreter with fuel/depth/memory limits; file/network/environment/clipboard/pickers/forms/host-objects are explicit host capabilities (in-memory VFS, mock/host HTTP with allowlist/SSRF/size/time limits, deterministic mocks). OS calls (`Declare`, `Shell`, arbitrary COM/`CreateObject`/`GetObject`, registry, UI automation) are denied with typed diagnostics. `vbaProject.bin` is read-only and byte-preserved. Protected projects require a host-supplied verified password; no cracking/brute force. See [VBA.md](VBA.md) and `docs/vba/`.

### What happens to my workbook when I edit cells?

Untouched parts/tokens/`vbaProject.bin` are preserved raw. Edited worksheets use raw-span XML patching; new strings use inline strings (sharedStrings never lossily rewritten); calc metadata (`fullCalcOnLoad`/`forceFullCalc`/safe `calcChain.xml` removal) is patched when calculation changes. F0 (no committed edits) emits original archive bytes exactly. Unsupported edits (signed workbooks, unprovable row order, shared/array/data-table/dynamic formula conversions, cached writes on `cm`/`vm` cells, etc.) fail closed transactionally. See [FIDELITY.md](FIDELITY.md).

### Does an error value throw an exception?

No. Excel errors (`#DIV/0!`, `#REF!`, `#NAME?`, `#VALUE!`, `#N/A`, `#SPILL!`, ...) are **values** in outputs/error analysis. API/manifest/conversion/shape/limit errors are typed `Err`/JS `TeburuError` objects (`code`, `message`, `details`). Missing input/capability responses return `Ok` sessions in `InputRequired`/`CapabilityRequired` states with pending request lists. See [RUNTIME.md](RUNTIME.md).

### Why do some functions show `conformance_pending`, `capability_gated`, or `not_started`?

The function/VBA inventories honestly track implementation/verification state. `capability_gated` functions need host services (e.g., cube/web/RTD/image); `not_started` entries are cataloged but unimplemented (e.g., some preview AI/locale-specific functions); `conformance_pending` means implemented with documented limitations/parity gaps. Check `docs/functions/dashboard.md` and `crates/teburu-vba/data/*-dashboard.md`.

### How are Excel functions and VBA covered?

Checked-in inventories snapshot Microsoft documentation (source/date/hash recorded), generated deterministic dashboards, and CI gates (`xtask functions check`, `vba-inventory check`) ensure registry/runtime consistency, metadata/reasons, and freshness. See [docs/functions/README.md](functions/README.md), [docs/functions/CUSTOM-FUNCTIONS.md](functions/CUSTOM-FUNCTIONS.md), and [VBA.md](VBA.md).

### What about dynamic arrays, spills, `INDIRECT`/`OFFSET`, iterative calculation?

Supported with bounded resources: spill anchors/owned children/`#SPILL!` obstruction/`A1#`, spill cleanup, dynamic reference dependency edges with bounded fixed-point passes, deterministic dependency graph/SCC scheduling, incremental workbook sessions (incremental == full), iterative calculation via workbook settings with convergence/oscillation/max-iteration diagnostics. Limitations/parity corners are in [UNVERIFIED-PARITY.md](UNVERIFIED-PARITY.md).

### Can I add custom functions?

Yes, host custom functions register via the metadata-driven `FunctionRegistry` in `teburu-calc` (native closures/factories, argument modes, limits/errors), VBA UDFs through the interpreter/bridge, and WASM host callbacks where exposed. See [docs/functions/CUSTOM-FUNCTIONS.md](functions/CUSTOM-FUNCTIONS.md).

### What are the performance guarantees?

“Wicked fast” is a release gate (ADR-0012), but numeric baselines are still being calibrated; see [PERFORMANCE.md](PERFORMANCE.md) for targets, measurement plan, and follow-ups. Design favors incremental dirty-subgraph work, compact storage, raw-copy/span patching, streaming codecs, and speed/size WASM profiles. No benchmark numbers are claimed until measured.

### How is licensing handled for a network service?

Teburu is AGPL-3.0-or-later. If you modify it and expose it over a network, offer users the Corresponding Source per AGPL §13 (use the repo URL and deployed revision); see [GOVERNANCE.md](GOVERNANCE.md) and ADR-0008. The example webservice wrapper must expose a source-offer link.

### How do I report a security issue?

Privately via GitHub vulnerability reporting per [SECURITY.md](../SECURITY.md); do not open public issues for vulnerabilities. In-scope threats/abuse cases and mitigations are summarized in [THREAT-MODEL.md](THREAT-MODEL.md).

### Why are some features/fixes deferred?

Teburu is pre-1.0 and delivered in reviewed slices with explicit checklists/parity/acceptance registers. Deferred/unimplemented items are marked fail-closed or not-started rather than silently stubbed; see [CHANGELOG.md](../CHANGELOG.md), [MIGRATION.md](MIGRATION.md), and `docs/plan/CHECKLIST.md`.
