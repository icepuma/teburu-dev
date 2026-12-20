# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

- **App developers** embedding a workbook calculation/automation runtime inside a desktop/web/service product without launching Excel or a database.
- **Browser app authors** loading workbooks in a Web Worker / main thread with typed TypeScript APIs, `Uint8Array` transfer, deterministic mocks/host callbacks, and no ambient filesystem/network/UI.
- **Analysts/modelers and auditors** inspecting formulas/dependencies/graphs, testing what-if inputs, diagnosing broken references/cycles/error propagation, and preserving workbook fidelity on export.
- **Macro-enabled workbook maintainers** exposing existing VBA workflows through typed inputs/events/forms/cells with sandboxed capabilities and explicit trust/invocation.
- **Host/platform integrators** providing VFS mounts, HTTP transport, environment/clipboard, file pickers, external data/cube/RTD services, custom functions, and allowlisted object factories, plus exporting/importing bundles into their own storage/analytics systems (outside Teburu; no built-in DB adapters).
- **Contributors/maintainers** governed by ADRs, coverage inventories/dashboards, own validators, synthetic fixtures, and a curated wild corpus.

## Product Purpose

Teburu is a from-scratch Rust library/runtime (native Rust API for in-app embedding and browser TypeScript/WASM) for Excel workbooks. It turns OOXML Excel workbooks (`.xlsx/.xlsm/.xltx/.xltm`, transitional + strict) into:

- a deterministic, lossless semantic workbook/package model and property graph;
- a typed, resumable application runtime (declared inputs/outputs, batch what-if recalculation, validation/error attribution, and suspend/resume for prompts/forms/capabilities);
- an Excel formula calculation engine with modern functions, dynamic arrays/spills, dynamic references, incremental scheduling, iterative calculation, and a metadata-driven function ABI;
- an all-layer (V1–V3) sandboxed VBA interpreter/object model/events/forms with explicit host-mediated VFS/network/environment/clipboard/UI/host-object capabilities;
- lossless export/import bundles (canonical JSON, streaming NDJSON+blobs, deterministic ZIP) with no database/storage adapters;
- lossless F0 byte-identical pass-through and F1 span-patched edited emission preserving unknown parts, formatting, extensions, and read-only `vbaProject.bin`.

It is **AGPL-3.0-or-later**, speed-first (“wicked fast” is a release-gating requirement), and built without wrapping/copying prior-art engines. Real Excel/VBA parity is tracked as explicitly unverified until deferred acceptance is possible.

## Positioning

A from-scratch, lossless Excel workbook engine with deterministic native/WASM parity, a typed resumable runtime, sandboxed all-layer VBA, and an export/import-only storage contract. No spreadsheet engine, database driver, or storage adapter is wrapped or required.

## Operating Context

