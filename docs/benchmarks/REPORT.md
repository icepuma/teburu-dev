# Teburu performance baseline report

**Status:** measured baseline recorded 2026-12-15 and recorded again on
2026-12-21 for graph schema v2, on the local reference machine.
`runtime.large_model` and `vba.range_read_write` were recorded on 2026-12-22;
optimization follow-ups remain tracked by `M12-08` and `docs/ROADMAP.md` (performance remains
release-gating per ADR-0012). This report and
[`baseline.json`](./baseline.json) are generated from the checked-in harness;
timings are machine-specific and are not absolute claims about other hardware.

## Scale checks

On 2026-12-21 the [scale example](../../crates/teburu-bench/examples/scale.rs)
ran on macOS ARM64 with Rust 1.100.1 in release mode, on version 0.2.0 with
graph schema v2. Repeat with
`cargo run --release --locked -p teburu-bench --example scale`. These are
medians of five calls, including result destruction. Fixture and registry
construction are outside the timed sections. MB means 1,000,000 bytes.

| Workload | Median | Result |
|---|---:|---|
| Full cold calculation of 100,000 independent arithmetic formulas | 20.386 ms | Below 100 ms |
| Edit A1 in the prepared 100,000-formula session | 1.008 ms | One formula evaluated, below 5 ms |
| Import 1,071,266 bytes, 320,000 cells | 26.179 ms | 40.92 MB/s |
| Build compact dependencies and query both directions, same workbook | 11.397 ms | 93.99 MB/s |
| Build packed property graph, read all records and query both directions | 33.182 ms | 32.28 MB/s |
| Build owned graph and access every property record, same workbook | 141.871 ms | 7.55 MB/s |
| Build owned graph, access every property record and initialize traversal indexes | 180.713 ms | 5.93 MB/s |
| Import 5,066,994 bytes, 1,500,000 cells | 126.762 ms | 39.97 MB/s |
| Build compact dependencies and query both directions, larger workbook | 55.058 ms | 92.03 MB/s |
| Build packed property graph, read all records and query both directions, larger workbook | 172.827 ms | 29.32 MB/s |
| Export 11,708,012-byte ZIP bundle | 2,498.841 ms | 4.69 MB/s |
| Import ZIP and restore 200,000 cells | 3,097.020 ms | 3.78 MB/s |

Both workbooks use one arithmetic column, nine input columns and a defined
name. The packed graph includes both adjacency indexes. It meets the
100 ms/MB target on both workbooks. The sums of the import and packed
graph medians are 59.361 ms and 299.589 ms. The corresponding limits
are 107.127 ms and 506.699 ms. The [compact graph](../PERFORMANCE.md#full-size-checks)
measures dependency queries separately.

The graph builds use one thread. On 2026-12-17, with graph schema v1 and
worker threads, the same rows measured 26.685 ms and 141.545 ms for compact
dependencies, 42.656 ms and 245.440 ms for the packed graph, and 192.367 ms
and 268.815 ms for the two owned builds. See
[ADR-0027](../adr/0027-structural-graph-ids-and-threadless-graph.md) for the
change and for the WASI measurements.

On the smaller workbook all 352,004 nodes and 352,003 edges matched the
owned graph. Conversion to owned records and comparison ran outside
the packed graph timer. Both owned builds still exceed 107.127 ms.
The `ooxml.graph_build` benchmark reads the node and edge slices. The scale
example also requests the workbook node and outgoing edges in a separate
cold build to include the index cost. The ZIP rows measure compressed bytes.
The bundle workbook now has 20,000 rows and 200,000 cells, so its rows do
not compare with the earlier 100,000-cell bundle.

On 2026-12-17 the WASM build used wasm-pack 0.15.0. All four packs passed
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
  `0.2.0`) and a generation note; it contains separate `quick` and `full`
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

