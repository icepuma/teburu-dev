use super::*;

#[test]
fn unqualified_name_prefers_sheet_scope_then_workbook_scope() {
    let mut fixture = Fixture::new(&["Sheet1", "Sheet2"]);
    fixture.add_name("Rate", DefinedNameScope::Workbook, "=Sheet1!$A$1");
    fixture.add_name(
        "Rate",
        DefinedNameScope::Sheet(fixture.sheet("Sheet1")),
        "=Sheet1!$B$2",
    );

    let result = fixture.bind("Sheet1", "=Rate");
    assert!(result.diagnostics.is_empty());
    let bound = bound_formula(&result);
    match &bound.root.kind {
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined {
                scope,
                refers_to,
                definition,
                ..
            } => {
                assert_eq!(scope, &DefinedNameScope::Sheet(fixture.sheet("Sheet1")));
                assert_eq!(refers_to, "=Sheet1!$B$2");
                match definition {
                    DefinedNameDefinition::Reference { targets, .. } => {
                        assert_eq!(targets.len(), 1);
                        match &targets[0] {
                            DefinedNameTarget::Reference(reference) => {
                                assert_eq!(reference.bounds.to_string(), "$B$2");
                            }
                            other => panic!("expected reference target, found {other:?}"),
                        }
                    }
                    other => panic!("expected reference definition, found {other:?}"),
                }
            }
            other => panic!("expected defined name, found {other:?}"),
        },
        other => panic!("expected name expression, found {other:?}"),
    }

    let result_sheet2 = fixture.bind("Sheet2", "=Rate");
    let bound_sheet2 = bound_formula(&result_sheet2);
    match &bound_sheet2.root.kind {
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined { scope, .. } => {
                assert_eq!(scope, &DefinedNameScope::Workbook);
            }
            other => panic!("expected defined name, found {other:?}"),
        },
        other => panic!("expected name expression, found {other:?}"),
    }
}

#[test]
fn sheet_qualified_name_searches_named_sheet_then_workbook() {
    let mut fixture = Fixture::new(&["Sheet1", "Sheet2"]);
    fixture.add_name(
        "LocalRate",
        DefinedNameScope::Sheet(fixture.sheet("Sheet2")),
        "=Sheet2!$A$1",
    );
    fixture.add_name("GlobalRate", DefinedNameScope::Workbook, "=Sheet1!$A$1");
    fixture.add_name(
        "GlobalRate",
        DefinedNameScope::Sheet(fixture.sheet("Sheet1")),
        "=Sheet1!$B$2",
    );

    let local = bound_formula(&fixture.bind("Sheet1", "=Sheet2!LocalRate"));
    match &local.root.kind {
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined { scope, .. } => {
                assert_eq!(scope, &DefinedNameScope::Sheet(fixture.sheet("Sheet2")));
            }
            other => panic!("expected defined name, found {other:?}"),
        },
        other => panic!("expected name expression, found {other:?}"),
    }

    let global = bound_formula(&fixture.bind("Sheet1", "=Sheet2!GlobalRate"));
    match &global.root.kind {
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined {
                scope, refers_to, ..
            } => {
                assert_eq!(scope, &DefinedNameScope::Workbook);
                assert_eq!(refers_to, "=Sheet1!$A$1");
            }
            other => panic!("expected defined name, found {other:?}"),
        },
        other => panic!("expected name expression, found {other:?}"),
    }

    let missing = fixture.bind("Sheet1", "=Sheet2!NoSuch");
    assert!(diagnostic_codes(&missing).contains(&DIAG_NAME_UNKNOWN));
}

#[test]
fn let_local_shadows_defined_name_and_sequential_bindings_see_prior_locals() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_name("x", DefinedNameScope::Workbook, "=Sheet1!$A$1");

    let result = fixture.bind("Sheet1", "=LET(x,1,x+1)");
    assert!(result.diagnostics.is_empty());
    let bound = bound_formula(&result);
    match &bound.root.kind {
        BoundExprKind::Let { bindings, body } => {
            assert_eq!(bindings.len(), 1);
            assert_eq!(bindings[0].name, "x");
            assert_eq!(bindings[0].normalized_name, "x");
            assert!(matches!(bindings[0].value.kind, BoundExprKind::Number(1.0)));
            match &body.kind {
                BoundExprKind::Binary { left, .. } => match &left.kind {
                    BoundExprKind::LocalRef(local) => {
                        assert_eq!(local.id, bindings[0].id);
                        assert_eq!(local.name, "x");
                    }
                    other => panic!("expected local ref, found {other:?}"),
                },
                other => panic!("expected binary body, found {other:?}"),
            }
        }
        other => panic!("expected let expression, found {other:?}"),
    }

    let deps = extract_dependencies(&bound);
    assert!(deps.dependencies.is_empty(), "locals excluded from deps");
    assert!(deps.diagnostics.is_empty());

    let nested = bound_formula(&fixture.bind("Sheet1", "=LET(x,10,LET(x,x+1,x))"));
    match &nested.root.kind {
        BoundExprKind::Let {
            bindings: outer,
            body,
        } => {
            assert_eq!(outer.len(), 1);
            match &body.kind {
                BoundExprKind::Let {
                    bindings: inner, ..
                } => {
                    assert_eq!(inner.len(), 1);
                    assert_ne!(inner[0].id, outer[0].id);
                    match &inner[0].value.kind {
                        BoundExprKind::Binary { left, .. } => match &left.kind {
                            BoundExprKind::LocalRef(local) => {
                                assert_eq!(local.id, outer[0].id, "value sees outer local");
                            }
                            other => panic!("expected outer local ref, found {other:?}"),
                        },
                        other => panic!("expected binary value, found {other:?}"),
                    }
                }
                other => panic!("expected nested let, found {other:?}"),
            }
        }
        other => panic!("expected let expression, found {other:?}"),
    }
}

