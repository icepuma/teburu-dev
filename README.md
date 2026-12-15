# Teburu

A from-scratch Rust library/runtime and browser TypeScript/WASM engine that turns OOXML Excel workbooks into a lossless property graph, exposes every workbook/macro input as typed API inputs/outputs with validation and error attribution, evaluates Excel formulas, runs all layers of a sandboxed VBA runtime with host-mediated capabilities, and losslessly exports/imports/emits workbooks. **Performance (“wicked fast”) is a release-gating requirement. Complete from-scratch implementation — no wrapping or copying existing engines.** License: **AGPL-3.0-or-later**.

## Quickstart

Prerequisites: Rust 1.89+ (CI pins 1.100.1; MSRV 1.89), `cargo-nextest` for the workspace test profile, Python 3 for schema/fixture scripts, and Bun 1.4.5 for the WASM package.

```bash
# Build and test the workspace
cargo build --workspace --all-features --locked
cargo nextest run --workspace --all-features --locked --profile ci
cargo test --workspace --all-features --doc --locked

# Native CLI
cargo run --locked -p teburu-cli -- --help

# Browser TypeScript/WASM package
(cd packages/teburu-wasm && bun install --frozen-lockfile && bun run ci)

# Local aggregate gate
cargo run --locked -p xtask -- ci
```

See [CONTRIBUTING.md](CONTRIBUTING.md), [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), [crates/teburu/RUST-EMBEDDING.md](crates/teburu/RUST-EMBEDDING.md), [docs/WASM.md](docs/WASM.md), and [docs/CLI.md](docs/CLI.md).

## Planning documents

- [Product brief](docs/PRODUCT.md) and [FAQ](docs/FAQ.md) — personas, journeys, non-goals, and common questions.
- [Architecture overview](docs/ARCHITECTURE.md) — crate layers, dependency boundaries, import/emit/runtime/VBA/WASM flows, and cross-cutting invariants.
- [Architecture & delivery plan](docs/plan/README.md) — scope, license/webservice compliance, fidelity/verification contract, runtime bindings + input/capability API, all-layer VBA + sandboxed capabilities, lossless export/import, performance engineering, milestones, risks.
- [Detailed delivery checklist](docs/plan/CHECKLIST.md) — 335 phased tasks and 45 exit gates across M0–M12.
- [Accepted ADRs](docs/adr/README.md) — 26 architecture decisions covering lossless OOXML, workspace boundaries, formula/calc ABI, determinism, VBA sandbox/capabilities, AGPL, input API, export/import, performance, from-scratch engine policy, foundation-crate ownership, R1C1 front-end scope, lossless XML span patching, the VBA resumable AST interpreter, calculation semantics, runtime sessions/bindings, and VBA language/runtime semantics.
- [Prior art](docs/plan/PRIOR-ART.md) — Formualizer, IronCalc, OpenCalc, HyperFormula, Elixcee, WolfXL, calamine/umya, Flat OPC, and lessons used as reference/benchmark/fixtures only.
- [Wild corpus notes](docs/plan/WILD-CORPUS.md), [how to add a fixture](docs/WILD-CORPUS-HOWTO.md), and **[first fetched dataset](fixtures/wild/demo-set-1/README.md)** — 93 pinned files (2.07 MB, 9 sources) with manifest hashes, licenses/notices, and reproducible fetch script.
- [Unverified Excel/VBA parity register](docs/UNVERIFIED-PARITY.md) — behaviors implemented from specs/synthetic fixtures that still await real Excel/VBA acceptance, plus deferred-acceptance status and owner risk acceptance.
- [Synthetic conformance campaign](docs/CONFORMANCE.md) — M12-05 executed suite matrix, VBA/function inventory coverage totals, and residual-risk acceptance evidence.
- [Stress campaign](docs/STRESS.md) — M12-06 generated large/feature-rich synthetic workbook and macro-project stress results plus the curated wild-corpus parse-only/round-trip/emit matrix.
- [Project decisions, governance, and support policy](docs/GOVERNANCE.md) — AGPL §13 source offer, dependency/from-scratch policy, MSRV/versioning/support/release cadence.
- [Error and diagnostic code reference](docs/ERROR-CODES.md) — runtime/calc/OOXML/bundle/VBA/WASM error surfaces, CLI exit codes, and Excel error values.
- [Threat model and abuse cases](docs/THREAT-MODEL.md) — untrusted workbook/bundle/VBA/capability/WASM/webservice threats, mitigations, and M12-01 audit evidence.
- [Resource limits and OOM guidance](docs/RESOURCE-LIMITS.md) — per-layer defaults, torture-test evidence, and native/WASM allocation-failure host guidance.
- [Performance budgets and measurement policy](docs/PERFORMANCE.md) and [measured benchmark report](docs/benchmarks/REPORT.md) — targets, measurement plan, workloads, baselines, and profiling evidence.
- [Dependency duplicate/size review](docs/DEPENDENCIES.md) and [public API/semver guide](docs/API.md) — resolved duplicate/license review and checked-in 1.0 API snapshot/semver gate.
- [Rust API Guidelines review](docs/API-REVIEW.md) — naming, `#[non_exhaustive]`, error, trait-sealing, builder, and ownership/thread-safety review.
- [Deferred Excel/VBA acceptance pack](docs/EXCEL-ACCEPTANCE.md) — unexecuted no-repair, recalculation, fidelity, and VBA checklists for when an Excel environment becomes available.
- [Schema specifications and JSON Schemas](docs/schema/README.md): [bundle-v1](docs/schema/bundle-v1.md), [graph-v1](docs/schema/graph-v1.md), [runtime-v1](docs/schema/runtime-v1.md), [vba-v1](docs/schema/vba-v1.md), [webservice-v1](docs/schema/webservice-v1.md), plus draft 2020-12 JSON Schemas for binding manifests, input requests, and bundle export/import (validated with TypeScript codegen by `scripts/schema_check.py`).
- [Runtime/bindings/validation guide](docs/RUNTIME.md) — manifests, typed values, suspend/resume requests, validation/lints, error attribution, error-handling policy, CLI automation.
- [Lossless fidelity contract and recovery guide](docs/FIDELITY.md) — F0/F1/F2/F3 guarantees, mutation/cached-value modes, fail-closed edit matrix, fidelity report, recovery.
- [CLI guide](docs/CLI.md) — native `teburu` commands for validate/run/explain/info/emit and lossless bundle export/import with input-request automation.
- [Worksheet-function coverage dashboard](docs/functions/dashboard.md) — official Microsoft function baseline (523 entries), registry↔inventory coverage, state totals, authoring/DoD guides, and `xtask functions check`.
- [Number-format engine and function parity notes](docs/functions/FORMAT-ENGINE.md) — supported format-code scope, approximations, and function-wave parity gaps.
- [VBA documentation](docs/VBA.md) — language coverage, runtime-library and object-model inventories/dashboards (`docs/vba/`), suspend/resume, events/trust, forms/messages, VFS/network/host capabilities, protected projects, diagnostics, macro invocation, and deferred Excel VBA acceptance.
- [Benchmark report/baselines](docs/benchmarks/REPORT.md), [testkit guide](docs/TESTKIT.md), and [`xtask` automation](docs/XTASK.md) — measured performance baselines, workloads, quick/check commands, reusable test helpers, and workspace automation commands.
- [Release procedure and rollback guide](docs/RELEASE.md), [1.0 release notes](docs/RELEASE-NOTES-1.0.md), [1.0 readiness audit](docs/READINESS.md), [migration/compatibility guide](docs/MIGRATION.md), [post-1.0 roadmap](docs/ROADMAP.md), and [maintenance workflow](docs/MAINTENANCE.md) — versioning, dry-run/publish/provenance/yank rules, schema evolution, release disclosure, backlog, and maintenance cadence.
- [Native Rust embedding guide](crates/teburu/RUST-EMBEDDING.md) — long-lived runtime service, bindings/batch loops, suspend/resume workflows, VBA embedding, validation, bundles, emission, limits.
- [Example webservice wrapper](crates/teburu-webservice/README.md) — example-only HTTP/1.1 JSON wrapper around the native runtime: run/Docker instructions, request limits, endpoint summary, AGPL §13 source offer.
- [Browser TypeScript/WASM guide](docs/WASM.md) — JS/TS API classes, typed errors, host callbacks, Worker protocol/example, VBA surface, packaging/build pipeline, sizes/parity/e2e status, and AGPL notice; npm package under `packages/teburu-wasm/`.

