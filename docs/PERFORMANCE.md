# Performance budgets and measurement policy

**Status:** initial budgets defined and calibrated against the local baseline
measured 2026-12-15 (`docs/benchmarks/REPORT.md`,
`docs/benchmarks/baseline.json`; harness in `teburu-bench` + `xtask bench`).
Performance remains a **release gate** per [ADR-0012](adr/0012-performance-first.md).
Targets below are engineering SLOs; measured baseline results and documented
deviations are summarized in [Measured baseline](#measured-baseline-2026-12-15)
and detailed in the report.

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
| WASM size | release raw/gzip/brotli per feature pack (core; full functions; runtime; runtime+VBA/forms) | calibrated baseline in `docs/benchmarks/wasm-sizes.json`; original M0 targets core raw ≤2 MB / gzip ≤800 KB and full+VBA raw ≤8 MB / gzip ≤3 MB; current hard budgets core 4.05 MB/1.48 MB, functions 5.13 MB/1.85 MB, runtime 7.13 MB/2.5 MB, full 9.2 MB/3.32 MB (deviations justified in `docs/WASM.md`; 5% + 32 KiB regression gate) |
| Browser load/startup | instantiate WASM package + import a small workbook in Worker | ≤200 ms cold on modern laptop/desktop; no main-thread UI blocking |
| Fuel/limits | specified per-call fuel/array/spill/pass/regex/VBA limits | always enforced deterministically; limit exhaustion returns typed diagnostics, never hangs/panics |

WASM builds use LTO. Core uses Rust `opt-level="z"` and Binaryen `-Oz`.
The other packs use Rust `opt-level="s"` and Binaryen `-O2`. The optional size profile uses Rust
`opt-level="z"` and Binaryen `-Oz`. Browser measurements must note browser version/platform; native measurements note CPU/OS/toolchain and use release builds.

## Full-size checks

See the [scale results](benchmarks/REPORT.md#scale-checks) for the direct
100,000-formula measurement, workbook import, dependency queries, property
records and ZIP throughput. Run the following command on an idle machine.

```sh
cargo run --release --locked -p teburu-bench --example scale
```

The one-shot evaluator can reuse a bound expression across rows when every
formula applies the same arithmetic to a same-row input in a different column.
It checks all formulas before evaluation. It uses the normal operators, fuel
and trace limits. Mixed formulas, overlays and sessions keep the scheduler.

Use `ImportedWorkbook::packed_graph()` to build all records and indexes
in one call. For one sheet with same-row arithmetic references, the graph
can borrow cell contents and share sheet data. It stores a separate edge
for every reference occurrence. The scale example reads all typed records
and queries both dependency directions. On the smaller workbook it also
compares every converted record with the owned graph outside the timer.
Workbooks with tables, external links, cross-row formulas or unsupported
expressions use the general projection. The measured rates apply to the
arithmetic workloads only.

The existing `graph()` method returns an owned graph.
For a single sheet with local point references in arithmetic expressions,
the graph stores cell dependencies and a snapshot of the workbook. Use
`cell_node_id`, `direct_precedents` and `direct_dependents` to query linked
cells. The first request for full properties builds sorted node and edge
records. Single ID lookups use binary search. General traversal and queries
by node kind build the adjacency and lookup tables on first use. Graph
clones share both stages. The `ooxml.graph_build` benchmark includes every
record. The scale example also measures a cold build with traversal indexes.

On native systems, a large single sheet with local arithmetic references
can use up to eight row batches. Each batch builds cells and references
together. The merge processes batches in row order and interns shared
references once. Node and edge sorting can run concurrently. All workers
finish before the caller gets the result. Large graphs can also release
property maps in parallel when the last owner drops the graph. The time
measurements include that work. WASM uses one thread.

## Sorted lookup measurements

Choose search mode `2` for ascending keys and `-2` for descending keys.
The engine trusts the order. Use `1` for an unsorted list or `-1` to search it from the end.
Wildcards and comparisons between incompatible types can require a full scan.
See [CALC-012](UNVERIFIED-PARITY.md) for the limits of the comparison.

A local Rust release build on 2026-12-15 measured an exact match at the **last row** of a sorted range.
These are medians for this case. A match near the first row can favor a forward scan.

| Formula with search mode `m` | Forward scan (`m=1`) | Binary search (`m=2`) |
|---|---:|---:|
| `=XMATCH(50000,A1:A50000,0,m)` | 2.540 ms | 0.121 ms |
| `=XLOOKUP(50000,A1:A50000,B1:B50000,0,0,m)` | 1.979 ms | 0.095 ms |

To repeat the comparison, set column A to the row numbers 1 through 50,000 and B50000 to 42.
Use [Fixture::eval_with](../crates/teburu-functions/tests/common/mod.rs) with the same workbook, built-in registry,
default limits and mock environment. Time each call, including parsing. Exclude workbook construction.
Alternate the order of the two modes, discard one warmup per mode and take the median of 21 calls per mode.
Check that the results are 50,000 and 42 respectively.

For a machine-independent check, run
`cargo test --locked --all-features -p teburu-functions --test functions_more binary_lookup`.
This test limits the evaluation steps and array size. It does not depend on elapsed time.

## Measured baseline (2026-12-15)

Reference machine: macOS arm64, 12 logical CPUs, rustc/cargo 1.100.1, bench
profile (LTO thin, codegen-units 1). Full tables and all 46 workloads live in
[`docs/benchmarks/REPORT.md`](benchmarks/REPORT.md) and
[`docs/benchmarks/baseline.json`](benchmarks/baseline.json); all numbers below
are local measurements, not hardware-independent guarantees.

| Area | Measured local baseline | Budget status |
|---|---|---|
| Interactive runtime loop (24/120-chain synthetic) | median 0.086 ms quick / 0.457 ms full, p95 0.475 ms | Met on tested flow; `runtime.large_model` covers 50,200 formulas (15.27 ms, 2026-12-22) |
| Single-edit incremental recalc (800/5,000 formulas, 1 evaluated cell) | 0.494 ms / 3.392 ms, >99.8% evaluated-cell reduction | Met on 5k; 100k unmeasured |
| Dense .xlsx import | small 1,400-cell ~10 MiB/s; large 10,000-cell/34.8 KB 4.56 ms (~7.3 MiB/s); large sparse 2,049 cells over XFD1048576 1.25 ms (~19.5 MiB/s), 344 KB model proxy | Small met; large dense below 10 MB/s target; 1–5 MB scale follow-up |
| Property graph build (1,400 cells) | 2.136 ms full (~2.5 MiB/s) | **Deviation:** ~4× below import/graph target; follow-up |
| F0 pristine emit | 0.0047 ms byte-identical | Met |
| Patched emit (scalar edit) | small dense 0.746 ms; large dense 10k cells 7.77 ms | Met on measured sizes; scaling beyond 10k cells follow-up |
| Full 4,000-formula DAG recalc | 5.68 ms (~1.42 µs/formula; projected ~142 ms/100k; ~9.7× faster total) | **Improved ~9.7×, deviation ~1.4×:** further compiled IR/simple-formula fast path needed |
| Bound formula IR memory (dense formulas) | recursive structural estimate 1,596/1,597 B/formula avg (2,000-formula test enforces ≤2,048 B budget); repeated reference/function/operator keys dedupe ~3× in interning benchmark | Met structural IR budget; actual allocator/RSS and deeper interning follow-up |
| Lookup/criteria 50,000 rows × 5 formulas | 18.23 ms median / 18.64 ms p95 (~0.36 µs/row) | **Met (≤25 ms):** reference-scanning XLOOKUP/MATCH/SUMIF/SUMIFS/COUNTIF and compact boxed formula cells cut 71.90 ms → 18.23 ms |
| Bundle JSON export/import (583 KB), NDJSON (574 KB), ZIP (126 KB) | JSON ~77 MB/s export / 70 MiB/s import; NDJSON ~78 MB/s / 64 MiB/s; ZIP ~14 MiB/s | JSON/NDJSON thresholds met on measured size; ZIP/10 MB scale follow-up |
| VBA parse 8 KB / 12 modules; call; loop 12k iterations; resume | 0.054 ms parse (~145 MiB/s); 0.5 µs call; 2.87 ms loop (~24 ms projected/100k); 0.0054 ms resume | Parse/loop/resume targets met by projection; range writes fell from 0.22 ms to 3.0 µs on 2026-12-22 |
| WASM speed packs (`pkg`, wasm-opt `-O3`) | full raw 8.77 MB / gzip 3.16 MB / brotli 2.07 MB; core 3.84 MB / 1.39 MB / 896 KB; functions 4.89 MB / 1.75 MB / 1.12 MB; runtime 6.82 MB / 2.38 MB / 1.51 MB | **Deviations justified:** full ~9.7% raw / ~5.5% gzip over original 8 MB/3 MB targets; core above original 2 MB/800 KB target; hard budgets and 5%+32 KiB regression gate enforced in `xtask wasm size --check`; further trimming remains follow-up |
| Browser timing/startup (headless Chrome, quote.xlsx) | cold init 37.7 ms main / 24.3 ms Worker; import 0.2 ms, graph 0.5 ms, recalc 0.6 ms, emit F0 0.1 ms; runtime loop/validate/resume 0.1–0.2 ms; VBA prompt/form 0.2 ms; Worker bundle round-trip 1.6 ms; Worker runtime 2.7 ms | Cold-startup budget (≤200 ms) met on small fixture; `--check` enforces M0 budgets (coldInit/workerInit median ≤200 ms, runtimeInputLoop p95 ≤50 ms) plus noise-aware regression thresholds in `browser-baseline.json` |

**Memory/allocation tracking limitation:** workspace crates forbid `unsafe`, so
a counting `GlobalAlloc` cannot be linked. Per-workload memory numbers remain
structural proxies (`SheetData::memory_estimate_bytes`, recursive
`BoundFormula::memory_estimate_bytes` + `size_of::<BoundFormula>`, model/artifact
sizes). External peak-RSS profiling is recorded separately via
`scripts/memory_profile.sh`: 1,000×1,000 dense value cells = 109.4 MiB peak RSS
(target ≤256 MiB); sparse 2 cells over `XFD1048576` = 8.64 MiB peak RSS (target
≤32 MiB). Wild-corpus timings are robustness-only and never a semantic oracle.

## Measurement infrastructure

- **Benchmark crate:** `teburu-bench` (library + Criterion 0.8.2 benches in
  `crates/teburu-bench/benches/criterion_benches.rs`, `harness = false`) covers
  formula parse/bind, dependency graph, DAG recalc, lookup/criteria, spills,
  iterative, array/lambda, incremental edit, OOXML import/graph/F0/patch emit,
  wild demo import+graph+emit, runtime input/reset/many-session loops, bundle
  JSON/NDJSON/ZIP/graph-only, blob canonicalization/SHA-256, JSON canonical
  round-trip, and VBA parse/compile/call/loop/range-write/input-resume.
- **Deterministic workloads:** shared generators in
  `teburu-testkit::workloads` (small/large dense and sparse/table workbooks, linear/chain DAGs,
  lookup/criteria sheets, spills, dynamic refs, iterative calc, formula samples,
  VBA module). Large synthetic/wild-corpus import, XML-scan, F0 and patched re-emit workloads carry structural memory proxies and are recorded in `docs/benchmarks/REPORT.md`. All deterministic; no ambient clock/RNG/locale.
- **`xtask bench`:** `--list`, `--quick` (default smoke), `--full`, `--filter`,
  `--output <json>`, `--check` (sanity digests + noise-aware thresholds),
  `--record-baseline`. Run baselines with
  `cargo run --locked --profile bench --package xtask -- bench --record-baseline`.
- **WASM size:** `xtask wasm size [--json] [--check] [--record-baseline]` measures
  raw/gzip/brotli/JS/d.ts sizes for built `packages/teburu-wasm/pkg*` directories
  and enforces regression/budget gates against `docs/benchmarks/wasm-sizes.json`.
- **Browser/WASM timing harness:** `packages/teburu-wasm/scripts/browser-bench.ts`
  (`bun run bench:browser -- --record-baseline` / `--check` / `--output <json>`)
  drives Chromium via Playwright against the built package and measures cold
  WASM init, import, graph build, recalc, F0 emit, bundle export/import, runtime
  input loop/validation/input-request resume, VBA prompt/form resume and VFS
  writes, plus Worker init/load/graph/recalc/emit/bundle/runtime round-trips.
  It records median/p95/min/max latency, browser/hardware metadata, and JS heap
  proxies (`performance.memory` where exposed) in
  `docs/benchmarks/browser-baseline.json`. `--check` applies a noise-aware
  regression gate (median `max(baseline * 5 + 25 ms, baseline + 10 ms)`), while
  functional correctness stays covered by e2e/parity tests. The harness skips
  cleanly when no Chrome/Chromium is available.
- **Regression thresholds:** quick `max(median/p95 * 15 + 100 ms, baseline + 1 ms)`,
  full `max(median/p95 * 6 + 50 ms, baseline + 1 ms)`; deterministic sanity
  digests are exact, so timing gates tolerate debug-profile CI/noise while
  still catching catastrophic regressions. Re-baseline intentionally with
  `--record-baseline` after review. Browser thresholds are recorded in
  `browser-baseline.json` and checked with `bun run bench:browser -- --check`.
- **iai-callgrind evaluation:** Criterion + the deterministic std-time harness
  are the default regression gates. `iai-callgrind` was evaluated as an optional
  instruction-count harness, but it requires Valgrind/Linux instrumentation and
  a separate benchmark dependency; it is not adopted in the default CI matrix
  (which runs on Linux/macOS/Windows). A Linux-only optional job can be added
  later without changing the current gate contract.
- **Allocation/memory tracking:** workspace crates forbid `unsafe`, so a custom
  counting `GlobalAlloc` cannot be linked. Native baselines report structural
  memory proxies (model estimates, bound-IR `size_of`, artifact/blob sizes,
  chain/iteration counts); browser benchmarks report JS heap proxies where the
  browser exposes them. External profiler/RSS runs (massif/heaptrack/Chrome
  DevTools) remain the documented path for allocator-level evidence.
- **CI:** `bench-smoke` job runs `xtask bench --quick --check` and facade
  feature-pack trimmed/full `cargo check` commands; `wasm-package` job builds the
  four WASM feature packs and runs `xtask wasm size --check`; nightly runs the
  browser benchmark against its budgets. Feature matrix commands:
  `bash scripts/feature_powerset.sh` (pairwise feature-powerset for `teburu`
  and `teburu-wasm`, plus each-feature all-targets for feature-bearing crates;
  details in `docs/TESTKIT.md` and `docs/COVERAGE.md`).

## Full recalculation on native Rust and Chromium

Run from the repository root with the release toolchain, Bun and Playwright Chromium installed.
Use an empty output directory. Generation writes synthetic workbooks there.

```bash
cases=$(mktemp -d)
cargo run --locked --release -p teburu --example recalc -- --generate "$cases"
cargo run --locked --release -p teburu --example recalc -- "$cases"/*.xlsx
(cd packages/teburu-wasm && bun run build:packs full)
bun packages/teburu-wasm/scripts/recalc.ts packages/teburu-wasm/pkg "$cases"/*.xlsx
```

Both runners import once, discard one warm-up and report the median of five
full calculations in milliseconds. Each line contains the file, number of
computed cells, sum of numeric results and median. Compare counts and sums
before comparing times. The harness expects scalar numeric outputs. It
rejects diagnostics. It excludes import, rendering, profiling and result checks.
The mixed fixture has nine sheets and 31,918 cells. Its formulas are synthetic.
The finance fixture has nine sheets, 31,918 stored cells, 13,436 formulas
and 34,159 static dependencies. It combines lookups on repeated tables,
conditional expressions, running sums, array operations and dynamic references.
Its values, ranges and formula layouts are synthetic. Counts alone cannot
predict the time to calculate another workbook.

The `finance-edit.xlsx` variant adds a shared input at `Data5!A1000`. It
affects 1,771 formulas. Each of 61 SUMPRODUCT calls uses two different
566-row windows. Materializing all pairs would copy 69,052 cells. This is a
synthetic workload. It does not identify which functions caused copies in
another workbook.

The `lookup-gaps.xlsx` fixture has 1,000 approximate VLOOKUP calls. The table
has 1,000 calculated results followed by ten blank rows. This tests whether
a blank at the end of the key column causes repeated copies of the table.

The `calculated.xlsx` fixture has 352 VLOOKUP calls on a 515-row table.
MATCH computes the column number from calculated keys. A reference to the
same cell in an unused IF branch creates a cycle in the graph. An INDIRECT
reference is resolved in the first pass. This tests lookups with a calculated
column and the rule for a second pass.

The `horizontal.xlsx` fixture has 128 rows of shared formulas, each with
96 columns. Each row has a different multiplier. The test measures import
of shared members and reuse across columns.

The two triangle fixtures each have 1,000 calculated inputs and 1,000 running
totals. Each total reads all calculated inputs up to that row. This gives
500,500 formula dependencies. In `reverse-triangle.xlsx` the consumers appear
before their providers in each row. This also tests scheduling.

For native profiling, pass a monotonic millisecond clock such as
`&|| start.elapsed().as_secs_f64() * 1000.0` to
`teburu_ooxml::read_document_profiled` and
`teburu_calc::WorkbookEvaluator::evaluate_profiled`. The host supplies
`start` from `std::time::Instant::now()`. Worksheet timings exclude ZIP reads.
Use `CellStyles::select` on a parsed table to resolve just the requested
formats. The browser exposes the same data in [the WASM API](WASM.md#31-workbook).
The viewer includes the time to load style tables in the first page read.

### Incremental calculation in the browser

The viewer calls `recalculateProfiled({ incremental: true })` after opening a
workbook and after each edit. Keep the same handle. The first call calculates
all formulas and retains a copy of the workbook model, bound formulas, graph
and results. One or more `setValue` calls can then invalidate only the affected
formulas and their dependents. The engine also checks volatile functions,
dynamic references, computed ranges and defined names.

The browser session uses a fixed clock. It can reuse TODAY and NOW and
follow the static inputs and last resolved ranges of OFFSET. It always
checks INDIRECT, computed range endpoints and names with expression
definitions. A name bound to a static range uses the range index. Native
sessions keep the default volatile behavior unless the host explicitly sets
`EngineOptions::with_fixed_clock(true)` and keeps the clock fixed.

The graph shares one calculation order until a reference or spill layout
changes. A scalar edit borrows unchanged results and excludes all pending
formulas. Completed formulas outside cycles can supply lookup indexes and
cached ranges during the same pass. SUMPRODUCT can read two equally shaped
ranges of stored numbers in row order without allocating arrays. It charges
the same evaluation budget. Gaps, formulas and mixed types use ordinary reads.

In the Performance panel, check the calculation heading. The profile field
`incremental` identifies the path used. Compare `dirtyCells` (initial formula
count marked for calculation) and `evaluatedFormulas` (unique formulas
evaluated) with `formulas`. The top-level `evaluatedCells` still counts all
stored results, including spill children. The worker time includes the WASM
call and result conversion. The engine time excludes cloning the model.

For incremental calls, the panel divides engine time into four parts.

| Field | Work measured |
| --- | --- |
| `invalidationMs` | Find affected formulas and prepare prior state |
| `schedulingMs` | Prepare the cache and obtain the calculation order |
| `evaluationMs` | Evaluate affected groups, including worksheet functions |
| `mergeMs` | Remaining time for results, dependencies, diagnostics and final bookkeeping |

The four fields are zero for full calculations. Browser clock precision
can give zero for short stages. Function times overlap evaluation time.

A call without pending edits runs a full calculation. Replacing a formula,
clearing a formula or using a custom environment also requires a full calculation.
The viewer uses full calculation for iterative workbooks, blocked spills and
incomplete dynamic reference tracking. It also does so for random functions
together with spills or resolved dynamic references. Each calculation restarts
the random numbers, so both paths give the same results. The
ordinary `recalculate()` and `recalculateProfiled()` calls discard the session.
Close the handle with `free()` to release its state.

To compare paths, open two copies of the generated `finance-edit.xlsx`. Use the
option on one copy only. Set `Data6!A1` to each integer from 111 through 120,
then repeat on `Data1!A1` and `Data5!A1000`. Recalculate after each edit and compare all results
on `Sheet1` and the diagnostics. Time the calculation separately from the edit
and result reads. Discard the first sample for each input and take the median.

### Reuse during a full calculation

Each full calculation starts from the workbook. It needs no previous session.
The binder can copy a bound formula from the same row or column when only
the column letters or row digits of verified A1 references change. It checks
the left neighbour first for members of the same shared group. This check also applies to the
translated text of shared formulas. The binder parses the formula again if the
source spans change or the formula needs a different binding context.

Each pass can index up to eight lookup tables with a combined limit of 65,536
keys and 1 MiB of normalized key text. Each pass has a separate index budget
of up to 524,288 steps or the configured evaluation limit, whichever is lower.
Each attempt reserves one step per table cell and one per key before it starts.
A failed attempt keeps that charge. The engine remembers up to 32 ranges that
cannot be indexed and does not try them again in that pass. It can retry a
range with pending formulas. If the budget is insufficient, the engine
can still use an existing index or scan the range. Exact searches keep the first match.
For ascending approximate searches, the index keeps separate lists for numbers,
text and Boolean values. A later key replaces earlier keys of the same type
that are greater than or equal to it. A binary search then returns the last
eligible position in the original range, even with gaps or unordered keys.
An indexed search charges 16 evaluation steps, whatever the table size. A scan
charges for each cell that it reads.
Building the lists takes linear time. Other searches can use the existing scan.

Each pass can retain up to 32 running sums and eight arrays with a combined
limit of 65,536 cells. The evaluator can reuse a calculated range only after
the scheduler has stored every formula result in it. A cache hit charges
the same number of evaluation steps as the original read. If reuse would
omit a required trace entry, the evaluator reads the range again.
The least recently used array is removed first. The evaluator does not reuse
a range that overlaps a spill. With more than 64 spills it reuses none.

A first pass that resolves dynamic references is final if they add no cycle.
A second pass runs if they do, or with spills, truncated dynamic edges or
custom functions. The second pass can reuse scalar results outside the dynamic,
volatile and circular dependency chains. This requires the built-in registry
and a first pass without spills or truncated dynamic edges. The engine copies
binding diagnostics into each pass. It runs formulas that produced runtime
diagnostics again, including errors caught by IFERROR. Unrelated numeric,
Boolean, text and empty results remain eligible for reuse.
Reuse still consumes the original evaluation budget. Inspect the pass counts
and reused results to see how much work remains.

### Algorithm references

- [Benchmarking Spreadsheet Systems](https://people.eecs.berkeley.edu/~adityagp/papers/spreadsheet_bench.pdf#page=12)
  describes sharing work between overlapping cumulative sums. Teburu appends
  rows to the previous numeric sum in the original order and charges the same
  evaluation budget as a fresh scan.
- [Efficient and Compact Spreadsheet Formula Graphs](https://arxiv.org/abs/2302.05482)
  describes TACO. Teburu groups adjacent formulas in rows or columns when
  their source rectangles stay fixed, move, grow or shrink (FF, RR, FR, RF).
  It indexes the combined source rectangle and calculates the exact matching
  offsets for edits. A chain can propagate through a run in one range query.
  Each formula keeps its identity and public dependency list. A change in the
  node stride or an irregular reference can start a new run. Formula edits
  rebuild the graph. Dynamic references are grouped again between passes.
  For a schedule in cell order the engine checks the earliest consumer of
  each provider. Otherwise, temporary routing nodes share prefixes, suffixes
  and sliding windows during cycle detection and scheduling. These nodes
  never evaluate formulas or appear in the public schedule.
- [A Spreadsheet Core](https://www.itu.dk/people/sestoft/corecalc/ITU-TR-2006-91.pdf)
  discusses memoization during recalculation. Teburu reuses results in one
  pass and rebuilds dynamic edges between passes. Cycles still use the
  [deterministic calculation rules](adr/0020-dynamic-arrays-spills-iterative-calc.md).

## Profiling follow-ups

- Extend the 100,000-formula test to mixed expressions and dynamic spills.
  Profile matrix operations and special functions separately.
- Extend packed records to more formula types. The [scale checks](benchmarks/REPORT.md#scale-checks)
  cover imports and packed graphs at 1 MB and 5 MB and an 18 MB ZIP bundle.
  The original owned graph still exceeds the time limit at 1 MB.
- **Runtime/VBA:** a large model with spills or dynamic references builds its
  computation overlay again for each recalculation; snapshot/journal memory
  bounds via external RSS profiling.
- **WASM/browser:** per-feature-pack trimmed builds (core/functions/runtime/full)
  and size gates (`xtask wasm size --check` / `docs/benchmarks/wasm-sizes.json`);
  browser/Worker timing and memory baseline (`browser-bench.ts` /
  `docs/benchmarks/browser-baseline.json`); reduce the raw core size while
  preserving the workbook API.
- **Memory:** external RSS/heap profiling and 1M-cell dense/sparse workloads
  without introducing `unsafe` into workspace crates.
