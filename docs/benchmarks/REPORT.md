# Teburu performance baseline report

**Status:** measured baseline recorded 2026-12-15 on the local reference machine;
optimization follow-ups remain tracked by `M6-19`/`M12-08` (performance remains
release-gating per ADR-0012). This report and
[`baseline.json`](./baseline.json) are generated from the checked-in harness;
timings are machine-specific and are not absolute claims about other hardware.

## Measurement setup

- **Harness:** `teburu-bench` deterministic std-time harness (no `unsafe`,
  `Instant` with warmup + multiple samples, median/min/p95 aggregation) invoked
  through `xtask bench`; Criterion 0.8.2 benches live in
  `crates/teburu-bench/benches/criterion_benches.rs`.
- **Measured command (full + quick baseline capture):**
  ```bash
  cargo run --locked --profile bench --package xtask -- bench --record-baseline
  ```
  This regenerated `docs/benchmarks/baseline.json` (schema
  `teburu.bench.baseline.v1`). The baseline document embeds machine metadata
  (macOS arm64, 12 logical CPUs, profile `release/bench`, package version
  `0.1.0`) and a generation note; it contains separate `quick` and `full`
  profiles with per-workload deterministic sanity digests and noise-aware
  thresholds.
- **Toolchain:** rustc/cargo 1.100.1 (`stable-aarch64-apple-darwin`), bench
  profile (`lto = "thin"`, `codegen-units = 1`), macOS (`darwin`/`aarch64`).
- **Smoke/regression gate:**
  ```bash
  cargo run --locked --package xtask -- bench --list
  cargo run --locked --package xtask -- bench --quick --output /tmp/bench.json
  cargo run --locked --package xtask -- bench --quick --check
  ```
  `--check` verifies deterministic sanity digests and compares median/p95
  against generous noise-aware thresholds in `baseline.json` (quick:
  `max(baseline * 15 + 100 ms, baseline + 1 ms)`; full:
  `max(baseline * 6 + 50 ms, baseline + 1 ms)`). Thresholds deliberately tolerate
  debug-profile CI runs and normal noise; catastrophic regressions and sanity
  drift still fail. Deterministic sanity checks carry the correctness gate.
- **Criterion smoke/full:**
  ```bash
  cargo bench --locked -p teburu-bench --bench criterion_benches -- --test
  cargo bench --locked -p teburu-bench --bench criterion_benches
  ```
- **WASM package size command:**
  ```bash
  cargo run --locked --package xtask -- wasm size [--json] [--check] [--record-baseline]
  ```
  Scans `packages/teburu-wasm/pkg` and `pkg-*` directories, measuring raw wasm,
  gzip/brotli via `gzip -9 -c` / `brotli -q 11 -c`, and JS/d.ts sizes. `--check`
  enforces the 5% + 32 KiB regression allowance and configured raw/gzip budgets
  in [`wasm-sizes.json`](./wasm-sizes.json); `--record-baseline` refreshes
  measured values while preserving budgets/tolerance.

## Memory/allocation tracking limitation

Workspace crates forbid `unsafe`, which rules out a custom counting
`GlobalAlloc`. This baseline therefore reports **structural memory proxies**
and payload sizes rather than allocator counters or peak RSS:

- imported workbook model proxies use the sum of
  `SheetData::memory_estimate_bytes()` (sparse map + cell storage estimate);
- bound IR proxies use `BoundFormula::memory_estimate_bytes()` (recursive inline +
  heap structural estimate) plus model estimate; `size_of::<BoundFormula>()` is
  also reported;
- bundles/artifacts report actual input/output byte sizes and content-addressed
  blob sizes;
- `runtime`/`vba` notes include structural estimates for chains/iterations.

Peak RSS / allocator profiling and 1M-cell dense memory measurement remain
follow-ups (can be done with external profiling tools without `unsafe`).

## Selected measured results (profile `release/bench`)

All 45 workloads and full sample metadata are in
[`baseline.json`](./baseline.json). Throughput uses the larger of input/output
payload bytes where applicable.

