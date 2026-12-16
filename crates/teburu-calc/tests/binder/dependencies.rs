use super::*;

#[test]
fn dependency_extraction_dedupes_orders_excludes_locals_and_honors_modes() {
    let mut fixture = Fixture::new(&["Sheet1", "Sheet2"]);
    fixture.add_name("NamedInput", DefinedNameScope::Workbook, "=Sheet1!$D$1");
    fixture.add_table(
        1,
        "Sales",
        "Sheet1",
        "A1:B3",
        vec![column(1, "Amount"), column(2, "Qty")],
        true,
        false,
    );
    fixture.add_external(1, "Book.xlsx", &["Data"]);
    let options = BindOptions::new().with_extra_function("MYUDF");
    let result = fixture.bind_with(
        "Sheet1",
        "=LET(x,A1,x+$A$1)+A1+SUM(B1:B3)+B1:B3+Sheet2!A1+Sheet1:Sheet2!A2+SUM(1:2)+SUM(A:C)+NamedInput+Sales[Amount]+[Book.xlsx]Data!A1+INDIRECT(\"A1\")+OFFSET(A1,1,1)+NOW()+WEBSERVICE(\"x\")+MYUDF(1)",
        &options,
    );
    let bound = bound_formula(&result);
    let all = extract_dependencies(&bound);
    assert!(
        all.diagnostics.is_empty(),
        "diagnostics: {:?}",
        all.diagnostics
    );
    assert!(all.dependencies.windows(2).all(|pair| pair[0] <= pair[1]));
    let deduped = {
        let mut copy = all.dependencies.clone();
        copy.dedup();
        copy
    };
    assert_eq!(deduped, all.dependencies);

    let a1_count = all
        .dependencies
        .iter()
        .filter(|d| matches!(d, Dependency::Cell { sheet_name, address, .. } if sheet_name == "Sheet1" && *address == CellAddr::parse_a1("A1").expect("A1")))
        .count();
    assert_eq!(
        a1_count, 1,
        "A1, $A$1, and OFFSET base dedupe to one cell dependency"
    );
    assert!(
        all.dependencies.iter().any(
            |d| matches!(d, Dependency::Range { bounds, .. } if bounds.to_string() == "B1:B3")
        )
    );
    assert!(
        all.dependencies
            .iter()
            .any(|d| matches!(d, Dependency::ThreeD { bounds, .. } if bounds.to_string() == "A2"))
    );
    assert!(all.dependencies.iter().any(|d| matches!(
        d,
        Dependency::WholeRows {
            first_row: 1,
            last_row: 2,
            ..
        }
    )));
    assert!(all.dependencies.iter().any(|d| matches!(
        d,
        Dependency::WholeColumns {
            first_col: 1,
            last_col: 3,
            ..
        }
    )));
    assert!(all.dependencies.iter().any(|d| matches!(d, Dependency::Structured { table_name, bounds, .. } if table_name == "Sales" && bounds.to_string() == "A2:A3")));
    assert!(
        all.dependencies
            .iter()
            .any(|d| matches!(d, Dependency::Name { name, .. } if name == "NamedInput"))
    );
    assert!(all.dependencies.iter().any(|d| matches!(d, Dependency::Cell { address, .. } if *address == CellAddr::parse_a1("D1").expect("D1"))));
    assert!(
        all.dependencies
            .iter()
            .any(|d| matches!(d, Dependency::External { name: None, .. }))
    );
    assert!(
        all.dependencies
            .iter()
            .any(|d| matches!(d, Dependency::Dynamic { function, .. } if function == "INDIRECT"))
    );
    assert!(
        all.dependencies
            .iter()
            .any(|d| matches!(d, Dependency::Dynamic { function, .. } if function == "OFFSET"))
    );
    assert!(
        all.dependencies
            .iter()
            .any(|d| matches!(d, Dependency::Volatile { function } if function == "NOW"))
    );
    assert!(
        all.dependencies
            .iter()
            .any(|d| matches!(d, Dependency::Capability { function } if function == "WEBSERVICE"))
    );
    assert!(all.dependencies.iter().any(|d| matches!(d, Dependency::Host { function, origin: FunctionOrigin::Custom } if function == "MYUDF")));

    let functions = all.function_names();
    assert!(functions.contains(&"INDIRECT".to_owned()));
    assert!(functions.contains(&"OFFSET".to_owned()));
    assert!(functions.contains(&"NOW".to_owned()));
    assert!(functions.contains(&"WEBSERVICE".to_owned()));
    assert!(functions.contains(&"MYUDF".to_owned()));
    assert!(all.has_dynamic_markers());

    let static_only = extract_dependencies_with_mode(&bound, DependencyMode::StaticOnly);
    assert!(static_only.dependencies.iter().all(Dependency::is_static));
    assert!(!static_only.dependencies.iter().any(|d| matches!(
        d,
        Dependency::Dynamic { .. }
            | Dependency::Volatile { .. }
            | Dependency::Capability { .. }
            | Dependency::Host { .. }
    )));
    assert!(static_only.dependencies.iter().any(|d| matches!(d, Dependency::Cell { address, .. } if *address == CellAddr::parse_a1("A1").expect("A1"))));
    assert!(
        all.dependencies
            .iter()
            .all(|d| !matches!(d, Dependency::Cell { address, .. } if address.to_a1() == "X"))
    );

    let result_deps = extract_result_dependencies(&result, DependencyMode::All);
    assert_eq!(result_deps, all);
}

