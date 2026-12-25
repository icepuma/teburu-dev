//! Integration tests for lexer tokens, spans, escapes, bounds, and errors.

use teburu_formula::lexer::formula_mentions_function;
use teburu_formula::{Limits, ParseErrorKind, Span, TokenKind, lex, lex_with_limits};

#[test]
fn numbers_decimals_scientific_and_length_limits() {
    let tokens = lex("12 0.5 .25 5. 1e3 1E-3 2.5e+2").expect("numbers lex");
    let values: Vec<f64> = tokens
        .iter()
        .filter_map(|token| match token.kind {
            TokenKind::Number(value) => Some(value),
            _ => None,
        })
        .collect();
    assert_eq!(values, vec![12.0, 0.5, 0.25, 5.0, 1000.0, 0.001, 250.0]);

    let limits = Limits {
        max_number_len: 3,
        ..Limits::default()
    };
    let error = lex_with_limits("1234", &limits).unwrap_err();
    assert_eq!(error.kind, ParseErrorKind::NumberTooLong);
    assert_eq!(error.span, Span::new(0, 4));

    let error = lex("1e9999").unwrap_err();
    assert_eq!(error.kind, ParseErrorKind::InvalidNumber);
    assert_eq!(error.span, Span::new(0, 6));
}

#[test]
fn strings_and_quoted_sheets_decode_escapes_with_byte_spans() {
    let source = "\"a\"\"b\" 'O''Brien''s'!";
    let tokens = lex(source).expect("lex strings");
    assert_eq!(tokens[0].kind, TokenKind::String("a\"b".to_string()));
    assert_eq!(tokens[0].span, Span::new(0, 6));
    assert_eq!(
        tokens[1].kind,
        TokenKind::QuotedSheet("O'Brien's".to_string())
    );
    assert_eq!(tokens[1].span, Span::new(7, 20));
    assert_eq!(tokens[2].kind, TokenKind::Bang);

    let unicode = "\"αβ\"+名前";
    let tokens = lex(unicode).expect("unicode");
    assert_eq!(tokens[0].span, Span::new(0, 6)); // quote (1) + αβ (4) + quote (1)
    assert_eq!(tokens[1].kind, TokenKind::Plus);
    assert_eq!(tokens[1].span, Span::new(6, 7));
    assert_eq!(tokens[2].span, Span::new(7, 13)); // two 3-byte chars
    assert_eq!(tokens[2].kind, TokenKind::Identifier("名前".to_string()));

    let error = lex("\"unterminated").unwrap_err();
    assert_eq!(error.kind, ParseErrorKind::UnterminatedString);
    assert_eq!(error.span, Span::new(0, 13));

    let error = lex("'unterminated").unwrap_err();
    assert_eq!(error.kind, ParseErrorKind::UnterminatedQuotedName);
    assert_eq!(error.span, Span::new(0, 13));
}

#[test]
fn booleans_errors_operators_and_hash() {
    let tokens = lex(
        "TRUE false #DIV/0! #N/A #VALUE! #REF! #NAME? #NUM! #NULL! #SPILL! #CALC! #CONNECT! #BLOCKED! #FIELD! #UNKNOWN! #BUSY! #GETTING_DATA A1# + - * / ^ & = <> < > <= >= % : , ; ! @ ( ) { }",
    )
    .expect("lex all");
    assert_eq!(tokens[0].kind, TokenKind::Boolean(true));
    assert_eq!(tokens[1].kind, TokenKind::Boolean(false));
    assert!(matches!(tokens[2].kind, TokenKind::Error(_)));
    assert!(matches!(tokens[10].kind, TokenKind::Error(_)));
    assert!(tokens.iter().any(|token| token.kind == TokenKind::Hash));
    assert!(tokens.iter().any(|token| token.kind == TokenKind::Ne));
    assert!(tokens.iter().any(|token| token.kind == TokenKind::Le));
    assert!(tokens.iter().any(|token| token.kind == TokenKind::Ge));
    assert!(tokens.iter().any(|token| token.kind == TokenKind::At));
    assert!(tokens.iter().any(|token| token.kind == TokenKind::Percent));
    let tokens = lex("#BOGUS").expect("hash is a token");
    assert_eq!(tokens[0].kind, TokenKind::Hash);
    assert_eq!(tokens[1].kind, TokenKind::Identifier("BOGUS".to_string()));

    let error = lex("?").unwrap_err();
    assert_eq!(error.kind, ParseErrorKind::InvalidCharacter);
    assert_eq!(error.span, Span::new(0, 1));
}

