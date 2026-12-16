#![cfg(feature = "family-all")]

//! M6-12 financial function tests: TVM, cash flows, depreciation, day-count
//! bases, bonds/T-bills, effective/fractional-dollar helpers, solvers, errors,
//! arrays, omitted arguments, and locale/date-system behavior.
//!
//! Reference values are derived from the standard financial identities and
//! Microsoft documentation examples; tolerances follow `PARITY-NOTES.md` FIN-*.

#[path = "functions_financial/cash_flows.rs"]
mod cash_flows;
#[path = "functions_financial/payments.rs"]
mod payments;
#[path = "functions_financial/schedules.rs"]
mod schedules;
#[path = "functions_financial/securities.rs"]
mod securities;
#[path = "functions_financial/validation.rs"]
mod validation;

mod common;

use common::Fixture;
use teburu_calc::value::Value;
use teburu_calc::{Limits, Locale, MockEnvironment};
use teburu_core::value::ExcelError;

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance * expected.abs().max(1.0),
        "expected {expected}, got {actual} (tolerance {tolerance})"
    );
}

fn num(fixture: &Fixture, formula: &str) -> f64 {
    fixture.eval_number("Sheet1", formula)
}

fn err(fixture: &Fixture, formula: &str) -> ExcelError {
    fixture.eval_error("Sheet1", formula)
}

fn date(fixture: &mut Fixture, cell: &str, year: i32, month: u32, day: u32) {
    let serial = if year >= 1900 {
        // 1900 date system serial for a Gregorian date after 1900-03-01.
        let days_before_year = |y: i32| -> i64 {
            let y_prev = i64::from(y - 1);
            y_prev * 365 + y_prev / 4 - y_prev / 100 + y_prev / 400
        };
        let days_before_month = |y: i32, m: u32| -> i64 {
            let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
            let table = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
            let mut days = table[(m as usize - 1).min(11)];
            if leap && m > 2 {
                days += 1;
            }
            days
        };
        let days = days_before_year(year) - days_before_year(1900)
            + days_before_month(year, month)
            + i64::from(day);
        // Excel's 1900 leap-day bug adds one day for March 1900 onward.
        (days + 1) as f64
    } else {
        0.0
    };
    fixture.set_number("Sheet1", cell, serial);
}