| Workload | Quick median | Full median | Full p95 | Size / proxy notes |
|---|---:|---:|---:|---|
| `ooxml.import_dense` | 0.172 ms | 0.638 ms | 0.723 ms | 5,641 B xlsx, 1,400 cells, model proxy 185 KB; ~10 MiB/s |
| `ooxml.import_sparse` | 0.041 ms | 0.026 ms | 0.026 ms | 1,665 B xlsx with `A1` + `XFD1048576`; model proxy 384 B |
| `ooxml.import_table` | 0.114 ms | 0.219 ms | 0.236 ms | table + defined name; model proxy 62.6 KB |
| `ooxml.graph_build` | 0.504 ms | 2.14 ms | 2.24 ms | on imported dense full workbook (5,641 B input) |
| `ooxml.emit_f0` | 0.003 ms | 0.0047 ms | 0.0054 ms | byte-identical pass-through, ~1.1 GiB/s |
| `ooxml.patch_emit` | 0.172 ms | 0.742 ms | 0.829 ms | scalar edit + surgical patch+emit on full dense |
| `ooxml.xml_scan` | 0.033 ms | 0.112 ms | 0.126 ms | worksheet XML tokenization via own lossless scanner; ~257 MiB/s full |
| `ooxml.large_dense_import` | 1.49 ms | 4.56 ms | 4.81 ms | 2,500 / 10,000 cells; 10.5 KB / 34.8 KB archive; ~7.3 MiB/s full; model proxy 422 KB / 1.69 MB |
| `ooxml.large_sparse_import` | 0.212 ms | 1.25 ms | 1.27 ms | 257 / 2,049 scattered cells over XFD1048576 bounds; 4.9 KB / 25.6 KB archive; model proxy 43 KB / 344 KB |
| `ooxml.large_dense_xml_scan` | 0.304 ms | 1.05 ms | 1.27 ms | 71 KB / 290 KB worksheet XML from large dense archive; ~265 MiB/s full; token proxy 3x input |
| `ooxml.large_dense_emit_f0` | 0.0094 ms | 0.0276 ms | 0.0306 ms | O(1) byte-identical pass-through of 10.5 KB / 34.8 KB archive; ~1.2 GiB/s full |
| `ooxml.large_dense_patch_emit` | 1.92 ms | 7.77 ms | 7.96 ms | scalar edit + surgical patch+emit on 2,500 / 10,000 cells |
| `wild.demo_import_graph_emit` | 26.55 ms | 38.33 ms | 40.05 ms | 8 (quick) / 24 (full) selected demo-set-1 demo files ≤64 KB; parse-only |
| `wild.large_demo_import_emit` | 101.93 ms | 157.85 ms | 159.57 ms | 3 (quick) / 8 (full) largest demo-set-1 demo fixtures; 258.7 KB / 450.3 KB total; parse-only |
| `wild.large_demo_xml_scan` | 2.26 ms | 2.98 ms | 3.36 ms | 11 / 23 wild worksheet XML parts; 857 KB / 1.31 MB; ~419 MiB/s full |
| `formula.parse` | 0.026 ms | 0.026 ms | 0.059 ms | 30 representative formula texts, ~30 MiB/s |
| `formula.bind_ir` | 0.151 ms | 1.007 ms | 1.20 ms | 300 / 1,800 formulas; IR+model proxy 211 KB / 1.27 MB |
| `formula.ir_memory` | 0.161 ms | 0.927 ms | 1.09 ms | bind + recursive `BoundFormula::memory_estimate_bytes`; 1,541 B/formula avg (2 KiB budget; `size_of`=360 B) |
| `formula.ir_intern` | 0.293 ms | 1.89 ms | 2.03 ms | extract/intern reference, name, function, operator keys; 900→302 unique quick (2.98×), 5,400→1,802 full (3.00×) |
| `calc.dependency_graph` | 0.138 ms | 0.839 ms | 0.893 ms | 300 / 1,800 formula chain |
| `calc.full_recalc_dag` | 1.19 ms | 6.87 ms | 8.19 ms | 600 / 4,000 independent simple formulas (~1.72 µs/formula full; ~8.0× faster total) |
| `calc.lookup_criteria` | 0.28 ms | 54.36 ms | 55.26 ms | 300 / 50,000 rows, 5 lookup/criteria formulas (direct 50k measurement) |
| `calc.spill` | 0.15 ms | 1.26 ms | 1.29 ms | 8x8 / 32x32 `SEQUENCE` spill |
| `calc.iterative` | 0.104 ms | 0.1 ms | 0.111 ms | 40 / 120 iteration cap, converged |
| `calc.dynamic_refs` | 0.469 ms | 0.462 ms | 0.535 ms | `INDIRECT` + `OFFSET` |
| `calc.array_lambda` | 0.122 ms | 0.259 ms | 0.296 ms | `SUM(MAP(SEQUENCE(n),LAMBDA))`, n=200/1200 |
| `calc.incremental_single_edit` | 0.494 ms | 3.39 ms | 3.52 ms | 800 / 5,000 formula sheet, edit A1 evaluates 1 cell (dirty subgraph) |
| `runtime.input_loop` | 0.086 ms | 0.456 ms | 0.475 ms | warm set_input→recalc→read_output, 24 / 120-chain |
| `runtime.reset_loop` | 1.01 ms | 3.52 ms | 3.67 ms | add reset each iteration |
| `runtime.many_sessions` | 5.66 ms | 112.25 ms | 158.78 ms | 4 / 24 fresh sessions from xlsx bytes (per batch iteration) |
| `bundle.json_export` | 1.30 ms | 7.58 ms | 7.81 ms | 102.6 KB / 583.4 KB canonical JSON; effective output ~77 MB/s full |
| `bundle.json_import` | 1.25 ms | 7.89 ms | 8.09 ms | 102.6 KB / 583.4 KB; ~70 MiB/s |
| `bundle.ndjson_export` | 1.19 ms | 7.41 ms | 7.54 ms | 99.3 KB / 574.4 KB tables+blobs |
| `bundle.ndjson_import` | 1.44 ms | 8.51 ms | 8.68 ms | ~64 MiB/s |
| `bundle.zip_export` | 1.57 ms | 9.94 ms | 10.19 ms | deterministic ZIP container |
| `bundle.zip_import` | 1.43 ms | 8.89 ms | 9.23 ms | ~14 MiB/s |
| `bundle.graph_only_export` | 0.821 ms | 5.02 ms | 5.13 ms | 73.6 KB / 447.2 KB graph-only JSON |
| `wire.blob_codec` | 0.061 ms | 0.467 ms | 0.54 ms | 64 KiB / 512 KiB Base64 round-trip + SHA-256; ~1 GiB/s |
| `wire.json_canonical` | 0.089 ms | 0.706 ms | 0.791 ms | 12.8 KB / 98.9 KB parse+canonical |
| `vba.parse_project` | 0.021 ms | 0.054 ms | 0.061 ms | 4 / 12 modules, 5–8 KB vbaProject.bin; ~145 MiB/s |
| `vba.compile_program` | 0.029 ms | 0.089 ms | 0.139 ms | compile parsed modules to `Program` |
| `vba.call` | 0.00047 ms | 0.00051 ms | 0.0064 ms | `Add(2,3)` (precompiled, persistent interpreter) |
| `vba.loop` | 0.296 ms | 2.87 ms | 3.00 ms | 1,200 / 12,000 iterations `LoopSum` under always-on fuel metering |
| `vba.range_read_write` | 6.70 ms | 64.80 ms | 65.40 ms | 30 / 300 `Range("A1").Value = i` writes via runtime host |
| `vba.input_resume` | 0.0056 ms | 0.0054 ms | 0.0064 ms | InputBox suspend→provide→resume with fresh session |

