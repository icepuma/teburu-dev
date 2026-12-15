//! M6 wave 2-4 function tests: text/format, math/trig/combinatorics, and date.
//!
//! Expected values are derived from Microsoft documentation, documented
//! date-system invariants, and hand-computed identities; no real Excel oracle
//! is used. Numeric functions use explicit tolerances where appropriate.

mod common;

use common::Fixture;
use teburu_calc::value::Value;
use teburu_core::value::ExcelError;

fn array(value: &Value) -> (usize, usize, Vec<Value>) {
    match value {
        Value::Array(array) => (array.rows(), array.cols(), array.values().to_vec()),
        other => panic!("expected array, got {other:?}"),
    }
}

fn assert_close(actual: f64, expected: f64) {
    let tolerance = 1e-9 * expected.abs().max(1.0);
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected}, got {actual}"
    );
}

// ---------------------------------------------------------------------------
// Text wave 2
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Math wave 3
// ---------------------------------------------------------------------------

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

#[test]
fn trigonometry_identities() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=SIN(PI()/2)"), 1.0);
    assert_close(fixture.eval_number("Sheet1", "=COS(0)"), 1.0);
    assert_close(fixture.eval_number("Sheet1", "=TAN(0)"), 0.0);
    assert_close(
        fixture.eval_number("Sheet1", "=ASIN(1)"),
        std::f64::consts::FRAC_PI_2,
    );
    assert_close(fixture.eval_number("Sheet1", "=ACOS(1)"), 0.0);
    assert_close(
        fixture.eval_number("Sheet1", "=ATAN(1)"),
        std::f64::consts::FRAC_PI_4,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=ATAN2(1,1)"),
        std::f64::consts::FRAC_PI_4,
    );
}

#[test]
fn trigonometry_domain_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_error("Sheet1", "=ASIN(2)"), ExcelError::Num);
    assert_eq!(fixture.eval_error("Sheet1", "=ACOS(-2)"), ExcelError::Num);
    assert_eq!(
        fixture.eval_error("Sheet1", "=ATAN2(0,0)"),
        ExcelError::Div0
    );
}

#[test]
fn hyperbolic_and_angle_conversions() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=SINH(0)"), 0.0);
    assert_close(fixture.eval_number("Sheet1", "=COSH(0)"), 1.0);
    assert_close(fixture.eval_number("Sheet1", "=TANH(0)"), 0.0);
    assert_close(fixture.eval_number("Sheet1", "=ASINH(0)"), 0.0);
    assert_close(fixture.eval_number("Sheet1", "=ACOSH(1)"), 0.0);
    assert_close(fixture.eval_number("Sheet1", "=ATANH(0)"), 0.0);
    assert_eq!(fixture.eval_error("Sheet1", "=ACOSH(0)"), ExcelError::Num);
    assert_eq!(fixture.eval_error("Sheet1", "=ATANH(1)"), ExcelError::Num);
    assert_close(fixture.eval_number("Sheet1", "=DEGREES(PI())"), 180.0);
    assert_close(
        fixture.eval_number("Sheet1", "=RADIANS(180)"),
        std::f64::consts::PI,
    );
}

#[test]
fn ceiling_and_floor_compatibility() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=CEILING(2.5,1)"), 3.0);
    assert_close(fixture.eval_number("Sheet1", "=CEILING(-2.5,-2)"), -4.0);
    assert_close(fixture.eval_number("Sheet1", "=CEILING(4.3,2)"), 6.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=CEILING(2.5,-1)"),
        ExcelError::Num
    );
    assert_close(fixture.eval_number("Sheet1", "=FLOOR(2.5,1)"), 2.0);
    assert_close(fixture.eval_number("Sheet1", "=FLOOR(-2.5,-2)"), -2.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=FLOOR(2.5,-1)"),
        ExcelError::Num
    );
}

