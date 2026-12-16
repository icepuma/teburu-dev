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
