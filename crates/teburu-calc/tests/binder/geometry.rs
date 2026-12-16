//! Geometry and dependency invariants across binding and translation.

use super::*;
use teburu_calc::translate::translate_bound_expr;

#[test]
fn shift_whole_rows_columns_and_mixed_references_without_changing_the_source() {
    let f = Fixture::new(&["First", "Last"]);
    for (raw, expected, kind) in [
        ("=A1", "D3", "cell"),
        ("=A1:$B$5", "D3:$B$5", "range"),
        ("=B:$H", "E:$H", "whole_columns"),
        ("=2:$9", "4:$9", "whole_rows"),
        ("=First:Last!A1", "D3", "three_d"),
    ] {
        let bound = bound_formula(&f.bind_at("First", raw, "C3"));
        let original = bound_ref(&bound.root);
        assert!(original.is_resolved());
        assert_eq!(original.form.to_string(), kind);
        let shifted = translate_bound_expr(&bound.root, 2, 3).unwrap();
        assert_eq!(shifted.span(), bound.root.span());
        let target = bound_ref(&shifted);
        assert_eq!(target.range().to_string(), expected, "{raw}");
        assert_eq!(target.resolution, original.resolution);
        assert_eq!(translate_bound_expr(&shifted, -2, -3).unwrap(), bound.root);
        let deps = bound.dependencies_with_mode(DependencyMode::StaticOnly);
        assert_eq!(deps.len(), 1);
        assert_eq!(deps.dependencies[0].kind().to_string(), kind);
    }
}

#[test]
fn shifts_fail_atomically_at_both_grid_edges() {
    let f = Fixture::new(&["Data"]);
    for (raw, rows, cols) in [
        ("=1:2", -1, 0),
        ("=A:B", 0, -1),
        ("=XFC:XFD", 0, 1),
        ("=1048575:1048576", 1, 0),
        ("=A1+B2", i64::MAX, 0),
        ("=A1", 0, i64::MIN),
    ] {
        let bound = bound_formula(&f.bind("Data", raw));
        assert!(
            translate_bound_expr(&bound.root, rows, cols).is_err(),
            "{raw}"
        );
        let result = translate_bound_formula(&bound, rows, cols);
        assert!(result.translated.is_none());
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.status, TranslateStatus::Failed);
    }
}

#[test]
fn nested_formulas_retain_bindings_and_account_for_owned_storage() {
    let mut f = Fixture::new(&["Data", "Other"]);
    f.add_external(1, "book.xlsx", &["Sheet1"]);
    f.add_table(
        1,
        "Sales",
        "Data",
        "A1:B5",
        vec![column(1, "Item"), column(2, "Amount")],
        true,
        false,
    );
    for (name, target) in [
        ("Rate", "=Other!B2"),
        ("AliasRate", "=Rate"),
        ("AmountRange", "=Sales[Amount]"),
        ("Scale", "=1+2"),
        ("Broken", "=Missing!A1"),
        ("Foreign", "=[1]Sheet1!B2"),
    ] {
        f.add_name(name, DefinedNameScope::Workbook, target);
    }
    let base = bound_formula(&f.bind("Data", "=1")).memory_estimate_bytes();
    for raw in [
        "=LET(rateValue,Rate,rateValue*B2)",
        "=LAMBDA(arg,arg+B2)(3)",
        "=SUM(-A1%,B2,,TRUE,#N/A)",
        "={1,2;3,4}",
        "=A2#",
        "=@B2:B4",
        "=SUM(Sales[[Item]:[Amount]])",
        "=AliasRate",
        "=Scale",
        "=AmountRange",
        "=[1]Sheet1!$C$2",
        "=Data:Other!A1",
        "=Foreign",
        "=Broken",
        "=Missing!B2",
        "=MissingName",
        "=Sales[Missing]",
        "=SUM(\"long text\",A1)",
    ] {
        let bound = bound_formula(&f.bind_at("Data", raw, "D8"));
        assert!(bound.memory_estimate_bytes() > base, "{raw}");
        let shifted = translate_bound_formula(&bound, 1, 1).translated.expect(raw);
        assert_eq!(shifted.raw, raw);
        assert_eq!(shifted.anchor, bound.anchor);
        assert_eq!(shifted.context.to_string(), "dynamic_array");
        assert_eq!(
            translate_bound_expr(&shifted.root, -1, -1).unwrap(),
            bound.root,
            "{raw}"
        );
        assert_eq!(
            shifted.dependencies(),
            shifted.dependencies_with_mode(DependencyMode::All)
        );
    }
}

#[test]
fn static_dependencies_exclude_runtime_markers() {
    let f = Fixture::new(&["Data"]);
    let settings = BindOptions::new()
        .with_extra_function("HOSTVALUE")
        .with_formula_context(FormulaContext::Legacy);
    let result = f.bind_with("Data", "=HOSTVALUE(INDIRECT(A1))+NOW()", &settings);
    assert!(!result.is_opaque());
    assert!(!result.has_errors(), "{settings:?}");
    let bound = result.into_bound().unwrap();
    assert_eq!(bound.context.to_string(), "legacy");
    let all = bound.dependencies();
    let fixed = bound.dependencies_with_mode(DependencyMode::StaticOnly);
    assert_eq!(fixed.len(), 1);
    let tags: Vec<_> = all.dependencies.iter().map(|d| d.kind().as_str()).collect();
    for expected in ["dynamic", "volatile", "host", "cell"] {
        assert!(tags.contains(&expected), "{tags:?}");
    }
    assert!(
        bound_formula(&f.bind("Data", "=1"))
            .dependencies()
            .is_empty()
    );
}
