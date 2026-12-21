#![cfg(feature = "family-all")]

//! Dynamic reference (`INDIRECT`/`OFFSET`) and dynamic dependency tests.

mod common;

use common::Fixture;
use teburu_calc::error::DIAG_CYCLE;
use teburu_calc::value::Value;
use teburu_calc::{
    EngineOptions, Limits, MockEnvironment, evaluate_workbook, evaluate_workbook_with_options,
    workbook_session_builder,
};
use teburu_core::address::CellAddr;
use teburu_core::value::{CellValue, ExcelError};

fn addr(a1: &str) -> CellAddr {
    CellAddr::parse_a1(a1).expect("valid address")
}

fn eval(fixture: &Fixture) -> teburu_calc::WorkbookEvaluation {
    let registry = teburu_functions::builtin_registry();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    evaluate_workbook(&fixture.workbook, &registry, &mut env, &limits).expect("workbook eval")
}

#[test]
fn indirect_resolves_a1_cells_and_ranges() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 7.0);
    fixture.set_number("Sheet1", "A2", 8.0);
    fixture.set_formula("Sheet1", "B1", "=INDIRECT(\"A1\")");
    fixture.set_formula("Sheet1", "B2", "=SUM(INDIRECT(\"A1:A2\"))");
    let out = eval(&fixture);
    let sheet = fixture.sheet_id("Sheet1");
    assert_eq!(
        out.cell_value(&sheet, addr("B1")),
        Some(&Value::Number(7.0))
    );
    assert_eq!(
        out.cell_value(&sheet, addr("B2")),
        Some(&Value::Number(15.0))
    );
}

#[test]
fn indirect_supports_sheet_qualified_text_and_defined_names() {
    let mut fixture = Fixture::new(&["Sheet1", "Data"]);
    fixture.set_number("Data", "C3", 42.0);
    fixture.add_name("TargetCell", "=Data!$C$3");
    fixture.set_formula("Sheet1", "A1", "=INDIRECT(\"Data!C3\")");
    fixture.set_formula("Sheet1", "A2", "=INDIRECT(\"'Data'!C3\")");
    fixture.set_formula("Sheet1", "A3", "=INDIRECT(\"TargetCell\")");
    let out = eval(&fixture);
    let sheet = fixture.sheet_id("Sheet1");
    for cell in ["A1", "A2", "A3"] {
        assert_eq!(
            out.cell_value(&sheet, addr(cell)),
            Some(&Value::Number(42.0)),
            "{cell}"
        );
    }
}

#[test]
fn indirect_invalid_text_and_r1c1_return_ref_errors() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=INDIRECT(\"not a ref\")");
    fixture.set_formula("Sheet1", "A2", "=INDIRECT(\"R1C1\",FALSE)");
    fixture.set_formula("Sheet1", "A3", "=INDIRECT(\"\")");
    fixture.set_formula("Sheet1", "A4", "=INDIRECT(123)");
    let out = eval(&fixture);
    let sheet = fixture.sheet_id("Sheet1");
    for cell in ["A1", "A2", "A3", "A4"] {
        assert_eq!(
            out.cell_value(&sheet, addr(cell)),
            Some(&Value::Error(ExcelError::Ref)),
            "{cell}"
        );
    }
}

#[test]
fn offset_returns_reference_shifting_and_resizing() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    for (cell, value) in [("B2", 1.0), ("B3", 2.0), ("C2", 3.0), ("C3", 4.0)] {
        fixture.set_number("Sheet1", cell, value);
    }
    fixture.set_formula("Sheet1", "A1", "=OFFSET(B2,1,1)");
    fixture.set_formula("Sheet1", "A2", "=SUM(OFFSET(B2,0,0,2,2))");
    fixture.set_formula("Sheet1", "A3", "=OFFSET(B2,0,0,0,1)");
    fixture.set_formula("Sheet1", "A4", "=OFFSET(B2,-5,0)");
    let out = eval(&fixture);
    let sheet = fixture.sheet_id("Sheet1");
    assert_eq!(
        out.cell_value(&sheet, addr("A1")),
        Some(&Value::Number(4.0))
    );
    assert_eq!(
        out.cell_value(&sheet, addr("A2")),
        Some(&Value::Number(10.0))
    );
    assert_eq!(
        out.cell_value(&sheet, addr("A3")),
        Some(&Value::Error(ExcelError::Ref))
    );
    assert_eq!(
        out.cell_value(&sheet, addr("A4")),
        Some(&Value::Error(ExcelError::Ref))
    );
}

