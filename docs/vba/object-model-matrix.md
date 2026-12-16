# VBA Excel object-model matrix (V2/V3 slice)

> **Status:** Implementation inventory for `crates/teburu-vba/src/object_model.rs` (2026-12-15).
> **Companion dashboards/inventory:** [object-model-dashboard.md](../../crates/teburu-vba/data/object-model-dashboard.md) · [object-model-inventory.json](../../crates/teburu-vba/data/object-model-inventory.json) · [runtime-capabilities.md](runtime-capabilities.md) · [runtime-library-coverage.md](runtime-library-coverage.md).
> **Source:** Microsoft Learn Excel object-model overview (retrieved 2026-12-15; baseline updated 2024-03-26) plus this repository matrix. Completeness audit and inventory counts (410 entries, 0 `not_started`): [coverage-audit.md](coverage-audit.md). Machine inventory records source URL/date/baseline/retrieval notes/SHA-256 (`source_set_sha256`); per-member Excel page HTML hashes are not stored. Real Excel parity remains **unverified** ([UNVERIFIED-PARITY.md](../UNVERIFIED-PARITY.md) VBA-013; [excel-acceptance-vba.md](excel-acceptance-vba.md)).

## Legend and bridge architecture

- **S supported**; **H host capability/capability-request** (explicit typed request); **P partial/conformance-pending** (typed fail-closed for unmodelled parts); **B sandbox-blocked by ADR-0007/0014/0016** (typed denial/unsupported, no ambient OS/COM/UI).
- The interpreter talks to workbooks exclusively through `WorkbookHost` (`clone_box`, sheet metadata, active sheet, cell/range reads/writes, clear, names, tables, evaluate, worksheet-function, recalculate, events flag, calculation mode, used bounds, checkpoint/rollback, document snapshot/reload, overlays, runtime cached values). Built-in implementations: `MemoryWorkbook` (deterministic test/headless host with in-memory V3 metadata + `ObjectEffect` log), `CoreWorkbookHost` (`teburu_core::Workbook`), `DocumentWorkbookHost` (`teburu_core::WorkbookDocument` with lossless edit guardrails/revisions), and `RuntimeWorkbookHost` (lossless `WorkbookDocument` edits + `teburu-calc` evaluation/recalculation, used by the `teburu::Runtime` VBA bridge).
- `RuntimeWorkbookHost` supports cell/range reads, value/formula writes, `ClearContents`, automatic/manual calculation modes, `recalculate`, `Evaluate`, `WorksheetFunction` (using the deterministic built-in function registry; unknown functions fail closed with `vba.object.worksheet_function_unavailable`), names/tables/sheet metadata reads, transactional checkpoint/rollback, runtime input overlays and runtime-evaluated formula cache. `Clear` with format removal fails closed with `vba.object.unrepresentable` because the core document has no format model.
- V3 metadata mutations call new `WorkbookHost` hooks. `MemoryWorkbook` stores per-cell/range metadata and records deterministic `ObjectEffect { kind, target, detail }` entries (available via `WorkbookHost::effects()`). `CoreWorkbookHost`/`DocumentWorkbookHost`/`RuntimeWorkbookHost` do **not** persist metadata yet and fail closed with `HostError::Unrepresentable` -> typed diagnostic `vba.object.unrepresentable`; edits are never silently dropped. `RuntimeWorkbookHost` also fails closed for table/name mutations and sheet visibility/structural changes; existing names/tables are readable from the document.
- `vbaProject.bin` is never modified by the bridge; structural workbook edits (adding/removing/renaming/moving sheets/rows/columns) fail closed until F3.

## Application / global objects

