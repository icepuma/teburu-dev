use super::*;

#[test]
fn shapes_add_read_update_and_text_frame_roundtrip() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim ws As Worksheet\n",
        "    Set ws = Sheet1\n",
        "    Dim s As Shape\n",
        "    Set s = ws.Shapes.AddShape(msoAutoShape, 10, 20, 100, 50)\n",
        "    Dim added As String\n",
        "    added = s.Name & \"|\" & CStr(ws.Shapes.Count) & \"|\" & CStr(s.Type) & \"|\" & CStr(s.Left) & \"|\" & CStr(s.Top) & \"|\" & CStr(s.Width) & \"|\" & CStr(s.Height) & \"|\" & CStr(s.Visible) & \"|\" & CStr(s.ZOrderPosition)\n",
        "    s.Left = 15\n",
        "    s.Top = 25\n",
        "    s.Width = 120\n",
        "    s.Height = 60\n",
        "    s.Visible = False\n",
        "    s.AlternativeText = \"alt\"\n",
        "    s.Title = \"Title\"\n",
        "    s.TextFrame.Text = \"hello\"\n",
        "    Dim text1 As String\n",
        "    text1 = s.TextFrame.Characters.Text\n",
        "    s.TextFrame.Characters.Text = \"bye\"\n",
        "    Main = added & \"#\" & CStr(s.Left) & \"|\" & CStr(s.Top) & \"|\" & CStr(s.Width) & \"|\" & CStr(s.Height) & \"|\" & CStr(s.Visible) & \"|\" & s.AlternativeText & \"|\" & s.Title & \"|\" & text1 & \"|\" & s.TextFrame.Text & \"|\" & ws.Shapes(1).Name\n",
        "End Function\n",
    );
    let (value, interpreter) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(
        text(value),
        "Shape1|1|1|10|20|100|50|True|1#15|25|120|60|False|alt|Title|hello|bye|Shape1"
    );
    let kinds = effect_kinds(&interpreter);
    assert!(kinds.contains(&"shape.add".to_string()));
    assert!(kinds.contains(&"shape.update".to_string()));
}

#[test]
fn shapes_delete_lookup_and_invalid_values() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim ws As Worksheet\n",
        "    Set ws = Sheet1\n",
        "    Dim s1 As Shape, s2 As Shape\n",
        "    Set s1 = ws.Shapes.AddShape(1, 0, 0, 10, 10)\n",
        "    Set s2 = ws.Shapes.AddShape(17, 5, 5, 20, 20)\n",
        "    Dim name1 As String\n",
        "    name1 = ws.Shapes(\"Shape2\").Name & \"|\" & CStr(ws.Shapes.Count)\n",
        "    s1.Delete\n",
        "    Main = name1 & \"|\" & CStr(ws.Shapes.Count) & \"|\" & ws.Shapes(1).Name\n",
        "End Function\n",
    );
    let (value, interpreter) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "Shape2|2|1|Shape2");
    assert!(effect_kinds(&interpreter).contains(&"shape.delete".to_string()));
    for (statement, number) in [
        ("Set s = Sheet1.Shapes.AddShape(1, 0, 0, -1, 10)", 5),
        (
            "Set s = Sheet1.Shapes.AddShape(1, 0, 0, 10, 10)\ns.Left = \"bad\"",
            13,
        ),
        ("Set s = Sheet1.Shapes(\"Missing\")", 9),
        (
            "Set s = Sheet1.Shapes.AddShape(1, 0, 0, 10, 10)\ns.Height = -5",
            5,
        ),
    ] {
        let source = format!("Sub S()\nDim s As Shape\n{statement}\nEnd Sub\n");
        let error = run_obj_err(&source, "S");
        assert_eq!(error.vba_number(), Some(number), "statement {statement}");
    }
}

#[test]
fn shapes_unsupported_members_fail_closed_with_typed_diagnostic() {
    let source = concat!(
        "Sub S()\n",
        "    Dim s As Shape\n",
        "    Set s = Sheet1.Shapes.AddShape(1, 0, 0, 10, 10)\n",
        "    Set x = s.Nodes\n",
        "End Sub\n",
    );
    let error = run_obj_err(source, "S");
    assert_eq!(error.code(), "vba.object.unsupported_member");
}

