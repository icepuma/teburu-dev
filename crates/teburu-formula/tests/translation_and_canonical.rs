//! Shared-formula translation, canonical formula output, and prefix/array
//! normalization tests (M3-22/M3-15/M8-05 front-end integration).

use teburu_formula::{
    ParseErrorKind, TranslateFormulaError, TranslationErrorKind, canonical_formula_text,
    canonical_formula_text_with_limits, expand_shared_formula, expand_shared_formula_with_limits,
    translate_ast, translate_formula, translate_formula_with_limits,
};

#[test]
fn translate_formula_shifts_relative_and_preserves_absolute_references() {
    let translated = translate_formula("=A1+$B$2", 1, 1).expect("translated");
    assert_eq!(translated.canonical, "B2+$B$2");
    assert_eq!(translated.with_equals, "=B2+$B$2");

    let negative = translate_formula("=C3-$A$1", -1, -1).expect("negative");
    assert_eq!(negative.canonical, "B2-$A$1");

    let mixed = translate_formula("=$A1+A$1", 2, 3).expect("mixed");
    assert_eq!(mixed.canonical, "$A3+D$1");

    let absolute = translate_formula("=$A$1", i64::MIN, i64::MIN).expect("absolute");
    assert_eq!(absolute.canonical, "$A$1");
}

#[test]
fn translate_formula_handles_ranges_3d_external_structured_and_names() {
    let cases = [
        ("=SUM(A1:B2)", 1, 1, "SUM(B2:C3)"),
        ("=SUM($A1:B$2)", 2, 0, "SUM($A3:B$2)"),
        ("=SUM(A:B)", 0, 1, "SUM(B:C)"),
        ("=SUM($A:B)", 0, 2, "SUM($A:D)"),
        ("=SUM(1:2)", 1, 0, "SUM(2:3)"),
        ("=Sheet1!A1+Sheet2!B2", 1, 1, "Sheet1!B2+Sheet2!C3"),
        ("=Sheet1:Sheet3!A1", 2, 2, "Sheet1:Sheet3!C3"),
        ("=[Book.xlsx]Sheet1!A1", 1, 0, "[Book.xlsx]Sheet1!A2"),
        (
            "='[My Book.xlsx]Sheet 1'!A1",
            0,
            1,
            "'[My Book.xlsx]Sheet 1'!B1",
        ),
        ("=Table1[@Qty]*[@Price]", 3, 2, "Table1[@Qty]*[@Price]"),
        ("=NamedRange+A1", 1, 1, "NamedRange+B2"),
        ("=A1#+@B1", 1, 1, "B2#+@C2"),
    ];
    for (raw, row_delta, col_delta, expected) in cases {
        let result = translate_formula(raw, row_delta, col_delta)
            .unwrap_or_else(|error| panic!("{raw}: {error}"));
        assert_eq!(result.canonical, expected, "raw {raw}");
        let parsed = teburu_formula::parse_formula(&result.canonical).expect("reparse");
        assert_eq!(parsed.expr(), &result.expr, "raw {raw}");
    }
}

#[test]
fn translate_formula_reports_typed_out_of_bounds_and_overflow_errors() {
    let row = translate_formula("=A1", -1, 0).expect_err("row out of bounds");
    match row {
        TranslateFormulaError::Translate(error) => {
            assert!(matches!(
                error.kind,
                TranslationErrorKind::RowOutOfBounds { row: 0 }
            ));
            assert_eq!(error.kind.code(), "translation.row_out_of_bounds");
            assert_eq!(error.span, teburu_formula::Span::new(1, 3));
        }
        other => panic!("unexpected error {other:?}"),
    }

    let col = translate_formula("=XFD1", 0, 1).expect_err("col out of bounds");
    assert!(matches!(
        col,
        TranslateFormulaError::Translate(teburu_formula::TranslationError {
            kind: TranslationErrorKind::ColumnOutOfBounds { col: 16_385 },
            ..
        })
    ));

    let overflow = translate_formula("=A1", i64::MAX, 0).expect_err("overflow");
    assert!(matches!(
        overflow,
        TranslateFormulaError::Translate(teburu_formula::TranslationError {
            kind: TranslationErrorKind::DeltaOverflow,
            ..
        })
    ));

    let parse_failure = translate_formula("=SUM(", 1, 1).expect_err("parse failure");
    assert!(matches!(
        parse_failure,
        TranslateFormulaError::Parse(teburu_formula::ParseError {
            kind: ParseErrorKind::UnexpectedEof,
            ..
        })
    ));
    assert_eq!(parse_failure.code(), "parse.unexpected_eof");
    assert!(parse_failure.parse_error().is_some());
    assert!(parse_failure.translation_error().is_none());
}