All 46 workloads and full sample metadata are in
[`baseline.json`](./baseline.json). Throughput uses the larger of input/output
payload bytes where applicable. The table is copied from the baseline
recorded on 2026-12-21.

| Workload | Quick median | Full median | Full p95 | Full profile notes |
|---|---:|---:|---:|---|
| `ooxml.import_dense` | 0.111 ms | 0.124 ms | 0.129 ms | 6,731 B in; cells=1400; memory proxy = SheetData::memory_estimate_bytes sum |
| `ooxml.import_sparse` | 0.070 ms | 0.030 ms | 0.031 ms | 1,665 B in; 2 populated cells at extreme bounds; memory proxy = SheetData::memory_estimate_bytes sum |
| `ooxml.import_table` | 0.119 ms | 0.126 ms | 0.146 ms | 4,860 B in; includes defined name + structured table; memory proxy = SheetData::memory_estimate_bytes sum |
| `ooxml.graph_build` | 0.297 ms | 0.726 ms | 0.732 ms | 5,641 B in; graph build excludes package import |
| `ooxml.emit_f0` | 0.001 ms | 0.002 ms | 0.002 ms | 5,641 B in; 5,641 B out; O(1) pass-through path; memory proxy = SheetData::memory_estimate_bytes sum |
| `ooxml.patch_emit` | 0.250 ms | 0.746 ms | 0.751 ms | 5,641 B in; 5,641 B out; document clone/edit occurs in setup; timed step is surgical patch+emit |
| `ooxml.xml_scan` | 0.036 ms | 0.111 ms | 0.112 ms | 30,217 B in; lossless XML token scanner; memory proxy ~ token/span estimate 3x input |
| `ooxml.large_dense_import` | 0.321 ms | 0.754 ms | 0.776 ms | 34,802 B in; cells=10000; archive=34802 bytes; memory proxy = SheetData::memory_estimate_bytes sum |
| `ooxml.large_sparse_import` | 0.171 ms | 0.675 ms | 0.681 ms | 25,631 B in; cells=2049; scattered over XFD1048576 bounds; archive=25631 bytes; memory proxy = SheetData::memory_estimate_bytes sum |
| `ooxml.large_dense_xml_scan` | 0.352 ms | 1.010 ms | 1.017 ms | 290,119 B in; worksheet XML=290119 bytes from 34802-byte archive; memory proxy ~ token/span estimate 3x input |
| `ooxml.large_dense_emit_f0` | 0.006 ms | 0.014 ms | 0.014 ms | 34,802 B in; 34,802 B out; O(1) pass-through path; archive=34802 bytes; memory proxy = SheetData::memory_estimate_bytes sum |
| `ooxml.large_dense_patch_emit` | 2.138 ms | 7.619 ms | 7.706 ms | 34,802 B in; 34,802 B out; surgical patch+emit; archive=34802 bytes; memory proxy = SheetData::memory_estimate_bytes sum |
| `wild.demo_import_graph_emit` | 8.494 ms | 14.26 ms | 14.29 ms | 264,173 B in; 264,173 B out; parse-only, no macro execution; 24 demo fixtures; memory proxy = input bytes |
| `wild.large_demo_import_emit` | 32.25 ms | 43.24 ms | 43.39 ms | 450,283 B in; 450,283 B out; parse-only, no macro execution; 8 largest demo fixtures; memory proxy = input bytes |
| `wild.large_demo_xml_scan` | 2.149 ms | 2.830 ms | 2.838 ms | 1,309,541 B in; lossless XML token scanner over 23 wild worksheet parts; memory proxy ~ 3x input |
| `formula.parse` | 0.026 ms | 0.026 ms | 0.027 ms | 801 B in; parsed formula raw-length digest; AST memory proxy documented in report |
| `formula.bind_ir` | 0.081 ms | 0.467 ms | 0.468 ms | formulas=1800; size_of(BoundFormula)=392; structural memory proxy |
| `formula.ir_memory` | 0.083 ms | 0.484 ms | 0.489 ms | formulas=1800; size_of(BoundFormula)=392; memory_estimate_bytes sum=2976093; avg=1653 B/formula |
| `formula.ir_intern` | 0.213 ms | 1.279 ms | 1.332 ms | keys=5400; unique_interned_keys=1802; dedupe_ratio=3.00; proxy=64 B/unique key |
| `calc.dependency_graph` | 0.050 ms | 0.318 ms | 0.341 ms | formula_nodes=1800; binding occurs in setup |
| `calc.full_recalc_dag` | 0.202 ms | 0.834 ms | 0.856 ms | formulas=4000; includes binding on each full evaluation; memory proxy = SheetData estimate |
| `calc.lookup_criteria` | 0.258 ms | 13.21 ms | 13.37 ms | rows=50000; 5 lookup/criteria formulas |
| `calc.spill` | 0.110 ms | 0.468 ms | 0.653 ms | spill=32x32 |
| `calc.iterative` | 0.098 ms | 0.098 ms | 0.100 ms | iterate_count=120 |
| `calc.dynamic_refs` | 0.268 ms | 0.270 ms | 0.298 ms | INDIRECT + OFFSET over 5x2 data |
| `calc.array_lambda` | 0.111 ms | 0.202 ms | 0.220 ms | lambda array length=1200 |
| `calc.incremental_single_edit` | 0.028 ms | 0.066 ms | 0.068 ms | formulas=5000; edit A1 affects only A1/B1 (dirty subgraph) |
| `runtime.input_loop` | 0.027 ms | 0.156 ms | 0.173 ms | 2,503 B in; 8 B out; dependency chain length=120; warm session; recalc per input |
| `runtime.large_model` | 2.79 ms | 15.27 ms | 15.74 ms | 618,499 B in; 8 B out; formulas=50200; one input changes 200 lookups |
| `runtime.reset_loop` | 0.259 ms | 0.436 ms | 0.452 ms | 2,503 B in; 8 B out; dependency chain length=120; reset each iteration |
| `runtime.many_sessions` | 2.045 ms | 25.05 ms | 25.85 ms | 2,503 B in; 8 B out; sessions=24; each session created from .xlsx bytes |
| `bundle.json_export` | 1.065 ms | 6.248 ms | 6.576 ms | 4,413 B in; 583,444 B out; includes graph projection + canonical JSON/base64 blobs |
| `bundle.json_import` | 1.244 ms | 7.712 ms | 7.809 ms | 583,444 B in; source xlsx bytes=4413 |
| `bundle.ndjson_export` | 1.015 ms | 6.127 ms | 6.334 ms | 4,413 B in; 574,413 B out; in-memory NDJSON tables + raw blob files directory map |
| `bundle.ndjson_import` | 1.272 ms | 8.083 ms | 8.224 ms | 574,413 B in; source xlsx bytes=4413 |
| `bundle.zip_export` | 1.221 ms | 7.139 ms | 7.258 ms | 4,413 B in; 47,018 B out; deterministic ZIP container of NDJSON tables + blobs |
| `bundle.zip_import` | 1.350 ms | 7.930 ms | 8.469 ms | 47,018 B in; source xlsx bytes=4413 |
| `bundle.graph_only_export` | 0.779 ms | 4.854 ms | 5.755 ms | 4,413 B in; 447,234 B out; nodes/edges only; no package blobs |
| `wire.blob_codec` | 0.059 ms | 0.449 ms | 0.464 ms | 524,288 B in; 699,050 B out; blob content-addressing hot path (base64 + SHA-256) |
| `wire.json_canonical` | 0.091 ms | 0.677 ms | 0.688 ms | 98,898 B in; 98,898 B out; wire canonical parse/re-encode plumbing |
| `vba.parse_project` | 0.021 ms | 0.049 ms | 0.054 ms | 8,192 B in; CFB/MS-OVBA parse + module decompression |
| `vba.compile_program` | 0.029 ms | 0.087 ms | 0.101 ms | 8,192 B in; parse occurs in setup; timed step compiles modules into Program |
| `vba.call` | 0.0005 ms | 0.0005 ms | 0.0006 ms | precompiled program; simple procedure call |
| `vba.loop` | 0.311 ms | 3.052 ms | 3.084 ms | iterations=12000; deterministic fuel metering always enabled |
| `vba.range_read_write` | 0.110 ms | 0.904 ms | 1.08 ms | iterations=300; Range("A1").Value writes via runtime host |
| `vba.input_resume` | 0.006 ms | 0.006 ms | 0.007 ms | one InputBox suspension + resume; fresh session per iteration |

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
| Interactive runtime latency | median ≤10 ms, p95 ≤25 ms warm setInputs→recalc→readOutputs on typical ≤50k-cell model | 0.027 ms quick / 0.156 ms full median, p95 0.174 ms on 24/120-chain synthetic runtime; 15.27 ms median, p95 15.74 ms with 50,200 formulas on 100,000 cells and 200 lookups per input | **Met on the synthetic chain.** The large model exceeds the median target. It has twice the cells of the typical model and builds a new lookup index for each input. |
| Dirty-subgraph work | single edit ≤5 ms median, ≥90% fewer evaluated cells than full, 100k-formula sheet | 0.028 ms quick / 0.066 ms full; 1 evaluated cell of 800/5,000 (>99.8% reduction); 1.008 ms on the 100,000-formula sheet of the scale checks | **Met**, including the 100,000-formula sheet. |
| Import/graph build | ≤100 ms per MB (≈10 MB/s) no whole-archive re-parse | small dense import ~51.8 MiB/s full; large dense (10k cells, 34.8 KB) import ~44.0 MiB/s full (0.754 ms); large sparse import ~36.2 MiB/s; graph build alone ~7.4 MiB/s on the 5.6 KB fixture; wild large import+emit ~9.9 MiB/s; scale checks at 1 MB and 5 MB: import ~40 MB/s, packed graph 32.3 and 29.3 MB/s, owned graph records 7.55 MB/s | **Imports and the packed graph meet the target at 1 MB and 5 MB.** The owned graph with all property records and the small-fixture graph build remain below 10 MB/s. |
| F0 pristine emission | O(1) pass-through, ≤1 ms overhead | 0.0024 ms full (~2.2 GiB/s), byte-identical | **Met.** |
| Lossless patched emission | ≤15 ms typical, only dirty parts | 0.746 ms small dense; 7.62 ms full large dense (10k cells, 34.8 KB) | **Met on measured sizes**; scaling beyond 10k cells still to measure. |
| 1M-cell memory | sparse ≤32 MiB; dense ≤256 MiB peak | external `/usr/bin/time -l` peak RSS via `scripts/memory_profile.sh`: sparse 2 cells over XFD1048576 = **8.64 MiB RSS** (model proxy 256 B); dense 1,000×1,000 = **109.4 MiB RSS** (model proxy 99.2 MiB, ~104 B/cell) | **Met.** Formula payloads are boxed inside `CellContent`, shrinking value-cell storage from 112 B to compact inline value cells; external RSS evidence recorded (macOS arm64 reference machine). |
| Bundle codecs | canonical JSON/NDJSON ≥50 MB/s export, ≥30 MB/s import on 10 MB scale | JSON export ~93 MB/s output, import 72 MiB/s; NDJSON ~94 MB/s export, 68 MiB/s import; ZIP export ~6.6 MB/s and import ~5.7 MiB/s of compressed bytes; blob codec ~1.1 GiB/s; scale checks on an 11.7 MB ZIP: export 4.69 MB/s, import 3.78 MB/s | **JSON/NDJSON thresholds met on 0.1–0.6 MB artifacts**; JSON/NDJSON at 10 MB scale and ZIP container speed still to verify/optimize. |
| Formula eval throughput | dense DAG 100k simple formulas ≤100 ms cold full recalc | 4,000 simple formulas 0.834 ms (~0.21 µs/formula); 100,000 formulas 20.386 ms in the scale checks | **Met** by direct measurement at 100,000 formulas. |
| Function hot paths | lookup/criteria 50k rows ≤25 ms typical, no O(n²) scans | 50,000 rows 13.21 ms (~0.26 µs/row), p95 13.37 ms | **Met.** Reference-scanning XLOOKUP/MATCH/SUMIF/SUMIFS/COUNTIF and range fast paths. |
| VBA parse/call/loop | parse ≤1 MB ≤20 ms; 100k loop statements ≤50 ms; metering ≤2× unmetered | parse 158 MiB/s (1 MB projected ~6 ms); call 0.5 µs; 12k loop 3.05 ms (100k projected ~25 ms); always-on fuel metering exists (no unmetered mode to ratio) | **Parse/loop targets met by projection on tested sizes**; range writes 3.0 µs/write after 2026-12-22; add unmetered comparison/optimization if metering ratio required. |
| VBA suspension/resume | ≤5 ms overhead per small interaction, bounded state | 0.0055 ms per resume round-trip | **Met;** replay/journal memory bounds covered by tests/design. |
| WASM size | calibrated feature-pack baseline in `wasm-sizes.json`; original M0 targets core raw ≤2 MB/gzip ≤800 KB; full+VBA raw ≤8 MB/gzip ≤3 MB | built speed packs (wasm-pack 0.15.0 + wasm-opt `-O3`): `pkg` full raw 8,772,927 B / gzip 3,164,885 B / brotli 2,069,381 B / JS 146,316 B / d.ts 32,601 B; `pkg-core` 3,838,872 / 1,391,626 / 895,824 B; `pkg-functions` 4,891,579 / 1,748,826 / 1,124,568 B; `pkg-runtime` 6,815,303 / 2,378,092 / 1,505,343 B; `bun pm pack` tgz 3,215,668 B (~3.22 MB) | **Deviations justified:** full pack ~9.7% over original 8 MB raw / ~5.5% over 3 MB gzip (hard budget 9.2 MB/3.32 MB); core pack above original 2 MB/800 KB target (hard budget 4.05 MB/1.48 MB). Feature splitting saves 4.93 MB raw vs full; `xtask wasm size --check` enforces 5% + 32 KiB regression + budgets in CI; further trimming remains follow-up. |
| Browser load/startup & timings | ≤200 ms cold instantiate+import small workbook; browser timing harness | cold init 37.7 ms main / 24.3 ms Worker; import/graph/recalc/emit/runtime/VBA/Worker metrics recorded in `browser-baseline.json` (all ≤2.7 ms median except cold init) | **Met on the tested fixture.** `--check` enforces M0 budgets (cold init ≤200 ms median main/Worker; runtime input loop p95 ≤50 ms) plus noise-aware regression limits; real larger-model browser profiling remains a follow-up. |
| Fuel/limits | deterministic typed exhaustion, never hang/panic | All budget tests pass (calc/runtime/VBA); benchmark loops run under deterministic fuel | **Met.** |

### Deviations and follow-ups

1. **100k-formula full recalculation** met its target after the baseline:
   the scale checks measure 20.386 ms for 100,000 formulas against 100 ms.
   The direct 50,000-row lookup/criteria benchmark also meets its ≤25 ms
   target at 13.21 ms median.
2. **Graph build throughput** meets the 100 ms/MB target for the packed
   graph at 1 MB and 5 MB (32.3 and 29.3 MB/s). The owned graph with all
   property records reaches 7.55 MB/s at 1 MB, and `ooxml.graph_build`
   reaches ~7.4 MiB/s on its 5.6 KB fixture. Both remain below ~10 MB/s.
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
