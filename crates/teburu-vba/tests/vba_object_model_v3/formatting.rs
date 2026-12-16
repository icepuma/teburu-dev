use super::*;

#[test]
fn interior_properties_roundtrip_and_effect_log() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim r As Range\n",
        "    Set r = Sheet1.Range(\"A1\")\n",
        "    r.Interior.Color = RGB(1, 2, 3)\n",
        "    r.Interior.ColorIndex = 3\n",
        "    r.Interior.Pattern = 1\n",
        "    r.Interior.PatternColorIndex = 4\n",
        "    Main = CStr(r.Interior.Color) & \"|\" & CStr(r.Interior.ColorIndex) & \"|\" & CStr(r.Interior.Pattern) & \"|\" & CStr(r.Interior.PatternColorIndex)\n",
        "End Function\n",
    );
    let (value, interpreter) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "197121|3|1|4");
    let host = interpreter.object_model().host();
    assert_eq!(
        host.interior("Sheet1", RangeRef::parse_a1("A1").unwrap())
            .unwrap()
            .color,
        Some(197121)
    );
    assert!(effect_kinds(&interpreter).contains(&"interior.set".to_string()));
}

#[test]
fn interior_invalid_values_are_rejected() {
    for (statement, number) in [
        ("Sheet1.Range(\"A1\").Interior.ColorIndex = 0", 5),
        ("Sheet1.Range(\"A1\").Interior.Pattern = 99", 5),
        ("Sheet1.Range(\"A1\").Interior.PatternColorIndex = 57", 5),
        ("Sheet1.Range(\"A1\").Interior.Color = \"bad\"", 13),
    ] {
        let source = format!("Sub S()\n{statement}\nEnd Sub\n");
        let error = run_obj_err(&source, "S");
        assert_eq!(error.vba_number(), Some(number), "statement {statement}");
    }
}

#[test]
fn interior_multi_cell_range_applies_to_all_cells() {
    let source = concat!(
        "Sub Main()\n",
        "    Sheet1.Range(\"A1:B2\").Interior.Color = 255\n",
        "End Sub\n",
    );
    let (_, interpreter) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    let host = interpreter.object_model().host();
    for cell in ["A1", "B1", "A2", "B2"] {
        assert_eq!(
            host.interior("Sheet1", RangeRef::parse_a1(cell).unwrap())
                .unwrap()
                .color,
            Some(255),
            "cell {cell}"
        );
    }
}

#[test]
fn font_defaults_and_properties_roundtrip() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim f As Font\n",
        "    Set f = Sheet1.Range(\"A1\").Font\n",
        "    Dim defaults As String\n",
        "    defaults = f.Name & \"|\" & CStr(f.Size) & \"|\" & CStr(f.Bold) & \"|\" & CStr(f.Italic) & \"|\" & CStr(f.Underline) & \"|\" & CStr(f.Strikethrough) & \"|\" & CStr(f.Superscript) & \"|\" & CStr(f.Subscript)\n",
        "    f.Name = \"Arial\"\n",
        "    f.Size = 12.5\n",
        "    f.Bold = True\n",
        "    f.Italic = True\n",
        "    f.Underline = 2\n",
        "    f.Strikethrough = True\n",
        "    f.Color = 255\n",
        "    f.ColorIndex = 5\n",
        "    f.Superscript = True\n",
        "    f.Subscript = False\n",
        "    Main = defaults & \"#\" & f.Name & \"|\" & CStr(f.Size) & \"|\" & CStr(f.Bold) & \"|\" & CStr(f.Italic) & \"|\" & CStr(f.Underline) & \"|\" & CStr(f.Strikethrough) & \"|\" & CStr(f.Color) & \"|\" & CStr(f.ColorIndex) & \"|\" & CStr(f.Superscript) & \"|\" & CStr(f.Subscript)\n",
        "End Function\n",
    );
    let (value, interpreter) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(
        text(value),
        "Calibri|11|False|False|-4142|False|False|False#Arial|12.5|True|True|2|True|255|5|True|False"
    );
    assert_eq!(
        interpreter
            .object_model()
            .host()
            .font("Sheet1", RangeRef::parse_a1("A1").unwrap())
            .unwrap()
            .name
            .as_deref(),
        Some("Arial")
    );
    assert!(effect_kinds(&interpreter).contains(&"font.set".to_string()));
}

