# Teburu — Detailed Delivery Checklist

> **Status:** Draft v0.5 · 2026-12-14  
> **Architecture and roadmap:** [README.md](./README.md) · **Prior art:** [PRIOR-ART.md](./PRIOR-ART.md) · **Wild corpus:** [WILD-CORPUS.md](./WILD-CORPUS.md) · **First dataset:** `fixtures/wild/demo-set-1/`  
> **Confirmed in v0.5:** name `teburu`; repository `https://github.com/icepuma/teburu-dev`; **AGPL-3.0-or-later** (webservice = example only, source offer via git URL); native Rust in-app runtime (no native FFI) + browser TypeScript/WASM; OOXML only for now; **all VBA runtime layers V1–V3 in 1.0 + everything else fitting the WASM model** (OS-specific calls unsupported; files/network/environment/clipboard/UI/host objects sandboxed or emulated via explicit host capabilities); **every input exposed as a typed input/request fillable via API**; **complete from-scratch implementation — no wrapping/vendoring/copying prior-art engines/runtimes**; **own validators first**, synthetic fixtures for expected values, wild corpus (demo-set-1 fetched: 93 files/9 sources); **lossless graph/workbook export/import only — no DB access or storage adapters**; **performance (“wicked fast”) is release-gating**.
>
> **How to use this file:** Work top to bottom unless a task says it can run in parallel. IDs are stable; never renumber, append new tasks at the end of the relevant section. Tick a box only when its Definition of Done (README §3) and any stated evidence are satisfied, and add a link to the PR/commit or evidence artifact.
>
> `[ ]` open · `[x]` done. Exit-gate items use `G<milestone>-nn` IDs. Milestones: **M0** decisions/spikes · **M1** repo/CI · **M2** core/graph/bundle · **M3** OOXML · **M4** formula front end · **M5** calc engine · **M6** function library · **M7** graph export/import · **M8** mutation/emission · **M9** application runtime & diagnostics · **M10** VBA runtime · **M11** browser TS/WASM & embedding · **M12** hardening/1.0.

---

## M0 — Decisions, scope, and de-risking spikes

### M0.1 Product and scope contracts

- [x] **M0-01** Write the product brief: personas and use cases (app-embedded workbook runtime, browser workbook app, calculation/graph exploration, macro-driven automation, storage/analytics), top journeys, and explicit non-goals (MCU/`no_std` in 1.0, real Excel validation for now, structural edits, `.xlsb/.xls`, ODS/CSV).
- [x] **M0-02** Adopt the fidelity contract (**F0** byte-identical pass-through, **F1** lossless package edit, **F2** calculation fidelity, **F3** structural edits post-1.0) and record its **verification status**: which guarantees are validated now by own structural/token checks, synthetic fixtures, and the wild corpus, and which remain deferred Excel acceptance criteria.
- [x] **M0-03** Publish the format compatibility matrix (OOXML `.xlsx/.xlsm/.xltx/.xltm` strict+transitional confirmed; `.xlsb`, `.xls`, ODS, CSV deferred/out of scope; encrypted/IRM/signed pass-through guardrails) with exact typed errors.
- [x] **M0-04** Define the “all Excel functions” baseline from the official Microsoft worksheet-function reference (source/date/version recorded), deterministic vs capability-gated vs excluded categories, and the custom/UDF registration policy.
- [x] **M0-05** Freeze the 1.0 mutation scope: set/clear cell formulas and values, runtime input overlays, calculation-result overlay, optional cached-result modes; no row/column/sheet structural edits (F3 post-1.0); unsafe edits to shared/array/data-table/spill cells fail closed or convert safely.
- [x] **M0-06** Record the confirmed VBA contract: **all V1–V3 layers are 1.0 scope** (full VBA language/runtime-library inventory, Excel object model/events, broader workbook automation, UserForms via API inputs, documentation-derived coverage inventories + dashboard/CI gate); **everything fitting the WASM execution model is supported**. OS-specific calls stay unsupported (Win32/DLL `Declare`, arbitrary COM/`CreateObject`/ActiveX, shell/process/registry, UI automation); **files/network/environment/clipboard/UI/host objects are sandboxed or emulated via explicit host capabilities** (virtual filesystem, host-mediated HTTP(S) transport, env map, allowlisted object factories, input/capability requests). Protected projects run only when host supplies the password; no auto-run; `vbaProject.bin` read-only; structural workbook operations blocked until F3.
- [x] **M0-07** Freeze the workbook-runtime binding and input/capability contract: manifest fields covering **all inputs** — cell/range/name/table inputs, workflow/procedure arguments, prompt/form fields, message responses, and host capability/file/network/VFS values; typed `InputSpec`/`InputRequest`/`InputResponse` plus `CapabilityRequest` schemas (VFS file operation, HTTP(S) request, environment lookup, clipboard, host object factory), `InputRequired` suspend/resume semantics, message output events, typed host↔Excel value/date/blob conversion, batch semantics, output freshness, reset/what-if, and the diagnostic taxonomy separating static issues, Excel error values, missing-input states, blocked OS calls, and API/limit failures.
- [x] **M0-08** Record the confirmed deployment matrix: native in-process Rust runtime embedded in apps (primary, **Rust API only — no native FFI/C ABI**), browser TypeScript/WASM (primary), optional native/WASI CLI; `no_std`/MCU, native non-Rust FFI bindings, and WIT components are out of 1.0 scope.
- [x] **M0-09** Adopt semantic policy ADRs-in-waiting: precision/rounding, blanks vs empty strings, locale-dependent coercion, Unicode case/length, 1900/1904 dates, dynamic arrays/iterative order, and VBA-specific semantics across the full VBA runtime library/object model (16/32-bit integer types, banker’s rounding in `Round`/conversions, `Option Compare`, `Err`/`CVErr`, date serial handling, form/prompt/event behavior); log every ambiguous point as **unverified Excel/VBA parity**.

### M0.2 Choices, budgets, and governance

- [x] **M0-10** Record project decisions: `teburu` name, repository URL `https://github.com/icepuma/teburu-dev` (from `git remote`), and **AGPL-3.0-or-later** license confirmed; teburu may also run as a webservice, so define the AGPL §13 source-offer policy using the git URL, dependency-license compatibility policy, governance, MSRV, versioning/support policy, release cadence, and “publish later” note (GitHub Actions + evergreen browsers as defaults).
- [x] **M0-11** Define measurable, performance-first budgets (**“wicked fast” is a release gate**): warm input-batch→incremental-recalc→output latency targets (low-ms for typical models), dirty-subgraph work, import/graph-build/emit throughput, 1M-cell peak memory, export/import JSON/NDJSON speed, VBA parse/call/loop throughput, form/resume latency, fuel caps, WASM raw/gzip/brotli sizes per pack, and startup/load time; mark initial numbers “calibrate from spikes”.
- [x] **M0-12** Adopt the validation-corpus policy: **own validators first**; synthetic fixtures with independent expected-value derivation; **wild corpus** of publicly available internet Excel files for robustness/round-trip/fidelity testing with provenance (URL/date), license/terms review, PII screening, malware/bomb checks, hash pinning, redistribution rules; wild files are never a semantic oracle and macros are never auto-executed; our own outputs are never recorded as truth.
- [x] **M0-13** Curate/validate the initial wild corpus: first fetched dataset exists at `fixtures/wild/demo-set-1/` (93 pinned files, 2.07 MB, 9 sources: Formualizer, IronCalc, OpenCalc, Elixcee, WolfXL, umya-spreadsheet, calamine, Apache POI, excelize; categories demo/vba/adversarial/raw; manifest, licenses, fetch script). Review sample/PII/security notes, validate hashes with the fetch script, record exclusions (HyperFormula no OOXML fixtures; formulas EUPL-1.1, xlcalculator license unclear, pycel unavailable), and define expansion/quarantine policy using [WILD-CORPUS.md](./WILD-CORPUS.md).
- [x] **M0-14** Write the threat model and abuse cases: ZIP/OPC bombs, duplicate/path-traversal entries, XML DTD/entity attacks, formula/AST bombs, huge ranges/arrays, recursive lambdas, regex complexity, malicious binding manifests/input responses; wild-corpus malware and parser DoS; VBA sandbox escapes (`Declare`, `CreateObject`, file/network/process, UI automation, event recursion, memory/fuel bombs, form/input abuse), macro auto-run/trust, input-request state abuse, malicious/corrupt exported bundle blobs and import bombs.

### M0.3 Timeboxed feasibility spikes

Spikes are throwaway code with recorded findings and go/no-go recommendations; production code starts in M1/M2 onward.

- [x] **M0-15** **ZIP/OPC raw-copy spike:** on synthetic strict/transitional archives, rebuild preserving untouched entries’ payload bytes, order, compression, timestamps, and comments with the candidate ZIP layer (or custom raw-record copier); validate via our own structural checks; record ZIP64/data-descriptor/duplicate limits.
- [x] **M0-16** **Lossless XML patch spike:** update one scalar cell and insert a new cell/row in synthetic workbooks with unknown attributes, comments, `extLst`, drawings, and non-default namespace prefixes; verify all unrelated XML tokens survive byte-for-byte and structural validators pass.
- [x] **M0-17** **Shared/array/dynamic formula mutation spike:** determine safe behavior and metadata changes for shared-formula members, array/data-table cells, spill anchors/children, `calcChain.xml`, and `calcPr` (`fullCalcOnLoad`, `forceFullCalc`); create a fail-closed support matrix justified by spec/docs.
- [x] **M0-18** **Own-validators + synthetic/wild OOXML spike:** build synthetic `.xlsx/.xlsm/.xltx/.xltm` packages (strict + transitional) from scratch, implement OPC/content-type/relationship/XML schema-order validators and token/byte diffing, and run the validator pipeline against a few curated wild workbooks (parse-only, no macro execution); define the format of the deferred Excel acceptance pack.
- [x] **M0-19** **Calc semantics spike:** prototype coercion/type ordering, precision/rounding, array broadcasting, blank-vs-empty, wildcard criteria, LAMBDA closures, spills, dynamic `INDIRECT` edges, and iterative cycles using documentation-derived synthetic vectors; record ambiguities/unverified parity.
- [x] **M0-20** **Runtime bindings/input/diagnostics spike:** native Rust + TS/WASM prototype that loads a synthetic workbook with a binding manifest, batches typed inputs, recalculates once, reads typed/spill outputs, resets, returns diagnostics for `#REF!`/wrong sheets/broken names/cycles/`#SPILL!`/`#DIV/0!`, and demonstrates `InputRequired` → `provide_inputs` → `resume` for a prompt/form-style input and message output; measure latency.
- [x] **M0-21** **VBA feasibility spike:** generate a synthetic `.xlsm` + `vbaProject.bin` (CFB + MS-OVBA) fixture; parse directory/PROJECT/modules and decompress source; run a mini interpreter (arithmetic, loops, strings, arrays, procedures, fuel) with suspend/resume for an input request and a VFS/network capability request; map one `Range("A1").Value` read/write into the runtime; probe UserForm/designer parsing and VFS path confinement/transport allowlist mocks; verify static/runtime denial of OS-specific `Declare`/arbitrary `CreateObject`/`Shell`; revise the all-layer plan if infeasible.
- [x] **M0-22** **WASM/browser embedding spike:** wasm-bindgen proof in a Web Worker that imports a synthetic workbook, evaluates formulas, executes the runtime input/output/validate/input-request flow, exports/imports the bundle bytes in memory, and measures raw/gzip/brotli size, peak memory, and ergonomics (no DB/IndexedDB).
- [x] **M0-23** **Lossless export/import spike (no DB access):** export a bundle as self-contained single-file JSON and as streaming NDJSON+blob bytes, import both, verify canonical graph/bundle equality and emit the original synthetic/wild workbook F0; measure speed, size overhead, and streaming memory.
- [x] **M0-24** **Architecture decision records:** write and accept ADR-0001 preserve-then-patch, ADR-0002 workspace boundaries/runtime/VBA layering, ADR-0003 graph/bundle shape, ADR-0004 formula/calc/function ABI, ADR-0005 targets/determinism, ADR-0006 own-validators/synthetic+wild corpus policy, ADR-0007 VBA sandbox/all-layer coverage contract, ADR-0008 AGPL-3.0-or-later/dependency-license/webservice source-offer policy, ADR-0009 input API/resumable input requests, ADR-0010 wild-corpus governance, ADR-0011 lossless export/import-only scope (no DB access), ADR-0012 performance-first architecture/budgets, ADR-0013 from-scratch engines + prior-art usage policy, ADR-0014 VBA sandboxed capabilities (VFS/network/environment/clipboard/UI/host factories), ADR-0015 foundation crates + module ownership (basic plumbing crates allowed, no duplicate helpers), ADR-0016 R1C1 front-end scope; revise from spike findings.
- [x] **M0-25** Re-baseline budgets and plan from spike data; update README §7 (no blocking questions expected) and log optional follow-ups with owners. Evidence: `docs/plan/README.md` §7, `docs/PERFORMANCE.md`, `docs/benchmarks/REPORT.md`, `docs/benchmarks/SPIKES.md`.
- [x] **M0-26** **Performance baseline spike:** benchmark import/graph build, lookup/criteria evaluation, incremental input-batch→recalc→output, JSON/NDJSON export/import, and VBA loops on synthetic + selected wild workbooks; profile allocations/hot spots; choose initial data structures, native speed profile, and speed-vs-size WASM profiles; freeze numeric SLOs and regression thresholds.
- [x] **M0-27** **Prior-art benchmark/reference baseline (from-scratch confirmed):** no wrapping, vendoring, or copying of Formualizer/IronCalc/OpenCalc/Elixcee/WolfXL code. Record public benchmark targets from [PRIOR-ART.md](./PRIOR-ART.md) (e.g. 1M-formula load/eval, single-input recalc, xlsx I/O), capture high-level requirements/safety ideas for our own design, assemble/validate the first wild dataset (demo-set-1), and record ADR-0013 (from-scratch policy). Plan M4–M6/M10 for in-house delivery with external benchmark baselines.

### Exit gate — M0

