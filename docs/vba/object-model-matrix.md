# VBA core object-model matrix (V2/V3 slice)

> **Status:** Implementation inventory for `crates/teburu-vba/src/object_model.rs` (2026-12-15).
> **Companion:** [runtime-capabilities.md](./runtime-capabilities.md).
> **Legend:** **S** supported; **F** fail-closed typed unsupported member; **H** host/capability-request; **N** not implemented in this slice (unsupported member diagnostic). Structural edits depend on F3.

The bridge is `WorkbookHost` (`clone_box`, workbook/sheet metadata, active sheet, cell/range reads, value/formula writes, clear, names, tables, evaluate, worksheet-function, recalculate, events flag, calculation mode, used bounds, checkpoint/rollback hint). Built-in implementations: `MemoryWorkbook` (deterministic test/in-memory), `CoreWorkbookHost` (`teburu_core::Workbook`), `DocumentWorkbookHost` (`teburu_core::WorkbookDocument`, edits through `apply_edit` guardrails/revisions). A facade/runtime adapter implementing `WorkbookHost` is a follow-up.

## Application / global objects

| Object / member | Status | Notes |
|---|---|---|
| `Application` | S | Global host handle (opt-in object model). |
| `Application.EnableEvents` (get/set) | S | Mirrors host events flag; suppresses event dispatch when False. |
| `Application.Calculation` (get/set) | S | `-4105` automatic, `-4135` manual, `2` automatic_except_tables; host bridge `set_calculation_mode`. |
| `Application.ScreenUpdating`, `DisplayAlerts`, `Interactive`, `StatusBar` | S | Stored deterministic state; no rendering/UI. |
| `Application.Version`, `Build`, `Name`, `Path`, `OperatingSystem`, `OSVersion`, `Caption` | S | Deterministic values (`16.0`, `Microsoft Excel`, `Teburu Sandbox`, ...). |
| `Application.ActiveWorkbook`, `ThisWorkbook` | S | Workbook object (single-workbook bridge). |
| `Application.ActiveSheet`, `Sheets`, `Worksheets`, `Workbooks`, `Names` | S | Collections/indexers/iteration. |
| `Application.WorksheetFunction` | S | Method dispatch to `WorkbookHost::worksheet_function`; deterministic MemoryWorkbook functions `SUM`, `AVERAGE`, `MIN`, `MAX`, `COUNT`, `ABS`, `LEN`, `UPPER`, `LOWER`; unknown -> `vba.object.worksheet_function_unavailable`. |
| `Application.Run(macro[, args...])` | S | `"Proc"`, `"Module.Proc"`, `"'Module'.Proc"`; positional/named/omitted args; recursion bounded by `max_call_depth`. |
| `Application.Evaluate(expr)` | S | Delegates to `WorkbookHost::evaluate`; MemoryWorkbook supports deterministic literals, cell refs, arithmetic `+ - * /`, parentheses, and test hooks. |
| `Application.Calculate`, `CalculateFull` | S | Calls host recalculate and triggers automatic `SheetCalculate` (non-reentrant). |
| `Application.GetOpenFilename`, `GetSaveAsFilename` | H | File picker capability request (suspendable), returns path(s)/`False`. |
| `Application.Intersect`, `Union` | S | Range host objects (same sheet). |
| `Application.Quit`, `UserControl`, `Visible`, `WindowState`, other window/UI members | F/N | Typed unsupported/no window model. |
| `ActiveWorkbook`, `ThisWorkbook`, `ActiveSheet`, `Sheets`, `Worksheets`, `Workbooks`, `Names`, `Range`, `Cells`, `WorksheetFunction` globals | S | Global name resolution when object model enabled; module code-name references (`Sheet1`) resolve to Worksheet objects. |
| `Debug`, `Selection`, `Screen`, `CommandBars`, `Excel`, `VBA`, `Interaction`, `ActiveWindow`, `Rows`/`Columns` at global level | F/N | Legacy placeholder `vba.runtime.unsupported_host_object`/`unsupported_object_member` (or disabled when object model off). |

## Workbook / Worksheet / sheets

