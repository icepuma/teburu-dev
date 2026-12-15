#!/usr/bin/env bash
# Public API / semver gate.
#
# Records a deterministic `cargo public-api` snapshot (uploaded as a CI
# artifact for reviewers) and verifies it against the checked-in 1.0 API
# snapshot `docs/api/public-api-1.0.0.txt` (set PUBLIC_API_UPDATE=1 to refresh
# intentionally). Once a `v*` release tag exists, also runs
# `cargo-semver-checks` against that tag. Pre-1.0 (no tag yet) the tag-based
# comparison is skipped with an explicit message instead of silently passing a
# missing baseline.
set -euo pipefail

out_dir="${PUBLIC_API_DIR:-target/public-api}"
baseline="${PUBLIC_API_BASELINE:-docs/api/public-api-1.0.0.txt}"
toolchain="${PUBLIC_API_TOOLCHAIN:-nightly}"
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
  cargo "+$toolchain" public-api --all-features --simplified -p "$crate" >> "$out_dir/public-api.txt"
done
echo "semver gate: wrote public API snapshot to $out_dir/public-api.txt"

if [[ "${PUBLIC_API_UPDATE:-0}" == "1" ]]; then
  cp "$out_dir/public-api.txt" "$baseline"
  echo "semver gate: updated checked-in API snapshot $baseline"
elif [[ -f "$baseline" ]]; then
  if ! diff -u "$baseline" "$out_dir/public-api.txt"; then
    echo "semver gate: public API differs from $baseline; update intentionally with PUBLIC_API_UPDATE=1" >&2
    exit 1
  fi
  echo "semver gate: public API matches checked-in snapshot $baseline"
else
  echo "semver gate: baseline snapshot $baseline not found; skipping snapshot diff" >&2
fi

tag="$(git describe --tags --abbrev=0 --match 'v*' 2>/dev/null || true)"
if [[ -z "$tag" ]]; then
  echo "semver gate: no v* release baseline tag exists yet; skipping cargo-semver-checks until the first release tag"
  exit 0
fi
if ! git merge-base --is-ancestor "$tag" HEAD; then
  echo "semver gate: baseline tag $tag is not an ancestor of HEAD; skipping comparison"
  exit 0
fi
echo "semver gate: checking semver compatibility against $tag"
cargo semver-checks --workspace --baseline-rev "$tag" --exclude teburu-bench --exclude teburu-testkit --exclude teburu-cli --exclude xtask
