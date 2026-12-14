//! Projection tests for deterministic workbook graph construction.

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

#[test]
fn empty_workbook_projects_workbook_and_sheets_with_contains_edges() {
    let wb_id = workbook_id("empty-workbook");
    let mut workbook = Workbook::new(wb_id.clone());
    workbook
        .add_sheet(
            make_sheet(&wb_id, "First")
                .with_visibility(teburu_core::sheet::SheetVisibility::Hidden),
        )
        .expect("sheet");
    workbook
        .add_sheet(make_sheet(&wb_id, "Second"))
        .expect("sheet");
    let graph = graph_for(workbook);

    assert_eq!(graph.nodes_of_kind(NodeKind::Workbook).count(), 1);
    assert_eq!(graph.nodes_of_kind(NodeKind::Sheet).count(), 2);
    assert_eq!(graph.nodes_of_kind(NodeKind::Cell).count(), 0);
    assert_eq!(graph.nodes_of_kind(NodeKind::Range).count(), 0);

    let workbook_node = graph.workbook_node().expect("workbook node");
    assert_eq!(prop_str(workbook_node, "workbook_id"), wb_id.as_str());
    assert_eq!(prop_int(workbook_node, "sheet_count"), 2);
    assert_eq!(prop_str(workbook_node, "calc_mode"), "automatic");
    assert_eq!(prop_str(workbook_node, "date_system"), "1900");
    assert_eq!(prop_str(workbook_node, "revision"), "0");

    let first = graph
        .sheet_node_by_name("first")
        .expect("case-insensitive lookup");
    assert_eq!(prop_str(first, "name"), "First");
    assert_eq!(prop_str(first, "visibility"), "hidden");
    assert_eq!(prop_int(first, "tab_index"), 0);
    let second = graph.sheet_node_by_name("Second").expect("second sheet");
    assert_eq!(prop_int(second, "tab_index"), 1);

    let contains: Vec<_> = graph
        .outgoing_edges(&workbook_node.id)
        .filter(|edge| edge.kind == EdgeKind::Contains)
        .collect();
    assert_eq!(contains.len(), 2);
    let mut ordinals: Vec<u32> = contains.iter().map(|edge| edge.ordinal).collect();
    ordinals.sort_unstable();
    assert_eq!(ordinals, vec![0, 1]);
    assert!(contains.iter().all(|edge| edge.from == workbook_node.id));
}

#[test]
fn cells_project_typed_values_errors_and_style_metadata() {
    let wb_id = workbook_id("cell-values");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_number(&mut sheet, "A1", 42.5);
    set_value(&mut sheet, "B1", CellValue::text("hello"));
    set_value(&mut sheet, "C1", CellValue::boolean(true));
    set_value(&mut sheet, "D1", CellValue::error(ExcelError::Div0));
    sheet.data_mut().insert(
        addr("E1"),
        Cell::from_value(CellValue::Empty).with_style_index(7),
    );
    let formula =
        Formula::normal("=A1+1").with_cached_value(CellValue::number(43.5).expect("finite"));
    set_formula_object(&mut sheet, "F1", formula);
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let graph = graph_for(workbook);

    let a1 = cell_node(&graph, "Sheet1", "A1");
    assert_eq!(prop_str(a1, "content_kind"), "value");
    assert_eq!(prop_str(a1, "value_kind"), "number");
    assert_eq!(a1.property("value"), Some(&GraphValue::Number(42.5)));
    assert_eq!(prop_str(a1, "address"), "A1");

    let b1 = cell_node(&graph, "Sheet1", "B1");
    assert_eq!(prop_str(b1, "value_kind"), "text");
    assert_eq!(b1.property("value"), Some(&GraphValue::string("hello")));

    let c1 = cell_node(&graph, "Sheet1", "C1");
    assert_eq!(prop_str(c1, "value_kind"), "bool");
    assert_eq!(c1.property("value"), Some(&GraphValue::Bool(true)));

    let d1 = cell_node(&graph, "Sheet1", "D1");
    assert_eq!(prop_str(d1, "value_kind"), "error");
    assert_eq!(d1.property("value"), Some(&GraphValue::string("#DIV/0!")));

    let e1 = cell_node(&graph, "Sheet1", "E1");
    assert_eq!(prop_str(e1, "value_kind"), "empty");
    assert_eq!(e1.property("value"), Some(&GraphValue::Null));
    assert_eq!(prop_int(e1, "style_index"), 7);

    let f1 = cell_node(&graph, "Sheet1", "F1");
    assert_eq!(prop_str(f1, "content_kind"), "formula");
    assert_eq!(prop_str(f1, "formula_raw"), "=A1+1");
    assert_eq!(prop_str(f1, "formula_kind"), "normal");
    assert_eq!(prop_str(f1, "cached_value_kind"), "number");
    assert_eq!(f1.property("cached_value"), Some(&GraphValue::Number(43.5)));
    assert_eq!(prop_str(f1, "formula_parse_status"), "parsed");
    assert!(!prop_bool(f1, "formula_opaque"));
    assert_eq!(prop_int(f1, "formula_reference_count"), 1);
}

