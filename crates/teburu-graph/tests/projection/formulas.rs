use super::*;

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
