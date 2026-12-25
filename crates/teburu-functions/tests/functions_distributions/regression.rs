use super::*;

#[test]
fn slope_intercept_rsq_and_steyx() {
    let fixture = Fixture::new(&["Sheet1"]);
    let y = "{2,4,5,9}";
    let x = "{1,2,3,4}";
    assert_close(
        fixture.eval_number("Sheet1", &format!("=SLOPE({y},{x})")),
        2.2,
    );
    assert_close(
        fixture.eval_number("Sheet1", &format!("=INTERCEPT({y},{x})")),
        -0.5,
    );
    assert_close(
        fixture.eval_number("Sheet1", &format!("=RSQ({y},{x})")),
        24.2 / 26.0,
    );
    assert_close(
        fixture.eval_number("Sheet1", &format!("=STEYX({y},{x})")),
        0.9_f64.sqrt(),
    );
}

#[test]
fn rsq_requires_variation_in_both_series() {
    let fixture = Fixture::new(&["Sheet1"]);
    for formula in [
        "=RSQ({1,1,1},{1,2,3})",
        "=RSQ({1,2,3},{1,1,1})",
        "=RSQ({0,0},{0,0})",
        "=RSQ({0.1,0.1,0.1},{1,2,3})",
        "=RSQ({1,2,3},{0.1,0.1,0.1})",
    ] {
        assert_eq!(
            fixture.eval_error("Sheet1", formula),
            ExcelError::Div0,
            "{formula}"
        );
    }
    assert_close(fixture.eval_number("Sheet1", "=RSQ({3,2,1},{1,2,3})"), 1.0);
    assert_close(
        fixture.eval_number("Sheet1", "=SLOPE({1,1,1},{1,2,3})"),
        0.0,
    );
}

