#![cfg(feature = "family-all")]

//! Incremental calculation engine, dependency graph, scheduler, tracing, and
//! determinism tests.

mod common;

use std::collections::BTreeMap;

use common::Fixture;
use teburu_calc::error::{DIAG_SPILL_OBSTRUCTED, DIAG_STABILIZATION_LIMIT};
use teburu_calc::value::Value;
use teburu_calc::{
    CellEdit, EngineOptions, FunctionRegistry, Limits, MockEnvironment, WorkbookSession,
    build_calc_graph, evaluate_workbook, evaluate_workbook_with_options, workbook_session_builder,
};
use teburu_core::address::CellAddr;
use teburu_core::ids::SheetId;
use teburu_core::value::{CellValue, ExcelError};

fn addr(a1: &str) -> CellAddr {
    CellAddr::parse_a1(a1).expect("valid address")
}

fn session_fixture<'a>(
    workbook: teburu_core::workbook::Workbook,
    registry: &'a FunctionRegistry,
    environment: &'a mut MockEnvironment,
    limits: &Limits,
) -> WorkbookSession<'a> {
    workbook_session_builder(workbook, registry.clone())
        .with_environment(environment)
        .with_limits(limits)
        .build()
}

fn eval_full(fixture: &Fixture) -> teburu_calc::WorkbookEvaluation {
    let registry = teburu_functions::builtin_registry();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    evaluate_workbook(&fixture.workbook, &registry, &mut env, &limits).expect("eval")
}

#[test]
fn incremental_chain_matches_full_and_only_evaluates_dirty_nodes() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_formula("Sheet1", "B1", "=A1*2");
    fixture.set_formula("Sheet1", "C1", "=B1+1");
    fixture.set_formula("Sheet1", "D1", "=100+C1");
    fixture.set_formula("Sheet1", "E1", "=500");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let sheet = fixture.sheet_id("Sheet1");
    let mut session = session_fixture(fixture.workbook, &registry, &mut env, &limits);
    assert_eq!(session.revision(), 0);
    assert_eq!(session.epoch(), 0);
    let first = session.recalculate().expect("initial");
    assert_eq!(first.value(&sheet, addr("D1")), Some(&Value::Number(103.0)));
    assert_eq!(session.epoch(), 1);
    session
        .set_cell_value(&sheet, addr("A1"), CellValue::Number(5.0))
        .expect("edit");
    assert_eq!(session.revision(), 1);
    let incremental = session.recalculate().expect("incremental");
    assert!(!incremental.full);
    assert_eq!(
        incremental.value(&sheet, addr("B1")),
        Some(&Value::Number(10.0))
    );
    assert_eq!(
        incremental.value(&sheet, addr("C1")),
        Some(&Value::Number(11.0))
    );
    assert_eq!(
        incremental.value(&sheet, addr("D1")),
        Some(&Value::Number(111.0))
    );
    assert_eq!(
        incremental.value(&sheet, addr("E1")),
        Some(&Value::Number(500.0))
    );
    assert!(
        incremental.evaluated_cells <= 3,
        "evaluated {}",
        incremental.evaluated_cells
    );
    assert_eq!(incremental.epoch, 2);
    let full = session.recalculate_full().expect("full");
    assert_eq!(incremental.evaluation.values, full.evaluation.values);
    assert_eq!(
        incremental.evaluation.diagnostics,
        full.evaluation.diagnostics
    );
    assert_eq!(incremental.evaluation.spills, full.evaluation.spills);
}

#[test]
fn incremental_formula_edits_and_clear_match_full() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 2.0);
    fixture.set_formula("Sheet1", "B1", "=A1+1");
    fixture.set_formula("Sheet1", "C1", "=B1*2");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let sheet = fixture.sheet_id("Sheet1");
    let mut session = session_fixture(fixture.workbook, &registry, &mut env, &limits);
    let _ = session.recalculate().expect("initial");
    session
        .set_cell_formula(&sheet, addr("B1"), "=A1*10")
        .expect("formula edit");
    let changed = session.recalculate().expect("recalc");
    assert_eq!(
        changed.value(&sheet, addr("B1")),
        Some(&Value::Number(20.0))
    );
    assert_eq!(
        changed.value(&sheet, addr("C1")),
        Some(&Value::Number(40.0))
    );
    let full = session.recalculate_full().expect("full");
    assert_eq!(changed.evaluation.values, full.evaluation.values);
    session.clear_cell(&sheet, addr("B1")).expect("clear");
    let cleared = session.recalculate().expect("recalc");
    assert_eq!(cleared.value(&sheet, addr("B1")), None);
    assert_eq!(cleared.value(&sheet, addr("C1")), Some(&Value::Number(0.0)));
    session
        .set_cell_formula(&sheet, addr("D1"), "=SUM(A1:B1)")
        .expect("add formula");
    let added = session.recalculate().expect("recalc");
    assert_eq!(added.value(&sheet, addr("D1")), Some(&Value::Number(2.0)));
}

