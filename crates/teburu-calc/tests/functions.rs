//! Integration tests for the calculation engine and pilot function set.

mod common;

use common::Fixture;
use teburu_calc::value::Value;
use teburu_calc::{FunctionRegistry, Limits, MockEnvironment};
use teburu_core::address::CellAddr;
use teburu_core::date::{CivilDate, CivilTime, DateSystem};
use teburu_core::value::ExcelError;

fn sheet_serial(year: i32, month: u8, day: u8) -> f64 {
    DateSystem::Date1900
        .date_to_serial(CivilDate::new(year, month, day).expect("valid date"))
        .expect("serial")
}

fn array_values(value: &Value) -> Vec<Value> {
    match value {
        Value::Array(array) => array.values().to_vec(),
        other => panic!("expected array, got {other:?}"),
    }
}

#[test]
fn if_is_lazy_and_coerces_conditions_with_default_false_branch() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_number("Sheet1", "=IF(1>0,10,1/0)"), 10.0);
    assert_eq!(fixture.eval_number("Sheet1", "=IF(0,1/0,20)"), 20.0);
    assert_eq!(fixture.eval_number("Sheet1", "=IF(\"TRUE\",5,6)"), 5.0);
    assert_eq!(
        fixture.eval("Sheet1", "=IF(TRUE,5)").value,
        Value::Number(5.0)
    );
    assert_eq!(
        fixture.eval("Sheet1", "=IF(FALSE,5)").value,
        Value::Bool(false)
    );
    assert_eq!(
        fixture.eval("Sheet1", "=IF(TRUE,,9)").value,
        Value::Number(0.0)
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=IF(\"nope\",1,2)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=IF(#N/A,1,2)"),
        ExcelError::Na
    );
}

#[test]
fn iferror_and_ifna_only_evaluate_fallback_on_matching_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_number("Sheet1", "=IFERROR(1/0,42)"), 42.0);
    assert_eq!(fixture.eval_number("Sheet1", "=IFERROR(5,1/0)"), 5.0);
    assert_eq!(fixture.eval_number("Sheet1", "=IFNA(NA(),7)"), 7.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=IFNA(1/0,7)"),
        ExcelError::Div0
    );
    assert_eq!(fixture.eval_number("Sheet1", "=IFERROR(1/0,)"), 0.0);
    assert_eq!(fixture.eval_text("Sheet1", "=IFERROR(\"ok\",0)"), "ok");
}

#[test]
fn ifs_and_switch_short_circuit_and_return_documented_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_number("Sheet1", "=IFS(FALSE,1/0,TRUE,2,TRUE,3/0)"),
        2.0
    );
    assert_eq!(fixture.eval_number("Sheet1", "=IFS(1,5,1,1/0)"), 5.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=IFS(FALSE,1,FALSE,2)"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=IFS(TRUE,1,TRUE)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=SWITCH(2,1,\"one\",2,\"two\",\"other\")"),
        "two"
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=SWITCH(\"b\",\"A\",1,\"B\",2,99)"),
        2.0
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=SWITCH(5,1,\"one\",\"def\")"),
        "def"
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SWITCH(5,1,\"one\",2,\"two\")"),
        ExcelError::Na
    );
    assert_eq!(fixture.eval_number("Sheet1", "=SWITCH(1,1,2,2,1/0)"), 2.0);
}

