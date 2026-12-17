//! Determinism, indexing, and invariant-validation tests for the graph crate.

mod common;

use common::*;
use teburu_core::diagnostic::DiagnosticCategory;
use teburu_core::ids::{NodeId, WorkbookId};
use teburu_core::sheet::Formula;
use teburu_core::value::CellValue;
use teburu_core::workbook::{DefinedNameScope, Workbook};
use teburu_graph::value::GraphValue;
use teburu_graph::{
    Edge, EdgeKind, GraphInvariantError, Node, NodeKind, WorkbookGraph, validate_graph,
};

fn sample_workbook(seed: &str) -> Workbook {
    let wb_id = workbook_id(seed);
    let mut sheet = make_sheet(&wb_id, "Data");
    set_number(&mut sheet, "A1", 1.0);
    set_number(&mut sheet, "A2", 2.0);
    set_formula(&mut sheet, "B1", "=SUM(A1:A2)");
    set_formula(&mut sheet, "B2", "=B1*2");
    let s_id = sheet_id(&wb_id, "Data");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    add_defined_name(
        &mut workbook,
        "Total",
        DefinedNameScope::Workbook,
        "Data!$B$2",
    );
    add_table(
        &mut workbook,
        1,
        "T",
        &s_id,
        "A1:B2",
        &["Input", "Output"],
        false,
    );
    add_external_link(&mut workbook, 1, "other.xlsx");
    workbook
}

#[test]
fn repeated_build_produces_identical_graph_and_diagnostics() {
    let first = WorkbookGraph::from_document(&build_doc(sample_workbook("repeat")));
    let second = WorkbookGraph::from_document(&build_doc(sample_workbook("repeat")));
    assert_eq!(first, second);
    assert_eq!(first.graph.nodes(), second.graph.nodes());
    assert_eq!(first.graph.edges(), second.graph.edges());
    assert_eq!(first.graph.node_count(), first.graph.nodes().len());
    assert_eq!(first.graph.edge_count(), first.graph.edges().len());
    assert_eq!(first.graph.validate(), Ok(()));
}

#[test]
fn node_and_edge_ids_are_stable_across_revisions_and_edits() {
    let wb_id = workbook_id("revision-stability");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_number(&mut sheet, "A1", 1.0);
    set_formula(&mut sheet, "B1", "=A1+1");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let mut doc = build_doc(workbook);
    let first = WorkbookGraph::from_document(&doc);
    let sheet_node_id = ids_sheet(&first.graph, "Sheet1");
    let a1_id = cell_id(&first.graph, "Sheet1", "A1");
    let b1_id = cell_id(&first.graph, "Sheet1", "B1");
    let range_id = referencing_edges(&first.graph, &b1_id)[0].to.clone();
    let revision_prop_before =
        prop_str(first.graph.workbook_node().expect("workbook"), "revision").to_owned();

    // Edit A1 value and add C1; all pre-existing IDs remain stable.
    let s_id = sheet_id(&workbook_id("revision-stability"), "Sheet1");
    doc.apply_edit(teburu_core::DocumentEdit::set_value(
        s_id.clone(),
        addr("A1"),
        CellValue::number(99.0).expect("finite"),
    ))
    .expect("edit value");
    doc.apply_edit(teburu_core::DocumentEdit::set_formula(
        s_id,
        addr("C1"),
        Formula::normal("=B1+Missing!A1"),
    ))
    .expect("edit formula");
    let second = WorkbookGraph::from_document(&doc);
    assert!(
        second
            .diagnostics
            .iter()
            .any(|d| d.code == "TB-GRAPH-REFERENCE-UNRESOLVED")
    );
    assert_eq!(ids_sheet(&second.graph, "Sheet1"), sheet_node_id);
    assert_eq!(cell_id(&second.graph, "Sheet1", "A1"), a1_id);
    assert_eq!(cell_id(&second.graph, "Sheet1", "B1"), b1_id);
    assert_eq!(
        referencing_edges(&second.graph, &b1_id)[0].to,
        range_id,
        "unchanged formula keeps its range node ID"
    );
    let revision_prop_after = prop_str(second.graph.workbook_node().expect("workbook"), "revision");
    assert_ne!(revision_prop_before, revision_prop_after);
    assert_eq!(revision_prop_after, "2");
    assert!(second.graph.cell_node_by_a1("Sheet1", "C1").is_some());
}

