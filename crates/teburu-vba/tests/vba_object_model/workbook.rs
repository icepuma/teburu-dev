use super::*;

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
fn clear_drops_the_cell_style_and_clear_contents_keeps_it() {
    for (method, expected) in [("ClearContents", Some(3)), ("Clear", None)] {
        let workbook_id = WorkbookId::derive(&[b"vba-clear-style-test"]);
        let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
        let mut workbook = Workbook::new(workbook_id);
        let mut sheet = Sheet::new(
            sheet_id.clone(),
            SheetName::new("Sheet1").expect("name"),
            SheetKind::Worksheet,
        );
        let addr = CellAddr::parse_a1("A1").expect("address");
        sheet.data_mut().insert(
            addr,
            Cell::from_value(CellValue::Number(1.0)).with_style_index(3),
        );
        workbook.add_sheet(sheet).expect("sheet");
        let package = Package::from_parts(
            vec![PackagePart::new(
                PartName::new("xl/workbook.xml").expect("name"),
                b"<workbook/>".to_vec(),
            )],
            Some(b"PK-original".to_vec()),
        )
        .expect("package");
        let document =
            WorkbookDocument::new(package, workbook, Limits::default()).expect("document");
        let mut host = DocumentWorkbookHost::new(document);
        WorkbookHost::clear_range(
            &mut host,
            "Sheet1",
            RangeRef::parse_a1("A1").expect("range"),
            method == "Clear",
        )
        .expect("clear");
        let document = host.into_document();
        let cell = document
            .workbook()
            .sheet(&sheet_id)
            .and_then(|sheet| sheet.cell(addr));
        assert_eq!(cell.and_then(Cell::style_index), expected, "{method}");
    }
}
