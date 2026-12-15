//! Modern dynamic-array completion tests: GROUPBY, PIVOTBY, TRIMRANGE, and
//! their resource/error matrices.

mod common;

use common::Fixture;
use teburu_calc::value::Value;
use teburu_calc::{EvalError, FunctionRegistry, Limits, MockEnvironment};
use teburu_core::value::ExcelError;

fn assert_close(actual: f64, expected: f64) {
    let tolerance = 1e-9 * expected.abs().max(1.0);
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected}, got {actual}"
    );
}

fn array_value(value: Value) -> (usize, usize, Vec<Value>) {
    match value {
        Value::Array(array) => (array.rows(), array.cols(), array.values().to_vec()),
        other => panic!("expected array, got {other:?}"),
    }
}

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

#[test]
fn groupby_basic_sum_groups_sorted_keys() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array_value(
        fixture
            .eval("Sheet1", "=GROUPBY({\"A\";\"A\";\"B\"},{1;2;3},SUM,0,0)")
            .value,
    );
    assert_eq!((rows, cols), (2, 2));
    match (&values[0], &values[1], &values[2], &values[3]) {
        (Value::Text(a_key), Value::Number(a_sum), Value::Text(b_key), Value::Number(b_sum)) => {
            assert_eq!(a_key, "A");
            assert_close(*a_sum, 3.0);
            assert_eq!(b_key, "B");
            assert_close(*b_sum, 3.0);
        }
        other => panic!("unexpected GROUPBY cells: {other:?}"),
    }
}

#[test]
fn groupby_text_and_lambda_aggregators() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (_, _, values) = array_value(
        fixture
            .eval(
                "Sheet1",
                "=GROUPBY({\"A\";\"A\";\"B\"},{1;2;3},\"SUM\",0,0)",
            )
            .value,
    );
    assert_eq!(values.len(), 4);
    let (_, _, lambda_values) = array_value(
        fixture
            .eval(
                "Sheet1",
                "=GROUPBY({\"A\";\"A\";\"B\"},{1;2;3},LAMBDA(x,SUM(x)),0,0)",
            )
            .value,
    );
    assert_eq!(lambda_values[1], Value::Number(3.0));
    assert_eq!(lambda_values[3], Value::Number(3.0));
}

#[test]
fn groupby_aggregate_function_names() {
    let fixture = Fixture::new(&["Sheet1"]);
    let base = "GROUPBY({\"A\";\"A\";\"B\"},{1;2;3},";
    for (aggregator, expected_a, expected_b) in [
        ("AVERAGE", 1.5, 3.0),
        ("COUNT", 2.0, 1.0),
        ("COUNTA", 2.0, 1.0),
        ("MAX", 2.0, 3.0),
        ("MIN", 1.0, 3.0),
        ("MEDIAN", 1.5, 3.0),
        ("PRODUCT", 2.0, 3.0),
    ] {
        let formula = format!("={base}{aggregator},0,0)");
        let (_, _, values) = array_value(fixture.eval("Sheet1", &formula).value);
        match (&values[1], &values[3]) {
            (Value::Number(a), Value::Number(b)) => {
                assert_close(*a, expected_a);
                assert_close(*b, expected_b);
            }
            other => panic!("{formula} gave {other:?}"),
        }
    }
}

#[test]
fn groupby_multiple_row_and_value_fields() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array_value(
        fixture
            .eval(
                "Sheet1",
                "=GROUPBY({\"A\",\"X\";\"A\",\"Y\";\"A\",\"X\"},{1;2;3},SUM,0,0)",
            )
            .value,
    );
    assert_eq!((rows, cols), (2, 3));
    assert_eq!(values[0], Value::Text("A".to_owned()));
    assert_eq!(values[1], Value::Text("X".to_owned()));
    assert_close(
        match values[2] {
            Value::Number(number) => number,
            ref other => panic!("got {other:?}"),
        },
        4.0,
    );
    let (rows, cols, values) = array_value(
        fixture
            .eval(
                "Sheet1",
                "=GROUPBY({\"A\";\"A\";\"B\"},{1,10;2,20;3,30},SUM,0,0)",
            )
            .value,
    );
    assert_eq!((rows, cols), (2, 3));
    assert_close(
        match values[1] {
            Value::Number(number) => number,
            ref other => panic!("got {other:?}"),
        },
        3.0,
    );
    assert_close(
        match values[2] {
            Value::Number(number) => number,
            ref other => panic!("got {other:?}"),
        },
        30.0,
    );
}

