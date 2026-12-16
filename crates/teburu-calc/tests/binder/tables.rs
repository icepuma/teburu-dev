use super::*;

#[test]
fn structured_this_row_refs_use_formula_anchor_and_report_missing_anchor() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_table(
        1,
        "Sales",
        "Sheet1",
        "A1:B4",
        vec![column(1, "Amount"), column(2, "Qty")],
        true,
        false,
    );

    let result = fixture.bind_at("Sheet1", "=[@Amount]+Sales[@Qty]", "B2");
    assert!(
        result.diagnostics.is_empty(),
        "diagnostics: {:?}",
        result.diagnostics
    );
    let bound = bound_formula(&result);
    let mut refs = Vec::new();
    collect_structured(&bound.root, &mut refs);
    assert_eq!(refs.len(), 2);
    assert_eq!(refs[0].table_name.as_deref(), Some("Sales"));
    assert!(refs[0].uses_this_row);
    assert_eq!(refs[0].anchor_row, Some(2));
    assert_eq!(refs[0].bounds.expect("bounds").to_string(), "A2");
    assert_eq!(refs[1].bounds.expect("bounds").to_string(), "B2");

    let no_anchor = fixture.bind("Sheet1", "=Sales[@Amount]");
    assert!(diagnostic_codes(&no_anchor).contains(&DIAG_STRUCTURED_UNRESOLVED));
    let no_anchor_bound = bound_formula(&no_anchor);
    let mut refs = Vec::new();
    collect_structured(&no_anchor_bound.root, &mut refs);
    assert!(matches!(
        refs[0].status,
        StructuredStatus::Unresolved { ref reason } if reason.contains("anchor")
    ));

    let outside = fixture.bind_at("Sheet1", "=Sales[@Amount]", "B10");
    assert!(diagnostic_codes(&outside).contains(&DIAG_STRUCTURED_UNRESOLVED));

    let tableless_outside = fixture.bind_at("Sheet1", "=[@Amount]", "B10");
    assert!(diagnostic_codes(&tableless_outside).contains(&DIAG_STRUCTURED_UNRESOLVED));

    let this_row_keyword =
        bound_formula(&fixture.bind_at("Sheet1", "=Sales[[#This Row],[Amount]]", "B3"));
    let mut refs = Vec::new();
    collect_structured(&this_row_keyword.root, &mut refs);
    assert!(refs[0].uses_this_row);
    assert_eq!(refs[0].anchor_row, Some(3));
    assert_eq!(refs[0].bounds.expect("bounds").to_string(), "A3");

    let this_row_all = bound_formula(&fixture.bind_at("Sheet1", "=Sales[#This Row]", "B3"));
    let mut refs = Vec::new();
    collect_structured(&this_row_all.root, &mut refs);
    assert_eq!(refs[0].bounds.expect("bounds").to_string(), "A3:B3");
}

#[test]
fn structured_compound_and_column_ranges_and_discontiguous_errors() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_table(
        1,
        "Sales",
        "Sheet1",
        "A1:C5",
        vec![column(1, "Amount"), column(2, "Qty"), column(3, "Price")],
        true,
        true,
    );

    let col_range = bound_formula(&fixture.bind("Sheet1", "=SUM(Sales[[Amount]:[Price]])"));
    let mut refs = Vec::new();
    collect_structured(&col_range.root, &mut refs);
    assert_eq!(refs[0].bounds.expect("bounds").to_string(), "A2:C4");
    assert_eq!(refs[0].columns.len(), 3);

    let compound = bound_formula(&fixture.bind("Sheet1", "=SUM(Sales[[#Data],[Amount]])"));
    let mut refs = Vec::new();
    collect_structured(&compound.root, &mut refs);
    assert_eq!(refs[0].bounds.expect("bounds").to_string(), "A2:A4");

    let header_range = bound_formula(&fixture.bind("Sheet1", "=Sales[[#Headers],[Amount]:[Qty]]"));
    let mut refs = Vec::new();
    collect_structured(&header_range.root, &mut refs);
    assert_eq!(refs[0].bounds.expect("bounds").to_string(), "A1:B1");

    let discontiguous = fixture.bind("Sheet1", "=SUM(Sales[[#Headers],[#Totals]])");
    assert!(diagnostic_codes(&discontiguous).contains(&DIAG_STRUCTURED_UNRESOLVED));
    let discontiguous_bound = bound_formula(&discontiguous);
    let mut refs = Vec::new();
    collect_structured(&discontiguous_bound.root, &mut refs);
    assert!(matches!(
        refs[0].status,
        StructuredStatus::Unresolved { ref reason } if reason.contains("discontiguous")
    ));

    let inverted = fixture.bind("Sheet1", "=SUM(Sales[[Price]:[Amount]])");
    assert!(diagnostic_codes(&inverted).contains(&DIAG_STRUCTURED_UNRESOLVED));
    let inverted_bound = bound_formula(&inverted);
    let mut refs = Vec::new();
    collect_structured(&inverted_bound.root, &mut refs);
    assert!(matches!(
        refs[0].status,
        StructuredStatus::Unresolved { ref reason } if reason.contains("inverted")
    ));
}

