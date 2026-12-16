use super::*;

#[test]
fn char_and_code_cover_windows_1252() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_text("Sheet1", "=CHAR(65)"), "A");
    assert_eq!(fixture.eval_text("Sheet1", "=CHAR(128)"), "€");
    assert_eq!(fixture.eval_text("Sheet1", "=CHAR(153)"), "™");
    assert_eq!(fixture.eval_number("Sheet1", "=CODE(\"A\")"), 65.0);
    assert_eq!(fixture.eval_number("Sheet1", "=CODE(\"€\")"), 128.0);
    assert_eq!(fixture.eval_number("Sheet1", "=CODE(\"漢\")"), 63.0);
}

#[test]
fn char_and_code_reject_invalid_inputs() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_error("Sheet1", "=CHAR(0)"), ExcelError::Value);
    assert_eq!(
        fixture.eval_error("Sheet1", "=CHAR(256)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=CODE(\"\")"),
        ExcelError::Value
    );
}

#[test]
fn clean_rept_and_text_inspection() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_text("Sheet1", "=CLEAN(\"a\"&CHAR(7)&\"b\")"),
        "ab"
    );
    assert_eq!(fixture.eval_text("Sheet1", "=REPT(\"ab\",3)"), "ababab");
    assert_eq!(fixture.eval_text("Sheet1", "=REPT(\"x\",0)"), "");
    assert_eq!(
        fixture.eval_error("Sheet1", "=REPT(\"x\",-1)"),
        ExcelError::Value
    );
    assert_eq!(fixture.eval_text("Sheet1", "=T(\"abc\")"), "abc");
    assert_eq!(fixture.eval_text("Sheet1", "=T(1)"), "");
    assert_eq!(fixture.eval_text("Sheet1", "=T(TRUE)"), "");
}

#[test]
fn unicode_functions_round_trip() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_text("Sheet1", "=UNICHAR(8364)"), "€");
    assert_eq!(fixture.eval_text("Sheet1", "=UNICHAR(128512)"), "😀");
    assert_eq!(fixture.eval_number("Sheet1", "=UNICODE(\"€\")"), 8364.0);
    assert_eq!(fixture.eval_number("Sheet1", "=UNICODE(\"😀\")"), 128512.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=UNICHAR(0)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=UNICODE(\"\")"),
        ExcelError::Value
    );
}

#[test]
fn text_formats_numbers_and_percentages() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXT(1234.5,\"#,##0.00\")"),
        "1,234.50"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXT(0.256,\"0.0%\")"),
        "25.6%"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXT(12345,\"0.00E+00\")"),
        "1.23E+04"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXT(1.25,\"# ?/?\")"),
        "1 1/4"
    );
    assert_eq!(fixture.eval_text("Sheet1", "=TEXT(-5,\"0;(0)\")"), "(5)");
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXT(1234.5,\"#,##0,\"\"K\"\"\")"),
        "1K"
    );
}

#[test]
fn text_formats_dates_and_times() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXT(DATE(2022,1,1),\"yyyy-mm-dd\")"),
        "2022-01-01"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXT(DATE(2022,1,1),\"ddd, mmmm d, yyyy\")"),
        "Sat, January 1, 2022"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXT(TIME(13,5,9),\"h:mm:ss AM/PM\")"),
        "1:05:09 PM"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXT(TIME(13,5,9),\"hh:mm\")"),
        "13:05"
    );
}

#[test]
fn text_text_placeholder_and_conditions() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_text("Sheet1", "=TEXT(\"abc\",\"@\")"), "abc");
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXT(\"abc\",\"\"\"[\"\"@\"\"]\"\"\")"),
        "[abc]"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXT(150,\"[>100]\"\"big\"\"0;0\")"),
        "big150"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXT(50,\"[>100]\"\"big\"\"0;0\")"),
        "50"
    );
}

#[test]
fn text_rejects_malformed_formats() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=TEXT(1,\"\"\"\"\")"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=TEXT(-1,\"yyyy\")"),
        ExcelError::Value
    );
}

