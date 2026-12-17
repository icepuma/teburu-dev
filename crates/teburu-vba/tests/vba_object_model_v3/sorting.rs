use super::*;

#[test]
fn sort_multi_key_and_match_case_and_stability() {
    let source = concat!(
        "Sub Main()\n",
        "    Sheet1.Range(\"A1:C4\").Sort Key1:=Sheet1.Range(\"B2\"), Order1:=xlDescending, Key2:=Sheet1.Range(\"A2\"), Order2:=xlAscending, Header:=1, MatchCase:=True\n",
        "End Sub\n",
    );
    let (_, interpreter) = run_with_workbook(source, "Main", sort_workbook());
    let host = interpreter.object_model().host();
    let names = ["A2", "A3", "A4"].map(|addr| {
        match host
            .cell("Sheet1", CellAddr::parse_a1(addr).unwrap())
            .unwrap()
            .unwrap()
            .value
        {
            CellValue::Text(text) => text,
            other => panic!("unexpected {other:?}"),
        }
    });
    // Qty 10 rows sorted by case-sensitive name: Apricot < banana; Qty 2 last.
    assert_eq!(names, ["Apricot", "banana", "Apple"]);
    assert_eq!(
        host.cell("Sheet1", CellAddr::parse_a1("C2").unwrap())
            .unwrap()
            .unwrap()
            .value,
        CellValue::Number(20.0)
    );
}

#[test]
fn sort_without_header_and_key_forms() {
    let source = concat!(
        "Sub Main()\n",
        "    Sheet1.Range(\"A1:C4\").Sort Key1:=2, Order1:=1, Header:=2\n",
        "End Sub\n",
    );
    let (_, interpreter) = run_with_workbook(source, "Main", sort_workbook());
    let host = interpreter.object_model().host();
    assert_eq!(
        host.cell("Sheet1", CellAddr::parse_a1("A1").unwrap())
            .unwrap()
            .unwrap()
            .value,
        CellValue::Text("Apple".to_string())
    );
    let source2 = concat!(
        "Sub Main()\n",
        "    Sheet1.Range(\"A1:C4\").Sort Key1:=\"C\", Order1:=2, Header:=1\n",
        "End Sub\n",
    );
    let (_, interpreter2) = run_with_workbook(source2, "Main", sort_workbook());
    let host2 = interpreter2.object_model().host();
    assert_eq!(
        host2
            .cell("Sheet1", CellAddr::parse_a1("C2").unwrap())
            .unwrap()
            .unwrap()
            .value,
        CellValue::Number(20.0)
    );
}

#[test]
fn sort_invalid_arguments_fail_typed() {
    for statement in [
        "Sheet1.Range(\"A1:C4\").Sort",
        "Sheet1.Range(\"A1:C4\").Sort Key1:=Sheet1.Range(\"D2\")",
        "Sheet1.Range(\"A1:C4\").Sort Key1:=Sheet1.Range(\"A2\"), Order1:=3",
        "Sheet1.Range(\"A1:C4\").Sort Key1:=Sheet1.Range(\"A2\"), Header:=9",
        "Sheet1.Range(\"A1:C4\").Sort Key1:=9",
        "Sheet2.Range(\"A1:C4\").Sort Key1:=Sheet1.Range(\"A2\")",
    ] {
        let source = format!("Sub S()\n{statement}\nEnd Sub\n");
        let mut interpreter = object_interpreter(&source);
        interpreter.set_workbook_host(Box::new(sort_workbook().with_sheet("Sheet2")));
        let error = interpreter.run("S", &[]).unwrap_err();
        assert_eq!(error.vba_number(), Some(5), "statement {statement}");
    }
}