| Object / member | Status | Notes |
|---|---|---|
| `Application` global handle | S | Opt-in object model (`enable_object_model`/`set_workbook_host`). |
| `Application.EnableEvents` (get/set) | S | Mirrors host flag; suppresses automatic event dispatch when False. |
| `Application.Calculation` (get/set) | S | `-4105` automatic, `-4135` manual, `2` automatic_except_tables; host `set_calculation_mode`. |
| `Application.ScreenUpdating`, `DisplayAlerts`, `Interactive`, `StatusBar` | S | Deterministic stored state; no rendering/UI. |
| `Application.Version`, `Build`, `Name`, `Path`, `OperatingSystem`, `OSVersion`, `Caption` | S | Deterministic values (`16.0`, `Microsoft Excel`, `Teburu Sandbox`, ...). |
| `Application.UserName`, `DefaultFilePath`, `StartupPath`, `StandardFont`, `StandardFontSize`, `DecimalSeparator`, `ThousandsSeparator`, `UseSystemSeparators` | S | Deterministic sandbox values; no ambient system locale/user. |
| `Application.ActiveWorkbook`, `ThisWorkbook`, `ActiveSheet`, `Sheets`, `Worksheets`, `Workbooks`, `Names` | S | Workbook/sheet/collection handles. |
| `Application.WorksheetFunction` | S | Dispatch to `WorkbookHost::worksheet_function`; deterministic MemoryWorkbook functions `SUM/AVERAGE/MIN/MAX/COUNT/ABS/LEN/UPPER/LOWER`; unknown -> `vba.object.worksheet_function_unavailable`. |
| `Application.Run(macro[, args...])` | S | `"Proc"`, `"Module.Proc"`, `"'Module'.Proc"`; positional/named/omitted args; recursion bounded by call depth. |
| `Application.Evaluate(expr)` | S | Delegates to `WorkbookHost::evaluate`; MemoryWorkbook deterministic literals/cell refs/arithmetic hooks. |
| `Application.Calculate`, `CalculateFull` | S | Host recalculate + automatic `SheetCalculate` (non-reentrant). |
| `Application.Intersect`, `Union` | S | Range host objects (same sheet). |
| `Application.ActiveWindow`, `Application.Windows` | S | Window/pane metadata handles (Memory host; Core/Document fail closed). |
| `Application.GetOpenFilename`, `GetSaveAsFilename` | H | File picker capability request; cancellable/suspendable; returns path(s)/`False`. |
| `Application.Quit` | B | Typed sandbox denial (`vba.sandbox.quit_blocked`). |
| `Application.Visible`, `Application.WindowState` | S | Session state only. The defaults are True and xlNormal. The host UI is unchanged. |
| `Application.OnTime`, `EnableCancelKey` | P | Host scheduling and keyboard events are unavailable. |
| `Application.CommandBars`, `FileDialog`, `SendKeys`, `AppActivate`, `OnKey` | B | UI automation blocked by sandbox (typed denial/unsupported). |
| `Application.Shell`, `ExecuteExcel4Macro`, `RegisterXLL`, `DDEInitiate`, `DDEExecute` | B | Process/COM/Excel4/native integration blocked by ADR-0007. |
| `Application.Workbooks(...)`/`Names(...)` with args | S | Collection item lookup. |

## Workbooks / Workbook / Worksheets / Worksheet / Sheets