#[test]
fn dollar_formats_currency_and_rounds() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_text("Sheet1", "=DOLLAR(1234.567)"),
        "$1,234.57"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=DOLLAR(-1234.567,2)"),
        "($1,234.57)"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=DOLLAR(1234.567,-2)"),
        "$1,200"
    );
    assert_eq!(fixture.eval_text("Sheet1", "=DOLLAR(0)"), "$0.00");
    assert_eq!(fixture.eval_text("Sheet1", "=DOLLAR(5,0)"), "$5");
}

#[test]
fn fixed_formats_with_and_without_commas() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_text("Sheet1", "=FIXED(1234.567)"), "1,234.57");
    assert_eq!(fixture.eval_text("Sheet1", "=FIXED(1234.567,1)"), "1,234.6");
    assert_eq!(
        fixture.eval_text("Sheet1", "=FIXED(1234.567,2,TRUE)"),
        "1234.57"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=FIXED(-1234.567,2)"),
        "-1,234.57"
    );
    assert_eq!(fixture.eval_text("Sheet1", "=FIXED(1234.567,-2)"), "1,200");
}

#[test]
fn numbervalue_accepts_explicit_separators() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=NUMBERVALUE(\"1.234,56\",\",\",\".\")"),
        1234.56,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=NUMBERVALUE(\"1,234.56\")"),
        1234.56,
    );
    assert_close(fixture.eval_number("Sheet1", "=NUMBERVALUE(\"\")"), 0.0);
    assert_close(
        fixture.eval_number("Sheet1", "=NUMBERVALUE(\"12%\",\",\",\".\")"),
        0.12,
    );
}

#[test]
fn numbervalue_rejects_invalid_separators_and_text() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=NUMBERVALUE(\"1,2\",\",\",\",\")"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=NUMBERVALUE(\"abc\")"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=NUMBERVALUE(\"1\",\",,')"),
        ExcelError::Value
    );
}

#[test]
fn textsplit_columns_rows_and_padding() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array(&fixture.eval("Sheet1", "=TEXTSPLIT(\"a,b,c\",\",\")").value);
    assert_eq!((rows, cols), (1, 3));
    assert_eq!(
        values,
        vec![
            Value::Text("a".to_owned()),
            Value::Text("b".to_owned()),
            Value::Text("c".to_owned())
        ]
    );

    let (rows, cols, values) = array(
        &fixture
            .eval("Sheet1", "=TEXTSPLIT(\"a,b;c,d\",\",\",\";\")")
            .value,
    );
    assert_eq!((rows, cols), (2, 2));
    assert_eq!(
        values,
        vec![
            Value::Text("a".to_owned()),
            Value::Text("b".to_owned()),
            Value::Text("c".to_owned()),
            Value::Text("d".to_owned())
        ]
    );
}

#[test]
fn textsplit_ignore_empty_and_pad() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array(
        &fixture
            .eval("Sheet1", "=TEXTSPLIT(\"a,,b\",\",\",,TRUE)")
            .value,
    );
    assert_eq!((rows, cols), (1, 2));
    assert_eq!(
        values,
        vec![Value::Text("a".to_owned()), Value::Text("b".to_owned())]
    );

    let (rows, cols, values) = array(
        &fixture
            .eval(
                "Sheet1",
                "=TEXTSPLIT(\"a,b;c\",\",\",\";\",FALSE,0,\"pad\")",
            )
            .value,
    );
    assert_eq!((rows, cols), (2, 2));
    assert_eq!(values[3], Value::Text("pad".to_owned()));
}

#[test]
fn textsplit_matches_case_insensitively() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array(
        &fixture
            .eval("Sheet1", "=TEXTSPLIT(\"aXbxc\",\"x\",,FALSE,1)")
            .value,
    );
    assert_eq!((rows, cols), (1, 3));
    assert_eq!(
        values,
        vec![
            Value::Text("a".to_owned()),
            Value::Text("b".to_owned()),
            Value::Text("c".to_owned())
        ]
    );
}