#[test]
fn ceiling_and_floor_math_and_precise() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=CEILING.MATH(-2.5)"), -3.0);
    assert_close(
        fixture.eval_number("Sheet1", "=CEILING.MATH(-2.5,1,1)"),
        -2.0,
    );
    assert_close(fixture.eval_number("Sheet1", "=FLOOR.MATH(-2.5)"), -2.0);
    assert_close(fixture.eval_number("Sheet1", "=FLOOR.MATH(-2.5,1,1)"), -3.0);
    assert_close(
        fixture.eval_number("Sheet1", "=CEILING.PRECISE(-2.5)"),
        -2.0,
    );
    assert_close(fixture.eval_number("Sheet1", "=FLOOR.PRECISE(-2.5)"), -3.0);
    assert_close(fixture.eval_number("Sheet1", "=ISO.CEILING(-2.5)"), -2.0);
}

#[test]
fn mround_even_odd_and_quotient() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=MROUND(10,3)"), 9.0);
    assert_close(fixture.eval_number("Sheet1", "=MROUND(-10,-3)"), -9.0);
    assert_close(fixture.eval_number("Sheet1", "=MROUND(1.3,0.2)"), 1.4);
    assert_close(fixture.eval_number("Sheet1", "=MROUND(1,0)"), 0.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=MROUND(1,-2)"),
        ExcelError::Num
    );
    assert_close(fixture.eval_number("Sheet1", "=EVEN(1.5)"), 2.0);
    assert_close(fixture.eval_number("Sheet1", "=EVEN(-1.5)"), -2.0);
    assert_close(fixture.eval_number("Sheet1", "=ODD(2)"), 3.0);
    assert_close(fixture.eval_number("Sheet1", "=ODD(-2)"), -3.0);
    assert_close(fixture.eval_number("Sheet1", "=ODD(0)"), 1.0);
    assert_close(fixture.eval_number("Sheet1", "=QUOTIENT(7,2)"), 3.0);
    assert_close(fixture.eval_number("Sheet1", "=QUOTIENT(-7,2)"), -3.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=QUOTIENT(1,0)"),
        ExcelError::Div0
    );
}

#[test]
fn combinatorics_and_factorials() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=COMBIN(5,2)"), 10.0);
    assert_close(fixture.eval_number("Sheet1", "=COMBINA(4,3)"), 20.0);
    assert_close(fixture.eval_number("Sheet1", "=PERMUT(5,2)"), 20.0);
    assert_close(fixture.eval_number("Sheet1", "=PERMUTATIONA(3,2)"), 9.0);
    assert_close(fixture.eval_number("Sheet1", "=FACT(5)"), 120.0);
    assert_close(fixture.eval_number("Sheet1", "=FACTDOUBLE(6)"), 48.0);
    assert_close(fixture.eval_number("Sheet1", "=FACTDOUBLE(5)"), 15.0);
    assert_eq!(fixture.eval_error("Sheet1", "=FACT(-1)"), ExcelError::Num);
    assert_eq!(
        fixture.eval_error("Sheet1", "=COMBIN(5,6)"),
        ExcelError::Num
    );
}

#[test]
fn gcd_lcm_base_and_decimal() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=GCD(12,18)"), 6.0);
    assert_close(fixture.eval_number("Sheet1", "=GCD(12,18,24)"), 6.0);
    assert_close(fixture.eval_number("Sheet1", "=LCM(4,6)"), 12.0);
    assert_close(fixture.eval_number("Sheet1", "=LCM(0,5)"), 0.0);
    assert_eq!(fixture.eval_error("Sheet1", "=GCD(-1,2)"), ExcelError::Num);
    assert_eq!(fixture.eval_text("Sheet1", "=BASE(255,16)"), "FF");
    assert_eq!(fixture.eval_text("Sheet1", "=BASE(7,2,8)"), "00000111");
    assert_close(fixture.eval_number("Sheet1", "=DECIMAL(\"FF\",16)"), 255.0);
    assert_close(fixture.eval_number("Sheet1", "=DECIMAL(\"111\",2)"), 7.0);
    assert_close(fixture.eval_number("Sheet1", "=DECIMAL(\"Z\",36)"), 35.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=DECIMAL(\"2\",2)"),
        ExcelError::Num
    );
    assert_eq!(fixture.eval_error("Sheet1", "=BASE(1,37)"), ExcelError::Num);
}

