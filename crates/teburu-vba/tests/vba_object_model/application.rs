use super::*;

#[test]
fn application_window_properties_are_session_local() {
    let source = r#"Function Main() As String
    Dim initial As String
    initial = CStr(Application.Visible) & "|" & CStr(Application.WindowState)
    Application.Visible = False
    Application.WindowState = xlMinimized
    Application.ActiveWindow.WindowState = xlMaximized
    On Error Resume Next
    Application.WindowState = -4141
    Main = initial & "|" & CStr(Err.Number) & "|" & CStr(Application.Visible) & "|" & CStr(Application.WindowState) & "|" & CStr(Application.ActiveWindow.WindowState) & "|" & CStr(xlNormal)
End Function"#;
    for _ in 0..2 {
        assert_eq!(
            run_obj(source, "Main"),
            Value::String("True|-4143|5|False|-4140|-4137|-4143".into())
        );
    }
}

#[test]
fn address_r1c1_formats_coordinates_without_changing_formula_syntax() {
    for (expression, expected) in [
        (
            r#"Sheet1.Range("B2:C4").Address(True,True,xlR1C1)"#,
            "R2C2:R4C3",
        ),
        (
            r#"Sheet1.Range("A1").Address(False,False,xlR1C1,False,Sheet1.Range("C3"))"#,
            "R[-2]C[-2]",
        ),
        (
            r#"Sheet1.Range("A1:B3").Address(False,False,xlR1C1)"#,
            "RC:R[2]C[1]",
        ),
        (
            r#"Sheet1.Range("B2").Address(True,False,xlR1C1,True)"#,
            "Sheet1!R2C[1]",
        ),
        (r#"Sheet1.Range("B2").Address(False,True,xlA1)"#, "$B2"),
    ] {
        let source = format!("Function Main() As String\nMain = {expression}\nEnd Function\n");
        assert_eq!(run_obj(&source, "Main"), Value::String(expected.into()));
    }
}

#[test]
fn find_visits_cells_once_in_requested_order_and_wraps() {
    for (args, expected) in [
        (r#""hit""#, "$C$2"),
        (r#""hit", LookAt:=xlWhole"#, "$B$3"),
        (r#""hit", SearchOrder:=xlByColumns"#, "$B$3"),
        (r#""hit", SearchDirection:=xlPrevious"#, "$C$3"),
        (r#""hit", After:=Sheet1.Range("C3")"#, "$B$2"),
        (r#""hi?", MatchCase:=True, LookAt:=xlWhole"#, "$C$3"),
        (r#""~*", LookIn:=xlValues"#, "$C$2"),
        (r#""=1+2", LookIn:=xlFormulas"#, "$D$3"),
        (r#""absent""#, "missing"),
    ] {
        let source = format!(
            r#"Function Main() As String
    Dim found As Range
    Sheet1.Range("B2").Value = "HIT"
    Sheet1.Range("C2").Value = "*hit*"
    Sheet1.Range("B3").Value = "Hit"
    Sheet1.Range("C3").Value = "hit"
    Sheet1.Range("D3").Formula = "=1+2"
    Set found = Sheet1.Range("B2:D3").Find({args})
    If found Is Nothing Then
        Main = "missing"
    Else
        Main = found.Address
    End If
End Function
"#
        );
        assert_eq!(
            run_obj(&source, "Main"),
            Value::String(expected.into()),
            "{args}"
        );
    }
}

#[test]
fn unavailable_host_and_structural_operations_report_the_member() {
    for statement in [
        "Application.OnTime 1, \"Demo\"",
        "Application.EnableCancelKey = 1",
        "x = Application.Checksum",
        "ThisWorkbook.Save",
        "ThisWorkbook.SaveAs \"copy.xlsx\"",
        "Application.Workbooks.Add",
        "ThisWorkbook.Sheets.Add",
        "ThisWorkbook.Worksheets.Copy",
        "ThisWorkbook.Worksheets.Move",
        "ThisWorkbook.Worksheets.Delete",
        "Sheet1.Copy",
        "Sheet1.Move",
        "Sheet1.Delete",
        "Sheet1.Paste",
        "Sheet1.Range(\"A1\").Copy",
        "Sheet1.Range(\"A1\").Cut",
        "Set x = Sheet1.Comments.Unknown",
        "Set x = Sheet1.Drawings",
        "Set x = Sheet1.Sort.Unknown",
        "Application.Windows.Arrange 1",
        "Set x = Sheet1.Shapes.Unknown",
    ] {
        let source = format!("Sub Demo()\nDim x As Variant\n{statement}\nEnd Sub\n");
        let err = object_interpreter(&source)
            .run("Demo", &[])
            .expect_err(statement);
        assert_eq!(
            err.code(),
            "vba.object.unsupported_member",
            "{statement}: {err}"
        );
    }
}

#[test]
fn find_rejects_invalid_origins_and_options_before_scanning() {
    for (args, number) in [
        (r#"After:=Sheet1.Range("C3")"#, 5),
        (r#"After:=Sheet1.Range("A1:A2")"#, 13),
        ("LookAt:=0", 5),
        ("SearchOrder:=3", 5),
        ("SearchDirection:=0", 5),
    ] {
        let source = format!("Sub Demo()\nSheet1.Range(\"A1:B2\").Find \"x\", {args}\nEnd Sub\n");
        let err = object_interpreter(&source)
            .run("Demo", &[])
            .expect_err(args);
        assert_eq!(err.vba_number(), Some(number), "{args}: {err}");
    }
}

#[test]
fn special_cells_filters_constants_and_handles_all_areas() {
    let source = r#"Function Main() As String
    Dim found As Range, c As Range, labels As String
    Sheet1.Range("A1").Value = 2
    Sheet1.Range("B1").Value = "a"
    Sheet1.Range("C1").Value = True
    Sheet1.Range("A2").Formula = "=A1+1"
    Sheet1.Range("B2").Value = 3
    Set found = Sheet1.Range("A1:C2").SpecialCells(xlCellTypeConstants, xlNumbers + xlTextValues)
    For Each c In found
        labels = labels & c.Address
    Next c
    Main = found.Address & "|" & found.Count & "|" & found.Areas.Count & "|" & labels
    found.Value = 9
    Main = Main & "|" & Sheet1.Range("B2").Value & "|" & Sheet1.Range("C1").Value
    found.ClearContents
    Main = Main & "|" & Sheet1.Range("A1:C2").SpecialCells(xlCellTypeBlanks).Count
End Function
"#;
    assert_eq!(
        run_obj(source, "Main"),
        Value::String("$A$1:$B$1,$B$2|3|2|$A$1$B$1$B$2|9|True|4".into())
    );
}

#[test]
fn special_cells_preserves_formula_identity_and_handles_no_matches() {
    for (kind, expected) in [
        ("xlCellTypeFormulas", "$C$2"),
        ("xlCellTypeLastCell", "$C$2"),
        ("xlCellTypeConstants, xlLogical", "$B$1"),
        ("xlCellTypeComments", "$A$1"),
    ] {
        let source = format!(
            r#"Function Main() As String
    Sheet1.Range("B1").Value = True
    Sheet1.Range("C2").Formula = "=1+2"
    Sheet1.Range("A1").AddComment "note"
    Main = Sheet1.Range("A1:C2").SpecialCells({kind}).Address
End Function
"#
        );
        assert_eq!(run_obj(&source, "Main"), Value::String(expected.into()));
    }
    for (statement, number) in [
        (
            r#"Sheet1.Range("A1:B2").SpecialCells xlCellTypeConstants"#,
            1004,
        ),
        (
            r#"Sheet1.Range("A1:B2").SpecialCells xlCellTypeConstants, 8"#,
            5,
        ),
        (r#"Sheet1.Range("A1:A500001").Value = 1"#, 1004),
        (r#"Sheet1.Range("A1:A500001").Formula = "=1""#, 1004),
        (
            r#"Sheet1.Range("A1:A500001").SpecialCells xlCellTypeBlanks"#,
            1004,
        ),
    ] {
        let mut i = object_interpreter(&format!("Sub S()\n{statement}\nEnd Sub\n"));
        assert_eq!(
            i.run("S", &[]).unwrap_err().vba_number(),
            Some(number),
            "{statement}"
        );
        assert!(
            i.object_model()
                .host()
                .cell("Sheet1", CellAddr::parse_a1("A1").unwrap())
                .unwrap()
                .is_none()
        );
    }
}

#[test]
fn special_cells_keeps_rectangles_intact_across_row_boundaries() {
    let source = r#"Function Main() As String
    Dim found As Range
    Sheet1.Range("B3").Value = 1
    Set found = Sheet1.Range("A1:C4").SpecialCells(xlCellTypeBlanks)
    Main = found.Address & "|" & found.Count & "|" & found.Areas.Count
End Function
"#;
    assert_eq!(
        run_obj(source, "Main"),
        Value::String("$A$1:$C$2,$A$3,$C$3,$A$4:$C$4|11|4".into())
    );
}

#[test]
fn find_searches_notes_and_reuses_options_in_the_same_session() {
    let source = r#"Function Main() As String
    Dim r As Range, hit As Range
    Set r = Sheet1.Range("A1:C3")
    Sheet1.Range("B1").AddComment "part"
    Sheet1.Range("B2").AddComment "tag"
    Sheet1.Range("C1").AddComment "tag"
    Set hit = r.Find("art", LookIn:=xlComments, LookAt:=xlWhole, SearchOrder:=xlByColumns)
    Main = (hit Is Nothing) & "|" & r.Find("tag").Address
    Set hit = r.Find("art", LookAt:=xlPart)
    Main = Main & "|" & hit.Address
End Function"#;
    assert_eq!(
        run_obj(source, "Main"),
        Value::String("True|$B$2|$B$1".into())
    );
}

#[test]
fn replace_updates_formulas_text_and_numbers_without_replacing_cached_values() {
    let source = r#"Function Main() As String
    Dim r As Range
    Set r = Sheet1.Range("A1:B3")
    Sheet1.Range("A1").Formula = "=SIN(1)+sin(2)"
    Sheet1.Range("A2").Value = "α* + α*"
    Sheet1.Range("A3").Value = 120
    Sheet1.Range("B1").Value = "SIN"
    Main = r.Replace(What:="SIN",Replacement:="COS",LookAt:=xlPart) & "|" & Sheet1.Range("A1").Formula
    Main = Main & "|" & r.Replace("sin","x",MatchCase:=True)
    r.Replace "α~*", "$1"
    r.Replace "12?", "45", LookAt:=xlWhole
    Main = Main & "|" & Sheet1.Range("A2").Value & "|" & (Sheet1.Range("A3").Value + 1)
    Main = Main & "|" & r.Replace("CO","x") & "|" & Sheet1.Range("B1").Value
End Function"#;
    assert_eq!(
        run_obj(source, "Main"),
        Value::String("True|=COS(1)+COS(2)|False|$1 + $1|46|False|COS".into())
    );
}

#[test]
fn replace_rejects_oversize_expansion_before_changing_any_cell() {
    let source = r#"Function Main() As String
    Sheet1.Range("A1").Value = "x"
    Sheet1.Range("A2").Value = "xx"
    On Error Resume Next
    Sheet1.Range("A1:A2").Replace "x", String(20000, "a")
    Main = Err.Number & "|" & Sheet1.Range("A1").Value & "|" & Sheet1.Range("A2").Value
End Function"#;
    assert_eq!(run_obj(source, "Main"), Value::String("1004|x|xx".into()));
}