#[test]
fn rsq_checks_only_numeric_pairs_and_propagates_errors() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    for (addr, value) in [
        ("A1", 2.0),
        ("A2", 9.0),
        ("A3", 2.0),
        ("B1", 1.0),
        ("B3", 3.0),
    ] {
        fixture.set_number("Sheet1", addr, value);
    }
    // A2 is excluded because its partner B2 is blank.
    assert_eq!(
        fixture.eval_error("Sheet1", "=RSQ(A1:A3,B1:B3)"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=RSQ({1,1,1},{1,#N/A,3})"),
        ExcelError::Na
    );
}

#[test]
fn forecast_linear_modern_and_legacy() {
    let fixture = Fixture::new(&["Sheet1"]);
    let y = "{2,4,5,9}";
    let x = "{1,2,3,4}";
    assert_close(
        fixture.eval_number("Sheet1", &format!("=FORECAST.LINEAR(5,{y},{x})")),
        10.5,
    );
    assert_close(
        fixture.eval_number("Sheet1", &format!("=FORECAST(5,{y},{x})")),
        10.5,
    );
    let values = array_numbers(
        &fixture
            .eval("Sheet1", &format!("=FORECAST.LINEAR({{5,6}},{y},{x})"))
            .value,
    );
    assert_eq!(values.len(), 2);
    assert_close(values[0], 10.5);
    assert_close(values[1], 12.7);
}

#[test]
fn trend_linear_and_new_x() {
    let fixture = Fixture::new(&["Sheet1"]);
    let values = array_numbers(
        &fixture
            .eval("Sheet1", "=TREND({2,4,5,9},{1,2,3,4},{5,6})")
            .value,
    );
    assert_eq!(values.len(), 2);
    assert_close(values[0], 10.5);
    assert_close(values[1], 12.7);
    let (rows, cols, _) = array_parts(&fixture.eval("Sheet1", "=TREND({5;7;9;11})").value);
    assert_eq!((rows, cols), (4, 1));
    let fitted = array_numbers(&fixture.eval("Sheet1", "=TREND({5;7;9;11})").value);
    for (index, expected) in [5.0, 7.0, 9.0, 11.0].into_iter().enumerate() {
        assert_close(fitted[index], expected);
    }
}

#[test]
fn growth_and_logest_exponential_fits() {
    let fixture = Fixture::new(&["Sheet1"]);
    let values = array_numbers(
        &fixture
            .eval("Sheet1", "=GROWTH({3,6,12,24},{0,1,2,3},{4})")
            .value,
    );
    assert_eq!(values.len(), 1);
    assert_close_tol(values[0], 48.0, 1e-8);
    let coeffs = array_numbers(
        &fixture
            .eval("Sheet1", "=LOGEST({3,6,12,24},{0,1,2,3})")
            .value,
    );
    assert_eq!(coeffs.len(), 2);
    assert_close_tol(coeffs[0], 2.0, 1e-8);
    assert_close_tol(coeffs[1], 3.0, 1e-8);
    assert_eq!(
        fixture.eval_error("Sheet1", "=GROWTH({1,0,2},{1,2,3})"),
        ExcelError::Num
    );
}

#[test]
fn linest_coefficients_and_statistics_layout() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array_parts(
        &fixture
            .eval("Sheet1", "=LINEST({2,4,5,9},{1,2,3,4},TRUE,TRUE)")
            .value,
    );
    assert_eq!((rows, cols), (5, 2));
    let numbers: Vec<f64> = values
        .iter()
        .map(|value| match value {
            Value::Number(number) => *number,
            other => panic!("expected number, got {other:?}"),
        })
        .collect();
    assert_close(numbers[0], 2.2);
    assert_close(numbers[1], -0.5);
    assert_close(numbers[2], (0.9_f64 / 5.0).sqrt());
    assert_close(numbers[3], 1.35_f64.sqrt());
    assert_close(numbers[4], 24.2 / 26.0);
    assert_close(numbers[5], 0.9_f64.sqrt());
    assert_close(numbers[6], 24.2 / 0.9);
    assert_close(numbers[7], 2.0);
    assert_close(numbers[8], 24.2);
    assert_close(numbers[9], 1.8);
    let coeffs = array_numbers(&fixture.eval("Sheet1", "=LINEST({2,4,5,9},{1,2,3,4})").value);
    assert_eq!(coeffs.len(), 2);
    assert_close(coeffs[0], 2.2);
    assert_close(coeffs[1], -0.5);
}

#[test]
fn linest_multiple_regression_and_trend_prediction() {
    let fixture = Fixture::new(&["Sheet1"]);
    let coeffs = array_numbers(
        &fixture
            .eval("Sheet1", "=LINEST({3;8;7;12},{1,0;2,1;3,0;4,1})")
            .value,
    );
    assert_eq!(coeffs.len(), 3);
    assert_close_tol(coeffs[0], 3.0, 1e-8);
    assert_close_tol(coeffs[1], 2.0, 1e-8);
    assert_close_tol(coeffs[2], 1.0, 1e-8);
    let predictions = array_numbers(
        &fixture
            .eval("Sheet1", "=TREND({3;8;7;12},{1,0;2,1;3,0;4,1},{5,1;6,0})")
            .value,
    );
    assert_eq!(predictions.len(), 2);
    assert_close_tol(predictions[0], 14.0, 1e-8);
    assert_close_tol(predictions[1], 13.0, 1e-8);
}

#[test]
fn linest_and_logest_with_const_false() {
    let fixture = Fixture::new(&["Sheet1"]);
    let coeffs = array_numbers(
        &fixture
            .eval("Sheet1", "=LINEST({2,4,6},{1,2,3},FALSE)")
            .value,
    );
    assert_eq!(coeffs.len(), 2);
    assert_close(coeffs[0], 2.0);
    assert_close(coeffs[1], 0.0);
    assert_close(
        fixture.eval_number("Sheet1", "=FORECAST.LINEAR(4,{2,4,6},{1,2,3})"),
        8.0,
    );
    let trend = array_numbers(
        &fixture
            .eval("Sheet1", "=TREND({2,4,6},{1,2,3},4,FALSE)")
            .value,
    );
    assert_eq!(trend.len(), 1);
    assert_close(trend[0], 8.0);
}

#[test]
fn regression_errors_and_degenerate_inputs() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=SLOPE({1,2},{1,2,3})"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SLOPE({1,2,3},{5,5,5})"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=INTERCEPT({1,2,3},{5,5,5})"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=STEYX({1,2},{1,2})"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=FORECAST.LINEAR(2,{1,2},{1,2,3})"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=LINEST({1,2},{1;2;3})"),
        ExcelError::Na
    );
}

