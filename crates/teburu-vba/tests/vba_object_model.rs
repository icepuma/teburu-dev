//! Core V2/V3 object-model bridge tests: COM-like handles, Application /
//! Workbook / Worksheet / Range / Names / ListObjects, arrays/scalars/errors,
//! Application.Run, WorksheetFunction, Evaluate, unsupported-member
//! diagnostics, and Core `Workbook`/`WorkbookDocument` host bridges.

use teburu_core::{
    CellAddr, CellValue, ExcelError, Limits, Package, PackagePart, PartName, RangeRef, Sheet,
    SheetId, SheetKind, SheetName, Workbook, WorkbookDocument, WorkbookId, WorkbookMetadata,
};
use teburu_vba::{
    CallArg, CoreWorkbookHost, DocumentWorkbookHost, ExecutionLimits, HostError, Interpreter,
    MemoryWorkbook, ObjectModelState, Program, SandboxHost, TableColumnInfo, TableInfo, Value,
    bind_args, parse_range_reference,
};

fn object_interpreter(source: &str) -> Interpreter {
    let program = Program::from_source(source).expect("program");
    let mut interpreter = Interpreter::with_host(
        program,
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.enable_object_model();
    interpreter
}

fn run_obj(source: &str, function: &str) -> Value {
    let mut interpreter = object_interpreter(source);
    match interpreter.run(function, &[]) {
        Ok(value) => value,
        Err(error) => panic!(
            "run failed: {error}\ndiagnostics: {:?}",
            interpreter.program().diagnostics()
        ),
    }
}

fn run_obj_with_workbook(
    source: &str,
    function: &str,
    workbook: MemoryWorkbook,
) -> (Value, Interpreter) {
    let program = Program::from_source(source).expect("program");
    let mut interpreter = Interpreter::with_host(
        program,
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.set_workbook_host(Box::new(workbook));
    let value = interpreter.run(function, &[]).expect("run");
    (value, interpreter)
}

#[test]
fn range_bridge_reference_parsing_and_areas() {
    let parsed = parse_range_reference("Sheet1", "A1:B2,$C$3").expect("parse");
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].0, "Sheet1");
    assert_eq!(parsed[0].1.cell_count(), 4);
    assert_eq!(parsed[1].1.top_left(), CellAddr::parse_a1("C3").unwrap());
    let qualified = parse_range_reference("Sheet1", "'My Sheet'!D4").expect("sheet");
    assert_eq!(qualified[0].0, "My Sheet");
    let rows = parse_range_reference("Sheet1", "1:3").expect("rows");
    assert!(rows[0].1.is_whole_rows());
    let cols = parse_range_reference("Sheet1", "A:C").expect("cols");
    assert!(cols[0].1.is_whole_columns());
    assert!(parse_range_reference("Sheet1", "a1:b2").is_ok());
    for bad in [
        "",
        "A0",
        "A1:B",
        "[Book1]Sheet1!A1",
        "Sheet1:Sheet2!A1",
        "'Unterminated!A1",
        "A1,",
    ] {
        assert!(
            parse_range_reference("Sheet1", bad).is_err(),
            "should fail: {bad}"
        );
    }
}

#[test]
fn bind_args_positional_named_omitted_and_errors() {
    let args = vec![
        CallArg::positional(Value::Long(1)),
        CallArg::named("Third", Some(Value::Long(3))),
    ];
    let bound = bind_args("Method", &["First", "Second", "Third"], 1, &args).expect("bind");
    assert_eq!(bound[0], Some(Value::Long(1)));
    assert_eq!(bound[1], None);
    assert_eq!(bound[2], Some(Value::Long(3)));
    let omitted = vec![CallArg::omitted(), CallArg::positional(Value::Long(2))];
    let bound = bind_args("Method", &["First", "Second"], 0, &omitted).expect("omitted");
    assert_eq!(bound[0], None);
    assert_eq!(bound[1], Some(Value::Long(2)));
    let duplicate = vec![
        CallArg::positional(Value::Long(1)),
        CallArg::named("first", Some(Value::Long(2))),
    ];
    let error = bind_args("Method", &["First"], 1, &duplicate).unwrap_err();
    assert!(matches!(
        error,
        teburu_vba::ObjectError::Vba { number: 450, .. }
    ));
    let unknown = vec![CallArg::named("Nope", Some(Value::Long(1)))];
    let error = bind_args("Method", &["First"], 0, &unknown).unwrap_err();
    assert!(matches!(
        error,
        teburu_vba::ObjectError::Vba { number: 448, .. }
    ));
    let too_many = vec![
        CallArg::positional(Value::Long(1)),
        CallArg::positional(Value::Long(2)),
    ];
    let error = bind_args("Method", &["First"], 1, &too_many).unwrap_err();
    assert!(matches!(
        error,
        teburu_vba::ObjectError::Vba { number: 450, .. }
    ));
}

#[test]
fn application_workbook_sheet_collections_and_indexing() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim ws As Worksheet\n",
        "    Set ws = ThisWorkbook.Worksheets(\"Sheet2\")\n",
        "    Dim n As Long\n",
        "    n = ThisWorkbook.Worksheets.Count\n",
        "    Dim name1 As String\n",
        "    name1 = ThisWorkbook.Worksheets(1).Name\n",
        "    ws.Activate\n",
        "    Main = name1 & \"|\" & ActiveSheet.Name & \"|\" & CStr(n) & \"|\" & Application.Version\n",
        "End Function\n",
    );
    let workbook = MemoryWorkbook::new("Book1").with_sheet("Sheet2");
    let (value, interpreter) = run_obj_with_workbook(source, "Main", workbook);
    assert_eq!(value, Value::String("Sheet1|Sheet2|2|16.0".to_string()));
    let host = interpreter.object_model().host();
    assert_eq!(host.sheet_names(), vec!["Sheet1", "Sheet2"]);
}

