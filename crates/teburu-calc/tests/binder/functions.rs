use super::*;

#[test]
fn unknown_functions_remain_unresolved_with_diagnostics() {
    let fixture = Fixture::new(&["Sheet1"]);
    for raw in ["=FOOBAR(1)", "=_xlfn.NOPE(1)"] {
        let result = fixture.bind("Sheet1", raw);
        assert!(diagnostic_codes(&result).contains(&DIAG_FUNCTION_UNKNOWN));
        let bound = bound_formula(&result);
        match &bound.root.kind {
            BoundExprKind::Call { target, .. } => match target {
                CallTarget::Function(symbol) => {
                    assert_eq!(symbol.origin, FunctionOrigin::Unresolved);
                    assert_eq!(
                        symbol.canonical_name,
                        raw.trim_start_matches('=')
                            .trim_start_matches("_xlfn.")
                            .split('(')
                            .next()
                            .expect("callee")
                    );
                }
                other => panic!("expected function target, found {other:?}"),
            },
            other => panic!("expected call, found {other:?}"),
        }
        let deps = extract_dependencies(&bound);
        assert!(
            deps.diagnostics
                .iter()
                .any(|d| d.code == DIAG_DEPENDENCY_UNRESOLVED)
        );
    }
}

#[test]
fn prefixed_known_functions_resolve_via_metadata_and_baseline() {
    let fixture = Fixture::new(&["Sheet1"]);
    let result = fixture.bind(
        "Sheet1",
        "=_xlfn.XLOOKUP(A1,B1:B3,C1:C3)+_xlfn._xlws.FILTER(A1:A3,B1:B3)+SUM(A1:A2)",
    );
    assert!(
        result.diagnostics.is_empty(),
        "diagnostics: {:?}",
        result.diagnostics
    );
    let bound = bound_formula(&result);
    let mut names = Vec::new();
    collect_function_names(&bound.root, &mut names);
    names.sort();
    assert_eq!(names, vec!["FILTER", "SUM", "XLOOKUP"]);
}

#[test]
fn function_resolver_and_extra_functions_hooks_resolve_origins_and_deps() {
    let fixture = Fixture::new(&["Sheet1"]);
    let options = BindOptions::new()
        .with_extra_function("EXTRAFN")
        .with_function_resolver(Arc::new(TestResolver));
    let result = fixture.bind_with("Sheet1", "=MYVBA(1)+MYHOST(2)+EXTRAFN(3)", &options);
    assert!(
        result.diagnostics.is_empty(),
        "diagnostics: {:?}",
        result.diagnostics
    );
    let bound = bound_formula(&result);
    let mut symbols = Vec::new();
    collect_functions(&bound.root, &mut symbols);
    assert_eq!(symbols.len(), 3);
    assert_eq!(symbols[0].canonical_name, "MYVBA");
    assert_eq!(symbols[0].origin, FunctionOrigin::Vba);
    assert_eq!(symbols[1].canonical_name, "MYHOST");
    assert_eq!(symbols[1].origin, FunctionOrigin::Host);
    assert_eq!(symbols[2].canonical_name, "EXTRAFN");
    assert_eq!(symbols[2].origin, FunctionOrigin::Custom);

    let deps = extract_dependencies(&bound);
    let host_deps: Vec<_> = deps
        .dependencies
        .iter()
        .filter_map(|d| match d {
            Dependency::Host { function, origin } => Some((function.as_str(), *origin)),
            _ => None,
        })
        .collect();
    assert_eq!(
        host_deps,
        vec![
            ("EXTRAFN", FunctionOrigin::Custom),
            ("MYHOST", FunctionOrigin::Host),
            ("MYVBA", FunctionOrigin::Vba),
        ]
    );
}

