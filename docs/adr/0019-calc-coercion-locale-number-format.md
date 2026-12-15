# ADR-0019: Coercion, precision, locale, and number-format scope

- **Status:** Accepted
- **Date:** 2026-12-15
- **Deciders:** Teburu project owner (@icepuma), calculation-engine review
- **Related:** [ADR-0004](0004-formula-calc-abi.md) · [ADR-0005](0005-targets-and-determinism.md) · [ADR-0006](0006-validation-policy.md) · [UNVERIFIED-PARITY.md](../UNVERIFIED-PARITY.md) · [CHECKLIST.md](../plan/CHECKLIST.md) `M5-02`, `M5-03`, `M5-30`

## Context

Excel coercion, numeric precision, locale-sensitive parsing, and number formatting are pervasive and partly underspecified. The engine must be deterministic across native and WASM, avoid host-locale leakage, and give function authors one shared kernel rather than per-function ad-hoc conversions.

## Decision

1. **Values and coercions.** `Empty`, finite `f64` numbers, text, booleans, errors, bounded arrays, references, and lambda closures are distinct runtime values (`teburu-calc::value`). Coercion to number/text/bool lives in one matrix (`teburu-calc::coerce`) covering blank vs empty-string, boolean/number/text conversions, numeric text parsing (grouping, decimal, currency symbols, percent, signs, parentheses, scientific notation), and error propagation. Coercion mismatches produce Excel error values; diagnostics stay separate.
2. **Type ordering and comparisons.** Excel type rank (`number < text < bool`) and case-insensitive text comparison live in `teburu-calc::operators`; errors propagate. Array lifting/broadcasting is elementwise with deterministic shape errors; all scalar operators reuse these primitives.
3. **Precision and rounding.** Arithmetic uses IEEE-754 `f64` (no fast-math) for deterministic native/WASM results. Number-to-text coercion uses General formatting with at most 15 significant digits and no trailing insignificant zeros (`format_number_general` in `teburu-calc::coerce`); `ROUND*` functions follow documented decimal rounding semantics with binary tie behavior documented in code/docs. Ambiguous precision corners (Excel internal cleanup, ties) are logged in `UNVERIFIED-PARITY.md` (`CALC-001`, `CALC-002`).
4. **Locale injection.** `Locale` is explicit state supplied to evaluation (decimal/grouping separators, currency/percent conventions as implemented). The engine never reads host locale/environment; `MockEnvironment` provides deterministic defaults. Locale-specific date/currency text parsing corners remain unverified (`CALC-009`).
5. **Number-format scope.** A full Excel format-code engine for `TEXT`, `DOLLAR`, `FIXED`, `VALUE`/`NUMBERVALUE`, and date/time/currency tokens is **deferred** to the M6 text/formatting wave. Until then General-to-text coercion is implemented; format-dependent functions must not return silently wrong results (they remain unimplemented/`#NAME?` or explicit errors as documented). The future engine will own sections/conditions, decimals/thousands, percentages, scientific, fractions, dates/times, currency/locale tokens, and independent golden tables; it will not be spread across individual function implementations.
6. **Fixtures and parity.** Synthetic documentation-derived fixtures cover the coercion matrix, operators, General formatting, numeric text parsing, criteria, dates, and error propagation. Disputed/ambiguous semantics are recorded in `UNVERIFIED-PARITY.md` rather than guessed silently.

## Consequences

- Function authors call shared helpers (`teburu-calc::helpers`) for argument evaluation/coercion/array lifting; duplicate conversion logic is avoided.
- `TEXT`/`DOLLAR`/`FIXED`/`NUMBERVALUE` parity remains incomplete until M6/M5-03; this is explicit in the checklist and unverified-parity register.
- Any future change to coercion/formatting requires updating golden fixtures and the parity register.
