use super::*;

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
