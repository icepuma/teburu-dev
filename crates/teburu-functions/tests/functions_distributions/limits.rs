use super::*;

#[test]
fn extreme_values_and_inverse_roundtrip_matrix() {
    let fixture = Fixture::new(&["Sheet1"]);
    let tiny = fixture.eval_number("Sheet1", "=NORM.S.DIST(-8,TRUE)");
    assert!(tiny.is_finite() && (0.0..1e-14).contains(&tiny));
    let cdf = fixture.eval_number("Sheet1", "=NORM.S.DIST(8,TRUE)");
    assert!(cdf.is_finite() && cdf <= 1.0 && cdf > 0.999_999_999_999);
    let high = fixture.eval_number("Sheet1", "=NORM.S.INV(0.999999)");
    assert_close(high, 4.753_424_308_822_899);
    // EXPON.DIST returns 1.0 at large x (no NaN/inf).
    assert_eq!(
        fixture.eval_number("Sheet1", "=EXPON.DIST(1000,1,TRUE)"),
        1.0
    );
    let checks = [
        ("=NORM.S.DIST(NORM.S.INV(0.3),TRUE)", 0.3),
        ("=GAMMA.DIST(GAMMA.INV(0.6,2.5,1.5),2.5,1.5,TRUE)", 0.6),
        ("=BETA.DIST(BETA.INV(0.45,1.5,2.5),1.5,2.5,TRUE)", 0.45),
        ("=CHISQ.DIST(CHISQ.INV(0.62,3),3,TRUE)", 0.62),
        ("=CHISQ.DIST.RT(CHISQ.INV.RT(0.37,4),4)", 0.37),
        ("=T.DIST(T.INV(0.72,5),5,TRUE)", 0.72),
        ("=T.DIST.2T(T.INV.2T(0.18,6),6)", 0.18),
        ("=F.DIST(F.INV(0.58,2,5),2,5,TRUE)", 0.58),
        ("=F.DIST.RT(F.INV.RT(0.31,3,6),3,6)", 0.31),
    ];
    for (formula, expected) in checks {
        let actual = fixture.eval_number("Sheet1", formula);
        assert!(
            (actual - expected).abs() <= 1e-8,
            "{formula}: expected {expected}, got {actual}"
        );
    }
}

#[test]
fn deterministic_results_repeat_across_evaluations() {
    let fixture = Fixture::new(&["Sheet1"]);
    let formulas = [
        "=NORM.S.INV(0.123456)",
        "=GAMMA.INV(0.77,4.5,2.5)",
        "=BETA.INV(0.33,2.5,3.5)",
        "=T.INV(0.81,9)",
        "=F.INV(0.65,4,7)",
        "=LINEST({2,4,5,9},{1,2,3,4},TRUE,TRUE)",
    ];
    for formula in formulas {
        let first = fixture.eval("Sheet1", formula).value;
        let second = fixture.eval("Sheet1", formula).value;
        assert_eq!(first, second, "{formula}");
    }
}

#[test]
fn fisher_fisherinv_and_standardize() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=FISHER(0.75)"),
        0.972_955_074_527_656_6,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=FISHERINV(0.9729550745276566)"),
        0.75,
    );
    assert_eq!(fixture.eval_error("Sheet1", "=FISHER(1)"), ExcelError::Num);
    assert_close(
        fixture.eval_number("Sheet1", "=STANDARDIZE(42,40,1.5)"),
        4.0 / 3.0,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=STANDARDIZE(1,0,0)"),
        ExcelError::Num
    );
}

#[test]
fn prob_and_binom_dist_range() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_close(
        fixture.eval_number("Sheet1", "=PROB({0,1,2,3},{0.2,0.3,0.1,0.4},2)"),
        0.1,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=PROB({0,1,2,3},{0.2,0.3,0.1,0.4},1,2)"),
        0.4,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=PROB({0,1},{0.2,0.3},1)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=PROB({0,1},{0.2,0.8},0,2,0)"),
        ExcelError::Value
    );
    assert_close(
        fixture.eval_number("Sheet1", "=BINOM.DIST.RANGE(60,0.75,48)"),
        0.083_974_967_429_038_2,
    );
    assert_close(
        fixture.eval_number("Sheet1", "=BINOM.DIST.RANGE(5,0.5,1,3)"),
        0.78125,
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=BINOM.DIST.RANGE(5,0.5,3,2)"),
        ExcelError::Num
    );
}

