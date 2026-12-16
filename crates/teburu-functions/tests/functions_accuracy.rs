#![cfg(feature = "family-all")]

//! M6-11/M6-17 offline accuracy harness: independent mathematical identities,
//! inverse round-trips, omitted-argument matrices, and array error cases.
//!
//! Tolerances follow `PARITY-NOTES.md` STAT-001: probability CDF/density
//! identities agree within `1e-10` absolute; inverse round-trips within `1e-8`;
//! analytic closed forms are also checked against exact reference constants in
//! `functions_distributions.rs`.

mod common;

use common::Fixture;
use teburu_calc::special;
use teburu_calc::value::Value;
use teburu_core::value::ExcelError;

fn assert_close_tol(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected}, got {actual} (tolerance {tolerance})"
    );
}

fn array_parts(value: &Value) -> (usize, usize, Vec<Value>) {
    match value {
        Value::Array(array) => (array.rows(), array.cols(), array.values().to_vec()),
        other => panic!("expected array, got {other:?}"),
    }
}

fn eval_number(fixture: &Fixture, formula: &str) -> f64 {
    fixture.eval_number("Sheet1", formula)
}

#[test]
fn gamma_recurrence_and_reflection_identities() {
    for x in [0.1, 0.25, 0.5, 0.9, 1.5, 2.5, 4.0, 9.5] {
        let gamma_x = special::gamma(x);
        let gamma_next = special::gamma(x + 1.0);
        assert_close_tol(gamma_next, x * gamma_x, 1e-10 * gamma_next.abs().max(1.0));
        assert_close_tol(
            special::ln_gamma(x + 1.0),
            x.ln() + special::ln_gamma(x),
            1e-11,
        );
    }
    for x in [0.1, 0.25, 0.4] {
        let reflected = special::gamma(x) * special::gamma(1.0 - x);
        let expected = std::f64::consts::PI / (std::f64::consts::PI * x).sin();
        assert_close_tol(reflected, expected, 1e-9);
    }
}

#[test]
fn incomplete_beta_symmetry_and_special_cases() {
    for a in [0.5, 1.0, 2.0, 3.5] {
        for b in [0.5, 1.0, 2.5] {
            for x in [0.05, 0.25, 0.5, 0.77] {
                let left = special::regularized_beta_i(x, a, b);
                let right = special::regularized_beta_i(1.0 - x, b, a);
                assert_close_tol(left + right, 1.0, 1e-10);
                assert!((0.0..=1.0).contains(&left));
            }
        }
    }
    for x in [0.1, 0.5, 0.9] {
        assert_close_tol(
            special::regularized_beta_i(x, 1.0, 3.0),
            1.0 - (1.0 - x).powi(3),
            1e-12,
        );
        assert_close_tol(special::regularized_beta_i(x, 2.0, 1.0), x * x, 1e-12);
    }
}

#[test]
fn normal_quantile_round_trip_grid() {
    let fixture = Fixture::new(&["Sheet1"]);
    for p in [
        1e-8, 1e-5, 0.001, 0.01, 0.1, 0.25, 0.5, 0.75, 0.9, 0.99, 0.999, 0.99999,
    ] {
        let z = eval_number(&fixture, &format!("=NORM.S.INV({p})"));
        let back = eval_number(&fixture, &format!("=NORM.S.DIST({z},TRUE)"));
        assert_close_tol(back, p, 1e-9_f64.max(p * 1e-8));
        let symmetric_z = eval_number(&fixture, &format!("=NORM.S.INV({})", 1.0 - p));
        assert_close_tol(symmetric_z, -z, 1e-8);
    }
}

#[test]
fn normal_cdf_symmetry_pdf_derivative_and_parameters() {
    let fixture = Fixture::new(&["Sheet1"]);
    for x in [-3.5, -1.0, 0.0, 0.75, 2.2] {
        let cdf = eval_number(&fixture, &format!("=NORM.S.DIST({x},TRUE)"));
        let mirrored = eval_number(&fixture, &format!("=NORM.S.DIST({},TRUE)", -x));
        assert_close_tol(cdf + mirrored, 1.0, 1e-12);
        let parameterized =
            eval_number(&fixture, &format!("=NORM.DIST({},2,3,TRUE)", x * 3.0 + 2.0));
        assert_close_tol(parameterized, cdf, 1e-11);
        let pdf = eval_number(&fixture, &format!("=NORM.S.DIST({x},FALSE)"));
        let scaled_pdf = eval_number(
            &fixture,
            &format!("=NORM.DIST({},2,3,FALSE)", x * 3.0 + 2.0),
        );
        assert_close_tol(scaled_pdf * 3.0, pdf, 1e-12);
    }
}

