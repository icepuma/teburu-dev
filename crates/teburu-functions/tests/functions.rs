#![cfg(feature = "family-all")]

//! Integration tests for the calculation engine and pilot function set.

#[path = "functions/dates.rs"]
mod dates;
#[path = "functions/lambda.rs"]
mod lambda;
#[path = "functions/logical.rs"]
mod logical;
#[path = "functions/lookup.rs"]
mod lookup;
#[path = "functions/math.rs"]
mod math;
#[path = "functions/text.rs"]
mod text;

mod common;

use common::Fixture;
use teburu_calc::value::Value;
use teburu_calc::{Limits, MockEnvironment};
use teburu_core::address::CellAddr;
use teburu_core::date::{CivilDate, CivilTime, DateSystem};
use teburu_core::value::ExcelError;

fn sheet_serial(year: i32, month: u8, day: u8) -> f64 {
    DateSystem::Date1900
        .date_to_serial(CivilDate::new(year, month, day).expect("valid date"))
        .expect("serial")
}

fn array_values(value: &Value) -> Vec<Value> {
    match value {
        Value::Array(array) => array.values().to_vec(),
        other => panic!("expected array, got {other:?}"),
    }
}
