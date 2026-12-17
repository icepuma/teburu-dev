# Teburu performance baseline report

**Status:** measured baseline recorded 2026-12-15 on the local reference machine;
optimization follow-ups remain tracked by `M12-08` and `docs/ROADMAP.md` (performance remains
release-gating per ADR-0012). This report and
[`baseline.json`](./baseline.json) are generated from the checked-in harness;
timings are machine-specific and are not absolute claims about other hardware.

## Scale checks

On 2026-12-17 the [scale example](../../crates/teburu-bench/examples/scale.rs)
ran on macOS ARM64 with Rust 1.100.1 in release mode. Repeat with
`cargo run --release --locked -p teburu-bench --example scale`. These are
medians of five calls, including result destruction. Fixture and registry
construction are outside the timed sections. MB means 1,000,000 bytes.

| Workload | Median | Result |
|---|---:|---|
| Full cold calculation of 100,000 independent arithmetic formulas | 17.173 ms | Below 100 ms. Before the change the same test took 107.549 ms. |
| Edit A1 in the prepared 100,000-formula session | 0.925 ms | One formula evaluated, below 5 ms |
| Import 1,071,266 bytes, 320,000 cells | 25.562 ms | 41.91 MB/s |
| Build compact dependencies and query both directions, same workbook | 26.685 ms | 40.14 MB/s |
| Build packed property graph, read all records and query both directions | 42.656 ms | 25.11 MB/s |
| Build owned graph and access every property record, same workbook | 192.367 ms | 5.57 MB/s |
| Build owned graph, access every property record and initialize traversal indexes | 268.815 ms | 3.99 MB/s |
| Import 5,066,994 bytes, 1,500,000 cells | 123.365 ms | 41.07 MB/s |
| Build compact dependencies and query both directions, larger workbook | 141.545 ms | 35.80 MB/s |
| Build packed property graph, read all records and query both directions, larger workbook | 245.440 ms | 20.64 MB/s |
| Export 18,259,434-byte ZIP bundle | 1,595.814 ms | 11.44 MB/s |
| Import ZIP and restore 100,000 cells | 1,479.202 ms | 12.34 MB/s |

Both workbooks use one arithmetic column, nine input columns and a defined
name. The packed graph includes both adjacency indexes. It meets the
100 ms/MB target on both workbooks. The sums of the import and packed
graph medians are 68.218 ms and 368.805 ms. The corresponding limits
are 107.127 ms and 506.699 ms. The [compact graph](../PERFORMANCE.md#full-size-checks)
measures dependency queries separately.

On the smaller workbook all 352,004 nodes and 352,003 edges matched the
owned graph. Conversion to owned v1 records and comparison ran outside
the packed graph timer. Both owned builds still exceed 107.127 ms.
The previous implementation took 607.466 ms to produce records and
948.371 ms to produce records with traversal indexes.
The `ooxml.graph_build` benchmark reads the node and edge slices. The scale
example also requests the workbook node and outgoing edges in a separate
cold build to include the index cost. The ZIP rows measure compressed bytes.

The WASM build used wasm-pack 0.15.0. All four packs passed
`cargo run --locked -p xtask -- wasm size --check` with unchanged limits.

| Pack | Raw bytes | gzip bytes | Brotli bytes |
|---|---:|---:|---:|
| Core | 2,388,796 | 789,602 | 627,897 |
| Functions | 3,767,493 | 1,284,782 | 912,923 |
| Runtime | 5,050,677 | 1,659,404 | 1,146,543 |
| Full | 6,920,635 | 2,406,052 | 1,677,931 |

The previous core build measured 2,484,444 bytes raw and 781,587 bytes gzip.
The new build saves 95,648 raw bytes. Core meets the 800,000-byte gzip
goal and exceeds the raw goal by 388,796 bytes. Full meets both original
goals. The optimized core retained all 66 WASM exports. On the quote,
kernels, macro and form-macro fixtures, graphs, workbook bytes and JSON
and ZIP bundles matched the build before Binaryen optimization. No macro
was run in this comparison. Browser initialization took 20.7 ms on the
main thread and 16.6 ms in a Worker.

In a copy with function names retained, the code section measured 2,143,089
bytes. The data section measured 226,824 bytes. Grouping function body
sizes by Rust symbol prefix attributed 355,123 bytes to B-tree collections,
122,941 to slice sorting and 295,976 to Serde and serde_json. These are
estimates of code distribution. The workbook still needs those operations.
The next size work is to share implementations across more record types.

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
  `1.0.0`) and a generation note; it contains separate `quick` and `full`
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

