use super::*;

#[test]
fn translation_offsets_relative_refs_and_preserves_absolute_flags() {
    let result = translate_formula("=A1+$B$2", 1, 1);
    assert_eq!(result.status, TranslateStatus::Translated);
    let translated = result.translated.expect("translated");
    assert_eq!(translated.canonical, "B2+$B$2");
    assert_eq!(translated.with_equals, "=B2+$B$2");

    let negative = translate_formula("=C3-$A$1", -1, -1);
    let translated = negative.translated.expect("translated");
    assert_eq!(translated.canonical, "B2-$A$1");

    let mixed = translate_formula("=$A1+A$1", 2, 3);
    assert_eq!(mixed.translated.expect("translated").canonical, "$A3+D$1");

    let absolute_large = translate_formula("=$A$1", i64::MIN, i64::MIN);
    assert_eq!(
        absolute_large.translated.expect("translated").canonical,
        "$A$1"
    );
}

#[test]
fn translation_shifts_ranges_whole_columns_rows_3d_external_and_leaves_names() {
    let cases = [
        ("=SUM(A1:B2)", 2, 2, "SUM(C3:D4)"),
        ("=SUM(A:C)", 0, 2, "SUM(C:E)"),
        ("=SUM($A:C)", 0, 2, "SUM($A:E)"),
        ("=SUM(1:2)", 2, 0, "SUM(3:4)"),
        ("=SUM($1:2)", 2, 0, "SUM($1:4)"),
        ("=SUM(Sheet2!A1:B2)", 1, 1, "SUM(Sheet2!B2:C3)"),
        ("=SUM(Sheet1:Sheet3!A1)", 1, 1, "SUM(Sheet1:Sheet3!B2)"),
        (
            "=SUM([Book.xlsx]Sheet1!A1)",
            1,
            1,
            "SUM([Book.xlsx]Sheet1!B2)",
        ),
        ("=Sheet2!NamedRange", 3, 3, "Sheet2!NamedRange"),
        (
            "=NamedRange+Table1[Col]+Sales[@Amount]",
            3,
            3,
            "NamedRange+Table1[Col]+Sales[@Amount]",
        ),
    ];
    for (raw, row_delta, col_delta, expected) in cases {
        let result = translate_formula(raw, row_delta, col_delta);
        assert_eq!(result.status, TranslateStatus::Translated, "raw {raw}");
        let translated = result.translated.expect("translated");
        assert_eq!(translated.canonical, expected, "raw {raw}");
    }
}

#[test]
fn translation_reports_out_of_bounds_parse_and_overflow_failures() {
    let row_oob = translate_formula("=A1", -1, 0);
    assert_eq!(row_oob.status, TranslateStatus::Failed);
    assert!(row_oob.translated.is_none());
    assert_eq!(row_oob.diagnostics.len(), 1);
    assert_eq!(row_oob.diagnostics[0].code, DIAG_TRANSLATE_ERROR);
    assert!(
        row_oob.diagnostics[0]
            .notes
            .iter()
            .any(|n| n == "translation.row_out_of_bounds")
    );

    let col_oob = translate_formula("=XFD1", 0, 1);
    assert_eq!(col_oob.status, TranslateStatus::Failed);
    assert!(
        col_oob.diagnostics[0]
            .notes
            .iter()
            .any(|n| n == "translation.column_out_of_bounds")
    );

    let overflow = translate_formula("=A1", i64::MAX, 0);
    assert_eq!(overflow.status, TranslateStatus::Failed);
    assert!(
        overflow.diagnostics[0]
            .notes
            .iter()
            .any(|n| n == "translation.delta_overflow")
    );

    let parse_failure = translate_formula("=SUM(", 1, 1);
    assert_eq!(parse_failure.status, TranslateStatus::Failed);
    assert_eq!(parse_failure.diagnostics[0].code, DIAG_FORMULA_PARSE);

    let range_oob = translate_formula("=SUM(A1:B2)", -1, 0);
    assert_eq!(range_oob.status, TranslateStatus::Failed);
    assert_eq!(range_oob.diagnostics[0].code, DIAG_TRANSLATE_ERROR);

    let whole_col_oob = translate_formula("=SUM(A:B)", 0, -1);
    assert_eq!(whole_col_oob.status, TranslateStatus::Failed);
}

#[test]
fn shared_formula_expansion_helper_applies_member_offset() {
    let master = CellAddr::parse_a1("A1").expect("A1");
    let member = CellAddr::parse_a1("B2").expect("B2");
    let expanded = expand_shared_formula("=A1+$B$2", master, member);
    assert_eq!(expanded.status, TranslateStatus::Translated);
    assert_eq!(
        expanded.translated.expect("translated").canonical,
        "B2+$B$2"
    );

    let far_member = CellAddr::parse_a1("C3").expect("C3");
    let far = expand_shared_formula("=A1+$B$2", master, far_member);
    assert_eq!(far.translated.expect("translated").canonical, "C3+$B$2");

    let failure = expand_shared_formula("=A1", CellAddr::parse_a1("B2").expect("B2"), master);
    assert_eq!(failure.status, TranslateStatus::Failed);
    assert_eq!(failure.diagnostics[0].code, DIAG_TRANSLATE_ERROR);

    let limits = teburu_formula::Limits {
        max_nesting_depth: 2,
        ..teburu_formula::Limits::default()
    };
    let limited = translate_formula_with_limits("=A1", 1, 1, &limits);
    assert_eq!(limited.status, TranslateStatus::Translated);
}