#[test]
fn incremental_overlay_changes_and_reset_match_full() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_formula("Sheet1", "B1", "=A1+10");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let sheet = fixture.sheet_id("Sheet1");
    let mut session = session_fixture(fixture.workbook, &registry, &mut env, &limits);
    let _ = session.recalculate().expect("initial");
    session.set_overlay(sheet.clone(), addr("A1"), Value::Number(5.0));
    assert!(session.has_overlays());
    let overlaid = session.recalculate().expect("recalc");
    assert_eq!(
        overlaid.value(&sheet, addr("B1")),
        Some(&Value::Number(15.0))
    );
    assert_eq!(
        overlaid.value(&sheet, addr("A1")),
        None,
        "overlays are not formula cells"
    );
    session.clear_overlays();
    let reset = session.recalculate().expect("recalc");
    assert_eq!(reset.value(&sheet, addr("B1")), Some(&Value::Number(11.0)));
    let full = session.recalculate_full().expect("full");
    assert_eq!(reset.evaluation.values, full.evaluation.values);
}

#[test]
fn apply_edits_batch_is_atomic_and_validates_sheets() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let sheet = fixture.sheet_id("Sheet1");
    let bad_sheet = SheetId::derive(&[b"missing-sheet"]);
    let mut session = session_fixture(fixture.workbook, &registry, &mut env, &limits);
    let error = session
        .apply_edits([
            CellEdit::set_value(sheet.clone(), addr("A1"), CellValue::Number(7.0)),
            CellEdit::set_value(bad_sheet, addr("A1"), CellValue::Number(9.0)),
        ])
        .expect_err("missing sheet");
    assert_eq!(
        error,
        teburu_calc::EngineError::SheetNotFound(SheetId::derive(&[b"missing-sheet"]))
    );
    assert_eq!(session.revision(), 0);
    assert_eq!(
        session
            .workbook()
            .sheet(&sheet)
            .and_then(|sheet| sheet.cell(addr("A1")))
            .and_then(|cell| cell.value()),
        Some(&CellValue::Number(1.0))
    );
    session
        .apply_edits([
            CellEdit::set_value(sheet.clone(), addr("A1"), CellValue::Number(3.0)),
            CellEdit::set_formula(sheet.clone(), addr("B1"), "=A1*2"),
            CellEdit::set_value(sheet.clone(), addr("C1"), CellValue::Number(4.0)),
        ])
        .expect("batch");
    assert_eq!(session.revision(), 1);
    let result = session.recalculate().expect("recalc");
    assert_eq!(result.value(&sheet, addr("B1")), Some(&Value::Number(6.0)));
}