External peak-RSS profiling is available via `scripts/memory_profile.sh`
(`crates/teburu/examples/memory_profile.rs`) using `/usr/bin/time -l` on macOS
or `/usr/bin/time -v` on Linux. Measured on the reference machine: 1,000×1,000
dense value cells = 1,000,000 cells, model proxy 104,000,048 B, **peak RSS
114,688,000 B (~109.4 MiB)**; sparse 2 cells over `XFD1048576` = model proxy
256 B, **peak RSS 9,060,352 B (~8.64 MiB)**. Both are below the 256 MiB dense
and 32 MiB sparse targets. Allocator counters remain unavailable without
`unsafe`; structural proxies remain for per-workload accounting.

## Selected measured results (profile `release/bench`)

All 45 workloads and full sample metadata are in
[`baseline.json`](./baseline.json). Throughput uses the larger of input/output
payload bytes where applicable.

| Workload | Quick median | Full median | Full p95 | Size / proxy notes |
|---|---:|---:|---:|---|
| `ooxml.import_dense` | 0.237 ms | 0.628 ms | 0.676 ms | 5,641 B xlsx, 1,400 cells, model proxy 155 KB; ~10 MiB/s |
| `ooxml.import_sparse` | 0.060 ms | 0.026 ms | 0.027 ms | 1,665 B xlsx with `A1` + `XFD1048576`; model proxy 384 B |
| `ooxml.import_table` | 0.135 ms | 0.235 ms | 0.268 ms | table + defined name; model proxy 62.6 KB |
| `ooxml.graph_build` | 0.547 ms | 2.019 ms | 2.118 ms | on imported dense full workbook (5,641 B input) |
| `ooxml.emit_f0` | 0.004 ms | 0.005 ms | 0.005 ms | byte-identical pass-through, ~1.1 GiB/s |
| `ooxml.patch_emit` | 0.198 ms | 0.757 ms | 0.802 ms | scalar edit + surgical patch+emit on full dense |
| `ooxml.xml_scan` | 0.033 ms | 0.117 ms | 0.133 ms | worksheet XML tokenization via own lossless scanner; ~257 MiB/s full |
| `ooxml.large_dense_import` | 1.237 ms | 4.46 ms | 4.627 ms | 2,500 / 10,000 cells; 10.5 KB / 34.8 KB archive; ~7.5 MiB/s full; model proxy 277 KB / 1.08 MB |
| `ooxml.large_sparse_import` | 0.203 ms | 1.186 ms | 1.278 ms | 257 / 2,049 scattered cells over XFD1048576 bounds; 4.9 KB / 25.6 KB archive; model proxy 43 KB / 344 KB |
| `ooxml.large_dense_xml_scan` | 0.287 ms | 1.037 ms | 1.091 ms | 71 KB / 290 KB worksheet XML from large dense archive; ~265 MiB/s full; token proxy 3x input |
| `ooxml.large_dense_emit_f0` | 0.010 ms | 0.028 ms | 0.028 ms | O(1) byte-identical pass-through of 10.5 KB / 34.8 KB archive; ~1.2 GiB/s full |
| `ooxml.large_dense_patch_emit` | 1.947 ms | 7.492 ms | 7.781 ms | scalar edit + surgical patch+emit on 2,500 / 10,000 cells |
| `wild.demo_import_graph_emit` | 24.04 | 35.18 | 36.50 | 8 (quick) / 24 (full) selected demo-set-1 demo files ≤64 KB; parse-only |
| `wild.large_demo_import_emit` | 96.58 | 138.52 | 159.33 | 3 (quick) / 8 (full) largest demo-set-1 demo fixtures; 258.7 KB / 450.3 KB total; parse-only |
| `wild.large_demo_xml_scan` | 2.161 ms | 2.954 ms | 3.097 ms | 11 / 23 wild worksheet XML parts; 857 KB / 1.31 MB; ~419 MiB/s full |
| `formula.parse` | 0.026 ms | 0.027 ms | 0.048 ms | 30 representative formula texts, ~30 MiB/s |
| `formula.bind_ir` | 0.147 ms | 0.887 ms | 0.905 ms | 300 / 1,800 formulas; IR+model proxy 211 KB / 1.27 MB (CellContent formula boxing reduced model share) |
| `formula.ir_memory` | 0.149 ms | 0.946 ms | 0.982 ms | bind + recursive `BoundFormula::memory_estimate_bytes`; 1,541 B/formula avg (2 KiB budget; `size_of`=360 B) |
| `formula.ir_intern` | 0.285 ms | 1.745 ms | 2.408 ms | extract/intern reference, name, function, operator keys; 900→302 unique quick (2.98×), 5,400→1,802 full (3.00×) |
| `calc.dependency_graph` | 0.073 ms | 0.516 ms | 0.586 ms | 300 / 1,800 formula chain |
| `calc.full_recalc_dag` | 0.938 ms | 6.133 ms | 6.529 ms | 600 / 4,000 independent simple formulas (~1.72 µs/formula full; ~8.0× faster total) |
| `calc.lookup_criteria` | 0.176 ms | 18.23 | 18.64 | 300 / 50,000 rows, 5 lookup/criteria formulas (direct 50k measurement) |
| `calc.spill` | 0.111 ms | 0.472 ms | 0.542 ms | 8x8 / 32x32 `SEQUENCE` spill |
| `calc.iterative` | 0.096 ms | 0.099 ms | 0.133 ms | 40 / 120 iteration cap, converged |
| `calc.dynamic_refs` | 0.486 ms | 0.431 ms | 0.491 ms | `INDIRECT` + `OFFSET` |
| `calc.array_lambda` | 0.117 ms | 0.215 ms | 0.239 ms | `SUM(MAP(SEQUENCE(n),LAMBDA))`, n=200/1200 |
| `calc.incremental_single_edit` | 0.273 ms | 1.901 ms | 1.947 ms | 800 / 5,000 formula sheet, edit A1 evaluates 1 cell (dirty subgraph) |
| `runtime.input_loop` | 0.035 ms | 0.185 ms | 0.212 ms | warm set_input→recalc→read_output, 24 / 120-chain |
| `runtime.reset_loop` | 0.482 ms | 0.731 ms | 0.851 ms | add reset each iteration |
| `runtime.many_sessions` | 3.324 ms | 40.94 | 42.42 | 4 / 24 fresh sessions from xlsx bytes (per batch iteration) |
| `bundle.json_export` | 1.183 ms | 7.497 ms | 7.826 ms | 102.6 KB / 583.4 KB canonical JSON; effective output ~77 MB/s full |
| `bundle.json_import` | 1.351 ms | 8.101 ms | 8.814 ms | 102.6 KB / 583.4 KB; ~70 MiB/s |
| `bundle.ndjson_export` | 1.195 ms | 7.235 ms | 7.342 ms | 99.3 KB / 574.4 KB tables+blobs |
| `bundle.ndjson_import` | 1.357 ms | 8.024 ms | 8.48 ms | ~64 MiB/s |
| `bundle.zip_export` | 1.531 ms | 9.743 ms | 10.04 | deterministic ZIP container |
| `bundle.zip_import` | 1.458 ms | 8.836 ms | 8.895 ms | ~14 MiB/s |
| `bundle.graph_only_export` | 0.760 ms | 4.994 ms | 5.048 ms | 73.6 KB / 447.2 KB graph-only JSON |
| `wire.blob_codec` | 0.059 ms | 0.462 ms | 0.513 ms | 64 KiB / 512 KiB Base64 round-trip + SHA-256; ~1 GiB/s |
| `wire.json_canonical` | 0.092 ms | 0.674 ms | 0.699 ms | 12.8 KB / 98.9 KB parse+canonical |
| `vba.parse_project` | 0.021 ms | 0.050 ms | 0.052 ms | 4 / 12 modules, 5–8 KB vbaProject.bin; ~145 MiB/s |
| `vba.compile_program` | 0.030 ms | 0.087 ms | 0.093 ms | compile parsed modules to `Program` |
| `vba.call` | 0.000 ms | 0.000 ms | 0.001 ms | `Add(2,3)` (precompiled, persistent interpreter) |
| `vba.loop` | 0.284 ms | 2.828 ms | 2.909 ms | 1,200 / 12,000 iterations `LoopSum` under always-on fuel metering |
| `vba.range_read_write` | 6.91 ms | 70.46 | 72.41 | 30 / 300 `Range("A1").Value = i` writes via runtime host |
| `vba.input_resume` | 0.006 ms | 0.006 ms | 0.006 ms | InputBox suspend→provide→resume with fresh session |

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
locally** and are listed only as labeled external context. No external engine
was run here; workloads, feature sets, hardware, and input sizes differ and are
not apples-to-apples.