#[test]
fn application_enable_events_and_calculation_properties() {
    let source = concat!(
        "Function Main() As String\n",
        "    Application.EnableEvents = False\n",
        "    Application.Calculation = -4135\n",
        "    Dim e As Boolean, c As Long, su As Boolean\n",
        "    e = Application.EnableEvents\n",
        "    c = Application.Calculation\n",
        "    Application.ScreenUpdating = False\n",
        "    su = Application.ScreenUpdating\n",
        "    Application.StatusBar = \"working\"\n",
        "    Main = CStr(e) & \"|\" & CStr(c) & \"|\" & CStr(su) & \"|\" & Application.StatusBar\n",
        "End Function\n",
    );
    let value = run_obj(source, "Main");
    assert_eq!(
        value,
        Value::String("False|-4135|False|working".to_string())
    );
    let mut interpreter =
        object_interpreter("Function F() As Boolean\nF = Application.EnableEvents\nEnd Function\n");
    assert!(matches!(interpreter.run("F", &[]).unwrap(), Value::Bool(_)));
}

#[test]
fn range_single_cell_read_write_value_formula_and_errors() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim r As Range\n",
        "    Set r = Sheet1.Range(\"A1\")\n",
        "    r.Value = 123.5\n",
        "    Sheet1.Range(\"A2\").Value = \"text\"\n",
        "    Sheet1.Range(\"A3\").Value = True\n",
        "    Sheet1.Range(\"B1\").Formula = \"=A1*2\"\n",
        "    Sheet1.Range(\"B2\").Formula = \"plain\"\n",
        "    Sheet1.Range(\"B3\").Value = CVErr(2007)\n",
        "    Main = CStr(r.Value) & \"|\" & Sheet1.Range(\"B1\").Formula & \"|\" & Sheet1.Range(\"B2\").Value & \"|\" & CStr(Sheet1.Range(\"B1\").Row) & \"|\" & CStr(Sheet1.Range(\"B1\").Column) & \"|\" & Sheet1.Range(\"B3\").Value\n",
        "End Function\n",
    );
    let program = Program::from_source(source).expect("program");
    let workbook = MemoryWorkbook::new("Book1").with_sheet("Sheet1");
    let mut interpreter = Interpreter::with_host(
        program,
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.set_workbook_host(Box::new(workbook));
    // Inject a cached error value through the bridge for B3 directly after run.
    let value = interpreter.run("Main", &[]).expect("run");
    assert_eq!(
        value,
        Value::String("123.5|=A1*2|plain|1|2|Error 2007".to_string())
    );
    let host = interpreter.object_model().host().clone_box();
    assert_eq!(
        host.cell("Sheet1", CellAddr::parse_a1("B2").unwrap())
            .unwrap()
            .unwrap()
            .value,
        CellValue::Text("plain".to_string())
    );
    let formula = host
        .cell("Sheet1", CellAddr::parse_a1("B1").unwrap())
        .unwrap()
        .unwrap()
        .formula;
    assert_eq!(formula.as_deref(), Some("=A1*2"));
}

#[test]
fn range_error_cells_roundtrip() {
    let mut workbook = MemoryWorkbook::new("Book1");
    workbook
        .set_cell("Sheet1", "A1", CellValue::Error(ExcelError::Div0))
        .unwrap();
    workbook
        .set_cell("Sheet1", "A2", CellValue::Error(ExcelError::Na))
        .unwrap();
    let source = concat!(
        "Function Main() As String\n",
        "    Dim a As Variant, b As Variant\n",
        "    a = Sheet1.Range(\"A1\").Value\n",
        "    b = Sheet1.Range(\"A2\").Value\n",
        "    Main = CStr(a) & \"|\" & CStr(b) & \"|\" & CStr(IsError(a))\n",
        "End Function\n",
    );
    let (value, _) = run_obj_with_workbook(source, "Main", workbook);
    assert_eq!(
        value,
        Value::String("Error 2007|Error 2042|True".to_string())
    );
}

#[test]
fn range_matrix_read_write_and_shape_errors() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim data(1 To 2, 1 To 2) As Variant\n",
        "    data(1, 1) = 1\n",
        "    data(1, 2) = 2\n",
        "    data(2, 1) = 3\n",
        "    data(2, 2) = 4\n",
        "    Sheet1.Range(\"C1:D2\").Value = data\n",
        "    Dim out As Variant\n",
        "    out = Sheet1.Range(\"C1:D2\").Value\n",
        "    Dim rowdata(1 To 3) As Variant\n",
        "    rowdata(1) = \"a\"\n",
        "    rowdata(2) = \"b\"\n",
        "    rowdata(3) = \"c\"\n",
        "    Sheet1.Range(\"E1:G1\").Value = rowdata\n",
        "    Dim e As Long\n",
        "    On Error Resume Next\n",
        "    Sheet1.Range(\"A1:B2\").Value = data\n",
        "    Err.Clear\n",
        "    Dim bad(1 To 3, 1 To 3) As Variant\n",
        "    Sheet1.Range(\"A1:B2\").Value = bad\n",
        "    e = Err.Number\n",
        "    Main = CStr(out(1, 1)) & \",\" & CStr(out(2, 2)) & \"|\" & Sheet1.Range(\"E1\").Value & Sheet1.Range(\"F1\").Value & Sheet1.Range(\"G1\").Value & \"|\" & CStr(e)\n",
        "End Function\n",
    );
    let value = run_obj(source, "Main");
    assert_eq!(value, Value::String("1,4|abc|13".to_string()));
}

