use super::*;

#[test]
fn host_error_unrepresentable_code_is_stable() {
    assert_eq!(
        HostError::Unrepresentable("x".to_string()).code(),
        "vba.object.unrepresentable"
    );
    assert!(
        HostError::Unrepresentable("x".to_string())
            .to_string()
            .contains("unrepresentable")
    );
}

#[test]
fn range_clear_removes_in_memory_formats_only_on_clear() {
    let source = concat!(
        "Function Main() As String\n",
        "    Sheet1.Range(\"A1\").Interior.Color = 255\n",
        "    Sheet1.Range(\"A1\").Font.Bold = True\n",
        "    Sheet1.Range(\"A1\").NumberFormat = \"0.00\"\n",
        "    Dim r As Range\n",
        "    Set r = Sheet1.Range(\"A1\")\n",
        "    r.ClearContents\n",
        "    Dim kept As String\n",
        "    kept = CStr(r.Interior.Color) & \"|\" & CStr(r.Font.Bold) & \"|\" & r.NumberFormat\n",
        "    r.Clear\n",
        "    Main = kept & \"#\" & CStr(r.Interior.Color) & \"|\" & CStr(r.Font.Bold) & \"|\" & r.NumberFormat\n",
        "End Function\n",
    );
    let (value, _) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "255|True|0.00#0|False|General");
}

#[test]
fn validation_and_cf_clear_semantics_on_memory_host() {
    let source = concat!(
        "Function Main() As String\n",
        "    Sheet1.Range(\"A1\").Validation.Type = 1\n",
        "    Sheet1.Range(\"A1\").Validation.Formula1 = \"1\"\n",
        "    Sheet1.Range(\"A1\").FormatConditions.Add(1, 3, \"1\")\n",
        "    Sheet1.Range(\"A1\").Clear\n",
        "    Main = CStr(Sheet1.Range(\"A1\").Validation.Type) & \"|\" & CStr(Sheet1.Range(\"A1\").FormatConditions.Count)\n",
        "End Function\n",
    );
    let (value, _) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    // Clear removes cell content/formats; validation and CF range metadata remain
    // independent in the in-memory host model.
    assert_eq!(text(value), "1|1");
}

#[test]
fn sandbox_blocked_application_members_emit_typed_denials() {
    let cases = [
        ("Application.Quit", "vba.sandbox.quit_blocked"),
        (
            "Application.SendKeys \"x\"",
            "vba.sandbox.ui_automation_blocked",
        ),
        (
            "Application.AppActivate \"x\"",
            "vba.sandbox.ui_automation_blocked",
        ),
        ("Application.Shell \"cmd\"", "vba.sandbox.shell_blocked"),
        (
            "Application.ExecuteExcel4Macro \"=1\"",
            "vba.sandbox.os_platform_blocked",
        ),
        (
            "Application.DDEInitiate \"a\", \"b\"",
            "vba.sandbox.com_blocked",
        ),
    ];
    for (statement, code) in cases {
        let source = format!("Sub S()\n{statement}\nEnd Sub\n");
        let error = run_obj_err(&source, "S");
        assert_eq!(error.code(), code, "statement {statement}");
        assert!(
            !error.to_string().is_empty(),
            "missing detail for {statement}"
        );
    }
    let source = concat!(
        "Sub S()\n",
        "    Dim x\n",
        "    Set x = Application.CommandBars\n",
        "End Sub\n",
    );
    let error = run_obj_err(source, "S");
    assert_eq!(error.code(), "vba.sandbox.ui_automation_blocked");
}

#[test]
fn worksheet_workbook_and_range_print_export_fail_closed_with_precise_codes() {
    let cases = [
        ("Sheet1.PrintOut", "vba.object.print_unsupported"),
        (
            "Sheet1.ExportAsFixedFormat 0, \"out.pdf\"",
            "vba.object.export_unsupported",
        ),
        ("Range(\"A1\").PrintOut", "vba.object.print_unsupported"),
        (
            "Range(\"A1\").ExportAsFixedFormat 0, \"out.pdf\"",
            "vba.object.export_unsupported",
        ),
        (
            "ThisWorkbook.ExportAsFixedFormat 0, \"out.pdf\"",
            "vba.object.export_unsupported",
        ),
    ];
    for (statement, code) in cases {
        let source = format!("Sub S()\n{statement}\nEnd Sub\n");
        let error = run_obj_err(&source, "S");
        assert_eq!(error.code(), code, "statement {statement}");
        let text = error.to_string().to_lowercase();
        assert!(
            text.contains("headless") || text.contains("host ui"),
            "detail not precise for {statement}: {error}"
        );
    }
}

