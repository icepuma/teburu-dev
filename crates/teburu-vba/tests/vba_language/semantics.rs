use super::*;

#[test]
fn pseudo_fuzz_random_sources_and_expressions_never_panic() {
    let alphabet: Vec<char> = "abcXYZ0123_ \t\r\n'\"#&%$@()[]{}<>:=,.;!+\\^/*?日本語"
        .chars()
        .collect();
    let mut state = 0x1234_5678_9ABC_DEF0u64;
    for iteration in 0..250 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let length = (iteration * 29) % 200;
        let mut source = String::new();
        for _ in 0..length {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            source.push(alphabet[(state as usize) % alphabet.len()]);
        }
        let _ = parse_module(&source);
        if let Ok(program) = Program::from_source(&source) {
            let mut interpreter = Interpreter::with_limits(
                program,
                ExecutionLimits {
                    max_steps: 2_000,
                    max_call_depth: 16,
                    max_array_cells: 1_000,
                    max_string_bytes: 1_000,
                    max_collection_items: 100,
                    max_objects: 100,
                },
            );
            for name in ["Main", "F", "Test"] {
                let _ = interpreter.run(name, &[]);
            }
        }
    }
}

#[test]
fn parses_options_errors_and_as_new_type_ref() {
    let module = parse_module(
        "Option Explicit\nFunction F() As Long\n    Dim c As New Class1\n    F = 1\nEnd Function\n",
    )
    .expect("parses As New");
    let proc = module.procedures().next().expect("proc");
    let teburu_vba::StmtKind::Dim { decls, .. } = &proc.body[0].kind else {
        panic!("dim expected");
    };
    let type_ref = decls[0].type_name.as_ref().expect("type");
    assert_eq!(type_ref.name, "Class1");
    assert!(type_ref.is_new);

    let error = parse_module("Option Base 2\n").expect_err("bad base");
    assert_eq!(error.code(), "vba.parse.invalid_option");
    let error =
        parse_module("Function F()\nIf True Then\nEnd Function\n").expect_err("missing end if");
    assert!(matches!(
        error.code(),
        "vba.parse.missing_end" | "vba.parse.invalid_statement"
    ));
    let error = parse_module("Sub S()\nEnd With\nEnd Sub\n").expect_err("unexpected end with");
    assert_eq!(error.code(), "vba.parse.invalid_statement");
    let error = parse_module("#If 1 Then\nSub S()\nEnd Sub\n").expect_err("unterminated if");
    assert_eq!(error.code(), "vba.parse.missing_end");
    let error = parse_module("#Bogus X\n").expect_err("unsupported directive");
    assert_eq!(error.code(), "vba.parse.unsupported_construct");
    let error = parse_module("Sub S()\n    x = &HZZ\nEnd Sub\n").expect_err("invalid number");
    assert_eq!(error.code(), "vba.lex.invalid_number");
}

#[test]
fn typeof_is_and_object_identity() {
    let bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Function F() As String\n",
                "    Dim o As Class1, n As Object\n",
                "    Set o = New Class1\n",
                "    Dim a As String\n",
                "    a = CStr(TypeOf o Is Class1) & \":\" & CStr(TypeOf o Is Object) & \":\" & CStr(TypeOf n Is Nothing) & \":\" & CStr(o Is Nothing) & \":\" & CStr(o IsNot n) & \":\" & CStr(n Is Nothing)\n",
                "    F = a\n",
                "End Function\n",
                "Function G() As String\n",
                "    Dim c As Collection\n",
                "    Set c = New Collection\n",
                "    G = CStr(TypeOf c Is Collection) & \":\" & CStr(TypeOf c Is Object)\n",
                "End Function\n",
            ),
        ))
        .with_module(FixtureModule::class("Class1", "Public Value As Long\n"))
        .build()
        .expect("fixture");
    let project = VbaProject::parse(&bytes).expect("project");
    let program = Program::from_project(&project, &ParserLimits::default()).expect("program");
    let mut interpreter = Interpreter::new(program);
    assert_eq!(
        text(&interpreter.run("F", &[]).expect("F")),
        "True:True:True:False:True:True"
    );
    assert_eq!(text(&interpreter.run("G", &[]).expect("G")), "True:True");
}