#[test]
fn dynamic_dependencies_are_exposed_in_edges_and_trace() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 5.0);
    fixture.set_formula("Sheet1", "B1", "=INDIRECT(\"A1\")*2");
    let out = eval(&fixture);
    let sheet = fixture.sheet_id("Sheet1");
    let key = (sheet.clone(), addr("B1"));
    assert_eq!(
        out.cell_value(&sheet, addr("B1")),
        Some(&Value::Number(10.0))
    );
    assert!(
        out.dynamic_edges
            .iter()
            .any(|edge| edge.dependent == key && edge.function == "INDIRECT")
    );
    let trace = out.trace.cell(&key).expect("trace");
    assert!(trace.dynamic_references.iter().any(|reference| {
        reference.function == "INDIRECT" && reference.bounds.contains(addr("A1"))
    }));
}

#[test]
fn indirect_dependent_recalculates_when_referenced_cell_changes() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_number("Sheet1", "C1", 9.0);
    fixture.set_formula("Sheet1", "B1", "=INDIRECT(\"A1\")");
    fixture.set_formula("Sheet1", "D1", "=INDIRECT(\"C1\")");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let sheet = fixture.sheet_id("Sheet1");
    let mut session = workbook_session_builder(fixture.workbook, registry)
        .with_environment(&mut env)
        .with_limits(&limits)
        .build();
    let first = session.recalculate().expect("recalc");
    assert_eq!(first.value(&sheet, addr("B1")), Some(&Value::Number(1.0)));
    assert_eq!(first.value(&sheet, addr("D1")), Some(&Value::Number(9.0)));
    session
        .set_cell_value(&sheet, addr("A1"), CellValue::Number(4.0))
        .expect("edit");
    let second = session.recalculate().expect("recalc");
    assert_eq!(second.value(&sheet, addr("B1")), Some(&Value::Number(4.0)));
    assert_eq!(second.value(&sheet, addr("D1")), Some(&Value::Number(9.0)));
    assert_eq!(
        second
            .evaluation
            .dynamic_edges_for(&sheet, addr("B1"))
            .len(),
        1
    );
}

#[test]
fn indirect_text_switch_changes_dynamic_target() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_text("Sheet1", "B1", "A1");
    fixture.set_number("Sheet1", "A1", 2.0);
    fixture.set_number("Sheet1", "C1", 5.0);
    fixture.set_formula("Sheet1", "D1", "=INDIRECT(B1)");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let sheet = fixture.sheet_id("Sheet1");
    let mut session = workbook_session_builder(fixture.workbook, registry)
        .with_environment(&mut env)
        .with_limits(&limits)
        .build();
    let first = session.recalculate().expect("recalc");
    assert_eq!(first.value(&sheet, addr("D1")), Some(&Value::Number(2.0)));
    session
        .set_cell_value(&sheet, addr("B1"), CellValue::Text("C1".to_owned()))
        .expect("edit");
    let second = session.recalculate().expect("recalc");
    assert_eq!(second.value(&sheet, addr("D1")), Some(&Value::Number(5.0)));
    let edge = second
        .evaluation
        .dynamic_edges_for(&sheet, addr("D1"))
        .into_iter()
        .next()
        .expect("dynamic edge");
    assert!(edge.bounds.contains(addr("C1")));
}