- [x] **G0-01** Scope contracts (fidelity + verification status, formats, function baseline, mutation scope, all-input/capability runtime bindings/diagnostics, all-layer VBA + capability sandbox, targets, AGPL/webservice source-offer, export-only/no-DB, performance-first, from-scratch) are confirmed by the project owner. Evidence: `docs/plan/README.md` §7 confirmed-in-review list, `docs/PRODUCT.md`, `docs/FIDELITY.md`, `docs/GOVERNANCE.md`, ADRs 0001–0026.
- [x] **G0-02** Spikes prove the own-validators lossless-edit path, runtime input/capability-request/diagnostics flow, wild-corpus validation flow (demo-set-1), lossless export/import round-trip, performance budgets, and VBA sandbox/interpreter/VFS-network feasibility are viable, or the plan is revised and re-approved. Evidence: `docs/benchmarks/SPIKES.md` (M0-15..M0-27 all GO/evidence), `docs/benchmarks/REPORT.md`, `docs/WILD-CORPUS-HOWTO.md`, synthetic/wild conformance suites.
- [x] **G0-03** ADRs 0001–0015 are accepted (including from-scratch engines, foundation-crate policy, and capability sandbox); quantified performance/size/resource budgets and external benchmark baselines exist; no blocking README §7 questions remain. Evidence: `docs/adr/README.md` (0001–0026 accepted), `docs/PERFORMANCE.md`, `docs/plan/PRIOR-ART.md`, `docs/plan/README.md` §7.
- [x] **G0-04** Own-validators, synthetic-fixture, wild-corpus provenance (demo-set-1 reviewed), and deferred Excel acceptance policies are recorded; no task depends on real Excel access or external-engine semantic validation. Evidence: `docs/adr/0006`, `docs/adr/0010`, `fixtures/wild/demo-set-1/manifest.json` + README, `docs/EXCEL-ACCEPTANCE.md`, `docs/WILD-CORPUS-HOWTO.md`.

---

## M1 — Repository bootstrap and engineering baseline

### M1.1 Workspace and source hygiene

- [x] **M1-01** Initialize the Cargo workspace: Rust 2024 edition, resolver 3, declared MSRV, `[workspace.package]`, `[workspace.dependencies]`, `[workspace.lints]`, and release/bench profiles tuned for native and WASM (`lto`, `codegen-units`, `panic`, `strip` where appropriate).
- [x] **M1-02** Add `rust-toolchain.toml` pinning stable + rustfmt + clippy + wasm targets, with a documented update cadence; keep MSRV testable separately.
- [x] **M1-03** Create the planned crate skeleton (or add crates exactly when their milestone starts) including `teburu-runtime`, `teburu-vba`, `teburu-wasm`, `teburu-testkit`, and `xtask`; add a dependency-direction check enforcing README §2.2 boundaries.
- [x] **M1-04** Configure workspace lints: `forbid(unsafe_code)` in logic crates, missing-docs/debug/idiomatic/rustdoc lints, and clippy baseline; any exception required by a wasm/proc macro is crate-scoped and documented.
- [x] **M1-05** Add `rustfmt.toml` using stable options only, `.editorconfig`, `.gitignore`, and `.gitattributes` (LF policy, binary/fixture handling).
- [x] **M1-06** Add AGPL-3.0-or-later license compliance files: full `LICENSE` text, SPDX identifier in Cargo/npm metadata and source headers as chosen, copyright/notice policy, source-availability/network-use guidance with webservice §13 source-offer via `https://github.com/icepuma/teburu-dev`, complete Cargo package metadata (repository URL), and a root `README.md` linking to this plan; confirm package name availability for `teburu*` crates.
- [x] **M1-07** Add `CONTRIBUTING.md` (including DCO/sign-off or CLA decision and license-header policy), `CODE_OF_CONDUCT.md`, `SECURITY.md` (including vulnerability reporting for macro sandbox escapes), `SUPPORT.md`, `CHANGELOG.md`, issue/PR templates, `CODEOWNERS`, and conventions for commits/PRs/ADR references.
- [x] **M1-08** Add dependency update automation (Dependabot or Renovate) covering Cargo, GitHub Actions, and npm with grouped, scheduled, reviewable updates.

### M1.2 Quality, CI, and release plumbing

- [x] **M1-09** Add `deny.toml` with an **AGPL-compatible** license allowlist (own project `AGPL-3.0-or-later`; dependency licenses reviewed for AGPL compatibility), advisory DB, duplicate/wildcard bans, and crates.io-only sources; make `cargo deny check` required and evaluate/record whether `cargo-vet` is adopted.
- [x] **M1-10** Add `cargo-nextest` configuration and test-layout conventions: unit tests in-module, integration tests under `tests/`, doctests, compile-fail tests where warranted, fixtures loaded via `teburu-testkit`.
- [x] **M1-11** Add coverage via `cargo-llvm-cov`: publish report artifact, track critical-crate thresholds/ratcheting, and cover feature combinations with `cargo hack`; expose coverage regressions on PRs. Evidence: `scripts/coverage_gate.py`, `docs/coverage/baseline.json`, `docs/COVERAGE.md`, CI `coverage`/`feature-matrix` jobs.
- [x] **M1-12** Add rustdoc gates: `RUSTDOCFLAGS="-D warnings"`, docs.rs metadata (`all-features`, `docsrs` cfg), feature-gated item docs, and doctested README examples. Evidence: `[package.metadata.docs.rs]` in crate manifests, `cfg_attr(docsrs, doc(cfg(...)))` in `teburu-wasm`/`teburu-vba`, `crates/teburu/README.md` included as doctested crate docs, CI `docs` job + doctests.
- [x] **M1-13** Build the main CI workflow: fmt, clippy on all targets/features with `-D warnings`, native OS matrix (Linux/macOS/Windows), MSRV job, feature-combination checks, `wasm32-unknown-unknown` target checks, tests, docs, `cargo-deny`, and coverage. Pin actions by commit SHA, least-privilege permissions, concurrency cancellation, timeouts, `--locked`. Evidence: `.github/workflows/ci.yml` (jobs fmt, nextest matrix, bench-smoke, msrv, clippy, docs, wasm, wasm-package, deny, coverage, feature-matrix, api-semver, fixtures; all actions SHA-pinned, job timeouts).
- [x] **M1-14** Add public-API/semver gate: `cargo-semver-checks` against the release baseline and `cargo-public-api` diff artifact for reviewers once the first release exists. Evidence: `scripts/semver_gate.sh`, `docs/API.md`, CI `api-semver` job (public API snapshot artifact; semver-checks against latest `v*` tag once present, explicit pre-1.0 skip).
- [x] **M1-15** Add scheduled/nightly workflow skeletons: fuzz smoke, Miri, benchmark/performance-regression runs, synthetic conformance validation, wild-corpus own-validator runs (no external engine/Excel requirement), and dependency/security audits. Evidence: `.github/workflows/nightly.yml`.
- [x] **M1-16** Design and implement the release workflow (e.g. release-plz/cargo-release): ordered crate publishing with trusted publishing/OIDC where available, npm provenance, SBOM, AGPL license/notice/source-compliance artifacts, webservice source-offer template using the git URL, checksums/attestations, dry-run mode, tag/version consistency, and documented yank/rollback procedure. Evidence: `.github/workflows/release.yml`, `.github/workflows/npm-release.yml`, `scripts/release_artifacts.py`, `docs/RELEASE.md` (pre-1.0 publish disabled, dry-run default, opt-in publish jobs).
- [x] **M1-17** Add `xtask` commands: `ci`, `fixtures verify`, `wild verify`, `functions check`, `vba coverage`, `schema check`, `export-roundtrip`, `bench`, `wasm size`, `deps check`, and synthetic workbook/VBA fixture regeneration with hash checks; document usage. Evidence: `xtask/src/{main,checks,fixtures,wasm,bench,functions}.rs`, `crates/teburu-wasm/tests/fixtures/manifest.json`, deterministic CFB timestamps in `teburu-vba::fixture`, `docs/XTASK.md`.
- [x] **M1-18** Enable branch protection/required checks and merge queue (or document the equivalent) covering CI, deny, docs, license checks, semver, and benchmark gates. Evidence: `docs/BRANCH-PROTECTION.md` (required check list + `gh` ruleset/merge-queue commands).
- [x] **M1-19** Create fixture/corpus infrastructure around `fixtures/wild/demo-set-1/` (93 files, manifest.json, LICENSES/, fetch_demo_set_1.py, README): schema/validator for wild-corpus manifests (URL/commit, date, license/terms status, SHA-256, size, features, category, inspection notes, redistribution/FetchPolicy), checksum verification in `xtask`, compact committed seeds vs generated-at-test-time fixtures vs external-fetch policy, malware/PII screening checklist, quarantine list for `adversarial/` files.
- [x] **M1-20** Create the `teburu-testkit` skeleton: synthetic OOXML/VBA project builders, wild-corpus manifest loader/screener, fixture metadata loader, golden-value assertion helpers, fake environment/host services/input providers, benchmark workload helpers; no production dependencies from testkit into shipped crates.
- [x] **M1-21** Initialize `docs/adr/` with template and index; move M0 ADRs there; link architecture, schema, coverage, AGPL/webservice compliance, and unverified-parity register docs from the root README.
- [x] **M1-22** Verify a clean clone reproduces CI on Linux, macOS, and Windows via documented commands; record bootstrap/toolchain notes in CONTRIBUTING. Evidence: `CONTRIBUTING.md` clean-clone/toolchain section, `xtask ci`, CI OS matrix; local macOS `xtask ci` verification recorded in CHANGELOG.
- [x] **M1-23** Set up benchmark/performance-regression infrastructure: Criterion benches, `iai-callgrind` (where available), allocation/memory tracking, WASM/browser timing harness, baseline storage, and CI/local diff thresholds tied to M0 SLOs. Evidence: `crates/teburu-bench` (including `benches/criterion_benches.rs`), `xtask bench`, `docs/benchmarks/{baseline.json,REPORT.md}`, `packages/teburu-wasm/scripts/browser-bench.ts` + `docs/benchmarks/browser-baseline.json`, CI `bench-smoke` Criterion/xtask checks, nightly `browser-bench`; `iai-callgrind` evaluated/documented as optional Linux-only follow-up and memory tracking uses structural/JS-heap proxies because workspace forbids `unsafe`.

### Exit gate — M1

- [ ] **G1-01** Required CI is green on the skeleton with fmt/clippy/tests/docs/deny/coverage/MSRV/feature/wasm/benchmark-smoke checks wired.
- [ ] **G1-02** Release dry-run succeeds without publishing; AGPL metadata/notices and webservice source-offer template are present; action pins, permissions, and provenance/attestation path are reviewed.
- [ ] **G1-03** ADR, synthetic + wild-corpus governance, AGPL compliance guide, unverified-parity register, benchmark baseline, and plan-update processes are documented and exercised once.

---

## M2 — Core model, property graph, and canonical bundle format

### M2.1 Core domain primitives

- [x] **M2-01** Implement ID newtypes (`WorkbookId`, `SheetId`, `NodeId`, `EdgeId`, `Revision`) with domain-separated deterministic derivation (SHA-256 based), canonical string format/prefixes, parsing, ordering, and property tests.
- [x] **M2-02** Implement cell/range address types: A1 column/row bounds (1,048,576 × 16,384), `$` absolute flags, ranges, whole columns/rows, sheet-qualified and 3D references, correct sheet-name quoting/escaping; parse/format/property tests.
- [x] **M2-03** Implement the Excel scalar/error value model: `Empty`, finite `Number(f64)`, `Text`, `Bool`, and exhaustive `ExcelError` variants (including modern dynamic-array errors); workbook values forbid `NaN`/`Infinity`; canonical string/encoding rules; tests.
- [x] **M2-04** Implement date serial conversions for 1900 (including the fake leap day serial 60) and 1904 systems, time fractions, bounds, and negative-serial edge cases; property tests and docs.
- [x] **M2-05** Implement sparse sheet storage (row/cell maps or arena) with deterministic iteration, bounds, memory accounting, and tests on huge sparse dimensions.
- [x] **M2-06** Implement the semantic workbook model: metadata/calc settings/date system, sheet kinds/visibility, cells and contents, formula raw+parsed state, defined names/scopes, tables/columns/totals, external-link refs; validation invariants and builders.
- [x] **M2-07** Implement the package model: ordered OPC parts, raw payload refs, ZIP entry metadata, original archive (F0), read-only raw `vbaProject.bin` handle, content-type/relationship view, and dirty state without coupling to the OOXML parser.
- [x] **M2-08** Implement `WorkbookDocument` lifecycle: import → edit → calculation overlay → emission-ready state; revisions, limits, diagnostics, capability/fidelity report; no I/O or global mutable state; unit tests.
- [x] **M2-09** Implement shared `Limits`, `Diagnostic` (stable code, severity, part/sheet/cell/formula-span context, related locations), and typed error conventions; wire DTOs kept separate; snapshot tests for codes.

### M2.2 Property graph

- [x] **M2-10** Write the normative graph schema (`docs/schema/graph-v1.md`): node kinds, edge kinds, direction/multiplicity, required/optional properties, reference-occurrence metadata, versioning rules.
- [x] **M2-11** Define deterministic interning and ID rules for `Range`, edge ordinals, and all node kinds; prove stability across repeated imports and across edits/revisions; document re-import vs supplied-ID behavior.
- [x] **M2-12** Build the graph projection from a `WorkbookDocument`: workbook/sheet/cell/table/name/external/range nodes, `contains`/`references`/`defines`/table edges, static formula references (cell, range, 3D, structured, names, external), and unresolved `dynamic` markers.
- [x] **M2-13** Implement graph indexes/views: lookup by ID/kind/sheet/address, outgoing/incoming adjacency, range-key index; zero-copy views where practical; memory and lookup tests.
- [x] **M2-14** Implement traversal APIs: direct/transitive precedents and dependents, reachability/impact set, SCC/cycle detection, deterministic topological order, neighborhood/subgraph extraction; document complexity and add tests.
- [x] **M2-15** Add graph invariants validator and golden graph snapshot tests on synthetic workbooks (static refs, shared ranges, names, tables, external refs, dynamic markers).

### M2.3 Bundle schema, wire codecs, and store contract

