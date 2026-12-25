//! Calc-aware computation overlay merge tests (M7-01/M7-02).

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::{
    addr, build_doc, cell_id, cell_node, make_sheet, prop_bool, prop_int, prop_str, range,
    set_formula, set_number, workbook_id,
};
use teburu_core::ids::Revision;
use teburu_graph::overlay::{
    CALC_OVERLAY_PROPERTY, CellComputationState, ComputationFlag, DynamicDependencyOverlay,
    GraphComputationOverlay, ScalarComputationValue, SpillAnchorState, SpillChildState,
    SpillOverlay,
};
use teburu_graph::{EdgeKind, GraphValue, NodeKind, WorkbookGraph, validate_graph};

fn sample_workbook() -> teburu_core::Workbook {
    let id = workbook_id("overlay-sample");
    let mut sheet = make_sheet(&id, "Sheet1");
    set_number(&mut sheet, "A1", 2.0);
    set_number(&mut sheet, "A2", 5.0);
    set_formula(&mut sheet, "B1", "=A1+A2");
    set_formula(&mut sheet, "B2", "=INDIRECT(\"A1\")");
    set_formula(&mut sheet, "D1", "=SEQUENCE(2,2)");
    set_formula(&mut sheet, "G1", "=NOW()");
    let mut workbook = teburu_core::Workbook::new(id);
    workbook.add_sheet(sheet).expect("sheet");
    workbook
}

fn sample_overlay(workbook: &teburu_core::Workbook) -> GraphComputationOverlay {
    let sheet_id = workbook
        .sheet_by_name("Sheet1")
        .expect("sheet")
        .id()
        .clone();
    let mut cells = BTreeMap::new();
    let mut cell = |a1: &str, state: CellComputationState| {
        cells.insert((sheet_id.clone(), addr(a1)), state);
    };
    cell(
        "A1",
        CellComputationState {
            authored: true,
            ..CellComputationState::default()
        },
    );
    cell(
        "B1",
        CellComputationState {
            authored: true,
            computed: true,
            computed_value: Some(ScalarComputationValue::Number(7.0)),
            ..CellComputationState::default()
        },
    );
    cell(
        "B2",
        CellComputationState {
            authored: true,
            computed: true,
            computed_value: Some(ScalarComputationValue::Number(2.0)),
            flags: BTreeSet::from([ComputationFlag::Dynamic]),
            dynamic_functions: vec!["INDIRECT".to_owned()],
            ..CellComputationState::default()
        },
    );
    cell(
        "D1",
        CellComputationState {
            authored: true,
            computed: true,
            computed_value: Some(ScalarComputationValue::Number(1.0)),
            flags: BTreeSet::from([ComputationFlag::SpillAnchor]),
            spill_anchor: Some(SpillAnchorState {
                bounds: range("D1:E2"),
                rows: 2,
                cols: 2,
                status: "spilled".to_owned(),
                obstructed_by: None,
                child_count: 3,
            }),
            ..CellComputationState::default()
        },
    );
    cell(
        "G1",
        CellComputationState {
            authored: true,
            computed: true,
            computed_value: Some(ScalarComputationValue::Number(45000.0)),
            flags: BTreeSet::from([ComputationFlag::Volatile, ComputationFlag::Capability]),
            volatile_functions: vec!["NOW".to_owned()],
            capability_functions: vec!["WEBSERVICE".to_owned()],
            ..CellComputationState::default()
        },
    );
    GraphComputationOverlay {
        calculation_revision: 4,
        calculation_epoch: 2,
        dirty: false,
        computed_values_persisted: true,
        cells,
        dynamic_edges: vec![DynamicDependencyOverlay {
            dependent_sheet_id: sheet_id.clone(),
            dependent_address: addr("B2"),
            function: "INDIRECT".to_owned(),
            target_sheet_id: sheet_id.clone(),
            target_sheet_name: "Sheet1".to_owned(),
            bounds: range("A1"),
        }],
        spills: vec![SpillOverlay {
            sheet_id: sheet_id.clone(),
            sheet_name: "Sheet1".to_owned(),
            anchor: addr("D1"),
            bounds: range("D1:E2"),
            rows: 2,
            cols: 2,
            status: "spilled".to_owned(),
            obstructed_by: None,
            children: vec![
                SpillChildState {
                    address: addr("E1"),
                    value: Some(ScalarComputationValue::Number(2.0)),
                },
                SpillChildState {
                    address: addr("D2"),
                    value: Some(ScalarComputationValue::Number(3.0)),
                },
                SpillChildState {
                    address: addr("E2"),
                    value: Some(ScalarComputationValue::Number(4.0)),
                },
            ],
        }],
    }
}

