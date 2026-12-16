# Architecture overview

Teburu is a layered Rust workspace with a browser/WASM facade, native CLI, and example-only webservice wrapper. The authoritative design rationale is in `docs/adr/` and `docs/plan/README.md`; this page summarizes how the crates fit together.

## Crate dependency layers

The CLI, web service and WASM package use the `teburu` facade.
The table lists direct workspace dependencies in production builds.

| Crate | Depends on |
|---|---|
| `teburu-core`, `teburu-formula` | None |
| `teburu-graph`, `teburu-ooxml` | `teburu-core`, `teburu-formula` |
| `teburu-calc` | `teburu-core`, `teburu-formula`, `teburu-graph` |
| `teburu-functions` | `teburu-core`, `teburu-calc` |
| `teburu-runtime` | `teburu-core`, `teburu-graph`, `teburu-calc`, `teburu-functions` |
| `teburu-vba` | `teburu-core`, `teburu-graph`, `teburu-calc`, `teburu-functions`, `teburu-runtime` |
| `teburu-wire` | `teburu-core`, `teburu-graph`, `teburu-runtime`, `teburu-vba` |
| `teburu` | All crates listed above |

- **`teburu-core`** — primitive IDs/addresses/values/errors/dates/limits/diagnostics, sparse workbook/sheet/package/document models, `WorkbookDocument` transactional mutation/overlays/edit tracking/guardrails. No I/O or external engine coupling; owns SHA-256 helpers through `sha2`.
- **`teburu-formula`** — lexer/parser/AST/structured references/canonical printer, shared function-name metadata (`_xlfn`/`_xlws`/`_xlpm`), AST translation and shared-formula expansion. R1C1 is explicitly rejected/unparsed per ADR-0016.
- **`teburu-graph`** — deterministic projection to `teburu.graph.v1` nodes/edges, indexes, traversals (precedents/dependents/impact), SCC/cycles, topological order, invariants/validation.
- **`teburu-calc`** — binder/resolved IR/dependency extraction; values/coercions/operators/criteria/locale/format engine/special functions/regex VM; metadata-driven function registry/ABI; evaluator with lazy args, LET/LAMBDA, spills/dynamic refs/cycles/iterative calc/fuel; deterministic dependency graph/scheduler/incremental workbook sessions and traces. **Does not depend on `teburu-functions`**.
- **`teburu-functions`** — built-in worksheet functions, family features and registry composition. The facade, runtime and VBA bridge use this crate to create their default registries.
- **`teburu-ooxml`** — hardened OPC/ZIP detect/read/writer, lazy `PartStore` (metadata-only validation, on-demand decompression, borrowed/streaming access, memory accounting), semantic import (sheets/cells/shared strings/formulas/tables/names/external links), lossless raw-span XML patching/emission (calc metadata/calcChain, formula canonicalization), capability/fidelity/opaque-feature detection, own structural validators/semantic diffs/token diff whitelist, deterministic synthetic/adversarial fixture builders. Owns `zip`/`quick-xml`/CRC plumbing.
- **`teburu-wire`** — `serde_json`/Base64/NDJSON/canonical JSON and versioned DTOs/codecs/migrations: lossless `WorkbookBundle` (`bundle-v1`), runtime manifests/protocol/session/reports (`runtime-v1`), VBA protocol/snapshots/reports/inventories (`vba-v1`). Owns serialization plumbing; domain types stay separate.
- **`teburu-runtime`** — app-owned binding manifests, typed input/output conversions/date systems, normalized runtime sessions with immutable base + overlays, suspend/resume input/capability request protocols, deterministic `MockHost` capabilities, static validation/lints, post-calc error analysis/root-cause attribution/explanations.
- **`teburu-vba`** — read-only CFB/MS-OVBA container/metadata/protection/compression parser, span lexer, parser/AST, symbol index, value/type system, resumable AST interpreter (procedures/classes/errors/limits/sandbox denials), runtime library, events/UserForms/forms, sandboxed in-memory VFS/network/env/clipboard/host-object factories, V2/V3 workbook host object model, coverage inventories/dashboards/CLI, runtime bridge/protocol/host integration.
- **`teburu`** — facade re-exports and high-level convenience orchestration (workbook import/info/graph/evaluate/edit/emit, lossless bundle export/import/restore/emit, runtime creation/JSON helpers/VBA attach/run/events/snapshots). Contains no business logic; Rust API is the primary native target (no native FFI).
- **`teburu-cli`** — native `teburu` binary: `validate`/`run`/`explain`/`info`/`emit`/`bundle export|import` with JSON automation and deterministic exit codes.
- **`teburu-webservice`** — example-only reference HTTP/1.1 JSON wrapper around the `teburu` facade: in-memory sessions, import/validate/inputs/recalc/workflow suspend-resume/export/import/emit endpoints, request limits, AGPL §13 source-offer page. Thin by design (no calculation logic); non-gating for 1.0.
- **`teburu-wasm` + `packages/teburu-wasm`** — browser TypeScript/WASM facade (`Workbook`, `WorkbookRuntime`, `VbaProject`, `VbaSession`), typed errors/lifecycle, Worker protocol/example, npm package/Bun+TypeScript build scripts, Bun/Playwright browser tests.
- **`teburu-testkit`** — wild-corpus manifest loader/screener, deferred Excel acceptance pack model, test support; no production dependency leaks into shipped crates.
- **`xtask`** — repository automation: fixture/wild verification, dependency-boundary checks, function inventory/dashboard/scaffold/check, VBA inventory check binary lives in `teburu-vba`.