- [x] **M2-16** Write the normative bundle/export-import spec (`docs/schema/bundle-v1.md`): manifest, `package_entries`, `nodes`, `edges`, `blobs`, revision rules, authored vs computed provenance, unknown fields, canonical ordering, lossless round-trip invariants, and optional consumer-side query notes (no storage/DB schema).
- [x] **M2-17** Define wire DTOs in `teburu-wire`, separate from domain types, with explicit conversions; schema version constant, forward/unknown-field policy, and rejection of unsupported newer revisions.
- [x] **M2-18** Implement canonical JSON/NDJSON encoding and decoding: deterministic key order, canonical number/string/error/empty encodings, no `NaN`/`Infinity`, UTF-8, line format, self-contained single-file JSON (embedded blobs), and streaming NDJSON tables + blob files/container export-import.
- [x] **M2-19** Implement blob handling: SHA-256 content addressing, dedupe, streaming reads/writes, size limits, and precise missing/corrupt blob errors.
- [x] **M2-20** Implement the schema migration framework: ordered migrations, newer-version refusal, downgrade policy, and golden v1 fixtures with migration tests.
- [x] **M2-21** Define the pure export/import API contract (`encode_bundle`/`decode_bundle`, bytes or caller-provided reader/writer, format selection, atomic decode, revision metadata) — **no `BundleStore`, DB, or storage adapter traits**. Implement an in-memory reference helper for tests only.
- [x] **M2-22** Write the reusable lossless export/import conformance suite in `teburu-testkit`: export→import→export canonical equality, graph/blob/property equality, deterministic ordering, corrupted/truncated input rejection, large blobs. No adapter conformance.
- [x] **M2-23** Expose public bundle export/import APIs on the facade with rustdoc examples and an NDJSON/JSON schema example checked into docs; include graph-only projection export with read-only warning.
- [x] **M2-24** Add property/fuzz tests for canonical codecs: arbitrary bytes never panic, decode→encode is canonical, encode→decode preserves values, blob hashes validate; add size/throughput microbenchmarks (speed is a requirement).
- [x] **M2-25** Add source-of-truth tests: synthetic and wild-corpus workbook import → export bundle → import bundle → emit F0 bytes unchanged; graph-only import is flagged read-only; missing required blobs fail closed on emit.

### Exit gate — M2

- [ ] **G2-01** Graph schema and bundle/export spec v1 are reviewed and normative; golden snapshots are stable and deterministic across platforms.
- [ ] **G2-02** Canonical JSON/NDJSON/container round-trip is byte-deterministic; codec fuzz/property tests pass; the lossless export/import conformance suite passes; no DB/storage code exists.
- [ ] **G2-03** Traversal, dynamic-marker, provenance, graph-only projection, and missing-blob fail-closed behaviors are covered by tests and docs.

---

## M3 — Lossless OOXML package engine

### M3.1 OPC/ZIP and package handling

- [x] **M3-01** Implement input format detection with typed errors: non-ZIP, synthetic OLE/CFB-encrypted wrapper, non-SpreadsheetML OOXML, transitional vs strict namespaces, macro-enabled/template content types, and extension hints.
- [x] **M3-02** Select the ZIP backend from the M0 spike (or implement a raw-record layer) behind an internal interface that supports raw-copying untouched entries and is testable against adversarial archives.
- [x] **M3-03** Implement the hardened OPC reader: central directory parsing, ZIP64, data descriptors, CRC verification, duplicate/case-conflicting names, backslash normalization, entry/total-size/compression-ratio limits, no filesystem extraction; adversarial tests.
- [x] **M3-04** Implement the lazy part store: raw entries + metadata + original archive, on-demand decompression, streaming/borrowed access, memory accounting; test on sparse synthetic archives with huge declared dimensions. Evidence: `crates/teburu-ooxml/src/part_store.rs` (`PartStore`/`PartEntry`: metadata-only validation, `part_bytes` borrowed/owned access, `read_part`, `write_part_streaming`, `memory_estimate_bytes`), `crates/teburu-ooxml/tests/part_store.rs` (borrowed stored/deflated on-demand, deferred CRC errors, sparse `XFD1048576` workbook memory compactness, limits), `docs/ARCHITECTURE.md`/`docs/FIDELITY.md`.
- [x] **M3-05** Implement the OPC graph resolver: `[Content_Types].xml` defaults/overrides, root/workbook/sheet/table relationships, relative/absolute/external targets and target modes, duplicate/missing relationship errors; unit tests.
- [x] **M3-06** Implement workbook capability detection and `CapabilitiesReport`: workbook flavor, VBA/ActiveX, signatures, IRM/protection, external links, pivots, charts/drawings, connections/query tables, threaded comments, web extensions, unknown parts, VBA project protection state.
- [x] **M3-07** Implement F0 emission: when a document has no committed mutations/overlays, return the original archive bytes exactly (never a re-zipped equivalent).
- [x] **M3-08** Implement the package-level writer: preserve entry order, payloads, metadata, comments, and compression where raw copy is possible; define deterministic modified-output policy; verify payload hashes and metadata across re-emits.

### M3.2 Lossless XML foundation and patching primitives

- [x] **M3-09** Accept an ADR for the lossless XML representation (retained token/spans vs lossless tree) preserving declaration, whitespace, comments, PIs, CDATA/entity spellings, attribute order/quotes, namespace prefixes, and untouched byte regions; document memory model.
- [x] **M3-10** Implement the hardened XML reader/writer layer: DTD/external entities disabled, entity-expansion/node-depth/attribute/size limits, UTF-8/UTF-16/BOM handling, errors with part + offset; fuzz malformed XML.
- [x] **M3-11** Implement namespace-aware lookup/insertion helpers for transitional + strict SpreadsheetML with arbitrary prefixes, schema-order child insertion, and opaque `extLst` handling.
- [x] **M3-12** Implement the surgical patch primitive: replace/set/remove/add a cell and add a row in correct order while preserving all unrelated bytes and attributes; no full-sheet reserialization.
- [x] **M3-13** Implement cell XML encoding/decoding: types `n`/`s`/`str`/`inlineStr`/`b`/`e`/`d`, rich/shared strings, formula forms (normal/shared/array/dataTable/dynamic), cached `<v>`, style `s`, metadata `cm`/`vm`, XML escaping, and edge cases.
- [x] **M3-14** Implement shared-strings support: read plain/rich/phonetic runs, resolve indices, define the policy for new strings (prefer inline strings or safe append with `count`/`uniqueCount` updates); existing shared-string XML is never lossily rewritten.
- [x] **M3-15** Implement shared-formula mapping on import (master, `si`, members, `ref`) and expansion via the M4 translator; define safe mutation of a member (convert/normalize or fail closed) with synthetic fixtures.
- [x] **M3-16** Handle array, data-table, and dynamic-array formulas: detect forms, preserve attributes, classify arbitrary edits as read-only vs safely editable, and identify related metadata parts (`metadata.xml`, `cm`/`vm`).
- [x] **M3-17** Implement spec-justified calculation-metadata updates: remove/update `calcChain.xml` safely, set `fullCalcOnLoad`/`forceFullCalc` only when needed, preserve calculation mode and iterative settings; validate structurally and document deferred Excel checks.
- [x] **M3-18** Implement the streaming worksheet parser: dimension, `sheetData` rows/cells, merged cells, columns, table relationships, opaque extensions; reject duplicate/out-of-order definitions per policy and populate sparse model cells.

### M3.3 Semantic import

- [x] **M3-19** Implement workbook-part parsing: sheets/metadata/visibility/relationship IDs, defined names (workbook/sheet scope, hidden, built-ins such as `_xlnm.*`), `calcPr`, `date1904`, external references, function groups; preserve unknown elements.
- [x] **M3-20** Implement table parsing: columns, header/totals rows, calculated-column formulas, structured-reference metadata, relationships, and preservation of unmodeled table XML.
- [x] **M3-21** Implement cached-value decoding for all cell types (number, string, bool, error, ISO date, formula string) including empty cache vs zero; preserve original caches while uncalculated.
- [x] **M3-22** Implement formula text normalization: strip leading `=`, map `_xlfn`/`_xlws`/`_xlpm` prefixes for parsing, preserve raw formula text for round-trip, and normalize array-constant separators only in canonical output.
- [x] **M3-23** Handle all sheet kinds (worksheet, chart sheet, dialog sheet, macro sheet, very-hidden sheets) without misparsing; preserve and report unsupported sheet kinds.
- [x] **M3-24** Implement the opaque-feature registry/report so callers can see which detected features are modeled, preserved-only, or block edits (drawings, charts, pivot tables, slicers, comments/threaded comments, CF/DV, hyperlinks, connections, query tables, custom XML, web extensions, etc.).
- [x] **M3-25** Expose the raw `vbaProject.bin` part read-only to `teburu-vba` with size/hash/protection metadata; guarantee the OOXML layer never rewrites it and emission copies it byte-for-byte.

### M3.4 Synthetic corpus, validation, and deferred acceptance

- [x] **M3-26** Build synthetic fixture generators/builders covering: minimal packages, shared formulas, array/data-table/dynamic-array spills, tables, defined names/scopes, external links, hidden/very-hidden/chart sheets, synthetic macro-enabled/template packages, strict OOXML, rich/shared strings, comments, drawings/charts skeletons, pivots, data validation/CF, connections, unknown `extLst`, odd ZIP metadata, ZIP64.
- [x] **M3-27** Add adversarial synthetic fixtures: ZIP bombs, path-traversal names, duplicate/case-conflicting entries, oversized counts, malformed XML, DTD/XXE/billion-laughs, synthetic encrypted OLE, synthetic signed package, corrupt relationships, unsupported compression; verify typed rejection and bounded resources.
- [x] **M3-28** Build our own validators and the semantic snapshot/diff tool (no external engine required): OPC/content-type/relationship integrity, XML well-formedness, namespace/schema-order checks, normalized workbook summary (sheets/cells/formulas/names/tables/calc settings), untouched-part byte-hash comparison, and token-level XML diff with an intended-change whitelist.
- [x] **M3-29** Add import/export matrix tests: F0 exact bytes; package re-emit payload/metadata equality; all untouched parts raw-identical; own structural validators in CI; curated wild-corpus workbooks run parse-only with snapshot/round-trip/fail-closed results (never auto-run macros, never treated as semantic truth, no external OOXML reader required). Never label results “Excel-validated”.
- [x] **M3-30** Create the **deferred Excel acceptance pack**: synthetic + selected wild fixtures + checklist + optional later Office.js/COM harness scripts for open-without-repair, recalculation, and feature preservation; track as unexecuted until an Excel environment exists.
- [x] **M3-31** Add large sparse/dense synthetic and wild-corpus workbook benchmarks for import, XML scanning, and re-emit with memory accounting; compare against M0 budgets and record baselines. Evidence: `teburu-testkit::sparse_large_xlsx`, new `teburu-bench` workloads (`ooxml.large_dense_import`, `ooxml.large_sparse_import`, `ooxml.large_dense_xml_scan`, `ooxml.large_dense_emit_f0`, `ooxml.large_dense_patch_emit`, `wild.large_demo_import_emit`, `wild.large_demo_xml_scan`), regenerated `docs/benchmarks/baseline.json` (43 workloads), updated `docs/benchmarks/REPORT.md` budget comparison/memory proxies and `docs/PERFORMANCE.md`.

### Exit gate — M3

- [ ] **G3-01** Every synthetic corpus workbook and every wild-corpus workbook imports or fails with a documented typed error; no silent parse fallback loses content; wild macros are never auto-executed.
- [ ] **G3-02** F0 is byte-identical; package re-emit preserves every untouched part/metadata; patched primitives preserve unrelated tokens on strict and transitional fixtures and pass own structural validators.
- [ ] **G3-03** VBA project parts are exposed read-only and never modified; edited fixtures survive structural acceptance and re-import; wild-corpus round-trip results, deferred Excel acceptance pack, and residual risk are recorded.

---

## M4 — Formula front end and binder

### M4.1 Lexer, parser, printer

- [x] **M4-01** Implement the lexer with spans: Unicode text/identifiers, quoted sheet names (`''` escapes), external workbook refs, structured refs, numbers (decimal/exponent limits), strings (`""` escapes), booleans, error literals, operators, and significant whitespace for intersection.
- [x] **M4-02** Implement the parser with Excel precedence and limits: reference operators (`:`, space, `,`), unary +/- vs `^`, `%`, `&`, comparisons, `#` spill, `@` implicit intersection, omitted/missing args, array constants (`{}` with row/column separators), parenthesized unions, function calls, and LAMBDA invocation syntax.
- [x] **M4-03** Define arena-friendly AST types: literals, refs (qualifiers, absolute flags), names, structured refs, calls, unary/binary operators, array constants, missing args, spill/implicit-intersection nodes, error literals, and callable expressions; spans kept separately for diagnostics.
- [x] **M4-04** Implement the canonical Excel formula printer: minimal correct parentheses, escaping, numbers, names, sheet quoting, structured refs, `_xlfn`/`_xlws` prefixes via function metadata, stable output; parse→print→parse property tests.
- [x] **M4-05** Implement shared function-name metadata (prefix stripping/add-back, aliases, future-function markers) consumed by parser, printer, binder, and inventory; unknown prefixed functions stay representable.
- [x] **M4-06** Implement structured-reference parsing/printing: table names, nested/escaped column specifiers, `@`, `[#This Row]`, `[#Headers]`, `[#Totals]`, `[#Data]`, `[#All]`, combined specifiers; fuzz tests.
- [x] **M4-07** Build parser golden tests from the synthetic formula corpus, save AST snapshots, classify syntax errors with spans, and fuzz lexer/parser for no panics or hangs under limits.
- [x] **M4-08** Record an ADR on R1C1 support for parser/translation needs (and VBA object-model formula handling): implement what is needed, document non-goals, and never silently misparse.

### M4.2 Binding, references, dependencies, translation

