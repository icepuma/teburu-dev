use super::*;

#[test]
fn unqualified_qualified_and_absolute_refs_preserve_resolution_and_flags() {
    let fixture = Fixture::new(&["Sheet1", "Sheet2"]);
    let result = fixture.bind("Sheet1", "=A1+$B$2+Sheet2!C3");
    assert!(result.diagnostics.is_empty());
    let bound = bound_formula(&result);
    match &bound.root.kind {
        BoundExprKind::Binary { left, .. } => match &left.kind {
            BoundExprKind::Binary {
                left: first,
                right: second,
                ..
            } => {
                let first_ref = bound_ref(first);
                assert_eq!(first_ref.form, ReferenceForm::Cell);
                match &first_ref.resolution {
                    ReferenceResolution::Local(SheetTarget::Single { sheet_name, .. }) => {
                        assert_eq!(sheet_name, "Sheet1");
                    }
                    other => panic!("expected local sheet resolution, found {other:?}"),
                }
                assert_eq!(first_ref.bounds.to_string(), "A1");

                let second_ref = bound_ref(second);
                match second_ref.bounds {
                    RangeRef::Cells { start, end } => {
                        assert_eq!(start.to_string(), "$B$2");
                        assert_eq!(end.to_string(), "$B$2");
                        assert!(start.col_absolute() && start.row_absolute());
                    }
                    other => panic!("expected cell range, found {other:?}"),
                }
            }
            other => panic!("expected binary, found {other:?}"),
        },
        other => panic!("expected binary root, found {other:?}"),
    }
    match &bound.root.kind {
        BoundExprKind::Binary { right, .. } => {
            let third_ref = bound_ref(right);
            match &third_ref.resolution {
                ReferenceResolution::Local(SheetTarget::Single { sheet_name, .. }) => {
                    assert_eq!(sheet_name, "Sheet2");
                }
                other => panic!("expected Sheet2 resolution, found {other:?}"),
            }
        }
        other => panic!("expected binary root, found {other:?}"),
    }
    let deps = extract_dependencies(&bound);
    assert_eq!(deps.dependencies.len(), 3);
}

#[test]
fn missing_sheet_and_reversed_or_missing_3d_refs_diagnose_unresolved() {
    let fixture = Fixture::new(&["Sheet1", "Sheet2", "Sheet3"]);
    let missing = fixture.bind("Sheet1", "=Missing!A1");
    assert!(diagnostic_codes(&missing).contains(&DIAG_REF_UNRESOLVED));
    let missing_bound = bound_formula(&missing);
    assert!(bound_ref(&missing_bound.root).is_unresolved());

    let reversed = fixture.bind("Sheet1", "=Sheet3:Sheet2!A1");
    assert!(diagnostic_codes(&reversed).contains(&DIAG_REF_UNRESOLVED));
    let reversed_bound = bound_formula(&reversed);
    match &bound_ref(&reversed_bound.root).resolution {
        ReferenceResolution::Unresolved(unresolved) => {
            assert!(unresolved.reason.contains("reversed"));
        }
        other => panic!("expected unresolved, found {other:?}"),
    }

    let missing_end = fixture.bind("Sheet1", "=Sheet1:Missing!A1");
    assert!(diagnostic_codes(&missing_end).contains(&DIAG_REF_UNRESOLVED));
    let missing_end_bound = bound_formula(&missing_end);
    assert!(bound_ref(&missing_end_bound.root).is_unresolved());

    let deps = extract_dependencies(&missing_bound);
    assert!(deps.dependencies.is_empty());
    assert!(
        deps.diagnostics
            .iter()
            .any(|d| d.code == DIAG_DEPENDENCY_UNRESOLVED)
    );
}

