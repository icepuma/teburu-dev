use super::*;

#[test]
fn trimrange_reference_trims_all_edges() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "B2", 1.0);
    fixture.set_number("Sheet1", "C2", 2.0);
    fixture.set_number("Sheet1", "B3", 3.0);
    fixture.set_number("Sheet1", "C3", 4.0);
    assert_eq!(
        fixture.eval_number("Sheet1", "=ROWS(TRIMRANGE(A1:E5))"),
        2.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=COLUMNS(TRIMRANGE(A1:E5))"),
        2.0
    );
    assert_close(
        fixture.eval_number("Sheet1", "=SUM(TRIMRANGE(A1:E5))"),
        10.0,
    );
}

#[test]
fn trimrange_leading_and_trailing_axis_modes() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "C4", 7.0);
    assert_eq!(
        fixture.eval_number("Sheet1", "=ROWS(TRIMRANGE(A1:E5,1,0))"),
        2.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=COLUMNS(TRIMRANGE(A1:E5,1,0))"),
        5.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=ROWS(TRIMRANGE(A1:E5,2,0))"),
        4.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=COLUMNS(TRIMRANGE(A1:E5,0,1))"),
        3.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=COLUMNS(TRIMRANGE(A1:E5,0,2))"),
        3.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=ROWS(TRIMRANGE(A1:E5,0,3))"),
        5.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=ROWS(TRIMRANGE(A1:E5,3,3))"),
        1.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=COLUMNS(TRIMRANGE(A1:E5,3,3))"),
        1.0
    );
}

#[test]
fn trimrange_no_trim_codes_preserve_reference() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "C4", 7.0);
    assert_eq!(
        fixture.eval_number("Sheet1", "=ROWS(TRIMRANGE(A1:E5,0,0))"),
        5.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=COLUMNS(TRIMRANGE(A1:E5,0,0))"),
        5.0
    );
}

#[test]
fn trimrange_all_blank_reference_is_calc_error() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=TRIMRANGE(A1:E5)"),
        ExcelError::Calc
    );
}

#[test]
fn trimrange_empty_text_cell_counts_as_value() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_text("Sheet1", "B2", "");
    assert_eq!(
        fixture.eval_number("Sheet1", "=ROWS(TRIMRANGE(A1:E5))"),
        1.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=COLUMNS(TRIMRANGE(A1:E5))"),
        1.0
    );
}

#[test]
fn trimrange_scalars_and_arrays() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval("Sheet1", "=TRIMRANGE(5)").value,
        Value::Number(5.0)
    );
    assert_eq!(
        fixture.eval("Sheet1", "=TRIMRANGE(\"x\")").value,
        Value::Text("x".to_owned())
    );
    let (rows, cols, values) = array_value(fixture.eval("Sheet1", "=TRIMRANGE({1,2;3,4})").value);
    assert_eq!((rows, cols), (2, 2));
    assert_eq!(values.len(), 4);
}

#[test]
fn trimrange_invalid_trim_codes() {
    let fixture = Fixture::new(&["Sheet1"]);
    for formula in [
        "=TRIMRANGE(A1:B2,4)",
        "=TRIMRANGE(A1:B2,-1)",
        "=TRIMRANGE(A1:B2,0,4)",
        "=TRIMRANGE(A1:B2,\"x\")",
    ] {
        assert_eq!(
            fixture.eval_error("Sheet1", formula),
            ExcelError::Value,
            "{formula}"
        );
    }
}

#[test]
fn trimrange_formula_returning_empty_text_is_nonblank() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "C3", "=\"\"");
    assert_eq!(
        fixture.eval_number("Sheet1", "=ROWS(TRIMRANGE(A1:E5))"),
        1.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=COLUMNS(TRIMRANGE(A1:E5))"),
        1.0
    );
}
