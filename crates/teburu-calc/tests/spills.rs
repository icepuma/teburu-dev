//! Dynamic-array spill integration tests.

mod common;

use common::Fixture;
use teburu_calc::error::{DIAG_SPILL_LIMIT, DIAG_SPILL_OBSTRUCTED};
use teburu_calc::spill::SpillStatus;
use teburu_calc::value::Value;
use teburu_calc::{EngineOptions, FunctionRegistry, Limits, MockEnvironment, evaluate_workbook};
use teburu_core::address::CellAddr;
use teburu_core::value::{CellValue, ExcelError};

fn addr(a1: &str) -> CellAddr {
    CellAddr::parse_a1(a1).expect("valid address")
}

fn eval(fixture: &Fixture) -> teburu_calc::WorkbookEvaluation {
    let registry = FunctionRegistry::with_builtins();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    evaluate_workbook(&fixture.workbook, &registry, &mut env, &limits).expect("workbook eval")
}

#[test]
fn sequence_spills_into_children_and_records_ownership() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=SEQUENCE(3,2,1,1)");
    let result = eval(&fixture);
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    let sheet = fixture.sheet_id("Sheet1");
    assert_eq!(
        result.cell_value(&sheet, addr("A1")),
        Some(&Value::Number(1.0))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("B1")),
        Some(&Value::Number(2.0))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("A2")),
        Some(&Value::Number(3.0))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("B3")),
        Some(&Value::Number(6.0))
    );
    assert_eq!(result.len(), 6);
    let info = result.spill_info(&sheet, addr("A1")).expect("spill info");
    assert_eq!(info.status, SpillStatus::Spilled);
    assert_eq!((info.rows, info.cols), (3, 2));
    assert_eq!(
        result.spill_owner(&sheet, addr("B2")),
        Some(&(sheet.clone(), addr("A1")))
    );
    assert_eq!(result.spill_range(&sheet, addr("A1")), Some(info.bounds));
    assert_eq!(
        result.trace.cells[&(sheet, addr("A1"))].spill_range,
        Some(info.bounds)
    );
}

#[test]
fn obstructed_spill_yields_spill_error_and_diagnostic() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A2", 99.0);
    fixture.set_formula("Sheet1", "A1", "=SEQUENCE(3)");
    let result = eval(&fixture);
    let sheet = fixture.sheet_id("Sheet1");
    assert_eq!(
        result.cell_value(&sheet, addr("A1")),
        Some(&Value::Error(ExcelError::Spill))
    );
    assert_eq!(result.cell_value(&sheet, addr("A2")), None);
    let info = result.spill_info(&sheet, addr("A1")).expect("info");
    assert_eq!(info.status, SpillStatus::Obstructed);
    assert_eq!(info.obstructed_by, Some(addr("A2")));
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diag| diag.code == DIAG_SPILL_OBSTRUCTED)
    );
}

#[test]
fn spill_range_reference_reads_children_in_aggregations_and_formulas() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=SEQUENCE(3,1,10,10)");
    fixture.set_formula("Sheet1", "C1", "=SUM(A1#)");
    fixture.set_formula("Sheet1", "C2", "=A3");
    fixture.set_formula("Sheet1", "D1", "=A1#");
    let result = eval(&fixture);
    let sheet = fixture.sheet_id("Sheet1");
    assert_eq!(
        result.cell_value(&sheet, addr("C1")),
        Some(&Value::Number(60.0))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("C2")),
        Some(&Value::Number(30.0))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("D1")),
        Some(&Value::Number(10.0))
    );
    assert_eq!(
        result.cell_value(&sheet, addr("D3")),
        Some(&Value::Number(30.0))
    );
}

#[test]
fn spill_range_on_scalar_returns_ref_error() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 5.0);
    fixture.set_formula("Sheet1", "B1", "=A1#");
    let result = eval(&fixture);
    let sheet = fixture.sheet_id("Sheet1");
    assert_eq!(
        result.cell_value(&sheet, addr("B1")),
        Some(&Value::Error(ExcelError::Ref))
    );
}

#[test]
fn spill_cleanup_on_recalculation_removes_stale_children() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "B1", 3.0);
    fixture.set_formula("Sheet1", "A1", "=SEQUENCE(B1)");
    fixture.set_formula("Sheet1", "C1", "=SUM(A1#)");
    let registry = FunctionRegistry::with_builtins();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let sheet = fixture.sheet_id("Sheet1");
    let mut session = teburu_calc::workbook_session_builder(fixture.workbook.clone())
        .with_registry(&registry)
        .with_environment(&mut env)
        .with_limits(&limits)
        .with_options(EngineOptions::default())
        .build();
    let first = session.recalculate().expect("recalc");
    assert_eq!(first.value(&sheet, addr("A3")), Some(&Value::Number(3.0)));
    assert_eq!(first.value(&sheet, addr("C1")), Some(&Value::Number(6.0)));
    session
        .set_cell_value(&sheet, addr("B1"), CellValue::Number(1.0))
        .expect("edit");
    let second = session.recalculate().expect("recalc");
    assert_eq!(second.value(&sheet, addr("A1")), Some(&Value::Number(1.0)));
    assert_eq!(second.value(&sheet, addr("A2")), None);
    assert_eq!(second.value(&sheet, addr("A3")), None);
    assert_eq!(second.value(&sheet, addr("C1")), Some(&Value::Number(1.0)));
    assert_eq!(second.evaluation.spill_owner(&sheet, addr("A2")), None);
}

