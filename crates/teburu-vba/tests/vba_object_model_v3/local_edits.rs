//! Explicit grants and local workbook changes.
use super::*;
use teburu_vba::object_model::OutputKind;

#[test]
fn output_requires_individual_grants_and_captures_point_in_time() {
    use OutputKind::{
        Arrange, Close, ExportChart, ExportSheet, ExportWorkbook, PrintSheet, Save, SaveAs,
    };
    for (body, kinds) in [
        (
            r#"Range("A1").Value = 42
ThisWorkbook.Save
Range("A1").Value = 13
ThisWorkbook.SaveAs FileName:="copy.xlsx", FileFormat:=51
ThisWorkbook.Close SaveChanges:=False"#,
            vec![Save, SaveAs, Close],
        ),
        (
            r#"Sheet1.PrintOut From:=1, To:=2, Copies:=3
ThisWorkbook.ExportAsFixedFormat 0, "book.pdf"
Sheet1.ExportAsFixedFormat 1, "sheet.xps"
Application.Windows.Arrange 1"#,
            vec![PrintSheet, ExportWorkbook, ExportSheet, Arrange],
        ),
        (
            r#"Dim co As ChartObject
Set co = Sheet1.ChartObjects.Add(0,0,20,20)
co.Chart.Export "chart.png", "PNG""#,
            vec![ExportChart],
        ),
    ] {
        let mut i = object_interpreter(&format!("Sub Main()\n{body}\nEnd Sub"));
        i.object_model_mut().set_output_grants(&kinds);
        i.run("Main", &[]).unwrap();
        let requests = i.object_model_mut().take_output_requests();
        assert_eq!(requests.iter().map(|r| r.kind).collect::<Vec<_>>(), kinds);
        if kinds[0] == Save {
            let at_save = requests[0]
                .snapshot
                .cell("Sheet1", CellAddr::new(1, 1).unwrap())
                .unwrap()
                .unwrap();
            assert_eq!(at_save.value, CellValue::Number(42.));
            assert_eq!(
                requests[1].arguments[0],
                Some(Value::String("copy.xlsx".into()))
            );
        } else if kinds[0] == PrintSheet {
            assert_eq!(requests[0].arguments[2], Some(Value::Long(3)));
            assert_eq!(requests[2].sheet.as_deref(), Some("Sheet1"));
        } else {
            assert!(requests[0].chart.is_some());
        }
        assert!(i.object_model_mut().take_output_requests().is_empty());
    }
}

#[test]
fn invalid_output_has_no_side_effects() {
    for statement in [
        "ThisWorkbook.Save",
        "Sheet1.PrintOut From:=4, To:=2",
        "Sheet1.PrintOut Copies:=0",
    ] {
        let mut i = object_interpreter(&format!("Sub Main()\n{statement}\nEnd Sub"));
        i.object_model_mut()
            .set_output_grants(&[OutputKind::PrintSheet]);
        assert!(i.run("Main", &[]).is_err());
        assert!(i.object_model_mut().take_output_requests().is_empty());
    }
}

fn edit(source: &str) -> (Value, Interpreter) {
    run_with_workbook(
        source,
        "Main",
        MemoryWorkbook::new("Book1").with_local_edits(),
    )
}