#[test]
fn regression_metadata_and_prefixed_forms() {
    let registry = teburu_functions::builtin_registry();
    for name in [
        "NORM.DIST",
        "NORM.INV",
        "NORM.S.DIST",
        "NORM.S.INV",
        "LOGNORM.DIST",
        "LOGNORM.INV",
        "PHI",
        "GAUSS",
        "GAMMA",
        "GAMMALN",
        "GAMMALN.PRECISE",
        "GAMMA.DIST",
        "GAMMA.INV",
        "BETA.DIST",
        "BETA.INV",
        "CHISQ.DIST",
        "CHISQ.DIST.RT",
        "CHISQ.INV",
        "CHISQ.INV.RT",
        "CHISQ.TEST",
        "T.DIST",
        "T.DIST.RT",
        "T.DIST.2T",
        "T.INV",
        "T.INV.2T",
        "T.TEST",
        "F.DIST",
        "F.DIST.RT",
        "F.INV",
        "F.INV.RT",
        "F.TEST",
        "BINOM.DIST",
        "BINOM.INV",
        "NEGBINOM.DIST",
        "HYPGEOM.DIST",
        "POISSON.DIST",
        "EXPON.DIST",
        "WEIBULL.DIST",
        "LOGISTIC.DIST",
        "LAPLACE.DIST",
        "UNIFORM.DIST",
        "CONFIDENCE.NORM",
        "CONFIDENCE.T",
        "Z.TEST",
        "FORECAST.LINEAR",
        "FORECAST",
        "TREND",
        "GROWTH",
        "LINEST",
        "LOGEST",
        "SLOPE",
        "INTERCEPT",
        "RSQ",
        "STEYX",
    ] {
        assert!(registry.contains(name), "missing {name}");
    }
    assert_eq!(
        registry
            .metadata("NORM.DIST")
            .expect("meta")
            .prefix
            .as_deref(),
        Some("_xlfn.")
    );
    assert_eq!(registry.metadata("NORMDIST").expect("meta").prefix, None);
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=_xlfn.NORM.DIST(42,40,1.5,TRUE)"),
        0.908_788_780_274_132_1,
    );
}

#[test]
fn linest_caps_predictors_charges_fuel_and_blocks_nonfinite_stats() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    for row in 1..=140u32 {
        fixture.set_number("Sheet1", &format!("A{row}"), f64::from(row));
        for col in 2..=131u32 {
            let addr = teburu_core::address::CellAddr::new(row, col)
                .unwrap()
                .to_a1();
            fixture.set_number("Sheet1", &addr, f64::from((row * col) % 17));
        }
    }
    let last_col = teburu_core::address::CellAddr::new(140, 131)
        .unwrap()
        .to_a1();
    let registry = teburu_functions::builtin_registry();
    let mut env = teburu_calc::MockEnvironment::default();
    let capped = fixture.eval_with(
        "Sheet1",
        &format!("=LINEST(A1:A140,B1:{last_col})"),
        &mut env,
        &teburu_calc::Limits::default(),
        &registry,
    );
    assert!(
        matches!(
            capped,
            Err(teburu_calc::EvalError::ResourceLimitExceeded {
                resource: "matrix_dimension",
                limit: 128,
            })
        ),
        "{capped:?}"
    );

    let low_fuel = fixture.eval_with(
        "Sheet1",
        "=LINEST({2,4,5,9,11,14,17,20},{1,2,3,4,5,6,7,8},TRUE,TRUE)",
        &mut env,
        &teburu_calc::Limits::default().with_max_eval_steps(30),
        &registry,
    );
    assert!(
        matches!(low_fuel, Err(teburu_calc::EvalError::FuelExhausted { .. })),
        "{low_fuel:?}"
    );

    let overflow_stats = fixture
        .eval(
            "Sheet1",
            "=LINEST({0,1E200,2E200,3E200},{0,1,2,3},TRUE,TRUE)",
        )
        .value;
    match overflow_stats {
        Value::Array(array) => {
            for cell in array.values() {
                if let Value::Number(number) = cell {
                    assert!(number.is_finite(), "non-finite LINEST stat: {number}");
                }
            }
        }
        Value::Error(ExcelError::Num) => {}
        other => panic!("unexpected LINEST overflow output: {other:?}"),
    }
}
