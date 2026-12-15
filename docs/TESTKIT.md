# Testkit and fixture infrastructure (M1-19 / M1-20 / M5-24)

`teburu-testkit` is a dev-only workspace crate used by tests, `xtask`, and
benchmarks. Shipped crates never depend on it; `teburu` depends on it only as a
`[dev-dependency]`, and the testkit itself depends on lower-level crates
(`teburu-core`, `teburu-formula`, `teburu-graph`, `teburu-calc`,
`teburu-runtime`, `teburu-vba`, `teburu-ooxml`, `teburu-wire`) — never on the
`teburu` facade — so there are no dependency cycles. Dependency direction is
enforced by `cargo run --locked --package xtask -- deps check`.

## Modules and public APIs

| Module | What it provides |
|---|---|
| `calc` | `FormulaFixture` synthetic formula/workbook builder (`with_number`, `with_text`, `with_bool`, `with_error`, `with_formula`, `with_defined_name`, `with_calc_settings`, `with_iterative`, `with_environment`, `with_limits`, `with_options`), `FormulaOutcome` (retains workbook + `WorkbookEvaluation`), `FormulaError`, `TestEnvironmentBuilder` (fake clock/RNG seed/locale/capability map/hidden/filtered rows), `assert_number`, `assert_value_eq`, `assert_text`, `assert_bool`, `assert_error`, `assert_empty`, `assert_array_shape`, `assert_array`, `assert_spilled`, `assert_spill_obstructed`, `spill_info`, `assert_dynamic_edge`, `assert_iterative`, `iterative_report`, `assert_no_diagnostics`, `assert_trace_present`, and macros `assert_formula_number!`, `assert_formula_text!`, `assert_formula_bool!`, `assert_formula_error!`. Re-exports deterministic calc/host fakes (`FakeCalcEnvironment`, `FakeHost`, `MockHost` helpers). |
| `host` | Deterministic runtime host/input-provider helpers reusing `teburu_runtime::MockHost`: `fake_host`, `host_with_input`, `host_with_environment_and_vfs`, plus host/request/value re-exports. |
| `fixtures` | `FixtureMetadata` (`teburu.fixture-metadata.v1`) strict JSON loader/verifier (byte size + SHA-256), `workspace_root()`, `fixtures_dir()`, traversal-safe `locate_fixture()`/`read_fixture()`, golden assertions `assert_golden_number`, `assert_golden_value`, `assert_golden_sha256`. |
| `ooxml` | Deterministic synthetic/invalid OOXML builder re-exports from `teburu-ooxml::fixtures` plus `minimal_xlsx()` and `workbook_with_cells(values, formulas)`. |
| `vba` | Deterministic VBA project/form builders re-exported from `teburu-vba::fixture` plus `build_vba_project(name, modules)`, `minimal_vba_project()`, `sample_form_designer(caption, control)`; module/project fixtures are never executed by these helpers. |
| `workloads` | Shared deterministic benchmark generators: `dense_xlsx`, `sparse_xlsx`, `table_xlsx`, `linear_formula_workbook`, `chain_formula_workbook`, `lookup_criteria_workbook`, `spill_workbook`, `dynamic_ref_workbook`, `iterative_workbook`, `formula_samples`, `vba_benchmark_module`. Used by `teburu-bench`, Criterion benches, and `xtask bench`. |
| `wild` | Existing manifest model/loader/integrity verifier for `fixtures/wild/demo-set-1/` (`WildManifest`, `WildCorpus::verify`, `load_demo_set_1`), plus screening/quarantine metadata: `SCREENING_CHECKLIST` (`SC-01`..`SC-08`), `quarantine_policy()`, `quarantine_entries()`, `quarantine_entry_for()`, `screening_summary()`, `QuarantineEntry`, `ScreeningSummary`. |
| `acceptance` / `scenarios` | Deferred Excel acceptance pack (always marked unexecuted/not Excel-validated) and five deterministic end-to-end scenario catalogs. |

### Calc testkit example

```rust
use teburu_testkit::calc::{
    FormulaFixture, TestEnvironmentBuilder, assert_number, assert_spilled,
};
use teburu_testkit::assert_formula_number;

fn main() -> Result<(), teburu_testkit::calc::FormulaError> {
    let fixture = FormulaFixture::new()
        .with_number("A1", 2.0)?
        .with_number("A2", 3.5)?
        .with_formula("A3", "=A1*A2")?;
    assert_formula_number!(fixture, "=SUM(A1:A2)", 5.5);

    let deterministic = fixture.with_environment(
        TestEnvironmentBuilder::new()
            .with_seed(42)
            .with_locale(teburu_calc::Locale::de_de())
            .with_capability("MODE", "prod")
            .build(),
    );
    let value = deterministic.evaluate_formula("=RAND()")?.value;
    assert_number(&value, 0.0, 1.0);

    let spill = FormulaFixture::new().with_formula("A1", "=SEQUENCE(2,3)")?;
    let outcome = spill.evaluate()?;
    assert_spilled(&outcome, "Sheet1", "A1", 2, 3);
    Ok(())
}
```

Trace/spill/dynamic/iterative assertions operate on `FormulaOutcome`:
`assert_spilled(&outcome, "Sheet1", "A1", rows, cols)`,
`assert_spill_obstructed(&outcome, "Sheet1", "A1", Some("B1"))`,
`assert_dynamic_edge(&outcome, "Sheet1", "C1", "INDIRECT", "Sheet1", "A2")`,
`assert_iterative(&outcome, "Sheet1", "A1", true)`,
`assert_trace_present(&outcome, "Sheet1", "A1")`, and
`assert_no_diagnostics(&outcome)`.

