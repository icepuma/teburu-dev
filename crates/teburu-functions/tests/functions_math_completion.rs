#![cfg(feature = "family-all")]

//! Completion-wave math tests: reciprocal/hyperbolic trig, matrix functions,
//! `SUMSQ`/`PERCENTOF`, hidden/filtered-row `SUBTOTAL`/`AGGREGATE` semantics,
//! and resource budgets.

mod common;

use common::Fixture;
use teburu_calc::value::Value;
use teburu_calc::{EvalError, Limits, Locale, MockEnvironment, formula_mentions_function};
use teburu_core::value::ExcelError;

fn assert_close(actual: f64, expected: f64) {
    let tolerance = 1e-9 * expected.abs().max(1.0);
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected}, got {actual}"
    );
}

fn number_array(fixture: &Fixture, formula: &str) -> Vec<f64> {
    match fixture.eval("Sheet1", formula).value {
        Value::Array(array) => array
            .values()
            .iter()
            .map(|value| match value {
                Value::Number(number) => *number,
                other => panic!("expected numeric array element, got {other:?}"),
            })
            .collect(),
        other => panic!("expected array for {formula}, got {other:?}"),
    }
}

#[test]
fn acot_principal_range_and_identity() {
    let fixture = Fixture::new(&["Sheet1"]);
    let pi = std::f64::consts::PI;
    for (formula, expected) in [
        ("=ACOT(0)", pi / 2.0),
        ("=ACOT(1)", pi / 4.0),
        ("=ACOT(-1)", 3.0 * pi / 4.0),
        ("=ACOT(SQRT(3))", pi / 6.0),
        ("=ACOT(-SQRT(3))", 5.0 * pi / 6.0),
        ("=ACOT(\"1\")", pi / 4.0),
    ] {
        assert_close(fixture.eval_number("Sheet1", formula), expected);
    }
}

#[test]
fn acot_lifts_arrays_and_propagates_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    let values = number_array(&fixture, "=ACOT({1,-1,0})");
    let pi = std::f64::consts::PI;
    assert_close(values[0], pi / 4.0);
    assert_close(values[1], 3.0 * pi / 4.0);
    assert_close(values[2], pi / 2.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=ACOT(\"x\")"),
        ExcelError::Value
    );
    assert_eq!(fixture.eval_error("Sheet1", "=ACOT(1/0)"), ExcelError::Div0);
}

#[test]
fn acoth_domain_and_values() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=ACOTH(2)"),
        0.5 * 3.0_f64.ln(),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=ACOTH(-2)"),
        -0.5 * 3.0_f64.ln(),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=ACOTH(10)"),
        0.5 * (11.0_f64 / 9.0).ln(),
    );
    assert_eq!(fixture.eval_error("Sheet1", "=ACOTH(1)"), ExcelError::Num);
    assert_eq!(fixture.eval_error("Sheet1", "=ACOTH(-1)"), ExcelError::Num);
    assert_eq!(fixture.eval_error("Sheet1", "=ACOTH(0)"), ExcelError::Num);
}

#[test]
fn acoth_lifts_arrays_and_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    let values = number_array(&fixture, "=ACOTH({2,-2})");
    assert_close(values[0], 0.5 * 3.0_f64.ln());
    assert_close(values[1], -0.5 * 3.0_f64.ln());
    assert_eq!(
        fixture.eval_error("Sheet1", "=ACOTH(\"x\")"),
        ExcelError::Value
    );
}

#[test]
fn cot_sec_csc_reciprocal_identities_and_zero_poles() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=COT(PI()/4)"), 1.0);
    assert_close(
        fixture.eval_number("Sheet1", "=COT(1)"),
        1.0 / 1.0_f64.tan(),
    );
    assert_close(fixture.eval_number("Sheet1", "=SEC(0)"), 1.0);
    assert_close(fixture.eval_number("Sheet1", "=SEC(PI()/3)"), 2.0);
    assert_close(fixture.eval_number("Sheet1", "=CSC(PI()/2)"), 1.0);
    assert_close(fixture.eval_number("Sheet1", "=CSC(PI()/6)"), 2.0);
    assert_eq!(fixture.eval_error("Sheet1", "=COT(0)"), ExcelError::Div0);
    assert_eq!(fixture.eval_error("Sheet1", "=CSC(0)"), ExcelError::Div0);
    assert!(fixture.eval_number("Sheet1", "=SEC(PI())").is_finite());
}

