use super::*;

#[test]
fn conditional_formatting_expression_rule_modify_and_delete() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim r As Range\n",
        "    Set r = Sheet1.Range(\"B1:B3\")\n",
        "    Dim fc As FormatCondition\n",
        "    Set fc = r.FormatConditions.Add(xlExpression, , \"=MOD(B1,2)=0\")\n",
        "    Dim first As String\n",
        "    first = CStr(fc.Type) & \"|\" & fc.Formula1 & \"|\" & CStr(r.FormatConditions.Count)\n",
        "    fc.Modify xlCellValue, xlEqual, \"0\", \"5\"\n",
        "    Dim second As String\n",
        "    second = CStr(fc.Type) & \"|\" & CStr(fc.Operator) & \"|\" & fc.Formula1 & \"|\" & fc.Formula2\n",
        "    fc.Delete\n",
        "    Dim afterDelete As Long\n",
        "    afterDelete = r.FormatConditions.Count\n",
        "    Set fc = r.FormatConditions.Add(xlCellValue, xlLess, \"1\")\n",
        "    r.FormatConditions.Item(1).Delete\n",
        "    Main = first & \"#\" & second & \"#\" & CStr(afterDelete) & \"|\" & CStr(r.FormatConditions.Count)\n",
        "End Function\n",
    );
    let (value, interpreter) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "2|=MOD(B1,2)=0|1#1|3|0|5#0|0");
    assert!(
        effect_kinds(&interpreter)
            .iter()
            .any(|kind| kind == "format_conditions.set")
    );
}

#[test]
fn conditional_formatting_unsupported_types_fail_closed() {
    for (statement, code) in [
        (
            "Sheet1.Range(\"A1\").FormatConditions.Add 3, , \"=1\"",
            "vba.object.format_condition_type_unsupported",
        ),
        (
            "Set fc = Sheet1.Range(\"A1\").FormatConditions.Add(4, , \"=1\")",
            "vba.object.format_condition_type_unsupported",
        ),
        (
            "Set fc = Sheet1.Range(\"A1\").FormatConditions.Add(2, , \"\")",
            "vba.runtime.vba_error",
        ),
        (
            "Set fc = Sheet1.Range(\"A1\").FormatConditions.Add(1, 99, \"1\")",
            "vba.runtime.vba_error",
        ),
    ] {
        let source = format!("Sub S()\nDim fc As FormatCondition\n{statement}\nEnd Sub\n");
        let error = run_obj_err(&source, "S");
        assert_eq!(error.code(), code, "statement {statement}");
    }
}

#[test]
fn conditional_formatting_item_bounds_and_delete_all() {
    let source = concat!(
        "Sub S()\n",
        "    Dim fc As FormatCondition\n",
        "    Set fc = Sheet1.Range(\"A1\").FormatConditions.Add(1, 3, \"1\")\n",
        "    Set fc = Sheet1.Range(\"A1\").FormatConditions.Add(1, 3, \"2\")\n",
        "    Sheet1.Range(\"A1\").FormatConditions.Delete\n",
        "End Sub\n",
    );
    let (_, interpreter) = run_with_workbook(source, "S", MemoryWorkbook::new("Book1"));
    let host = interpreter.object_model().host();
    assert!(
        host.format_conditions("Sheet1", RangeRef::parse_a1("A1").unwrap())
            .unwrap()
            .is_empty()
    );
    let source = "Function F() As Long\nDim fc As FormatCondition\nSet fc = Sheet1.Range(\"A1\").FormatConditions(1)\nF = fc.Priority\nEnd Function\n";
    let error = run_obj_err(source, "F");
    assert_eq!(error.vba_number(), Some(9));
}

#[test]
fn comments_add_read_update_and_delete() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim r As Range\n",
        "    Set r = Sheet1.Range(\"A1\")\n",
        "    Dim none As Boolean\n",
        "    none = (r.Comment Is Nothing)\n",
        "    r.AddComment \"hello\", \"Alice\"\n",
        "    Dim c As Comment\n",
        "    Set c = r.Comment\n",
        "    Dim first As String\n",
        "    first = c.Text & \"|\" & c.Author & \"|\" & CStr(c.Visible)\n",
        "    c.Text = \"updated\"\n",
        "    c.Author = \"Bob\"\n",
        "    c.Visible = True\n",
        "    Dim second As String\n",
        "    second = c.Text & \"|\" & c.Author & \"|\" & CStr(c.Visible)\n",
        "    c.Delete\n",
        "    Main = CStr(none) & \"#\" & first & \"#\" & second & \"#\" & CStr(r.Comment Is Nothing)\n",
        "End Function\n",
    );
    let (value, interpreter) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "True#hello|Alice|False#updated|Bob|True#True");
    let kinds = effect_kinds(&interpreter);
    assert!(kinds.contains(&"comment.set".to_string()));
    assert!(kinds.contains(&"comment.delete".to_string()));
}

