use super::*;

#[test]
fn byref_byval_optional_ismissing_paramarray_and_defaults() {
    let source = concat!(
        "Sub Swap(ByRef a As Variant, ByRef b As Variant)\n",
        "    Dim t As Variant\n",
        "    t = a\n",
        "    a = b\n",
        "    b = t\n",
        "End Sub\n",
        "Sub IncTyped(ByRef x As Long)\n",
        "    x = x + 1\n",
        "End Sub\n",
        "Sub IncByVal(ByVal x As Long)\n",
        "    x = x + 1\n",
        "End Sub\n",
        "Function OptTest(Optional ByVal a As Long = 5, Optional ByVal b As Variant) As String\n",
        "    OptTest = CStr(a) & \":\" & CStr(IsMissing(b))\n",
        "End Function\n",
        "Function SumAll(ParamArray values() As Variant) As Double\n",
        "    Dim v As Variant\n",
        "    For Each v In values\n",
        "        SumAll = SumAll + v\n",
        "    Next\n",
        "End Function\n",
        "Function Calls() As String\n",
        "    Dim x As Long, y As Long\n",
        "    x = 1: y = 2\n",
        "    Swap x, y\n",
        "    IncTyped x\n",
        "    IncByVal x\n",
        "    Calls = CStr(x) & \",\" & CStr(y) & \",\" & OptTest() & \",\" & OptTest(9, 1) & \",\" & CStr(SumAll(1, 2, 3))\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "Calls", &[])), "3,1,5:True,9:False,6");
}

#[test]
fn recursion_static_locals_and_persistent_module_state() {
    let source = concat!(
        "Public counter As Long\n",
        "Function Fact(ByVal n As Long) As Double\n",
        "    If n <= 1 Then\n",
        "        Fact = 1\n",
        "    Else\n",
        "        Fact = n * Fact(n - 1)\n",
        "    End If\n",
        "End Function\n",
        "Function NextStatic() As Long\n",
        "    Static calls As Long\n",
        "    calls = calls + 1\n",
        "    NextStatic = calls\n",
        "End Function\n",
        "Function Bump() As Long\n",
        "    counter = counter + 1\n",
        "    Bump = counter\n",
        "End Function\n",
    );
    let program = program(source);
    let mut interpreter = Interpreter::new(program);
    assert_close(
        &interpreter.run("Fact", &[Value::Long(6)]).expect("fact"),
        720.0,
    );
    assert_eq!(
        interpreter.run("NextStatic", &[]).expect("s1"),
        Value::Long(1)
    );
    assert_eq!(
        interpreter.run("NextStatic", &[]).expect("s2"),
        Value::Long(2)
    );
    assert_eq!(interpreter.run("Bump", &[]).expect("b1"), Value::Long(1));
    assert_eq!(interpreter.run("Bump", &[]).expect("b2"), Value::Long(2));
    assert_eq!(
        interpreter.run("NextStatic", &[]).expect("s3"),
        Value::Long(3)
    );
}

#[test]
fn sub_call_forms_and_function_return_conversion() {
    let source = concat!(
        "Sub SetGlobal(ByVal v As Long)\n",
        "    g = v\n",
        "End Sub\n",
        "Sub SetGlobalParens(ByVal v As Long)\n",
        "    g = v * 2\n",
        "End Sub\n",
        "Public g As Long\n",
        "Function Roundtrip() As Integer\n",
        "    Call SetGlobal(5)\n",
        "    Roundtrip = g + 0.6\n",
        "    SetGlobalParens 7\n",
        "End Function\n",
        "Function GetG() As Long\n",
        "    GetG = g\n",
        "End Function\n",
    );
    let program = program(source);
    let mut interpreter = Interpreter::new(program);
    assert_eq!(
        interpreter.run("Roundtrip", &[]).expect("rt"),
        Value::Integer(6)
    );
    assert_eq!(interpreter.run("GetG", &[]).expect("g"), Value::Long(14));
    assert_eq!(
        interpreter.run("Module1.GetG", &[]).expect("qualified"),
        Value::Long(14)
    );
}

#[test]
fn class_module_properties_initialize_terminate_and_me() {
    let bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Public initialized As Long\n",
                "Public terminated As Long\n",
                "Function ClassTest() As String\n",
                "    Dim c As Class1\n",
                "    Set c = New Class1\n",
                "    c.Value = 10\n",
                "    c.Bump 5\n",
                "    Dim r As String\n",
                "    r = CStr(c.Value) & \":\" & CStr(c.Indexed(2)) & \":\" & CStr(initialized) & \":\" & c.Name\n",
                "    Set c = Nothing\n",
                "    ClassTest = r & \":\" & CStr(terminated)\n",
                "End Function\n",
            ),
        ))
        .with_module(FixtureModule::class(
            "Class1",
            concat!(
                "Private mValue As Long\n",
                "Private mInit As Long\n",
                "Private Sub Class_Initialize()\n",
                "    mInit = 1\n",
                "    initialized = initialized + mInit\n",
                "End Sub\n",
                "Private Sub Class_Terminate()\n",
                "    terminated = terminated + 1\n",
                "End Sub\n",
                "Public Property Get Value() As Long\n",
                "    Value = mValue\n",
                "End Property\n",
                "Public Property Let Value(ByVal v As Long)\n",
                "    mValue = v\n",
                "End Property\n",
                "Public Sub Bump(ByVal amount As Long)\n",
                "    mValue = mValue + amount\n",
                "End Sub\n",
                "Public Function Indexed(ByVal i As Long) As Long\n",
                "    Indexed = mValue * i\n",
                "End Function\n",
                "Public Property Get Name() As String\n",
                "    Name = \"Class1\"\n",
                "End Property\n",
            ),
        ))
        .build()
        .expect("fixture");
    let project = VbaProject::parse(&bytes).expect("project");
    let program = Program::from_project(&project, &ParserLimits::default()).expect("program");
    let mut interpreter = Interpreter::new(program);
    let result = interpreter.run("ClassTest", &[]).expect("class test");
    assert_eq!(text(&result), "15:30:1:Class1:1");
}

