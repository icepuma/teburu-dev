//! Traversal, dependency analysis, cycle, and subgraph tests.

mod common;

use common::*;
use teburu_core::ids::NodeId;
use teburu_core::workbook::{DefinedNameScope, Workbook};
use teburu_graph::{Direction, EdgeKind, NodeKind, WorkbookGraph};

fn sorted(mut ids: Vec<NodeId>) -> Vec<NodeId> {
    ids.sort();
    ids.dedup();
    ids
}

fn chain_workbook(seed: &str) -> Workbook {
    let wb_id = workbook_id(seed);
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_number(&mut sheet, "A1", 1.0);
    set_formula(&mut sheet, "B1", "=A1+1");
    set_formula(&mut sheet, "C1", "=B1+1");
    set_formula(&mut sheet, "D1", "=C1+1");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    workbook
}

#[test]
fn direct_precedents_and_dependents_resolve_ranges_to_present_cells() {
    let wb_id = workbook_id("direct-deps");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_number(&mut sheet, "A1", 1.0);
    set_number(&mut sheet, "A2", 2.0);
    set_formula(&mut sheet, "B1", "=SUM(A1:A2)");
    set_formula(&mut sheet, "C1", "=B1*2");
    set_formula(&mut sheet, "D1", "=C1+B1");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let graph = graph_for(workbook);

    let a1 = cell_id(&graph, "Sheet1", "A1");
    let a2 = cell_id(&graph, "Sheet1", "A2");
    let b1 = cell_id(&graph, "Sheet1", "B1");
    let c1 = cell_id(&graph, "Sheet1", "C1");
    let d1 = cell_id(&graph, "Sheet1", "D1");

    assert_eq!(
        graph.direct_precedents(&b1),
        sorted(vec![a1.clone(), a2.clone()])
    );
    assert_eq!(graph.direct_precedents(&c1), vec![b1.clone()]);
    assert_eq!(graph.direct_dependents(&a1), vec![b1.clone()]);
    assert_eq!(graph.direct_dependents(&a2), vec![b1.clone()]);
    assert_eq!(
        graph.direct_dependents(&b1),
        sorted(vec![c1.clone(), d1.clone()])
    );
    assert_eq!(
        graph.direct_precedents(&d1),
        sorted(vec![b1.clone(), c1.clone()])
    );

    let range_edge = &referencing_edges(&graph, &b1)[0];
    let range = &range_edge.to;
    assert_eq!(graph.direct_dependents(range), vec![b1.clone()]);
    assert_eq!(graph.direct_precedents(range), sorted(vec![a1, a2]));
}

#[test]
fn traversal_through_defined_names_reaches_target_cells_and_dependents() {
    let wb_id = workbook_id("name-traversal");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_number(&mut sheet, "A1", 5.0);
    set_formula(&mut sheet, "B1", "=Rate*2");
    set_formula(&mut sheet, "C1", "=B1+1");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    add_defined_name(
        &mut workbook,
        "Rate",
        DefinedNameScope::Workbook,
        "Sheet1!$A$1",
    );
    let graph = graph_for(workbook);

    let a1 = cell_id(&graph, "Sheet1", "A1");
    let b1 = cell_id(&graph, "Sheet1", "B1");
    let c1 = cell_id(&graph, "Sheet1", "C1");
    let name = defined_name_node(&graph, "Rate");

    assert_eq!(graph.direct_precedents(&b1), vec![a1.clone()]);
    assert_eq!(graph.direct_precedents(&name.id), vec![a1.clone()]);
    assert_eq!(graph.direct_dependents(&name.id), vec![b1.clone()]);
    assert_eq!(graph.direct_dependents(&a1), vec![b1.clone()]);
    assert_eq!(
        graph.transitive_dependents(&a1),
        sorted(vec![b1.clone(), c1.clone()])
    );
    assert_eq!(graph.transitive_precedents(&c1), sorted(vec![a1, b1]));
}

