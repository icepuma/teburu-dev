use super::*;

#[test]
fn unknown_name_and_qualified_missing_sheet_diagnostics_have_spans() {
    let fixture = Fixture::new(&["Sheet1"]);
    let unknown = fixture.bind_at("Sheet1", "=NoSuchName", "C4");
    assert!(diagnostic_codes(&unknown).contains(&DIAG_NAME_UNKNOWN));
    let diagnostic = unknown
        .diagnostics
        .iter()
        .find(|d| d.code == DIAG_NAME_UNKNOWN)
        .expect("unknown name diagnostic");
    match &diagnostic.primary {
        teburu_core::diagnostic::DiagnosticLocation::FormulaSpan {
            sheet,
            cell,
            start,
            end,
        } => {
            assert_eq!(sheet.as_deref(), Some("Sheet1"));
            assert_eq!(*cell, Some(CellAddr::parse_a1("C4").expect("C4")));
            assert!(*start < *end);
        }
        other => panic!("expected formula span, found {other:?}"),
    }

    let missing = fixture.bind("Sheet1", "=NoSheet!A1");
    assert!(diagnostic_codes(&missing).contains(&DIAG_REF_UNRESOLVED));

    let out_of_grid = fixture.bind("Sheet1", "=XFE1");
    assert!(diagnostic_codes(&out_of_grid).contains(&DIAG_NAME_UNKNOWN));
}

#[test]
fn defined_name_unresolved_target_diagnoses_when_referenced() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_name("BrokenTarget", DefinedNameScope::Workbook, "=NoSheet!A1");
    let result = fixture.bind("Sheet1", "=BrokenTarget");
    assert!(diagnostic_codes(&result).contains(&DIAG_NAME_TARGET_UNRESOLVED));
    let bound = bound_formula(&result);
    let deps = extract_dependencies(&bound);
    assert!(
        deps.diagnostics
            .iter()
            .any(|d| d.code == DIAG_DEPENDENCY_UNRESOLVED)
    );
}

#[test]
fn spill_through_defined_single_cell_name_is_valid() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_name("AnchorCell", DefinedNameScope::Workbook, "=Sheet1!$A$1");
    let result = fixture.bind("Sheet1", "=AnchorCell#");
    assert!(
        result.diagnostics.is_empty(),
        "diagnostics: {:?}",
        result.diagnostics
    );
    let bound = bound_formula(&result);
    match &bound.root.kind {
        BoundExprKind::Spill { anchor, valid, .. } => {
            assert!(valid);
            assert_eq!(anchor, &Some(CellAddr::parse_a1("A1").expect("A1")));
        }
        other => panic!("expected spill, found {other:?}"),
    }
}

#[test]
fn range_reference_forms_cover_single_and_qualified_3d_whole_columns() {
    let fixture = Fixture::new(&["Sheet1", "Sheet2"]);
    let result = fixture.bind("Sheet1", "=SUM(Sheet1:Sheet2!A:C)");
    assert!(result.diagnostics.is_empty());
    let bound = bound_formula(&result);
    let mut refs = Vec::new();
    collect_refs(&bound.root, &mut refs);
    assert_eq!(refs[0].form, ReferenceForm::ThreeD);
    assert!(matches!(refs[0].bounds, RangeRef::WholeColumns { .. }));
    let deps = extract_dependencies(&bound);
    assert!(matches!(
        deps.dependencies.first(),
        Some(Dependency::ThreeD { bounds, .. }) if matches!(bounds, RangeRef::WholeColumns { .. })
    ));
}
