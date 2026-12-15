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

#[test]
fn two_argument_aggregates_receive_the_filtered_total_set() {
    let fixture = Fixture::new(&["Sheet1"]);
    let ratio = "LAMBDA(subset,totalset,SUM(subset)/SUM(totalset))";
    let (_, _, cells) = array_value(
        fixture
            .eval(
                "Sheet1",
                &format!(
                    "=GROUPBY({{1;1;2;2}},{{1;2;3;4}},{ratio},0,0,,{{TRUE;FALSE;TRUE;FALSE}})"
                ),
            )
            .value,
    );
    assert_eq!(cells[1], Value::Number(0.25));
    for (mode, expected) in [(0, 0.25), (1, 1.0 / 3.0), (2, 0.1)] {
        let (_, _, cells) = array_value(
            fixture
                .eval(
                    "Sheet1",
                    &format!(
                        "=PIVOTBY({{1;1;2;2}},{{1;2;1;2}},{{1;2;3;4}},{ratio},0,0,,0,,,{mode})"
                    ),
                )
                .value,
        );
        assert_eq!(cells[1], Value::Number(expected));
    }
}

#[test]
fn sparse_pivot_checks_the_full_shape_before_aggregation() {
    let fixture = Fixture::new(&["Sheet1"]);
    let result = fixture.eval_with(
        "Sheet1",
        "=PIVOTBY(SEQUENCE(100),SEQUENCE(100),SEQUENCE(100),SUM,2,-1,,1)",
        &mut MockEnvironment::default(),
        &Limits::default().with_max_array_cells(100),
        &FunctionRegistry::with_builtins(),
    );
    assert!(
        matches!(
            result,
            Err(EvalError::ArrayLimitExceeded {
                cells: 10404,
                limit: 100
            })
        ),
        "{result:?}"
    );
}

#[test]
fn trim_references_match_all_axis_modes_on_a_sparse_sheet() {
    let mut f = Fixture::new(&["Sheet1"]);
    f.set_number("Sheet1", "B3", 2.0);
    f.set_number("Sheet1", "D4", 5.0);
    for (op, rows, cols) in [(".:", 8, 4), (":.", 4, 4), (".:.", 2, 3)] {
        let reference = format!("A1{op}E10");
        for (function, expected) in [("ROWS", rows), ("COLUMNS", cols), ("SUM", 7)] {
            let formula = format!("={function}({reference})");
            assert_eq!(
                f.eval_number("Sheet1", &formula),
                f64::from(expected),
                "{formula}"
            );
        }
    }
    for (x, r) in [(0, 10), (1, 8), (2, 4), (3, 2)] {
        for (y, c) in [(0, 5), (1, 4), (2, 4), (3, 3)] {
            let formula =
                format!("=ROWS(TRIMRANGE(A1:E10,{x},{y}))*100+COLUMNS(TRIMRANGE(A1:E10,{x},{y}))");
            assert_eq!(
                f.eval_number("Sheet1", &formula),
                f64::from(100 * r + c),
                "{formula}"
            );
        }
    }
    assert_eq!(
        f.eval_number("Sheet1", "=ROWS(TRIMRANGE(J1:K100,0,0))"),
        100.0
    );
    assert_eq!(f.eval_number("Sheet1", "=ROWS(TRIMRANGE(A1:E10,,0))"), 2.0);
}

#[test]
fn trim_reference_edges_include_false_zero_and_error_cells() {
    let mut f = Fixture::new(&["Sheet1"]);
    f.set_bool("Sheet1", "C2", false);
    f.set_number("Sheet1", "E3", 0.0);
    f.set_formula("Sheet1", "B4", "=1/0");
    assert_eq!(f.eval_number("Sheet1", "=ROWS(A1.:.F8)"), 3.0);
    assert_eq!(f.eval_number("Sheet1", "=COLUMNS(A1.:.F8)"), 4.0);
    assert_eq!(f.eval_error("Sheet1", "=SUM(A1.:.F8)"), ExcelError::Div0);
    assert_eq!(f.eval_error("Sheet1", "=TRIMRANGE(1/0)"), ExcelError::Div0);
    assert_eq!(
        f.eval_number("Sheet1", "=ROWS(TRIMRANGE(A1:F8,\"3\",TRUE))"),
        3.0
    );
}