#[test]
fn and_or_not_xor_handle_booleans_references_arrays_and_errors() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_bool("Sheet1", "A1", true);
    fixture.set_number("Sheet1", "A2", 1.0);
    fixture.set_text("Sheet1", "A3", "ignored");
    fixture.set_number("Sheet1", "B1", 0.0);
    assert!(fixture.eval_bool("Sheet1", "=AND(TRUE,1)"));
    assert!(!fixture.eval_bool("Sheet1", "=AND(TRUE,0)"));
    assert!(fixture.eval_bool("Sheet1", "=OR(FALSE,0,2)"));
    assert!(fixture.eval_bool("Sheet1", "=NOT(0)"));
    assert!(fixture.eval_bool("Sheet1", "=XOR(TRUE,TRUE,TRUE)"));
    assert!(!fixture.eval_bool("Sheet1", "=XOR(TRUE,TRUE)"));
    assert!(fixture.eval_bool("Sheet1", "=AND(A1:A3)"));
    assert!(!fixture.eval_bool("Sheet1", "=AND(B1,TRUE)"));
    assert!(fixture.eval_bool("Sheet1", "=OR(A1:A3)"));
    assert_eq!(
        fixture.eval_error("Sheet1", "=AND(TRUE,#N/A)"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=OR(FALSE,\"nope\")"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=AND(D1:D1)"),
        ExcelError::Value
    );
    assert_eq!(
        array_values(&fixture.eval("Sheet1", "=NOT({TRUE,FALSE})").value),
        vec![Value::Bool(false), Value::Bool(true)]
    );
}

#[test]
fn information_functions_inspect_values_blank_errors_and_arrays() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_text("Sheet1", "A2", "");
    fixture.set_number("Sheet1", "A3", 5.0);
    assert!(fixture.eval_bool("Sheet1", "=ISBLANK(A1)"));
    assert!(!fixture.eval_bool("Sheet1", "=ISBLANK(A2)"));
    assert!(!fixture.eval_bool("Sheet1", "=ISBLANK(\"\")"));
    assert!(fixture.eval_bool("Sheet1", "=ISERROR(1/0)"));
    assert!(!fixture.eval_bool("Sheet1", "=ISERROR(1)"));
    assert!(!fixture.eval_bool("Sheet1", "=ISERR(NA())"));
    assert!(fixture.eval_bool("Sheet1", "=ISERR(1/0)"));
    assert!(fixture.eval_bool("Sheet1", "=ISNA(NA())"));
    assert!(!fixture.eval_bool("Sheet1", "=ISNA(1/0)"));
    assert!(fixture.eval_bool("Sheet1", "=ISNUMBER(1)"));
    assert!(!fixture.eval_bool("Sheet1", "=ISNUMBER(\"1\")"));
    assert!(!fixture.eval_bool("Sheet1", "=ISNUMBER(A1)"));
    assert!(fixture.eval_bool("Sheet1", "=ISTEXT(\"\")"));
    assert!(fixture.eval_bool("Sheet1", "=ISLOGICAL(TRUE)"));
    assert!(!fixture.eval_bool("Sheet1", "=ISLOGICAL(1)"));
    assert_eq!(
        array_values(&fixture.eval("Sheet1", "=ISNUMBER({1,\"x\"})").value),
        vec![Value::Bool(true), Value::Bool(false)]
    );
}

#[test]
fn isref_isformula_type_error_type_na_n_and_boolean_literals() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "D1", "=1+1");
    fixture.set_number("Sheet1", "D2", 3.0);
    assert!(fixture.eval_bool("Sheet1", "=ISREF(A1)"));
    assert!(!fixture.eval_bool("Sheet1", "=ISREF(1+1)"));
    assert!(fixture.eval_bool("Sheet1", "=ISREF(A1:A2)"));
    assert!(fixture.eval_bool("Sheet1", "=ISFORMULA(D1)"));
    assert!(!fixture.eval_bool("Sheet1", "=ISFORMULA(D2)"));
    assert_eq!(
        fixture.eval_error("Sheet1", "=ISFORMULA(1)"),
        ExcelError::Value
    );
    assert_eq!(fixture.eval("Sheet1", "=TYPE(1)").value, Value::Number(1.0));
    assert_eq!(
        fixture.eval("Sheet1", "=TYPE(\"x\")").value,
        Value::Number(2.0)
    );
    assert_eq!(
        fixture.eval("Sheet1", "=TYPE(TRUE)").value,
        Value::Number(4.0)
    );
    assert_eq!(
        fixture.eval("Sheet1", "=TYPE(1/0)").value,
        Value::Number(16.0)
    );
    assert_eq!(
        fixture.eval("Sheet1", "=TYPE({1,2})").value,
        Value::Number(64.0)
    );
    assert_eq!(fixture.eval_number("Sheet1", "=ERROR.TYPE(1/0)"), 2.0);
    assert_eq!(fixture.eval_number("Sheet1", "=ERROR.TYPE(NA())"), 7.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=ERROR.TYPE(1)"),
        ExcelError::Na
    );
    assert_eq!(fixture.eval_error("Sheet1", "=NA()"), ExcelError::Na);
    assert_eq!(fixture.eval_number("Sheet1", "=N(TRUE)"), 1.0);
    assert_eq!(fixture.eval_number("Sheet1", "=N(\"5\")"), 0.0);
    assert_eq!(fixture.eval_error("Sheet1", "=N(1/0)"), ExcelError::Div0);
    assert!(fixture.eval_bool("Sheet1", "=TRUE()"));
    assert!(!fixture.eval_bool("Sheet1", "=FALSE()"));
}

#[test]
fn sum_product_min_max_aggregate_reference_and_direct_argument_semantics() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_number("Sheet1", "A2", 2.0);
    fixture.set_text("Sheet1", "A3", "3");
    fixture.set_bool("Sheet1", "A4", true);
    fixture.set_value(
        "Sheet1",
        "A5",
        teburu_core::value::CellValue::Error(ExcelError::Div0),
    );
    assert_eq!(fixture.eval_number("Sheet1", "=SUM(1,TRUE,\"2\")"), 4.0);
    assert_eq!(fixture.eval_number("Sheet1", "=SUM(A1:A4)"), 3.0);
    assert_eq!(
        fixture.eval_number("Sheet1", "=SUM(1,TRUE,\"2\",A1:A4)"),
        7.0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SUM(A1:A5)"),
        ExcelError::Div0
    );
    assert_eq!(fixture.eval_number("Sheet1", "=PRODUCT(2,3,4)"), 24.0);
    assert_eq!(fixture.eval_number("Sheet1", "=PRODUCT({2,3})"), 6.0);
    assert_eq!(fixture.eval_number("Sheet1", "=PRODUCT(A1:A2)"), 2.0);
    assert_eq!(fixture.eval_number("Sheet1", "=MIN(5,2,8)"), 2.0);
    assert_eq!(fixture.eval_number("Sheet1", "=MAX(-1,4)"), 4.0);
    assert_eq!(fixture.eval_number("Sheet1", "=MIN(A1:A4)"), 1.0);
    assert_eq!(fixture.eval_number("Sheet1", "=MAX(A1:A4)"), 2.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=MAX(A1:A5)"),
        ExcelError::Div0
    );
    assert_eq!(fixture.eval_number("Sheet1", "=MAX(TRUE,0)"), 1.0);
}