- [x] **M4-09** Implement symbol/scope resolution: workbook and sheet defined names, hidden/built-in names, tables/columns, LET/LAMBDA locals, `_xlpm` names, shadowing/precedence; table-driven tests.
- [x] **M4-10** Implement reference binding: sheet-qualified/unqualified refs using the formula’s sheet context, whole-row/column semantics and sheet clipping rules, 3D sheet ranges, external refs, defined names evaluating to refs or values.
- [x] **M4-11** Implement structured-reference binding: tables to header/data/total/this-row ranges, calculated columns, totals-row presence, special items; synthetic fixtures.
- [x] **M4-12** Define the resolved/bound IR: explicit function symbols, resolved refs/ranges/names/external targets, scoped locals, missing args, and preserved spans; separate from runtime values and function implementations.
- [x] **M4-13** Implement deterministic dependency extraction from bound formulas: cell/range/3D/name/table/external refs, dynamic markers (`INDIRECT`, `OFFSET`, volatile/capability/host functions), exclusion of scoped locals, dedupe/order rules, and fixture tests.
- [x] **M4-14** Implement shared-formula translation (relative/absolute offset on refs, ranges, names, 3D/external/structured refs) and validate against synthetic fixtures derived from the specification, including edge cases.
- [x] **M4-15** Implement binding contexts: dynamic-array vs legacy formula behavior, implicit intersection `@`, spill `#` references, array formula anchors, and table calculated columns; tests.
- [x] **M4-16** Define unsupported/opaque formula handling: preserve raw text, classify bind failure vs runtime error, expose diagnostics, decide which cases evaluate to `#NAME?`/`#REF!` vs block recalculation; include host/VBA UDF name resolution hooks.
- [x] **M4-17** Add binder snapshot/unit tests for names, scopes, tables, externals, 3D refs, LET/LAMBDA, and ambiguity; fuzz binder with arbitrary symbol tables and formulas under limits.
- [x] **M4-18** Add IR size/memory/interning benchmarks and ensure parsed/bound formulas stay within memory budgets for dense formula sheets. Evidence: `BoundFormula::memory_estimate_bytes`/`BoundExpr::memory_estimate_bytes` recursive structural accounting in `teburu-calc/src/ir.rs`, 2,000-formula dense budget test in `crates/teburu-calc/tests/ir_memory.rs` (≤2,048 B/formula, measured ~1,597 B/formula), `formula.ir_memory` + `formula.ir_intern` workloads in `teburu-bench`, regenerated baseline (45 workloads), and `docs/benchmarks/REPORT.md`/`docs/PERFORMANCE.md` results (3.00× key dedupe at full size).

### Exit gate — M4

- [ ] **G4-01** Every synthetic corpus formula parses and binds or is explicitly classified opaque with a diagnostic.
- [ ] **G4-02** Dependency sets and shared-formula translations match spec-derived fixtures; parse/print and fuzz/property tests pass.
- [ ] **G4-03** Bound IR, prefix metadata, R1C1 decision, and unsupported-formula policies are documented and reviewed before function breadth begins.

---

## M5 — Calculation engine and function ABI

### M5.1 Value semantics kernel

- [x] **M5-01** Implement runtime values/refs: `Empty`, scalar values, errors, bounded arrays, references (area/union/3D as needed), omitted/missing markers, and lambda closures (including host/VBA UDF callables); include memory/size limits.
- [x] **M5-02** Implement coercions to number/text/bool with injected locale, blank-vs-empty rules, and the agreed precision/rounding policy; build a coercion matrix fixture suite from the specification.
- [x] **M5-03** Decide number-format scope via ADR and implement the format-code engine needed by `TEXT`, `DOLLAR`, `FIXED`, `VALUE`/`NUMBERVALUE`, and General-to-text coercion: sections, conditions, decimals, thousands, percentages, scientific, fractions, dates/times, currency/locale tokens; independent golden tables.
- [x] **M5-04** Implement operators: arithmetic, unary, `%`, concatenation, comparisons (Excel type ordering, case-insensitive text, blank/empty rules), overflow/domain error mapping, and array lifting; fixture tests.
- [x] **M5-05** Implement reference operators and semantics: range, union, intersection, spill `#`, implicit intersection `@`, and reference-vs-value coercion; tests including error outcomes.
- [x] **M5-06** Implement the shared criteria engine: comparison operators, wildcards (`*`, `?`, `~`), numbers stored as text, blank/empty/error criteria, array criteria, AND/OR cross-products; fixtures reused across `*IFS`, database functions, and lookups.
- [x] **M5-07** Implement lazy argument evaluation and missing-vs-omitted argument handling; verify short-circuit/error behavior of `IF`, `IFS`, `CHOOSE`, `IFERROR`, `IFNA`, `SWITCH`, etc. against documented semantics.

### M5.2 Dependency graph, scheduler, and engine

- [x] **M5-08** Implement the calc dependency layer: formula nodes, range hyperedges, per-sheet interval indexes, 3D/name/table resolution, reverse dependencies; lookup correctness and memory benchmarks.
- [x] **M5-09** Implement deterministic static scheduling: topological order with stable tie-breaking, SCC/cycle detection, unresolved/opaque/volatile sets; test insertion-order independence.
- [x] **M5-10** Implement edit/invalidation: dirty propagation through dependents, spills, names, and volatile cells; full vs incremental recalculation; revision/epoch tracking; property test that incremental results equal full recalculation.
- [x] **M5-11** Implement the demand-driven memoized evaluator: per-node status, lazy evaluation, localized Excel errors, no panics on overflow/domain issues, and diagnostics separate from cell error values.
- [x] **M5-12** Implement dynamic-reference resolution: `INDIRECT`/`OFFSET` and other reference-producing functions feed resolved edges back into the graph; iterate to a bounded fixed point and re-schedule dependents; tests.
- [x] **M5-13** Implement dynamic arrays and spills: array result materialization, target validation, obstruction `#SPILL!`, spill index, spill-owned children, `A1#`, stabilization passes, cleanup when anchors change; synthetic fixtures.
- [x] **M5-14** Implement circular references and iterative calculation: non-iterative behavior, workbook `iterate`/`iterateCount`/`iterateMaxChange` settings, deterministic iteration order, convergence/oscillation diagnostics; fixture parity against documented behavior.
- [x] **M5-15** Implement volatile/environment semantics with injected clock, RNG, locale, and host services; define recalc behavior for volatile cells and provide deterministic defaults/mocks.
- [x] **M5-16** Implement resource controls: evaluation fuel/steps, max array sizes, lambda call depth/count, dynamic passes, regex/complexity guards; deterministic limit errors/diagnostics and tests for every budget.
- [x] **M5-17** Add optional evaluation traces/diagnostics (precedents used, dynamic resolutions, spill layout, cycle members) with low release overhead; test via testkit and use by runtime error attribution.
- [x] **M5-18** Implement and document the calc public API: engine builder, registry/environment/limits injection, single-formula evaluation, workbook recalculation, value queries, incremental edits; doctested examples.

### M5.3 Function ABI, registry, and authoring kit

- [x] **M5-19** Accept the function ABI ADR and implement metadata + invocation: canonical name, aliases, arity/omitted args, category, volatility, argument modes (value/ref/lazy/array), array strategy, capability requirements, version/prefix; choose object-safe vs static dispatch from benchmarks.
- [x] **M5-20** Implement the function registry: duplicate detection, aliases/prefix mapping, category/feature-pack filtering, host/custom/VBA-UDF registration, unknown-function → `#NAME?` + diagnostic; static registration.
- [x] **M5-21** Build the function authoring kit: helper macros/functions for arity, coercion, array lifting, criteria, reference handling, lambda invocation, and registration; add unit tests for helpers and a documented template.
- [x] **M5-22** Implement capability traits and mocks for host services: external workbook links, HTTP/WEBSERVICE, RTD, STOCKHISTORY, cube/OLAP, linked data, images; define Excel-compatible unavailable results and diagnostics.
- [x] **M5-23** Wire compile-time function-family Cargo features (additive) and verify the facade’s full registry plus trimmed builds; add a registry-vs-inventory consistency test.
- [x] **M5-24** Build the calc testkit: synthetic formula fixtures, value/array/error assertions with accuracy tolerances, fake clock/RNG/locale/host services, and a concise formula-test macro.
- [x] **M5-25** Establish calc benchmarks: dependency build, large DAG eval, lookup-heavy sheets, array/lambda workloads, spills, iterative calc; record baselines and budgets.

### M5.4 Pilot vertical slice and conformance

- [x] **M5-26** Implement and conformance-test the pilot set end to end: operators + logical/info (`IF`, `IFS`, `SWITCH`, `AND`, `OR`, `NOT`, `XOR`, `IFERROR`, `IFNA`, `IS*`, `TYPE`, `ERROR.TYPE`, `NA`), math (`SUM`, `SUMIF`, `SUMIFS`, `PRODUCT`, `ABS`, `ROUND*`, `INT`, `MOD`, `MIN`, `MAX`, `SUMPRODUCT`), reference/lookup (`INDEX`, `MATCH`, `VLOOKUP`, `HLOOKUP`, `XLOOKUP`, `XMATCH`, `LOOKUP`, `CHOOSE`, `OFFSET`, `INDIRECT`, `ROW(S)`, `COLUMN(S)`, `ADDRESS`, `AREAS`, `SHEET(S)`, `FORMULATEXT`), text (`LEN`, `LEFT`, `RIGHT`, `MID`, `FIND`, `SEARCH`, `SUBSTITUTE`, `REPLACE`, `TRIM`, `LOWER`, `UPPER`, `PROPER`, `CONCAT`, `TEXTJOIN`, `TEXT`, `VALUE`), date (`DATE`, `YEAR`, `MONTH`, `DAY`, `TIME`, `EDATE`, `EOMONTH`, `WEEKDAY`, `WEEKNUM`, `TODAY`, `NOW`), arrays/lambdas (`FILTER`, `SORT`, `SORTBY`, `UNIQUE`, `SEQUENCE`, `LET`, `LAMBDA`, `MAP`, `REDUCE`, `SCAN`, `BYROW`, `BYCOL`, `MAKEARRAY`, `ISOMITTED`).
- [x] **M5-27** Author spec/documentation-derived conformance fixtures for coercion, operators, precision/rounding, criteria, dates, and error propagation; fix divergences and log ambiguous behavior in the unverified-parity register.
- [x] **M5-28** Add golden tests for dynamic arrays, spills, dynamic references, closures, and iterative calc using synthetic workbook fixtures (not just single formulas).
- [x] **M5-29** Add fault-injection and fuzz tests for the evaluator: malformed IR, cycles, huge ranges, limit exhaustion, missing capabilities, random formula programs with fuel limits; verify no panics/hangs.
- [x] **M5-30** Write ADRs for coercion/precision, locale, number-format scope, iterative-calculation order, and dynamic-array/spill semantics, each linking fixtures and noting unverified parity.

### Exit gate — M5

- [ ] **G5-01** Engine passes dependency, incremental/full equality, dynamic-reference, spill, lambda, cycle, volatile, and limit test suites.
- [ ] **G5-02** Pilot functions and semantic kernels pass spec-derived conformance fixtures; ambiguities are recorded in the unverified-parity register.
- [ ] **G5-03** Function ABI/registry and authoring kit are documented and stable enough to parallelize M6 waves.

---

## M6 — Function library and conformance at scale

### M6.1 Inventory and coverage governance

- [x] **M6-01** Snapshot the official Excel worksheet-function catalog at the chosen baseline into checked-in inventory data (source/date/version recorded): canonical names, categories, signatures/arity, `_xlfn`/`_xlws` prefixes, aliases, volatility, and known capability needs; review log included.
- [x] **M6-02** Build the coverage dashboard generator (JSON + Markdown docs) with states `not_started`, `pilot`, `implemented`, `conformance_pending`, `supported`, `capability_gated`, `excluded_by_adr`; publish counts and links per function.
- [x] **M6-03** Write the per-function Definition of Done and PR template: metadata, implementation, rustdoc, happy/edge/error/coercion/array/omitted-argument/locale tests, spec-derived fixtures, accuracy tolerance, performance check for hot functions, unverified-parity notes.
- [x] **M6-04** Add the coverage CI gate: registry ↔ inventory consistency, no silent stubs, new functions flagged, 100% accounted for at 1.0 except approved exclusions/capability-gated entries.
- [x] **M6-05** Create a function scaffold/generator and authoring guide (one module per family), plus a reviewer guide for documented semantics and fixture requirements.

### M6.2 Function family delivery waves

Each wave requires the full per-function DoD; split wave items into per-function sub-issues for parallel work.

- [x] **M6-06** **Wave 1 — Logical, information, reference, dynamic arrays, lambdas:** finish all logical/info/error-inspection functions, `CELL`/`INFO` environment handling, reference functions, modern array shaping (`TOCOL`, `TOROW`, `WRAPROWS`, `WRAPCOLS`, `TAKE`, `DROP`, `CHOOSEROWS`, `CHOOSECOLS`, `EXPAND`, `VSTACK`, `HSTACK`, `TRANSPOSE`, `RANDARRAY`), and the complete `LET`/`LAMBDA`/`MAP`/`REDUCE`/`SCAN`/`BYROW`/`BYCOL`/`MAKEARRAY`/`ISOMITTED` family.
- [x] **M6-07** **Wave 2 — Text and number formatting:** all legacy/modern text functions including `TEXTSPLIT`, `TEXTBEFORE`, `TEXTAFTER`, `VALUETOTEXT`, `ARRAYTOTEXT`, regex functions in the baseline (with an engine-fit ADR covering supported regex semantics/limits), complete number-format coverage for `TEXT`/`DOLLAR`/`FIXED`/`VALUE`/`NUMBERVALUE`, Unicode/locale edge fixtures.
- [x] **M6-08** **Wave 3 — Math and trigonometry:** complete family including `SUBTOTAL`/`AGGREGATE` hidden-row behavior, `MROUND`, `CEILING.*`/`FLOOR.*`/`ISO.CEILING`, combinatorics (`COMBIN`, `PERMUT`, `COMBINA`, `PERMUTATIONA`), `BASE`/`DECIMAL`/`ROMAN`/`ARABIC`, `GCD`/`LCM`, `FACT`/`FACTDOUBLE`, `MULTINOMIAL`, `SERIESSUM`, `SUMX2*`/`SUMXMY2` families; edge/error fixtures.
- [x] **M6-09** **Wave 4 — Date and time:** complete family including `DATEDIF`, `DAYS`, `DAYS360`, `YEARFRAC`, `WEEKDAY`/`WEEKNUM`/`ISOWEEKNUM`, `NETWORKDAYS*`/`WORKDAY*`/`WORKDAY.INTL`, `DATEVALUE`/`TIMEVALUE`, holiday arrays, date-system and serial-boundary fixtures.
- [x] **M6-10** **Wave 5 — Statistical aggregates and conditional functions:** full aggregate/conditional families (`AVERAGEA`, `COUNTA`, `COUNTBLANK`, `COUNTIF(S)`, `SUMIF(S)`, `MAXIFS`/`MINIFS`, etc.), compatibility aliases, array/blank/error criteria coverage.
- [x] **M6-11** **Wave 6 — Statistical distributions, tests, and regression:** all distribution/inverse functions (modern and legacy compatibility), `CONFIDENCE.*`, `RANK.*`, percentiles/quartiles, `FREQUENCY`, correlation/covariance, `LINEST`/`LOGEST`/`TREND`/`GROWTH`/`FORECAST.*`/`SLOPE`/`INTERCEPT`/`RSQ`/`STEYX`, hypothesis tests; special-functions module (gamma, incomplete beta/gamma, erf, normal quantile, etc.) with an offline high-precision accuracy harness and documented tolerances.
- [x] **M6-12** **Wave 7 — Financial:** all TVM, cash-flow (`NPV`, `XNPV`, `IRR`, `XIRR`, `MIRR`), depreciation, bond/coupon/T-bill/securities, day-count-basis, effective-rate, and accumulation functions; robust deterministic solvers with convergence/failure diagnostics and spec-derived fixtures.
- [x] **M6-13** **Wave 8 — Engineering:** base conversions, bitwise functions, complex/`IM*` functions, Bessel/`ERF`/`ERFC`, `DELTA`/`GESTEP`, full `CONVERT` unit/prefix tables including temperature and binary prefixes; generated docs/tests.
- [x] **M6-14** **Wave 9 — Database, cube, web, and capability functions:** all `D*` functions via the shared criteria engine; cube/OLAP functions via capability service mocks; `WEBSERVICE`/`FILTERXML`/`ENCODEURL` with injected transport or capability gating; `STOCKHISTORY`, `IMAGE`, `RTD`, linked-data/other external functions returning Excel-compatible results when capability is absent.
- [x] **M6-15** **Wave 10 — Baseline refresh:** reconcile any functions added since the initial snapshot, refresh inventory/dashboard, and document the ongoing refresh cadence and triage policy.

