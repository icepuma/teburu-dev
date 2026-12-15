# Product brief

## What Teburu is

Teburu is a from-scratch Rust library/runtime (native Rust API for in-app embedding and browser TypeScript/WASM) that turns OOXML Excel workbooks (`.xlsx/.xlsm/.xltx/.xltm`, transitional + strict) into:

- a deterministic, lossless semantic workbook/package model and property graph;
- a typed, resumable application runtime (declared inputs/outputs, batch what-if recalculation, validation/error attribution, and suspend/resume for prompts/forms/capabilities);
- an Excel formula calculation engine with modern functions, dynamic arrays/spills, dynamic references, incremental scheduling, iterative calculation, and a metadata-driven function ABI;
- an all-layer (V1–V3) sandboxed VBA interpreter/object model/events/forms with explicit host-mediated VFS/network/environment/clipboard/UI/host-object capabilities;
- lossless export/import bundles (canonical JSON, streaming NDJSON+blobs, deterministic ZIP) with no database/storage adapters;
- lossless F0 byte-identical pass-through and F1 span-patched edited emission preserving unknown parts, formatting, extensions, and read-only `vbaProject.bin`.

It is **AGPL-3.0-or-later**, speed-first (“wicked fast” is a release-gating requirement), and built without wrapping/copying prior-art engines. Real Excel/VBA parity is tracked as explicitly unverified until deferred acceptance is possible.

## Personas

- **App developers** embedding a workbook calculation/automation runtime inside a desktop/web/service product without launching Excel or a database.
- **Browser app authors** loading workbooks in a Web Worker / main thread with typed TypeScript APIs, `Uint8Array` transfer, deterministic mocks/host callbacks, and no ambient filesystem/network/UI.
- **Analysts/modelers and auditors** inspecting formulas/dependencies/graphs, testing what-if inputs, diagnosing broken references/cycles/error propagation, and preserving workbook fidelity on export.
- **Macro-enabled workbook maintainers** exposing existing VBA workflows through typed inputs/events/forms/cells with sandboxed capabilities and explicit trust/invocation.
- **Host/platform integrators** providing VFS mounts, HTTP transport, environment/clipboard, file pickers, external data/cube/RTD services, custom functions, and allowlisted object factories, plus exporting/importing bundles into their own storage/analytics systems (outside Teburu; no built-in DB adapters).
- **Contributors/maintainers** governed by ADRs, coverage inventories/dashboards, own validators, synthetic fixtures, and a curated wild corpus.

## Core use cases / top journeys

1. **Embedded workbook calculator:** import workbook bytes → build graph/inspect capabilities → create `WorkbookRuntime` with app-owned binding manifest → set batch inputs → recalculate once → read typed outputs/errors → reset/what-if → optionally export session/bundle. Journey covers quote calculators, loan models, pricing/roll-up sheets, unit conversion, inventory and plans.
2. **Browser workbook app:** `Workbook.import(bytes)` in a Worker/main thread → inspect graph/capabilities → edit/recalc/validate/explain → suspend on `InputRequired`/`CapabilityRequired` → provide responses → lossless emit/bundle export/import entirely in memory, with typed JS errors and explicit lifecycle (`free`/`using`).
3. **Calculation & graph exploration:** project formulas/names/tables/external refs into a deterministic property graph; traverse precedents/dependents/impact/SCC/cycles; evaluate with lazy/memoized/fuel-metered engine; inspect spills/traces/dynamic edges/iterative convergence; compare incremental vs full recalculation.
4. **Macro-driven automation:** never auto-run on import; explicitly attach/run VBA macros/UDFs/events with typed Variant arguments/results, forms/messages through the input-request protocol, sandboxed VFS/HTTP/env/clipboard/host-object factories, fuel/limits/effects reports; macro cell edits commit transactionally through lossless document/emission guardrails; protected projects require host-supplied verified password.
5. **Lossless migration/fidelity pipeline:** import any supported OOXML → F0 passthrough or F1 span-patched edits validated by own structural validators/token whitelists → export full/graph-only bundle (JSON/NDJSON/ZIP) → import in another process/session → emit F0 exact or committed edited workbook; graph-only is read-only; missing/corrupt blobs fail closed; `vbaProject.bin` byte-preserved.
6. **Storage/analytics integration (host-owned):** export deterministic canonical bundles/blobs and graph/validation/error reports for host storage, indexing, or analytics; no DB drivers/SQL DDL/storage adapter traits are provided by Teburu.
7. **Validation & diagnostics:** validate model/bindings/formulas/graph statically and post-calc; run configurable “wrong cell reference” lints; collect/classify error cells, root causes vs propagated errors, affected outputs, bounded explanations; machine-readable reports/CLI JSON.