## Browser/WASM baseline

`packages/teburu-wasm/scripts/browser-bench.ts` measured the built speed
package in headless Chrome via Playwright on the same reference machine
(3 iterations, baseline in [`browser-baseline.json`](./browser-baseline.json),
schema `teburu.browser-bench.v1`). Cold init was 37.7 ms on the main thread and
24.3 ms in a Worker; the measured import/graph/recalc/F0-emit bundle JSON
export/import, runtime input loop/validate/input-resume, VBA prompt/form/VFS
operations were all ≤1.6 ms median. Worker load/graph/recalc/emit were ≤0.7 ms
median, Worker bundle round-trip was 1.6 ms, and Worker runtime create→input→run
was 2.7 ms median. `--check` enforces the recorded noise-aware thresholds
(`max(baseline * 5 + 25 ms, baseline + 10 ms)`); the nightly workflow runs it
against an installed Chromium. JS heap proxies are recorded where
`performance.memory` is exposed.

## Comparison against `docs/PERFORMANCE.md` targets

External published numbers from `docs/plan/PRIOR-ART.md` are **not measured
locally** and are listed only as labeled external context: Formualizer publicly
claims 1M formulas in 0.26 s after load (2.58 s load) and ~48 ms single-input
incremental recalc; Elixcee/WolfXL publish aggressive xlsx I/O claims. No
external engine was run here; workloads/features/sizes differ and are not
apples-to-apples.