#[test]
fn schedule_is_deterministic_and_insertion_order_independent() {
    let mut fixture_a = Fixture::new(&["Sheet1", "Sheet2"]);
    fixture_a.set_number("Sheet1", "A1", 2.0);
    fixture_a.set_number("Sheet2", "A1", 3.0);
    fixture_a.set_formula("Sheet1", "B1", "=A1*2");
    fixture_a.set_formula("Sheet1", "C1", "=B1+Sheet2!B1");
    fixture_a.set_formula("Sheet2", "B1", "=Sheet2!A1+1");
    fixture_a.set_formula("Sheet1", "D1", "=C1+1");

    let mut fixture_b = Fixture::new(&["Sheet1", "Sheet2"]);
    fixture_b.set_number("Sheet1", "A1", 2.0);
    fixture_b.set_number("Sheet2", "A1", 3.0);
    fixture_b.set_formula("Sheet2", "B1", "=Sheet2!A1+1");
    fixture_b.set_formula("Sheet1", "D1", "=C1+1");
    fixture_b.set_formula("Sheet1", "B1", "=A1*2");
    fixture_b.set_formula("Sheet1", "C1", "=B1+Sheet2!B1");

    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let options = teburu_calc::BindOptions::default();
    let bound_a = teburu_calc::bind_workbook(&fixture_a.workbook, &options);
    let bound_b = teburu_calc::bind_workbook(&fixture_b.workbook, &options);
    let graph_a = build_calc_graph(&fixture_a.workbook, &bound_a);
    let graph_b = build_calc_graph(&fixture_b.workbook, &bound_b);
    let schedule_a = graph_a.schedule();
    let schedule_b = graph_b.schedule();
    assert_eq!(schedule_a, schedule_b);
    let keys_a: Vec<_> = schedule_a
        .order
        .iter()
        .map(|id| graph_a.node_key(*id).expect("key"))
        .collect();
    let keys_b: Vec<_> = schedule_b
        .order
        .iter()
        .map(|id| graph_b.node_key(*id).expect("key"))
        .collect();
    assert_eq!(keys_a, keys_b);
    // Topological order respects dependencies: B1 before C1 before D1.
    let sheet1 = fixture_a.sheet_id("Sheet1");
    let sheet2 = fixture_a.sheet_id("Sheet2");
    let position = |sheet: &SheetId, cell: &str| {
        keys_a
            .iter()
            .position(|(s, a)| s == sheet && *a == addr(cell))
            .expect("node")
    };
    assert!(position(&sheet1, "B1") < position(&sheet1, "C1"));
    assert!(position(&sheet1, "C1") < position(&sheet1, "D1"));
    assert!(position(&sheet2, "B1") < position(&sheet1, "C1"));

    let mut env_a = MockEnvironment::default();
    let mut env_b = MockEnvironment::default();
    let eval_a =
        evaluate_workbook(&fixture_a.workbook, &registry, &mut env_a, &limits).expect("eval a");
    let eval_b =
        evaluate_workbook(&fixture_b.workbook, &registry, &mut env_b, &limits).expect("eval b");
    assert_eq!(eval_a.values, eval_b.values);
    assert_eq!(eval_a.diagnostics, eval_b.diagnostics);
}

#[test]
fn graph_range_indexes_respond_to_cells_ranges_and_cycles() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_formula("Sheet1", "B1", "=SUM(A1:A5)");
    fixture.set_formula("Sheet1", "C1", "=SUM(A:A)");
    fixture.set_formula("Sheet1", "D1", "=B1+1");
    fixture.set_formula("Sheet1", "E1", "=E1+1");
    let options = teburu_calc::BindOptions::default();
    let bound = teburu_calc::bind_workbook(&fixture.workbook, &options);
    let graph = build_calc_graph(&fixture.workbook, &bound);
    let sheet = fixture.sheet_id("Sheet1");
    let dependents_a3 = graph.dependents_of_cell(&sheet, addr("A3"));
    assert!(dependents_a3.contains(&(sheet.clone(), addr("B1"))));
    assert!(dependents_a3.contains(&(sheet.clone(), addr("C1"))));
    let dependents_b1 = graph.dependents_of_cell(&sheet, addr("B1"));
    assert!(dependents_b1.contains(&(sheet.clone(), addr("D1"))));
    let schedule = graph.schedule();
    assert_eq!(schedule.cycles.len(), 1);
    assert_eq!(schedule.cycles[0].members.len(), 1);
    assert!(schedule.cycles[0].self_loop);
    let e_id = graph.node_id(&sheet, addr("E1")).expect("E1");
    assert!(schedule.is_cyclic(e_id));
}

#[test]
fn multi_node_scc_is_detected_and_scheduled_as_group() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=B1+1");
    fixture.set_formula("Sheet1", "B1", "=A1+1");
    fixture.set_formula("Sheet1", "C1", "=A1+1");
    let options = teburu_calc::BindOptions::default();
    let bound = teburu_calc::bind_workbook(&fixture.workbook, &options);
    let graph = build_calc_graph(&fixture.workbook, &bound);
    let schedule = graph.schedule();
    assert_eq!(schedule.cycles.len(), 1);
    assert!(schedule.cycles[0].is_multi_node());
    let group = schedule
        .groups
        .iter()
        .find(|group| group.cyclic)
        .expect("cyclic group");
    assert_eq!(group.nodes.len(), 2);
    let c_id = graph
        .node_id(&fixture.sheet_id("Sheet1"), addr("C1"))
        .expect("C1");
    assert!(!schedule.is_cyclic(c_id));
}

