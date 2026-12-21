use super::*;

#[test]
fn format_family_common_patterns_and_unsupported() {
    let source = concat!(
        "Function F1() As String\n",
        "    F1 = Format(1234.5, \"#,##0.00\") & \"|\" & Format(0.5, \"0%\") & \"|\" & Format(255, \"000\")\n",
        "End Function\n",
        "Function F2() As String\n",
        "    F2 = FormatNumber(1234.567, 2) & \"|\" & FormatPercent(0.125, 1) & \"|\" & FormatCurrency(12.5, 2)\n",
        "End Function\n",
        "Function F3() As String\n",
        "    F3 = Format(DateSerial(2020, 1, 2), \"yyyy-mm-dd\") & \"|\" & FormatDateTime(DateSerial(2020, 1, 2), 2)\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "F1", &[])), "1,234.50|50%|255");
    assert_eq!(text(&run(source, "F2", &[])), "1,234.57|12.5%|$12.50");
    assert_eq!(text(&run(source, "F3", &[])), "2020-01-02|1/2/2020");
    assert_eq!(
        text(&run(
            "Function F() As String\nF = Format(1, \"??\")\nEnd Function\n",
            "F",
            &[]
        )),
        " 1"
    );
    let error = run_err(
        "Function Bad() As String\n    Bad = Format(1, \"[DBNum1]0\")\nEnd Function\n",
        "Bad",
        &[],
    );
    assert_eq!(error.code(), "vba.runtime.unsupported_format");
}

#[test]
fn math_functions_and_domain_errors() {
    let source = concat!(
        "Function M() As String\n",
        "    M = CStr(Abs(-3)) & \"|\" & CStr(Int(-1.2)) & \"|\" & CStr(Fix(-1.2)) & \"|\" & CStr(Sgn(-7)) & \"|\" & CStr(Round(1.235, 2)) & \"|\" & CStr(Round(2.675, 2))\n",
        "End Function\n",
        "Function Trig() As Double\n",
        "    Trig = Sqr(16) + Exp(0) + Log(1) + Sin(0) + Cos(0) + Tan(0) + Atan(0)\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "M", &[])), "3|-2|-1|-1|1.24|2.68");
    // Round banker's at binary representation: 2.675 -> check deterministic
    // via explicit 2.5/3.5 cases in other test; Trig = 4+1+0+0+1+0+0 = 6.
    assert_close(&run(source, "Trig", &[]), 6.0);
    let error = run_err(
        "Function F() As Double\n    F = Sqr(-1)\nEnd Function\n",
        "F",
        &[],
    );
    assert_eq!(error.vba_number(), Some(5));
    let error = run_err(
        "Function F() As Double\n    F = Log(0)\nEnd Function\n",
        "F",
        &[],
    );
    assert_eq!(error.vba_number(), Some(5));
}

#[test]
fn financial_functions_values() {
    let source = concat!(
        "Function FVTest() As Double\n",
        "    FVTest = FV(0.06 / 12, 10, -200, -500, 1)\n",
        "End Function\n",
        "Function PMTTest() As Double\n",
        "    PMTTest = Pmt(0.08 / 12, 10, 10000)\n",
        "End Function\n",
        "Function PVTest() As Double\n",
        "    PVTest = PV(0.08 / 12, 240, 500)\n",
        "End Function\n",
        "Function NPerTest() As Double\n",
        "    NPerTest = NPer(0.12 / 12, -100, -1000, 10000)\n",
        "End Function\n",
        "Function NPVTest() As Double\n",
        "    NPVTest = NPV(0.1, -10000, 3000, 4200, 6800)\n",
        "End Function\n",
        "Function IRRTest() As Double\n",
        "    IRRTest = IRR(Array(-70000, 12000, 15000, 18000, 21000, 26000))\n",
        "End Function\n",
        "Function MIRRTest() As Double\n",
        "    MIRRTest = MIRR(Array(-120000, 39000, 30000, 21000, 37000, 46000), 0.1, 0.12)\n",
        "End Function\n",
        "Function RateTest() As Double\n",
        "    RateTest = Rate(48, -200, 8000)\n",
        "End Function\n",
        "Function SLNTest() As Double\n",
        "    SLNTest = SLN(30000, 7500, 10)\n",
        "End Function\n",
        "Function SYDTest() As Double\n",
        "    SYDTest = SYD(30000, 7500, 10, 1)\n",
        "End Function\n",
        "Function DDBTest() As Double\n",
        "    DDBTest = DDB(2400, 300, 10, 1, 2)\n",
        "End Function\n",
        "Function IPmtTest() As Double\n",
        "    IPmtTest = IPmt(0.1 / 12, 1, 36, 8000)\n",
        "End Function\n",
        "Function PPmtTest() As Double\n",
        "    PPmtTest = PPmt(0.1 / 12, 1, 36, 8000)\n",
        "End Function\n",
    );
    assert_close(&run(source, "FVTest", &[]), 2581.403374060136);
    assert_close(&run(source, "PMTTest", &[]), -1037.03208935916);
    assert_close(&run(source, "PVTest", &[]), -59777.1458511875);
    assert_close(&run(source, "NPerTest", &[]), 60.0821228537617);
    assert_close(&run(source, "NPVTest", &[]), 1188.44341233522);
    assert_close(&run(source, "IRRTest", &[]), 0.0866309480365316);
    assert_close(&run(source, "MIRRTest", &[]), 0.126094130365907);
    assert_close(&run(source, "RateTest", &[]), 0.0077014724882018);
    assert_close(&run(source, "SLNTest", &[]), 2250.0);
    assert_close(&run(source, "SYDTest", &[]), 4090.90909090909);
    assert_close(&run(source, "DDBTest", &[]), 480.0);
    assert_close(&run(source, "IPmtTest", &[]), -66.6666666666667);
    assert_close(&run(source, "PPmtTest", &[]), -191.47083088403394);

    let error = run_err(
        "Function F() As Double\n    F = IRR(Array(1, 2, 3))\nEnd Function\n",
        "F",
        &[],
    );
    assert_eq!(error.vba_number(), Some(5));
}

#[test]
fn date_time_functions_and_injected_clock() {
    let source = concat!(
        "Function D() As String\n",
        "    D = CStr(CDbl(DateSerial(2020, 13, 1))) & \"|\" & CStr(CDbl(DateSerial(2020, 1, 0))) & \"|\" & CStr(Day(DateSerial(2020, 1, 31))) & \"|\" & CStr(Month(DateSerial(2020, 12, 1))) & \"|\" & CStr(Year(DateSerial(2021, 1, 1)))\n",
        "End Function\n",
        "Function AddDiff() As String\n",
        "    Dim d As Date\n",
        "    d = DateSerial(2020, 1, 31)\n",
        "    AddDiff = CStr(CDbl(DateAdd(\"m\", 1, d))) & \"|\" & CStr(CDbl(DateAdd(\"d\", 10, d))) & \"|\" & CStr(DateDiff(\"d\", d, DateAdd(\"d\", 10, d))) & \"|\" & CStr(DateDiff(\"m\", DateSerial(2020, 1, 31), DateSerial(2020, 2, 1)))\n",
        "End Function\n",
        "Function Parts() As String\n",
        "    Dim d As Date\n",
        "    d = DateSerial(2020, 3, 1) + TimeSerial(13, 30, 15)\n",
        "    Parts = CStr(DatePart(\"q\", d)) & \"|\" & CStr(DatePart(\"w\", DateSerial(2020, 1, 5))) & \"|\" & CStr(Weekday(DateSerial(2020, 1, 5))) & \"|\" & MonthName(2) & \"|\" & WeekdayName(1) & \"|\" & Format(d, \"yyyy-mm-dd hh:nn:ss\")\n",
        "End Function\n",
        "Function Parse() As String\n",
        "    Parse = CStr(CDbl(DateValue(\"2020-01-02\"))) & \"|\" & CStr(CDbl(CDate(\"1/2/2020 3:45 PM\"))) & \"|\" & CStr(CDbl(TimeValue(\"15:45\")))\n",
        "End Function\n",
        "Function Clock() As String\n",
        "    Clock = CStr(Date) & \"|\" & CStr(Time) & \"|\" & CStr(Now) & \"|\" & CStr(Timer)\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "D", &[])), "44197|43830|31|12|2021");
    assert_eq!(text(&run(source, "AddDiff", &[])), "43890|43871|10|1");
    assert_eq!(
        text(&run(source, "Parts", &[])),
        "1|1|1|February|Sunday|2020-03-01 13:30:15"
    );
    assert_eq!(
        text(&run(source, "Parse", &[])),
        "43832|43832.65625|0.65625"
    );
    let host = CaptureHost::new();
    let result = run_host(source, "Clock", &[], Box::new(host));
    assert_eq!(text(&result), "1/01/2020|12:00:00|1/01/2020 12:00:00|43200");
    let error = run_host_err(
        "Function F() As Date\n    F = Now\nEnd Function\n",
        "F",
        &[],
        Box::new(FixedHost::without_clock()),
    );
    assert_eq!(error.code(), "vba.capability.clock_unavailable");
}

#[test]
fn misc_iif_choose_switch_partition_colors() {
    let source = concat!(
        "Function inc(ByRef x As Long) As Long\n",
        "    x = x + 1\n",
        "    inc = x\n",
        "End Function\n",
        "Function IIfTest() As Long\n",
        "    Dim calls As Long\n",
        "    calls = 0\n",
        "    Dim r As Variant\n",
        "    r = IIf(True, inc(calls), inc(calls))\n",
        "    IIfTest = calls\n",
        "End Function\n",
        "Function ChooseSwitch() As String\n",
        "    ChooseSwitch = CStr(Choose(2, \"a\", \"b\", \"c\")) & \"|\" & CStr(IsNull(Choose(9, \"a\"))) & \"|\" & CStr(Switch(False, \"x\", True, \"y\")) & \"|\" & CStr(IsNull(Switch(False, 1)))\n",
        "End Function\n",
        "Function Misc() As String\n",
        "    Misc = Partition(20, 0, 100, 10) & \"|\" & CStr(RGB(1, 2, 3)) & \"|\" & CStr(QBColor(9)) & \"|\" & Partition(200, 0, 100, 10)\n",
        "End Function\n",
    );
    // VBA IIf is eager: both branches evaluate, so calls == 2.
    assert_eq!(run(source, "IIfTest", &[]), Value::Long(2));
    assert_eq!(text(&run(source, "ChooseSwitch", &[])), "b|True|y|True");
    assert_eq!(text(&run(source, "Misc", &[])), " 20: 29|197121|255|");
}

#[test]
fn rng_deterministic_seed_repeat_and_negative() {
    let source = concat!(
        "Function Seq() As String\n",
        "    Randomize 42\n",
        "    Dim a As Single, b As Single, c As Single, d As Single\n",
        "    a = Rnd()\n",
        "    b = Rnd()\n",
        "    c = Rnd(0)\n",
        "    d = Rnd(-7)\n",
        "    Seq = CStr(a) & \"|\" & CStr(b) & \"|\" & CStr(c) & \"|\" & CStr(d)\n",
        "End Function\n",
        "Function DefaultSeed() As Single\n",
        "    Randomize\n",
        "    DefaultSeed = Rnd\n",
        "End Function\n",
    );
    let first = text(&run(source, "Seq", &[])).to_string();
    let second = text(&run(source, "Seq", &[])).to_string();
    assert_eq!(first, second);
    let parts: Vec<&str> = first.split('|').collect();
    assert_eq!(parts.len(), 4);
    assert_eq!(parts[1], parts[2], "Rnd(0) repeats last value");
    let value: f32 = parts[0].parse().expect("float");
    assert!((0.0..1.0).contains(&value));
    let default_a = num(&run(source, "DefaultSeed", &[]));
    assert!((0.0..1.0).contains(&default_a));
}

#[test]
fn collection_operations() {
    let source = concat!(
        "Function Coll() As String\n",
        "    Dim c As Collection\n",
        "    Set c = New Collection\n",
        "    c.Add \"one\", \"k1\"\n",
        "    c.Add \"two\"\n",
        "    c.Add \"three\", , 1\n",
        "    Dim s As String, v As Variant\n",
        "    s = CStr(c.Count) & \":\" & CStr(c.Item(1)) & \":\" & CStr(c.Item(\"k1\")) & \":\" & CStr(c(\"k1\")) & \":\" & CStr(TypeName(c))\n",
        "    For Each v In c\n",
        "        s = s & v\n",
        "    Next v\n",
        "    c.Remove 2\n",
        "    Coll = s & \":\" & CStr(c.Count)\n",
        "End Function\n",
        "Function DupKey() As Long\n",
        "    Dim c As Collection\n",
        "    Set c = New Collection\n",
        "    c.Add 1, \"a\"\n",
        "    On Error Resume Next\n",
        "    c.Add 2, \"a\"\n",
        "    DupKey = Err.Number\n",
        "End Function\n",
    );
    assert_eq!(
        text(&run(source, "Coll", &[])),
        "3:three:one:one:Collectionthreeonetwo:2"
    );
    assert_eq!(run(source, "DupKey", &[]), Value::Long(457));
}

#[test]
fn msgbox_inputbox_environ_capability_bridge() {
    let source = concat!(
        "Function Ask() As String\n",
        "    Dim name As Variant\n",
        "    name = InputBox(\"Name?\", \"Title\", \"default\")\n",
        "    Ask = CStr(name) & \"|\" & CStr(MsgBox(\"Hello\", 0, \"T\")) & \"|\" & Environ(\"HOME\")\n",
        "End Function\n",
    );
    let mut host = CaptureHost::new();
    host.env.insert("HOME".to_string(), "/sandbox".to_string());
    let messages = Rc::clone(&host.messages);
    host.inputs.borrow_mut().push("Alice".to_string());
    let result = run_host(source, "Ask", &[], Box::new(host));
    assert_eq!(text(&result), "Alice|1|/sandbox");
    let captured = messages.borrow();
    assert_eq!(captured.len(), 1);
    assert_eq!(captured[0].prompt, "Hello");
    assert_eq!(captured[0].title, "T");

    let error = run_host_err(
        "Function F() As Long\n    F = MsgBox(\"hi\")\nEnd Function\n",
        "F",
        &[],
        Box::new(FixedHost::without_clock()),
    );
    assert_eq!(error.code(), "vba.capability.message_unavailable");

    let error = run_host_err(
        "Function F() As String\n    F = InputBox(\"Q?\")\nEnd Function\n",
        "F",
        &[],
        Box::new(FixedHost::without_clock()),
    );
    assert_eq!(error.code(), "vba.capability.input_unavailable");

    let error = run_host_err(
        "Function F() As String\n    F = Environ(\"PATH\")\nEnd Function\n",
        "F",
        &[],
        Box::new(FixedHost::without_clock()),
    );
    assert_eq!(error.code(), "vba.capability.environment_unavailable");
}

#[test]
fn host_placeholder_and_generic_unsupported_members_never_panic() {
    let sources = [
        "Function F() As Long\n    F = ActiveSheet.Cells(1, 1).Value\nEnd Function\n",
        "Function F() As Long\n    F = ThisWorkbook.Worksheets(1).Range(\"A1\")\nEnd Function\n",
        "Sub F()\n    Debug.Print \"x\"\nEnd Sub\n",
    ];
    for source in sources {
        let program = program(source);
        let mut interpreter = Interpreter::new(program);
        let result = interpreter.run("F", &[]);
        assert!(
            result.is_err(),
            "source should fail deterministically: {source}"
        );
        let error = result.expect_err("err");
        assert!(
            error.code().starts_with("vba.runtime.") || error.code().starts_with("vba.sandbox."),
            "unexpected code {}",
            error.code()
        );
    }
}

#[test]
fn text_compare_keeps_offsets_of_the_original_string() {
    // These characters change their UTF-8 length when they are folded.
    let cases = [
        (
            "Join(Split(\"a\u{e9}b,cc,d\", \",\", -1, 1), \"|\")",
            "a\u{e9}b|cc|d",
        ),
        (
            "Join(Split(\"\u{130}\u{130}x\u{130}Xc\", \"X\", -1, 1), \"|\")",
            "\u{130}\u{130}|\u{130}|c",
        ),
        ("Join(Split(\"aXbxc\", \"x\", 2, 1), \"|\")", "a|bxc"),
        ("Join(Split(\"axbx\", \"X\", -1, 1), \"|\")", "a|b|"),
        ("InStr(1, \"\u{130}\u{130}\u{130}\u{130}a\", \"A\", 1)", "5"),
        ("InStr(2, \"\u{212a}\u{212a}b\", \"B\", 1)", "3"),
        ("InStr(1, \"abc\", \"\", 1)", "1"),
        (
            "Replace(\"\u{130}a\u{130}A\u{e9}\", \"a\", \"-\", 1, -1, 1)",
            "\u{130}-\u{130}-\u{e9}",
        ),
        ("Replace(\"aaaa\", \"a\", \"b\", 2, 2)", "abba"),
        ("Replace(\"aa\", \"a\", \"b\", 3)", "aa"),
        ("Replace(\"aa\", \"a\", \"b\", 4)", ""),
    ];
    for (expression, expected) in cases {
        let source = format!("Function F()\nF = CStr({expression})\nEnd Function\n");
        assert_eq!(text(&run(&source, "F", &[])), expected, "{expression}");
    }
}

#[test]
fn replace_and_join_stop_at_the_string_limit() {
    let limits = || ExecutionLimits {
        max_string_bytes: 1000,
        ..ExecutionLimits::default()
    };
    // The reported size shows how far the result grew before the check.
    for expression in [
        "Replace(String(900, \"a\"), \"a\", String(900, \"b\"))",
        "Join(Array(String(900, \"a\"), String(900, \"a\"), String(900, \"a\")), \"\")",
    ] {
        let source = format!("Function F()\nF = {expression}\nEnd Function\n");
        let error = Interpreter::with_limits(program(&source), limits())
            .run("F", &[])
            .expect_err("limit");
        assert_eq!(
            error,
            RuntimeError::StringLimitExceeded {
                bytes: 1800,
                limit: 1000
            },
            "{expression}"
        );
    }
}

#[test]
fn collection_keys_use_one_case_folding() {
    let source = concat!(
        "Function F()\n",
        "Dim c As New Collection\n",
        "On Error Resume Next\n",
        "c.Add 1, \"\u{c4}b\"\n",
        "c.Add 2, \"\u{e4}B\"\n",
        "F = Err.Number & \":\" & c.Count & \":\" & c(\"\u{e4}B\")\n",
        "c.Remove \"\u{c4}B\"\n",
        "c.Add 3, \"\u{e4}b\"\n",
        "F = F & \":\" & c.Count & \":\" & c(\"\u{c4}B\")\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "F", &[])), "457:1:1:1:3");
}

#[test]
fn wide_integers_and_currency_convert_exactly() {
    let long_long = Value::LongLong;
    let cases = [
        (
            "CLngLng(\"9007199254740993\")",
            long_long(9_007_199_254_740_993),
        ),
        (
            "CLngLng(CLngLng(\"9007199254740993\"))",
            long_long(9_007_199_254_740_993),
        ),
        ("CLngLng(\"9223372036854775807\")", long_long(i64::MAX)),
        (
            "CLngLng(CDec(\"9007199254740992.5\"))",
            long_long(9_007_199_254_740_992),
        ),
        (
            "CLngLng(CDec(\"-9007199254740993.5\"))",
            long_long(-9_007_199_254_740_994),
        ),
        (
            "CLngLng(CCur(\"90071992547409.5\"))",
            long_long(90_071_992_547_410),
        ),
        (
            "CCur(\"90071992547409.9301\")",
            Value::Currency(900_719_925_474_099_301),
        ),
        ("CCur(CDec(\"0.00005\"))", Value::Currency(0)),
        ("CCur(CDec(\"0.00015\"))", Value::Currency(2)),
        (
            "CCur(CLngLng(\"900719925474099\"))",
            Value::Currency(9_007_199_254_740_990_000),
        ),
        ("CLngLng(10000000000) \\ 2", long_long(5_000_000_000)),
        (
            "CLngLng(\"9007199254740993\") Mod 7",
            long_long(9_007_199_254_740_993 % 7),
        ),
        ("CLngLng(7) \\ 2.5", long_long(3)),
        ("7 \\ 2", Value::Long(3)),
        ("True + True", Value::Integer(-2)),
        ("True - True", Value::Integer(0)),
        ("True * True", Value::Integer(1)),
        ("CInt(2.5)", Value::Integer(2)),
        ("CLng(\" 3.5 \")", Value::Long(4)),
        ("CLng(\"&H10\")", Value::Long(16)),
    ];
    for (expression, expected) in cases {
        let source = format!("Function F()\nF = {expression}\nEnd Function\n");
        assert_eq!(run(&source, "F", &[]), expected, "{expression}");
    }
    for expression in [
        "CLngLng(\"9223372036854775808\")",
        "CLngLng(9223372036854775808#)",
        "CCur(\"922337203685477.5808\")",
        "CLngLng(\"-9223372036854775808\") \\ -1",
        "CLng(\"2147483648\")",
    ] {
        let source = format!("Function F()\nF = {expression}\nEnd Function\n");
        let error = Interpreter::new(program(&source))
            .run("F", &[])
            .expect_err(expression);
        assert!(
            matches!(error, RuntimeError::Vba { number: 6, .. }),
            "{expression}: {error}"
        );
    }
}
