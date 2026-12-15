# Reviewer guide: worksheet functions

Review against the inventory entry and `DEFINITION-OF-DONE.md`. Reject silent
stubs, undocumented approximations, and expected values recorded from the
implementation itself.

## Metadata and catalog

- [ ] Canonical name, arity, category, family, aliases, prefix, volatility, and
      capabilities match the inventory and Microsoft documentation.
- [ ] Registry registration rejects duplicate names/aliases; the dashboard is
      regenerated and `functions check` passes.
- [ ] State is honest: `conformance_pending` has a reason; capability/excluded
      entries have capability lists or ADR references.
- [ ] No unimplemented placeholder is registered as `supported`.

## Semantics

- [ ] Documented argument order and omitted-argument defaults are correct.
- [ ] Coercion uses shared helpers; blank/empty, booleans, text-number, errors,
      and references behave as documented.
- [ ] Error values and error types match documentation (`#VALUE!`, `#NUM!`,
      `#DIV/0!`, `#N/A`, `#REF!`, `#NAME?`, `#CALC!`).
- [ ] Arrays/references lift or shape correctly; shape mismatch is deterministic.
- [ ] Rounding/ties, negative zero, overflow/underflow, huge lengths, and
      date-system boundaries are handled without panic.
- [ ] Locale/date/clock/RNG/capabilities are injected; no ambient host state.

## Number formats

For `TEXT`/`DOLLAR`/`FIXED`/`VALUE`/`NUMBERVALUE`:

- [ ] Uses `teburu_calc::format`, not a private parser.
- [ ] Section selection, conditions, decimals/grouping/scaling, `%`, scientific,
      fractions, date/time tokens, literals/escapes, and `@` covered by tests.
- [ ] Golden tables are independent of the engine and include malformed codes,
      locale separators, 1900/1904 serials, and serial 60.
- [ ] Unsupported/approximated tokens are documented and typed/fallback behavior
      is tested.

## Tests and evidence

- [ ] Happy/edge/error/coercion/array/omitted/locale tests exist in the right
      suite; assertions are specific, not snapshots of current output.
- [ ] Numeric functions have documented tolerances.
- [ ] Fixtures/synthetic values are traceable to Microsoft documentation or an
      independent reference.
- [ ] No `todo!`, `unimplemented!`, untrusted-input panic, or unbounded allocation.
- [ ] CI-equivalent commands in `DEFINITION-OF-DONE.md` pass (including MSRV,
      rustdoc, wasm32, clippy, fmt, and xtask checks).

## Performance

- [ ] Hot-path implementations avoid accidental O(n²) scans, repeated reference
      materialization, and unbounded allocations.
- [ ] Loops over user-controlled sizes consume fuel and honor array limits.
- [ ] A benchmark/profiling note exists where the plan requires one.