### M6.3 Cross-cutting function quality

- [x] **M6-16** Build and pass the locale/culture matrix: text↔number parsing, dates, separators, criteria, and case conversion across chosen locales via injected locale state; expected values derived from documented locale rules; no host-locale leakage.
- [ ] **M6-17** Verify numerical accuracy/determinism: per-function tolerances, pure deterministic math backend, extreme/overflow/underflow fixtures, and native-vs-WASM equality tests.
- [x] **M6-18** Design and document the host custom-function API (registration, namespacing, metadata, sync callback boundary, errors/limits); implement native tests and note WASM/VBA bridge implications.
- [ ] **M6-19** Profile and optimize hot paths (lookup indexes, criteria compilation, text/array operations, numeric kernels); record before/after benchmarks and avoid unsafe shortcuts.
- [x] **M6-20** Run the 1.0 coverage/semantics audit: every baseline function accounted for, exclusions ADR-approved, docs/spec audit and independent reference spot-checks complete, ambiguities listed in the unverified-Excel-parity register, dashboard linked from README.

### Exit gate — M6

- [ ] **G6-01** 100% of baseline functions are supported, capability-gated with verified behavior, or excluded by approved ADR; CI gate enforces it.
- [ ] **G6-02** Every supported function has spec-derived fixtures and passes edge/error/array/omitted/locale tests; accuracy and determinism suites are green.
- [ ] **G6-03** Coverage dashboard and custom-function/refresh docs are published; unverified-parity items are recorded.

---

## M7 — Graph services and lossless export/import (no DB access)

- [x] **M7-01** Integrate binder/calc dependency data into the exported graph: resolved static edges, dynamic edges after evaluation, spill relationships, volatile/capability markers, external/name/table links; incremental graph updates on edits and recalc; consistency tests.
- [x] **M7-02** Define and implement edit/result persistence semantics in cell/edge properties: authored vs computed provenance, dirty flags, calculation revision, and `persist_computed_values` options; test export/import restore without recomputation.
- [x] **M7-03** Implement the public lossless export/import API: full `WorkbookBundle` export to bytes/JSON/NDJSON/container and import back; graph-only projection export/import (nodes/edges only, read-only for workbook emission); format selection; caller-provided reader/writer; atomic decode; revision preserved. **No DB/storage adapter crates, drivers, or traits.**
- [x] **M7-04** Implement the canonical **self-contained single-file JSON** codec: manifest + nodes + edges + package entries + embedded content-addressed blobs (base64 or equivalent deterministic encoding), canonical key order, checksums, streaming-friendly reader/writer; documented JSON shape/schema.
- [x] **M7-05** Implement the **streaming NDJSON tables + blob files/container** codec: `manifest.json`, `nodes.ndjson`, `edges.ndjson`, `package_entries.ndjson`, `blobs/<sha256>` layout plus single-file archive variant; verify it decodes to the identical logical bundle as single-file JSON.
- [x] **M7-06** Build the lossless round-trip conformance suite: graph node/edge/property/ID/revision equality; export→import→export canonical byte/DTO equality; full bundle restore → emit → F0 bytes unchanged for unmodified workbooks and exact committed edited state for modified ones; graph-only projection round-trips exactly but is flagged read-only.
- [x] **M7-07** Evaluate/implement an optional compact binary encoding (e.g. CBOR/binary container) under ADR-0015 (next free ADR ID): if added, it must decode to the identical logical model and canonicalize deterministically; JSON/NDJSON stays normative v1.
- [x] **M7-08** Verify raw package parts/blobs sufficient for lossless emission are preserved through export/import on synthetic and wild-corpus workbooks (parse-only macros; VBA project bytes untouched); unmodeled features survive bundle round-trip and emission.
- [x] **M7-09** Enforce fail-closed import validation: truncated/malformed JSON/NDJSON/base64, duplicate IDs/entries, blob SHA-256 mismatch, missing required blobs, unknown/newer schema versions, and resource limits return typed errors and leave no partial state; fuzz/property tests.
- [x] **M7-10** Implement schema migration/versioning framework and golden v1 export fixtures; reject newer unsupported versions cleanly; document forward/unknown-field policy.
- [x] **M7-11** Write export/import format docs and examples (single-file JSON, NDJSON+blobs, graph-only projection, host-storage guidance, security limits/size notes); no DB drivers, SQL DDL, or storage integrations.
- [ ] **M7-12** Benchmark export/import performance (single-file JSON, streaming NDJSON/container, large blobs, graph-only vs full) and memory use; optimize hot paths (canonical writer, base64, blob hashing, streaming) against M0 budgets.
- [x] **M7-13** Add end-to-end tests: synthetic and wild-corpus workbooks → import/calc/runtime outputs → export bundle/JSON → import into a fresh session → emit → own structural re-import equivalence; graph queries/impact sets preserved; no DB involved.

### Exit gate — M7

- [ ] **G7-01** Full bundle exports/imports losslessly (canonical equality; emit reproduces F0 or exact committed edited state); single-file JSON and NDJSON/container decode to identical logical bundles; graph-only projection round-trips read-only.
- [ ] **G7-02** Graph reflects static/dynamic/spill dependencies and stays consistent incrementally; malformed/corrupt/newer-schema exports fail closed; fuzz/property tests pass; **no DB/storage adapters or persistence clients exist in the workspace**.
- [ ] **G7-03** Export/import schema/docs/benchmarks are complete and meet performance budgets; host-storage guidance and graph-only limitations are explicit.

---

## M8 — Lossless mutation and emission

### M8.1 Mutation semantics

- [x] **M8-01** Specify and implement the transactional document mutation API: set formula, set value, clear cell, apply computed-result overlay, commit/rollback, revision bump, and typed errors for unsupported targets (spill-owned cells, array/data-table formulas, shared-member conflicts).
- [x] **M8-02** Implement edit tracking against the package baseline: changed cells/parts, deterministic ordering, and no-op detection so untouched cells never cause XML changes; distinguish runtime input overlays from committed edits.
- [x] **M8-03** Enforce edit guardrails: signed/IRM/encrypted workbooks refuse edits by default, macro/template files keep their format/content type/extensions, unsupported structural changes fail before any state mutation.
- [x] **M8-04** Add mutation property/fuzz tests on generated synthetic workbooks: random edit sequences re-import to intended semantics, invalid operations leave state/archive untouched, no panics.

### M8.2 Formula, value, and XML emission

- [x] **M8-05** Integrate the canonical formula printer with emission: `_xlfn`/`_xlws` prefixes for post-2007 functions, Excel-valid syntax, array/structured refs, XML escaping, and length/feature limits; golden XML tests.
- [x] **M8-06** Implement cell value emission: correct `t`/`<v>` for numbers, strings, booleans, errors, and empty cells; formula cached-string rules; inline vs appended shared strings; style/metadata attributes preserved; tests.
- [x] **M8-07** Integrate the worksheet patcher: apply adds/updates/removes in sorted order, preserve unrelated tokens, handle row/cell insertion and dimension updates, and fail closed on unprovable layouts.
- [x] **M8-08** Implement shared-formula member edits safely (convert member or update shared structures) with synthetic fixtures, structural validation, and re-import equivalence tests; refuse unsafe cases.
- [x] **M8-09** Implement dynamic-array/spill mutation rules: anchor edits recalculate owned cells, stale spill children are removed/updated safely or refused, and `cm`/`vm`/metadata handling is validated structurally; without real-Excel validation, default to fail-closed/preserve-recalc for unproven cached spill writes.
- [x] **M8-10** Implement calculation metadata patching: safe `calcChain` removal/update, `fullCalcOnLoad`/`forceFullCalc` policy, preservation of calc mode/iterative settings and unrelated workbook XML.
- [x] **M8-11** Implement cached-result export modes (proposed: preserve original caches + mark for recalculation as default; optional write-computed-caches mode gated by confidence), verify encodings via structural validators/re-import, and document unverified desktop-Excel behavior explicitly.
- [x] **M8-12** Integrate the package writer: raw-copy untouched entries and metadata, regenerate only modified parts, preserve entry order/ZIP64/comments, optimize F0, and ensure no package entry is lost.
- [x] **M8-13** Verify macro/template preservation with synthetic `.xlsm/.xltm/.xltx` packages: content types/parts remain valid, `vbaProject.bin` bytes/hash and CFB structure are untouched, rewrite is impossible; structural validators and deferred Excel checks recorded.
- [x] **M8-14** Verify unmodeled in-sheet features survive patch edits: `extLst`, comments relationships, drawings, CF/DV, hyperlinks, merged cells, tables, auto-filters, sparklines, etc.; token/byte comparisons in tests.
- [x] **M8-15** Implement the fidelity report returned with emission: modified parts, preserved opaque features, preserved/untouched VBA project, warnings, hashes, whether output equals original/canonical bytes, and verification status; document in API.

### M8.3 Verification and acceptance

- [x] **M8-16** Add re-import idempotence tests: emit → import produces the expected semantic graph/formulas/values for every mutation mode across the synthetic fixture corpus; property tests for generated edits.
- [x] **M8-17** Build the structural acceptance suite for edited synthetic and wild-corpus fixtures across categories (plain, shared formulas, dynamic arrays/spills, tables/names, strict OOXML, synthetic/wild macro-enabled/template packages, pivots/charts, comments/extLst, unknown extensions): own validators, untouched-token checks, re-import equivalence; wild macros stay disabled.
- [x] **M8-18** Maintain the **deferred Excel acceptance pack** for emission: edited fixtures + no-repair/recalc/feature-preservation checklist + optional later automation, clearly marked unexecuted and linked from the unverified-parity register.
- [x] **M8-19** Add patch-safety property/fuzz tests under limits: random edits never produce malformed XML/OPC or drop entries; failures are typed and transactional; fuzz re-import and validators, including seeded mutations of wild-corpus packages.
- [ ] **M8-20** Benchmark patch/emit on large synthetic and wild-corpus workbooks; ensure only dirty parts/cells are parsed/rewritten; record memory and latency budgets vs M0.
- [x] **M8-21** Document the fidelity contract, verification status, mutation modes, unsupported edits, and recovery/error guidance in the user guide.

### Exit gate — M8

- [ ] **G8-01** Edited synthetic and wild-corpus files across supported categories pass own structural acceptance, untouched-content preservation, and re-import equivalence; deferred real-Excel checks are recorded as residual risk.
- [ ] **G8-02** F0 remains byte-identical; all emission modes and guardrails are documented and tested; failed edits are transactional; `vbaProject.bin` is never modified.
- [ ] **G8-03** Fidelity report and acceptance evidence are recorded and linked from the plan/release notes.

---

## M9 — Application runtime bindings and diagnostics

### M9.1 Binding manifest, typed values, and sessions

- [x] **M9-01** Write the runtime ADR and public API design: `WorkbookRuntime` session state, base snapshot vs working revision, overlay inputs, resumable workflow state (`Ready`/`InputRequired`/`Completed`/`Failed`), auto/manual recalculation, reset/what-if, ownership/concurrency, native and TS parity, and how overlays relate to committed document edits.
- [x] **M9-02** Specify the versioned **binding manifest** schema (JSON + Rust/TS builders) covering **all input kinds**: cell/range/defined-name/table inputs, workflow/procedure arguments, declared prompt/form fields, message responses, and host capability/file inputs; plus outputs (cells/ranges/spills, return values, message events); include name, kind, target, value type/shape, constraints/defaults, overwrite policy, description, validation rules, and migration policy.
- [x] **M9-03** Implement runtime construction from `WorkbookDocument`/bytes and restored bundles with options, limits, capabilities, binding manifest, and macro policy; keep an immutable base snapshot and typed initialization errors.
- [x] **M9-04** Implement binding validation: target sheet/address/name/table existence, range bounds and shape, duplicate/reserved names, input targets that are formulas (rejected unless explicit overwrite), output target sanity, array/spill target support, workflow/prompt/form input schemas; field-level diagnostics.
- [x] **M9-05** Implement typed boundary values/conversions: numbers, integers, booleans, text, dates (typed date ↔ Excel serial using workbook 1900/1904 system), arrays/matrices, empty, structured form data, and host-provided blob/file handles; preserve Excel errors as distinct output values; diagnostics for overflow/shape/coercion failures.
- [x] **M9-06** Implement cell input writes as overlays/edits through the document/calc API: single, batch, and range writes; shape enforcement; formula-protected cells; atomic batch behavior (all-or-nothing); dirty/revision tracking.
- [x] **M9-07** Implement recalculation orchestration: batch inputs → at most one incremental recalc; auto/manual modes; fuel/limits per call; `RecalcSummary` (evaluated/changed/spill/error counts); deterministic behavior; incremental equals full recalc.
- [x] **M9-08** Implement output reads: scalar/range/matrix outputs, spill-aware results, shape/type validation, conversion diagnostics, freshness/staleness metadata, lookup by name or address, macro return values, and message/notification outputs; errors are values, not panics.
- [x] **M9-09** Implement reset/checkpoint/what-if operations: restore base inputs/state, revert individual inputs, optional session snapshots/restore, base-vs-working revision handling; ensure no cross-session leakage and pending input requests are invalidated/reported on reset.
- [x] **M9-10** Implement the public Rust runtime API in `teburu-runtime` and facade re-exports with doc examples, builders, input-request/resume methods, and typed errors; ensure it works identically on native and wasm builds.