#[test]
fn cot_sec_csc_arrays_and_coercion() {
    let fixture = Fixture::new(&["Sheet1"]);
    let values = number_array(&fixture, "=COT({0.7853981633974483,-0.7853981633974483})");
    assert_close(values[0], 1.0);
    assert_close(values[1], -1.0);
    let sec = number_array(&fixture, "=SEC({0,1.0471975511965976})");
    assert_close(sec[0], 1.0);
    assert_close(sec[1], 2.0);
    let csc = number_array(&fixture, "=CSC({1.5707963267948966,0.5235987755982988})");
    assert_close(csc[0], 1.0);
    assert_close(csc[1], 2.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=SEC(\"x\")"),
        ExcelError::Value
    );
}

#[test]
fn coth_csch_sech_hyperbolic_values_and_poles() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=COTH(1)"),
        1.0 / 1.0_f64.tanh(),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=COTH(-1)"),
        -1.0 / 1.0_f64.tanh(),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=CSCH(1)"),
        1.0 / 1.0_f64.sinh(),
    );
    assert_close(
        fixture.eval_number("Sheet1", "=CSCH(-1)"),
        -1.0 / 1.0_f64.sinh(),
    );
    assert_close(fixture.eval_number("Sheet1", "=SECH(0)"), 1.0);
    assert_close(
        fixture.eval_number("Sheet1", "=SECH(1)"),
        1.0 / 1.0_f64.cosh(),
    );
    assert_eq!(fixture.eval_error("Sheet1", "=COTH(0)"), ExcelError::Div0);
    assert_eq!(fixture.eval_error("Sheet1", "=CSCH(0)"), ExcelError::Div0);
}

#[test]
fn hyperbolic_reciprocals_remain_finite_at_extremes() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=COTH(1000)"), 1.0);
    assert_close(fixture.eval_number("Sheet1", "=COTH(-1000)"), -1.0);
    assert_eq!(fixture.eval_number("Sheet1", "=CSCH(1000)"), 0.0);
    assert_eq!(fixture.eval_number("Sheet1", "=CSCH(-1000)"), 0.0);
    assert_eq!(fixture.eval_number("Sheet1", "=SECH(1000)"), 0.0);
    assert_eq!(fixture.eval_number("Sheet1", "=SECH(-1000)"), 0.0);
    for formula in [
        "=COT(1E100)",
        "=COTH(1E100)",
        "=CSC(1E100)",
        "=CSCH(1E100)",
        "=SEC(1E100)",
        "=SECH(1E100)",
        "=ACOT(1E100)",
        "=ACOTH(1E100)",
    ] {
        let value = fixture.eval("Sheet1", formula).value;
        match value {
            Value::Number(number) => assert!(number.is_finite(), "{formula}: {number}"),
            Value::Error(error) => assert_eq!(error, ExcelError::Num, "{formula}"),
            other => panic!("{formula} -> {other:?}"),
        }
    }
}

#[test]
fn unary_reciprocal_trig_lifts_arrays() {
    let fixture = Fixture::new(&["Sheet1"]);
    let values = number_array(&fixture, "=COTH({1,-1})");
    assert_close(values[0], 1.0 / 1.0_f64.tanh());
    assert_close(values[1], -1.0 / 1.0_f64.tanh());
    let values = number_array(&fixture, "=CSCH({1,-1})");
    assert_close(values[0], 1.0 / 1.0_f64.sinh());
    assert_close(values[1], -1.0 / 1.0_f64.sinh());
    let values = number_array(&fixture, "=SECH({0,1})");
    assert_close(values[0], 1.0);
    assert_close(values[1], 1.0 / 1.0_f64.cosh());
}