#[test]
fn error_handling_resume_next_goto_and_err_object() {
    let source = concat!(
        "Function ResumeNextTest() As Long\n",
        "    Dim x As Long\n",
        "    On Error Resume Next\n",
        "    x = 1 / 0\n",
        "    ResumeNextTest = Err.Number\n",
        "    Err.Clear\n",
        "    x = x + 1\n",
        "End Function\n",
        "Function HandlerTest() As String\n",
        "    Dim s As String, handled As String\n",
        "    On Error GoTo Handler\n",
        "    s = \"before\"\n",
        "    Err.Raise 5, \"MySource\", \"boom\"\n",
        "    If handled = \"\" Then s = \"after\"\n",
        "    HandlerTest = handled & \":\" & s\n",
        "    Exit Function\n",
        "Handler:\n",
        "    handled = CStr(Err.Number) & \":\" & Err.Description & \":\" & Err.Source & \":\" & s\n",
        "    Resume Next\n",
        "End Function\n",
        "Function ResumeRetry() As Long\n",
        "    Dim attempts As Long\n",
        "    On Error GoTo FixIt\n",
        "Attempt:\n",
        "    attempts = attempts + 1\n",
        "    If attempts < 2 Then\n",
        "        Err.Raise 11\n",
        "    End If\n",
        "    ResumeRetry = attempts\n",
        "    Exit Function\n",
        "FixIt:\n",
        "    Resume Attempt\n",
        "End Function\n",
        "Function Propagate() As Long\n",
        "    On Error Resume Next\n",
        "    Propagate = RaiseInner()\n",
        "    Propagate = Err.Number\n",
        "End Function\n",
        "Function RaiseInner() As Long\n",
        "    Err.Raise 13\n",
        "    RaiseInner = 1\n",
        "End Function\n",
        "Function CvErrData() As String\n",
        "    Dim e As Variant\n",
        "    e = CVErr(2007)\n",
        "    CvErrData = CStr(IsError(e)) & \":\" & TypeName(e) & \":\" & CStr(VarType(e))\n",
        "End Function\n",
    );
    assert_eq!(run(source, "ResumeNextTest", &[]), Value::Long(11));
    assert_eq!(
        text(&run(source, "HandlerTest", &[])),
        "5:boom:MySource:before:before"
    );
    assert_eq!(run(source, "ResumeRetry", &[]), Value::Long(2));
    assert_eq!(run(source, "Propagate", &[]), Value::Long(13));
    assert_eq!(text(&run(source, "CvErrData", &[])), "True:Error:10");
}

