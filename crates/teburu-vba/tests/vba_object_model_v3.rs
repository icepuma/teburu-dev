//! V3 object-model wave A/B tests: formatting, validation, conditional
//! formatting, comments/notes, protection, properties, tables, names, sort,
//! AutoFilter, windows/panes, shapes, charts, representability and fail-closed
//! behavior on Core/Document hosts.

use teburu_core::{
    CellAddr, CellValue, Limits, Package, PackagePart, PartName, RangeRef, Sheet, SheetId,
    SheetKind, SheetName, Workbook, WorkbookDocument, WorkbookId, WorkbookMetadata,
};
use teburu_vba::{
    BorderFormat, CoreWorkbookHost, DocumentWorkbookHost, ExecutionLimits, FontFormat, HostError,
    InteriorFormat, Interpreter, MemoryWorkbook, Program, SandboxHost, Value, WorkbookHost,
};

fn object_interpreter(source: &str) -> Interpreter {
    let program = Program::from_source(source).expect("program");
    let mut interpreter = Interpreter::with_host(
        program,
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.enable_object_model();
    interpreter
}

fn run_obj_err(source: &str, function: &str) -> teburu_vba::RuntimeError {
    let mut interpreter = object_interpreter(source);
    interpreter
        .run(function, &[])
        .expect_err("expected runtime error")
}

fn run_with_workbook(
    source: &str,
    function: &str,
    mut workbook: MemoryWorkbook,
) -> (Value, Interpreter) {
    let program = Program::from_source(source).expect("program");
    let mut interpreter = Interpreter::with_host(
        program,
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.set_workbook_host(Box::new(std::mem::take(&mut workbook)));
    let value = interpreter.run(function, &[]).expect("run");
    (value, interpreter)
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "test helper takes owned Value for concise assertions"
)]
fn text(value: Value) -> String {
    value.to_vba_string().expect("string")
}

fn effect_kinds(interpreter: &Interpreter) -> Vec<String> {
    interpreter
        .object_model()
        .host()
        .effects()
        .into_iter()
        .map(|effect| effect.kind)
        .collect()
}

fn empty_core_host() -> CoreWorkbookHost {
    let workbook_id = WorkbookId::derive(&[b"vba-v3-core-host"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
    let mut workbook = Workbook::new(workbook_id);
    workbook
        .add_sheet(Sheet::new(
            sheet_id,
            SheetName::new("Sheet1").expect("sheet name"),
            SheetKind::Worksheet,
        ))
        .expect("sheet");
    CoreWorkbookHost::new(workbook)
}

fn document_host() -> DocumentWorkbookHost {
    let workbook_id = WorkbookId::derive(&[b"vba-v3-document-host"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
    let mut workbook =
        Workbook::new(workbook_id).with_metadata(WorkbookMetadata::new().with_title("Doc"));
    workbook
        .add_sheet(Sheet::new(
            sheet_id,
            SheetName::new("Sheet1").expect("sheet name"),
            SheetKind::Worksheet,
        ))
        .expect("sheet");
    let package = Package::from_parts(
        vec![PackagePart::new(
            PartName::new("xl/workbook.xml").expect("part name"),
            b"<workbook/>".to_vec(),
        )],
        Some(b"PK-original".to_vec()),
    )
    .expect("package");
    let document = WorkbookDocument::new(package, workbook, Limits::default()).expect("document");
    DocumentWorkbookHost::new(document)
}

// ---------------------------------------------------------------------------
// Formatting: Interior / Font / Borders / NumberFormat
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Conditional formatting
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Comments / notes
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Protection
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Workbook / worksheet / application properties and views
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Tables and names (wave B)
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Sort / AutoFilter (wave B)
// ---------------------------------------------------------------------------

fn sort_workbook() -> MemoryWorkbook {
    let mut workbook = MemoryWorkbook::new("Book1");
    for (addr, value) in [
        ("A1", "Name"),
        ("B1", "Qty"),
        ("C1", "Score"),
        ("A2", "Apple"),
        ("B2", "2"),
        ("C2", "10"),
        ("A3", "banana"),
        ("B3", "10"),
        ("C3", "5"),
        ("A4", "Apricot"),
        ("B4", "10"),
        ("C4", "20"),
    ] {
        let cell = if addr.contains('1') && !addr.starts_with('A') {
            CellValue::Text(value.to_string())
        } else if let Ok(number) = value.parse::<f64>() {
            CellValue::Number(number)
        } else {
            CellValue::Text(value.to_string())
        };
        workbook.set_cell("Sheet1", addr, cell).unwrap();
    }
    workbook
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
        "Sheet1.Range(\"A1\").AdvancedFilter 1",
    ] {
        let source = format!("Sub S()\n{statement}\nEnd Sub\n");
        let mut interpreter = object_interpreter(&source);
        interpreter.set_workbook_host(Box::new(sort_workbook()));
        let error = interpreter.run("S", &[]).unwrap_err();
        if statement.contains("AdvancedFilter") {
            assert_eq!(error.code(), "vba.object.advanced_filter_unsupported");
        } else {
            assert_eq!(error.vba_number(), Some(5), "statement {statement}");
        }
    }
}

// ---------------------------------------------------------------------------
// Windows / panes
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Shapes / Charts / Drawings metadata
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Fail-closed host persistence and representability
// ---------------------------------------------------------------------------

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
