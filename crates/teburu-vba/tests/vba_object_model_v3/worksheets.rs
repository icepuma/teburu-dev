use super::*;

#[test]
fn workbook_builtin_document_properties_roundtrip() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim props As Object\n",
        "    Set props = ThisWorkbook.BuiltinDocumentProperties\n",
        "    Dim count As Long\n",
        "    count = props.Count\n",
        "    props(\"Title\").Value = \"Quarterly Model\"\n",
        "    props.Item(\"Author\").Value = \"Teburu\"\n",
        "    props.Item(\"Subject\").Value = \"Test\"\n",
        "    Dim firstName As String\n",
        "    firstName = props.Item(1).Name\n",
        "    Main = CStr(count) & \"|\" & props(\"Title\").Value & \"|\" & props(\"Author\").Value & \"|\" & props(\"Subject\").Value & \"|\" & firstName\n",
        "End Function\n",
    );
    let (value, interpreter) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "10|Quarterly Model|Teburu|Test|Author");
    let props = interpreter
        .object_model()
        .host()
        .document_properties()
        .unwrap();
    assert_eq!(
        props.get("Title").map(String::as_str),
        Some("Quarterly Model")
    );
    assert!(
        effect_kinds(&interpreter)
            .iter()
            .any(|kind| kind == "document_property.set")
    );
}

#[test]
fn worksheet_tab_color_rtl_visibility_and_views() {
    let workbook = MemoryWorkbook::new("Book1").with_sheet("Sheet2");
    let source = concat!(
        "Function Main() As String\n",
        "    Dim ws As Worksheet\n",
        "    Set ws = Sheet2\n",
        "    ws.TabColor = RGB(1, 2, 3)\n",
        "    ws.DisplayRightToLeft = True\n",
        "    ws.Visible = xlSheetHidden\n",
        "    Dim out As String\n",
        "    out = CStr(ws.TabColor) & \"|\" & CStr(ws.DisplayRightToLeft) & \"|\" & CStr(ws.Visible)\n",
        "    ws.Visible = xlSheetVeryHidden\n",
        "    out = out & \"|\" & CStr(ws.Visible)\n",
        "    ws.TabColor = xlNone\n",
        "    ws.Visible = xlSheetVisible\n",
        "    Main = out & \"|\" & CStr(ws.Visible) & \"|\" & CStr(ws.TabColor)\n",
        "End Function\n",
    );
    let (value, interpreter) = run_with_workbook(source, "Main", workbook);
    assert_eq!(text(value), "197121|True|0|2|-1|");
    let host = interpreter.object_model().host();
    assert_eq!(host.sheet_visibility("Sheet2").unwrap(), "visible");
    assert_eq!(host.sheet_tab_color("Sheet2").unwrap(), None);
    assert!(host.sheet_right_to_left("Sheet2").unwrap());
    let kinds = effect_kinds(&interpreter);
    assert!(kinds.contains(&"sheet.tab_color".to_string()));
    assert!(kinds.contains(&"sheet.right_to_left".to_string()));
    assert!(kinds.contains(&"sheet.visibility".to_string()));
}

#[test]
fn worksheet_visibility_invalid_value_is_rejected() {
    let source = "Sub S()\nSheet1.Visible = 3\nEnd Sub\n";
    let error = run_obj_err(source, "S");
    assert_eq!(error.vba_number(), Some(5));
}

#[test]
fn application_properties_and_active_window_metadata() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim a As Object\n",
        "    Set a = Application\n",
        "    Main = a.UserName & \"|\" & a.StandardFont & \"|\" & CStr(a.StandardFontSize) & \"|\" & a.DecimalSeparator & \"|\" & a.ThousandsSeparator & \"|\" & CStr(a.UseSystemSeparators) & \"|\" & CStr(a.Windows.Count) & \"|\" & a.ActiveWindow.Caption\n",
        "End Function\n",
    );
    let (value, _) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "Teburu|Calibri|11|.|,|True|1|Book1");
}