#[test]
fn formula_kind_metadata_is_projected() {
    let wb_id = workbook_id("formula-kinds");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    formula_with_kind(
        &mut sheet,
        "A1",
        "=B1",
        formula_kind_shared(4, Some("A1"), Some("A1:A3")),
    );
    formula_with_kind(
        &mut sheet,
        "B1",
        "=C1",
        FormulaKind::array(Some(range("B1:B2"))),
    );
    formula_with_kind(
        &mut sheet,
        "C1",
        "=D1",
        FormulaKind::data_table(Some(range("C1:C2")), true, true),
    );
    formula_with_kind(
        &mut sheet,
        "D1",
        "=E1",
        FormulaKind::dynamic_array(Some(range("D1:D5"))),
    );
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let graph = graph_for(workbook);

    let a1 = cell_node(&graph, "Sheet1", "A1");
    assert_eq!(prop_str(a1, "formula_kind"), "shared");
    assert_eq!(prop_int(a1, "formula_shared_index"), 4);
    assert_eq!(prop_str(a1, "formula_shared_master"), "A1");
    assert_eq!(prop_str(a1, "formula_range"), "A1:A3");

    let b1 = cell_node(&graph, "Sheet1", "B1");
    assert_eq!(prop_str(b1, "formula_kind"), "array");
    assert_eq!(prop_str(b1, "formula_range"), "B1:B2");

    let c1 = cell_node(&graph, "Sheet1", "C1");
    assert_eq!(prop_str(c1, "formula_kind"), "data_table");
    assert!(prop_bool(c1, "formula_data_table_2d"));
    assert!(prop_bool(c1, "formula_data_table_row_input"));
    assert_eq!(prop_str(c1, "formula_range"), "C1:C2");

    let d1 = cell_node(&graph, "Sheet1", "D1");
    assert_eq!(prop_str(d1, "formula_kind"), "dynamic_array");
    assert_eq!(prop_str(d1, "formula_range"), "D1:D5");
}

#[test]
fn static_cell_and_range_references_are_extracted_with_ordinals() {
    let wb_id = workbook_id("static-refs");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "D1", "=A1+B2:C3");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let result = WorkbookGraph::from_document(&build_doc(workbook));
    assert!(result.diagnostics.is_empty());

    let d1_id = cell_id(&result.graph, "Sheet1", "D1");
    let edges = referencing_edges(&result.graph, &d1_id);
    assert_eq!(edges.len(), 2);
    assert_eq!(edges[0].ordinal, 0);
    assert_eq!(edges[1].ordinal, 1);
    assert_eq!(edge_prop_str(edges[0], "reference_kind"), "cell");
    assert_eq!(edge_prop_str(edges[1], "reference_kind"), "range");
    assert_eq!(edge_prop_str(edges[0], "marker"), "static");
    assert_eq!(edge_prop_str(edges[0], "resolution"), "resolved");

    let target0 = graph_node(&result.graph, &edges[0].to);
    assert_eq!(target0.kind, NodeKind::Range);
    assert_eq!(prop_str(target0, "form"), "cell");
    assert_eq!(prop_str(target0, "bounds"), "A1");
    assert_eq!(prop_str(target0, "sheet"), "Sheet1");

    let target1 = graph_node(&result.graph, &edges[1].to);
    assert_eq!(prop_str(target1, "form"), "bounds");
    assert_eq!(prop_str(target1, "bounds"), "B2:C3");
    assert_eq!(prop_int(target1, "row_count"), 2);
    assert_eq!(prop_int(target1, "col_count"), 2);
    assert_eq!(prop_int(target1, "cell_count"), 4);
}

#[test]
fn absolute_flags_share_interned_range_and_formula_raw_text_is_preserved() {
    let wb_id = workbook_id("absolute-flags");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "B1", "=$A$1");
    set_formula(&mut sheet, "B2", "=a1");
    set_formula(&mut sheet, "B3", "=A1:A1");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let graph = graph_for(workbook);

    let range_nodes = range_nodes(&graph);
    assert_eq!(range_nodes.len(), 1);
    let range = range_nodes[0];
    assert_eq!(prop_str(range, "form"), "cell");
    assert_eq!(prop_str(range, "bounds"), "A1");

    for cell in ["B1", "B2", "B3"] {
        let id = cell_id(&graph, "Sheet1", cell);
        let edges = referencing_edges(&graph, &id);
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].to, range.id);
    }
    assert_eq!(
        prop_str(cell_node(&graph, "Sheet1", "B1"), "formula_raw"),
        "=$A$1"
    );
    assert_eq!(
        prop_str(cell_node(&graph, "Sheet1", "B2"), "formula_raw"),
        "=a1"
    );
}

#[test]
fn huge_ranges_are_interned_compactly_without_materializing_cells() {
    let wb_id = workbook_id("huge-range");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_number(&mut sheet, "A1", 1.0);
    set_formula(&mut sheet, "B1", "=SUM(A1:A1000000)");
    set_formula(&mut sheet, "B2", "=SUM($A$1:$A$1000000)");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let graph = graph_for(workbook);

    assert_eq!(graph.nodes_of_kind(NodeKind::Cell).count(), 3);
    let ranges = range_nodes(&graph);
    assert_eq!(ranges.len(), 1);
    let range = ranges[0];
    assert_eq!(prop_str(range, "form"), "bounds");
    assert_eq!(prop_str(range, "bounds"), "A1:A1000000");
    assert_eq!(prop_int(range, "cell_count"), 1_000_000);
    assert_eq!(graph.edges_of_kind(EdgeKind::References).count(), 2);
}

#[test]
fn sheet_qualified_and_unqualified_refs_use_formula_sheet_context() {
    let wb_id = workbook_id("sheet-qualified");
    let mut s1 = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut s1, "A1", "=B1");
    let mut s2 = make_sheet(&wb_id, "Sheet2");
    set_formula(&mut s2, "A1", "=B1");
    set_formula(&mut s2, "A2", "=Sheet1!B1");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(s1).expect("s1");
    workbook.add_sheet(s2).expect("s2");
    let graph = graph_for(workbook);

    let sheet1_range = graph_node(
        &graph,
        &referencing_edges(&graph, &cell_id(&graph, "Sheet1", "A1"))[0].to,
    );
    let sheet2_range = graph_node(
        &graph,
        &referencing_edges(&graph, &cell_id(&graph, "Sheet2", "A1"))[0].to,
    );
    assert_eq!(prop_str(sheet1_range, "sheet"), "Sheet1");
    assert_eq!(prop_str(sheet2_range, "sheet"), "Sheet2");
    assert_ne!(sheet1_range.id, sheet2_range.id);

    let qualified = graph_node(
        &graph,
        &referencing_edges(&graph, &cell_id(&graph, "Sheet2", "A2"))[0].to,
    );
    assert_eq!(qualified.id, sheet1_range.id);
}