#[test]
fn chi_square_and_gamma_distribution_identity() {
    let fixture = Fixture::new(&["Sheet1"]);
    for (x, df) in [(1.0, 1.0), (2.5, 3.0), (7.0, 5.5), (12.0, 10.0)] {
        let chisq = eval_number(&fixture, &format!("=CHISQ.DIST({x},{df},TRUE)"));
        let gamma = eval_number(&fixture, &format!("=GAMMA.DIST({x},{},2,TRUE)", df / 2.0));
        assert_close_tol(chisq, gamma, 1e-11);
        let left = eval_number(&fixture, &format!("=CHISQ.DIST({x},{df},TRUE)"));
        let right = eval_number(&fixture, &format!("=CHISQ.DIST.RT({x},{df})"));
        assert_close_tol(left + right, 1.0, 1e-11);
    }
}

#[test]
fn beta_distribution_symmetry_and_analytic_uniform_case() {
    let fixture = Fixture::new(&["Sheet1"]);
    for (a, b) in [(0.5, 0.5), (2.0, 3.0), (1.5, 4.0)] {
        let left = eval_number(&fixture, &format!("=BETA.DIST(0.3,{a},{b},TRUE)"));
        let right = eval_number(&fixture, &format!("=BETA.DIST(0.7,{b},{a},TRUE)"));
        assert_close_tol(left + right, 1.0, 1e-10);
        let inverse = eval_number(&fixture, &format!("=BETA.INV({left},{a},{b})"));
        assert_close_tol(inverse, 0.3, 1e-8);
    }
    for x in [0.0, 0.25, 0.5, 0.9, 1.0] {
        let cdf = eval_number(&fixture, &format!("=BETA.DIST({x},1,1,TRUE)"));
        assert_close_tol(cdf, x, 1e-12);
    }
}

#[test]
fn student_t_symmetry_tails_and_inverse_grid() {
    let fixture = Fixture::new(&["Sheet1"]);
    for df in [1.0, 2.5, 10.0, 30.0] {
        for x in [0.3, 1.1, 2.5, 4.0] {
            let left = eval_number(&fixture, &format!("=T.DIST(-{x},{df},TRUE)"));
            let right = eval_number(&fixture, &format!("=T.DIST({x},{df},TRUE)"));
            assert_close_tol(left + right, 1.0, 1e-10);
            let right_tail = eval_number(&fixture, &format!("=T.DIST.RT({x},{df})"));
            assert_close_tol(right_tail, left, 1e-10);
            let two_tailed = eval_number(&fixture, &format!("=T.DIST.2T({x},{df})"));
            assert_close_tol(two_tailed, 2.0 * right_tail, 1e-10);
        }
        for p in [0.1, 0.3, 0.7, 0.9] {
            let t = eval_number(&fixture, &format!("=T.INV({p},{df})"));
            let back = eval_number(&fixture, &format!("=T.DIST({t},{df},TRUE)"));
            assert_close_tol(back, p, 1e-8);
        }
    }
}

#[test]
fn f_distribution_identities_and_analytic_df_2_2() {
    let fixture = Fixture::new(&["Sheet1"]);
    for x in [0.1, 0.5, 1.0, 3.0, 10.0] {
        let cdf = eval_number(&fixture, &format!("=F.DIST({x},2,2,TRUE)"));
        assert_close_tol(cdf, x / (x + 1.0), 1e-11);
        let rt = eval_number(&fixture, &format!("=F.DIST.RT({x},2,2)"));
        assert_close_tol(cdf + rt, 1.0, 1e-11);
    }
    for (df1, df2) in [(1.0, 1.0), (2.0, 5.0), (4.0, 9.0)] {
        for p in [0.1, 0.4, 0.75, 0.95] {
            let x = eval_number(&fixture, &format!("=F.INV({p},{df1},{df2})"));
            let back = eval_number(&fixture, &format!("=F.DIST({x},{df1},{df2},TRUE)"));
            assert_close_tol(back, p, 1e-8);
        }
    }
}

#[test]
fn discrete_distribution_identities_and_bounds() {
    let fixture = Fixture::new(&["Sheet1"]);
    // Binomial CDF differences equal the range probability.
    let range = eval_number(&fixture, "=BINOM.DIST.RANGE(10,0.35,3,6)");
    let cdf6 = eval_number(&fixture, "=BINOM.DIST(6,10,0.35,TRUE)");
    let cdf2 = eval_number(&fixture, "=BINOM.DIST(2,10,0.35,TRUE)");
    assert_close_tol(range, cdf6 - cdf2, 1e-12);
    let pmf6 = eval_number(&fixture, "=BINOM.DIST(6,10,0.35,FALSE)");
    let cdf5 = eval_number(&fixture, "=BINOM.DIST(5,10,0.35,TRUE)");
    assert_close_tol(cdf6 - cdf5, pmf6, 1e-12);
    // Poisson cumulative differences.
    let poisson_cdf = eval_number(&fixture, "=POISSON.DIST(4,2.5,TRUE)");
    let poisson_prev = eval_number(&fixture, "=POISSON.DIST(3,2.5,TRUE)");
    let poisson_pmf = eval_number(&fixture, "=POISSON.DIST(4,2.5,FALSE)");
    assert_close_tol(poisson_cdf - poisson_prev, poisson_pmf, 1e-12);
    // Hypergeometric cumulative is monotonic and ends at 1 on the support.
    let h1 = eval_number(&fixture, "=HYPGEOM.DIST(1,5,10,30,TRUE)");
    let h2 = eval_number(&fixture, "=HYPGEOM.DIST(2,5,10,30,TRUE)");
    assert!(h2 >= h1);
    let hmax = eval_number(&fixture, "=HYPGEOM.DIST(5,5,10,30,TRUE)");
    assert_close_tol(hmax, 1.0, 1e-12);
    // Negative binomial cumulative is monotonic in failures.
    let n1 = eval_number(&fixture, "=NEGBINOM.DIST(2,4,0.4,TRUE)");
    let n2 = eval_number(&fixture, "=NEGBINOM.DIST(5,4,0.4,TRUE)");
    assert!(n2 >= n1 && n2 <= 1.0);
}