#[test]
fn groupby_header_modes() {
    let fixture = Fixture::new(&["Sheet1"]);
    let input = "{\"Group\";\"A\";\"A\";\"B\"},{\"Value\";1;2;3}";
    let (rows, cols, values) = array_value(
        fixture
            .eval("Sheet1", &format!("=GROUPBY({input},SUM,3,0)"))
            .value,
    );
    assert_eq!((rows, cols), (3, 2));
    assert_eq!(values[0], Value::Text("Group".to_owned()));
    assert_eq!(values[1], Value::Text("Value".to_owned()));
    let (rows, cols, _) = array_value(
        fixture
            .eval("Sheet1", &format!("=GROUPBY({input},SUM,1,0)"))
            .value,
    );
    assert_eq!((rows, cols), (2, 2));
    let no_header = "{\"A\";\"A\";\"B\"},{1;2;3}";
    let (rows, cols, values) = array_value(
        fixture
            .eval("Sheet1", &format!("=GROUPBY({no_header},SUM,2,0)"))
            .value,
    );
    assert_eq!((rows, cols), (3, 2));
    assert_eq!(values[0], Value::Text("Row Field 1".to_owned()));
    assert_eq!(values[1], Value::Text("Value 1".to_owned()));
    let (rows, _, _) = array_value(
        fixture
            .eval("Sheet1", &format!("=GROUPBY({no_header},SUM,0,0)"))
            .value,
    );
    assert_eq!(rows, 2);
}

#[test]
fn groupby_sort_order_and_totals() {
    let fixture = Fixture::new(&["Sheet1"]);
    let base = "GROUPBY({\"B\";\"A\";\"C\"},{1;2;3},SUM,0,";
    let (_, _, ascending) = array_value(fixture.eval("Sheet1", &format!("{base}0,1)")).value);
    assert_eq!(
        [
            ascending[0].clone(),
            ascending[2].clone(),
            ascending[4].clone()
        ],
        [
            Value::Text("A".to_owned()),
            Value::Text("B".to_owned()),
            Value::Text("C".to_owned())
        ]
    );
    let (_, _, descending) = array_value(fixture.eval("Sheet1", &format!("{base}0,-1)")).value);
    assert_eq!(
        [
            descending[0].clone(),
            descending[2].clone(),
            descending[4].clone()
        ],
        [
            Value::Text("C".to_owned()),
            Value::Text("B".to_owned()),
            Value::Text("A".to_owned())
        ]
    );
    let (rows, cols, values) = array_value(fixture.eval("Sheet1", &format!("{base}1)")).value);
    assert_eq!((rows, cols), (4, 2));
    assert_eq!(values[0], Value::Text("A".to_owned()));
    assert_close(
        match values[7] {
            Value::Number(number) => number,
            ref other => panic!("got {other:?}"),
        },
        6.0,
    );
    let (rows, _, values) = array_value(fixture.eval("Sheet1", &format!("{base}-1)")).value);
    assert_eq!(rows, 4);
    assert_eq!(values[0], Value::Text("Total".to_owned()));
}

#[test]
fn groupby_filter_array_and_invalid_shape() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array_value(
        fixture
            .eval(
                "Sheet1",
                "=GROUPBY({\"A\";\"B\";\"C\"},{1;2;3},SUM,0,0,,{TRUE;FALSE;TRUE})",
            )
            .value,
    );
    assert_eq!((rows, cols), (2, 2));
    assert_eq!(values[0], Value::Text("A".to_owned()));
    assert_eq!(values[2], Value::Text("C".to_owned()));
    assert_eq!(
        fixture.eval_error("Sheet1", "=GROUPBY({\"A\";\"B\"},{1;2},SUM,0,0,,{TRUE})"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=GROUPBY({\"A\";\"B\"},{1;2;3},SUM,0,0)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=GROUPBY({\"A\";\"B\"},{1;2},\"NOPE\",0,0)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=GROUPBY({\"A\";\"B\"},{1;2},SUM,4,0)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=GROUPBY({\"A\";\"B\"},{1;2},SUM,0,0,5)"),
        ExcelError::Value
    );
}

#[test]
fn groupby_filters_all_rows_to_calc_error() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error(
            "Sheet1",
            "=GROUPBY({\"A\";\"B\"},{1;2},SUM,0,0,,{FALSE;FALSE})"
        ),
        ExcelError::Calc
    );
}