#[test]
fn whole_columns_and_whole_rows_project_compact_forms_and_counts() {
    let wb_id = workbook_id("whole-col-row");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "A1", "=SUM(B:C)");
    set_formula(&mut sheet, "A2", "=SUM(2:4)");
    set_formula(&mut sheet, "A3", "=SUM(Sheet1!$B:$D)");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let graph = graph_for(workbook);

    let col_edge = &referencing_edges(&graph, &cell_id(&graph, "Sheet1", "A1"))[0];
    let col_range = graph_node(&graph, &col_edge.to);
    assert_eq!(edge_prop_str(col_edge, "reference_kind"), "whole_columns");
    assert_eq!(prop_str(col_range, "form"), "whole_columns");
    assert_eq!(prop_str(col_range, "bounds"), "B:C");
    assert_eq!(prop_int(col_range, "row_count"), 1_048_576);
    assert_eq!(prop_int(col_range, "col_count"), 2);
    assert_eq!(prop_int(col_range, "cell_count"), 2_097_152);

    let row_edge = &referencing_edges(&graph, &cell_id(&graph, "Sheet1", "A2"))[0];
    let row_range = graph_node(&graph, &row_edge.to);
    assert_eq!(edge_prop_str(row_edge, "reference_kind"), "whole_rows");
    assert_eq!(prop_str(row_range, "form"), "whole_rows");
    assert_eq!(prop_str(row_range, "bounds"), "2:4");
    assert_eq!(prop_int(row_range, "row_count"), 3);
    assert_eq!(prop_int(row_range, "col_count"), 16_384);

    let qualified = graph_node(
        &graph,
        &referencing_edges(&graph, &cell_id(&graph, "Sheet1", "A3"))[0].to,
    );
    assert_eq!(prop_str(qualified, "bounds"), "B:D");
    assert_eq!(prop_str(qualified, "form"), "whole_columns");
}

#[test]
fn three_d_reference_resolves_sheet_span_and_marks_dependents() {
    let wb_id = workbook_id("three-d");
    let mut s1 = make_sheet(&wb_id, "Jan");
    set_number(&mut s1, "A1", 1.0);
    let mut s2 = make_sheet(&wb_id, "Feb");
    set_number(&mut s2, "A1", 2.0);
    let mut s3 = make_sheet(&wb_id, "Mar");
    set_number(&mut s3, "A1", 3.0);
    set_formula(&mut s3, "B1", "=SUM(Jan:Mar!A1:A2)");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(s1).expect("s1");
    workbook.add_sheet(s2).expect("s2");
    workbook.add_sheet(s3).expect("s3");
    let result = WorkbookGraph::from_document(&build_doc(workbook));
    assert!(result.diagnostics.is_empty());

    let b1 = cell_id(&result.graph, "Mar", "B1");
    let edge = &referencing_edges(&result.graph, &b1)[0];
    assert_eq!(edge_prop_str(edge, "reference_kind"), "three_d");
    assert_eq!(edge_prop_str(edge, "resolution"), "resolved");
    let range = graph_node(&result.graph, &edge.to);
    assert_eq!(prop_str(range, "form"), "three_d");
    assert_eq!(prop_str(range, "start_sheet"), "Jan");
    assert_eq!(prop_str(range, "end_sheet"), "Mar");
    assert_eq!(prop_str(range, "bounds"), "A1:A2");
    assert_eq!(prop_str(range, "resolution"), "resolved");
    assert_eq!(prop_array_strings(range, "sheet_ids").len(), 3);

    let precedents = result.graph.direct_precedents(&b1);
    assert!(precedents.contains(&cell_id(&result.graph, "Jan", "A1")));
    assert!(precedents.contains(&cell_id(&result.graph, "Feb", "A1")));
    assert!(precedents.contains(&cell_id(&result.graph, "Mar", "A1")));
}

#[test]
fn three_d_reference_with_missing_or_reversed_sheets_is_unresolved() {
    let wb_id = workbook_id("three-d-unresolved");
    let mut s1 = make_sheet(&wb_id, "A");
    set_formula(&mut s1, "B1", "=SUM(A:Missing!C1)");
    set_formula(&mut s1, "B2", "=SUM(C:A!C1)");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(s1).expect("s1");
    workbook
        .add_sheet(make_sheet(&workbook_id("three-d-unresolved"), "C"))
        .expect("c");
    let (graph, diagnostics) = graph_and_diagnostics(workbook);

    let edge1 = &referencing_edges(&graph, &cell_id(&graph, "A", "B1"))[0];
    assert_eq!(edge_prop_str(edge1, "resolution"), "unresolved");
    let range1 = graph_node(&graph, &edge1.to);
    assert_eq!(prop_str(range1, "resolution"), "unresolved");
    assert_eq!(prop_str(range1, "form"), "three_d");

    let edge2 = &referencing_edges(&graph, &cell_id(&graph, "A", "B2"))[0];
    assert_eq!(edge_prop_str(edge2, "resolution"), "unresolved");
    assert_eq!(
        diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "TB-GRAPH-REFERENCE-UNRESOLVED")
            .count(),
        2
    );
}

