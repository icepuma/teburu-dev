# Worksheet-function governance

This directory owns Teburu's checked-in worksheet-function catalog, coverage
dashboard, authoring rules, and per-function Definition of Done. The function
registry in `teburu-functions` is the implementation authority; the inventory is the
catalog/baseline authority.

## Files

| File | Purpose |
|---|---|
| `inventory.json` | M6-01 snapshot of Microsoft's official Excel worksheet-function reference: canonical names, category/family, descriptions, per-function Microsoft documentation URLs, version markers, `_xlfn`/`_xlws` prefixes, aliases, volatility, capability needs, and coverage state. |
| `dashboard.json` / `dashboard.md` | Generated coverage views (counts by state/family, per-function state and module links). Never edit by hand. |
| [`../okf/`](../okf/index.md) | Generated OKF v0.3 knowledge bundle rendered at [teburu.dev/docs](https://teburu.dev/docs/): usage guide, gap register, verification notes, family concepts, and a structured function index. Never edit by hand. |
| `AUTHORING.md` | How to add a function, choose metadata, use coercion/array/locale/format helpers, and register tests. |
| `DEFINITION-OF-DONE.md` | The per-function Definition of Done; a function is not `supported` until every item is satisfied or explicitly waived in the parity notes. |
| `REVIEWER-GUIDE.md` | Reviewer checklist for semantics, fixtures, errors, arrays, locale, and performance. |
| `FORMAT-ENGINE.md` | Scope, grammar, approximations, and unsupported tokens of `teburu_calc::format`. |
| `PARITY-NOTES.md` | Function-wave parity notes that should be folded into `docs/UNVERIFIED-PARITY.md` by its owner. |
| `scaffolds/` | Generated implementation scaffolds (`cargo xtask functions scaffold <family> <NAME>`). |

## Baseline source and retrieval

- **Source:** [Excel functions (alphabetical)](https://support.microsoft.com/en-us/office/excel-functions-alphabetical-b3944572-255d-4efb-bb96-c6d90033e188), Microsoft Support.
- **Retrieved:** 2026-12-15 by live HTTP fetch of the official page.
- **Recorded evidence:** source URL/title/publisher/retrieval date/baseline and the
  SHA-256 of the fetched page text are stored in `inventory.json` under `source`.
- **Per-function documentation links:** each entry carries `documentation_url`, taken
  from the official Excel functions alphabetical page links. The three supplemental
  Teburu distribution extensions (`LOGISTIC.DIST`, `LAPLACE.DIST`, `UNIFORM.DIST`)
  link to the official reference index and carry a `documentation_note` because
  Microsoft does not list them.
- **Scope:** 523 baseline canonical worksheet-function entries after normalizing
  the page's `BETA.INVn` typo and treating `CONCATENATE` as the registry alias of
  `CONCAT`, plus 3 supplemental M6-11 distribution entries (`LOGISTIC.DIST`,
  `LAPLACE.DIST`, `UNIFORM.DIST`) supported as Teburu extensions; the
  inventory currently contains 526 entries.
- **Known source limitation:** the alphabetical reference page lists names,
  categories, descriptions, and version markers but **not per-function
  signatures/arity**. Implemented entries carry arity from registry metadata;
  `not_started`/`capability_gated`/`excluded_by_adr` entries may have `null`
  arity until their implementation slice records it. This limitation is also
  stored in `source.limitations`.
- **Excluded from the catalog:** dot-function extension members
  (`.GetFieldNames()`, `.GetFields()`, `.SetFields()`, ...) appear on the page
  but are not worksheet functions; they are outside this inventory's scope per
  the plan README (add-ins/Office Scripts/dot functions). `CALL`,
  `REGISTER.ID`, and `EUROCONVERT` remain in the inventory as
  `excluded_by_adr` so the exclusion is visible.
- **B-variants:** `FINDB`, `LEFTB`, `LENB`, `MIDB`, `REPLACEB`, `RIGHTB`, and
  `SEARCHB` are separate entries (byte-mode behavior), not aliases.

## States

| State | Meaning |
|---|---|
| `not_started` | Cataloged but no implementation. A reason is encouraged for deferred families/functions. |
| `pilot` | Implementation exists but coverage/fixtures are still being completed; not claimable as supported. |
| `implemented` | Code and basic tests landed; documentation/fixture review not complete. |
| `conformance_pending` | Implemented and tested, but a documented limitation/parity gap remains. **Requires a reason.** |
| `supported` | Definition of Done satisfied: metadata, implementation, rustdoc, happy/edge/error/coercion/array/omitted-argument/locale tests, spec-derived fixtures, parity notes, and dashboard entry. |
| `capability_gated` | Needs a host capability/provider. **Requires `capabilities` and a reason.** Registered implementations may use this state when they return the documented unavailable/Excel-compatible error (and diagnostic) without the capability and support deterministic injected mocks with it. |
| `excluded_by_adr` | Deliberately outside the built-in worksheet-function scope. **Requires an ADR reference and reason.** |

Implemented states (`pilot`, `implemented`, `conformance_pending`, `supported`)
must have `implementation` set to `registry`, or `evaluator` for the documented
`LET`/`LAMBDA` special forms. `capability_gated` entries may use
`implementation: "registry"` when a capability-checking implementation is
registered (metadata/inventory arity, aliases, prefixes, and capabilities are
still validated) or `none` while unimplemented. `not_started` entries must not
claim an implementation.

## Commands

```bash
# Validate inventory schema/source, registry ↔ inventory consistency,
# capability/ADR reasons, and dashboard freshness.
cargo run --locked --package xtask -- functions check

# Regenerate dashboard.json + dashboard.md after changing inventory states.
cargo run --locked --package xtask -- functions dashboard

# Verify the dashboard is fresh without writing.
cargo run --locked --package xtask -- functions dashboard --check

# Regenerate the OKF v0.3 bundle rendered by teburu.dev/docs.
cargo run --locked --package xtask -- functions okf

# Verify the OKF bundle is fresh without writing.
cargo run --locked --package xtask -- functions okf --check

# Print state totals.
cargo run --locked --package xtask -- functions list

# Create a review scaffold for a new function.
cargo run --locked --package xtask -- functions scaffold math MYFUNCTION
```

CI runs `functions check` (which includes dashboard and OKF bundle freshness)
alongside the dependency-direction check. The check fails on broken JSON/schema,
missing source metadata, duplicate/unknown entries, invalid states, missing
reasons/ADR/capability lists, registry functions absent from the inventory,
inventory entries that falsely claim a registry implementation, metadata/arity/
alias/prefix/capability mismatches (including capability-gated registered
functions), and stale dashboards or OKF files. The public `/docs/` page at
[teburu.dev/docs](https://teburu.dev/docs/) renders the OKF bundle from
`packages/site`; run `bun run check` in `packages/site` after changing it.
`not_started` is allowed for
waves not yet delivered; a 1.0 gate will additionally require every catalog
entry to be accounted for by an implemented/capability/excluded disposition.

## Registry and feature packs (M5-23)

`teburu-calc` defines the function ABI and evaluates formulas with a caller-supplied
registry. [teburu-functions](../../crates/teburu-functions/src/lib.rs) owns
the built-in families, their feature flags and their integration tests.
Use `teburu_functions::builtin_registry()` for the selected families or
`register_builtin_functions` to populate an existing registry. The default
`family-all` feature selects all families. Cargo combines features across
dependencies, so check individual packs in isolation.

```bash
cargo test --locked -p teburu-functions --no-default-features --lib
for f in logical math statistical text date lookup array lambda financial engineering database cube web format; do
  cargo test --locked -p teburu-functions --no-default-features --features "$f" --lib
done
cargo test --locked -p teburu-functions --all-features
cargo test --locked -p teburu --test feature_packs
```

See the [migration guide](../MIGRATION.md) for direct users of the calculation API.

## Current coverage (M6 waves 1-10 + completion slice)

See `dashboard.md` for the live counts. The default feature build registers 521
canonical functions across 526 catalog entries (507 `supported`, 0
`conformance_pending`, 16 `capability_gated`, 3 `excluded_by_adr`, and 0
`not_started`; `LET`/`LAMBDA` are evaluator special forms and the three
add-in/automation entries are excluded by ADR-0004/ADR-0025).

Delivered in the M6-06/M6-10/M6-11 slice:

- Wave 1 completion: array reshaping (`TOCOL`, `TOROW`, `WRAPROWS`, `WRAPCOLS`,
  `TAKE`, `DROP`, `CHOOSEROWS`, `CHOOSECOLS`, `EXPAND`, `VSTACK`, `HSTACK`,
  `TRANSPOSE`) and information/reference completion (`CELL`, `INFO`, `ISEVEN`,
  `ISODD`, `ISNONTEXT`, `SUMIF`-style shorter `SUBTOTAL` function-number guard,
  plus `SHEET`/`SHEETS`/`AREAS`/`ADDRESS`/`FORMULATEXT` edge tests).
- Statistical aggregates and conditionals (`AVERAGE*`, `COUNT*`, `COUNTBLANK`,
  `COUNTIF(S)`, `AVERAGEIF(S)`, `MAXIFS`/`MINIFS`, `MEDIAN`, `MODE*`,
  `LARGE`/`SMALL`, `RANK*`, percentiles/quartiles/percent ranks, `STDEV*`,
  `VAR*`, correlation/covariance, `DEVSQ`, `AVEDEV`, `GEOMEAN`, `HARMEAN`,
  `TRIMMEAN`, `SKEW*`, `KURT`, `FREQUENCY`, `MAXA`/`MINA`) with streaming sparse
  reference aggregation and shared criteria helpers.
- Distributions, inverses, hypothesis tests, and regression
  (`NORM.*`/`LOGNORM.*`/`PHI`/`GAUSS`, gamma/beta/chi-square/t/F/binomial/
  negative-binomial/hypergeometric/Poisson/exponential/Weibull/logistic/
  Laplace/uniform families, `CONFIDENCE.*`, `Z.TEST`, `CHISQ.TEST`, `T.TEST`,
  `F.TEST`, `PROB`, `STANDARDIZE`, `FISHER*`, `BINOM.DIST.RANGE`,
  `FORECAST.LINEAR`/`TREND`/`GROWTH`/`LINEST`/`LOGEST`/`SLOPE`/`INTERCEPT`/
  `RSQ`/`STEYX`/`PEARSON`) plus all legacy compatibility entries.
- Shared deterministic special-function kernels in `teburu_calc::special` and
  locale/accuracy test matrices in
  `crates/teburu-functions/tests/functions_{wave1,statistical,distributions,locale,accuracy}.rs`.

Delivered in the M6-07/M6-12/M6-13/M6-14 slice:

- Financial (55): all TVM, cash-flow (`NPV`/`XNPV`/`IRR`/`XIRR`/`MIRR`),
  depreciation (`SLN`/`SYD`/`DB`/`DDB`/`VDB`/`AMORDEGRC`), basis
  0-4 day-count helpers, coupon/bond/T-bill/securities (`ACCRINT*`, `COUP*`,
  `DISC`, `DURATION`, `INTRATE`, `MDURATION`, `PRICE*`, `RECEIVED`, `TBILL*`,
  `YIELD*`, odd first/last coupon variants), `ISPMT`, `EFFECT`/`NOMINAL`,
  `DOLLARDE`/`DOLLARFR` with deterministic bounded Newton/bisection solvers;
  odd coupons, VDB and AMORDEGRC use local conventions (`FIN-*`).
- Engineering (54): two's-complement base conversions, bounded bitwise
  functions, complex/`IM*` functions with strict parsing and `i`/`j` suffix
  formatting, deterministic Bessel series/asymptotic, `ERF*`/`ERFC*`, `DELTA`,
  `GESTEP`, and full `CONVERT` unit/prefix tables including temperature,
  binary prefixes, and compound area/volume units (`ENG-*`).
- Database (12): all `D*` functions over database/field/criteria ranges using
  the shared criteria engine with field/header/blank/error semantics (`DB-001`).
- Web/cube/external capability functions (14): `ENCODEURL`, pure bounded
  `FILTERXML` (bounded XPath expressions), `WEBSERVICE` transport mock
  with allowlist/size/timeout limits, cube/OLAP `CUBE*`, `STOCKHISTORY`,
  `IMAGE`, `RTD`, `FIELDVALUE`, `ENTITY`, `GETPIVOTDATA`, `HYPERLINK`;
  capability-gated entries return Excel-compatible unavailable errors plus
  `TB-CALC-CAPABILITY-UNAVAILABLE` diagnostics and support deterministic mock
  capabilities (`WEB-*`).
- Text/regex (13): bounded in-house regex engine with ADR-0023 for
  `REGEXTEST`/`REGEXEXTRACT`/`REGEXREPLACE` (step/input/pattern/ReDoS limits,
  typed limit errors), legacy `*B` byte functions with documented width policy,
  and `ASC`/`DBCS`/`JIS` width conversions for ASCII, space, Japanese punctuation and katakana. See `TEXT-005` for the Unicode scope.

Delivered in the M6 completion slice (zero `not_started`):

- Math completion: `ACOT`, `ACOTH`, `COT`, `COTH`, `CSC`, `CSCH`, `SEC`,
  `SECH`, `MDETERM`, `MINVERSE`, `MMULT`, `MUNIT`, `SUMSQ`, `PERCENTOF`
  (partial-pivoting matrix solvers, 128×128 dimension cap, array/fuel budgets,
  documented domain/error behavior); `SUBTOTAL`/`AGGREGATE` now honor injected
  hidden/filtered row hooks and nested aggregate suppression. A column name
  such as `Sales[SUBTOTAL(9)]` does not suppress the cell value
  (`crates/teburu-functions/tests/functions_math_completion.rs`).
- Use `A1.:D8` to trim leading blank rows and columns, `A1:.D8` for trailing
  blanks and `A1.:.D8` for both. The printer writes equivalent `TRIMRANGE`
  calls. Use the function to set different row and column modes.
- Use `=GROUPBY(A2:B20,C2:C20,SUM,0,2)` for subtotals after each parent.
  Use `-2` to put them first. Table mode sorts fields independently and
  excludes subtotals. `PIVOTBY` applies depth separately to each axis.
  Use `=GROUPBY(A2:B20,C2:C20,HSTACK(SUM,MAX),0,0,{1,-2})` to show
  the sum and maximum side by side. This sorts the second field in descending
  order inside each parent. Use `VSTACK(SUM,MAX)` for two rows per group.
  A sort vector can include field columns only. Use one index to sort by value.
  With headers on, each pivot column field has its own row.
  You can also put function names in a row of cells and sort keys in a column.
  For example, put `COUNT` in D1, `COUNTA` in E1, `-1` in F1 and `2` in F2.
  Use `=GROUPBY(A2:B20,C2:C20,D1:E1,0,0,F1:F2)`. Error cells count for
  `COUNTA` only. For variance or standard deviation, use `VAR.S` and `STDEV.S`
  for a sample, or `VAR.P` and `STDEV.P` for the population.
- Use `teburu::presentation::evaluate` to read direct styles, protection and column widths for `CELL`. Apply its returned plan to save `FORMATNUMBER` preferences.
- Use `=FILTERXML(A1,"//item[@cost>=10 and @ready='yes'][last()]")` for
  the last matching item under each parent. Predicates run from left to right.
  For XML with prefixes, use `=FILTERXML(A1,"//*[local-name()='item' and namespace-uri()='urn:shop']")`.
  This selects the same namespace even if the prefix changes. Use `//p:*` for
  the literal prefix `p`. A bare name matches the local name in any namespace.
  Use `[normalize-space()='in stock']` to compare text with repeated spaces.
  The result retains the original spaces. Use `/r/item/namespace::p` to read the URI for prefix `p`.
  Use `/r/namespace::*[name()='']` for the default namespace.
  This axis must be the last step. Each selection allows 65,536 units of work
  (one per binding plus the matched prefix and URI bytes) and 8,192 results.
  Use `//item[2]/preceding-sibling::item[1]` to select the previous item.
  Use `concat(count(//price),'-',sum(//price))` for scalar output.
  Arithmetic operators, variables and extension functions are unsupported.
- Time-series forecasting: `FORECAST.ETS`, `FORECAST.ETS.CONFINT`,
  `FORECAST.ETS.SEASONALITY`, `FORECAST.ETS.STAT` with deterministic additive
  Holt/Holt-Winters fitting, seasonality detection, missing-data completion,
  duplicate aggregation, and statistics/confidence layout
  (local model tested in `functions_ets.rs`).
- Text/capability completion: `BAHTTEXT` (Thai baht/satang text),
  `PHONETIC` (stored readings with uncovered text preserved), `FORMATNUMBER` (shared format-engine validation,
  value-preserving, with opt-in display preferences), and capability-gated Microsoft 365
  service functions `DETECTLANGUAGE` (`ai`) and `TRANSLATE` (`transform`) with
  deterministic mock payload contracts, `#N/A` + diagnostic when absent, and no
  ambient network (`functions_text_completion.rs`, ADR-0025).
- Locale/culture matrix (`en-US`, `de-DE`, `fr-FR`, `es-ES`, `ja-JP` plus
  custom): numeric/currency parsing/formatting, localized date names/order,
  criteria, and case conversion with no host-locale leakage
  (`functions_locale_matrix.rs`).
- Accuracy/determinism audit: closed-form identities, extreme/domain fixtures,
  repeated-run equality, resource-budget diagnostics, and inventory audit
  (`functions_accuracy_completion.rs`, `PARITY-NOTES.md` `NEW-*`/`LOCALE-*`/
  `AUDIT-*`).

`LOGISTIC.DIST`, `LAPLACE.DIST`, and `UNIFORM.DIST` use the four-argument
signatures in [the local contract](PARITY-NOTES.md#local-support).
Capability-gated entries declare
capabilities and deterministic mock contracts (ADR-0025).

## How to verify a function

1. Check the [dashboard](dashboard.md) for the function name and status.
2. Use the [test map](../CONFORMANCE.md#tests-for-open-cases) to find the
   relevant suite and the cases that need comparison with Excel.
3. Compare results with an independent example. Include input types, shape,
   errors, locale and a numeric tolerance where applicable. Record limits
   in [PARITY-NOTES.md](PARITY-NOTES.md) and the
   [parity register](../UNVERIFIED-PARITY.md).
4. Apply the [definition of done](DEFINITION-OF-DONE.md) and
   [reviewer guide](REVIEWER-GUIDE.md) before changing a status.

## Updating the baseline

Review the [Microsoft function list](https://support.microsoft.com/en-us/office/excel-functions-alphabetical-b3944572-255d-4efb-bb96-c6d90033e188)
at least quarterly, before each release and for each milestone or new function
family (M6-15).

1. Update the source URL, title, publisher, retrieval date, version and SHA-256
   in [inventory.json](inventory.json). Add an entry to `review_log`.
2. Reconcile new, renamed and removed functions. Keep the history of removed
   entries. Refresh each entry's `documentation_url` from the official page
   links; if a Teburu extension has no Microsoft function page, link to the
   official reference index and add a `documentation_note`. Record a reason for
   each open case. Include capability names for host services and an ADR for
   exclusions.
3. Check registry names, aliases, arity, prefixes and capability requirements.
   Regenerate the dashboard and OKF bundle, then run the checks from the
   repository root.

```sh
cargo run --locked -p xtask -- functions dashboard
cargo run --locked -p xtask -- functions okf
cargo run --locked -p xtask -- functions check
cargo run --locked -p xtask -- conformance check
```
