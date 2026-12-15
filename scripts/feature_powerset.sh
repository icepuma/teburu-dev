#!/usr/bin/env bash
# Feature-powerset and feature-matrix build gate.
set -euo pipefail
cd "$(dirname "$0")/.."

if ! command -v cargo-hack >/dev/null 2>&1; then
  echo "feature-powerset: error: cargo-hack is required (cargo install cargo-hack --locked)" >&2
  exit 1
fi

# Pairwise feature powerset for the facade. Function-family features are grouped
# for pair interactions; the each-feature all-targets pass below covers every
# individual family feature.
cargo hack check -p teburu --feature-powerset --depth 2 --locked \
  --group-features logical,math,text,date,lookup,array,lambda,statistical,financial,engineering,database,cube,web
cargo hack check -p teburu --each-feature --all-targets --locked
# Pairwise powerset for the WASM facade on the wasm32 target.
cargo hack check -p teburu-wasm --feature-powerset --depth 2 --locked --target wasm32-unknown-unknown
# Every individual feature and all-features for the remaining feature-bearing
# workspace crates (including all targets).
cargo hack check -p teburu-calc -p teburu-functions -p teburu-runtime -p teburu-vba -p teburu-wire \
  --each-feature --all-targets --locked