#[test]
fn external_reference_matches_declared_link_and_creates_external_edge() {
    let wb_id = workbook_id("external-declared");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "A1", "=[1]Sheet1!B2");
    let mut workbook = Workbook::new(wb_id.clone());
    add_external_link(&mut workbook, 1, "book.xlsx");
    workbook.add_sheet(sheet).expect("sheet");
    let result = WorkbookGraph::from_document(&build_doc(workbook));
    assert!(result.diagnostics.is_empty());

    let external_nodes: Vec<_> = result
        .graph
        .nodes_of_kind(NodeKind::ExternalWorkbook)
        .collect();
    assert_eq!(external_nodes.len(), 1);
    assert_eq!(prop_str(external_nodes[0], "target"), "book.xlsx");
    assert!(prop_bool(external_nodes[0], "declared"));

    let a1 = cell_id(&result.graph, "Sheet1", "A1");
    let ref_edge = &referencing_edges(&result.graph, &a1)[0];
    assert_eq!(edge_prop_str(ref_edge, "reference_kind"), "external");
    assert_eq!(edge_prop_str(ref_edge, "resolution"), "external");
    let range = graph_node(&result.graph, &ref_edge.to);
    assert_eq!(prop_str(range, "form"), "external");
    assert_eq!(prop_str(range, "workbook"), "1");
    assert_eq!(prop_str(range, "sheets"), "Sheet1");
    assert_eq!(prop_str(range, "bounds"), "B2");

    let external_edges: Vec<_> = result
        .graph
        .outgoing_edges(&range.id)
        .filter(|edge| edge.kind == EdgeKind::External)
        .collect();
    assert_eq!(external_edges.len(), 1);
    assert_eq!(external_edges[0].to, external_nodes[0].id);
    assert!(edge_prop_bool(external_edges[0], "declared"));

    let wb_node = result.graph.workbook_node().expect("workbook");
    assert!(
        result
            .graph
            .outgoing_edges(&wb_node.id)
            .any(|edge| edge.kind == EdgeKind::Contains && edge.to == external_nodes[0].id)
    );
}

#[test]
fn external_reference_without_declared_link_is_deterministic_and_warns() {
    let wb_id = workbook_id("external-undeclared");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "A1", "=[Other.xlsx]Data!A1");
    set_formula(&mut sheet, "A2", "=[other.xlsx]Data!A1");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let (graph, diagnostics) = graph_and_diagnostics(workbook);

    let external: Vec<_> = graph.nodes_of_kind(NodeKind::ExternalWorkbook).collect();
    assert_eq!(external.len(), 1, "case-folded undeclared target interns");
    assert!(!prop_bool(external[0], "declared"));
    assert_eq!(prop_str(external[0], "status"), "undeclared");

    let codes = diagnostic_codes(&diagnostics);
    assert!(codes.contains(&"TB-GRAPH-EXTERNAL-UNDECLARED"));
    assert_eq!(
        codes
            .iter()
            .filter(|code| **code == "TB-GRAPH-EXTERNAL-UNDECLARED")
            .count(),
        2
    );
}

#[test]
fn external_defined_name_reference_creates_external_range() {
    let wb_id = workbook_id("external-name");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "A1", "=[Book.xlsx]Sheet1!Rate");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let (graph, diagnostics) = graph_and_diagnostics(workbook);
    assert!(!diagnostics.is_empty());

    let a1 = cell_id(&graph, "Sheet1", "A1");
    let edge = &referencing_edges(&graph, &a1)[0];
    assert_eq!(edge_prop_str(edge, "reference_kind"), "external");
    let range = graph_node(&graph, &edge.to);
    assert_eq!(prop_str(range, "form"), "external");
    assert_eq!(prop_str(range, "workbook"), "Book.xlsx");
    assert_eq!(prop_str(range, "name"), "rate");
    assert!(range.property("bounds").is_none());
}

#[test]
fn defined_names_resolve_by_scope_and_emit_defines_edges() {
    let wb_id = workbook_id("defined-names");
    let mut s1 = make_sheet(&wb_id, "Sheet1");
    set_number(&mut s1, "A1", 10.0);
    set_formula(&mut s1, "D1", "=Rate");
    let mut s2 = make_sheet(&wb_id, "Sheet2");
    set_number(&mut s2, "B2", 20.0);
    set_formula(&mut s2, "D1", "=Rate");
    let s1_id = sheet_id(&wb_id, "Sheet1");
    let s2_id = sheet_id(&wb_id, "Sheet2");
    let mut workbook = Workbook::new(wb_id.clone());
    workbook.add_sheet(s1).expect("s1");
    workbook.add_sheet(s2).expect("s2");
    add_defined_name(
        &mut workbook,
        "Rate",
        DefinedNameScope::Workbook,
        "Sheet1!$A$1",
    );
    add_defined_name(
        &mut workbook,
        "Rate",
        DefinedNameScope::Sheet(s2_id.clone()),
        "Sheet2!$B$2",
    );
    let result = WorkbookGraph::from_document(&build_doc(workbook));
    assert!(result.diagnostics.is_empty());

    let names: Vec<_> = result.graph.nodes_of_kind(NodeKind::DefinedName).collect();
    assert_eq!(names.len(), 2);
    let sheet1_edge = &referencing_edges(&result.graph, &cell_id(&result.graph, "Sheet1", "D1"))[0];
    let sheet2_edge = &referencing_edges(&result.graph, &cell_id(&result.graph, "Sheet2", "D1"))[0];
    assert_eq!(edge_prop_str(sheet1_edge, "reference_kind"), "defined_name");
    assert_eq!(edge_prop_str(sheet1_edge, "resolution"), "resolved");
    assert_ne!(sheet1_edge.to, sheet2_edge.to);

    let target1 = graph_node(&result.graph, &sheet1_edge.to);
    let target2 = graph_node(&result.graph, &sheet2_edge.to);
    assert_eq!(prop_str(target1, "scope"), "workbook");
    assert_eq!(prop_str(target2, "scope"), "sheet");
    assert_eq!(prop_str(target2, "scope_sheet_name"), "Sheet2");
    assert_eq!(prop_str(target2, "scope_sheet_id"), s2_id.as_str());

    for (name, expected_bounds) in [(target1, "A1"), (target2, "B2")] {
        assert_eq!(prop_str(name, "refers_to_status"), "reference");
        assert_eq!(prop_int(name, "defines_count"), 1);
        let defines: Vec<_> = result
            .graph
            .outgoing_edges(&name.id)
            .filter(|edge| edge.kind == EdgeKind::Defines)
            .collect();
        assert_eq!(defines.len(), 1);
        let range = graph_node(&result.graph, &defines[0].to);
        assert_eq!(prop_str(range, "bounds"), expected_bounds);
        assert_eq!(edge_prop_str(defines[0], "reference_kind"), "cell");
    }
    let sheet1_id = cell_id(&result.graph, "Sheet1", "A1");
    let direct = result
        .graph
        .direct_precedents(&cell_id(&result.graph, "Sheet1", "D1"));
    assert_eq!(direct, vec![sheet1_id]);
    assert_eq!(s1_id, sheet_id(&wb_id, "Sheet1"));
}