#[test]
fn dependency_extraction_reports_unresolved_targets() {
    let fixture = Fixture::new(&["Sheet1"]);
    let result = fixture.bind("Sheet1", "=Missing!A1+NoName+NoTable[Col]+FOO(1)");
    let bound = bound_formula(&result);
    let deps = extract_dependencies(&bound);
    assert!(deps.dependencies.iter().all(|d| !matches!(
        d,
        Dependency::Cell { .. } | Dependency::Name { .. } | Dependency::Structured { .. }
    )));
    let unresolved = deps
        .diagnostics
        .iter()
        .filter(|d| d.code == DIAG_DEPENDENCY_UNRESOLVED)
        .count();
    assert!(unresolved >= 4, "diagnostics: {:?}", deps.diagnostics);
    assert!(deps.diagnostics.windows(2).all(|pair| pair[0] <= pair[1]));
}

#[test]
fn dependency_extraction_is_independent_of_name_and_table_insertion_order() {
    fn build(reverse: bool) -> (Fixture, teburu_calc::BindResult) {
        let mut fixture = Fixture::new(&["Sheet1"]);
        let names = [
            ("Alpha", "=Sheet1!$A$1"),
            ("Beta", "=Sheet1!$A$2"),
            ("Gamma", "=Sheet1!$A$3"),
        ];
        if reverse {
            for (name, refers) in names.iter().rev() {
                fixture.add_name(name, DefinedNameScope::Workbook, refers);
            }
        } else {
            for (name, refers) in names {
                fixture.add_name(name, DefinedNameScope::Workbook, refers);
            }
        }
        let result = fixture.bind("Sheet1", "=Alpha+Beta+Gamma+Alpha");
        (fixture, result)
    }
    let (fixture_a, result_a) = build(false);
    let (_fixture_b, result_b) = build(true);
    let deps_a = extract_dependencies(&bound_formula(&result_a));
    let deps_b = extract_dependencies(&bound_formula(&result_b));
    assert_eq!(deps_a, deps_b);
    assert_eq!(deps_a.dependencies.len(), 6);
    let _ = fixture_a;
}

#[test]
fn deterministic_repeated_binds_and_diagnostics_sorting() {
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
    let options = BindOptions::new().with_anchor(CellAddr::parse_a1("B2").expect("B2"));
    let raw = "=Missing!A1+NoName+FOO(1)+Sales[Amount]+[@Qty]";
    let first = fixture.bind_with("Sheet1", raw, &options);
    let second = fixture.bind_with("Sheet1", raw, &options);
    assert_eq!(first, second);
    assert!(first.diagnostics.windows(2).all(|pair| pair[0] <= pair[1]));
    let deps_first = extract_dependencies(&bound_formula(&first));
    let deps_second = extract_dependencies(&bound_formula(&second));
    assert_eq!(deps_first, deps_second);

    let bound = bind_workbook(&fixture.workbook, &options);
    let bound_again = bind_workbook(&fixture.workbook, &options);
    assert_eq!(bound, bound_again);
}

#[test]
fn function_classification_helpers_are_case_and_prefix_insensitive() {
    assert!(is_volatile_function("NOW"));
    assert!(is_volatile_function("_xlfn.RANDARRAY"));
    assert!(is_volatile_function("offset"));
    assert!(!is_volatile_function("SUM"));
    assert!(is_capability_function("WEBSERVICE"));
    assert!(is_capability_function("CUBEVALUE"));
    assert!(is_capability_function("_xlfn.STOCKHISTORY"));
    assert!(!is_capability_function("SUM"));
    assert!(is_dynamic_function("INDIRECT"));
    assert!(is_dynamic_function("_xlfn.OFFSET"));
    assert!(!is_dynamic_function("INDEX"));
    assert!(is_known_builtin_function("sum"));
    assert!(is_known_builtin_function("_xlfn.XLOOKUP"));
    assert!(is_known_builtin_function("STDEVP"));
    assert!(!is_known_builtin_function("NO_SUCH_FUNCTION"));
    assert_eq!(canonical_function_name("_xlfn._xlws.filter"), "FILTER");
    assert_eq!(FunctionOrigin::Vba.as_str(), "vba");
}
