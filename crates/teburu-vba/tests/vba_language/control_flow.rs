use super::*;

#[test]
fn error_statement_cverr_and_err_property_setters() {
    let source = concat!(
        "Function F() As String\n",
        "    Dim a As String\n",
        "    On Error Resume Next\n",
        "    Error 5\n",
        "    a = CStr(Err.Number) & \":\" & Err.Description\n",
        "    Err.Clear\n",
        "    Err.Number = 53\n",
        "    Err.Description = \"custom\"\n",
        "    Err.Source = \"src\"\n",
        "    a = a & \"|\" & CStr(Err.Number) & \":\" & Err.Description & \":\" & Err.Source\n",
        "    Dim e As Variant\n",
        "    e = CVErr(2029)\n",
        "    a = a & \"|\" & CStr(IsError(e)) & \":\" & CStr(e = CVErr(2029)) & \":\" & CStr(CStr(e))\n",
        "    Err.Clear\n",
        "    Dim x As Long\n",
        "    x = CInt(e)\n",
        "    a = a & \"|\" & CStr(Err.Number)\n",
        "    F = a\n",
        "End Function\n",
    );
    assert_eq!(
        text(&run(source, "F", &[])),
        "5:Invalid procedure call or argument|53:custom:src|True:True:Error 2029|13"
    );
}

#[test]
fn interpreter_state_isolation_and_program_clone() {
    let source = concat!(
        "Public n As Long\n",
        "Function Tick() As Long\n",
        "    Static s As Long\n",
        "    s = s + 1\n",
        "    n = n + 1\n",
        "    Tick = s + n * 10\n",
        "End Function\n",
    );
    let prog = program(source);
    let mut first = Interpreter::new(prog.clone());
    let mut second = Interpreter::new(prog);
    assert_eq!(first.run("Tick", &[]).expect("a"), Value::Long(11));
    assert_eq!(first.run("Tick", &[]).expect("b"), Value::Long(22));
    assert_eq!(second.run("Tick", &[]).expect("c"), Value::Long(11));
}

#[test]
fn limits_objects_collections_and_direct_expression_errors() {
    let coll_source = "Function F() As Long\n    Dim c As Collection\n    Set c = New Collection\n    Dim i As Long\n    For i = 1 To 5\n        c.Add i\n    Next\n    F = c.Count\nEnd Function\n";
    let prog = program(coll_source);
    let limits = ExecutionLimits {
        max_collection_items: 3,
        ..ExecutionLimits::default()
    };
    let mut interp = Interpreter::with_limits(prog, limits);
    let error = interp.run("F", &[]).expect_err("collection limit");
    assert!(error.code().starts_with("vba.runtime."));

    let obj_source = "Function F() As Long\n    Dim i As Long, c As Collection\n    For i = 1 To 5\n        Set c = New Collection\n    Next\n    F = 1\nEnd Function\n";
    let prog = program(obj_source);
    let limits = ExecutionLimits {
        max_objects: 2,
        ..ExecutionLimits::default()
    };
    let mut interp = Interpreter::with_limits(prog, limits);
    let error = interp.run("F", &[]).expect_err("object limit");
    assert_eq!(error.code(), "vba.runtime.object_limit_exceeded");

    let limits = ExecutionLimits {
        max_steps: 0,
        ..ExecutionLimits::default()
    };
    assert!(limits.validate().is_err());
}

#[test]
fn declared_helpers_and_type_name_vartype_matrix() {
    let source = concat!(
        "Function F() As String\n",
        "    Dim a As Boolean, b As Byte, c As Integer, d As Long, e As LongLong, p As LongPtr\n",
        "    Dim g As Single, h As Double, i As Currency, j As Date, k As String, l As Variant\n",
        "    Dim arr(1 To 2) As Long\n",
        "    F = TypeName(a) & \":\" & TypeName(b) & \":\" & TypeName(c) & \":\" & TypeName(d) & \":\" & TypeName(e) & \":\" & TypeName(p) & \":\" & TypeName(g) & \":\" & TypeName(h) & \":\" & TypeName(i) & \":\" & TypeName(j) & \":\" & TypeName(k) & \":\" & TypeName(arr)\n",
        "End Function\n",
        "Function VT() As String\n",
        "    Dim a As Boolean, b As Byte, c As Integer, d As Long, e As LongLong, f As Single, g As Double, h As Currency, i As Date, j As String, k As Variant\n",
        "    VT = CStr(VarType(a)) & \":\" & CStr(VarType(b)) & \":\" & CStr(VarType(c)) & \":\" & CStr(VarType(d)) & \":\" & CStr(VarType(e)) & \":\" & CStr(VarType(f)) & \":\" & CStr(VarType(g)) & \":\" & CStr(VarType(h)) & \":\" & CStr(VarType(i)) & \":\" & CStr(VarType(j)) & \":\" & CStr(VarType(k))\n",
        "End Function\n",
    );
    assert_eq!(
        text(&run(source, "F", &[])),
        "Boolean:Byte:Integer:Long:LongLong:LongPtr:Single:Double:Currency:Date:String:Long()"
    );
    assert_eq!(text(&run(source, "VT", &[])), "11:17:2:3:20:4:5:6:7:8:0");
}