fn ids_sheet(graph: &WorkbookGraph, name: &str) -> NodeId {
    graph.sheet_node_by_name(name).expect("sheet").id.clone()
}

#[test]
fn user_supplied_workbook_id_is_part_of_derivation() {
    let wb_a = WorkbookId::derive(&[b"supplied-a"]);
    let mut first = Workbook::new(wb_a.clone());
    let mut sheet_a = make_sheet(&wb_a, "S");
    set_formula(&mut sheet_a, "A1", "=B1");
    first.add_sheet(sheet_a).expect("sheet");
    let graph_a = graph_for(first);

    let wb_b = WorkbookId::derive(&[b"supplied-b"]);
    let mut second = Workbook::new(wb_b.clone());
    let mut sheet_b = make_sheet(&wb_b, "S");
    set_formula(&mut sheet_b, "A1", "=B1");
    second.add_sheet(sheet_b).expect("sheet");
    let graph_b = graph_for(second);

    let cell_a = cell_id(&graph_a, "S", "A1");
    let cell_b = cell_id(&graph_b, "S", "A1");
    assert_ne!(cell_a, cell_b);
    assert_eq!(
        prop_str(graph_a.workbook_node().expect("wb"), "workbook_id"),
        wb_a.as_str()
    );
    assert_eq!(
        prop_str(graph_b.workbook_node().expect("wb"), "workbook_id"),
        wb_b.as_str()
    );
    assert_eq!(
        cell_a,
        teburu_graph::cell_node_id(
            &wb_a,
            &sheet_id(&wb_a, "S"),
            teburu_core::address::CellAddr::parse_a1("A1").expect("A1")
        )
    );
}

#[test]
fn cell_insertion_order_does_not_affect_graph_or_ids() {
    let wb_id = workbook_id("cell-order");
    let forward = {
        let mut sheet = make_sheet(&wb_id, "Sheet1");
        for (index, a1) in ["A1", "B1", "A2", "C3", "D4"].iter().enumerate() {
            set_number(&mut sheet, a1, (index + 1) as f64);
        }
        set_formula(&mut sheet, "E1", "=SUM(A1:A2)+C3");
        let mut workbook = Workbook::new(wb_id.clone());
        workbook.add_sheet(sheet).expect("sheet");
        workbook
    };
    let reverse = {
        let mut sheet = make_sheet(&wb_id, "Sheet1");
        for (index, a1) in ["D4", "C3", "A2", "B1", "A1"].iter().enumerate() {
            set_number(&mut sheet, a1, (5 - index) as f64);
        }
        set_formula(&mut sheet, "E1", "=SUM(A1:A2)+C3");
        let mut workbook = Workbook::new(wb_id.clone());
        workbook.add_sheet(sheet).expect("sheet");
        workbook
    };
    let graph_forward = graph_for(forward);
    let graph_reverse = graph_for(reverse);
    assert_eq!(graph_forward, graph_reverse);
    assert_eq!(graph_forward.nodes(), graph_reverse.nodes());
    assert_eq!(graph_forward.edges(), graph_reverse.edges());
}

#[test]
fn defined_name_and_table_insertion_order_does_not_affect_graph() {
    let wb_id = workbook_id("entity-order");
    let make = |reverse: bool| {
        let mut sheet = make_sheet(&wb_id, "Sheet1");
        set_number(&mut sheet, "A1", 1.0);
        set_formula(&mut sheet, "D1", "=Rate+SUM(Table1[Col])");
        let mut workbook = Workbook::new(wb_id.clone());
        workbook.add_sheet(sheet).expect("sheet");
        let names = [
            ("Rate", "Sheet1!$A$1"),
            ("Other", "Sheet1!$A$2"),
            ("Third", "Sheet1!$A$3"),
        ];
        let tables = [("Table1", "A1:B2"), ("Table2", "C1:D2")];
        let names_iter: Vec<_> = if reverse {
            names.iter().rev().collect()
        } else {
            names.iter().collect()
        };
        for (name, refers) in names_iter {
            add_defined_name(&mut workbook, name, DefinedNameScope::Workbook, refers);
        }
        let tables_iter: Vec<_> = if reverse {
            tables.iter().rev().collect()
        } else {
            tables.iter().collect()
        };
        let s_id = sheet_id(&wb_id, "Sheet1");
        for (index, (name, range_a1)) in tables_iter.into_iter().enumerate() {
            let id = if name == &"Table1" { 1 } else { 2 };
            let cols: &[&str] = &["Col", "B"];
            add_table(&mut workbook, id, name, &s_id, range_a1, cols, false);
            let _ = index;
        }
        let result = WorkbookGraph::from_document(&build_doc(workbook));
        result.graph
    };
    let forward = make(false);
    let reverse = make(true);
    assert_eq!(forward, reverse);
}

