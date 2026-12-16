#![cfg(feature = "family-all")]

//! M6-11 distribution, hypothesis-test, regression, and accuracy tests.
//!
//! Reference values were derived independently (closed forms, standard
//! statistical tables, or Python numerical integration) and are not snapshots
//! of this implementation. Tolerance policy (`PARITY-NOTES.md` STAT-001):
//! closed-form density/CDF checks use relative tolerance `1e-9`; inverse
//! round-trips use `1e-8`; extreme-tail checks assert finiteness/bounds
//! rather than exact sub-ulp digits.

#[path = "functions_distributions/continuous.rs"]
mod continuous;
#[path = "functions_distributions/discrete.rs"]
mod discrete;
#[path = "functions_distributions/inference.rs"]
mod inference;
#[path = "functions_distributions/limits.rs"]
mod limits;
#[path = "functions_distributions/regression.rs"]
mod regression;

mod common;

use common::Fixture;
use teburu_calc::special;
use teburu_calc::value::Value;
use teburu_core::value::ExcelError;

fn array_parts(value: &Value) -> (usize, usize, Vec<Value>) {
    match value {
        Value::Array(array) => (array.rows(), array.cols(), array.values().to_vec()),
        other => panic!("expected array, got {other:?}"),
    }
}

fn assert_close(actual: f64, expected: f64) {
    let tolerance = 1e-9 * expected.abs().max(1.0);
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected}, got {actual}"
    );
}

fn assert_close_tol(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected}, got {actual} (tolerance {tolerance})"
    );
}

fn array_numbers(value: &Value) -> Vec<f64> {
    let (_, _, values) = array_parts(value);
    values
        .into_iter()
        .map(|value| match value {
            Value::Number(number) => number,
            other => panic!("expected number array, got {other:?}"),
        })
        .collect()
}

fn special_cdf_kernel_test() {
    assert_close_tol(special::ln_gamma(10.0), 362_880.0_f64.ln(), 1e-12);
    assert_close_tol(special::gamma(5.0), 24.0, 1e-12);
    assert_close_tol(special::erf(1.0), 0.842_700_792_949_714_9, 1e-12);
    assert_close_tol(special::erfc(1.0), 0.157_299_207_050_285_1, 1e-12);
    assert_close_tol(special::normal_cdf(1.96), 0.975_002_104_851_779_5, 1e-12);
    assert_close_tol(
        special::normal_quantile(0.975),
        1.959_963_984_540_054,
        1e-12,
    );
    assert_close_tol(
        special::regularized_gamma_p(3.0, 1.0),
        1.0 - 2.5 * (-1.0_f64).exp(),
        1e-12,
    );
    assert_close_tol(special::regularized_beta_i(0.5, 2.0, 3.0), 0.6875, 1e-12);
    assert!(special::gamma(-2.0).is_nan());
    assert!(special::normal_quantile(1.0).is_nan());
}