#[test]
fn unsupported_constructs_raise_gated_and_candidate_denials() {
    let source = concat!(
        "Sub Main()\n",
        "    On Error Resume Next\n",
        "    Dim f As Long\n",
        "    f = FreeFile()\n",
        "    Dim d As String\n",
        "    d = Dir(\"*.*\")\n",
        "    MsgBox \"x\"\n",
        "End Sub\n",
    );
    let error = run_err(source, "Main", &[]);
    assert!(matches!(
        error.code(),
        "vba.capability.file_unavailable" | "vba.capability.message_unavailable"
    ));

    let error = run_err(
        "Private Declare PtrSafe Sub Sleep Lib \"kernel32\" (ByVal ms As Long)\nSub UseIt()\n    Sleep 10\nEnd Sub\n",
        "UseIt",
        &[],
    );
    assert_eq!(error.code(), "vba.sandbox.declare_blocked");

    let error = run_err(
        "Function F() As Long\n    F = 1\nEnd Function\n",
        "MissingProcedure",
        &[],
    );
    assert_eq!(error.vba_number(), Some(35));
}

#[test]
fn unicode_format_and_byte_string_offsets_are_safe() {
    let source = concat!(
        "Function F() As String\n",
        "    F = Format(DateSerial(2020, 1, 2), \"日本語 yyyy\") & \"|\" & Format(DateSerial(2020, 1, 2), \"年m月d日\") & \"|\" & Format(1.5, \"€0.00\") & \"|\" & CStr(InStrB(1, \"éx\", \"x\")) & \"|\" & CStr(InStrB(2, \"éx\", \"x\"))\n",
        "End Function\n",
        "Function G() As String\n",
        "    G = LeftB(\"éx\", 1)\n",
        "End Function\n",
    );
    assert_eq!(
        text(&run(source, "F", &[])),
        "日本語 2020|年1月2日|€1.50|3|3"
    );
    let _ = run(source, "G", &[]);
}

#[test]
fn end_stop_and_exit_function_control_flow() {
    let source = concat!(
        "Function Ends() As Long\n",
        "    Dim x As Long\n",
        "    x = 1\n",
        "    End\n",
        "    x = 2\n",
        "    Ends = x\n",
        "End Function\n",
        "Function Stops() As Long\n",
        "    Stop\n",
        "    Stops = 1\n",
        "End Function\n",
        "Function Exits() As Long\n",
        "    Exits = 5\n",
        "    Exit Function\n",
        "    Exits = 9\n",
        "End Function\n",
    );
    assert_eq!(run(source, "Ends", &[]), Value::Empty);
    assert_eq!(run(source, "Stops", &[]), Value::Empty);
    assert_eq!(run(source, "Exits", &[]), Value::Long(5));
}