#[test]
fn option_explicit_runtime_diagnostics_and_no_explicit_dynamic() {
    let explicit = "Option Explicit\nFunction F() As Long\n    F = unknownVar + 1\nEnd Function\n";
    let program = program(explicit);
    assert!(
        program
            .diagnostics()
            .iter()
            .any(|diag| diag.code == "vba.semantic.undeclared_identifier")
    );
    let mut interpreter = Interpreter::new(program);
    let error = interpreter.run("F", &[]).expect_err("undeclared");
    assert_eq!(error.code(), "vba.runtime.undefined_name");

    let implicit = "Function F() As Long\n    x = 5\n    F = x + 1\nEnd Function\n";
    assert_eq!(run(implicit, "F", &[]), Value::Long(6));
}

#[test]
fn denied_constructs_at_runtime_and_placeholder_host_objects() {
    let shell_source = "Sub S()\n    Shell \"cmd\"\nEnd Sub\n";
    let error = run_err(shell_source, "S", &[]);
    assert_eq!(error.code(), "vba.sandbox.shell_blocked");

    let error = run_err(
        "Sub S()\n    CreateObject \"Scripting.Dictionary\"\nEnd Sub\n",
        "S",
        &[],
    );
    assert_eq!(error.code(), "vba.sandbox.createobject_blocked");

    let error = run_err("Sub S()\n    GetObject \"x\"\nEnd Sub\n", "S", &[]);
    assert_eq!(error.code(), "vba.sandbox.getobject_blocked");

    let error = run_err(
        "Sub S()\n    SaveSetting \"a\", \"b\", \"c\", \"d\"\nEnd Sub\n",
        "S",
        &[],
    );
    assert_eq!(error.code(), "vba.sandbox.registry_blocked");

    let error = run_err(
        "Function F() As Long\n    F = Range(\"A1\").Value\nEnd Function\n",
        "F",
        &[],
    );
    assert_eq!(error.code(), "vba.runtime.unsupported_host_object");

    let error = run_err(
        "Function F() As Long\n    F = Application.Version\nEnd Function\n",
        "F",
        &[],
    );
    assert_eq!(error.code(), "vba.runtime.unsupported_object_member");
}

#[test]
fn limits_fuel_depth_array_string() {
    let loop_source = "Sub Forever()\n    Do\n        x = x + 1\n    Loop\nEnd Sub\n";
    let prog = program(loop_source);
    let limits = ExecutionLimits {
        max_steps: 200,
        ..ExecutionLimits::default()
    };
    let mut interpreter = Interpreter::with_limits(prog, limits);
    let error = interpreter.run("Forever", &[]).expect_err("fuel");
    assert_eq!(error.code(), "vba.runtime.fuel_exhausted");

    let recursion = "Function Rec(ByVal n As Long) As Long\n    Rec = Rec(n + 1)\nEnd Function\n";
    let prog = program(recursion);
    let limits = ExecutionLimits {
        max_call_depth: 20,
        ..ExecutionLimits::default()
    };
    let mut interpreter = Interpreter::with_limits(prog, limits);
    let error = interpreter
        .run("Rec", &[Value::Long(0)])
        .expect_err("depth");
    assert_eq!(error.code(), "vba.runtime.call_depth_exceeded");

    let big_array =
        "Function Big() As Long\n    Dim a(1 To 100) As Long\n    Big = 1\nEnd Function\n";
    let prog = program(big_array);
    let limits = ExecutionLimits {
        max_array_cells: 10,
        ..ExecutionLimits::default()
    };
    let mut interpreter = Interpreter::with_limits(prog, limits);
    let error = interpreter.run("Big", &[]).expect_err("array");
    assert_eq!(error.code(), "vba.runtime.array_limit_exceeded");

    let big_string = "Function Big() As String\n    Big = Space(100)\nEnd Function\n";
    let prog = program(big_string);
    let limits = ExecutionLimits {
        max_string_bytes: 10,
        ..ExecutionLimits::default()
    };
    let mut interpreter = Interpreter::with_limits(prog, limits);
    let error = interpreter.run("Big", &[]).expect_err("string");
    assert_eq!(error.code(), "vba.runtime.string_limit_exceeded");
}