#[test]
fn translate_formula_checks_range_endpoints_and_whole_columns() {
    let range_oob = translate_formula("=SUM(A1:B2)", -1, 0).expect_err("range row");
    assert!(range_oob.code().starts_with("translation."));
    let whole_col_oob = translate_formula("=SUM(A:B)", 0, -1).expect_err("whole col");
    assert!(whole_col_oob.code().starts_with("translation."));
}

#[test]
fn expand_shared_formula_uses_member_master_offsets() {
    let master = (2, 2); // B2
    let member = (4, 3); // C4 -> +2 rows, +1 col
    let expanded = expand_shared_formula("=A1+$B$2", master.0, master.1, member.0, member.1)
        .expect("expanded");
    assert_eq!(expanded.canonical, "B3+$B$2");
    let far = expand_shared_formula("=A1+$B$2", 2, 2, 20, 20).expect("far");
    assert_eq!(far.canonical, "S19+$B$2");
    let failure = expand_shared_formula("=A1", 2, 2, 1, 1).expect_err("out of bounds");
    assert!(matches!(failure, TranslateFormulaError::Translate(_)));
}

#[test]
fn expand_shared_formula_respects_parser_limits() {
    let limits = teburu_formula::Limits {
        max_formula_bytes: 4,
        ..teburu_formula::Limits::default()
    };
    let error =
        expand_shared_formula_with_limits("=A1+A2", 1, 1, 2, 2, &limits).expect_err("too long");
    match error {
        TranslateFormulaError::Parse(parse) => {
            assert_eq!(parse.kind, ParseErrorKind::FormulaTooLong);
            assert_eq!(parse.code(), "formula.too_long");
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn translate_ast_preserves_spans_and_structured_arrays() {
    let parsed =
        teburu_formula::parse_formula("=SUM(A1:B2,Table1[@Col],{1,2;3,4})").expect("parse");
    let translated = translate_ast(parsed.expr(), 1, 2).expect("translate");
    assert_eq!(translated.span, parsed.expr().span);
    assert_eq!(translated.to_string(), "SUM(C2:D3,Table1[@Col],{1,2;3,4})");
    let error = translate_ast(parsed.expr(), -2, 0).expect_err("oob");
    assert!(matches!(
        error.kind,
        TranslationErrorKind::RowOutOfBounds { .. }
            | TranslationErrorKind::ColumnOutOfBounds { .. }
    ));
}

#[test]
fn canonical_formula_strips_equals_and_applies_future_prefixes() {
    assert_eq!(
        canonical_formula_text("=sum( 1 , 2 )").expect("canonical"),
        "SUM(1,2)"
    );
    assert_eq!(
        canonical_formula_text("=XLOOKUP(A1,B1:B2,C1:C2)").expect("canonical"),
        "_xlfn.XLOOKUP(A1,B1:B2,C1:C2)"
    );
    assert_eq!(
        canonical_formula_text("=FILTER(A1:A3,A1:A3>0)").expect("canonical"),
        "_xlfn._xlws.FILTER(A1:A3,A1:A3>0)"
    );
    assert_eq!(
        canonical_formula_text("=_xlws.FILTER(A1:A3,A1:A3>0)").expect("canonical"),
        "_xlws.FILTER(A1:A3,A1:A3>0)"
    );
    assert_eq!(
        canonical_formula_text("=_xlfn._xlws.CUSTOM(1)").expect("canonical"),
        "_xlfn._xlws.CUSTOM(1)"
    );
    assert_eq!(
        canonical_formula_text("=LAMBDA(x,x+1)(2)").expect("canonical"),
        "_xlfn.LAMBDA(x,x+1)(2)"
    );
}

#[test]
fn canonical_formula_normalizes_xlpm_lambda_parameters_and_preserves_base_case() {
    let raw = "=_xlfn.LAMBDA(_xlpm.Input,_xlpm.Input*2)(4)";
    let canonical = canonical_formula_text(raw).expect("canonical");
    assert_eq!(canonical, "_xlfn.LAMBDA(_xlpm.Input,_xlpm.Input*2)(4)");
    let twice = canonical_formula_text(&canonical).expect("idempotent");
    assert_eq!(twice, canonical);
}

#[test]
fn canonical_formula_handles_structured_refs_arrays_strings_and_escapes() {
    assert_eq!(
        canonical_formula_text("=SUM(Table1[[#Headers],[Col '] Name]])").expect("canonical"),
        "SUM(Table1[[#Headers],[Col '] Name]])"
    );
    assert_eq!(
        canonical_formula_text("={1, 2; 3, 4}").expect("canonical"),
        "{1,2;3,4}"
    );
    assert_eq!(
        canonical_formula_text("={\"a,b\",\"c;d\";\"e\"\"f\",1}").expect("canonical"),
        "{\"a,b\",\"c;d\";\"e\"\"f\",1}"
    );
    // Semicolon function-argument separator normalizes to comma only in
    // canonical output; strings keep their literal semicolons.
    assert_eq!(
        canonical_formula_text("=SUM(1;2;\"a;b\")").expect("canonical"),
        "SUM(1,2,\"a;b\")"
    );
}

#[test]
fn canonical_formula_quotes_sheets_and_escapes_untrusted_text_but_preserves_strings() {
    assert_eq!(
        canonical_formula_text("='O''Brien'!A1+'Sheet 1'!B2").expect("canonical"),
        "'O''Brien'!A1+'Sheet 1'!B2"
    );
    assert_eq!(
        canonical_formula_text("=IF(A1<2,\"a&b<c>\",\"line1\"&\"line2\")").expect("canonical"),
        "IF(A1<2,\"a&b<c>\",\"line1\"&\"line2\")"
    );
}

#[test]
fn canonical_formula_rejects_empty_and_oversized_formulas_with_codes() {
    let empty = canonical_formula_text("=   ").expect_err("empty");
    assert_eq!(empty.code(), "formula.empty");
    let limits = teburu_formula::Limits {
        max_formula_bytes: 8,
        ..teburu_formula::Limits::default()
    };
    let too_long =
        canonical_formula_text_with_limits("=SUM(A1:A10)", &limits).expect_err("too long");
    assert_eq!(too_long.kind, ParseErrorKind::FormulaTooLong);
    assert_eq!(too_long.code(), "formula.too_long");
}

#[test]
fn canonical_formula_keeps_unknown_prefixed_names_and_r1c1_rejection() {
    assert_eq!(
        canonical_formula_text("=_xlfn.UNKNOWN_FUTURE(1)").expect("canonical"),
        "_xlfn.UNKNOWN_FUTURE(1)"
    );
    assert_eq!(
        canonical_formula_text("=MyTable[Col]").expect("canonical"),
        "MyTable[Col]"
    );
    let r1c1 = canonical_formula_text("=R1C1+1").expect_err("r1c1");
    assert_eq!(r1c1.kind, ParseErrorKind::UnsupportedR1C1);
}

#[test]
fn canonical_formula_numeric_and_boolean_and_error_literals_are_stable() {
    let cases = [
        ("=1.50", "1.5"),
        ("=TRUE", "TRUE"),
        ("=false", "FALSE"),
        ("=#DIV/0!", "#DIV/0!"),
        ("=-1^2", "-1^2"),
        ("=2^3^2", "2^3^2"),
        ("=(1+2)*3", "(1+2)*3"),
    ];
    for (raw, expected) in cases {
        assert_eq!(
            canonical_formula_text(raw).expect("canonical"),
            expected,
            "raw {raw}"
        );
    }
}

#[test]
fn translate_and_canonical_never_panic_on_deterministic_fuzz_strings() {
    let fragments = [
        "=SUM(",
        ")",
        "A1",
        "XFD1048576",
        "1e308",
        "\"str\"",
        "{1,2;3,4}",
        "Table1[Col]",
        "_xlfn.XLOOKUP(",
        "!",
        "'Sheet 1'!",
        "$A$1",
        "R1C1",
        " ",
        "{}",
    ];
    let mut state = 0x1234_5678u64;
    for _ in 0..300 {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let mut text = String::new();
        for _ in 0..((state % 6) + 1) {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            text.push_str(fragments[(state as usize) % fragments.len()]);
        }
        let _ = canonical_formula_text(&text);
        let _ = translate_formula(&text, (state % 5) as i64 - 2, (state % 7) as i64 - 3);
        let limits = teburu_formula::Limits {
            max_formula_bytes: 64,
            ..teburu_formula::Limits::default()
        };
        let _ = translate_formula_with_limits(&text, 1, 1, &limits);
    }
}

#[test]
fn formula_raw_text_with_prefixes_and_equals_is_retained_while_canonical_prints() {
    let raw = "=_xlfn._xlws.FILTER(A1:A3,_xlfn.LAMBDA(_xlpm.x,_xlpm.x>0)(A1:A3))";
    let formula = teburu_formula::parse_formula(raw).expect("parse");
    assert_eq!(formula.raw(), raw);
    let canonical = formula.to_string();
    assert_eq!(
        canonical,
        "_xlfn._xlws.FILTER(A1:A3,_xlfn.LAMBDA(_xlpm.x,_xlpm.x>0)(A1:A3))"
    );
    let reparsed = teburu_formula::parse_formula(&canonical).expect("reparse");
    assert_eq!(reparsed.expr(), formula.expr());
    assert_eq!(reparsed.raw(), canonical);
}

#[test]
fn array_constant_separators_are_normalized_only_in_canonical_output() {
    // Input separators with whitespace/semicolon function args parse cleanly
    // and raw text is preserved verbatim.
    let raw = "=SUM({1, 2; 3, 4}; 5)";
    let formula = teburu_formula::parse_formula(raw).expect("parse");
    assert_eq!(formula.raw(), raw);
    assert_eq!(formula.to_string(), "SUM({1,2;3,4},5)");
    assert_eq!(formula.canonical(), "SUM({1,2;3,4},5)");
    let translated = translate_formula(raw, 1, 1).expect("translate");
    assert_eq!(translated.canonical, "SUM({1,2;3,4},5)");
    assert_eq!(translated.with_equals, "=SUM({1,2;3,4},5)");
    // Strings containing separators are untouched.
    let string_raw = "={\"a,b\",\"c;d\"}";
    let parsed = teburu_formula::parse_formula(string_raw).expect("parse");
    assert_eq!(parsed.raw(), string_raw);
    assert_eq!(parsed.to_string(), r#"{"a,b","c;d"}"#);
}

#[test]
fn translated_prefixes_and_structured_references_are_preserved() {
    let result = translate_formula(
        "=_xlfn.XLOOKUP(A1,Table1[Col],_xlfn._xlws.FILTER(B1:B3,B1:B3>0))",
        2,
        3,
    )
    .expect("translate");
    assert_eq!(
        result.canonical,
        "_xlfn.XLOOKUP(D3,Table1[Col],_xlfn._xlws.FILTER(E3:E5,E3:E5>0))"
    );
    let result = translate_formula("=_xlfn.CONCAT(_xlpm.a,_xlpm.b)", 1, 1).expect("translate");
    assert_eq!(result.canonical, "_xlfn.CONCAT(_xlpm.a,_xlpm.b)");
}

#[test]
fn canonical_formula_detects_feature_and_nesting_limits_with_stable_codes() {
    let deep = format!("={}1{}", "(".repeat(80), ")".repeat(80));
    let error = canonical_formula_text(&deep).expect_err("deep nesting");
    assert_eq!(error.kind, ParseErrorKind::NestingLimitExceeded);
    assert_eq!(error.code(), "limit.nesting_depth");
    let limits = teburu_formula::Limits {
        max_ast_nodes: 2,
        ..teburu_formula::Limits::default()
    };
    let error = canonical_formula_text_with_limits("=1+2+3+4", &limits).expect_err("nodes");
    assert_eq!(error.kind, ParseErrorKind::NodeLimitExceeded);
    assert_eq!(error.code(), "limit.ast_nodes");
}

#[test]
fn long_operator_chains_fit_a_small_stack() {
    let test = || {
        for raw in [
            format!("={}", vec!["A1"; 1_000].join("+")),
            format!("=A1{}", "%".repeat(1_000)),
            format!("={}", vec!["A1"; 1_000].join("&")),
        ] {
            let formula = teburu_formula::parse_formula(&raw).expect("parses");
            let expr = formula.expr().clone();
            assert!(&expr == formula.expr());
            let printed = teburu_formula::print_expr(&expr);
            assert_eq!(format!("={printed}"), raw);
            let moved = teburu_formula::translate_ast(&expr, 1, 0).expect("in range");
            assert_eq!(
                format!("={}", teburu_formula::print_expr(&moved)),
                raw.replace("A1", "A2")
            );
        }
        for raw in [
            format!("=1{}", "%".repeat(8_000)),
            format!("={}", vec!["1"; 4_000].join("^")),
            format!("=A1{}", "#".repeat(8_000)),
            format!("=F{}", "(1)".repeat(2_700)),
        ] {
            let error = teburu_formula::parse_formula(&raw).expect_err("too tall");
            assert_eq!(
                error.kind,
                teburu_formula::ParseErrorKind::NestingLimitExceeded
            );
        }
    };
    // Nightly sets ASAN_OPTIONS. AddressSanitizer makes stack frames larger.
    let asan = std::env::var_os("ASAN_OPTIONS").is_some();
    let stack_size = if asan { 4 << 20 } else { 1 << 20 };
    let thread = std::thread::Builder::new().stack_size(stack_size);
    thread.spawn(test).expect("thread").join().expect("passes");
}