## Current scope snapshot

- **Name / repo / license:** `teburu` · https://github.com/icepuma/teburu-dev · `AGPL-3.0-or-later` (AGPL-compatible dependencies; §13 source offer via git URL; reference webservice is example-only).
- **Targets:** native Rust in-process runtime (no native FFI) + browser TypeScript/WASM; optional CLI and example webservice wrapper.
- **Formats:** OOXML `.xlsx/.xlsm/.xltx/.xltm` (strict + transitional) for now.
- **App runtime:** declared cell/workflow inputs and outputs, typed values/forms/messages as API inputs, `InputRequired`/`provide_inputs`/resume, batch/what-if recalculation, static validation and runtime error attribution (broken refs, bad bindings, cycles, spills, error cells).
- **VBA (all layers V1–V3 in 1.0):** everything fitting the WASM model is supported — full language/runtime-library inventory, Excel object model/events, formatting/shapes/charts/sort/filter, UserForms as structured API inputs, password-protected execution with host-supplied password. OS-specific Win32/COM/ActiveX/shell/registry/UI automation stays unsupported; **files, network, environment, clipboard, and UI interactions are sandboxed/emulated via host capabilities** (virtual filesystem, host-mediated HTTP(S) transport, input/capability requests, allowlisted object factories). No auto-run, `vbaProject.bin` never rewritten.
- **From scratch:** formula engine, functions, VBA runtime, lossless OOXML patching, graph/runtime, and export/import are implemented in-house; prior-art projects are reference/benchmarks/fixture sources only.
- **Export/import only — no DB access:** lossless `WorkbookBundle` export/import as self-contained canonical JSON and streaming NDJSON/container bytes (graph + raw package parts/blobs + manifest); graph-only projection is read-only. No DB clients, storage adapters, or DDL.
- **Performance:** speed-first incremental engine, compact indexed structures, streaming I/O, compiled VBA, minimal-copy WASM, benchmark gates from M0 through M12.
- **Validation:** own validators first; synthetic fixtures for spec/docs-derived expected values; curated wild dataset (`fixtures/wild/demo-set-1/`, 93 files across 9 sources) for robustness/round-trips — not a semantic oracle; wild macros never auto-executed. Real desktop Excel/VBA acceptance is **deferred/unexecuted** and tracked in [docs/UNVERIFIED-PARITY.md](docs/UNVERIFIED-PARITY.md).