#[test]
fn textbefore_and_textafter_instances() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXTBEFORE(\"a-b-c\",\"-\")"),
        "a"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXTBEFORE(\"a-b-c\",\"-\",2)"),
        "a-b"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXTBEFORE(\"a-b-c\",\"-\",-1)"),
        "a-b"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXTAFTER(\"a-b-c\",\"-\")"),
        "b-c"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXTAFTER(\"a-b-c\",\"-\",2)"),
        "c"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXTAFTER(\"a-b-c\",\"-\",-1)"),
        "c"
    );
}

#[test]
fn textbefore_and_textafter_fallbacks() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=TEXTBEFORE(\"abc\",\"-\")"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXTBEFORE(\"abc\",\"-\",1,0,FALSE,\"none\")"),
        "none"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXTBEFORE(\"abc\",\"-\",1,0,TRUE)"),
        "abc"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXTAFTER(\"abc\",\"-\",1,0,TRUE)"),
        ""
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=TEXTBEFORE(\"abc\",\"\",1)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=TEXTAFTER(\"abc\",\"-\",0)"),
        ExcelError::Value
    );
}

#[test]
fn valuetotext_concise_and_strict() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_text("Sheet1", "=VALUETOTEXT(1234.5)"),
        "1234.5"
    );
    assert_eq!(fixture.eval_text("Sheet1", "=VALUETOTEXT(TRUE)"), "TRUE");
    assert_eq!(
        fixture.eval_text("Sheet1", "=VALUETOTEXT(\"x\",1)"),
        "\"x\""
    );
    assert_eq!(fixture.eval_text("Sheet1", "=VALUETOTEXT(NA())"), "#N/A");
}

#[test]
fn arraytotext_concise_and_strict() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_text("Sheet1", "=ARRAYTOTEXT({1,2;3,4})"),
        "1, 2, 3, 4"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=ARRAYTOTEXT({1,2;3,4},1)"),
        "{1,2;3,4}"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=ARRAYTOTEXT({\"a\",\"b\"},1)"),
        "{\"a\",\"b\"}"
    );
}

#[test]
fn roots_and_logarithms() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=SQRT(9)"), 3.0);
    assert_close(
        fixture.eval_number("Sheet1", "=SQRTPI(4)"),
        (4.0 * std::f64::consts::PI).sqrt(),
    );
    assert_close(fixture.eval_number("Sheet1", "=EXP(0)"), 1.0);
    assert_close(fixture.eval_number("Sheet1", "=LN(EXP(1))"), 1.0);
    assert_close(fixture.eval_number("Sheet1", "=LOG(8,2)"), 3.0);
    assert_close(fixture.eval_number("Sheet1", "=LOG10(1000)"), 3.0);
}

#[test]
fn roots_and_logarithms_error_cases() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_error("Sheet1", "=SQRT(-1)"), ExcelError::Num);
    assert_eq!(fixture.eval_error("Sheet1", "=LN(0)"), ExcelError::Num);
    assert_eq!(fixture.eval_error("Sheet1", "=LOG10(-1)"), ExcelError::Num);
    assert_eq!(fixture.eval_error("Sheet1", "=LOG(8,1)"), ExcelError::Div0);
    assert_eq!(fixture.eval_error("Sheet1", "=LOG(8,0)"), ExcelError::Num);
}

#[test]
fn power_edges() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=POWER(2,10)"), 1024.0);
    assert_close(fixture.eval_number("Sheet1", "=POWER(-2,3)"), -8.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=POWER(0,-1)"),
        ExcelError::Div0
    );
    assert_eq!(fixture.eval_error("Sheet1", "=POWER(0,0)"), ExcelError::Num);
    assert_eq!(
        fixture.eval_error("Sheet1", "=POWER(-8,1/3)"),
        ExcelError::Num
    );
}