#[test]
fn transitive_precedents_and_dependents_follow_chain_and_exclude_start() {
    let graph = graph_for(chain_workbook("transitive-chain"));
    let a1 = cell_id(&graph, "Sheet1", "A1");
    let b1 = cell_id(&graph, "Sheet1", "B1");
    let c1 = cell_id(&graph, "Sheet1", "C1");
    let d1 = cell_id(&graph, "Sheet1", "D1");

    assert_eq!(
        graph.transitive_precedents(&d1),
        sorted(vec![a1.clone(), b1.clone(), c1.clone()])
    );
    assert_eq!(graph.transitive_precedents(&a1), Vec::new());
    assert_eq!(
        graph.transitive_dependents(&a1),
        sorted(vec![b1.clone(), c1.clone(), d1.clone()])
    );
    assert_eq!(graph.transitive_dependents(&d1), Vec::new());
    assert_eq!(graph.direct_precedents(&d1), vec![c1.clone()]);
    assert_eq!(graph.transitive_precedents(&b1), vec![a1]);
    assert_eq!(graph.transitive_dependents(&c1), vec![d1]);
}

#[test]
fn impact_set_merges_multiple_inputs_and_excludes_inputs() {
    let wb_id = workbook_id("impact");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_number(&mut sheet, "A1", 1.0);
    set_number(&mut sheet, "A2", 2.0);
    set_number(&mut sheet, "A3", 3.0);
    set_formula(&mut sheet, "B1", "=A1+A2");
    set_formula(&mut sheet, "C1", "=B1*2");
    set_formula(&mut sheet, "D1", "=C1+1");
    set_formula(&mut sheet, "E1", "=A3*2");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let graph = graph_for(workbook);

    let a1 = cell_id(&graph, "Sheet1", "A1");
    let a2 = cell_id(&graph, "Sheet1", "A2");
    let a3 = cell_id(&graph, "Sheet1", "A3");
    let b1 = cell_id(&graph, "Sheet1", "B1");
    let c1 = cell_id(&graph, "Sheet1", "C1");
    let d1 = cell_id(&graph, "Sheet1", "D1");
    let e1 = cell_id(&graph, "Sheet1", "E1");

    assert_eq!(
        graph.impact_set(std::slice::from_ref(&a1)),
        sorted(vec![b1.clone(), c1.clone(), d1.clone()])
    );
    assert_eq!(
        graph.impact_set(&[a1.clone(), a2.clone()]),
        sorted(vec![b1.clone(), c1.clone(), d1.clone()])
    );
    assert_eq!(
        graph.impact_set(&[a1.clone(), a3.clone()]),
        sorted(vec![b1, c1, d1, e1])
    );
    assert!(graph.impact_set(&[a2]).iter().all(|id| id != &a1));
}

#[test]
fn impact_set_accepts_range_and_name_inputs() {
    let wb_id = workbook_id("impact-non-cell");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_number(&mut sheet, "A1", 1.0);
    set_number(&mut sheet, "A2", 2.0);
    set_formula(&mut sheet, "B1", "=SUM(Region)");
    set_formula(&mut sheet, "C1", "=B1+1");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    add_defined_name(
        &mut workbook,
        "Region",
        DefinedNameScope::Workbook,
        "Sheet1!$A$1:$A$2",
    );
    let graph = graph_for(workbook);

    let b1 = cell_id(&graph, "Sheet1", "B1");
    let c1 = cell_id(&graph, "Sheet1", "C1");
    let name = defined_name_node(&graph, "Region");
    let range_id = graph
        .outgoing_edges(&name.id)
        .find(|edge| edge.kind == EdgeKind::Defines)
        .expect("defines edge")
        .to
        .clone();
    assert_eq!(
        graph.impact_set(&[range_id]),
        sorted(vec![b1.clone(), c1.clone()])
    );
    assert!(graph.direct_precedents(&name.id).len() == 2);
    assert_eq!(
        graph.impact_set(std::slice::from_ref(&name.id)),
        sorted(vec![b1.clone(), c1.clone()])
    );
    assert_eq!(graph.direct_dependents(&name.id), vec![b1]);
}