#[test]
fn roman_and_arabic_forms() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_text("Sheet1", "=ROMAN(499)"), "CDXCIX");
    assert_eq!(fixture.eval_text("Sheet1", "=ROMAN(499,1)"), "LDVLIV");
    assert_eq!(fixture.eval_text("Sheet1", "=ROMAN(499,2)"), "XDIX");
    assert_eq!(fixture.eval_text("Sheet1", "=ROMAN(499,4)"), "ID");
    assert_eq!(fixture.eval_text("Sheet1", "=ROMAN(0)"), "");
    assert_close(
        fixture.eval_number("Sheet1", "=ARABIC(\"MCMXCIX\")"),
        1999.0,
    );
    assert_close(fixture.eval_number("Sheet1", "=ARABIC(\"\")"), 0.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=ARABIC(\"ABC\")"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=ROMAN(4000)"),
        ExcelError::Value
    );
}

#[test]
fn multinomial_seriessum_and_pairwise_sums() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=MULTINOMIAL(2,3)"), 10.0);
    assert_close(fixture.eval_number("Sheet1", "=MULTINOMIAL(1,1,1)"), 6.0);
    assert_close(
        fixture.eval_number("Sheet1", "=SERIESSUM(2,1,1,{1,2,3})"),
        34.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=SUMX2MY2({1,2},{3,4})"),
        -20.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=SUMX2PY2({1,2},{3,4})"),
        30.0,
    );
    assert_close(fixture.eval_number("Sheet1", "=SUMXMY2({1,2},{3,4})"), 8.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=SUMX2MY2({1,2},{3})"),
        ExcelError::Na
    );
}

#[test]
fn subtotal_function_numbers() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=SUBTOTAL(9,{1,2,3})"), 6.0);
    assert_close(fixture.eval_number("Sheet1", "=SUBTOTAL(1,{1,2,3})"), 2.0);
    assert_close(fixture.eval_number("Sheet1", "=SUBTOTAL(4,{1,5,3})"), 5.0);
    assert_close(fixture.eval_number("Sheet1", "=SUBTOTAL(5,{1,5,3})"), 1.0);
    assert_close(fixture.eval_number("Sheet1", "=SUBTOTAL(6,{1,2,3})"), 6.0);
    assert_close(fixture.eval_number("Sheet1", "=SUBTOTAL(103,{1,2,3})"), 3.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=SUBTOTAL(0,{1,2,3})"),
        ExcelError::Value
    );
}

#[test]
fn aggregate_function_numbers_and_options() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=AGGREGATE(9,6,{1,2,3})"),
        6.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=AGGREGATE(14,6,{1,5,3},2)"),
        3.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=AGGREGATE(15,6,{1,5,3},2)"),
        3.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=AGGREGATE(16,6,{1,2,3,4},0.5)"),
        2.5,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=AGGREGATE(17,6,{1,2,3,4},1)"),
        1.75,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=AGGREGATE(13,6,{1,1,2,2})"),
        1.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=AGGREGATE(12,6,{1,3,2})"),
        2.0,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=AGGREGATE(9,8,{1,2})"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=AGGREGATE(14,6,{1,2})"),
        ExcelError::Value
    );
}

#[test]
fn aggregate_ignores_or_propagates_errors_by_option() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=1/0");
    fixture.set_number("Sheet1", "A2", 2.0);
    fixture.set_number("Sheet1", "A3", 3.0);
    assert_close(fixture.eval_number("Sheet1", "=AGGREGATE(9,6,A1:A3)"), 5.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=AGGREGATE(9,0,A1:A3)"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SUBTOTAL(9,A1:A3)"),
        ExcelError::Div0
    );
}

// ---------------------------------------------------------------------------
// Date wave 4
// ---------------------------------------------------------------------------

#[test]
fn datedif_units() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=DATEDIF(DATE(2020,1,1),DATE(2024,1,1),\"Y\")"),
        4.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DATEDIF(DATE(2020,1,1),DATE(2024,1,1),\"M\")"),
        48.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DATEDIF(DATE(2020,1,1),DATE(2024,1,1),\"D\")"),
        1461.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DATEDIF(DATE(2020,1,1),DATE(2024,1,1),\"YM\")"),
        0.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DATEDIF(DATE(2020,1,1),DATE(2024,1,1),\"MD\")"),
        0.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DATEDIF(DATE(2020,1,1),DATE(2024,1,1),\"YD\")"),
        0.0,
    );
}