#[test]
fn sheets_keep_handles_and_rewrite_qualified_formulas() {
    let (value, i) = edit(
        r#"Function Main() As String
Dim ws As Worksheet, old As Range, other As Worksheet
Set ws = ThisWorkbook.Worksheets.Add(After:=Sheet1)
Set old = ws.Range("B2")
old.Value = 42
Sheet1.Range("A1").Formula = "=Sheet2!B2+LEN(""Sheet2!B2"")"
ws.Name = "New Sheet"
ws.Copy Before:=Sheet1
Set other = ThisWorkbook.Sheets(1)
Main = ws.Name & "|" & old.Value & "|" & other.Name & "|" & other.Range("B2").Value
other.Move After:=ws
Main = Main & "|" & other.Index
other.Delete
Main = Main & "|" & ThisWorkbook.Worksheets.Count
End Function"#,
    );
    assert_eq!(
        value,
        Value::String("New Sheet|42|New Sheet (2)|42|3|2".into())
    );
    assert_eq!(
        i.object_model()
            .host()
            .cell("Sheet1", CellAddr::new(1, 1).unwrap())
            .unwrap()
            .unwrap()
            .formula
            .as_deref(),
        Some(r#"='New Sheet'!B2+LEN("Sheet2!B2")"#)
    );
}

#[test]
fn range_clipboard_preserves_formats_and_offsets_formulas() {
    let (value, _) = edit(
        r#"Function Main() As String
Dim co As ChartObject
Set co = Sheet1.ChartObjects.Add(0,0,20,20)
Range("A1").Value = 7
Range("B1").Formula = "=A1+$C$2"
Range("A1").Interior.Color = 123
Range("A1:B1").Copy
co.Chart.Paste
Sheet1.Paste Range("A2")
Main = Range("B2").Formula
Range("A2").Cut Destination:=Range("A3")
Main = Main & "|" & Range("B2").Formula & "|" & Range("A3").Interior.Color & "|" & Range("A3").Value & "|" & IsEmpty(Range("A2").Value)
End Function"#,
    );
    assert_eq!(value, Value::String("=A2+$C$2|=A3+$C$2|123|7|True".into()));
}

#[test]
fn table_insertion_preserves_existing_data_and_indices() {
    let (value, _) = edit(
        r#"Function Main() As String
Dim lo As ListObject, col As ListColumn, row As ListRow
Range("A1").Value = "ID"
Range("A2").Value = 8
Set lo = Sheet1.ListObjects.Add(1, Sheet1.Range("A1:B2"), False, xlYes)
Set col = lo.ListColumns.Add(1)
Set row = lo.ListRows.Add(1)
Main = col.Index & "|" & row.Index & "|" & lo.ListRows.Count & "|" & lo.ListColumns.Count & "|" & Range("B3").Value
End Function"#,
    );
    assert_eq!(value, Value::String("1|1|2|3|8".into()));
}

#[test]
fn freeforms_keep_points_and_extended_fill_sources() {
    let (value, i) = edit(
        r#"Function Main() As String
Dim pts(1 To 2, 1 To 2) As Single
Dim s As Shape
pts(1,1) = 1
pts(1,2) = 2
pts(2,1) = 11
pts(2,2) = 22
Set s = Sheet1.Shapes.AddPolyline(pts)
s.Nodes.Insert 1, msoSegmentLine, msoEditingCorner, 7, 8
s.Nodes.SetPosition 2, 41, 12
s.Nodes.SetEditingType 2, msoEditingSmooth
Main = s.Nodes.Count & "|" & s.Width & "|" & s.Nodes(2).EditingType
s.Nodes.Delete 2
s.Fill.OneColorGradient msoGradientHorizontal, 1, 0.25
Main = Main & "|" & s.Width & "|" & s.Fill.Type & "|" & s.Fill.GradientStyle
s.Fill.UserPicture "image.png"
Main = Main & "|" & s.Fill.Type
s.Fill.UserTextured "texture.png"
Main = Main & "|" & s.Fill.TextureName
End Function"#,
    );
    assert_eq!(text(value), "3|40|2|10|3|1|6|texture.png");
    assert_eq!(
        i.object_model().host().shapes("Sheet1").unwrap()[0]
            .nodes
            .len(),
        2
    );
}

#[test]
fn visual_rules_keep_types_scale_and_priority() {
    let (value, i) = edit(
        r#"Function Main() As String
Dim rules As Object, rule As Object
Set rules = Range("A1:A4").FormatConditions
Set rule = rules.AddColorScale(2)
Main = rule.Type
Set rule = rules.AddDatabar()
Main = Main & "|" & rule.Type
Set rule = rules.AddIconSetCondition()
Main = Main & "|" & rule.Type & "|" & rule.Priority
End Function"#,
    );
    assert_eq!(text(value), "3|4|6|3");
    let rules = i
        .object_model()
        .host()
        .format_conditions("Sheet1", "A1:A4".parse().unwrap())
        .unwrap();
    assert_eq!(rules[0].color_scale_points, Some(2));
}

#[test]
fn blocked_edits_keep_the_existing_values() {
    for statement in [
        "Sheet1.Delete",
        "Sheet1.Name = \"A:B\"",
        "Sheet1.Range(\"A1:B1\").Cut Destination:=Range(\"XFD1\")",
        "ThisWorkbook.Sheets.Add Count:=0",
    ] {
        let mut i = object_interpreter(&format!("Sub Main()\n{statement}\nEnd Sub"));
        let mut wb = MemoryWorkbook::new("Book1").with_local_edits();
        wb.set_cell("Sheet1", "A1", CellValue::Number(9.)).unwrap();
        i.set_workbook_host(Box::new(wb));
        assert!(i.run("Main", &[]).is_err(), "{statement}");
        let h = i.object_model().host();
        assert_eq!(h.sheet_names(), ["Sheet1"]);
        assert_eq!(
            h.cell("Sheet1", CellAddr::new(1, 1).unwrap())
                .unwrap()
                .unwrap()
                .value,
            CellValue::Number(9.)
        );
    }
}

#[test]
fn format_filters_and_width_control_find_and_replace() {
    let (value, _) = edit(
        r#"Function Main() As String
Dim hit As Range
Range("A1").Value = "zABC"
Range("A2").Value = "ｚＡＢＣ"
Range("A2").Font.Bold = True
Application.FindFormat.Font.Bold = True
Application.ReplaceFormat.Interior.Color = 456
Set hit = Range("A1:A2").Find("ABC", MatchByte:=True, SearchFormat:=True)
Main = CStr(hit Is Nothing)
Set hit = Range("A1:A2").Find("ABC", MatchByte:=False, SearchFormat:=True)
Main = Main & "|" & hit.Row
Range("A1:A2").Replace "ABC", "X", SearchFormat:=True, ReplaceFormat:=True, FormulaVersion:=xlReplaceFormula2
Main = Main & "|" & Range("A1").Value & "|" & Range("A2").Value & "|" & Range("A2").Interior.Color
Application.FindFormat.Clear
Application.ReplaceFormat.Clear
End Function"#,
    );
    assert_eq!(text(value), "True|2|zABC|ｚX|456");
}

#[test]
fn invalid_version_does_not_change_formulas_and_kana_replacement_keeps_surrounding_text() {
    let (value, _) = edit(
        r#"Function Main() As String
Range("A1").Formula2 = "=A2+1"
Range("A2").Value = "ＸガＹ"
On Error Resume Next
Range("A1").Replace "1", "3", FormulaVersion:=7
Main = Err.Number & "|" & Range("A1").Formula
On Error GoTo 0
Range("A2").Replace "ｶﾞ", "!", MatchByte:=False
Main = Main & "|" & Range("A2").Value
End Function"#,
    );
    assert_eq!(text(value), "5|=A2+1|Ｘ!Ｙ");
}

#[test]
fn workbook_handles_and_sheet_selections_are_isolated() {
    let (value, i) = edit(
        r#"Function Main() As String
Dim added As Workbook, group As Object
ThisWorkbook.Sheets.Add After:=Sheet1, Count:=3
Set group = ThisWorkbook.Worksheets(Array("Sheet2", "Sheet3"))
group.Move After:=ThisWorkbook.Sheets("Sheet4")
Main = ThisWorkbook.Sheets(2).Name
group.Copy
Main = Main & "|" & ActiveWorkbook.Worksheets.Count
group.Delete
Set added = Workbooks.Add()
added.Worksheets(1).Range("A1").Value = 91
Main = Main & "|" & Workbooks.Count & "|" & ThisWorkbook.Worksheets.Count & "|" & ActiveWorkbook.Name & "|" & Workbooks(3).Worksheets(1).Range("A1").Value
End Function"#,
    );
    assert_eq!(text(value), "Sheet4|2|3|2|Book3|91");
    assert_eq!(
        i.object_model().workbook_at(2).unwrap().sheet_names(),
        ["Sheet2", "Sheet3"]
    );
    assert!(
        i.object_model()
            .host()
            .cell("Sheet1", "A1".parse().unwrap())
            .unwrap()
            .is_none()
    );
}

#[test]
fn session_captions_are_indexable_and_do_not_change_the_document() {
    let hosts: [Box<dyn WorkbookHost>; 2] =
        [Box::new(empty_core_host()), Box::new(document_host())];
    for host in hosts {
        let revision = host.revision();
        let program = Program::from_source(
            r#"Function Main() As String
    Application.ActiveWindow.Caption = "Review"
    Main = ThisWorkbook.Windows("review").Caption
End Function"#,
        )
        .unwrap();
        let mut interpreter = Interpreter::with_host(
            program,
            ExecutionLimits::default(),
            Box::new(SandboxHost::new()),
        );
        interpreter.set_workbook_host(host);
        assert_eq!(text(interpreter.run("Main", &[]).unwrap()), "Review");
        assert_eq!(interpreter.object_model().host().revision(), revision);
    }
}

#[test]
fn table_expansion_preserves_adjacent_cell_protection() {
    let (value, _) = edit(
        r#"Function Main() As String
Dim lo As ListObject
Range("A1").Value = "ID"
Set lo = Sheet1.ListObjects.Add(1, Sheet1.Range("A1:B2"), False, xlYes)
Range("C1").Locked = False
On Error Resume Next
lo.ListColumns.Add
Main = Err.Number & "|" & lo.ListColumns.Count & "|" & CStr(Range("C1").Locked)
End Function"#,
    );
    assert_eq!(text(value), "1004|2|False");
}

#[test]
fn scoped_reference_edits_reach_core_and_document_hosts() {
    use teburu_core::{DefinedName, DefinedNameScope};

    let mut workbook = empty_core_host().into_workbook();
    let local = DefinedNameScope::Sheet(workbook.sheets()[0].id().clone());
    workbook
        .add_defined_name(DefinedName::new("Rate", DefinedNameScope::Workbook, "1").unwrap())
        .unwrap();
    workbook
        .add_defined_name(
            DefinedName::new("Rate", local, "2")
                .unwrap()
                .with_hidden(true),
        )
        .unwrap();
    let package = document_host().document().package().clone();
    let document = WorkbookDocument::new(package, workbook.clone(), Limits::default()).unwrap();
    let hosts: [Box<dyn WorkbookHost>; 2] = [
        Box::new(CoreWorkbookHost::new(workbook)),
        Box::new(DocumentWorkbookHost::new(document)),
    ];
    for host in hosts {
        let mut interpreter = object_interpreter(
            r#"Function Main() As String
    Dim n As Name
    Set n = Sheet1.Names("Rate")
    n.RefersTo = "=Sheet1!$C$7"
    Main = n.RefersTo
End Function"#,
        );
        interpreter.set_workbook_host(host);
        assert_eq!(text(interpreter.run("Main", &[]).unwrap()), "=Sheet1!$C$7");
        let names = interpreter.object_model().host().names();
        assert_eq!(names[0].refers_to, "1");
        assert_eq!(names[1].refers_to, "Sheet1!$C$7");
        assert!(names[1].hidden);
    }
}

#[test]
fn cut_redirects_references_once_including_absolute_and_moved_formulas() {
    let (value, _) = edit(
        r#"Function Main() As String
Range("A1").Value = 7
Range("B1").Formula = "=A1+D1"
Range("E1").Formula = "=A1+$B$1+LEN(""A1"")"
Range("A1:B1").Cut Destination:=Range("B1")
Main = Range("C1").Formula & "|" & Range("E1").Formula
End Function"#,
    );
    assert_eq!(value, Value::String(r#"=B1+D1|=B1+$C$1+LEN("A1")"#.into()));
}

#[test]
fn table_insertion_moves_only_references_inside_the_shifted_strip() {
    let (value, _) = edit(
        r#"Function Main() As String
Dim lo As ListObject, row As ListRow, col As ListColumn
Range("A1").Value = "ID"
Range("B1").Value = "Amount"
Set lo = Sheet1.ListObjects.Add(1, Sheet1.Range("A1:B2"), False, xlYes)
Range("A2").Formula = "=D2+$B$2"
Range("E1").Formula = "=A2+D2"
Set row = lo.ListRows.Add(1)
Main = Range("A3").Formula & "|" & Range("E1").Formula
Set col = lo.ListColumns.Add(1)
Main = Main & "|" & Range("B3").Formula & "|" & Range("E1").Formula
End Function"#,
    );
    assert_eq!(
        value,
        Value::String("=D2+$B$3|=A3+D2|=D2+$C$3|=B3+D2".into())
    );
}

#[test]
fn clipboard_cut_redirects_qualified_ranges_and_preserves_old_sheet_inputs() {
    let (value, _) = edit(
        r#"Function Main() As String
Dim ws As Worksheet
Set ws = ThisWorkbook.Worksheets.Add(After:=Sheet1)
ws.Name = "New Sheet"
Sheet1.Range("A1").Value = 7
Sheet1.Range("B1").Formula = "=A1+D1"
Sheet1.Range("E1").Formula = "=SUM(A1:B1)"
ws.Range("E1").Formula = "=Sheet1!$A$1+A1"
Sheet1.Range("A1:B1").Cut
ws.Paste ws.Range("A2")
Main = Sheet1.Range("E1").Formula & "|" & ws.Range("B2").Formula & "|" & ws.Range("E1").Formula
End Function"#,
    );
    assert_eq!(
        value,
        Value::String("=SUM('New Sheet'!A2:B2)|=A2+Sheet1!D1|='New Sheet'!$A$2+A1".into())
    );
}

#[test]
fn unsupported_cut_preserves_source_destination_and_dependent_formula() {
    let mut i = object_interpreter(
        r#"Sub Main()
Range("A1").Cut Destination:=Range("D1")
End Sub"#,
    );
    let mut wb = MemoryWorkbook::new("Book1").with_local_edits();
    wb.set_cell("Sheet1", "A1", CellValue::Number(7.)).unwrap();
    wb.set_cell("Sheet1", "D1", CellValue::Number(8.)).unwrap();
    wb.set_formula("Sheet1", "E1", "=SUM(A1:B1)").unwrap();
    i.set_workbook_host(Box::new(wb));
    assert!(i.run("Main", &[]).is_err());
    let host = i.object_model().host();
    let cell = |col| {
        host.cell("Sheet1", CellAddr::new(1, col).unwrap())
            .unwrap()
            .unwrap()
    };
    assert_eq!(cell(1).value, CellValue::Number(7.));
    assert_eq!(cell(4).value, CellValue::Number(8.));
    assert_eq!(cell(5).formula.as_deref(), Some("=SUM(A1:B1)"));
}