#[test]
fn three_d_range_binds_ordered_sheet_span() {
    let fixture = Fixture::new(&["Sheet1", "Sheet2", "Sheet3"]);
    let result = fixture.bind("Sheet2", "=SUM(Sheet1:Sheet3!A1:B2)");
    assert!(result.diagnostics.is_empty());
    let bound = bound_formula(&result);
    let args = match &bound.root.kind {
        BoundExprKind::Call { args, .. } => args,
        other => panic!("expected call, found {other:?}"),
    };
    let reference = bound_ref(&args[0]);
    assert_eq!(reference.form, ReferenceForm::ThreeD);
    match &reference.resolution {
        ReferenceResolution::Local(SheetTarget::ThreeD {
            start_sheet_name,
            end_sheet_name,
            sheet_ids,
            sheet_names,
            ..
        }) => {
            assert_eq!(start_sheet_name, "Sheet1");
            assert_eq!(end_sheet_name, "Sheet3");
            assert_eq!(sheet_ids.len(), 3);
            assert_eq!(
                sheet_names,
                &vec![
                    "Sheet1".to_owned(),
                    "Sheet2".to_owned(),
                    "Sheet3".to_owned()
                ]
            );
        }
        other => panic!("expected 3D target, found {other:?}"),
    }
    let deps = extract_dependencies(&bound);
    match &deps.dependencies[0] {
        Dependency::ThreeD {
            start_sheet_name,
            end_sheet_name,
            sheet_ids,
            bounds,
            ..
        } => {
            assert_eq!(start_sheet_name, "Sheet1");
            assert_eq!(end_sheet_name, "Sheet3");
            assert_eq!(sheet_ids.len(), 3);
            assert_eq!(bounds.to_string(), "A1:B2");
        }
        other => panic!("expected 3D dependency, found {other:?}"),
    }

    let single = bound_formula(&fixture.bind("Sheet1", "=SUM(Sheet2:Sheet2!A1)"));
    let single_args = match &single.root.kind {
        BoundExprKind::Call { args, .. } => args,
        other => panic!("expected call, found {other:?}"),
    };
    assert!(matches!(
        bound_ref(&single_args[0]).resolution,
        ReferenceResolution::Local(SheetTarget::ThreeD { ref sheet_ids, .. }) if sheet_ids.len() == 1
    ));
}

#[test]
fn whole_column_and_whole_row_refs_bind_with_forms_and_deps() {
    let fixture = Fixture::new(&["Sheet1"]);
    let result = fixture.bind("Sheet1", "=SUM(A:C)+SUM($A:C)+SUM(2:4)");
    assert!(result.diagnostics.is_empty());
    let bound = bound_formula(&result);
    let mut refs = Vec::new();
    collect_refs(&bound.root, &mut refs);
    assert_eq!(refs.len(), 3);
    assert!(
        matches!(refs[0].bounds, RangeRef::WholeColumns { start, end } if start.to_string() == "A" && end.to_string() == "C")
    );
    assert_eq!(refs[0].form, ReferenceForm::WholeColumns);
    assert!(
        matches!(refs[1].bounds, RangeRef::WholeColumns { start, end } if start.to_string() == "$A" && end.to_string() == "C")
    );
    assert!(
        matches!(refs[2].bounds, RangeRef::WholeRows { start, end } if start.to_string() == "2" && end.to_string() == "4")
    );
    assert_eq!(refs[2].form, ReferenceForm::WholeRows);

    let deps = extract_dependencies(&bound);
    assert!(deps.dependencies.iter().any(|d| matches!(
        d,
        Dependency::WholeColumns {
            first_col: 1,
            last_col: 3,
            ..
        }
    )));
    assert!(deps.dependencies.iter().any(|d| matches!(
        d,
        Dependency::WholeRows {
            first_row: 2,
            last_row: 4,
            ..
        }
    )));
    assert_eq!(
        deps.dependencies
            .iter()
            .filter(|d| matches!(
                d,
                Dependency::WholeColumns {
                    first_col: 1,
                    last_col: 3,
                    ..
                }
            ))
            .count(),
        1,
        "$A:C and A:C dedupe to one dependency"
    );
}