#[test]
fn datedif_errors_and_partial_units() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=DATEDIF(DATE(2020,1,15),DATE(2024,3,14),\"Y\")"),
        4.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DATEDIF(DATE(2020,1,15),DATE(2024,3,14),\"YM\")"),
        1.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DATEDIF(DATE(2020,1,15),DATE(2024,3,14),\"MD\")"),
        28.0,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=DATEDIF(DATE(2024,1,1),DATE(2020,1,1),\"D\")"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=DATEDIF(DATE(2020,1,1),DATE(2024,1,1),\"X\")"),
        ExcelError::Num
    );
}

#[test]
fn days_and_days360() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=DAYS(DATE(2024,3,1),DATE(2024,2,1))"),
        29.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DAYS(DATE(2024,2,1),DATE(2024,3,1))"),
        -29.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DAYS360(DATE(2024,1,1),DATE(2024,7,1))"),
        180.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DAYS360(DATE(2024,1,31),DATE(2024,3,31),TRUE)"),
        60.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DAYS360(DATE(2024,1,31),DATE(2024,3,31))"),
        60.0,
    );
}

#[test]
fn yearfrac_bases() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=YEARFRAC(DATE(2024,1,1),DATE(2024,7,1),0)"),
        0.5,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=YEARFRAC(DATE(2024,1,1),DATE(2024,7,1),1)"),
        182.0 / 366.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=YEARFRAC(DATE(2024,1,1),DATE(2024,7,1),2)"),
        182.0 / 360.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=YEARFRAC(DATE(2024,1,1),DATE(2024,7,1),3)"),
        182.0 / 365.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=YEARFRAC(DATE(2024,1,1),DATE(2024,7,1),4)"),
        0.5,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=YEARFRAC(DATE(2024,1,1),DATE(2024,7,1),5)"),
        ExcelError::Num
    );
}

#[test]
fn isoweeknum_and_week_numbers() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=ISOWEEKNUM(DATE(2024,1,1))"),
        1.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=ISOWEEKNUM(DATE(2023,1,1))"),
        52.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=ISOWEEKNUM(DATE(2024,12,31))"),
        1.0,
    );
}

#[test]
fn networkdays_basic_and_holidays() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=DATE(2024,1,1)");
    assert_close(
        fixture.eval_number("Sheet1", "=NETWORKDAYS(DATE(2024,1,1),DATE(2024,1,31))"),
        23.0,
    );
    assert_close(
        fixture.eval_number(
            "Sheet1",
            "=NETWORKDAYS(DATE(2024,1,1),DATE(2024,1,5),A1:A1)",
        ),
        4.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=NETWORKDAYS(DATE(2024,1,5),DATE(2024,1,1))"),
        -5.0,
    );
}

#[test]
fn networkdays_intl_weekend_codes_and_masks() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number(
            "Sheet1",
            "=NETWORKDAYS.INTL(DATE(2024,1,1),DATE(2024,1,31),11)",
        ),
        27.0,
    );
    assert_close(
        fixture.eval_number(
            "Sheet1",
            "=NETWORKDAYS.INTL(DATE(2024,1,1),DATE(2024,1,7),7)",
        ),
        5.0,
    );
    assert_close(
        fixture.eval_number(
            "Sheet1",
            "=NETWORKDAYS.INTL(DATE(2024,1,1),DATE(2024,1,7),\"0000011\")",
        ),
        5.0,
    );
    assert_eq!(
        fixture.eval_error(
            "Sheet1",
            "=NETWORKDAYS.INTL(DATE(2024,1,1),DATE(2024,1,7),\"1111111\")",
        ),
        ExcelError::Value
    );
}

#[test]
fn workday_and_workday_intl() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=DATE(2024,1,5)");
    assert_close(
        fixture.eval_number("Sheet1", "=WORKDAY(DATE(2024,1,5),1)"),
        fixture.eval_number("Sheet1", "=DATE(2024,1,8)"),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=WORKDAY(DATE(2024,1,8),-1)"),
        fixture.eval_number("Sheet1", "=DATE(2024,1,5)"),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=WORKDAY.INTL(DATE(2024,1,5),1,7)"),
        fixture.eval_number("Sheet1", "=DATE(2024,1,7)"),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=WORKDAY(DATE(2024,1,4),1,A1:A1)"),
        fixture.eval_number("Sheet1", "=DATE(2024,1,8)"),
    );
}

