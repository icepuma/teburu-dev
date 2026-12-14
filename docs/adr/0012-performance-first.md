# ADR-0012: Performance-first architecture and release-gating budgets

- **Status:** Accepted
- **Date:** 2026-12-14
- **Deciders:** Teburu project owner (@icepuma), accepted in M0
- **Related:** [docs/plan/README.md §2.9, D17](../plan/README.md) · [docs/plan/PRIOR-ART.md](../plan/PRIOR-ART.md) · [CHECKLIST.md](../plan/CHECKLIST.md) `M0-11`, `M0-26`, `M1-23`, `M5-25`, `M12`, `G0-03`

## Context

Teburu targets interactive app-embedded and browser workloads where recalculation latency, load time, memory, and WASM size determine usability. Existing Rust/WASM spreadsheet engines set high public benchmarks (for example 1M-formula load/eval and single-input incremental recalculation). Retrofitting speed after choosing whole-workbook recomputation, heap-heavy cells, or JSON-on-hot-paths would be expensive or impossible.

## Decision

**“Wicked fast” is a first-class, release-gating requirement.** Performance budgets and benchmark gates exist from M0 through M12 and block 1.0 if missed.

- **Latency-first incremental execution:** batch input changes trigger at most one recalculation; dirty-subgraph propagation touches only affected formula nodes, spills, names, and dependents; full-workbook work is avoided for interactive flows; reset/what-if reuses base snapshots.
- **Compact representations:** sparse cells in arenas/compact structs, interned symbols/ranges, dependency hyperedges with interval/range indexes, precompiled formula IR/bytecode, CSR-like graph adjacency, compiled VBA plans, no per-cell heap objects, no randomized-map iteration in hot paths.
- **Streaming and minimal-copy I/O:** streaming XML/OPC readers with zero-copy/borrowed slices where safe, raw-copy of untouched ZIP entries, surgical patching without full-sheet reserialization, streaming JSON/NDJSON codecs kept off calculation hot paths.
- **Minimal-copy WASM boundary:** opaque handles, `Uint8Array` in/out, batch APIs, generated TypeScript avoiding JSON on hot paths; speed-optimized release profile (`opt-level=3`, LTO, `codegen-units=1`, `wasm-opt -O3`) with optional size profiles/feature packs.
- **Budgets from M0:** measurable targets for input-batch→incremental-recalc→output latency, dirty-subgraph work, import/graph-build/emit throughput, 1M-cell peak memory, export/import speed, VBA parse/call/loop throughput, form/resume latency, fuel caps, WASM raw/gzip/brotli sizes per pack, and startup/load time, calibrated by M0 spikes (with public prior-art claims as external benchmark baselines).
- **Measurement and gates:** Criterion micro/macro benchmarks, `iai-callgrind` where available, allocation/memory tracking, Playwright browser/Worker benchmarks, benchmark smoke/regression checks in CI, nightly runs, and a hard M12 release gate. Complexity and expected memory are documented for hot components.

## Consequences

- Performance work is part of feature DoD, not a deferred phase; changes that regress budgets block merge/release.
- Data structures and APIs are chosen with allocation/locality in mind, and hot paths have benchmark evidence in PRs.
- Size-first or memory-first tradeoffs require explicit profiles or an ADR amendment.

## Alternatives considered

- **Optimize after correctness:** rejected; would force architectural rewrites and miss interactive targets.
- **Single generic profile for all browsers:** rejected; speed and size packages are separate profiles.