#[test]
fn trace_caps_bound_cells_and_disable_tracing() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_number("Sheet1", "A2", 2.0);
    fixture.set_number("Sheet1", "A3", 3.0);
    fixture.set_formula("Sheet1", "B1", "=A1+A2+A3");
    fixture.set_formula("Sheet1", "B2", "=B1*2");
    fixture.set_formula("Sheet1", "B3", "=B2+1");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let sheet = fixture.sheet_id("Sheet1");
    let options = EngineOptions::default().with_max_trace_entries(1);
    let out = evaluate_workbook_with_options(
        &fixture.workbook,
        &registry,
        &mut env,
        &limits,
        &BTreeMap::new(),
        &options,
    )
    .expect("eval");
    assert!(out.trace.cells.len() <= 1);
    assert!(out.trace.truncated);
    let key = (sheet.clone(), addr("B1"));
    let _ = out.trace.cell(&key);

    let disabled = EngineOptions::default().with_tracing(false);
    let mut env2 = MockEnvironment::default();
    let out2 = evaluate_workbook_with_options(
        &fixture.workbook,
        &registry,
        &mut env2,
        &limits,
        &BTreeMap::new(),
        &disabled,
    )
    .expect("eval");
    assert!(out2.trace.is_empty());
    assert!(!out2.trace.truncated);
    assert_eq!(out2.values, out.values);
}

#[test]
fn trace_records_precedents_spills_and_cycles() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_number("Sheet1", "A2", 2.0);
    fixture.set_formula("Sheet1", "B1", "=SUM(A1:A2)");
    fixture.set_formula("Sheet1", "C1", "=SEQUENCE(2)");
    fixture.set_formula("Sheet1", "D1", "=SUM(C1#)");
    fixture.set_formula("Sheet1", "E1", "=E1+1");
    let out = eval_full(&fixture);
    let sheet = fixture.sheet_id("Sheet1");
    let b1 = out
        .trace
        .cell(&(sheet.clone(), addr("B1")))
        .expect("B1 trace");
    assert!(
        b1.precedents
            .iter()
            .any(|precedent| precedent.bounds.contains(addr("A1")))
    );
    let d1 = out
        .trace
        .cell(&(sheet.clone(), addr("D1")))
        .expect("D1 trace");
    assert!(d1.spill_references.contains(&(sheet.clone(), addr("C1"))));
    let c1_trace = out
        .trace
        .cell(&(sheet.clone(), addr("C1")))
        .expect("C1 trace");
    assert!(c1_trace.spill_range.is_some());
    assert!(
        out.trace
            .cycles
            .iter()
            .any(|cycle| cycle.members.contains(&(sheet.clone(), addr("E1"))))
    );
    assert!(
        out.trace
            .cell(&(sheet, addr("E1")))
            .is_some_and(|trace| trace.cycle)
    );
}

#[test]
fn stabilization_pass_limit_emits_diagnostic() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=SEQUENCE(2)");
    fixture.set_formula("Sheet1", "C1", "=SUM(A1#)");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let options = EngineOptions::default().with_max_stabilization_passes(0);
    let out = evaluate_workbook_with_options(
        &fixture.workbook,
        &registry,
        &mut env,
        &limits,
        &BTreeMap::new(),
        &options,
    )
    .expect("eval");
    assert!(
        out.diagnostics
            .iter()
            .any(|diag| diag.code == DIAG_STABILIZATION_LIMIT)
    );
    let sheet = fixture.sheet_id("Sheet1");
    assert!(out.spill_info(&sheet, addr("A1")).is_some());
}

#[test]
fn volatile_nodes_recalculate_each_pass_and_pull_dependents() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=RAND()");
    fixture.set_formula("Sheet1", "B1", "=A1+1");
    fixture.set_formula("Sheet1", "C1", "=40+2");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default().with_seed(7);
    let sheet = fixture.sheet_id("Sheet1");
    let mut session = session_fixture(fixture.workbook, &registry, &mut env, &limits);
    let first = session.recalculate().expect("first");
    let first_a = first
        .value(&sheet, addr("A1"))
        .and_then(Value::as_number)
        .expect("A1");
    let second = session.recalculate().expect("second");
    let second_a = second
        .value(&sheet, addr("A1"))
        .and_then(Value::as_number)
        .expect("A1");
    assert_ne!(first_a, second_a);
    let second_b = second
        .value(&sheet, addr("B1"))
        .and_then(Value::as_number)
        .expect("B1");
    assert_eq!(second_b, second_a + 1.0);
    assert_eq!(second.value(&sheet, addr("C1")), Some(&Value::Number(42.0)));
    assert!(second.evaluated_cells >= 1);
}

