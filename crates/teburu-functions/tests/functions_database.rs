#![cfg(feature = "family-all")]

//! M6-14 database (`D*`) function tests over shared criteria matching.

mod common;

use common::Fixture;
use teburu_core::value::{CellValue, ExcelError};

fn build() -> Fixture {
    let mut fixture = Fixture::new(&["Sheet1"]);
    // A:C database with headers in row 1.
    for (cell, value) in [
        ("A1", "Name"),
        ("B1", "Dept"),
        ("C1", "Salary"),
        ("A2", "Alice"),
        ("B2", "Sales"),
        ("C2", "5000"),
        ("A3", "Bob"),
        ("B3", "Eng"),
        ("C3", "7000"),
        ("A4", "Carol"),
        ("B4", "Sales"),
        ("C4", "6000"),
        ("A5", "Dave"),
        ("B5", "Eng"),
        ("C5", "8000"),
    ] {
        match value.parse::<f64>() {
            Ok(number) => fixture.set_number("Sheet1", cell, number),
            Err(_) => fixture.set_text("Sheet1", cell, value),
        }
    }
    // Criteria range E:F.
    fixture.set_text("Sheet1", "E1", "Dept");
    fixture.set_text("Sheet1", "F1", "Salary");
    fixture.set_text("Sheet1", "E2", "Sales");
    fixture
}

fn number(fixture: &Fixture, formula: &str) -> f64 {
    fixture.eval_number("Sheet1", formula)
}

fn error(fixture: &Fixture, formula: &str) -> ExcelError {
    fixture.eval_error("Sheet1", formula)
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance * expected.abs().max(1.0),
        "expected {expected}, got {actual}"
    );
}

#[test]
fn dsum_by_label_and_index_with_criteria() {
    let fixture = build();
    close(
        number(&fixture, "=DSUM(A1:C5,\"Salary\",E1:F2)"),
        11000.0,
        1e-12,
    );
    close(number(&fixture, "=DSUM(A1:C5,3,E1:F2)"), 11000.0, 1e-12);
    close(
        number(&fixture, "=DSUM(A1:C5,\"salary\",E1:E2)"),
        11000.0,
        1e-12,
    );
}

#[test]
fn daverage_and_min_max_over_criteria() {
    let fixture = build();
    close(
        number(&fixture, "=DAVERAGE(A1:C5,\"Salary\",E1:E2)"),
        5500.0,
        1e-12,
    );
    close(
        number(&fixture, "=DMAX(A1:C5,\"Salary\",E1:E2)"),
        6000.0,
        1e-12,
    );
    close(
        number(&fixture, "=DMIN(A1:C5,\"Salary\",E1:E2)"),
        5000.0,
        1e-12,
    );
}

#[test]
fn numeric_comparison_criteria() {
    let mut fixture = build();
    fixture.set_text("Sheet1", "F2", ">6000");
    close(
        number(&fixture, "=DSUM(A1:C5,\"Salary\",F1:F2)"),
        15000.0,
        1e-12,
    );
    close(
        number(&fixture, "=DCOUNT(A1:C5,\"Salary\",F1:F2)"),
        2.0,
        1e-12,
    );
    fixture.set_text("Sheet1", "F2", ">=7000");
    close(number(&fixture, "=DSUM(A1:C5,3,F1:F2)"), 15000.0, 1e-12);
}

#[test]
fn multiple_criteria_columns_are_and_combined() {
    let mut fixture = build();
    fixture.set_text("Sheet1", "E1", "Dept");
    fixture.set_text("Sheet1", "F1", "Salary");
    fixture.set_text("Sheet1", "E2", "Eng");
    fixture.set_text("Sheet1", "F2", ">7500");
    close(
        number(&fixture, "=DSUM(A1:C5,\"Salary\",E1:F2)"),
        8000.0,
        1e-12,
    );
    fixture.set_text("Sheet1", "F2", "<7500");
    close(
        number(&fixture, "=DSUM(A1:C5,\"Salary\",E1:F2)"),
        7000.0,
        1e-12,
    );
}