#[test]
fn date_and_time_value_parsing() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=DATEVALUE(\"2024-03-15\")"),
        fixture.eval_number("Sheet1", "=DATE(2024,3,15)"),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DATEVALUE(\"3/15/2024\")"),
        fixture.eval_number("Sheet1", "=DATE(2024,3,15)"),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DATEVALUE(\"15-Mar-2024\")"),
        fixture.eval_number("Sheet1", "=DATE(2024,3,15)"),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DATEVALUE(\"Mar 15, 2024\")"),
        fixture.eval_number("Sheet1", "=DATE(2024,3,15)"),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=TIMEVALUE(\"18:30\")"),
        0.770_833_333_333_333_4,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=TIMEVALUE(\"6:30 PM\")"),
        0.770_833_333_333_333_4,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=DATEVALUE(\"not a date\")"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=TIMEVALUE(\"25:00\")"),
        ExcelError::Value
    );
}

#[test]
fn hour_minute_second_components() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=HOUR(TIME(1,2,3))"), 1.0);
    assert_close(fixture.eval_number("Sheet1", "=MINUTE(TIME(1,2,3))"), 2.0);
    assert_close(fixture.eval_number("Sheet1", "=SECOND(TIME(1,2,3))"), 3.0);
    assert_close(fixture.eval_number("Sheet1", "=HOUR(0.5)"), 12.0);
    assert_eq!(fixture.eval_error("Sheet1", "=HOUR(-1)"), ExcelError::Num);
}

#[test]
fn date_serial_boundaries_through_formulas() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=DATE(1900,2,28)"), 59.0);
    assert_close(fixture.eval_number("Sheet1", "=DATE(1900,3,1)"), 61.0);
    assert_close(fixture.eval_number("Sheet1", "=DAY(61)"), 1.0);
    assert_close(fixture.eval_number("Sheet1", "=MONTH(61)"), 3.0);
    assert_close(fixture.eval_number("Sheet1", "=YEAR(61)"), 1900.0);
}

#[test]
fn fixed_and_dollar_support_more_decimals() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_text("Sheet1", "=FIXED(1.2,4)"), "1.2000");
    assert_eq!(fixture.eval_text("Sheet1", "=DOLLAR(1.2,4)"), "$1.2000");
    assert_eq!(fixture.eval_text("Sheet1", "=FIXED(0,0)"), "0");
    assert_eq!(fixture.eval_text("Sheet1", "=DOLLAR(-0.5)"), "($0.50)");
}

#[test]
fn value_parses_currency_percent_and_scientific() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=VALUE(\"$1,234.50\")"),
        1234.5,
    );
    assert_close(fixture.eval_number("Sheet1", "=VALUE(\"2.5%\")"), 0.025);
    assert_close(fixture.eval_number("Sheet1", "=VALUE(\"1E3\")"), 1000.0);
    assert_close(fixture.eval_number("Sheet1", "=VALUE(\"(42)\")"), -42.0);
}

#[test]
fn base_and_decimal_additional_radices() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_text("Sheet1", "=BASE(0,2)"), "0");
    assert_eq!(fixture.eval_text("Sheet1", "=BASE(35,36)"), "Z");
    assert_close(
        fixture.eval_number("Sheet1", "=DECIMAL(\"0xFF\",16)"),
        255.0,
    );
    assert_close(fixture.eval_number("Sheet1", "=DECIMAL(\"0b101\",2)"), 5.0);
    assert_close(fixture.eval_number("Sheet1", "=DECIMAL(\"\",2)"), 0.0);
}

#[test]
fn roman_more_forms_and_arabic_subtractive() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_text("Sheet1", "=ROMAN(1999)"), "MCMXCIX");
    assert_eq!(fixture.eval_text("Sheet1", "=ROMAN(1999,4)"), "MIM");
    assert_close(fixture.eval_number("Sheet1", "=ARABIC(\"IV\")"), 4.0);
    assert_close(fixture.eval_number("Sheet1", "=ARABIC(\"-IV\")"), -4.0);
    assert_close(fixture.eval_number("Sheet1", "=ARABIC(\"IIII\")"), 4.0);
}