#[test]
fn incremental_spill_and_overlay_obstruction_match_full() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "B1", 3.0);
    fixture.set_formula("Sheet1", "A1", "=SEQUENCE(B1)");
    fixture.set_formula("Sheet1", "D1", "=SUM(A1#)");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let sheet = fixture.sheet_id("Sheet1");
    let mut session = session_fixture(fixture.workbook, &registry, &mut env, &limits);
    let first = session.recalculate().expect("first");
    assert_eq!(first.value(&sheet, addr("D1")), Some(&Value::Number(6.0)));
    session
        .set_cell_value(&sheet, addr("B1"), CellValue::Number(2.0))
        .expect("edit");
    let resized = session.recalculate().expect("resize");
    assert_eq!(resized.value(&sheet, addr("A2")), Some(&Value::Number(2.0)));
    assert_eq!(resized.value(&sheet, addr("A3")), None);
    assert_eq!(resized.value(&sheet, addr("D1")), Some(&Value::Number(3.0)));
    let full = session.recalculate_full().expect("full");
    assert_eq!(resized.evaluation.values, full.evaluation.values);

    session.set_overlay(sheet.clone(), addr("A2"), Value::Number(99.0));
    let obstructed = session.recalculate().expect("obstructed");
    assert_eq!(
        obstructed.value(&sheet, addr("A1")),
        Some(&Value::Error(ExcelError::Spill))
    );
    assert!(
        obstructed
            .diagnostics
            .iter()
            .any(|d| d.code == DIAG_SPILL_OBSTRUCTED)
    );
    let full_obstructed = session.recalculate_full().expect("full obstructed");
    assert_eq!(
        obstructed.evaluation.values,
        full_obstructed.evaluation.values
    );
    session.clear_overlays();
    let restored = session.recalculate().expect("restored");
    assert_eq!(
        restored.value(&sheet, addr("A1")),
        Some(&Value::Number(1.0))
    );
    assert_eq!(
        restored.value(&sheet, addr("D1")),
        Some(&Value::Number(3.0))
    );
}

#[test]
fn editing_spill_child_obstructs_and_updates_dependents() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=SEQUENCE(2)");
    fixture.set_formula("Sheet1", "C1", "=A2*10");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let sheet = fixture.sheet_id("Sheet1");
    let mut session = session_fixture(fixture.workbook, &registry, &mut env, &limits);
    let first = session.recalculate().expect("first");
    assert_eq!(first.value(&sheet, addr("C1")), Some(&Value::Number(20.0)));
    session
        .set_cell_value(&sheet, addr("A2"), CellValue::Number(7.0))
        .expect("edit child");
    let second = session.recalculate().expect("second");
    assert_eq!(
        second.value(&sheet, addr("A1")),
        Some(&Value::Error(ExcelError::Spill))
    );
    assert_eq!(second.value(&sheet, addr("C1")), Some(&Value::Number(70.0)));
    let full = session.recalculate_full().expect("full");
    assert_eq!(second.evaluation.values, full.evaluation.values);
}

#[test]
fn incremental_dynamic_and_partial_dependencies_match_full() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_number("Sheet1", "A2", 2.0);
    fixture.set_number("Sheet1", "C1", 2.0);
    fixture.set_formula("Sheet1", "B1", "=SUM(OFFSET(A1,0,0,C1,1))");
    fixture.set_formula("Sheet1", "D1", "=B1*3");
    fixture.set_formula("Sheet1", "E1", "=99");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let sheet = fixture.sheet_id("Sheet1");
    let mut session = session_fixture(fixture.workbook, &registry, &mut env, &limits);
    let first = session.recalculate().expect("first");
    assert_eq!(first.value(&sheet, addr("B1")), Some(&Value::Number(3.0)));
    assert_eq!(first.value(&sheet, addr("D1")), Some(&Value::Number(9.0)));
    session
        .set_cell_value(&sheet, addr("C1"), CellValue::Number(1.0))
        .expect("edit");
    let second = session.recalculate().expect("second");
    assert_eq!(second.value(&sheet, addr("B1")), Some(&Value::Number(1.0)));
    assert_eq!(second.value(&sheet, addr("D1")), Some(&Value::Number(3.0)));
    let full = session.recalculate_full().expect("full");
    assert_eq!(second.evaluation.values, full.evaluation.values);
    assert_eq!(
        second.evaluation.dynamic_edges,
        full.evaluation.dynamic_edges
    );
}

#[test]
fn full_evaluation_handles_empty_workbook_and_no_formulas() {
    let workbook =
        teburu_core::workbook::Workbook::new(teburu_core::ids::WorkbookId::derive(&[b"empty"]));
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let out = evaluate_workbook(&workbook, &registry, &mut env, &limits).expect("empty eval");
    assert!(out.is_empty());
    let mut session = session_fixture(workbook, &registry, &mut env, &limits);
    let result = session.recalculate().expect("recalc");
    assert_eq!(result.evaluated_cells, 0);
    assert!(result.evaluation.is_empty());
}

