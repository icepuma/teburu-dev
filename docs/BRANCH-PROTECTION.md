# Branch protection, required checks, and merge queue

Repository settings cannot be stored in git, so this document records the
required configuration and the equivalent `gh` commands for maintainers. The
`main` branch is protected with a **merge queue**; all changes land through a
pull request that passes the required checks below.

## Required status check

Require **Teburu CI** from [ci.yml](../.github/workflows/ci.yml) for pull
requests and merge groups. Replace the former per-job requirements when
switching to the generated workflow. Confirm that the new check appears
on the pull request before removing the old requirements.

[Change detection](../scripts/ci_changes.py) compares the checked-out result
with its base commit. CI checks the generated files and the selection tests
on every run. The final job fails if a selected job fails, is cancelled or
is skipped. It also rejects missing results and unexpected jobs.

| Change | Additional work |
|---|---|
| Same-repository `release/vX.Y.Z` PR into main | Full suite, six native CLI packages, Cargo dry run and [release files](RELEASE.md) |
| Listed prose files and issue templates | None |
| Browser package or worker example | WASM packs, size limits, package checks and browser tests |
| Generated TypeScript schema | Browser and repository checks |
| Root README, release or governance guide, deny configuration | Repository checks |
| Coverage or WASM size baseline | Corresponding coverage or browser checks |
| CLI or example webservice source | Repository checks, native tests, MSRV, Clippy, rustdoc, coverage and feature checks |
| Semver script or public API snapshot | API and semver checks |
| Feature test script | Feature combinations and wasm32 |
| Shared Rust, build configuration, unknown paths, missing base or manual run | Full suite |

The full suite also checks nextest and doctests on Linux, macOS and Windows,
MSRV, Clippy, rustdoc, coverage, Criterion, feature combinations, wasm32,
public API and semver. Repository checks cover formatting, inventories,
dependency and license policy, fixtures, schemas and quick benchmarks.

For browser changes, [cuenv](../jobs_ci.cue) starts four pack builds,
the Node tests and repository checks in parallel. The pack jobs share a
Rust dependency cache. Only the full package job saves the cache.

Playwright downloads `wasm-full`, which includes the worker demo and browser
bundle. The size check downloads that package, the three matrix artifacts
(`wasm-core`, `wasm-functions` and `wasm-runtime`) and the repository job's
`xtask-linux-x64` executable.
These jobs use the outputs from the same workflow run. You can rerun a failed
consumer while its artifacts are available (seven days). After that, rerun
the full workflow to rebuild the artifacts.

## Applying the ruleset

Using GitHub CLI (replace `OWNER/REPO` with `icepuma/teburu-dev`):

```bash
gh api --method PUT repos/icepuma/teburu-dev/branches/main/protection \
  -f required_status_checks.strict=true \
  -f required_status_checks.contexts='["Teburu CI"]' \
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

Configure the merge queue to require the same CI check before merging; the
queue batches PRs onto the latest `main` and cancels stale runs through the
existing workflow `concurrency` groups. The repository-level workflow
permissions default to read-only (`permissions: contents: read` in each
CI job); write/OIDC permissions are granted only in the release jobs.

The repository allows only rebase merges. The [release script](../scripts/release.py)
accepts the unsigned commits that they create.

```bash
gh api --method PATCH repos/icepuma/teburu-dev \
  -F allow_rebase_merge=true -F allow_merge_commit=false -F allow_squash_merge=false
```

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