#[test]
fn groupby_subtotals_use_source_rows_and_preserve_parent_order() {
    let f = Fixture::new(&["Sheet1"]);
    let base = "=GROUPBY({1,1;2,1;1,2;1,1},{2;30;8;2},AVERAGE,0,";
    for (options, expected) in [
        ("2,-2", [8., 2., 4., 30., 30., 10.5]),
        ("-2,-2", [10.5, 4., 8., 2., 30., 30.]),
        (",2", [2., 8., 4., 30., 30., 10.5]),
    ] {
        let (rows, cols, cells) = array_value(f.eval("Sheet1", &format!("{base}{options})")).value);
        assert_eq!((rows, cols), (6, 3));
        for (row, n) in cells.as_chunks::<3>().0.iter().zip(expected) {
            assert_eq!(row[2], Value::Number(n));
        }
    }
    for options in ["3", "-3", "2,,,1"] {
        assert_eq!(
            f.eval_error("Sheet1", &format!("{base}{options})")),
            ExcelError::Value
        );
    }
    let (_, _, cells) = array_value(f.eval("Sheet1", &format!("{base}0,-2,,1)")).value);
    assert_eq!(cells[2], Value::Number(8.));
}

#[test]
fn pivotby_subtotals_cross_both_axes_without_double_counting() {
    let f = Fixture::new(&["Sheet1"]);
    let formula = "=PIVOTBY({1,1;1,2;2,1;2,1},{1,1;1,2;1,1;2,1},{1;2;4;8},SUM,0,2,,-2)";
    let (rows, cols, cells) = array_value(f.eval("Sheet1", formula).value);
    assert_eq!((rows, cols), (6, 8));
    for (r, expected) in [
        (2, [3., 3., 1., 2., 0., 0.]),
        (4, [12., 4., 4., 0., 8., 8.]),
        (5, [15., 7., 5., 2., 8., 8.]),
    ] {
        assert_eq!(
            &cells[r * cols + 2..(r + 1) * cols],
            &expected.map(Value::Number)
        );
    }
    let result = f.eval_with(
        "Sheet1",
        formula,
        &mut MockEnvironment::default(),
        &Limits::default().with_max_array_cells(47),
        &FunctionRegistry::with_builtins(),
    );
    assert!(matches!(
        result,
        Err(EvalError::ArrayLimitExceeded { cells: 48, .. })
    ));
}

#[test]
fn value_sorts_keep_subtotals_fixed_and_use_hidden_axis_totals() {
    let f = Fixture::new(&["Sheet1"]);
    let (_, _, cells) = array_value(
        f.eval("Sheet1", "=GROUPBY({1,1;1,2;2,1},{2;8;30},SUM,0,2,-3)")
            .value,
    );
    assert_eq!(cells[2], Value::Number(8.));
    assert_eq!(cells[8], Value::Number(10.));
    let (_, _, cells) = array_value(
        f.eval(
            "Sheet1",
            "=PIVOTBY({1;1;2;2},{1;2;1;2},{2;4;1;9},SUM,0,0,-2,0,-2)",
        )
        .value,
    );
    assert_eq!(cells, [2., 9., 1., 1., 4., 2.].map(Value::Number));
    assert_eq!(
        f.eval_error("Sheet1", "=PIVOTBY({1;2},{1;2},{2;4},SUM,0,0,-3,0)"),
        ExcelError::Value
    );
}