#[test]
fn range_offset_resize_address_cells_rows_columns() {
    let source = concat!(
        "Function Main() As String\n",
        "    Sheet1.Range(\"B2\").Value = 10\n",
        "    Sheet1.Range(\"C3\").Value = 30\n",
        "    Dim r As Range\n",
        "    Set r = Sheet1.Range(\"B2\")\n",
        "    Dim down As Range\n",
        "    Set down = r.Offset(1, 1)\n",
        "    Dim block As Range\n",
        "    Set block = r.Resize(2, 2)\n",
        "    Dim addr1 As String\n",
        "    addr1 = r.Address\n",
        "    Dim addr2 As String\n",
        "    addr2 = r.Address(False, False)\n",
        "    Dim addr3 As String\n",
        "    addr3 = r.Address(True, True, 1, True)\n",
        "    Main = CStr(down.Value) & \"|\" & CStr(block.Count) & \"|\" & addr1 & \"|\" & addr2 & \"|\" & addr3 & \"|\" & CStr(block.Rows.Count) & \"|\" & CStr(block.Columns.Count) & \"|\" & block.Rows(1).Address & \"|\" & block.Columns(2).Address & \"|\" & block.Cells(2, 2).Address\n",
        "End Function\n",
    );
    let value = run_obj(source, "Main");
    assert_eq!(
        value,
        Value::String("30|4|$B$2|B2|Sheet1!$B$2|2|2|$B$2:$C$2|$C$2:$C$3|$C$3".to_string())
    );
}

#[test]
fn range_end_current_region_clear_contents_and_clear() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim r As Long, c As Long\n",
        "    For r = 1 To 3\n",
        "        For c = 1 To 2\n",
        "            Sheet1.Cells(r, c).Value = r * 10 + c\n",
        "        Next\n",
        "    Next\n",
        "    Sheet1.Range(\"A6\").Value = 99\n",
        "    Dim endUp As Range, endDown As Range, endLeft As Range, endRight As Range\n",
        "    Set endUp = Sheet1.Range(\"A3\").End(-4162)\n",
        "    Set endDown = Sheet1.Range(\"A1\").End(-4121)\n",
        "    Set endRight = Sheet1.Range(\"A1\").End(-4161)\n",
        "    Set endLeft = Sheet1.Range(\"B2\").End(-4159)\n",
        "    Dim region As Range\n",
        "    Set region = Sheet1.Range(\"A1\").CurrentRegion\n",
        "    Sheet1.Range(\"A1\").ClearContents\n",
        "    Dim cleared As Variant\n",
        "    cleared = Sheet1.Range(\"A1\").Value\n",
        "    Dim remaining As Variant\n",
        "    remaining = Sheet1.Range(\"B1\").Value\n",
        "    Main = endUp.Address & \"|\" & endDown.Address & \"|\" & endRight.Address & \"|\" & endLeft.Address & \"|\" & region.Address & \"|\" & CStr(IsEmpty(cleared)) & \"|\" & CStr(remaining)\n",
        "End Function\n",
    );
    let value = run_obj(source, "Main");
    assert_eq!(
        value,
        Value::String("$A$1|$A$3|$B$1|$A$2|$A$1:$B$3|True|12".to_string())
    );
}

#[test]
fn range_formula_r1c1_and_formatting_wave_a_supported_with_search_fail_closed() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim r As Range\n",
        "    Set r = Sheet1.Range(\"A1\")\n",
        "    r.FormulaR1C1 = \"=R1C1\"\n",
        "    Main = r.FormulaR1C1\n",
        "End Function\n",
    );
    let mut interpreter = object_interpreter(source);
    let error = interpreter.run("Main", &[]).expect_err("r1c1 unsupported");
    assert_eq!(error.code(), "vba.object.r1c1_unsupported");

    let supported = concat!(
        "Function Main() As String\n",
        "    Dim r As Range\n",
        "    Set r = Sheet1.Range(\"A1\")\n",
        "    r.Interior.Color = RGB(255, 0, 0)\n",
        "    r.NumberFormat = \"0.00\"\n",
        "    r.Font.Bold = True\n",
        "    r.Validation.Type = 1\n",
        "    r.Validation.Formula1 = \"1\"\n",
        "    r.Sort Key1:=Sheet1.Range(\"A2\"), Header:=2\n",
        "    Main = CStr(r.Interior.Color) & \"|\" & r.NumberFormat & \"|\" & CStr(r.Font.Bold) & \"|\" & CStr(r.Validation.Type)\n",
        "End Function\n",
    );
    let mut interpreter = object_interpreter(supported);
    let value = interpreter.run("Main", &[]).expect("wave A supported");
    assert_eq!(value, Value::String("255|0.00|True|1".to_string()));

    for (source, code) in [
        (
            "Sub F()\nSheet1.Range(\"A1\").AdvancedFilter 1\nEnd Sub\n",
            "vba.object.advanced_filter_unsupported",
        ),
        (
            "Sub F()\nSheet1.Range(\"A1\").Find \"x\", SearchFormat:=True\nEnd Sub\n",
            "vba.object.search_unsupported",
        ),
        (
            "Sub F()\nSheet1.Range(\"A1\").Replace \"a\", \"b\", ReplaceFormat:=True\nEnd Sub\n",
            "vba.object.search_unsupported",
        ),
        (
            "Sub F()\nSheet1.Range(\"A1\").SpecialCells xlCellTypeVisible\nEnd Sub\n",
            "vba.object.special_cells_unsupported",
        ),
    ] {
        let mut interpreter = object_interpreter(source);
        let error = interpreter.run("F", &[]).expect_err(source);
        assert_eq!(error.code(), code, "source: {source}");
    }
}

