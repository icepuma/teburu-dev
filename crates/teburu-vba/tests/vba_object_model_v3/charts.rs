use super::*;

#[test]
fn chart_source_rejects_bad_ranges_and_preserves_the_previous_binding() {
    let source = r#"Function Main() As Long
    Dim co As ChartObject
    Set co = Sheet1.ChartObjects.Add(0,0,50,50)
    co.Chart.SetSourceData Sheet1.Range("A1:C2")
    On Error Resume Next
    co.Chart.SetSourceData Sheet1.Range("B1:C3"), 99
    Main = Err.Number
End Function"#;
    let (value, engine) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(value, Value::Long(5));
    let chart = &engine.object_model().host().charts("Sheet1").unwrap()[0];
    assert_eq!(chart.series_count, 2);
    assert_eq!(chart.source.as_ref().unwrap().1.to_string(), "A1:C2");
    for (arg, number) in [("42", 13), ("Sheet1.Range(\"A1:A300\"), xlRows", 1004)] {
        let code = format!(
            "Sub S()\nDim co As ChartObject\nSet co = Sheet1.ChartObjects.Add(0,0,50,50)\nco.Chart.SetSourceData {arg}\nEnd Sub"
        );
        assert_eq!(run_obj_err(&code, "S").vba_number(), Some(number));
    }
}

#[test]
fn shape_ranges_preserve_selector_order_and_share_live_paint() {
    let source = r#"Function Main() As String
    Dim s As Shape, group As ShapeRange
    Set s = Sheet1.Shapes.AddShape(1, 0, 0, 3, 5)
    Set s = Sheet1.Shapes.AddShape(1, 0, 0, 3, 5)
    Set group = Sheet1.Shapes.Range(Array("shape2", 1))
    Main = group.Count
    For Each s In group
        Main = Main & "|" & s.Name
    Next s
    Set s = group.Item(1)
    s.Fill.Solid
    s.Fill.ForeColor.RGB = RGB(1,2,3)
    s.Fill.BackColor.RGB = 7
    s.Fill.Transparency = 0.5
    s.Line.Visible = msoFalse
    s.Line.Weight = 3
    s.Line.ForeColor.RGB = 255
    Set s = Sheet1.Shapes.Range(2).Item("Shape2")
    Main = Main & "|" & s.Fill.ForeColor.RGB & "|" & s.Fill.BackColor.RGB & "|" & s.Fill.Transparency
    Main = Main & "|" & s.Line.ForeColor.RGB & "|" & s.Line.Visible & "|" & s.Line.Weight
    Main = Main & "|" & Sheet1.Shapes.Range("Shape1").Count
End Function"#;
    let (value, _) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "2|Shape2|Shape1|197121|7|0.5|255|0|3|1");
}

#[test]
fn invalid_paint_and_shape_indices_do_not_mutate_existing_records() {
    for (stmt, number) in [
        ("s.Line.Weight = -1", 5),
        ("s.Fill.Transparency = 1.1", 5),
        ("s.Line.ForeColor.RGB = -1", 5),
        ("s.Fill.BackColor.RGB = 16777216", 5),
        ("Set x = Sheet1.Shapes.Range(Array(1,2))", 9),
        ("Set x = Sheet1.Shapes.Range(0)", 9),
        ("Set x = Sheet1.Shapes.Range(1,1)", 450),
    ] {
        let source = format!(
            "Function Main() As String\nSet s = Sheet1.Shapes.AddShape(1,0,0,5,5)\nOn Error Resume Next\n{stmt}\nMain = Err.Number & \"|\" & s.Line.Weight & \"|\" & s.Fill.Transparency & \"|\" & s.Line.ForeColor.RGB & \"|\" & Sheet1.Shapes.Count\nEnd Function"
        );
        let (value, _) = run_with_workbook(&source, "Main", MemoryWorkbook::new("Book1"));
        assert_eq!(text(value), format!("{number}|1|0|0|1"), "{stmt}");
    }
}

#[test]
fn name_edits_are_atomic_and_qualified_by_scope() {
    let source = r#"Function Main() As String
    Dim local As Name
    ThisWorkbook.Names.Add "Rate", "=1"
    Sheet1.Names.Add "Rate", "=2"
    Set local = Sheet2.Names.Add("Rate", "=3", False)
    local.RefersTo = "=4"
    On Error Resume Next
    local.RefersTo = ""
    Main = (Err.Number <> 0) & "|" & local.Visible & "|" & local.WorksheetIndex
    On Error GoTo 0
    Main = Main & "|" & ThisWorkbook.Names("Sheet2!Rate").RefersTo & "|" & Sheet1.Names.Count
    Sheet1.Names("Rate").Delete
    Main = Main & "|" & ThisWorkbook.Names.Count & "|" & ThisWorkbook.Names("Rate").RefersTo & "|" & local.RefersTo
End Function"#;
    let (value, _) = run_with_workbook(
        source,
        "Main",
        MemoryWorkbook::new("Book1").with_sheet("Sheet2"),
    );
    assert_eq!(text(value), "True|False|2|=4|1|2|=1|=4");
}

