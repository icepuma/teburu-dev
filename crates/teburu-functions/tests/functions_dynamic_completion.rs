#![cfg(feature = "family-all")]

//! Modern dynamic-array completion tests: GROUPBY, PIVOTBY, TRIMRANGE, and
//! their resource/error matrices.

#[path = "functions_dynamic_completion/groupby.rs"]
mod groupby;
#[path = "functions_dynamic_completion/grouping.rs"]
mod grouping;
#[path = "functions_dynamic_completion/pivotby.rs"]
mod pivotby;
#[path = "functions_dynamic_completion/trim.rs"]
mod trim;

mod common;

use common::Fixture;
use teburu_calc::value::Value;
use teburu_calc::{EvalError, Limits, MockEnvironment};
use teburu_core::value::ExcelError;

fn assert_close(actual: f64, expected: f64) {
    let tolerance = 1e-9 * expected.abs().max(1.0);
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected}, got {actual}"
    );
}

fn array_value(value: Value) -> (usize, usize, Vec<Value>) {
    match value {
        Value::Array(array) => (array.rows(), array.cols(), array.values().to_vec()),
        other => panic!("expected array, got {other:?}"),
    }
}
