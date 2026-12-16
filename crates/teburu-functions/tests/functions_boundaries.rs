//! Boundary cases for worksheet functions evaluated through the public registry.
#![cfg(feature = "family-all")]
#[path = "functions_boundaries/arrays.rs"]
mod arrays;
#[path = "functions_boundaries/calendar.rs"]
mod calendar;
mod common;
#[path = "functions_boundaries/engineering.rs"]
mod engineering;
#[path = "functions_boundaries/financial.rs"]
mod financial;
#[path = "functions_boundaries/statistics.rs"]
mod statistics;
#[path = "functions_boundaries/text.rs"]
mod text;

use common::Fixture;
use teburu_calc::value::Value;
use teburu_core::value::{CellValue, ExcelError};

fn errors(f: &Fixture, expected: ExcelError, formulas: &[&str]) {
    for formula in formulas {
        assert_eq!(
            f.eval("S", formula).value,
            Value::Error(expected),
            "{formula}"
        );
    }
}

fn numbers(f: &Fixture, cases: &[(&str, f64)]) {
    for &(formula, expected) in cases {
        let actual = f.eval_number("S", formula);
        assert!(
            (actual - expected).abs() < 1e-9,
            "{formula}: {actual} != {expected}"
        );
    }
}

fn array(f: &Fixture, formula: &str, shape: (usize, usize), expected: &[f64]) {
    let Value::Array(a) = f.eval("S", formula).value else {
        panic!("expected array for {formula}")
    };
    assert_eq!((a.rows(), a.cols()), shape, "{formula}");
    assert_eq!(a.values().len(), expected.len());
    for (value, want) in a.values().iter().zip(expected) {
        assert!(
            matches!(value, Value::Number(n) if (n-want).abs()<1e-8),
            "{formula}: {value:?} != {want}"
        );
    }
}