#[test]
fn direct_precedents_handle_3d_and_structured_table_ranges() {
    let wb_id = workbook_id("traversal-3d-table");
    let mut s1 = make_sheet(&wb_id, "Sheet1");
    set_number(&mut s1, "A1", 1.0);
    set_value(&mut s1, "C1", teburu_core::value::CellValue::text("Item"));
    set_value(&mut s1, "D1", teburu_core::value::CellValue::text("Amount"));
    set_number(&mut s1, "C2", 2.0);
    set_number(&mut s1, "D2", 10.0);
    set_number(&mut s1, "C3", 3.0);
    set_number(&mut s1, "D3", 20.0);
    let mut s2 = make_sheet(&wb_id, "Sheet2");
    set_number(&mut s2, "A1", 4.0);
    let mut s3 = make_sheet(&wb_id, "Sheet3");
    set_formula(&mut s3, "B1", "=SUM(Sheet1:Sheet2!A1)+SUM(Sales[Amount])");
    let s1_id = sheet_id(&wb_id, "Sheet1");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(s1).expect("s1");
    workbook.add_sheet(s2).expect("s2");
    workbook.add_sheet(s3).expect("s3");
    add_table(
        &mut workbook,
        1,
        "Sales",
        &s1_id,
        "C1:D3",
        &["Item", "Amount"],
        false,
    );
    let graph = graph_for(workbook);

    let b1 = cell_id(&graph, "Sheet3", "B1");
    let precedents = graph.direct_precedents(&b1);
    for (sheet, a1) in [
        ("Sheet1", "A1"),
        ("Sheet2", "A1"),
        ("Sheet1", "D2"),
        ("Sheet1", "D3"),
    ] {
        assert!(
            precedents.contains(&cell_id(&graph, sheet, a1)),
            "missing precedent {sheet}!{a1}"
        );
    }
    assert_eq!(precedents.len(), 4);

    let table = table_node(&graph, "Sales");
    let table_precedents = graph.direct_precedents(&table.id);
    assert_eq!(table_precedents.len(), 6);
    let amount_column = table_column_node(&graph, "Sales", "Amount");
    let column_precedents = graph.direct_precedents(&amount_column.id);
    assert_eq!(
        column_precedents,
        sorted(vec![
            cell_id(&graph, "Sheet1", "D1"),
            cell_id(&graph, "Sheet1", "D2"),
            cell_id(&graph, "Sheet1", "D3"),
        ])
    );
}

#[test]
fn dynamic_external_blank_and_unresolved_refs_create_no_cell_precedents() {
    let wb_id = workbook_id("no-deps");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "A1", "=INDIRECT(\"B1\")");
    set_formula(&mut sheet, "A2", "=[1]Sheet1!C1");
    set_formula(&mut sheet, "A3", "=SUM(Z1:Z100)");
    set_formula(&mut sheet, "A4", "=MissingName");
    let mut workbook = Workbook::new(wb_id);
    add_external_link(&mut workbook, 1, "book.xlsx");
    workbook.add_sheet(sheet).expect("sheet");
    let (graph, _diagnostics) = graph_and_diagnostics(workbook);

    for a1 in ["A1", "A2", "A3", "A4"] {
        let id = cell_id(&graph, "Sheet1", a1);
        assert!(
            graph.direct_precedents(&id).is_empty(),
            "{a1} should have no present cell precedents"
        );
        assert_eq!(referencing_edges(&graph, &id).len(), 1);
    }
    assert!(
        graph
            .direct_dependents(&cell_id(&graph, "Sheet1", "A1"))
            .is_empty()
    );
}

#[test]
fn cycles_and_scc_detect_two_cell_cycle_and_self_loop() {
    let wb_id = workbook_id("cycles");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "A1", "=B1");
    set_formula(&mut sheet, "B1", "=A1");
    set_formula(&mut sheet, "C1", "=A1+1");
    set_formula(&mut sheet, "D1", "=D1+1");
    set_number(&mut sheet, "E1", 1.0);
    set_formula(&mut sheet, "F1", "=E1+1");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let graph = graph_for(workbook);

    let a1 = cell_id(&graph, "Sheet1", "A1");
    let b1 = cell_id(&graph, "Sheet1", "B1");
    let c1 = cell_id(&graph, "Sheet1", "C1");
    let d1 = cell_id(&graph, "Sheet1", "D1");
    assert!(graph.has_cycle());
    let cycles = graph.cycles();
    assert_eq!(cycles.len(), 2);
    assert!(cycles.contains(&sorted(vec![a1.clone(), b1.clone()])));
    assert!(cycles.contains(&vec![d1.clone()]));
    assert!(cycles.windows(2).all(|pair| pair[0][0] < pair[1][0]));
    assert_eq!(cycles, graph.cycles());
    assert!(!cycles.iter().flatten().any(|id| id == &c1));

    let sccs = graph.strongly_connected_components();
    assert_eq!(sccs.len(), 5);
    assert!(
        sccs.iter()
            .any(|component| component == &sorted(vec![a1.clone(), b1.clone()]))
    );
    assert!(sccs.iter().any(|component| component == &vec![d1.clone()]));
    assert!(
        sccs.iter()
            .all(|component| component.windows(2).all(|pair| pair[0] < pair[1]))
    );
    let error = graph.topological_order().expect_err("cycle prevents order");
    assert_eq!(error.cycles, graph.cycles());
    assert!(error.to_string().contains("cyclic"));
}

