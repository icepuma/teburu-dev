#![allow(dead_code, unreachable_pub)]

use std::collections::BTreeMap;

use teburu_core::address::{CellAddr, RangeRef, SheetName};
use teburu_core::ids::{NodeId, SheetId, WorkbookId};
use teburu_core::package::Package;
use teburu_core::sheet::{Cell, Formula, FormulaKind, Sheet, SheetKind, SheetVisibility};
use teburu_core::value::CellValue;
use teburu_core::workbook::{
    DefinedName, DefinedNameScope, ExternalBookRef, ExternalLink, Table, TableColumn, Workbook,
};
use teburu_core::{Limits, WorkbookDocument};
use teburu_graph::value::GraphValue;
use teburu_graph::{Edge, Node, WorkbookGraph};

pub fn workbook_id(seed: &str) -> WorkbookId {
    WorkbookId::derive(&[seed.as_bytes()])
}

pub fn sheet_id(workbook: &WorkbookId, name: &str) -> SheetId {
    SheetId::derive_for_workbook(workbook, name)
}

pub fn make_sheet(workbook: &WorkbookId, name: &str) -> Sheet {
    Sheet::new(
        sheet_id(workbook, name),
        SheetName::new(name).expect("valid sheet name"),
        SheetKind::Worksheet,
    )
}

pub fn make_sheet_with_kind(workbook: &WorkbookId, name: &str, kind: SheetKind) -> Sheet {
    Sheet::new(
        sheet_id(workbook, name),
        SheetName::new(name).expect("valid sheet name"),
        kind,
    )
}

pub fn addr(a1: &str) -> CellAddr {
    CellAddr::parse_a1(a1).expect("valid address")
}

pub fn range(a1: &str) -> RangeRef {
    RangeRef::parse_a1(a1).expect("valid range")
}

pub fn set_value(sheet: &mut Sheet, a1: &str, value: CellValue) {
    sheet.data_mut().set_value(addr(a1), value);
}

pub fn set_number(sheet: &mut Sheet, a1: &str, value: f64) {
    set_value(
        sheet,
        a1,
        CellValue::number(value).expect("finite test number"),
    );
}

pub fn set_formula(sheet: &mut Sheet, a1: &str, text: &str) {
    set_formula_object(sheet, a1, Formula::normal(text));
}

pub fn set_formula_object(sheet: &mut Sheet, a1: &str, formula: Formula) {
    sheet
        .data_mut()
        .insert(addr(a1), Cell::from_formula(formula));
}

pub fn formula_with_kind(sheet: &mut Sheet, a1: &str, text: &str, kind: FormulaKind) {
    set_formula_object(sheet, a1, Formula::new(text, kind));
}

pub fn empty_package() -> Package {
    Package::from_parts(Vec::new(), None).expect("empty package")
}

pub fn build_doc(workbook: Workbook) -> WorkbookDocument {
    WorkbookDocument::new(empty_package(), workbook, Limits::default()).expect("valid document")
}

pub fn add_defined_name(
    workbook: &mut Workbook,
    name: &str,
    scope: DefinedNameScope,
    refers_to: &str,
) {
    workbook
        .add_defined_name(DefinedName::new(name, scope, refers_to).expect("defined name"))
        .expect("add defined name");
}

pub fn add_table(
    workbook: &mut Workbook,
    id: u32,
    name: &str,
    sheet: &SheetId,
    range_a1: &str,
    columns: &[&str],
    totals_row: bool,
) {
    let reference = range(range_a1);
    let columns: Vec<TableColumn> = columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            TableColumn::new(u32::try_from(index + 1).expect("col id"), *column)
                .expect("table column")
        })
        .collect();
    let mut table = Table::new(id, name, sheet.clone(), reference, columns).expect("table");
    if totals_row {
        table = table.with_totals_row(true);
    }
    workbook.add_table(table).expect("add table");
}

pub fn add_external_link(workbook: &mut Workbook, index: u32, target: &str) {
    let book = ExternalBookRef::new(target).expect("external book");
    let link = ExternalLink::new(index, book).expect("external link");
    workbook.add_external_link(link).expect("add external link");
}

pub fn explicit_sheet_visibility(sheet: Sheet, visibility: SheetVisibility) -> Sheet {
    sheet.with_visibility(visibility)
}

pub fn formula_kind_shared(
    index: u32,
    master: Option<&str>,
    range_a1: Option<&str>,
) -> FormulaKind {
    FormulaKind::shared(index, master.map(addr), range_a1.map(range))
}