#[test]
fn sumsq_handles_direct_arrays_and_references() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 2.0);
    fixture.set_number("Sheet1", "A2", 3.0);
    fixture.set_text("Sheet1", "A3", "4");
    fixture.set_bool("Sheet1", "A4", true);
    assert_close(fixture.eval_number("Sheet1", "=SUMSQ(3,4)"), 25.0);
    assert_close(fixture.eval_number("Sheet1", "=SUMSQ({1,2,3})"), 14.0);
    assert_close(fixture.eval_number("Sheet1", "=SUMSQ(A1:A4)"), 13.0);
    assert_close(fixture.eval_number("Sheet1", "=SUMSQ(TRUE,\"2\")"), 5.0);
    assert_close(fixture.eval_number("Sheet1", "=SUMSQ(A1:A2,4)"), 29.0);
}

#[test]
fn sumsq_errors_and_overflow() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=SUMSQ(\"x\")"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SUMSQ(1/0)"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SUMSQ(1E200,1E200)"),
        ExcelError::Num
    );
}

#[test]
fn percentof_documented_sum_ratio_semantics() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_number("Sheet1", "A2", 2.0);
    fixture.set_text("Sheet1", "A3", "ignored");
    fixture.set_number("Sheet1", "B1", 1.0);
    fixture.set_number("Sheet1", "B2", 2.0);
    fixture.set_number("Sheet1", "B3", 7.0);
    assert_close(
        fixture.eval_number("Sheet1", "=PERCENTOF({1,2},{10,20})"),
        0.1,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=PERCENTOF(A1:A3,B1:B3)"),
        0.3,
    );
    assert_close(fixture.eval_number("Sheet1", "=PERCENTOF(3,10)"), 0.3);
    assert_eq!(
        fixture.eval_error("Sheet1", "=PERCENTOF({1},{0})"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=PERCENTOF(1/0,10)"),
        ExcelError::Div0
    );
}

#[test]
fn percentof_uses_locale_coerced_direct_text() {
    let fixture = Fixture::new(&["Sheet1"]);
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default().with_locale(Locale::de_de());
    let evaluation = fixture
        .eval_with(
            "Sheet1",
            "=PERCENTOF(\"1,5\",\"3,0\")",
            &mut env,
            &limits,
            &registry,
        )
        .expect("evaluation");
    match evaluation.value {
        Value::Number(number) => assert_close(number, 0.5),
        other => panic!("expected number, got {other:?}"),
    }
    let mut env = MockEnvironment::default().with_locale(Locale::en_us());
    let evaluation = fixture
        .eval_with(
            "Sheet1",
            "=PERCENTOF(\"1,5\",\"3,0\")",
            &mut env,
            &limits,
            &registry,
        )
        .expect("evaluation");
    assert_eq!(evaluation.value, Value::Error(ExcelError::Value));
}

#[test]
fn mdeterm_known_determinants_and_shapes() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(fixture.eval_number("Sheet1", "=MDETERM({5})"), 5.0);
    assert_close(fixture.eval_number("Sheet1", "=MDETERM({1,2;3,4})"), -2.0);
    assert_close(
        fixture.eval_number("Sheet1", "=MDETERM({1,2,3;0,1,4;5,6,0})"),
        1.0,
    );
    assert_eq!(fixture.eval_number("Sheet1", "=MDETERM({1,2;2,4})"), 0.0);
    assert_close(
        fixture.eval_number("Sheet1", "=MDETERM({1,0,0;0,2,0;0,0,3})"),
        6.0,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=MDETERM({1,2,3;4,5,6})"),
        ExcelError::Value
    );
}

