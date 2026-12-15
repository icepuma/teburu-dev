# Teburu

> Early implementation: workspace, ADRs, nextest CI, and the first wild-corpus dataset are in place. Landed slices include core domain/workbook/package/document models, Excel formula front end/binder and calculation engine (spills, dynamic refs, incremental scheduler, iterative calc, pilot functions), deterministic property graph, canonical runtime/bundle wire codecs, semantic OOXML import plus lossless span-patching/emission and validators, lossless `WorkbookBundle` export/import (JSON/NDJSON/deterministic ZIP), typed runtime bindings/sessions/requests/validation/diagnostics, VBA project parsing/lexer/parser/interpreter/runtime-library slice, facade APIs, and native CLI. Remaining major work: full M6 function catalog/number-format engine, VBA object model/events/forms/capability bridge, WASM/TS facade, and release hardening/performance gates. License: **AGPL-3.0-or-later**.

A Rust library/runtime (native in-app embedding via Rust API and browser TypeScript/WASM) that turns OOXML Excel workbooks into a portable property graph, binds every workbook/macro input as typed API inputs/outputs with validation and error detection, evaluates Excel formulas, runs all layers of a sandboxed VBA runtime (including sandboxed file/network capabilities), losslessly exports/imports the graph/workbook bundle, and emits workbooks back without losing information. **Performance (“wicked fast”) is a release-gating requirement. Complete from-scratch implementation — no wrapping or copying existing engines.**

## Planning documents

- [Product brief](docs/PRODUCT.md) and [FAQ](docs/FAQ.md) — personas, journeys, non-goals, and common questions.
- [Architecture overview](docs/ARCHITECTURE.md) — crate layers, dependency boundaries, import/emit/runtime/VBA/WASM flows, and cross-cutting invariants.
- [Architecture & delivery plan](docs/plan/README.md) — scope, license/webservice compliance, fidelity/verification contract, runtime bindings + input/capability API, all-layer VBA + sandboxed capabilities, lossless export/import, performance engineering, milestones, risks.
- [Detailed delivery checklist](docs/plan/CHECKLIST.md) — 335 phased tasks and 45 exit gates across M0–M12.
- [Accepted ADRs](docs/adr/README.md) — 26 architecture decisions covering lossless OOXML, workspace boundaries, formula/calc ABI, determinism, VBA sandbox/capabilities, AGPL, input API, export/import, performance, from-scratch engine policy, foundation-crate ownership, R1C1 front-end scope, lossless XML span patching, the VBA resumable AST interpreter, calculation semantics, runtime sessions/bindings, and VBA language/runtime semantics.
- [Prior art](docs/plan/PRIOR-ART.md) — Formualizer, IronCalc, OpenCalc, HyperFormula, Elixcee, WolfXL, calamine/umya, Flat OPC, and lessons used as reference/benchmark/fixtures only.
- [Wild corpus notes](docs/plan/WILD-CORPUS.md), [how to add a fixture](docs/WILD-CORPUS-HOWTO.md), and **[first fetched dataset](fixtures/wild/demo-set-1/README.md)** — 93 pinned files (2.07 MB, 9 sources) with manifest hashes, licenses/notices, and reproducible fetch script.
- [Unverified Excel/VBA parity register](docs/UNVERIFIED-PARITY.md) — behaviors implemented from specs/synthetic fixtures that still await real Excel/VBA acceptance, plus deferred-acceptance status.
- [Project decisions, governance, and support policy](docs/GOVERNANCE.md) — AGPL §13 source offer, dependency/from-scratch policy, MSRV/versioning/support/release cadence.
- [Error and diagnostic code reference](docs/ERROR-CODES.md) — runtime/calc/OOXML/bundle/VBA/WASM error surfaces, CLI exit codes, and Excel error values.
- [Threat model and abuse cases](docs/THREAT-MODEL.md) — untrusted workbook/bundle/VBA/capability/WASM/webservice threats and mitigations.
- [Performance budgets and measurement policy](docs/PERFORMANCE.md) — initial targets, measurement plan, and profiling follow-ups.
- [Deferred Excel/VBA acceptance pack](docs/EXCEL-ACCEPTANCE.md) — unexecuted no-repair, recalculation, fidelity, and VBA checklists for when an Excel environment becomes available.
- [Runtime wire schemas (runtime-v1)](docs/schema/runtime-v1.md) and [VBA wire schemas (vba-v1)](docs/schema/vba-v1.md) — versioned binding manifests, input/capability request protocols, session exports, validation reports, and error explanations.
- [Runtime/bindings/validation guide](docs/RUNTIME.md) — manifests, typed values, suspend/resume requests, validation/lints, error attribution, error-handling policy, CLI automation.
- [Lossless fidelity contract and recovery guide](docs/FIDELITY.md) — F0/F1/F2/F3 guarantees, mutation/cached-value modes, fail-closed edit matrix, fidelity report, recovery.
- [CLI guide](docs/CLI.md) — native `teburu` commands for validate/run/explain/info/emit and lossless bundle export/import with input-request automation.
- [Worksheet-function coverage dashboard](docs/functions/dashboard.md) — official Microsoft function baseline (523 entries), registry↔inventory coverage, state totals, authoring/DoD guides, and `xtask functions check`.
- [Number-format engine and function parity notes](docs/functions/FORMAT-ENGINE.md) — supported format-code scope, approximations, and function-wave parity gaps.
- [VBA documentation](docs/VBA.md) — language coverage, runtime-library and object-model inventories/dashboards (`docs/vba/`), suspend/resume, events/trust, forms/messages, VFS/network/host capabilities, protected projects, diagnostics, macro invocation, and deferred Excel VBA acceptance.
- [Benchmark report/baselines](docs/benchmarks/REPORT.md) and [testkit guide](docs/TESTKIT.md) — measured performance baselines, workloads, quick/check commands, and reusable test helpers.
- [Release procedure and rollback guide](docs/RELEASE.md) and [migration/compatibility guide](docs/MIGRATION.md) — versioning, dry-run/publish/provenance/yank rules, schema evolution, and pre-1.0 migration notes.
- [Native Rust embedding guide](docs/RUST-EMBEDDING.md) — long-lived runtime service, bindings/batch loops, suspend/resume workflows, VBA embedding, validation, bundles, emission, limits.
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
- **Validation:** own validators first; synthetic fixtures for spec/docs-derived expected values; curated wild dataset (`fixtures/wild/demo-set-1/`, 63 demo / 14 VBA / 15 adversarial / 1 raw) for robustness/round-trips — not a semantic oracle; wild macros never auto-executed. Real Excel/VBA acceptance deferred and tracked.