pub fn graph_for(workbook: Workbook) -> WorkbookGraph {
    WorkbookGraph::from_document(&build_doc(workbook)).graph
}

pub fn graph_and_diagnostics(workbook: Workbook) -> (WorkbookGraph, Vec<teburu_core::Diagnostic>) {
    let result = WorkbookGraph::from_document(&build_doc(workbook));
    (result.graph, result.diagnostics)
}

pub fn prop_str<'a>(node: &'a Node, key: &str) -> &'a str {
    node.property(key)
        .and_then(GraphValue::as_str)
        .unwrap_or_else(|| panic!("missing string property {key:?} on {}", node.id))
}

pub fn prop_int(node: &Node, key: &str) -> i64 {
    node.property(key)
        .and_then(GraphValue::as_i64)
        .unwrap_or_else(|| panic!("missing int property {key:?} on {}", node.id))
}

pub fn prop_bool(node: &Node, key: &str) -> bool {
    node.property(key)
        .and_then(GraphValue::as_bool)
        .unwrap_or_else(|| panic!("missing bool property {key:?} on {}", node.id))
}

pub fn prop_array_strings(node: &Node, key: &str) -> Vec<String> {
    node.property(key)
        .and_then(GraphValue::as_array)
        .unwrap_or_else(|| panic!("missing array property {key:?} on {}", node.id))
        .iter()
        .map(|value| {
            value
                .as_str()
                .unwrap_or_else(|| panic!("non-string array element in {key:?}"))
                .to_owned()
        })
        .collect()
}

pub fn edge_prop_str<'a>(edge: &'a Edge, key: &str) -> &'a str {
    edge.property(key)
        .and_then(GraphValue::as_str)
        .unwrap_or_else(|| panic!("missing string property {key:?} on {}", edge.id))
}

pub fn edge_prop_bool(edge: &Edge, key: &str) -> bool {
    edge.property(key)
        .and_then(GraphValue::as_bool)
        .unwrap_or_else(|| panic!("missing bool property {key:?} on {}", edge.id))
}

pub fn cell_id(graph: &WorkbookGraph, sheet: &str, a1: &str) -> NodeId {
    graph
        .cell_node_by_a1(sheet, a1)
        .unwrap_or_else(|| panic!("missing cell {sheet}!{a1}"))
        .id
        .clone()
}

pub fn cell_node<'a>(graph: &'a WorkbookGraph, sheet: &str, a1: &str) -> &'a Node {
    graph
        .cell_node_by_a1(sheet, a1)
        .unwrap_or_else(|| panic!("missing cell {sheet}!{a1}"))
}

pub fn referencing_edges<'a>(graph: &'a WorkbookGraph, from: &NodeId) -> Vec<&'a Edge> {
    let mut edges: Vec<&Edge> = graph
        .outgoing_edges(from)
        .filter(|edge| edge.kind == teburu_graph::EdgeKind::References)
        .collect();
    edges.sort_by_key(|edge| (edge.ordinal, edge.id.clone()));
    edges
}

pub fn range_nodes(graph: &WorkbookGraph) -> Vec<&Node> {
    graph.nodes_of_kind(teburu_graph::NodeKind::Range).collect()
}

pub fn defined_name_node<'a>(graph: &'a WorkbookGraph, name: &str) -> &'a Node {
    graph
        .nodes_of_kind(teburu_graph::NodeKind::DefinedName)
        .find(|node| prop_str(node, "name") == name)
        .unwrap_or_else(|| panic!("missing defined name {name}"))
}

pub fn table_node<'a>(graph: &'a WorkbookGraph, name: &str) -> &'a Node {
    graph
        .nodes_of_kind(teburu_graph::NodeKind::Table)
        .find(|node| prop_str(node, "name") == name)
        .unwrap_or_else(|| panic!("missing table {name}"))
}

pub fn table_column_node<'a>(graph: &'a WorkbookGraph, table: &str, column: &str) -> &'a Node {
    graph
        .nodes_of_kind(teburu_graph::NodeKind::TableColumn)
        .find(|node| prop_str(node, "table_name") == table && prop_str(node, "name") == column)
        .unwrap_or_else(|| panic!("missing column {table}[{column}]"))
}

pub fn diagnostic_codes(diagnostics: &[teburu_core::Diagnostic]) -> Vec<&str> {
    diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect()
}

pub fn property_keys(node: &Node) -> BTreeMap<String, &GraphValue> {
    node.properties
        .iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect()
}
