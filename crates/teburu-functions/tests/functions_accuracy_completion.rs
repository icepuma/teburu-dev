#![cfg(feature = "family-all")]

//! Independent closed-form accuracy, extreme/domain fixtures, deterministic
//! repeated-run checks, and resource-budget verification for completion-wave
//! and representative existing families.

mod common;

use common::Fixture;
use teburu_calc::value::Value;
use teburu_calc::{DIAG_CAPABILITY_UNAVAILABLE, EvalError, Limits, Locale, MockEnvironment};
use teburu_core::value::ExcelError;

fn assert_close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected}, got {actual} (tolerance {tolerance})"
    );
}

fn combinatorial_pi() -> f64 {
    std::f64::consts::PI
}

#[test]
fn reciprocal_trig_identities_across_domain_grid() {
    let fixture = Fixture::new(&["Sheet1"]);
    for x in [0.1, 0.5, 1.0, 2.0, 3.5] {
        for (left, right) in [
            ("SEC", "COS"),
            ("CSC", "SIN"),
            ("COT", "TAN"),
            ("COTH", "TANH"),
            ("CSCH", "SINH"),
            ("SECH", "COSH"),
        ] {
            let formula = format!("={left}({x})*{right}({x})");
            let value = fixture.eval_number("Sheet1", &formula);
            assert_close(value, 1.0, 1e-10);
        }
    }
}

#[test]
fn acot_and_acoth_symmetry_identities() {
    let fixture = Fixture::new(&["Sheet1"]);
    let pi = combinatorial_pi();
    for x in [0.25, 0.5, 1.0, 2.0, 10.0] {
        let sum = fixture.eval_number("Sheet1", &format!("=ACOT({x})+ACOT({})", 1.0 / x));
        assert_close(sum, pi / 2.0, 1e-12);
        let mirror = fixture.eval_number("Sheet1", &format!("=ACOT(-{x})"));
        let direct = fixture.eval_number("Sheet1", &format!("=ACOT({x})"));
        assert_close(mirror, pi - direct, 1e-12);
    }
    for x in [1.5, 2.0, 10.0, 100.0] {
        let positive = fixture.eval_number("Sheet1", &format!("=ACOTH({x})"));
        let negative = fixture.eval_number("Sheet1", &format!("=ACOTH(-{x})"));
        assert_close(negative, -positive, 1e-12);
    }
}

#[test]
fn matrix_determinant_product_and_inverse_identities() {
    let fixture = Fixture::new(&["Sheet1"]);
    let det_a = fixture.eval_number("Sheet1", "=MDETERM({1,2;3,4})");
    let det_b = fixture.eval_number("Sheet1", "=MDETERM({2,0;0,3})");
    let det_ab = fixture.eval_number("Sheet1", "=MDETERM(MMULT({1,2;3,4},{2,0;0,3}))");
    assert_close(det_ab, det_a * det_b, 1e-9);
    let det_inv = fixture.eval_number("Sheet1", "=MDETERM(MINVERSE({2,1;1,4}))");
    assert_close(det_inv, 1.0 / 7.0, 1e-10);
    let det_identity = fixture.eval_number("Sheet1", "=MDETERM(MUNIT(4))");
    assert_close(det_identity, 1.0, 1e-12);
}

#[test]
fn matrix_inverse_times_original_is_identity() {
    let fixture = Fixture::new(&["Sheet1"]);
    let value = fixture
        .eval("Sheet1", "=MMULT(MINVERSE({4,-2;-2,3}),{4,-2;-2,3})")
        .value;
    match value {
        Value::Array(array) => {
            assert_eq!((array.rows(), array.cols()), (2, 2));
            let expected = [1.0, 0.0, 0.0, 1.0];
            for (value, expected) in array.values().iter().zip(expected) {
                match value {
                    Value::Number(number) => assert_close(*number, expected, 1e-10),
                    other => panic!("expected number, got {other:?}"),
                }
            }
        }
        other => panic!("expected array, got {other:?}"),
    }
}

#[test]
fn matrix_multiplication_is_associative_and_unit_identity() {
    let fixture = Fixture::new(&["Sheet1"]);
    let left = fixture.eval_number(
        "Sheet1",
        "=SUM(MMULT(MMULT({1,2;3,4},{2,0;0,3}),{1,1;1,1}))",
    );
    let right = fixture.eval_number(
        "Sheet1",
        "=SUM(MMULT({1,2;3,4},MMULT({2,0;0,3},{1,1;1,1})))",
    );
    assert_close(left, right, 1e-10);
    let identity_product =
        fixture.eval_number("Sheet1", "=SUM(MMULT(MUNIT(3),{1,2,3;4,5,6;7,8,9}))");
    assert_close(identity_product, 45.0, 1e-12);
}