#[test]
fn deterministic_pseudo_fuzz_workbook_programs_never_panic_under_fuel() {
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default()
        .with_max_eval_steps(2000)
        .with_max_array_cells(64)
        .with_max_formula_depth(32);
    let options = EngineOptions::default()
        .with_max_trace_entries(16)
        .with_max_dynamic_passes(4)
        .with_max_stabilization_passes(4)
        .with_max_spill_cells(64);
    let atoms = [
        "1",
        "2",
        "0",
        "-1",
        "\"x\"",
        "TRUE",
        "A1",
        "A2",
        "B1",
        "C1",
        "#N/A",
        "SEQUENCE(2)",
        "SEQUENCE(B1)",
        "{1,2}",
        "RAND()",
    ];
    let functions = [
        "SUM",
        "ABS",
        "IF",
        "IFERROR",
        "INDIRECT",
        "OFFSET",
        "FILTER",
        "SORT",
        "UNIQUE",
        "XMATCH",
        "WEEKDAY",
        "TIME",
        "NO_SUCH_FN",
        "SUM(A1#)",
    ];
    let operators = ["+", "-", "*", "/", "&", "="];
    let mut state: u64 = 0x1234_5678_9ABC_DEF0;
    let mut next = || {
        state = state
            .wrapping_mul(2_862_933_555_777_941_757)
            .wrapping_add(3_037_000_493);
        state >> 17
    };
    for case in 0..48 {
        let mut fixture = Fixture::new(&["Sheet1", "Sheet2"]);
        fixture.set_number("Sheet1", "B1", 2.0);
        fixture.set_number("Sheet1", "C1", 3.0);
        fixture.set_formula("Sheet1", "A1", "1");
        for cell_index in 0..4 {
            let atom = atoms[(next() as usize) % atoms.len()];
            let function = functions[(next() as usize) % functions.len()];
            let op = operators[(next() as usize) % operators.len()];
            let formula = match (case + cell_index) % 4 {
                0 => format!("={atom}{op}{atom}"),
                1 => format!("={function}"),
                2 => format!("=SUM({atom})"),
                _ => format!("=IF({atom},{atom},{function})"),
            };
            let sheet = if cell_index % 2 == 0 {
                "Sheet1"
            } else {
                "Sheet2"
            };
            let cell = format!("D{}", cell_index + 1);
            fixture.set_formula(sheet, &cell, &formula);
        }
        let mut env = MockEnvironment::default().with_seed(case as u64 + 1);
        let result = evaluate_workbook_with_options(
            &fixture.workbook,
            &registry,
            &mut env,
            &limits,
            &BTreeMap::new(),
            &options,
        );
        match result {
            Ok(evaluation) => {
                let _ = evaluation.values.len();
                let _ = evaluation.diagnostics.len();
            }
            Err(error) => {
                let _ = error.code();
            }
        }
    }
}

#[test]
fn dynamic_edge_cap_emits_diagnostic_and_keeps_values() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 6.0);
    fixture.set_formula("Sheet1", "B1", "=INDIRECT(\"A1\")*2");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let options = EngineOptions::default().with_max_dynamic_edges(0);
    let out = evaluate_workbook_with_options(
        &fixture.workbook,
        &registry,
        &mut env,
        &limits,
        &BTreeMap::new(),
        &options,
    )
    .expect("eval");
    let sheet = fixture.sheet_id("Sheet1");
    assert_eq!(
        out.cell_value(&sheet, addr("B1")),
        Some(&Value::Number(12.0))
    );
    assert!(out.dynamic_edges.is_empty());
    assert!(
        out.diagnostics
            .iter()
            .any(|diag| diag.code == teburu_calc::error::DIAG_DYNAMIC_PASS_LIMIT)
    );
}

#[test]
fn overlay_on_formula_cell_overrides_then_restores() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 2.0);
    fixture.set_formula("Sheet1", "B1", "=A1*5");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let sheet = fixture.sheet_id("Sheet1");
    let mut session = session_fixture(fixture.workbook, &registry, &mut env, &limits);
    let _ = session.recalculate().expect("initial");
    session.set_overlay(sheet.clone(), addr("B1"), Value::Number(99.0));
    let overlaid = session.recalculate().expect("recalc");
    assert_eq!(
        overlaid.value(&sheet, addr("B1")),
        Some(&Value::Number(99.0))
    );
    session.remove_overlay(&sheet, addr("B1")).expect("removed");
    let restored = session.recalculate().expect("recalc");
    assert_eq!(
        restored.value(&sheet, addr("B1")),
        Some(&Value::Number(10.0))
    );
    let full = session.recalculate_full().expect("full");
    assert_eq!(restored.evaluation.values, full.evaluation.values);
}

