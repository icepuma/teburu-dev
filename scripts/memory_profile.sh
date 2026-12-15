#!/usr/bin/env bash
# External peak-RSS profiling for 1M-cell sparse/dense workbook models.
set -euo pipefail
cd "$(dirname "$0")/.."
kind="${1:-dense}"
if [[ "$(uname -s)" == "Darwin" ]]; then
  /usr/bin/time -l cargo run --locked --profile bench -p teburu --example memory_profile -- "$kind"
else
  /usr/bin/time -v cargo run --locked --profile bench -p teburu --example memory_profile -- "$kind"
fi