#[test]
fn overlay_merges_cell_provenance_markers_and_workbook_state() {
    let workbook = sample_workbook();
    let base = WorkbookGraph::from_workbook(&workbook).graph;
    let overlay = sample_overlay(&workbook);
    let enriched = base.apply_computation_overlay(&workbook, &overlay);
    enriched.validate().expect("valid graph");

    let workbook_node = enriched.workbook_node().expect("workbook node");
    assert_eq!(prop_int(workbook_node, "calc_revision"), 4);
    assert_eq!(prop_int(workbook_node, "calc_epoch"), 2);
    assert!(!prop_bool(workbook_node, "calc_dirty"));
    assert!(prop_bool(workbook_node, "calc_values_persisted"));

    let b1 = cell_node(&enriched, "Sheet1", "B1");
    assert_eq!(prop_str(b1, "calc_provenance"), "authored_and_computed");
    assert!(prop_bool(b1, "calc_authored"));
    assert!(prop_bool(b1, "calc_computed"));
    assert_eq!(prop_str(b1, "calc_computed_value_kind"), "number");
    assert_eq!(
        b1.property("calc_computed_value"),
        Some(&GraphValue::Number(7.0))
    );

    let b2 = cell_node(&enriched, "Sheet1", "B2");
    assert_eq!(prop_str(b2, "calc_provenance"), "authored_and_computed");
    assert!(b2.property("calc_flags").is_some());

    let g1 = cell_node(&enriched, "Sheet1", "G1");
    let flags: Vec<&str> = g1
        .property("calc_flags")
        .and_then(GraphValue::as_array)
        .expect("flags")
        .iter()
        .filter_map(GraphValue::as_str)
        .collect();
    assert_eq!(flags, vec!["volatile", "capability"]);
    assert!(g1.property("calc_capability_functions").is_some());
    assert!(g1.property("calc_volatile_functions").is_some());
}

#[test]
fn overlay_emits_resolved_dynamic_reference_edges_with_deterministic_ids() {
    let workbook = sample_workbook();
    let base = WorkbookGraph::from_workbook(&workbook).graph;
    let overlay = sample_overlay(&workbook);
    let enriched = base.apply_computation_overlay(&workbook, &overlay);

    let source = cell_id(&enriched, "Sheet1", "B2");
    let dynamic_edges: Vec<_> = enriched
        .outgoing_edges(&source)
        .filter(|edge| {
            edge.kind == EdgeKind::References
                && edge.property("resolved_by_evaluation") == Some(&GraphValue::Bool(true))
        })
        .collect();
    assert_eq!(dynamic_edges.len(), 1);
    let edge = dynamic_edges[0];
    assert_eq!(
        edge.property("marker").and_then(GraphValue::as_str),
        Some("dynamic")
    );
    assert_eq!(
        edge.property("resolution").and_then(GraphValue::as_str),
        Some("resolved")
    );
    assert_eq!(
        edge.property("dynamic_function")
            .and_then(GraphValue::as_str),
        Some("INDIRECT")
    );
    assert_eq!(
        edge.property(CALC_OVERLAY_PROPERTY)
            .and_then(GraphValue::as_bool),
        Some(true)
    );
    // Base static references use ordinals 0.., dynamic resolved edges follow.
    let references: Vec<_> = enriched
        .outgoing_edges(&source)
        .filter(|edge| edge.kind == EdgeKind::References)
        .collect();
    assert!(references.len() >= 2);
    let mut ids: Vec<_> = references.iter().map(|edge| edge.id.clone()).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), references.len());

    // Re-applying the same overlay produces identical records.
    let again = enriched.apply_computation_overlay(&workbook, &overlay);
    assert_eq!(again.nodes(), enriched.nodes());
    assert_eq!(again.edges(), enriched.edges());
}