| Member | Status | Notes |
|---|---|---|
| `Workbook.Name`, `FullName`, `Path`, `ReadOnly`, `Saved`, `Revision`, `Protected`, `HasVBProject` | S | Deterministic host metadata. |
| `Workbook.Sheets`, `Worksheets`, `ActiveSheet`, `Names` | S | Collections. |
| `Workbook.Save`, `SaveAs`, `Close`, `Activate` | F | Persistence/close host-controlled; macros cannot save/close. |
| `Workbook.Worksheets.Add`, sheet/row/column structural edits | F | Fail closed until F3. |
| `Worksheet.Name`, `CodeName`, `Index`, `Visible` (get) | S | Visibility maps `visible` -> -1, `hidden` -> 0, `very_hidden` -> 2. |
| `Worksheet.Name`/`Visible` set, rename/move/copy/delete | F | Structural edits unsupported until F3. |
| `Worksheet.Range(cell1[, cell2])`, `Cells(row, col)`, `UsedRange`, `ListObjects([name])`, `Names` | S | A1 refs incl. `$`, sheet-qualified, quoted sheet names, multiple areas, whole rows/columns, `Cell1, Cell2` corners. |
| `Worksheet.Calculate`, `Activate`, `Select` | S | Recalculate + automatic calculate event; active-sheet update. |
| `Worksheet` formatting/validation/shapes/charts/comments | F/N | Unsupported-member diagnostics. |
| Collection `.Count`, `.Item(i|name)`, default call/indexing, `For Each` | S | Workbooks (1), Worksheets/Sheets (tab order, name or 1-based index), Names (name/index), ListObjects (per-sheet, name/index), ListColumns (name/index), ListRows (1-based index), Areas (index). |
| Collection `.Add` (Names), `.Delete` (Names) | S | Names.Add(Name, RefersTo); Names.Delete; host name mutation may be unsupported on Document bridge (fail closed). |
| `For Each` over non-collection host objects | F | Typed unsupported. |

## Range / Cells / Areas

| Member | Status | Notes |
|---|---|---|
| `Range.Value`, `Value2` (get/set) | S | Single cell scalar; multi-cell 1-based 2-D Variant array; scalar broadcast; array shape validation (VBA error 13); 1-D array to row/column; `Empty`, `Error` (`CVErr` mapping), numeric/boolean/string/date-as-serial. |
| `Range.Formula`, `Formula2` (get/set) | S | Get: formula text or display text; set: strings starting `=` set formulas, other strings/values set values; array shapes validated. |
| `Range.FormulaR1C1` (get/set) | F | `vba.object.r1c1_unsupported` (ADR-0016 A1 scope). |
| `Range.Address(RowAbsolute, ColumnAbsolute, ReferenceStyle, External, RelativeTo)` | S | Defaults `$A$1`; named args via `bind_args`; `xlR1C1` -> `vba.object.r1c1_unsupported`; external includes `Sheet!`. |
| `Range.Row`, `Column`, `Count`, `CountLarge` | S | Top-left row/column; Count honours `.Rows`/`.Columns` axis views (row/column count); multi-cell count as i32. |
| `Range.Offset(row, col)`, `Resize(rows, cols)` | S | Bounds validated; positive sizes. |
| `Range.End(direction)` | S | `xlUp` -4162, `xlDown` -4121, `xlToLeft` -4159, `xlToRight` -4161 (used-bounds optimized; contiguous block/boundary behavior documented in code). |
| `Range.Cells([row, col])`, `Item(index[, col])`, default indexing | S | 1-based within range; default 1-based flat index or row/col; default call on single-cell range returns `Value`. |
| `Range.Rows`, `Range.Columns` | S | Axis views: `.Count`, index call `Rows(i)`/`Columns(j)`, `.Address`, `.Cells`; `Range.Rows(1).Address` slices original row. |
| `Range.Areas`, `Areas.Count`, `Areas(i)` | S | From multi-area references. |
| `Range.CurrentRegion` | S | Contiguous filled block expansion from top-left, bounded by host used bounds. |
| `Range.ClearContents`, `Range.Clear` | S | Clears values/formulas; formats not modeled (`Clear` passes clear-formats hint). |
| `Range.Worksheet`, `Range.Parent` | S | Worksheet object. |
| `Range.Interior`, `Font`, `Borders`, `NumberFormat`, `Validation`, `FormatConditions`, `Comment` | F | `vba.object.formatting_unsupported` (metadata not persisted by this bridge). |
| `Range.Sort`, `AutoFilter`, `AdvancedFilter`, `Find`, `Replace`, `SpecialCells`, `Copy`, `Cut`, `Select`/`Activate` | F/N | Sort/filter/find/SpecialCells typed unsupported; `Select`/`Activate` no-op returns True; Copy/Cut unsupported (no interactive clipboard of ranges). |
| Range default call with string on multi-cell range | S | Parses sub-range reference on the same sheet. |