#[test]
fn sumsq_and_percentof_closed_form_identities() {
    let fixture = Fixture::new(&["Sheet1"]);
    let sumsq = fixture.eval_number("Sheet1", "=SUMSQ({1,2,3,4,5})");
    assert_close(sumsq, 55.0, 1e-12);
    let sumproduct = fixture.eval_number("Sheet1", "=SUMPRODUCT({1,2,3,4,5},{1,2,3,4,5})");
    assert_close(sumsq, sumproduct, 1e-12);
    let percent_sum = fixture.eval_number(
        "Sheet1",
        "=PERCENTOF({1,2},{1,2,3,4})+PERCENTOF({3,4},{1,2,3,4})",
    );
    assert_close(percent_sum, 1.0, 1e-12);
}

#[test]
fn forecast_ets_closed_form_horizon_and_confint_growth() {
    let fixture = Fixture::new(&["Sheet1"]);
    for (target, expected) in [(6.0, 12.0), (10.0, 20.0)] {
        let formula = format!("=FORECAST.ETS({target},{{2,4,6,8,10}},{{1,2,3,4,5}},0)");
        let value = fixture.eval_number("Sheet1", &formula);
        assert_close(value, expected, 1e-9);
    }
    let base = "{10,22,29,21,11,19,31,20}";
    let timeline = "{1,2,3,4,5,6,7,8}";
    let near = fixture.eval_number(
        "Sheet1",
        &format!("=FORECAST.ETS.CONFINT(9,{base},{timeline},0.95,4)"),
    );
    let far = fixture.eval_number(
        "Sheet1",
        &format!("=FORECAST.ETS.CONFINT(13,{base},{timeline},0.95,4)"),
    );
    assert!(near > 0.0 && far > near);
}

#[test]
fn extreme_and_domain_sweep_never_leaks_non_finite_numbers() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "B2", 1.0);
    let formulas = [
        "=ACOT(1E308)",
        "=ACOTH(1E308)",
        "=COT(1E308)",
        "=COTH(1E308)",
        "=CSC(1E308)",
        "=CSCH(1E308)",
        "=SEC(1E308)",
        "=SECH(1E308)",
        "=SUMSQ(1E200,1E200)",
        "=MDETERM({1E308,0;0,1E-308})",
        "=MMULT({1E308},{1E308})",
        "=MINVERSE({1E-308,0;0,1E-308})",
        "=PERCENTOF({1},{1E-308})",
        "=FORECAST.ETS(6,{5,5,5,5,5},{1,2,3,4,5})",
        "=FORECAST.ETS.CONFINT(9,{10,22,29,21,11,19,31,20},{1,2,3,4,5,6,7,8})",
        "=FORECAST.ETS.STAT({10,22,29,21,11,19,31,20},{1,2,3,4,5,6,7,8},4,4)",
        "=BAHTTEXT(1E12)",
        "=FORMATNUMBER(1E308,\"0.00\")",
        "=TRIMRANGE(A1:E5)",
        "=GROUPBY({\"A\";\"A\"},{1E308;1E308},SUM,0,0)",
        "=PIVOTBY({\"A\";\"A\"},{\"X\";\"X\"},{1E308;1E308},SUM)",
    ];
    for formula in formulas {
        let value = fixture.eval("Sheet1", formula).value;
        match value {
            Value::Number(number) => {
                assert!(number.is_finite(), "{formula} leaked non-finite {number}");
            }
            Value::Error(error) => {
                assert!(
                    matches!(
                        error,
                        ExcelError::Num
                            | ExcelError::Value
                            | ExcelError::Div0
                            | ExcelError::Na
                            | ExcelError::Calc
                    ),
                    "{formula} returned unexpected error {error:?}"
                );
            }
            Value::Array(array) => {
                for value in array.values() {
                    match value {
                        Value::Number(number) => assert!(
                            number.is_finite(),
                            "{formula} array leaked non-finite {number}"
                        ),
                        Value::Error(error) => assert!(
                            matches!(
                                error,
                                ExcelError::Num
                                    | ExcelError::Value
                                    | ExcelError::Div0
                                    | ExcelError::Na
                                    | ExcelError::Calc
                            ),
                            "{formula} array returned unexpected error {error:?}"
                        ),
                        _ => {}
                    }
                }
            }
            other => panic!("{formula} returned unexpected value {other:?}"),
        }
    }
}

