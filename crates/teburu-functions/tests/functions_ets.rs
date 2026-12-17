#![cfg(feature = "family-all")]

//! FORECAST.ETS family tests: deterministic forecasting, seasonality,
//! statistics/confidence intervals, error matrices, and resource budgets.

mod common;

use common::Fixture;
use teburu_calc::value::Value;
use teburu_calc::{EvalError, Limits, MockEnvironment};
use teburu_core::value::ExcelError;

fn assert_close(actual: f64, expected: f64) {
    let tolerance = 1e-6 * expected.abs().max(1.0);
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected}, got {actual}"
    );
}

fn assert_finite_number(value: Value, label: &str) -> f64 {
    match value {
        Value::Number(number) => {
            assert!(number.is_finite(), "{label} produced non-finite {number}");
            number
        }
        other => panic!("{label}: expected number, got {other:?}"),
    }
}

#[test]
fn forecast_ets_constant_series_is_exact() {
    let fixture = Fixture::new(&["Sheet1"]);
    let value = fixture.eval_number("Sheet1", "=FORECAST.ETS(6,{5,5,5,5,5},{1,2,3,4,5})");
    assert_close(value, 5.0);
}

#[test]
fn forecast_ets_linear_series_extrapolates_closed_form() {
    let fixture = Fixture::new(&["Sheet1"]);
    let value = fixture.eval_number("Sheet1", "=FORECAST.ETS(6,{2,4,6,8,10},{1,2,3,4,5})");
    assert_close(value, 12.0);
    let value = fixture.eval_number("Sheet1", "=FORECAST.ETS(10,{4,7,10,13,16},{1,2,3,4,5},0)");
    assert_close(value, 31.0);
}

#[test]
fn forecast_ets_worksheet_reference_inputs() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    for index in 1..=5 {
        fixture.set_number("Sheet1", &format!("A{index}"), index as f64);
        fixture.set_number("Sheet1", &format!("B{index}"), (index * index) as f64 * 2.0);
    }
    let value = fixture.eval_number("Sheet1", "=FORECAST.ETS(6,B1:B5,A1:A5,0)");
    assert!(value.is_finite());
    assert!(value > 50.0);
}

#[test]
fn forecast_ets_seasonal_pattern_detection_and_forecast() {
    let fixture = Fixture::new(&["Sheet1"]);
    let detected = fixture.eval_number(
        "Sheet1",
        "=FORECAST.ETS.SEASONALITY({10,20,30,20,10,20,30,20},{1,2,3,4,5,6,7,8})",
    );
    assert_eq!(detected, 4.0);
    let auto = fixture.eval_number(
        "Sheet1",
        "=FORECAST.ETS(9,{10,20,30,20,10,20,30,20},{1,2,3,4,5,6,7,8})",
    );
    assert_close(auto, 10.0);
    let explicit = fixture.eval_number(
        "Sheet1",
        "=FORECAST.ETS(10,{10,20,30,20,10,20,30,20},{1,2,3,4,5,6,7,8},4)",
    );
    assert_close(explicit, 20.0);
}

#[test]
fn forecast_ets_seasonality_returns_zero_for_trend_only_series() {
    let fixture = Fixture::new(&["Sheet1"]);
    let detected = fixture.eval_number(
        "Sheet1",
        "=FORECAST.ETS.SEASONALITY({2,4,6,8,10,12},{1,2,3,4,5,6})",
    );
    assert_eq!(detected, 0.0);
    let detected = fixture.eval_number("Sheet1", "=FORECAST.ETS.SEASONALITY({5,5,5,5},{1,2,3,4})");
    assert_eq!(detected, 0.0);
}

#[test]
fn forecast_ets_seasonality_explicit_zero_disables_seasonality() {
    let fixture = Fixture::new(&["Sheet1"]);
    let value = fixture.eval_number(
        "Sheet1",
        "=FORECAST.ETS(9,{10,20,30,20,10,20,30,20},{1,2,3,4,5,6,7,8},0)",
    );
    assert!(value.is_finite());
}

#[test]
fn forecast_ets_stat_types_one_through_eight() {
    let fixture = Fixture::new(&["Sheet1"]);
    let base = "{10,20,30,20,10,20,30,20}";
    let timeline = "{1,2,3,4,5,6,7,8}";
    for statistic in 1..=3 {
        let value = fixture.eval_number(
            "Sheet1",
            &format!("=FORECAST.ETS.STAT({base},{timeline},{statistic},4)"),
        );
        assert!((0.0..=1.0).contains(&value), "stat {statistic} = {value}");
    }
    for statistic in 4..=7 {
        let value = fixture.eval_number(
            "Sheet1",
            &format!("=FORECAST.ETS.STAT({base},{timeline},{statistic},4)"),
        );
        assert!(
            value.is_finite() && value >= 0.0,
            "stat {statistic} = {value}"
        );
    }
    let step = fixture.eval_number(
        "Sheet1",
        &format!("=FORECAST.ETS.STAT({base},{timeline},8,4)"),
    );
    assert_close(step, 1.0);
}