#[test]
fn defined_name_constants_and_unresolved_names_are_handled_deterministically() {
    let wb_id = workbook_id("defined-name-constant");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "A1", "=Five");
    set_formula(&mut sheet, "B1", "=MissingName");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    add_defined_name(&mut workbook, "Five", DefinedNameScope::Workbook, "5");
    let (graph, diagnostics) = graph_and_diagnostics(workbook);

    let five = defined_name_node(&graph, "Five");
    assert_eq!(prop_str(five, "refers_to_status"), "constant");
    assert_eq!(prop_int(five, "defines_count"), 0);
    assert_eq!(
        graph
            .outgoing_edges(&five.id)
            .filter(|edge| edge.kind == EdgeKind::Defines)
            .count(),
        0
    );

    let b1 = cell_id(&graph, "Sheet1", "B1");
    let edge = &referencing_edges(&graph, &b1)[0];
    assert_eq!(edge_prop_str(edge, "reference_kind"), "defined_name");
    assert_eq!(edge_prop_str(edge, "resolution"), "unresolved");
    let range = graph_node(&graph, &edge.to);
    assert_eq!(prop_str(range, "form"), "unresolved_name");
    assert_eq!(prop_str(range, "name"), "missingname");
    assert_eq!(prop_str(range, "resolution"), "unresolved");
    assert!(diagnostic_codes(&diagnostics).contains(&"TB-GRAPH-REFERENCE-UNRESOLVED"));
}

#[test]
fn structured_reference_resolves_table_column_data_bounds_and_links_table() {
    let wb_id = workbook_id("structured-basic");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "C1", "=SUM(Table1[Amount])");
    let s1_id = sheet_id(&wb_id, "Sheet1");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    add_table(
        &mut workbook,
        1,
        "Table1",
        &s1_id,
        "A1:B3",
        &["Item", "Amount"],
        false,
    );
    let result = WorkbookGraph::from_document(&build_doc(workbook));
    assert!(result.diagnostics.is_empty());

    let c1 = cell_id(&result.graph, "Sheet1", "C1");
    let edge = &referencing_edges(&result.graph, &c1)[0];
    assert_eq!(edge_prop_str(edge, "reference_kind"), "structured");
    assert_eq!(edge_prop_str(edge, "resolution"), "resolved");
    let range = graph_node(&result.graph, &edge.to);
    assert_eq!(prop_str(range, "form"), "structured");
    assert_eq!(prop_str(range, "resolution"), "resolved");
    assert_eq!(prop_str(range, "table"), "Table1");
    assert_eq!(prop_str(range, "bounds"), "B2:B3");
    assert_eq!(prop_str(range, "sheet"), "Sheet1");
    assert_eq!(prop_str(range, "specifier"), "[Amount]");

    let table = table_node(&result.graph, "Table1");
    let linked: Vec<_> = result
        .graph
        .outgoing_edges(&range.id)
        .filter(|edge| edge.kind == EdgeKind::StructuredTable)
        .collect();
    assert_eq!(linked.len(), 1);
    assert_eq!(linked[0].to, table.id);

    let region_edges: Vec<_> = result
        .graph
        .outgoing_edges(&table.id)
        .filter(|edge| edge.kind == EdgeKind::TableRegion)
        .collect();
    assert_eq!(region_edges.len(), 1);
    let table_range = graph_node(&result.graph, &region_edges[0].to);
    assert_eq!(prop_str(table_range, "bounds"), "A1:B3");
    let column = table_column_node(&result.graph, "Table1", "Amount");
    assert_eq!(prop_str(column, "table_name"), "Table1");
    assert_eq!(prop_int(column, "column_index"), 1);
    assert!(
        result
            .graph
            .outgoing_edges(&column.id)
            .any(|edge| edge.kind == EdgeKind::ColumnRegion)
    );
    assert!(
        result
            .graph
            .outgoing_edges(&table.id)
            .any(|edge| edge.kind == EdgeKind::Contains
                && edge.to == column.id
                && edge.ordinal == 1)
    );
}

#[test]
fn structured_compound_references_resolve_headers_totals_and_all() {
    let wb_id = workbook_id("structured-compound");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "D1", "=Table1[[#Headers],[Amount]]");
    set_formula(&mut sheet, "D2", "=Table1[[#Totals],[Amount]]");
    set_formula(&mut sheet, "D3", "=Table1[[#All],[Item]:[Amount]]");
    let s1_id = sheet_id(&wb_id, "Sheet1");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    add_table(
        &mut workbook,
        1,
        "Table1",
        &s1_id,
        "A1:B4",
        &["Item", "Amount"],
        true,
    );
    let (graph, diagnostics) = graph_and_diagnostics(workbook);
    assert!(
        diagnostics
            .iter()
            .all(|d| d.code != "TB-GRAPH-REFERENCE-UNRESOLVED"),
        "unexpected unresolved diagnostics: {diagnostics:?}"
    );

    let d1 = graph_node(
        &graph,
        &referencing_edges(&graph, &cell_id(&graph, "Sheet1", "D1"))[0].to,
    );
    assert_eq!(prop_str(d1, "bounds"), "B1");
    assert_eq!(prop_str(d1, "resolution"), "resolved");

    let d2 = graph_node(
        &graph,
        &referencing_edges(&graph, &cell_id(&graph, "Sheet1", "D2"))[0].to,
    );
    assert_eq!(prop_str(d2, "bounds"), "B4");

    let d3 = graph_node(
        &graph,
        &referencing_edges(&graph, &cell_id(&graph, "Sheet1", "D3"))[0].to,
    );
    assert_eq!(prop_str(d3, "bounds"), "A1:B4");
}

