# Wild Corpus — Demo Set 1

> Generated from `manifest.json` · 2026-12-15 · 100 files / 2,093,248 bytes across 9 sources

This first dataset contains pinned, hashed OOXML workbooks and VBA/edge-case samples from the projects reviewed in [PRIOR-ART.md](../../../docs/plan/PRIOR-ART.md). It is a robustness/round-trip corpus, **not** a semantic oracle.

## Safety and usage

On 2026-12-15 we fetched ds1-094 through ds1-100 from the pinned MIT source.
We checked Git blob hashes, ZIP paths, expanded sizes and XML content.
We found no personal data, credentials, executable parts, external targets,
DTDs or entity declarations. These files are local, offline test inputs.

- **Never auto-run macros.** Files in `vba/` may contain VBA projects; parse/preserve only unless explicitly invoked in the sandbox.
- **Never open adversarial files in desktop Excel.** Files under `*/adversarial/` include malformed packages, encrypted files, XML bombs/XXE probes, and hostile metadata; run with strict limits only.
- The fetch script checks the URL, size and SHA-256 before it writes a workbook. It does not extract files or change the manifest.
- Upstream licenses remain in force. License texts/notices are in `LICENSES/`; every file records its source repo, commit, license, URL, SHA-256, and features.
- Reproduce downloads with `python3 fixtures/wild/fetch_demo_set_1.py` (commit SHA and URL are pinned).

## Sources