| Budget area | Target | Measured local baseline | Assessment / follow-up |
|---|---|---|---|
| Interactive runtime latency | median ≤10 ms, p95 ≤25 ms warm setInputs→recalc→readOutputs on typical ≤50k-cell model | 0.086 ms quick / 0.457 ms full median, p95 0.475 ms on 24/120-chain synthetic runtime | **Met on tested synthetic flow** (smaller than 50k-cell typical model; add larger realistic runtime workload). |
| Dirty-subgraph work | single edit ≤5 ms median, ≥90% fewer evaluated cells than full, 100k-formula sheet | 0.494 ms quick / 3.392 ms full; 1 evaluated cell of 800/5,000 (>99.8% reduction) | **Met on 5k formula sheet; 100k size still unmeasured.** |
| Import/graph build | ≤100 ms per MB (≈10 MB/s) no whole-archive re-parse | small dense import ~10 MiB/s full; large dense (10k cells, 34.8 KB) import ~7.3 MiB/s full (4.56 ms); large sparse import ~19.5 MiB/s; graph build alone ~2.45 MiB/s; wild large import+graph+emit ~2.72 MiB/s | **Small dense import met; large dense import ~27% below target, graph projection/wild combined remain below target.** Large workloads are now tracked (10k cells, 290 KB XML, 450 KB wild); 1–5 MB scale and graph caching/optimization remain follow-ups. |
| F0 pristine emission | O(1) pass-through, ≤1 ms overhead | 0.0047 ms full (~1.1 GiB/s), byte-identical | **Met.** |
| Lossless patched emission | ≤15 ms typical, only dirty parts | 0.746 ms small dense; 7.77 ms full large dense (10k cells, 34.8 KB) | **Met on measured sizes**; scaling beyond 10k cells still to measure. |
| 1M-cell memory | sparse ≤32 MiB; dense ≤256 MiB peak | sparse extreme-dimension model proxy 384 B; large sparse 2,049 cells over XFD1048576 = 344 KB proxy; dense 1,400 cells = 185 KB (~132 B/cell); large dense 10,000 cells = 1.69 MB (~169 B/cell structural estimate); lazy `PartStore` metadata for sparse fixture stays < archive+32 KB | **Not directly measured at 1M cells** (no allocator/RSS tracking; structural proxy only). Sparse dimensions remain independent of declared bounds; add external RSS/massif profiling + 1M-cell generated workload. |
| Bundle codecs | canonical JSON/NDJSON ≥50 MB/s export, ≥30 MB/s import on 10 MB scale | JSON export ~77 MB/s output, import 70 MiB/s; NDJSON ~78 MB/s export, 64 MiB/s import; ZIP export/import ~14 MiB/s; blob codec ~1 GiB/s | **JSON/NDJSON thresholds met on 0.1–0.6 MB artifacts**; ZIP/container and 10 MB scale still to verify/optimize. |
| Formula eval throughput | dense DAG 100k simple formulas ≤100 ms cold full recalc | 4,000 simple formulas 6.87 ms (~1.72 µs/formula; projected ~172 ms for 100k) | **Improved ~8.0× total (55.05 ms → 6.87 ms), deviation now ~1.7×.** Reused `BindOptions`, indexed prebound IR, scalar-reference fast path, removed redundant trace/evaluated-set work, and switched content IDs to shared `Arc<str>` with pointer-equality short-circuiting to eliminate per-cell ID allocations/comparisons; compiled IR/bytecode or a simple-formula fast path remains for 100k (M6-19/M12-08). |
| Function hot paths | lookup/criteria 50k rows ≤25 ms typical, no O(n²) scans | 50,000 rows 54.36 ms (~1.09 µs/row; ~1.32× faster than the first 50k measurement) | **Deviation (~2.2×).** Value-range fast paths, owned-array conversion, allocation-free ASCII criteria matching, deduplicated trace precedents, and reference-scanning XLOOKUP/MATCH cut 50k rows from 71.90 ms to 54.36 ms; direct reference scanning for SUMIF/SUMIFS/COUNTIF and range reuse remain (M6-19/M12-08). |
| VBA parse/call/loop | parse ≤1 MB ≤20 ms; 100k loop statements ≤50 ms; metering ≤2× unmetered | parse 145 MiB/s (1 MB projected ~7 ms); call 0.5 µs; 12k loop 2.87 ms (100k projected ~24 ms); always-on fuel metering exists (no unmetered mode to ratio) | **Parse/loop targets met by projection on tested sizes**; range writes 0.22 ms/write are a hot spot; add unmetered comparison/optimization if metering ratio required. |
| VBA suspension/resume | ≤5 ms overhead per small interaction, bounded state | 0.0056 ms per resume round-trip | **Met;** replay/journal memory bounds covered by tests/design. |
| WASM size | calibrated feature-pack baseline in `wasm-sizes.json`; original M0 targets core raw ≤2 MB/gzip ≤800 KB; full+VBA raw ≤8 MB/gzip ≤3 MB | built speed packs (wasm-pack 0.15.0 + wasm-opt `-O3`): `pkg` full raw 8,709,458 B / gzip 3,126,896 B / brotli 2,043,939 B / JS 146,316 B / d.ts 32,601 B; `pkg-core` 3,814,131 / 1,372,466 / 882,611 B; `pkg-functions` 4,850,019 / 1,720,627 / 1,109,804 B; `pkg-runtime` 6,753,566 / 2,344,748 / 1,484,062 B; `bun pm pack` tgz ~3.18 MB | **Deviations justified:** full pack ~8.9% over original 8 MB raw / ~4.2% over 3 MB gzip (hard budget 9.2 MB/3.32 MB); core pack above original 2 MB/800 KB target (hard budget 4.05 MB/1.48 MB). Feature splitting saves 4.90 MB raw vs full; `xtask wasm size --check` enforces 5% + 32 KiB regression + budgets in CI; further trimming remains follow-up. |
| Browser load/startup & timings | ≤200 ms cold instantiate+import small workbook; browser timing harness | cold init 37.7 ms main / 24.3 ms Worker; import/graph/recalc/emit/runtime/VBA/Worker metrics recorded in `browser-baseline.json` (all ≤2.7 ms median except cold init) | **Met on the tested fixture.** `--check` enforces M0 budgets (cold init ≤200 ms median main/Worker; runtime input loop p95 ≤50 ms) plus noise-aware regression limits; real larger-model browser profiling remains a follow-up. |
| Fuel/limits | deterministic typed exhaustion, never hang/panic | All budget tests pass (calc/runtime/VBA); benchmark loops run under deterministic fuel | **Met.** |

