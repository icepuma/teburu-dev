# Unverified Excel / VBA parity register

This register tracks behavior that is implemented from documentation/specifications and synthetic fixtures but has **not** been cross-checked against desktop Excel or real VBA. It is required by [ADR-0006](adr/0006-validation-policy.md) and referenced by the delivery checklist.

**Status legend**

- **Unverified** — implemented from documented semantics; no real Excel/VBA oracle run.
- **Ambiguous** — sources are contradictory or underspecified; a documented behavior was chosen and kept behind tests so it can be revised.
- **Deferred acceptance** — an acceptance pack exists or is planned; execution waits for an Excel/VBA environment.

Desktop Excel/VBA acceptance is **unexecuted** for every item below. No output of Teburu is labeled “Excel-validated”.

## Excel calculation semantics

| ID | Area | Chosen behavior / documentation | Risk / status |
|---|---|---|---|
| CALC-001 | Coercion & precedence | `+ - * / ^`, unary signs, `%`, `&`, comparisons, Excel type ordering (number < text < bool), case-insensitive text comparison, blank vs empty-string rules, and array lifting follow documented semantics in `teburu-calc::{coerce, operators}`. | **Unverified / ambiguous** (unary minus vs exponentiation, array broadcasting mismatches, locale-dependent coercion). |
| CALC-002 | Numeric precision & rounding | IEEE-754 `f64` arithmetic, 15-significant-digit General text formatting, binary ties documented in `teburu-calc::coerce`; `ROUND*` behavior derived from docs. | **Unverified** (Excel internal precision cleanup, binary decimal rounding ties). |
| CALC-003 | Date systems | 1900 system with the serial-60 fake leap day and 1904 system implemented in `teburu-core::date`; date functions use workbook date system. | **Unverified** (negative serial edge cases, pre-1900 dates, `DATE` year < 1900 behavior). |
| CALC-004 | Criteria engine | Comparison operators, wildcards `*`/`?`/`~`, numbers stored as text, blank/empty/error criteria follow `teburu-calc::criteria`. | **Unverified / ambiguous** (blank criteria semantics, wildcard/escape edge cases). |
| CALC-005 | Text / Unicode | `LEN`/`LEFT`/`RIGHT`/`MID` count Unicode scalar values; case conversion uses documented Unicode mappings; `SEARCH` wildcards case-insensitive. | **Unverified** (Excel UTF-16 code unit vs scalar-value edge cases, collation, ligatures, full-width characters). |
| CALC-006 | Defined names, tables, 3D refs | Binding precedence, sheet-scoped shadowing, structured-reference resolution, and 3D ordering follow `teburu-calc::binder` tests. | **Unverified** (table special-item corner cases, external-name forms). |
| CALC-007 | Cycles & diagnostics | Non-iterative cycles return `#REF!` with a cycle diagnostic; iterative settings/order are documented with fixtures. | **Unverified** (display value cells in cycles, convergence order parity). |
| CALC-008 | Dynamic arrays & spills | Spill materialization, `#SPILL!` obstruction, `A1#` spill ranges, spill cleanup, and dynamic `INDIRECT`/`OFFSET` dependencies are tested against synthetic fixtures. | **Unverified** (nested spills, spill operator with tables/names, stabilization order corners). |
| CALC-009 | Locale | Injected locale controls decimal separators and numeric text parsing; no host-locale leakage. | **Unverified** (full culture matrix, currency/date text parsing intricacies). |
| CALC-010 | Volatile / RNG / clock | Deterministic injected clock/RNG; volatile cells marked in dependency/registry metadata. | **Unverified** (Excel recalculation scheduling triggers). |
| CALC-011 | Full function catalog | Pilot/implemented functions carry spec-derived synthetic fixtures; unimplemented functions produce `#NAME?` plus diagnostics rather than silent stubs. | **Incomplete until M6**; individual function parity **unverified** until catalog audit. |

