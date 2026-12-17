# ADR-0025: Function exclusions, capability gating, and 1.0 conformance policy

- **Status:** Accepted
- **Date:** 2026-12-15
- **Deciders:** Teburu calculation-engine review
- **Related:** [ADR-0004](0004-formula-calc-abi.md) · [ADR-0005](0005-targets-and-determinism.md) · [ADR-0006](0006-validation-policy.md) · [ADR-0013](0013-from-scratch-policy.md) · [ADR-0019](0019-calc-coercion-locale-number-format.md) · [ADR-0020](0020-dynamic-arrays-spills-iterative-calc.md) · [ADR-0023](0023-regex-engine-fit.md) · [PARITY-NOTES](../functions/PARITY-NOTES.md) · [CHECKLIST](../plan/CHECKLIST.md) `M5-16`, `M5-22`, `M5-23`, `M6-15`–`M6-20`, `G6-01`

## Context

The checked-in Microsoft Support worksheet-function baseline contains 526 catalog entries (the 2026-12-15 alphabetical snapshot plus three supplemental statistical distributions). The calculation engine is deterministic, WASM-safe, from-scratch, and has no ambient network/filesystem/locale/clock access (ADR-0005, ADR-0013). At the 1.0 coverage audit, every catalog entry must have an explicit, honest disposition:

- a real registered implementation (`supported` or `conformance_pending` with a documented reason),
- a host-capability-backed implementation that returns Excel-compatible unavailable results and diagnostics when the capability is absent (`capability_gated` with capability names and reason), or
- a deliberate exclusion recorded by ADR (`excluded_by_adr` with ADR reference and reason).

No silent stubs, `not_started` placeholders, ambient service calls, or false claims of Excel validation are permitted. Some baseline entries are service-backed (Microsoft 365 AI/translation), some are add-in/automation surfaces rather than worksheet functions, and some modern preview functions have underspecified or proprietary algorithms (grouping/pivot layouts, exponential smoothing AAA solver, preferred display-format metadata, phonetic/furigana runs). The engine also must account for hidden/filtered rows without depending on host workbook metadata that the core workbook model does not import.

## Decision

1. **Exclusions.** `CALL`, `REGISTER.ID`, and `EUROCONVERT` remain `excluded_by_adr` under ADR-0004/ADR-0025. They are add-in/automation/legacy add-in surfaces rather than portable worksheet built-ins in Teburu's deterministic engine, and their inventory entries carry `implementation: "none"`, null arity, and explicit reasons. No additional baseline function is excluded at 1.0; all other 523 entries have a registered implementation (including `LET`/`LAMBDA`, which are bound-IR special forms outside the registry).
2. **Capability-gated functions.** Host/service-backed functions declare their required capabilities in registry metadata and inventory, and implement the common deterministic capability contract in `teburu_calc::builtins::capability_helpers`:
   - `CUBE*` → `cube`; `WEBSERVICE` → `network`; `STOCKHISTORY` → `linked-data` + `network`; `IMAGE` → `image`; `RTD` → `rtd`; `FIELDVALUE`/`ENTITY` → `linked-data`; `GETPIVOTDATA` → `pivot`; `DETECTLANGUAGE` → `ai`; `TRANSLATE` → `transform`.
   - **No ambient I/O or service SDKs:** the calculation engine never performs network, filesystem, translation, language-detection, or UI calls. Embedding hosts inject deterministic values through `CalcEnvironment::capability` (`MockEnvironment::with_capability` for tests/headless use).
   - **Deterministic mock payload grammar:** lookups check `<capability>.<FUNCTION>.<args joined by |>` then `<capability>.<FUNCTION>` then the base `<capability>`; payloads follow `capability_helpers::parse_payload` (plain number/text, `num:`, `text:`/`str:`, `bool:`, `array:`, Excel error literals, `pending`/`enabled`/`ready`/`mock` → `#GETTING_DATA`, `blocked`/`denied` → `#BLOCKED!`). `DETECTLANGUAGE` keys use the evaluated text argument; `TRANSLATE` keys use `text|source|target` with omitted language slots encoded as empty segments (`"Hola||en"`).
   - **Absent-capability behavior:** missing or denied required capabilities return the function's documented Excel-compatible unavailable error (`#N/A`, or `#REF!` for `GETPIVOTDATA`) and record `TB-CALC-CAPABILITY-UNAVAILABLE` through `FunctionContext::record_capability_issue` (category `capability`, severity `warning`). The host may supply mock payloads deterministically; asynchronous refresh/network adapters remain host follow-ups.
3. **Preview, approximation, and environment-dependent functions.** The following remain registered with deterministic documented behavior and are recorded as `conformance_pending` with explicit reasons in `inventory.json` rather than advertised as exact Excel parity:
   - `GROUPBY` and `PIVOTBY` still need checks for subtotal and function captions, automatic headers and preview layouts. The follow-up tests cover `TRIMRANGE` and all three trim references (`NEW-001`–`NEW-003`).
   - `FORECAST.ETS`, `FORECAST.ETS.CONFINT`, `FORECAST.ETS.SEASONALITY`, `FORECAST.ETS.STAT` — deterministic additive Holt/Holt-Winters grid solver, seasonality detection, completion/aggregation, residual/confidence statistics; Excel's private AAA solver and exact conventions are unpublished (`NEW-004`).
   - `FORMATNUMBER` — validates format codes through the shared format engine and preserves the runtime value; per-cell preferred display-format metadata is not represented in calculation values or OOXML emission (`NEW-006`).

   - `SUBTOTAL`/`AGGREGATE` — hidden/filtered rows are honored through injected `CalcEnvironment::is_row_hidden`/`is_row_filtered` hooks and nested `SUBTOTAL`/`AGGREGATE` cells are suppressed via deterministic formula scanning; OOXML imports hidden flags. Hosts identify filtered rows (`MATH-002`/`STAT-005`).
   - Existing documented approximations (`FIN-*`, `ENG-*`, `DB-*`, `WEB-*`, `REGEX-*`, `TEXT-*`, `FMT-*`, `CALC-*`, supplemental distributions) remain covered by their recorded parity notes.
