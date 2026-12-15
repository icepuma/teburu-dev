# Stress campaign (M12-06)

**Status:** executed 2026-12-15 on the local reference machine (macOS arm64,
rustc/cargo 1.100.1, debug integration-test profile). The synthetic stress
suites and the curated wild-corpus matrix passed. This is own-validator and
fail-closed robustness evidence only; wild fixtures are never used as a
semantic oracle, wild macros are never executed, and desktop Excel/VBA
acceptance remains unexecuted (see [UNVERIFIED-PARITY.md](UNVERIFIED-PARITY.md)).

## Campaign scope

The campaign exercises the full M12-06 surface:

- **Generated large synthetic workbook** — deterministic `dense_xlsx(320, 32)`
  fixture with 10,240 populated cells and 320 formulas. Covered: own validator,
  import/F0 eligibility, deterministic graph rebuild (node/edge counts),
  workbook evaluation, runtime binding input/recalculation/validation/reset,
  JSON/NDJSON/ZIP lossless bundle export→import→blob verification→F0
  emission→canonical re-export, direct F0 emit, validator, and re-import.
- **Generated feature-rich macro project** — synthetic `.xlsm` with 24 VBA
  modules (entry macro plus 23 helper modules) and a 500-iteration macro that
  writes cells and a formula. Workbook features include styles, connections,
  custom XML, opaque future part, defined name, table with totals, comment,
  chart drawing, pivot table, list data validation, conditional formatting,
  hyperlink, merged cells, auto-filter, query table, sheet/workbook extensions,
  and an embedded `vbaProject.bin`. Covered: own validator, import, graph, VBA
  project parse/summary/compile, explicit sandboxed macro invocation, runtime
  recalculation of macro outputs, F1 emit preserving `vbaProject.bin` SHA-256,
  emitted validator, re-import/evaluation, and JSON/NDJSON/ZIP bundle
  round-trip of the edited document with canonical re-export.
- **Curated wild corpus (`demo-set-1`)** — manifest provenance/license/hash
  verification for 100 files (2,093,248 bytes, 9 sources), then every package
  fixture (99 packages) through own validator, import or typed fail-closed
  rejection, deterministic graph rebuild, evaluation, runtime
  construction/recalculation, read-only VBA parsing when present, and full
  JSON/NDJSON/ZIP bundle round-trip plus direct F0 emit, own validator, and
  re-import. The single raw `vbaProject.bin` fixture is parsed read-only with a
  typed success/failure outcome. Malformed/adversarial fixtures must fail closed
  with typed errors; **wild macros remain parse-only and are never executed**.
  Manifest policy/metadata checks are enforced by `xtask wild verify` and
  `crates/teburu-testkit/tests/wild_corpus.rs`; see
  [WILD-CORPUS-HOWTO.md](WILD-CORPUS-HOWTO.md).

Harness: `crates/teburu/tests/stress_campaign.rs` (the wild corpus is split into
12 non-ignored size-balanced partition tests so nextest runs every partition in
parallel and no test is skipped; the largest package fixture is isolated so the
Windows/coverage CI test timeout is not hit; `.config/nextest.toml` also gives
these full-pipeline partitions a 6-minute CI timeout without skipping work). Reproducible runner: `scripts/stress_campaign.sh` (also run
by the nightly `conformance-wild` job). `xtask stress check` rejects any
`#[ignore]` test attribute in `crates/` or `xtask/src/`.

## Executed stress run

Run date: 2026-12-15.

| Suite / command | Result |
|---|---|
| `cargo test --locked --all-features --package teburu --test stress_campaign -- --nocapture` | 15 passed (large dense + feature-rich macro + partition-assignment check + 12 parallel wild-corpus partitions; 0 ignored/skipped) |
| `cargo run --locked --package xtask -- wild verify` | manifest integrity/license/hash verification |
| `cargo run --locked --package xtask -- stress check` | report/manifest/harness evidence check |
| `cargo test --locked --all-features --package teburu-ooxml --test matrix_conformance` | wild parse-only/validator/F0 matrix and representative lossless edit/payload hash matrix |

Wild stress summary (`wild stress:` output):

- packages: 99 (plus 1 raw `vbaProject.bin` fixture = 100 manifest files)
- imported: 83; typed import failures (fail-closed): 16
- evaluation: 82 ok; 1 typed failure
- runtime: 82 ok; 1 typed failure
- VBA parts: 12; parsed read-only: 10; typed parse failures: 2
- raw `vbaProject.bin`: 1 parsed read-only / 0 typed failure
- bundle round-trips: all 83 imported wild packages passed JSON/NDJSON/ZIP
  export→import→blob verification→emit→canonical re-export
- direct F0 emit + validator + re-import: all 83 imported wild packages passed

The seven new [Calamine cases](../fixtures/wild/demo-set-1/README.md#demo-70) have
[explicit import checks](../crates/teburu-ooxml/tests/import.rs).
Four files import and retain the original bytes. Three stop with specific errors.

| Fixture | Reason for rejection |
|---|---|
| ds1-094 | Uppercase `FALSE` is outside the accepted Boolean values (`0`, `1`, `false`, `true`). |
| ds1-096 | Shared formula index `10000000000` exceeds the unsigned 32-bit range. |
| ds1-100 | The table has a header or totals count outside the supported range of 0 to 1. |

## Findings and dispositions

- **No open P0/P1 findings.** No product defects were found in the executed
  generated stress suites or the curated wild-corpus matrix.
- Rejected workbooks (16 typed import failures), malformed
  wild VBA projects (2 typed parse failures), and the one fixture with typed
  evaluation/runtime failures failed closed with typed errors; no panics or
  silent fallbacks occurred.
- Every successfully imported wild package passed the own structural validator,
  deterministic graph rebuild, F0 emission, re-import, and bundle round-trips.
- Wild macro payloads were parsed read-only only; no wild macro was executed.
- Earlier M12-02 fuzzing already fixed the multibyte UTF-8 `Rem` comment slice
  panic in `teburu-vba` with a regression test; the stress campaign found no
  additional issues.

## Reproduce

```sh
bash scripts/stress_campaign.sh
```

The full wild-corpus stress campaign runs every package through all three
bundle formats and canonical re-export. Its 12 size-balanced partitions are ordinary
non-ignored tests, so default `cargo nextest` runs them all with zero skipped
tests alongside the generated stress tests and existing `matrix_conformance`
wild parse-only/validator/F0 and representative lossless-edit matrices.