### Notable deviations and follow-ups

1. **100k-formula full recalculation and 50k lookup/criteria miss targets**
   (see rows above), though full recalc improved ~8.0× total (55.05 ms → 6.87 ms
   for 4,000 formulas, projected ~172 ms for 100k) and lookup/criteria now has
   a direct 50,000-row measurement of 54.36 ms (down from 71.90 ms after
   reference-scanning XLOOKUP/MATCH). Keep `M6-19`/`M12-08` open; priorities:
   compiled formula IR/simple-formula fast path and direct reference scanning
   for SUMIF/SUMIFS/COUNTIF plus range reuse.
2. **Graph build throughput** on synthetic fixtures is ~2.5 MiB/s vs ~10 MB/s
   import target. Projection rebuild from scratch is the main cost; incremental
   graph/range indexing work should be measured on 1–5 MB workbooks.
3. **Memory tracking** is structural-proxy only due to `forbid(unsafe_code)`;
   add external RSS/heap profiler evidence and 1M-cell workloads.
4. **Large-workload coverage** now includes 10k-cell dense import/XML scan/F0/patch emit, 2,049-cell sparse-over-huge-bounds import, and largest wild demo import/XML-scan/emit; 1–5 MB workbook scale and external RSS profiling remain follow-ups.
5. **WASM feature packs/browser timings**: per-feature-pack builds
   (core/functions/runtime/full), the size baseline/gate, and browser/Worker
   latency/memory benchmarks are recorded in `docs/benchmarks/wasm-sizes.json`
   and `docs/benchmarks/browser-baseline.json`; CI builds all four packs and runs
   `xtask wasm size --check`, and nightly enforces browser budgets. See the
   updated WASM size and browser rows above for calibrated budgets and remaining
   trimming follow-ups.

No benchmark numbers in this report are claimed for desktop Excel or other
hardware; wild-corpus timings are robustness-only and never a semantic oracle.