#[test]
fn multiple_criteria_rows_are_or_combined() {
    let mut fixture = build();
    fixture.set_text("Sheet1", "E2", "Eng");
    fixture.set_text("Sheet1", "E3", "Sales");
    close(
        number(&fixture, "=DSUM(A1:C5,\"Salary\",E1:E3)"),
        26000.0,
        1e-12,
    );
    close(
        number(&fixture, "=DAVERAGE(A1:C5,\"Salary\",E1:E3)"),
        6500.0,
        1e-12,
    );
}

#[test]
fn blank_criteria_cells_are_ignored_and_blank_row_matches_all() {
    let mut fixture = build();
    fixture.set_text("Sheet1", "E2", "");
    fixture.set_value("Sheet1", "E2", CellValue::Empty);
    close(
        number(&fixture, "=DSUM(A1:C5,\"Salary\",E1:F2)"),
        26000.0,
        1e-12,
    );
    close(
        number(&fixture, "=DCOUNT(A1:C5,\"Salary\",E1:F2)"),
        4.0,
        1e-12,
    );
}

#[test]
fn wildcard_text_criteria() {
    let mut fixture = build();
    fixture.set_text("Sheet1", "E1", "Name");
    fixture.set_text("Sheet1", "E2", "A*");
    close(
        number(&fixture, "=DCOUNTA(A1:C5,\"Name\",E1:E2)"),
        1.0,
        1e-12,
    );
    fixture.set_text("Sheet1", "E2", "?ob");
    close(
        number(&fixture, "=DSUM(A1:C5,\"Salary\",E1:E2)"),
        7000.0,
        1e-12,
    );
}

#[test]
fn dcount_and_dcounta_with_omitted_field() {
    let fixture = build();
    close(number(&fixture, "=DCOUNT(A1:C5,,E1:E2)"), 2.0, 1e-12);
    close(number(&fixture, "=DCOUNTA(A1:C5,,E1:E2)"), 2.0, 1e-12);
    close(
        number(&fixture, "=DCOUNT(A1:C5,\"Name\",E1:E2)"),
        0.0,
        1e-12,
    );
    close(
        number(&fixture, "=DCOUNTA(A1:C5,\"Name\",E1:E2)"),
        2.0,
        1e-12,
    );
    close(
        number(&fixture, "=DCOUNT(A1:C5,\"Salary\",E1:E2)"),
        2.0,
        1e-12,
    );
}

#[test]
fn dproduct_and_variance_family() {
    let fixture = build();
    close(
        number(&fixture, "=DPRODUCT(A1:C5,\"Salary\",E1:E2)"),
        30_000_000.0,
        1e-12,
    );
    // Sales salaries: 5000, 6000
    close(
        number(&fixture, "=DVAR(A1:C5,\"Salary\",E1:E2)"),
        500_000.0,
        1e-9,
    );
    close(
        number(&fixture, "=DSTDEV(A1:C5,\"Salary\",E1:E2)"),
        707.1067811865475,
        1e-9,
    );
    close(
        number(&fixture, "=DVARP(A1:C5,\"Salary\",E1:E2)"),
        250_000.0,
        1e-9,
    );
    close(
        number(&fixture, "=DSTDEVP(A1:C5,\"Salary\",E1:E2)"),
        500.0,
        1e-9,
    );
}

#[test]
fn dget_single_no_match_and_multiple() {
    let mut fixture = build();
    fixture.set_text("Sheet1", "E1", "Salary");
    fixture.set_number("Sheet1", "E2", 5000.0);
    assert_eq!(
        fixture.eval("Sheet1", "=DGET(A1:C5,\"Name\",E1:E2)").value,
        teburu_calc::value::Value::Text("Alice".to_owned())
    );
    fixture.set_text("Sheet1", "E1", "Dept");
    fixture.set_text("Sheet1", "E2", "Eng");
    assert_eq!(
        error(&fixture, "=DGET(A1:C5,\"Name\",E1:E2)"),
        ExcelError::Num
    );
    fixture.set_text("Sheet1", "E2", "NoSuch");
    assert_eq!(
        error(&fixture, "=DGET(A1:C5,\"Name\",E1:E2)"),
        ExcelError::Value
    );
}

