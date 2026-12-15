#!/usr/bin/env bash
# Public API / semver gate.
#
# Always records a deterministic `cargo public-api` snapshot (uploaded as a CI
# artifact for reviewers). Once a `v*` release tag exists, also runs
# `cargo-semver-checks` against that baseline. Pre-1.0 (no tag yet) the semver
# comparison is skipped with an explicit message instead of silently passing a
# missing baseline.
set -euo pipefail

out_dir="${PUBLIC_API_DIR:-target/public-api}"
mkdir -p "$out_dir"

crates=(
  teburu-core
  teburu-formula
  teburu-graph
  teburu-calc
  teburu-functions
  teburu-runtime
  teburu-vba
  teburu-ooxml
  teburu-wire
  teburu
)

: > "$out_dir/public-api.txt"
for crate in "${crates[@]}"; do
  echo "== $crate ==" >> "$out_dir/public-api.txt"
  cargo +nightly public-api --all-features --simplified -p "$crate" >> "$out_dir/public-api.txt"
done
echo "semver gate: wrote public API snapshot to $out_dir/public-api.txt"

tag="$(git describe --tags --abbrev=0 --match 'v*' 2>/dev/null || true)"
if [[ -z "$tag" ]]; then
  echo "semver gate: no v* release baseline tag exists yet (pre-1.0); skipping cargo-semver-checks"
  exit 0
fi
if ! git merge-base --is-ancestor "$tag" HEAD; then
  echo "semver gate: baseline tag $tag is not an ancestor of HEAD; skipping comparison"
  exit 0
fi
echo "semver gate: checking semver compatibility against $tag"
cargo semver-checks --workspace --baseline-rev "$tag" --exclude teburu-bench --exclude teburu-testkit --exclude teburu-cli --exclude xtask