#[test]
fn offset_incremental_tracks_resized_dynamic_range() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "B1", 1.0);
    fixture.set_number("Sheet1", "B2", 2.0);
    fixture.set_number("Sheet1", "B3", 3.0);
    fixture.set_number("Sheet1", "D1", 3.0);
    fixture.set_formula("Sheet1", "A1", "=SUM(OFFSET(B1,0,0,D1,1))");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let sheet = fixture.sheet_id("Sheet1");
    let mut session = workbook_session_builder(fixture.workbook, registry)
        .with_environment(&mut env)
        .with_limits(&limits)
        .build();
    let first = session.recalculate().expect("recalc");
    assert_eq!(first.value(&sheet, addr("A1")), Some(&Value::Number(6.0)));
    session
        .set_cell_value(&sheet, addr("D1"), CellValue::Number(2.0))
        .expect("edit");
    let second = session.recalculate().expect("recalc");
    assert_eq!(second.value(&sheet, addr("A1")), Some(&Value::Number(3.0)));
    session
        .set_cell_value(&sheet, addr("B2"), CellValue::Number(20.0))
        .expect("edit");
    let third = session.recalculate().expect("recalc");
    assert_eq!(third.value(&sheet, addr("A1")), Some(&Value::Number(21.0)));
}

#[test]
fn indirect_self_reference_is_a_non_iterative_cycle_ref_error() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=INDIRECT(\"A1\")");
    let out = eval(&fixture);
    let sheet = fixture.sheet_id("Sheet1");
    assert_eq!(
        out.cell_value(&sheet, addr("A1")),
        Some(&Value::Error(ExcelError::Ref))
    );
    assert!(out.diagnostics.iter().any(|diag| diag.code == DIAG_CYCLE));
}

#[test]
fn dynamic_pass_limit_emits_diagnostic_and_stays_bounded() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 3.0);
    fixture.set_number("Sheet1", "C1", 1.0);
    fixture.set_formula("Sheet1", "B1", "=INDIRECT(IF(C1=1,\"A1\",\"C1\"))");
    // A dynamic cycle requires a pass beyond the limit.
    fixture.set_formula("Sheet1", "D1", "=INDIRECT(\"D1\")");
    let registry = teburu_functions::builtin_registry();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    let options = EngineOptions::default().with_max_dynamic_passes(0);
    let out = evaluate_workbook_with_options(
        &fixture.workbook,
        &registry,
        &mut env,
        &limits,
        &std::collections::BTreeMap::new(),
        &options,
    )
    .expect("eval");
    let sheet = fixture.sheet_id("Sheet1");
    assert_eq!(
        out.cell_value(&sheet, addr("B1")),
        Some(&Value::Number(3.0))
    );
    assert!(
        out.diagnostics
            .iter()
            .any(|diag| diag.code == teburu_calc::error::DIAG_DYNAMIC_PASS_LIMIT)
    );
}

#[test]
fn indirect_with_overlay_changes_target_value() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_formula("Sheet1", "B1", "=INDIRECT(\"A1\")+1");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let sheet = fixture.sheet_id("Sheet1");
    let mut session = workbook_session_builder(fixture.workbook, registry)
        .with_environment(&mut env)
        .with_limits(&limits)
        .build();
    let _ = session.recalculate().expect("recalc");
    session.set_overlay(sheet.clone(), addr("A1"), Value::Number(9.0));
    let second = session.recalculate().expect("recalc");
    assert_eq!(second.value(&sheet, addr("B1")), Some(&Value::Number(10.0)));
}

#[test]
fn indirect_defined_name_range_and_offset_named_base() {
    let mut fixture = Fixture::new(&["Sheet1", "Data"]);
    fixture.set_number("Data", "A1", 4.0);
    fixture.set_number("Data", "A2", 6.0);
    fixture.set_number("Data", "A3", 8.0);
    fixture.add_name("DataRange", "=Data!$A$1:$A$2");
    fixture.add_name("BaseCell", "=Data!$A$1");
    fixture.set_formula("Sheet1", "A1", "=SUM(INDIRECT(\"DataRange\"))");
    fixture.set_formula("Sheet1", "A2", "=OFFSET(BaseCell,1,0)");
    fixture.set_formula("Sheet1", "A3", "=OFFSET(BaseCell,\"bad\",0)");
    let out = eval(&fixture);
    let sheet = fixture.sheet_id("Sheet1");
    assert_eq!(
        out.cell_value(&sheet, addr("A1")),
        Some(&Value::Number(10.0))
    );
    assert_eq!(
        out.cell_value(&sheet, addr("A2")),
        Some(&Value::Number(6.0))
    );
    assert_eq!(
        out.cell_value(&sheet, addr("A3")),
        Some(&Value::Error(ExcelError::Value))
    );
}
