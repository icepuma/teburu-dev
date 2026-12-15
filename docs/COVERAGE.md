# Coverage and feature-matrix gates

Teburu enforces line coverage for critical crates through `cargo-llvm-cov` and
nextest in CI (`.github/workflows/ci.yml`, job `coverage`). The gate is
deliberately ratcheting: coverage may improve freely, but a pull request may
not drop a critical crate or the overall workspace total more than **0.5
percentage points** below the checked-in baseline or below its configured
minimum.

## Running locally

```bash
cargo llvm-cov nextest --workspace --all-features --locked \
  --lcov --output-path lcov.info
python3 scripts/coverage_gate.py --lcov lcov.info \
  --baseline docs/coverage/baseline.json
```

To refresh the baseline after reviewed coverage improvements:

```bash
python3 scripts/coverage_gate.py --lcov lcov.info \
  --baseline docs/coverage/baseline.json --update-baseline
```

The script prints a Markdown table, appends it to `$GITHUB_STEP_SUMMARY` on CI,
writes an optional `--markdown` file, and fails with a non-zero exit code when
a threshold or ratchet check fails. The LCOV report and summary are uploaded as
the `coverage-lcov` CI artifact for reviewers.

## Thresholds

Baseline measurements (2026-12-15, `--all-features`, nextest) and minimums are
stored in [`docs/coverage/baseline.json`](coverage/baseline.json):

| Scope | Baseline | Minimum |
|---|---:|---:|
| overall (excluding `teburu-bench`, `teburu-wasm`) | 80.37% | 70.0% |
| `teburu-core` | 96.65% | 95.0% |
| `teburu-functions` | 94.00% | 90.0% |
| `teburu-graph` | 88.85% | 85.0% |
| `teburu-calc` | 86.18% | 80.0% |
| `teburu-formula` | 84.80% | 80.0% |
| `teburu` | 81.85% | 75.0% |
| `teburu-ooxml` | 81.55% | 75.0% |
| `teburu-runtime` | 78.12% | 72.0% |
| `teburu-cli` | 77.85% | 70.0% |
| `teburu-wire` | 76.38% | 70.0% |
| `teburu-vba` | 73.51% | 68.0% |
| `teburu-testkit` | 73.71% | 65.0% |

`teburu-bench` is a harness crate and `teburu-wasm` is exercised by the
separate WASM/Node/browser jobs, so both are excluded from the overall line
total and critical-crate list.

## Feature combinations

CI job `feature-matrix` installs `cargo-hack` and checks additive feature
combinations so a trimmed build cannot silently break:

```bash
bash scripts/feature_powerset.sh
```

The script runs pairwise `cargo hack check --feature-powerset --depth 2` for
`teburu` and `teburu-wasm` (wasm32), plus `--each-feature --all-targets` for
`teburu-calc`, `teburu-functions`, `teburu-runtime`, `teburu-vba`, and
`teburu-wire`. `coverage_gate.py` also verifies that the threshold table above
matches `docs/coverage/baseline.json`.

The existing `bench-smoke` job additionally checks representative trimmed
facade packs (`--no-default-features --features logical`, `logical,math,text`,
and `--all-features`). When adding a feature to a published crate, add it to
this matrix and keep features additive.