#[test]
fn rounding_int_trunc_mod_abs_sign_and_pi_edge_cases() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_number("Sheet1", "=ABS(-3)"), 3.0);
    assert_eq!(fixture.eval_number("Sheet1", "=SIGN(-2)"), -1.0);
    assert_eq!(fixture.eval_number("Sheet1", "=SIGN(0)"), 0.0);
    assert_eq!(fixture.eval_number("Sheet1", "=INT(-1.2)"), -2.0);
    assert_eq!(fixture.eval_number("Sheet1", "=INT(1.9)"), 1.0);
    assert_eq!(fixture.eval_number("Sheet1", "=TRUNC(-1.9)"), -1.0);
    assert_eq!(fixture.eval_number("Sheet1", "=TRUNC(1.234,2)"), 1.23);
    assert_eq!(fixture.eval_number("Sheet1", "=TRUNC(123.45,-2)"), 100.0);
    assert_eq!(fixture.eval_number("Sheet1", "=MOD(5,2)"), 1.0);
    assert_eq!(fixture.eval_number("Sheet1", "=MOD(-3,2)"), 1.0);
    assert_eq!(fixture.eval_number("Sheet1", "=MOD(3,-2)"), -1.0);
    assert_eq!(fixture.eval_error("Sheet1", "=MOD(3,0)"), ExcelError::Div0);
    assert_eq!(fixture.eval_number("Sheet1", "=ROUND(2.5,0)"), 3.0);
    assert_eq!(fixture.eval_number("Sheet1", "=ROUND(-2.5,0)"), -3.0);
    assert_eq!(fixture.eval_number("Sheet1", "=ROUND(1.2345,2)"), 1.23);
    assert_eq!(fixture.eval_number("Sheet1", "=ROUNDUP(1.21,1)"), 1.3);
    assert_eq!(fixture.eval_number("Sheet1", "=ROUNDUP(-1.21,1)"), -1.3);
    assert_eq!(fixture.eval_number("Sheet1", "=ROUNDDOWN(1.29,1)"), 1.2);
    assert_eq!(fixture.eval_number("Sheet1", "=ROUNDDOWN(-1.29,1)"), -1.2);
    assert_eq!(fixture.eval_number("Sheet1", "=ROUND(1234.5,-2)"), 1200.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=ABS(\"x\")"),
        ExcelError::Value
    );
    let pi = fixture.eval_number("Sheet1", "=PI()");
    assert!((pi - std::f64::consts::PI).abs() < 1e-15);
}