#[test]
fn cell_protection_flags_are_independent_and_mixed_ranges_return_null() {
    let source = r#"Function Main() As String
    Dim r As Range, a As Range
    Set r = Sheet1.Range("A1:B2")
    Set a = Sheet1.Range("A1")
    Main = CStr(r.Locked) & "|" & CStr(r.FormulaHidden)
    r.Locked = False
    a.Locked = True
    a.FormulaHidden = True
    Main = Main & "|" & CStr(IsNull(r.Locked)) & "|" & CStr(IsNull(r.FormulaHidden))
    r.ClearContents
    Main = Main & "|" & CStr(a.FormulaHidden) & "|" & CStr(Sheet1.Range("B2").Locked)
    r.Clear
    Main = Main & "|" & CStr(r.Locked) & "|" & CStr(r.FormulaHidden)
End Function
"#;
    let (value, interpreter) = run_with_workbook(source, "Main", MemoryWorkbook::default());
    assert_eq!(text(value), "True|False|True|True|True|False|True|False");
    assert_eq!(
        effect_kinds(&interpreter)
            .iter()
            .filter(|k| k.as_str() == "protection.set")
            .count(),
        3
    );
    for property in ["Locked", "FormulaHidden"] {
        let mut i = object_interpreter(&format!(
            "Sub S()\nSheet1.Range(\"A1\").{property} = True\nEnd Sub\n"
        ));
        i.set_workbook_host(Box::new(empty_core_host()));
        assert_eq!(
            i.run("S", &[]).unwrap_err().code(),
            "vba.object.unrepresentable"
        );
    }
}

#[test]
fn worksheet_comments_are_live_and_can_be_deleted_during_iteration() {
    let source = r#"Function Main() As String
    Dim notes As Comments, note As Comment
    Set notes = Sheet1.Comments
    Sheet1.Range("B3").AddComment "second", "Alice"
    Sheet1.Range("A1").AddComment "first", "Bob"
    Main = notes.Count & "|" & Sheet1.Comments(1).Text & "|" & notes.Item(2).Author
    For Each note In notes
        Main = Main & "|" & note.Parent.Address
        If note.Author = "Alice" Then note.Delete
    Next note
    Main = Main & "|" & notes.Count
End Function"#;
    let (value, _) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "2|first|Alice|$A$1|$B$3|1");
    assert_eq!(
        run_obj_err(
            "Sub Main()\nDim c\nSet c = Sheet1.Comments(1)\nEnd Sub",
            "Main"
        )
        .vba_number(),
        Some(9)
    );
}

#[test]
fn filters_include_inactive_fields_and_follow_criteria_changes() {
    let source = r#"Function Main() As String
    Dim f As Filter, fields As Filters
    Sheet1.Range("C1").Value = "Score"
    Sheet1.Range("B1:D4").AutoFilter Field:=2, Criteria1:=">1", Operator:=xlAnd, Criteria2:="<5"
    Set fields = Sheet1.AutoFilter.Filters
    Main = fields.Count & "|" & Sheet1.AutoFilter.Filters("score").Criteria1
    For Each f In fields
        Main = Main & "|" & f.On
        If f.On Then Main = Main & ":" & f.Operator & ":" & f.Criteria2
    Next f
    Set f = fields.Item(2)
    Sheet1.Range("B1:D4").AutoFilter Field:=2
    Main = Main & "|" & f.On
End Function"#;
    let (value, _) = run_with_workbook(source, "Main", sort_workbook());
    assert_eq!(text(value), "3|>1|False|True:1:<5|False|False");
    for (expr, number) in [
        ("Filters(1,2).On", 450),
        ("Filters.Item(1,2).On", 450),
        ("Filters(0).On", 9),
        ("Filters(4).On", 9),
        ("Filters(1).Criteria2", 1004),
    ] {
        let code = format!(
            "Sub Main()\nSheet1.Range(\"B1:D4\").AutoFilter Field:=2\nx = Sheet1.AutoFilter.{expr}\nEnd Sub"
        );
        assert_eq!(run_obj_err(&code, "Main").vba_number(), Some(number));
    }
}

#[test]
fn active_chart_tracks_selection_deletion_and_source_direction() {
    let source = r#"Function Main() As String
    Dim co As ChartObject
    Set co = Sheet1.ChartObjects.Add(0,0,50,50)
    co.Activate
    ActiveChart.SetSourceData Source:=Sheet1.Range("B2:D5"), PlotBy:=xlColumns
    Main = Application.ActiveChart.Name & "|" & ActiveWorkbook.ActiveChart.SeriesCollection
    ActiveChart.PlotBy = xlRows
    Main = Main & "|" & co.Chart.SeriesCollection & "|" & co.Chart.PlotBy
    Sheet1.Range("A1").Select
    Main = Main & "|" & (Application.ActiveChart Is Nothing)
    co.Activate
    co.Delete
    Main = Main & "|" & (ActiveChart Is Nothing)
End Function"#;
    let (value, _) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "Chart 1|3|4|1|True|True");
}