#[test]
fn empty_shapes_range_rejects_the_first_index() {
    assert_eq!(
        run_obj_err(
            "Sub Main()\nSet x = Sheet1.Shapes.Range(1)\nEnd Sub",
            "Main"
        )
        .vba_number(),
        Some(9)
    );
}

#[test]
fn table_totals_calculation_round_trips_by_column() {
    let source = r#"Function Main() As String
    Dim lo As ListObject, qty As ListColumn, result As String
    Set lo = Sheet1.ListObjects.Add(1, Sheet1.Range("A1:B4"), False, xlYes)
    Set qty = lo.ListColumns(2)
    result = CStr(qty.TotalsCalculation)
    Dim kind As Variant
    For Each kind In Array(xlTotalsCalculationSum, xlTotalsCalculationAverage, xlTotalsCalculationCount, xlTotalsCalculationCountNums, xlTotalsCalculationMin, xlTotalsCalculationMax, xlTotalsCalculationStdDev, xlTotalsCalculationVar, xlTotalsCalculationCustom, xlTotalsCalculationNone)
        qty.TotalsCalculation = kind
        result = result & CStr(lo.ListColumns(2).TotalsCalculation)
    Next kind
    lo.ShowTotals = True
    qty.TotalsCalculation = xlTotalsCalculationSum
    On Error Resume Next
    qty.TotalsCalculation = -1
    Main = result & "|" & CStr(Err.Number) & "|" & CStr(qty.TotalsCalculation) & "|" & CStr(lo.ListColumns(1).TotalsCalculation)
End Function"#;
    let (value, interpreter) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "01234567890|1004|1|0");
    assert_eq!(
        effect_kinds(&interpreter)
            .iter()
            .filter(|k| *k == "table.update")
            .count(),
        12
    );
}

#[test]
fn merge_across_tracks_each_row_and_preserves_anchors() {
    let source = r#"Function Main() As String
    Dim area As Range, result As String
    Set area = Sheet1.Range("A1:C2")
    Sheet1.Range("A1").Value = 7
    Sheet1.Range("A2").Value = 9
    area.Merge Across:=True
    result = Sheet1.Range("C2").MergeArea.Address & "|" & CStr(area.MergeCells)
    Sheet1.Range("B1").UnMerge
    result = result & "|" & CStr(IsNull(area.MergeCells)) & "|" & Sheet1.Range("C1").MergeArea.Address & "|" & Sheet1.Range("A1").MergeArea.Address
    area.MergeCells = False
    result = result & "|" & CStr(area.MergeCells) & "|" & CStr(Sheet1.Range("A2").Value)
    Sheet1.Range("A1:C1").MergeCells = True
    Main = result & "|" & Sheet1.Range("B1").MergeArea.Address & "|" & CStr(Sheet1.Range("A1").Value)
End Function"#;
    let (value, _) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(
        text(value),
        "$A$2:$C$2|True|True|$C$1|$A$1|False|9|$A$1:$C$1|7"
    );
}

#[test]
fn merge_rejects_data_loss_overlaps_and_writes_to_covered_cells() {
    let source = r#"Function Main() As String
    Dim result As String
    On Error Resume Next
    Sheet1.Range("B2").Formula = "=1+2"
    Sheet1.Range("A1:B2").Merge True
    result = CStr(Err.Number) & "|" & CStr(Sheet1.Range("A1").MergeCells) & "|" & Sheet1.Range("B2").Formula
    Err.Clear
    Sheet1.Range("A1:B1").Merge
    Sheet1.Range("B1:C1").Merge
    result = result & "|" & CStr(Err.Number)
    Err.Clear
    Sheet1.Range("B1").Value = 4
    Main = result & "|" & CStr(Err.Number) & "|" & Sheet1.Range("B1").MergeArea.Address
End Function"#;
    let (value, interpreter) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "1004|False|=1+2|1004|1004|$A$1:$B$1");
    assert_eq!(
        effect_kinds(&interpreter)
            .iter()
            .filter(|k| *k == "range.merge")
            .count(),
        1
    );
}

#[test]
fn merge_requires_a_host_that_preserves_merged_areas() {
    let mut interpreter = object_interpreter("Sub S()\nSheet1.Range(\"A1:B2\").Merge\nEnd Sub\n");
    interpreter.set_workbook_host(Box::new(empty_core_host()));
    assert_eq!(
        interpreter.run("S", &[]).unwrap_err().code(),
        "vba.object.unrepresentable"
    );
    interpreter.set_workbook_host(Box::new(document_host()));
    assert_eq!(
        interpreter.run("S", &[]).unwrap_err().code(),
        "vba.object.unrepresentable"
    );
}