| FMT-001 | Format-code engine | Shared parser/evaluator for sections, conditions, decimals/grouping/scaling, percentages, scientific, simple fractions, date/time/elapsed tokens, currency/locale brackets, literals/escapes, `General`, and `@`; `TEXT`/`DOLLAR`/`FIXED` use it. | **Unverified / ambiguous**; `*` fill and `_` spacing are approximated, month/weekday names are invariant English, `DBNum` ignored (`docs/functions/PARITY-NOTES.md`). |
| FMT-002 | Display precision / fractions | 15-significant-digit display cleanup plus deterministic decimal formatting; fraction denominators search placeholder width. | **Unverified** (Excel internal cleanup/ties and fraction padding corners). |
| TEXT-001 | `CHAR`/`CODE` | Windows-1252 table for bytes `0x80..=0x9F`; invalid codes -> `#VALUE!`, unrepresentable `CODE` -> 63. | **Unverified** for non-en-US ANSI/multi-byte Excel editions. |
| TEXT-002 | `TEXTSPLIT`/`TEXTBEFORE`/`TEXTAFTER` | Text/array delimiters, match modes/instances, `match_end`, `if_not_found`, `ignore_empty`, `pad_with`. | **Unverified/ambiguous**; case-insensitive matching is ASCII-only and full Unicode/culture folding/overlapping-delimiter corners are gaps. |
| TEXT-003 | `VALUETOTEXT`/`ARRAYTOTEXT` | Concise/strict modes; strict quotes/escapes text; arrays render `{row;row}`. | **Unverified** for exact strict-mode escaping/empty-cell rendering. |
| TEXT-004 | `NUMBERVALUE` | Explicit decimal/group separators, injected-locale fallback, `%`, empty text -> 0. | **Unverified** for full culture whitespace/currency/per-mille corners. |
| MATH-001 | Rounding families | `CEILING`/`FLOOR` compatibility signs, MATH mode, PRECISE/ISO, `MROUND`; integer snapping tolerance `1e-10`. | **Unverified** at binary boundaries/large magnitudes. |
| MATH-002 | `SUBTOTAL`/`AGGREGATE` | Function numbers and options implemented with documented error-ignore/`k` behavior. | **Documented limitation:** hidden-row visibility and nested suppression unavailable in evaluator context. |
| MATH-003 | Base/Roman/combinatorics | `BASE`/`DECIMAL` radix 2–36, `ROMAN` forms 0–4, `ARABIC`, f64 combinatorics with finite checks. | **Unverified** for exact Roman tables/huge-input boundaries. |
| DATE-001 | `DATEDIF`/`DAYS360`/`YEARFRAC` | `Y/M/D/MD/YM/YD`, US/European 360-day methods, bases 0–4 with actual/actual denominator. | **Unverified/ambiguous**; `MD`/`YD` and basis corners are approximations; serial 60/pre-1900 edges risky. |
| DATE-002 | `NETWORKDAYS*`/`WORKDAY*` | Weekend codes 1–7/11–17 and Monday-first masks, holiday arrays/ranges/text dates, inclusive/forward/backward stepping. | **Unverified** for mask edge cases, holiday text cultures, and `WORKDAY(start,0)` on non-workdays. |
| DATE-003 | `DATEVALUE`/`TIMEVALUE` | ISO/month-first/day-month-name forms, 1930 two-digit-year rule, `h:mm[:ss]` with AM/PM. | **Unverified** for locale-specific date orders/full Excel grammar. |

## VBA language and runtime library

