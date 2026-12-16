#![cfg(feature = "family-all")]

//! Circular-reference and iterative-calculation tests.

mod common;

use common::Fixture;
use teburu_calc::error::{DIAG_CYCLE, DIAG_ITERATIVE_MAX_ITERATIONS, DIAG_ITERATIVE_OSCILLATION};
use teburu_calc::value::Value;
use teburu_calc::{Limits, MockEnvironment, evaluate_workbook};
use teburu_core::address::CellAddr;
use teburu_core::value::{CellValue, ExcelError};
use teburu_core::workbook::{CalcSettings, Workbook};

fn addr(a1: &str) -> CellAddr {
    CellAddr::parse_a1(a1).expect("valid address")
}

fn configure_iterate(workbook: &mut Workbook, iterate: bool, count: u32, delta: f64) {
    workbook.set_calc_settings(
        CalcSettings::new()
            .with_iterate(iterate)
            .with_iterate_count(count)
            .with_iterate_delta(delta),
    );
}

fn eval(fixture: &Fixture) -> teburu_calc::WorkbookEvaluation {
    let registry = teburu_functions::builtin_registry();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    evaluate_workbook(&fixture.workbook, &registry, &mut env, &limits).expect("workbook eval")
}

#[test]
fn iterative_self_reference_converges_to_fixed_point() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    configure_iterate(&mut fixture.workbook, true, 100, 1e-6);
    fixture.set_formula("Sheet1", "A1", "=(A1+10)/2");
    let out = eval(&fixture);
    let sheet = fixture.sheet_id("Sheet1");
    let value = out.cell_value(&sheet, addr("A1")).expect("value");
    let number = value.as_number().expect("number");
    assert!((number - 10.0).abs() < 1e-4, "{number}");
    assert_eq!(out.iterative.len(), 1);
    assert!(out.iterative[0].converged);
    assert!(out.iterative[0].self_reference);
    assert!(!out.iterative[0].oscillating);
    assert!(out.iterative[0].iterations < 100);
    assert!(!out.diagnostics.iter().any(|d| d.code == DIAG_CYCLE));
    assert!(
        out.trace
            .cycles
            .iter()
            .any(|cycle| cycle.iterative && cycle.converged == Some(true))
    );
}

#[test]
fn iterative_multi_node_cycle_converges_deterministically() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    configure_iterate(&mut fixture.workbook, true, 100, 1e-6);
    fixture.set_formula("Sheet1", "A1", "=B1/2+1");
    fixture.set_formula("Sheet1", "B1", "=A1/2+1");
    let first = eval(&fixture);
    let mut env2 = MockEnvironment::default();
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let second =
        evaluate_workbook(&fixture.workbook, &registry, &mut env2, &limits).expect("repeat");
    assert_eq!(first, second);
    let sheet = fixture.sheet_id("Sheet1");
    let a = first
        .cell_value(&sheet, addr("A1"))
        .and_then(Value::as_number)
        .expect("A1");
    let b = first
        .cell_value(&sheet, addr("B1"))
        .and_then(Value::as_number)
        .expect("B1");
    assert!((a - 2.0).abs() < 1e-4, "{a}");
    assert!((b - 2.0).abs() < 1e-4, "{b}");
    assert_eq!(first.iterative.len(), 1);
    assert_eq!(first.iterative[0].members.len(), 2);
    assert!(first.iterative[0].converged);
    assert!(!first.iterative[0].self_reference);
}

#[test]
fn iterative_oscillation_emits_diagnostic_and_stops_bounded() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    configure_iterate(&mut fixture.workbook, true, 50, 1e-9);
    fixture.set_formula("Sheet1", "A1", "=1-A1");
    let out = eval(&fixture);
    let sheet = fixture.sheet_id("Sheet1");
    assert!(matches!(
        out.cell_value(&sheet, addr("A1")),
        Some(Value::Number(_))
    ));
    assert_eq!(out.iterative.len(), 1);
    assert!(out.iterative[0].oscillating);
    assert!(!out.iterative[0].converged);
    assert!(out.iterative[0].iterations < 50);
    assert!(
        out.diagnostics
            .iter()
            .any(|d| d.code == DIAG_ITERATIVE_OSCILLATION)
    );
}