#[test]
fn mdeterm_rejects_non_numeric_and_propagates_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=MDETERM({1,\"x\";3,4})"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=MDETERM({1,#DIV/0!;0,1})"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=MDETERM({1,TRUE;0,1})"),
        ExcelError::Value
    );
}

#[test]
fn mdeterm_reads_worksheet_references() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 4.0);
    fixture.set_number("Sheet1", "B1", -2.0);
    fixture.set_number("Sheet1", "A2", -2.0);
    fixture.set_number("Sheet1", "B2", 3.0);
    assert_close(fixture.eval_number("Sheet1", "=MDETERM(A1:B2)"), 8.0);
}

#[test]
fn minverse_known_inverses_and_singular_error() {
    let fixture = Fixture::new(&["Sheet1"]);
    let values = number_array(&fixture, "=MINVERSE({4,-2;-2,3})");
    assert_eq!(values.len(), 4);
    assert_close(values[0], 0.375);
    assert_close(values[1], 0.25);
    assert_close(values[2], 0.25);
    assert_close(values[3], 0.5);
    let values = number_array(&fixture, "=MINVERSE({1,2;3,4})");
    assert_close(values[0], -2.0);
    assert_close(values[1], 1.0);
    assert_close(values[2], 1.5);
    assert_close(values[3], -0.5);
    assert_eq!(
        fixture.eval_error("Sheet1", "=MINVERSE({1,2;2,4})"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=MINVERSE({1,2,3;4,5,6})"),
        ExcelError::Value
    );
}

#[test]
fn minverse_three_by_three_and_identity_check() {
    let fixture = Fixture::new(&["Sheet1"]);
    let values = number_array(&fixture, "=MINVERSE({1,0,0;0,2,0;0,0,4})");
    assert_close(values[0], 1.0);
    assert_close(values[4], 0.5);
    assert_close(values[8], 0.25);
    assert_eq!(
        fixture.eval_error("Sheet1", "=MINVERSE({1,\"x\";0,1})"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=MINVERSE({1,#N/A;0,1})"),
        ExcelError::Na
    );
}

#[test]
fn mmult_known_products_and_identity() {
    let fixture = Fixture::new(&["Sheet1"]);
    let values = number_array(&fixture, "=MMULT({1,2;3,4},{5,6;7,8})");
    assert_eq!(values.len(), 4);
    assert_close(values[0], 19.0);
    assert_close(values[1], 22.0);
    assert_close(values[2], 43.0);
    assert_close(values[3], 50.0);
    let values = number_array(&fixture, "=MMULT({1,2,3},{4;5;6})");
    assert_eq!(values.len(), 1);
    assert_close(values[0], 32.0);
    let values = number_array(&fixture, "=MMULT(MUNIT(2),{1,2;3,4})");
    assert_close(values[0], 1.0);
    assert_close(values[1], 2.0);
    assert_close(values[2], 3.0);
    assert_close(values[3], 4.0);
}

#[test]
fn mmult_shape_mismatch_and_type_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=MMULT({1,2},{1,2})"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=MMULT({1,2;3,4},{1,2,3})"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=MMULT({1,\"x\"},{1;2})"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=MMULT({1E308},{1E308})"),
        ExcelError::Num
    );
}

#[test]
fn munit_identity_and_dimension_validation() {
    let fixture = Fixture::new(&["Sheet1"]);
    let values = number_array(&fixture, "=MUNIT(3)");
    assert_eq!(values, vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    let values = number_array(&fixture, "=MUNIT(2.9)");
    assert_eq!(values.len(), 4);
    assert_eq!(fixture.eval_error("Sheet1", "=MUNIT(0)"), ExcelError::Value);
    assert_eq!(
        fixture.eval_error("Sheet1", "=MUNIT(-2)"),
        ExcelError::Value
    );
}

#[test]
fn matrix_dimension_budget_is_typed_resource_limit() {
    let fixture = Fixture::new(&["Sheet1"]);
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let result = fixture.eval_with("Sheet1", "=MUNIT(129)", &mut env, &limits, &registry);
    assert!(matches!(
        result,
        Err(EvalError::ResourceLimitExceeded {
            resource: "matrix_dimension",
            limit: 128
        })
    ));
}

#[test]
fn matrix_array_budget_is_typed_array_limit() {
    let fixture = Fixture::new(&["Sheet1"]);
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default().with_max_array_cells(4);
    let mut env = MockEnvironment::default();
    let result = fixture.eval_with("Sheet1", "=MUNIT(3)", &mut env, &limits, &registry);
    assert!(matches!(
        result,
        Err(EvalError::ArrayLimitExceeded { cells: 9, limit: 4 })
    ));
}

#[test]
fn matrix_fuel_budget_is_typed_fuel_exhaustion() {
    let fixture = Fixture::new(&["Sheet1"]);
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default().with_max_eval_steps(5);
    let mut env = MockEnvironment::default();
    let result = fixture.eval_with(
        "Sheet1",
        "=MINVERSE({1,2;3,4})",
        &mut env,
        &limits,
        &registry,
    );
    assert!(matches!(result, Err(EvalError::FuelExhausted { .. })));
}

#[test]
fn subtotal_hidden_and_filtered_row_semantics() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_number("Sheet1", "A2", 2.0);
    fixture.set_number("Sheet1", "A3", 3.0);
    fixture.set_number("Sheet1", "A4", 4.0);
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default()
        .with_hidden_row("Sheet1", 2)
        .with_filtered_row("Sheet1", 3);
    let eval = |formula: &str, env: &mut MockEnvironment| -> Value {
        fixture
            .eval_with("Sheet1", formula, env, &limits, &registry)
            .expect("evaluation")
            .value
    };
    // 9 includes manually hidden rows but always ignores filtered rows.
    match eval("=SUBTOTAL(9,A1:A4)", &mut env) {
        Value::Number(number) => assert_close(number, 7.0),
        other => panic!("got {other:?}"),
    }
    // 109 ignores both manually hidden and filtered rows.
    match eval("=SUBTOTAL(109,A1:A4)", &mut env) {
        Value::Number(number) => assert_close(number, 5.0),
        other => panic!("got {other:?}"),
    }
    match eval("=SUBTOTAL(1,A1:A4)", &mut env) {
        Value::Number(number) => assert_close(number, 7.0 / 3.0),
        other => panic!("got {other:?}"),
    }
    match eval("=SUBTOTAL(101,A1:A4)", &mut env) {
        Value::Number(number) => assert_close(number, 2.5),
        other => panic!("got {other:?}"),
    }
    match eval("=SUBTOTAL(3,A1:A4)", &mut env) {
        Value::Number(number) => assert_close(number, 3.0),
        other => panic!("got {other:?}"),
    }
    match eval("=SUBTOTAL(103,A1:A4)", &mut env) {
        Value::Number(number) => assert_close(number, 2.0),
        other => panic!("got {other:?}"),
    }
}

#[test]
fn aggregate_hidden_row_options_semantics() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_number("Sheet1", "A2", 2.0);
    fixture.set_number("Sheet1", "A3", 3.0);
    fixture.set_number("Sheet1", "A4", 4.0);
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default()
        .with_hidden_row("Sheet1", 2)
        .with_filtered_row("Sheet1", 3);
    let eval = |formula: &str, env: &mut MockEnvironment| -> Value {
        fixture
            .eval_with("Sheet1", formula, env, &limits, &registry)
            .expect("evaluation")
            .value
    };
    // option 4 ignores nothing: all four rows included.
    match eval("=AGGREGATE(9,4,A1:A4)", &mut env) {
        Value::Number(number) => assert_close(number, 10.0),
        other => panic!("got {other:?}"),
    }
    // options 1/3/5/7 ignore hidden rows (including filtered rows).
    for formula in [
        "=AGGREGATE(9,1,A1:A4)",
        "=AGGREGATE(9,5,A1:A4)",
        "=AGGREGATE(9,3,A1:A4)",
        "=AGGREGATE(9,7,A1:A4)",
    ] {
        match eval(formula, &mut env) {
            Value::Number(number) => assert_close(number, 5.0),
            other => panic!("{formula} got {other:?}"),
        }
    }
}

#[test]
fn subtotal_and_aggregate_suppress_nested_aggregates() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_number("Sheet1", "A2", 2.0);
    fixture.set_formula("Sheet1", "A3", "=SUBTOTAL(9,A1:A2)");
    fixture.set_formula("Sheet1", "A4", "=AGGREGATE(9,0,A1:A2)");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let eval = |formula: &str, env: &mut MockEnvironment| -> Value {
        fixture
            .eval_with("Sheet1", formula, env, &limits, &registry)
            .expect("evaluation")
            .value
    };
    // SUBTOTAL ignores nested SUBTOTAL cells but not the AGGREGATE cell.
    match eval("=SUBTOTAL(9,A1:A4)", &mut env) {
        Value::Number(number) => assert_close(number, 6.0),
        other => panic!("got {other:?}"),
    }
    // AGGREGATE options 0-3 suppress both nested SUBTOTAL and AGGREGATE cells.
    match eval("=AGGREGATE(9,0,A1:A4)", &mut env) {
        Value::Number(number) => assert_close(number, 3.0),
        other => panic!("got {other:?}"),
    }
    match eval("=AGGREGATE(9,2,A1:A4)", &mut env) {
        Value::Number(number) => assert_close(number, 3.0),
        other => panic!("got {other:?}"),
    }
    // Options 4-7 do not suppress nested aggregates.
    match eval("=AGGREGATE(9,4,A1:A4)", &mut env) {
        Value::Number(number) => assert_close(number, 9.0),
        other => panic!("got {other:?}"),
    }
}

#[test]
fn formula_function_scanner_skips_literals_and_prefixes() {
    for source in [
        "=Sales[[#Data],[A']SUBTOTAL(9)]]",
        "=ΔSUBTOTAL(9)",
        "=_xlpm.SUBTOTAL(9)",
        "='A''SUBTOTAL(9)'!A1",
        "=Sales[SUBTOTAL(",
    ] {
        assert!(
            !formula_mentions_function(source, &["SUBTOTAL"]),
            "{source}"
        );
    }
    assert!(formula_mentions_function(
        "=Sales[Qty]+_xlfn._XLWS.SubTotal (9,A1)",
        &["SUBTOTAL"]
    ));
    assert!(formula_mentions_function(
        "=SUBTOTAL(9,A1:A2)+1",
        &["SUBTOTAL"]
    ));
    assert!(formula_mentions_function(
        "=_xlfn.AGGREGATE(9,0,A1:A2)",
        &["AGGREGATE"]
    ));
    assert!(!formula_mentions_function(
        "=\"SUBTOTAL(9,A1)\"",
        &["SUBTOTAL"]
    ));
    assert!(!formula_mentions_function(
        "='SUBTOTAL(9)'!A1",
        &["SUBTOTAL"]
    ));
    assert!(!formula_mentions_function("=SUM(A1:A2)", &["SUBTOTAL"]));
}

#[test]
fn subtotal_nested_suppression_respects_string_literal_formulas() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_text("Sheet1", "A2", "SUBTOTAL");
    fixture.set_formula("Sheet1", "A3", "=\"SUBTOTAL(9,A1)\"&A2");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    // Text result in A3 is ignored by SUM numeric aggregation; nested scanner
    // must not treat the string literal as a nested SUBTOTAL call.
    let evaluation = fixture
        .eval_with("Sheet1", "=SUBTOTAL(9,A1:A3)", &mut env, &limits, &registry)
        .expect("evaluation");
    assert_eq!(evaluation.value, Value::Number(1.0));
}

#[test]
fn aggregate_and_subtotal_respect_stored_row_visibility() {
    let mut f = Fixture::new(&["Sheet1", "Data"]);
    f.set_number("Data", "A1", 10.0);
    f.set_number("Data", "A2", 20.0);
    let id = f.sheet_id("Data");
    f.workbook
        .sheet_mut(&id)
        .unwrap()
        .data_mut()
        .set_row_hidden(teburu_core::RowRef::new(1).unwrap(), true);
    for (formula, total) in [
        ("=SUBTOTAL(9,Data!A1:A2)", 30.0),
        ("=SUBTOTAL(109,Data!A1:A2)", 20.0),
        ("=AGGREGATE(9,1,Data!A1:A2)", 20.0),
        ("=AGGREGATE(9,4,Data!A1:A2)", 30.0),
    ] {
        assert_eq!(f.eval_number("Sheet1", formula), total, "{formula}");
    }
}

#[test]
fn nested_totals_distinguish_column_names_from_calls() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_table(
        1,
        "Sales",
        "Sheet1",
        "D1:E2",
        &["SUBTOTAL(9)", "AGGREGATE(9)"],
        true,
        false,
    );
    fixture.set_number("Sheet1", "D2", 3.0);
    fixture.set_number("Sheet1", "E2", 5.0);
    fixture.set_formula("Sheet1", "A1", "=SUM(Sales[SUBTOTAL(9)])");
    fixture.set_formula("Sheet1", "A2", "=SUM(Sales[AGGREGATE(9)])");
    fixture.set_formula("Sheet1", "A3", "=SUBTOTAL(9,A1:A2)");
    let registry = teburu_functions::builtin_registry();
    for (formula, expected) in [
        ("=SUBTOTAL(9,A1:A3)", 8.0),
        ("=AGGREGATE(9,0,A1:A3)", 8.0),
        ("=AGGREGATE(9,4,A1:A3)", 16.0),
    ] {
        let eval = fixture
            .eval_with(
                "Sheet1",
                formula,
                &mut MockEnvironment::default(),
                &Limits::default(),
                &registry,
            )
            .unwrap();
        assert_eq!(eval.value, Value::Number(expected), "{formula}");
    }
}

