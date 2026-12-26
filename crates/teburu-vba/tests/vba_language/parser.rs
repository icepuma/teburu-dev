use super::*;

#[test]
fn parses_module_header_options_and_attributes() {
    let source = concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Option Explicit\r\n",
        "Option Base 1\r\n",
        "Option Compare Text\r\n",
        "Option Private Module\r\n",
        "Public Sub Hello()\r\nEnd Sub\r\n"
    );
    let module = parse_module(source).expect("parses");
    assert_eq!(module.name.as_deref(), Some("Module1"));
    assert!(module.options.explicit);
    assert_eq!(module.options.base, 1);
    assert_eq!(module.options.compare, teburu_vba::OptionCompare::Text);
    assert!(module.options.private_module);
    assert_eq!(module.attributes.len(), 1);
    assert_eq!(module.procedures().count(), 1);
}

#[test]
fn parses_declaration_forms_with_spans() {
    let source = concat!(
        "Option Explicit\n",
        "Public Const MAX_VALUE As Long = 10, NAME As String = \"x\"\n",
        "Private WithEvents App As Object\n",
        "Public Type Point\n",
        "    X As Long\n",
        "    Y(1 To 2) As Double\n",
        "End Type\n",
        "Public Enum Color\n",
        "    Red\n",
        "    Green = 5\n",
        "    Blue\n",
        "End Enum\n",
        "Public Event Changed(ByVal source As Object, ByVal code As Long)\n",
        "Implements IFoo\n",
        "Private Declare PtrSafe Function GetTickCount Lib \"kernel32\" () As Long\n",
        "Public Static Sub S(ByVal a As Long, Optional ByRef b As String = \"z\", ParamArray rest() As Variant)\n",
        "End Sub\n",
        "Friend Function F(arr() As Long) As Double\n",
        "End Function\n",
        "Public Default Property Get Item(ByVal index As Long) As Variant\n",
        "End Property\n",
        "Public Property Let Item(ByVal index As Long, ByVal v As Variant)\n",
        "End Property\n",
        "Public Property Set ItemRef(ByVal obj As Object)\n",
        "End Property\n",
    );
    let module = parse_module(source).expect("parses");
    assert_eq!(module.constants().count(), 1);
    assert_eq!(module.constants().next().expect("const").decls.len(), 2);
    assert_eq!(module.udts().count(), 1);
    assert_eq!(module.udts().next().expect("udt").fields.len(), 2);
    let enum_decl = module.enums().next().expect("enum");
    assert_eq!(enum_decl.members.len(), 3);
    assert_eq!(enum_decl.members[1].name, "Green");
    let procs: Vec<_> = module.procedures().collect();
    assert_eq!(procs.len(), 5);
    assert_eq!(procs[0].name, "S");
    assert!(procs[0].is_static);
    assert_eq!(procs[0].params.len(), 3);
    assert_eq!(
        procs[0].params[1].pass_mode,
        Some(teburu_vba::PassMode::ByRef)
    );
    assert!(procs[0].params[1].optional);
    assert!(procs[0].params[1].default.is_some());
    assert!(procs[0].params[2].param_array);
    assert_eq!(procs[1].visibility, teburu_vba::Visibility::Friend);
    assert!(procs[1].params[0].is_array);
    assert!(procs[2].is_default);
    assert_eq!(procs[2].kind, teburu_vba::ProcedureKind::PropertyGet);
    assert_eq!(procs[3].kind, teburu_vba::ProcedureKind::PropertyLet);
    assert_eq!(procs[4].kind, teburu_vba::ProcedureKind::PropertySet);
    assert!(procs.iter().all(|proc| proc.span.start < proc.span.end));
    assert_eq!(module.declares().count(), 1);
    assert_eq!(module.declares().next().expect("declare").lib, "kernel32");
    let with_events = module.variables().next().expect("variable");
    assert!(with_events.is_with_events);
    assert!(
        module
            .declarations
            .iter()
            .any(|decl| matches!(decl, teburu_vba::ModuleDecl::Implements { .. }))
    );
}