#[test]
fn full_pass_reuses_volatile_provider_and_reanchors_repeated_formulas() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=RAND()");
    fixture.set_formula("Sheet1", "B1", "=A1");
    fixture.set_formula("Sheet1", "C1", "=ROW()");
    fixture.set_formula("Sheet1", "C2", "=ROW()");
    let id = fixture.sheet_id("Sheet1");
    let result = eval_full(&fixture);
    assert!(matches!(
        result.cell_value(&id, addr("A1")),
        Some(Value::Number(_))
    ));
    assert_eq!(
        result.cell_value(&id, addr("A1")),
        result.cell_value(&id, addr("B1"))
    );
    assert_eq!(
        result.cell_value(&id, addr("C1")),
        Some(&Value::Number(1.0))
    );
    assert_eq!(
        result.cell_value(&id, addr("C2")),
        Some(&Value::Number(2.0))
    );
}

#[test]
fn compressed_runs_match_explicit_dependencies_and_stable_ready_order() {
    // Consumers come before providers, forcing routing through compressed ranges.
    for pattern in 0..4 {
        let mut fixture = Fixture::new(&["Out", "In"]);
        let n = 67usize;
        for i in 1..=n {
            let start = if pattern & 1 == 0 { 1 } else { i };
            let end = if pattern & 2 == 0 { n } else { i + 3 };
            fixture.set_formula(
                "Out",
                &format!("B{i}"),
                &format!("=SUM(In!A{start}:A{end})"),
            );
        }
        for i in 1..=n + 3 {
            fixture.set_formula("In", &format!("A{i}"), "=1");
        }
        let bound =
            teburu_calc::bind_workbook(&fixture.workbook, &teburu_calc::BindOptions::default());
        let graph = build_calc_graph(&fixture.workbook, &bound);
        let mut ready = std::collections::BTreeSet::new();
        let mut expected = Vec::new();
        for i in 0..n {
            let start = if pattern & 1 == 0 { 0 } else { i };
            let end = if pattern & 2 == 0 { n - 1 } else { i + 3 };
            assert_eq!(
                graph.providers_of(i),
                (n + start..=n + end).collect::<Vec<_>>()
            );
            ready.insert((n + end, i));
        }
        for provider in n..2 * n + 3 {
            let dependents: Vec<_> = (0..n)
                .filter(|&i| graph.providers_of(i).contains(&provider))
                .collect();
            assert_eq!(graph.direct_dependents(provider), dependents);
            expected.push(provider);
            expected.extend(ready.iter().filter(|(p, _)| *p == provider).map(|(_, i)| i));
        }
        let schedule = graph.schedule();
        assert_eq!(schedule.order, expected);
        assert!(schedule.cycles.is_empty());
        assert_eq!(
            eval_full(&fixture).cell_value(&fixture.sheet_id("Out"), addr("B1")),
            Some(&Value::Number(if pattern & 2 == 0 { 67. } else { 4. }))
        );
    }
}

#[test]
fn compressed_horizontal_ranges_preserve_self_loops_and_multi_node_cycles() {
    let mut fixture = Fixture::new(&["S"]);
    for col in 'A'..='G' {
        fixture.set_formula("S", &format!("{col}1"), &format!("=SUM(A1:{col}1)"));
        fixture.set_formula("S", &format!("{col}2"), "=SUM(A2:G2)");
    }
    let bound = teburu_calc::bind_workbook(&fixture.workbook, &teburu_calc::BindOptions::default());
    let graph = build_calc_graph(&fixture.workbook, &bound);
    let schedule = graph.schedule();
    assert_eq!(schedule.cycles.len(), 8);
    for id in 0..7 {
        assert!(schedule.cycle_for(id).expect("loop").self_loop);
        assert_eq!(graph.dependent_closure(&[id].into()), (id..7).collect());
    }
    assert_eq!(
        schedule.cycle_for(7).expect("cycle").members,
        (7..14).collect::<Vec<_>>()
    );
}