#[test]
fn aggregate_and_regression_cross_function_identities() {
    let fixture = Fixture::new(&["Sheet1"]);
    let data = "{2,4,4,4,5,5,7,9}";
    let sample_var = eval_number(&fixture, &format!("=VAR.S({data})"));
    let sample_stdev = eval_number(&fixture, &format!("=STDEV.S({data})"));
    assert_close_tol(sample_stdev * sample_stdev, sample_var, 1e-11);
    let population_var = eval_number(&fixture, &format!("=VAR.P({data})"));
    let population_stdev = eval_number(&fixture, &format!("=STDEV.P({data})"));
    assert_close_tol(population_stdev * population_stdev, population_var, 1e-11);
    let y = "{2,4,5,9}";
    let x = "{1,2,3,4}";
    let corr = eval_number(&fixture, &format!("=CORREL({y},{x})"));
    let rsq = eval_number(&fixture, &format!("=RSQ({y},{x})"));
    assert_close_tol(corr * corr, rsq, 1e-11);
    let cov = eval_number(&fixture, &format!("=COVARIANCE.P({y},{x})"));
    let slope = eval_number(&fixture, &format!("=SLOPE({y},{x})"));
    let var_x = eval_number(&fixture, &format!("=VAR.P({x})"));
    assert_close_tol(cov, slope * var_x, 1e-11);
    let intercept = eval_number(&fixture, &format!("=INTERCEPT({y},{x})"));
    let forecast = eval_number(&fixture, &format!("=FORECAST.LINEAR(5,{y},{x})"));
    assert_close_tol(forecast, intercept + slope * 5.0, 1e-11);
}

#[test]
fn omitted_optional_argument_matrix() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval("Sheet1", "=BETA.DIST(0.5,2,3,TRUE,,2)").value,
        fixture.eval("Sheet1", "=BETA.DIST(0.5,2,3,TRUE,0,2)").value
    );
    assert_eq!(
        fixture.eval("Sheet1", "=BETA.INV(0.6875,2,3,,)").value,
        fixture.eval("Sheet1", "=BETA.INV(0.6875,2,3,0,1)").value
    );
    let (rows, cols, values) = array_parts(&fixture.eval("Sheet1", "=TAKE({1,2;3,4},1,)").value);
    assert_eq!((rows, cols), (1, 2));
    assert_eq!(values, vec![Value::Number(1.0), Value::Number(2.0)]);
    let (rows, cols, values) = array_parts(&fixture.eval("Sheet1", "=DROP({1,2;3,4},1,)").value);
    assert_eq!((rows, cols), (1, 2));
    assert_eq!(values, vec![Value::Number(3.0), Value::Number(4.0)]);
    let (rows, cols, values) = array_parts(&fixture.eval("Sheet1", "=EXPAND({1,2},2,,0)").value);
    assert_eq!((rows, cols), (2, 2));
    assert_eq!(
        values,
        vec![
            Value::Number(1.0),
            Value::Number(2.0),
            Value::Number(0.0),
            Value::Number(0.0)
        ]
    );
    let implicit = fixture.eval("Sheet1", "=LINEST({2,4,5,9})").value;
    let explicit = fixture.eval("Sheet1", "=LINEST({2,4,5,9},{1,2,3,4})").value;
    assert_eq!(implicit, explicit);
    let trend_values = fixture.eval("Sheet1", "=TREND({5;7;9;11})").value;
    let (rows, cols, _) = array_parts(&trend_values);
    assert_eq!((rows, cols), (4, 1));
    assert_eq!(
        fixture.eval_at("Sheet1", "C3", "=CELL(\"address\")").value,
        Value::Text("$C$3".to_owned())
    );
}

#[test]
fn omitted_required_arguments_and_shape_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=NORM.DIST(0,,1,TRUE)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=NORM.INV(0.5,)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=COUNTIFS({1,2},\">0\",{1;2},\">0\")"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=PROB({1,2},{0.5,0.5},{1,2},\">0\")"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=LINEST({1,2,3},{1,2;3,4})"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=CHISQ.TEST({1,2},{1,2,3})"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=T.TEST({1,2,3},{1,2},2,1)"),
        ExcelError::Na
    );
}