| Member | Status | Notes |
|---|---|---|
| `References`: `Workbook.Name`, `FullName`, `Path`, `ReadOnly`, `Saved`, `Revision`, `HasVBProject` | S | Deterministic/host metadata. |
| `Workbook.Sheets`, `Worksheets`, `ActiveSheet`, `Names`, `Windows` | S | Collections/window collection. |
| `Workbook.BuiltinDocumentProperties` | S | Collection of `Title`, `Subject`, `Author`, `Keywords`, `Comments`, `Category`, `Manager`, `Company`, `LastAuthor`, `RevisionNumber`; get/set `Value` via Memory host effect log; invalid names rejected. Core/Document fail closed. |
| `Workbook.Protected`, `ProtectStructure`, `ProtectWindows`, `Protect`, `Unprotect` | S | Host protection metadata; password stored as SHA-256 hash token (never plaintext); wrong password VBA 1004; Memory effect log. |
| `Workbook.Activate` | S | No-op object context. |
| `Workbook.Save`, `SaveAs`, `Close` | P | Host-controlled persistence/close; macros cannot save/close (fail closed). |
| `Workbook.Open` | H | Would require file-picker/VFS capability; not started (typed fail closed until wired). |
| `Workbook.Add`, `Worksheets.Add`, `Sheets.Add`, sheet Copy/Move/Delete | P | Structural edits unsupported until F3 (fail closed). |
| `Workbook.ExportAsFixedFormat` | P | Host printing/emission capability not started. |
| `Sheets`, `Worksheets`, `Worksheet` handles/collections | S | Tab-order iteration/name/index/For Each. |
| `Worksheet.Name` (get), `CodeName`, `Index`, `Parent`, `Application` | S | Rename is F3 fail-closed structural edit. |
| `Worksheet.Visible` (get/set) | S | `-1` visible, `0` hidden, `2` very_hidden; Memory host effect log; Core/Document fail closed. Invalid values VBA 5. |
| `Worksheet.TabColor` (get/set) | S | Tab color metadata, `xlNone`/empty clears; Memory effect log; Core/Document fail closed. |
| `Worksheet.DisplayRightToLeft` (get/set) | S | Sheet view flag metadata; Memory effect log; Core/Document fail closed. |
| `Worksheet.Range(cell1[, cell2])`, `Cells(row,col)`, `Rows`, `Columns`, `UsedRange` | S | A1 refs with `$`, sheet-qualified/quoted names, multiple areas, whole rows/columns; Cell1/Cell2 corner combination. |
| `Worksheet.ListObjects([name])` | S | Table collection/item/For Each; `.Add` creates table metadata on Memory host. |
| `Worksheet.Names([name])` | S | Names collection filtered to workbook + worksheet-scoped names; scoped Add supported on Memory host. |
| `Worksheet.Shapes([name|index])`, `Worksheet.ChartObjects([name|index])` | S | Metadata collections (Memory host effect log; Core/Document fail closed); see shapes/charts below. |
| `AutoFilter.Filters` | S | Look up a field by number or heading. Count and enumeration include inactive fields. Read On, Operator, Criteria1 and Criteria2. |
| `Worksheet.AutoFilter`, `AutoFilterMode`, `ShowAllData` | S | AutoFilter metadata handle/mode; ShowAllData clears through host. |
| `Worksheet.Calculate`, `Activate`, `Select` | S | Recalculate + automatic calculate event (non-reentrant); active-sheet update. |
| `Worksheet.Protect`, `Unprotect`, `ProtectContents`, `ProtectDrawingObjects`, `ProtectScenarios`, `ProtectionMode` | S | Protection metadata + allow flags + password hash token; wrong password VBA 1004; Memory effect log. |
| `Worksheet.Paste`, `PrintOut`, `ExportAsFixedFormat` | P | Interactive clipboard/print/emission not modelled; `PrintOut` fails closed with typed `vba.object.print_unsupported`, export with `vba.object.export_unsupported` (headless host UI/emission work), paste with typed unsupported member. |

## Range / Cells / Areas