#[test]
fn external_refs_bind_declared_and_undeclared_targets() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_external(1, "https://example.invalid/Book.xlsx", &["Data"]);
    let result = fixture.bind(
        "Sheet1",
        "=[1]Data!A1+[Book.xlsx]Data!B2+[Other.xlsx]Sheet1!C3",
    );
    let bound = bound_formula(&result);
    let mut refs = Vec::new();
    collect_refs(&bound.root, &mut refs);
    assert_eq!(refs.len(), 3);
    for reference in [refs[0], refs[1]] {
        assert_eq!(reference.form, ReferenceForm::External);
        match &reference.resolution {
            ReferenceResolution::External { target, sheets } => {
                assert!(target.declared);
                assert_eq!(target.link_index, Some(1));
                assert_eq!(target.target, "https://example.invalid/Book.xlsx");
                assert_eq!(sheets, "Data");
            }
            other => panic!("expected external target, found {other:?}"),
        }
    }
    match &refs[2].resolution {
        ReferenceResolution::External { target, .. } => {
            assert!(!target.declared);
            assert_eq!(target.target, "other.xlsx");
        }
        other => panic!("expected external target, found {other:?}"),
    }
    assert!(diagnostic_codes(&result).contains(&DIAG_EXTERNAL_UNDECLARED));
    assert_eq!(
        result
            .diagnostics
            .iter()
            .filter(|d| d.code == DIAG_EXTERNAL_UNDECLARED)
            .count(),
        1
    );

    let deps = extract_dependencies(&bound);
    assert!(
        deps.dependencies
            .iter()
            .any(|d| matches!(d, Dependency::External { target, sheets, bounds: Some(b), .. } if target.declared && sheets == "Data" && b.to_string() == "A1"))
    );
    assert!(
        deps.dependencies
            .iter()
            .any(|d| matches!(d, Dependency::External { target, .. } if !target.declared && target.target == "other.xlsx"))
    );
}

#[test]
fn external_defined_name_binds_typed_external_name() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_external(1, "Book.xlsx", &["Data"]);
    let result = fixture.bind("Sheet1", "=[Book.xlsx]Data!MyName");
    assert!(result.diagnostics.is_empty());
    let bound = bound_formula(&result);
    match &bound.root.kind {
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::External {
                target,
                sheets,
                name: external_name,
            } => {
                assert!(target.declared);
                assert_eq!(target.link_index, Some(1));
                assert_eq!(sheets, "Data");
                assert_eq!(external_name, "MyName");
            }
            other => panic!("expected external name, found {other:?}"),
        },
        other => panic!("expected name, found {other:?}"),
    }
    let deps = extract_dependencies(&bound);
    assert!(
        deps.dependencies
            .iter()
            .any(|d| matches!(d, Dependency::External { name: Some(name), bounds: None, .. } if name == "MyName"))
    );
}

#[test]
fn range_operator_collapses_to_single_range_dependency_and_normalizes_bounds() {
    let fixture = Fixture::new(&["Sheet1", "Sheet2"]);
    let result = fixture.bind("Sheet1", "=SUM(A1:B2)+SUM(B2:A1)+SUM(Sheet2!A1:B2)");
    assert!(result.diagnostics.is_empty());
    let bound = bound_formula(&result);
    let mut refs = Vec::new();
    collect_refs(&bound.root, &mut refs);
    assert_eq!(refs.len(), 3);
    assert_eq!(refs[0].form, ReferenceForm::Range);
    assert_eq!(refs[0].bounds.to_string(), "A1:B2");
    assert_eq!(refs[1].bounds.to_string(), "A1:B2");
    match &refs[2].resolution {
        ReferenceResolution::Local(SheetTarget::Single { sheet_name, .. }) => {
            assert_eq!(sheet_name, "Sheet2");
        }
        other => panic!("expected Sheet2, found {other:?}"),
    }
    let deps = extract_dependencies(&bound);
    assert_eq!(deps.dependencies.len(), 2);
    assert!(deps.dependencies.iter().any(|d| matches!(d, Dependency::Range { bounds, sheet_name, .. } if sheet_name == "Sheet1" && bounds.to_string() == "A1:B2")));
    assert!(deps.dependencies.iter().any(|d| matches!(d, Dependency::Range { bounds, sheet_name, .. } if sheet_name == "Sheet2" && bounds.to_string() == "A1:B2")));
}

