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
| Bounded regex engine | `crates/teburu-calc/src/regex.rs`, ADR-0023 |
| Built-in families | `crates/teburu-calc/src/builtins/{logical,math,text,date,lookup,grouping,array,lambda,financial,engineering,database,capability_cube,capability_web,capability_helpers,ets}.rs` |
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
  absent, return the documented Excel error and record a capability diagnostic
  through `ctx.record_capability_issue(function, capability)`; never fabricate
  data or perform ambient I/O. Inventory entries stay `capability_gated` with
  `implementation: "registry"` when the registered implementation returns the
  documented unavailable/error result and supports injected host mocks.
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
- Read separators, currency, date order, and month/weekday names from
  `ctx.locale()` (`en-US`, `de-DE`, `fr-FR`, `es-ES`, `ja-JP`; custom locales
  default English names); read date epoch from `ctx.date_system()`. Never read
  host locale/environment. See `PARITY-NOTES.md` `LOCALE-001` for documented
  gaps.
- Use injected clock/RNG/capabilities for volatile/environment-dependent work.
- Hidden/filtered row behavior for aggregates uses
  `FunctionContext::row_hidden`/`row_filtered` (backed by
  `CalcEnvironment::is_row_hidden`/`is_row_filtered`); use
  `FunctionContext::cell_formula_mentions` for deterministic nested-call
  suppression (`SUBTOTAL`/`AGGREGATE`).

## Capability functions and deterministic mocks

Host-dependent functions (`WEBSERVICE`, `CUBE*`, `STOCKHISTORY`, `IMAGE`, `RTD`,
`FIELDVALUE`, `ENTITY`, `GETPIVOTDATA`, `DETECTLANGUAGE`/`ai`, `TRANSLATE`/
`transform`, and any future capability-gated entries) declare metadata
capabilities via `.with_capability("...")` per ADR-0025. The
calculation engine never touches the network, filesystem, or host UI; the
embedding host injects deterministic string capabilities through
`CalcEnvironment::capability`, with `MockEnvironment::with_capability` in tests
and headless use.

`builtins/capability_helpers.rs` documents the shared payload grammar used by
the built-in capability functions:

- `<capability>.<FUNCTION>.<args>` (arguments joined by `|`) then
  `<capability>.<FUNCTION>` then base `<capability>`
  (`DETECTLANGUAGE`: `ai.DETECTLANGUAGE.<text>`; `TRANSLATE`:
  `transform.TRANSLATE.<text>|<source>|<target>` with omitted languages as
  empty segments);
- payload values parse as numbers, text, `num:`/`text:`/`str:`/`bool:`,
  `array:r1c1,r1c2;r2c1,r2c2` (quoted cells supported), Excel error literals,
  or the state tokens `pending`/`enabled`/`ready`/`mock` -> `#GETTING_DATA`
  and `blocked`/`denied` -> `#BLOCKED!`;
- a missing required capability returns the function's documented Excel error
  (`#N/A`, or `#REF!` for `GETPIVOTDATA`) and emits a
  `TB-CALC-CAPABILITY-UNAVAILABLE` diagnostic through
  `FunctionContext::record_capability_issue` (the default trait method is a
  no-op for custom contexts that do not report diagnostics; the evaluator
  records category `capability`, severity `warning`).

`WEBSERVICE` adds deterministic URL checks (`http://`/`https://` only),
optional `network.allowlist` (comma-separated hosts, `*.domain` wildcard),
request/response byte caps read from `network.max_request_bytes` (default
2048) and `network.max_response_bytes` (default 65536), and simulated timeout
via `network.timeout_ms` (default 5000) plus `network.latency.<url>`; response
bodies are injected as `network.response.<url>`. No async/ambient transport is
available in this slice: pending payloads surface `#GETTING_DATA` and timeouts
or denied/size-limited requests surface `#VALUE!`. The host transport/capability
contract and payload grammar are tracked in `PARITY-NOTES.md` `WEB-003`.

`FILTERXML` is implemented with a bounded in-house XML parser/XPath subset and
requires no capability; its limits and supported XPath subset are documented in
`PARITY-NOTES.md` `WEB-002`, and input/size/depth cap breaches return typed
`EvalError::ResourceLimitExceeded` diagnostics.

## Regex and legacy byte text functions

`REGEXTEST`, `REGEXEXTRACT`, and `REGEXREPLACE` use the in-house bounded engine
in `teburu_calc::regex` (ADR-0023). Do not add a private regex parser in the
text module. Argument modes, character positions, supported dialect, step/input
caps, and typed `RegexError` -> `EvalError::ResourceLimitExceeded` mapping live
in ADR-0023 and `PARITY-NOTES.md` `REGEX-001`. Invalid patterns/arguments return
`#VALUE!`; no match returns `#N/A`.

The `*B` functions (`FINDB`, `LEFTB`, `LENB`, `MIDB`, `REPLACEB`, `RIGHTB`,
`SEARCHB`) use the shared deterministic width policy documented in
`PARITY-NOTES.md` `TEXT-005` (ASCII 1 byte, other Unicode scalar values 2
bytes, whole-character boundaries). `ASC`/`DBCS`/`JIS` are limited to
full-width/half-width ASCII and ideographic space (documented
`conformance_pending`). `BAHTTEXT` implements documented Thai baht/satang word
rules; `PHONETIC` returns deterministic original/upper-left text because
furigana runs are not modeled (`conformance_pending`).