| Member | Status | Notes |
|---|---|---|
| `Range.Value`, `Value2` (get/set) | S | Single cell scalar; multi-cell 1-based 2-D Variant array; scalar broadcast; array shape validation (VBA 13); 1-D row/column; Empty/Error mapping; numeric/boolean/string/date serial. |
| `Range.Formula`, `Formula2` (get/set) | S | Get formula text/display; set `=`-prefixed formulas, plain strings/values as values; array shapes validated. |
| `Range.FormulaR1C1` (get/set) | P | Typed `vba.object.r1c1_unsupported` (ADR-0016 A1 scope). |
| `Range.Address(RowAbsolute, ColumnAbsolute, ReferenceStyle, External, RelativeTo)` | S | Defaults `$A$1`; named args via `bind_args`; `xlR1C1` formats absolute or relative coordinates from a single-cell origin (default A1); external includes sheet. |
| `Range.Row`, `Column`, `Count`, `CountLarge` | S | Top-left row/column; Count honours Rows/Columns axis views. |
| `Range.Offset(row,col)`, `Resize(rows,cols)`, `End(direction)` | S | Bounds validated; End directions xlUp/xlDown/xlToLeft/xlToRight. |
| `Range.Cells([r,c])`, `Item`, default indexing/call | S | 1-based flat or row/col; default call on single cell returns Value; string default call parses sub-range. |
| `Range.Rows`, `Range.Columns`, `Range.Areas`, `Areas.Count/Item` | S | Axis views with Count/index/slice/Address; multi-area collection. |
| `Range.CurrentRegion`, `Worksheet`, `Parent` | S | Contiguous filled block; parent worksheet handle. |
| `Range.ClearContents`, `Clear` | S | ClearContents clears content preserving formats; Clear also removes in-memory format metadata on `MemoryWorkbook` (`clear_formats` supported). `RuntimeWorkbookHost`/`DocumentWorkbookHost` fail closed (`vba.object.unrepresentable`) for `Clear` with format removal, while `ClearContents` works through document edits. |
| `Range.Interior` (`Color`, `ColorIndex`, `Pattern`, `PatternColorIndex`) | S | Get/set host metadata per cell with validation (color index -4142/-4105/1..56; pattern -4142/-4105/-4124..-4126/1..18); Memory effect log; Core/Document `vba.object.unrepresentable`. |
| `Range.Font` (`Name`, `Size`, `Bold`, `Italic`, `Underline`, `Strikethrough`, `Color`, `ColorIndex`, `Superscript`, `Subscript`) | S | Defaults (Calibri 11, False, -4142, etc.); validation (name 1..255, size (0,409], underline -4142/2/-4119/4/5, color index); Memory effect log. |
| `Range.Borders` (`Count`, `Item(edge)`, direct LineStyle/Weight/Color/ColorIndex) | S | 8 edges; xlEdgeLeft..Right/Inside/Diagonal; LineStyle -4142/1..13, Weight -4138/1..4, color/color index validation; direct properties apply to all edges. |
| `Range.NumberFormat` (get/set) | S | Default `General`; 1..255 chars without NUL; multi-cell apply; Memory effect log; Core/Document fail closed. |
| `Range.Validation` (`Type`, `Operator`, `Formula1`, `Formula2`, `IgnoreBlank`, `InCellDropdown`, `InputTitle`, `InputMessage`, `ErrorTitle`, `ErrorMessage`, `ShowInput`, `ShowError`, `ErrorStyle`, `Count`, `Delete`) | S | Types 0..7, operator 1..8, ErrorStyle 0..3; per-range rule storage + effect log; Core/Document fail closed. |
| `Range.FormatConditions` (`Count`, `Item`, `Add(Type,Operator,Formula1,Formula2)`, `Delete`) and `FormatCondition` (`Type`, `Operator`, `Formula1`, `Formula2`, `Enabled`, `StopIfTrue`, `Priority`, `NumberFormat`, `Interior.Color/ColorIndex/Pattern/PatternColorIndex`, `Font.Bold/Italic/Underline/Strikethrough/Color/ColorIndex/Name/Size`, `Delete`, `Modify`) | S | Supported types xlCellValue(1)/xlExpression(2); other CF types typed `vba.object.format_condition_type_unsupported`; priority >=1; effect log; Core/Document fail closed. |
| `Range.Comment` (Nothing when absent), `AddComment(Text[,Author])`, `ClearComments`; `Comment.Text`, `Author`, `Visible`, `Delete` | S | Note metadata per cell; single-cell/length limits; Memory effect log; Core/Document fail closed. |
| `Range.Sort(Key1, Order1, Key2, Order2, Key3, Order3, Header, MatchCase, ...)` | S | Deterministic stable multi-key sort on Memory host (Range/numeric/address keys, xlAscending/xlDescending, Header xlYes/xlNo/xlGuess, MatchCase); effect log; invalid keys/order/header VBA 5; Core/Document fail closed. |
| `Worksheet.Sort` | S | Use `SetRange` with a single area outside tables. Set `Header` to xlYes or xlNo (default) and `MatchCase` as required. Only `Apply` changes the memory workbook. Settings last until host replacement. Only top-to-bottom normal value sorts are supported. |
| `Sort.SortFields`, `SortField` | S | Use `Clear`, then `Add` or `Add2` with up to 64 single-column keys. Read fields with `Item`, `Count` or `For Each`. Use `Key`, `ModifyKey`, `Order`, `Priority` and `Delete`. Removed references fail with VBA 1004. Custom orders, subfields, colors and icons are unsupported. |
| `Range.AutoFilter(Field, Criteria1, Operator, Criteria2, VisibleDropDown)`; `Worksheet.AutoFilter`/`AutoFilterMode`/`ShowAllData`; `AutoFilter.Range`/`ShowAllData` | S | Stores range/field criteria/operator/criteria2/dropdown metadata (replacing same field); invalid field/operator VBA 5; effect log; Core/Document fail closed. |
| `Range.Select`, `Activate` | S | No-op returns True (no UI selection). |
| `Range.Copy`, `Cut` | P | Interactive clipboard of range shapes/formats not represented (fail closed). |
| `Range.AdvancedFilter` | P | Typed `vba.object.advanced_filter_unsupported`. |
| `Range.Find` | P | One rectangle up to 500,000 cells. Search starts after the top left or `After`, wraps once and returns a Range or Nothing. Defaults are xlFormulas, xlPart, xlByRows, xlNext and case insensitive. xlValues uses cached values. xlComments searches notes. The session saves LookIn, LookAt and SearchOrder. No byte or format search. |
| `Range.Replace` | P | One rectangle in memory. Literal and wildcard matches can change text, numbers and formulas. All edits must fit the cell and batch limits before the host writes any change. Byte, format and formula version options remain open. |
| `Range.Locked`, `Range.FormulaHidden` | S | Memory flags default to True and False respectively. Mixed ranges return Null. Clear resets both flags. ClearContents retains them. No edit enforcement or file persistence. |
| `Range.SpecialCells` | P | Constants, formulas, blanks, notes and last cell. Constants and formulas support value masks. Unsupported selectors return `vba.object.special_cells_unsupported`. |
| `Range.Merge [Across]`, `UnMerge`, `MergeArea`, `MergeCells` | S | Memory host only. Merge one rectangle or each row. Reject partial overlaps, covered cell writes and merges that would discard data. Use a single cell for MergeArea. Mixed MergeCells returns Null. |
| `Worksheet.Comments` | S | Enumerate notes in memory. Use Count, one-based Item and Comment.Parent. |
| `Comment.Shape` | S | Memory host only. The note and its shape share text and visibility. Use Shape controls for size, position, fill and line. Deleting either removes both. Threaded comments are outside this model. |

