//! Runtime-library gap closure tests (M10-38): Format/Format* patterns,
//! byte-string code-page policy, host controls, sandbox diagnostics, financial,
//! date, conversion, and collection edge cases.

use teburu_vba::{
    CapabilityResult, DefaultHost, ExecutionEvent, ExecutionLimits, FixedHost, HostReply,
    HostServices, Interpreter, Program, RuntimeError, SandboxHost, Value,
};

fn program(source: &str) -> Program {
    Program::from_source(source).expect("program parses")
}

fn run_with_host(
    source: &str,
    function: &str,
    host: Box<dyn HostServices>,
) -> Result<Value, RuntimeError> {
    let mut interpreter = Interpreter::with_host(program(source), ExecutionLimits::default(), host);
    interpreter.run(function, &[])
}

fn run(source: &str, function: &str) -> Value {
    let mut interpreter = Interpreter::with_host(
        program(source),
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.run(function, &[]).unwrap_or_else(|error| {
        panic!(
            "run failed: {error:?}\ndiagnostics: {:?}",
            interpreter.program().diagnostics()
        )
    })
}

fn run_err(source: &str, function: &str) -> RuntimeError {
    let mut interpreter = Interpreter::with_host(
        program(source),
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter
        .run(function, &[])
        .expect_err("expected runtime error")
}

fn run_fixed_err(source: &str, function: &str, host: FixedHost) -> RuntimeError {
    run_with_host(source, function, Box::new(host)).expect_err("expected runtime error")
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "test helper takes owned Value for concise assertions"
)]
fn text(value: Value) -> String {
    value.to_vba_string().expect("string conversion")
}

fn eval_text(expression: &str) -> String {
    let source = format!("Function F() As String\n    F = {expression}\nEnd Function\n");
    text(run(&source, "F"))
}

fn eval_err(expression: &str) -> RuntimeError {
    let source = format!("Function F() As String\n    F = {expression}\nEnd Function\n");
    run_err(&source, "F")
}

// ---------------------------------------------------------------------------
// Format / Format* family
// ---------------------------------------------------------------------------

#[test]
fn format_scientific_named_and_user_patterns() {
    assert_eq!(eval_text("Format(1234.5, \"Scientific\")"), "1.23E+03");
    assert_eq!(eval_text("Format(-1234.5, \"Scientific\")"), "-1.23E+03");
    assert_eq!(eval_text("Format(1234.5, \"0.00E+00\")"), "1.23E+03");
    assert_eq!(eval_text("Format(0.0123, \"0.00e-00\")"), "1.23e-02");
    assert_eq!(eval_text("Format(0, \"0.0E+00\")"), "0.0E+00");
}

#[test]
fn format_question_mark_and_digit_placeholders() {
    assert_eq!(eval_text("Format(1, \"??\")"), " 1");
    assert_eq!(eval_text("Format(12, \"???\")"), " 12");
    assert_eq!(eval_text("Format(1.2, \"0.??\")"), "1.2 ");
    assert_eq!(eval_text("Format(1234.5, \"?###.##\")"), "1234.5");
    assert_eq!(eval_text("Format(5, \"000\")"), "005");
    assert_eq!(eval_text("Format(5, \"###\")"), "5");
    assert_eq!(eval_text("Format(0, \"#\")"), "");
}

#[test]
fn format_string_placeholders_case_and_alignment() {
    assert_eq!(eval_text("Format(\"HELLO\", \"<\")"), "hello");
    assert_eq!(eval_text("Format(\"hello\", \">\")"), "HELLO");
    assert_eq!(eval_text("Format(\"abc\", \"@@@\")"), "abc");
    assert_eq!(eval_text("Format(\"ab\", \"@@@\")"), " ab");
    assert_eq!(eval_text("Format(\"abcde\", \"@@\")"), "de");
    assert_eq!(eval_text("Format(\"abcde\", \"!@@\")"), "ab");
    assert_eq!(eval_text("Format(\"abc\", \"&&&\")"), "abc");
    assert_eq!(eval_text("Format(\"ab\", \"&&&\")"), "ab");
    assert_eq!(eval_text("Format(\"ab\", \"@@-@@\")"), "  -ab");
    assert_eq!(eval_text("Format(123, \"@@@\")"), "123");
}

#[test]
fn format_conditional_sections_select_first_matching_condition() {
    assert_eq!(
        eval_text("Format(150, \"[>=100]\"\"BIG\"\";\"\"small\"\"\")"),
        "BIG"
    );
    assert_eq!(
        eval_text("Format(50, \"[>=100]\"\"BIG\"\";\"\"small\"\"\")"),
        "small"
    );
    assert_eq!(eval_text("Format(-5, \"[<0]\"\"-\"\"0;0\")"), "-5");
    assert_eq!(eval_text("Format(0, \"[=0]\"\"zero\"\";0\")"), "zero");
    assert_eq!(
        eval_text("Format(7, \"[>10]\"\"A\"\";[>5]\"\"B\"\";\"\"C\"\"\")"),
        "B"
    );
    let error = eval_err("Format(5, \"[<0]\"\"neg\"\"\")");
    assert_eq!(error.code(), "vba.runtime.unsupported_format");
}

#[test]
fn format_four_sections_zero_negative_and_null() {
    assert_eq!(eval_text("Format(5, \"0;neg;zero;null\")"), "5");
    assert_eq!(eval_text("Format(-5, \"0;neg;zero;null\")"), "neg");
    assert_eq!(eval_text("Format(0, \"0;neg;zero;null\")"), "zero");
    assert_eq!(eval_text("Format(Null, \"0;neg;zero;null\")"), "null");
    let source = "Function F() As Variant\n    F = Format(Null, \"0\")\nEnd Function\n";
    assert_eq!(run(source, "F"), Value::Null);
    assert_eq!(eval_text("Format(-12, \"0;(0)\")"), "(12)");
    assert_eq!(eval_text("Format(5, \"0;\")"), "5");
}

#[test]
fn format_color_currency_bracket_tags_and_literals() {
    assert_eq!(eval_text("Format(12.5, \"[Red]$#,##0.00\")"), "$12.50");
    assert_eq!(eval_text("Format(12.5, \"[Blue][>=0]0.0\")"), "12.5");
    assert_eq!(eval_text("Format(12.5, \"[Color10]0.0\")"), "12.5");
    assert_eq!(eval_text("Format(12.5, \"[$€-407]#,##0.00\")"), "€12.50");
    assert_eq!(eval_text("Format(12.5, \"[$$-409]0.00\")"), "$12.50");
    assert_eq!(eval_text("Format(1000000, \"#,##0,,\")"), "1");
    assert_eq!(eval_text("Format(1234567, \"#,##0,\")"), "1,235");
}

#[test]
fn format_dbnum_fill_alignment_and_unknown_tags_fail_typed() {
    for expression in [
        "Format(1, \"[DBNum1]0\")",
        "Format(1, \"[DBNum2]0\")",
        "Format(1, \"[h]0\")",
        "Format(1, \"0*\")",
        "Format(1, \"0_\")",
        "Format(1, \"[Bogus]0\")",
        "Format(1, \"[Red\")",
        "Format(1, \"0;0;0;0;0\")",
        "Format(\"x\", \"@@@;@@@;@@@\")",
    ] {
        let error = eval_err(expression);
        assert_eq!(
            error.code(),
            "vba.runtime.unsupported_format",
            "expression {expression}"
        );
    }
}

#[test]
fn format_named_numeric_and_date_formats_matrix() {
    assert_eq!(eval_text("Format(1234.5, \"General Number\")"), "1234.5");
    assert_eq!(eval_text("Format(1234.5, \"Fixed\")"), "1234.50");
    assert_eq!(eval_text("Format(1234.5, \"Standard\")"), "1,234.50");
    assert_eq!(eval_text("Format(0.125, \"Percent\")"), "12.50%");
    assert_eq!(eval_text("Format(-12.5, \"Currency\")"), "($12.50)");
    assert_eq!(eval_text("Format(0, \"Yes/No\")"), "No");
    assert_eq!(eval_text("Format(-1, \"Yes/No\")"), "Yes");
    assert_eq!(eval_text("Format(0, \"True/False\")"), "False");
    assert_eq!(eval_text("Format(1, \"True/False\")"), "True");
    assert_eq!(eval_text("Format(0, \"On/Off\")"), "Off");
    assert_eq!(eval_text("Format(1, \"On/Off\")"), "On");
    assert_eq!(eval_text("Format(\"yes\", \"Yes/No\")"), "Yes");
    assert_eq!(eval_text("Format(\"nope\", \"Yes/No\")"), "No");
    assert_eq!(eval_text("Format(\"abc\")"), "abc");
}

#[test]
fn format_date_time_symbols_week_quarter_day_of_year() {
    let source = concat!(
        "Function F() As String\n",
        "    Dim d As Date\n",
        "    d = DateSerial(2020, 1, 2) + TimeSerial(14, 5, 6)\n",
        "    F = Format(d, \"yyyy yy y w ww q\") & \"|\" & Format(d, \"ddd dddd mmm mmmm\") & \"|\" & Format(d, \"hh:nn:ss AM/PM\") & \"|\" & Format(d, \"h:m:s a/p\") & \"|\" & Format(d, \"hh:mm:ss am/pm\")\n",
        "End Function\n",
    );
    assert_eq!(
        text(run(source, "F")),
        "2020 20 2 5 1 1|Thu Thursday Jan January|02:05:06 PM|2:5:6 P|02:05:06 pm"
    );
}

#[test]
fn format_date_named_and_shortcuts_with_default_locale() {
    assert_eq!(
        eval_text("Format(DateSerial(2020, 3, 5), \"ddddd\")"),
        "3/5/2020"
    );
    assert_eq!(
        eval_text("Format(DateSerial(2020, 3, 5), \"dddddd\")"),
        "Thursday, March 5, 2020"
    );
    assert_eq!(
        eval_text("Format(DateSerial(2020, 3, 5), \"Short Date\")"),
        "3/5/2020"
    );
    assert_eq!(
        eval_text("Format(DateSerial(2020, 3, 5), \"Medium Date\")"),
        "05-Mar-20"
    );
    assert_eq!(
        eval_text("Format(DateSerial(2020, 3, 5) + TimeSerial(14, 5, 6), \"Medium Time\")"),
        "02:05 PM"
    );
    assert_eq!(
        eval_text("Format(DateSerial(2020, 3, 5) + TimeSerial(14, 5, 6), \"Short Time\")"),
        "14:05"
    );
    assert_eq!(
        eval_text("Format(DateSerial(2020, 3, 5), \"c\")"),
        "3/5/2020"
    );
    assert_eq!(
        eval_text("Format(DateSerial(2020, 3, 5) + TimeSerial(14, 5, 6), \"t\")"),
        "t"
    );
}

#[test]
fn format_locale_injection_names_separators_and_currency() {
    let host = FixedHost::without_clock().with_locale("fr-FR");
    let source = concat!(
        "Function F() As String\n",
        "    Dim d As Date\n",
        "    d = DateSerial(2020, 3, 5)\n",
        "    F = Format(d, \"dddd d mmmm yyyy\") & \"|\" & Format(1234.5, \"#,##0.00\") & \"|\" & Format(-1234.5, \"Currency\") & \"|\" & FormatNumber(1234.5, 2) & \"|\" & FormatCurrency(12.5, 2) & \"|\" & FormatDateTime(d, 2)\n",
        "End Function\n",
    );
    let value = run_with_host(source, "F", Box::new(host)).unwrap();
    assert_eq!(
        text(value),
        "jeudi 5 mars 2020|1.234,50|(€1.234,50)|1.234,50|€12,50|05/03/2020"
    );
    let de = FixedHost::without_clock().with_locale("de-DE");
    let value = run_with_host(
        "Function F() As String\nF = Format(DateSerial(2020, 3, 5), \"dddd mmmm\") & \"|\" & Format(1234.5, \"#,##0.00\")\nEnd Function\n",
        "F",
        Box::new(de),
    )
    .unwrap();
    assert_eq!(text(value), "Donnerstag März|1.234,50");
}

#[test]
fn format_first_week_and_first_day_arguments_validate_and_apply() {
    let source = concat!(
        "Function F() As String\n",
        "    Dim d As Date\n",
        "    d = DateSerial(2021, 1, 3)\n",
        "    F = Format(d, \"w ww\", 2, 1) & \"|\" & Format(d, \"w ww\", 1, 1)\n",
        "End Function\n",
    );
    assert_eq!(text(run(source, "F")), "7 1|1 2");
    let bad = eval_err("Format(DateSerial(2020, 1, 1), \"d\", 8)");
    assert_eq!(bad.vba_number(), Some(6));
}

#[test]
fn format_numeric_variants_edge_modes_and_errors() {
    let source = concat!(
        "Function F() As String\n",
        "    F = FormatNumber(1234.5, -1) & \"|\" & FormatNumber(0.5, 2, 0, 0, 0) & \"|\" & FormatPercent(-0.25, 0, 0, -1) & \"|\" & FormatCurrency(1234.5, 2, 0, 0, 0)\n",
        "End Function\n",
    );
    assert_eq!(text(run(source, "F")), "1,234.50|.50|(25%)|$1234.50");
    let bad = eval_err("FormatNumber(1, 16)");
    assert_eq!(bad.vba_number(), Some(6));
    let bad = eval_err("FormatDateTime(DateSerial(2020, 1, 1), 9)");
    assert_eq!(bad.vba_number(), Some(6));
}

#[test]
fn format_null_and_invalid_arguments_are_deterministic() {
    let source = "Function F() As Variant\n    F = FormatNull()\nEnd Function\nFunction FormatNull() As Variant\n    FormatNull = Format(Null, \"0\")\nEnd Function\n";
    assert_eq!(run(source, "F"), Value::Null);
    let error = eval_err("Format(1, \"0\", 8)");
    assert_eq!(error.vba_number(), Some(6));
}

// ---------------------------------------------------------------------------
// Byte-string functions and deterministic code-page policy
// ---------------------------------------------------------------------------

#[test]
fn byte_string_utf8_default_policy_and_roundtrips() {
    let source = concat!(
        "Function F() As String\n",
        "    F = CStr(LenB(\"héllo\")) & \"|\" & CStr(AscB(\"é\")) & \"|\" & ChrB(233) & \"|\" & LeftB(\"éx\", 2) & \"|\" & RightB(\"éx\", 1) & \"|\" & MidB(\"éx\", 2, 1) & \"|\" & CStr(InStrB(1, \"éx\", \"x\"))\n",
        "End Function\n",
    );
    assert_eq!(text(run(source, "F")), "6|195|é|é|x|\u{FFFD}|3");
    assert_eq!(eval_text("LeftB(\"éx\", 1)"), "\u{FFFD}");
    let source = concat!(
        "Function F() As String\n",
        "    Dim b As String\n",
        "    b = StrConv(\"é\", 128)\n",
        "    F = b & \"|\" & StrConv(b, 64)\n",
        "End Function\n",
    );
    assert_eq!(text(run(source, "F")), "Ã©|é");
}

#[test]
fn byte_string_codepage_1252_injected_policy() {
    let host = FixedHost::without_clock().with_code_page(1252);
    let source = concat!(
        "Function F() As String\n",
        "    F = CStr(LenB(\"é\")) & \"|\" & CStr(AscB(\"é\")) & \"|\" & ChrB(233) & \"|\" & LeftB(\"éx\", 1) & \"|\" & RightB(\"éx\", 1) & \"|\" & MidB(\"éx\", 2, 1) & \"|\" & CStr(InStrB(\"éx\", \"x\")) & \"|\" & CStr(StrComp(\"ÉX\", \"éx\", 1))\n",
        "End Function\n",
    );
    let value = run_with_host(source, "F", Box::new(host)).unwrap();
    assert_eq!(text(value), "1|233|é|é|x|x|2|0");
    let host = FixedHost::without_clock().with_code_page(1252);
    let source = concat!(
        "Function F() As String\n",
        "    Dim b As String\n",
        "    b = StrConv(\"€\", 128)\n",
        "    F = b & \"|\" & StrConv(b, 64)\n",
        "End Function\n",
    );
    assert_eq!(
        text(run_with_host(source, "F", Box::new(host)).unwrap()),
        "\u{80}|€"
    );
}

#[test]
fn byte_string_unrepresentable_or_invalid_codepage_errors() {
    let host = FixedHost::without_clock().with_code_page(1252);
    let source = "Function F() As String\nF = StrConv(\"水\", 128)\nEnd Function\n";
    let error = run_fixed_err(source, "F", host);
    assert_eq!(error.vba_number(), Some(5));

    let host = FixedHost::without_clock().with_code_page(9999);
    let source = "Function F() As Long\nF = LenB(\"abc\")\nEnd Function\n";
    let error = run_fixed_err(source, "F", host);
    assert_eq!(error.vba_number(), Some(5));

    let error = eval_err("StrConv(\"abc\", 4)");
    assert_eq!(error.vba_number(), Some(5));
    let error = eval_err("Chr(256)");
    assert_eq!(error.vba_number(), Some(5));
    let error = eval_err("AscB(\"\")");
    assert_eq!(error.vba_number(), Some(5));
}

#[test]
fn byte_string_strconv_case_modes_and_null_propagation() {
    let source = concat!(
        "Function F() As String\n",
        "    F = StrConv(\"hello WORLD\", 1) & \"|\" & StrConv(\"Hello\", 2) & \"|\" & StrConv(\"hello world\", 3)\n",
        "End Function\n",
    );
    assert_eq!(text(run(source, "F")), "HELLO WORLD|hello|Hello World");
    let source = "Function F() As Variant\nF = StrConv(Null, 1)\nEnd Function\n";
    assert_eq!(run(source, "F"), Value::Null);
    let source = "Function F() As String\nF = StrConv(\"abc\", 64, 1033)\nEnd Function\n";
    assert_eq!(text(run(source, "F")), "abc");
}

#[test]
fn instrrev_and_byte_variant_baseline_behavior() {
    let source = concat!(
        "Function F() As String\n",
        "    F = CStr(InStrRev(\"banana\", \"na\")) & \"|\" & CStr(InStrRev(\"banana\", \"na\", 4)) & \"|\" & CStr(InStrRev(\"banana\", \"\"))\n",
        "End Function\n",
    );
    assert_eq!(text(run(source, "F")), "5|3|6");
    let error = eval_err("InStrRev(\"abc\", \"a\", 0)");
    assert_eq!(error.vba_number(), Some(5));
}

// ---------------------------------------------------------------------------
// Host controls, input/environment/file capabilities, sandbox diagnostics
// ---------------------------------------------------------------------------

#[test]
fn host_control_doevents_beep_wait_report_events_on_sandbox_host() {
    let source = concat!(
        "Function F() As String\n",
        "    Dim r As Long\n",
        "    r = DoEvents()\n",
        "    Beep\n",
        "    Wait 250\n",
        "    F = CStr(r)\n",
        "End Function\n",
    );
    let mut interpreter = Interpreter::with_host(
        program(source),
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    assert_eq!(
        interpreter.run("F", &[]).unwrap(),
        Value::String("0".to_string())
    );
    let events = interpreter.execution_events();
    assert!(events.iter().any(|event| matches!(
        event,
        ExecutionEvent::HostControl {
            operation: "doevents",
            milliseconds: 0
        }
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        ExecutionEvent::HostControl {
            operation: "beep",
            milliseconds: 0
        }
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        ExecutionEvent::HostControl {
            operation: "wait",
            milliseconds: 250
        }
    )));
}

#[test]
fn host_control_default_host_allows_doevents_but_denies_beep_and_wait() {
    let source = "Function F() As Long\nF = DoEvents()\nEnd Function\n";
    let value = run_with_host(source, "F", Box::new(DefaultHost)).unwrap();
    assert_eq!(value, Value::Long(0));
    for expression in ["Beep", "Wait 10"] {
        let source = format!("Sub S()\n{expression}\nEnd Sub\n");
        let error = run_with_host(&source, "S", Box::new(DefaultHost)).expect_err("denied");
        assert_eq!(error.code(), "vba.capability.host_control_unavailable");
    }
    let error = run_err("Sub S()\nWait -1\nEnd Sub\n", "S");
    assert!(error.vba_number().is_some());
}

struct DenyControlHost;
impl HostServices for DenyControlHost {
    fn resolve_capability(
        &mut self,
        request: &teburu_vba::CapabilityRequest,
    ) -> HostReply<CapabilityResult> {
        HostReply::Denied {
            code: "test.denied".to_string(),
            detail: format!("denied {}", request.kind_name()),
        }
    }
}

#[test]
fn host_control_custom_host_denial_is_typed() {
    let source = "Sub S()\nDoEvents\nEnd Sub\n";
    let error = run_with_host(source, "S", Box::new(DenyControlHost)).expect_err("denied");
    assert_eq!(error.code(), "vba.capability.host_control_unavailable");
    let source = "Function F() As Long\nF = DoEvents()\nEnd Function\n";
    let error = run_with_host(source, "F", Box::new(DenyControlHost)).expect_err("denied");
    assert_eq!(error.code(), "vba.capability.host_control_unavailable");
}

#[test]
fn command_and_error_functions_are_deterministic() {
    let source = concat!(
        "Function F() As String\n",
        "    F = \"[\" & Command() & \"]|\" & Error(5) & \"|\" & Error(11) & \"|\" & Error(9999)\n",
        "End Function\n",
    );
    assert_eq!(
        text(run(source, "F")),
        "[]|Invalid procedure call or argument|Division by zero|Application-defined or object-defined error"
    );
    let error = eval_err("Command(1)");
    assert_eq!(error.vba_number(), Some(450));
}

#[test]
fn sandbox_registry_os_ui_and_com_calls_are_denied_with_precise_codes() {
    let cases = [
        (
            "GetAllSettings(\"a\", \"b\")",
            "vba.sandbox.registry_blocked",
        ),
        ("GetSetting(\"a\", \"b\")", "vba.sandbox.registry_blocked"),
        (
            "SaveSetting \"a\", \"b\", \"c\", \"d\"",
            "vba.sandbox.registry_blocked",
        ),
        (
            "DeleteSetting \"a\", \"b\", \"c\"",
            "vba.sandbox.registry_blocked",
        ),
        ("IMEStatus()", "vba.sandbox.os_platform_blocked"),
        ("MacID(\"x\")", "vba.sandbox.os_platform_blocked"),
        ("MacScript(\"x\")", "vba.sandbox.os_platform_blocked"),
        ("SendKeys \"x\"", "vba.sandbox.ui_automation_blocked"),
        ("AppActivate \"x\"", "vba.sandbox.ui_automation_blocked"),
        ("Shell \"x\"", "vba.sandbox.shell_blocked"),
        ("GetObject(\"x\")", "vba.sandbox.getobject_blocked"),
        (
            "CreateObject(\"Evil.ProgID\")",
            "vba.sandbox.createobject_blocked",
        ),
    ];
    for (statement, code) in cases {
        let source = format!("Sub S()\n{statement}\nEnd Sub\n");
        let error = run_err(&source, "S");
        assert_eq!(error.code(), code, "statement {statement}");
    }
}

#[test]
fn callbyname_dispatches_host_objects_collections_and_errors() {
    let source = concat!(
        "Function F() As String\n",
        "    Dim r As Object\n",
        "    Set r = Sheet1.Range(\"A1\")\n",
        "    CallByName r, \"Value\", 4, 7\n",
        "    Dim c As Collection\n",
        "    Set c = New Collection\n",
        "    c.Add \"x\", \"k\"\n",
        "    F = CStr(CallByName(r, \"Value\", 2)) & \"|\" & CStr(CallByName(c, \"Count\", 2)) & \"|\" & CallByName(c, \"Item\", 1, \"k\") & \"|\" & CallByName(Sheet1, \"Name\", 2)\n",
        "End Function\n",
    );
    let mut interpreter = Interpreter::with_host(
        program(source),
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.enable_object_model();
    let value = interpreter.run("F", &[]).expect("CallByName works");
    assert_eq!(text(value), "7|1|x|Sheet1");

    // Non-object and invalid call type are typed VBA errors; Nothing is 91.
    let error = eval_err("CallByName(1, \"x\", 2)");
    assert_eq!(error.vba_number(), Some(424));
    let error = eval_err("CallByName(Nothing, \"x\", 2)");
    assert_eq!(error.vba_number(), Some(91));
    let source = concat!(
        "Function F() As Long\n",
        "    On Error Resume Next\n",
        "    Dim r As Object\n",
        "    Set r = Sheet1.Range(\"A1\")\n",
        "    F = CallByName(r, \"NoSuchMember\", 2)\n",
        "End Function\n",
    );
    let mut interpreter = Interpreter::with_host(
        program(source),
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.enable_object_model();
    // Error 438 is catchable: On Error Resume Next leaves F at default 0.
    let value = interpreter
        .run("F", &[])
        .expect("unsupported member catches");
    assert_eq!(value, Value::Long(0));
}

#[test]
fn fileattr_and_loc_report_open_vfs_file_modes_and_positions() {
    let source = concat!(
        "Function FileProbe() As String\n",
        "    Dim fh As Integer\n",
        "    fh = FreeFile\n",
        "    Open \"sandbox\\out.txt\" For Output As #fh\n",
        "    Print #fh, \"hello\"\n",
        "    Dim out_mode As Long, out_loc As Long\n",
        "    out_mode = FileAttr(fh, 1)\n",
        "    out_loc = Loc(fh)\n",
        "    Close #fh\n",
        "    Open \"sandbox\\out.txt\" For Input As #fh\n",
        "    Dim mode_in As Long, data As String\n",
        "    mode_in = FileAttr(fh, 1)\n",
        "    Line Input #fh, data\n",
        "    Dim loc_after As Long\n",
        "    loc_after = Loc(fh)\n",
        "    Close #fh\n",
        "    Open \"sandbox\\out.txt\" For Random As #fh Len = 4\n",
        "    Dim mode_rand As Long\n",
        "    mode_rand = FileAttr(fh, 1)\n",
        "    Put #fh, 2, \"abcd\"\n",
        "    Dim loc_rand As Long\n",
        "    loc_rand = Loc(fh)\n",
        "    Close #fh\n",
        "    FileProbe = CStr(out_mode) & \"|\" & CStr(mode_in) & \"|\" & CStr(mode_rand) & \"|\" & CStr(out_loc) & \"|\" & CStr(loc_after) & \"|\" & CStr(loc_rand) & \"|\" & data\n",
        "End Function\n",
    );
    let mut interpreter = Interpreter::with_host(
        program(source),
        ExecutionLimits::default(),
        Box::new(SandboxHost::new().with_default_vfs()),
    );
    let value = interpreter.run("FileProbe", &[]).expect("fileattr/loc run");
    assert_eq!(text(value), "2|1|4|1|1|2|hello");

    let error = run_err(
        "Function FileProbe() As Long\nFileProbe = FileAttr(1, 1)\nEnd Function\n",
        "FileProbe",
    );
    assert_eq!(error.vba_number(), Some(52));

    let mut interpreter = Interpreter::with_host(
        program(
            "Function FileProbe() As Long\nDim fh As Integer\nfh = FreeFile\nOpen \"sandbox\\x\" For Output As #fh\nFileProbe = FileAttr(fh, 2)\nEnd Function\n",
        ),
        ExecutionLimits::default(),
        Box::new(SandboxHost::new().with_default_vfs()),
    );
    let error = interpreter
        .run("FileProbe", &[])
        .expect_err("OS handle unavailable");
    assert_eq!(error.code(), "vba.capability.file_handle_unavailable");
}

#[test]
fn spc_tab_and_erl_are_deterministic() {
    let source = concat!(
        "Function F() As String\n",
        "    F = \"[\" & Spc(3) & \"]|[\" & Tab(4) & \"]|[\" & Tab(0) & \"]\"\n",
        "End Function\n",
    );
    assert_eq!(text(run(source, "F")), "[   ]|[   ]|[]");
    for expression in ["Spc(-1)", "Tab(-1)"] {
        let error = eval_err(expression);
        assert!(error.vba_number().is_some(), "expression {expression}");
    }
    let source = concat!(
        "Function F() As String\n",
        "10 On Error Resume Next\n",
        "20 Error 5\n",
        "30 F = CStr(Erl())\n",
        "End Function\n",
    );
    assert_eq!(text(run(source, "F")), "20");
    let source = concat!(
        "Function F() As String\n",
        "    On Error Resume Next\n",
        "    Error 5\n",
        "    F = CStr(Erl())\n",
        "End Function\n",
    );
    assert_eq!(text(run(source, "F")), "0");
    let source = concat!(
        "Function F() As String\n",
        "    On Error Resume Next\n",
        "10  Error 5\n",
        "    F = CStr(Erl())\n",
        "    Err.Clear\n",
        "    F = F & \"|\" & CStr(Erl())\n",
        "End Function\n",
    );
    assert_eq!(text(run(source, "F")), "10|0");
}

#[test]
fn setattr_and_file_capability_absence_are_typed() {
    let source = "Sub S()\nSetAttr \"sandbox/x\", 0\nEnd Sub\n";
    let error = run_err(source, "S");
    assert!(
        error.code() == "vba.capability.file_attributes_unsupported"
            || error.code() == "vba.capability.file_unavailable",
        "unexpected code {}",
        error.code()
    );
    let source = "Function F() As String\nF = Dir(\"sandbox/*.txt\")\nEnd Function\n";
    let error = run_err(source, "F");
    assert!(error.code().starts_with("vba."));
}

#[test]
fn environ_maps_only_host_values_and_reports_denial() {
    let host = FixedHost::without_clock().with_env("MODE", "fixed");
    let source = "Function F() As String\nF = Environ(\"MODE\") & \"|\" & Environ(\"MISSING\")\nEnd Function\n";
    let error = run_fixed_err(source, "F", host.clone());
    assert_eq!(error.code(), "vba.capability.environment_unavailable");
    let source = "Function F() As String\nF = Environ(\"MODE\")\nEnd Function\n";
    let value = run_with_host(source, "F", Box::new(host)).unwrap();
    assert_eq!(text(value), "fixed");
    let error = eval_err("Environ(\"PATH\")");
    assert_eq!(error.code(), "vba.capability.environment_unavailable");
}

#[test]
fn msgbox_inputbox_cancel_and_default_denials_remain_typed() {
    let error = run_err("Sub S()\nDim x As Long\nx = MsgBox(\"hi\")\nEnd Sub\n", "S");
    assert_eq!(error.code(), "vba.capability.message_unavailable");
    let error = run_err(
        "Function F() As String\nF = InputBox(\"name\")\nEnd Function\n",
        "F",
    );
    assert_eq!(error.code(), "vba.capability.input_unavailable");
    let source =
        "Function F() As String\nF = InputBox(\"name\", \"title\", \"def\")\nEnd Function\n";
    let host = FixedHost::without_clock().with_input("typed");
    let value = run_with_host(source, "F", Box::new(host)).unwrap();
    assert_eq!(text(value), "typed");
}

// ---------------------------------------------------------------------------
// Financial / date / conversion / collection edge cases
// ---------------------------------------------------------------------------

#[test]
fn financial_function_edge_errors_and_boundaries() {
    let cases = [
        ("DDB(1000, 100, 5, 1.5)", Some(5)),
        ("DDB(1000, 100, 0, 1)", Some(5)),
        ("FV(0.1, 10, -100, 0, 2)", Some(5)),
        ("NPer(0, 0, 100)", Some(5)),
        ("IPmt(0.1, 0, 10, 100)", Some(5)),
        ("IPmt(0.1, 11, 10, 100)", Some(5)),
        ("IRR(Array(1, 2, 3))", Some(5)),
        ("MIRR(Array(1, 2), 0.1, 0.1)", Some(5)),
        ("NPV(-1, Array(1, 2))", Some(11)),
        ("SLN(100, 10, 0)", Some(11)),
        ("SYD(100, 10, 5, 0)", Some(5)),
        ("SYD(100, 10, 5, 6)", Some(5)),
    ];
    for (expression, number) in cases {
        let error = eval_err(expression);
        assert_eq!(error.vba_number(), number, "expression {expression}");
    }
    let source = concat!(
        "Function F() As String\n",
        "    F = CStr(Round(DDB(1000, 100, 5, 1), 2)) & \"|\" & CStr(Round(PMT(0, 10, 1000), 2)) & \"|\" & CStr(Round(FV(0, 10, -100, 0), 2)) & \"|\" & CStr(Round(PV(0, 10, -100, 0), 2))\n",
        "End Function\n",
    );
    assert_eq!(text(run(source, "F")), "400|-100|1000|1000");
}

#[test]
fn date_serial_two_digit_year_and_normalization() {
    let source = concat!(
        "Function F() As String\n",
        "    F = CStr(Year(DateSerial(29, 1, 1))) & \"|\" & CStr(Year(DateSerial(30, 1, 1))) & \"|\" & CStr(Year(DateSerial(0, 1, 1))) & \"|\" & CStr(Year(DateSerial(99, 1, 1))) & \"|\" & Format(DateSerial(2020, 13, 1), \"yyyy-mm-dd\") & \"|\" & Format(DateSerial(2020, 1, 0), \"yyyy-mm-dd\")\n",
        "End Function\n",
    );
    assert_eq!(
        text(run(source, "F")),
        "2029|1930|2000|1999|2021-01-01|2019-12-31"
    );
    let error = eval_err("DateSerial(1000000, 1, 1)");
    assert!(error.vba_number().is_some());
}

#[test]
fn date_add_diff_part_invalid_intervals_and_month_clamping() {
    let source = concat!(
        "Function F() As String\n",
        "    F = Format(DateAdd(\"m\", 1, DateSerial(2020, 1, 31)), \"yyyy-mm-dd\") & \"|\" & Format(DateAdd(\"q\", 1, DateSerial(2020, 1, 31)), \"yyyy-mm-dd\") & \"|\" & CStr(DateDiff(\"d\", DateSerial(2020, 1, 1), DateSerial(2020, 1, 31))) & \"|\" & CStr(DatePart(\"q\", DateSerial(2020, 7, 1))) & \"|\" & CStr(Weekday(DateSerial(2020, 1, 5), 2)) & \"|\" & WeekdayName(1, False, 2)\n",
        "End Function\n",
    );
    assert_eq!(
        text(run(source, "F")),
        "2020-02-29|2020-04-30|30|3|7|Monday"
    );
    for expression in [
        "DateAdd(\"bad\", 1, DateSerial(2020, 1, 1))",
        "DateDiff(\"bad\", DateSerial(2020, 1, 1), DateSerial(2020, 1, 2))",
        "DatePart(\"bad\", DateSerial(2020, 1, 1))",
        "DateValue(\"not a date\")",
        "TimeValue(\"not a time\")",
    ] {
        let error = eval_err(expression);
        assert!(
            error.vba_number().is_some() || error.code() == "vba.runtime.vba_error",
            "expression {expression}"
        );
    }
}

#[test]
fn date_time_field_components_and_injected_clock_missing() {
    let source = concat!(
        "Function F() As String\n",
        "    Dim d As Date\n",
        "    d = DateSerial(2020, 12, 31) + TimeSerial(23, 59, 58)\n",
        "    F = CStr(Year(d)) & \":\" & CStr(Month(d)) & \":\" & CStr(Day(d)) & \":\" & CStr(Hour(d)) & \":\" & CStr(Minute(d)) & \":\" & CStr(Second(d)) & \":\" & CStr(IsDate(d))\n",
        "End Function\n",
    );
    assert_eq!(text(run(source, "F")), "2020:12:31:23:59:58:True");
    let host = FixedHost::without_clock();
    let error = run_fixed_err("Function F() As Date\nF = Now\nEnd Function\n", "F", host);
    assert_eq!(error.code(), "vba.capability.clock_unavailable");
    let host = FixedHost::without_clock();
    let error = run_fixed_err(
        "Function F() As Single\nF = Timer\nEnd Function\n",
        "F",
        host,
    );
    assert_eq!(error.code(), "vba.capability.clock_unavailable");
}

#[test]
fn conversion_edge_cases_and_bankers_rounding() {
    let source = concat!(
        "Function F() As String\n",
        "    F = CStr(CBool(0)) & \"|\" & CStr(CBool(-1)) & \"|\" & CStr(CInt(2.5)) & \"|\" & CStr(CInt(3.5)) & \"|\" & CStr(CLng(-2.5)) & \"|\" & CStr(Hex(-1)) & \"|\" & CStr(Oct(8)) & \"|\" & CStr(Val(\"  -3.5e2xyz\")) & \"|\" & CStr(Val(\"&O10\")) & \"|\" & CStr(IsNumeric(\"12.5\")) & \"|\" & CStr(IsNumeric(\"abc\"))\n",
        "End Function\n",
    );
    assert_eq!(
        text(run(source, "F")),
        "False|True|2|4|-2|FFFF|10|-350|8|True|False"
    );
    let error = eval_err("CByte(-1)");
    assert_eq!(error.vba_number(), Some(6));
    let error = eval_err("CInt(\"abc\")");
    assert_eq!(error.vba_number(), Some(13));
    let error = eval_err("CLng(2147483648)");
    assert_eq!(error.vba_number(), Some(6));
    assert_eq!(eval_text("TypeName(CVar(1))"), "Integer");
    assert_eq!(eval_text("TypeName(CDec(\"1.25\"))"), "Decimal");
    assert_eq!(eval_text("CStr(VarType(Array(1)))"), "8204");
}

#[test]
fn collection_edge_cases_and_object_helpers() {
    let source = concat!(
        "Function F() As String\n",
        "    Dim c As Collection\n",
        "    Set c = New Collection\n",
        "    c.Add 10, \"a\"\n",
        "    c.Add 20, \"b\"\n",
        "    c.Add 30\n",
        "    Dim head As String\n",
        "    head = CStr(c.Count) & \"|\" & CStr(c.Item(1)) & \"|\" & CStr(c.Item(\"b\")) & \"|\" & CStr(c(2)) & \"|\" & CStr(TypeName(c))\n",
        "    c.Remove 2\n",
        "    F = head & \"|\" & CStr(c.Count) & \"|\" & CStr(c(2))\n",
        "End Function\n",
    );
    assert_eq!(text(run(source, "F")), "3|10|20|20|Collection|2|30");
    let source = concat!(
        "Function F() As String\n",
        "    Dim c As Collection\n",
        "    Set c = New Collection\n",
        "    On Error Resume Next\n",
        "    c.Add 1, \"k\"\n",
        "    Err.Clear\n",
        "    c.Add 2, \"k\"\n",
        "    F = CStr(Err.Number)\n",
        "End Function\n",
    );
    assert_eq!(text(run(source, "F")), "457");
    let error = eval_err("ObjectTypeName(Nothing)");
    assert_eq!(error.vba_number(), Some(35));
}

#[test]
fn type_info_and_nullish_helpers_edge_cases() {
    let source = concat!(
        "Function F() As String\n",
        "    F = CStr(IsEmpty(Empty)) & \"|\" & CStr(IsNull(Null)) & \"|\" & CStr(IsError(CVErr(2007))) & \"|\" & CStr(IsArray(Array(1, 2))) & \"|\" & CStr(IsObject(Nothing)) & \"|\" & CStr(IsDate(\"2020-01-02\")) & \"|\" & CStr(VarType(Empty)) & \"|\" & CStr(VarType(Null)) & \"|\" & CStr(VarType(CVErr(2007)))\n",
        "End Function\n",
    );
    assert_eq!(
        text(run(source, "F")),
        "True|True|True|True|True|True|0|1|10"
    );
    assert_eq!(eval_text("CStr(IsMissing(1))"), "False");
    let source = "Function F() As String\nF = CStr(IsMissing(OptionalArg))\nEnd Function\nFunction G(Optional ByVal OptionalArg As Variant) As String\nG = CStr(IsMissing(OptionalArg))\nEnd Function\n";
    assert_eq!(text(run(source, "G")), "True");
    let error = eval_err("LBound(1)");
    assert_eq!(error.vba_number(), Some(13));
}

#[test]
fn iif_choose_switch_partition_edges() {
    let source = concat!(
        "Function F() As String\n",
        "    F = CStr(IIf(True, \"y\", \"n\")) & \"|\" & CStr(IsNull(Choose(0, \"a\", \"b\"))) & \"|\" & CStr(Choose(2, \"a\", \"b\")) & \"|\" & CStr(Switch(False, 1, True, 2)) & \"|\" & Partition(5, 0, 100, 10) & \"|\" & Partition(1000, 0, 100, 10)\n",
        "End Function\n",
    );
    assert_eq!(text(run(source, "F")), "y|True|b|2|  0:  9|");
    let error = eval_err("Switch(True)");
    assert_eq!(error.vba_number(), Some(450));
    let error = eval_err("Partition(5, 0, 10, 0)");
    assert_eq!(error.vba_number(), Some(5));
}

#[test]
fn math_edge_cases_and_domain_diagnostics() {
    let source = concat!(
        "Function F() As String\n",
        "    F = CStr(Abs(-5)) & \"|\" & CStr(Int(-1.2)) & \"|\" & CStr(Fix(-1.2)) & \"|\" & CStr(Sgn(0)) & \"|\" & CStr(Round(1.235, 2)) & \"|\" & CStr(Int(2.9))\n",
        "End Function\n",
    );
    assert_eq!(text(run(source, "F")), "5|-2|-1|0|1.24|2");
    for expression in ["Sqr(-1)", "Log(0)", "Exp(1000)"] {
        let error = eval_err(expression);
        assert!(error.vba_number().is_some(), "expression {expression}");
    }
    let source = "Function F() As Double\nF = Round(1.5, 0)\nEnd Function\n";
    assert_eq!(run(source, "F"), Value::Double(2.0));
}

#[test]
fn string_edge_cases_replace_split_filter_and_compare() {
    let source = concat!(
        "Function F() As String\n",
        "    Dim parts As Variant\n",
        "    parts = Split(\"a--b--c\", \"--\", 2)\n",
        "    F = Replace(\"banana\", \"na\", \"X\", 1, 1) & \"|\" & Join(parts, \",\") & \"|\" & Filter(Array(\"apple\", \"apricot\", \"banana\"), \"ap\") (0) & \"|\" & CStr(StrComp(\"a\", \"B\", 1)) & \"|\" & Trim(\"  x  \") & \"|\" & LTrim(\"  x  \") & \"|\" & RTrim(\"  x  \")\n",
        "End Function\n",
    );
    assert_eq!(text(run(source, "F")), "baXna|a,b--c|apple|-1|x|x  |  x");
    let error = eval_err("Join(1, \",\")");
    assert_eq!(error.vba_number(), Some(13));
    let value = run(
        "Function F() As String\nDim p As Variant\np = Split(\"a,b,c\", \",\", 2)\nF = CStr(UBound(p)) & \":\" & p(1)\nEnd Function\n",
        "F",
    );
    assert_eq!(text(value), "1:b,c");
}

#[test]
fn all_supported_runtime_functions_smoke_matrix_part_one() {
    let source = concat!(
        "Function F() As String\n",
        "    Dim a(1 To 2) As Variant\n",
        "    a(1) = 1: a(2) = 2\n",
        "    F = CStr(Len(\"abc\")) & CStr(Left(\"abc\", 1)) & Right(\"abc\", 1) & Mid(\"abc\", 2, 1) & LCase(\"A\") & UCase(\"a\") & CStr(InStr(\"abc\", \"b\")) & CStr(StrComp(\"a\", \"a\")) & Space(1) & String(2, \"x\") & StrReverse(\"ab\")\n",
        "End Function\n",
    );
    assert_eq!(text(run(source, "F")), "3acbaA20 xxba");
    let source = concat!(
        "Function F() As String\n",
        "    F = CStr(UBound(Array(1, 2))) & \"|\" & CStr(LBound(Array(1, 2))) & \"|\" & CStr(RGB(1, 2, 3)) & \"|\" & CStr(QBColor(1)) & \"|\" & CStr(TypeName(1)) & \"|\" & CStr(VarType(\"x\")) & \"|\" & CStr(CLngLng(5)) & \"|\" & CStr(CSng(1.5)) & \"|\" & CStr(CCur(1.25))\n",
        "End Function\n",
    );
    assert_eq!(
        text(run(source, "F")),
        "1|0|197121|128|Integer|8|5|1.5|1.25"
    );
}

#[test]
fn decimal_arithmetic_keeps_base_ten_precision_and_checks_bounds() {
    for (expression, expected) in [
        (r#"TypeName(CDec("0.1") + CDec("0.2"))"#, "Decimal"),
        (
            r#"CDec("9007199254740993") - CDec("9007199254740992")"#,
            "1",
        ),
        (
            r#"CDec("9007199254740993") > CDec("9007199254740992")"#,
            "True",
        ),
        (r#"CDec("-0.0000000000000000000000000001") < 0"#, "True"),
        (r#"CDec("0.1") + CDec("0.2")"#, "0.3"),
        (r#"CDec("1.234") * 3"#, "3.702"),
        (r#"CDec("1") / 3"#, "0.3333333333333333333333333333"),
        (r#"CDec("-1") / CDec("0.08")"#, "-12.5"),
        (r#"CDec("1e-28") / 2"#, "0"),
        (r#"CDec("3e-28") / 2"#, "0.0000000000000000000000000002"),
    ] {
        assert_eq!(eval_text(expression), expected, "{expression}");
    }
    for expression in [
        r#"CDec("79228162514264337593543950335") + 1"#,
        r#"CDec("1e-2147483648")"#,
        r#"CDec("79228162514264337593543950336")"#,
    ] {
        assert_eq!(eval_err(expression).vba_number(), Some(6), "{expression}");
    }
    assert_eq!(eval_err("CDec(1) / 0").vba_number(), Some(11));
}

#[test]
fn file_lock_statements_are_explicitly_unsupported() {
    for statement in ["Lock #1", "Unlock #1, 1 To 4"] {
        let error = run_err(&format!("Sub S()\n{statement}\nEnd Sub\n"), "S");
        assert_eq!(
            error.code(),
            "vba.capability.file_statement_unsupported",
            "{statement}: {error}"
        );
    }
}