## Data and control flows

### Worksheet storage

The [worksheet importer](../crates/teburu-ooxml/src/import/sheet.rs) reads complete, simple UTF-8 numeric cells, shared strings, styled blanks and formulas with optional numeric cached values directly from the buffered row. For shared formulas, the importer reads simple members directly and defers storage until it knows the master and range or reaches the end of the sheet. The XML event reader handles masters, other cells, UTF-16, and cells that cross buffer boundaries. Both paths check address order, numeric values, dictionary indexes, and the workbook cell limit. Direct reads require sufficient XML depth for both the cell and its value.

The [column builder](../crates/teburu-core/src/sheet/columns.rs) groups cells in bands of 256 rows. Each column has separate presence bitmaps for numbers and unstyled shared text. Each block has one common numeric style. Text uses `u32` indexes into a workbook dictionary. Blocks with fewer than eight values, style exceptions, formulas, cells with metadata, and edits use [sorted sparse blocks](../crates/teburu-core/src/sheet/blocks.rs). Both stores contribute to row-major iteration and bounds.

When a band closes, the [numeric encoder](../crates/teburu-core/src/sheet/columns/numbers.rs) selects a representation for each column. It stores a constant once. Exact signed 32-bit integers can use 8-bit or 16-bit offsets from the minimum. A local dictionary of original `f64` values and byte indexes replaces wider storage only when its payload is smaller. Other numbers retain their original `f64` bits. Integer conversion requires a bit-exact round trip, including the sign of zero. Reads decode the requested value directly.

Internal worksheet scans use `SheetData::iter_compact()` for full sheets and `iter_range_compact()` for ranges. Address-only scans use `keys()` or `keys_range()`. Use `get_compact()` for individual reads during a scan. The existing `get()` and `iter()` methods return stable cell references. The first such read of a packed number caches the numeric cells in that column block. A full reference scan can therefore increase retained memory. Validation, equality, address scans, and formula capability detection do not populate this cache.

### Import → graph → emit / bundle