#[test]
fn font_invalid_values_are_rejected() {
    for (statement, number) in [
        ("Sheet1.Range(\"A1\").Font.Name = \"\"", 5),
        ("Sheet1.Range(\"A1\").Font.Size = 0", 5),
        ("Sheet1.Range(\"A1\").Font.Size = 500", 5),
        ("Sheet1.Range(\"A1\").Font.Underline = 3", 5),
        ("Sheet1.Range(\"A1\").Font.ColorIndex = 0", 5),
    ] {
        let source = format!("Sub S()\n{statement}\nEnd Sub\n");
        let error = run_obj_err(&source, "S");
        assert_eq!(error.vba_number(), Some(number), "statement {statement}");
    }
}

#[test]
fn borders_edge_properties_and_effect_log() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim b As Border\n",
        "    Set b = Sheet1.Range(\"A1\").Borders(xlEdgeBottom)\n",
        "    b.LineStyle = xlContinuous\n",
        "    b.Weight = xlMedium\n",
        "    b.Color = RGB(10, 20, 30)\n",
        "    b.ColorIndex = 7\n",
        "    Main = CStr(b.LineStyle) & \"|\" & CStr(b.Weight) & \"|\" & CStr(b.Color) & \"|\" & CStr(b.ColorIndex) & \"|\" & CStr(Sheet1.Range(\"A1\").Borders.Count)\n",
        "End Function\n",
    );
    let (value, interpreter) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "1|-4138|1971210|7|8");
    let host = interpreter.object_model().host();
    assert_eq!(
        host.border("Sheet1", RangeRef::parse_a1("A1").unwrap(), 9)
            .unwrap()
            .weight,
        Some(-4138)
    );
    assert!(effect_kinds(&interpreter).contains(&"border.set".to_string()));
}

#[test]
fn borders_direct_properties_apply_to_all_edges() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim bs As Borders\n",
        "    Set bs = Sheet1.Range(\"A1\").Borders\n",
        "    bs.LineStyle = xlDash\n",
        "    bs.Weight = xlThin\n",
        "    bs.Color = 99\n",
        "    Main = CStr(bs.Item(xlEdgeLeft).LineStyle) & \"|\" & CStr(bs.Item(xlEdgeRight).LineStyle) & \"|\" & CStr(bs.Item(xlEdgeBottom).Color) & \"|\" & CStr(bs.Item(xlEdgeTop).Weight)\n",
        "End Function\n",
    );
    let (value, _) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "2|2|99|2");
}

#[test]
fn borders_invalid_edge_style_weight_are_rejected() {
    for (statement, number) in [
        ("Sheet1.Range(\"A1\").Borders(99).LineStyle = 1", 5),
        ("Sheet1.Range(\"A1\").Borders(xlEdgeLeft).LineStyle = 99", 5),
        ("Sheet1.Range(\"A1\").Borders(xlEdgeLeft).Weight = 9", 5),
        (
            "Sheet1.Range(\"A1\").Borders(xlEdgeLeft).ColorIndex = 99",
            5,
        ),
    ] {
        let source = format!("Sub S()\n{statement}\nEnd Sub\n");
        let error = run_obj_err(&source, "S");
        assert_eq!(error.vba_number(), Some(number), "statement {statement}");
    }
}

#[test]
fn number_format_roundtrip_validation_and_clear_semantics() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim r As Range\n",
        "    Set r = Sheet1.Range(\"A1\")\n",
        "    Dim initial As String\n",
        "    initial = r.NumberFormat\n",
        "    r.Value = 1.5\n",
        "    r.NumberFormat = \"0.00\"\n",
        "    Dim set1 As String\n",
        "    set1 = r.NumberFormat\n",
        "    r.ClearContents\n",
        "    Dim afterContents As String\n",
        "    afterContents = r.NumberFormat\n",
        "    r.Clear\n",
        "    Main = initial & \"|\" & set1 & \"|\" & afterContents & \"|\" & r.NumberFormat\n",
        "End Function\n",
    );
    let (value, interpreter) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "General|0.00|0.00|General");
    assert!(
        effect_kinds(&interpreter)
            .iter()
            .any(|kind| kind == "number_format.set")
    );
}