#[test]
fn malformed_let_and_lambda_syntax_diagnoses_without_panicking() {
    let fixture = Fixture::new(&["Sheet1"]);
    let bad_binding = fixture.bind("Sheet1", "=LET(A1,1,2)");
    assert!(diagnostic_codes(&bad_binding).contains(&DIAG_LET_BINDING));
    let bound = bound_formula(&bad_binding);
    match &bound.root.kind {
        BoundExprKind::Let { bindings, .. } => {
            assert!(bindings[0].name.contains("__invalid"));
        }
        other => panic!("expected let, found {other:?}"),
    }

    let bad_arity = fixture.bind("Sheet1", "=LET(x,1)");
    assert!(diagnostic_codes(&bad_arity).contains(&DIAG_LET_ARITY));

    let bad_param = fixture.bind("Sheet1", "=LAMBDA(A1,A1)");
    assert!(diagnostic_codes(&bad_param).contains(&DIAG_LAMBDA_PARAM));
    let bound = bound_formula(&bad_param);
    match &bound.root.kind {
        BoundExprKind::Lambda { params, .. } => assert!(params.is_empty()),
        other => panic!("expected lambda, found {other:?}"),
    }

    let bad_lambda_arity = fixture.bind("Sheet1", "=LAMBDA()");
    assert!(diagnostic_codes(&bad_lambda_arity).contains(&DIAG_LAMBDA_ARITY));
}

#[test]
fn let_bound_lambda_callable_resolves_locally() {
    let fixture = Fixture::new(&["Sheet1"]);
    let result = fixture.bind("Sheet1", "=LET(f,LAMBDA(x,x+1),f(2))");
    assert!(
        result.diagnostics.is_empty(),
        "diagnostics: {:?}",
        result.diagnostics
    );
    let bound = bound_formula(&result);
    match &bound.root.kind {
        BoundExprKind::Let { bindings, body } => match &body.kind {
            BoundExprKind::Call {
                target,
                args,
                callee,
            } => {
                assert!(callee.is_none());
                match target {
                    CallTarget::Local(local) => {
                        assert_eq!(local.id, bindings[0].id);
                        assert!(local.name.eq_ignore_ascii_case("f"));
                    }
                    other => panic!("expected local callable, found {other:?}"),
                }
                assert_eq!(args.len(), 1);
            }
            other => panic!("expected call body, found {other:?}"),
        },
        other => panic!("expected let, found {other:?}"),
    }
    assert!(extract_dependencies(&bound).dependencies.is_empty());
}

#[test]
fn spill_reference_validates_anchor_and_context() {
    let fixture = Fixture::new(&["Sheet1"]);
    let ok = fixture.bind("Sheet1", "=A1#");
    assert!(ok.diagnostics.is_empty());
    let bound = bound_formula(&ok);
    assert!(bound.uses_spill);
    match &bound.root.kind {
        BoundExprKind::Spill { anchor, valid, .. } => {
            assert_eq!(anchor, &Some(CellAddr::parse_a1("A1").expect("A1")));
            assert!(valid);
        }
        other => panic!("expected spill, found {other:?}"),
    }

    let multi = fixture.bind("Sheet1", "=SUM(A1:B2)#");
    assert!(diagnostic_codes(&multi).contains(&DIAG_SPILL_INVALID));
    let multi_bound = bound_formula(&multi);
    match &multi_bound.root.kind {
        BoundExprKind::Spill {
            anchor,
            valid,
            reason,
            ..
        } => {
            assert!(anchor.is_none());
            assert!(!valid);
            assert!(reason.is_some());
        }
        other => panic!("expected spill, found {other:?}"),
    }

    let legacy = BindOptions::new().with_formula_context(FormulaContext::Legacy);
    let legacy_result = fixture.bind_with("Sheet1", "=A1#", &legacy);
    assert!(diagnostic_codes(&legacy_result).contains(&DIAG_SPILL_LEGACY_CONTEXT));
    assert!(
        legacy_result
            .diagnostics
            .iter()
            .any(|d| d.code == DIAG_SPILL_LEGACY_CONTEXT && d.severity == Severity::Warning)
    );

    let external = fixture.bind("Sheet1", "=[1]Sheet1!A1#");
    assert!(diagnostic_codes(&external).contains(&DIAG_SPILL_INVALID));
}