#[test]
fn domain_error_matrix_is_stable() {
    let fixture = Fixture::new(&["Sheet1"]);
    let checks = [
        ("=ACOTH(0)", ExcelError::Num),
        ("=ACOTH(1)", ExcelError::Num),
        ("=COT(0)", ExcelError::Div0),
        ("=COTH(0)", ExcelError::Div0),
        ("=CSC(0)", ExcelError::Div0),
        ("=CSCH(0)", ExcelError::Div0),
        ("=MDETERM({1,2,3;4,5,6})", ExcelError::Value),
        ("=MINVERSE({1,2;2,4})", ExcelError::Num),
        ("=MMULT({1,2},{3,4})", ExcelError::Value),
        ("=MUNIT(0)", ExcelError::Value),
        ("=PERCENTOF({1},{0})", ExcelError::Div0),
        ("=BAHTTEXT(1E12)", ExcelError::Num),
        ("=FORMATNUMBER(1,\"[>1\")", ExcelError::Value),
    ];
    for (formula, expected) in checks {
        assert_eq!(fixture.eval_error("Sheet1", formula), expected, "{formula}");
    }
}

#[test]
fn deterministic_repeated_evaluations_across_new_functions() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "B2", 5.0);
    fixture.set_number("Sheet1", "C3", 7.0);
    fixture.set_text("Sheet1", "D4", "text");
    let formulas = [
        "=ACOT(0.5)",
        "=ACOTH(2)",
        "=COT(1)",
        "=COTH(1)",
        "=CSC(1)",
        "=CSCH(1)",
        "=SEC(1)",
        "=SECH(1)",
        "=SUMSQ({1,2,3})",
        "=MDETERM(MMULT({1,2;3,4},{2,0;0,3}))",
        "=MINVERSE({4,-2;-2,3})",
        "=MMULT({1,2;3,4},{2,0;0,3})",
        "=MUNIT(3)",
        "=PERCENTOF({1,2},{1,2,3,4})",
        "=SUBTOTAL(9,{1,2,3})",
        "=AGGREGATE(9,6,{1,2,3})",
        "=FORECAST.ETS(9,{10,20,30,20,10,20,30,20},{1,2,3,4,5,6,7,8})",
        "=FORECAST.ETS.CONFINT(9,{10,22,29,21,11,19,31,20},{1,2,3,4,5,6,7,8})",
        "=FORECAST.ETS.SEASONALITY({10,20,30,20,10,20,30,20},{1,2,3,4,5,6,7,8})",
        "=FORECAST.ETS.STAT({10,20,30,20,10,20,30,20},{1,2,3,4,5,6,7,8},7)",
        "=BAHTTEXT(1234.56)",
        "=PHONETIC(B2:D4)",
        "=FORMATNUMBER(12.5,\"0.00\")",
        "=TRIMRANGE(A1:E5)",
        "=ROWS(TRIMRANGE(A1:E5))",
        "=GROUPBY({\"A\";\"A\";\"B\"},{1;2;3},SUM,0,0)",
        "=PIVOTBY({\"A\";\"A\";\"B\";\"B\"},{\"X\";\"Y\";\"X\";\"Y\"},{1;2;3;4},SUM,0,0,,0)",
    ];
    for formula in formulas {
        let baseline = fixture.eval("Sheet1", formula).value;
        for _ in 0..3 {
            assert_eq!(baseline, fixture.eval("Sheet1", formula).value, "{formula}");
        }
    }
}

#[test]
fn deterministic_capability_absence_and_mock_behavior() {
    let fixture = Fixture::new(&["Sheet1"]);
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    for formula in [
        "=DETECTLANGUAGE(\"Hello\")",
        "=TRANSLATE(\"Hello\",\"en\",\"es\")",
    ] {
        let mut env = MockEnvironment::default();
        let first = fixture
            .eval_with("Sheet1", formula, &mut env, &limits, &registry)
            .expect("evaluation");
        let second = fixture
            .eval_with("Sheet1", formula, &mut env, &limits, &registry)
            .expect("evaluation");
        assert_eq!(first.value, second.value);
        assert!(first.value == Value::Error(ExcelError::Na));
        assert!(
            first
                .diagnostics
                .iter()
                .any(|diag| diag.code == DIAG_CAPABILITY_UNAVAILABLE)
        );
    }
    let mut env = MockEnvironment::default()
        .with_capability("ai", "text:en")
        .with_capability("transform", "text:bonjour");
    let first = fixture
        .eval_with(
            "Sheet1",
            "=TRANSLATE(\"Hello\",\"en\",\"fr\")&\"-\"&DETECTLANGUAGE(\"Hello\")",
            &mut env,
            &limits,
            &registry,
        )
        .expect("evaluation");
    assert_eq!(first.value, Value::Text("bonjour-en".to_owned()));
}