#[test]
fn chart_objects_add_properties_and_delete_roundtrip() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim co As ChartObject\n",
        "    Set co = Sheet1.ChartObjects.Add(10, 20, 300, 200)\n",
        "    Dim added As String\n",
        "    added = co.Name & \"|\" & CStr(Sheet1.ChartObjects.Count) & \"|\" & CStr(co.Left) & \"|\" & CStr(co.Top) & \"|\" & CStr(co.Width) & \"|\" & CStr(co.Height) & \"|\" & CStr(co.Visible)\n",
        "    co.Left = 12\n",
        "    co.Visible = False\n",
        "    Dim ch As Chart\n",
        "    Set ch = co.Chart\n",
        "    ch.ChartType = xlLine\n",
        "    ch.HasTitle = True\n",
        "    ch.ChartTitle.Text = \"Sales\"\n",
        "    Dim after As String\n",
        "    after = CStr(ch.ChartType) & \"|\" & CStr(ch.HasTitle) & \"|\" & ch.ChartTitle.Text & \"|\" & ch.Title & \"|\" & CStr(ch.Left) & \"|\" & CStr(ch.Visible) & \"|\" & CStr(ch.SeriesCollection)\n",
        "    Dim name2 As String\n",
        "    name2 = Sheet1.ChartObjects(1).Name\n",
        "    co.Delete\n",
        "    Main = added & \"#\" & after & \"#\" & name2 & \"|\" & CStr(Sheet1.ChartObjects.Count)\n",
        "End Function\n",
    );
    let (value, interpreter) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(
        text(value),
        "Chart 1|1|10|20|300|200|True#4|True|Sales|Sales|12|False|0#Chart 1|0"
    );
    let kinds = effect_kinds(&interpreter);
    assert!(kinds.contains(&"chart.add".to_string()));
    assert!(kinds.contains(&"chart.update".to_string()));
    assert!(kinds.contains(&"chart.delete".to_string()));
}

#[test]
fn chart_objects_invalid_and_unsupported_fail_typed() {
    for (statement, number) in [
        ("Set co = Sheet1.ChartObjects.Add(0, 0, -1, 10)", 5),
        (
            "Set co = Sheet1.ChartObjects.Add(0, 0, 10, 10)\nco.Left = \"bad\"",
            13,
        ),
        ("Set co = Sheet1.ChartObjects(\"Missing\")", 9),
    ] {
        let source = format!("Sub S()\nDim co As ChartObject\n{statement}\nEnd Sub\n");
        let error = run_obj_err(&source, "S");
        assert_eq!(error.vba_number(), Some(number), "statement {statement}");
    }
    let source = concat!(
        "Sub S()\n",
        "    Dim co As ChartObject\n",
        "    Set co = Sheet1.ChartObjects.Add(0, 0, 10, 10)\n",
        "    co.Chart.Export \"x.png\"\n",
        "End Sub\n",
    );
    let error = run_obj_err(source, "S");
    assert_eq!(error.code(), "vba.object.unsupported_member");
}

#[test]
fn chart_title_creation_and_has_title_flag() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim co As ChartObject\n",
        "    Set co = Sheet1.ChartObjects.Add(0, 0, 100, 100)\n",
        "    Dim ch As Chart\n",
        "    Set ch = co.Chart\n",
        "    Dim initial As Boolean\n",
        "    initial = ch.HasTitle\n",
        "    ch.ChartTitle.Text = \"Q1\"\n",
        "    Main = CStr(initial) & \"|\" & CStr(ch.HasTitle) & \"|\" & ch.ChartTitle.Text\n",
        "End Function\n",
    );
    let (value, _) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "False|True|Q1");
}