#[test]
fn sumproduct_sumif_and_sumifs_handle_criteria_and_shape_errors() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    let values = [1.0, 2.0, 3.0, 4.0];
    let sums = [10.0, 20.0, 30.0, 40.0];
    let labels = ["apple", "banana", "apricot", "cherry"];
    for index in 0..4 {
        let row = index + 1;
        fixture.set_number("Sheet1", &format!("A{row}"), values[index]);
        fixture.set_number("Sheet1", &format!("B{row}"), sums[index]);
        fixture.set_text("Sheet1", &format!("C{row}"), labels[index]);
    }
    for (cell, value) in [("E1", 1.0), ("F1", 2.0), ("E2", 3.0), ("F2", 4.0)] {
        fixture.set_number("Sheet1", cell, value);
    }
    for (cell, value) in [("G1", 5.0), ("H1", 6.0), ("G2", 7.0), ("H2", 8.0)] {
        fixture.set_number("Sheet1", cell, value);
    }
    assert_eq!(
        fixture.eval_number("Sheet1", "=SUMPRODUCT(E1:F2,G1:H2)"),
        70.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=SUMPRODUCT({1,2;3,4},{10,10;10,10})"),
        100.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=SUMPRODUCT({1,\"x\"},{2,2})"),
        2.0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SUMPRODUCT({1,2},{1,2,3})"),
        ExcelError::Value
    );
    assert_eq!(fixture.eval_number("Sheet1", "=SUMIF(A1:A4,\">2\")"), 7.0);
    assert_eq!(
        fixture.eval_number("Sheet1", "=SUMIF(A1:A4,\">=2\",B1:B4)"),
        90.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=SUMIF(C1:C4,\"ap*\",B1:B4)"),
        40.0
    );
    assert_eq!(fixture.eval_number("Sheet1", "=SUMIF(A1:A4,2)"), 2.0);
    assert_eq!(fixture.eval_number("Sheet1", "=SUMIF(A1:A4,\"<>2\")"), 8.0);
    assert_eq!(fixture.eval_number("Sheet1", "=SUMIF(A1:A4,\"<>\")"), 10.0);
    assert_eq!(fixture.eval_number("Sheet1", "=SUMIF(A1:A4,\"\")"), 0.0);
    assert_eq!(
        fixture.eval_number("Sheet1", "=SUMIFS(B1:B4,A1:A4,\">1\",C1:C4,\"ap*\")"),
        30.0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SUMIFS(B1:B4,A1:A4,\">1\",C1:C4)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SUMIFS(B1:B4,A1:A3,\"c\")"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SUMIF(A1:A3,\"x\",B1:B4)"),
        ExcelError::Value
    );
}

#[test]
fn row_rows_column_columns_resolve_references_and_anchor_context() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_at("Sheet1", "C5", "=ROW()").value,
        Value::Number(5.0)
    );
    assert_eq!(
        fixture.eval_at("Sheet1", "C5", "=COLUMN()").value,
        Value::Number(3.0)
    );
    assert_eq!(fixture.eval_number("Sheet1", "=ROW(B7)"), 7.0);
    assert_eq!(fixture.eval_number("Sheet1", "=COLUMN(D2)"), 4.0);
    assert_eq!(fixture.eval_number("Sheet1", "=ROWS(A1:B3)"), 3.0);
    assert_eq!(fixture.eval_number("Sheet1", "=COLUMNS(A1:B3)"), 2.0);
    assert_eq!(fixture.eval_number("Sheet1", "=ROWS({1,2;3,4})"), 2.0);
    assert_eq!(fixture.eval_number("Sheet1", "=COLUMNS({1,2;3,4})"), 2.0);
    assert_eq!(fixture.eval_error("Sheet1", "=ROW(1)"), ExcelError::Value);
    assert_eq!(fixture.eval_error("Sheet1", "=ROW()"), ExcelError::Value);
}

#[test]
fn len_left_right_and_mid_use_unicode_char_semantics_and_bounds() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_number("Sheet1", "=LEN(\"héllo\")"), 5.0);
    assert_eq!(fixture.eval_number("Sheet1", "=LEN(\"\")"), 0.0);
    assert_eq!(fixture.eval_number("Sheet1", "=LEN(123)"), 3.0);
    assert_eq!(fixture.eval_text("Sheet1", "=LEFT(\"abcdef\",3)"), "abc");
    assert_eq!(fixture.eval_text("Sheet1", "=LEFT(\"abc\")"), "a");
    assert_eq!(fixture.eval_text("Sheet1", "=LEFT(\"abc\",0)"), "");
    assert_eq!(
        fixture.eval_error("Sheet1", "=LEFT(\"abc\",-1)"),
        ExcelError::Value
    );
    assert_eq!(fixture.eval_text("Sheet1", "=RIGHT(\"abcdef\",2)"), "ef");
    assert_eq!(fixture.eval_text("Sheet1", "=RIGHT(\"abc\",10)"), "abc");
    assert_eq!(fixture.eval_text("Sheet1", "=MID(\"abcdef\",2,3)"), "bcd");
    assert_eq!(fixture.eval_text("Sheet1", "=MID(\"abc\",2,10)"), "bc");
    assert_eq!(fixture.eval_text("Sheet1", "=MID(\"abc\",10,1)"), "");
    assert_eq!(
        fixture.eval_error("Sheet1", "=MID(\"abc\",0,1)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=MID(\"abc\",2,-1)"),
        ExcelError::Value
    );
}

#[test]
fn find_and_search_are_case_sensitive_insensitive_and_support_wildcards() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_number("Sheet1", "=FIND(\"b\",\"abc\")"), 2.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=FIND(\"B\",\"abc\")"),
        ExcelError::Value
    );
    assert_eq!(fixture.eval_number("Sheet1", "=FIND(\"\",\"abc\",2)"), 2.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=FIND(\"z\",\"abc\")"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=FIND(\"a\",\"abc\",0)"),
        ExcelError::Value
    );
    assert_eq!(fixture.eval_number("Sheet1", "=SEARCH(\"B\",\"abc\")"), 2.0);
    assert_eq!(
        fixture.eval_number("Sheet1", "=SEARCH(\"?c\",\"abcd\")"),
        2.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=SEARCH(\"a*c\",\"abc\")"),
        1.0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SEARCH(\"x\",\"abc\")"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SEARCH(\"a\",\"abc\",5)"),
        ExcelError::Value
    );
}

#[test]
fn substitute_replace_trim_and_case_functions_cover_string_edges() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_text("Sheet1", "=SUBSTITUTE(\"a-b-c\",\"-\",\"_\")"),
        "a_b_c"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=SUBSTITUTE(\"a-b-c\",\"-\",\"_\",2)"),
        "a-b_c"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=SUBSTITUTE(\"abc\",\"\",\"x\")"),
        "abc"
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SUBSTITUTE(\"abc\",\"a\",\"x\",0)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=REPLACE(\"abcdef\",2,3,\"XY\")"),
        "aXYef"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=REPLACE(\"abc\",10,2,\"Z\")"),
        "abcZ"
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=REPLACE(\"abc\",0,1,\"x\")"),
        ExcelError::Value
    );
    assert_eq!(fixture.eval_text("Sheet1", "=TRIM(\"  a   b  \")"), "a b");
    assert_eq!(fixture.eval_text("Sheet1", "=LOWER(\"AbC\")"), "abc");
    assert_eq!(fixture.eval_text("Sheet1", "=UPPER(\"AbC\")"), "ABC");
    assert_eq!(
        fixture.eval_text("Sheet1", "=PROPER(\"hello world\")"),
        "Hello World"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=PROPER(\"don't stop\")"),
        "Don'T Stop"
    );
}