### Sort rows with two keys

This example keeps row 1 in place. It sorts by quantity in column B, highest first.
For equal quantities it sorts by name in column A. Column C moves with each row.

```vb
Sub SortOrders()
    Dim s As Object
    Set s = Sheet1.Sort
    s.SortFields.Clear
    s.SortFields.Add Key:=Sheet1.Range("B2:B4"), Order:=xlDescending
    s.SortFields.Add Key:=Sheet1.Range("A2:A4"), Order:=xlAscending
    s.SetRange Sheet1.Range("A1:C4")
    s.Header = xlYes
    s.MatchCase = False
    s.Apply
End Sub
```

Use `Clear` before a new sort to remove the previous keys. If you reuse a
field after `Clear` or `Delete`, the interpreter returns error 1004.
See the [executable examples](../../crates/teburu-vba/tests/vba_object_model_v3.rs).

## Names / ListObjects / ListColumns / ListRows

| Member | Status | Notes |
|---|---|---|
| `Names.Count`, `Names(name|index)`, `For Each`, `Names.Add(Name, RefersTo[, Visible[, Scope]])`, `Names.Delete` | S | Worksheet collections contain only local names. Workbook collections include all scopes. Use `Sheet2!Rate` for a local name. Edits preserve scope, visibility and index in memory. Scoped/hidden names supported on Memory host (`Visible` bool, `Scope` sheet name or Worksheet handle); Core/Document scoped/hidden fail closed; effect log. |
| `Name.Name`, `RefersTo`, `Value`, `Visible`, `WorksheetIndex` (get) | S | `RefersTo` includes leading `=`; `WorksheetIndex` resolves scope sheet index (default 1). |
| `Name.RefersTo` (set), `Name.Visible` (set), `Name.Delete` | S/P | Memory host supports rewrite/visibility/delete; Core/Document fail closed where host mutation unavailable. |
| `Worksheet.ListObjects([name])`, `ListObject` indexed/For Each | S | From `WorkbookHost::tables`. |
| `ListObjects.Add(SourceType, Source, LinkSource, Headers, Destination)` | S | Creates table metadata from Range/address source; Destination single-cell anchor or matching range; auto `TableN` name; headers xlYes/xlNo/xlGuess; Memory host effect log. |
| `ListObject.Name` (get/set), `Range`, `HeaderRowRange`, `DataBodyRange`, `TotalsRowRange` (Nothing if none), `ShowHeader`, `ShowTotals` (get/set), `Delete`, `Resize(Range)` | S | Metadata updates via host (`rename_table`/`update_table`/`delete_table`); column count fixed on resize; same-sheet validation; totals range requires >=2 rows; effect log. |
| `ListColumn.TotalsCalculation` | S | Read the imported setting or set a column on the memory host. All ten codes are available. This metadata change does not insert or calculate a totals formula. |
| `ListObject.ListColumns([name|index])`, `ListColumns.Count/Item/For Each`; `ListColumn.Name`, `Index`, `Range`, `DataBodyRange` | S | Named/index lookup; address arithmetic. |
| `ListObject.ListRows([index])`, `ListRows.Count/Item/For Each`; `ListRow.Index`, `Range` | S | Data-body rows excluding header/totals. |
| Table/column/row structural mutations (add/delete columns/rows, totals calculation/formulas, structured-ref calc) | P | Column/row add/remove and formula evaluation delegated to host/formula follow-up; fail closed. |