#[test]
fn groupby_percentof_uses_all_values_denominator() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (_, _, values) = array_value(
        fixture
            .eval(
                "Sheet1",
                "=GROUPBY({\"A\";\"A\";\"B\"},{1;2;7},\"PERCENTOF\",0,0)",
            )
            .value,
    );
    match (&values[1], &values[3]) {
        (Value::Number(a), Value::Number(b)) => {
            assert_close(*a, 0.3);
            assert_close(*b, 0.7);
        }
        other => panic!("unexpected percentof cells: {other:?}"),
    }
}

#[test]
fn groupby_array_and_fuel_budgets_are_typed() {
    let fixture = Fixture::new(&["Sheet1"]);
    let registry = FunctionRegistry::with_builtins();
    let limits = Limits::default().with_max_array_cells(4);
    let mut env = MockEnvironment::default();
    let result = fixture.eval_with(
        "Sheet1",
        "=GROUPBY({\"A\";\"B\";\"C\"},{1;2;3},\"SUM\",0,0)",
        &mut env,
        &limits,
        &registry,
    );
    assert!(matches!(
        result,
        Err(EvalError::ArrayLimitExceeded { limit: 4, .. })
    ));
    let limits = Limits::default().with_max_eval_steps(10);
    let mut env = MockEnvironment::default();
    let result = fixture.eval_with(
        "Sheet1",
        "=GROUPBY({\"A\";\"B\";\"C\"},{1;2;3},\"SUM\",0,0)",
        &mut env,
        &limits,
        &registry,
    );
    assert!(matches!(result, Err(EvalError::FuelExhausted { .. })));
}

#[test]
fn pivotby_basic_matrix_layout() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array_value(
        fixture
            .eval(
                "Sheet1",
                "=PIVOTBY({\"A\";\"A\";\"B\";\"B\"},{\"X\";\"Y\";\"X\";\"Y\"},{1;2;3;4},SUM,0,0,,0)",
            )
            .value,
    );
    assert_eq!((rows, cols), (2, 3));
    assert_eq!(values[0], Value::Text("A".to_owned()));
    assert_close(
        match values[1] {
            Value::Number(number) => number,
            ref other => panic!("got {other:?}"),
        },
        1.0,
    );
    assert_close(
        match values[2] {
            Value::Number(number) => number,
            ref other => panic!("got {other:?}"),
        },
        2.0,
    );
    assert_eq!(values[3], Value::Text("B".to_owned()));
    assert_close(
        match values[5] {
            Value::Number(number) => number,
            ref other => panic!("got {other:?}"),
        },
        4.0,
    );
}

#[test]
fn pivotby_missing_col_fields_creates_single_group() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array_value(
        fixture
            .eval("Sheet1", "=PIVOTBY({\"A\";\"B\"},,{1;2},\"SUM\",0,0,0,0)")
            .value,
    );
    assert_eq!((rows, cols), (2, 2));
    assert_eq!(values[0], Value::Text("A".to_owned()));
    assert_eq!(values[1], Value::Number(1.0));
    assert_eq!(values[2], Value::Text("B".to_owned()));
    assert_eq!(values[3], Value::Number(2.0));
}

#[test]
fn pivotby_multiple_value_columns() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array_value(
        fixture
            .eval(
                "Sheet1",
                "=PIVOTBY({\"A\";\"A\";\"B\"},{\"X\";\"Y\";\"X\"},{1,10;2,20;3,30},SUM,0,0,,0)",
            )
            .value,
    );
    assert_eq!((rows, cols), (2, 5));
    assert_eq!(values[0], Value::Text("A".to_owned()));
    assert_eq!(values[1], Value::Number(1.0));
    assert_eq!(values[2], Value::Number(10.0));
    assert_eq!(values[3], Value::Number(2.0));
    assert_eq!(values[4], Value::Number(20.0));
    assert_eq!(values[5], Value::Text("B".to_owned()));
    assert_eq!(values[8], Value::Number(0.0));
}

