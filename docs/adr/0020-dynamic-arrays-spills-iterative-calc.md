# ADR-0020: Dynamic arrays, spills, dynamic references, and iterative order

- **Status:** Accepted
- **Date:** 2026-12-15
- **Deciders:** Teburu project owner (@icepuma), calculation-engine review
- **Related:** [ADR-0004](0004-formula-calc-abi.md) · [ADR-0005](0005-targets-and-determinism.md) · [ADR-0006](0006-validation-policy.md) · [UNVERIFIED-PARITY.md](../UNVERIFIED-PARITY.md) · [CHECKLIST.md](../plan/CHECKLIST.md) `M5-08`–`M5-18`, `M5-28`, `M5-30`

## Context

Modern Excel formulas return arrays that spill into neighboring cells, reference other spill ranges with `#`, depend on dynamic references (`INDIRECT`/`OFFSET`), and can form cycles resolved iteratively when workbook settings permit. Spill ownership, dynamic dependency changes, and iterative order must be deterministic, bounded, and explainable for error attribution.

## Decision

1. **Spills.** When a formula evaluates to an array, its anchor cell holds the top-left scalar and the remaining cells of the intended rectangle become **owned spill children** (`teburu-calc::spill::SpillInfo`). A target cell that already holds a value/formula, an overlay, or another spill's child obstructs the spill, yielding `#SPILL!` at the anchor with obstruction metadata/diagnostics; off-sheet ranges and exhausted spill-cell budgets also yield deterministic errors/diagnostics. Successful spills record owner anchors, layout, and status. Recalculation/incremental edits clean up stale children and resize/re-evaluate on anchor changes. Legacy CSE array formulas remain unspilled unless the engine explicitly materializes them.
2. **Spill ranges.** `A1#` resolves to the spilled rectangle of the anchor cell when successfully spilled; non-spilled or single scalar cases yield documented `#REF!`/single-cell behavior. References to spill children see their values through the same evaluation context, and aggregation helpers iterate owned spill cells.
3. **Dynamic references.** `INDIRECT` resolves A1 cell/range/sheet-qualified/defined-name text with Excel-like `#REF!` errors; R1C1 text (`a1=FALSE`) returns `#REF!` because R1C1 parsing is out of parser scope (ADR-0016). `OFFSET` computes shifted/resized references with `#VALUE!`/`#REF!` bounds errors. Reference-producing functions report dynamic resolutions to the evaluator, which records bounded `DynamicEdge`s, feeds them into the dependency graph/invalidation, and runs bounded fixed-point passes until resolution stabilizes.
4. **Dependency graph and incremental schedule.** The static graph contains formula nodes plus cell/range/3D/name/table/dynamic/spill dependencies with per-sheet rectangle/interval reverse indexes. A deterministic Kosaraju SCC + stable Kahn topological schedule gives insertion-order-independent static order. Incremental edits invalidate the dirty subgraph (including spill owners/children, dynamic dependents, volatile cells, names/tables touched); an incremental recomputation must equal a fresh full recalculation for the same state. Revisions/epochs track changes. Dynamic/spill stabilization passes are bounded by `EngineOptions` (`max_dynamic_passes`, `max_stabilization_passes`) with deterministic exhaustion diagnostics.
5. **Iterative circular calculation.** Without iterative calculation enabled, cycles evaluate to `#REF!` with cycle diagnostics (existing behavior). When workbook `calcPr` enables iterative calculation (`iterate`, `iterateCount`, `iterateMaxChange`/delta), cyclic SCCs are solved in deterministic **Gauss-Seidel sweeps** in stable node order starting from the last/zero seed per cell, stopping on convergence within max-change or reporting max-iteration/oscillation diagnostics. Cyclic array results iterate via their top-left scalar; cyclic spill materialization is not supported and is documented.
6. **Traces.** Evaluation can record bounded traces: precedents actually used, dynamic reference resolutions/edges, spill layout/ownership/references, cycle members, and iterative flags. Caps truncate deterministically; tracing can be disabled. Traces power runtime error attribution without changing cell values.
7. **Resource controls.** Array cells, total spill cells, dynamic/stabilization passes, dynamic edges, trace entries, iterative count, fuel/steps, recursion depth/call counts, and string/array growth are bounded; limit exhaustion yields deterministic diagnostics/errors and never panics or hangs.
8. **Parity register.** Overlapping spill precedence without anchor containment, spill operator corners, Gauss-Seidel vs Excel iterative order, `INDIRECT` R1C1 non-support, and `XMATCH` binary-search approximation are documented in `UNVERIFIED-PARITY.md` (`CALC-007`, `CALC-008`, etc.) and covered by synthetic fixtures—not claimed as Excel-validated.

## Consequences

- Spill ownership, dynamic edges, and traces are first-class data on `WorkbookEvaluation`/`WorkbookSession`, enabling runtime spill-aware output reads and error explanations.
- Full and incremental engines share semantics and are cross-checked by tests; benchmark baselines remain to be recorded in the performance milestone.
- Iterative/spill behaviors are deterministic and safe on WASM, with deferred Excel acceptance documented in `docs/EXCEL-ACCEPTANCE.md`.