#[test]
fn bound_formula_translation_shifts_reference_geometry() {
    let fixture = Fixture::new(&["Sheet1"]);
    let result = fixture.bind("Sheet1", "=A1+$B$2+SUM(C1:D2)");
    let bound = bound_formula(&result);
    let translated = translate_bound_formula(&bound, 1, 1);
    assert_eq!(translated.status, TranslateStatus::Translated);
    let shifted = translated.translated.expect("translated");
    assert_eq!(shifted.raw, "=A1+$B$2+SUM(C1:D2)");
    let mut refs = Vec::new();
    collect_refs(&shifted.root, &mut refs);
    assert_eq!(refs[0].bounds.to_string(), "B2");
    assert_eq!(refs[1].bounds.to_string(), "$B$2");
    assert_eq!(refs[2].bounds.to_string(), "D2:E3");

    let spilled = bound_formula(&fixture.bind("Sheet1", "=A1#"));
    let shifted_spill = translate_bound_formula(&spilled, 2, 3);
    let shifted_spill_bound = shifted_spill.translated.expect("translated spill");
    match &shifted_spill_bound.root.kind {
        BoundExprKind::Spill { anchor, valid, .. } => {
            assert!(valid);
            assert_eq!(anchor, &Some(CellAddr::parse_a1("D3").expect("D3")));
        }
        other => panic!("expected spill, found {other:?}"),
    }

    let out_of_bounds =
        translate_bound_formula(&bound_formula(&fixture.bind("Sheet1", "=A1")), -1, 0);
    assert_eq!(out_of_bounds.status, TranslateStatus::Failed);
    assert_eq!(out_of_bounds.diagnostics[0].code, DIAG_TRANSLATE_ERROR);
}

#[test]
fn translate_ast_preserves_spans_and_reports_typed_errors() {
    let parsed = parse_formula("=A1+$B$2").expect("parsed");
    let translated = translate_ast(parsed.expr(), 2, 3).expect("translated");
    assert_eq!(translated.to_string(), "D3+$B$2");
    assert_eq!(translated.span, parsed.expr().span);

    let error = translate_ast(parsed.expr(), -1, 0).expect_err("out of bounds");
    assert!(
        matches!(error.kind, TranslationErrorKind::RowOutOfBounds { .. })
            || matches!(error.kind, TranslationErrorKind::ColumnOutOfBounds { .. })
    );
    assert!(!error.to_string().is_empty());
}

#[test]
fn pseudo_fuzz_binder_and_translator_never_panic() {
    let mut fixture = Fixture::new(&["Sheet1", "Sheet2", "Sheet3"]);
    fixture.add_name(
        "NamedRange",
        DefinedNameScope::Workbook,
        "=Sheet1!$A$1:$A$3",
    );
    fixture.add_table(
        1,
        "Table1",
        "Sheet1",
        "A1:B3",
        vec![column(1, "Col"), column(2, "Other")],
        true,
        false,
    );
    let fragments = [
        "A1",
        "$B$2",
        "Sheet1!A1",
        "Sheet2:Sheet3!B2",
        "SUM(",
        "IF(",
        "LET(",
        "LAMBDA(",
        ")",
        "+",
        ",",
        "[",
        "]",
        "[@Col]",
        "Table1[Col]",
        "#",
        "@",
        "\"x\"",
        "{}",
        "1",
        ":",
        "!",
        "NoName",
        "_xlfn.XLOOKUP",
        "R1C1",
        "-",
        "^",
        "%",
        "&",
        "<=",
        "{1,2}",
        "Missing",
        "Sales",
        "!",
        "'Sheet 2'!",
    ];
    let mut state: u64 = 0x1234_5678_9abc_def0;
    for case in 0..160u64 {
        let mut raw = String::from("=");
        let token_count = (case % 7 + 1) as usize;
        for _ in 0..token_count {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let index = usize::try_from((state >> 16) % fragments.len() as u64).unwrap_or(0);
            raw.push_str(fragments.get(index).copied().unwrap_or(""));
        }
        let options = BindOptions::new()
            .with_anchor(CellAddr::parse_a1("B2").expect("B2"))
            .with_extra_function("EXTRAFN");
        let _ = fixture.bind_with("Sheet1", &raw, &options);
        let _ = translate_formula(
            &raw,
            i64::try_from(case % 7).unwrap_or(0) - 3,
            i64::try_from(case % 5).unwrap_or(0) - 2,
        );

        let mut ast_state = state;
        let ast = synthetic_ast(&mut ast_state, 3);
        let sheet_id = fixture.sheet("Sheet1");
        let _ = bind_formula_ast(&fixture.workbook, &sheet_id, "=synthetic", &ast, &options);
        let _ = translate_ast(&ast, -2, 2);
        let _ = translate_ast(&ast, 3, -1);
    }
}
