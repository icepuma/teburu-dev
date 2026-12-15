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
| `capability_gated` | Needs a host capability/provider. **Requires `capabilities` and a reason.** |
| `excluded_by_adr` | Deliberately outside the built-in worksheet-function scope. **Requires an ADR reference and reason.** |

Implemented states (`pilot`, `implemented`, `conformance_pending`, `supported`)
must have `implementation` set to `registry`, or `evaluator` for the documented
`LET`/`LAMBDA` special forms. `not_started` entries must not claim an
implementation.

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
alias/prefix mismatches, and stale dashboards. `not_started` is allowed for
waves not yet delivered; a 1.0 gate will additionally require every catalog
entry to be accounted for by an implemented/capability/excluded disposition.

## Architecture status (M5-23 / M6 refactor gap)

The built-in implementations still live in `teburu-calc::builtins`; full
extraction into `teburu-functions` was deliberately not attempted in this slice
because moving the registry ABI across crates would touch the binder/evaluator
composition owned by other slices. What landed instead:

- additive `teburu-calc` family features (`family-all`, `logical`, `math`,
  `statistical`, `text`/`format`, `date`, `lookup`, `array`, `lambda`) with
  unchanged default behavior and tests;
- `teburu-functions` as the composition/re-export layer (`builtin_registry`,
  `register_builtin_functions`, `builtin_function_names`,
  `enabled_families`) with forwarding features. Because the workspace
  dependency inherits `teburu-calc`'s default features, use `teburu-calc` directly
  (or a facade feature mapping owned by the facade crate) when a truly trimmed
  build is required; the additive calc features are the supported trimming
  mechanism in this slice.

The remaining M5-23 gap is the physical move of family modules out of
`teburu-calc`; it should be tracked as a refactor once the facade's registry
composition is co-owned.

## Current coverage (M6 waves 1-6 slice)

See `dashboard.md` for the live counts. The default feature build registers 344
canonical functions across 526 catalog entries (339 `supported`, 7
`conformance_pending`, 14 capability-gated, 3 excluded by ADR, and 163
`not_started`).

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

Remaining `not_started` entries are mostly financial, engineering, database,
cube/web, regex text, capability-preview, and time-series forecast (`FORECAST.ETS*`)
families; regex functions remain deferred pending a regex-engine ADR.
`ASC`/`DBCS`/`JIS`, `BAHTTEXT`, and `PHONETIC` are cataloged with reasons.
`LOGISTIC.DIST`, `LAPLACE.DIST`, and `UNIFORM.DIST` are supplemental catalog
entries added for the M6-11 distribution wave and are `conformance_pending`.

## Updating the baseline

1. Re-fetch the official alphabetical page and record URL/date/version/hash in
   `inventory.json.source` and `review_log`.
2. Reconcile added/removed/renamed functions and version markers; never delete
   an entry silently—move it to an explicit disposition.
3. Regenerate the dashboard and run `functions check`.
4. Keep the baseline refresh deliberate (M6-15), not incidental.
