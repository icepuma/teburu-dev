#![cfg(feature = "family-all")]

//! M6 wave 2-4 function tests: text/format, math/trig/combinatorics, and date.
//!
//! Expected values are derived from Microsoft documentation, documented
//! date-system invariants, and hand-computed identities; no real Excel oracle
//! is used. Numeric functions use explicit tolerances where appropriate.

#[path = "functions_wave/dates.rs"]
mod dates;
#[path = "functions_wave/edge_cases.rs"]
mod edge_cases;
#[path = "functions_wave/math.rs"]
mod math;
#[path = "functions_wave/text.rs"]
mod text;

mod common;

use common::Fixture;
use teburu_calc::value::Value;
use teburu_core::value::ExcelError;

fn array(value: &Value) -> (usize, usize, Vec<Value>) {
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
