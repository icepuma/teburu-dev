# Synthetic conformance campaign (M12-05)

**Status:** executed 2026-12-15 on the local reference machine (macOS arm64,
rustc/cargo 1.100.1, nextest `ci` profile). All synthetic suites passed. This is
own-validator/spec-derived evidence only; real desktop Excel/VBA acceptance
remains unexecuted and unverified (see [UNVERIFIED-PARITY.md](UNVERIFIED-PARITY.md)
and [EXCEL-ACCEPTANCE.md](EXCEL-ACCEPTANCE.md)).

## Campaign scope

The campaign covers the full synthetic verification surface required by M12-05:

- every worksheet-function wave, capability-gated family, locale/culture matrix,
  closed-form accuracy/extreme-domain suite, and the 526-entry function
  inventory/disposition audit;
- semantic calculation kernels: coercion/operators, binder/IR, dependency graph,
  full/incremental/iterative calculation, dynamic references, spills, lambdas,
  number formatting, criteria, and runtime budgets;
- runtime bindings, typed values, validation/lints, input/capability/form/message
  suspend-resume workflows, session reset/what-if, and runtime/VBA wire codecs;
- VBA V1–V3 layers: language/runtime-library, project parsing/protection,
  object model and V3 metadata, events/`WithEvents`, forms/UserForms,
  VFS/network/environment/clipboard/host capabilities, resume/journal/snapshot,
  and sandbox security denials;
- lossless OOXML synthetic matrix plus curated wild-corpus parse-only/round-trip
  validators and native/WASM golden parity vectors;
- 100% explicit disposition of the VBA language, runtime-library, and
  object-model inventories (zero `not_started`), plus the function inventory
  audit (zero `not_started`).

## Follow-up checks

On 2026-12-17, all 2,386 workspace tests passed with zero skips after the
last 19 inventory changes. The WebAssembly package, reproducibility, size,
browser tests and browser benchmarks passed. Desktop acceptance remains open.

On 2026-12-17, all 2,376 workspace tests passed with zero skips.
Seven [presentation tests](../crates/teburu/tests/presentation.rs) cover native file output,
including style reuse, sheet visibility, conditional formats and export errors.
The [form tests](../crates/teburu-vba/tests/vba_capabilities/binary.rs) cover single and
compressed control records, invalid classes, nesting and truncation.
Desktop Excel and VBA acceptance remain unexecuted.

On 2026-12-16, all 2,226 workspace tests passed with zero skips. The run
included 27 web and XML tests, 31 math completion tests and 81 VBA object
model V3 tests. The quick benchmarks and all nine workbook export round trips passed. Rust 1.89 and
WebAssembly checks passed for the calculation and VBA crates. The public
API snapshot matches. The first local run lacked the `v0.1.0` tag. GitHub detected breaking changes to the VBA types. See the [migration guide](MIGRATION.md).