#[test]
fn graph_invariants_hold_for_projected_graph() {
    let result = WorkbookGraph::from_document(&build_doc(sample_workbook("invariants")));
    assert_eq!(result.graph.validate(), Ok(()));
    assert_eq!(
        validate_graph(result.graph.nodes(), result.graph.edges()),
        Ok(())
    );
    assert!(
        result
            .graph
            .nodes()
            .windows(2)
            .all(|pair| pair[0].id < pair[1].id)
    );
    assert!(
        result
            .graph
            .edges()
            .windows(2)
            .all(|pair| pair[0].id < pair[1].id)
    );
    let node_ids: std::collections::BTreeSet<_> = result
        .graph
        .nodes()
        .iter()
        .map(|node| node.id.clone())
        .collect();
    assert_eq!(node_ids.len(), result.graph.node_count());
    for edge in result.graph.edges() {
        assert!(node_ids.contains(&edge.from));
        assert!(node_ids.contains(&edge.to));
    }
    for node in result.graph.nodes() {
        assert!(node.properties.values().all(GraphValue::is_valid));
        assert!(!node.label.is_empty());
    }
    for edge in result.graph.edges() {
        assert!(edge.properties.values().all(GraphValue::is_valid));
    }
}

#[test]
fn validate_graph_detects_duplicate_unsorted_and_dangling_records() {
    let graph = graph_for(sample_workbook("validate-errors"));
    let nodes = graph.nodes().to_vec();
    let edges = graph.edges().to_vec();

    let mut duplicate_nodes = nodes.clone();
    duplicate_nodes.push(nodes[0].clone());
    let errors = validate_graph(&duplicate_nodes, &edges).expect_err("duplicate node");
    assert!(
        errors
            .iter()
            .any(|error| matches!(error, GraphInvariantError::DuplicateNodeId { .. }))
    );

    let mut reversed_nodes = nodes.clone();
    reversed_nodes.reverse();
    let errors = validate_graph(&reversed_nodes, &edges).expect_err("unsorted nodes");
    assert!(
        errors
            .iter()
            .any(|error| matches!(error, GraphInvariantError::NodesNotSorted { .. }))
    );

    let mut duplicate_edges = edges.clone();
    duplicate_edges.push(edges[0].clone());
    let errors = validate_graph(&nodes, &duplicate_edges).expect_err("duplicate edge");
    assert!(
        errors
            .iter()
            .any(|error| matches!(error, GraphInvariantError::DuplicateEdgeId { .. }))
    );

    let mut reversed_edges = edges.clone();
    reversed_edges.reverse();
    let errors = validate_graph(&nodes, &reversed_edges).expect_err("unsorted edges");
    assert!(
        errors
            .iter()
            .any(|error| matches!(error, GraphInvariantError::EdgesNotSorted { .. }))
    );

    let mut dangling = edges[0].clone();
    let missing = NodeId::derive(&[b"missing-endpoint"]);
    dangling.to = missing.clone();
    let errors = validate_graph(&nodes, &[dangling]).expect_err("missing endpoint");
    assert!(errors.iter().any(|error| matches!(
        error,
        GraphInvariantError::MissingEdgeEndpoint { missing: id, .. } if id == &missing
    )));
    assert!(!errors[0].to_string().is_empty());
}