#[test]
fn transitive_cycle_traversal_is_safe_and_excludes_start_node() {
    let wb_id = workbook_id("cycle-transitive");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "A1", "=B1");
    set_formula(&mut sheet, "B1", "=A1");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let graph = graph_for(workbook);
    let a1 = cell_id(&graph, "Sheet1", "A1");
    let b1 = cell_id(&graph, "Sheet1", "B1");

    assert_eq!(graph.transitive_precedents(&a1), vec![b1.clone()]);
    assert_eq!(graph.transitive_dependents(&a1), vec![b1.clone()]);
    assert_eq!(
        graph.impact_set(std::slice::from_ref(&a1)),
        vec![b1.clone()]
    );
    assert_eq!(graph.direct_precedents(&a1), vec![b1.clone()]);
    assert_eq!(graph.direct_precedents(&b1), vec![a1]);
}

#[test]
fn topological_order_is_dependency_first_and_tie_breaks_by_node_id() {
    let wb_id = workbook_id("topo");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_number(&mut sheet, "A1", 1.0);
    set_formula(&mut sheet, "B1", "=A1+1");
    set_formula(&mut sheet, "C1", "=A1+2");
    set_formula(&mut sheet, "D1", "=B1+C1");
    let mut workbook = Workbook::new(wb_id.clone());
    workbook.add_sheet(sheet).expect("sheet");
    let graph = graph_for(workbook);

    let order = graph.topological_order().expect("acyclic order");
    let a1 = cell_id(&graph, "Sheet1", "A1");
    let b1 = cell_id(&graph, "Sheet1", "B1");
    let c1 = cell_id(&graph, "Sheet1", "C1");
    let d1 = cell_id(&graph, "Sheet1", "D1");
    assert_eq!(order.len(), 4);
    let position = |id: &NodeId| order.iter().position(|item| item == id).expect("in order");
    assert!(position(&a1) < position(&b1));
    assert!(position(&a1) < position(&c1));
    assert!(position(&b1) < position(&d1));
    assert!(position(&c1) < position(&d1));
    if b1 < c1 {
        assert!(position(&b1) < position(&c1));
    } else {
        assert!(position(&c1) < position(&b1));
    }
    assert_eq!(order, graph.topological_order().expect("repeatable"));

    // Insert cells in reverse order: same IDs and same deterministic order.
    let mut reverse_sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut reverse_sheet, "D1", "=B1+C1");
    set_formula(&mut reverse_sheet, "C1", "=A1+2");
    set_formula(&mut reverse_sheet, "B1", "=A1+1");
    set_number(&mut reverse_sheet, "A1", 1.0);
    let mut reverse_workbook = Workbook::new(wb_id);
    reverse_workbook.add_sheet(reverse_sheet).expect("sheet");
    let reverse_graph = graph_for(reverse_workbook);
    assert_eq!(reverse_graph.topological_order(), Ok(order));
}

#[test]
fn topological_order_handles_value_only_workbook_sorted_by_node_id() {
    let wb_id = workbook_id("topo-values");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_number(&mut sheet, "C3", 3.0);
    set_number(&mut sheet, "A1", 1.0);
    set_number(&mut sheet, "B2", 2.0);
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let graph = graph_for(workbook);
    let order = graph.topological_order().expect("value order");
    let mut expected: Vec<NodeId> = graph
        .nodes_of_kind(NodeKind::Cell)
        .map(|node| node.id.clone())
        .collect();
    expected.sort();
    assert_eq!(order, expected);
    assert!(!graph.has_cycle());
    assert!(graph.cycles().is_empty());
}

#[test]
fn topological_order_returns_cycle_error_instead_of_partial_order() {
    let graph = graph_for(chain_workbook_with_cycle());
    let error = graph.topological_order().expect_err("must fail on cycle");
    assert!(!error.cycles.is_empty());
    assert_eq!(error.cycles, graph.cycles());
}