4. **Implemented math/text completions.** `PHONETIC` supports stored shared and inline guides, including partial spans. Regional language services and automatic guide generation are outside this deterministic contract (`NEW-005`). `ACOT`, `ACOTH`, `COT`, `COTH`, `CSC`, `CSCH`, `SEC`, `SECH`, `MDETERM`, `MINVERSE`, `MMULT`, `MUNIT`, `SUMSQ`, `PERCENTOF`, and `BAHTTEXT` are real deterministic implementations marked `supported` after documentation-derived tests, error/domain matrices, closed-form identities, and bounded resource tests. Matrix functions enforce a 128×128 dimension cap (`matrix_dimension`), array-cell budgets, and fuel; all matrix/trig outputs map non-finite results to `#NUM!`/`#DIV/0!` as documented.
5. **Locale/culture matrix.** `Locale` (without breaking existing custom constructors) provides documented `en-US`, `de-DE`, `fr-FR`, `es-ES`, and `ja-JP` factories with decimal/grouping separators, currency symbols, numeric date orders (`MonthDayYear`, `DayMonthYear`, `YearMonthDay`), localized month/weekday names (short/long/narrow), localized month-name parsing, and deterministic Unicode case conversion. Numeric parsing accepts leading or trailing currency symbols. All locale-sensitive behavior uses the injected `Locale`; no host locale/environment state is read. Known gaps (full CLDR/currency/date grammar, East-Asian codepages, Turkish dotted/dotless case rules) are recorded in `PARITY-NOTES.md` (`LOCALE-001`).
6. **Determinism, WASM, and resource controls.** New implementations use deterministic `f64` math, stable ordering, no unsafe code, no ambient I/O, no new external crates, and compile for `wasm32-unknown-unknown`. Budgets are explicit and produce typed `EvalError` diagnostics: array cells (`ArrayLimitExceeded`), fuel (`FuelExhausted`), matrix dimension (`ResourceLimitExceeded { resource: "matrix_dimension", limit: 128 }`), ETS observations (`ets_points`, 10,000), complex text length (`complex_text_length`, 32,767 bytes), and regex limits from ADR-0023 (`regex_*`). Native/WASM bit-equality golden coverage for the new numeric kernels remains a follow-up in the existing `teburu-wasm` golden harness (outside this slice) and is recorded in `PARITY-NOTES.md` (`AUDIT-002`).
7. **Conformance and promotion policy.** All expected values are derived from Microsoft documentation, closed-form mathematical identities, or independent reference calculations; none are recorded blindly from this implementation and no output is labeled Excel-validated. Tolerances and ambiguous corners are tracked in `docs/functions/PARITY-NOTES.md` (`NEW-*`, `LOCALE-*`, `AUDIT-*`, plus existing family IDs) for the parity-register owner to fold into `docs/UNVERIFIED-PARITY.md`. The baseline refresh cadence/triage policy in `docs/functions/README.md` remains in force. A function may move from `conformance_pending` to `supported` only after its documented limitation is resolved (or explicitly reclassified) and independent fixtures are updated. `xtask functions check` enforces registry↔inventory metadata/arity/alias/prefix/capability parity, capability/ADR reasons, and dashboard freshness; at 1.0 the inventory has zero `not_started` entries.

## Follow-up on 2026-12-17

Under decision 7, the [local support rules](../functions/PARITY-NOTES.md#local-support)
separate the last 15 tested worksheet implementations from open comparisons
with Excel. The [comparison register](../UNVERIFIED-PARITY.md) retains the
limits on financial conventions, forecasting, layout and extension signatures.

## Consequences

- At the original 1.0 audit the catalog had 480 `supported`, 27 `conformance_pending` (each with reason), 16 `capability_gated` (each with capability names + reason), 3 `excluded_by_adr` (ADR reference + reason), and 0 `not_started`. See the [dashboard](../functions/dashboard.md) for current counts.
- Hosts get deterministic AI/translation/cube/web capability hooks and Excel-compatible absent-capability diagnostics with no ambient network or service lock-in.
- Preview/approximation status is explicit in inventory/dashboard/parity notes; future Excel oracle runs can promote entries without changing the public ABI.
- Hidden/filtered row semantics require embedding hosts/importers to populate row-visibility hooks when they need Excel-like filtered-subtotal behavior; OOXML row-visibility import remains a follow-up outside the calc crate.
- The locale matrix is testable and deterministic across native and WASM; locale expansions remain additive via `Locale` constructors/data.

## Alternatives considered

- **Exclude all preview/service functions by ADR:** rejected; the baseline expects coverage, and deterministic implementations/capability gates deliver useful behavior without ambient services or silent stubs.
- **Implement local AI language detection/translation:** rejected; these are Microsoft service-backed semantics, offline linguistic models are out of scope, and hosts may supply deterministic providers through the capability contract.
- **Leave hidden-row/nested behavior unimplemented:** rejected; injecting visibility through `CalcEnvironment` and suppressing nested aggregates is feasible in-engine, while OOXML row visibility import stays a separate core/OOXML follow-up.
- **Hardcode one locale or read host locale:** rejected by ADR-0005/ADR-0019 determinism and no-ambient-state policy.
- **Unbounded matrix/ETS inputs or external numeric crates:** rejected; fixed deterministic bounds and in-house math preserve WASM compatibility and resource safety at the cost of documented caps/approximations.