## Windows / Panes

| Member | Status | Notes |
|---|---|---|
| `Application.ActiveWindow`, `Application.Windows`, `Workbook.Windows`, `Windows.Count/Item/For Each` | S | Memory host window metadata; invalid index VBA 9; Core/Document fail closed. |
| `Window.Caption`, `Visible`, `WindowState` (`-4143` normal, `-4140` minimized, `-4137` maximized), `FreezePanes`, `Split`, `SplitRow`, `SplitColumn`, `Zoom` (10..400), `ScrollRow`, `ScrollColumn`, `ActiveSheet`, `ActiveCell`, `Activate` | S | Get/set metadata with validation and effect log; Activate no-op True. `ActiveCell` accepts A1 address. |
| `Window.Panes`, `Panes.Count/Item`, `Pane.ScrollRow`, `ScrollColumn`, `Visible` | S | Deterministic pane count: 1 (no split), 2 (single-axis split), 4 (freeze or both-axis split); first pane reflects window scroll, other panes deterministic. |
| Window arrangement/UI activation | P | Not modelled headlessly. |

## Shapes / Charts / Drawings

| Member | Status | Notes |
|---|---|---|
| `Worksheet.Shapes`, `Shapes.Count`, `Shapes(name|index)`, `Shapes.AddShape(Type, Left, Top, Width, Height)` | S | Auto `ShapeN` names; geometry finite/non-negative; type positive; Memory host effect log; Core/Document fail closed. |
| `Shape.Name`, `Type`, `Left`, `Top`, `Width`, `Height`, `Visible`, `ZOrderPosition`, `AlternativeText`, `Title`, `TextFrame.Text`, `TextFrame.Characters.Text`, `Delete` | S | Metadata get/set/delete with validation; `TextFrame.Characters` yields same text handle; effect log. |
| `Shapes.Range(Index)` | S | In memory, use a name, one-based index or one-dimensional array. Count, Item and For Each follow the selector order. |
| `Shape.Line` | S | In memory, set Style, DashStyle, InsetPen, Pattern, Weight, colors, visibility and transparency. Set BeginArrowheadStyle, Length and Width independently of the end arrowhead. |
| `Shape.Fill` | P | Use `s.Fill.Patterned msoPatternDiagonalCross` or `s.Fill.Solid`. Both retain ForeColor.RGB and BackColor.RGB. Type returns 2 for patterned or 1 for solid. Gradients, pictures and textures remain open. |
| `Shape.Nodes`, `Hyperlink`, `Group`, `Worksheet.Drawings` | P | These objects and operations return typed errors. |
| `Worksheet.ChartObjects`, `ChartObjects.Count/Item/Add(Left,Top,Width,Height)`, `ChartObject.Name`, `Left/Top/Width/Height/Visible`, `Chart`, `Delete` | S | Auto `Chart N` names; geometry validation; effect log; Core/Document fail closed. |
| `Chart.ChartType`, `HasTitle`, `ChartTitle.Text` (`ChartTitle` metadata handle), `Title` convenience, `Left/Top/Width/Height/Visible`, `SeriesCollection` count, `ChartTitle` text sets HasTitle | S | Metadata get/set; series count metadata only (no chart calculation engine). |
| `ChartObject.Activate`, `ActiveChart` | S | The session tracks a visible chart. Selection of a cell or deletion of the chart clears the handle. |
| `Chart.SetSourceData`, `PlotBy` | P | One rectangle in memory. Series count includes headers. No header detection or chart calculation. |
| `Chart.Export`, `Refresh`, `Paste` | P | No rendering, export or clipboard integration. |

