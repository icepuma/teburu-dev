# ADR-0004: Formula pipeline and metadata-driven function ABI

- **Status:** Accepted
- **Date:** 2026-12-14
- **Deciders:** Teburu project owner (@icepuma), accepted in M0
- **Related:** [docs/plan/README.md §2.4, §2.2](../plan/README.md) · [CHECKLIST.md](../plan/CHECKLIST.md) `M4-01`–`M4-18`, `M5-01`–`M5-30`, `M6-01`–`M6-05`

## Context

Excel formula semantics depend on context-sensitive binding, lazy arguments, array lifting, volatile/host-dependent functions, dynamic references, and a large function catalog. Evaluating directly from AST with ad-hoc per-function argument handling would couple parsing to semantics and make parallel function delivery and testing error-prone. The function library must also stay separable from the calculation engine.

## Decision

Adopt a layered pipeline:

1. **Lexer/parser** (`teburu-formula`): formula text to span-carrying AST, covering Excel precedence, `_xlfn`/`_xlws`/`_xlpm` prefixes, structured references, 3D/external refs, `@`, `#`, unions/intersections, array constants, and LAMBDA invocation. Raw formula text is retained for round-trip; canonical printing is parse→print→parse stable.
2. **Binder** (`teburu-formula` / `teburu-calc`): resolve sheets, names, tables, scopes, LET/LAMBDA locals, and reference contexts into a **bound IR** separate from AST and runtime values. Unknown functions/names stay diagnosable and evaluate to Excel errors, never panic.
3. **Calc engine** (`teburu-calc`): extract compact hyperedge dependencies, schedule deterministically (SCC cycles, iterative calc when configured, lazy demand-driven evaluation, error isolation), evaluate through a shared semantics kernel (coercions, criteria, arrays, spills, dates, precision, injected locale/clock/RNG/host services), and resolve dynamic references iteratively within bounds.

Functions are registered through a **metadata-driven ABI/registry** in `teburu-calc`: canonical name, aliases and prefix mapping, arity/omitted args, category, volatility, argument modes (value/ref/lazy/array), array evaluation strategy, capability requirements, version/feature family. Built-in functions live in `teburu-functions` in feature-gated family modules; **`teburu-calc` does not depend on `teburu-functions`** — the facade, runtime and VBA bridge compose their default registries with `teburu-functions`. Host/custom and VBA-UDF callables register through the same explicit registry API. The function metadata/registry covers every baseline function as supported, capability-gated, or excluded by ADR; no silent stubs.

## Consequences

- Parser, binder, evaluator, and function implementations can be tested and delivered independently; function breadth parallelizes (M6 waves).
- Metadata, implementation, rustdoc, edge-case tests, and spec-derived fixtures are all required before a function is marked supported.
- Unsupported/opaque formulas are preserved raw with explicit diagnostics rather than guessed.
- Semantic ambiguities are captured in separate ADRs and the unverified-Excel-parity register (M5-30).
