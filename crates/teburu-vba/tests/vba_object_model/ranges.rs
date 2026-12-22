use super::*;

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
fn calculation_constants_select_the_mode() {
    let source = concat!(
        "Function Main() As String\n",
        "    Application.Calculation = xlCalculationManual\n",
        "    Main = CStr(Application.Calculation)\n",
        "    Application.Calculation = xlCalculationSemiautomatic\n",
        "    Main = Main & \"|\" & CStr(Application.Calculation)\n",
        "    Application.Calculation = xlCalculationAutomatic\n",
        "    Main = Main & \"|\" & CStr(Application.Calculation)\n",
        "End Function\n",
    );
    assert_eq!(
        run_obj(source, "Main"),
        Value::String("-4135|2|-4105".to_string())
    );
    // Macros that declare the constant themselves keep working.
    let source = concat!(
        "Const xlCalculationManual = -4135\n",
        "Function Main() As Long\n",
        "    Application.Calculation = xlCalculationManual\n",
        "    Main = Application.Calculation\n",
        "End Function\n",
    );
    assert_eq!(run_obj(source, "Main"), Value::Long(-4135));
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
    assert_eq!(
        interpreter.run("Main", &[]).unwrap(),
        Value::String("=R1C1".into())
    );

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
            "vba.runtime.vba_error",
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
            "Sub F()\nSheet1.Range(\"A1\").SpecialCells 999\nEnd Sub\n",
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
fn r1c1_fill_resolves_each_destination_before_writing() {
    let source = r#"Function Main() As String
    Sheet1.Range("B2:C2").FormulaR1C1 = "=RC[-1]+R1C1"
    On Error Resume Next
    Sheet1.Range("B2:C2").FormulaR1C1 = "=RC[16382]"
    Main = Err.Number & "|" & Sheet1.Range("B2").Formula & "|" & Sheet1.Range("C2").Formula & "|" & Sheet1.Range("C2").FormulaR1C1
End Function"#;
    assert_eq!(
        object_interpreter(source).run("Main", &[]).unwrap(),
        Value::String("1004|=A2+$A$1|=B2+$A$1|=RC[-1]+R1C1".into())
    );
}
