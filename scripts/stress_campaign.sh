#!/usr/bin/env bash
# Runs the M12-06 stress campaign locally or in the nightly conformance job.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

cargo run --locked --package xtask -- wild verify
cargo run --locked --package xtask -- stress check
cargo test --locked --all-features --package teburu --test stress_campaign -- --nocapture
cargo test --locked --all-features --package teburu --test stress_campaign wild_corpus_full -- --ignored --nocapture
cargo test --locked --all-features --package teburu-ooxml --test matrix_conformance