#[test]
fn implicit_intersection_and_array_context_are_exposed() {
    let fixture = Fixture::new(&["Sheet1"]);
    let array_range = RangeRef::parse_a1("A1:A3").expect("range");
    let options = BindOptions::new()
        .with_formula_context(FormulaContext::Legacy)
        .with_anchor(CellAddr::parse_a1("C3").expect("C3"))
        .with_array_formula_range(array_range)
        .with_spill_range(array_range);
    let result = fixture.bind_with("Sheet1", "=@A1:A3+1", &options);
    let bound = bound_formula(&result);
    assert!(bound.uses_implicit_intersection);
    assert_eq!(bound.context, FormulaContext::Legacy);
    assert_eq!(bound.anchor, Some(CellAddr::parse_a1("C3").expect("C3")));
    assert_eq!(bound.array_formula_range, Some(array_range));
    assert_eq!(bound.spill_range, Some(array_range));
    match &bound.root.kind {
        BoundExprKind::Binary { left, .. } => match &left.kind {
            BoundExprKind::ImplicitIntersection(inner) => {
                assert!(matches!(inner.kind, BoundExprKind::Reference(_)));
            }
            other => panic!("expected implicit intersection, found {other:?}"),
        },
        other => panic!("expected binary, found {other:?}"),
    }
}

#[test]
fn opaque_and_malformed_formulas_are_classified_with_spans() {
    let fixture = Fixture::new(&["Sheet1"]);
    for raw in ["", "   ", "=", "=SUM(", "=1 2", "=R1C1", "={1,2;3}"] {
        let result = fixture.bind("Sheet1", raw);
        assert_eq!(result.status, BindStatus::Opaque, "raw {raw:?}");
        assert!(result.bound.is_none());
        assert!(result.failure.is_some());
        assert!(!result.diagnostics.is_empty());
        assert_eq!(result.raw_formula, raw);
        assert!(
            result
                .diagnostics
                .iter()
                .any(|d| { matches!(d.code.as_str(), DIAG_FORMULA_OPAQUE | DIAG_FORMULA_PARSE) }),
            "raw {raw:?} diagnostics: {:?}",
            result.diagnostics
        );
    }
    let empty = fixture.bind("Sheet1", "");
    assert_eq!(empty.failure, Some(BindFailure::EmptyFormula));
    assert!(diagnostic_codes(&empty).contains(&DIAG_FORMULA_OPAQUE));

    let r1c1 = fixture.bind("Sheet1", "=R1C1");
    match &r1c1.failure {
        Some(BindFailure::Parse { kind, .. }) => {
            assert_eq!(*kind, teburu_formula::ParseErrorKind::UnsupportedR1C1);
        }
        other => panic!("expected R1C1 parse failure, found {other:?}"),
    }
    assert!(has_note(
        &r1c1,
        DIAG_FORMULA_PARSE,
        "parse.unsupported_r1c1"
    ));
    let parse_error = fixture.bind("Sheet1", "=1 2");
    let parse_diag = parse_error
        .diagnostics
        .iter()
        .find(|d| d.code == DIAG_FORMULA_PARSE)
        .expect("parse diagnostic");
    match &parse_diag.primary {
        teburu_core::diagnostic::DiagnosticLocation::FormulaSpan { start, end, .. } => {
            assert!(start < end);
        }
        other => panic!("expected formula span, found {other:?}"),
    }

    let sheet_missing = bind_formula(
        &fixture.workbook,
        &SheetId::derive(&[b"no-such-sheet"]),
        "=1",
        &BindOptions::default(),
    );
    assert_eq!(sheet_missing.status, BindStatus::Opaque);
    assert!(matches!(
        sheet_missing.failure,
        Some(BindFailure::SheetNotFound { .. })
    ));
}

#[test]
fn workbook_binding_leaves_numeric_columns_compact() {
    let mut fixture = Fixture::new(&["Data"]);
    let id = fixture.sheet("Data");
    let mut builder = teburu_core::sheet::SheetDataBuilder::new(Default::default());
    for row in 1..=300 {
        assert!(builder.push_number(CellAddr::new(row, 1).unwrap(), f64::from(row), None));
    }
    let anchor = CellAddr::new(300, 2).unwrap();
    assert!(builder.push(
        anchor,
        Cell::from_formula(CoreFormula::normal("SUM(A1:A300)")),
        None
    ));
    *fixture.workbook.sheet_mut(&id).unwrap().data_mut() = builder.finish();
    let data = fixture.workbook.sheet(&id).unwrap().data();
    let before = data.memory_estimate_bytes();
    let bound = bind_workbook(&fixture.workbook, &BindOptions::default());
    assert_eq!(bound.len(), 1);
    assert_eq!(bound.formulas[0].address, anchor);
    assert!(bound.formulas[0].result.bound.is_some());
    assert_eq!(data.memory_estimate_bytes(), before);
}