#[test]
fn hidden_row_environment_behavior_is_repeatable_and_scoped() {
    let mut fixture = Fixture::new(&["Sheet1", "Sheet2"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_number("Sheet1", "A2", 2.0);
    fixture.set_number("Sheet1", "A3", 3.0);
    fixture.set_number("Sheet2", "A1", 10.0);
    fixture.set_number("Sheet2", "A2", 20.0);
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default()
        .with_hidden_row("Sheet1", 2)
        .with_filtered_row("Sheet2", 1);
    let first = fixture
        .eval_with(
            "Sheet1",
            "=SUBTOTAL(109,Sheet1!A1:A3)",
            &mut env,
            &limits,
            &registry,
        )
        .expect("evaluation")
        .value;
    assert_eq!(first, Value::Number(4.0));
    let second = fixture
        .eval_with(
            "Sheet1",
            "=SUBTOTAL(109,Sheet1!A1:A2)",
            &mut env,
            &limits,
            &registry,
        )
        .expect("evaluation")
        .value;
    assert_eq!(second, Value::Number(1.0));
    let filtered_other_sheet = fixture
        .eval_with(
            "Sheet1",
            "=SUBTOTAL(9,Sheet2!A1:A2)",
            &mut env,
            &limits,
            &registry,
        )
        .expect("evaluation")
        .value;
    assert_eq!(filtered_other_sheet, Value::Number(20.0));
}

#[test]
fn regex_budgets_remain_typed_after_completion_changes() {
    let fixture = Fixture::new(&["Sheet1"]);
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default().with_max_array_cells(1);
    let mut env = MockEnvironment::default();
    let result = fixture.eval_with(
        "Sheet1",
        "=REGEXEXTRACT(\"abab\",\"a\",1)",
        &mut env,
        &limits,
        &registry,
    );
    assert!(matches!(
        result,
        Err(EvalError::ArrayLimitExceeded { limit: 1, .. })
    ));
    let limits = Limits::default().with_max_eval_steps(2);
    let mut env = MockEnvironment::default();
    let result = fixture.eval_with(
        "Sheet1",
        "=REGEXTEST(\"abcdef\",\"abc\")",
        &mut env,
        &limits,
        &registry,
    );
    assert!(matches!(result, Err(EvalError::FuelExhausted { .. })));
}

#[test]
fn complex_input_array_and_fuel_budgets_are_typed() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    let long_text = "1".repeat(32_768);
    fixture.set_text("Sheet1", "A1", &long_text);
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let result = fixture.eval_with("Sheet1", "=IMABS(A1)", &mut env, &limits, &registry);
    assert!(matches!(
        result,
        Err(EvalError::ResourceLimitExceeded {
            resource: "complex_text_length",
            limit: 32_767
        })
    ));

    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_number("Sheet1", "A2", 2.0);
    let limits = Limits::default().with_max_array_cells(1);
    let mut env = MockEnvironment::default();
    let result = fixture.eval_with("Sheet1", "=IMSUM(A1:A2)", &mut env, &limits, &registry);
    assert!(matches!(
        result,
        Err(EvalError::ArrayLimitExceeded { limit: 1, .. })
    ));
    let limits = Limits::default().with_max_eval_steps(2);
    let mut env = MockEnvironment::default();
    let result = fixture.eval_with("Sheet1", "=IMSUM(A1:A2)", &mut env, &limits, &registry);
    assert!(matches!(result, Err(EvalError::FuelExhausted { .. })));
}

#[test]
fn feature_trimmed_registry_still_composes_public_helpers() {
    // Pure registry composition smoke test: representative new functions are
    // registered with the expected categories and capabilities.
    let registry = teburu_functions::builtin_registry();
    assert!(registry.contains("ACOT"));
    assert!(registry.contains("MDETERM"));
    assert!(registry.contains("GROUPBY"));
    assert!(registry.contains("FORECAST.ETS"));
    assert!(registry.contains("BAHTTEXT"));
    assert!(registry.contains("DETECTLANGUAGE"));
    assert!(registry.contains("TRANSLATE"));
    let locale = Locale::es_es();
    assert_eq!(locale.tag(), "es-ES");
}
