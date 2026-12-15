# Branch protection, required checks, and merge queue

Repository settings cannot be stored in git, so this document records the
required configuration and the equivalent `gh` commands for maintainers. The
`main` branch is protected with a **merge queue**; all changes land through a
pull request that passes the required checks below.

## Required status checks

All checks come from `.github/workflows/ci.yml`:

| Check (job name in Actions) | Gate |
|---|---|
| `fmt` | rustfmt, workspace dependency rules, function/VBA/schema inventory gates |
| `nextest (ubuntu-latest)`, `nextest (macos-latest)`, `nextest (windows-latest)` | native OS test matrix |
| `bench smoke + feature packs` | benchmark smoke/sanity thresholds + facade feature-pack checks |
| `msrv (1.89.0)` | declared MSRV build/test |
| `clippy` | `clippy --all-targets --all-features -- -D warnings` |
| `docs` | rustdoc `-D warnings` |
| `wasm32 check` | `cargo check --workspace --all-features --target wasm32-unknown-unknown` |
| `wasm package (pipeline, types, node, pack, bundler)` | WASM build/typecheck/Node/pack/bundler smoke + size report |
| `cargo-deny + AGPL metadata` | license/source/advisory/duplicate checks and AGPL metadata |
| `coverage (nextest)` | coverage thresholds/ratchet (`scripts/coverage_gate.py`) |
| `feature combinations (cargo hack)` | additive feature-matrix checks |
| `public API snapshot + semver gate` | public API artifact + `cargo-semver-checks` once a `v*` baseline tag exists |
| `wild corpus integrity` | wild-corpus hashes/licenses/stray-file + synthetic fixture manifest |

Benchmark, docs, license, semver, coverage, and test gates are all required;
do not merge with skipped/neutral required checks except for documented
bot/owner bypass during an incident.

## Applying the ruleset

Using GitHub CLI (replace `OWNER/REPO` with `icepuma/teburu-dev`):

```bash
gh api --method PUT repos/icepuma/teburu-dev/branches/main/protection \
  -f required_status_checks.strict=true \
  -f required_status_checks.contexts='["fmt","nextest (ubuntu-latest)","nextest (macos-latest)","nextest (windows-latest)","bench smoke + feature packs","msrv (1.89.0)","clippy","docs","wasm32 check","wasm package (pipeline, types, node, pack, bundler)","cargo-deny + AGPL metadata","coverage (nextest)","feature combinations (cargo hack)","public API snapshot + semver gate","wild corpus integrity"]' \
  -f enforce_admins=false \
  -f required_pull_request_reviews.required_approving_review_count=0 \
  -f restrictions=null \
  -f required_linear_history=true \
  -f allow_force_pushes=false \
  -f allow_deletions=false

# Merge queue for main
gh api --method PUT repos/icepuma/teburu-dev/branches/main/merge-queue \
  || gh repo edit icepuma/teburu-dev --enable-merge-queue
```

Configure the merge queue to require the same CI checks before merging; the
queue batches PRs onto the latest `main` and cancels stale runs through the
existing workflow `concurrency` groups. The repository-level workflow
permissions default to read-only (`permissions: contents: read` in each
workflow); write/OIDC permissions are granted only in the release/npm release
jobs.

## Equivalent local gate

Run the local CI-equivalent sequence before pushing:

```bash
cargo run --locked --package xtask -- ci
```

This mirrors fmt, dependency/inventory/schema/fixture checks, clippy, nextest,
doctests, rustdoc, benchmark smoke, and export-roundtrip smoke. Coverage
(`cargo llvm-cov nextest ...` + `scripts/coverage_gate.py`), WASM/Node/browser
tests, and `cargo-deny` remain separate commands documented in
[CONTRIBUTING.md](../CONTRIBUTING.md), [COVERAGE.md](COVERAGE.md),
[WASM.md](WASM.md), and [RELEASE.md](RELEASE.md).