#[test]
fn aggregate_filter_criteria_intersect_and_counta_honors_errors() {
    let mut f = Fixture::new(&["Sheet1"]);
    for row in 1..=4 {
        f.set_number("Sheet1", &format!("A{row}"), f64::from(row));
    }
    f.set_formula("Sheet1", "A5", "=1/0");
    let values = [1., 2., 3., 4.].map(Value::Number);
    let regions = ["East", "West", "East", "East"].map(|s| Value::Text(s.into()));
    let mut env = MockEnvironment::default()
        .with_filter_criterion("Sheet1", 1, &values, &Value::Text(">1".into()))
        .unwrap()
        .with_filter_criterion("Sheet1", 1, &regions, &Value::Text("E*".into()))
        .unwrap()
        .with_hidden_row("Sheet1", 4);
    let registry = teburu_functions::builtin_registry();
    for (formula, expected) in [
        ("=SUBTOTAL(9,A1:A4)", 7.),
        ("=SUBTOTAL(109,A1:A4)", 3.),
        ("=AGGREGATE(9,3,A1:A5)", 3.),
        ("=AGGREGATE(3,3,A1:A5)", 1.),
        ("=AGGREGATE(3,1,A1:A5)", 2.),
        ("=AGGREGATE(3,6,A1:A5)", 4.),
        ("=AGGREGATE(3,6,{1,#N/A,2})", 2.),
    ] {
        assert_eq!(
            f.eval_with("Sheet1", formula, &mut env, &Limits::default(), &registry)
                .unwrap()
                .value,
            Value::Number(expected),
            "{formula}"
        );
    }
    assert!(!formula_mentions_function(
        "=Sheet1!SUBTOTAL(9,A1)",
        &["SUBTOTAL"]
    ));
    assert!(!formula_mentions_function("=SUBTOTAL(", &["SUBTOTAL"]));
    assert!(formula_mentions_function(
        "=IF(TRUE,SUBTOTAL(9,A2:A5),0)",
        &["SUBTOTAL"]
    ));
}