## Product principles / differentiators

- **Fidelity first:** F0 byte-identity, F1 lossless patching, fail-closed on unprovable layouts; fidelity report with hashes/preserved features.
- **Typed, resumable everything:** every prompt/form/message/capability/VBA input is an API request with schema/ids/policy; no hidden blocking UI or ambient I/O.
- **All-layer VBA in 1.0 scope:** V1 language/runtime library, V2 Excel object model/events, V3 formatting/validation/forms/shapes/charts metadata where representable, with sandbox boundaries and coverage inventories/dashboards/CI gates.
- **Deterministic across native/WASM:** injected clock/RNG/locale/capabilities; explicit math/rounding/parity register; cross-target golden vectors.
- **Performance is a feature:** incremental dirty-subgraph scheduling, compact structures, streaming/minimal-copy I/O, speed/size WASM profiles, benchmark gates (budgets in [PERFORMANCE.md](PERFORMANCE.md)).
- **No DB/storage coupling:** export/import-only contract; host owns persistence.
- **From scratch + basic plumbing:** engines implemented in-house; only basic plumbing crates allowed and owned per concern; prior art used for reference/benchmarks/fixtures only.
- **Honest validation:** own validators + synthetic fixtures + wild corpus robustness only; never call unexecuted Excel acceptance “validated”; parity/acceptance tracked in [UNVERIFIED-PARITY.md](UNVERIFIED-PARITY.md) and [EXCEL-ACCEPTANCE.md](EXCEL-ACCEPTANCE.md).

## Non-goals for 1.0

- **MCU / `no_std`**, WIT components, and **native non-Rust FFI/C ABI bindings** (post-1.0/out of scope; native Rust API + browser TS/WASM + optional CLI only).
- **Real Excel/VBA validation as a required oracle** (deferred acceptance packs; no environment in current CI).
- **F3 structural edits** (row/column/sheet insertion/deletion/reordering); unsupported structural operations fail closed with typed diagnostics.
- **`.xlsb`, legacy `.xls`, ODS, CSV** formats.
- **Database/storage adapters, SQL DDL, IndexedDB/localStorage persistence**; bundles are caller-owned bytes/files.
- **OS-specific VBA automation:** Win32/DLL `Declare`, arbitrary COM/ActiveX/`CreateObject`/`GetObject`, shell/process spawn, registry, UI automation — blocked by ADR; files/network/environment/clipboard/UI/host objects are sandboxed host capabilities only.
- **Arbitrary regex/XML/XPath beyond documented bounded subsets** and **real binary VB6 UserForm designer streams** (synthetic designer format supported; binary streams fail closed).
- **Full Excel/VBA parity claims** for unverified/`conformance_pending` inventory items; exclusions/capability gates are explicit.
- **A production reference webservice** (example-only thin wrapper, non-gating for 1.0).

## Success measures

- Every checklist task/exit gate G0–G11 evidenced; 100% function/VBA inventories accounted for with accurate states/tests/CI gates (when 1.0); no silent stubs.
- CI green across Linux/macOS/Windows native, MSRV 1.89, wasm32 check, wasm-package/Node/browser smoke, docs/clippy/fmt/deny/coverage/inventory gates.
- Lossless F0/F1 conformance across synthetic + wild corpus; bundle canonical round-trips; fail-closed adversarial/resource tests; no P0/P1 security findings.
- Performance budgets in [PERFORMANCE.md](PERFORMANCE.md) met/approved; WASM sizes/profiles published.
- AGPL compliance/source-offer artifacts present; release dry-run reproducible; migration/rollback/security docs complete.