#[test]
fn parses_precedence_and_expressions() {
    let module = parse_module(
        "Function F() As Double\n    F = -2 ^ 2 + 10 Mod 4 * 2 \\ 3 & \"x\"\nEnd Function\n",
    )
    .expect("parses");
    let proc = module.procedures().next().expect("proc");
    assert_eq!(proc.body.len(), 1);
    let stmt = &proc.body[0];
    let teburu_vba::StmtKind::Assign { value, .. } = &stmt.kind else {
        panic!("not assign");
    };
    // Top-level operator should be `&` (lower precedence than arithmetic).
    let teburu_vba::ExprKind::Binary { op, .. } = &value.kind else {
        panic!("not binary");
    };
    assert_eq!(op, &teburu_vba::BinaryOp::Concat);
}

#[test]
fn parses_statements_all_forms() {
    let source = concat!(
        "Sub AllForms()\n",
        "    Dim x As Long, arr(1 To 3) As Long, dyn() As String\n",
        "    Const local As Long = 3\n",
        "    Let x = 1\n",
        "    Set dyn = Array(\"a\", \"b\")\n",
        "    ReDim Preserve arr(1 To 5)\n",
        "    Erase arr\n",
        "    If x > 0 Then x = 2 Else x = 3\n",
        "    If x > 1 Then\n",
        "        x = 4\n",
        "    ElseIf x = 1 Then\n",
        "        x = 5\n",
        "    Else\n",
        "        x = 6\n",
        "    End If\n",
        "    Select Case x\n",
        "        Case 1, 2\n",
        "            x = 7\n",
        "        Case 3 To 5\n",
        "            x = 8\n",
        "        Case Is > 10\n",
        "            x = 9\n",
        "        Case Else\n",
        "            x = 10\n",
        "    End Select\n",
        "    For i = 1 To 3 Step 2\n",
        "        GoSub Helper\n",
        "        Exit For\n",
        "Helper:\n",
        "        GoTo Done\n",
        "    Next i\n",
        "    For Each v In Array(1, 2)\n",
        "        x = x + 1\n",
        "    Next\n",
        "    Do While x > 0\n",
        "        x = x - 1\n",
        "        If x = 5 Then Exit Do\n",
        "    Loop\n",
        "    Do Until x = 0\n",
        "        x = x - 1\n",
        "    Loop\n",
        "    Do\n",
        "        Exit Do\n",
        "    Loop\n",
        "    While x < 3\n",
        "        x = x + 1\n",
        "    Wend\n",
        "    With Array(1)\n",
        "        x = .Item(0)\n",
        "    End With\n",
        "Done:\n",
        "    On Error Resume Next\n",
        "    On Error GoTo 0\n",
        "    On Error GoTo Done\n",
        "    Resume Next\n",
        "    Resume\n",
        "    Resume Done\n",
        "    Return\n",
        "    Stop\n",
        "    End\n",
        "End Sub\n",
        "Sub Helper()\nEnd Sub\n",
    );
    let module = parse_module(source).expect("parses");
    let proc = module.procedures().next().expect("proc");
    assert!(
        proc.body
            .iter()
            .any(|stmt| matches!(stmt.kind, teburu_vba::StmtKind::SelectCase(_)))
    );
    assert!(
        proc.body
            .iter()
            .any(|stmt| matches!(stmt.kind, teburu_vba::StmtKind::For(_)))
    );
    assert!(
        proc.body
            .iter()
            .any(|stmt| matches!(stmt.kind, teburu_vba::StmtKind::ForEach(_)))
    );
    assert!(
        proc.body
            .iter()
            .any(|stmt| matches!(stmt.kind, teburu_vba::StmtKind::With(_)))
    );
    assert!(
        proc.body
            .iter()
            .any(|stmt| matches!(stmt.kind, teburu_vba::StmtKind::OnError(_)))
    );
    assert!(
        proc.body
            .iter()
            .any(|stmt| matches!(stmt.kind, teburu_vba::StmtKind::Resume(_)))
    );
}