#[test]
fn worksheet_metadata_and_unsupported_structural_members() {
    let mut workbook = MemoryWorkbook::new("Book1").with_sheet("HiddenSheet");
    workbook
        .set_sheet_visibility("HiddenSheet", "hidden")
        .unwrap();
    let source = concat!(
        "Function Main() As String\n",
        "    Dim ws As Worksheet\n",
        "    Set ws = ThisWorkbook.Worksheets(\"HiddenSheet\")\n",
        "    Main = ws.Name & \"|\" & CStr(ws.Index) & \"|\" & CStr(ws.Visible)\n",
        "End Function\n",
    );
    let (value, _) = run_obj_with_workbook(source, "Main", workbook);
    assert_eq!(value, Value::String("HiddenSheet|2|0".to_string()));

    for (source, expected) in [
        (
            "Sub F()\nThisWorkbook.Worksheets.Add\nEnd Sub\n",
            "vba.object.unsupported_member",
        ),
        (
            "Sub F()\nThisWorkbook.Close\nEnd Sub\n",
            "vba.object.unsupported_member",
        ),
        (
            "Sub F()\nThisWorkbook.Worksheets(1).Name = \"NewName\"\nEnd Sub\n",
            "vba.object.unsupported_member",
        ),
    ] {
        let mut interpreter = object_interpreter(source);
        let error = interpreter.run("F", &[]).expect_err(source);
        assert_eq!(error.code(), expected, "source {source}");
    }
}

#[test]
fn names_collection_add_read_delete_and_refers_to() {
    let source = concat!(
        "Function Main() As String\n",
        "    ThisWorkbook.Names.Add \"Total\", \"=Sheet1!$A$1\"\n",
        "    Dim n As Name\n",
        "    Set n = ThisWorkbook.Names(\"Total\")\n",
        "    Dim first As String\n",
        "    first = n.Name & \"|\" & n.RefersTo & \"|\" & CStr(ThisWorkbook.Names.Count)\n",
        "    n.RefersTo = \"=Sheet1!$B$2\"\n",
        "    Dim second As String\n",
        "    second = ThisWorkbook.Names(1).RefersTo\n",
        "    ThisWorkbook.Names(\"Total\").Delete\n",
        "    Main = first & \"|\" & second & \"|\" & CStr(ThisWorkbook.Names.Count)\n",
        "End Function\n",
    );
    let value = run_obj(source, "Main");
    assert_eq!(
        value,
        Value::String("Total|=Sheet1!$A$1|1|=Sheet1!$B$2|0".to_string())
    );
}

#[test]
fn listobjects_columns_rows_and_structured_ranges() {
    let mut workbook = MemoryWorkbook::new("Book1");
    workbook.add_table(TableInfo {
        name: "Sales".to_string(),
        sheet: "Sheet1".to_string(),
        range: RangeRef::parse_a1("A1:C4").unwrap(),
        has_header: true,
        has_totals: false,
        columns: vec![
            TableColumnInfo {
                name: "Item".to_string(),
                index: 1,
                calculated_formula: None,
                totals_function: None,
            },
            TableColumnInfo {
                name: "Qty".to_string(),
                index: 2,
                calculated_formula: Some("=[@Qty]*2".to_string()),
                totals_function: None,
            },
            TableColumnInfo {
                name: "Price".to_string(),
                index: 3,
                calculated_formula: None,
                totals_function: None,
            },
        ],
    });
    let source = concat!(
        "Function Main() As String\n",
        "    Dim lo As ListObject\n",
        "    Set lo = Sheet1.ListObjects(\"Sales\")\n",
        "    Dim qty As ListColumn\n",
        "    Set qty = lo.ListColumns(\"Qty\")\n",
        "    Dim row2 As ListRow\n",
        "    Set row2 = lo.ListRows(2)\n",
        "    Dim out As String\n",
        "    out = lo.Name & \"|\" & lo.Range.Address & \"|\" & lo.HeaderRowRange.Address & \"|\" & lo.DataBodyRange.Address & \"|\" & CStr(lo.ListColumns.Count) & \"|\" & CStr(lo.ListRows.Count) & \"|\" & qty.Name & \"|\" & CStr(qty.Index) & \"|\" & qty.DataBodyRange.Address & \"|\" & row2.Range.Address & \"|\" & CStr(lo.ShowHeader) & \"|\" & CStr(lo.TotalsRowRange Is Nothing)\n",
        "    Main = out\n",
        "End Function\n",
    );
    let (value, _) = run_obj_with_workbook(source, "Main", workbook);
    assert_eq!(
        value,
        Value::String(
            "Sales|$A$1:$C$4|$A$1:$C$1|$A$2:$C$4|3|3|Qty|2|$B$2:$B$4|$A$3:$C$3|True|True"
                .to_string()
        )
    );
}