#[test]
fn conditional_compilation_checks_precedence_comments_and_bounds() {
    for expression in [
        "True",
        "True Or True Xor False",
        "Not (True Or True Xor True)",
        "Not 2 = 3",
        "LABEL = \"O'Brien\"",
        "Not False And VBA7",
    ] {
        let source = format!(
            "#Const LABEL = \"O'Brien\" ' note\n#If {expression} Then ' test\nFunction F() As Long\nF = 42\nEnd Function\n#Else\ninvalid code\n#End If\n"
        );
        assert_eq!(run(&source, "F", &[]), Value::Long(42), "{expression}");
    }
    for expression in ["1/0", "1.2.3", "1 @", "\"unterminated"] {
        assert!(parse_module(&format!("#If {expression} Then\n#End If\n")).is_err());
    }
    let branches = "#If False Then\ninvalid\n#ElseIf True Then\nFunction F() As Long\nF = 7\nEnd Function\n#ElseIf 1/0 Then\ninvalid\n#Else\ninvalid\n#End If\n";
    assert_eq!(run(branches, "F", &[]), Value::Long(7));
    assert!(parse_module("#If False Then\n#Else\n#Else\n#End If\n").is_err());
    assert!(
        parse_module(&format!(
            "#If {}1{} Then\n#End If\n",
            "(".repeat(2000),
            ")".repeat(2000)
        ))
        .is_err()
    );
    assert!(parse_module(&format!("#If {}True Then\n#End If\n", "Not ".repeat(2000))).is_ok());
}

#[test]
fn negative_on_error_targets_never_disable_the_handler_silently() {
    for target in ["-0", "-2", "-label", "-1.5", "-1 + 2"] {
        assert!(parse_module(&format!("Sub S()\nOn Error GoTo {target}\nEnd Sub\n")).is_err());
    }
}