### M9.2 Model validation, error detection, and attribution

- [x] **M9-11** Define the diagnostic taxonomy and stable codes: binding issues, static model/formula/graph issues, runtime Excel error values, cycle/spill/capability issues, conversion errors, and engine limit/fuel failures; severities, categories, locations, and serializable report schema.
- [x] **M9-12** Implement static formula/model validation (no recalculation): parse/bind failures/opaque formulas, unknown names/functions, `#REF!`/missing-sheet refs, invalid structured/table refs, unsupported functions/capabilities, unresolved external links, duplicate names, array/data-table limitations.
- [x] **M9-13** Implement static graph/binding validation: cycles vs iterative settings, potential spill/array conflicts, huge/unbounded ranges, volatile/dynamic warnings, unused/ambiguous bindings, input overwriting formulas, outputs pointing to blank/wrong-shaped cells, overlapping input/output targets.
- [x] **M9-14** Implement configurable reference-consistency lints for “wrong cell refs”: references to empty cells inside formulas, references outside used range/table bounds, inconsistent formula patterns across adjacent cells (relative-reference fingerprint), self-references, suspicious hard-coded constants beside formula ranges; include severity, confidence, enable/disable config, and false-positive controls.
- [x] **M9-15** Implement post-calc error analysis: collect all error-valued cells, classify error kinds, separate root-cause vs propagated errors, detect cycles/spill obstructions/unavailable capabilities/limits, and expose `error_cells`, `output_errors`, and per-output error state.
- [x] **M9-16** Implement error attribution/explanation: use the graph and bounded evaluation traces to explain an error or output (`root_causes`, precedent path, affected outputs, dynamic edges, capability/limit cause); cap trace depth/size and serialize to JSON.
- [x] **M9-17** Implement model-check orchestration: `validate()` modes (static-only vs full after recalc), strict binding mode (errors block outputs) vs lenient (errors surfaced alongside outputs), exit-status semantics, and machine-readable report output.
- [x] **M9-18** Nail down runtime error-handling policy: API errors vs Excel error values vs diagnostics vs `InputRequired` state; when input/output calls throw/return `Err` vs return an error value vs suspend for input; snapshot tests for codes/messages/details and docs for app authors.
- [x] **M9-19** Add CLI runtime commands: `validate` (workbook + bindings), `run` (input JSON → recalc → output JSON + diagnostics), `explain` (error cell/output), with documented schemas and tests.
- [x] **M9-20** Implement runtime introspection: list bindings, current inputs/outputs, dirty/freshness state, input→output dependency mapping (which inputs affect which outputs), and error→affected-output mapping using the graph.
- [x] **M9-21** Add runtime unit/property tests on synthetic workbooks: batch equals sequential, incremental equals full, reset restores base, atomic shape failures, stable output reads with freshness, spill/array outputs, date systems, no stale results after input changes.
- [x] **M9-22** Build the error-detection fixture suite with synthetic workbooks covering `#REF!`, missing sheets/names, invalid table/structured refs, cycles, `#SPILL!`, `#DIV/0!`, `#VALUE!`, `#NAME?`, `#N/A`, type/shape mismatches, off-by-one/blank-cell consistency lints, and explain traces; tune rules against false positives.
- [ ] **M9-23** Benchmark repeated runtime flows (set inputs → recalc → read outputs, reset, large dependency chains, many sessions) and memory use; enforce budgets and optimize hot paths without unsafe hacks.
- [x] **M9-24** Fuzz/harden the runtime: arbitrary input values/shapes, malformed or hostile binding manifests, random edit sequences, limit exhaustion; no panics/hangs; deterministic errors.
- [x] **M9-25** Write the runtime/binding/validation guide: manifest reference, all input kinds and the input-request/resume protocol, form/message schemas, type/date/shape conversion rules, diagnostic codes, lints, error attribution, what-if/reset semantics, performance/capacity guidance, and examples.
- [x] **M9-26** Implement binding-manifest/session serialization helpers: persist manifests beside app data (outside workbook bundles), export session inputs/pending requests/results for reproducibility, version and migrate manifests; tests.
- [x] **M9-27** Add synthetic end-to-end app scenarios (e.g. quote calculator, loan model, unit converter, inventory roll-up, prompt/form-driven workflow) with input/output bindings, required API-supplied inputs, message outputs, and intentional broken variants that `validate()` must diagnose; use as acceptance tests for native and later TS parity.

### M9.3 General input API and resumable workflows

- [x] **M9-28** Specify and implement the versioned `InputSpec`/`InputRequest`/`InputResponse` and `CapabilityRequest` protocols: request kinds (typed value, prompt, message-button response, form fields, file/blob, VFS operation, HTTP(S) request, environment lookup, clipboard, host object factory/external-data request), ids, schema/types, defaults, constraints, allowlist/consent metadata, validation errors, and serialized representations; diagnostics for missing/ambiguous/denied requests.
- [x] **M9-29** Implement runtime session states and execution APIs: `run`/`resume`, `pending_inputs()`/`pending_capabilities()`, `provide_input(s)`/`provide_capability_result(s)`, `decline_input`/cancellation, idempotent responses, pre-filled inputs, atomic validation of responses, and `InputRequired`/`CapabilityRequired` results when values/responses are absent; no hidden waits or blocking UI.
- [x] **M9-30** Implement message/notification/form-definition outputs: message events (title/text/buttons/icon/severity), structured form specs, and host-rendering guidance; library never renders UI; outputs are ordered, bounded, and observable when paused for input.
- [x] **M9-31** Implement host input providers/capability resolvers: host-registered providers for declared inputs, VFS mounts, file/blob pickers, HTTP(S) transport (allowlists/consent/size/time/redirect policy), environment map, clipboard, external data links, and host objects with sync/async suspend-resume constraints, limits, and typed errors; providers never grant ambient filesystem/network access.
- [x] **M9-32** Add input/capability-request/resume tests and fuzzing: pre-filled run equals paused/resumed run; state survives multiple sequential requests including VFS/network capability responses; invalid/extra/missing/denied responses are rejected atomically; reset invalidates pending requests; limits enforced; no panics/stale state.
- [x] **M9-33** Implement and test CLI input automation: supply declared inputs and pending input/capability responses via JSON/flags, surface `InputRequired`/`CapabilityRequired` requests/messages/outputs deterministically; docs include examples for forms/prompts/VFS/network/host capability inputs.
- [x] **M9-34** Implement deterministic mock providers for VFS, HTTP(S) transport, environment, clipboard, and host objects (including error/timeouts/size/redirect/allowlist-denial simulation) for tests, offline runs, and synthetic conformance.

### Exit gate — M9

- [ ] **G9-01** Binding manifest + runtime API support typed inputs/outputs, batch inputs, single incremental recalc, spill-aware outputs, reset/what-if, and freshness on synthetic workbooks.
- [ ] **G9-02** Validation detects static model/binding/formula/reference issues and runtime error cells with root-cause attribution; configurable lints are documented and tested against false positives.
- [ ] **G9-03** Incremental == full, fuzzing/benchmarks meet budgets, Rust API/docs are complete, and the TS contract is defined for M11.
- [ ] **G9-04** Every input kind is exposed as a typed input/request fillable via API (cells, workflow/macro arguments, prompts, forms, message responses, host capability/file values); `InputRequired`→`provide_inputs`→resume is tested; messages/forms are outputs; no blocking UI exists.

---

## M10 — Sandboxed VBA macro runtime (all layers V1–V3 in 1.0)

### M10.1 Project parsing and synthetic VBA fixtures

- [x] **M10-01** Write and accept the VBA scope/coverage ADR: **V1, V2, and V3 are all 1.0 scope**; full VBA language/runtime-library inventory and Excel object-model coverage inventory with supported/input-request-or-capability/OS-blocked statuses; everything fitting the WASM model supported; explicit macro invocation/trust/event policy; read-only `vbaProject.bin` (password-protected execution when host supplies password); side-effect/checkpoint semantics; resumable input/capability model; OS-specific non-goals (Win32/DLL Declare, arbitrary COM/ActiveX, shell/process/registry, UI automation).
- [x] **M10-02** Implement the hardened CFB/OLE reader for `vbaProject.bin`: header, FAT/mini-FAT/directory/stream validation, cycle/duplicate/limit checks, no filesystem extraction, bounded reads; fuzz malformed containers.
- [x] **M10-03** Implement MS-OVBA metadata parsing: `PROJECT`, `PROJECTwm`, `VBA/dir` records (codepage, references, module names/streams/offsets, project protection state); identify protected projects (password-verification hook, otherwise typed rejection while bytes remain preserved), references, standard/class/document/form modules.
- [x] **M10-04** Implement MS-OVBA decompression for `dir` and module source streams with strict bounds and fuzz tests; expose read-only source/metadata extraction APIs.
- [x] **M10-05** Parse module headers/attributes/options: `Attribute VB_Name`, `Option Explicit/Base/Compare/Private Module`, module type, declared procedures/events/properties; build module symbol tables and diagnostics.
- [x] **M10-06** Build the synthetic `vbaProject.bin`/`.xlsm` fixture generator (CFB writer + MS-OVBA compression + module sources) covering language constructs, classes/events, protected projects, malformed streams, object-model scenarios, and placeholders for UserForm/designer-stream fixtures; verify against specs, never requiring Excel.
- [x] **M10-07** Implement the VBA lexer: case-insensitive keywords/identifiers, type suffixes, numeric/date/string literals, line continuations, comments, colon statement separators, labels/line numbers, codepage/Unicode handling; spans and fuzz tests.

### M10.2 Parser, resumable interpreter, and VBA language semantics

- [x] **M10-08** Implement the VBA parser + AST for the documented grammar: modules, `Option`, `Dim`/`Const`/`Type`/`Enum`, `Sub`/`Function`/`Property` (including parameterized properties), `ByVal`/`ByRef`/`Optional`/`ParamArray`, arrays/bounds, `With`, `Select Case`, loops, `If`, `GoTo`/`GoSub`/labels, `On Error`/`Resume`, `Call`/`Let`/`Set`, named args, class/`WithEvents`/`Implements`/event declarations; explicit unsupported-construct diagnostics with locations and parser limits.
- [x] **M10-09** Build the procedure/event/symbol index: public/private/friend visibility, module qualifiers, class/document/form modules, event procedure signatures, UDF candidates, `Option Explicit` checks, duplicate/ambiguous name diagnostics.
- [x] **M10-10** Accept the execution-model ADR (resumable bytecode/AST interpreter with metering): fuel/steps, call-depth/recursion, array/string memory, execution limits, and serializable suspension at input requests; no panics on malformed input.
- [x] **M10-11** Implement the VBA value/type system: `Boolean`, `Byte`, 16-bit `Integer`, 32-bit `Long`, `LongLong`/`LongPtr`, `Single`, `Double`, `Currency`, `Decimal` variants, `Date`, `String`, `Variant`, `Object`, UDTs, fixed/dynamic arrays with `Option Base`, `Empty`/`Null`/`Nothing`, `Error`/`CVErr`; conversion/overflow rules and fixtures.
- [x] **M10-12** Implement expression semantics: operator precedence, `Like`, `&` concat, numeric/boolean/date/string coercions, comparisons under `Option Compare Text/Binary`, default properties, `AndAlso`/`OrElse` vs `And`/`Or`, eager `IIf`; fixtures and ADRs for ambiguous rules.
- [x] **M10-13** Implement statements/control flow: `Let`/`Set`, `Dim`/`ReDim`/`Preserve`/`Erase`, `If`, `Select Case`, `For`/`For Each`/`Do`/`While`/`Until`, `Exit`, `GoTo`/`GoSub`/`Return`, `With`, labels/line numbers; tests.
- [x] **M10-14** Implement procedures/functions/classes: `ByRef`/`ByVal` copy-in/out, `Optional` defaults/`IsMissing`/`ParamArray`, recursion, visibility, `Static` locals and module-level state persisting within a session, `Property Get/Let/Set` (including parameters), class modules/`Class_Initialize`/`Class_Terminate`, full `WithEvents`/`Implements`/event sinking, default properties; tests.
- [x] **M10-15** Implement VBA error handling: `Err` object properties, `On Error Resume Next`/`GoTo`/`0`, `Resume` variants, propagation across calls, error state reset, `CVErr` vs runtime errors, mapping of Excel error values/UDF failures; fixtures.
- [x] **M10-16** Implement VBA runtime library I — conversion/type/info: `CBool`..`CStr` (including `CDec`/`CLngLng`/`CLngPtr`), `CVar`, `CVErr`, `CVDate`, `TypeName`, `VarType`, `IsArray`/`IsDate`/`IsEmpty`/`IsError`/`IsMissing`/`IsNull`/`IsNumeric`/`IsObject`, `Array`, `LBound`/`UBound`, `Hex`/`Oct`, `Str`/`Val`.
- [x] **M10-17** Implement VBA runtime library II — strings/formatting: `Len`/`LenB`, `Left`/`Right`/`Mid` (and `*B` variants), `InStr`/`InStrB`/`InStrRev`, `Replace`, `Split`/`Join`, `Filter`, `Trim`/`LTrim`/`RTrim`, case conversion, `Asc`/`AscB`/`AscW`/`Chr`/`ChrB`/`ChrW`, `StrComp`, `StrReverse`, `StrConv`, `Space`/`String`, `Format`, `FormatCurrency`, `FormatDateTime`, `FormatNumber`, `FormatPercent` per documented rules/locale policy.
- [x] **M10-18** Implement VBA runtime library III — math/financial/date-time: `Abs`, `Int`/`Fix`, banker’s `Round`, `Sgn`, `Sqr`, `Exp`/`Log`, trig, all VBA financial functions (`DDB`, `FV`, `IPmt`, `IRR`, `MIRR`, `NPer`, `NPV`, `Pmt`, `PPmt`, `PV`, `Rate`, `SLN`, `SYD`), `Date`/`Time`/`Now`/`Timer`, `DateAdd`/`DateDiff`/`DatePart`/`DateSerial`/`DateValue`/`TimeSerial`/`TimeValue`, weekday/month names, injected clock, date bounds.
- [x] **M10-19** Implement VBA runtime library IV — misc/interaction calls: `IIf`, `Choose`, `Switch`, `Partition`, `Randomize`/`Rnd` via injected RNG (algorithm ADR), `Collection`, `RGB`/`QBColor`, `MsgBox`/`InputBox` via the **input-request API** (message is an output event; button/input value is an `InputRequest`), file functions via VFS capability, `Environ` via host environment map, and OS-specific shell/registry calls as blocked diagnostics (never ambient I/O or blocking UI).
- [x] **M10-20** Implement the VBA input/capability bridge: resumable `InputRequest`/`CapabilityRequest`s for prompts, message responses, forms, VFS file operations, HTTP(S) transport, environment/clipboard, file pickers, and host services/objects; message/form output events; VFS/network effects and policy denials; deterministic test providers and native adapters; fuel/limit accounting; no blocking UI, no unsafe re-entrancy.

