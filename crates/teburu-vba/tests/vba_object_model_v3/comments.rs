use super::*;

#[test]
fn comment_shape_and_note_share_text_visibility_and_lifetime() {
    let source = r#"Function Main() As String
    Dim note As Comment, box As Shape, result As String
    Set note = Sheet1.Range("B3").AddComment("Review", "Alice")
    Set box = note.Shape
    box.Width = 140
    box.Fill.ForeColor.RGB = 255
    box.Visible = True
    result = CStr(box.Type = msoComment) & "|" & CStr(note.Visible) & "|" & box.TextFrame.Text
    note.Visible = False
    box.TextFrame.Text = "Done"
    result = result & "|" & CStr(box.Visible) & "|" & note.Text & "|" & CStr(note.Shape.Width) & "|" & CStr(Sheet1.Shapes(box.Name).Fill.ForeColor.RGB)
    note.Delete
    On Error Resume Next
    Dim w As Double
    w = box.Width
    Main = result & "|" & CStr(Err.Number) & "|" & CStr(Sheet1.Shapes.Count)
End Function"#;
    let (value, _) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "True|True|Review|False|Done|140|255|9|0");
}

#[test]
fn covered_cells_reject_entire_value_and_formula_batches() {
    let mut book = MemoryWorkbook::new("Book");
    let start = CellAddr::parse_a1("A1").unwrap();
    let area = RangeRef::parse_a1("B2:C2").unwrap();
    book.set_merge("Sheet1", area, Some(false)).unwrap();
    assert!(
        book.set_range_values(
            "Sheet1",
            start,
            &[
                vec![CellValue::Number(1.0); 3],
                vec![CellValue::Number(2.0); 3]
            ]
        )
        .is_err()
    );
    assert!(
        book.set_range_formulas(
            "Sheet1",
            start,
            &[vec!["=1".into(); 3], vec!["=2".into(); 3]]
        )
        .is_err()
    );
    assert!(book.cell("Sheet1", start).unwrap().is_none());
    assert!(book.cell("Sheet1", area.top_left()).unwrap().is_none());
    assert!(
        book.sort_range(
            "Sheet1",
            area,
            &[teburu_vba::SortKeySpec {
                column_offset: 0,
                ascending: true,
                match_case: false
            }],
            false
        )
        .is_err()
    );
}

#[test]
fn comment_shape_rejects_invalid_text_without_changing_the_note() {
    let mut book = MemoryWorkbook::new("Book");
    let cell = CellAddr::parse_a1("C1").unwrap();
    let note = teburu_vba::CommentInfo {
        text: "ok".into(),
        author: "A".into(),
        visible: true,
    };
    book.set_comment("Sheet1", cell, &note).unwrap();
    let name = book.comment_shape_name("Sheet1", cell).unwrap().unwrap();
    let mut shape = book.shape("Sheet1", &name).unwrap().unwrap();
    shape.text = "x".repeat(32768);
    assert!(book.update_shape("Sheet1", &shape).is_err());
    assert_eq!(book.comment("Sheet1", cell).unwrap(), Some(note));
    book.delete_shape("Sheet1", &name).unwrap();
    assert!(book.comment_cells("Sheet1").unwrap().is_empty());
}

#[test]
fn line_styles_and_arrowheads_are_live_and_independent() {
    let source = r#"Function Main() As String
    Dim s As Shape
    Set s = Sheet1.Shapes.AddShape(1,0,0,10,20)
    s.Line.Style = msoLineThickThin
    s.Line.DashStyle = msoLineLongDashDot
    s.Line.BeginArrowheadStyle = msoArrowheadTriangle
    s.Line.BeginArrowheadLength = msoArrowheadShort
    s.Line.BeginArrowheadWidth = msoArrowheadWide
    s.Line.EndArrowheadStyle = msoArrowheadDiamond
    s.Line.EndArrowheadLength = msoArrowheadLong
    s.Line.EndArrowheadWidth = msoArrowheadNarrow
    Set s = Sheet1.Shapes(1)
    Main = s.Line.Style & "|" & s.Line.DashStyle & "|" & s.Line.BeginArrowheadStyle & "|" & s.Line.BeginArrowheadLength & "|" & s.Line.BeginArrowheadWidth & "|" & s.Line.EndArrowheadStyle & "|" & s.Line.EndArrowheadLength & "|" & s.Line.EndArrowheadWidth
End Function"#;
    let (value, _) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "4|8|2|1|3|5|3|1");
}

