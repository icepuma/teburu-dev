use super::*;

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
