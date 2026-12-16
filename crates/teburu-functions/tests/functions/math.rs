use super::*;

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