#[test]
fn no_records_semantics() {
    let mut fixture = build();
    fixture.set_text("Sheet1", "E2", "NoSuch");
    close(
        number(&fixture, "=DSUM(A1:C5,\"Salary\",E1:E2)"),
        0.0,
        1e-12,
    );
    close(
        number(&fixture, "=DCOUNT(A1:C5,\"Salary\",E1:E2)"),
        0.0,
        1e-12,
    );
    close(
        number(&fixture, "=DMAX(A1:C5,\"Salary\",E1:E2)"),
        0.0,
        1e-12,
    );
    close(
        number(&fixture, "=DMIN(A1:C5,\"Salary\",E1:E2)"),
        0.0,
        1e-12,
    );
    assert_eq!(
        error(&fixture, "=DAVERAGE(A1:C5,\"Salary\",E1:E2)"),
        ExcelError::Div0
    );
    assert_eq!(
        error(&fixture, "=DVAR(A1:C5,\"Salary\",E1:E2)"),
        ExcelError::Div0
    );
}

#[test]
fn invalid_field_or_criteria_header_is_value_error() {
    let mut fixture = build();
    assert_eq!(
        error(&fixture, "=DSUM(A1:C5,\"Missing\",E1:E2)"),
        ExcelError::Value
    );
    assert_eq!(error(&fixture, "=DSUM(A1:C5,0,E1:E2)"), ExcelError::Value);
    assert_eq!(error(&fixture, "=DSUM(A1:C5,4,E1:E2)"), ExcelError::Value);
    assert_eq!(
        error(&fixture, "=DSUM(A1:C5,4294967297,E1:E2)"),
        ExcelError::Value
    );
    fixture.set_text("Sheet1", "E1", "Unknown");
    assert_eq!(
        error(&fixture, "=DSUM(A1:C5,\"Salary\",E1:E2)"),
        ExcelError::Value
    );
}

#[test]
fn error_cells_in_numeric_field_propagate_but_counts_classify() {
    let mut fixture = build();
    fixture.set_value("Sheet1", "C2", CellValue::Error(ExcelError::Div0));
    assert_eq!(
        error(&fixture, "=DSUM(A1:C5,\"Salary\",E1:E2)"),
        ExcelError::Div0
    );
    close(
        number(&fixture, "=DCOUNT(A1:C5,\"Salary\",E1:E2)"),
        1.0,
        1e-12,
    );
    close(
        number(&fixture, "=DCOUNTA(A1:C5,\"Salary\",E1:E2)"),
        2.0,
        1e-12,
    );
}

#[test]
fn error_cell_in_criteria_propagates() {
    let mut fixture = build();
    fixture.set_value("Sheet1", "E2", CellValue::Error(ExcelError::Na));
    assert_eq!(
        error(&fixture, "=DSUM(A1:C5,\"Salary\",E1:E2)"),
        ExcelError::Na
    );
}

#[test]
fn array_and_reference_arguments_both_work() {
    let fixture = Fixture::new(&["Sheet1"]);
    let result = fixture.eval(
        "Sheet1",
        "=DSUM({\"A\",\"B\";\"x\",1;\"y\",2;\"z\",3},\"B\",{\"A\";\"y\"})",
    );
    assert_eq!(result.value, teburu_calc::value::Value::Number(2.0));
}

#[test]
fn date_and_locale_criteria_coercion_is_injected() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_text("Sheet1", "A1", "Label");
    fixture.set_text("Sheet1", "A2", "café");
    fixture.set_text("Sheet1", "A3", "plain");
    fixture.set_number("Sheet1", "B1", 1.0);
    fixture.set_number("Sheet1", "B2", 2.0);
    fixture.set_text("Sheet1", "C1", "Label");
    fixture.set_text("Sheet1", "C2", "CAFÉ");
    close(number(&fixture, "=DSUM(A1:B3,2,C1:C2)"), 2.0, 1e-12);
}