#[test]
fn patterned_fill_retains_colors_and_resets_to_solid() {
    let source = r#"Function Main() As String
    Dim s As Shape
    Set s = Sheet1.Shapes.AddShape(1,0,0,10,20)
    s.Fill.ForeColor.RGB = 255
    s.Fill.BackColor.RGB = 7
    s.Fill.Patterned Pattern:=msoPatternDiagonalCross
    s.Line.Pattern = msoPattern5Percent
    Main = CStr(s.Fill.Type = msoFillPatterned) & "|" & s.Fill.Pattern & "|" & s.Line.Pattern
    s.Fill.Solid
    Main = Main & "|" & s.Fill.Type & "|" & s.Fill.ForeColor.RGB & "|" & s.Fill.BackColor.RGB
End Function"#;
    let (value, _) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "True|54|1|1|255|7");
}

#[test]
fn invalid_line_and_pattern_settings_leave_the_shape_unchanged() {
    for stmt in [
        "s.Line.Style = 6",
        "s.Line.DashStyle = 9",
        "s.Line.EndArrowheadWidth = 0",
        "s.Line.BeginArrowheadLength = 4",
        "s.Line.EndArrowheadStyle = msoArrowheadStyleMixed",
        "s.Fill.Patterned 55",
        "s.Line.Pattern = 0",
    ] {
        let source = format!(
            r#"Function Main() As String
    Set s = Sheet1.Shapes.AddShape(1,0,0,10,20)
    s.Line.InsetPen = msoTrue
    s.Fill.Patterned msoPattern50Percent
    On Error Resume Next
    {stmt}
    Main = Err.Number & "|" & s.Line.Parent.Name & "|" & s.Line.InsetPen & "|" & s.Fill.Pattern & "|" & s.Line.DashStyle & "|" & s.Line.EndArrowheadStyle
End Function"#
        );
        let (value, interpreter) = run_with_workbook(&source, "Main", MemoryWorkbook::new("Book1"));
        assert_eq!(text(value), "5|Shape1|-1|7|1|1", "{stmt}");
        assert_eq!(
            effect_kinds(&interpreter)
                .iter()
                .filter(|k| *k == "shape.update")
                .count(),
            2
        );
    }
}

#[test]
fn worksheet_sort_applies_only_on_request_in_priority_order() {
    let source = r#"
Function Main() As String
    Dim s As Object, first As Object, second As Object, f As Object
    Set s = Sheet1.Sort
    s.SortFields.Clear
    Set first = s.SortFields.Add(Key:=Sheet1.Range("C2"), SortOn:=xlSortOnValues, Order:=xlAscending, DataOption:=xlSortNormal)
    Set second = s.SortFields.Add2(Sheet1.Range("B2:B4"))
    first.ModifyKey Sheet1.Range("A2:A4")
    second.Order = xlDescending
    second.Priority = 1
    s.SetRange Sheet1.Range("A1:C4")
    s.Header = xlYes
    s.MatchCase = True
    s.Orientation = xlTopToBottom
    s.SortMethod = xlPinYin
    Main = Sheet1.Range("A2").Value & ":" & Sheet1.Sort.SortFields.Count & ":" & first.Priority
    For Each f In s.SortFields
        Main = Main & ":" & f.Key.Address & ":" & f.Order
    Next f
    Sheet1.Sort.Apply
    Main = Main & ":" & Sheet1.Range("A1").Value & ":" & Sheet1.Range("A2").Value & ":" & Sheet1.Range("C2").Value & ":" & Sheet1.Range("A3").Value
End Function
"#;
    let (value, interpreter) = run_with_workbook(source, "Main", sort_workbook());
    assert_eq!(
        text(value),
        "Apple:2:2:$B$2:$B$4:2:$A$2:$A$4:1:Name:Apricot:20:banana"
    );
    assert_eq!(
        effect_kinds(&interpreter)
            .iter()
            .filter(|k| *k == "range.sort")
            .count(),
        1
    );
}

