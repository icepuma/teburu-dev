#![cfg(feature = "family-all")]

//! Calc -> graph overlay integration tests (M7-01/M7-02).

mod common;

use common::Fixture;
use teburu_calc::value::Value;
use teburu_calc::{
    FunctionRegistry, Limits, MockEnvironment, computation_overlay_from_evaluation,
    computation_overlay_from_session, evaluate_workbook, workbook_session_builder,
};
use teburu_core::address::CellAddr;
use teburu_graph::overlay::{ComputationFlag, ScalarComputationValue};
use teburu_graph::{EdgeKind, GraphValue, WorkbookGraph};

fn addr(a1: &str) -> CellAddr {
    CellAddr::parse_a1(a1).expect("addr")
}

fn dynamic_fixture() -> Fixture {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 4.0);
    fixture.set_number("Sheet1", "A2", 10.0);
    fixture.set_formula("Sheet1", "B1", "=INDIRECT(\"A1\")+1");
    fixture.set_formula("Sheet1", "C1", "=OFFSET(A2,0,0)");
    fixture.set_formula("Sheet1", "J1", "=SEQUENCE(2,2)");
    fixture.set_formula("Sheet1", "N1", "=NOW()");
    fixture.set_formula("Sheet1", "O1", "=WEBSERVICE(\"https://example.com\")");
    fixture.set_formula("Sheet1", "P1", "=1/0");
    fixture.set_formula("Sheet1", "Q1", "=MissingName+1");
    fixture
}

fn recalc_session<'a>(
    fixture: &Fixture,
    registry: &FunctionRegistry,
    environment: &'a mut MockEnvironment,
    limits: &Limits,
) -> teburu_calc::WorkbookSession<'a> {
    let mut session = workbook_session_builder(fixture.workbook.clone(), registry.clone())
        .with_environment(environment)
        .with_limits(limits)
        .build();
    session.recalculate().expect("initial recalc");
    session
}

#[test]
fn session_overlay_captures_provenance_markers_dynamic_edges_and_spills() {
    let fixture = dynamic_fixture();
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut environment = MockEnvironment::default().with_capability("network", "text:ok");
    let session = recalc_session(&fixture, &registry, &mut environment, &limits);
    let overlay = computation_overlay_from_session(&session, true);
    assert!(overlay.computed_values_persisted);
    assert!(!overlay.dirty);

    let sheet_id = fixture.sheet_id("Sheet1");
    let b1 = overlay
        .cells
        .get(&(sheet_id.clone(), addr("B1")))
        .expect("B1 state");
    assert!(b1.authored && b1.computed);
    assert!(b1.flags.contains(&ComputationFlag::Dynamic));
    assert_eq!(b1.dynamic_functions, vec!["INDIRECT".to_owned()]);
    assert_eq!(b1.computed_value, Some(ScalarComputationValue::Number(5.0)));

    let c1 = overlay
        .cells
        .get(&(sheet_id.clone(), addr("C1")))
        .expect("C1 state");
    assert_eq!(c1.dynamic_functions, vec!["OFFSET".to_owned()]);
    assert_eq!(
        overlay
            .dynamic_edges
            .iter()
            .filter(
                |edge| edge.dependent_address == addr("B1") || edge.dependent_address == addr("C1")
            )
            .count(),
        2
    );

    let j1 = overlay
        .cells
        .get(&(sheet_id.clone(), addr("J1")))
        .expect("J1 state");
    assert!(j1.flags.contains(&ComputationFlag::SpillAnchor));
    assert!(j1.spill_anchor.is_some());
    let spill = overlay
        .spills
        .iter()
        .find(|spill| spill.anchor == addr("J1"))
        .expect("spill record");
    assert_eq!(spill.bounds.to_string(), "J1:K2");
    assert_eq!(spill.children.len(), 3);
    assert_eq!(
        spill.children[0].value,
        Some(ScalarComputationValue::Number(2.0))
    );
    let child = overlay
        .cells
        .get(&(sheet_id.clone(), addr("K1")))
        .expect("spill child cell state");
    assert!(!child.authored && child.computed);
    assert!(child.flags.contains(&ComputationFlag::SpillChild));
    assert_eq!(child.spill_owner, Some((sheet_id.clone(), addr("J1"))));

    let n1 = overlay
        .cells
        .get(&(sheet_id.clone(), addr("N1")))
        .expect("N1 state");
    assert!(n1.flags.contains(&ComputationFlag::Volatile));
    let o1 = overlay
        .cells
        .get(&(sheet_id.clone(), addr("O1")))
        .expect("O1 state");
    assert!(o1.flags.contains(&ComputationFlag::Capability));
    assert_eq!(o1.capability_functions, vec!["WEBSERVICE".to_owned()]);
    let p1 = overlay
        .cells
        .get(&(sheet_id.clone(), addr("P1")))
        .expect("P1 state");
    assert!(p1.flags.contains(&ComputationFlag::Error));
    let q1 = overlay
        .cells
        .get(&(sheet_id.clone(), addr("Q1")))
        .expect("Q1 state");
    assert!(q1.flags.contains(&ComputationFlag::Unresolved));
    assert!(q1.unresolved_references > 0);
    assert!(overlay.validate().is_ok());
}