#[test]
fn supplemental_distributions_extremes_bounds_and_errors() {
    let f = Fixture::new(&["Sheet1"]);
    for (formula, expected) in [
        (
            "=LOGISTIC.DIST(1E308,-1E308,1E308,TRUE)",
            0.8807970779778823,
        ),
        (
            "=LOGISTIC.DIST(-1E308,1E308,1E308,TRUE)",
            0.11920292202211755,
        ),
        ("=LOGISTIC.DIST(0,0,1E308,FALSE)*1E308", 0.25),
        (
            "=LAPLACE.DIST(-1E308,1E308,1E308,TRUE)",
            0.06766764161830635,
        ),
        ("=LAPLACE.DIST(0,0,1E308,FALSE)*1E308", 0.5),
        ("=UNIFORM.DIST(0,-1E308,1E308,TRUE)", 0.5),
        ("=UNIFORM.DIST(0,-1E308,1E308,FALSE)*1E308", 0.5),
        ("=UNIFORM.DIST(3,3,7,TRUE)", 0.0),
        ("=UNIFORM.DIST(7,3,7,TRUE)", 1.0),
        ("=UNIFORM.DIST(7,3,7,FALSE)", 0.25),
    ] {
        assert_close(f.eval_number("Sheet1", formula), expected);
    }
    for name in ["LOGISTIC", "LAPLACE", "UNIFORM"] {
        for (args, error) in [
            ("1/0,0,1,TRUE", ExcelError::Div0),
            ("0,0,-1,FALSE", ExcelError::Num),
            (r#""x",0,1,TRUE"#, ExcelError::Value),
        ] {
            assert_eq!(
                f.eval_error("Sheet1", &format!("={name}.DIST({args})")),
                error
            );
        }
    }
}

#[test]
fn supplemental_quantiles_densities_and_small_scales() {
    let f = Fixture::new(&["Sheet1"]);
    // Evaluate at exact quartiles from inverse CDF identities.
    for (name, args, density) in [
        ("LOGISTIC", "7-2*LN(3),7,2", 3. / 32.),
        ("LAPLACE", "7-2*LN(2),7,2", 1. / 8.),
        ("UNIFORM", "4,2,10", 1. / 8.),
    ] {
        for (flag, expected) in [("TRUE", 0.25), ("FALSE", density)] {
            assert_close(
                f.eval_number("Sheet1", &format!("={name}.DIST({args},{flag})")),
                expected,
            );
        }
    }
    // exp(-750) underflows, but dividing by a tiny scale restores a
    // normal density. Compare after cancelling the scale in log space.
    for (name, multiplier) in [("LOGISTIC", 1.), ("LAPLACE", 2.)] {
        let actual = f.eval_number(
            "Sheet1",
            &format!("={name}.DIST(7.5E-298,0,1E-300,FALSE)*{multiplier}*1E26"),
        );
        assert_close(actual, (-750. + 326. * std::f64::consts::LN_10).exp());
    }
}

#[test]
fn hypgeom_dist_cumulative_charges_fuel() {
    let f = Fixture::new(&["Sheet1"]);
    let registry = teburu_functions::builtin_registry();
    let limits = teburu_calc::Limits::default().with_max_eval_steps(50);
    let mut env = teburu_calc::MockEnvironment::default();
    let result = f.eval_with(
        "Sheet1",
        "=HYPGEOM.DIST(500,1000,1000,2000,TRUE)",
        &mut env,
        &limits,
        &registry,
    );
    assert!(
        matches!(result, Err(teburu_calc::EvalError::FuelExhausted { .. })),
        "{result:?}"
    );
}