| Prior-art project | Public baseline / claim (external context, not locally measured) | Comparability note |
|---|---|---|
| Formualizer | 1M formulas in 0.26 s after load (2.58 s load); ~48 ms single-input incremental recalc | Closest Rust engine; public claims are on its own workload/hardware, not our `linear_formula_workbook` cold bind+eval or runtime input loop. Local harness for an apples-to-apples run remains post-1.0 roadmap work. |
| IronCalc | ~500 functions; Rust/WASM model-based xlsx import/export | No directly comparable published timing captured in `PRIOR-ART.md`; import/export semantics differ (model-based vs preserve-then-patch). |
| calamine | Fast read-only Rust xlsx parser | Read-only parser, no calculation/graph/emission; useful as a reader-throughput reference only if benchmarked locally. |
| Elixcee / WolfXL | Aggressive xlsx read/write and bounded-VBA performance claims | Different feature scope/losslessness guarantees; not comparable without a local harness. |

`xtask bench --quick --check`/nightly full checks enforce baseline-relative
thresholds with noise allowances; browser checks use
`max(baseline * 5 + 25 ms, baseline + 10 ms)` to absorb CI jitter, and WASM
size checks enforce a 5% + 32 KiB regression allowance plus hard budgets.

| Budget area | Target | Measured local baseline | Assessment / follow-up |
|---|---|---|---|
| Interactive runtime latency | median ≤10 ms, p95 ≤25 ms warm setInputs→recalc→readOutputs on typical ≤50k-cell model | 0.086 ms quick / 0.457 ms full median, p95 0.475 ms on 24/120-chain synthetic runtime | **Met on tested synthetic flow** (smaller than 50k-cell typical model; add larger realistic runtime workload). |
| Dirty-subgraph work | single edit ≤5 ms median, ≥90% fewer evaluated cells than full, 100k-formula sheet | 0.494 ms quick / 3.392 ms full; 1 evaluated cell of 800/5,000 (>99.8% reduction) | **Met on 5k formula sheet; 100k size still unmeasured.** |
| Import/graph build | ≤100 ms per MB (≈10 MB/s) no whole-archive re-parse | small dense import ~10 MiB/s full; large dense (10k cells, 34.8 KB) import ~7.3 MiB/s full (4.56 ms); large sparse import ~19.5 MiB/s; graph build alone ~2.45 MiB/s; wild large import+graph+emit ~2.72 MiB/s | **Small dense import met; large dense import ~27% below target, graph projection/wild combined remain below target.** Large workloads are now tracked (10k cells, 290 KB XML, 450 KB wild); 1–5 MB scale and graph caching/optimization remain follow-ups. |
| F0 pristine emission | O(1) pass-through, ≤1 ms overhead | 0.0047 ms full (~1.1 GiB/s), byte-identical | **Met.** |
| Lossless patched emission | ≤15 ms typical, only dirty parts | 0.746 ms small dense; 7.77 ms full large dense (10k cells, 34.8 KB) | **Met on measured sizes**; scaling beyond 10k cells still to measure. |
| 1M-cell memory | sparse ≤32 MiB; dense ≤256 MiB peak | external `/usr/bin/time -l` peak RSS via `scripts/memory_profile.sh`: sparse 2 cells over XFD1048576 = **8.64 MiB RSS** (model proxy 256 B); dense 1,000×1,000 = **109.4 MiB RSS** (model proxy 99.2 MiB, ~104 B/cell) | **Met.** Formula payloads are boxed inside `CellContent`, shrinking value-cell storage from 112 B to compact inline value cells; external RSS evidence recorded (macOS arm64 reference machine). |
| Bundle codecs | canonical JSON/NDJSON ≥50 MB/s export, ≥30 MB/s import on 10 MB scale | JSON export ~77 MB/s output, import 70 MiB/s; NDJSON ~78 MB/s export, 64 MiB/s import; ZIP export/import ~14 MiB/s; blob codec ~1 GiB/s | **JSON/NDJSON thresholds met on 0.1–0.6 MB artifacts**; ZIP/container and 10 MB scale still to verify/optimize. |
| Formula eval throughput | dense DAG 100k simple formulas ≤100 ms cold full recalc | 4,000 simple formulas 5.68 ms (~1.42 µs/formula; projected ~142 ms for 100k) | **Improved ~9.7× total (55.05 ms → 5.68 ms), deviation now ~1.4×.** Reused `BindOptions`, indexed prebound IR, direct scheduled-node evaluation without prebound/cell lookup, scalar literal/reference fast paths, shared `Arc<str>` IDs, and compact boxed formula cells; compiled IR/bytecode or a simple-formula fast path remains for 100k (M6-19/M12-08). |
| Function hot paths | lookup/criteria 50k rows ≤25 ms typical, no O(n²) scans | 50,000 rows 18.23 ms (~0.36 µs/row), p95 18.64 ms | **Met.** Reference-scanning XLOOKUP/MATCH/SUMIF/SUMIFS/COUNTIF, earlier range fast paths, and boxing formula cells to shrink value-cell storage cut 50k rows from 71.90 ms to 18.23 ms (fresh full baseline run). |
| VBA parse/call/loop | parse ≤1 MB ≤20 ms; 100k loop statements ≤50 ms; metering ≤2× unmetered | parse 145 MiB/s (1 MB projected ~7 ms); call 0.5 µs; 12k loop 2.87 ms (100k projected ~24 ms); always-on fuel metering exists (no unmetered mode to ratio) | **Parse/loop targets met by projection on tested sizes**; range writes 0.22 ms/write are a hot spot; add unmetered comparison/optimization if metering ratio required. |
| VBA suspension/resume | ≤5 ms overhead per small interaction, bounded state | 0.0056 ms per resume round-trip | **Met;** replay/journal memory bounds covered by tests/design. |
| WASM size | calibrated feature-pack baseline in `wasm-sizes.json`; original M0 targets core raw ≤2 MB/gzip ≤800 KB; full+VBA raw ≤8 MB/gzip ≤3 MB | built speed packs (wasm-pack 0.15.0 + wasm-opt `-O3`): `pkg` full raw 8,772,927 B / gzip 3,164,885 B / brotli 2,069,381 B / JS 146,316 B / d.ts 32,601 B; `pkg-core` 3,838,872 / 1,391,626 / 895,824 B; `pkg-functions` 4,891,579 / 1,748,826 / 1,124,568 B; `pkg-runtime` 6,815,303 / 2,378,092 / 1,505,343 B; `bun pm pack` tgz 3,215,668 B (~3.22 MB) | **Deviations justified:** full pack ~9.7% over original 8 MB raw / ~5.5% over 3 MB gzip (hard budget 9.2 MB/3.32 MB); core pack above original 2 MB/800 KB target (hard budget 4.05 MB/1.48 MB). Feature splitting saves 4.93 MB raw vs full; `xtask wasm size --check` enforces 5% + 32 KiB regression + budgets in CI; further trimming remains follow-up. |
| Browser load/startup & timings | ≤200 ms cold instantiate+import small workbook; browser timing harness | cold init 37.7 ms main / 24.3 ms Worker; import/graph/recalc/emit/runtime/VBA/Worker metrics recorded in `browser-baseline.json` (all ≤2.7 ms median except cold init) | **Met on the tested fixture.** `--check` enforces M0 budgets (cold init ≤200 ms median main/Worker; runtime input loop p95 ≤50 ms) plus noise-aware regression limits; real larger-model browser profiling remains a follow-up. |
| Fuel/limits | deterministic typed exhaustion, never hang/panic | All budget tests pass (calc/runtime/VBA); benchmark loops run under deterministic fuel | **Met.** |

