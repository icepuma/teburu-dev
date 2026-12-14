# ADR-0016: R1C1 notation scope for the formula front end

- **Status:** Accepted
- **Date:** 2026-12-14
- **Deciders:** Teburu project owner (@icepuma), formula implementation review
- **Related:** [ADR-0004](0004-formula-calc-abi.md) · [CHECKLIST.md](../plan/CHECKLIST.md) `M4-08` · `crates/teburu-formula`

## Context

OOXML stores worksheet formulas in invariant A1 notation (English function names, comma separators, period decimal). Shared formulas in OOXML store one master formula plus a range; member formulas are derived by relative-reference translation, not by storing R1C1 text. VBA's object model exposes `.FormulaR1C1` as an alternate syntax, and Excel users may type R1C1 notation when that mode is enabled in the UI.

A lexer that greedily treats `R1C1`/`R[1]C[1]`-style tokens as names or A1-like identifiers can silently misparse R1C1 formulas, which is worse than a clear rejection.

## Decision

1. The `teburu-formula` front end parses **A1-notation** formulas only (invariant Excel syntax, optional leading `=`). Canonical printing emits A1 notation.
2. R1C1-shaped lexemes are explicitly recognized and rejected with a typed `UnsupportedR1C1` parse error (with span). They are never silently misparsed as A1 references or identifiers.
3. Shared-formula translation and reference shifting operate on the A1 AST/reference flags (relative vs absolute) in the binder layer; they do not require R1C1 text parsing.
4. If R1C1 conversion is needed later for VBA `.FormulaR1C1` or host APIs, it belongs in a binder/translation layer that converts R1C1 input into the same AST/reference representation and prints A1. Adding full R1C1 parsing later is allowed by a superseding/extending ADR but is not required for the front end now.
5. LET/LAMBDA parameter names and function names that resemble R1C1 tokens are handled by context by the binder; the parser's explicit R1C1 rejection applies to reference-shaped tokens in reference positions.

## Consequences

- No silent R1C1 misparsing; diagnostics are explicit and testable.
- The parser stays smaller and focused on the format OOXML actually stores.
- VBA object-model code that reads/writes `.FormulaR1C1` must implement R1C1-to-AST/A1 conversion in `teburu-vba` (or a shared translation module) before calculation/emission; until then unsupported R1C1 operations return typed errors rather than corrupt formulas.
- Tests cover R1C1-shaped tokens returning `UnsupportedR1C1`, plus A1 round-trips and shared-formula reference flags.

## Alternatives considered

- **Full R1C1 parser in the front end now:** deferred; adds grammar/ambiguity surface without being needed by OOXML storage or A1 formulas.
- **Treat R1C1 tokens as names/A1 refs:** rejected; silent semantic corruption.