#[test]
fn identifiers_cell_refs_bounds_and_absolute_flags() {
    let tokens = lex("$A$1 A$1 $A1 XFD1048576 XFE1 A1048577 A0 R1C1 RC1 R[1]C[-2] My.Name _xlfn.XLOOKUP _xlws.FILTER _xlpm.x Συνάρτηση A1").expect("lex refs");
    assert_eq!(
        tokens[0].kind,
        TokenKind::CellRef(teburu_formula::CellRefToken {
            col: 1,
            row: 1,
            col_abs: true,
            row_abs: true
        })
    );
    assert_eq!(
        tokens[1].kind,
        TokenKind::CellRef(teburu_formula::CellRefToken {
            col: 1,
            row: 1,
            col_abs: false,
            row_abs: true
        })
    );
    assert_eq!(
        tokens[2].kind,
        TokenKind::CellRef(teburu_formula::CellRefToken {
            col: 1,
            row: 1,
            col_abs: true,
            row_abs: false
        })
    );
    assert_eq!(
        tokens[3].kind,
        TokenKind::CellRef(teburu_formula::CellRefToken {
            col: 16384,
            row: 1_048_576,
            col_abs: false,
            row_abs: false
        })
    );
    assert_eq!(tokens[4].kind, TokenKind::Identifier("XFE1".to_string()));
    assert_eq!(
        tokens[5].kind,
        TokenKind::Identifier("A1048577".to_string())
    );
    assert_eq!(tokens[6].kind, TokenKind::Identifier("A0".to_string()));
    assert_eq!(tokens[7].kind, TokenKind::R1C1("R1C1".to_string()));
    assert_eq!(tokens[8].kind, TokenKind::R1C1("RC1".to_string()));
    assert_eq!(tokens[9].kind, TokenKind::R1C1("R[1]C[-2]".to_string()));
    assert_eq!(
        tokens[10].kind,
        TokenKind::Identifier("My.Name".to_string())
    );
    assert_eq!(
        tokens[11].kind,
        TokenKind::Identifier("_xlfn.XLOOKUP".to_string())
    );
    assert_eq!(
        tokens[12].kind,
        TokenKind::Identifier("_xlws.FILTER".to_string())
    );
    assert_eq!(
        tokens[13].kind,
        TokenKind::Identifier("_xlpm.x".to_string())
    );
    assert_eq!(
        tokens[14].kind,
        TokenKind::Identifier("Συνάρτηση".to_string())
    );
    assert_eq!(
        tokens[15].kind,
        TokenKind::CellRef(teburu_formula::CellRefToken {
            col: 1,
            row: 1,
            col_abs: false,
            row_abs: false
        })
    );
}

#[test]
fn brackets_and_whitespace_context() {
    let tokens = lex("SUM(A1:B2 B2:C3) Table1[[#Headers],[Col]]").expect("lex brackets");
    let bracket = tokens
        .iter()
        .find(|token| matches!(token.kind, TokenKind::Bracket(_)))
        .expect("bracket token");
    assert_eq!(
        bracket.kind,
        TokenKind::Bracket("[[#Headers],[Col]]".to_string())
    );
    // Tokens: SUM ( A1 : B2 B2 : C3 ) Table1 Bracket
    assert!(!tokens[4].leading_whitespace);
    assert!(tokens[5].leading_whitespace);

    let tokens = lex("A1 B1").expect("lex intersection");
    assert!(!tokens[0].leading_whitespace);
    assert!(tokens[1].leading_whitespace);

    let error = lex("Table1[Col").unwrap_err();
    assert_eq!(error.kind, ParseErrorKind::UnterminatedBracket);
    assert_eq!(error.span, Span::new(6, 10));
}

#[test]
fn invalid_characters_and_formula_length() {
    let error = lex("1?2").unwrap_err();
    assert_eq!(error.kind, ParseErrorKind::InvalidCharacter);
    assert_eq!(error.span, Span::new(1, 2));

    let limits = Limits {
        max_formula_bytes: 4,
        ..Limits::default()
    };
    let error = lex_with_limits("12345", &limits).unwrap_err();
    assert_eq!(error.kind, ParseErrorKind::FormulaTooLong);
    assert_eq!(error.span, Span::new(0, 5));
}

#[test]
fn function_scan_recognizes_nested_calls_and_compatibility_prefixes() {
    let formula = r#"=IF(Table1[flag], "none", _xlfn._xlws.Filter (A1:A3,B1:B3))"#;
    assert!(formula_mentions_function(formula, &["SUM", "FILTER"]));
    assert!(!formula_mentions_function(formula, &["flag", "Table1"]));
    assert!(!formula_mentions_function("=_xlpm.Filter(A1)", &["FILTER"]));
}

#[test]
fn function_scan_skips_quoted_names_literals_and_bracket_groups() {
    for formula in [
        r#"="text ""SUM(A1)"""#,
        "='O''Brien SUM('!A1",
        "=Table1[[#Data],[SUM(A1)]]",
        "=Table1[unfinished SUM(A1)",
        "=SUM+SUBSUM(A1)",
        "=Sheet1!SUM(A1)",
        "='Sheet 1'!_xlfn.SUM(A1)",
        "=_xlfn._xlpm.SUM(A1)",
        "=SUM(",
        "=SUM(A1))",
    ] {
        assert!(!formula_mentions_function(formula, &["SUM"]), "{formula}");
    }
}