#[test]
fn forecast_ets_stat_gamma_zero_without_seasonality() {
    let fixture = Fixture::new(&["Sheet1"]);
    let gamma = fixture.eval_number("Sheet1", "=FORECAST.ETS.STAT({2,4,6,8,10},{1,2,3,4,5},3,0)");
    assert_eq!(gamma, 0.0);
    let mae = fixture.eval_number("Sheet1", "=FORECAST.ETS.STAT({2,4,6,8,10},{1,2,3,4,5},6,0)");
    assert!(mae >= 0.0 && mae.is_finite());
}

#[test]
fn forecast_ets_stat_rejects_invalid_statistic_type() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=FORECAST.ETS.STAT({1,2,3},{1,2,3},0)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=FORECAST.ETS.STAT({1,2,3},{1,2,3},9)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=FORECAST.ETS.STAT({1,2,3},{1,2,3},2.5)"),
        ExcelError::Value
    );
}

#[test]
fn forecast_ets_confint_radius_scales_with_confidence() {
    let fixture = Fixture::new(&["Sheet1"]);
    let base = "{10,22,29,21,11,19,31,20}";
    let timeline = "{1,2,3,4,5,6,7,8}";
    let radius_95 = assert_finite_number(
        fixture
            .eval(
                "Sheet1",
                &format!("=FORECAST.ETS.CONFINT(9,{base},{timeline})"),
            )
            .value,
        "95%",
    );
    let radius_99 = assert_finite_number(
        fixture
            .eval(
                "Sheet1",
                &format!("=FORECAST.ETS.CONFINT(9,{base},{timeline},0.99,4)"),
            )
            .value,
        "99%",
    );
    assert!(radius_95 > 0.0);
    assert!(radius_99 > radius_95);
}

#[test]
fn forecast_ets_confint_constant_series_is_zero() {
    let fixture = Fixture::new(&["Sheet1"]);
    let radius = fixture.eval_number("Sheet1", "=FORECAST.ETS.CONFINT(6,{5,5,5,5,5},{1,2,3,4,5})");
    assert_close(radius, 0.0);
}

#[test]
fn forecast_ets_confint_domain_and_target_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error(
            "Sheet1",
            "=FORECAST.ETS.CONFINT(6,{5,5,5,5,5},{1,2,3,4,5},0)"
        ),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error(
            "Sheet1",
            "=FORECAST.ETS.CONFINT(6,{5,5,5,5,5},{1,2,3,4,5},1)"
        ),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error(
            "Sheet1",
            "=FORECAST.ETS.CONFINT(3,{5,5,5,5,5},{1,2,3,4,5},0.95)"
        ),
        ExcelError::Num
    );
}

#[test]
fn forecast_ets_shape_mismatch_is_na() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=FORECAST.ETS(6,{5,5,5},{1,2,3,4})"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=FORECAST.ETS.SEASONALITY({1,2,3},{1,2})"),
        ExcelError::Na
    );
}

#[test]
fn forecast_ets_target_before_timeline_end_is_num() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=FORECAST.ETS(3,{5,5,5,5,5},{1,2,3,4,5})"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=FORECAST.ETS.CONFINT(3,{5,5,5,5,5},{1,2,3,4,5})"),
        ExcelError::Num
    );
}

#[test]
fn forecast_ets_inconsistent_step_is_num() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=FORECAST.ETS(8,{1,2,3,4},{1,2,4,7})"),
        ExcelError::Num
    );
}

#[test]
fn forecast_ets_unsorted_timeline_is_sorted() {
    let fixture = Fixture::new(&["Sheet1"]);
    let value = fixture.eval_number("Sheet1", "=FORECAST.ETS(5,{6,2,8,4},{3,1,4,2})");
    assert_close(value, 10.0);
}

#[test]
fn forecast_ets_duplicate_timeline_aggregation_modes() {
    let fixture = Fixture::new(&["Sheet1"]);
    let sum_value =
        fixture.eval_number("Sheet1", "=FORECAST.ETS(5,{2,4,6,8,10},{1,1,2,3,4},0,1,7)");
    let avg_value =
        fixture.eval_number("Sheet1", "=FORECAST.ETS(5,{2,4,6,8,10},{1,1,2,3,4},0,1,1)");
    assert!(sum_value.is_finite());
    assert!(avg_value.is_finite());
    assert!((sum_value - avg_value).abs() > 1e-6);
    let count_value =
        fixture.eval_number("Sheet1", "=FORECAST.ETS(5,{2,4,6,8,10},{1,1,2,3,4},0,1,2)");
    assert!(count_value.is_finite());
    assert_eq!(
        fixture.eval_error("Sheet1", "=FORECAST.ETS(5,{2,4,6,8,10},{1,1,2,3,4},0,1,8)"),
        ExcelError::Value
    );
}

