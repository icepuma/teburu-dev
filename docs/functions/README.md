# Worksheet-function governance

This directory owns Teburu's checked-in worksheet-function catalog, coverage
dashboard, authoring rules, and per-function Definition of Done. The function
registry in `teburu-calc` is the implementation authority; the inventory is the
catalog/baseline authority.

## Files

| File | Purpose |
|---|---|
| `inventory.json` | M6-01 snapshot of Microsoft's official Excel worksheet-function reference: canonical names, category/family, descriptions, version markers, `_xlfn`/`_xlws` prefixes, aliases, volatility, capability needs, and coverage state. |
| `dashboard.json` / `dashboard.md` | Generated coverage views (counts by state/family, per-function state and module links). Never edit by hand. |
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
- **Scope:** 523 baseline canonical worksheet-function entries after normalizing
  the page's `BETA.INVn` typo and treating `CONCATENATE` as the registry alias of
  `CONCAT`, plus 3 supplemental M6-11 distribution entries (`LOGISTIC.DIST`,
  `LAPLACE.DIST`, `UNIFORM.DIST`) recorded as `conformance_pending`; the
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

# Print state totals.
cargo run --locked --package xtask -- functions list

# Create a review scaffold for a new function.
cargo run --locked --package xtask -- functions scaffold math MYFUNCTION
```

CI runs `functions check` (which includes dashboard freshness) alongside the
dependency-direction check. The check fails on broken JSON/schema, missing
source metadata, duplicate/unknown entries, invalid states, missing
reasons/ADR/capability lists, registry functions absent from the inventory,
inventory entries that falsely claim a registry implementation, metadata/arity/
alias/prefix/capability mismatches (including capability-gated registered
functions), and stale dashboards. `not_started` is allowed for
waves not yet delivered; a 1.0 gate will additionally require every catalog
entry to be accounted for by an implemented/capability/excluded disposition.

## Architecture status (M5-23 / M6 refactor gap)

The built-in implementations still live in `teburu-calc::builtins`; full
extraction into `teburu-functions` was deliberately not attempted in this slice
because moving the registry ABI across crates would touch the binder/evaluator
composition owned by other slices. What landed instead:

- additive `teburu-calc` family features (`family-all`, `logical`, `math`,
  `statistical`, `text`/`format`, `date`, `lookup`, `array`, `lambda`,
  `financial`, `engineering`, `database`, `cube`, `web`) with unchanged default
  behavior and tests;
- `teburu-functions` as the composition/re-export layer (`builtin_registry`,
  `register_builtin_functions`, `builtin_function_names`,
  `enabled_families`) with forwarding features. Because the workspace
  dependency inherits `teburu-calc`'s default features (the MSRV 1.89 workspace
  manifest rejects overriding `default-features = false` on an inherited
  dependency), use `teburu-calc` directly when a truly trimmed build is
  required; the additive calc features are the supported trimming mechanism in
  this slice. A root/workspace or facade feature mapping is a follow-up owned by
  those crates (root `Cargo.toml` was intentionally untouched here).

The remaining M5-23 gap is the physical move of family modules out of
`teburu-calc`; it should be tracked as a refactor once the facade's registry
composition is co-owned.

### Feature-pack verification commands and results (M5-23 partial)

Verified locally (all compile cleanly, no warnings, with `--locked`):

```bash
for f in logical math statistical text date lookup array lambda financial \
         engineering database cube web format; do
  cargo check -p teburu-calc --no-default-features --features "$f"