| Source | Repo (commit) | License | Files |
|---|---|---|---:|
| formualizer | [psu3d0/formualizer](https://github.com/psu3d0/formualizer) @ `25c6c7714246` | Apache-2.0 OR MIT | 6 |
| ironcalc | [ironcalc/ironcalc](https://github.com/ironcalc/ironcalc) @ `26d173ac6440` | MIT OR Apache-2.0 | 9 |
| opencalc | [CasualOffice/opencalc](https://github.com/CasualOffice/opencalc) @ `c6e2c05205ee` | Apache-2.0 | 17 |
| elixcee | [kent-tokyo/elixcee](https://github.com/kent-tokyo/elixcee) @ `941802e97d34` | MIT | 8 |
| wolfxl | [SynthGL/wolfxl-oss](https://github.com/SynthGL/wolfxl-oss) @ `cd640cf7817f` | MIT | 9 |
| umya | [MathNya/umya-spreadsheet](https://github.com/MathNya/umya-spreadsheet) @ `bbf7beb71e80` | MIT | 6 |
| calamine | [tafia/calamine](https://github.com/tafia/calamine) @ `89850f232f01` | MIT | 23 |
| poi | [apache/poi](https://github.com/apache/poi) @ `e56daf410977` | Apache-2.0 | 16 |
| excelize | [qax-os/excelize](https://github.com/qax-os/excelize) @ `4c1b45a910bc` | BSD-3-Clause | 6 |

### Excluded from this set

- **HyperFormula:** No OOXML workbook fixtures found in repository at pinned commit; tests use inline data. License file also requires legal review before any reuse.
- **formulas (vinci1it2000/formulas):** Test fixtures exist but repository is EUPL-1.1; omitted from committed dataset pending license review.
- **xlcalculator (bradbase/xlcalculator):** Test fixtures exist but repository license was not detected by GitHub API (NOASSERTION); omitted pending license verification.
- **pycel:** Repository URL used in research (dgilland/pycel) was not found on GitHub at access time.

## Files by category

### demo (70)

| ID | Local path | Bytes | Features | SHA-256 (prefix) |
|---|---|---:|---|---|
| ds1-001 | `formualizer/date1904_x15.xlsx` | 5435 | 1904-date-system, x15-extensions | `da7083354be5` |
| ds1-002 | `formualizer/tables_xr.xlsx` | 5823 | tables, xr-extensions | `7d0c268201e0` |
| ds1-003 | `formualizer/descriptor_unsigned.xlsx` | 5944 | zip-data-descriptor | `4d2cb8342884` |
| ds1-004 | `formualizer/zip_libreoffice.xlsx` | 7196 | zip-container, libreoffice-produced | `3d3ffe2a8d87` |
| ds1-005 | `formualizer/excel_text_comparison.xlsx` | 15072 | formulas, text-comparison | `056935eec1df` |
| ds1-006 | `formualizer/shared_formula_loading.xlsx` | 103149 | shared-formulas | `ba6524cc9d3b` |
| ds1-007 | `ironcalc/DynamicArrays.xlsx` | 11591 | dynamic-arrays, spills | `e0b4fce7adc0` |
| ds1-008 | `ironcalc/template_invoice.xlsx` | 16811 | template, formulas | `1b98e69f3481` |
| ds1-009 | `ironcalc/template_gantt_project_tracker.xlsx` | 36655 | template, formatting | `7ef5929fe212` |
| ds1-010 | `ironcalc/calc_XLOOKUP.xlsx` | 27383 | lookup, xlookup | `10af43589194` |
| ds1-011 | `ironcalc/calc_IRR.xlsx` | 18335 | financial, irr | `c6c19df3bd1c` |
| ds1-012 | `ironcalc/calc_REGEX.xlsx` | 11438 | text, regex | `38b0677f28e0` |
| ds1-013 | `ironcalc/calc_LAMBDA.xlsx` | 10383 | lambda, logical | `6fda1c171601` |
| ds1-014 | `ironcalc/calc_DATE_1904.xlsx` | 11197 | dates, 1904-date-system | `c56dda15952d` |
| ds1-015 | `ironcalc/calc_arithmetic.xlsx` | 11371 | operators, arithmetic | `09cc6ea14586` |
| ds1-016 | `opencalc/minimal.xlsx` | 1486 | minimal, generated | `337fa1fb161f` |
| ds1-017 | `opencalc/libreoffice-formulas.xlsx` | 5914 | formulas, libreoffice-produced | `b7eeb17ada35` |
| ds1-018 | `opencalc/openpyxl-formulas.xlsx` | 5037 | formulas, openpyxl-produced | `32696d0779ff` |
| ds1-019 | `opencalc/xlsxwriter-array.xlsx` | 5022 | array-formulas | `9cefe3a05cc9` |
| ds1-020 | `opencalc/xlsxwriter-1904.xlsx` | 5324 | 1904-date-system | `522da630a1ae` |
| ds1-021 | `opencalc/xlsxwriter-formulas.xlsx` | 5482 | formulas | `230a0ea00645` |
| ds1-022 | `opencalc/cjk-east-asian.xlsx` | 2953 | unicode, cjk | `6690d144aa82` |
| ds1-033 | `elixcee/mixed_types.xlsx` | 16060 | mixed-types | `162ef3aa7378` |
| ds1-034 | `elixcee/numeric_grid.xlsx` | 16213 | numeric-grid | `bcce7871c8f3` |
| ds1-040 | `elixcee/e2e_source.xlsx` | 6048 | e2e, formulas | `412a243672c9` |
| ds1-041 | `wolfxl/calc_sum_chain.xlsx` | 5020 | formulas, sum-chain | `9b0cf7aec3ce` |
| ds1-042 | `wolfxl/calc_cross_sheet.xlsx` | 5521 | formulas, cross-sheet | `e102bc81e752` |
| ds1-043 | `wolfxl/chart_line_trendline.xlsx` | 6603 | charts, trendline | `6c9458d12791` |
| ds1-045 | `wolfxl/external_links_basic.xlsx` | 2735 | external-links | `920c181d9710` |
| ds1-046 | `wolfxl/tier1_multiple_sheets.xlsx` | 10620 | multiple-sheets | `30671691d23d` |
| ds1-047 | `wolfxl/pivot_cf_table.xlsx` | 13468 | pivot, conditional-formatting, tables | `4ee3f6436a75` |
| ds1-048 | `wolfxl/table_slicers.xlsx` | 38902 | tables, slicers | `08f7746560b7` |
| ds1-049 | `wolfxl/pivot_chart_slicers.xlsx` | 53871 | pivots, charts, slicers | `61a2cce8968f` |
| ds1-050 | `umya/table.xlsx` | 9857 | tables | `1d452177b728` |
| ds1-051 | `umya/functions-excel-2010.xlsx` | 21127 | formulas, functions | `16a2f714110e` |
| ds1-052 | `umya/openpyxl.xlsx` | 4832 | openpyxl-produced | `becffd7ef4ac` |
| ds1-053 | `umya/tdf121887.xlsx` | 2433 | rendering, formatting | `8315635ac5d9` |
| ds1-054 | `umya/59021.xlsx` | 1933 | regression | `997e89569a75` |
| ds1-059 | `calamine/pivots.xlsx` | 34944 | pivots | `632407ef8f5a` |
| ds1-060 | `calamine/shared_formulas.xlsx` | 26318 | shared-formulas | `4d5efa5b41d7` |
| ds1-061 | `calamine/non_ascii_shared_formula.xlsx` | 39918 | shared-formulas, unicode | `e2d4b686c10b` |
| ds1-062 | `calamine/table-multiple.xlsx` | 11520 | tables | `8d39e98b17bc` |
| ds1-063 | `calamine/date_1904.xlsx` | 4922 | 1904-date-system | `8b9f2b71a468` |
| ds1-064 | `calamine/rich_text_shared_strings.xlsx` | 8498 | rich-text, shared-strings | `b8f7362e3c34` |
| ds1-065 | `calamine/errors.xlsx` | 9540 | errors | `8d2b17a3170a` |
| ds1-066 | `calamine/new_error_values.xlsx` | 9966 | errors, modern-errors | `4268040e1bb5` |
| ds1-067 | `calamine/backward_slash_part_name.xlsx` | 41148 | opc-edge, part-names | `17270be2c9b8` |
| ds1-068 | `calamine/nonstandard-xml-ns-prefix.xlsx` | 3081 | namespaces | `bb4c4bd4b90a` |
| ds1-069 | `calamine/strict_iso_paths.xlsx` | 21205 | strict-ooxml | `45ddc3571627` |
| ds1-074 | `poi/test.xltx` | 8566 | template | `9e1322b8e164` |
| ds1-075 | `poi/ExcelPivotTableSample.xlsx` | 19460 | pivots | `f0ef1d61c9f3` |
| ds1-076 | `poi/WithThreeCharts.xlsx` | 13841 | charts | `629b69bd250d` |
| ds1-077 | `poi/StructuredReferences.xlsx` | 10459 | tables, structured-references | `a746e336176f` |
| ds1-078 | `poi/MatrixFormulaEvalTestData.xlsx` | 14875 | matrix-formulas, dynamic-arrays | `12f1dcef889c` |
| ds1-079 | `poi/xlookup.xlsx` | 12031 | xlookup, lookup | `4d8fd3db6469` |
| ds1-080 | `poi/SampleSS.strict.xlsx` | 10006 | strict-ooxml | `cbfff2096b33` |
| ds1-081 | `poi/TestShiftRowSharedFormula.xlsx` | 8527 | shared-formulas, row-shift | `21f222c39b70` |
| ds1-082 | `poi/simple-monthly-budget.xlsx` | 18700 | budget-model, formulas | `cae00c6894b9` |
| ds1-083 | `poi/WithDrawing.xlsx` | 101696 | drawings | `97b1ab359d6a` |
| ds1-084 | `poi/comments.xlsx` | 10046 | comments | `6c0b2e28e42d` |
| ds1-088 | `excelize/CalcChain.xlsx` | 5838 | calc-chain | `d7123e493f73` |
| ds1-089 | `excelize/SharedStrings.xlsx` | 7386 | shared-strings | `2d3cfade2917` |
| ds1-090 | `excelize/MergeCell.xlsx` | 6343 | merged-cells | `db92fcdfbf0a` |
| ds1-094 | `calamine/bool_cell_values.xlsx` | 2213 | booleans | `54072fcab7c8` |
| ds1-095 | `calamine/inlineStr_cdata.xlsx` | 1938 | inline-strings, cdata | `e83c8f57b354` |
| ds1-096 | `calamine/shared_formula_large_index.xlsx` | 1546 | shared-formulas, large-index | `6734239de6e2` |
| ds1-097 | `calamine/whitespace_trim.xlsx` | 2901 | whitespace, shared-strings | `95a2d8a49f17` |
| ds1-098 | `calamine/xlsx_v_whitespace.xlsx` | 1935 | whitespace, numbers | `56bdbc5ee128` |
| ds1-099 | `calamine/renamed_workbook_part.xlsx` | 2524 | opc, relationships | `895dd375ff6d` |
| ds1-100 | `calamine/table_header_totals_rows.xlsx` | 3818 | tables, totals | `ffc3e2e21e82` |

### vba (14)

| ID | Local path | Bytes | Features | SHA-256 (prefix) |
|---|---|---:|---|---|
| ds1-023 | `opencalc/vba-hello.xlsm` | 2695 | vba, macro | `b6cc1e9c68d1` |
| ds1-024 | `opencalc/vba-broken.xlsm` | 1761 | vba, malformed-macro | `1d058819b71d` |
| ds1-035 | `elixcee/fixture1_values_styles_merge_hidden.xlsm` | 7087 | vba, styles, merged-cells, hidden-sheets | `eb92345261ad` |
| ds1-036 | `elixcee/fixture2_vba_macro.xlsm` | 10906 | vba, macro | `8f874a9523d9` |
| ds1-037 | `elixcee/fixture3_table_validation_conditional.xlsm` | 12297 | vba, tables, data-validation, conditional-formatting | `0eab623a7434` |
| ds1-038 | `elixcee/fixture4_hyperlink_comment_name.xlsm` | 14055 | vba, hyperlinks, comments, defined-names | `97eb0c36df9e` |
| ds1-039 | `elixcee/oracle-host.xlsm` | 9910 | vba, macro | `db72bfe35b32` |
| ds1-044 | `wolfxl/macro_basic.xlsm` | 11463 | vba, macro | `09c35d1580eb` |
| ds1-055 | `umya/libre.xlsm` | 260578 | vba, macro | `29e5f319c97d` |
| ds1-056 | `calamine/vba.xlsm` | 12752 | vba, macro | `2fe9f89f4a96` |
| ds1-057 | `calamine/vba_shift_jis.xlsm` | 13080 | vba, shift-jis | `aeb28f7b9e0f` |
| ds1-058 | `calamine/macro_sheets.xlsm` | 10777 | vba, macro-sheets | `e0556fd4cb86` |
| ds1-072 | `poi/SimpleMacro.xlsm` | 13796 | vba, macro | `f76c986f4ebc` |
| ds1-073 | `poi/mv-calculator-final-2-20-2013.xlsm` | 603138 | vba, macro, real-world-model | `7e7121abc054` |

### adversarial (15)

| ID | Local path | Bytes | Features | SHA-256 (prefix) |
|---|---|---:|---|---|
| ds1-025 | `opencalc/hostile-names.xlsx` | 1621 | hostile-names | `205cc304b9df` |
| ds1-026 | `opencalc/adversarial/content-type-wrong.xlsx` | 1486 | malformed, content-types | `337fa1fb161f` |
| ds1-027 | `opencalc/adversarial/content-types-missing.xlsx` | 1142 | malformed, content-types | `996ddd429f52` |
| ds1-028 | `opencalc/adversarial/dimension-lies.xlsx` | 1486 | malformed, dimension | `337fa1fb161f` |
| ds1-029 | `opencalc/adversarial/part-truncated.xlsx` | 1429 | malformed, truncated-part | `60da2b51b803` |
| ds1-030 | `opencalc/adversarial/path-traversal.xlsx` | 1602 | malformed, path-traversal | `6736ee108311` |
| ds1-031 | `opencalc/adversarial/rel-target-missing.xlsx` | 1488 | malformed, relationships | `c205a9a6fd5e` |
| ds1-032 | `opencalc/adversarial/shared-string-out-of-range.xlsx` | 1496 | malformed, shared-strings | `f112544f429d` |
| ds1-070 | `calamine/oversized_sparse_range.xlsx` | 1607 | sparse-range, limits | `f28e561326de` |
| ds1-071 | `calamine/password_protected.xlsx` | 14848 | encrypted, password-protected | `caae96225a5f` |
| ds1-085 | `poi/adversarial/poc-xmlbomb.xlsx` | 5240 | xml-bomb, entity-expansion | `5edcd16d3efc` |
| ds1-086 | `poi/adversarial/xxe_in_schema.xlsx` | 9801 | xxe | `95dc84089f25` |
| ds1-087 | `poi/adversarial/xlsx-corrupted.xlsx` | 6842 | corrupted | `56f6e3105f51` |
| ds1-091 | `excelize/adversarial/encryptAES.xlsx` | 8192 | encrypted, aes | `16369d4aceef` |
| ds1-092 | `excelize/adversarial/encryptSHA1.xlsx` | 14336 | encrypted, sha1 | `5ac2146436d2` |

### raw (1)

| ID | Local path | Bytes | Features | SHA-256 (prefix) |
|---|---|---:|---|---|
| ds1-093 | `excelize/raw/vbaProject.bin` | 16384 | vba-project, cfb | `e24a20eb3419` |