#[test]
fn sort_fields_are_local_to_each_sheet_and_reindex_after_delete() {
    let source = r#"
Function Main() As String
    Dim fields As Object
    Set fields = Sheet1.Sort.SortFields
    fields.Add Sheet1.Range("A2")
    fields.Add Sheet1.Range("C2")
    fields.Item(1).Delete
    Main = Sheet1.Sort.Header & ":" & Sheet2.Sort.SortFields.Count & ":" & Sheet1.Sort.SortFields(1).Key.Address
    fields.Clear
    Main = Main & ":" & fields.Count
End Function
"#;
    let (value, _) = run_with_workbook(source, "Main", sort_workbook().with_sheet("Sheet2"));
    assert_eq!(text(value), "2:0:$C$2:0");
}

#[test]
fn invalid_sort_fields_fail_before_writing() {
    for (statement, number) in [
        ("s.Apply", 1004),
        (
            "Sheet1.ListObjects.Add 1, Sheet1.Range(\"A1:B4\"), False, xlYes\ns.SetRange Sheet1.Range(\"A1:C4\")",
            1004,
        ),
        (
            "s.SetRange Sheet1.Range(\"A1:C4\")\nSheet1.ListObjects.Add 1, Sheet1.Range(\"A1:B4\"), False, xlYes\ns.Apply",
            1004,
        ),
        (
            "For i = 1 To 64\ns.SortFields.Add Sheet1.Range(\"B2\")\nNext i",
            1004,
        ),
        ("s.SetRange Sheet2.Range(\"A1:C4\")", 1004),
        ("s.SortFields.Add Sheet2.Range(\"B2\")", 1004),
        ("s.SortFields.Add Sheet1.Range(\"A2:B2\")", 1004),
        (
            "s.SortFields.Add Sheet1.Range(\"B2\"), SortOn:=xlSortOnCellColor",
            5,
        ),
        (
            "s.SortFields.Add2 Sheet1.Range(\"B2\"), SubField:=\"Population\"",
            5,
        ),
        ("s.SortFields.Add Sheet1.Range(\"B2\"), Order:=3", 5),
        ("s.Orientation = xlLeftToRight", 5),
        ("s.Header = xlGuess", 5),
        ("f.Priority = 2", 9),
        ("s.SetRange Sheet1.Range(\"A1:A4\")\ns.Apply", 1004),
        (
            "s.SortFields.Clear\ns.SortFields.Add Sheet1.Range(\"A2\")\nf.Order = 2",
            1004,
        ),
        (
            "f.Delete\ns.SetRange Sheet1.Range(\"A1:C4\")\ns.Apply",
            1004,
        ),
    ] {
        let source = format!(
            "Sub Main()\nDim s As Object, f As Object\nSet s = Sheet1.Sort\nSet f = s.SortFields.Add(Sheet1.Range(\"B2\"))\n{statement}\nEnd Sub\n"
        );
        let mut interpreter = object_interpreter(&source);
        interpreter.set_workbook_host(Box::new(sort_workbook().with_sheet("Sheet2")));
        let error = interpreter.run("Main", &[]).unwrap_err();
        assert_eq!(error.vba_number(), Some(number), "{statement}: {error:?}");
        assert!(!effect_kinds(&interpreter).iter().any(|k| k == "range.sort"));
    }
}