#[test]
fn pivotby_headers_and_totals() {
    let fixture = Fixture::new(&["Sheet1"]);
    let header_input =
        "{\"Group\";\"A\";\"A\";\"B\"},{\"Quarter\";\"Q1\";\"Q2\";\"Q1\"},{\"Sales\";1;2;3}";
    let (rows, cols, values) = array_value(
        fixture
            .eval("Sheet1", &format!("=PIVOTBY({header_input},SUM,3,0,,0)"))
            .value,
    );
    assert_eq!((rows, cols), (3, 3));
    assert_eq!(values[0], Value::Text("Group".to_owned()));
    assert_eq!(values[1], Value::Text("Q1".to_owned()));
    assert_eq!(values[2], Value::Text("Q2".to_owned()));
    assert_eq!(values[3], Value::Text("A".to_owned()));
    assert_eq!(values[4], Value::Number(1.0));
    assert_eq!(values[5], Value::Number(2.0));

    let basic = "PIVOTBY({\"A\";\"A\";\"B\";\"B\"},{\"X\";\"Y\";\"X\";\"Y\"},{1;2;3;4},SUM,0";
    let (rows, cols, values) =
        array_value(fixture.eval("Sheet1", &format!("={basic},1,0,1)")).value);
    assert_eq!((rows, cols), (3, 4));
    assert_eq!(values[0], Value::Text("A".to_owned()));
    assert_eq!(values[3], Value::Number(3.0));
    assert_eq!(values[7], Value::Number(7.0));
    assert_eq!(values[8], Value::Text("Total".to_owned()));
    assert_eq!(values[11], Value::Number(10.0));

    let (rows, _, values) = array_value(fixture.eval("Sheet1", &format!("={basic},-1,0,0)")).value);
    assert_eq!(rows, 3);
    assert_eq!(values[0], Value::Text("Total".to_owned()));
}

#[test]
fn pivotby_percentof_relative_to_modes() {
    let fixture = Fixture::new(&["Sheet1"]);
    let base = "PIVOTBY({\"A\";\"A\";\"B\";\"B\"},{\"X\";\"Y\";\"X\";\"Y\"},{1;2;3;4},\"PERCENTOF\",0,0,,0,,,";
    let (_, _, grand) = array_value(fixture.eval("Sheet1", &format!("{base}2)")).value);
    assert_close(
        match grand[1] {
            Value::Number(n) => n,
            ref o => panic!("{o:?}"),
        },
        0.1,
    );
    assert_close(
        match grand[2] {
            Value::Number(n) => n,
            ref o => panic!("{o:?}"),
        },
        0.2,
    );
    assert_close(
        match grand[4] {
            Value::Number(n) => n,
            ref o => panic!("{o:?}"),
        },
        0.3,
    );
    assert_close(
        match grand[5] {
            Value::Number(n) => n,
            ref o => panic!("{o:?}"),
        },
        0.4,
    );
    let (_, _, column) = array_value(fixture.eval("Sheet1", &format!("{base}0)")).value);
    assert_close(
        match column[1] {
            Value::Number(n) => n,
            ref o => panic!("{o:?}"),
        },
        0.25,
    );
    assert_close(
        match column[4] {
            Value::Number(n) => n,
            ref o => panic!("{o:?}"),
        },
        0.75,
    );
    assert_close(
        match column[2] {
            Value::Number(n) => n,
            ref o => panic!("{o:?}"),
        },
        1.0 / 3.0,
    );
    assert_close(
        match column[5] {
            Value::Number(n) => n,
            ref o => panic!("{o:?}"),
        },
        2.0 / 3.0,
    );
    let (_, _, row) = array_value(fixture.eval("Sheet1", &format!("{base}1)")).value);
    assert_close(
        match row[1] {
            Value::Number(n) => n,
            ref o => panic!("{o:?}"),
        },
        1.0 / 3.0,
    );
    assert_close(
        match row[4] {
            Value::Number(n) => n,
            ref o => panic!("{o:?}"),
        },
        3.0 / 7.0,
    );
}

