#!/usr/bin/env bash
# Runs the full synthetic conformance campaign (M12-05) locally or in CI.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

cargo run --locked --package xtask -- conformance check
cargo run --locked --package xtask -- functions check
cargo run --locked --package teburu-vba --bin vba-inventory -- check
cargo nextest run --workspace --all-features --locked --profile ci
cargo test --workspace --all-features --doc --locked
