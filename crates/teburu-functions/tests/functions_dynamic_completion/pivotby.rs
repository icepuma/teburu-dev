use super::*;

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
    let registry = teburu_functions::builtin_registry();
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
    let registry = teburu_functions::builtin_registry();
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