#[test]
fn spill_budget_blocks_large_spill_with_diagnostic() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=SEQUENCE(5,1)");
    let registry = FunctionRegistry::with_builtins();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    let options = EngineOptions::default().with_max_spill_cells(2);
    let sheet = fixture.sheet_id("Sheet1");
    let out = teburu_calc::evaluate_workbook_with_options(
        &fixture.workbook,
        &registry,
        &mut env,
        &limits,
        &std::collections::BTreeMap::new(),
        &options,
    )
    .expect("eval");
    assert_eq!(
        out.values.get(&(sheet.clone(), addr("A1"))),
        Some(&Value::Error(ExcelError::Spill))
    );
    assert!(out.diagnostics.iter().any(|d| d.code == DIAG_SPILL_LIMIT));
}

#[test]
fn spill_chain_stabilizes_and_clear_anchor_removes_owned_children() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=SEQUENCE(3)");
    fixture.set_formula("Sheet1", "B1", "=A1#");
    fixture.set_formula("Sheet1", "D1", "=SUM(B1#)");
    let registry = FunctionRegistry::with_builtins();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let sheet = fixture.sheet_id("Sheet1");
    let mut session = teburu_calc::workbook_session_builder(fixture.workbook)
        .with_registry(&registry)
        .with_environment(&mut env)
        .with_limits(&limits)
        .build();
    let first = session.recalculate().expect("recalc");
    assert_eq!(first.value(&sheet, addr("A3")), Some(&Value::Number(3.0)));
    assert_eq!(first.value(&sheet, addr("B3")), Some(&Value::Number(3.0)));
    assert_eq!(first.value(&sheet, addr("D1")), Some(&Value::Number(6.0)));
    assert_eq!(first.evaluation.spills.len(), 2);
    assert!(first.evaluation.trace.passes >= 2);
    session
        .clear_cell(&sheet, addr("A1"))
        .expect("clear anchor");
    let cleared = session.recalculate().expect("recalc");
    for stale in ["A1", "A2", "A3", "B2", "B3"] {
        assert_eq!(cleared.value(&sheet, addr(stale)), None, "{stale}");
    }
    assert_eq!(
        cleared.value(&sheet, addr("B1")),
        Some(&Value::Error(ExcelError::Ref))
    );
    assert!(cleared.evaluation.spills.is_empty());
    let full = session.recalculate_full().expect("full");
    assert_eq!(cleared.evaluation.values, full.evaluation.values);
    assert_eq!(cleared.evaluation.diagnostics, full.evaluation.diagnostics);
}

#[test]
fn spill_off_sheet_reports_spill_error() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "XFD1", "=SEQUENCE(1,2)");
    let result = eval(&fixture);
    let sheet = fixture.sheet_id("Sheet1");
    assert_eq!(
        result.cell_value(&sheet, addr("XFD1")),
        Some(&Value::Error(ExcelError::Spill))
    );
    let info = result.spill_info(&sheet, addr("XFD1")).expect("info");
    assert_eq!(info.status, SpillStatus::Obstructed);
    assert_eq!((info.rows, info.cols), (1, 2));
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == DIAG_SPILL_OBSTRUCTED)
    );
}

#[test]
fn legacy_array_formula_context_is_not_spilled() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_array_formula("Sheet1", "A1", "=SEQUENCE(2)", "A1:A2");
    let result = eval(&fixture);
    let sheet = fixture.sheet_id("Sheet1");
    assert!(matches!(
        result.cell_value(&sheet, addr("A1")),
        Some(Value::Array(_))
    ));
    assert!(result.spills.is_empty());
    assert_eq!(result.cell_value(&sheet, addr("A2")), None);
}

#[test]
fn workbook_evaluator_evaluate_cell_sees_spill_anchor_children_and_options() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=SEQUENCE(2,2,1,1)");
    fixture.set_formula("Sheet1", "D1", "=SUM(A1#)");
    let registry = FunctionRegistry::with_builtins();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let sheet = fixture.sheet_id("Sheet1");
    let mut evaluator =
        teburu_calc::WorkbookEvaluator::new(&fixture.workbook, &registry, &mut env, &limits);
    assert_eq!(
        evaluator
            .evaluate_cell(&sheet, addr("B2"))
            .expect("child")
            .value,
        Value::Number(4.0)
    );
    assert_eq!(
        evaluator
            .evaluate_cell(&sheet, addr("D1"))
            .expect("sum")
            .value,
        Value::Number(10.0)
    );
    let mut env2 = MockEnvironment::default();
    let low = EngineOptions::default().with_max_spill_cells(1);
    let mut limited =
        teburu_calc::WorkbookEvaluator::new(&fixture.workbook, &registry, &mut env2, &limits)
            .with_options(low);
    let limited_cell = limited.evaluate_cell(&sheet, addr("A1")).expect("limited");
    assert_eq!(limited_cell.value, Value::Error(ExcelError::Spill));
    assert!(
        limited_cell
            .diagnostics
            .iter()
            .any(|d| d.code == DIAG_SPILL_LIMIT)
    );
}

#[test]
fn trim_reference_includes_spill_children_and_preserves_blank_edges() {
    let mut f = Fixture::new(&["Sheet1"]);
    f.set_formula("Sheet1", "B2", "=SEQUENCE(3,2)");
    f.set_formula("Sheet1", "G1", "=ROWS(A1.:.E9)");
    f.set_formula("Sheet1", "G2", "=COLUMNS(A1.:.E9)");
    f.set_formula("Sheet1", "G3", "=SUM(A1.:.E9)");
    let result = eval(&f);
    let sheet = f.sheet_id("Sheet1");
    for (address, expected) in [("G1", 3.0), ("G2", 2.0), ("G3", 21.0)] {
        assert_eq!(
            result.cell_value(&sheet, addr(address)),
            Some(&Value::Number(expected)),
            "{address}"
        );
    }
}