#[test]
fn pivot_parent_totals_are_independent_of_visible_subtotals() {
    let f = Fixture::new(&["Sheet1"]);
    for function in [
        "PERCENTOF",
        "LAMBDA(subset,totalset,SUM(subset)/SUM(totalset))",
    ] {
        for depth in [0, 2] {
            for (mode, expected) in [(3, 0.25), (4, 0.2)] {
                let formula = format!(
                    "=PIVOTBY({{1,1;1,2;2,1;1,1;1,1}},{{1,1;1,1;1,1;1,2;2,1}},{{1;3;10;4;6}},{function},0,{depth},,{depth},,,{mode})"
                );
                let (_, _, cells) = array_value(f.eval("Sheet1", &formula).value);
                assert_eq!(cells[2], Value::Number(expected), "{formula}");
            }
        }
    }
}

#[test]
fn grouping_function_vectors_keep_each_group_and_its_totals_together() {
    let f = Fixture::new(&["Sheet1"]);
    for (formula, rows, cols, expected) in [
        (
            "GROUPBY({1;1;2},{3;7;9},HSTACK(SUM,LAMBDA(x,MAX(x))),0,1)",
            3,
            3,
            vec![1., 10., 7., 2., 9., 9.],
        ),
        (
            "GROUPBY({1;1;2},{3;7;9},VSTACK(SUM,MIN),0,0,-2)",
            4,
            2,
            vec![1., 10., 1., 3., 2., 9., 2., 9.],
        ),
        (
            "PIVOTBY({1;1;1},{1;1;2},{3;7;9},HSTACK(SUM,MIN),0,0,,1)",
            1,
            7,
            vec![1., 10., 3., 9., 9., 19., 3.],
        ),
        (
            "PIVOTBY({1;1;1},{1;1;2},{3;7;9},VSTACK(SUM,MAX),0,0,,0)",
            2,
            3,
            vec![1., 10., 9., 1., 7., 9.],
        ),
    ] {
        let (r, c, values) = array_value(f.eval("Sheet1", formula).value);
        assert_eq!((r, c), (rows, cols), "{formula}");
        assert!(
            values.starts_with(&expected.into_iter().map(Value::Number).collect::<Vec<_>>()),
            "{formula}: {values:?}"
        );
    }
}

#[test]
fn grouping_sort_vectors_follow_hierarchy_or_table_priority() {
    let f = Fixture::new(&["Sheet1"]);
    for (formula, expected) in [
        (
            "GROUPBY({1,1;1,2;2,1;2,2},{1;2;3;4},SUM,0,0,{-2,-1})",
            vec![4., 3., 2., 1.],
        ),
        (
            "GROUPBY({1,1;1,2;2,1;2,2},{1;2;3;4},SUM,0,0,{-2;-1},,1)",
            vec![4., 2., 3., 1.],
        ),
        (
            "PIVOTBY({1;1;1;1},{1,1;1,2;2,1;2,2},{1;2;3;4},SUM,0,0,,0,{-1,2})",
            vec![3., 4., 1., 2.],
        ),
    ] {
        let (_, c, v) = array_value(f.eval("Sheet1", formula).value);
        let measures = if c == 3 {
            v.into_iter().skip(2).step_by(3).collect()
        } else {
            v[1..].to_vec()
        };
        assert_eq!(
            measures,
            expected.into_iter().map(Value::Number).collect::<Vec<_>>(),
            "{formula}"
        );
    }
    for order in ["{1,-1}", "{1,3}", "{1,2;2,1}", "{0,1}"] {
        assert_eq!(
            f.eval(
                "Sheet1",
                &format!("GROUPBY({{1,1;2,2}},{{3;4}},SUM,0,0,{order})")
            )
            .value,
            Value::Error(ExcelError::Value)
        );
    }
}