#[test]
fn structured_missing_table_column_and_tableless_refs_diagnose() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_table(
        1,
        "Sales",
        "Sheet1",
        "A1:B3",
        vec![column(1, "Amount"), column(2, "Qty")],
        true,
        false,
    );

    let missing_col = fixture.bind("Sheet1", "=SUM(Sales[NoSuchCol])");
    assert!(diagnostic_codes(&missing_col).contains(&DIAG_STRUCTURED_UNRESOLVED));
    let missing_col_bound = bound_formula(&missing_col);
    let mut refs = Vec::new();
    collect_structured(&missing_col_bound.root, &mut refs);
    assert!(
        matches!(refs[0].status, StructuredStatus::Unresolved { ref reason } if reason.contains("NoSuchCol"))
    );

    let missing_table = fixture.bind("Sheet1", "=SUM(NoTable[Amount])");
    assert!(diagnostic_codes(&missing_table).contains(&DIAG_STRUCTURED_UNRESOLVED));
    let missing_table_bound = bound_formula(&missing_table);
    let mut refs = Vec::new();
    collect_structured(&missing_table_bound.root, &mut refs);
    assert!(
        matches!(refs[0].status, StructuredStatus::Unresolved { ref reason } if reason.contains("not found"))
    );

    let tableless = fixture.bind_at("Sheet1", "=[@Qty]", "B2");
    assert!(
        tableless.diagnostics.is_empty(),
        "diagnostics: {:?}",
        tableless.diagnostics
    );
    let tableless_bound = bound_formula(&tableless);
    let mut refs = Vec::new();
    collect_structured(&tableless_bound.root, &mut refs);
    assert_eq!(refs[0].table_name.as_deref(), Some("Sales"));
    assert!(refs[0].uses_this_row);
    assert_eq!(refs[0].bounds.expect("bounds").to_string(), "B2");

    let deps = extract_dependencies(&missing_col_bound);
    assert!(deps.dependencies.is_empty());
    assert!(
        deps.diagnostics
            .iter()
            .any(|d| d.code == DIAG_DEPENDENCY_UNRESOLVED)
    );
}

#[test]
fn structured_calculated_column_and_totals_metadata_capture() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    let amount = column(1, "Amount")
        .with_calculated_column_formula(CoreFormula::normal("=[@Qty]*[@Price]"))
        .with_totals_row_function("sum")
        .with_totals_row_label("Total");
    let qty = column(2, "Qty");
    let price = column(3, "Price");
    fixture.add_table(
        1,
        "Sales",
        "Sheet1",
        "A1:C4",
        vec![amount, qty, price],
        true,
        true,
    );
    let result = fixture.bind("Sheet1", "=SUM(Sales[[#Data],[Amount]])");
    let bound = bound_formula(&result);
    let mut refs = Vec::new();
    collect_structured(&bound.root, &mut refs);
    let structured = refs[0];
    assert_eq!(structured.columns.len(), 1);
    assert!(structured.columns[0].has_calculated_formula);
    assert_eq!(
        structured.columns[0].calculated_column_formula.as_deref(),
        Some("=[@Qty]*[@Price]")
    );
    assert_eq!(
        structured.columns[0].totals_row_function.as_deref(),
        Some("sum")
    );
    assert_eq!(
        structured.columns[0].totals_row_label.as_deref(),
        Some("Total")
    );
}

#[test]
fn structured_keywords_require_header_and_totals_rows() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_table(
        1,
        "NoTotals",
        "Sheet1",
        "A1:B3",
        vec![column(1, "A"), column(2, "B")],
        true,
        false,
    );
    fixture.add_table(
        2,
        "NoHeader",
        "Sheet1",
        "D1:E2",
        vec![column(1, "A"), column(2, "B")],
        false,
        false,
    );
    let no_totals = fixture.bind("Sheet1", "=NoTotals[#Totals]");
    assert!(diagnostic_codes(&no_totals).contains(&DIAG_STRUCTURED_UNRESOLVED));
    let bound = bound_formula(&no_totals);
    let mut refs = Vec::new();
    collect_structured(&bound.root, &mut refs);
    assert!(
        matches!(refs[0].status, StructuredStatus::Unresolved { ref reason } if reason.contains("totals"))
    );

    let no_header = fixture.bind("Sheet1", "=NoHeader[#Headers]");
    assert!(diagnostic_codes(&no_header).contains(&DIAG_STRUCTURED_UNRESOLVED));
    let bound = bound_formula(&no_header);
    let mut refs = Vec::new();
    collect_structured(&bound.root, &mut refs);
    assert!(
        matches!(refs[0].status, StructuredStatus::Unresolved { ref reason } if reason.contains("header"))
    );
}

#[test]
fn missing_arguments_and_array_constants_preserved() {
    let fixture = Fixture::new(&["Sheet1"]);
    let result = fixture.bind("Sheet1", "=IF(A1,,B1)+SUM({1,2;3,4})");
    assert!(result.diagnostics.is_empty());
    let bound = bound_formula(&result);
    match &bound.root.kind {
        BoundExprKind::Binary { left, right, .. } => {
            match &left.kind {
                BoundExprKind::Call { target, args, .. } => {
                    assert!(
                        matches!(target, CallTarget::Function(symbol) if symbol.canonical_name == "IF")
                    );
                    assert_eq!(args.len(), 3);
                    assert!(matches!(args[1].kind, BoundExprKind::Missing));
                }
                other => panic!("expected IF call, found {other:?}"),
            }
            match &right.kind {
                BoundExprKind::Call { args, .. } => match &args[0].kind {
                    BoundExprKind::Array(array) => {
                        assert_eq!(array.rows.len(), 2);
                        assert_eq!(array.rows[0].len(), 2);
                    }
                    other => panic!("expected array, found {other:?}"),
                },
                other => panic!("expected SUM call, found {other:?}"),
            }
        }
        other => panic!("expected binary, found {other:?}"),
    }
    let deps = extract_dependencies(&bound);
    assert_eq!(deps.dependencies.len(), 2);
}