#[test]
fn autofilter_criteria_metadata_mode_and_show_all_data() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim r As Range\n",
        "    Set r = Sheet1.Range(\"A1:C4\")\n",
        "    r.AutoFilter Field:=2, Criteria1:=\">=10\", Operator:=1, Criteria2:=\"<=20\", VisibleDropDown:=False\n",
        "    Dim mode As Boolean\n",
        "    mode = Sheet1.AutoFilterMode\n",
        "    Dim afRange As String\n",
        "    afRange = Sheet1.AutoFilter.Range.Address\n",
        "    Sheet1.ShowAllData\n",
        "    Main = CStr(mode) & \"|\" & afRange & \"|\" & CStr(Sheet1.AutoFilterMode) & \"|\" & CStr(Sheet1.AutoFilter Is Nothing)\n",
        "End Function\n",
    );
    let (value, interpreter) = run_with_workbook(source, "Main", sort_workbook());
    assert_eq!(text(value), "True|$A$1:$C$4|False|True");
    let kinds = effect_kinds(&interpreter);
    assert!(kinds.contains(&"autofilter.set".to_string()));
    assert!(kinds.contains(&"autofilter.clear".to_string()));
}

#[test]
fn autofilter_metadata_and_criteria_replacement() {
    let source = concat!(
        "Sub Main()\n",
        "    Sheet1.Range(\"A1:C4\").AutoFilter Field:=2, Criteria1:=\">0\"\n",
        "    Sheet1.Range(\"A1:C4\").AutoFilter Field:=2, Criteria1:=\">5\"\n",
        "    Sheet1.Range(\"A1:C4\").AutoFilter Field:=3, Criteria1:=\"<100\"\n",
        "End Sub\n",
    );
    let (_, interpreter) = run_with_workbook(source, "Main", sort_workbook());
    let info = interpreter
        .object_model()
        .host()
        .auto_filter("Sheet1")
        .unwrap()
        .unwrap();
    assert_eq!(info.criteria.len(), 2);
    let c2 = info.criteria.iter().find(|c| c.field == 2).unwrap();
    assert_eq!(c2.criteria1.as_deref(), Some(">5"));
    assert!(c2.visible_dropdown);
    let c3 = info.criteria.iter().find(|c| c.field == 3).unwrap();
    assert_eq!(c3.criteria1.as_deref(), Some("<100"));
}

#[test]
fn autofilter_method_and_invalid_arguments_fail_typed() {
    let source = concat!(
        "Sub S()\n",
        "    Sheet1.Range(\"A1:C4\").AutoFilter Field:=1\n",
        "    Sheet1.AutoFilter.ShowAllData\n",
        "End Sub\n",
    );
    let (_, interpreter) = run_with_workbook(source, "S", sort_workbook());
    assert!(
        interpreter
            .object_model()
            .host()
            .auto_filter("Sheet1")
            .unwrap()
            .is_none()
    );
    for statement in [
        "Sheet1.Range(\"A1:C4\").AutoFilter Field:=9",
        "Sheet1.Range(\"A1:C4\").AutoFilter Field:=1, Operator:=99",
        "Sheet1.Range(\"A1\").AdvancedFilter 99",
    ] {
        let source = format!("Sub S()\n{statement}\nEnd Sub\n");
        let mut interpreter = object_interpreter(&source);
        interpreter.set_workbook_host(Box::new(sort_workbook()));
        let error = interpreter.run("S", &[]).unwrap_err();
        if statement.contains("AdvancedFilter") {
            assert_eq!(error.vba_number(), Some(1004));
        } else {
            assert_eq!(error.vba_number(), Some(5), "statement {statement}");
        }
    }
}