#[test]
fn editing_a_run_splits_and_restores_its_dirty_range() {
    let mut fixture = Fixture::new(&["S"]);
    for i in 1..=10 {
        fixture.set_number("S", &format!("A{i}"), 1.);
        fixture.set_formula("S", &format!("B{i}"), &format!("=A{i}*2"));
        fixture.set_formula("S", &format!("C{i}"), &format!("=SUM(B1:B{i})"));
    }
    let sheet = fixture.sheet_id("S");
    let registry = teburu_functions::builtin_registry();
    let mut env = MockEnvironment::default();
    let mut session = session_fixture(fixture.workbook, &registry, &mut env, &Limits::default());
    session.recalculate().expect("initial");
    for (formula, input, want) in [("=42", 3., 42.), ("=SUM(B1:B5)", 5., 18.)] {
        session
            .set_cell_formula(&sheet, addr("C5"), formula)
            .expect("edit formula");
        session.recalculate().expect("rebuild");
        session
            .set_cell_value(&sheet, addr("A3"), CellValue::Number(input))
            .expect("edit input");
        let result = session.recalculate().expect("incremental");
        assert_eq!(result.value(&sheet, addr("C5")), Some(&Value::Number(want)));
        assert_eq!(
            result.value(&sheet, addr("C10")),
            Some(&Value::Number(18. + 2. * input))
        );
    }
}

#[test]
fn chain_closure_follows_branches_and_stops_at_a_gap() {
    let mut fixture = Fixture::new(&["S"]);
    fixture.set_formula("S", "A1", "=1");
    for i in 2..=130 {
        fixture.set_formula("S", &format!("A{i}"), &format!("=A{}+1", i - 1));
    }
    fixture.set_formula("S", "A132", "=A131+1");
    fixture.set_formula("S", "B140", "=A65");
    fixture.set_formula("S", "B141", "=A130");
    let bound = teburu_calc::bind_workbook(&fixture.workbook, &teburu_calc::BindOptions::default());
    let graph = build_calc_graph(&fixture.workbook, &bound);
    assert_eq!(
        graph.dependent_closure(&[12].into()),
        (12..130).chain([131, 132]).collect()
    );
}

#[test]
fn session_views_follow_full_recalculation_and_clear() {
    let mut f = Fixture::new(&["S"]);
    f.set_number("S", "A1", 2.);
    f.set_formula("S", "B1", "=1/A1");
    let id = f.sheet_id("S");
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let mut session = WorkbookSession::new(
        f.workbook,
        &teburu_functions::builtin_registry(),
        &mut env,
        &limits,
    );
    let initial = session.recalculate_full_with_limits(&limits).unwrap();
    assert_eq!(initial.value(&id, addr("B1")), Some(&Value::Number(0.5)));
    assert_eq!(session.last_stats(), &initial.stats());
    assert_eq!(session.values(), &session.evaluation().values);
    assert!(!session.evaluation().has_errors());
    assert!(session.pending_edits_is_empty());
    assert!(session.diagnostics().is_empty());
    assert!(session.spills().is_empty());
    assert!(session.dynamic_edges().is_empty());
    assert!(session.iterative_reports().is_empty());
    session
        .apply_edits([CellEdit::clear(id.clone(), addr("A1"))])
        .unwrap();
    assert!(!session.pending_edits_is_empty());
    session.recalculate_with_limits(&limits).unwrap();
    assert_eq!(
        session.evaluation().error_at(&id, addr("B1")),
        Some(ExcelError::Div0)
    );
    assert!(session.pending_edits_is_empty());
}

#[test]
fn trace_limit_is_independent_of_calculation_limits() {
    let options = EngineOptions::new()
        .with_max_stabilization_passes(5)
        .with_max_dynamic_passes(6)
        .with_max_spill_cells(10)
        .with_max_dynamic_edges(7)
        .with_tracing(true)
        .with_max_trace_entries(1);
    assert_eq!(options.max_stabilization_passes(), 5);
    assert_eq!(options.max_dynamic_passes(), 6);
    assert_eq!(options.max_spill_cells(), 10);
    assert_eq!(options.max_dynamic_edges(), 7);
    assert!(options.tracing());
    assert_eq!(options.max_trace_entries(), 1);
    let mut f = Fixture::new(&["S"]);
    f.set_formula("S", "A1", "=2");
    f.set_formula("S", "B1", "=A1+1");
    let id = f.sheet_id("S");
    let mut session = workbook_session_builder(f.workbook, teburu_functions::builtin_registry())
        .with_options(options)
        .build();
    session.recalculate_full().unwrap();
    assert_eq!(session.trace().cells.len(), 1);
    assert!(session.trace().truncated);
    assert_eq!(session.value(&id, addr("B1")), Some(&Value::Number(3.)));
}
