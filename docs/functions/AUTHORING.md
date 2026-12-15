# Authoring worksheet functions

## Where code lives

| Concern | Location |
|---|---|
| Runtime values, coercion, operators, criteria | `crates/teburu-calc/src/{value,coerce,operators,criteria}.rs` |
| Number-format engine | `crates/teburu-calc/src/format.rs` |
| Function ABI/registry | `crates/teburu-calc/src/registry.rs` |
| Shared authoring helpers | `crates/teburu-calc/src/helpers.rs` |
| Statistical helpers | `crates/teburu-calc/src/builtins/{stat_helpers,statistical,distributions,regression}.rs` |
| Special math kernels | `crates/teburu-calc/src/special.rs` |
| Built-in families | `crates/teburu-calc/src/builtins/{logical,math,text,date,lookup,array,lambda}.rs` |
| Composition/feature forwarding | `crates/teburu-functions/src/lib.rs` |
| Catalog/coverage | `docs/functions/inventory.json`, dashboard, this directory |

`teburu-calc` must never depend on `teburu-functions`. The facade composes the
registry; `teburu-functions` re-exports composition helpers and forwards
additive family features.

## Registration template

```rust
register_native(
    registry,
    meta("MYFUNCTION", 1, Some(2), FunctionCategory::Math)
        .with_array_behavior(ArrayBehavior::ElementwiseLifted),
    "MYFUNCTION",
    fn_myfunction,
)?;
```

Rules:

- Canonical names are uppercase, prefix-free (`_xlfn`/`_xlws` are handled by the
  registry/parser); add legacy aliases with `.with_alias`/`.with_aliases`.
- Declare the true minimum arity including omitted placeholders, and `None` for
  variadic functions. The evaluator validates arity before the body.
- Set `ArgMode::Reference` only when geometry/reference iteration is required;
  `ArgMode::Lazy` only for short-circuiting/special forms. Default is `Value`.
- Set `Volatility::Volatile` only for clock/RNG/environment-dependent functions,
  and use `ctx.environment()`/`ctx.environment_mut()`.
- Declare `capabilities` for host-dependent functions. If the capability is
  absent, return the documented Excel error/diagnostic; never fabricate.
- Array behavior is advisory metadata **and** an implementation obligation:
  `ElementwiseLifted` functions must lift arrays themselves via `lift_unary`;
  `ArrayAware` functions must shape results with `ctx.make_array`.
- `LET`/`LAMBDA` are bound-IR special forms, not registry functions.

## Shared helpers

Use `crate::helpers`/`super` helpers instead of duplicating ABI boilerplate:

- `arg_value` (evaluated/dereferenced), `arg_raw` (references preserved),
  `arg_number`, `arg_number_or`, `arg_text`, `arg_bool_or`.
- `is_missing_slot` for omitted arguments/defaults.
- `lift_unary` for elementwise arrays.
- `value_to_array` for array/reference materialization; `reference_populated_values`
  for sparse range iteration.
- `number_value` maps non-finite results to `#NUM!`.
- `trunc_i64` for representable integer truncation.
- `ctx.consume_fuel` in loops over user-controlled sizes.

## Coercion, errors, locale, dates

- Coerce through `coerce_to_number`/`coerce_to_text`/`coerce_to_bool`; do not
  parse numeric text ad hoc. `parse_number_text_with_separators` backs `VALUE`
  and `NUMBERVALUE`.
- Excel errors are `Value::Error(ExcelError::*)`, not API errors. Use
  `Err(ExcelError::Value.into())` for argument/domain errors, `#NUM!` for
  overflow/domain, `#DIV/0!` for division by zero, `#N/A` for no match.
- Never panic on untrusted input: checked arithmetic, saturating lengths, no
  unchecked indexing, no `unwrap` unless the invariant is local and proven.
- Read separators from `ctx.locale()`; read date epoch from `ctx.date_system()`.
  Month/day names are currently invariant English (documented gap for localized
  cultures).
- Use injected clock/RNG/capabilities for volatile/environment-dependent work.

## Number formatting

`TEXT`, `DOLLAR`, `FIXED`, `VALUE`, and `NUMBERVALUE` share
`teburu_calc::format`. The engine owns sections/conditions, decimals, grouping,
scaling, percentages, scientific, simple fractions, date/time tokens, currency
literals, `_`/`*` approximations, and `@`. See `FORMAT-ENGINE.md` for the exact
scope and unsupported tokens. Do not implement private format parsers in a
function.

## Feature families

`teburu-calc` features: `family-all` (default umbrella), `logical`, `math`,
`statistical`, `text` (enables `format`), `date`, `lookup`, `array`, `lambda`,
`format`. `teburu-functions` forwards the same names. Trimming features must leave the
crate compiling and `with_builtins()` registering the retained families; the
default build must keep all existing tests passing.

## Catalog and dashboard workflow

1. Add/update the inventory entry (`docs/functions/inventory.json`) with
   documented arity, aliases, prefix, volatility, capabilities, and state
   `pilot`.
2. Implement in the correct family module; add rustdoc and tests.
3. Add fixtures/golden tables independent of the implementation.
4. Record limitations in `PARITY-NOTES.md`.
5. Promote the state to `conformance_pending` or `supported` only when
   `DEFINITION-OF-DONE.md` is satisfied.
6. Run `cargo xtask functions dashboard`, then `cargo xtask functions check`.
7. Use `cargo xtask functions scaffold <family> <NAME>` to start a checklist
   file under `docs/functions/scaffolds/`.

## Tests

Mirror the existing integration suites:

- `crates/teburu-calc/tests/functions.rs` (core pilot)
- `crates/teburu-calc/tests/functions_more.rs` (arrays/reference/date)
- `crates/teburu-calc/tests/functions_wave.rs` (M6 text/math/date waves)
- `crates/teburu-calc/tests/functions_wave1.rs` (M6-06 reshaping/info/reference)
- `crates/teburu-calc/tests/functions_statistical.rs` (M6-10 statistical aggregates/conditionals)
- `crates/teburu-calc/tests/functions_distributions.rs` (M6-11 distributions/tests/regression)
- `crates/teburu-calc/tests/functions_locale.rs` (M6-16 locale/culture and extreme fixtures)
- `crates/teburu-calc/tests/functions_accuracy.rs` (offline accuracy identities/inverse harness)
- Unit tests next to the format engine, special functions, and family modules.

Use `Fixture::eval_*` helpers for formula-level behavior, and dependency-free
unit tests for pure helpers/golden tables. Include array/reference/omitted/
locale cases explicitly.