#[test]
fn structured_this_row_uses_formula_anchor_and_interns_per_anchor_row() {
    let wb_id = workbook_id("structured-this-row");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "B2", "=Table1[@Amount]*2");
    set_formula(&mut sheet, "B3", "=Table1[@Amount]*3");
    set_formula(&mut sheet, "D5", "=Table1[@Amount]");
    let s1_id = sheet_id(&wb_id, "Sheet1");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    add_table(
        &mut workbook,
        1,
        "Table1",
        &s1_id,
        "A1:B4",
        &["Item", "Amount"],
        false,
    );
    let (graph, diagnostics) = graph_and_diagnostics(workbook);

    let b2 = graph_node(
        &graph,
        &referencing_edges(&graph, &cell_id(&graph, "Sheet1", "B2"))[0].to,
    );
    let b3 = graph_node(
        &graph,
        &referencing_edges(&graph, &cell_id(&graph, "Sheet1", "B3"))[0].to,
    );
    assert_eq!(prop_str(b2, "bounds"), "B2");
    assert_eq!(prop_str(b3, "bounds"), "B3");
    assert_ne!(b2.id, b3.id);
    assert_eq!(prop_int(b2, "anchor_row"), 2);
    assert_eq!(prop_int(b3, "anchor_row"), 3);

    let d1_edge = &referencing_edges(&graph, &cell_id(&graph, "Sheet1", "D5"))[0];
    assert_eq!(edge_prop_str(d1_edge, "resolution"), "unresolved");
    let d1 = graph_node(&graph, &d1_edge.to);
    assert_eq!(prop_str(d1, "resolution"), "unresolved");
    assert_eq!(
        prop_str(d1, "resolution_reason"),
        "this-row reference anchor is outside table"
    );
    assert!(diagnostic_codes(&diagnostics).contains(&"TB-GRAPH-REFERENCE-UNRESOLVED"));
}

#[test]
fn structured_reference_without_table_uses_implicit_table_context() {
    let wb_id = workbook_id("structured-implicit");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "B2", "=[@Amount]*2");
    let s1_id = sheet_id(&wb_id, "Sheet1");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    add_table(
        &mut workbook,
        1,
        "Sales",
        &s1_id,
        "A1:B3",
        &["Item", "Amount"],
        false,
    );
    let result = WorkbookGraph::from_document(&build_doc(workbook));
    assert!(result.diagnostics.is_empty());

    let edge = &referencing_edges(&result.graph, &cell_id(&result.graph, "Sheet1", "B2"))[0];
    assert_eq!(edge_prop_str(edge, "resolution"), "resolved");
    let range = graph_node(&result.graph, &edge.to);
    assert_eq!(prop_str(range, "table"), "Sales");
    assert_eq!(prop_str(range, "bounds"), "B2");
    assert_eq!(prop_str(range, "form"), "structured");
}

#[test]
fn structured_unknown_table_and_column_are_unresolved_with_warnings() {
    let wb_id = workbook_id("structured-unresolved");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "A1", "=SUM(MissingTable[Col])");
    set_formula(&mut sheet, "A2", "=SUM(Table1[Nope])");
    let s1_id = sheet_id(&wb_id, "Sheet1");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    add_table(
        &mut workbook,
        1,
        "Table1",
        &s1_id,
        "A1:B3",
        &["Item", "Amount"],
        false,
    );
    let (graph, diagnostics) = graph_and_diagnostics(workbook);

    let missing_table = graph_node(
        &graph,
        &referencing_edges(&graph, &cell_id(&graph, "Sheet1", "A1"))[0].to,
    );
    assert_eq!(prop_str(missing_table, "resolution"), "unresolved");
    assert_eq!(
        prop_str(missing_table, "resolution_reason"),
        "table not found"
    );
    assert_eq!(prop_str(missing_table, "form"), "structured");

    let missing_column = graph_node(
        &graph,
        &referencing_edges(&graph, &cell_id(&graph, "Sheet1", "A2"))[0].to,
    );
    assert_eq!(prop_str(missing_column, "resolution"), "unresolved");
    assert_eq!(
        prop_str(missing_column, "resolution_reason"),
        "unknown structured column"
    );
    assert_eq!(
        diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "TB-GRAPH-REFERENCE-UNRESOLVED")
            .count(),
        2
    );
}