#[test]
fn forecast_ets_missing_data_completion_modes() {
    let fixture = Fixture::new(&["Sheet1"]);
    let interpolated = fixture.eval_number("Sheet1", "=FORECAST.ETS(6,{2,4,8,10},{1,2,4,5},0,1)");
    assert_close(interpolated, 12.0);
    let zero_filled = fixture.eval_number("Sheet1", "=FORECAST.ETS(6,{2,4,8,10},{1,2,4,5},0,0)");
    assert!(zero_filled.is_finite());
    assert!((zero_filled - 12.0).abs() > 1e-6);
    assert_eq!(
        fixture.eval_error("Sheet1", "=FORECAST.ETS(6,{2,4,8,10},{1,2,4,5},0,2)"),
        ExcelError::Value
    );
}

#[test]
fn forecast_ets_rejects_excessive_missing_and_sparse_data() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=FORECAST.ETS(7,{1,2,3,4},{1,2,5,6})"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=FORECAST.ETS(2,{1},{1})"),
        ExcelError::Num
    );
}

#[test]
fn forecast_ets_seasonality_validation_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    let base = "{10,20,30,20,10,20,30,20}";
    let timeline = "{1,2,3,4,5,6,7,8}";
    for formula in [
        format!("=FORECAST.ETS(9,{base},{timeline},2.5)"),
        format!("=FORECAST.ETS(9,{base},{timeline},-1)"),
        format!("=FORECAST.ETS(9,{base},{timeline},8761)"),
        format!("=FORECAST.ETS(9,{base},{timeline},8)"),
    ] {
        assert_eq!(
            fixture.eval_error("Sheet1", &formula),
            ExcelError::Num,
            "{formula}"
        );
    }
}

#[test]
fn forecast_ets_error_values_propagate() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=FORECAST.ETS(4,{1,2,3},{1,2,#DIV/0!})"),
        ExcelError::Div0
    );
}

#[test]
fn forecast_ets_repeated_evaluations_are_deterministic() {
    let fixture = Fixture::new(&["Sheet1"]);
    for formula in [
        "=FORECAST.ETS(9,{10,20,30,20,10,20,30,20},{1,2,3,4,5,6,7,8},4)",
        "=FORECAST.ETS.CONFINT(9,{10,22,29,21,11,19,31,20},{1,2,3,4,5,6,7,8},0.95,4)",
        "=FORECAST.ETS.STAT({10,20,30,20,10,20,30,20},{1,2,3,4,5,6,7,8},7,4)",
        "=FORECAST.ETS.SEASONALITY({10,20,30,20,10,20,30,20},{1,2,3,4,5,6,7,8})",
    ] {
        let first = fixture.eval("Sheet1", formula).value;
        for _ in 0..3 {
            assert_eq!(first, fixture.eval("Sheet1", formula).value, "{formula}");
        }
    }
}

#[test]
fn forecast_ets_fuel_budget_is_typed() {
    let fixture = Fixture::new(&["Sheet1"]);
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default().with_max_eval_steps(20);
    let mut env = MockEnvironment::default();
    let result = fixture.eval_with(
        "Sheet1",
        "=FORECAST.ETS(9,{10,20,30,20,10,20,30,20},{1,2,3,4,5,6,7,8},4)",
        &mut env,
        &limits,
        &registry,
    );
    assert!(matches!(result, Err(EvalError::FuelExhausted { .. })));
}

#[test]
fn forecast_ets_array_cell_budget_is_typed() {
    let fixture = Fixture::new(&["Sheet1"]);
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default().with_max_array_cells(4);
    let mut env = MockEnvironment::default();
    let result = fixture.eval_with(
        "Sheet1",
        "=FORECAST.ETS.SEASONALITY({1,2,3,4,5},{1,2,3,4,5})",
        &mut env,
        &limits,
        &registry,
    );
    assert!(matches!(
        result,
        Err(EvalError::ArrayLimitExceeded { limit: 4, .. })
    ));
}

#[test]
fn forecast_ets_point_budget_is_typed_resource_limit() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    let count = 10_001;
    for row in 1..=count {
        fixture.set_number("Sheet1", &format!("A{row}"), row as f64);
        fixture.set_number("Sheet1", &format!("B{row}"), 2.0);
    }
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let result = fixture.eval_with(
        "Sheet1",
        "=FORECAST.ETS(10002,A1:A10001,B1:B10001)",
        &mut env,
        &limits,
        &registry,
    );
    assert!(matches!(
        result,
        Err(EvalError::ResourceLimitExceeded {
            resource: "ets_points",
            limit: 10_000
        })
    ));
}