#[test]
fn concat_textjoin_value_and_exact_handle_coercion_and_errors() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_number("Sheet1", "A2", 2.0);
    assert_eq!(
        fixture.eval_text("Sheet1", "=CONCAT(\"a\",1,TRUE)"),
        "a1TRUE"
    );
    assert_eq!(fixture.eval_text("Sheet1", "=CONCAT(A1:A2)"), "12");
    assert_eq!(
        fixture.eval_text("Sheet1", "=CONCATENATE(\"x\",\"y\")"),
        "xy"
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=CONCAT(\"a\",#N/A)"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXTJOIN(\"-\",TRUE,\"a\",\"\",\"b\")"),
        "a-b"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXTJOIN(\"-\",FALSE,\"a\",\"\",\"b\")"),
        "a--b"
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=VALUE(\"$1,234.5\")"),
        1234.5
    );
    assert_eq!(fixture.eval_number("Sheet1", "=VALUE(\"5%\")"), 0.05);
    assert_eq!(fixture.eval_number("Sheet1", "=VALUE(12)"), 12.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=VALUE(\"abc\")"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=VALUE(TRUE)"),
        ExcelError::Value
    );
    assert!(fixture.eval_bool("Sheet1", "=EXACT(\"abc\",\"abc\")"));
    assert!(!fixture.eval_bool("Sheet1", "=EXACT(\"abc\",\"ABC\")"));
    assert_eq!(
        fixture.eval_error("Sheet1", "=EXACT(1,#REF!)"),
        ExcelError::Ref
    );
}

#[test]
fn date_construction_year_month_day_and_calendar_normalization() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_number("Sheet1", "=DATE(2024,2,29)"),
        sheet_serial(2024, 2, 29)
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=DATE(2024,3,1)"),
        sheet_serial(2024, 3, 1)
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=DATE(2023,13,1)"),
        sheet_serial(2024, 1, 1)
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=DATE(2024,1,0)"),
        sheet_serial(2023, 12, 31)
    );
    assert_eq!(fixture.eval_number("Sheet1", "=DATE(0,1,1)"), 1.0);
    assert_eq!(fixture.eval_number("Sheet1", "=DATE(1900,2,29)"), 60.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=DATE(10000,1,1)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=DATE(-1,1,1)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=DATE(1,-1e20,1)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=DATE(1,1,-1e20)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=YEAR(DATE(2024,7,4))"),
        2024.0
    );
    assert_eq!(fixture.eval_number("Sheet1", "=MONTH(DATE(2024,7,4))"), 7.0);
    assert_eq!(fixture.eval_number("Sheet1", "=DAY(DATE(2024,7,4))"), 4.0);
    assert_eq!(fixture.eval_number("Sheet1", "=YEAR(60)"), 1900.0);
    assert_eq!(fixture.eval_number("Sheet1", "=MONTH(60)"), 2.0);
    assert_eq!(fixture.eval_number("Sheet1", "=DAY(60)"), 29.0);
    assert_eq!(fixture.eval_error("Sheet1", "=YEAR(-1)"), ExcelError::Num);
}

#[test]
fn today_and_now_convert_environment_civil_time_using_date_system() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    let registry = FunctionRegistry::with_builtins();
    let limits = Limits::default();
    let mut env = MockEnvironment::from_civil(2026, 7, 4, 18, 45, 30).expect("env");
    let today = fixture
        .eval_with("Sheet1", "=TODAY()", &mut env, &limits, &registry)
        .expect("today")
        .value;
    assert_eq!(today, Value::Number(sheet_serial(2026, 7, 4)));
    let now = fixture
        .eval_with("Sheet1", "=NOW()", &mut env, &limits, &registry)
        .expect("now")
        .value;
    let expected_now = DateSystem::Date1900
        .date_time_to_serial(
            CivilDate::new(2026, 7, 4).expect("date"),
            CivilTime::from_hms(18, 45, 30).expect("time"),
        )
        .expect("serial");
    assert_eq!(now, Value::Number(expected_now));

    fixture.workbook.set_calc_settings(
        teburu_core::workbook::CalcSettings::new().with_date_system(DateSystem::Date1904),
    );
    let mut env1904 = MockEnvironment::from_civil(2024, 1, 1, 0, 0, 0).expect("env");
    let today1904 = fixture
        .eval_with("Sheet1", "=TODAY()", &mut env1904, &limits, &registry)
        .expect("today 1904")
        .value;
    let expected = DateSystem::Date1904
        .date_to_serial(CivilDate::new(2024, 1, 1).expect("date"))
        .expect("serial");
    assert_eq!(today1904, Value::Number(expected));
}

