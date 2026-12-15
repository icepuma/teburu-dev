# Synthetic conformance campaign (M12-05)

**Status:** executed 2026-12-15 on the local reference machine (macOS arm64,
rustc/cargo 1.100.1, nextest `ci` profile). All synthetic suites passed. This is
own-validator/spec-derived evidence only; real desktop Excel/VBA acceptance
remains unexecuted and unverified (see [UNVERIFIED-PARITY.md](UNVERIFIED-PARITY.md)
and [EXCEL-ACCEPTANCE.md](EXCEL-ACCEPTANCE.md)).

## Campaign scope

The campaign covers the full synthetic verification surface required by M12-05:

- every worksheet-function wave, capability-gated family, locale/culture matrix,
  closed-form accuracy/extreme-domain suite, and the 526-entry function
  inventory/disposition audit;
- semantic calculation kernels: coercion/operators, binder/IR, dependency graph,
  full/incremental/iterative calculation, dynamic references, spills, lambdas,
  number formatting, criteria, and runtime budgets;
- runtime bindings, typed values, validation/lints, input/capability/form/message
  suspend-resume workflows, session reset/what-if, and runtime/VBA wire codecs;
- VBA V1–V3 layers: language/runtime-library, project parsing/protection,
  object model and V3 metadata, events/`WithEvents`, forms/UserForms,
  VFS/network/environment/clipboard/host capabilities, resume/journal/snapshot,
  and sandbox security denials;
- lossless OOXML synthetic matrix plus curated wild-corpus parse-only/round-trip
  validators and native/WASM golden parity vectors;
- 100% explicit disposition of the VBA language, runtime-library, and
  object-model inventories (zero `not_started`), plus the function inventory
  audit (zero `not_started`).

## Executed suites

Run date: 2026-12-15. Integration-test function counts are shown in parentheses;
the full workspace gate also runs unit tests and doctests.

| Area | Suites / commands | Coverage focus |
|---|---|---|
| Function waves | `teburu-calc/tests/functions_wave.rs` (59), `functions_wave1.rs` (35), `functions_more.rs` (17), `functions.rs` (25), `functions_database.rs` (16), `functions_financial.rs` (68), `functions_engineering.rs` (27), `functions_statistical.rs` (32), `functions_distributions.rs` (48), `functions_math_completion.rs` (29), `functions_ets.rs` (25), `functions_dynamic_completion.rs` (28), `functions_text_completion.rs` (25), `functions_regex_text.rs` (27) | Wave-by-wave function semantics, edge/error/omitted/array cases, new preview and completion families |
| Accuracy, locale, capability | `functions_accuracy.rs` (12), `functions_accuracy_completion.rs` (15), `functions_locale.rs` (15), `functions_locale_matrix.rs` (21), `functions_capability.rs` (21), `functions_inventory.rs` (7), `format_engine.rs` (19) | Independent identities/tolerances, extreme/domain fixtures, deterministic repeats, locale matrix, capability mocks, registry/inventory metadata |
| Semantic kernels | `teburu-calc/tests/{engine,binder,dynamic,spills,iterative,incremental,graph_overlay,ir_memory}.rs` (133) | Coercion/operators, bind/IR, dependency graph, full/incremental/iterative recalc, dynamic refs, spills, overlays, memory proxies |
| Runtime diagnostics/protocol | `teburu-runtime/tests/{runtime_session,requests_workflows,validation_lints,incremental_bindings,binding_value,fuzz_smoke}.rs` (97), `teburu-wire/tests/{runtime_wire,vba_wire}.rs`, `teburu/tests/{runtime_facade,e2e_scenarios}.rs`, `teburu-testkit/tests/scenarios.rs` | Typed bindings, validation/lints/error attribution, input/capability requests and resume, form/message outputs, wire codecs, end-to-end scenarios |
| VBA V1 language/runtime | `teburu-vba/tests/{vba_language,runtime_smoke,vba_runtime_gaps,project_roundtrip,vba_protection}.rs` (141) | Parser/AST, types/coercion/rounding, arrays/ByRef/classes/errors, runtime library, CFB/MS-OVBA parsing, protected-project handling |
| VBA V2/V3 object model/events | `teburu-vba/tests/{vba_object_model,vba_object_model_v3,vba_events,runtime_integration}.rs` (112) | Object-model bridge, V3 formatting/validation/CF/comments/tables/names/sort/filter/shapes/charts metadata, events, host fail-closed behavior, facade/wire integration |
| VBA sandbox capabilities | `teburu-vba/tests/{vba_capabilities,vba_security,vba_vfs,vba_network,vba_resume}.rs` (80) | Typed input/capability requests, VFS/network/clipboard/environment/host factories, SSRF/allowlist/quotas, sandbox denials, suspend/resume/snapshot |
| VBA inventory/coverage gate | `teburu-vba/tests/vba_coverage.rs` (30), `vba-inventory check`, `xtask conformance check` | 100% inventory disposition, dashboard freshness, deterministic audit sample, parity-register cross-check |
| Lossless OOXML/wild corpus | `teburu-ooxml/tests/matrix_conformance.rs` (6), `teburu-testkit/tests/wild_corpus.rs`, `teburu/tests/e2e_scenarios.rs` (10), `xtask export-roundtrip` | Synthetic strict/transitional matrix, wild parse-only/fail-closed behavior, bundle round-trips, F0 emission |
| Native/WASM parity | `teburu-wasm/tests/parity_golden.rs`, `packages/teburu-wasm/scripts/{smoke.test.ts,worker-smoke.test.ts,browser-e2e.test.ts}` | Golden graph/recalc/edit/emit/bundle/runtime/VBA results and new math/ETS kernel values (1e-12 numeric tolerance) |

