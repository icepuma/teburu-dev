# Prior Art — Libraries and Projects Doing Similar Things

> **Status:** Research note · 2026-12-14 · **build-vs-adopt resolved: build from scratch**  
> **Purpose:** Learn from existing spreadsheet engines, lossless OOXML editors, VBA runtimes, and runtime-binding libraries. Findings are **reference material, benchmark baselines, and fixture sources only**: teburu is a confirmed complete from-scratch rewrite (no wrapping, vendoring, or copying prior-art engine/runtime code). Scope remains AGPL-3.0-or-later, native Rust + TS/WASM, all V1–V3 VBA layers + sandboxed capabilities, input API, lossless export/import, no DB access, “wicked fast”.

## Compatibility checks for users

These checks compare documented capabilities. They do not measure other engines or establish equivalent results.

| Task | Reference | What you can check in Teburu |
|---|---|---|
| Read and write XLSX | [IronCalc](https://github.com/ironcalc/IronCalc) | Run the [ZIP bundle example](../../README.md#quick-start). It checks byte identity after an unedited round trip. [Edit tests](../../crates/teburu-ooxml/tests/matrix_conformance.rs) check preservation after a change. |
| Read binary Excel files | [Calamine readers](https://docs.rs/calamine/latest/calamine/) | Teburu only imports [OOXML workbooks](../FAQ.md#what-formats-are-supported). XLS and XLSB remain outside the current scope. |
| Search sorted data | [Microsoft XMATCH](https://support.microsoft.com/en-gb/excel/functions/xmatch-function) and [XLOOKUP](https://support.microsoft.com/en-us/excel/functions/xlookup-function) | Run the [binary lookup tests](../../crates/teburu-functions/tests/functions_more.rs). Check CALC-012 in the [parity register](../UNVERIFIED-PARITY.md) for limitations. |
| Resume a calculation after a host request | [Teburu workflow example](../../crates/teburu/examples/workflow_inputs.rs) | Run `cargo run --locked -p teburu --example workflow_inputs`. Check that the state changes from `input_required` to `completed` and that the result is 30. |

## Executive summary

1. **Formula engines already exist in Rust/WASM under AGPL-compatible licenses.** Formualizer (Apache-2.0; README also says MIT/Apache-2.0) and IronCalc (MIT/Apache-2.0) both claim 400–500 Excel functions, dynamic arrays/LAMBDA, Rust + WASM, and incremental/xlsx support. OpenCalc (Apache-2.0, alpha) goes further with lossless `.xlsx` round-trips, 494 functions, preservation reports, and deterministic guarantees.
2. **Nobody found combines all of teburu’s requirements.** No inspected project combines: lossless preserve-then-patch + graph export/import + app input/output diagnostics + full all-layer VBA execution (V1–V3/forms) + input-request suspend/resume + wicked-fast native/WASM.
3. **VBA execution is the biggest differentiator and the biggest risk.** Elixcee (MIT, Rust/WASM) runs a bounded, data-processing VBA subset headlessly; LibreOffice has a VBA compatibility layer tied to LibreOffice. No mature embeddable Rust library implements full Excel VBA + object model + forms/events + sandboxed file/network capabilities. Elixcee and OpenCalc are useful references and benchmark baselines, but their documented gaps show how far V2/V3/forms/capabilities are from a typical subset.
4. **Our preserve-then-patch instinct matches the state of the art.** WolfXL, OpenCalc, Elixcee, and `ooxml` all converge on “untouched parts/payloads stay intact; patch only changed cells; reject or report edits that would damage unmodeled content”. OpenCalc adds an explicit compatibility report; Elixcee adds a structural `validate` command. Both ideas are already reflected in M3/M8; we should strengthen the compatibility report and preflight validation.
5. **From-scratch rewrite confirmed; prior art used as benchmark/reference/fixtures only.** Formualizer/IronCalc/OpenCalc/Elixcee are **not** wrapped, vendored, or copied. We benchmark against their public performance claims, borrow high-level architecture/safety ideas, and use their MIT/Apache/BSD-licensed test workbooks as wild-corpus data (`fixtures/wild/demo-set-1/`). Building 400–500 functions + engine/VBA in-house is the largest schedule risk and is tracked as such.
6. **Range-node/hyperedge dependency graphs are validated.** HyperFormula has a known issue where finite ranges create a graph vertex per cell; Formualizer advertises region-based dependency tracking. Teburu’s interned `Range` nodes + dependency hyperedges + interval indexes avoid that scaling trap.
7. **Speed bar is high.** Formualizer claims 1M formulas in 0.26 s after load and ~48 ms for a single-input incremental recalc; Elixcee/WolfXL publish aggressive xlsx I/O benchmarks. Our M0 performance SLOs should benchmark against these libraries, not against naive implementations.

---

## 1. Spreadsheet / formula engines

| Project | Language / targets | License | Relevant capabilities | Lessons / relation to teburu |
|---|---|---|---|---|
| **Formualizer** (`psu3d0/formualizer`) | Rust core; Python/PyO3; WASM | Apache-2.0 per GitHub API; README badge says MIT/Apache-2.0 (verify Cargo metadata) | 400+ Excel functions, dynamic arrays, `LET`/`LAMBDA`, incremental dependency graph, region-based tracking, cycle detection/iterative calc, injectable clock/timezone/RNG, typed inputs/outputs (“SheetPort”), change log/undo, native XLSX reader + umya writer, custom/WASM plugins. Claims 1M formulas 0.26 s (2.58 s load) and ~48 ms single-input recalc. | Closest Rust competitor and **performance/benchmark baseline** (not a dependency). Its SheetPort typed I/O and deterministic controls are useful ideas to reimplement from scratch. It uses a writer (umya) rather than preserving unknown OOXML parts for F1. |
| **IronCalc** (`ironcalc/ironcalc`) | Rust core; WASM/JS; Python bindings | MIT OR Apache-2.0 | ~500 functions, xlsx import/export, stylistic formatting, multilingual/WASM, minimal dependencies. | Mature Rust/WASM calculation precedent and benchmark baseline. Its xlsx import/export is model-based, not our preserve-then-patch lossless contract; no VBA runtime/graph bundle. |
| **OpenCalc** (`CasualOffice/opencalc`) | Rust engine + WASM editor, 16 crates | Apache-2.0 | Alpha. `.xlsx/.xlsm/.ods`; 494 functions; spills/`#SPILL!`, `LET`/`LAMBDA`, `MAP`/`REDUCE`/`SCAN`/`BYROW`/`BYCOL`; unmodified file saves byte-for-byte; `.xlsm` preserves VBA project byte-for-byte; semantic fixed point gated; unmodeled parts retained byte-for-byte or named in a compatibility report (“Nothing is lost silently”); deterministic contract; **VBA shown read-only and never run**; macros are JS sandboxed. | Closest overall architecture match for OOXML/calc/determinism, and strong validation that byte-for-byte unchanged + “reject/name unmodeled edits” is achievable. Missing vs teburu: VBA **execution** (all V1–V3 layers + sandboxed capabilities), lossless graph bundle export/import, app input/output/error-diagnostic runtime, and our export/import contracts. Reference only; no code reuse. |
| **HyperFormula** (`handsontable/hyperformula`) | TypeScript | Main `LICENSE.txt` currently states proprietary/commercial terms; a core subpackage shows MIT — **treat as license-ambiguous, do not embed without legal review** | 400+ formulas, dependency graph, CRUD/undo, workers/Node; 85% of Excel function count referenced. | Great design reference for dependency graph/engine layering, but not a Rust/WASM dependency candidate. Known issue: finite ranges create one vertex per cell, causing memory/perf blowups — validates teburu range-node/hyperedge design. |
| **pycel** / **formulas** / **xlcalculator** (Python) | Python | Varies (often GPL/EUPL/MIT; check per package) | Parse workbooks into Python-compiled DAGs / model graphs and evaluate; function coverage varies; incremental vs full recompute differs. | Prior art for dependency-graph extraction and formula-to-code translation; also evidence that “just compile to Python” breaks on Excel semantics, dynamic arrays, and incomplete function coverage. Not embeddable; useful for ideas. |
| **Elixcee** (`kent-tokyo/elixcee`) | Rust/WASM + Python + CLI | MIT | Fast xlsx reader/writer, formula recalculation subset, **bounded headless VBA runtime** (data-processing subset), validation command, diagnostics, bounded reader/execution controls, browser playground. Explicitly notes unsupported OOXML parts may be preserved/lost/rejected depending on operation. | Cross-category: performance benchmark (1M cells read/write claims) and the most direct existing Rust/WASM VBA precedent. See §3. |

### Takeaways for M4–M6

- **Implement the calculation engine and function library in-house (ADR-0013).** Formualizer/IronCalc/OpenCalc are reference and benchmark baselines, not backends. Track function coverage against the official catalog snapshot, dynamic arrays/spills, LAMBDA/LET, iterative calc, error/coercion behavior, locale/determinism, incremental==full recalc, and extensibility for custom/VBA UDFs.
- **Keep our own semantic layer:** lossless workbook package/emission, property graph + export/import, input/capability-request runtime, error attribution/lints, VBA bridge, and performance instrumentation are teburu-specific and built from scratch.
- **Adopt OpenCalc/WolfXL safety patterns (as ideas, not code):** explicit compatibility report, preflight/reject before a non-preservable edit, semantic fixed-point tests, byte-for-byte unmodified save, and real Excel-style flags (`fullCalcOnLoad`).
- **Benchmark against rivals from day one:** Formualizer/IronCalc/calamine/Elixcee public performance claims give us concrete targets for large import, 1M-formula evaluation, and single-input incremental recalc.

---

## 2. Lossless OOXML editing and validation

| Project | Language / license | What it demonstrates | Lessons for teburu |
|---|---|---|---|
| **WolfXL OSS** (`SynthGL/wolfxl-oss`) | Python API + Rust backend; MIT (Community) | `modify=True` patches changed cells and owned package metadata while preserving unchanged styles, charts, conditional formatting, validation, sparklines, and VBA (`keep_vba=True`) “within published compatibility boundaries”; supports `fullCalcOnLoad`; includes a round-trip fidelity harness and explicit Community vs Commercial feature boundary. | Confirms patch-only modify mode + documented boundaries + fidelity harness. Its commercial boundary (advanced VBA/Power Query/rendering) highlights where hard features sit. Our F1 contract should publish similar boundaries and compatibility reports. |
| **OpenCalc** | Rust; Apache-2.0 | Unmodified saves byte-for-byte; `.xlsm` keeps VBA project byte-for-byte; semantic fixed point gated; unmodeled parts retained byte-for-byte or named in a compatibility report; rejects/hides unsupported browser operations when lossless preservation is unavailable. | Strongest confirmation of D1/D7. Copy the ideas: compatibility report naming what was preserved vs unmodeled, preflight rejection, and semantic fixed-point tests. |
| **Elixcee** | Rust/WASM/Python; MIT | `validate` command detects structural problems that make Excel offer repair (independent of writer); browser playground rejects features (external links, pivot caches, embedded media, threaded comments, slicers, custom XML) when lossless preservation is unavailable; unsupported OOXML may be preserved/lost/rejected depending on operation. | Our M3 structural validators and M8 fail-closed gates align. Add a preflight check at import/edit time that identifies non-preservable features/operations before accepting an edit, and a clear per-operation fidelity report. |
| **`ooxml`** (`ChristopherVR/ooxml`) | TypeScript/JS viewer tooling; Apache-2.0 | Describes round trips that “keep what they do not understand”: untouched parts stay byte-for-byte, unknown markup preserved, edits that would damage unsupported content rejected. | Independent validation of preserve-then-patch for lossless Office round-trips. |
| **Apache POI** / **Open XML SDK** | Java (Apache-2.0) / .NET (MIT) | Mature OPC/package and strongly-typed-part APIs; raw package parts and unknown elements/extensions can be retained while typed layers handle known content; POI also ships large xlsx/xlsm test corpora. | Precedent for “typed model over raw parts” and fixture corpora (POI is a wild-corpus source). Regenerating whole files from a typed model still loses unknown content — avoid that path for edits. |
| **Flat OPC XML** (Microsoft) | Format concept, single-file XML package | Represents an entire OPC package (all parts + content types + relationships) as one XML document, convertible to/from `.xlsx`. | Prior art for a self-contained single-file export format. Our v1 can offer self-contained canonical JSON + NDJSON/blob container; Flat-OPC-style single-file XML is another possible lossless package encoding to evaluate in M2/M7. |
| **umya-spreadsheet** / **calamine** / **rust_xlsxwriter** | Rust; MIT / MIT / MIT+Apache-2.0 | umya: pure-Rust xlsx read/write with eager full-workbook model; calamine: very fast read-only parser; rust_xlsxwriter: write-only. | Useful as fast readers/writers, independent parsing references, or wild-corpus cousins; none replaces our lossless patch-first F1 path. calamine is already a wild-corpus source. |

---

## 3. VBA runtimes and tooling

| Project | Language / license | Capabilities | Gaps / lessons |
|---|---|---|---|
| **Elixcee** (`kent-tokyo/elixcee`) | Rust + WASM + Python; MIT | Headless “bounded VBA execution”: `Sub`/`Function`, `Dim`/`Const`/`Static`, `Type`/`Enum`, `Optional`/`ParamArray`/`ByRef`, control flow, `On Error`, `ReDim Preserve`, class modules, arrays, `Collection`, `Scripting.Dictionary`; `Range`/`Cells`, `.Value/.Value2/.Formula/.FormulaR1C1`, `Offset/Resize/End/CurrentRegion`, `Find/FindNext`, sheet code names, `WorksheetFunction.VLookup`, `Font`/`Interior` formatting subset, `Selection`/`ActiveCell`; `check` reports unsupported members before execution. | Most relevant VBA prior art. Explicitly **not a full Excel desktop replacement**: UI operations are skipped/modeled/reported; Chart/Drawing/Pivot editing and formula compatibility remain bounded; unsupported OOXML may be lost/rejected. No documented evidence of full V1–V3 coverage, UserForms/designer parsing, resumable input-request protocol, or all-layer event parity. Evaluate as a reference/benchmark, MIT-licensed code source (with notices), or possible partial backend — not as a turnkey solution for our all-layer goal. |
| **LibreOffice VBA compatibility layer** | C++ (LibreOffice, MPL-2.0) | Translates/runs many VBA macros against LibreOffice Basic/UNO API; documented compatibility gaps. | Proves VBA-on-non-Excel is possible at scale, but it is tied to LibreOffice internals/UNO — not an embeddable Rust/WASM runtime. Its compatibility documentation is a reminder to publish an explicit supported-member matrix. |
| **pyOpenVBA** (`WilliamSmithEdward`) / **vba_extract-rs** / **xlide_vscode** | Python / Rust / TS tooling | Read/write or extract VBA projects/modules from Office files without COM; VS Code integration. | Useful references/tools for CFB/MS-OVBA structure and module source handling; not interpreters. Our VBA project parser must stay read-only and preserve bytes. |
| **Rubberduck** / **twinBASIC** | .NET VBA IDE add-in / VB-compatible compiler | Static analysis/refactoring for VBA; language evolution/compiler. | Not embeddable runtimes; useful references for VBA grammar/parser edge cases and tooling expectations. |
| **Excel 4.0 (XLM) macro corpora** (`carbonblack/excel4-tests`) | Security test samples | Obfuscated XLM macro execution techniques. | Out of scope for execution; reinforces why macros from wild files must never auto-run and XLM stays unexecuted. |

### VBA takeaways

- Full VBA + Excel object model + forms/events is not a solved commodity in the Rust/WASM ecosystem. Elixcee shows a practical subset architecture in Rust, and its explicit “not full Excel desktop replacement” boundary supports teburu’s own documented coverage inventories and sandbox boundaries.
- Teburu reimplements VBA in-house (ADR-0013). Use Elixcee/OpenCalc feature lists and documentation as reference/benchmark inputs only; no code copying or wrapping. Their documented gaps show why V1–V3 + forms + input/capability request coverage needs our own inventories and CI gates.
- Preserve OpenCalc/Elixcee safety ideas: parse/`check` before execution, reject unsupported members early, bound everything, show explicit unsupported-feature diagnostics, never execute macros from wild corpus automatically.

---

## 4. Runtime bindings, diagnostics, and export/import prior art

- **Formualizer SheetPort** exposes typed inputs/outputs and deterministic environment injection (clock/timezone/random seed) with change logs/undo — similar to our M9 input/output bindings. Teburu adds uniform `InputSpec`/`InputRequest` handling (including prompts/forms/host capabilities), error attribution/lints, and graph queries.
- **Excel formula linters/auditors** (commercial add-ins, spreadsheet-risk tools) flag broken references, inconsistent formulas, hard-coded constants, and error cells — validates our M9 lint categories. No open-source Rust library found that packages these as a headless graph-backed runtime API; this is teburu-specific.
- **Flat OPC XML** and **NDJSON/zip+blob containers** are proven ways to serialize an OPC package losslessly; `WorkbookBundle` adds property-graph tables and content-addressed blobs, and must round-trip canonically (node/edge/property/blob/revision equality) and re-emit F0/F1 bytes. Graph exchange formats (GraphML, GEXF, GraphSON/JSON) are useful as optional export projections, but none carries OOXML package parts losslessly; a zip/JSON bundle with blobs is required for workbook round-trips.
- **WolfXL fidelity harness**, **OpenCalc semantic fixed point**, and **Elixcee `validate`** provide three complementary verification techniques we should adopt: corpus fidelity diffing, model fixed-point equality, and structural repair-risk validation.

---

## 5. How prior art is used now (from-scratch decision)

**Confirmed decision:** build every engine/runtime layer from scratch. No third-party spreadsheet/formula/VBA/OOXML-editing library is wrapped, vendored, or copied. General-purpose infrastructure crates (ZIP/XML/compression/hash/codecs) remain allowed under the AGPL-compatible dependency policy.

| Area | Use of prior art | Guardrail |
|---|---|---|
| Calculation engine/functions (M4–M6) | Reimplement in-house. Use Formualizer/IronCalc/OpenCalc public benchmarks and feature lists as performance/coverage baselines; borrow high-level ideas (incremental dependency scheduling, deterministic injection, typed I/O, range-region dependency tracking). | No engine dependency, no code copying; M0-26 performance SLOs compare against rival public numbers. Building 400–500 functions + engine in-house is the largest schedule risk. |
| VBA runtime (M10) | Reimplement in-house. Use Elixcee/OpenCalc/LibreOffice VBA documentation and feature lists as reference/benchmarks; capability model (VFS/network/UI/host factories) designed in-house. | No VBA engine dependency/code copying; supported-member coverage inventories + CI gate. |
| Lossless OOXML package/emission (M3/M8) | Build in-house (raw-copy OPC + lossless XML patcher). Adopt high-level ideas: OpenCalc compatibility report/preflight rejection, WolfXL fidelity harness, Elixcee `validate` repair-risk checks. | No copying; use our own validators + synthetic/wild data. |
| Export/import format (M2/M7) | Build in-house canonical JSON/NDJSON + content-addressed blobs; evaluate Flat-OPC-style single-file XML/zip container as an additional encoding. | Lossless graph + raw package parts + fast round-trip; no DB/storage code. |
| Runtime/input/error API (M9) | Build in-house; borrow SheetPort-style typed I/O/determinism ideas and linter categories at the concept level. | Core teburu differentiator. |
| Test data | Use MIT/Apache/BSD-licensed workbooks from prior-art projects as wild-corpus fixtures. | `fixtures/wild/demo-set-1/` (100 files, 2.09 MB, 9 sources, pinned commits, SHA-256, licenses/notices, fetch script). Fixtures are robustness/round-trip data only, never semantic oracles; wild macros never auto-run. |
| Benchmarks/validation | Compare against Formualizer/IronCalc/calamine/Elixcee public claims and OpenCalc/WolfXL/Elixcee validation ideas. | Keeps “wicked fast” and lossless claims honest and measurable; never copy expected outputs from another engine as Excel truth. |

> Licenses of prior-art projects/fixtures are recorded in `fixtures/wild/demo-set-1/LICENSES/` and the dataset manifest. No prior-art engine code enters teburu; fixture data remains under upstream licenses.

---

## 6. Sources (accessed 2026-12-14)

- Formualizer — https://github.com/psu3d0/formualizer (Apache-2.0 per GitHub API; README lists MIT/Apache-2.0; benchmarks/features from README)
- IronCalc — https://github.com/ironcalc/ironcalc (MIT OR Apache-2.0)
- OpenCalc — https://github.com/CasualOffice/opencalc (Apache-2.0)
- HyperFormula — https://github.com/handsontable/hyperformula (license file reviewed; check before use)
- Elixcee — https://github.com/kent-tokyo/elixcee (MIT; README, `FUNCTIONS.md`)
- WolfXL OSS — https://github.com/SynthGL/wolfxl-oss (MIT)
- `ooxml` — https://github.com/ChristopherVR/ooxml (Apache-2.0)
- `umya-spreadsheet` — https://github.com/MathNya/umya-spreadsheet (MIT)
- calamine — https://github.com/tafia/calamine (MIT)
- Apache POI — https://github.com/apache/poi (Apache-2.0)
- LibreOffice VBA support documentation — https://help.libreoffice.org/latest/en-US/text/sbasic/shared/vbasupport.html
- Excelize — https://github.com/qax-os/excelize (BSD-3-Clause)
- pyOpenVBA — https://github.com/WilliamSmithEdward/pyOpenVBA
- Flat OPC XML overview (Microsoft Office XML formats) — search Microsoft Learn for “Flat OPC” / “Office Open XML Flat OPC”.
