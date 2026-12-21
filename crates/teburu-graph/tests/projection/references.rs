use super::*;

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
    assert_eq!(
        prop_str(workbook_node, "workbook_id"),
        wb_id.to_text().as_str()
    );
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
    assert_eq!(
        prop_str(target2, "scope_sheet_id"),
        s2_id.to_text().as_str()
    );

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