Full workspace gate executed:

```sh
cargo nextest run --workspace --all-features --locked --profile ci
# Summary [6.351s] 2111 tests run: 2111 passed, 0 skipped
cargo run --locked --package xtask -- conformance check
cargo run --locked --package xtask -- functions check
cargo run --locked --package teburu-vba --bin vba-inventory -- check
cargo test --workspace --all-features --doc --locked
```

## VBA inventory coverage

`vba-inventory summary` on 2026-12-15:

| Inventory | Total | `supported` | `input_or_capability_request` | `sandbox_blocked_by_adr` | `conformance_pending` | `not_started` |
|---|---:|---:|---:|---:|---:|---:|
| Language | 118 | 104 | 3 | 3 | 8 | **0** |
| Runtime library | 169 | 130 | 26 | 12 | 1 | **0** |
| Object model | 410 | 304 | 17 | 16 | 73 | **0** |
| **Total** | **697** | **538** | **46** | **31** | **82** | **0** |

Function inventory (`xtask functions check`): **526** catalog entries, **521**
registered, **480** `supported`, **27** `conformance_pending` (all named in the
parity register and checked by `xtask conformance check`), **16**
`capability_gated`, **3** `excluded_by_adr`, **0** `not_started`.

## Residual risk acceptance

The owner risk acceptance for all unverified/ambiguous/deferred-acceptance
items is recorded in [UNVERIFIED-PARITY.md](UNVERIFIED-PARITY.md#owner-risk-acceptance-10)
(owner `@icepuma`, 2026-12-15). The accepted residual risk is that desktop
Excel/VBA parity and no-repair acceptance remain unexecuted until an Excel
environment runs [EXCEL-ACCEPTANCE.md](EXCEL-ACCEPTANCE.md) /
[vba/excel-acceptance-vba.md](vba/excel-acceptance-vba.md); no synthetic result
is labeled Excel-validated. Per-entry limitations, tolerances, capability-mock
contracts, and `conformance_pending` reasons remain tracked in the register and
in [functions/PARITY-NOTES.md](functions/PARITY-NOTES.md).

## Reproduce

```sh
bash scripts/conformance_campaign.sh
```

For the native/WASM and browser parity portions, run the existing package
workflow in `packages/teburu-wasm` (`bun run ci` and `bun run test:e2e`) as in
the CI `wasm-package` job.