done
cargo check -p teburu-calc --no-default-features
cargo check -p teburu-functions --all-features
cargo check -p teburu-functions --no-default-features
cargo check -p teburu-functions --no-default-features --features math
```

- Every individual additive family feature in `teburu-calc` compiles and
  registers only its retained modules (`format` also compiles standalone and is
  implied by `text`); `--no-default-features` compiles with an empty builtin
  registry.
- `teburu-functions` forwarding features are syntactically wired for every
  family, but because its workspace dependency on `teburu-calc` inherits
  default features (and MSRV 1.89 rejects overriding `default-features = false`
  on an inherited workspace dependency), a truly trimmed `teburu-functions`
  build requires either depending on `teburu-calc` directly or changing the
  root workspace/facade dependency feature mapping (out of scope here; root
  `Cargo.toml` was not modified).

## Current coverage (M6 waves 1-10 + completion slice)

See `dashboard.md` for the live counts. The default feature build registers 521
canonical functions across 526 catalog entries (480 `supported`, 27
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
  `crates/teburu-calc/tests/functions_{wave1,statistical,distributions,locale,accuracy}.rs`.

Delivered in the M6-07/M6-12/M6-13/M6-14 slice:

- Financial (55): all TVM, cash-flow (`NPV`/`XNPV`/`IRR`/`XIRR`/`MIRR`),
  depreciation (`SLN`/`SYD`/`DB`/`DDB`/`VDB`/`AMORLINC`/`AMORDEGRC`), basis
  0-4 day-count helpers, coupon/bond/T-bill/securities (`ACCRINT*`, `COUP*`,
  `DISC`, `DURATION`, `INTRATE`, `MDURATION`, `PRICE*`, `RECEIVED`, `TBILL*`,
  `YIELD*`, odd first/last coupon variants), `ISPMT`, `EFFECT`/`NOMINAL`,
  `DOLLARDE`/`DOLLARFR` with deterministic bounded Newton/bisection solvers;
  odd-coupon/VDB/AMOR* entries are `conformance_pending` with documented
  approximations (`FIN-*`).
- Engineering (54): two's-complement base conversions, bounded bitwise
  functions, complex/`IM*` functions with strict parsing and `i`/`j` suffix
  formatting, deterministic Bessel series/asymptotic, `ERF*`/`ERFC*`, `DELTA`,
  `GESTEP`, and full `CONVERT` unit/prefix tables including temperature,
  binary prefixes, and compound area/volume units (`ENG-*`).
- Database (12): all `D*` functions over database/field/criteria ranges using
  the shared criteria engine with field/header/blank/error semantics (`DB-001`).
- Web/cube/external capability functions (14): `ENCODEURL`, pure bounded
  `FILTERXML` (conformance_pending XPath subset), `WEBSERVICE` transport mock
  with allowlist/size/timeout limits, cube/OLAP `CUBE*`, `STOCKHISTORY`,
  `IMAGE`, `RTD`, `FIELDVALUE`, `ENTITY`, `GETPIVOTDATA`, `HYPERLINK`;
  capability-gated entries return Excel-compatible unavailable errors plus
  `TB-CALC-CAPABILITY-UNAVAILABLE` diagnostics and support deterministic mock
  capabilities (`WEB-*`).
- Text/regex (13): bounded in-house regex engine with ADR-0023 for
  `REGEXTEST`/`REGEXEXTRACT`/`REGEXREPLACE` (step/input/pattern/ReDoS limits,
  typed limit errors), legacy `*B` byte functions with documented width policy,
  and `ASC`/`DBCS`/`JIS` ASCII/space width conversions (conformance_pending for
  kana/codepage limitations; `REGEX-*`/`TEXT-005`).

Delivered in the M6 completion slice (zero `not_started`):

- Math completion: `ACOT`, `ACOTH`, `COT`, `COTH`, `CSC`, `CSCH`, `SEC`,
  `SECH`, `MDETERM`, `MINVERSE`, `MMULT`, `MUNIT`, `SUMSQ`, `PERCENTOF`
  (partial-pivoting matrix solvers, 128×128 dimension cap, array/fuel budgets,
  documented domain/error behavior); `SUBTOTAL`/`AGGREGATE` now honor injected
  hidden/filtered row hooks and nested aggregate suppression
  (`crates/teburu-calc/tests/functions_math_completion.rs`).
- Modern dynamic arrays: `GROUPBY`, `PIVOTBY`, `TRIMRANGE` with deterministic
  documented grouping/pivot/trim semantics (marked `conformance_pending` for
  preview-layout corners; `functions_dynamic_completion.rs`).
- Time-series forecasting: `FORECAST.ETS`, `FORECAST.ETS.CONFINT`,
  `FORECAST.ETS.SEASONALITY`, `FORECAST.ETS.STAT` with deterministic additive
  Holt/Holt-Winters fitting, seasonality detection, missing-data completion,
  duplicate aggregation, and statistics/confidence layout
  (`conformance_pending`; `functions_ets.rs`).
- Text/capability completion: `BAHTTEXT` (Thai baht/satang text),
  `PHONETIC` (deterministic original/upper-left text fallback,
  `conformance_pending`), `FORMATNUMBER` (shared format-engine validation,
  value-preserving, `conformance_pending`), and capability-gated Microsoft 365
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

`LOGISTIC.DIST`, `LAPLACE.DIST`, and `UNIFORM.DIST` remain supplemental
`conformance_pending` entries from M6-11. All `conformance_pending` entries
carry explicit reasons in `inventory.json`; capability-gated entries declare
capabilities and deterministic mock contracts (ADR-0025).

### Baseline refresh cadence and triage policy (M6-15)

The catalog snapshot is refreshed deliberately rather than incidentally:
re-fetch the official alphabetical Microsoft Support page at least once per
milestone wave (or when a new function family is requested), record the
URL/date/hash and `review_log` entry, and reconcile added/removed/renamed names
without deleting entries (move to `capability_gated`, `conformance_pending`, or
`excluded_by_adr` with a reason). New preview entries are triaged as
`not_started` with a documented reason unless implemented in the same slice;
capability-dependent entities are recorded as `capability_gated` with their
capability names. Dashboard regeneration and `xtask functions check` are
required in the same change.

### Coverage/semantics audit status (M6-20 groundwork)

All 526 catalog entries have an explicit disposition; the default 521-function
registry matches inventory metadata/arity/aliases/prefixes/capabilities and the
dashboard is generated from the same checked-in data. 16 capability-gated
functions are registered with deterministic mock/absence behavior rather than
silent stubs; 3 add-in/automation entries are `excluded_by_adr` under
ADR-0004/ADR-0025; zero entries are `not_started`; 27 `conformance_pending`
entries carry documented reasons. ADR-0025 records the exclusion/capability/
conformance policy and locale/determinism/resource-budget decisions. No real
Excel oracle has been run; ambiguous corners and tolerances are recorded in
`PARITY-NOTES.md` (`NEW-*`, `LOCALE-*`, `AUDIT-*`, `FIN-*`, `ENG-*`, `DB-*`,
`WEB-*`, `REGEX-*`, `TEXT-005`, `M6-1516`) for folding into
`docs/UNVERIFIED-PARITY.md`. Native/WASM determinism uses pure deterministic
code paths and injected environment only; native-vs-WASM bit-equality goldens
for the new kernels and profiling follow-ups are listed in `PARITY-NOTES.md`
`AUDIT-002`/`M6-1516`.

## Updating the baseline

1. Re-fetch the official alphabetical page and record URL/date/version/hash in
   `inventory.json.source` and `review_log`.
2. Reconcile added/removed/renamed functions and version markers; never delete
   an entry silently—move it to an explicit disposition.
3. Regenerate the dashboard and run `functions check`.
4. Keep the baseline refresh deliberate (M6-15), not incidental.

## Baseline refresh cadence and triage policy

- **Cadence:** reconcile `inventory.json` with the Microsoft official alphabetical
  reference at least quarterly and before each release. Fetch the page, update the
  `source` metadata (URL/title/publisher/retrieval date/baseline/retrieved SHA-256),
  add/adjust entries, regenerate `dashboard.json`/`dashboard.md`, and run
  `cargo run --locked --package xtask -- functions check`.
- **New or preview functions:** enter as `not_started` with a short reason until an
  implementation slice lands; functions needing host services are `capability_gated`
  with capability names/reasons, and OS/COM/add-in-only or unsupported functions are
  `excluded_by_adr` with an ADR reference. No silent stubs are permitted.
- **Triage:** label gaps by family/wave (logical/array, text/regex/format, math,
  date, statistical, financial, engineering, database, capability/web); prioritize
  functions used by workbook models and required for 1.0 coverage. Accuracy or
  parity uncertainties must be recorded in `PARITY-NOTES.md` and folded into
  `docs/UNVERIFIED-PARITY.md`; `conformance_pending` entries need a reason and must
  not be advertised as exact Excel parity until an independent reference or Excel
  acceptance check exists.
- **Gate:** `xtask functions check` enforces schema/source metadata, registry ↔
  inventory consistency, alias/arity/prefix metadata, capability/ADR reasons,
  supported-state DoD invariants, and dashboard freshness in CI.