#[test]
fn overlay_links_spill_anchor_to_range_and_synthetic_child_cells() {
    let workbook = sample_workbook();
    let base = WorkbookGraph::from_workbook(&workbook).graph;
    let overlay = sample_overlay(&workbook);
    let enriched = base.apply_computation_overlay(&workbook, &overlay);

    let anchor = cell_id(&enriched, "Sheet1", "D1");
    let spill_edges: Vec<_> = enriched
        .outgoing_edges(&anchor)
        .filter(|edge| edge.kind == EdgeKind::Spill)
        .collect();
    assert_eq!(spill_edges.len(), 4); // range edge + 3 children
    let range_edge = spill_edges
        .iter()
        .find(|edge| edge.ordinal == 0)
        .expect("spill range edge");
    assert_eq!(
        range_edge
            .property("spill_role")
            .and_then(GraphValue::as_str),
        Some("range")
    );
    assert_eq!(
        range_edge
            .property("spill_status")
            .and_then(GraphValue::as_str),
        Some("spilled")
    );
    assert_eq!(
        range_edge.property("child_count"),
        Some(&GraphValue::Int(3))
    );
    let target = enriched.node(&range_edge.to).expect("range target");
    assert_eq!(target.kind, NodeKind::Range);
    assert_eq!(prop_str(target, "display"), "Sheet1!D1:E2");

    let child_ids: Vec<_> = spill_edges
        .iter()
        .filter(|edge| edge.ordinal > 0)
        .map(|edge| edge.to.clone())
        .collect();
    assert_eq!(child_ids.len(), 3);
    for (address, value) in [("E1", 2.0), ("D2", 3.0), ("E2", 4.0)] {
        let child = cell_node(&enriched, "Sheet1", address);
        assert_eq!(
            child
                .property("calc_provenance")
                .and_then(GraphValue::as_str),
            Some("computed")
        );
        assert!(prop_bool(child, "calc_computed"));
        assert!(!prop_bool(child, "calc_authored"));
        assert_eq!(child.property("value"), Some(&GraphValue::Number(value)));
        assert_eq!(
            child
                .property("calc_spill_owner_address")
                .and_then(GraphValue::as_str),
            Some("D1")
        );
    }
    // Anchor metadata mirrored on the cell node.
    let anchor_node = cell_node(&enriched, "Sheet1", "D1");
    assert_eq!(prop_str(anchor_node, "calc_spill_status"), "spilled");
    assert_eq!(prop_str(anchor_node, "calc_spill_bounds"), "D1:E2");
}

#[test]
fn incremental_overlay_update_equals_full_rebuild() {
    let workbook = sample_workbook();
    let base = WorkbookGraph::from_workbook(&workbook).graph;
    let overlay1 = sample_overlay(&workbook);
    let graph1 = base.apply_computation_overlay(&workbook, &overlay1);

    let mut overlay2 = overlay1.clone();
    overlay2.calculation_revision = 5;
    overlay2.calculation_epoch = 3;
    overlay2.dirty = true;
    let sheet_id = workbook
        .sheet_by_name("Sheet1")
        .expect("sheet")
        .id()
        .clone();
    overlay2
        .cells
        .get_mut(&(sheet_id.clone(), addr("B1")))
        .expect("B1 state")
        .computed_value = Some(ScalarComputationValue::Number(70.0));
    overlay2.dynamic_edges[0].bounds = range("A2");
    overlay2.spills[0].children.pop();

    let incremental = graph1.apply_computation_overlay(&workbook, &overlay2);
    let full = base.apply_computation_overlay(&workbook, &overlay2);
    assert_eq!(incremental.nodes(), full.nodes());
    assert_eq!(incremental.edges(), full.edges());
    assert_eq!(
        cell_node(&incremental, "Sheet1", "B1").property("calc_computed_value"),
        Some(&GraphValue::Number(70.0))
    );
    // Removed synthetic spill child is no longer present.
    assert!(incremental.cell_node_by_a1("Sheet1", "E2").is_none());
    incremental.validate().expect("valid incremental graph");
}

#[test]
fn build_with_overlay_matches_merge_and_preserves_base_graph() {
    let workbook = sample_workbook();
    let document = build_doc(workbook.clone());
    let base = WorkbookGraph::from_document(&document).graph;
    let overlay = sample_overlay(&workbook);
    let merged = base.apply_computation_overlay(&workbook, &overlay);
    let built = teburu_graph::build_workbook_graph_with_overlay(&document, &overlay).graph;
    assert_eq!(built.nodes(), merged.nodes());
    assert_eq!(built.edges(), merged.edges());
    // Base graph is untouched by overlay merges.
    assert!(base.nodes().iter().all(|node| {
        node.properties
            .keys()
            .all(|key| key == "calc_mode" || !key.starts_with("calc_"))
    }));
    assert_eq!(base.edges_of_kind(EdgeKind::Spill).count(), 0);
}