| ID | Area | Chosen behavior / documentation | Risk / status |
|---|---|---|---|
| VBA-001 | Project/container parsing | CFB/MS-OVBA parsing rejects malformed/protected-before-password projects with typed errors; wild CFB directory-order violations may be rejected by the `cfb` reader. | **Unverified** against Excel-exported edge containers; protected execution deferred until password verifier/execution slice (M10-49). |
| VBA-002 | Integers, conversions, rounding | Checked 16/32/64-bit integer overflow, banker’s rounding in `Round`/conversions, `Currency`/`Decimal` types, and `Variant` conversions follow documented VBA rules in `teburu-vba` tests. | **Unverified / ambiguous**; `Decimal` arithmetic currently promotes through `f64`, and mixed-type promotion/string-number comparison/date display text have documented corners. |
| VBA-003 | `Option Compare`, strings & dates | `Option Compare Text/Binary`, string functions, OLE-style date serial conversions (epoch 1899-12-30, civil years 100–9999), and `Date`/`Time`/`Now`/`Timer` via injected clock follow documentation. `*B` variants operate deterministically on UTF-8 bytes rather than ANSI code pages; `StrConv` Unicode flags 64/128 are no-ops and unsupported modes error. | **Unverified** (system ANSI code pages, locale month names, two-digit year rules, date bounds, `DateDiff`/`DatePart`/`WeekdayName` approximations). |
| VBA-004 | Financial functions | Deterministic implementations of `DDB`/`FV`/`IPmt`/`IRR`/`MIRR`/`NPer`/`NPV`/`Pmt`/`PPmt`/`PV`/`Rate`/`SLN`/`SYD` with convergence diagnostics; `DDB` requires integer periods. | **Unverified** (iteration tolerances and failure cases vs VBA). |
| VBA-005 | Error handling, procedures & classes | `Err`, `On Error Resume Next/GoTo/0`, `Resume` variants, `CVErr`, `ByRef` copy-in/out, `Optional`/`IsMissing`/`ParamArray`, recursion, Static locals/module state, `Property Get/Let/Set`, `Class_Initialize`/`Class_Terminate`, fields/methods/default properties and `Me` follow documentation. | **Unverified** (default member resolution, `Dim As New` auto-instantiation not implemented, `Class_Terminate` best-effort reference scan, RefCount/UDT scan corners). |
| VBA-006 | Format functions | `Format`/`Format*` cover documented common named/numeric/date patterns; unsupported patterns return typed `vba.runtime.unsupported_format` errors. Locale is deterministic invariant/en-US English. | **Unverified / incomplete** until M10-38 full inventory audit. |
| VBA-010 | Events & `WithEvents`/`Implements` | Workbook/sheet/application events, explicit-only `Workbook_Open`, `EnableEvents`, recursion/depth limits, `WithEvents`/`RaiseEvent` custom events, prefixed-method `Implements`, form/control events, and automatic sheet-change/calculate dispatch work over the host bridge. `WithEvents` covers module-level variables only; `Implements` uses prefixed-method fallback without full interface identity; chart events are fail-closed unsupported. | **Unverified** against real Excel VBA event ordering/lifetime corners. |
| VBA-011 | Host capabilities & suspension | `VbaSession` exposes deterministic journal/replay resume for prompts/messages/forms/VFS/HTTP(S)/environment/clipboard/host objects, snapshot/restore, decline/cancel/timeout, policy/SSRF/allowlist limits, and typed effects. Resume replays from a pre-run baseline rather than native serialized VM frames; hosts must be deterministic for first-time interaction resolution. Native/browser adapters and wire DTOs remain follow-ups. | **Unverified / implementation limitation** (journal replay semantics, deterministic-host requirement). |
| VBA-012 | Forms, VFS, network, factories, protected projects | Synthetic textual designer streams (`<Form>/f`) parse to form specs/control events; binary VB6 designer streams are unsupported. In-memory confined VFS mounts/quotas/case rules/file statements/FSO/ADODB.Stream, mock HTTP policy/SSRF/limits/suspension, bounded env/clipboard/pickers, opt-in allowlisted factories, and MS-OVBA DPB password verification are tested deterministically. | **Unverified** against real binary UserForms/Excel FSO/XMLHTTP behavior and real protected projects; no cracking/brute force. |
| VBA-013 | V2/V3 object model bridge | Opt-in `WorkbookHost` object model (`Application`, `Workbooks`/`Worksheets`/`Sheets`, `Range`/`Cells`/`Areas`, `Names`, `ListObjects`, `Application.Run`, `WorksheetFunction`, `Evaluate`) works over `MemoryWorkbook`, core `Workbook`, and `WorkbookDocument` hosts, with fail-closed unsupported diagnostics. R1C1 formulas/Address, formatting/validation/CF/comments/shapes/charts metadata, structural edits, save/close, and calc/runtime orchestration integration are deferred; `GetObject` always denied. | **Deferred / unverified** for V3 persistence and full Excel object-model parity (`docs/vba/object-model-matrix.md`). |
| VBA-007 | Sandbox and OS calls | `Declare`, `Shell`, arbitrary `CreateObject`/`GetObject`, registry and UI automation are statically/runtime denied with typed diagnostics; no ambient I/O. | **Unverified** against adversarial VBA samples; sandbox review continues through M10/M12. |
| VBA-008 | Events, forms, object model, capabilities | Workbook/worksheet objects, events, UserForms, resumable input/capability requests, VFS, HTTP(S), clipboard, environment, and host object factories. | **Deferred / in progress** per M10 slices; capabilities are host-mediated fakes only until native/browser adapters land. |
| VBA-009 | Real Excel VBA acceptance | Deferred acceptance pack for macro execution, object-model mutations, events, and forms. | **Deferred acceptance / unexecuted**. |

## Lossless OOXML and export/import

| ID | Area | Chosen behavior / documentation | Risk / status |
|---|---|---|---|
| OOXML-001 | Desktop Excel open-without-repair | Own structural validators, token/span preservation checks, F0 byte-identity, and re-import equivalence are used. | **Deferred acceptance / unexecuted**; no Excel available. |
| OOXML-002 | Complex formula forms & metadata | Shared formulas, array/data-table/dynamic-array formula conversion, spill-child management, and `metadata.xml` rewrite are fail-closed until dedicated implementations land. | **Unverified / fail-closed**. |
| OOXML-003 | Shared strings policy | Import reads shared strings; existing `sharedStrings.xml` is never rewritten; new/edited strings are inline strings. | **Unverified** (Excel compatibility of inline strings under all feature combinations is structurally checked only). |
| OOXML-004 | Wild corpus | Curated wild files (including `fixtures/wild/demo-set-1/`) are used for robustness, fail-closed behavior, and lossless round-trips only; macros are never auto-executed. | **Never a semantic oracle** per ADR-0010. |
| BUNDLE-001 | Bundle export/import | Canonical JSON/NDJSON/ZIP round-trips preserve package/workbook/graph state per `docs/schema/bundle-v1.md`; known core-API limitation: package-level dirty/removed-part history and exact private baseline revision in multi-edit/reverted-history documents cannot be reconstructed through public core APIs. | **Unverified** for future schema migrations; no DB/storage adapters by design. |

## How to retire an entry

1. Add a spec/document-derived fixture or deferred Excel/VBA harness result.
2. Record evidence (test path, harness output, commit) in this register.
3. Replace **Unverified** with the observed result and date; keep ambiguous entries open until cross-checked.