1. `teburu-ooxml` detects format/capabilities, reads OPC/ZIP bounded parts, parses SpreadsheetML into `teburu-core` `Package`/`Workbook`/`WorkbookDocument` preserving raw parts/extra metadata/formula forms/metadata flags. The Rust facade calls `read_document_owned`. The `from_owned_bytes` constructors transfer the input buffer directly. The slice constructors copy it. It reads metadata and shared strings first. The worksheet parser then reads XML events directly from each ZIP entry in workbook order. It uses a 64 KiB input buffer and scratch space for the largest XML event. It checks decompressed size and CRC before retaining a reference to the original entry for later reads. It also checks unreferenced worksheet entries and preserves ZIP part order. The lower-level `read_package` and `read_package_owned` APIs still load all parts eagerly. The first request for raw bytes restores and caches that part from the validated, immutable ZIP archive. Size checks and F0 emission do not require decompression. A caller that retains the source package during borrowed import retains its own buffers.
2. `teburu-graph` projects cells/names/tables/external refs/unresolved dynamic markers into deterministic nodes/edges. Bundle export can include graph records plus raw package parts/blobs and document state.
3. Pristine/no-op documents emit original archive bytes (F0). The CLI and `ImportedWorkbook::emit_borrowed` reuse the original archive buffer and compute its digest once for both report fields. Committed edits go through `WorkbookDocument` transactions/guardrails; `teburu-ooxml` patches only targeted byte spans, preserves untouched parts/`vbaProject.bin`, applies formula canonicalization/calc metadata, and returns `EmissionReport` with hashes/warnings.
4. Bundles serialize via `teburu-wire` to canonical JSON, NDJSON+blobs, or deterministic ZIP; decode/restore validates schema versions/unknown fields/counts/hashes/limits and rejects graph-only emit/missing blobs fail-closed.

### Runtime request/suspend/resume loop

`WorkbookRuntime` holds base document + overlays + manifest + options. Inputs validate/convert/update overlays atomically; recalculation delegates to `teburu-calc`. Workflows/VBA bridge call host capabilities or prompts → session returns `Ok` with `InputRequired`/`CapabilityRequired` and pending requests/messages → host provides validated responses/declines/cancels → session resumes; completed runs commit macro edits transactionally/recalculate; reset restores base. Every input is a typed request; no hidden blocking UI/ambient I/O.

### VBA execution

`teburu-vba` parses CFB/MS-OVBA/project/dir/module source and builds AST/symbol index/interpreter. No auto-run; execution is explicit via `Program`/`VbaSession` or runtime/facade bridge. Interactions/capabilities suspend through typed requests with deterministic journal/snapshot replay; object model operates over `WorkbookHost` (in-memory/core/document-backed). V1–V3 language/runtime/object-model coverage is inventoried in checked-in JSON/dashboards with CI validation.

### Browser/WASM

The viewer worker uses one optional `WorkbookSession` per open WASM workbook.
The document owns the committed edits and the source package for export.
After a successful scalar edit, the handle updates the session's workbook copy.
It hides the old calculation while edits are pending. It discards the session
if the edit changes a formula, clears a cell, or cannot be mirrored.
The session borrows clean results during the edit. The graph retains its
calculation order until a dependency or spill layout changes. The worker keeps
dynamic reference tracking active and omits the per-cell trace records.
See [incremental calculation](PERFORMANCE.md#incremental-calculation-in-the-browser).

`teburu-wasm` wraps facade/runtime/VBA APIs as wasm-bindgen classes returning/accepting typed JS values/`Uint8Array`/JSON DTOs; errors map to `TeburuError` objects. Build script runs wasm-bindgen/wasm-opt with speed/size packs; npm package ships ESM glue/`.d.ts`/Worker helper; native/WASM golden vectors verify deterministic parity.

## Cross-cutting invariants

- **No DB/storage adapters**; export/import only.
- **No ambient I/O/clock/RNG/locale/network/environment/clipboard** in core libraries; host capabilities are explicit/injected/deterministic mocks for tests.
- **Determinism:** sorted maps/order, injected locale/clock/RNG, canonical JSON/ZIP metadata (fixed Unix attributes/timestamps), stable IDs/ordinals, cross-platform golden tests.
- **Fail-closed safety:** resource limits, sandbox/OS denials, schema/newer-version rejection, signature/IRM/macro preservation guards, transactional failures leave state/archive untouched.
- **From-scratch engines + basic plumbing policy** (ADR-0013/0015): no prior-art engine wrapping/copying; plumbing crates owned per concern.
- **Verification honesty:** own validators/synthetic fixtures/wild-corpus robustness; Excel/VBA acceptance deferred and tracked in `UNVERIFIED-PARITY.md`/`EXCEL-ACCEPTANCE.md`; function/VBA coverage dashboards validated by CI gates.
