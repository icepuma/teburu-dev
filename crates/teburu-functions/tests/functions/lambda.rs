use super::*;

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
    let registry = teburu_functions::builtin_registry();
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
    let registry = teburu_functions::builtin_registry();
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