#[test]
fn aggregate_percentile_exclusive_and_quartiles() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=AGGREGATE(18,6,{1,2,3,4},0.5)"),
        2.5,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=AGGREGATE(19,6,{1,2,3,4},2)"),
        2.5,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=AGGREGATE(18,6,{1,2,3,4},0)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=AGGREGATE(19,6,{1,2,3},5)"),
        ExcelError::Num
    );
}

#[test]
fn seriessum_zero_and_empty_coefficients() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=SERIESSUM(0,0,1,{5,6})"),
        5.0,
    );
    assert_close(fixture.eval_number("Sheet1", "=SERIESSUM(2,0,1,{0})"), 0.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=SERIESSUM(0,-1,1,{1})"),
        ExcelError::Num
    );
}

#[test]
fn datevalue_two_digit_years_and_time_prefix() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=DATEVALUE(\"1/1/29\")"),
        fixture.eval_number("Sheet1", "=DATE(2029,1,1)"),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=DATEVALUE(\"1/1/30\")"),
        fixture.eval_number("Sheet1", "=DATE(1930,1,1)"),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=TIMEVALUE(\"2024-03-15 18:30\")"),
        fixture.eval_number("Sheet1", "=TIME(18,30,0)"),
    );
}

#[test]
fn networkdays_intl_weekend_masks_and_workday_negative() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number(
            "Sheet1",
            "=NETWORKDAYS.INTL(DATE(2024,1,1),DATE(2024,1,7),\"0000001\")",
        ),
        6.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=WORKDAY.INTL(DATE(2024,1,8),-1,\"0000001\")"),
        fixture.eval_number("Sheet1", "=DATE(2024,1,6)"),
    );
}

#[test]
fn textbefore_case_insensitive_and_array_delimiters() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXTBEFORE(\"aXbXc\",\"x\",1,1)"),
        "a"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXTAFTER(\"a-b_c\",{\"-\",\"_\"},1)"),
        "b_c"
    );
}

#[test]
fn textsplit_errors_and_default_pad() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=TEXTSPLIT(\"a,b\",\"\",,,,\"pad\")"),
        ExcelError::Value
    );
    let (rows, cols, values) = array(
        &fixture
            .eval("Sheet1", "=TEXTSPLIT(\"a;b,c\",\",\",\";\")")
            .value,
    );
    assert_eq!((rows, cols), (2, 2));
    assert_eq!(values[0], Value::Text("a".to_owned()));
    assert_eq!(values[1], Value::Error(ExcelError::Na));
    assert_eq!(values[2], Value::Text("b".to_owned()));
    assert_eq!(values[3], Value::Text("c".to_owned()));
}

#[test]
fn text_placeholder_in_fourth_section_with_conditions() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXT(5,\"0;[Red]-0;0;\\[@\\]\")"),
        "5"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXT(\"x\",\"0;[Red]-0;0;\\[@\\]\")"),
        "[x]"
    );
}

#[test]
fn text_lifts_arrays_and_propagates_element_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array(&fixture.eval("Sheet1", "=TEXT({1,2},\"0.0\")").value);
    assert_eq!((rows, cols), (1, 2));
    assert_eq!(
        values,
        vec![Value::Text("1.0".to_owned()), Value::Text("2.0".to_owned())]
    );
    let (_, _, values) = array(&fixture.eval("Sheet1", "=TEXT({1,#N/A},\"0\")").value);
    assert_eq!(values[0], Value::Text("1".to_owned()));
    assert_eq!(values[1], Value::Error(ExcelError::Na));
}

#[test]
fn dollar_and_fixed_lift_arrays() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (_, _, values) = array(&fixture.eval("Sheet1", "=DOLLAR({1,2},0)").value);
    assert_eq!(
        values,
        vec![Value::Text("$1".to_owned()), Value::Text("$2".to_owned())]
    );
    let (_, _, values) = array(&fixture.eval("Sheet1", "=FIXED({1000,2000},0)").value);
    assert_eq!(
        values,
        vec![
            Value::Text("1,000".to_owned()),
            Value::Text("2,000".to_owned())
        ]
    );
}