#[test]
fn short_circuit_andalso_orelse_vs_eager_and_or() {
    let source = concat!(
        "Function Bump(ByRef counter As Long, ByVal result As Boolean) As Boolean\n",
        "    counter = counter + 1\n",
        "    Bump = result\n",
        "End Function\n",
        "Function ShortCircuit() As String\n",
        "    Dim calls As Long\n",
        "    Dim a As Boolean, b As Boolean\n",
        "    a = False AndAlso Bump(calls, True)\n",
        "    b = True OrElse Bump(calls, False)\n",
        "    ShortCircuit = CStr(a) & \":\" & CStr(b) & \":\" & CStr(calls)\n",
        "End Function\n",
        "Function Eager() As String\n",
        "    Dim calls As Long\n",
        "    Dim a As Boolean, b As Boolean\n",
        "    a = False And Bump(calls, True)\n",
        "    b = True Or Bump(calls, False)\n",
        "    Eager = CStr(a) & \":\" & CStr(b) & \":\" & CStr(calls)\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "ShortCircuit", &[])), "False:True:0");
    assert_eq!(text(&run(source, "Eager", &[])), "False:True:2");
}

#[test]
fn null_empty_and_three_valued_logic() {
    let source = concat!(
        "Function F() As String\n",
        "    Dim r As Variant\n",
        "    r = Null + 1\n",
        "    Dim a As String\n",
        "    a = TypeName(r) & \":\" & CStr(IsNull(r)) & \":\" & CStr(IsNull(Null = 1)) & \":\" & CStr(Null And False) & \":\" & CStr(IsNull(Null And True)) & \":\" & CStr(Null Or True)\n",
        "    a = a & \":\" & (\"a\" & Null) & \":\" & CStr(Empty = 0) & \":\" & CStr(Empty = \"\") & \":\" & CStr(Empty = False)\n",
        "    F = a\n",
        "End Function\n",
        "Function NullIf() As Long\n",
        "    On Error Resume Next\n",
        "    If Null Then\n",
        "        NullIf = 0\n",
        "    End If\n",
        "    NullIf = Err.Number\n",
        "End Function\n",
    );
    assert_eq!(
        text(&run(source, "F", &[])),
        "Null:True:True:False:True:True:a:True:True:True"
    );
    assert_eq!(run(source, "NullIf", &[]), Value::Long(94));
}

#[test]
fn numeric_types_longlong_currency_single_decimal_and_bitwise() {
    let source = concat!(
        "Function Types() As String\n",
        "    Dim big As LongLong, ptr As LongPtr\n",
        "    big = CLngLng(\"3000000000\")\n",
        "    ptr = CLngPtr(5)\n",
        "    Dim s As Single, c As Currency, d As Decimal\n",
        "    s = CSng(1.5)\n",
        "    c = CCur(10.005)\n",
        "    d = CDec(\"123.4500\")\n",
        "    Types = TypeName(big) & \":\" & CStr(big) & \":\" & TypeName(ptr) & \":\" & CStr(ptr) & \":\" & TypeName(s) & \":\" & TypeName(c) & \":\" & CStr(c) & \":\" & CStr(d) & \":\" & CStr(VarType(d))\n",
        "End Function\n",
        "Function Bits() As String\n",
        "    Bits = CStr(5 And 3) & \":\" & CStr(5 Or 3) & \":\" & CStr(5 Xor 3) & \":\" & CStr(5 Eqv 3) & \":\" & CStr(5 Imp 3) & \":\" & CStr(Not 0) & \":\" & CStr(Not True) & \":\" & CStr(Not 1 = 2)\n",
        "End Function\n",
        "Function HexNeg() As String\n",
        "    HexNeg = Hex(-1&) & \":\" & Hex(-2^31)\n",
        "End Function\n",
    );
    assert_eq!(
        text(&run(source, "Types", &[])),
        "LongLong:3000000000:LongPtr:5:Single:Currency:10.005:123.45:14"
    );
    assert_eq!(text(&run(source, "Bits", &[])), "1:7:6:-7:-5:-1:False:True");
    assert_eq!(text(&run(source, "HexNeg", &[])), "FFFFFFFF:80000000");
}

#[test]
fn array_edges_erase_typed_elements_and_errors() {
    let source = concat!(
        "Function EmptyArray() As String\n",
        "    Dim a As Variant\n",
        "    a = Array()\n",
        "    EmptyArray = CStr(LBound(a)) & \":\" & CStr(UBound(a))\n",
        "End Function\n",
        "Function DefaultBase() As String\n",
        "    Dim a(2) As Long\n",
        "    DefaultBase = CStr(LBound(a)) & \":\" & CStr(UBound(a))\n",
        "End Function\n",
        "Function EraseTest() As String\n",
        "    Dim a(1 To 2) As Long\n",
        "    a(1) = 7: a(2) = 8\n",
        "    Erase a\n",
        "    Dim b() As Long\n",
        "    ReDim b(1 To 2)\n",
        "    b(1) = 3\n",
        "    Erase b\n",
        "    On Error Resume Next\n",
        "    Dim ub As Long\n",
        "    ub = UBound(b)\n",
        "    EraseTest = CStr(a(1)) & \":\" & CStr(a(2)) & \":\" & CStr(Err.Number)\n",
        "End Function\n",
        "Function TypedAndErrors() As String\n",
        "    Dim a(1 To 2) As Long\n",
        "    a(1) = 2.6\n",
        "    On Error Resume Next\n",
        "    a(3) = 1\n",
        "    Dim e1 As Long\n",
        "    e1 = Err.Number\n",
        "    Err.Clear\n",
        "    Dim m(1 To 2, 1 To 2) As Long\n",
        "    Dim e2 As Long\n",
        "    e2 = 0\n",
        "    On Error Resume Next\n",
        "    Dim x As Variant\n",
        "    x = m(1)\n",
        "    e2 = Err.Number\n",
        "    TypedAndErrors = CStr(a(1)) & \":\" & CStr(e1) & \":\" & CStr(e2)\n",
        "End Function\n",
        "Function FixedReDim() As Long\n",
        "    Dim a(1 To 2) As Long\n",
        "    On Error Resume Next\n",
        "    ReDim Preserve a(1 To 3)\n",
        "    FixedReDim = Err.Number\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "EmptyArray", &[])), "0:-1");
    assert_eq!(text(&run(source, "DefaultBase", &[])), "0:2");
    assert_eq!(text(&run(source, "EraseTest", &[])), "0:0:9");
    assert_eq!(text(&run(source, "TypedAndErrors", &[])), "3:9:9");
    assert_eq!(run(source, "FixedReDim", &[]), Value::Long(10));
}

#[test]
fn option_compare_affects_replace_split_filter_and_instrrev() {
    let source = concat!(
        "Option Compare Text\n",
        "Function F() As String\n",
        "    F = Replace(\"aXbXc\", \"x\", \"-\") & \"|\" & Join(Split(\"aXbXc\", \"x\"), \",\") & \"|\" & Join(Filter(Split(\"Apple,banana,APRICOT\", \",\"), \"ap\"), \";\") & \"|\" & CStr(InStrRev(\"Banana\", \"NA\")) & \"|\" & CStr(InStr(1, \"abc\", \"B\", 0))\n",
        "End Function\n",
    );
    assert_eq!(
        text(&run(source, "F", &[])),
        "a-b-c|a,b,c|Apple;APRICOT|5|0"
    );
}

#[test]
fn byte_string_variants_ascii() {
    let source = concat!(
        "Function F() As String\n",
        "    F = CStr(Len(\"héllo\")) & \":\" & CStr(LenB(\"héllo\")) & \":\" & LeftB(\"abcdef\", 3) & \":\" & RightB(\"abcdef\", 2) & \":\" & MidB(\"abcdef\", 2, 3) & \":\" & CStr(InStrB(\"banana\", \"na\")) & \":\" & CStr(AscB(\"A\")) & \":\" & ChrB(66) & \":\" & AscW(\"€\") & \":\" & ChrW(8364)\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "F", &[])), "5:6:abc:ef:bcd:3:65:B:8364:€");
}

#[test]
fn format_more_patterns_and_datetime_formats() {
    let source = concat!(
        "Function F() As String\n",
        "    F = Format(1234.5, \"$#,##0.00\") & \"|\" & Format(-12, \"0;(0)\") & \"|\" & Format(0.5, \"#.##\") & \"|\" & Format(12.3, \"0.0%\")\n",
        "End Function\n",
        "Function D() As String\n",
        "    Dim dt As Date\n",
        "    dt = DateSerial(2020, 3, 5) + TimeSerial(14, 5, 6)\n",
        "    D = Format(dt, \"dddd, mmmm d, yyyy\") & \"|\" & Format(dt, \"m/d/yy h:mm AM/PM\") & \"|\" & FormatDateTime(dt, 1) & \"|\" & FormatDateTime(dt, 4)\n",
        "End Function\n",
        "Function N() As String\n",
        "    N = FormatNumber(1234.5, 1) & \"|\" & FormatNumber(-1234.5, 2, 0, -1, 0) & \"|\" & FormatPercent(-0.25, 0) & \"|\" & FormatCurrency(-1234.5, 2, 0, -1, -1)\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "F", &[])), "$1,234.50|(12)|.5|1230.0%");
    assert_eq!(
        text(&run(source, "D", &[])),
        "Thursday, March 5, 2020|3/5/20 2:05 PM|Thursday, March 5, 2020|14:05"
    );
    assert_eq!(
        text(&run(source, "N", &[])),
        "1,234.5|(1234.50)|-25%|($1,234.50)"
    );
}

#[test]
fn date_time_extended_intervals_and_errors() {
    let source = concat!(
        "Function F() As String\n",
        "    Dim d1 As Date, d2 As Date\n",
        "    d1 = DateSerial(2019, 12, 31) + TimeSerial(23, 0, 0)\n",
        "    d2 = DateSerial(2020, 1, 1) + TimeSerial(1, 30, 0)\n",
        "    F = CStr(DateDiff(\"yyyy\", d1, d2)) & \":\" & CStr(DateDiff(\"q\", DateSerial(2020, 3, 31), DateSerial(2020, 4, 1))) & \":\" & CStr(DateDiff(\"m\", d1, d2)) & \":\" & CStr(DateDiff(\"h\", d1, d2)) & \":\" & CStr(DateDiff(\"n\", d1, d2)) & \":\" & CStr(DateDiff(\"s\", d1, d2))\n",
        "End Function\n",
        "Function P() As String\n",
        "    Dim d As Date\n",
        "    d = DateSerial(2020, 1, 1)\n",
        "    P = CStr(DatePart(\"y\", DateSerial(2020, 3, 1))) & \":\" & CStr(DatePart(\"ww\", d)) & \":\" & MonthName(1, True) & \":\" & WeekdayName(2, True) & \":\" & WeekdayName(1, False, 2) & \":\" & CStr(Weekday(d, 2))\n",
        "End Function\n",
        "Function T() As String\n",
        "    T = CStr(CDbl(TimeSerial(25, 0, 0))) & \":\" & CStr(CDbl(TimeSerial(12, 90, 0)))\n",
        "End Function\n",
        "Function ErrRange() As Long\n",
        "    On Error Resume Next\n",
        "    Dim d As Date\n",
        "    d = DateAdd(\"m\", 1, DateSerial(9999, 12, 1))\n",
        "    ErrRange = Err.Number\n",
        "End Function\n",
        "Function ErrValue() As Long\n",
        "    On Error Resume Next\n",
        "    Dim d As Date\n",
        "    d = DateValue(\"not a date\")\n",
        "    ErrValue = Err.Number\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "F", &[])), "1:1:1:2:150:9000");
    assert_eq!(text(&run(source, "P", &[])), "61:1:Jan:Mon:Monday:3");
    assert_eq!(text(&run(source, "T", &[])), "0.041666666666666664:0.5625");
    assert_eq!(run(source, "ErrRange", &[]), Value::Long(5));
    assert_eq!(run(source, "ErrValue", &[]), Value::Long(13));
}

#[test]
fn financial_zero_rate_and_failure_diagnostics() {
    let source = concat!(
        "Function Zero() As String\n",
        "    Zero = CStr(FV(0, 10, -100, -500)) & \":\" & CStr(PV(0, 10, -100, -500)) & \":\" & CStr(Pmt(0, 10, 1000)) & \":\" & CStr(NPer(0, -100, 1000))\n",
        "End Function\n",
        "Function FailDDB() As Long\n",
        "    On Error Resume Next\n",
        "    Dim x As Double\n",
        "    x = DDB(2400, 300, 10, 11)\n",
        "    FailDDB = Err.Number\n",
        "End Function\n",
        "Function FailSLN() As Long\n",
        "    On Error Resume Next\n",
        "    Dim x As Double\n",
        "    x = SLN(100, 10, 0)\n",
        "    FailSLN = Err.Number\n",
        "End Function\n",
        "Function FailSYD() As Long\n",
        "    On Error Resume Next\n",
        "    Dim x As Double\n",
        "    x = SYD(100, 10, 5, 6)\n",
        "    FailSYD = Err.Number\n",
        "End Function\n",
        "Function FailNPV() As Long\n",
        "    On Error Resume Next\n",
        "    Dim x As Double\n",
        "    x = NPV(-1, 1, 2)\n",
        "    FailNPV = Err.Number\n",
        "End Function\n",
        "Function FailNPer() As Long\n",
        "    On Error Resume Next\n",
        "    Dim x As Double\n",
        "    x = NPer(0, 0, 1000)\n",
        "    FailNPer = Err.Number\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "Zero", &[])), "1500:1500:-100:10");
    assert_eq!(run(source, "FailDDB", &[]), Value::Long(5));
    assert_eq!(run(source, "FailSLN", &[]), Value::Long(11));
    assert_eq!(run(source, "FailSYD", &[]), Value::Long(5));
    assert_eq!(run(source, "FailNPV", &[]), Value::Long(11));
    assert_eq!(run(source, "FailNPer", &[]), Value::Long(5));
}

#[test]
fn host_pending_request_and_seed_source() {
    struct PendingHost {
        seed: u64,
    }
    impl HostServices for PendingHost {
        fn now_serial(&mut self) -> Option<f64> {
            None
        }
        fn random_seed(&mut self) -> Option<u64> {
            Some(self.seed)
        }
        fn request_input(&mut self, request: &VbaInputRequest) -> HostReply<String> {
            HostReply::Pending(teburu_vba::PendingRequest::new(
                "req-1",
                teburu_vba::RequestKind::Input,
                request.prompt.clone(),
                "test",
            ))
        }
        fn emit_message(&mut self, _message: &VbaMessage) -> bool {
            false
        }
    }
    let program_a = program("Function F() As Single\n    Randomize\n    F = Rnd\nEnd Function\n");
    let mut interp_a = Interpreter::with_host(
        program_a,
        ExecutionLimits::default(),
        Box::new(PendingHost { seed: 99 }),
    );
    let a = interp_a.run("F", &[]).expect("seed");
    let program_b = program("Function F() As Single\n    Randomize\n    F = Rnd\nEnd Function\n");
    let mut interp_b = Interpreter::with_host(
        program_b,
        ExecutionLimits::default(),
        Box::new(PendingHost { seed: 99 }),
    );
    let b = interp_b.run("F", &[]).expect("seed");
    assert_eq!(a, b);

    let program_c =
        program("Function F() As String\n    F = InputBox(\"Question\")\nEnd Function\n");
    let mut interp_c = Interpreter::with_host(
        program_c,
        ExecutionLimits::default(),
        Box::new(PendingHost { seed: 1 }),
    );
    let error = interp_c.run("F", &[]).expect_err("pending");
    assert_eq!(error.code(), "vba.runtime.suspended");
    assert!(matches!(error, RuntimeError::Suspended(_)));
}

#[test]
fn error_propagation_resume_retry_and_handler_error() {
    let source = concat!(
        "Function PlainResume() As Long\n",
        "    Dim d As Long, x As Long\n",
        "    On Error GoTo Handler\n",
        "    d = 0\n",
        "    x = 10 \\ d\n",
        "    PlainResume = x\n",
        "    Exit Function\n",
        "Handler:\n",
        "    d = 2\n",
        "    Resume\n",
        "End Function\n",
        "Function HandlerFails() As Long\n",
        "    On Error Resume Next\n",
        "    HandlerFails = 0\n",
        "    On Error GoTo BadHandler\n",
        "    Err.Raise 5\n",
        "    Exit Function\n",
        "BadHandler:\n",
        "    Err.Raise 13\n",
        "    Resume Next\n",
        "End Function\n",
        "Function CallerCatchesHandlerFailure() As Long\n",
        "    On Error Resume Next\n",
        "    CallerCatchesHandlerFailure = HandlerFails()\n",
        "    CallerCatchesHandlerFailure = Err.Number\n",
        "End Function\n",
        "Function DisableHandler() As String\n",
        "    On Error Resume Next\n",
        "    Dim x As Long\n",
        "    x = 1 / 0\n",
        "    Dim first As Long\n",
        "    first = Err.Number\n",
        "    On Error GoTo 0\n",
        "    Err.Clear\n",
        "    Dim second As Long\n",
        "    second = Err.Number\n",
        "    DisableHandler = CStr(first) & \":\" & CStr(second)\n",
        "End Function\n",
    );
    assert_eq!(run(source, "PlainResume", &[]), Value::Long(5));
    assert_eq!(
        run(source, "CallerCatchesHandlerFailure", &[]),
        Value::Long(13)
    );
    assert_eq!(text(&run(source, "DisableHandler", &[])), "11:0");
}