#[test]
fn tables_add_from_range_roundtrip_and_delete() {
    let mut workbook = MemoryWorkbook::new("Book1");
    workbook
        .set_cell("Sheet1", "A1", CellValue::Text("Item".to_string()))
        .unwrap();
    workbook
        .set_cell("Sheet1", "B1", CellValue::Text("Qty".to_string()))
        .unwrap();
    workbook
        .set_cell("Sheet1", "A2", CellValue::Text("Apple".to_string()))
        .unwrap();
    workbook
        .set_cell("Sheet1", "B2", CellValue::Number(3.0))
        .unwrap();
    let source = concat!(
        "Function Main() As String\n",
        "    Dim lo As ListObject\n",
        "    Set lo = Sheet1.ListObjects.Add(1, Sheet1.Range(\"A1:B2\"), False, xlYes)\n",
        "    Dim added As String\n",
        "    added = lo.Name & \"|\" & CStr(Sheet1.ListObjects.Count) & \"|\" & lo.Range.Address & \"|\" & lo.ListColumns(1).Name & \"|\" & lo.ListColumns(2).Name & \"|\" & CStr(lo.ListRows.Count)\n",
        "    lo.ShowTotals = True\n",
        "    Dim totals As String\n",
        "    totals = CStr(lo.ShowTotals) & \"|\" & lo.TotalsRowRange.Address\n",
        "    lo.ShowHeader = False\n",
        "    lo.Name = \"Renamed\"\n",
        "    Dim renamed As String\n",
        "    renamed = Sheet1.ListObjects(1).Name & \"|\" & CStr(lo.ShowHeader)\n",
        "    lo.Delete\n",
        "    Main = added & \"#\" & totals & \"#\" & renamed & \"#\" & CStr(Sheet1.ListObjects.Count)\n",
        "End Function\n",
    );
    let (value, interpreter) = run_with_workbook(source, "Main", workbook);
    assert_eq!(
        text(value),
        "Table1|1|$A$1:$B$2|Item|Qty|1#True|$A$2:$B$2#Renamed|False#0"
    );
    let kinds = effect_kinds(&interpreter);
    assert!(kinds.contains(&"table.add".to_string()));
    assert!(kinds.contains(&"table.update".to_string()));
    assert!(kinds.contains(&"table.delete".to_string()));
}

#[test]
fn tables_add_from_address_destination_and_resize() {
    let mut workbook = MemoryWorkbook::new("Book1");
    for (addr, value) in [
        ("A1", "H1"),
        ("B1", "H2"),
        ("A2", "a"),
        ("B2", "b"),
        ("A3", "c"),
        ("B3", "d"),
    ] {
        workbook
            .set_cell("Sheet1", addr, CellValue::Text(value.to_string()))
            .unwrap();
    }
    let source = concat!(
        "Function Main() As String\n",
        "    Dim lo As ListObject\n",
        "    Set lo = Sheet1.ListObjects.Add(1, \"A1:B3\", False, xlNo, Sheet1.Range(\"A1\"))\n",
        "    Main = lo.Name & \"|\" & lo.Range.Address & \"|\" & lo.ListColumns(1).Name & \"|\" & CStr(lo.ListRows.Count) & \"|\" & lo.DataBodyRange.Address\n",
        "End Function\n",
    );
    let (value, _) = run_with_workbook(source, "Main", workbook);
    assert_eq!(text(value), "Table1|$A$1:$B$3|Column1|3|$A$1:$B$3");
}

#[test]
fn tables_invalid_headers_resize_and_delete_are_rejected() {
    let source = concat!(
        "Sub S()\n",
        "    Dim lo As ListObject\n",
        "    Set lo = Sheet1.ListObjects.Add(1, \"A1:B2\", False, 9)\n",
        "End Sub\n",
    );
    let error = run_obj_err(source, "S");
    assert_eq!(error.vba_number(), Some(5));
    let mut workbook = MemoryWorkbook::new("Book1");
    workbook.add_table(teburu_vba::TableInfo {
        name: "Sales".to_string(),
        sheet: "Sheet1".to_string(),
        range: RangeRef::parse_a1("A1:B2").unwrap(),
        has_header: true,
        has_totals: false,
        columns: vec![
            teburu_vba::TableColumnInfo {
                name: "A".to_string(),
                index: 1,
                calculated_formula: None,
                totals_function: None,
            },
            teburu_vba::TableColumnInfo {
                name: "B".to_string(),
                index: 2,
                calculated_formula: None,
                totals_function: None,
            },
        ],
    });
    let source = "Sub S()\nSheet1.ListObjects(\"Sales\").Resize Sheet1.Range(\"A1:C3\")\nEnd Sub\n";
    let mut interpreter = object_interpreter(source);
    interpreter.set_workbook_host(Box::new(workbook.clone()));
    let error = interpreter.run("S", &[]).unwrap_err();
    assert_eq!(error.vba_number(), Some(5));
    let source = "Function F() As Long\nSheet1.ListObjects(\"Sales\").Delete\nF = Sheet1.ListObjects.Count\nEnd Function\n";
    let mut interpreter = object_interpreter(source);
    interpreter.set_workbook_host(Box::new(workbook));
    assert_eq!(interpreter.run("F", &[]).unwrap(), Value::Long(0));
}