#[test]
fn ets_first_gap_and_thirty_percent_boundary_match_complete_series() {
    let f = Fixture::new(&["Sheet1"]);
    for (values, times, full) in [
        ("{2,6,8,10}", "{1,3,4,5}", "{2,4,6,8,10}"),
        (
            "{2,4,12,14,16,18,20}",
            "{1,2,6,7,8,9,10}",
            "{2,4,6,8,10,12,14,16,18,20}",
        ),
    ] {
        let n = full.split(',').count();
        let timelines = (1..=n).map(|i| i.to_string()).collect::<Vec<_>>().join(",");
        let input = format!("{values},{times}");
        let complete = format!("{full},{{{timelines}}}");
        for template in [
            "FORECAST.ETS(11,?,0)",
            "FORECAST.ETS.CONFINT(11,?,0.95,0)",
            "FORECAST.ETS.STAT(?,8,0)",
            "FORECAST.ETS.SEASONALITY(?)",
        ] {
            let eval =
                |args: &str| f.eval_number("Sheet1", &format!("={}", template.replace('?', args)));
            assert_close(eval(&input), eval(&complete));
        }
    }
    assert_eq!(
        f.eval_error(
            "Sheet1",
            "=FORECAST.ETS(11,{2,4,14,16,18,20},{1,2,7,8,9,10},0)"
        ),
        ExcelError::Num
    );
}

#[test]
fn ets_bounds_expanded_timeline_and_charges_season_search() {
    let f = Fixture::new(&["Sheet1"]);
    let registry = teburu_functions::builtin_registry();
    let eval = |formula: &str, steps| {
        f.eval_with(
            "Sheet1",
            formula,
            &mut MockEnvironment::default(),
            &Limits::default().with_max_eval_steps(steps),
            &registry,
        )
    };
    assert!(matches!(
        eval("=FORECAST.ETS.STAT({1,2,3,4},{1,2,3,10000000000},8)", 1000),
        Err(EvalError::ResourceLimitExceeded {
            resource: "ets_points",
            ..
        })
    ));
    assert!(matches!(
        eval(
            "=FORECAST.ETS.SEASONALITY(MOD(SEQUENCE(100),4),SEQUENCE(100))",
            1500
        ),
        Err(EvalError::FuelExhausted { .. })
    ));
}

#[test]
fn seasonal_linear_signal_preserves_slope_phase_and_scale() {
    let f = Fixture::new(&["Sheet1"]);
    // 10 + 2*t plus repeating offsets [3,-4,1], starting at t=0.
    let y = "{13,8,15,19,14,21,25,20,27,31,26,33}";
    let x = "{1,2,3,4,5,6,7,8,9,10,11,12}";
    for scale in ["1", "1E-10", "1E8"] {
        let series = format!("{y}*{scale}");
        assert_eq!(
            f.eval_number(
                "Sheet1",
                &format!("=FORECAST.ETS.SEASONALITY({series},{x})")
            ),
            3.
        );
        for (t, expected) in [(13, 37.), (14, 32.), (15, 39.), (19, 49.)] {
            assert_close(
                f.eval_number(
                    "Sheet1",
                    &format!("=FORECAST.ETS({t},{series},{x})/{scale}"),
                ),
                expected,
            );
        }
    }
}

#[test]
fn final_shock_has_analytic_statistics_and_prediction_radius() {
    let f = Fixture::new(&["Sheet1"]);
    // Seven observations on y=10, followed by 14. Only the last
    // residual is nonzero, so every grid candidate ties at SSE=16.
    let args = "{10,10,10,10,10,10,10,14},{1,2,3,4,5,6,7,8}";
    let expected = [
        0.1,
        0.05,
        0.,
        1.,
        100. / 21.,
        4. / 7.,
        4. / 7_f64.sqrt(),
        1.,
    ];
    for (index, value) in expected.into_iter().enumerate() {
        assert_close(
            f.eval_number(
                "Sheet1",
                &format!("=FORECAST.ETS.STAT({args},{},0)", index + 1),
            ),
            value,
        );
    }
    // Level 10.4, slope 0.02 and two steps to target.
    assert_close(
        f.eval_number("Sheet1", &format!("=FORECAST.ETS(10,{args},0)")),
        10.44,
    );
    let radius = 1.959963984540054 * (16_f64 / 7. * 8. / 7. * 11. / 8.).sqrt();
    assert_close(
        f.eval_number(
            "Sheet1",
            &format!("=FORECAST.ETS.CONFINT(10,{args},0.95,0)"),
        ),
        radius,
    );
}