fn chain_workbook_with_cycle() -> Workbook {
    let wb_id = workbook_id("topo-cycle");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "A1", "=B1");
    set_formula(&mut sheet, "B1", "=A1");
    set_formula(&mut sheet, "C1", "=A1");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    workbook
}

#[test]
fn neighborhood_depth_and_direction_are_deterministic_and_bounded() {
    let wb_id = workbook_id("neighborhood");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_number(&mut sheet, "A1", 1.0);
    set_formula(&mut sheet, "B1", "=A1+1");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let graph = graph_for(workbook);
    let b1 = cell_id(&graph, "Sheet1", "B1");
    let a1 = cell_id(&graph, "Sheet1", "A1");
    let sheet_node = graph.sheet_node_by_name("Sheet1").expect("sheet");
    let range_id = referencing_edges(&graph, &b1)[0].to.clone();

    assert_eq!(
        graph.neighborhood(std::slice::from_ref(&b1), 0, Direction::Both),
        vec![b1.clone()]
    );
    assert_eq!(
        graph.neighborhood(std::slice::from_ref(&b1), 1, Direction::Outgoing),
        sorted(vec![b1.clone(), range_id.clone()])
    );
    assert_eq!(
        graph.neighborhood(std::slice::from_ref(&b1), 1, Direction::Incoming),
        sorted(vec![b1.clone(), sheet_node.id.clone()])
    );
    assert_eq!(
        graph.neighborhood(std::slice::from_ref(&b1), 1, Direction::Both),
        sorted(vec![b1.clone(), sheet_node.id.clone(), range_id.clone()])
    );
    assert_eq!(
        graph.neighborhood(std::slice::from_ref(&sheet_node.id), 1, Direction::Outgoing),
        sorted(vec![sheet_node.id.clone(), a1, b1.clone()])
    );
    assert_eq!(
        graph.neighborhood(&[NodeId::derive(&[b"unknown"])], 3, Direction::Both),
        Vec::new()
    );
    assert_eq!(
        graph.neighborhood(std::slice::from_ref(&b1), 2, Direction::Both),
        graph.neighborhood(&[b1], 2, Direction::Both)
    );
}

#[test]
fn induced_subgraph_and_depth_subgraph_are_valid_deterministic_views() {
    let wb_id = workbook_id("subgraph");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_number(&mut sheet, "A1", 1.0);
    set_formula(&mut sheet, "B1", "=A1+1");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let graph = graph_for(workbook);
    let b1 = cell_id(&graph, "Sheet1", "B1");
    let range_id = referencing_edges(&graph, &b1)[0].to.clone();
    let sheet_node = graph
        .sheet_node_by_name("Sheet1")
        .expect("sheet")
        .id
        .clone();

    let induced = graph.induced_subgraph(&[b1.clone(), range_id.clone(), sheet_node.clone()]);
    assert_eq!(induced.nodes.len(), 3);
    assert_eq!(
        induced.node_ids(),
        sorted(vec![b1.clone(), range_id.clone(), sheet_node.clone()])
    );
    assert_eq!(induced.edges.len(), 2);
    assert!(
        induced
            .edges
            .iter()
            .any(|edge| edge.kind == EdgeKind::Contains && edge.to == b1)
    );
    assert!(
        induced
            .edges
            .iter()
            .any(|edge| edge.kind == EdgeKind::References && edge.to == range_id)
    );
    assert_eq!(induced.validate(), Ok(()));
    assert_eq!(
        induced,
        graph.subgraph(&[b1.clone(), range_id.clone(), sheet_node.clone()], None)
    );

    let depth_one = graph.subgraph(std::slice::from_ref(&b1), Some(1));
    assert_eq!(depth_one.nodes.len(), 3);
    assert_eq!(depth_one.edges.len(), 2);
    assert_eq!(depth_one.validate(), Ok(()));
    assert_eq!(
        depth_one,
        graph.subgraph(std::slice::from_ref(&b1), Some(1))
    );

    // Unknown/duplicate seeds do not create phantom nodes.
    let deduped = graph.induced_subgraph(&[b1.clone(), b1.clone(), NodeId::derive(&[b"nope"])]);
    assert_eq!(deduped.nodes.len(), 1);
    assert!(deduped.edges.is_empty());
    assert_eq!(deduped.validate(), Ok(()));
}