#[test]
fn edate_and_eomonth_add_months_clamp_days_and_report_overflow() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_number("Sheet1", "=EDATE(DATE(2024,1,31),1)"),
        sheet_serial(2024, 2, 29)
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=EDATE(DATE(2024,1,31),-1)"),
        sheet_serial(2023, 12, 31)
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=EDATE(DATE(2024,1,15),12)"),
        sheet_serial(2025, 1, 15)
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=EOMONTH(DATE(2024,1,15),0)"),
        sheet_serial(2024, 1, 31)
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=EOMONTH(DATE(2024,1,15),1)"),
        sheet_serial(2024, 2, 29)
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=EOMONTH(DATE(2023,1,15),1)"),
        sheet_serial(2023, 2, 28)
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=EDATE(-1,1)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=EOMONTH(DATE(9999,12,31),1)"),
        ExcelError::Num
    );
}

#[test]
fn choose_is_lazy_and_index_handles_rows_columns_slices_and_ref_errors() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    let matrix = [
        ("A1", 1.0),
        ("B1", 2.0),
        ("A2", 3.0),
        ("B2", 4.0),
        ("A3", 5.0),
        ("B3", 6.0),
    ];
    for (cell, value) in matrix {
        fixture.set_number("Sheet1", cell, value);
    }
    assert_eq!(
        fixture.eval_text("Sheet1", "=CHOOSE(2,\"a\",\"b\",\"c\")"),
        "b"
    );
    assert_eq!(fixture.eval_number("Sheet1", "=CHOOSE(1,42,1/0)"), 42.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=CHOOSE(2,1,1/0)"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=CHOOSE(0,1)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=CHOOSE(3,1,2)"),
        ExcelError::Value
    );
    assert_eq!(fixture.eval_number("Sheet1", "=INDEX(A1:B3,2,2)"), 4.0);
    assert_eq!(fixture.eval_number("Sheet1", "=INDEX(A1:B3,3,1)"), 5.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=INDEX(A1:B3,2,3)"),
        ExcelError::Ref
    );
    assert_eq!(
        array_values(&fixture.eval("Sheet1", "=INDEX(A1:B3,0,1)").value),
        vec![Value::Number(1.0), Value::Number(3.0), Value::Number(5.0)]
    );
    assert_eq!(
        array_values(&fixture.eval("Sheet1", "=INDEX(A1:B3,2,0)").value),
        vec![Value::Number(3.0), Value::Number(4.0)]
    );
    assert_eq!(fixture.eval_number("Sheet1", "=INDEX({10,20,30},2)"), 20.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=INDEX(A1:B3,4,1)"),
        ExcelError::Ref
    );
}

#[test]
fn match_handles_exact_approximate_descending_text_and_wildcard_lookup() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    for (row, key) in [10.0, 20.0, 30.0, 40.0].into_iter().enumerate() {
        fixture.set_number("Sheet1", &format!("A{}", row + 1), key);
    }
    assert_eq!(fixture.eval_number("Sheet1", "=MATCH(30,A1:A4,0)"), 3.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=MATCH(25,A1:A4,0)"),
        ExcelError::Na
    );
    assert_eq!(fixture.eval_number("Sheet1", "=MATCH(25,A1:A4)"), 2.0);
    assert_eq!(fixture.eval_number("Sheet1", "=MATCH(50,A1:A4,1)"), 4.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=MATCH(5,A1:A4,1)"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=MATCH(25,{40,30,20,10},-1)"),
        2.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=MATCH(\"B\",{\"a\",\"b\",\"c\"},0)"),
        2.0
    );
    assert_eq!(
        fixture.eval_number(
            "Sheet1",
            "=MATCH(\"b*\",{\"apple\",\"banana\",\"cherry\"},0)"
        ),
        2.0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=MATCH(1,{1,2;3,4},0)"),
        ExcelError::Na
    );
}

