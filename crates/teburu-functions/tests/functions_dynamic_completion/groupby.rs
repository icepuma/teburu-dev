use super::*;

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
    let registry = teburu_functions::builtin_registry();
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
fn automatic_headers_depend_on_values_and_the_number_of_fields() {
    let f = Fixture::new(&["Sheet1"]);
    for (fields, values, mode) in [
        (r#"{"Key";"A";"B"}"#, r#"{"Cost";3;7}"#, 1),
        (r#"{"Region","Key";1,"A";2,"B"}"#, r#"{"Cost";3;7}"#, 3),
        (r#"{"Key";"A";"B"}"#, r#"{"Cost","Tax";3,1;7,2}"#, 3),
        (r#"{"Key";"A";"B"}"#, "{2;3;7}", 0),
        (r#"{"Key";"A";"B"}"#, r#"{"Cost";"a";7}"#, 0),
    ] {
        let auto = format!("=GROUPBY({fields},{values},COUNTA,,0)");
        let explicit = format!("=GROUPBY({fields},{values},COUNTA,{mode},0)");
        let actual = array_value(f.eval("Sheet1", &auto).value);
        let expected = array_value(f.eval("Sheet1", &explicit).value);
        assert_eq!(actual, expected, "{auto}");
    }
}
