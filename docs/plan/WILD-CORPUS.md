# Wild Corpus — Candidate Sources

> **Status:** Research candidate list · 2026-12-14  
> **Purpose:** Seed the curated wild corpus of real-world Excel files for robustness, lossless round-trip, performance, and feature-coverage testing. These files are **not** a semantic oracle; expected formula/VBA results come from synthetic spec/docs-derived fixtures. Wild macros are **never auto-executed** and files must be fetched/screened/hashed before use.

## First fetched dataset — `fixtures/wild/demo-set-1/`

The first wild-corpus dataset has been assembled (2026-12-14) at `fixtures/wild/demo-set-1/`:

- **93 files · 2,076,373 bytes (2.07 MB) · 9 sources**, pinned to git commits with SHA-256, source URLs, licenses/notices, features, and central-directory inspection notes in `manifest.json`.
- Sources: **Formualizer** (6, Apache-2.0 OR MIT), **IronCalc** (9, MIT OR Apache-2.0), **OpenCalc** (17, Apache-2.0), **Elixcee** (8, MIT), **WolfXL** (9, MIT), **umya-spreadsheet** (6, MIT), **calamine** (16, MIT), **Apache POI** (16, Apache-2.0), **excelize** (6, BSD-3-Clause).
- Categories: **63 demo**, **14 vba**, **15 adversarial**, **1 raw** (`vbaProject.bin`). Adversarial files cover malformed OOXML, path traversal, XML bomb/XXE probes, encrypted/password-protected packages, oversized sparse ranges, and corrupted archives.
- Reproducible fetch script: `fixtures/wild/fetch_demo_set_1.py`; license/notice files: `fixtures/wild/demo-set-1/LICENSES/`; generated overview: `fixtures/wild/demo-set-1/README.md`.
- Omitted from this dataset: **HyperFormula** (no OOXML workbook fixtures found; tests use inline data, and its license file needs review), **formulas** (EUPL-1.1 fixtures omitted pending license review), **xlcalculator** (license not detected; omitted pending verification), **pycel** (researched repo URL not found). These can be revisited if licensing clarity is obtained.
- Safety: macro-enabled files are parse-only unless explicitly invoked in the sandbox; adversarial files are parse-only under strict limits and must never be opened in desktop Excel. The dataset is a robustness/round-trip corpus, never a semantic oracle.

## Policy reminders

- Every candidate must pass: license/terms verification, provenance manifest entry (URL + commit/hash + date + license status), SHA-256, size check, malware/archive-bomb screening, PII review, and redistribution decision.
- If a file's license/terms do not clearly permit redistribution, keep it as an **external fixture** (hash-pinned URL fetched on demand or present only in a local corpus) rather than committing the binary.
- Adversarial files (XML bombs, corrupted packages, encrypted files, malformed ZIPs) go into a quarantined corpus that runs parse-only under strict limits and resource budgets.
- Open-source test suites are convenient because their licenses are clear and their files exercise obscure OOXML edges, but they are *test fixtures*, not representative business models; combine them with the open-data and macro-heavy samples below.

## Pinned sources

| Source | Commit / URL | License (verify before ingestion) | Why useful |
|---|---|---|---|
| **Apache POI** `test-data/spreadsheet` | `apache/poi` @ `e56daf4109779d371917656b162d995bc8d495ea` (2026-12-14) — `https://raw.githubusercontent.com/apache/poi/e56daf4109779d371917656b162d995bc8d495ea/test-data/spreadsheet/<file>` | Apache-2.0 | 368 `.xlsx/.xlsm/.xltx` files: charts, pivots, shared/array formulas, macros, strict OOXML, malformed/security cases. |
| **calamine** `tests/` | `tafia/calamine` @ `89850f232f0128fb886dc82201f9bb2c7c53dfbf` (2026-12-07) — `https://raw.githubusercontent.com/tafia/calamine/89850f232f0128fb886dc82201f9bb2c7c53dfbf/tests/<file>` | MIT (Cargo.toml) | Rich OOXML edge cases: VBA/Shift-JIS, pivots, rich data, shared formulas, tables, strict paths, odd names, encrypted, adversarial. |
| **bitpusher2k/ExcelMacros** | `bitpusher2k/ExcelMacros` @ `741238fb7286cd87d471d1a2364dde19cd88b234` (2026-07-04) — `https://raw.githubusercontent.com/bitpusher2k/ExcelMacros/741238fb7286cd87d471d1a2364dde19cd88b234/<file>` | MIT | Small macro-enabled workbooks and VBA source samples. |
| **excelize** `test/` | `qax-os/excelize` @ `4c1b45a910bc5c40ea289846ea59401897813e61` (2026-12-14) — `https://raw.githubusercontent.com/qax-os/excelize/4c1b45a910bc5c40ea289846ea59401897813e61/test/<file>` | BSD-3-Clause | Encrypted packages, calc chain, shared strings, raw `vbaProject.bin`. |
| **ACF Pathways Clearinghouse** | `https://pathwaystowork.acf.gov/sites/default/files/2023-08/pathways-intervention-export.xlsx` (HTTP 200 verified, 248,111 bytes, 2026-12-14; catalogued on data.gov) | Check data.gov/source terms (likely U.S. federal public data; verify before redistributing) | Real government dataset workbook for large data ingestion/round-trip. |