#[test]
fn neighbors_and_edge_iterators_handle_unknown_node_ids() {
    let graph = graph_for(chain_workbook("neighbors"));
    let unknown = NodeId::derive(&[b"not-in-graph"]);
    assert_eq!(graph.outgoing_edges(&unknown).count(), 0);
    assert_eq!(graph.incoming_edges(&unknown).count(), 0);
    assert!(graph.neighbors(&unknown).is_empty());
    assert!(graph.direct_precedents(&unknown).is_empty());
    assert!(graph.direct_dependents(&unknown).is_empty());
    assert!(graph.transitive_precedents(&unknown).is_empty());
    assert!(graph.transitive_dependents(&unknown).is_empty());
    assert_eq!(graph.impact_set(std::slice::from_ref(&unknown)), Vec::new());
    assert!(graph.subgraph(&[unknown], Some(2)).nodes.is_empty());

    let sheet = graph.sheet_node_by_name("Sheet1").expect("sheet");
    let cells: Vec<NodeId> = graph
        .outgoing_edges(&sheet.id)
        .filter(|edge| edge.kind == EdgeKind::Contains)
        .map(|edge| edge.to.clone())
        .collect();
    assert_eq!(cells.len(), 4);
    let neighbors = graph.neighbors(&cells[0]);
    assert!(neighbors.windows(2).all(|pair| pair[0] < pair[1]));
}

#[test]
fn defined_name_with_constant_has_no_precedents_or_dependents() {
    let wb_id = workbook_id("name-constant-traversal");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "A1", "=Five");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    add_defined_name(&mut workbook, "Five", DefinedNameScope::Workbook, "5");
    let graph = graph_for(workbook);
    let name = defined_name_node(&graph, "Five");
    let a1 = cell_id(&graph, "Sheet1", "A1");
    assert!(graph.direct_precedents(&a1).is_empty());
    assert!(graph.direct_precedents(&name.id).is_empty());
    assert!(graph.transitive_precedents(&a1).is_empty());
    assert_eq!(graph.direct_dependents(&name.id), vec![a1]);
}

#[test]
fn shared_range_dependents_include_all_formulas_and_blank_range_has_no_cells() {
    let wb_id = workbook_id("shared-range-deps");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_number(&mut sheet, "A1", 1.0);
    set_formula(&mut sheet, "B1", "=SUM(A1:A2)");
    set_formula(&mut sheet, "B2", "=SUM($A$1:$A$2)");
    set_formula(&mut sheet, "B3", "=SUM(Z1:Z99)");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let graph = graph_for(workbook);

    let b1 = cell_id(&graph, "Sheet1", "B1");
    let b2 = cell_id(&graph, "Sheet1", "B2");
    let b3 = cell_id(&graph, "Sheet1", "B3");
    let range1 = referencing_edges(&graph, &b1)[0].to.clone();
    assert_eq!(referencing_edges(&graph, &b2)[0].to, range1);
    assert_eq!(
        graph.direct_dependents(&range1),
        sorted(vec![b1.clone(), b2.clone()])
    );
    assert_eq!(
        graph.direct_precedents(&range1),
        vec![cell_id(&graph, "Sheet1", "A1")]
    );

    let blank_range = referencing_edges(&graph, &b3)[0].to.clone();
    assert!(graph.direct_precedents(&blank_range).is_empty());
    assert_eq!(graph.direct_dependents(&blank_range), vec![b3]);
}

#[test]
fn dependency_queries_do_not_treat_structural_edges_as_dependencies() {
    let graph = graph_for(chain_workbook("structural-not-dependency"));
    let workbook = graph.workbook_node().expect("workbook");
    let sheet = graph.sheet_node_by_name("Sheet1").expect("sheet");
    assert!(graph.direct_precedents(&workbook.id).is_empty());
    assert!(graph.direct_dependents(&workbook.id).is_empty());
    assert!(graph.direct_precedents(&sheet.id).is_empty());
    assert!(graph.direct_dependents(&sheet.id).is_empty());
    assert!(
        !graph
            .outgoing_edges(&sheet.id)
            .collect::<Vec<_>>()
            .is_empty()
    );
}