#[test]
fn overlay_validation_rejects_non_finite_values_and_empty_fields() {
    let workbook = sample_workbook();
    let mut overlay = sample_overlay(&workbook);
    let sheet_id = workbook
        .sheet_by_name("Sheet1")
        .expect("sheet")
        .id()
        .clone();
    overlay.cells.insert(
        (sheet_id.clone(), addr("Z1")),
        CellComputationState {
            computed_value: Some(ScalarComputationValue::Number(f64::NAN)),
            ..CellComputationState::default()
        },
    );
    assert!(overlay.validate().is_err());
    overlay
        .cells
        .get_mut(&(sheet_id, addr("Z1")))
        .expect("state")
        .computed_value = Some(ScalarComputationValue::Number(1.0));
    assert!(overlay.validate().is_ok());
    overlay.dynamic_edges[0].function.clear();
    assert!(overlay.validate().is_err());
}

#[test]
fn without_computed_values_strips_values_but_retains_markers_and_links() {
    let workbook = sample_workbook();
    let base = WorkbookGraph::from_workbook(&workbook).graph;
    let stripped = sample_overlay(&workbook).without_computed_values();
    assert!(!stripped.computed_values_persisted);
    assert!(
        stripped
            .cells
            .values()
            .all(|cell| cell.computed_value.is_none())
    );
    let graph = base.apply_computation_overlay(&workbook, &stripped);
    graph.validate().expect("valid graph");
    let b1 = cell_node(&graph, "Sheet1", "B1");
    assert!(b1.property("calc_computed_value").is_none());
    assert_eq!(prop_str(b1, "calc_provenance"), "authored_and_computed");
    assert_eq!(graph.edges_of_kind(EdgeKind::Spill).count(), 4);
    assert!(
        graph
            .edges_of_kind(EdgeKind::References)
            .any(|edge| edge.property("resolved_by_evaluation") == Some(&GraphValue::Bool(true)))
    );
}

#[test]
fn overlay_preserves_ids_and_sorting_for_incremental_determinism() {
    let workbook = sample_workbook();
    let base = WorkbookGraph::from_workbook_with_revision(&workbook, Revision::new(9)).graph;
    let overlay = sample_overlay(&workbook);
    let graph = base.apply_computation_overlay(&workbook, &overlay);
    assert_eq!(
        prop_str(graph.workbook_node().expect("wb"), "revision"),
        "9"
    );
    let node_ids: Vec<_> = graph.nodes().iter().map(|node| node.id.clone()).collect();
    let mut sorted = node_ids.clone();
    sorted.sort();
    assert_eq!(node_ids, sorted);
    let edge_ids: Vec<_> = graph.edges().iter().map(|edge| edge.id.clone()).collect();
    let mut sorted_edges = edge_ids.clone();
    sorted_edges.sort();
    assert_eq!(edge_ids, sorted_edges);
    assert_eq!(validate_graph(graph.nodes(), graph.edges()), Ok(()));
}

#[test]
fn overlay_handles_unresolved_host_external_markers_and_dirty_flags() {
    let workbook = sample_workbook();
    let base = WorkbookGraph::from_workbook(&workbook).graph;
    let sheet_id = workbook
        .sheet_by_name("Sheet1")
        .expect("sheet")
        .id()
        .clone();
    let mut overlay = sample_overlay(&workbook);
    overlay.dirty = true;
    overlay.cells.insert(
        (sheet_id.clone(), addr("B1")),
        CellComputationState {
            authored: true,
            computed: true,
            dirty: true,
            computed_value: Some(ScalarComputationValue::Error(
                teburu_core::value::ExcelError::Div0,
            )),
            flags: BTreeSet::from([
                ComputationFlag::Host,
                ComputationFlag::External,
                ComputationFlag::Unresolved,
                ComputationFlag::Error,
                ComputationFlag::Dirty,
            ]),
            host_functions: vec!["MY_UDF".to_owned()],
            unresolved_references: 2,
            ..CellComputationState::default()
        },
    );
    let graph = base.apply_computation_overlay(&workbook, &overlay);
    let cell = cell_node(&graph, "Sheet1", "B1");
    assert!(prop_bool(cell, "calc_dirty"));
    assert_eq!(prop_str(cell, "calc_computed_value_kind"), "error");
    assert_eq!(
        cell.property("calc_computed_value")
            .and_then(GraphValue::as_str),
        Some("#DIV/0!")
    );
    assert_eq!(prop_int(cell, "calc_unresolved_references"), 2);
    assert!(cell.property("calc_host_functions").is_some());
    assert!(prop_bool(graph.workbook_node().expect("wb"), "calc_dirty"));
}