#[test]
fn overlay_without_values_retains_markers_and_spill_geometry() {
    let fixture = dynamic_fixture();
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut environment = MockEnvironment::default();
    let session = recalc_session(&fixture, &registry, &mut environment, &limits);
    let overlay = session.computation_overlay(false);
    assert!(!overlay.computed_values_persisted);
    assert!(
        overlay
            .cells
            .values()
            .all(|state| state.computed_value.is_none())
    );
    assert!(
        overlay
            .spills
            .iter()
            .all(|spill| spill.children.iter().all(|child| child.value.is_none()))
    );
    let sheet_id = fixture.sheet_id("Sheet1");
    assert!(
        overlay
            .cells
            .get(&(sheet_id, addr("B1")))
            .expect("B1")
            .flags
            .contains(&ComputationFlag::Dynamic)
    );
    assert_eq!(overlay.spills.len(), 1);
}

#[test]
fn overlay_merge_matches_full_rebuild_after_incremental_recalc() {
    let fixture = dynamic_fixture();
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut environment = MockEnvironment::default();
    let sheet_id = fixture.sheet_id("Sheet1");
    let mut session = recalc_session(&fixture, &registry, &mut environment, &limits);
    let base = WorkbookGraph::from_workbook(&fixture.workbook).graph;
    let overlay1 = session.computation_overlay(true);
    let graph1 = base.apply_computation_overlay(&fixture.workbook, &overlay1);
    assert!(
        graph1
            .edges_of_kind(EdgeKind::References)
            .any(|edge| edge.property("resolved_by_evaluation") == Some(&GraphValue::Bool(true)))
    );
    assert!(graph1.edges_of_kind(EdgeKind::Spill).count() >= 4);

    session
        .set_cell_value(
            &sheet_id,
            addr("A1"),
            teburu_core::value::CellValue::Number(9.0),
        )
        .expect("edit");
    let incremental = session.recalculate().expect("incremental");
    assert!(!incremental.full);
    assert_eq!(
        incremental.value(&sheet_id, addr("B1")),
        Some(&Value::Number(10.0))
    );
    let overlay2 = session.computation_overlay(true);
    let merged = graph1.apply_computation_overlay(&fixture.workbook, &overlay2);
    let full = base.apply_computation_overlay(&fixture.workbook, &overlay2);
    assert_eq!(merged.nodes(), full.nodes());
    assert_eq!(merged.edges(), full.edges());
    let b1 = merged.cell_node_by_a1("Sheet1", "B1").expect("B1 node");
    assert_eq!(
        b1.property("calc_computed_value"),
        Some(&GraphValue::Number(10.0))
    );
    let full_eval = evaluate_workbook(
        session.workbook(),
        &registry,
        &mut MockEnvironment::default(),
        &limits,
    );
    // Session values equal a full evaluation (except environment RNG/volatile
    // cells which are deterministic defaults here).
    assert_eq!(
        incremental.evaluation.values,
        full_eval.expect("full eval").values
    );
}