#[test]
fn default_type_statements_apply_to_declarations_parameters_and_results() {
    let source = r#"DefInt A-C, I
DefLng X-Z
DefBool F
Dim count
Function Increment(ByVal x)
    Increment = x + 1
End Function
Function Main() As String
    Dim a, flag, b As String, c&, zebra
    Main = TypeName(a) & "|" & TypeName(flag) & "|" & TypeName(b) & "|" & TypeName(c) & "|" & TypeName(zebra) & "|" & TypeName(count) & "|" & TypeName(Increment(3))
End Function
"#;
    assert_eq!(
        run(source, "Main", &[]),
        Value::String("Integer|Boolean|String|Long|Long|Integer|Integer".into())
    );
    for invalid in [
        "DefInt Z-A",
        "DefInt A-Z\nDefLng I",
        "DefBool AB",
        "DefInt 3",
        "DefInt A,",
    ] {
        assert!(parse_module(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn implicit_variables_use_module_defaults_and_respect_suffixes() {
    let source = r#"DefInt A-C
DefLng X-Z
DefBool F
Function Main() As String
    Main = TypeName(a) & "|" & TypeName(x) & "|" & TypeName(flag)
    b = 2.5
    c& = 40000
    flag = 1
    Main = Main & "|" & b & "|" & TypeName(c&) & "|" & flag & "|" & TypeName(other)
End Function
"#;
    assert_eq!(
        run(source, "Main", &[]),
        Value::String("Integer|Long|Boolean|2|Long|True|Empty".into())
    );
    assert_eq!(
        run_err("DefInt A\nSub Main()\na = 32768\nEnd Sub", "Main", &[]).vba_number(),
        Some(6)
    );
    assert!(matches!(
        run_err(
            "Option Explicit\nDefLng X\nSub Main()\nx = 42\nEnd Sub",
            "Main",
            &[]
        ),
        RuntimeError::UndefinedName { .. }
    ));
}

#[test]
fn reset_active_exception_allows_another_handler_and_discards_resume_location() {
    let source = r#"Function Main() As String
    On Error GoTo First
    Err.Raise 5
    Exit Function
First:
    Main = CStr(Err.Number)
    On Error GoTo -1
    Main = Main & "|" & Err.Number
    On Error GoTo Second
    Err.Raise 13
    Exit Function
Second:
    Main = Main & "|" & Err.Number
End Function"#;
    assert_eq!(run(source, "Main", &[]), Value::String("5|0|13".into()));
    assert_eq!(
        run_err(
            &source.replace("On Error GoTo -1", "Err.Clear"),
            "Main",
            &[]
        )
        .vba_number(),
        Some(13)
    );
    let stale = "Sub S()\nOn Error Resume Next\nErr.Raise 5\nOn Error GoTo -1\nOn Error GoTo 0\nResume Next\nEnd Sub";
    assert_eq!(run_err(stale, "S", &[]).vba_number(), Some(20));
}

#[test]
fn conditional_constants_share_vba_operators_and_limit_text_expansion() {
    assert_eq!(
        run(
            "Function F() As String\nF = \"12\" + \"34\"\nEnd Function\n",
            "F",
            &[]
        ),
        Value::String("1234".into())
    );
    for expr in [
        r"17 \ 3 Mod 2 = 1",
        "2 ^ 3 = 8",
        "-2 ^ 2 = -4",
        "(&H12 And 3) = 2",
        "Not (1 And 2)",
        "True Eqv True",
        "False Imp False",
        r#""a" & "b" = "ab""#,
        r#""12" + "34" = "1234""#,
    ] {
        let source = format!(
            "#If {expr} Then\nFunction F() As Long\nF = 42\nEnd Function\n#Else\ninvalid code\n#End If\n"
        );
        assert_eq!(run(&source, "F", &[]), Value::Long(42), "{expr}");
    }
    for expr in [r#""abc" * 3"#, "1 Mod 0", "1 +", "(2", "1)", "Shell(1)"] {
        assert!(
            parse_module(&format!("#If {expr} Then\n#End If\n")).is_err(),
            "{expr}"
        );
    }
    let source = format!("#Const s = \"abc\"\n{}", "#Const s = s + s\n".repeat(12));
    let limits = ParserLimits {
        max_source_bytes: 512,
        ..ParserLimits::default()
    };
    let error = parse_module_with_limits(&source, &limits).unwrap_err();
    assert!(error.message.contains("byte budget"), "{error:?}");
}

#[test]
fn project_conditions_select_the_same_branches_for_analysis_and_execution() {
    let build = |defs: &str| {
        let bytes = VbaProjectBuilder::new()
            .with_constants(defs)
            .with_module(FixtureModule::standard(
                "One",
                r#"#Const mode = 0
#If mode Then
invalid
#Else
Function LocalValue() As Long
LocalValue = 2
End Function
#End If"#,
            ))
            .with_module(FixtureModule::standard(
                "Two",
                r##"#If MODE = 2 And tag Like "r:#" And #1/1/2020# < #1/2/2020# And Empty = 0 Then
Function Main() As Long
Main = LocalValue() + 40
End Function
#Else
invalid
#End If"##,
            ))
            .build()
            .unwrap();
        VbaProject::parse(&bytes).unwrap()
    };
    let limits = ParserLimits::default();
    let project = build(r#"mode = 2 : tag = "r:7""#);
    let parsed = parse_project_modules(&project, &limits);
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    assert_eq!(parsed.modules.len(), 2);
    let program = Program::from_project(&project, &limits).unwrap();
    assert_eq!(
        Interpreter::new(program).run("Main", &[]).unwrap(),
        Value::Long(42)
    );
    for bad in ["missing", "mode=1/0", "mode=2 : tag=Shell(1)"] {
        let project = build(bad);
        assert!(Program::from_project(&project, &limits).is_err());
        assert!(
            !parse_project_modules(&project, &limits)
                .diagnostics
                .is_empty()
        );
    }
}

#[test]
fn like_matches_classes_and_rejects_excessive_work() {
    assert_eq!(
        run(
            "Function Main() As Boolean\nMain = String(9000, \"a\") Like String(9000, \"?\")\nEnd Function",
            "Main",
            &[]
        ),
        Value::Bool(true)
    );
    assert_eq!(
        run(
            r#"Function Main() As Boolean
Main = "a22xyz" Like "a*#[x-z]?z" And "" Like "**" And Not ("abc" Like "*[!a-c]*")
End Function"#,
            "Main",
            &[]
        ),
        Value::Bool(true)
    );
    assert_eq!(
        run_err(
            "Sub Main()\nx = String(9000, \"a\") Like \"*\" & String(9000, \"?\")\nEnd Sub",
            "Main",
            &[]
        )
        .vba_number(),
        Some(7)
    );
}

#[test]
fn conditional_directives_preserve_offsets_and_require_complete_statements() {
    for source in [
        "#If True\n#End If",
        "#If True Then\n#Else extra\n#End If",
        "#If True Then\n#End If junk",
        "#Const 2bad = 1",
    ] {
        assert!(parse_module(source).is_err(), "{source}");
    }
    let source = "#If False Then\n未使用\n#End If\nSub Bad(\nEnd Sub";
    let error = parse_module(source).unwrap_err();
    assert!(
        error.span.start >= source.find("Bad").unwrap() + 3,
        "{error:?}"
    );
}