#[test]
fn pivotby_sorting_filter_and_lambda() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (_, _, values) = array_value(
        fixture
            .eval(
                "Sheet1",
                "=PIVOTBY({\"A\";\"A\";\"B\";\"B\"},{\"X\";\"Y\";\"X\";\"Y\"},{1;2;3;4},SUM,0,0,-1,0,-1)",
            )
            .value,
    );
    assert_eq!(values[0], Value::Text("B".to_owned()));
    assert_close(
        match values[1] {
            Value::Number(n) => n,
            ref o => panic!("{o:?}"),
        },
        4.0,
    );
    assert_eq!(values[3], Value::Text("A".to_owned()));
    assert_close(
        match values[4] {
            Value::Number(n) => n,
            ref o => panic!("{o:?}"),
        },
        2.0,
    );
    let (rows, cols, values) = array_value(
        fixture
            .eval(
                "Sheet1",
                "=PIVOTBY({\"A\";\"B\";\"C\"},{\"X\";\"Y\";\"X\"},{1;2;3},SUM,0,0,,0,,{TRUE;FALSE;TRUE})",
            )
            .value,
    );
    assert_eq!((rows, cols), (2, 2));
    assert_eq!(values[0], Value::Text("A".to_owned()));
    assert_eq!(values[2], Value::Text("C".to_owned()));
    let (_, _, lambda) = array_value(
        fixture
            .eval(
                "Sheet1",
                "=PIVOTBY({\"A\";\"A\";\"B\"},{\"X\";\"Y\";\"X\"},{1;2;3},LAMBDA(x,SUM(x)*2),0,0,,0)",
            )
            .value,
    );
    assert_eq!(lambda[1], Value::Number(2.0));
    assert_eq!(lambda[4], Value::Number(6.0));
}

#[test]
fn pivotby_invalid_arguments_and_budgets() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=PIVOTBY({\"A\";\"B\"},{\"X\"},{1;2},SUM,0,0,,0)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error(
            "Sheet1",
            "=PIVOTBY({\"A\";\"A\"},{\"X\";\"Y\"},{1;2},SUM,0,0,,0,,,5)"
        ),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error(
            "Sheet1",
            "=PIVOTBY({\"A\";\"B\"},{\"X\";\"Y\"},{1;2},SUM,0,0,,0,,{TRUE})"
        ),
        ExcelError::Value
    );
    let registry = FunctionRegistry::with_builtins();
    let limits = Limits::default().with_max_array_cells(4);
    let mut env = MockEnvironment::default();
    let result = fixture.eval_with(
        "Sheet1",
        "=PIVOTBY({\"A\";\"B\"},{\"X\";\"Y\"},{1;2},SUM,0,0,,0)",
        &mut env,
        &limits,
        &registry,
    );
    assert!(matches!(
        result,
        Err(EvalError::ArrayLimitExceeded { limit: 4, .. })
    ));
    let limits = Limits::default().with_max_eval_steps(10);
    let mut env = MockEnvironment::default();
    let result = fixture.eval_with(
        "Sheet1",
        "=PIVOTBY({\"A\";\"B\"},{\"X\";\"Y\"},{1;2},SUM,0,0,,0)",
        &mut env,
        &limits,
        &registry,
    );
    assert!(matches!(result, Err(EvalError::FuelExhausted { .. })));
}

#[test]
fn trimrange_reference_scan_honors_fuel_budget() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "B2", 1.0);
    fixture.set_number("Sheet1", "C3", 2.0);
    let registry = FunctionRegistry::with_builtins();
    let limits = Limits::default().with_max_eval_steps(4);
    let mut env = MockEnvironment::default();
    let result = fixture.eval_with("Sheet1", "=TRIMRANGE(A1:E5)", &mut env, &limits, &registry);
    assert!(matches!(result, Err(EvalError::FuelExhausted { .. })));
}

#[test]
fn pivotby_default_totals_and_repeated_evaluation() {
    let fixture = Fixture::new(&["Sheet1"]);
    let formula = "=PIVOTBY({\"A\";\"A\";\"B\";\"B\"},{\"X\";\"Y\";\"X\";\"Y\"},{1;2;3;4},SUM)";
    let first = fixture.eval("Sheet1", formula).value;
    let (rows, cols, _) = array_value(first.clone());
    assert_eq!((rows, cols), (3, 4));
    assert_eq!(first, fixture.eval("Sheet1", formula).value);
}

#[test]
fn array_limit_helper_groupby_basic_sanity() {
    // Explicit width/height sanity for the helper used throughout this file.
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array_value(
        fixture
            .eval("Sheet1", "=GROUPBY({\"A\";\"B\"},{1;2},SUM,0,0)")
            .value,
    );
    assert_eq!((rows, cols), (2, 2));
    assert_eq!(values.len(), 4);
}