> Licenses above are from the repositories’ license files/Cargo metadata at the pinned commits; individual contributed test files should still be spot-checked. Do not copy third-party code into teburu; fixtures remain test data only.

## Recommended first batch (small, high-signal)

| ID | Source | File | Size | Focus |
|---|---|---|---:|---|
| W-001 | POI | `SimpleMacro.xlsm` | 13,796 | Basic VBA macro preservation / read-only project parsing |
| W-002 | POI | `mv-calculator-final-2-20-2013.xlsm` | 603,138 | Real-world macro-enabled calculator model |
| W-003 | POI | `ExcelWithAttachments.xlsm` | 62,646 | VBA + embedded attachments/OLE objects |
| W-004 | POI | `ExcelPivotTableSample.xlsx` | 19,460 | Pivot tables/cache preservation |
| W-005 | POI | `WithThreeCharts.xlsx` | 13,841 | Multiple charts/drawings |
| W-006 | POI | `WithChartSheet.xlsx` | 30,333 | Chart sheet handling |
| W-007 | POI | `StructuredReferences.xlsx` | 10,459 | Tables + structured references |
| W-008 | POI | `xlookup.xlsx` | 12,031 | Modern lookup formulas |
| W-009 | POI | `MatrixFormulaEvalTestData.xlsx` | 14,875 | Matrix/dynamic array formulas |
| W-010 | POI | `SampleSS.strict.xlsx` | 10,006 | Strict OOXML namespace/paths |
| W-011 | POI | `simple-monthly-budget.xlsx` | 18,700 | Small real-style budget model |
| W-012 | POI | `WithDrawing.xlsx` | 101,696 | Drawings/unknown parts preservation |
| W-013 | POI | `ExcelTables.xlsx` | 9,457 | Table structures |
| W-014 | POI | `test.xltx` | 8,566 | Template content type |
| W-015 | POI | `comments.xlsx` | 10,046 | Legacy comments |
| W-016 | POI | `DataValidations-49244.xlsx` | 10,705 | Data validation |
| W-017 | POI | `ConditionalFormattingSamples.xlsx` | 654,688 | Conditional formatting breadth |
| W-018 | POI | `TestShiftRowSharedFormula.xlsx` | 8,527 | Shared formula row-shift edge |
| W-019 | POI | `WorkbookProtection-workbook_password-2013.xlsx` | 8,171 | Protection metadata preservation |
| W-020 | calamine | `vba.xlsm` | 12,752 | VBA project parsing/preservation |
| W-021 | calamine | `vba_shift_jis.xlsm` | 13,080 | VBA + Shift-JIS codepage |
| W-022 | calamine | `macro_sheets.xlsm` | 10,777 | Macro sheet kinds |
| W-023 | calamine | `pivots.xlsx` | 34,944 | Pivot table variants |
| W-024 | calamine | `shared_formulas.xlsx` | 26,318 | Shared formulas |
| W-025 | calamine | `non_ascii_shared_formula.xlsx` | 39,918 | Unicode shared formulas |
| W-026 | calamine | `table-multiple.xlsx` | 11,520 | Multiple tables |
| W-027 | calamine | `date_1904.xlsx` | 4,922 | 1904 date system |
| W-028 | calamine | `strict_iso_paths.xlsx` | 21,205 | Strict OOXML/ISO paths |
| W-029 | calamine | `rich_text_shared_strings.xlsx` | 8,498 | Rich shared strings |
| W-030 | calamine | `backward_slash_part_name.xlsx` | 41,148 | Non-standard OPC part name |
| W-031 | calamine | `nonstandard-xml-ns-prefix.xlsx` | 3,081 | Arbitrary XML namespace prefixes |
| W-032 | calamine | `errors.xlsx` / `new_error_values.xlsx` | 9,540 / 9,966 | Error values (legacy + modern) |
| W-033 | calamine | `picture_richdata.xlsx` | 185,998 | Pictures/rich data |
| W-034 | calamine | `pictures_in_cell_and_over_cell.xlsx` | 12,878 | In-cell image feature |
| W-035 | calamine | `shared_formula_bench.xlsx` | 11,785 | Shared formula performance |
| W-036 | calamine | `EMSI_JobChange_UK.xlsx` | 121,833 | Larger data-oriented workbook |
| W-037 | bitpusher2k | `LogMacro-Workbook.xlsm` | 48,414 | MIT macro-heavy workbook |
| W-038 | excelize | `CalcChain.xlsx` | 5,838 | Calc chain metadata |
| W-039 | excelize | `SharedStrings.xlsx` | 7,386 | Shared strings table |
| W-040 | excelize | `vbaProject.bin` | 16,384 | Standalone CFB/MS-OVBA test sample |
| W-041 | ACF/data.gov | `pathways-intervention-export.xlsx` | 248,111 | Public government dataset workbook |