#[test]
fn for_each_over_sheets_and_names() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim ws As Worksheet, out As String\n",
        "    For Each ws In ThisWorkbook.Worksheets\n",
        "        out = out & ws.Name & \",\"\n",
        "    Next\n",
        "    Main = out\n",
        "End Function\n",
    );
    let workbook = MemoryWorkbook::new("Book1").with_sheet("Data");
    let (value, _) = run_obj_with_workbook(source, "Main", workbook);
    assert_eq!(value, Value::String("Sheet1,Data,".to_string()));
}

#[test]
fn application_run_macro_and_user_defined_function() {
    let source = concat!(
        "Function Main() As String\n",
        "    Main = Application.Run(\"Helper\", 3) & \"|\" & Application.Run(\"'Module1'.Echo\", \"x\")\n",
        "End Function\n",
        "Function Helper(ByVal n As Long) As String\n",
        "    Helper = CStr(n * 2)\n",
        "End Function\n",
        "Function Echo(ByVal text As String) As String\n",
        "    Echo = text & \"!\"\n",
        "End Function\n",
    );
    let value = run_obj(source, "Main");
    assert_eq!(value, Value::String("6|x!".to_string()));
}

#[test]
fn application_run_recursion_is_bounded_by_call_depth() {
    let source = concat!(
        "Function Main() As Long\n",
        "    Main = Application.Run(\"Main\")\n",
        "End Function\n",
    );
    let program = Program::from_source(source).unwrap();
    let mut interpreter = Interpreter::with_host(
        program,
        ExecutionLimits {
            max_call_depth: 8,
            ..ExecutionLimits::default()
        },
        Box::new(SandboxHost::new()),
    );
    interpreter.enable_object_model();
    let error = interpreter.run("Main", &[]).expect_err("depth");
    assert_eq!(error.code(), "vba.runtime.call_depth_exceeded");
}

#[test]
fn worksheet_function_and_evaluate_bridge() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim total As Double, avg As Double\n",
        "    total = Application.WorksheetFunction.Sum(1, 2, 3, 4)\n",
        "    avg = Application.WorksheetFunction.Average(2, 4)\n",
        "    Dim text As String\n",
        "    text = Application.WorksheetFunction.Upper(\"abc\")\n",
        "    Dim eval1 As Variant, eval2 As Variant\n",
        "    eval1 = Application.Evaluate(\"2+3\")\n",
        "    eval2 = Application.Evaluate(\"Custom\")\n",
        "    Main = CStr(total) & \"|\" & CStr(avg) & \"|\" & text & \"|\" & CStr(eval1) & \"|\" & CStr(eval2)\n",
        "End Function\n",
    );
    let mut workbook = MemoryWorkbook::new("Book1");
    workbook.set_evaluate_result("Custom", CellValue::Text("hook".to_string()));
    let (value, _) = run_obj_with_workbook(source, "Main", workbook);
    assert_eq!(value, Value::String("10|3|ABC|5|hook".to_string()));
}

#[test]
fn worksheet_function_unknown_returns_typed_diagnostic() {
    let mut interpreter = object_interpreter(
        "Function F() As Variant\nF = Application.WorksheetFunction.DoesNotExist(1)\nEnd Function\n",
    );
    let error = interpreter.run("F", &[]).expect_err("unknown");
    assert_eq!(error.code(), "vba.object.worksheet_function_unavailable");
}

#[test]
fn worksheet_function_sum_of_range_array() {
    let source = concat!(
        "Function Main() As Double\n",
        "    Dim data(1 To 2, 1 To 2) As Variant\n",
        "    data(1, 1) = 1: data(1, 2) = 2: data(2, 1) = 3: data(2, 2) = 4\n",
        "    Sheet1.Range(\"A1:B2\").Value = data\n",
        "    Main = Application.WorksheetFunction.Sum(Sheet1.Range(\"A1:B2\").Value)\n",
        "End Function\n",
    );
    assert_eq!(run_obj(source, "Main"), Value::Double(10.0));
}

#[test]
fn active_workbook_and_thisworkbook_handles_and_name_default() {
    let source = concat!(
        "Function Main() As String\n",
        "    Main = ActiveWorkbook.Name & \"|\" & ThisWorkbook.Name & \"|\" & CStr(ThisWorkbook.ReadOnly)\n",
        "End Function\n",
    );
    let value = run_obj(source, "Main");
    assert_eq!(value, Value::String("Book1|Book1|True".to_string()));
}