#[test]
fn string_functions_breadth() {
    let source = concat!(
        "Function S1() As String\n",
        "    S1 = Left(\"abcdef\", 3) & \"|\" & Right(\"abcdef\", 2) & \"|\" & Mid(\"abcdef\", 2, 3) & \"|\" & Mid(\"abcdef\", 5)\n",
        "End Function\n",
        "Function S2() As String\n",
        "    S2 = CStr(Len(\"héllo\")) & \"|\" & CStr(InStr(\"banana\", \"na\")) & \"|\" & CStr(InStr(3, \"banana\", \"na\")) & \"|\" & CStr(InStrRev(\"banana\", \"na\")) & \"|\" & CStr(StrComp(\"a\", \"b\"))\n",
        "End Function\n",
        "Function S3() As String\n",
        "    S3 = Replace(\"a-b-c\", \"-\", \"+\") & \"|\" & Join(Split(\"a,b,c\", \",\"), \";\") & \"|\" & Trim(\"  x  \") & \"|\" & LTrim(\"  x\") & \"|\" & RTrim(\"x  \")\n",
        "End Function\n",
        "Function S4() As String\n",
        "    S4 = LCase(\"AbC\") & \"|\" & UCase(\"AbC\") & \"|\" & StrReverse(\"abc\") & \"|\" & Space(3) & \"|\" & String(3, \"x\") & \"|\" & StrConv(\"hello world\", 3)\n",
        "End Function\n",
        "Function S5() As String\n",
        "    S5 = CStr(Asc(\"A\")) & \"|\" & Chr(66) & \"|\" & ChrW(67) & \"|\" & CStr(AscW(\"D\"))\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "S1", &[])), "abc|ef|bcd|ef");
    assert_eq!(text(&run(source, "S2", &[])), "5|3|3|5|-1");
    assert_eq!(text(&run(source, "S3", &[])), "a+b+c|a;b;c|x|x|x");
    assert_eq!(
        text(&run(source, "S4", &[])),
        "abc|ABC|cba|   |xxx|Hello World"
    );
    assert_eq!(text(&run(source, "S5", &[])), "65|B|C|68");
}

#[test]
fn split_join_filter_and_empty_cases() {
    let source = concat!(
        "Function F() As String\n",
        "    Dim parts() As String\n",
        "    parts = Split(\"alpha,beta,gamma\", \",\")\n",
        "    F = CStr(UBound(parts)) & \":\" & Join(parts, \"-\")\n",
        "End Function\n",
        "Function Flt() As String\n",
        "    Dim a() As String\n",
        "    a = Split(\"apple,banana,apricot\", \",\")\n",
        "    Flt = Join(Filter(a, \"ap\"), \",\")\n",
        "End Function\n",
        "Function Lim() As String\n",
        "    Lim = Join(Split(\"a,b,c,d\", \",\", 2), \"|\")\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "F", &[])), "2:alpha-beta-gamma");
    assert_eq!(text(&run(source, "Flt", &[])), "apple,apricot");
    assert_eq!(text(&run(source, "Lim", &[])), "a|b,c,d");
}

#[test]
fn hex_oct_str_val_and_escape_formats() {
    let source = concat!(
        "Function F() As String\n",
        "    F = Hex(255) & \"|\" & Hex(-1) & \"|\" & Oct(8) & \"|\" & Str(42) & \"|\" & Str(-3) & \"|\" & CStr(Val(\"  12.5abc\")) & \"|\" & CStr(Val(\"&HFF\"))\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "F", &[])), "FF|FFFF|10| 42|-3|12.5|255");
}