## Custom and host functions

Custom functions register through the same metadata-driven ABI
(`FunctionRegistry::register`, `register_closure`, `register_arc`,
`register_factory`) with explicit canonical name, arity, category, origin
(`FunctionOrigin::Custom`/`Host`/`Vba`), volatility, argument mode, array
behavior, and capabilities. The closure template at the top of
`teburu-calc/src/helpers.rs` is a compiling example; custom functions receive
`FunctionContext` helpers for coercion, arrays, references, lazy evaluation,
fuel, locale/date-system, and capabilities. Registered custom names are added
to binder extra-function resolution through `extra_function_names`; unknown
names remain `#NAME?` plus diagnostics. Keep host callbacks synchronous and
deterministic in this slice; native/WASM bridge implications are recorded in
ADR-0004/ADR-0005 and the `M6-18` follow-up notes.

## Number formatting

`TEXT`, `DOLLAR`, `FIXED`, `VALUE`, and `NUMBERVALUE` share
`teburu_calc::format`; `FORMATNUMBER` validates its format code through the
same engine and preserves the runtime value (preferred display-format metadata
is not stored on calc values, documented `conformance_pending`). The engine owns
sections/conditions, decimals, grouping, scaling, percentages, scientific,
simple fractions, date/time tokens, localized month/weekday names from the
injected `Locale`, currency literals, `_`/`*` approximations, and `@`. See
`FORMAT-ENGINE.md` for the exact scope and unsupported tokens. Do not implement
private format parsers in a function.

## Resource budgets and hidden rows

- New array/matrix/ETS functions must honor `ctx.max_array_cells()` (via
  `ctx.make_array` or pre-checks), consume `ctx.consume_fuel` in user-sized
  loops, and return typed `FunctionError::Eval(EvalError::...)` for budget
  breaches. Deterministic caps include matrix dimension `128`
  (`matrix_dimension`), ETS observations `10_000` (`ets_points`), complex text
  input `32_767` bytes (`complex_text_length`), and regex caps from ADR-0023
  (`regex_*`).
- Prefer mapping non-finite numeric results to `#NUM!`/documented Excel errors
  (`number_value`), never returning NaN/Inf.
- Hidden/filtered rows are injected through
  `CalcEnvironment::is_row_hidden`/`is_row_filtered` and
  `MockEnvironment::with_hidden_row(s)`/`with_filtered_row(s)`; nested
  `SUBTOTAL`/`AGGREGATE` suppression uses
  `FunctionContext::cell_formula_mentions` (literal-skipping deterministic
  scanner). OOXML imports hidden flags. Supply filtered rows separately
  (`MATH-002`).

## Feature families

`teburu-calc` features: `family-all` (default umbrella), `logical`, `math`,
`statistical`, `text` (enables `format`), `date`, `lookup`, `array`, `lambda`,
`financial`, `engineering`, `database`, `cube`, `web`, and `format`.
`teburu-functions` forwards the same names, but its workspace dependency still
inherits `teburu-calc` default features at MSRV 1.89; verify trimmed builds with
`cargo check -p teburu-calc --no-default-features --features <family>`. Trimming
features must leave the crate compiling and `with_builtins()` registering the
retained families; the default build must keep all existing tests passing.
New completion functions live in their existing families: math (trig/matrix/
`SUMSQ`/`PERCENTOF`/hidden-row aggregates), lookup (`GROUPBY`/`PIVOTBY`/
`TRIMRANGE`), statistical (`FORECAST.ETS*`), and text (`BAHTTEXT`/`PHONETIC`/
`FORMATNUMBER`/`DETECTLANGUAGE`/`TRANSLATE`).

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
- `crates/teburu-calc/tests/functions_financial.rs` (M6-12 TVM/cash-flow/depreciation/bonds)
- `crates/teburu-calc/tests/functions_engineering.rs` (M6-13 base/bitwise/complex/Bessel/CONVERT)
- `crates/teburu-calc/tests/functions_database.rs` (M6-14 `D*` functions and criteria)
- `crates/teburu-calc/tests/functions_capability.rs` (M6-14 cube/web/external capabilities and FILTERXML)
- `crates/teburu-calc/tests/functions_regex_text.rs` (M6-07 regex, `*B`, ASC/DBCS/JIS, limits/ReDoS)
- `crates/teburu-calc/tests/functions_math_completion.rs` (trig/matrices/SUMSQ/PERCENTOF, hidden/nested SUBTOTAL/AGGREGATE, budgets)
- `crates/teburu-calc/tests/functions_dynamic_completion.rs` (`GROUPBY`/`PIVOTBY`/`TRIMRANGE`)
- `crates/teburu-calc/tests/functions_ets.rs` (`FORECAST.ETS*`)
- `crates/teburu-calc/tests/functions_text_completion.rs` (`BAHTTEXT`/`PHONETIC`/`FORMATNUMBER`/AI capability functions)
- `crates/teburu-calc/tests/functions_locale_matrix.rs` (M6-16 five-locale matrix)
- `crates/teburu-calc/tests/functions_accuracy_completion.rs` (M6-17 identities, extremes, determinism, budgets)
- Unit tests next to the format engine, special functions, regex engine, and family modules.

Use `Fixture::eval_*` helpers for formula-level behavior, and dependency-free
unit tests for pure helpers/golden tables. Include array/reference/omitted/
locale cases explicitly.