#[test]
fn traversal_results_are_independent_of_workbook_construction_order() {
    let make = |reverse: bool| {
        let wb_id = workbook_id("traversal-order");
        let mut sheet = make_sheet(&wb_id, "Sheet1");
        if reverse {
            set_formula(&mut sheet, "D1", "=C1+1");
            set_formula(&mut sheet, "C1", "=B1+1");
            set_formula(&mut sheet, "B1", "=A1+1");
            set_number(&mut sheet, "A1", 1.0);
        } else {
            set_number(&mut sheet, "A1", 1.0);
            set_formula(&mut sheet, "B1", "=A1+1");
            set_formula(&mut sheet, "C1", "=B1+1");
            set_formula(&mut sheet, "D1", "=C1+1");
        }
        let mut workbook = Workbook::new(wb_id);
        workbook.add_sheet(sheet).expect("sheet");
        graph_for(workbook)
    };
    let first = make(false);
    let second = make(true);
    assert_eq!(first, second);
    let a1 = cell_id(&first, "Sheet1", "A1");
    let d1 = cell_id(&first, "Sheet1", "D1");
    assert_eq!(
        first.transitive_dependents(&a1),
        second.transitive_dependents(&a1)
    );
    assert_eq!(
        first.transitive_precedents(&d1),
        second.transitive_precedents(&d1)
    );
    assert_eq!(first.topological_order(), second.topological_order());
    assert_eq!(
        first.impact_set(&[a1]),
        second.impact_set(&[cell_id(&second, "Sheet1", "A1")])
    );
}

#[test]
fn sut_subgraph_round_trips_validation_after_extraction() {
    let graph = graph_for(chain_workbook("subgraph-roundtrip"));
    let workbook = graph.workbook_node().expect("workbook").id.clone();
    let subgraph = graph.subgraph(&[workbook], Some(5));
    assert_eq!(subgraph.validate(), Ok(()));
    // Depth 5 reaches workbook -> sheet -> cells but not ranges/name targets.
    assert!(
        subgraph
            .node_ids()
            .contains(&cell_id(&graph, "Sheet1", "A1"))
    );
    let subgraph_again = graph.subgraph(
        &[graph.workbook_node().expect("workbook").id.clone()],
        Some(5),
    );
    assert_eq!(subgraph, subgraph_again);
    let _ = WorkbookGraph::from_document;
}

// Every row of column B reads all of column A.
fn shared_column_graph(rows: usize, cycle: bool) -> WorkbookGraph {
    let wb_id = workbook_id("shared-column");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    for row in 1..=rows {
        set_number(&mut sheet, &format!("A{row}"), 1.0);
        set_formula(&mut sheet, &format!("B{row}"), &format!("=SUM(A1:A{rows})"));
    }
    if cycle {
        // C1 reads a range that holds C1.
        set_formula(&mut sheet, "C1", "=SUM(B1:C2)");
    }
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    graph_for(workbook)
}

#[test]
fn rows_that_read_one_range_keep_cell_level_results() {
    const ROWS: usize = 400;
    let column = |graph: &WorkbookGraph, letter: &str| -> Vec<NodeId> {
        (1..=ROWS)
            .map(|row| cell_id(graph, "Sheet1", &format!("{letter}{row}")))
            .collect()
    };

    let graph = shared_column_graph(ROWS, false);
    let (a, b) = (column(&graph, "A"), column(&graph, "B"));
    assert_eq!(graph.direct_precedents(&b[6]), a);
    assert_eq!(graph.direct_dependents(&a[2]), b);
    assert_eq!(graph.transitive_precedents(&b[6]), a);
    assert_eq!(graph.impact_set(&a[..2]), b);
    assert!(!graph.has_cycle());
    assert_eq!(graph.strongly_connected_components().len(), 2 * ROWS);
    // B waits for the last cell of A, then follows in ID order.
    let order = graph.topological_order().expect("no cycle");
    assert_eq!(order, [a.clone(), b.clone()].concat());

    // The index holds the column once. Twice the rows must not need four
    // times the memory.
    let double = shared_column_graph(2 * ROWS, false);
    assert!(!double.has_cycle());
    assert!(double.memory_estimate_bytes() < 3 * graph.memory_estimate_bytes());

    let graph = shared_column_graph(ROWS, true);
    let c1 = cell_id(&graph, "Sheet1", "C1");
    assert_eq!(graph.cycles(), vec![vec![c1.clone()]]);
    assert_eq!(graph.strongly_connected_components().len(), 2 * ROWS + 1);
    assert_eq!(
        graph.transitive_dependents(&a[2]),
        sorted([b, vec![c1]].concat())
    );
    assert!(graph.topological_order().is_err());
}
