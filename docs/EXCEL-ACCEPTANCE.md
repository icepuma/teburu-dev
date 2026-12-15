# Deferred Excel / VBA acceptance pack

**Status: unexecuted.** This repository currently has no desktop Excel or real-VBA environment in its development/CI loop. Every item in this pack is a deferred acceptance check; passing own validators, synthetic fixtures, and wild-corpus round-trips is **not** Excel validation. See [UNVERIFIED-PARITY.md](UNVERIFIED-PARITY.md) and [ADR-0006](adr/0006-validation-policy.md).

When an Excel environment becomes available (Windows desktop Excel/COM, Excel for the web + Office.js, or an automation host), run the checks below and record results with date, Excel build/version, platform, fixture hash, and evidence links.

## 1. Synthetic and wild fixture sets

- **Synthetic OOXML builders/tests**: `teburu_ooxml::fixtures` (`WorkbookFixtureBuilder`, `ZipPackageBuilder`, adversarial helpers) and `crates/teburu-ooxml/tests/{fixture_builders,adversarial_fixtures,matrix_conformance}.rs` generate transitional and strict packages, `.xlsx/.xlsm/.xltx/.xltm`, shared/rich strings, shared/array/data-table/dynamic formulas, tables/names/external links, hidden/chart/macro sheets, comments, drawings/charts skeletons, pivots, data validation/conditional formatting, connections/query tables, customXml, unknown `extLst`, odd ZIP metadata, and ZIP64.
- **Adversarial fixtures**: `teburu_ooxml::fixtures::adversarial` + `adversarial_fixtures.rs` cover ZIP bombs, path traversal, duplicate/case-conflicting entries, DTD/XXE/billion-laughs, malformed XML, corrupt relationships, encrypted/signed markers, unsupported compression — these fail closed and are not intended for Excel.
- **Machine-readable pack**: `crates/teburu-testkit/testdata/excel_acceptance_pack.json` (`teburu.excel-acceptance-pack.v1`, status `unexecuted`, `excel_validated: false`) is parsed/validated by `teburu_testkit::acceptance`; it rejects any attempt to mark itself executed/validated without evidence.
- **Curated wild corpus**: `fixtures/wild/demo-set-1/` (100 files, 2.09 MB, pinned hashes, manifest and licenses). Macros are **never** auto-run; parse-only and lossless round-trip checks are expected. Wild files are robustness/round-trip inputs, never semantic truth.
- **Edited-output fixtures**: emit one edited simple cell, one new cell/row, one formula edit, one calc-metadata/calcChain invalidation case, and one macro-enabled package edit per supported category; preserve the originals and generated outputs with hashes.

## 2. Open-without-repair and lossless fidelity checklist (M3/M8)

For each applicable synthetic fixture and selected wild fixtures (plain, strict OOXML, tables/names, shared formulas, array/data-table/dynamic formulas where supported, pivots/charts, comments/`extLst`, unknown extensions, macro/template packages):

1. Open emitted output in desktop Excel; record whether Excel opens it without repair prompts or warnings.
2. Verify sheets, names, tables, formulas, cached values, formatting, comments, drawings/charts, data validation/conditional formatting, merges, hyperlinks, and custom XML survive visually/semantically.
3. Recalculate (F9 / full calc) and compare recalculated values with Teburu's computed values within documented tolerances; record divergences in `UNVERIFIED-PARITY.md`.
4. Save from Excel and verify re-import by Teburu does not error and matches expected semantic summary.
5. For `.xlsm/.xltm`: verify `vbaProject.bin` exists, hash/bytes are unchanged, VBA project is visible in the VBA editor, and macros are not modified or added.
6. Verify calc metadata behavior: `calcPr` (`fullCalcOnLoad`/`forceFullCalc`), `calcMode`, iterative settings, and `calcChain.xml` policy (removal/absence) behave without repair; record Excel's recalculation behavior.
7. For F0/pristine documents: verify the emitted archive is byte-identical to the original (this is already checked by Teburu tests; Excel opening is an additional confirmation).

## 3. Calculation and runtime parity checklist (M5/M9)