#[test]
fn comments_default_author_clear_comments_and_effect_log() {
    let source = concat!(
        "Function Main() As String\n",
        "    Sheet1.Range(\"A1\").AddComment \"one\"\n",
        "    Sheet1.Range(\"A2\").AddComment \"two\", \"Carol\"\n",
        "    Dim author As String\n",
        "    author = Sheet1.Range(\"A1\").Comment.Author\n",
        "    Sheet1.Range(\"A1:A2\").ClearComments\n",
        "    Main = author & \"|\" & CStr(Sheet1.Range(\"A1\").Comment Is Nothing) & \"|\" & CStr(Sheet1.Range(\"A2\").Comment Is Nothing)\n",
        "End Function\n",
    );
    let (value, _) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "Teburu|True|True");
}

#[test]
fn comments_invalid_multi_cell_and_length_are_rejected() {
    let source = "Sub S()\nSheet1.Range(\"A1:A2\").AddComment \"x\"\nEnd Sub\n";
    let error = run_obj_err(source, "S");
    assert_eq!(error.vba_number(), Some(5));
    let source = "Sub S()\nSheet1.Range(\"A1\").AddComment \"a\" & vbNullChar\nEnd Sub\n";
    let error = run_obj_err(source, "S");
    assert_eq!(error.vba_number(), Some(5));
    let source = "Function F() As String\nF = Sheet1.Range(\"B1\").Comment.Text\nEnd Function\n";
    let error = run_obj_err(source, "F");
    assert_eq!(error.vba_number(), Some(91));
}

#[test]
fn worksheet_protection_roundtrip_password_and_flags() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim ws As Worksheet\n",
        "    Set ws = Sheet1\n",
        "    Dim before As String\n",
        "    before = CStr(ws.ProtectContents) & \"|\" & CStr(ws.ProtectionMode)\n",
        "    ws.Protect \"secret\", True, True, False, True, True, False, True, False, True, True, False, True\n",
        "    Dim during As String\n",
        "    during = CStr(ws.ProtectContents) & \"|\" & CStr(ws.ProtectDrawingObjects) & \"|\" & CStr(ws.ProtectScenarios) & \"|\" & CStr(ws.ProtectionMode)\n",
        "    ws.Unprotect \"secret\"\n",
        "    Main = before & \"#\" & during & \"#\" & CStr(ws.ProtectContents) & \"|\" & CStr(ws.ProtectionMode)\n",
        "End Function\n",
    );
    let (value, interpreter) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "False|False#True|True|False|True#False|False");
    let kinds = effect_kinds(&interpreter);
    assert!(kinds.contains(&"protection.sheet".to_string()));
}

#[test]
fn worksheet_protection_password_hash_and_wrong_password() {
    let source = concat!(
        "Function Main() As String\n",
        "    Sheet1.Protect \"secret\"\n",
        "    On Error Resume Next\n",
        "    Sheet1.Unprotect \"wrong\"\n",
        "    Main = CStr(Err.Number) & \"|\" & CStr(Sheet1.ProtectionMode)\n",
        "End Function\n",
    );
    let (value, interpreter) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "1004|True");
    let host = interpreter.object_model().host();
    let protection = host.sheet_protection("Sheet1").unwrap();
    assert!(protection.protected);
    assert!(protection.contents);
    assert!(
        protection
            .password
            .as_deref()
            .is_some_and(|hash| hash.len() == 64 && hash != "secret")
    );
}

#[test]
fn worksheet_protection_defaults_and_unprotected_unprotect() {
    let source = concat!(
        "Function Main() As String\n",
        "    Sheet1.Protect\n",
        "    Dim during As String\n",
        "    during = CStr(Sheet1.ProtectContents) & \"|\" & CStr(Sheet1.ProtectScenarios)\n",
        "    Sheet1.Unprotect\n",
        "    Main = during & \"|\" & CStr(Sheet1.ProtectionMode)\n",
        "End Function\n",
    );
    let (value, _) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "True|True|False");
}

#[test]
fn workbook_protection_roundtrip_and_password() {
    let source = concat!(
        "Function Main() As String\n",
        "    ThisWorkbook.Protect \"pw\", True, True\n",
        "    Dim during As String\n",
        "    during = CStr(ThisWorkbook.Protected) & \"|\" & CStr(ThisWorkbook.ProtectStructure) & \"|\" & CStr(ThisWorkbook.ProtectWindows)\n",
        "    ThisWorkbook.Unprotect \"pw\"\n",
        "    Main = during & \"|\" & CStr(ThisWorkbook.Protected)\n",
        "End Function\n",
    );
    let (value, interpreter) = run_with_workbook(source, "Main", MemoryWorkbook::new("Book1"));
    assert_eq!(text(value), "True|True|True|False");
    assert!(
        effect_kinds(&interpreter)
            .iter()
            .any(|kind| kind == "protection.workbook")
    );
    let error = run_obj_err(
        "Sub S()\nThisWorkbook.Protect \"pw\"\nThisWorkbook.Unprotect \"bad\"\nEnd Sub\n",
        "S",
    );
    assert_eq!(error.vba_number(), Some(1004));
}