#[test]
fn xlookup_handles_exact_not_found_defaults_approximate_wildcard_and_reverse_search() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    let keys = [10.0, 20.0, 30.0, 40.0];
    let labels = ["alpha", "beta", "gamma", "delta"];
    let values = [100.0, 200.0, 300.0, 400.0];
    for index in 0..4 {
        let row = index + 1;
        fixture.set_number("Sheet1", &format!("A{row}"), keys[index]);
        fixture.set_text("Sheet1", &format!("B{row}"), labels[index]);
        fixture.set_number("Sheet1", &format!("C{row}"), values[index]);
    }
    fixture.set_number("Sheet1", "E1", 1.0);
    fixture.set_number("Sheet1", "E2", 2.0);
    fixture.set_number("Sheet1", "E3", 2.0);
    fixture.set_text("Sheet1", "F1", "x");
    fixture.set_text("Sheet1", "F2", "y");
    fixture.set_text("Sheet1", "F3", "z");

    assert_eq!(
        fixture.eval_text("Sheet1", "=XLOOKUP(30,A1:A4,B1:B4)"),
        "gamma"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=XLOOKUP(99,A1:A4,B1:B4,\"missing\")"),
        "missing"
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=XLOOKUP(99,A1:A4,B1:B4)"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=XLOOKUP(25,A1:A4,B1:B4,\"none\",-1)"),
        "beta"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=XLOOKUP(25,A1:A4,B1:B4,\"none\",1)"),
        "gamma"
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=XLOOKUP(\"b*\",B1:B4,C1:C4,\"none\",2)"),
        200.0
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=XLOOKUP(2,E1:E3,F1:F3,\"none\",0,-1)"),
        "z"
    );
}

#[test]
fn vlookup_hlookup_and_lookup_handle_exact_approximate_and_array_forms() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_number(
            "Sheet1",
            r#"=VLOOKUP("b*",{"a",1;"Beta",2;"bb",3},2,FALSE)"#
        ),
        2.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", r#"=HLOOKUP("~?",{"a","?";1,2},2,FALSE)"#),
        2.0
    );
    let rows = [
        (10.0, "ten", 100.0),
        (20.0, "twenty", 200.0),
        (30.0, "thirty", 300.0),
        (40.0, "forty", 400.0),
    ];
    for (index, (key, label, value)) in rows.into_iter().enumerate() {
        let row = index + 1;
        fixture.set_number("Sheet1", &format!("A{row}"), key);
        fixture.set_text("Sheet1", &format!("B{row}"), label);
        fixture.set_number("Sheet1", &format!("C{row}"), value);
    }
    for (col, key) in [1.0, 2.0, 3.0, 4.0].into_iter().enumerate() {
        let letters = ["H", "I", "J", "K"][col];
        fixture.set_number("Sheet1", &format!("{letters}1"), key);
        fixture.set_text("Sheet1", &format!("{letters}2"), &format!("label{key}"));
    }
    assert_eq!(
        fixture.eval_number("Sheet1", "=VLOOKUP(20,A1:C4,3,FALSE)"),
        200.0
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=VLOOKUP(25,A1:C4,2,TRUE)"),
        "twenty"
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=VLOOKUP(25,A1:C4,2,FALSE)"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=VLOOKUP(10,A1:C4,0,FALSE)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=VLOOKUP(10,A1:C4,4,FALSE)"),
        ExcelError::Ref
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=HLOOKUP(2,H1:K2,2,FALSE)"),
        "label2"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=HLOOKUP(2.5,H1:K2,2,TRUE)"),
        "label2"
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=HLOOKUP(9,H1:K2,2,FALSE)"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=HLOOKUP(1,H1:K2,3,FALSE)"),
        ExcelError::Ref
    );
    assert_eq!(
        fixture.eval_text(
            "Sheet1",
            "=LOOKUP(25,{10,20,30,40},{\"a\",\"b\",\"c\",\"d\"})"
        ),
        "b"
    );
    assert_eq!(
        fixture.eval_text(
            "Sheet1",
            "=LOOKUP(50,{10,20,30,40},{\"a\",\"b\",\"c\",\"d\"})"
        ),
        "d"
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=LOOKUP(5,{10,20},{\"a\",\"b\"})"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=LOOKUP(2,{1,2,3;10,20,30})"),
        20.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=LOOKUP(2,{1,10;2,20;3,30})"),
        20.0
    );
}

#[test]
fn let_bindings_are_sequential_lexically_scoped_and_can_hold_references() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 2.0);
    fixture.set_number("Sheet1", "A2", 3.0);
    assert_eq!(fixture.eval_number("Sheet1", "=LET(x,5,x*2)"), 10.0);
    assert_eq!(fixture.eval_number("Sheet1", "=LET(x,1,y,x+2,x*y)"), 3.0);
    assert_eq!(
        fixture.eval_number("Sheet1", "=LET(x,10,LET(x,x+1,x))"),
        11.0
    );
    assert_eq!(fixture.eval_number("Sheet1", "=LET(x,1,x+1)"), 2.0);
    assert_eq!(fixture.eval_number("Sheet1", "=LET(r,A1:A2,SUM(r))"), 5.0);
    assert_eq!(
        fixture.eval_number("Sheet1", "=LET(a,2,b,3, (a+b)*a)"),
        10.0
    );
}