#[test]
fn lambda_parameters_shadow_outer_locals_and_defined_names() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_name("y", DefinedNameScope::Workbook, "=Sheet1!$A$1");
    let result = fixture.bind("Sheet1", "=LET(y,5,LAMBDA(y,y+1)(2))");
    assert!(result.diagnostics.is_empty());
    let bound = bound_formula(&result);
    match &bound.root.kind {
        BoundExprKind::Let { bindings, body } => {
            let outer_id = bindings[0].id;
            match &body.kind {
                BoundExprKind::Call {
                    callee,
                    target,
                    args,
                } => {
                    assert!(matches!(target, CallTarget::Expression));
                    assert_eq!(args.len(), 1);
                    let lambda = callee.as_ref().expect("callee present");
                    match &lambda.kind {
                        BoundExprKind::Lambda { params, body } => {
                            assert_eq!(params.len(), 1);
                            assert_ne!(params[0].id, outer_id);
                            match &body.kind {
                                BoundExprKind::Binary { left, .. } => match &left.kind {
                                    BoundExprKind::LocalRef(local) => {
                                        assert_eq!(local.id, params[0].id);
                                    }
                                    other => panic!("expected param local ref, found {other:?}"),
                                },
                                other => panic!("expected binary lambda body, found {other:?}"),
                            }
                        }
                        other => panic!("expected lambda, found {other:?}"),
                    }
                }
                other => panic!("expected call expression, found {other:?}"),
            }
        }
        other => panic!("expected let expression, found {other:?}"),
    }
    assert!(extract_dependencies(&bound).dependencies.is_empty());
}

#[test]
fn xlpm_hidden_local_names_match_case_insensitively_and_orphans_diagnose() {
    let fixture = Fixture::new(&["Sheet1"]);
    let ok = fixture.bind("Sheet1", "=LET(_xlpm.Total,1,_xlpm.total+2)");
    assert!(
        ok.diagnostics.is_empty(),
        "diagnostics: {:?}",
        ok.diagnostics
    );
    let ok_bound = bound_formula(&ok);
    assert!(extract_dependencies(&ok_bound).dependencies.is_empty());

    let orphan = fixture.bind("Sheet1", "=_xlpm.orphan+1");
    let bound = bound_formula(&orphan);
    assert!(diagnostic_codes(&orphan).contains(&DIAG_NAME_UNKNOWN));
    match &bound.root.kind {
        BoundExprKind::Binary { left, .. } => match &left.kind {
            BoundExprKind::Name(name) => match &name.resolution {
                NameResolution::Unresolved { reason, .. } => {
                    assert!(reason.contains("hidden local"));
                }
                other => panic!("expected unresolved name, found {other:?}"),
            },
            other => panic!("expected name, found {other:?}"),
        },
        other => panic!("expected binary, found {other:?}"),
    }
}

#[test]
fn hidden_and_builtin_defined_names_resolve() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_name_full(
        "_xlnm.Print_Area",
        DefinedNameScope::Workbook,
        "=Sheet1!$A$1:$B$2",
        true,
        true,
    );
    let result = fixture.bind("Sheet1", "=_xlnm.Print_Area");
    assert!(result.diagnostics.is_empty());
    let bound = bound_formula(&result);
    match &bound.root.kind {
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined {
                hidden, builtin, ..
            } => {
                assert!(hidden);
                assert!(builtin);
            }
            other => panic!("expected defined name, found {other:?}"),
        },
        other => panic!("expected name, found {other:?}"),
    }
    let deps = extract_dependencies(&bound);
    assert!(
        deps.dependencies
            .iter()
            .any(|d| matches!(d, Dependency::Name { name, .. } if name == "_xlnm.Print_Area"))
    );
    assert!(
        deps.dependencies.iter().any(
            |d| matches!(d, Dependency::Range { bounds, .. } if bounds.to_string() == "A1:B2")
        )
    );
}