#[test]
fn names_scoped_hidden_visible_and_worksheet_index() {
    let workbook = MemoryWorkbook::new("Book1").with_sheet("Sheet2");
    let source = concat!(
        "Function Main() As String\n",
        "    ThisWorkbook.Names.Add \"Scoped\", \"=Sheet2!$A$1\", False, Sheet2\n",
        "    ThisWorkbook.Names.Add \"GlobalName\", \"=Sheet1!$A$1\", True\n",
        "    Dim n As Name\n",
        "    Set n = Sheet2.Names(\"Scoped\")\n",
        "    Dim first As String\n",
        "    first = n.Name & \"|\" & n.RefersTo & \"|\" & CStr(n.Visible) & \"|\" & CStr(n.WorksheetIndex)\n",
        "    n.Visible = True\n",
        "    Main = first & \"#\" & CStr(n.Visible) & \"|\" & ThisWorkbook.Names(\"GlobalName\").RefersTo\n",
        "End Function\n",
    );
    let (value, interpreter) = run_with_workbook(source, "Main", workbook);
    assert_eq!(text(value), "Scoped|=Sheet2!$A$1|False|2#True|=Sheet1!$A$1");
    let names = interpreter.object_model().host().names();
    let scoped = names
        .iter()
        .find(|name| name.name.eq_ignore_ascii_case("Scoped"))
        .unwrap();
    assert_eq!(scoped.scope_sheet.as_deref(), Some("Sheet2"));
    assert!(!scoped.hidden);
    assert!(
        effect_kinds(&interpreter)
            .iter()
            .any(|kind| kind == "name.define")
    );
}

#[test]
fn names_scoped_add_with_string_scope_and_visible_toggle() {
    let workbook = MemoryWorkbook::new("Book1").with_sheet("Data");
    let source = concat!(
        "Function Main() As String\n",
        "    ThisWorkbook.Names.Add \"HiddenName\", \"=Data!$A$1\", False, \"Data\"\n",
        "    Dim n As Name\n",
        "    Set n = Data.Names(\"HiddenName\")\n",
        "    n.Visible = False\n",
        "    Main = CStr(n.Visible) & \"|\" & CStr(Data.Names.Count) & \"|\" & CStr(ThisWorkbook.Names.Count)\n",
        "End Function\n",
    );
    let (value, _) = run_with_workbook(source, "Main", workbook);
    assert_eq!(text(value), "False|1|1");
}

#[test]
fn tables_and_names_structural_errors_fail_typed() {
    let source = concat!(
        "Sub S()\n",
        "    Sheet1.Names.Add \"N\", \"=Sheet1!$A$1\", True, 123\n",
        "End Sub\n",
    );
    let error = run_obj_err(source, "S");
    assert_eq!(error.vba_number(), Some(13));
    let source = "Sub S()\nSheet1.ListObjects(\"Missing\").Delete\nEnd Sub\n";
    let error = run_obj_err(source, "S");
    assert_eq!(error.vba_number(), Some(9));
}

#[test]
fn sort_single_key_descending_with_header() {
    let source = concat!(
        "Sub Main()\n",
        "    Sheet1.Range(\"A1:C4\").Sort Key1:=Sheet1.Range(\"B2\"), Order1:=xlDescending, Header:=xlYes\n",
        "End Sub\n",
    );
    let (_, interpreter) = run_with_workbook(source, "Main", sort_workbook());
    let host = interpreter.object_model().host();
    assert_eq!(
        host.cell("Sheet1", CellAddr::parse_a1("A2").unwrap())
            .unwrap()
            .unwrap()
            .value,
        CellValue::Text("banana".to_string())
    );
    assert_eq!(
        host.cell("Sheet1", CellAddr::parse_a1("B2").unwrap())
            .unwrap()
            .unwrap()
            .value,
        CellValue::Number(10.0)
    );
    assert!(
        effect_kinds(&interpreter)
            .iter()
            .any(|kind| kind == "range.sort")
    );
}