## UserForms / controls / events

| Member | Status | Notes |
|---|---|---|
| `UserForm` definition | H | Synthetic textual designer stream -> structured `FormSpec`; host renders, library never renders. |
| `Load`/`Unload`, `UserForm.Show`, `Hide`, `UserForm_Initialize`, `_Click`, `_Terminate` | S/H | Form runtime state + capability FormShow; suspend/resume; validated submissions; Initialize/Terminate/change events. |
| Form controls (`TextBox`, `ComboBox`, `ListBox`, `CheckBox`, `OptionButton`, `ToggleButton`, `SpinButton`, `ScrollBar`, `DTPicker`, `RefEdit`, buttons/labels/frames) | H | Structured fields types/defaults/validation/options/control events; host renders; labels/buttons/frames remain controls not input fields. |
| `<Control>_Change` events | S | After validated form submission for changed fields. |
| Binary VB6 developer streams | P | Rejected with `vba.forms.binary_designer_unsupported`; synthetic textual designer supported. |
| ActiveX controls / `Controls.Add` arbitrary ActiveX / MSForms COM | B | Arbitrary ActiveX/COM blocked by sandbox (`sandbox_blocked_by_adr`); only parsed synthetic designer controls supported. |
| `MSForms.DataObject` clipboard | H | Clipboard only via bounded `Teburu.Clipboard` host object capability. |
| Workbook/sheet/application/form/custom/`WithEvents` events | S | Explicit triggers only; ordering, EnableEvents, non-reentrant automatic events, depth/handler limits; see [events-trust.md](events-trust.md). |
| Chart events, ActiveX events, full `Implements` interface identity | P | Fail closed/conformance pending. |

## Typed host objects / factories

| ProgID / object | Status | Notes |
|---|---|---|
| `Scripting.Dictionary` | S (opt-in factory) | `Add`, `Exists`, `Item`/indexed get/set, `Keys`, `Items`, `Remove`, `RemoveAll`, `Count`, `CompareMode` (0/1), `HashKey`; max 10,000 entries; duplicate key 457, missing key 5. |
| `Scripting.FileSystemObject` + `TextStream` | H (opt-in factory + VFS) | VFS-backed methods listed in [runtime-capabilities.md](runtime-capabilities.md); unsupported FSO members -> `vba.object.fso_member_unsupported`. |
| `ADODB.Stream` | H (opt-in factory + VFS) | Blob-backed; `SaveToFile`/`LoadFromFile` via VFS; 1 MiB cap; charset utf-8/ascii/utf-16. |
| `MSXML2.XMLHTTP`/`XMLHTTP.6.0`/`ServerXMLHTTP`/`ServerXMLHTTP.6.0`, `WinHttp.WinHttpRequest`/`5.1` | H (opt-in factory + network) | HTTP policy + mock/native transport; `Send` suspendable; `responseXML` unsupported. |
| `Teburu.Clipboard`/`Clipboard`/`New:{1C3B4210-...}` | H (opt-in factory + clipboard) | Bounded text/blob clipboard methods. |
| Host-registered external objects | H | `CapabilityKind::HostObject` typed handle/string properties; method calls unsupported (`vba.object.unsupported_member`). |
| Arbitrary ProgID / `WScript.Shell` / ActiveX / COM / `GetObject` | B | `vba.sandbox.createobject_blocked`/`getobject_blocked`; factories disabled by default; remote DCOM denied. |