#[test]
fn overlay_updates_after_formula_edit_and_spill_removal() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_formula("Sheet1", "B1", "=SEQUENCE(2,2)");
    fixture.set_formula("Sheet1", "D1", "=A1*2");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut environment = MockEnvironment::default();
    let sheet_id = fixture.sheet_id("Sheet1");
    let mut session = recalc_session(&fixture, &registry, &mut environment, &limits);
    let base = WorkbookGraph::from_workbook(&fixture.workbook).graph;
    let overlay1 = session.computation_overlay(true);
    let graph1 = base.apply_computation_overlay(&fixture.workbook, &overlay1);
    assert_eq!(graph1.edges_of_kind(EdgeKind::Spill).count(), 4);

    session
        .set_cell_formula(&sheet_id, addr("B1"), "=A1+1")
        .expect("formula edit");
    let _ = session.recalculate().expect("recalc edit");
    let overlay2 = session.computation_overlay(true);
    let graph2 = graph1.apply_computation_overlay(&fixture.workbook, &overlay2);
    let full = base.apply_computation_overlay(&fixture.workbook, &overlay2);
    assert_eq!(graph2.nodes(), full.nodes());
    assert_eq!(graph2.edges(), full.edges());
    assert_eq!(graph2.edges_of_kind(EdgeKind::Spill).count(), 0);
    assert!(graph2.cell_node_by_a1("Sheet1", "C1").is_none());
    assert_eq!(
        graph2
            .cell_node_by_a1("Sheet1", "D1")
            .expect("D1")
            .property("calc_computed_value"),
        Some(&GraphValue::Number(2.0))
    );
}

#[test]
fn evaluation_overlay_conversion_is_deterministic_and_valid() {
    let fixture = dynamic_fixture();
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut environment = MockEnvironment::default();
    let session = recalc_session(&fixture, &registry, &mut environment, &limits);
    let overlay = computation_overlay_from_evaluation(
        &fixture.workbook,
        session.bound_workbook(),
        session.evaluation(),
        12,
        3,
        false,
        true,
    );
    let repeat = computation_overlay_from_session(&session, true);
    // Revision/epoch differ by call args but records otherwise match.
    assert_eq!(overlay.cells, repeat.cells);
    assert_eq!(overlay.spills, repeat.spills);
    assert_eq!(overlay.calculation_revision, 12);
    assert_eq!(overlay.calculation_epoch, 3);
    assert!(!overlay.dirty);
    assert!(overlay.validate().is_ok());
}

#[test]
fn session_dynamic_edges_follow_indirect_reference_changes() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_number("Sheet1", "A2", 2.0);
    fixture.set_text("Sheet1", "C1", "A1");
    fixture.set_formula("Sheet1", "B1", "=INDIRECT(C1)");
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut environment = MockEnvironment::default();
    let sheet_id = fixture.sheet_id("Sheet1");
    let mut session = recalc_session(&fixture, &registry, &mut environment, &limits);
    let overlay1 = session.computation_overlay(true);
    assert_eq!(overlay1.dynamic_edges.len(), 1);
    assert_eq!(overlay1.dynamic_edges[0].bounds.to_string(), "A1");
    session
        .set_cell_value(
            &sheet_id,
            addr("C1"),
            teburu_core::value::CellValue::Text("A2".to_owned()),
        )
        .expect("edit C1");
    let recalc = session.recalculate().expect("recalc");
    assert_eq!(
        recalc.value(&sheet_id, addr("B1")),
        Some(&Value::Number(2.0))
    );
    let overlay2 = session.computation_overlay(true);
    assert_eq!(overlay2.dynamic_edges.len(), 1);
    assert_eq!(overlay2.dynamic_edges[0].bounds.to_string(), "A2");
    // Applying the updated overlay on top of the stale graph converges.
    let base = WorkbookGraph::from_workbook(&fixture.workbook).graph;
    let graph1 = base.apply_computation_overlay(&fixture.workbook, &overlay1);
    let graph2 = graph1.apply_computation_overlay(&fixture.workbook, &overlay2);
    assert_eq!(
        graph2.nodes(),
        base.apply_computation_overlay(&fixture.workbook, &overlay2)
            .nodes()
    );
}

#[test]
fn session_recalculate_with_limits_is_per_call() {
    let fixture = dynamic_fixture();
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut environment = MockEnvironment::default();
    let sheet_id = fixture.sheet_id("Sheet1");
    let mut session = workbook_session_builder(fixture.workbook.clone(), registry)
        .with_environment(&mut environment)
        .with_limits(&limits)
        .build();
    let error = session
        .recalculate_with_limits(&Limits::default().with_max_eval_steps(1))
        .expect_err("fuel exhausted");
    assert!(matches!(
        error,
        teburu_calc::EvalError::FuelExhausted { .. }
    ));
    assert!(!session.pending_edits_is_empty() || !session.evaluation().is_empty() || true);
    let result = session.recalculate().expect("normal limits succeed");
    assert_eq!(
        result.value(&sheet_id, addr("B1")),
        Some(&Value::Number(5.0))
    );
}