#[test]
fn pivot_headers_preserve_field_types_and_leading_totals() {
    let f = Fixture::new(&["Sheet1"]);
    let (rows,cols,v)=array_value(f.eval("Sheet1",r#"PIVOTBY({"Item";"A";"A"},{"Year","Quarter";2025,1;2025,2},{"Units";4;6},SUM,3,0,,-1)"#).value);
    assert_eq!((rows, cols), (3, 4));
    assert_eq!(
        v,
        vec![
            Value::Empty,
            Value::Text("Total".into()),
            Value::Number(2025.),
            Value::Number(2025.),
            Value::Text("Item".into()),
            Value::Empty,
            Value::Number(1.),
            Value::Number(2.),
            Value::Text("A".into()),
            Value::Number(10.),
            Value::Number(4.),
            Value::Number(6.)
        ]
    );
}

#[test]
fn grouping_vectors_check_expanded_spills_and_isolate_errors() {
    let f = Fixture::new(&["Sheet1"]);
    let registry = FunctionRegistry::with_builtins();
    for (formula, cells) in [
        ("GROUPBY({1;2},{3;4},HSTACK(SUM,MAX),0,0)", 6),
        ("PIVOTBY({1;2},{1;1},{3;4},VSTACK(SUM,MAX),0,0,,0)", 8),
        ("PIVOTBY({1;1},{1,1;1,2},{3;4},SUM,2,0,,0)", 9),
    ] {
        for limit in [cells - 1, cells] {
            let result = f.eval_with(
                "Sheet1",
                formula,
                &mut MockEnvironment::default(),
                &Limits::default().with_max_array_cells(limit),
                &registry,
            );
            if limit == cells {
                assert!(
                    matches!(result.unwrap().value, Value::Array(_)),
                    "{formula}"
                );
            } else {
                assert!(
                    matches!(result,Err(EvalError::ArrayLimitExceeded{cells:n,..}) if n==cells),
                    "{formula}: {result:?}"
                );
            }
        }
    }
    let (_, _, v) = array_value(
        f.eval(
            "Sheet1",
            "GROUPBY({1;2},{2;#N/A},HSTACK(SUM,PERCENTOF),0,0)",
        )
        .value,
    );
    assert_eq!(v[1], Value::Number(2.));
    assert_eq!(v[2], Value::Error(ExcelError::Na));
}

#[test]
fn grouping_reads_function_and_sort_vectors_from_cells() {
    let mut f = Fixture::new(&["Sheet1"]);
    f.set_text("Sheet1", "D1", "SUM");
    f.set_text("Sheet1", "E1", "MAX");
    f.set_number("Sheet1", "F1", -1.);
    f.set_number("Sheet1", "F2", 2.);
    let (r, c, values) = array_value(
        f.eval("Sheet1", "GROUPBY({1,1;2,1;2,1},{5;2;1},D1:E1,0,0,F1:F2)")
            .value,
    );
    assert_eq!((r, c), (2, 4));
    assert_eq!(values, [2., 1., 3., 2., 1., 1., 5., 5.].map(Value::Number));
}

#[test]
fn grouping_counts_do_not_inherit_numeric_errors() {
    let f = Fixture::new(&["Sheet1"]);
    let (_, _, v) = array_value(
        f.eval(
            "Sheet1",
            r#"GROUPBY({1;1;1;1},{2;#N/A;"";TRUE},HSTACK(SUM,COUNT,COUNTA),0,0)"#,
        )
        .value,
    );
    assert_eq!(
        v,
        [
            Value::Number(1.),
            Value::Error(ExcelError::Na),
            Value::Number(1.),
            Value::Number(4.)
        ]
    );
}

#[test]
fn grouping_variance_uses_sample_and_population_denominators() {
    let f = Fixture::new(&["Sheet1"]);
    let (_, _, v) = array_value(
        f.eval(
            "Sheet1",
            "GROUPBY({1;1;1;2},{2;4;6;4},HSTACK(VAR.S,VAR.P,STDEV.S,STDEV.P),0,0)",
        )
        .value,
    );
    assert_eq!(
        v,
        [
            Value::Number(1.),
            Value::Number(4.),
            Value::Number(8. / 3.),
            Value::Number(2.),
            Value::Number((8_f64 / 3.).sqrt()),
            Value::Number(2.),
            Value::Error(ExcelError::Div0),
            Value::Number(0.),
            Value::Error(ExcelError::Div0),
            Value::Number(0.)
        ]
    );
}
