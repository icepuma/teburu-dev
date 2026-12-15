# Performance budgets and measurement policy

**Status:** initial budgets defined; numeric baselines are **calibrations pending** the benchmark harness (M0-26/M1-23/M12-08). Performance is a **release gate** per [ADR-0012](adr/0012-performance-first.md). Until baselines are recorded, these are engineering targets—not measured claims.

## Budgets (targets on reference laptop/desktop and modern evergreen browser; WASM within stated multipliers)

| Area | Scenario | Initial target (calibrate from spikes/baselines) |
|---|---|---|
| Interactive runtime latency | warm `setInputs` → incremental recalc → `readOutputs` on a typical model (≤50k populated cells, formulas in dirty subgraph) | median ≤10 ms, p95 ≤25 ms native; WASM p95 ≤2× native |
| Dirty-subgraph work | single input edit on a 100k-formula sheet with small dependent closure | only dirty nodes evaluated; 90%+ reduction in evaluated cells vs full recalc; median ≤5 ms native |
| Import/graph build | open/import 1 MB–5 MB synthetic/wild workbook, build package/workbook/graph | ≤100 ms per MB native; no whole-archive re-parsing on unchanged parts |
| F0/pristine emission | byte-identical pass-through | O(1) package work (no re-zip); ≤1 ms overhead over read |
| Lossless patched emission | edit a small number of cells in a large sheet | only dirty parts scanned/rewritten; ≤15 ms typical, no unrelated token changes |
| 1M-cell memory | sparse 1M-row/column defined dimensions with modest populated cells; dense 1M-cell model | sparse: ≤32 MiB; dense: ≤256 MiB peak native (WASM documented separately) |
| Bundle codecs | single-file JSON/NDJSON/ZIP export & import, 10 MB workbook/blobs | ≥50 MB/s native canonical JSON/NDJSON throughput; import ≥30 MB/s; deterministic output |
| Formula eval throughput | dense DAG of 100k simple formulas | ≤100 ms cold full recalc native on reference machine (calibrated), no stack overflow/panic under limits |
| Function hot paths | lookup/criteria-heavy sheet (50k rows) | ≤25 ms typical full eval; no O(n²) scans on indexed/streamed paths |
| VBA parse/call/loop | parse synthetic project ≤1 MB; 100k simple loop statements under fuel | parse ≤20 ms; loop ≤50 ms native; deterministic fuel accounting overhead ≤2× without metering |
| VBA suspension/resume | prompt/form/capability request pause→resume | journal resume parity; ≤5 ms overhead per interaction on small states; memory bounded by snapshot/journal policy |
| WASM size | release raw/gzip/brotli per feature pack (core; full functions; runtime; runtime+VBA/forms) | calibrated after first `wasm-pack` build; core target raw ≤2 MB / gzip ≤800 KB; full+VBA target raw ≤8 MB / gzip ≤3 MB, optimize or justify deviations |
| Browser load/startup | instantiate WASM package + import a small workbook in Worker | ≤200 ms cold on modern laptop/desktop; no main-thread UI blocking |
| Fuel/limits | specified per-call fuel/array/spill/pass/regex/VBA limits | always enforced deterministically; limit exhaustion returns typed diagnostics, never hangs/panics |

WASM size profiles: speed-first (`opt-level=3`, LTO, `wasm-opt -O3`) is the default; optional size-first (`-Oz`/feature packs) trade throughput for download size. Browser measurements must note browser version/platform; native measurements note CPU/OS/toolchain and use release builds.

## Measurement infrastructure (planned/partially present)

- **Rust micro/macro benchmarks:** Criterion benches (or equivalent harness) under `xtask`/`benches` for import/graph build, formula parse/bind, dependency build, large DAG eval, lookup-heavy sheets, spills/iterative calc, JSON/NDJSON/ZIP export/import, OOXML patch/emit, VBA parse/call/loop/resume, runtime set-inputs→recalc→outputs/reset.
- **Memory/allocation tracking:** peak RSS or allocator counters in benchmark harness; sparse/dense workbook alloc benchmarks.
- **WASM/browser:** `wasm-pack`/Node/browser/Worker timing and raw/gzip/brotli sizes per feature pack; Playwright harness where available.
- **Baselines:** checked-in JSON/Markdown report with machine metadata under `docs/benchmarks/` (or CI artifacts); regression thresholds should tolerate CI noise (warmup, repeated samples, relative threshold or dedicated runner). Initial calibration (M0-26/M1-23) is still pending; add numbers to this document when measured.
- **CI:** benchmark smoke/performance-regression job skeleton (M1-15/M1-23) and release-gating M12-08 verification; deviations require documented approval.

## Profiling follow-ups already noted by implementation slices

- Function waves: criteria compilation/indexing for repeated conditional aggregates/database functions, QR/SVD regression solver for ill-conditioned matrices, asymptotic Bessel accuracy/performance, regex step/backtracking profiling, XML parser large-payload profiling, financial solver iteration counts, native/WASM numerical equality fixtures.
- Runtime/VBA: incremental dirty-subgraph wiring in `WorkbookRuntime`, snapshot/journal memory bounds, lazy module compilation, batched range I/O, host-object dispatch overhead.
- OOXML/bundle: streaming parse/part-lazy loading, token diff large-sheet thresholds, canonical JSON/base64/blob hashing hot paths.

No benchmark numbers are claimed until measured; wild-corpus timing is robustness-only and never a semantic oracle.