## Additional feature/performance candidates

| ID | Source | File | Size | Focus |
|---|---|---|---:|---|
| W-101 | POI | `StructuredRefs-lots-with-lookups.xlsx` | 325,446 | Large structured refs + lookups (performance) |
| W-102 | POI | `FormulaEvalTestData_Copy.xlsx` | 65,011 | Broad formula workload |
| W-103 | POI | `simple-table-named-range.xlsx` | 9,785 | Named ranges + table |
| W-104 | POI | `WithEmbeded.xlsx` | 23,668 | Embedded objects |
| W-105 | POI | `WithTextBox.xlsx` | 9,661 | Text boxes/drawings |
| W-106 | POI | `NewlineInFormulas.xlsx` | 8,935 | Formula text/newline edge |
| W-107 | POI | `AmpersandHeader.xlsx` | 9,480 | Header/footer escaping |
| W-108 | calamine | `multi_axis_shared_formula.xlsx` | 9,056 | Shared formula translation |
| W-109 | calamine | `inventory-table.xlsx` | 8,347 | Tables/named ranges |
| W-110 | calamine | `date_east_asian.xlsx` | 3,726 | East Asian date format/locale edge |
| W-111 | calamine | `formula.issue.xlsx` | 8,626 | Formula edge case |
| W-112 | calamine | `zip_local_header_mismatch_vba.xlsm` | 12,752 | Non-standard ZIP + VBA |
| W-113 | calamine | `pivot_table_part_paths.xlsx` | 3,788 | Pivot part path edge |
| W-114 | excelize | `MergeCell.xlsx` | 6,343 | Merged cells |
| W-115 | bitpusher2k | `ExcelMacros.vba` | 26,618 | VBA source corpus (text, not workbook) |

## Quarantine / adversarial candidates (parse-only, strict limits, never auto-open)

| ID | Source | File | Focus |
|---|---|---|---|
| W-201 | calamine | `password_protected.xlsx` | Encrypted/password-protected package (reject/pass-through) |
| W-202 | excelize | `encryptAES.xlsx`, `encryptSHA1.xlsx` | Encrypted OOXML variants |
| W-203 | POI | `poc-xmlbomb.xlsx` | XML entity/expansion attack |
| W-204 | POI | `xxe_in_schema.xlsx` | External entity/XXE attempt |
| W-205 | POI | `xlsx-corrupted.xlsx` | Corrupted archive |
| W-206 | calamine | `oversized_sparse_range.xlsx` | Sparse-dimension/memory limit |
| W-207 | calamine | `zip_local_header_mismatch.xlsx` | ZIP header mismatch handling |
| W-208 | calamine | `pivot_cache_definition_xml_error.xlsx` | Malformed pivot cache XML |
| W-209 | POI | `clusterfuzz-testcase-minimized-*.xlsx` | Fuzz-derived malformed packages |

## Gaps to fill during M0 curation

- Public workbooks with **real UserForms/designer streams** (VBA forms), beyond synthetic fixtures.
- Larger real financial models with deep dependency chains and iterative/circular references.
- Workbooks containing slicers/timelines, Power Query/connections, threaded comments, ActiveX controls, digital signatures, and external workbook links with cached values.
- Strict OOXML `.xlsm`/template variants if available.
- Reproducible benchmark corpus with stable download sources; record download date + SHA-256 and never silently update a pinned fixture.

## Not selected yet

- Generic “free Excel templates” sites and practice-dataset repos whose license/terms are unclear or require attribution we cannot satisfy automatically.
- Excel add-ins (`.xlam`) and legacy `.xls/.xlsb` files for now: OOXML `.xlsx/.xlsm/.xltx/.xltm` is the 1.0 format scope.