#[test]
fn window_properties_roundtrip_and_effect_log() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim w As Window\n",
        "    Set w = Application.ActiveWindow\n",
        "    w.Caption = \"Main\"\n",
        "    w.Visible = False\n",
        "    w.WindowState = xlMaximized\n",
        "    w.FreezePanes = True\n",
        "    w.Split = True\n",
        "    w.SplitRow = 2\n",
        "    w.SplitColumn = 1\n",
        "    w.Zoom = 150\n",
        "    w.ScrollRow = 3\n",
        "    w.ScrollColumn = 2\n",
        "    w.ActiveCell = \"B2\"\n",
        "    Main = w.Caption & \"|\" & CStr(w.Visible) & \"|\" & CStr(w.WindowState) & \"|\" & CStr(w.FreezePanes) & \"|\" & CStr(w.Split) & \"|\" & CStr(w.SplitRow) & \"|\" & CStr(w.SplitColumn) & \"|\" & CStr(w.Zoom) & \"|\" & CStr(w.ScrollRow) & \"|\" & CStr(w.ScrollColumn) & \"|\" & w.ActiveCell.Address & \"|\" & CStr(w.Panes.Count)\n",
        "End Function\n",
    );
    let (value, interpreter) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "Main|False|-4137|True|True|2|1|150|3|2|$B$2|4");
    let host = interpreter.object_model().host();
    let windows = host.windows().unwrap();
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0].active_cell, "B2");
    assert!(
        effect_kinds(&interpreter)
            .iter()
            .any(|kind| kind == "window.set")
    );
}

#[test]
fn workbook_windows_collection_and_pane_metadata() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim w As Window\n",
        "    Set w = ThisWorkbook.Windows(1)\n",
        "    w.SplitRow = 1\n",
        "    w.ScrollRow = 4\n",
        "    Dim p As Pane\n",
        "    Set p = w.Panes(1)\n",
        "    Dim second As Pane\n",
        "    Set second = w.Panes(2)\n",
        "    Main = w.Caption & \"|\" & CStr(w.Panes.Count) & \"|\" & CStr(p.ScrollRow) & \"|\" & CStr(p.Visible) & \"|\" & CStr(second.ScrollRow) & \"|\" & CStr(second.Visible) & \"|\" & CStr(Application.Windows.Count)\n",
        "End Function\n",
    );
    let (value, _) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "Book1|2|4|True|1|True|1");
}

#[test]
fn window_invalid_values_are_rejected() {
    for (statement, number) in [
        ("Application.ActiveWindow.Zoom = 5", 5),
        ("Application.ActiveWindow.WindowState = 0", 5),
        ("Application.ActiveWindow.ScrollRow = 0", 5),
        ("Application.ActiveWindow.ScrollColumn = 0", 5),
        ("Application.ActiveWindow.SplitRow = -1", 5),
        ("Application.ActiveWindow.ActiveCell = \"nope\"", 5),
    ] {
        let source = format!("Sub S()\n{statement}\nEnd Sub\n");
        let error = run_obj_err(&source, "S");
        assert_eq!(error.vba_number(), Some(number), "statement {statement}");
    }
}

#[test]
fn advanced_filter_copies_unique_matches_and_restores_visibility() {
    let source = r#"Function Main() As String
    Dim r As Range, test As Range
    Set r = Sheet1.Range("A1:B5")
    Set test = Sheet1.Range("D1:E3")
    Sheet1.Range("A1").Value = "City"
    Sheet1.Range("B1").Value = "Count"
    Sheet1.Range("A2:A4").Value = "Boston"
    Sheet1.Range("B2:B3").Value = 7
    Sheet1.Range("B4").Value = 4
    Sheet1.Range("A5").Value = "York"
    Sheet1.Range("B5").Value = 1
    Sheet1.Range("D1").Value = "City"
    Sheet1.Range("E1").Value = "Count"
    Sheet1.Range("D2").Value = "Bo"
    Sheet1.Range("E2").Value = ">5"
    Sheet1.Range("D3").Value = "York"
    r.AdvancedFilter xlFilterCopy, test, Sheet1.Range("G1"), True
    Main = Sheet1.Range("G2").Value & "|" & Sheet1.Range("H3").Value
    r.AdvancedFilter xlFilterInPlace, test, , True
    Main = Main & "|" & r.SpecialCells(xlCellTypeVisible).Count
    Sheet1.ShowAllData
    Main = Main & "|" & r.SpecialCells(xlCellTypeVisible).Count
End Function"#;
    let (value, _) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "Boston|1|6|10");
}