## Names / ListObjects / ListColumns / ListRows

| Member | Status | Notes |
|---|---|---|
| `Names.Count`, `Names(name|index)`, `For Each`, `Names.Add`, `Names.Delete` | S | Memory/Core host: add/delete supported; Document host: add/delete fail closed. |
| `Name.Name`, `Name.RefersTo`, `Name.Value`, `Name.Visible`, `Name.WorksheetIndex` (get) | S | `RefersTo` returned with leading `=`. |
| `Name.RefersTo` (set) | S/F | Rewrites via delete+define on host; fails closed where host mutation unsupported. |
| `Name.Delete` | S/F | Host-dependent (Memory/Core supported; Document unsupported). |
| `Worksheet.ListObjects([name])`, `ListObject` indexed/For Each | S | From `WorkbookHost::tables`. |
| `ListObject.Name`, `Range`, `HeaderRowRange`, `DataBodyRange`, `TotalsRowRange` (Nothing if none), `ShowHeader`, `ShowTotals` | S | Ranges computed from table metadata (header/totals flags). |
| `ListObject.ListColumns([name|index])`, `ListColumns.Count/Item/For Each` | S | Named lookup supported. |
| `ListColumn.Name`, `Index`, `Range`, `DataBodyRange` | S | Column address arithmetic. |
| `ListObject.ListRows([index])`, `ListRows.Count/Item/For Each`; `ListRow.Index`, `Range` | S | Data-body rows. |
| Table/sheet mutation (resize, add/remove rows/columns, rename) | F | Structural/table mutation unsupported until host mutation API/F3. |
| `TotalsCalculation`, structured-reference formula evaluation | F/N | Formula text preserved; calculation/structured-ref parser integration delegated to runtime/formula follow-up. |

## Typed host objects / factories

| ProgID / object | Status | Notes |
|---|---|---|
| `Scripting.Dictionary` | S (opt-in factory) | `Add`, `Exists`, `Item`/indexed get/set, `Keys`, `Items` (property or call), `Remove`, `RemoveAll`, `Count`, `CompareMode` (0/1), `HashKey`; max entries 10,000; duplicate key 457; missing key 5. |
| `Scripting.FileSystemObject` (+ `TextStream`) | S (opt-in factory) | VFS-backed methods listed in runtime-capabilities doc; unsupported members -> `vba.object.fso_member_unsupported`. |
| `ADODB.Stream` | S (opt-in factory) | Blob-backed; `SaveToFile`/`LoadFromFile` via VFS; 1 MiB payload cap; `Charset` utf-8/ascii/utf-16. |
| `MSXML2.XMLHTTP`, `MSXML2.XMLHTTP.6.0`, `MSXML2.ServerXMLHTTP`, `MSXML2.ServerXMLHTTP.6.0`, `WinHttp.WinHttpRequest`, `WinHttp.WinHttpRequest.5.1` | H (opt-in factory + network capability) | HTTP policy + mock/native transport; `Send` suspendable; `responseXML` unsupported. |
| `Teburu.Clipboard` / `Clipboard` / `New:{1C3B4210-F441-11CE-B9EA-00AA006B1A69}` | H (opt-in factory + clipboard capability) | Text/blob clipboard with bounds. |
| Host-registered external objects (`CapabilityKind::HostObject`) | H | `SandboxHost::with_external_object` or custom host; typed `HostObject::External` handle/properties; method calls unsupported (`vba.object.unsupported_member`). |
| Arbitrary ProgID / `WScript.Shell` / ActiveX / COM | Denied | `vba.sandbox.createobject_blocked`; factories disabled by default. |
| `GetObject` | Denied | `vba.sandbox.getobject_blocked` (no shared running-object model). |

## Persistence / document boundaries

- `vbaProject.bin` is never modified by this crate; structured file/name/table edits flow only through `WorkbookHost` implementations.
- `DocumentWorkbookHost` uses `WorkbookDocument::apply_edit` with fidelity/edit-blocker/revision handling; unsupported structural edits fail closed.
- `checkpoint()` returns revision; `rollback(checkpoint)` default returns `vba.object.unsupported_operation` (host/calc integration follow-up).
- Formatting/validation/conditional formatting/comments/shapes/charts/windows/panes are not persisted by this bridge and return typed unsupported diagnostics rather than silent no-ops.
