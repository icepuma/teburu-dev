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

    let error = parse_module("Sub Foo()\n    x = AddressOf Bar\nEnd Sub").expect_err("addressof");
    assert_eq!(error.code(), "vba.parse.unsupported_address_of");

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