### Deviations and follow-ups at the 2026-12-15 baseline

1. **100k-formula full recalculation still misses target** (see row above):
   full recalc improved ~9.7× total (55.05 ms → 5.68 ms for 4,000 formulas,
   projected ~142 ms for 100k), while the direct 50,000-row lookup/criteria
   benchmark now **meets** its ≤25 ms target at 18.23 ms median. The remaining follow-up is tracked by
   `M12-08`/`docs/ROADMAP.md`; priority: compiled formula IR/simple-formula fast
   path for 100k recalc.
2. **Graph build throughput** on synthetic fixtures is ~2.5 MiB/s vs ~10 MB/s
   import target. Projection rebuild from scratch is the main cost; incremental
   graph/range indexing work should be measured on 1–5 MB workbooks.
3. **Memory tracking** now includes external peak-RSS evidence for 1M-cell
   sparse/dense models (`scripts/memory_profile.sh`), both within targets;
   allocator counters remain unavailable due to `forbid(unsafe_code)`.
4. **Large-workload coverage** now includes 10k-cell dense import/XML scan/F0/patch emit, 2,049-cell sparse-over-huge-bounds import, and largest wild demo import/XML-scan/emit; 1–5 MB workbook scale and external RSS profiling remain follow-ups.
5. **WASM feature packs/browser timings**: per-feature-pack builds
   (core/functions/runtime/full), the size baseline/gate, and browser/Worker
   latency/memory benchmarks are recorded in `docs/benchmarks/wasm-sizes.json`
   and `docs/benchmarks/browser-baseline.json`; CI builds all four packs and runs
   `xtask wasm size --check`, and nightly enforces browser budgets. See the
   updated WASM size and browser rows above for calibrated budgets and remaining
   trimming follow-ups.

The remaining documented deviations above are explicitly accepted for the 1.0
release as waiver W1 in [docs/READINESS.md](../READINESS.md); follow-up work is
tracked in [docs/ROADMAP.md](../ROADMAP.md) and M12-08.

No benchmark numbers in this report are claimed for desktop Excel or other
hardware; wild-corpus timings are robustness-only and never a semantic oracle.