#[test]
fn overlay_ignores_unknown_sheets_and_cells_gracefully() {
    let workbook = sample_workbook();
    let base = WorkbookGraph::from_workbook(&workbook).graph;
    let bogus_sheet = teburu_core::ids::SheetId::derive(&[b"missing"]);
    let mut overlay = sample_overlay(&workbook);
    overlay.cells.insert(
        (bogus_sheet.clone(), addr("A1")),
        CellComputationState {
            authored: true,
            computed: true,
            computed_value: Some(ScalarComputationValue::Text("x".to_owned())),
            ..CellComputationState::default()
        },
    );
    overlay.spills.push(SpillOverlay {
        sheet_id: bogus_sheet,
        sheet_name: "Missing".to_owned(),
        anchor: addr("A1"),
        bounds: range("A1:B2"),
        rows: 2,
        cols: 2,
        status: "spilled".to_owned(),
        obstructed_by: None,
        children: Vec::new(),
    });
    let graph = base.apply_computation_overlay(&workbook, &overlay);
    graph.validate().expect("valid graph");
    assert!(graph.nodes().iter().all(|node| node.label != "Missing!A1"));
}

#[test]
fn overlay_spill_edge_validation_requires_metadata_properties() {
    let workbook = sample_workbook();
    let base = WorkbookGraph::from_workbook(&workbook).graph;
    let overlay = sample_overlay(&workbook);
    let graph = base.apply_computation_overlay(&workbook, &overlay);
    let mut edges = graph.edges().to_vec();
    let spill = edges
        .iter_mut()
        .find(|edge| edge.kind == EdgeKind::Spill)
        .expect("spill edge");
    spill.properties.remove("spill_status");
    let errors = validate_graph(graph.nodes(), &edges).expect_err("invalid spill edge");
    assert!(errors.iter().any(|error| matches!(
        error,
        teburu_graph::GraphInvariantError::MissingRequiredProperty {
            property: "spill_status",
            ..
        }
    )));
}

#[test]
fn overlay_dynamic_edges_preserve_distinct_base_reference_counts() {
    let workbook = sample_workbook();
    let sheet_id = workbook.sheets()[0].id().clone();
    let sheet_name = workbook.sheets()[0].name().as_str().to_owned();
    let base = WorkbookGraph::from_workbook(&workbook).graph;
    let mut overlay = GraphComputationOverlay::default();
    let target = teburu_core::RangeRef::parse_a1("A1:A2").expect("range");
    for (source_a1, func) in [("B1", "INDIRECT"), ("B2", "OFFSET")] {
        overlay.dynamic_edges.push(DynamicDependencyOverlay {
            dependent_sheet_id: sheet_id.clone(),
            dependent_address: addr(source_a1),
            function: func.to_owned(),
            target_sheet_id: sheet_id.clone(),
            target_sheet_name: sheet_name.clone(),
            bounds: target,
        });
    }
    let graph = base.apply_computation_overlay(&workbook, &overlay);
    graph.validate().expect("valid");
    for source_a1 in ["B1", "B2"] {
        let node = graph
            .cell_node(&sheet_id, addr(source_a1))
            .expect("source cell");
        let base_refs = base
            .outgoing_edges(&node.id)
            .filter(|edge| edge.kind == EdgeKind::References)
            .count();
        let dyn_edges: Vec<_> = graph
            .outgoing_edges(&node.id)
            .filter(|edge| {
                edge.kind == EdgeKind::References
                    && edge.properties.get("resolved_by_evaluation")
                        == Some(&GraphValue::Bool(true))
            })
            .collect();
        assert_eq!(dyn_edges.len(), 1);
        assert_eq!(dyn_edges[0].ordinal as usize, base_refs);
        assert_eq!(
            node.properties.get("formula_reference_count"),
            Some(&GraphValue::Int((base_refs + 1) as i64))
        );
        assert_eq!(
            node.properties.get("calc_dynamic_reference_count"),
            Some(&GraphValue::Int(1))
        );
    }
}