#[test]
fn core_workbook_host_reads_writes_formulas_names_tables() {
    let workbook_id = WorkbookId::derive(&[b"vba-object-model-test"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
    let mut core = Workbook::new(workbook_id.clone())
        .with_metadata(WorkbookMetadata::new().with_title("CoreBook"));
    let mut sheet = Sheet::new(
        sheet_id.clone(),
        SheetName::new("Sheet1").expect("name"),
        SheetKind::Worksheet,
    );
    let addr_a1 = CellAddr::parse_a1("A1").unwrap();
    sheet.data_mut().set_value(addr_a1, CellValue::Number(7.0));
    core.add_sheet(sheet).expect("sheet");
    let host = CoreWorkbookHost::new(core);
    let source = concat!(
        "Function Main() As String\n",
        "    Sheet1.Range(\"A1\").Value = Sheet1.Range(\"A1\").Value + 1\n",
        "    Sheet1.Range(\"B1\").Formula = \"=A1*3\"\n",
        "    ThisWorkbook.Names.Add \"MyName\", \"=Sheet1!$A$1\"\n",
        "    Main = CStr(Sheet1.Range(\"A1\").Value) & \"|\" & Sheet1.Range(\"B1\").Formula & \"|\" & ThisWorkbook.Names(\"MyName\").RefersTo & \"|\" & ThisWorkbook.Name\n",
        "End Function\n",
    );
    let program = Program::from_source(source).unwrap();
    let mut interpreter = Interpreter::with_host(
        program,
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.set_workbook_host(Box::new(host));
    let value = interpreter.run("Main", &[]).expect("run core host");
    assert_eq!(
        value,
        Value::String("8|=A1*3|=Sheet1!$A$1|CoreBook".to_string())
    );
    let host = interpreter.object_model().host().clone_box();
    assert_eq!(
        host.cell("Sheet1", addr_a1).unwrap().unwrap().value,
        CellValue::Number(8.0)
    );
    let formula = host
        .cell("Sheet1", CellAddr::parse_a1("B1").unwrap())
        .unwrap()
        .unwrap()
        .formula;
    assert_eq!(formula.as_deref(), Some("=A1*3"));
}

#[test]
fn document_workbook_host_edits_flow_through_document_api() {
    let workbook_id = WorkbookId::derive(&[b"vba-document-host-test"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
    let mut workbook =
        Workbook::new(workbook_id).with_metadata(WorkbookMetadata::new().with_title("Doc"));
    workbook
        .add_sheet(Sheet::new(
            sheet_id,
            SheetName::new("Sheet1").expect("name"),
            SheetKind::Worksheet,
        ))
        .expect("sheet");
    let package = Package::from_parts(
        vec![PackagePart::new(
            PartName::new("xl/workbook.xml").expect("name"),
            b"<workbook/>".to_vec(),
        )],
        Some(b"PK-original".to_vec()),
    )
    .expect("package");
    let document = WorkbookDocument::new(package, workbook, Limits::default()).expect("document");
    let host = DocumentWorkbookHost::new(document);
    let source = concat!(
        "Sub Main()\n",
        "    Sheet1.Range(\"A1\").Value = 42\n",
        "    Sheet1.Range(\"A2\").Formula = \"=A1/2\"\n",
        "    Sheet1.Range(\"A3\").Value = \"keep\"\n",
        "    Sheet1.Range(\"A3\").ClearContents\n",
        "End Sub\n",
    );
    let program = Program::from_source(source).unwrap();
    let mut interpreter = Interpreter::with_host(
        program,
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.set_workbook_host(Box::new(host));
    interpreter.run("Main", &[]).expect("run document host");
    let host = interpreter.object_model().host().clone_box();
    assert!(host.revision() > 0);
    assert_eq!(
        host.cell("Sheet1", CellAddr::parse_a1("A1").unwrap())
            .unwrap()
            .unwrap()
            .value,
        CellValue::Number(42.0)
    );
    assert_eq!(
        host.cell("Sheet1", CellAddr::parse_a1("A2").unwrap())
            .unwrap()
            .unwrap()
            .formula
            .as_deref(),
        Some("=A1/2")
    );
    assert!(
        host.cell("Sheet1", CellAddr::parse_a1("A3").unwrap())
            .unwrap()
            .is_none()
    );
}

#[test]
fn object_model_state_direct_member_access_and_unsupported() {
    let mut state = ObjectModelState::new(Box::new(MemoryWorkbook::new("Direct")));
    let app = state.alloc(teburu_vba::HostObject::Application);
    let app_obj = state.object(app).unwrap().clone();
    let version = teburu_vba::object_model::get_member(&mut state, &app_obj, "Version").unwrap();
    assert_eq!(version, Value::String("16.0".to_string()));
    let error =
        teburu_vba::object_model::get_member(&mut state, &app_obj, "UserControl").unwrap_err();
    assert!(matches!(error, teburu_vba::ObjectError::Unsupported { .. }));
    assert!(state.is_enabled());
    assert!(state.forms().is_empty());
    let disabled = ObjectModelState::disabled();
    assert!(!disabled.is_enabled());
}

#[test]
fn object_error_and_host_error_codes_are_stable() {
    assert_eq!(
        HostError::UnknownSheet("X".to_string()).code(),
        "vba.object.unknown_sheet"
    );
    assert_eq!(
        HostError::InvalidReference("x".to_string()).code(),
        "vba.object.invalid_reference"
    );
    assert_eq!(
        HostError::Unsupported("x".to_string()).code(),
        "vba.object.unsupported_operation"
    );
    assert_eq!(
        HostError::InvalidArgument("x".to_string()).code(),
        "vba.object.invalid_argument"
    );
    assert_eq!(
        HostError::EditBlocked("x".to_string()).code(),
        "vba.object.edit_blocked"
    );
    assert_eq!(
        HostError::Evaluation("x".to_string()).code(),
        "vba.object.evaluation_failed"
    );
    assert_eq!(teburu_vba::excel_error_to_vba(ExcelError::Div0), 2007);
    assert_eq!(teburu_vba::excel_error_to_vba(ExcelError::Na), 2042);
    assert_eq!(
        teburu_vba::cell_to_value(&CellValue::Bool(true)),
        Value::Bool(true)
    );
}

#[test]
fn application_window_properties_are_session_local() {
    let source = r#"Function Main() As String
    Dim initial As String
    initial = CStr(Application.Visible) & "|" & CStr(Application.WindowState)
    Application.Visible = False
    Application.WindowState = xlMinimized
    Application.ActiveWindow.WindowState = xlMaximized
    On Error Resume Next
    Application.WindowState = -4141
    Main = initial & "|" & CStr(Err.Number) & "|" & CStr(Application.Visible) & "|" & CStr(Application.WindowState) & "|" & CStr(Application.ActiveWindow.WindowState) & "|" & CStr(xlNormal)
End Function"#;
    for _ in 0..2 {
        assert_eq!(
            run_obj(source, "Main"),
            Value::String("True|-4143|5|False|-4140|-4137|-4143".into())
        );
    }
}

#[test]
fn address_r1c1_formats_coordinates_without_changing_formula_syntax() {
    for (expression, expected) in [
        (
            r#"Sheet1.Range("B2:C4").Address(True,True,xlR1C1)"#,
            "R2C2:R4C3",
        ),
        (
            r#"Sheet1.Range("A1").Address(False,False,xlR1C1,False,Sheet1.Range("C3"))"#,
            "R[-2]C[-2]",
        ),
        (
            r#"Sheet1.Range("A1:B3").Address(False,False,xlR1C1)"#,
            "RC:R[2]C[1]",
        ),
        (
            r#"Sheet1.Range("B2").Address(True,False,xlR1C1,True)"#,
            "Sheet1!R2C[1]",
        ),
        (r#"Sheet1.Range("B2").Address(False,True,xlA1)"#, "$B2"),
    ] {
        let source = format!("Function Main() As String\nMain = {expression}\nEnd Function\n");
        assert_eq!(run_obj(&source, "Main"), Value::String(expected.into()));
    }
}

#[test]
fn find_visits_cells_once_in_requested_order_and_wraps() {
    for (args, expected) in [
        (r#""hit""#, "$C$2"),
        (r#""hit", LookAt:=xlWhole"#, "$B$3"),
        (r#""hit", SearchOrder:=xlByColumns"#, "$B$3"),
        (r#""hit", SearchDirection:=xlPrevious"#, "$C$3"),
        (r#""hit", After:=Sheet1.Range("C3")"#, "$B$2"),
        (r#""hi?", MatchCase:=True, LookAt:=xlWhole"#, "$C$3"),
        (r#""~*", LookIn:=xlValues"#, "$C$2"),
        (r#""=1+2", LookIn:=xlFormulas"#, "$D$3"),
        (r#""absent""#, "missing"),
    ] {
        let source = format!(
            r#"Function Main() As String
    Dim found As Range
    Sheet1.Range("B2").Value = "HIT"
    Sheet1.Range("C2").Value = "*hit*"
    Sheet1.Range("B3").Value = "Hit"
    Sheet1.Range("C3").Value = "hit"
    Sheet1.Range("D3").Formula = "=1+2"
    Set found = Sheet1.Range("B2:D3").Find({args})
    If found Is Nothing Then
        Main = "missing"
    Else
        Main = found.Address
    End If
End Function
"#
        );
        assert_eq!(
            run_obj(&source, "Main"),
            Value::String(expected.into()),
            "{args}"
        );
    }
}

#[test]
fn unavailable_host_and_structural_operations_report_the_member() {
    for statement in [
        "Application.OnTime 1, \"Demo\"",
        "Application.EnableCancelKey = 1",
        "x = Application.Checksum",
        "ThisWorkbook.Save",
        "ThisWorkbook.SaveAs \"copy.xlsx\"",
        "Application.Workbooks.Add",
        "ThisWorkbook.Sheets.Add",
        "ThisWorkbook.Worksheets.Copy",
        "ThisWorkbook.Worksheets.Move",
        "ThisWorkbook.Worksheets.Delete",
        "Sheet1.Copy",
        "Sheet1.Move",
        "Sheet1.Delete",
        "Sheet1.Paste",
        "Sheet1.Range(\"A1\").Copy",
        "Sheet1.Range(\"A1\").Cut",
        "Sheet1.Range(\"A1:B2\").Merge",
        "Set x = Sheet1.Comments.Unknown",
        "Set x = Sheet1.Drawings",
        "Set x = Sheet1.Sort",
        "Application.Windows.Arrange 1",
        "Set x = Sheet1.Shapes.Unknown",
    ] {
        let source = format!("Sub Demo()\nDim x As Variant\n{statement}\nEnd Sub\n");
        let err = object_interpreter(&source)
            .run("Demo", &[])
            .expect_err(statement);
        assert_eq!(
            err.code(),
            "vba.object.unsupported_member",
            "{statement}: {err}"
        );
    }
}

#[test]
fn find_rejects_invalid_origins_and_options_before_scanning() {
    for (args, number) in [
        (r#"After:=Sheet1.Range("C3")"#, 5),
        (r#"After:=Sheet1.Range("A1:A2")"#, 13),
        ("LookAt:=0", 5),
        ("SearchOrder:=3", 5),
        ("SearchDirection:=0", 5),
    ] {
        let source = format!("Sub Demo()\nSheet1.Range(\"A1:B2\").Find \"x\", {args}\nEnd Sub\n");
        let err = object_interpreter(&source)
            .run("Demo", &[])
            .expect_err(args);
        assert_eq!(err.vba_number(), Some(number), "{args}: {err}");
    }
}

#[test]
fn special_cells_filters_constants_and_handles_all_areas() {
    let source = r#"Function Main() As String
    Dim found As Range, c As Range, labels As String
    Sheet1.Range("A1").Value = 2
    Sheet1.Range("B1").Value = "a"
    Sheet1.Range("C1").Value = True
    Sheet1.Range("A2").Formula = "=A1+1"
    Sheet1.Range("B2").Value = 3
    Set found = Sheet1.Range("A1:C2").SpecialCells(xlCellTypeConstants, xlNumbers + xlTextValues)
    For Each c In found
        labels = labels & c.Address
    Next c
    Main = found.Address & "|" & found.Count & "|" & found.Areas.Count & "|" & labels
    found.Value = 9
    Main = Main & "|" & Sheet1.Range("B2").Value & "|" & Sheet1.Range("C1").Value
    found.ClearContents
    Main = Main & "|" & Sheet1.Range("A1:C2").SpecialCells(xlCellTypeBlanks).Count
End Function
"#;
    assert_eq!(
        run_obj(source, "Main"),
        Value::String("$A$1:$B$1,$B$2|3|2|$A$1$B$1$B$2|9|True|4".into())
    );
}

#[test]
fn special_cells_preserves_formula_identity_and_handles_no_matches() {
    for (kind, expected) in [
        ("xlCellTypeFormulas", "$C$2"),
        ("xlCellTypeLastCell", "$C$2"),
        ("xlCellTypeConstants, xlLogical", "$B$1"),
        ("xlCellTypeComments", "$A$1"),
    ] {
        let source = format!(
            r#"Function Main() As String
    Sheet1.Range("B1").Value = True
    Sheet1.Range("C2").Formula = "=1+2"
    Sheet1.Range("A1").AddComment "note"
    Main = Sheet1.Range("A1:C2").SpecialCells({kind}).Address
End Function
"#
        );
        assert_eq!(run_obj(&source, "Main"), Value::String(expected.into()));
    }
    for (statement, number) in [
        (
            r#"Sheet1.Range("A1:B2").SpecialCells xlCellTypeConstants"#,
            1004,
        ),
        (
            r#"Sheet1.Range("A1:B2").SpecialCells xlCellTypeConstants, 8"#,
            5,
        ),
        (r#"Sheet1.Range("A1:A500001").Value = 1"#, 1004),
        (r#"Sheet1.Range("A1:A500001").Formula = "=1""#, 1004),
        (
            r#"Sheet1.Range("A1:A500001").SpecialCells xlCellTypeBlanks"#,
            1004,
        ),
    ] {
        let mut i = object_interpreter(&format!("Sub S()\n{statement}\nEnd Sub\n"));
        assert_eq!(
            i.run("S", &[]).unwrap_err().vba_number(),
            Some(number),
            "{statement}"
        );
        assert!(
            i.object_model()
                .host()
                .cell("Sheet1", CellAddr::parse_a1("A1").unwrap())
                .unwrap()
                .is_none()
        );
    }
}

#[test]
fn special_cells_keeps_rectangles_intact_across_row_boundaries() {
    let source = r#"Function Main() As String
    Dim found As Range
    Sheet1.Range("B3").Value = 1
    Set found = Sheet1.Range("A1:C4").SpecialCells(xlCellTypeBlanks)
    Main = found.Address & "|" & found.Count & "|" & found.Areas.Count
End Function
"#;
    assert_eq!(
        run_obj(source, "Main"),
        Value::String("$A$1:$C$2,$A$3,$C$3,$A$4:$C$4|11|4".into())
    );
}

#[test]
fn find_searches_notes_and_reuses_options_in_the_same_session() {
    let source = r#"Function Main() As String
    Dim r As Range, hit As Range
    Set r = Sheet1.Range("A1:C3")
    Sheet1.Range("B1").AddComment "part"
    Sheet1.Range("B2").AddComment "tag"
    Sheet1.Range("C1").AddComment "tag"
    Set hit = r.Find("art", LookIn:=xlComments, LookAt:=xlWhole, SearchOrder:=xlByColumns)
    Main = (hit Is Nothing) & "|" & r.Find("tag").Address
    Set hit = r.Find("art", LookAt:=xlPart)
    Main = Main & "|" & hit.Address
End Function"#;
    assert_eq!(
        run_obj(source, "Main"),
        Value::String("True|$B$2|$B$1".into())
    );
}

#[test]
fn replace_updates_formulas_text_and_numbers_without_replacing_cached_values() {
    let source = r#"Function Main() As String
    Dim r As Range
    Set r = Sheet1.Range("A1:B3")
    Sheet1.Range("A1").Formula = "=SIN(1)+sin(2)"
    Sheet1.Range("A2").Value = "α* + α*"
    Sheet1.Range("A3").Value = 120
    Sheet1.Range("B1").Value = "SIN"
    Main = r.Replace(What:="SIN",Replacement:="COS",LookAt:=xlPart) & "|" & Sheet1.Range("A1").Formula
    Main = Main & "|" & r.Replace("sin","x",MatchCase:=True)
    r.Replace "α~*", "$1"
    r.Replace "12?", "45", LookAt:=xlWhole
    Main = Main & "|" & Sheet1.Range("A2").Value & "|" & (Sheet1.Range("A3").Value + 1)
    Main = Main & "|" & r.Replace("CO","x") & "|" & Sheet1.Range("B1").Value
End Function"#;
    assert_eq!(
        run_obj(source, "Main"),
        Value::String("True|=COS(1)+COS(2)|False|$1 + $1|46|False|COS".into())
    );
}

#[test]
fn replace_rejects_oversize_expansion_before_changing_any_cell() {
    let source = r#"Function Main() As String
    Sheet1.Range("A1").Value = "x"
    Sheet1.Range("A2").Value = "xx"
    On Error Resume Next
    Sheet1.Range("A1:A2").Replace "x", String(20000, "a")
    Main = Err.Number & "|" & Sheet1.Range("A1").Value & "|" & Sheet1.Range("A2").Value
End Function"#;
    assert_eq!(run_obj(source, "Main"), Value::String("1004|x|xx".into()));
}
