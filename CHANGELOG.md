# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
The project is licensed under `AGPL-3.0-or-later`. See
[docs/RELEASE-NOTES-0.1.0.md](docs/RELEASE-NOTES-0.1.0.md) for the 0.1.0 release notes,
AGPL source-availability statement, validation disclosure, and deferred
Excel/VBA acceptance items.

## [Unreleased]

Fixed:

- In a calculation session, a whole-column reference read through `INDIRECT` or `OFFSET` could miss spilled cells after an edit.

Performance:

- The viewer and VBA recalculate only the affected formulas in workbooks with spills or random functions. With 20,000 formulas and a small spill, an edit took about 60 ms natively and now takes less than 0.1 ms. Blocked spills, and random functions together with spills or dynamic references, still need a full calculation.
- `CalculationProfile::is_reusable` accepts these sessions. Attach a new environment for each edit if the workbook uses random functions.

## [0.5.0] - 2026-12-23

Fixed:

- VBA knows `xlCalculationManual`, `xlCalculationAutomatic` and `xlCalculationSemiautomatic`. Without `Option Explicit`, `Application.Calculation = xlCalculationManual` selected automatic calculation.
- Leaving manual calculation in VBA recalculates the workbook. In manual mode, a new formula gets a result at once, and a value written over a formula reads back as written. See the [migration notes](docs/MIGRATION.md#changes-since-040).

Performance:

- `WorkbookRuntime` recalculates large models in time proportional to their size. With 50,000 formulas and one that depends on the input, a change took about 2 s and now takes about 6 ms. The `runtime.large_model` benchmark, where 200 lookups depend on the input, takes about 15 ms.
- A runtime input outside a range no longer disables lookup indexes and running sums for it.
- `UNIQUE` no longer compares every row with every other row. For 20,000 distinct text values it took about 21 s and now takes about 5 ms.
- VBA cell writes recalculate only the affected formulas. The cost of `WorkbookDocument::apply_edits` no longer grows with earlier edits.

Added:

- `WorkbookSession::detach` and `DetachedSession` keep a calculation session without its environment. `CalculationProfile::is_reusable` tells whether the session can take the next edit.
- `WorkbookSessionBuilder::with_overlays` and `Evaluator::with_results`.
- The `runtime.large_model` benchmark.

## [0.4.0] - 2026-12-21

Some results and edit rules change. See the [migration notes](docs/MIGRATION.md#changes-since-030).

Calculation:

- A second pass runs only when resolved `INDIRECT` or `OFFSET` references add a cycle, or with spills, truncated dynamic edges or custom functions.
- `VLOOKUP` and `HLOOKUP` with a calculated column or match argument can use the lookup index. Error values in a key column and unrelated spills no longer disable it.
- Running sums skip text, Boolean and empty cells. Unrelated spills no longer disable them.
- An indexed lookup costs a fixed 16 evaluation steps. Thousands of lookups in a large table no longer exceed the default limit.
- Whole-column lookups and conditional aggregates read only stored and spilled cells instead of failing with `ArrayLimitExceeded`.
- `INDEX` works as an endpoint of a range, as in `A1:INDEX(A1:A10,3)`, in unions and intersections, and in defined names.
- Defined names built on `OFFSET`, `INDIRECT`, intersections or computed ranges return the right cells. Volatile functions inside names recalculate.
- Long operator chains calculate. Excessive ones fail only their own cell.
- Circular formulas give the same values when a workbook opens and after an edit.
- Dynamic references into long formula chains no longer fail with a recursion error.
- Sessions no longer keep results or spills of replaced formulas. Blocked spills update when their cells become free.
- `DEFAULT_MAX_DYNAMIC_EDGES` is 65,536 instead of 1,024.
- Names that reuse each other, and many formulas that read the same range, no longer take exponential or quadratic time.

Import and editing:

- Clearing a cell keeps its style. Added `WorkbookDocument::remove_cell`, which also drops the style.
- Cell strings decode `_xHHHH_` escapes. Text that looks like an escape is escaped on export.
- Shared text copied into cells counts against `max_uncompressed_bytes`. Import rejects a worksheet part used by two sheets.
- Import of styles, text, Boolean and error cells is faster. Large content-type, name and sheet lists no longer take quadratic time.

Browser package:

- Reject non-finite numbers and host values nested deeper than 128 levels instead of storing an empty cell.
- Clearing a cell that holds no formula reuses the calculation session.
- Cells keep their last calculated results after an edit or a failed calculation.
- `readCells` returns spilled values.

VBA:

- Host names that resolve to a private address are blocked, also after redirects. Custom transports must implement `Transport::resolve`. Added `is_private_address`.
- Macro values can use at most 256 MiB in total.
- Arrays and user-defined types copy on assignment and `ByVal`. Large copies use steps.
- Errors, denials and prompts in automatic `Change` and `Calculate` handlers reach the macro that made the change.
- Deep recursion and long expressions stop with `vba.runtime.stack_depth_exceeded` or a parse error instead of a stack overflow. Deeply nested values stop with `vba.runtime.value_depth_exceeded`.
- `Split`, `InStr` and `Replace` handle text comparison of non-ASCII text. `Replace` and `Join` check the string limit before the text grows.
- `Range.Clear` removes cell styles. `ClearContents` keeps them.
- `LongLong` and `Currency` conversions are exact. Boolean arithmetic returns `Integer`.
- The private-address check blocks alternate spellings of IP addresses.
- Module variables and keyed `Collection` items no longer take time proportional to the size of the module or collection.

## [0.3.0] - 2026-12-21

The workspace targets 0.3.0. `CalculationProfile` is now `#[non_exhaustive]`, which requires [source changes](docs/MIGRATION.md#calculation-profiles-are-non-exhaustive) for struct literals and exhaustive patterns.

- Added `CalculationProfile::lookup_refusals` (`lookupRefusals` in WASM). It counts lookups that scanned the range instead of using an index, by reason. The site's performance panel lists them.

## [0.2.0] - 2026-12-21

The workspace targets 0.2.0. The new Rust enum variants and shape fields require [source changes](docs/MIGRATION.md) for exhaustive matches and struct literals.

- Changed the graph to schema `teburu.graph.v2` and bundles to `teburu.bundle.v2`. Cell, single-cell range, `contains` and `references` IDs have new values. Version 1 bundles are still read. See the [migration notes](docs/MIGRATION.md#graph-schema-v2-and-bundle-schema-v2) and [ADR-0027](docs/adr/0027-structural-graph-ids-and-threadless-graph.md).
- Changed `WorkbookId`, `SheetId`, `NodeId` and `EdgeId` to hold the raw digest. Graph labels, property keys and string values use `teburu_graph::Text`. Both need [source changes](docs/MIGRATION.md#identifiers-store-raw-digests).
- Removed all threads from `teburu-graph`. Graph builds are faster on native and several times faster on WASM. Whole-column references no longer grow the dependency index with the square of the row count.
- Added [worksheet sort fields](docs/MIGRATION.md#worksheet-sort-objects) to the VBA memory host.
- Fixed missing values in `SUBTOTAL` and `AGGREGATE` when a table column name looks like a function call.
- Added namespace checks, prefix wildcards and text normalization to `FILTERXML`.
- Added VBA line styles, arrowheads and patterned fills to the memory host. See the [Rust migration notes](docs/MIGRATION.md#shape-settings-and-xml-namespaces).

## [0.1.0] - 2026-12-15

- Build and test CLI archives for Linux, macOS and Windows on release PRs. Publish the tested files on merge. Include the Cargo archives for optional crates.io publication.

- Added function and field sort vectors to `GROUPBY` and `PIVOTBY`. Pivot headers preserve field types on separate rows.
- Corrected actual/actual year lengths across New Year for `YEARFRAC` and financial functions.
- Added safe range merges, linked note shapes and table column total settings on the VBA memory host.
- Preserved uncovered text in partial `PHONETIC` readings. Import rejects overlapping spans and invalid UTF-16 boundaries.
- Added hierarchical grouping and pivot subtotals, measure sorts, parent percentages and XPath predicates.
- Applied VBA project constants to analysis and execution. Bounded `Like` memory use and preserved source offsets after inactive Unicode lines.
- Preserved name scope on edits and deletion. Added shape selection and solid paint metadata in memory.

- Added trim references and corrected forecast gap handling and depreciation validation.
- Added VBA implicit type defaults, active error reset and bounded conditional expressions.
- Added memory host support for notes and filter collections, chart activation, source metadata and range replacement. See [Rust migration notes](docs/MIGRATION.md#pre-10-changes-and-migration-notes).

- Read hidden rows and phonetic guides from worksheets. Added cell-specific environment overrides and corrected INFO results.
- Checked pivot size before allocation and fixed totals for two-argument lambdas. Extended FILTERXML predicates and document ordering.
- Added VBA lazy object creation, event handlers per instance, memory-only protection flags and selected SpecialCells queries.

- Corrected odd coupon prices and yields, depreciation at salvage, and extreme distribution inputs.
- Added Japanese katakana width conversions and VBA session window properties, R1C1 address output and bounded Range.Find searches.
- Corrected VBA window constants. Negative On Error targets now return a parser error. Decimal calculations use checked base-10 operations for exact operands. Module default types apply to declared names.

- Added binary search for sorted XLOOKUP and XMATCH ranges and wildcard matching for exact VLOOKUP and HLOOKUP searches.
- Accepted XML Boolean values `true` and `false` in worksheet cells.
- Added seven Calamine fixtures and verified their import outcomes. Downloads now use the reviewed manifest as the source of expected hashes.

### Added

- Initial release preparation (M12-14..M12-18): version 0.1.0 across workspace/npm, Cargo publish metadata enabled for publishable crates (internal bench/webservice/xtask excluded), ordered `cargo publish --dry-run --workspace` packaging/verification, docs.rs-style rustdoc build, reproducible WASM build check (`packages/teburu-wasm/scripts/repro-check.ts`, wired into `bun run verify`), release-readiness audit with explicit owner waivers (`docs/READINESS.md`), post-1.0 roadmap (`docs/ROADMAP.md`), and maintenance workflow (`docs/MAINTENANCE.md`).
- Release/API hardening (M12-09/M12-10): checked-in public API snapshot (`docs/api/public-api.txt`, diffed by `scripts/semver_gate.sh` with pinned cargo-public-api/nightly), Rust API Guidelines review (`docs/API.md`, `#[non_exhaustive]` public errors, ownership/Send+Sync assertions), pairwise feature-powerset gate (`scripts/feature_powerset.sh`), draft 2020-12 JSON Schemas with example validation and TypeScript codegen (`docs/schema/*.schema.json`, `scripts/schema_check.py`, `packages/teburu-wasm/schema.generated.d.ts`), dependency duplicate/license review (`scripts/dependency_review.py`, `docs/DEPENDENCIES.md`), Cargo/npm AGPL metadata gates, coverage table sync check, CLI docs/help check, and updated documentation/release notes (`docs/RELEASE-NOTES-0.1.0.md`, quickstart/stale-doc fixes, deprecation policy).
- Architecture, delivery checklist, prior-art research, and wild-corpus planning documents.
- Pinned wild corpus `demo-set-1` (100 files across 9 upstream projects) with hashes, licenses, and verification scripts.
- Rust 2024 workspace skeleton for all planned crates, workspace lints, and AGPL-3.0-or-later licensing.
- `nextest`-based GitHub Actions CI (Linux/macOS/Windows, MSRV 1.88, clippy, docs, WASM check, cargo-deny, fixture integrity).
- `xtask` commands for fixture verification and workspace dependency-rule enforcement.
- Core primitives, sparse workbook/package/document models (`teburu-core`), formula front end (`teburu-formula`), deterministic property graph and traversals (`teburu-graph`), `serde_json`/`base64` wire codecs (`teburu-wire`), and validated wild-corpus testkit loader (`teburu-testkit`).
- Lossless OPC package detection/read/emit with F0 byte-identical pass-through and raw-copy untouched parts (`teburu-ooxml`), semantic import (sheets/cells/shared strings/formulas/tables/names/external links), and lossless raw-span XML patching/edited-workbook emission with calc metadata handling.
- Lossless `WorkbookBundle` export/import (`teburu-wire`): canonical single-file JSON, streaming NDJSON + blobs, deterministic ZIP container, graph-only read-only projection, content-addressed blobs, schema/migration framework, and normative `docs/schema/bundle-v1.md`.
- Formula binder, resolved IR, dependency extraction, and shared-formula translation (`teburu-calc`), plus evaluator core (values/coercions/operators, lazy arguments, function ABI/registry/authoring kit, pilot logical/math/text/date/lookup/lambda functions, workbook evaluation with overlays and cycle detection).
- Read-only VBA project parser (`teburu-vba`): hardened CFB container access, MS-OVBA compression/decompression, `dir`/`PROJECT`/`PROJECTwm` metadata and protection state, module/procedure metadata, span-carrying lexer, and synthetic `vbaProject.bin`/`.xlsm` fixture builders.
- Own OOXML structural validators, semantic summary/diff tooling, token-level XML diff whitelisting, deterministic synthetic/adversarial fixture builders, wild-corpus parse-only matrix tests, and a machine-readable unexecuted Excel acceptance pack (`teburu-ooxml`, `teburu-testkit`).
- Calculation-engine expansion (`teburu-calc`): dynamic arrays/spills (`#SPILL!`, spill ownership, `A1#`), dynamic `INDIRECT`/`OFFSET` dependency updates, deterministic dependency graph/SCC scheduler, incremental workbook session with revision/epoch tracking, iterative circular calculation, bounded evaluation traces, and additional pilot functions (`FILTER`, `SORT`, `SORTBY`, `UNIQUE`, `SEQUENCE`, `RANDARRAY`, `XMATCH`, `INDIRECT`, `OFFSET`, `ADDRESS`, `AREAS`, `SHEET`, `SHEETS`, `FORMULATEXT`, `TIME`, `WEEKDAY`, `WEEKNUM`).
- Facade, runtime wire schemas, and CLI integration: `teburu` high-level workbook/bundle/runtime/VBA APIs with lossless synthetic + wild-corpus F0/F1 conformance tests; versioned `teburu-wire::runtime` JSON schemas/codecs for binding manifests, input/capability protocols, session exports/snapshots/summaries, validation reports/error explanations with fail-closed validation/migrations; native `teburu` CLI with `validate`/`run`/`explain`/`info`/`emit` and JSON/NDJSON/ZIP `bundle export|import`, built-in deterministic request workflows and input/capability response automation; docs `runtime-v1` and CLI guide.
- Remaining function waves (`teburu-calc`): financial (55/55 TVM/cash-flow/depreciation/bond/T-bill/day-count/effective-rate functions), engineering (54/54 base/bitwise/complex/Bessel/error/`CONVERT`), database `D*` (12/12), capability-gated cube/web/external functions (`CUBE*`, `WEBSERVICE`, `STOCKHISTORY`, `IMAGE`, `RTD`, `FILTERXML`, `ENCODEURL`, etc.), and in-house bounded regex (`REGEXTEST`/`REGEXEXTRACT`/`REGEXREPLACE`, ADR-0023) plus byte/width text functions; inventory at 526 entries / 495 registered / 465 supported with capability/parity docs.
- VBA coverage and V3 slice (`teburu-vba`): 118 language / 169 runtime-library / 410 object-model inventory entries with validated dashboards and `vba-inventory` CLI; extended `Format`/`Format*` engine, injected-code-page `*B`/`StrConv`, host controls (`DoEvents`/`Beep`/`Wait`), explicit sandbox/not-started diagnostics; V3 wave A/B object model (formatting, validation, conditional formatting, comments, protection, properties, tables/names, sort/AutoFilter, windows/panes, shapes/charts metadata with deterministic effects and fail-closed unrepresentable edits); comprehensive `docs/vba/` and `docs/VBA.md`.
- Dynamic-array reshaping + statistical/distribution/regression waves (`teburu-calc`): `TOCOL`/`TOROW`/`WRAPROWS`/`WRAPCOLS`/`TAKE`/`DROP`/`CHOOSEROWS`/`CHOOSECOLS`/`EXPAND`/`VSTACK`/`HSTACK`/`TRANSPOSE`, `CELL`/`INFO`/`ISEVEN`/`ISODD`/`ISNONTEXT`; statistical aggregates/conditionals/ranks/percentiles/modes/correlation/covariance/descriptive statistics; distributions/inverses/hypothesis tests/legacy compat/regression/forecast (`LINEST`/`LOGEST`/`TREND`/`GROWTH`); deterministic special-function kernels; 526-entry inventory reconciled to 344 registered/339 supported functions with parity/tolerance notes.
- VBA capabilities/events/forms/object-bridge slice (`teburu-vba`): deterministic journal/replay `VbaSession` suspend/resume (pending input/message/form/VFS/HTTP(S)/capability/host-object requests, snapshot/restore, decline/cancel/timeout), workbook/sheet/application/custom/form events with `EnableEvents`/recursion guards/`WithEvents`/`RaiseEvent`, synthetic UserForm designer parsing and structured form specs/events, confined in-memory VFS (mounts/quotas/case rules/effects) with VBA file statements and FSO/ADODB.Stream, mock HTTP(S) transport with allowlist/SSRF/size/timeout/redirect/rate/consent policies and XMLHTTP/WinHttp objects, bounded environment/clipboard/pickers and opt-in allowlisted object factories, MS-OVBA password verification/protected execution, and an opt-in V2/V3 workbook host object-model bridge (`Application`/`Workbook`/`Worksheet`/`Range`/`Names`/`ListObjects`/`Application.Run`/`WorksheetFunction`/`Evaluate`) with fail-closed unsupported members and docs under `docs/vba/`.
- Function governance and waves: shared number-format engine (`teburu_calc::format`) powering `TEXT`/`DOLLAR`/`FIXED`/`VALUE`/`NUMBERVALUE`; text wave (`CHAR`/`CODE`/`CLEAN`/`REPT`/`T`/`UNICHAR`/`UNICODE`/`TEXTSPLIT`/`TEXTBEFORE`/`TEXTAFTER`/`VALUETOTEXT`/`ARRAYTOTEXT`), math/trig/rounding/combinatorics/base/Roman/`SUBTOTAL`/`AGGREGATE` wave, and date wave (`DATEDIF`/`DAYS`/`DAYS360`/`YEARFRAC`/`ISOWEEKNUM`/`NETWORKDAYS*`/`WORKDAY*`/`DATEVALUE`/`TIMEVALUE`/`HOUR`/`MINUTE`/`SECOND`); checked-in 523-entry Microsoft function inventory, deterministic coverage dashboard, DoD/authoring/reviewer guides, function scaffolds, additive family features, and `xtask functions check` registry↔inventory/dashboard CI gate.
- VBA language front end and interpreter core (`teburu-vba`): span-carrying parser/AST (options, declarations, types/enums, procedures/properties, events, all statement forms, precedence expressions, labels/line numbers, conditional compilation), procedure/event/UDF symbol index with Option Explicit and static sandbox denials, VBA value/type system (checked integers, Currency/Decimal types, arrays with Option Base/ReDim Preserve, UDTs, objects, CVErr), resumable-ready interpreter (frames, ByRef/ByVal/Optional/ParamArray, recursion, classes/properties/Initialize/Terminate, With, loops, GoTo/GoSub, Err/On Error/Resume, fuel/depth/array/string limits), broad runtime library (conversions/info, strings/formatting, math/financial/date-time, misc/Collection/RNG/color, host-backed MsgBox/InputBox), and synthetic host services.
- Application runtime slice (`teburu-runtime`): typed binding manifests, boundary values/date conversions, workbook sessions with overlays/what-if/reset/snapshot, typed input/capability suspend-resume workflows, mock host providers, static validation, reference-consistency lints, error analysis/attribution, and stable diagnostic codes.
- Benchmark/performance and testkit slice: `teburu-bench` std/Criterion workloads across import/graph/emit, calc/binder/lookup/spills/iterative, bundle codecs, runtime loops, VBA, and WASM sizes; `xtask bench` (`--quick/--check/--output`) and `xtask wasm size`; measured baselines/report (`docs/benchmarks/`) with threshold checks; calc/testkit helpers (fixtures, assertions, fake environments, formula macros, OOXML/VBA/host/wild-screening/workload helpers); facade feature packs and trimmed-build verification; native↔WASM parity goldens for new math/ETS/locale kernels; CI bench-smoke/size steps. Also cleaned local build caches (not repo).
- Graph/persistence/runtime contract slice: calc computation overlays in `teburu-graph` (static/dynamic/spill/volatile/capability markers, provenance/dirty/revision properties, incremental==full rebuild), bundle `document.computation`/`persist_computed_values` persistence and restore-without-recomputation, ADR-0026 binary-encoding evaluation (JSON/NDJSON/ZIP remain normative), full binding-manifest target kinds/additive validation (`spill`/workflow/procedure/prompt/form/message/host/file inputs/outputs), runtime incremental recalculation via calc `WorkbookSession`, host provider descriptors, 5 synthetic E2E app scenarios with CLI parity, VBA coverage audit (697 entries, 0 not_started, audit docs), and native Rust embedding doctested guide/examples.
- Function coverage completion and 1.0 audit (`teburu-calc`): all 526 Microsoft function entries accounted (480 supported / 27 conformance-pending with reasons / 16 capability-gated / 3 ADR-excluded / 0 not-started); implemented reciprocal trig, matrix functions, `SUMSQ`, `PERCENTOF`, `GROUPBY`/`PIVOTBY`/`TRIMRANGE`, `FORECAST.ETS*` family, `BAHTTEXT`/`PHONETIC`/`FORMATNUMBER`, capability-gated `DETECTLANGUAGE`/`TRANSLATE`, hidden/filtered-row `SUBTOTAL`/`AGGREGATE` via injected context, `Locale` matrix (`en-US`/`de-DE`/`fr-FR`/`es-ES`/`ja-JP`), complex-text/array/fuel budgets, and ADR-0025 exclusions/capability/conformance policy.
- Transactional mutation + OOXML/formula completeness: `WorkbookDocument::begin_transaction` set/clear/formula/cached/overlay/spill-anchor edits with atomic commit/rollback, edit tracking/no-op detection, signed/IRM/macro-template guardrails, spill ownership rules, shared-member conversion, and deterministic change sets; shared formula translation extracted to `teburu-formula`; canonical formula emission with `_xlfn`/`_xlws` metadata prefixes/escaping/limits; shared strings rich/phonetic reading policy (inline strings for edits, raw sharedStrings preserved); array/data-table/dynamic formula inspection/classification and metadata preservation; opt-in `WriteComputed` eligibility checks; read-only `vbaProject.bin` metadata/size/hash/protection exposure with write refusal; 88 new mutation/conformance/fuzz tests.
- VBA↔runtime/facade/wire integration: `Runtime` VBA attach/macro/event APIs, transactional macro cell edits with recalc/commit/rollback, VBA request/form/message mapping to runtime suspend/resume protocols, workbook host bridge over lossless document edits, versioned fail-closed `teburu.vba.*.v1` wire codecs (protocol/session snapshots/execution reports/inventories), remaining runtime-library gaps closed (`CallByName`, `FileAttr`, `Loc`, `Spc`, `Tab`, `Erl`; inventories 169 entries: 130 supported / 26 capability / 12 sandbox / 1 conformance-pending / 0 not-started), and 61 integration/conformance tests.
- Browser TypeScript/WASM slice (`teburu-wasm` + `@teburu/wasm` package): `Workbook`, `WorkbookRuntime`, `VbaProject`/`VbaSession` handles with typed JS errors/lifecycle/using/free, capabilities/graph/recalc/edit/bundle/emit, runtime inputs/workflows/input+capability requests/validation/explain, VBA inspection/resumable macro execution/forms/VFS/network effects, sync host callbacks, Web Worker protocol/example with transferable buffers, Bun ESM/worker/pack/bundler/TypeScript/Playwright e2e smoke tests (all JS-facing sources in TypeScript, Bun 1.4.5 tooling), feature-pack build/size baseline and budgets (`xtask wasm size --check`), browser benchmark budgets, build script with speed/size profiles and measured sizes, native↔WASM golden parity, CI wasm-package job with Playwright e2e, docs/WASM.md, and ADR-0024; deterministic Unix ZIP attributes for cross-platform canonical emission.
- Architecture decision records (0001–0024), runtime/fidelity guides, threat model, governance/license/support policy, performance budgets, and contributor/security documentation.
- Engineering/release infrastructure: `xtask ci`, `schema check`, `wild verify`, `vba coverage`, `export-roundtrip`, deterministic synthetic fixture regeneration with a SHA-256 manifest (`crates/teburu-wasm/tests/fixtures/manifest.json`), docs.rs metadata and doctested facade README, llvm-cov coverage gate/baseline (`docs/COVERAGE.md`), public-API/semver gate (`docs/API.md`), SHA-pinned CI/nightly/release/npm-release workflows with SBOM/source-offer/checksums/provenance automation (`docs/RELEASE.md`), branch-protection/merge-queue documentation, browser/WASM timing harness (`browser-bench.ts`, `docs/benchmarks/browser-baseline.json`), and `docs/XTASK.md`; local `xtask ci` verification on macOS.
- Foundation-crate policy (ADR-0015): latest `sha2`, `serde`, `serde_json`, `base64`, `zip`, `quick-xml`, and `crc32fast` replace hand-rolled plumbing; MSRV raised to Rust 1.89.
- Security/verification hardening (M12 slice): threat-model audit and resource-limit guide (`docs/THREAT-MODEL.md`, `docs/RESOURCE-LIMITS.md`), nightly Miri + ASan/overflow-check jobs (UBSan unavailable in rustc nightly; exclusions documented), 13 scheduled coverage-guided `cargo-fuzz` targets (`fuzz/`) covering OOXML import/patched emit, formula parse/bind/evaluate, runtime manifest/session/protocol, bundle JSON/ZIP/NDJSON, VBA project/source/runtime/wire, seeded from synthetic + screened wild-corpus fixtures via `scripts/seed_fuzz_corpus.sh`, and optional unexecuted Office.js/COM Excel acceptance harnesses (`scripts/office-js/open_and_check.ts`, `scripts/com/open_and_check.ps1`) wired to the deferred acceptance pack. Fuzzing triage fixed a multibyte UTF-8 slice panic in VBA module `Rem` comment detection (`crates/teburu-vba/src/module.rs`). Synthetic conformance campaign (M12-05) executed and recorded in `docs/CONFORMANCE.md` (2,111 workspace tests, function/VBA inventories 0 `not_started`, function waves/semantic kernels/runtime diagnostics/VBA V1–V3 + sandbox capabilities, and native/WASM kernel parity) with `scripts/conformance_campaign.sh`, `xtask conformance check` CI/nightly gate, reconciled parity register, and owner risk acceptance (`@icepuma`, 2026-12-15). Stress campaign (M12-06) executed and recorded in `docs/STRESS.md`: generated 10,240-cell/320-formula dense workbook and 24-module feature-rich macro workbook plus full curated `demo-set-1` wild corpus (100 files/2,093,248 bytes; 99 packages → 83 imported/16 typed fail-closed, read-only VBA parsing, wild macros never executed) through validator, import, graph, evaluation/runtime, JSON/NDJSON/ZIP bundle round-trips, emit, and re-import; no open P0/P1 findings, with `crates/teburu/tests/stress_campaign.rs`, `scripts/stress_campaign.sh`, and `xtask stress check` CI/nightly gates. **Residual risk:** real Excel/VBA acceptance remains unexecuted and unverified; all cases stay `executed: false`/`excel_validated: false` and parity items remain open in `docs/UNVERIFIED-PARITY.md`.

### Changed

- Release packaging: VBA coverage inventories/dashboards moved into `crates/teburu-vba/data/` and the native embedding guide into `crates/teburu/RUST-EMBEDDING.md` so published `.crate` packages compile without repository-only `include_str!` paths; `build-packs.ts` full pack uses crate default features so `bun run build` and `bun run build:packs` emit the same distributable `pkg`; release workflow now runs ordered crate publish dry-run and docs.rs-style docs build, and `release_artifacts.py` checks the webservice source-offer URL.
- TypeScript/Bun migration: `@teburu/wasm` scripts, tests, entrypoints (`index.ts`, `worker.ts`), bundler smoke, and worker demo are TypeScript sources run/bundled/tested/packed with Bun 1.4.5 (`bun.lock`); generated JS artifacts (`index.js`, `worker.js`, example `main.js`) are rebuilt by `bun run build`. Vite and npm lockfile were removed; the npm CLI remains only for registry `--provenance` publishing because Bun 1.4.5 lacks provenance support.
- CI uses latest pinned action releases and adds a nextest+llvm-cov coverage job.
- Browser Worker transfer handling no longer references `SharedArrayBuffer` when the browser context is not cross-origin isolated (fixes Worker `emitWorkbook`/bundle responses in normal browser contexts) and reports postMessage serialization failures as typed worker errors instead of hanging.

### Fixed

- Packaged-crate builds: `teburu-vba` coverage data and `teburu` embedding docs are now crate-local; `cargo publish --dry-run --workspace` passes all publishable crates. WASM reproducible-build check verifies identical SHA-256 hashes across two builds.
- MSRV 1.89 compatibility: fixed workspace `teburu` dependency inheritance for `default-features = false`, disambiguated a test generic call under Rust 1.89 inference, and forced the CI MSRV job to run with `RUSTUP_TOOLCHAIN=1.89.0` (with an explicit `rustc --version` assertion) instead of the repository toolchain override.
- Wild-corpus stress campaign partitions are now deterministic and size-balanced so the largest package fixture runs alone; this keeps all 12 non-ignored partitions under the Windows nextest timeout while still covering every fixture exactly once (`crates/teburu/tests/stress_campaign.rs`, `docs/STRESS.md`).
- Full recalculation hot path: scheduled formula nodes now evaluate their prebound formula directly without a prebound-map/sheet lookup, and scalar literal operands use a fast path while preserving fuel/depth-limit semantics. 4,000-formula full recalc improved from 6.13 ms to 5.68 ms (~9.7× faster than the original 55.05 ms baseline; projected ~142 ms for 100k).
- Memory and lookup performance: `CellContent::Formula` is boxed so value cells no longer carry inline formula payload (dense 1M-cell model proxy 104 MB, external peak RSS ~109.4 MiB vs 256 MiB target; sparse over `XFD1048576` ~8.64 MiB RSS vs 32 MiB target), with reproducible external RSS script `scripts/memory_profile.sh`. Fresh full benchmark: 50,000-row lookup/criteria now **18.23 ms median / 18.64 ms p95 (meets ≤25 ms target)**; 4,000-formula full recalc 6.13 ms (projected ~153 ms/100k, ~1.5× over target).
- `COUNTIF` now scans dense bounded references directly (≤100k cells) instead of building a populated-cell key vector, and the value-cell evaluation fast path no longer records redundant per-cell trace precedents already covered by range precedents. The direct 50,000-row lookup/criteria benchmark improved from 36.19 ms to 31.37 ms (71.90 ms before reference scanning).
- Criteria aggregation hot paths: `SUMIF` and `SUMIFS` now scan single-area references directly instead of materializing full criteria/sum arrays, preserving fuel accounting and error/shape behavior. The direct 50,000-row lookup/criteria benchmark improved from 54.36 ms to 36.19 ms (71.90 ms before reference scanning; target ≤25 ms remains a tracked deviation).
- Lookup hot paths: XLOOKUP now scans single-area reference lookup arrays and fetches only the matched return cell(s) instead of materializing both full ranges; MATCH scans single-row/column references directly. The full benchmark now measures a direct 50,000-row lookup/criteria workload (54.36 ms, down from 71.90 ms; target ≤25 ms remains a tracked deviation).
- Content-derived identifiers (`WorkbookId`, `SheetId`, `NodeId`, `EdgeId`, etc.) now store shared `Arc<str>` payloads with pointer-equality/ordering short-circuits, eliminating per-cell identifier string allocations and comparisons across calculation, graph, and runtime hot paths. Full 4,000-formula DAG recalc improved from 11.36 ms to 6.87 ms (~8.0× faster than the original 55.05 ms baseline; projected ~172 ms for 100k).
- Lookup/criteria hot-path optimization: value-only reference ranges materialize without per-cell cache/key lookups, owned-array conversion avoids redundant full-array clones in MATCH/XLOOKUP/SUMIF/SUMIFS, ASCII criteria text matching avoids per-cell lowercase allocations, and trace precedent recording skips single-cell entries already covered by a range precedent. `calc.lookup_criteria` improved from 8.62 ms to 0.97 ms (~8.9×; 2,500 rows, projected ~19.5 ms for 50k).
- Calculation hot-path optimization: `bind_workbook` now reuses one `BindOptions` template per workbook bind instead of cloning the registry function-name set per formula, workbook evaluation stores prebound IR as indices into the bound workbook instead of cloning every `BoundFormula`, scalar single-cell references bypass temporary `Value::Reference` allocation, and redundant trace/evaluated-set/spill/dynamic bookkeeping is skipped when disabled/empty. Full 4,000-formula DAG recalc improved from 55.05 ms to 11.36 ms (~4.8×); report updated in `docs/benchmarks/REPORT.md`/`docs/PERFORMANCE.md`.
- Synthetic VBA fixtures normalize CFB directory timestamps to a fixed epoch, making `gen_fixtures` and `xtask fixtures regenerate` byte-deterministic across runs and platforms.
- Lazy OPC part store (`teburu-ooxml::PartStore`) validates archive metadata without decompressing payloads, supports borrowed stored access, on-demand deflate extraction, bounded streaming to writers with CRC/size verification, and deterministic memory accounting; tested on sparse huge-dimension synthetic workbooks.
- Large sparse/dense synthetic and wild-corpus benchmark workloads for import, XML scanning, F0/patched re-emit, and structural memory accounting; regenerated 45-workload baseline and budget comparison.
- Bound-formula IR structural memory accounting (`BoundFormula::memory_estimate_bytes`/`BoundExpr::memory_estimate_bytes`), dense-sheet 2 KiB/formula budget test, and `formula.ir_memory`/`formula.ir_intern` benchmarks (measured ~1,597 B/formula, ~3× key dedupe).
- Audit fixes: VBA `MemoryWorkbook` formatting getters now canonicalize case-insensitive sheet names; bundle round-trips preserve the document baseline revision and reverted-edit dirty state; Web Worker failed load/import/runtime/VBA replacements keep the previous valid state; removed dead `FREQUENCY` bookkeeping and redundant worker init state.