#[test]
fn parse_error_spans_and_limits() {
    let error = parse_module("Sub Foo( \nEnd Sub").expect_err("must fail");
    assert_eq!(error.code(), "vba.parse.unexpected_token");
    assert!(error.span.start_line >= 1);
    assert!(error.to_string().contains(error.code()));

    let error = parse_module("Sub Foo()\n    x = 1\n").expect_err("missing End Sub");
    assert_eq!(error.code(), "vba.parse.missing_end");

    let error = parse_module("Sub Foo()\n    x = AddressOf 123\nEnd Sub").expect_err("addressof");
    assert_eq!(error.code(), "vba.parse.invalid_expression");

    let limits = ParserLimits {
        max_source_bytes: 8,
        ..ParserLimits::default()
    };
    let error =
        parse_module_with_limits("Sub Foo()\nEnd Sub\n", &limits).expect_err("source limit");
    assert_eq!(error.code(), "vba.lex.source_too_long");

    let limits = ParserLimits {
        max_tokens: 3,
        ..ParserLimits::default()
    };
    let error = parse_module_with_limits("Sub Foo()\nEnd Sub\n", &limits).expect_err("token limit");
    assert_eq!(error.code(), "vba.lex.too_many_tokens");

    let nested = format!(
        "Function F() As Long\n{}F = 1\n{}End Function\n",
        "If True Then\n".repeat(40),
        "End If\n".repeat(40)
    );
    let limits = ParserLimits {
        max_nesting_depth: 5,
        ..ParserLimits::default()
    };
    let error = parse_module_with_limits(&nested, &limits).expect_err("depth limit");
    assert_eq!(error.code(), "vba.parse.nesting_too_deep");

    let many = format!(
        "Sub Big()\n{}\nEnd Sub\n",
        (0..100)
            .map(|i| format!("x = {i}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    let limits = ParserLimits {
        max_nodes: 10,
        ..ParserLimits::default()
    };
    let error = parse_module_with_limits(&many, &limits).expect_err("node limit");
    assert_eq!(error.code(), "vba.parse.too_many_nodes");
}

#[test]
fn conditional_compilation_and_line_continuations() {
    let source = concat!(
        "#Const FEATURE = 1\r\n",
        "#If VBA7 And FEATURE Then\r\n",
        "Function Chosen() As Long\r\n",
        "    Chosen = 1 + _\r\n",
        "        2 ' comment\r\n",
        "End Function\r\n",
        "#Else\r\n",
        "Function Chosen() As Long\r\n",
        "    Chosen = 99\r\n",
        "End Function\r\n",
        "#End If\r\n",
    );
    let module = parse_module(source).expect("parses preprocessor");
    assert_eq!(module.procedures().count(), 1);
    let value = run(source, "Chosen", &[]);
    assert_eq!(value, Value::Long(3));
}

#[test]
fn file_statements_parse_as_unsupported_ops() {
    let module = parse_module(
        "Sub FileStuff()\n    Open \"a.txt\" For Input As #1\n    Close #1\nEnd Sub\n",
    )
    .expect("parses");
    let proc = module.procedures().next().expect("proc");
    assert_eq!(proc.body.len(), 2);
    assert!(matches!(
        proc.body[0].kind,
        teburu_vba::StmtKind::Unsupported { .. }
    ));
    let error = run_err(
        "Sub FileStuff()\n    Open \"a.txt\" For Input As #1\nEnd Sub\n",
        "FileStuff",
        &[],
    );
    assert_eq!(error.code(), "vba.capability.file_unavailable");
}

#[test]
fn symbol_index_visibility_udfs_macros_and_events() {
    let standard = parse_module(concat!(
        "Option Explicit\n",
        "Public Sub MacroOne()\nEnd Sub\n",
        "Public Function UdfOne(ByVal x As Long) As Long\n    UdfOne = x\nEnd Function\n",
        "Private Function Hidden() As Long\nEnd Function\n",
        "Friend Sub FriendSub()\nEnd Sub\n",
    ))
    .expect("standard");
    let class = parse_module("Public Sub ClassMethod()\nEnd Sub\n").expect("class");
    let document = parse_module(concat!(
        "Private Sub Workbook_Open()\nEnd Sub\n",
        "Public Sub Worksheet_Change(ByVal Target As Object)\nEnd Sub\n",
    ))
    .expect("document");
    let modules = vec![
        teburu_vba::ParsedModule {
            name: "Module1".to_string(),
            kind: ModuleKind::Standard,
            module: standard,
        },
        teburu_vba::ParsedModule {
            name: "Class1".to_string(),
            kind: ModuleKind::Class,
            module: class,
        },
        teburu_vba::ParsedModule {
            name: "ThisWorkbook".to_string(),
            kind: ModuleKind::Document,
            module: document,
        },
    ];
    let index = SymbolIndex::from_parsed(&modules);
    assert_eq!(index.udfs.len(), 1);
    assert_eq!(index.udfs[0].name, "UdfOne");
    assert!(index.macros.iter().any(|m| m.name == "MacroOne"));
    assert!(index.macros.iter().any(|m| m.name == "UdfOne"));
    assert!(!index.macros.iter().any(|m| m.name == "Hidden"));
    assert_eq!(index.event_procedures.len(), 2);
    assert_eq!(index.event_procedures[0].object_name, "Workbook");
    assert_eq!(index.event_procedures[0].event_name, "Open");
    assert_eq!(index.event_procedures[1].parameters.len(), 1);
    let hidden = index.procedures_named(Some("Module1"), "Hidden");
    assert_eq!(hidden.len(), 1);
    assert_eq!(hidden[0].visibility, teburu_vba::Visibility::Private);
    let friend_proc = index.procedures_named(Some("Module1"), "FriendSub");
    assert_eq!(friend_proc[0].visibility, teburu_vba::Visibility::Friend);
    assert!(
        index
            .diagnostics
            .iter()
            .all(|d| d.severity != SymbolSeverity::Error)
    );
}

#[test]
fn parses_qualified_types_and_dotted_attributes() {
    let source = concat!(
        "Attribute VB_Name = \"Class1\"\r\n",
        "Implements Library.Interface\r\n",
        "Private WithEvents App As Excel.Application\r\n",
        "Attribute App.VB_VarHelpID = -1\r\n",
        "Private mBox As MSForms.ComboBox\r\n",
        "Private mWin As Excel.window\r\n",
        "Private mRibbon As Office.IRibbonUI\r\n",
        "Public Function Pick(ByVal lbl As MSForms.label) As MSForms.ReturnBoolean\r\n",
        "End Function\r\n",
        "Public Property Get Item(ByVal key As String) As Variant\r\n",
        "Attribute Item.VB_UserMemId = 0\r\n",
        "    Item = key\r\n",
        "End Property\r\n",
    );
    let module = parse_module(source).expect("parses qualified types and attributes");
    assert_eq!(module.attributes.len(), 2);
    assert_eq!(module.attributes[1].name, "App.VB_VarHelpID");
    assert_eq!(module.attributes[1].value, "- 1");
    assert!(module.declarations.iter().any(|decl| matches!(
        decl,
        teburu_vba::ModuleDecl::Implements { name, .. } if name == "Library.Interface"
    )));
    let vars: Vec<_> = module.variables().collect();
    assert_eq!(vars.len(), 4);
    assert_eq!(
        vars[0].decls[0].type_name.as_ref().map(|t| t.name.as_str()),
        Some("Excel.Application")
    );
    assert_eq!(
        vars[1].decls[0].type_name.as_ref().map(|t| t.name.as_str()),
        Some("MSForms.ComboBox")
    );
    assert_eq!(
        vars[2].decls[0].type_name.as_ref().map(|t| t.name.as_str()),
        Some("Excel.window")
    );
    assert_eq!(
        vars[3].decls[0].type_name.as_ref().map(|t| t.name.as_str()),
        Some("Office.IRibbonUI")
    );
    let procs: Vec<_> = module.procedures().collect();
    assert_eq!(procs.len(), 2);
    assert_eq!(
        procs[0].params[0]
            .type_name
            .as_ref()
            .map(|t| t.name.as_str()),
        Some("MSForms.label")
    );
    assert_eq!(
        procs[0].return_type.as_ref().map(|t| t.name.as_str()),
        Some("MSForms.ReturnBoolean")
    );
    assert_eq!(procs[1].body.len(), 1);
    assert!(matches!(
        procs[1].body[0].kind,
        teburu_vba::StmtKind::Assign { .. }
    ));
}

#[test]
fn parses_and_runs_paren_free_calls_with_unary_and_omitted_args() {
    let source = concat!(
        "Private mTotal As Long\r\n",
        "Private mErrDesc As String\r\n",
        "Private Sub ReleasePointer(ByVal x As Long, ByVal y As Long)\r\n",
        "    mTotal = mTotal + x + y\r\n",
        "End Sub\r\n",
        "Private Sub Adjust(ByVal delta As Long)\r\n",
        "    mTotal = mTotal + delta\r\n",
        "End Sub\r\n",
        "Private Sub Negate(ByVal value As Long)\r\n",
        "    mTotal = mTotal - value\r\n",
        "End Sub\r\n",
        "Private Sub TakeOptional(ByVal a As Long, Optional ByVal b As Long = 100, Optional ByVal c As Long = 0)\r\n",
        "    mTotal = mTotal + a + b + c\r\n",
        "End Sub\r\n",
        "Public Function CheckCalls() As String\r\n",
        "    mTotal = 0\r\n",
        "    ReleasePointer -5, -5\r\n",
        "    Adjust +3\r\n",
        "    Negate -7\r\n",
        "    TakeOptional 1, , 3\r\n",
        "    On Error Resume Next\r\n",
        "    Err.Raise 5, , \"msg\"\r\n",
        "    mErrDesc = Err.Description\r\n",
        "    Err.Clear\r\n",
        "    CheckCalls = CStr(mTotal) & \":\" & mErrDesc\r\n",
        "End Function\r\n",
    );
    let module = parse_module(source).expect("parses paren-free unary and omitted arg calls");
    assert_eq!(module.procedures().count(), 5);
    assert_eq!(
        run(source, "CheckCalls", &[]),
        Value::String("104:msg".to_string())
    );
}

#[test]
fn parses_address_of_and_denies_at_analysis_and_runtime() {
    let source = concat!(
        "Sub Bar()\r\nEnd Sub\r\n",
        "Function SafeFn() As Long\r\n",
        "    SafeFn = 7\r\n",
        "End Function\r\n",
        "Function UseAddress() As Long\r\n",
        "    UseAddress = AddressOf Bar\r\n",
        "End Function\r\n",
        "Function UseQualifiedAddress() As Long\r\n",
        "    UseQualifiedAddress = AddressOf Module1.Bar\r\n",
        "End Function\r\n",
    );
    let module = parse_module(source).expect("parses AddressOf forms");
    assert_eq!(module.procedures().count(), 4);
    assert_eq!(run(source, "SafeFn", &[]), Value::Long(7));
    assert_eq!(
        run_err(source, "UseAddress", &[]).code(),
        "vba.sandbox.address_of_blocked"
    );
    assert_eq!(
        run_err(source, "UseQualifiedAddress", &[]).code(),
        "vba.sandbox.address_of_blocked"
    );
}

#[test]
fn parses_call_site_byval_and_passes_by_value() {
    let source = concat!(
        "Private Declare PtrSafe Sub CopyMem Lib \"kernel32\" (ByRef dst As Any, ByRef src As Any, ByVal count As Long)\r\n",
        "Private Sub Bump(ByRef n As Long)\r\n",
        "    n = n + 1\r\n",
        "End Sub\r\n",
        "Public Function CheckByVal() As Long\r\n",
        "    Dim x As Long\r\n",
        "    x = 5\r\n",
        "    Bump ByVal x\r\n",
        "    CheckByVal = x\r\n",
        "End Function\r\n",
        "Public Sub CallDeclareByVal()\r\n",
        "    Dim dst As Long, ptr As Long\r\n",
        "    CopyMem dst, ByVal ptr, 4\r\n",
        "End Sub\r\n",
    );
    let module = parse_module(source).expect("parses call-site ByVal");
    assert_eq!(module.procedures().count(), 3);
    assert_eq!(run(source, "CheckByVal", &[]), Value::Long(5));
    assert_eq!(
        run_err(source, "CallDeclareByVal", &[]).code(),
        "vba.sandbox.declare_blocked"
    );
}