#[test]
fn dynamic_indirect_and_offset_emit_dynamic_markers_and_static_args() {
    let wb_id = workbook_id("dynamic-refs");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "A1", "=INDIRECT(\"B1\")");
    set_formula(&mut sheet, "A2", "=OFFSET(C1,1,0)");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let result = WorkbookGraph::from_document(&build_doc(workbook));
    assert!(result.diagnostics.is_empty());

    let a1 = cell_node(&result.graph, "Sheet1", "A1");
    assert!(prop_bool(a1, "formula_dynamic"));
    assert!(prop_bool(a1, "formula_volatile"));
    assert_eq!(
        prop_array_strings(a1, "dynamic_functions"),
        vec!["INDIRECT"]
    );
    let edges1 = referencing_edges(&result.graph, &a1.id);
    assert_eq!(edges1.len(), 1);
    assert_eq!(edges1[0].ordinal, 0);
    assert_eq!(edge_prop_str(edges1[0], "reference_kind"), "dynamic");
    assert_eq!(edge_prop_str(edges1[0], "marker"), "dynamic");
    assert_eq!(edge_prop_str(edges1[0], "resolution"), "dynamic");
    let dynamic_range = graph_node(&result.graph, &edges1[0].to);
    assert_eq!(prop_str(dynamic_range, "form"), "dynamic");
    assert_eq!(prop_str(dynamic_range, "dynamic_function"), "INDIRECT");

    let a2 = cell_node(&result.graph, "Sheet1", "A2");
    let edges2 = referencing_edges(&result.graph, &a2.id);
    assert_eq!(edges2.len(), 2);
    assert_eq!(edge_prop_str(edges2[0], "marker"), "dynamic");
    assert_eq!(edge_prop_str(edges2[1], "marker"), "static");
    assert_eq!(edge_prop_str(edges2[1], "reference_kind"), "cell");
    let c1_range = graph_node(&result.graph, &edges2[1].to);
    assert_eq!(prop_str(c1_range, "bounds"), "C1");
}

#[test]
fn volatile_functions_set_deterministic_metadata() {
    let wb_id = workbook_id("volatile");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "A1", "=NOW()+RAND()");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let graph = graph_for(workbook);

    let a1 = cell_node(&graph, "Sheet1", "A1");
    assert!(prop_bool(a1, "formula_volatile"));
    assert!(!prop_bool(a1, "formula_dynamic"));
    let volatile = prop_array_strings(a1, "volatile_functions");
    let mut sorted = volatile.clone();
    sorted.sort();
    assert_eq!(volatile, sorted);
    assert_eq!(volatile, vec!["NOW", "RAND"]);
}

#[test]
fn unparseable_formula_gets_opaque_marker_diagnostic_and_preserves_raw_text() {
    let wb_id = workbook_id("opaque-formula");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "A1", "=SUM(");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let (graph, diagnostics) = graph_and_diagnostics(workbook);

    let a1 = cell_node(&graph, "Sheet1", "A1");
    assert_eq!(prop_str(a1, "formula_raw"), "=SUM(");
    assert_eq!(prop_str(a1, "formula_parse_status"), "unparseable");
    assert!(prop_bool(a1, "formula_opaque"));
    assert_eq!(prop_int(a1, "formula_reference_count"), 0);
    assert!(!prop_str(a1, "formula_parse_error").is_empty());
    assert!(!prop_str(a1, "formula_parse_error_code").is_empty());
    assert!(referencing_edges(&graph, &a1.id).is_empty());

    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code, "TB-GRAPH-FORMULA-OPAQUE");
    assert_eq!(diagnostics[0].severity, Severity::Warning);
    assert_eq!(diagnostics[0].category, DiagnosticCategory::Graph);
}

#[test]
fn empty_shared_formula_member_is_marked_opaque_empty() {
    let wb_id = workbook_id("empty-shared");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    formula_with_kind(
        &mut sheet,
        "A2",
        "",
        formula_kind_shared(1, Some("A1"), Some("A1:A3")),
    );
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let (graph, diagnostics) = graph_and_diagnostics(workbook);

    let a2 = cell_node(&graph, "Sheet1", "A2");
    assert_eq!(prop_str(a2, "formula_parse_status"), "empty");
    assert!(prop_bool(a2, "formula_opaque"));
    assert_eq!(prop_str(a2, "formula_kind"), "shared");
    assert_eq!(prop_int(a2, "formula_shared_index"), 1);
    assert_eq!(
        diagnostic_codes(&diagnostics),
        vec!["TB-GRAPH-FORMULA-OPAQUE"]
    );
}

#[test]
fn opaque_defined_name_refers_to_warns_and_preserves_raw_text() {
    let wb_id = workbook_id("opaque-name");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_number(&mut sheet, "A1", 1.0);
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    add_defined_name(&mut workbook, "Broken", DefinedNameScope::Workbook, "=SUM(");
    let (graph, diagnostics) = graph_and_diagnostics(workbook);

    let name = defined_name_node(&graph, "Broken");
    assert_eq!(prop_str(name, "refers_to_status"), "opaque");
    assert_eq!(prop_int(name, "defines_count"), 0);
    assert_eq!(prop_str(name, "refers_to"), "=SUM(");
    assert!(!prop_str(name, "refers_to_parse_error").is_empty());
    assert_eq!(diagnostic_codes(&diagnostics), vec!["TB-GRAPH-NAME-OPAQUE"]);
}

#[test]
fn spill_reference_marks_reference_edge_with_spill_property() {
    let wb_id = workbook_id("spill-ref");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "B1", "=SUM(A1#)");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let graph = graph_for(workbook);

    let edge = &referencing_edges(&graph, &cell_id(&graph, "Sheet1", "B1"))[0];
    assert!(edge_prop_bool(edge, "spill"));
    let range = graph_node(&graph, &edge.to);
    assert_eq!(prop_str(range, "bounds"), "A1");
}

#[test]
fn let_and_lambda_locals_are_not_treated_as_defined_name_references() {
    let wb_id = workbook_id("let-lambda-locals");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_number(&mut sheet, "C1", 99.0);
    set_formula(&mut sheet, "A1", "=LET(x,B1,x+1)");
    set_formula(&mut sheet, "A2", "=LAMBDA(y,y+1)(2)");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    add_defined_name(
        &mut workbook,
        "x",
        DefinedNameScope::Workbook,
        "Sheet1!$C$1",
    );
    add_defined_name(
        &mut workbook,
        "y",
        DefinedNameScope::Workbook,
        "Sheet1!$C$1",
    );
    let result = WorkbookGraph::from_document(&build_doc(workbook));
    assert!(result.diagnostics.is_empty());

    let a1_edges = referencing_edges(&result.graph, &cell_id(&result.graph, "Sheet1", "A1"));
    assert_eq!(a1_edges.len(), 1);
    assert_eq!(edge_prop_str(a1_edges[0], "reference_kind"), "cell");
    assert_eq!(
        prop_str(graph_node(&result.graph, &a1_edges[0].to), "bounds"),
        "B1"
    );

    let a2_edges = referencing_edges(&result.graph, &cell_id(&result.graph, "Sheet1", "A2"));
    assert!(a2_edges.is_empty());
}