### M10.3 Excel object model, forms, events, and integration

- [x] **M10-21** Write the V2 core Excel object-model matrix: objects, properties/methods, read/write capabilities, value/formula conversions, supported indexers, default properties, unsupported members and diagnostics, and dependencies on F3 structural edits.
- [x] **M10-22** Implement the COM-like object handle model: typed objects, default properties, `Get`/`Let`/`Set`, `Nothing`/`Is Nothing`, method/argument dispatch with positional/named/omitted args, late binding restricted to known types; `CreateObject`/`GetObject` denied except host-allowlisted factories registered through an explicit capability API.
- [x] **M10-23** Implement application/workbook/worksheet objects: `Application` (`EnableEvents`, `Calculation`, `WorksheetFunction`, `Version`, status/display semantics), `Workbooks`/`Worksheets`/`Sheets` collections and indexers, `ThisWorkbook`, `ActiveWorkbook`, `ActiveSheet`, `Names`, sheet metadata/visibility; deterministic headless semantics.
- [x] **M10-24** Implement `Range`/`Cells`/`Areas` object model: reference parsing from VBA strings, `Value`/`Value2`/`Formula`/`Formula2`/`FormulaR1C1` as scoped, `Address`/`Row`/`Column`/`Count`/`Offset`/`Resize`/`End`/`Cells`/`Rows`/`Columns`/`CurrentRegion`, `ClearContents`/`Clear`; single/range/array reads/writes, `Empty`/error/date mapping; unsupported methods return defined VBA errors.
- [x] **M10-25** Integrate object reads/writes with runtime/document/calc APIs: edits obey lossless guardrails and revision rules; calc/recalc boundaries and event triggers match documented behavior as closely as possible; checkpoint/rollback hooks for hosts; tests.
- [x] **M10-26** Implement the table/name bridge: `ListObjects`/`ListColumns`/`ListRows`/header-data-total ranges and `Names` read/write where mutation scope permits; structured-reference compatibility through the formula parser; per-member support docs.
- [x] **M10-27** Implement the macro invocation API: host `run_macro("Module.Proc", args, options)` with Variant argument/result conversion, declared/explicit inputs, procedure/macro/form/UDF enumeration, recursion/reentrancy guards, session state (`Ready`/`InputRequired`/`Completed`/`Failed`), and execution reports (fuel, diagnostics, edits, events, pending inputs, messages).
- [x] **M10-28** Implement core event dispatch: `Workbook_Open` (only explicit host trigger), `Workbook_BeforeClose`/`BeforeSave`, `Workbook_SheetChange`/`Worksheet_Change`, `Workbook_SheetCalculate`/`Worksheet_Calculate`, application events; handler ordering, event args, `EnableEvents`, recursion guard, iteration limits; tests.
- [x] **M10-29** Implement `Application.Run`, `WorksheetFunction.*` bridge, and formula/VBA evaluation bridges (`Evaluate` per coverage matrix); map Excel errors ↔ VBA errors/`CVErr` deterministically and guard recursive calls.
- [x] **M10-30** Enforce the OS/platform boundary vs sandboxed capabilities: block `Declare`/Win32/DLL, arbitrary COM/ActiveX, `Shell`/process, registry, and UI automation statically/runtime; route file, network, environment, clipboard, UI, and `CreateObject`/`GetObject` calls through the explicit VFS/transport/env/input capability layer and host-allowlisted sandbox-safe factories (no ambient I/O); precise diagnostics/effects.
- [x] **M10-31** Enforce the VBA persistence boundary: `vbaProject.bin` is never modified; module/project editing and adding/removing modules are unsupported; macro-driven cell/range/name/table/formatting/shape edits flow through normal document APIs; structural operations return unsupported errors until F3; unsupported mutations fail closed.
- [x] **M10-32** Add VBA security/sandbox tests: adversarial synthetic modules/forms/inputs (infinite loops, recursion, huge strings/arrays, event recursion, malformed form/input/capability responses, VFS path traversal/symlink-style/device paths, network allowlist bypass/oversize/slow responses, attempted OS shell/COM/Declare calls, malformed CFB/OVBA), fuzz parser/interpreter, verify fuel/memory limits, no panics, and typed denial diagnostics.
- [x] **M10-33** Build the VBA semantic conformance suite from MS-OVBA/VBA documentation: synthetic fixtures for types/rounding/arrays/`ByRef`/classes/error handling/strings/dates/financial/formatting; log unresolved ambiguities in the unverified-Excel-VBA-parity register.
- [x] **M10-34** Add VBA integration tests on synthetic macro workbooks: runtime session binds inputs, calls macros/UDFs across V1–V3, macro reads/writes cells/tables/names/formatting, handles prompts/forms via `InputRequired`→`provide_inputs`→resume with message outputs, triggers recalc/events, handles errors, reads outputs, commits edits, emits, and re-imports equivalently.
- [x] **M10-35** Benchmark VBA parse/compile/call/loop/range-read-write/input-resume performance and fuel overhead; set budgets and optimize hot paths (lazy module compilation, batched range I/O, serialized suspension).
- [x] **M10-36** Write VBA documentation: language coverage, runtime-library coverage, object-model member matrix, forms/inputs/messages API, events/trust/auto-run policy, capability/input hooks, sandbox limitations, error code reference, invoking macros from Rust and later TS, and the deferred real-Excel VBA acceptance checklist.
- [x] **M10-37** Build the VBA language/runtime-library coverage inventory from Microsoft documentation (functions, statements, operators, language features): statuses `supported`, `input_or_capability_request`, `sandbox_blocked_by_adr`, `not_started`, `conformance_pending`; include volatility/host-dependency notes; coverage dashboard + CI gate (same discipline as the Excel function catalog).
- [x] **M10-38** Close every runtime-library inventory gap so 100% is accounted for: finish `Format*` variants, byte-string functions, financial/date/conversion edge semantics, `Collection`/object helpers, input/capability-mapped interaction/file functions, and explicit blocked diagnostics; tests for each entry.
- [x] **M10-39** Build the full in-scope Excel object-model coverage inventory from Excel object-model documentation for workbook automation (Application, Workbooks, Worksheets, Range/Cells, Names, ListObjects, Validation, FormatConditions, Interior/Font/Borders, Sort/Filter/AutoFilter, Protection, Shapes/Charts/Drawings, Windows/Panes, Comments, UserForms/Controls, etc.): per-member status, dashboard, and CI gate; OS/COM/ActiveX/UI-automation members are explicitly marked sandbox-blocked or host-capability-only by ADR.
- [x] **M10-40** Implement V3 object-model wave A: cell formatting (`Interior`, `Font`, `Borders`, number formats), validation, conditional formatting, comments/notes, protection, workbook/worksheet/application properties; mutations flow through document/emission with fail-closed behavior where persistence is unmodeled; fixture tests.
- [x] **M10-41** Implement V3 object-model wave B: sorting/filtering/auto-filter, advanced tables/names/sheets/views/windows/panes, shape/chart/drawing metadata and supported read/write operations with an explicit representability/round-trip matrix and fail-closed diagnostics for unrepresentable edits; fixture tests.
- [x] **M10-42** Implement UserForms/designer support: parse form/designer metadata and control definitions from synthetic fixtures; build structured form input specs (fields, types, defaults, validation, control events); support showing/loading/hiding forms through the input-request protocol; host renders UI; submission events and cancellation/limits; tests.
- [x] **M10-43** Implement the resumable interpreter path completely: suspend on `InputBox`/`MsgBox`/form/capability/file requests, preserve locals, call stack, module/class state, event context, and fuel; serialize pending requests; resume with responses; handle decline/cancel/timeout; parity between pre-filled and paused/resumed execution; tests + fuzz.
- [x] **M10-44** Complete VBA event coverage: workbook/sheet/application events, class-module `WithEvents`/custom events, form/control events, chart events as applicable; ordering, `EnableEvents`, recursion caps, handler state across suspension/resume; synthetic tests.
- [x] **M10-45** Implement host-registered external object capabilities (V3): explicit allowlisted object factories/services (no arbitrary COM), including sandbox-safe `CreateObject` mappings (Dictionary, VFS-backed FileSystemObject, blob-backed ADODB.Stream, transport-backed XMLHTTP/WinHTTP objects, etc.), typed member dispatch/errors, limits/security review, and deterministic test fakes; document these as host-provided capabilities, not ambient automation.
- [x] **M10-46** Run the VBA coverage/completeness audit: runtime-library and object-model inventories 100% accounted for, no silent no-ops, unsupported OS-specific members emit precise diagnostics, random doc/spec audit complete, unverified-parity register and deferred real-Excel VBA acceptance pack linked.
- [x] **M10-47** Implement the **virtual filesystem (VFS) capability**: sandbox mount table (read-only/read-write, root confinement, path normalization/case rules, quotas, max file size/count), VBA file statements (`Open`/`Close`/`Input`/`Print`/`Write`/`Dir`/`FileLen`/`FileDateTime`/`FileCopy`/`Kill`/`MkDir`/`Chdir`) and `Scripting.FileSystemObject` mapped to VFS operations; file effects reported to the host and commit/discard policy; no ambient OS filesystem; tests for traversal/size/encoding/quota.
- [x] **M10-48** Implement the **network transport capability**: host-mediated HTTP(S) client for XMLHTTP/ServerXMLHTTP/WinHttp/WEBSERVICE-style calls with domain allowlist/consent policy, method/header/size/time/redirect/rate limits, TLS/proxy delegated to host transport, no raw sockets/DNS/processes in engine; async requests suspend as capability requests and resume with responses; deterministic mock transport; tests for denial/oversize/timeout/redirect/SSRF-style targets.
- [x] **M10-49** Implement **protected VBA project execution** when the host supplies the project password and MS-OVBA protection verification succeeds; wrong/missing password returns typed errors without modifying/preserving loss; no cracking/brute force; synthetic protected fixtures and tests.
- [x] **M10-50** Implement host **environment/clipboard/UI-input** capabilities for VBA: environment map for `Environ`, bounded text/blob clipboard provider, input/capability bridge for file pickers/dialogs/forms; deterministic mocks; no ambient host access; tests for bounds/denials.

### Exit gate — M10

- [ ] **G10-01** Synthetic `vbaProject.bin`/`.xlsm` fixtures parse safely; CFB/MS-OVBA readers survive fuzzing; malformed projects produce typed errors and remain untouched; protected projects execute only with verified host-supplied password, otherwise reject cleanly.
- [ ] **G10-02** V1 interpreter/runtime library passes the spec-derived semantic suite under fuel/memory limits; OS-specific calls and sandbox adversarial cases are rejected without panics; sandboxed capability calls are routed through explicit APIs.
- [ ] **G10-03** V2 + V3 object-model/events/forms/invocation work end to end on synthetic macro workbooks: inputs→macro→cells/formatting/shapes/recalc→outputs/diagnostics→emit→re-import; per-member support and unsupported behavior are documented.
- [ ] **G10-04** VBA runtime-library and in-scope object-model coverage inventories are 100% accounted for with a passing CI gate; no silent stubs; unverified-Excel-VBA-parity items recorded.
- [ ] **G10-05** All VBA inputs and capability needs (procedure args, `InputBox`, `MsgBox` responses, UserForm fields, VFS/file, network, environment, clipboard, host objects) are exposed as typed input/capability requests fillable via API; messages/forms are outputs; paused/resumed execution matches pre-filled execution.
- [ ] **G10-06** VFS/network/environment/clipboard/UI/host-object capabilities satisfy allowlists, confinement, quotas, effect visibility, deterministic mocks, and security tests; no ambient filesystem/network/OS access exists.
- [ ] **G10-07** Security/trust docs, tests, performance budgets, generated coverage docs, and the deferred real-Excel VBA acceptance pack are complete and linked.

---

## M11 — Browser TypeScript/WASM, native embedding, and target parity

### M11.1 Target matrix and native embedding

- [x] **M11-01** Publish the final target/feature matrix: native in-process Rust runtime (primary, **Rust API only — no native FFI/C ABI**), `wasm32-unknown-unknown` browser TypeScript/WASM (primary), optional native/WASI CLI; document that MCU/`no_std`, non-Rust FFI bindings, and WIT components are out of 1.0 scope.
- [x] **M11-02** Verify core/formula/graph/calc/functions/wire/runtime/vba compile cleanly for native and `wasm32-unknown-unknown`, with no ambient I/O/clock/RNG/locale leaks; keep host-only dependencies behind feature/crate boundaries.
- [x] **M11-03** Verify the deterministic-math backend and floating-point outputs are identical across native and WASM for golden formula/runtime/VBA vectors; document any tolerance policy.
- [x] **M11-04** Provide native Rust embedding examples and guide: long-lived runtime service in an app, binding manifests, batch input/recalc/output loops, `InputRequired`/`provide_inputs`/resume workflows, prompt/form/message handling through API callbacks, validation/error attribution, lossless export/import bundle bytes, all VBA layers/events, emission, limits/error handling.
- [x] **M11-05** Build the CLI for native (and optional `wasm32-wasip1`) with smoke tests under Wasmtime if built; document filesystem/env assumptions, input-request/response automation, and limits.

### M11.2 `teburu-wasm` facade and TypeScript package