#[test]
fn number_format_multi_cell_and_invalid_codes() {
    let source = concat!(
        "Function Main() As String\n",
        "    Sheet1.Range(\"A1:B2\").NumberFormat = \"#,##0\"\n",
        "    Main = Sheet1.Range(\"B2\").NumberFormat\n",
        "End Function\n",
    );
    let (value, _) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "#,##0");
    for statement in [
        "Sheet1.Range(\"A1\").NumberFormat = \"\"",
        "Sheet1.Range(\"A1\").NumberFormat = String(256, \"0\")",
        "Sheet1.Range(\"A1\").NumberFormat = \"0\" & vbNullChar",
    ] {
        let source = format!("Sub S()\n{statement}\nEnd Sub\n");
        let error = run_obj_err(&source, "S");
        assert_eq!(error.vba_number(), Some(5), "statement {statement}");
    }
}

#[test]
fn formatting_getters_resolve_sheet_names_case_insensitively() {
    let mut host = MemoryWorkbook::new("Book1");
    let range = RangeRef::parse_a1("A1").unwrap();
    let interior = InteriorFormat {
        color: Some(255),
        color_index: Some(3),
        pattern: Some(1),
        pattern_color_index: Some(4),
    };
    let font = FontFormat {
        name: Some("Arial".to_string()),
        ..FontFormat::default_style()
    };
    let border = BorderFormat {
        line_style: Some(1),
        weight: Some(2),
        color: Some(0),
        color_index: Some(-4105),
    };
    host.set_interior("Sheet1", range, &interior).unwrap();
    host.set_font("Sheet1", range, &font).unwrap();
    host.set_border("Sheet1", range, 9, &border).unwrap();
    host.set_number_format("Sheet1", range, "#,##0").unwrap();

    assert_eq!(host.interior("sheet1", range).unwrap(), interior);
    assert_eq!(host.font("sheet1", range).unwrap(), font);
    assert_eq!(host.border("sheet1", range, 9).unwrap(), border);
    assert_eq!(host.number_format("sheet1", range).unwrap(), "#,##0");
}

#[test]
fn validation_rule_roundtrip_and_delete() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim v As Validation\n",
        "    Set v = Sheet1.Range(\"A1:A3\").Validation\n",
        "    Dim initial As Long\n",
        "    initial = v.Type\n",
        "    v.Type = 3\n",
        "    v.Operator = 1\n",
        "    v.Formula1 = \"=A,B\"\n",
        "    v.Formula2 = \"=2\"\n",
        "    v.IgnoreBlank = False\n",
        "    v.InCellDropdown = False\n",
        "    v.InputTitle = \"Pick\"\n",
        "    v.InputMessage = \"Choose one\"\n",
        "    v.ErrorTitle = \"Bad\"\n",
        "    v.ErrorMessage = \"Try again\"\n",
        "    v.ShowInput = False\n",
        "    v.ShowError = False\n",
        "    v.ErrorStyle = 2\n",
        "    Dim out As String\n",
        "    out = CStr(initial) & \"|\" & CStr(v.Type) & \"|\" & v.Formula1 & \"|\" & v.Formula2 & \"|\" & CStr(v.IgnoreBlank) & \"|\" & CStr(v.InCellDropdown) & \"|\" & v.InputTitle & \"|\" & v.InputMessage & \"|\" & v.ErrorTitle & \"|\" & v.ErrorMessage & \"|\" & CStr(v.ShowInput) & \"|\" & CStr(v.ShowError) & \"|\" & CStr(v.ErrorStyle) & \"|\" & CStr(v.Count)\n",
        "    v.Delete\n",
        "    Main = out & \"#\" & CStr(v.Type) & \"|\" & CStr(v.Count)\n",
        "End Function\n",
    );
    let (value, interpreter) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(
        text(value),
        "0|3|=A,B|=2|False|False|Pick|Choose one|Bad|Try again|False|False|2|1#0|0"
    );
    let kinds = effect_kinds(&interpreter);
    assert!(kinds.contains(&"validation.set".to_string()));
    assert!(kinds.contains(&"validation.delete".to_string()));
}