#[test]
fn validate_graph_detects_property_type_and_finiteness_violations() {
    let graph = graph_for(sample_workbook("validate-properties"));
    let nodes = graph.nodes().to_vec();
    let edges = graph.edges().to_vec();

    let mut non_finite_nodes = nodes.clone();
    let mut node = non_finite_nodes[0].clone();
    node.properties
        .insert("bad_number".to_owned(), GraphValue::Number(f64::NAN));
    non_finite_nodes[0] = node;
    let errors = validate_graph(&non_finite_nodes, &edges).expect_err("non-finite");
    assert!(errors.iter().any(|error| matches!(
        error,
        GraphInvariantError::InvalidPropertyValue { property, .. } if property == "bad_number"
    )));

    let mut wrong_type = nodes.clone();
    let workbook_index = wrong_type
        .iter()
        .position(|node| node.kind == NodeKind::Workbook)
        .expect("workbook");
    wrong_type[workbook_index]
        .properties
        .insert("sheet_count".to_owned(), GraphValue::string("many"));
    let errors = validate_graph(&wrong_type, &edges).expect_err("wrong type");
    assert!(errors.iter().any(|error| matches!(
        error,
        GraphInvariantError::PropertyTypeMismatch {
            property: "sheet_count",
            expected: "integer",
            ..
        }
    )));

    let mut missing_property = nodes.clone();
    missing_property[workbook_index]
        .properties
        .remove("workbook_id");
    let errors = validate_graph(&missing_property, &edges).expect_err("missing property");
    assert!(errors.iter().any(|error| matches!(
        error,
        GraphInvariantError::MissingRequiredProperty {
            property: "workbook_id",
            ..
        }
    )));

    let mut malformed_edge = edges.clone();
    let reference_position = malformed_edge
        .iter()
        .position(|edge| edge.kind == EdgeKind::References)
        .expect("reference edge");
    malformed_edge[reference_position]
        .properties
        .remove("marker");
    let errors = validate_graph(&nodes, &malformed_edge).expect_err("missing edge property");
    assert!(errors.iter().any(|error| matches!(
        error,
        GraphInvariantError::MissingRequiredProperty {
            property: "marker",
            ..
        }
    )));
}

#[test]
fn adjacency_lists_are_deterministic_and_sorted() {
    let graph = graph_for(sample_workbook("adjacency"));
    for node in graph.nodes() {
        let mut outgoing: Vec<&Edge> = graph.outgoing_edges(&node.id).collect();
        outgoing.sort_by(|left, right| {
            left.to
                .cmp(&right.to)
                .then_with(|| left.kind.cmp(&right.kind))
                .then_with(|| left.ordinal.cmp(&right.ordinal))
                .then_with(|| left.id.cmp(&right.id))
        });
        let actual: Vec<&Edge> = graph.outgoing_edges(&node.id).collect();
        assert_eq!(actual, outgoing, "outgoing order for {}", node.id);

        let mut incoming: Vec<&Edge> = graph.incoming_edges(&node.id).collect();
        incoming.sort_by(|left, right| {
            left.from
                .cmp(&right.from)
                .then_with(|| left.kind.cmp(&right.kind))
                .then_with(|| left.ordinal.cmp(&right.ordinal))
                .then_with(|| left.id.cmp(&right.id))
        });
        let actual_in: Vec<&Edge> = graph.incoming_edges(&node.id).collect();
        assert_eq!(actual_in, incoming, "incoming order for {}", node.id);
        for edge in actual {
            assert_eq!(edge.from, node.id);
            assert!(graph.edge(&edge.id).is_some());
        }
        for edge in actual_in {
            assert_eq!(edge.to, node.id);
            assert!(graph.edge(&edge.id).is_some());
        }
    }

    let workbook = graph.workbook_node().expect("workbook");
    let mut sheet_edges: Vec<_> = graph
        .outgoing_edges(&workbook.id)
        .filter(|edge| {
            edge.kind == EdgeKind::Contains
                && graph
                    .node(&edge.to)
                    .is_some_and(|node| node.kind == NodeKind::Sheet)
        })
        .collect();
    sheet_edges.sort_by_key(|edge| edge.ordinal);
    assert!(!sheet_edges.is_empty());
    for (index, edge) in sheet_edges.iter().enumerate() {
        assert_eq!(edge.ordinal as usize, index);
        let sheet = graph.node(&edge.to).expect("sheet");
        assert_eq!(sheet.kind, NodeKind::Sheet);
        assert_eq!(prop_int(sheet, "tab_index") as usize, index);
        assert_eq!(edge.ordinal as usize, index);
    }

    let table = table_node(&graph, "T");
    let table_contains: Vec<_> = graph
        .outgoing_edges(&table.id)
        .filter(|edge| edge.kind == EdgeKind::Contains)
        .collect();
    assert_eq!(table_contains.len(), 2);
    let mut ordinals: Vec<u32> = table_contains.iter().map(|edge| edge.ordinal).collect();
    ordinals.sort_unstable();
    assert_eq!(ordinals, vec![0, 1]);
}