#[test]
fn lambda_closures_capture_locals_support_immediate_calls_and_isomitted() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_number("Sheet1", "=LAMBDA(x,x+1)(2)"), 3.0);
    assert_eq!(
        fixture.eval_number("Sheet1", "=LET(f,LAMBDA(x,x*2),f(21))"),
        42.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=LET(a,10,LAMBDA(x,x+a))(5)"),
        15.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=LET(f,LAMBDA(x,x+10),f(5))"),
        15.0
    );
    assert!(fixture.eval_bool("Sheet1", "=LET(f,LAMBDA(x,ISOMITTED(x)),f())"));
    assert!(!fixture.eval_bool("Sheet1", "=LET(f,LAMBDA(x,ISOMITTED(x)),f(1))"));
    assert!(fixture.eval_bool("Sheet1", "=LET(f,LAMBDA(x,y,ISOMITTED(y)),f(1))"));
    assert_eq!(
        fixture.eval_error("Sheet1", "=LAMBDA(x,x+1)(1,2)"),
        ExcelError::Value
    );
}

#[test]
fn map_reduce_scan_byrow_bycol_and_makearray_operate_on_arrays_and_lambdas() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        array_values(&fixture.eval("Sheet1", "=MAP({1,2,3},LAMBDA(x,x*2))").value),
        vec![Value::Number(2.0), Value::Number(4.0), Value::Number(6.0)]
    );
    assert_eq!(
        array_values(
            &fixture
                .eval("Sheet1", "=MAP({1,2},{10,20},LAMBDA(a,b,a+b))")
                .value
        ),
        vec![Value::Number(11.0), Value::Number(22.0)]
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=MAP({1,2},{1,2,3},LAMBDA(a,b,a+b))"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=REDUCE(0,{1,2,3,4},LAMBDA(a,b,a+b))"),
        10.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=REDUCE(1,{2,3,4},LAMBDA(a,b,a*b))"),
        24.0
    );
    assert_eq!(
        array_values(
            &fixture
                .eval("Sheet1", "=SCAN(0,{1,2,3},LAMBDA(a,b,a+b))")
                .value
        ),
        vec![Value::Number(1.0), Value::Number(3.0), Value::Number(6.0)]
    );
    assert_eq!(
        array_values(
            &fixture
                .eval("Sheet1", "=BYROW({1,2;3,4},LAMBDA(r,SUM(r)))")
                .value
        ),
        vec![Value::Number(3.0), Value::Number(7.0)]
    );
    assert_eq!(
        array_values(
            &fixture
                .eval("Sheet1", "=BYCOL({1,2;3,4},LAMBDA(c,SUM(c)))")
                .value
        ),
        vec![Value::Number(4.0), Value::Number(6.0)]
    );
    let made = fixture
        .eval("Sheet1", "=MAKEARRAY(2,3,LAMBDA(r,c,r*c))")
        .value;
    match &made {
        Value::Array(array) => {
            assert_eq!((array.rows(), array.cols()), (2, 3));
            assert_eq!(
                array.values(),
                &[
                    Value::Number(1.0),
                    Value::Number(2.0),
                    Value::Number(3.0),
                    Value::Number(2.0),
                    Value::Number(4.0),
                    Value::Number(6.0)
                ]
            );
        }
        other => panic!("expected array, got {other:?}"),
    }
    assert_eq!(
        fixture.eval_error("Sheet1", "=MAKEARRAY(0,1,LAMBDA(r,c,1))"),
        ExcelError::Value
    );
    let mut env = MockEnvironment::default();
    let registry = FunctionRegistry::with_builtins();
    let low = Limits::default().with_max_array_cells(5);
    let result = fixture.eval_with(
        "Sheet1",
        "=MAKEARRAY(2,3,LAMBDA(r,c,r*c))",
        &mut env,
        &low,
        &registry,
    );
    assert!(matches!(
        result,
        Err(teburu_calc::EvalError::ArrayLimitExceeded { cells: 6, limit: 5 })
    ));
}

#[test]
fn formula_cell_functions_can_read_workbook_context_and_array_results() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_number("Sheet1", "A2", 2.0);
    fixture.set_number("Sheet1", "A3", 3.0);
    fixture.set_formula("Sheet1", "B1", "=SUM(A1:A3)");
    let registry = FunctionRegistry::with_builtins();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let sheet = fixture.sheet_id("Sheet1");
    let evaluation = fixture.eval("Sheet1", "=SUM(A1:A3)+B1");
    assert_eq!(evaluation.value, Value::Number(12.0));
    let result = teburu_calc::evaluate_workbook(&fixture.workbook, &registry, &mut env, &limits)
        .expect("eval");
    assert_eq!(
        result.formula_value(&sheet, CellAddr::parse_a1("B1").expect("addr")),
        Some(&Value::Number(6.0))
    );
    let array = fixture.eval("Sheet1", "={1,2;3,4}+A1").value;
    assert_eq!(array_values(&array).len(), 4);
    assert_eq!(array_values(&array)[0], Value::Number(2.0));
}