#[test]
fn core_and_document_hosts_fail_closed_for_v3_metadata() {
    let range = RangeRef::parse_a1("A1").unwrap();
    let addr = CellAddr::parse_a1("A1").unwrap();

    let mut core = empty_core_host();
    assert_eq!(
        core.set_interior(
            "Sheet1",
            range,
            &teburu_vba::object_model::InteriorFormat {
                color: Some(1),
                ..Default::default()
            },
        )
        .unwrap_err()
        .code(),
        "vba.object.unrepresentable"
    );
    assert_eq!(
        core.set_number_format("Sheet1", range, "0.00")
            .unwrap_err()
            .code(),
        "vba.object.unrepresentable"
    );
    assert_eq!(
        core.set_validation(
            "Sheet1",
            range,
            &teburu_vba::object_model::ValidationRule::default(),
        )
        .unwrap_err()
        .code(),
        "vba.object.unrepresentable"
    );
    assert_eq!(
        core.set_comment(
            "Sheet1",
            addr,
            &teburu_vba::object_model::CommentInfo {
                text: "x".to_string(),
                author: "a".to_string(),
                visible: false,
            },
        )
        .unwrap_err()
        .code(),
        "vba.object.unrepresentable"
    );
    assert_eq!(
        core.set_sheet_protection(
            "Sheet1",
            &teburu_vba::object_model::SheetProtection::default(),
        )
        .unwrap_err()
        .code(),
        "vba.object.unrepresentable"
    );
    assert_eq!(
        core.add_shape("Sheet1", &teburu_vba::object_model::ShapeInfo::new("S", 1))
            .unwrap_err()
            .code(),
        "vba.object.unrepresentable"
    );
    assert_eq!(
        core.add_chart("Sheet1", &teburu_vba::object_model::ChartInfo::new("C"))
            .unwrap_err()
            .code(),
        "vba.object.unrepresentable"
    );
    assert_eq!(
        core.sort_range(
            "Sheet1",
            range,
            &[teburu_vba::object_model::SortKeySpec {
                column_offset: 0,
                ascending: true,
                match_case: false,
            }],
            false,
        )
        .unwrap_err()
        .code(),
        "vba.object.unrepresentable"
    );
    assert_eq!(
        core.set_auto_filter("Sheet1", None).unwrap_err().code(),
        "vba.object.unrepresentable"
    );
    assert_eq!(
        core.set_document_property("Title", "x").unwrap_err().code(),
        "vba.object.unrepresentable"
    );
    assert_eq!(
        core.set_window(0, &teburu_vba::object_model::WindowInfo::default())
            .unwrap_err()
            .code(),
        "vba.object.unrepresentable"
    );

    let mut document = document_host();
    assert_eq!(
        document
            .set_interior(
                "Sheet1",
                range,
                &teburu_vba::object_model::InteriorFormat::default()
            )
            .unwrap_err()
            .code(),
        "vba.object.unrepresentable"
    );
    assert_eq!(
        document
            .set_workbook_protection(&teburu_vba::object_model::WorkbookProtection::default())
            .unwrap_err()
            .code(),
        "vba.object.unrepresentable"
    );
    // Existing representable cell edits still flow through the document API.
    document
        .set_range_values("Sheet1", addr, &[vec![CellValue::Number(7.0)]])
        .expect("cell edit");
    assert_eq!(
        document.cell("Sheet1", addr).unwrap().unwrap().value,
        CellValue::Number(7.0)
    );
}

#[test]
fn v3_metadata_mutations_via_vba_fail_closed_on_core_host() {
    let source = concat!(
        "Sub S()\n",
        "    Sheet1.Range(\"A1\").Interior.Color = 255\n",
        "End Sub\n",
    );
    let mut interpreter = object_interpreter(source);
    interpreter.set_workbook_host(Box::new(empty_core_host()));
    let error = interpreter.run("S", &[]).unwrap_err();
    assert_eq!(error.code(), "vba.object.unrepresentable");
    let source = concat!(
        "Sub S()\n",
        "    Sheet1.Shapes.AddShape(1, 0, 0, 10, 10)\n",
        "End Sub\n",
    );
    let mut interpreter = object_interpreter(source);
    interpreter.set_workbook_host(Box::new(document_host()));
    let error = interpreter.run("S", &[]).unwrap_err();
    assert_eq!(error.code(), "vba.object.unrepresentable");
}

#[test]
fn memory_host_effect_records_and_metadata_snapshot_roundtrip() {
    let source = concat!(
        "Sub Main()\n",
        "    Sheet1.Range(\"A1\").Interior.Color = 255\n",
        "    Sheet1.Range(\"A1\").NumberFormat = \"0.00\"\n",
        "    Sheet1.Range(\"A1\").AddComment \"hi\", \"Me\"\n",
        "    Sheet1.Shapes.AddShape(1, 0, 0, 10, 10)\n",
        "End Sub\n",
    );
    let (_, interpreter) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    let host = interpreter.object_model().host().clone_box();
    let effects = host.effects();
    assert!(effects.len() >= 4);
    assert!(effects.iter().any(|effect| effect.kind == "interior.set"));
    assert!(effects.iter().any(|effect| effect.kind == "shape.add"));
    assert_eq!(
        host.interior("Sheet1", RangeRef::parse_a1("A1").unwrap())
            .unwrap()
            .color,
        Some(255)
    );
    assert!(
        host.comment("Sheet1", CellAddr::parse_a1("A1").unwrap())
            .unwrap()
            .is_some()
    );
}