#[test]
fn lookup_helpers_and_kind_indexes_are_deterministic() {
    let graph = graph_for(sample_workbook("lookups"));
    for node in graph.nodes() {
        assert_eq!(graph.node(&node.id), Some(node));
    }
    for edge in graph.edges() {
        assert_eq!(graph.edge(&edge.id), Some(edge));
    }
    let sheet = graph
        .sheet_node_by_name("data")
        .expect("case-insensitive sheet");
    assert_eq!(prop_str(sheet, "name"), "Data");
    let by_id = graph
        .sheet_node(&sheet_id(&workbook_id("lookups"), "Data"))
        .expect("by id");
    assert_eq!(by_id.id, sheet.id);
    assert!(graph.sheet_node_by_name("missing").is_none());
    assert!(graph.node(&NodeId::derive(&[b"absent"])).is_none());

    let cell = graph.cell_node_by_a1("DATA", "b1").expect("cell lookup");
    assert_eq!(prop_str(cell, "address"), "B1");
    assert_eq!(graph.cell_node_by_name("Data", addr("B1")), Some(cell));
    assert!(graph.cell_node_by_a1("Data", "Z99").is_none());
    assert!(graph.cell_node_by_a1("bad", "A1").is_none());

    let mut previous: Option<NodeId> = None;
    for node in graph.nodes_of_kind(NodeKind::Cell) {
        assert_eq!(node.kind, NodeKind::Cell);
        if let Some(previous) = &previous {
            assert!(previous < &node.id);
        }
        previous = Some(node.id.clone());
    }
    let cells_by_ids: Vec<NodeId> = graph.node_ids_of_kind(NodeKind::Cell).cloned().collect();
    let cells_by_nodes: Vec<NodeId> = graph
        .nodes_of_kind(NodeKind::Cell)
        .map(|node| node.id.clone())
        .collect();
    assert_eq!(cells_by_ids, cells_by_nodes);
    let neighbors = graph.neighbors(&cell.id);
    assert!(neighbors.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(neighbors.contains(&sheet.id));
}

#[test]
fn memory_estimate_is_deterministic_and_huge_ranges_stay_compact() {
    let wb_id = workbook_id("memory");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "A1", "=SUM(A:XFD)");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let graph = graph_for(workbook);

    assert_eq!(graph.nodes_of_kind(NodeKind::Cell).count(), 1);
    assert_eq!(graph.nodes_of_kind(NodeKind::Range).count(), 1);
    let range = range_nodes(&graph)[0];
    assert_eq!(
        prop_int(range, "cell_count"),
        i64::from(teburu_core::MAX_ROWS) * i64::from(teburu_core::MAX_COLS)
    );
    let estimate = graph.memory_estimate_bytes();
    assert!(estimate > 0);
    assert!(estimate < 200_000, "compact graph estimate was {estimate}");
    assert_eq!(estimate, graph.memory_estimate_bytes());
    assert_eq!(graph.edges_of_kind(EdgeKind::References).count(), 1);
}

#[test]
fn graph_equality_is_structural_not_identity() {
    let first = graph_for(sample_workbook("equality"));
    let second = graph_for(sample_workbook("equality"));
    assert_eq!(first, second);
    assert_eq!(first.clone(), first);
    let mut different = sample_workbook("equality");
    let sheet = different
        .sheet_mut(&sheet_id(&workbook_id("equality"), "Data"))
        .expect("sheet");
    sheet
        .data_mut()
        .set_value(addr("A1"), CellValue::number(123.0).expect("finite"));
    let third = graph_for(different);
    assert_ne!(first, third);
    assert_eq!(first.nodes().len(), third.nodes().len());
    assert_ne!(first.nodes(), third.nodes());
}

#[test]
fn diagnostic_properties_are_typed_and_categorized() {
    let result = WorkbookGraph::from_document(&build_doc(sample_workbook("diag-category")));
    for diagnostic in &result.diagnostics {
        assert_eq!(diagnostic.category, DiagnosticCategory::Graph);
        assert!(diagnostic.code.starts_with("TB-GRAPH-"));
        assert!(!diagnostic.message.is_empty());
    }
}

#[test]
fn graph_can_be_rebuilt_from_imported_workbook_model_without_mutating_inputs() {
    let workbook = sample_workbook("pure-projection");
    let snapshot = workbook.clone();
    let doc = build_doc(workbook);
    let doc_snapshot = doc.clone();
    let first = WorkbookGraph::from_document(&doc);
    let second = build_workbook_graph_reexport(&doc);
    assert_eq!(first, second);
    assert_eq!(doc, doc_snapshot);
    assert_eq!(doc.workbook(), &snapshot);
}