Teburu is embedded in Rust services and desktop/web products, used from browser TypeScript/WASM in a Worker or main thread, driven from an optional CLI for diagnostics and batch work, and inspected through the website at [teburu.dev](https://teburu.dev). Workbooks, bundles, and caller-owned bytes/files remain the persistence boundary; host applications supply VFS/HTTP/environment/clipboard/file-picker/external-data/cube/RTD capabilities explicitly.

### Core use cases / top journeys

1. **Embedded workbook calculator:** import workbook bytes → build graph/inspect capabilities → create `WorkbookRuntime` with app-owned binding manifest → set batch inputs → recalculate once → read typed outputs/errors → reset/what-if → optionally export session/bundle. Journey covers quote calculators, loan models, pricing/roll-up sheets, unit conversion, inventory and plans.
2. **Browser workbook app:** `Workbook.import(bytes)` in a Worker/main thread → inspect graph/capabilities → edit/recalc/validate/explain → suspend on `InputRequired`/`CapabilityRequired` → provide responses → lossless emit/bundle export/import entirely in memory, with typed JS errors and explicit lifecycle (`free`/`using`).
3. **Calculation & graph exploration:** project formulas/names/tables/external refs into a deterministic property graph; traverse precedents/dependents/impact/SCC/cycles; evaluate with lazy/memoized/fuel-metered engine; inspect spills/traces/dynamic edges/iterative convergence; compare incremental vs full recalculation.
4. **Macro-driven automation:** never auto-run on import; explicitly attach/run VBA macros/UDFs/events with typed Variant arguments/results, forms/messages through the input-request protocol, sandboxed VFS/HTTP/env/clipboard/host-object factories, fuel/limits/effects reports; macro cell edits commit transactionally through lossless document/emission guardrails; protected projects require host-supplied verified password.
5. **Lossless migration/fidelity pipeline:** import any supported OOXML → F0 passthrough or F1 span-patched edits validated by own structural validators/token whitelists → export full/graph-only bundle (JSON/NDJSON/ZIP) → import in another process/session → emit F0 exact or committed edited workbook; graph-only is read-only; missing/corrupt blobs fail closed; `vbaProject.bin` byte-preserved.
6. **Storage/analytics integration (host-owned):** export deterministic canonical bundles/blobs and graph/validation/error reports for host storage, indexing, or analytics; no DB drivers/SQL DDL/storage adapter traits are provided by Teburu.
7. **Validation & diagnostics:** validate model/bindings/formulas/graph statically and post-calc; run configurable “wrong cell reference” lints; collect/classify error cells, root causes vs propagated errors, affected outputs, bounded explanations; machine-readable reports/CLI JSON.

### Success measures

- Every checklist task/exit gate G0–G11 evidenced; 100% function/VBA inventories accounted for with accurate states/tests/CI gates (when 1.0); no silent stubs.
- CI green across Linux/macOS/Windows native, MSRV 1.100, wasm32 check, wasm-package/Node/browser smoke, docs/clippy/fmt/deny/coverage/inventory gates.
- Lossless F0/F1 conformance across synthetic + wild corpus; bundle canonical round-trips; fail-closed adversarial/resource tests; no P0/P1 security findings.
- Performance budgets in [PERFORMANCE.md](PERFORMANCE.md) met/approved; WASM sizes/profiles published.
- AGPL compliance/source-offer artifacts present; release dry-run reproducible; migration/rollback/security docs complete.

## Capabilities and Constraints

The capabilities are the six areas in [Product Purpose](#product-purpose). Key constraints:

- **No DB/storage coupling:** export/import-only contract; host owns persistence. No database drivers, storage adapters, or SQL DDL.
- **No ambient I/O or state:** logic crates are deterministic and target-agnostic; clock/RNG/locale/environment/capabilities are injected.
- **Fail-closed fidelity:** F0 byte-identity, F1 lossless patching, and fail-closed behavior on unprovable layouts; fidelity reports include hashes and preserved features.
- **Real Excel/VBA acceptance is deferred:** own validators, synthetic fixtures, and wild-corpus robustness are used; nothing is labeled Excel-validated until an oracle run exists.
- **License:** AGPL-3.0-or-later with source offer at <https://github.com/icepuma/teburu-dev>.

### Non-goals for 1.0

- **MCU / `no_std`**, WIT components, and **native non-Rust FFI/C ABI bindings** (post-1.0/out of scope; native Rust API + browser TS/WASM + optional CLI only).
- **Real Excel/VBA validation as a required oracle** (deferred acceptance packs; no environment in current CI).
- **F3 structural edits** (row/column/sheet insertion/deletion/reordering); unsupported structural operations fail closed with typed diagnostics.
- **`.xlsb`, legacy `.xls`, ODS, CSV** formats.
- **Database/storage adapters, SQL DDL, IndexedDB/localStorage persistence**; bundles are caller-owned bytes/files.
- **OS-specific VBA automation:** Win32/DLL `Declare`, arbitrary COM/ActiveX/`CreateObject`/`GetObject`, shell/process spawn, registry, UI automation — blocked by ADR; files/network/environment/clipboard/UI/host objects are sandboxed host capabilities only.
- **Arbitrary regex/XML/XPath beyond documented bounded subsets** and **real binary VB6 UserForm designer streams** (synthetic designer format supported; binary streams fail closed).
- **Full Excel/VBA parity claims** for unverified/`conformance_pending` inventory items; exclusions/capability gates are explicit.
- **A production reference webservice** (example-only thin wrapper, non-gating for 1.0).

## Brand Commitments

- **Name:** Teburu.
- **License and source offer:** AGPL-3.0-or-later; source and source-offer URL <https://github.com/icepuma/teburu-dev> must remain intact in metadata, READMEs, and release artifacts.
- **Voice and posture:** honest validation and explicit capability/parity gaps; never call unexecuted Excel acceptance “validated.”
- **Performance:** “wicked fast” is a release-gating requirement; speed and size budgets are enforced.
- **Engineering identity:** from-scratch engines; only basic plumbing crates allowed, with one owning crate per concern; prior art is used for reference, benchmarks, and fixtures only.

## Evidence on Hand

- Product and engineering evidence: [ARCHITECTURE.md](ARCHITECTURE.md), [CONFORMANCE.md](CONFORMANCE.md), [READINESS.md](READINESS.md), [STRESS.md](STRESS.md), [PERFORMANCE.md](PERFORMANCE.md), [benchmarks/REPORT.md](benchmarks/REPORT.md), and [UNVERIFIED-PARITY.md](UNVERIFIED-PARITY.md).
- Worksheet-function evidence: [inventory.json](functions/inventory.json), [dashboard.md](functions/dashboard.md), [PARITY-NOTES.md](functions/PARITY-NOTES.md), and the generated [OKF v0.3 bundle](okf/index.md) rendered at [teburu.dev/docs](https://teburu.dev/docs/).
- Runnable examples and fixtures: [native_service.rs](../crates/teburu/examples/native_service.rs), [workflow_inputs.rs](../crates/teburu/examples/workflow_inputs.rs), [vba_embedding.rs](../crates/teburu/examples/vba_embedding.rs), synthetic WASM fixtures under `crates/teburu-wasm/tests/fixtures/`, and the curated wild corpus under `fixtures/wild/demo-set-1/`.
- Public website: [teburu.dev](https://teburu.dev) (workbook playground and docs).
- Explicit absences future work must not fabricate: no real desktop Excel/VBA acceptance has been executed, no production reference webservice exists, no database/storage adapters are provided, and no customer testimonials, case studies, or external benchmark claims are recorded here.

## Product Principles

- **Fidelity first:** F0 byte-identity, F1 lossless patching, fail-closed on unprovable layouts; fidelity reports expose hashes and preserved features.
- **Typed, resumable, deterministic boundaries:** every prompt/form/message/capability/VBA input is an API request with schema, ids, and policy; injected clock/RNG/locale/capabilities keep native and WASM behavior deterministic with no hidden blocking UI or ambient I/O.
- **All-layer sandboxed VBA with explicit trust:** V1 language/runtime library, V2 Excel object model/events, V3 formatting/validation/forms/shapes/charts metadata where representable, backed by sandbox boundaries and coverage inventories/dashboards/CI gates.
- **Performance and from-scratch engineering:** incremental dirty-subgraph scheduling, compact structures, streaming/minimal-copy I/O, speed/size WASM profiles, benchmark gates, and in-house engines with only approved basic plumbing crates.
- **Export/import-only storage and honest validation:** the host owns persistence and storage/analytics integration; synthetic fixtures and wild-corpus robustness are the evidence, with unexecuted Excel acceptance kept explicitly unverified.