Use the [open cases](CONFORMANCE.md#tests-for-open-cases) to select formulas,
published examples and comparison criteria. Record results for each function
separately. A price and its inverse can agree even if both use the wrong model.

1. Load golden formula workbooks covering coercion/type ordering, blank vs empty string, wildcards/criteria, 1900/1904 dates and serial 60, precision/rounding, array broadcasting, spills/`#SPILL!`/`A1#`, dynamic `INDIRECT`/`OFFSET`, LET/LAMBDA/higher-order functions, iterative circular references, and volatile-clock/RNG mocks.
2. Compare Excel-calculated results cell-by-cell with Teburu golden results; log every difference/ambiguity in `UNVERIFIED-PARITY.md` with the fixture and Excel version.
3. For runtime binding flows: import a synthetic workbook + binding manifest, supply inputs in Excel equivalents, compare typed outputs, errors (`#REF!`, `#DIV/0!`, `#VALUE!`, `#NAME?`, `#N/A`, `#SPILL!`), and recomputation behavior.
4. Validate error propagation and root-cause attribution against Excel's displayed error values.

## 4. VBA acceptance checklist (M10)

Only run macros in a disposable, network-isolated environment with explicit user consent. Never open untrusted wild macros with macros enabled outside an isolated VM.

1. For protected synthetic projects: execute only with host-supplied verified password (M10-49) and confirm wrong/missing password is refused without modifying bytes.
2. Extend the synthetic matrix across V1 language/runtime library, V2 application/workbook/worksheet/range/names/tables, V3 formatting/validation/comments/shapes/charts/UserForms, and sandboxed VFS/HTTP/environment/clipboard/host factories.
3. Compare results, error codes (`Err.Number`, `CVErr`), rounding/conversions, date serials, `Option Compare`, `ByRef`/`Optional`/`ParamArray`, classes/events, and `MsgBox`/`InputBox`/UserForm interactions with desktop Excel VBA.
4. Confirm `Declare`/Win32/COM/ActiveX/`Shell`/registry/UI automation remain blocked with typed diagnostics and cannot escape the sandbox.
5. Confirm `vbaProject.bin` is never modified and emitted macro-enabled workbooks still open in Excel with the project intact.
6. Record results in `UNVERIFIED-PARITY.md` and the VBA coverage audit (M10-46).

## 5. Optional automation harnesses (unexecuted, not CI-gating)

These optional harnesses are checked in for when a real Excel environment becomes
available; they are intentionally **not executed in CI** and do not mark any case
executed or Excel-validated:

- **Office.js**: `scripts/office-js/open_and_check.ts` — task-pane/Script Lab
  helper that opens fixture base64 via `Excel.createWorkbook`, collects worksheet
  names, and returns an unvalidated transcript for manual checklist review.
- **Windows COM**: `scripts/com/open_and_check.ps1` — PowerShell Excel COM
  helper that opens a fixture read-only with `AutomationSecurity=ForceDisable`,
  `DisplayAlerts=false`, events disabled, and writes a JSON transcript. Run only
  in a disposable, network-isolated Windows VM against fixture copies.
- **VBA runner**: still a manual checklist in section 4 / `docs/vba/excel-acceptance-vba.md`;
  run macros only in a disposable isolated VM with explicit consent.

Every harness must reject/record non-fixture workbooks, isolate profiles, disable
external links/auto-run except where explicitly testing `Workbook_Open`, and store
evidence artifacts under CI artifacts or reviewed local output rather than
committing binary Excel outputs. The machine-readable pack
(`crates/teburu-testkit/testdata/excel_acceptance_pack.json`) keeps every harness
and case marked `executed: false`/`excel_validated: false` until evidence is
reviewed and recorded here and in [UNVERIFIED-PARITY.md](UNVERIFIED-PARITY.md).

## 6. Result recording template

```text
Date:
Platform / Excel build:
Fixture / SHA-256:
Scenario:
Expected (Teburu/golden):
Observed (Excel):
Repair prompt / warnings:
Pass/Fail/Unverified:
Divergence / parity register entry:
Evidence path:
```