The run on 2026-12-15 passed all 2,215 workspace tests with zero skips.
The [open cases](#tests-for-open-cases) include commands and test files.
The build also verified 100 public workbooks and nine export round trips.
Desktop Excel and VBA acceptance remain open.

The first 2026-12-15 follow-up ran 2,134 workspace tests with no failures or skips.
It includes 20 tests in [functions_more.rs](../crates/teburu-functions/tests/functions_more.rs)
and 51 in [import.rs](../crates/teburu-ooxml/tests/import.rs).
See the [sorted lookup measurements](PERFORMANCE.md#sorted-lookup-measurements)
and [public workbook results](STRESS.md#executed-stress-run). The original campaign counts follow.

## Executed suites

Run date: 2026-12-15. Integration-test function counts are shown in parentheses;
the full workspace gate also runs unit tests and doctests.

| Area | Suites / commands | Coverage focus |
|---|---|---|
| Function waves | `teburu-functions/tests/functions_wave.rs` (59), `functions_wave1.rs` (35), `functions_more.rs` (17), `functions.rs` (25), `functions_database.rs` (16), `functions_financial.rs` (68), `functions_engineering.rs` (27), `functions_statistical.rs` (32), `functions_distributions.rs` (48), `functions_math_completion.rs` (29), `functions_ets.rs` (25), `functions_dynamic_completion.rs` (28), `functions_text_completion.rs` (25), `functions_regex_text.rs` (27) | Wave-by-wave function semantics, edge/error/omitted/array cases, new preview and completion families |
| Accuracy, locale, capability | `functions_accuracy.rs` (12), `functions_accuracy_completion.rs` (15), `functions_locale.rs` (15), `functions_locale_matrix.rs` (21), `functions_capability.rs` (21), `functions_inventory.rs` (7), `format_engine.rs` (19) | Independent identities/tolerances, extreme/domain fixtures, deterministic repeats, locale matrix, capability mocks, registry/inventory metadata |
| Semantic kernels | `teburu-calc/tests/{binder,ir_memory}.rs`, `teburu-functions/tests/{engine,dynamic,spills,iterative,incremental,graph_overlay}.rs` (133) | Coercion/operators, bind/IR, dependency graph, full/incremental/iterative recalc, dynamic refs, spills, overlays, memory proxies |
| Runtime diagnostics/protocol | `teburu-runtime/tests/{runtime_session,requests_workflows,validation_lints,incremental_bindings,binding_value,fuzz_smoke}.rs` (97), `teburu-wire/tests/{runtime_wire,vba_wire}.rs`, `teburu/tests/{runtime_facade,e2e_scenarios}.rs`, `teburu-testkit/tests/scenarios.rs` | Typed bindings, validation/lints/error attribution, input/capability requests and resume, form/message outputs, wire codecs, end-to-end scenarios |
| VBA V1 language/runtime | `teburu-vba/tests/{vba_language,runtime_smoke,vba_runtime_gaps,project_roundtrip,vba_protection}.rs` (141) | Parser/AST, types/coercion/rounding, arrays/ByRef/classes/errors, runtime library, CFB/MS-OVBA parsing, protected-project handling |
| VBA V2/V3 object model/events | `teburu-vba/tests/{vba_object_model,vba_object_model_v3,vba_events,runtime_integration}.rs` (112) | Object-model bridge, V3 formatting/validation/CF/comments/tables/names/sort/filter/shapes/charts metadata, events, host fail-closed behavior, facade/wire integration |
| VBA sandbox capabilities | `teburu-vba/tests/{vba_capabilities,vba_security,vba_vfs,vba_network,vba_resume}.rs` (80) | Typed input/capability requests, VFS/network/clipboard/environment/host factories, SSRF/allowlist/quotas, sandbox denials, suspend/resume/snapshot |
| VBA inventory/coverage gate | `teburu-vba/tests/vba_coverage.rs` (30), `vba-inventory check`, `xtask conformance check` | 100% inventory disposition, dashboard freshness, deterministic audit sample, parity-register cross-check |
| Lossless OOXML/wild corpus | `teburu-ooxml/tests/matrix_conformance.rs` (6), `teburu-testkit/tests/wild_corpus.rs`, `teburu/tests/e2e_scenarios.rs` (10), `xtask export-roundtrip` | Synthetic strict/transitional matrix, wild parse-only/fail-closed behavior, bundle round-trips, F0 emission |
| Native/WASM parity | `teburu-wasm/tests/parity_golden.rs`, `packages/teburu-wasm/scripts/{smoke.test.ts,worker-smoke.test.ts,browser-e2e.test.ts}` | Golden graph/recalc/edit/emit/bundle/runtime/VBA results and new math/ETS kernel values (1e-12 numeric tolerance) |

Full workspace gate executed:

```sh
cargo nextest run --workspace --all-features --locked --profile ci
# Summary [6.351s] 2111 tests run: 2111 passed, 0 skipped
cargo run --locked --package xtask -- conformance check
cargo run --locked --package xtask -- functions check
cargo run --locked --package teburu-vba --bin vba-inventory -- check
cargo test --workspace --all-features --doc --locked
```

## VBA inventory coverage

The inventory on 2026-12-17 has the following totals.

| Inventory | Total | `supported` | `input_or_capability_request` | `sandbox_blocked_by_adr` | `conformance_pending` | `not_started` |
|---|---:|---:|---:|---:|---:|---:|
| Language | 118 | 112 | 3 | 3 | 0 | **0** |
| Runtime library | 169 | 130 | 27 | 12 | 0 | **0** |
| Object model | 410 | 365 | 29 | 16 | 0 | **0** |
| **Total** | **697** | **607** | **59** | **31** | **0** | **0** |

Function inventory (`xtask functions check`): **526** catalog entries, **521**
registered, **507** `supported`, **0** `conformance_pending`, **16**
`capability_gated`, **3** `excluded_by_adr`, **0** `not_started`.

## Tests for open cases

The inventories have no pending entries. Of the original 83 entries, 70 have
local implementations and 13 need host action. All 19 names from the last
group remain in the [comparison register](UNVERIFIED-PARITY.md).
`xtask conformance check` checks that each name stays in the register.

| Last group | Entries | Local evidence | Open Excel comparison |
|---|---:|---|---|
| Finance | 6 | [Cash flows and depreciation](../crates/teburu-functions/tests/functions_financial/schedules.rs) | Coupon dates, rounding and fractional lives |
| ETS | 4 | [Known trends, seasons and residuals](../crates/teburu-functions/tests/functions_ets.rs) | Parameter selection and interval width |
| Distributions | 3 | [Densities, quartiles and tails](../crates/teburu-functions/tests/functions_distributions/limits.rs) | Availability and signatures of Teburu extensions |
| Grouping | 2 | [Headers, captions and totals](../crates/teburu-functions/tests/functions_dynamic_completion/grouping.rs) | Exact layout and labels |
| VBA | 4 | [Host tests](../crates/teburu-vba/tests/vba_object_model/application.rs) and [host instructions](vba/object-model-matrix.md#application-services) | Scheduling, interrupts and availability of Checksum |

The [presentation tests](../crates/teburu/tests/presentation.rs) cover native file output and reload. The [binary form tests](../crates/teburu-vba/tests/vba_capabilities/binary.rs) check control names and truncated streams. For a comparison with the Excel forecast
solver, use the same timeline and record each parameter separately.

A passing test can mean that Teburu returned the expected error. Review the
reason and the test assertion before you change a status. For a comparison
with Excel, record the build, locale, date system, input, result and tolerance.

Run `jq` from the repository root. Expect no pending rows. Each new row
gives the inventory path, name, reason and any additional notes.

```sh
jq -r '(.functions // .entries)[] |
  select((.state // .status) == "conformance_pending") |
  [input_filename, .name, .reason, (.notes // "")] | @tsv' \
  docs/functions/inventory.json crates/teburu-vba/data/*-inventory.json
```

Run a suite from the repository root. Replace the test name with a file name
from the table, without the `.rs` suffix.

```sh
cargo test --locked -p teburu-functions --all-features --test functions_financial
cargo test --locked -p teburu-vba --all-features --test vba_object_model
cargo run --locked -p xtask -- conformance check
```

### Worksheet functions

| Functions | Reproduce in the calculation tests | Scope and remaining checks |
|---|---|---|
| ASC, DBCS, JIS | [Japanese width pairs](../crates/teburu-functions/tests/functions_regex_text.rs) and [locale and range inputs](../crates/teburu-functions/tests/functions_locale.rs) | Supported for Unicode ASCII, space and Japanese katakana. Check [ASC](https://support.microsoft.com/ja-jp/excel/functions/asc-function), [DBCS](https://support.microsoft.com/en-us/excel/functions/dbcs-function) and [JIS](https://support.microsoft.com/ja-jp/excel/functions/jis-function) with エクセル and ｴｸｾﾙ. OS code pages are outside this contract. |
| ODDFPRICE, ODDFYIELD, ODDLPRICE, ODDLYIELD | [Financial examples](../crates/teburu-functions/tests/functions_financial.rs) | Check [first price](https://support.microsoft.com/en-us/excel/functions/oddfprice-function), [first yield](https://support.microsoft.com/en-us/excel/functions/oddfyield-function), [last price](https://support.microsoft.com/en-us/excel/functions/oddlprice-function) and [last yield](https://support.microsoft.com/en-us/excel/functions/oddlyield-function) to the displayed precision. Compare long stubs across leap days, month ends and all five day-count bases. |
| YEARFRAC, AMORLINC | [Actual/actual and salvage](../crates/teburu-functions/tests/functions_financial.rs) | Compare a short interval across New Year with one that includes [29 February](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oe376/1ec74566-c0ec-4358-81e6-9ffc4539fa06). Check all four bases through the last partial payment. |
| AMORDEGRC, VDB | [Depreciation tests](../crates/teburu-functions/tests/functions_financial.rs) | Check basis 2 for [AMORLINC](https://support.microsoft.com/en-us/excel/functions/amorlinc-function) and [AMORDEGRC](https://support.microsoft.com/en-us/excel/functions/amordegrc-function). Check the final partial period and the next period. Compare the [VDB](https://support.microsoft.com/en-us/excel/functions/vdb-function) switch point and rounding at salvage. VDB limits the complete schedule to one million periods. |
| LOGISTIC.DIST, LAPLACE.DIST, UNIFORM.DIST | [Distribution tests](../crates/teburu-functions/tests/functions_distributions.rs) | Supplemental functions. Confirm availability and signatures before comparing density and cumulative results. The tests include scales of 1E308. |
| FORECAST.ETS, FORECAST.ETS.CONFINT, FORECAST.ETS.SEASONALITY, FORECAST.ETS.STAT | [Forecast tests](../crates/teburu-functions/tests/functions_ets.rs) | Check duplicate timestamps, a gap at the start and the 30% limit for [missing data](https://support.microsoft.com/en-us/excel/functions/forecast-ets-stat-function). Compare smoothing parameters and intervals on the same timeline. |
| TRIMRANGE | [Parser](../crates/teburu-formula/tests/printer_roundtrip.rs), [edge modes](../crates/teburu-functions/tests/functions_dynamic_completion.rs) and [spills](../crates/teburu-functions/tests/spills.rs) | Check all 16 row and column combinations. Compare the three [trim references](https://support.microsoft.com/en-us/excel/functions/trimrange-function) with explicit calls. Test empty text separately from empty cells. |
| GROUPBY, PIVOTBY | [Dynamic arrays](../crates/teburu-functions/tests/functions_dynamic_completion.rs) | For [GROUPBY](https://support.microsoft.com/en-us/excel/functions/groupby-function), check the average of 2, 8 and 2. The subtotal must be 4 even if the group averages are 2 and 8. Test leading and trailing totals. Compare spill dimensions and cell values separately. Use `LAMBDA(subset,totalset,SUM(subset)/SUM(totalset))` to check [PIVOTBY](https://support.microsoft.com/en-us/excel/functions/pivotby-function) against PERCENTOF. Test horizontal and vertical function lists, cell references, field sort vectors, typed headers and output limits. With an error cell, compare COUNT and COUNTA with SUM. Compare captions and parent totals at crossed subtotals. |
| PHONETIC | [Workbook examples](../crates/teburu/tests/runtime_facade.rs), [import](../crates/teburu-ooxml/tests/import.rs) and [formula cases](../crates/teburu-functions/tests/functions_text_completion.rs) | Check the [Tokyo and Osaka examples](https://support.microsoft.com/en-us/excel/functions/phonetic-function) after import. For [partial runs](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.spreadsheet.phoneticrun), preserve gaps and reject overlaps. A single guide without either offset covers the entire cell. The engine reads stored guides only. |
| FORMATNUMBER | [Text tests](../crates/teburu-functions/tests/functions_text_completion.rs) | Record displayed and stored values separately. Check the saved style index after explicit export. |
| FILTERXML | [XML tests](../crates/teburu-functions/tests/functions_capability.rs) | Check [XPath](https://www.w3.org/TR/1999/REC-xpath-19991116/) positions per parent, chained filters, numeric comparisons, boolean precedence and duplicate matches across a union. Check inherited, overridden and restored bindings with `namespace::p`. Check [namespace scope](https://www.w3.org/TR/REC-xml-names/) after a child changes a prefix. Reject undeclared prefixes and duplicate expanded attribute names. Compare normalized text with the original result. |
| CELL, INFO | [Environment tests](../crates/teburu-functions/tests/functions_wave1.rs) | Test `CELL.FORMAT.Sheet1!A1` before `CELL.FORMAT`. Check [INFO](https://support.microsoft.com/en-us/excel/functions/info-function) worksheet counts and obsolete memory queries. |
| SUBTOTAL, AGGREGATE | [Visibility tests](../crates/teburu-functions/tests/functions_math_completion.rs) | Compare manual hiding, filters and nested totals. Include a column named `SUBTOTAL(9)` in a structured reference. [Import tests](../crates/teburu-ooxml/tests/import.rs) cover hidden rows. Use `with_filter_criterion` with a snapshot of the data rows. Rebuild the filter after edits. |

### VBA

Use the [language](../crates/teburu-vba/data/language-dashboard.md),
[runtime](../crates/teburu-vba/data/runtime-library-dashboard.md) and
[object model](../crates/teburu-vba/data/object-model-dashboard.md) tables for
individual entries. Filter by `input_or_capability_request` to find host requirements.
Use synthetic modules only. Never run macros from the wild corpus.

| Area | Test entry point | What to compare |
|---|---|---|
| AdvancedFilter, SpecialCells | [Filter cases](../crates/teburu-vba/tests/vba_object_model_v3/sorting.rs) and [selection cases](../crates/teburu-vba/tests/vba_object_model/application.rs) | Compare copied rows, unique records, hidden rows and rule matches. |
| Drawings, links and charts | [Drawing cases](../crates/teburu-vba/tests/vba_object_model_v3/charts.rs) | Check live handles, link deletion, category labels and series counts after source changes. The memory host does not render charts. |
| Worksheet.Sort | [Sort tests](../crates/teburu-vba/tests/vba_object_model_v3.rs) | [Add two keys](https://learn.microsoft.com/en-us/office/vba/api/excel.sortfields.add), change priority and [set the range](https://learn.microsoft.com/en-us/office/vba/api/excel.sort.setrange). Check the header, row order and effect log after Apply. Check deleted fields, table overlap and the [64-key limit](https://support.microsoft.com/en-us/office/excel-specifications-and-limits-1672b34d-7043-467e-8e27-269d656771c3). |
| Range.Merge | [Merge tests](../crates/teburu-vba/tests/vba_object_model_v3.rs) | Compare [Across](https://learn.microsoft.com/en-us/office/vba/api/excel.range.merge) with a block merge. Unmerge from an interior cell. Check that failed writes leave all cells intact. |
| Table totals | [Column tests](../crates/teburu-vba/tests/vba_object_model_v3.rs) | Set all ten [calculation codes](https://learn.microsoft.com/en-us/office/vba/api/excel.xltotalscalculation) on one column. Check another column and the effect log. |
| Comment.Shape | [Note tests](../crates/teburu-vba/tests/vba_object_model_v3.rs) | Edit [the note shape](https://learn.microsoft.com/en-us/office/vba/api/excel.comment.shape) through both objects. Check text, visibility, paint and deletion. |
| Project conditions | [Language cases](../crates/teburu-vba/tests/vba_language.rs) | Build two modules with the same project arguments. Override one module and compare analysis with execution. Check [conditional expressions](https://learn.microsoft.com/en-us/openspecs/microsoft_general_purpose_programming_languages/ms-vbal/efd3d84d-0d78-4456-882e-8422cf2938a5) and inactive Unicode lines. |
| Shape selection and paint | [Object model tests](../crates/teburu-vba/tests/vba_object_model_v3.rs) | Select [shapes](https://learn.microsoft.com/en-us/office/vba/api/excel.shapes.range) by number, name and array. Compare [line](https://learn.microsoft.com/en-us/office/vba/api/excel.shape.line) and [fill](https://learn.microsoft.com/en-us/office/vba/api/excel.shape.fill) colors separately. Check [line style and arrowheads](https://learn.microsoft.com/en-us/office/vba/api/excel.lineformat) at both ends. Change a [patterned fill](https://learn.microsoft.com/en-us/office/vba/api/excel.fillformat.patterned) back to solid. Verify the record and effect count after invalid input. |
| Scoped names | [Object model tests](../crates/teburu-vba/tests/vba_object_model_v3.rs) | Define the same name in a [workbook](https://learn.microsoft.com/en-us/office/vba/api/excel.workbook.names) and two [worksheets](https://learn.microsoft.com/en-us/office/vba/api/excel.worksheet.names). Edit [RefersTo](https://learn.microsoft.com/en-us/office/vba/api/excel.name.refersto) and delete one name. Verify the other two. |
| Application.Visible, Application.WindowState, Range.Address(xlR1C1) | [Object model](../crates/teburu-vba/tests/vba_object_model.rs) | Supported in memory. Compare [window constants](https://learn.microsoft.com/en-us/office/vba/api/excel.xlwindowstate) and [relative addresses](https://learn.microsoft.com/en-us/office/vba/api/excel.range.address). R1C1 formula input remains unsupported. |
| Range.Locked, Range.FormulaHidden | [Protection tests](../crates/teburu-vba/tests/vba_object_model_v3.rs) | Check [Locked](https://learn.microsoft.com/en-us/office/vba/api/excel.range.locked) and [FormulaHidden](https://learn.microsoft.com/en-us/office/vba/api/excel.range.formulahidden) on a mixed range. Compare Clear with ClearContents. Only the memory host stores these flags. |
| Range.SpecialCells | [Selection tests](../crates/teburu-vba/tests/vba_object_model.rs) | Combine [cell types](https://learn.microsoft.com/en-us/office/vba/api/excel.xlcelltype) and [value masks](https://learn.microsoft.com/en-us/office/vba/api/excel.xlspecialcellsvalue). Check each area, enumeration order and the no-match error. |
| Range.Find and Range.Replace | [Search and range tests](../crates/teburu-vba/tests/vba_object_model.rs) | Compare [Find](https://learn.microsoft.com/en-us/office/vba/api/excel.range.find) with explicit options. Record the first address or Nothing. Test saved settings and notes. For [Replace](https://learn.microsoft.com/en-us/office/vba/api/excel.range.replace), check the return value and each changed cell. An oversized result must leave the entire range unchanged. |
| Decimal arithmetic, SetAttr, Lock and Unlock | [Runtime cases](../crates/teburu-vba/tests/vba_runtime_gaps.rs) | Check [Decimal](https://learn.microsoft.com/en-us/office/vba/language/reference/user-interface-help/decimal-data-type) results as strings and compare VarType and Err.Number. Check [file flags and session locks](../crates/teburu-vba/tests/vba_runtime_gaps/locks.rs) with two open handles. |
| Conditional compilation, On Error, DefType and As New | [Language cases](../crates/teburu-vba/tests/vba_language.rs) | Test [string addition](https://learn.microsoft.com/en-us/office/vba/language/reference/user-interface-help/plus-operator) and [active error reset](https://excelmacromastery.com/vba-error-handling/). Compare chosen branches, [declared and implicit types](https://learn.microsoft.com/en-us/office/vba/language/concepts/getting-started/deftype-statements), [error handler state](https://learn.microsoft.com/en-us/office/vba/language/reference/user-interface-help/on-error-statement) and object creation after assignment to Nothing. |
| WithEvents, Implements, chart events and binary forms | [Event dispatch](../crates/teburu-vba/tests/vba_events.rs) and [forms](../crates/teburu-vba/tests/vba_capabilities.rs) | Check [As New and WithEvents](https://learn.microsoft.com/en-us/office/vba/language/reference/user-interface-help/dim-statement) with two listeners. Disconnect one and raise the event again. Check designer loading separately. A prefixed procedure name alone does not establish interface identity. |
| Application scheduling, storage, workbook and sheet structure | [Unavailable operations](../crates/teburu-vba/tests/vba_object_model.rs) | Check diagnostics and unchanged workbook state. Test the default denial separately from [local edits and output grants](../crates/teburu-vba/tests/vba_object_model_v3/local_edits.rs). |
| Formatting, filters, sorting, tables, names, comments, protection, windows, drawings, charts and printing | [Metadata and host tests](../crates/teburu-vba/tests/vba_object_model_v3.rs) | Enumerate [notes](https://learn.microsoft.com/en-us/office/vba/api/excel.worksheet.comments) and [filters](https://learn.microsoft.com/en-us/office/vba/api/excel.filters). Check the [active chart](https://learn.microsoft.com/en-us/office/vba/api/excel.application.activechart) after deletion. Check the memory host separately from Core and Document. Verify persistence by saving and reopening when supported. A memory-only change does not establish file support. |

## Residual risk acceptance

The owner risk acceptance for all unverified/ambiguous/deferred-acceptance
items is recorded in [UNVERIFIED-PARITY.md](UNVERIFIED-PARITY.md#owner-risk-acceptance-10)
(owner `@icepuma`, 2026-12-15). The accepted residual risk is that desktop
Excel/VBA parity and no-repair acceptance remain unexecuted until an Excel
environment runs [EXCEL-ACCEPTANCE.md](EXCEL-ACCEPTANCE.md) /
[vba/excel-acceptance-vba.md](vba/excel-acceptance-vba.md); no synthetic result
is labeled Excel-validated. Per-entry limitations, tolerances, capability-mock
contracts, and `conformance_pending` reasons remain tracked in the register and
in [functions/PARITY-NOTES.md](functions/PARITY-NOTES.md).

## Reproduce

```sh
bash scripts/conformance_campaign.sh
```

For the native/WASM and browser parity portions, run the existing package
workflow in `packages/teburu-wasm` (`bun run ci` and `bun run test:e2e`) as in
the CI `wasm-package` job.