- [x] **M11-06** Design the JS/TS API and document it: `Workbook` and `WorkbookRuntime` classes, binding manifest types, input/capability specs/requests/responses (`InputRequired`/`CapabilityRequired`, `provideInputs`, `provideCapabilityResults`, `resume`), form specs/message events, typed inputs/outputs/date/blob conversion, diagnostics/reports, error explanation, graph queries, all VBA layers/forms/events, opaque handles, `Uint8Array` transfer, explicit lifecycle, and stable error objects (`code`, `message`, `details`); facade contains no business logic.
- [x] **M11-07** Implement WASM workbook lifecycle methods: `import(bytes, options)`, capabilities/fidelity/warnings inspection, graph nodes/edges/traversals/impact, value/formula getters, `setFormula`/`setValue`/clear, recalc, export/import bundle, emit workbook, and `free`; parity tests against native golden results.
- [x] **M11-08** Implement the runtime bindings/input/capability API in WASM/TS mirroring M9: `WorkbookRuntime.fromBytes/fromBundle`, manifest validation, `setInputs`/`setInput` for all declared input kinds, `run`/`resume`, `pendingInputs`/`pendingCapabilities`, `provideInputs`/`provideCapabilityResults`, `readOutputs`/`output`, `messages`/form events, `reset`, `validate`, error/output diagnostics, `explainError`, dependency/impact introspection; TS/JS parity fixtures.
- [x] **M11-09** Implement the VBA surface in WASM/TS: macro/form/procedure listing, `runMacro`/`invoke`/`resume` with input/capability requests, UDF availability, event enable/trigger policy, typed Variant argument/result conversion, form specs/message events, VFS/network effect reporting, execution/fuel/diagnostic reports, handle lifecycle; parity tests with native VBA fixtures across V1–V3.
- [x] **M11-10** Implement the JS host-environment bridge: injected clock/RNG seed/locale, input providers/capability callbacks (VFS mounts, file/blob handles, host-mediated HTTP(S) transport, environment/clipboard, external links, HTTP/cube/RTD, custom functions, host-allowlisted external objects), synchronous-callback constraints and typed errors, deterministic mock/default behavior, and browser tests; the library never renders UI.
- [x] **M11-11** Implement the JS error/panic policy: no `unwrap`/`expect` on untrusted input, typed JS errors, dev-only panic hook feature, limits surfaced instead of traps where possible, and generated `.d.ts` checked by TypeScript compile tests.
- [x] **M11-12** Implement memory/lifecycle guidance and tests: explicit `free`/`using`, handle ownership (workbook/runtime/input request/form/macro/graph), avoid unnecessary byte copies, loop create/free tests for leak detection, documented peak-memory behavior, and pending-input cleanup.
- [x] **M11-13** Build the Web Worker example and guide: transferable buffers, request/response protocol for load/bind/inputs/recalc/outputs/validate/input-required/forms/messages/macros/export/import/emit, progress/UX, cancellation via chunked limits or worker termination, no `SharedArrayBuffer`/COOP/COEP requirement.
- [x] **M11-14** Build the WASM pipeline: chosen wasm-bindgen target(s), generated ESM + JS glue + `.d.ts`, speed-first profile (`wasm-opt -O3`, LTO, `opt-level=3`) plus optional size profile (`-Oz` feature packs), pinned tool versions, feature packs for function families/runtime/VBA, reproducible builds, no hand-edited generated files.
- [x] **M11-15** Package the npm artifact under **AGPL-3.0-or-later**: name/version aligned with core, license and source links/notices, exports map, files allowlist, `sideEffects: false`, README/quickstart; verify with `bun pm pack` and smoke it in Bun bundler and no-bundler ESM demos.
- [x] **M11-16** Add Playwright end-to-end tests in real browsers: import synthetic and selected wild fixtures (including `fixtures/wild/demo-set-1/`), graph queries, runtime input/output/validation flows, `InputRequired`/`CapabilityRequired`→provide→resume, form/message flows, VFS/network capability mocks, error explanation, VBA V1–V3 macro/forms/capability execution, edit/recalc/emit/re-import, lossless bundle export/import bytes in memory, worker path, limits/errors, and compare against native goldens. Evidence: `packages/teburu-wasm/scripts/browser-e2e.test.ts` (main-thread API/goldens, runtime validation/explainOutput, prompt/form/message/capability resume, VBA `DoHttp` mocked network + `AskForm` capability/form resume, wild fixtures, worker demo UI, Bun bundle page), CI `wasm-package` Playwright Chromium install + `bun run test:e2e`, and `docs/WASM.md` §10.
- [x] **M11-17** Add `wasm-bindgen-test` boundary tests in Node/browser for options, errors, handles, byte transfer, runtime input API, forms/messages, export/import, and macro surface; keep runnable in CI.
- [x] **M11-18** Measure and publish WASM speed/throughput plus raw/gzip/brotli sizes per feature pack (core, full functions, runtime, VBA/forms); add performance-regression and optional size-budget gates to `xtask`/CI; optimize or justify deviations. Evidence: `crates/teburu-wasm/Cargo.toml` feature forwarding (`full-functions`/`runtime`/`vba`), `packages/teburu-wasm/scripts/build-packs.ts` (`pkg-core`/`pkg-functions`/`pkg-runtime`/`pkg`), `xtask/src/wasm.rs` (`--json`/`--check`/`--record-baseline`, 5% + 32 KiB regression allowance + raw/gzip budgets), `docs/benchmarks/wasm-sizes.json` baseline/budgets, CI `wasm-package` builds all packs + `xtask wasm size --check`, and `docs/WASM.md` §8 sizes/deviation rationale.
- [x] **M11-19** Benchmark browser parse/graph/calc/runtime-input-loop/input-resume/VBA forms/export-import/emit latency and memory, with worker behavior; enforce M0 budgets and publish results alongside native baselines. Evidence: `packages/teburu-wasm/scripts/browser-bench.ts` (main-thread + Worker cold init/import/graph/recalc/emit/bundle/runtime/VBA prompt/form/VFS + JS heap proxies), `docs/benchmarks/browser-baseline.json` (recorded results + enforced budgets: coldInit/workerInit median ≤200 ms, runtimeInputLoop p95 ≤50 ms + noise-aware regression thresholds), `.github/workflows/nightly.yml` `browser-bench`, and `docs/benchmarks/REPORT.md` browser section.
- [x] **M11-20** Harden browser-facing security: CSP compatibility (no `eval`/`new Function` reliance), untrusted-input/wild-corpus/macro/form tests in WASM, limits enforcement, macro opt-in/trust UX guidance, input-provider isolation, no ambient secrets/env, npm tooling audit.
- [x] **M11-21** Run the cross-target equivalence suite (native vs wasm32-wasip1 if built vs browser) for graph snapshots, calculated values, bundle bytes, runtime diagnostics, input-request/resume transcripts, message/form outputs, and VBA macro results; document any allowed differences.
- [x] **M11-22** Write browser/TS docs: quickstart, runtime binding/input-request/form/message handling, validation, VBA all-layer usage, worker/memory guidance, bundler notes, limits/errors, AGPL/source-availability notes, and migration from version to version.
- [ ] **M11-23** Add npm release workflow with provenance (SLSA/attestations where supported), checksums, AGPL license/notice/source artifacts, version alignment with crates, dry-run, and post-publish smoke; document rollback/unpublish policy.
- [x] **M11-24** Record an ADR on optional WIT component and `no_std` exploration (explicitly post-1.0; native FFI/C ABI is confirmed out of scope).
- [x] **M11-25** Provide an **example-only reference webservice wrapper** (confirmed example, non-gating for 1.0): thin HTTP/REST server around the native runtime for import/validate/run/input+capability requests/recalc/export/import/emit; JSON schemas, request limits, no calculation logic in the wrapper, Docker/run instructions, smoke tests, and an AGPL §13 source-offer endpoint/page linking to `https://github.com/icepuma/teburu-dev`. Evidence: `crates/teburu-webservice` (`src/lib.rs`, `src/main.rs`, `src/workflows.rs`, `tests/smoke.rs`, `README.md`, `Dockerfile`), `docs/schema/webservice-v1.md` (request/response schemas, limits, endpoint contract), `GET /`, `GET /source-offer`, `GET /v1/schema`; smoke tests cover import/validate/inputs/recalc/workflow input+capability suspend-resume/export/import/emit/F0/limits/source offer.

### Exit gate — M11

- [ ] **G11-01** Clean-environment browser demos work from the packed npm artifact (main thread + Worker + runtime bindings + input/capability requests/forms/messages + error validation + export/import + all VBA layers/capability mocks), with e2e tests green; the example webservice (non-gating) builds/tests if present.
- [ ] **G11-02** Native/WASI/browser golden outputs, runtime diagnostics, input-request/resume transcripts, form/message outputs, export/import bytes, and macro results match; performance budgets are met or deviations approved.
- [ ] **G11-03** Native embedding and WASM/TS/runtime/input-API/VBA/export docs and AGPL-aware npm provenance release path are complete and tested in dry-run.

---

## M12 — Hardening, documentation, and 1.0 release readiness

### M12.1 Security, fuzzing, and correctness

- [ ] **M12-01** Re-run the threat model against the implemented system (runtime input/capability protocol, wild corpus incl. demo-set-1, bundle import/export, browser host bridge, VBA sandbox/project parsing/forms/VFS/network/clipboard/host objects, example webservice); fix findings, confirm `cargo-deny`/security advisories/SBOM/AGPL license compliance artifacts and source-offer via git URL, document security reporting/triage and sandbox limitations.
- [ ] **M12-02** Run sustained fuzz campaigns (OOXML/ZIP/XML patcher, formula/binder, evaluator, runtime bindings/manifests/input requests/responses/forms, bundle codecs, CFB/MS-OVBA/VBA parser/interpreter/designer streams, object bridge, event/suspension state, emit) with synthetic and screened wild-corpus seeds; triage/fix and configure ongoing scheduled fuzzing.
- [ ] **M12-03** Run Miri on safe core/runtime/VBA crates where supported and sanitizer (ASan/UBSan) jobs on native tests; document exclusions and rationale.
- [ ] **M12-04** Run resource-limit torture tests across every layer (ZIP/XML, formulas/lambdas, spills, runtime sessions/bindings, input requests/forms/resume state, VBA fuel/memory/event recursion/forms, bundle export/import, optional webservice); document OOM/wasm memory-failure behavior and host guidance.
- [ ] **M12-05** Complete the full synthetic conformance campaign across function waves, semantic kernels, runtime diagnostics, all VBA V1–V3 layers + sandboxed capability behaviors, and 100% coverage of VBA runtime-library/object-model inventories; ensure ambiguities/unverified-Excel-parity items are documented in the register with risk acceptance by the owner.
- [ ] **M12-06** Stress-test with generated large/feature-rich synthetic workbooks/macro projects **and the curated wild corpus from [WILD-CORPUS.md](./WILD-CORPUS.md)** (provenance/license/terms/PII/malware checks in the manifest; parse-only for wild macros unless explicitly sandbox-tested): import, graph, runtime, VBA, lossless export/import, emit, re-import via own validators; fix or fail closed; no open P0/P1.
- [ ] **M12-07** Finalize the deferred Excel/VBA acceptance packs: synthetic + selected wild fixture sets, step-by-step checklists, and optional Office.js/COM harness scripts for when real Excel becomes available; mark unexecuted status and residual risk explicitly in release notes.
- [ ] **M12-08** Optimize remaining hot spots until M0 performance SLOs are met (**performance is a release gate**): enforce stable native + WASM latency/throughput/memory gates, keep CI benchmark noise under control, publish benchmark report including prior-art baselines (Formualizer/IronCalc/calamine/Elixcee where comparable), and retain optional size profiles.

### M12.2 API and documentation

- [ ] **M12-09** Conduct the Rust API Guidelines review across facade, runtime, input API, and VBA layers: naming, newtypes, `#[non_exhaustive]`, error/result conventions, trait sealing, builders, ownership (`Send`/`Sync` where relevant), docs/examples; fix findings.
- [ ] **M12-10** Snapshot the 1.0 public API; pass `cargo-semver-checks` baseline setup, feature-powerset builds, MSRV confirmation, binding/input-request/export-import schema and TypeScript codegen checks, dependency duplicate/size review, and AGPL-3.0-or-later metadata/license checks for Cargo and npm.
- [ ] **M12-11** Finish the documentation suite: README quickstart, architecture, schema specs, fidelity/verification-status statement, function coverage, runtime binding/input+capability-request/form/message guide, full VBA language/runtime-library/object-model/forms/security/VFS-network capability guide, lossless export/import format guide, example webservice guide, browser/WASM guide, CLI guide, security/threat model, AGPL source-availability guide, error-code reference, unverified-parity register, wild-corpus policy/demo-set-1, migration guide, how-to-add-function/wild-fixture, FAQ.
- [ ] **M12-12** Ensure generated artifacts are in sync and CI-checked: function dashboard, VBA runtime-library/object-model coverage dashboards, schema docs/JSON schema, binding-manifest and input-request schemas, TypeScript definitions, coverage reports, CLI help/examples.
- [ ] **M12-13** Write `CHANGELOG.md` and 1.0 release notes, including AGPL license/source-availability statement, pre-1.0 migration notes, support/deprecation policy, synthetic + wild-corpus validation disclosure, and explicit deferred Excel/VBA acceptance items.

### M12.3 Release readiness and launch

- [ ] **M12-14** Run the 1.0 readiness audit against every exit gate G0–G11; record evidence links; zero unresolved blockers or explicitly accepted waivers with owners.
- [ ] **M12-15** Execute release dry-run: version/tag consistency, ordered publish dry-run (`cargo publish --dry-run` or staging), `bun pm pack` smoke, WASM artifacts, SBOM, AGPL license/notice/source-availability compliance, webservice source-offer link via `https://github.com/icepuma/teburu-dev`, checksums/attestations, docs.rs build, reproducible-build check.
- [ ] **M12-16** Publish 1.0: tag, trusted crates.io/npm publishes under AGPL-3.0-or-later, verify clean-environment installs, browser demo/npm smoke, docs.rs, post-release checks; record rollback/yank procedure.
- [ ] **M12-17** Groom and publish the post-1.0 backlog: F3 structural edits, additional VBA host-capability plugins/providers beyond the 1.0 sandbox (Win32/COM/ActiveX remain unsupported), real Excel/VBA acceptance automation, `.xlsb`/`.xls`, ODS, optional WIT/`no_std`, optional compact binary export encodings, example webservice hardening, streaming, parallel calculation, locale expansion, catalog refresh automation.
- [ ] **M12-18** Establish maintenance workflow: Excel function baseline refresh cadence, VBA language/runtime-library/object-model update process, security response, release cadence, issue triage, roadmap review.

### Exit gate — M12

- [ ] **G12-01** All milestone gates G0–G11 pass; security/fuzz/conformance/dependency/AGPL checks are clean; no P0/P1 defects remain.
- [ ] **G12-02** API, schemas, docs, dashboards, and TS definitions are frozen for 1.0; release dry-run passes end to end; unverified Excel/VBA parity and deferred acceptance packs are explicitly disclosed.
- [ ] **G12-03** 1.0 artifacts are published and verified from clean environments; AGPL source-availability/license artifacts, support, disclosure, and rollback processes are live.