fn build_workbook_graph_reexport(
    doc: &teburu_core::WorkbookDocument,
) -> teburu_graph::GraphBuildResult {
    teburu_graph::build_workbook_graph(doc)
}

#[test]
fn manual_node_and_edge_constructors_work_with_validation() {
    let node = Node::new(
        NodeId::derive(&[b"manual"]),
        NodeKind::Workbook,
        "manual",
        std::collections::BTreeMap::from([
            ("workbook_id".to_owned(), GraphValue::string("wb_x")),
            ("revision".to_owned(), GraphValue::string("0")),
            ("calc_mode".to_owned(), GraphValue::string("automatic")),
            ("date_system".to_owned(), GraphValue::string("1900")),
            ("iterate".to_owned(), GraphValue::Bool(false)),
            ("iterate_count".to_owned(), GraphValue::Int(100)),
            ("iterate_delta".to_owned(), GraphValue::Number(0.001)),
            ("full_calc_on_load".to_owned(), GraphValue::Bool(false)),
            ("sheet_count".to_owned(), GraphValue::Int(0)),
            ("cell_count".to_owned(), GraphValue::Int(0)),
            ("defined_name_count".to_owned(), GraphValue::Int(0)),
            ("table_count".to_owned(), GraphValue::Int(0)),
            ("external_workbook_count".to_owned(), GraphValue::Int(0)),
        ]),
    );
    assert_eq!(node.property("sheet_count"), Some(&GraphValue::Int(0)));
    let edge_id = teburu_core::ids::EdgeId::derive(&[b"manual-edge"]);
    let edge = Edge::new(
        edge_id,
        node.id.clone(),
        node.id.clone(),
        EdgeKind::Contains,
        0,
        std::collections::BTreeMap::new(),
    );
    assert_eq!(edge.property("missing"), None);
    assert_eq!(validate_graph(&[node], &[edge]), Ok(()));
    let _ = DefinedNameScope::Workbook;
}

#[test]
fn shared_property_records_preserve_links_before_and_after_traversal() {
    let wb_id = workbook_id("shared-projection");
    let mut sheet = make_sheet(&wb_id, "Data");
    let id = sheet.id().clone();
    for row in 1..=4096 {
        set_number(&mut sheet, &format!("A{row}"), f64::from(row));
    }
    // These IDs share the cached prefix and sort in reverse address order.
    set_number(&mut sheet, "A56771", 3.0);
    set_number(&mut sheet, "A68168", 4.0);
    set_formula(&mut sheet, "B1", "=A1*2");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let graph = WorkbookGraph::from_workbook(&workbook).graph;
    let shared = graph.clone();
    let source = graph.cell_node_id(&id, addr("A1")).expect("input");
    let output = graph.cell_node_id(&id, addr("B1")).expect("formula");
    let compact = graph.memory_estimate_bytes();
    assert_eq!(
        graph.direct_dependents(source),
        std::slice::from_ref(output)
    );
    assert_eq!(graph.nodes().len(), graph.node_count());
    assert_eq!(graph.edges().len(), graph.edge_count());
    assert!(std::ptr::eq(graph.nodes(), shared.nodes()));
    assert!(std::ptr::eq(graph.edges(), shared.edges()));
    let records = graph.memory_estimate_bytes();
    assert!(records > compact);
    let first = graph.cell_node_id(&id, addr("A56771")).expect("first");
    let last = graph.cell_node_id(&id, addr("A68168")).expect("last");
    assert_eq!(&first.as_str()[..11], &last.as_str()[..11]);
    assert!(first > last);
    assert_eq!(graph.validate(), Ok(()));
    for node in graph.nodes() {
        assert_eq!(graph.node(&node.id), Some(node));
    }
    for edge in graph.edges() {
        assert_eq!(graph.edge(&edge.id), Some(edge));
    }
    assert_eq!(graph.memory_estimate_bytes(), records);
    assert_eq!(shared.nodes_of_kind(NodeKind::Cell).count(), 4099);
    assert!(graph.memory_estimate_bytes() > records);
    assert_eq!(
        graph.direct_dependents(source),
        std::slice::from_ref(output)
    );
    assert_eq!(
        graph.direct_precedents(output),
        std::slice::from_ref(source)
    );
}