#[test]
fn iterative_max_iterations_emits_diagnostic_without_error_value() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    configure_iterate(&mut fixture.workbook, true, 3, 1e-9);
    fixture.set_formula("Sheet1", "A1", "=A1+1");
    let out = eval(&fixture);
    let sheet = fixture.sheet_id("Sheet1");
    assert_eq!(
        out.cell_value(&sheet, addr("A1")),
        Some(&Value::Number(3.0))
    );
    assert_eq!(out.iterative[0].iterations, 3);
    assert!(!out.iterative[0].converged);
    assert!(!out.iterative[0].oscillating);
    assert!(
        out.diagnostics
            .iter()
            .any(|d| d.code == DIAG_ITERATIVE_MAX_ITERATIONS)
    );
}

#[test]
fn settings_disabled_preserve_non_iterative_cycle_behavior() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    configure_iterate(&mut fixture.workbook, false, 100, 1e-6);
    fixture.set_formula("Sheet1", "A1", "=A1+1");
    fixture.set_formula("Sheet1", "B1", "=A1+1");
    let out = eval(&fixture);
    let sheet = fixture.sheet_id("Sheet1");
    assert_eq!(
        out.cell_value(&sheet, addr("A1")),
        Some(&Value::Error(ExcelError::Ref))
    );
    assert_eq!(
        out.cell_value(&sheet, addr("B1")),
        Some(&Value::Error(ExcelError::Ref))
    );
    assert!(out.iterative.is_empty());
    assert!(out.diagnostics.iter().any(|d| d.code == DIAG_CYCLE));
    assert!(out.trace.cycles.iter().any(|cycle| !cycle.iterative));
}

#[test]
fn iterative_cycle_dependents_use_converged_values() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    configure_iterate(&mut fixture.workbook, true, 100, 1e-6);
    fixture.set_formula("Sheet1", "A1", "=(A1+8)/2");
    fixture.set_formula("Sheet1", "B1", "=A1*2");
    let out = eval(&fixture);
    let sheet = fixture.sheet_id("Sheet1");
    let a = out
        .cell_value(&sheet, addr("A1"))
        .and_then(Value::as_number)
        .expect("A1");
    let b = out
        .cell_value(&sheet, addr("B1"))
        .and_then(Value::as_number)
        .expect("B1");
    assert!((a - 8.0).abs() < 1e-3, "{a}");
    assert!((b - 16.0).abs() < 1e-2, "{b}");
}

#[test]
fn iterative_incremental_edit_matches_full_recalculation() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    configure_iterate(&mut fixture.workbook, true, 100, 1e-6);
    fixture.set_number("Sheet1", "B1", 10.0);
    fixture.set_formula("Sheet1", "A1", "=(A1+B1)/2");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let sheet = fixture.sheet_id("Sheet1");
    let mut session = teburu_calc::workbook_session_builder(fixture.workbook, registry)
        .with_environment(&mut env)
        .with_limits(&limits)
        .build();
    let first = session.recalculate().expect("recalc");
    assert!(
        (first
            .value(&sheet, addr("A1"))
            .and_then(Value::as_number)
            .unwrap()
            - 10.0)
            .abs()
            < 1e-3
    );
    session
        .set_cell_value(&sheet, addr("B1"), CellValue::Number(20.0))
        .expect("edit");
    let incremental = session.recalculate().expect("recalc");
    let full = session.recalculate_full().expect("full");
    assert_eq!(incremental.evaluation.values, full.evaluation.values);
    assert_eq!(
        incremental.evaluation.diagnostics,
        full.evaluation.diagnostics
    );
    assert!(
        (incremental
            .value(&sheet, addr("A1"))
            .and_then(Value::as_number)
            .unwrap()
            - 20.0)
            .abs()
            < 1e-3
    );
}

#[test]
fn iterative_dynamic_self_reference_converges_after_edge_discovery() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    configure_iterate(&mut fixture.workbook, true, 100, 1e-6);
    fixture.set_formula("Sheet1", "A1", "=(INDIRECT(\"A1\")+6)/2");
    let out = eval(&fixture);
    let sheet = fixture.sheet_id("Sheet1");
    let value = out
        .cell_value(&sheet, addr("A1"))
        .and_then(Value::as_number)
        .expect("A1");
    assert!((value - 6.0).abs() < 1e-3, "{value}");
    assert!(out.iterative.iter().any(|report| report.converged));
}

#[test]
fn iterative_cycle_with_opaque_member_does_not_panic() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    configure_iterate(&mut fixture.workbook, true, 10, 1e-6);
    let sheet_id = fixture.sheet_id("Sheet1");
    fixture.set_formula("Sheet1", "A1", "=SUM(");
    fixture.set_formula("Sheet1", "B1", "=A1+1");
    let out = eval(&fixture);
    assert_eq!(
        out.cell_value(&sheet_id, addr("B1")),
        Some(&Value::Error(ExcelError::Value))
    );
}