#[test]
fn defined_name_classifies_ranges_values_and_formulas() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_name("DataRange", DefinedNameScope::Workbook, "=Sheet1!$A$1:$A$3");
    fixture.add_name("TaxRate", DefinedNameScope::Workbook, "=0.2");
    fixture.add_name(
        "TotalFormula",
        DefinedNameScope::Workbook,
        "=SUM(Sheet1!A1:A2)",
    );

    let range_bound = bound_formula(&fixture.bind("Sheet1", "=DataRange"));
    match &range_bound.root.kind {
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined { definition, .. } => match definition {
                DefinedNameDefinition::Reference { targets, .. } => {
                    assert_eq!(targets.len(), 1);
                }
                other => panic!("expected range reference, found {other:?}"),
            },
            other => panic!("expected defined name, found {other:?}"),
        },
        other => panic!("expected name, found {other:?}"),
    }

    let value_bound = bound_formula(&fixture.bind("Sheet1", "=TaxRate"));
    match &value_bound.root.kind {
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined { definition, .. } => match definition {
                DefinedNameDefinition::Value { targets, .. } => assert!(targets.is_empty()),
                other => panic!("expected value definition, found {other:?}"),
            },
            other => panic!("expected defined name, found {other:?}"),
        },
        other => panic!("expected name, found {other:?}"),
    }

    let formula_bound = bound_formula(&fixture.bind("Sheet1", "=TotalFormula"));
    match &formula_bound.root.kind {
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined { definition, .. } => match definition {
                DefinedNameDefinition::Value { targets, .. } => {
                    assert_eq!(targets.len(), 1);
                }
                other => panic!("expected value formula with targets, found {other:?}"),
            },
            other => panic!("expected defined name, found {other:?}"),
        },
        other => panic!("expected name, found {other:?}"),
    }
    let deps = extract_dependencies(&formula_bound);
    assert!(
        deps.dependencies
            .iter()
            .any(|d| matches!(d, Dependency::Name { name, .. } if name == "TotalFormula"))
    );
    assert!(
        deps.dependencies.iter().any(
            |d| matches!(d, Dependency::Range { bounds, .. } if bounds.to_string() == "A1:A2")
        )
    );
}

#[test]
fn defined_name_alias_chain_and_cycle_and_opaque_definition() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_name("BaseData", DefinedNameScope::Workbook, "=Sheet1!$A$1:$A$2");
    fixture.add_name("AliasData", DefinedNameScope::Workbook, "=BaseData");
    fixture.add_name("CycleA", DefinedNameScope::Workbook, "=CycleB");
    fixture.add_name("CycleB", DefinedNameScope::Workbook, "=CycleA");
    fixture.add_name("BrokenName", DefinedNameScope::Workbook, "=SUM(");

    let alias = bound_formula(&fixture.bind("Sheet1", "=AliasData"));
    match &alias.root.kind {
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined { definition, .. } => match definition {
                DefinedNameDefinition::Reference { targets, .. } => {
                    assert_eq!(targets.len(), 1);
                }
                other => panic!("expected aliased reference, found {other:?}"),
            },
            other => panic!("expected defined name, found {other:?}"),
        },
        other => panic!("expected name, found {other:?}"),
    }

    let cycle = fixture.bind("Sheet1", "=CycleA");
    assert!(diagnostic_codes(&cycle).contains(&DIAG_NAME_OPAQUE));
    let cycle_bound = bound_formula(&cycle);
    match &cycle_bound.root.kind {
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined { definition, .. } => match definition {
                DefinedNameDefinition::Opaque { code, .. } => assert_eq!(code, "name.cycle"),
                other => panic!("expected opaque definition, found {other:?}"),
            },
            other => panic!("expected defined name, found {other:?}"),
        },
        other => panic!("expected name, found {other:?}"),
    }

    let broken = fixture.bind("Sheet1", "=BrokenName");
    assert!(diagnostic_codes(&broken).contains(&DIAG_NAME_OPAQUE));
    let broken_bound = bound_formula(&broken);
    match &broken_bound.root.kind {
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined { definition, .. } => match definition {
                DefinedNameDefinition::Opaque { code, .. } => {
                    assert!(code.contains("parse") || code.contains("closing"));
                }
                other => panic!("expected opaque definition, found {other:?}"),
            },
            other => panic!("expected defined name, found {other:?}"),
        },
        other => panic!("expected name, found {other:?}"),
    }

    let deps = extract_dependencies(&cycle_bound);
    assert!(
        deps.diagnostics
            .iter()
            .any(|d| d.code == DIAG_DEPENDENCY_UNRESOLVED)
    );
}