#[test]
fn out_of_bounds_hand_built_ast_reports_ref_error_without_panicking() {
    let fixture = Fixture::new(&["Sheet1"]);
    let sheet_id = fixture.sheet("Sheet1");
    let expr = Expr::new(
        ExprKind::CellRef(AstCellRef {
            qualifier: None,
            col: 16_385,
            row: 1,
            col_abs: false,
            row_abs: false,
        }),
        Span::new(0, 5),
    );
    let result = bind_formula_ast(
        &fixture.workbook,
        &sheet_id,
        "=XFE1",
        &expr,
        &BindOptions::default(),
    );
    assert_eq!(result.status, BindStatus::Bound);
    assert!(diagnostic_codes(&result).contains(&DIAG_REF_OUT_OF_BOUNDS));
    let bound = bound_formula(&result);
    assert!(matches!(
        bound.root.kind,
        BoundExprKind::Error(ErrorLiteral::Ref)
    ));

    let bad_col = Expr::new(
        ExprKind::ColumnRef(AstColumnRef {
            qualifier: None,
            col: 0,
            abs: false,
        }),
        Span::new(0, 1),
    );
    let col_result = bind_formula_ast(
        &fixture.workbook,
        &sheet_id,
        "A",
        &bad_col,
        &BindOptions::default(),
    );
    assert!(diagnostic_codes(&col_result).contains(&DIAG_REF_OUT_OF_BOUNDS));
    assert!(matches!(
        bound_formula(&col_result).root.kind,
        BoundExprKind::Error(ErrorLiteral::Ref)
    ));

    let bad_row = Expr::new(
        ExprKind::RowRef(AstRowRef {
            qualifier: None,
            row: 1_048_577,
            abs: false,
        }),
        Span::new(0, 1),
    );
    let row_result = bind_formula_ast(
        &fixture.workbook,
        &sheet_id,
        "1",
        &bad_row,
        &BindOptions::default(),
    );
    assert!(diagnostic_codes(&row_result).contains(&DIAG_REF_OUT_OF_BOUNDS));
}

#[test]
fn structured_column_and_keywords_resolve_to_expected_ranges() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_table(
        1,
        "Sales",
        "Sheet1",
        "A1:C5",
        vec![
            column(1, "Amount").with_totals_row_function("sum"),
            column(2, "Qty"),
            column(3, "Price"),
        ],
        true,
        true,
    );

    let column_bound = bound_formula(&fixture.bind("Sheet1", "=SUM(Sales[Amount])"));
    match &column_bound.root.kind {
        BoundExprKind::Call { args, .. } => match &args[0].kind {
            BoundExprKind::StructuredReference(structured) => {
                assert_eq!(structured.status, StructuredStatus::Resolved);
                assert_eq!(structured.table_id, Some(1));
                assert_eq!(structured.table_name.as_deref(), Some("Sales"));
                assert_eq!(structured.sheet_name.as_deref(), Some("Sheet1"));
                assert_eq!(structured.bounds.expect("bounds").to_string(), "A2:A4");
                assert_eq!(structured.columns.len(), 1);
                assert_eq!(structured.columns[0].name, "Amount");
                assert_eq!(structured.columns[0].col, 1);
                assert_eq!(
                    structured.columns[0].totals_row_function.as_deref(),
                    Some("sum")
                );
            }
            other => panic!("expected structured ref, found {other:?}"),
        },
        other => panic!("expected call, found {other:?}"),
    }

    let headers = bound_formula(&fixture.bind("Sheet1", "=Sales[[#Headers],[Amount]]"));
    match &headers.root.kind {
        BoundExprKind::StructuredReference(structured) => {
            assert_eq!(structured.bounds.expect("bounds").to_string(), "A1");
        }
        other => panic!("expected structured ref, found {other:?}"),
    }

    let totals = bound_formula(&fixture.bind("Sheet1", "=Sales[[#Totals],[Amount]]"));
    match &totals.root.kind {
        BoundExprKind::StructuredReference(structured) => {
            assert_eq!(structured.bounds.expect("bounds").to_string(), "A5");
        }
        other => panic!("expected structured ref, found {other:?}"),
    }

    let all = bound_formula(&fixture.bind("Sheet1", "=Sales[#All]"));
    match &all.root.kind {
        BoundExprKind::StructuredReference(structured) => {
            assert_eq!(structured.bounds.expect("bounds").to_string(), "A1:C5");
        }
        other => panic!("expected structured ref, found {other:?}"),
    }

    let data = bound_formula(&fixture.bind("Sheet1", "=Sales[#Data]"));
    match &data.root.kind {
        BoundExprKind::StructuredReference(structured) => {
            assert_eq!(structured.bounds.expect("bounds").to_string(), "A2:C4");
        }
        other => panic!("expected structured ref, found {other:?}"),
    }

    let deps = extract_dependencies(&column_bound);
    assert!(deps.dependencies.iter().any(|d| matches!(d, Dependency::Structured { table_id: 1, table_name, bounds, .. } if table_name == "Sales" && bounds.to_string() == "A2:A4")));
}
