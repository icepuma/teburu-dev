//! Projection tests for deterministic workbook graph construction.

#[path = "projection/formulas.rs"]
mod formulas;
#[path = "projection/references.rs"]
mod references;
#[path = "projection/tables.rs"]
mod tables;

mod common;

use common::*;
use teburu_core::diagnostic::{DiagnosticCategory, Severity};
use teburu_core::sheet::{Cell, Formula, FormulaKind};
use teburu_core::value::{CellValue, ExcelError};
use teburu_core::workbook::{DefinedNameScope, Workbook};
use teburu_graph::value::GraphValue;
use teburu_graph::{
    EdgeKind, GraphBuildResult, NodeKind, RangeForm, RangeKey, RangeSheetScope, WorkbookGraph,
};

fn wb_id_of(graph: &WorkbookGraph) -> teburu_core::ids::WorkbookId {
    let workbook = graph.workbook_node().expect("workbook node");
    teburu_core::ids::WorkbookId::parse(prop_str(workbook, "workbook_id")).expect("workbook id")
}

fn graph_node<'a>(
    graph: &'a WorkbookGraph,
    id: &teburu_core::ids::NodeId,
) -> &'a teburu_graph::Node {
    graph.node(id).expect("node exists")
}

#[test]
fn arithmetic_sheet_links_and_counts_match_expanded_records() {
    let id = workbook_id("arithmetic");
    let mut sheet = make_sheet(&id, "Data");
    for row in 1..=80 {
        sheet.data_mut().insert(
            addr(&format!("A{row}")),
            Cell::from_value(CellValue::Number(3.0)),
        );
        sheet.data_mut().insert(
            addr(&format!("B{row}")),
            Cell::from_formula(Formula::normal(format!("=A{row}+$A${row}+C{row}+A1"))),
        );
    }
    let sid = sheet.id().clone();
    let mut workbook = Workbook::new(id);
    workbook.add_sheet(sheet).unwrap();
    let result = WorkbookGraph::from_workbook(&workbook);
    assert!(result.diagnostics.is_empty());
    let graph = result.graph;
    let input = graph.cell_node_id(&sid, addr("A1")).unwrap().clone();
    let output = graph.cell_node_id(&sid, addr("B80")).unwrap().clone();
    let precedents = graph.direct_precedents(&output);
    let dependents = graph.direct_dependents(&input);
    assert_eq!(precedents.len(), 2);
    assert_eq!(dependents.len(), 80);
    let memory = graph.memory_estimate_bytes();
    assert_eq!(graph.node_count(), graph.nodes().len());
    assert_eq!(graph.edge_count(), graph.edges().len());
    assert!(graph.memory_estimate_bytes() > memory);
    assert_eq!(precedents, graph.direct_precedents(&output));
    assert_eq!(dependents, graph.direct_dependents(&input));
    graph.validate().unwrap();
}

#[test]
fn packed_records_and_indexes_match_owned_graph() {
    use teburu_core::Revision;
    use teburu_graph::{PackedGraph, PackedNodeRef};
    for (formula, typed) in [
        ("=A1+A1+C1+D1", true),
        ("=A2", false),
        ("=SUM(A1:A2)", false),
        ("=1+", false),
    ] {
        let id = workbook_id(formula);
        let mut sheet = make_sheet(&id, "Data");
        let sid = sheet.id().clone();
        set_number(&mut sheet, "A1", 1.);
        set_number(&mut sheet, "A2", 2.);
        set_formula(&mut sheet, "B1", formula);
        set_formula(&mut sheet, "D1", "=A1*2");
        let mut workbook = Workbook::new(id);
        workbook.add_sheet(sheet).unwrap();
        add_defined_name(
            &mut workbook,
            "DataArea",
            DefinedNameScope::Workbook,
            "=Data!$A$1:$D$2",
        );
        let packed = PackedGraph::from_workbook(&workbook, Revision::ZERO);
        let owned = WorkbookGraph::from_workbook(&workbook);
        assert_eq!(packed.diagnostics, owned.diagnostics);
        assert_eq!(
            packed
                .node_records()
                .any(|r| matches!(r, PackedNodeRef::Cell { .. })),
            typed
        );
        assert_eq!(packed.nodes().collect::<Vec<_>>(), owned.graph.nodes());
        assert_eq!(packed.edges().collect::<Vec<_>>(), owned.graph.edges());
        for node in owned.graph.nodes() {
            assert_eq!(packed.node(&node.id).as_ref(), Some(node));
            assert!(
                packed
                    .incoming_edges(&node.id)
                    .eq(owned.graph.incoming_edges(&node.id).cloned())
            );
            assert!(
                packed
                    .outgoing_edges(&node.id)
                    .eq(owned.graph.outgoing_edges(&node.id).cloned())
            );
            if node.kind == NodeKind::Cell {
                assert_eq!(
                    packed.cell_precedents(&node.id),
                    owned.graph.direct_precedents(&node.id)
                );
                assert_eq!(
                    packed.cell_dependents(&node.id),
                    owned.graph.direct_dependents(&node.id)
                );
            }
        }
        assert_eq!(packed.cell_id(&sid, addr("C1")), None);
    }
}