### Host / environment fakes

`TestEnvironmentBuilder` drives `teburu-calc`'s `MockEnvironment` (fixed clock,
seeded SplitMix64 RNG, locale, capability text map, hidden/filtered row hooks).
`teburu_testkit::host` reuses `teburu-runtime`'s `MockHost` for VFS/HTTP/
environment/clipboard/host-object/custom-capability/input-response mocks with
request allowlists enforced and no ambient I/O.

## Wild corpus infrastructure and verification (M1-19)

- Dataset: `fixtures/wild/demo-set-1/` — 100 files, 2,093,248 bytes, 9 sources,
  70 demo / 14 vba / 15 adversarial / 1 raw, manifest schema
  `teburu.wild-corpus.v1`, pinned commits/URLs/SHA-256/bytes/features/
  inspection metadata, `LICENSES/`, `README.md`, deterministic fetch script
  `fixtures/wild/fetch_demo_set_1.py`, offline verifier
  `fixtures/wild/verify_demo_set_1.py`.
- Validation layers:
  1. `cargo run --locked --package xtask -- fixtures verify` (runs the Python
     verifier offline: schema, source/license files, paths, sizes, SHA-256,
     summary counts, stray-file check).
  2. `teburu_testkit::wild` strict loader: `WildManifest::parse_*` /
     `WildCorpus::load` reject malformed JSON, bad schema/categories, unsafe
     paths, digest/size/summary mismatches, unknown sources, duplicates; tests
     in `crates/teburu-testkit/tests/wild_corpus.rs` cover all these plus
     hostile/malformed manifests without panics.
  3. `WildCorpus::verify()` hashes every fixture and license file and rejects
     stray files.
  4. Screening/quarantine metadata (`wild::screening`): mandatory checklist
     `SC-01`..`SC-08` (license/terms, provenance, size+SHA-256, PII/secrets,
     malware/macro review, archive/XML bomb screening, adversarial quarantine,
     notes/summary validation), `quarantine_policy()` statements, and
     `quarantine_entries()`/`screening_summary()` deterministic views including
     every adversarial-path fixture, macro-bearing fixture, and suspicious-name
     inspection hit. Always parse-only; `automatic_macro_execution_allowed()`
     is permanently `false`.
- Compact committed seeds vs generated fixtures: compact synthetic fixtures
  are generated at test time by `teburu-ooxml::fixtures`/`teburu-testkit`
  (`workloads`/`ooxml` builders); the wild corpus is committed (2.09 MB) with
  hashes pinned and a reproducible fetch script; external/on-demand fetch is
  represented by `WildFetchPolicy::OnDemand` and `WildRedistributionPolicy`
  metadata for future non-redistributable files. CI requires no network fetch.
- How-to: `docs/WILD-CORPUS-HOWTO.md`; governance: ADR-0010.

## Feature packs (M5-23)

The facade `teburu` exposes additive features:

- `default = ["full-functions", "runtime", "vba"]`;
- `full-functions = ["teburu-calc/family-all", "teburu-functions/family-all"]`;
- per-family features forward to both `teburu-calc` and `teburu-functions`:
  `logical`, `math`, `statistical`, `text`, `format`, `date`, `lookup`,
  `array`, `lambda`, `financial`, `engineering`, `database`, `cube`, `web`;
- `runtime` and `vba` are facade capability-pack markers (the runtime/VBA
  crates are unconditionally linked by the facade in this slice).

The root workspace declares `teburu-calc` and `teburu-functions` with
`default-features = false`, so facade features actually trim
`FunctionRegistry::with_builtins()`. `teburu-runtime`, `teburu-vba`, and
`teburu-wire` gained a minimal `full-functions` default feature
(`= ["teburu-calc/family-all"]` / forwarded `full-functions`) so standalone
uses of those crates keep the previous default registry, while the facade
inherits them with `default-features = false` from the workspace entry and
turns families on only through `teburu`'s features.

Verified commands (all pass, locked):

```bash
cargo check --locked -p teburu --lib --no-default-features --features logical
cargo check --locked -p teburu --lib --no-default-features --features "logical,math,text"
cargo check --locked -p teburu --all-features
cargo check --locked -p teburu --lib --no-default-features --features "lookup,statistical"
cargo tree -e features,no-dev -p teburu --no-default-features --features logical
```

Notes/limits:

- Registry-vs-inventory consistency is enforced by
  `cargo run --locked --package xtask -- functions check` (existing gate);
  `crates/teburu/tests/feature_packs.rs` additionally checks facade forwarding
  and default full-registry composition. Running facade tests with dev-deps
  loads `teburu-testkit` (which enables `teburu-calc/family-all` for tests), so
  trimmed builds are verified with `cargo check --lib` plus
  `cargo tree -e features,no-dev -i teburu-calc` (confirming only the requested
  family features are enabled and `family-all` is absent), or by building a
  consumer crate depending on `teburu` with `default-features = false`.
  Physical movement of built-in functions into `teburu-functions` remains the
  tracked M5-23 refactor follow-up (see `docs/functions/README.md`).
- `runtime`/`vba` facade markers do not yet remove the runtime/VBA crates
  from the dependency graph; feature-gating those modules is a follow-up.

## Running the checks

```bash
cargo run --locked --package xtask -- deps check
cargo run --locked --package xtask -- fixtures verify
cargo run --locked --package xtask -- functions check
cargo test --locked -p teburu-testkit
cargo test --locked -p teburu --test feature_packs
```