## V3 representability / round-trip matrix

| V3 family | MemoryWorkbook behavior | Core/Document host | Emission/OOXML round-trip | Fail-closed behavior |
|---|---|---|---|---|
| Formatting (`Interior`/`Font`/`Borders`/`NumberFormat`) | Per-cell metadata stored; deterministic effect log | `vba.object.unrepresentable` | Metadata only; OOXML styles emission not wired | Typed `vba.object.unrepresentable`; invalid values VBA 5/13 |
| Validation rules | Per-range rule metadata + effect log | `vba.object.unrepresentable` | Metadata only; OOXML dataValidations not emitted | Typed `vba.object.unrepresentable`; invalid type/operator/style VBA 5 |
| Conditional formatting | Cell-value/expression rules + nested Interior/Font/NumberFormat metadata + effect log | `vba.object.unrepresentable` | Metadata only; OOXML conditionalFormatting not emitted | Unsupported CF types `vba.object.format_condition_type_unsupported` |
| Comments/Notes | Text/author/visible metadata per cell + effect log | `vba.object.unrepresentable` | Metadata only; OOXML comments/VML not emitted | Single-cell/length validation VBA 5; no comment -> Nothing |
| Protection | Sheet/workbook flags + password SHA-256 token + effect log | `vba.object.unrepresentable` | Metadata only; OOXML protection not emitted | Wrong password VBA 1004; never stores plaintext |
| Document properties | Built-in property map + effect log | `vba.object.unrepresentable` | Metadata only; OOXML docProps not emitted | Invalid names rejected; unknown property VBA 9 |
| Sort/AutoFilter | Sort mutates cell values/formulas deterministically; AutoFilter stores criteria metadata; effect log | `vba.object.unrepresentable` | Sort round-trips via cell values; AutoFilter state not emitted | Invalid keys/fields VBA 5; AdvancedFilter fail-closed |
| Tables/Names/sheets/views/windows/panes | Table add/rename/resize/delete + scoped/hidden names + sheet visibility/tab color/RTL + window/pane metadata + effect log | `vba.object.unrepresentable` (cell edits still flow via document API) | Metadata only; OOXML table/definedName/window emission not wired; structural sheet edits fail closed until F3 | Typed `vba.object.unrepresentable`/unsupported structural diagnostics |
| Shapes/Charts/Drawings metadata | Shape/chart geometry/visibility/type/text/title metadata add/update/delete + effect log | `vba.object.unrepresentable` | Metadata only; OOXML drawing/chart XML not emitted | Typed unsupported for unrepresented shape/chart operations |
| UserForms/controls | Synthetic designer FormSpec + runtime state | Same capability path (no document mutation) | Host renders via capability, returns validated inputs; project bytes never rewritten | Binary designer streams `vba.forms.binary_designer_unsupported` |

## Persistence/document boundaries and follow-ups

- `vbaProject.bin` is never modified; structured cell/name/table edits flow only through `WorkbookHost`.
- `DocumentWorkbookHost` and `RuntimeWorkbookHost` use `WorkbookDocument::apply_edit` with fidelity/edit-blocker/revision guardrails; representable cell/formula edits remain supported while V3 metadata fails closed. `RuntimeWorkbookHost` additionally connects `teburu-calc` recalculation/evaluation/worksheet functions and the runtime overlay/evaluation cache through `VbaRuntimeBridge`/`teburu::Runtime` (see [invoking-macros.md](invoking-macros.md) §6).
- Pending host/emission integration: map MemoryWorkbook V3 metadata/effects onto `teburu-core::WorkbookDocument`/`teburu-ooxml` styles, validations, conditional formatting, comments/VML, protection, tables, defined names, views/windows, drawing/chart XML (and then allow those mutations through `RuntimeWorkbookHost`); implement F3 structural edits; add chart/ActiveX event families if desired; expose richer chart series/CF visual models as host/document APIs land.
- Real Excel parity for all above remains unverified; see [excel-acceptance-vba.md](excel-acceptance-vba.md).