#[test]
fn union_and_intersection_operands_extract_references_without_panicking() {
    let wb_id = workbook_id("union-intersection");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "D1", "=SUM((A1,B2))");
    set_formula(&mut sheet, "D2", "=SUM(A1:A2 B2:B3)");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let result = WorkbookGraph::from_document(&build_doc(workbook));
    assert!(result.diagnostics.is_empty());

    let d1_edges = referencing_edges(&result.graph, &cell_id(&result.graph, "Sheet1", "D1"));
    assert_eq!(d1_edges.len(), 2);
    let d2_edges = referencing_edges(&result.graph, &cell_id(&result.graph, "Sheet1", "D2"));
    assert_eq!(d2_edges.len(), 2);
    for edge in d1_edges.into_iter().chain(d2_edges) {
        assert!(matches!(
            edge_prop_str(edge, "resolution"),
            "resolved" | "unresolved"
        ));
    }
}

#[test]
fn diagnostics_are_sorted_and_deterministic() {
    let wb_id = workbook_id("sorted-diagnostics");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "C1", "=SUM(");
    set_formula(&mut sheet, "A1", "=MissingOne");
    set_formula(&mut sheet, "B1", "=MissingTwo");
    let mut workbook = Workbook::new(wb_id.clone());
    workbook.add_sheet(sheet).expect("sheet");
    add_defined_name(&mut workbook, "Broken", DefinedNameScope::Workbook, "=SUM(");
    let doc = build_doc(workbook);
    let first = WorkbookGraph::from_document(&doc);
    let second = WorkbookGraph::from_document(&doc);
    assert_eq!(first, second);
    assert!(first.diagnostics.windows(2).all(|pair| pair[0] <= pair[1]));
    assert!(first.diagnostics.len() >= 4);
}

#[test]
fn range_key_index_tracks_interned_ranges_and_lookup_helpers_work() {
    let wb_id = workbook_id("range-index");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_formula(&mut sheet, "C1", "=A1+B1:B2");
    let mut workbook = Workbook::new(wb_id);
    workbook.add_sheet(sheet).expect("sheet");
    let graph = graph_for(workbook);

    assert_eq!(graph.range_keys().count(), 2);
    for (key, node_id) in graph.range_keys() {
        let node = graph.range_node(key).expect("range lookup by key");
        assert_eq!(&node.id, node_id);
        assert_eq!(graph.range_node_id(key), Some(node_id));
        assert_eq!(graph.range_key_for_node(node_id), Some(key));
        assert_eq!(prop_str(node, "range_key"), key.canonical_string());
        assert_eq!(graph.node(node_id).expect("node").kind, NodeKind::Range);
    }

    let a1_addr = addr("A1");
    let key = RangeKey::new(
        RangeForm::Cell,
        RangeSheetScope::Single("Sheet1".to_owned()),
        Some(teburu_graph::RangeBounds::Cells {
            top_left: a1_addr,
            bottom_right: a1_addr,
        }),
        None,
    );
    assert!(graph.range_node(&key).is_some());
    assert!(graph.cell_node_by_a1("Sheet1", "C1").is_some());
    assert!(graph.cell_node_by_a1("missing", "A1").is_none());
    assert!(graph.cell_node_by_a1("Sheet1", "not-an-address").is_none());
    assert!(
        graph
            .sheet_node(&sheet_id(&wb_id_of(&graph), "Sheet1"))
            .is_some()
    );
    assert_eq!(
        graph
            .cell_node(&sheet_id(&wb_id_of(&graph), "Sheet1"), addr("C1"))
            .map(|n| n.id.clone()),
        Some(cell_id(&graph, "Sheet1", "C1"))
    );
    assert!(
        graph
            .node(&teburu_core::ids::NodeId::derive(&[b"missing"]))
            .is_none()
    );
}

fn wb_id_of(graph: &WorkbookGraph) -> teburu_core::ids::WorkbookId {
    let workbook = graph.workbook_node().expect("workbook node");
    teburu_core::ids::WorkbookId::parse(prop_str(workbook, "workbook_id")).expect("workbook id")
}

#[test]
fn build_result_can_be_split_and_graph_equality_tracks_content() {
    let wb_id = workbook_id("build-result");
    let mut sheet = make_sheet(&wb_id, "Sheet1");
    set_number(&mut sheet, "A1", 1.0);
    let mut workbook = Workbook::new(wb_id.clone());
    workbook.add_sheet(sheet).expect("sheet");
    let result: GraphBuildResult = WorkbookGraph::from_document(&build_doc(workbook));
    let diagnostics_len = result.diagnostics.len();
    let (graph, diagnostics) = result.into_parts();
    assert_eq!(diagnostics.len(), diagnostics_len);
    assert_eq!(graph.validate(), Ok(()));

    let mut sheet2 = make_sheet(&wb_id, "Sheet1");
    set_number(&mut sheet2, "A1", 2.0);
    let mut workbook2 = Workbook::new(wb_id);
    workbook2.add_sheet(sheet2).expect("sheet");
    let graph2 = graph_for(workbook2);
    assert_ne!(graph, graph2);
}

fn graph_node<'a>(
    graph: &'a WorkbookGraph,
    id: &teburu_core::ids::NodeId,
) -> &'a teburu_graph::Node {
    graph.node(id).expect("node exists")
}