#[test]
fn validation_multiple_ranges_are_independent() {
    let source = concat!(
        "Function Main() As String\n",
        "    Sheet1.Range(\"A1\").Validation.Type = 1\n",
        "    Sheet1.Range(\"A1\").Validation.Formula1 = \"1\"\n",
        "    Sheet1.Range(\"A2\").Validation.Type = 2\n",
        "    Sheet1.Range(\"A2\").Validation.Formula1 = \"0.5\"\n",
        "    Main = CStr(Sheet1.Range(\"A1\").Validation.Type) & \"|\" & Sheet1.Range(\"A1\").Validation.Formula1 & \"|\" & CStr(Sheet1.Range(\"A2\").Validation.Type) & \"|\" & Sheet1.Range(\"A2\").Validation.Formula1\n",
        "End Function\n",
    );
    let (value, _) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "1|1|2|0.5");
}

#[test]
fn validation_invalid_type_operator_and_style_are_rejected() {
    for (statement, number) in [
        ("Sheet1.Range(\"A1\").Validation.Type = 99", 5),
        ("Sheet1.Range(\"A1\").Validation.Type = -1", 5),
        ("Sheet1.Range(\"A1\").Validation.Operator = 0", 5),
        ("Sheet1.Range(\"A1\").Validation.Operator = 9", 5),
        ("Sheet1.Range(\"A1\").Validation.ErrorStyle = 4", 5),
    ] {
        let source = format!("Sub S()\n{statement}\nEnd Sub\n");
        let error = run_obj_err(&source, "S");
        assert_eq!(error.vba_number(), Some(number), "statement {statement}");
    }
}

#[test]
fn conditional_formatting_cell_value_rule_roundtrip() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim fc As FormatCondition\n",
        "    Set fc = Sheet1.Range(\"A1:A5\").FormatConditions.Add(xlCellValue, xlGreater, \"50\")\n",
        "    Dim added As String\n",
        "    added = CStr(Sheet1.Range(\"A1:A5\").FormatConditions.Count) & \"|\" & CStr(fc.Type) & \"|\" & CStr(fc.Operator) & \"|\" & fc.Formula1 & \"|\" & CStr(fc.Enabled) & \"|\" & CStr(fc.Priority) & \"|\" & CStr(fc.StopIfTrue)\n",
        "    fc.Formula2 = \"100\"\n",
        "    fc.Enabled = False\n",
        "    fc.StopIfTrue = True\n",
        "    fc.Priority = 5\n",
        "    fc.NumberFormat = \"0.0%\"\n",
        "    fc.Interior.Color = 255\n",
        "    fc.Font.Bold = True\n",
        "    fc.Font.Color = 7\n",
        "    Main = added & \"#\" & fc.Formula2 & \"|\" & CStr(fc.Enabled) & \"|\" & CStr(fc.Priority) & \"|\" & CStr(fc.StopIfTrue) & \"|\" & fc.NumberFormat & \"|\" & CStr(fc.Interior.Color) & \"|\" & CStr(fc.Font.Bold) & \"|\" & CStr(fc.Font.Color)\n",
        "End Function\n",
    );
    let (value, interpreter) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(
        text(value),
        "1|1|5|50|True|1|False#100|False|5|True|0.0%|255|True|7"
    );
    let host = interpreter.object_model().host();
    let rules = host
        .format_conditions("Sheet1", RangeRef::parse_a1("A1:A5").unwrap())
        .unwrap();
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].interior.as_ref().unwrap().color, Some(255));
    assert_eq!(rules[0].font.as_ref().unwrap().bold, Some(true));
    assert!(
        effect_kinds(&interpreter)
            .iter()
            .any(|kind| kind == "format_conditions.set")
    );
}
