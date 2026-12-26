//! Parser and AST behavior tests: precedence, references, arrays, calls,
//! limits, errors, and R1C1 non-goal behavior.

use teburu_formula::*;

fn parse(text: &str) -> Formula {
    parse_formula(text).unwrap_or_else(|error| panic!("{text:?} failed to parse: {error}"))
}

fn expr(text: &str) -> Expr {
    parse(text).into_expr()
}

fn binary_parts(expr: &Expr) -> (BinaryOp, &Expr, &Expr) {
    match &expr.kind {
        ExprKind::Binary { op, left, right } => (*op, left, right),
        other => panic!("expected binary expression, got {other:?}"),
    }
}

#[test]
fn excel_precedence_and_associativity() {
    let add = expr("1+2*3");
    let (op, left, right) = binary_parts(&add);
    assert_eq!(op, BinaryOp::Add);
    assert_eq!(left.kind, ExprKind::Number(1.0));
    let (mul_op, mul_left, mul_right) = binary_parts(right);
    assert_eq!(mul_op, BinaryOp::Mul);
    assert_eq!(mul_left.kind, ExprKind::Number(2.0));
    assert_eq!(mul_right.kind, ExprKind::Number(3.0));

    // Unary minus binds tighter than exponentiation: -1^2 == (-1)^2.
    let minus_pow = expr("-1^2");
    let (op, left, right) = binary_parts(&minus_pow);
    assert_eq!(op, BinaryOp::Pow);
    assert!(matches!(
        left.kind,
        ExprKind::Unary {
            op: UnaryOp::Minus,
            ..
        }
    ));
    assert_eq!(right.kind, ExprKind::Number(2.0));

    // Exponent is left-associative in Excel: 2^3^2 == (2^3)^2.
    let pow_chain = expr("2^3^2");
    let (op, left, right) = binary_parts(&pow_chain);
    assert_eq!(op, BinaryOp::Pow);
    assert_eq!(right.kind, ExprKind::Number(2.0));
    let (inner_op, inner_left, inner_right) = binary_parts(left);
    assert_eq!(inner_op, BinaryOp::Pow);
    assert_eq!(inner_left.kind, ExprKind::Number(2.0));
    assert_eq!(inner_right.kind, ExprKind::Number(3.0));

    let right_pow = expr("2^3*4");
    let (op, left, right) = binary_parts(&right_pow);
    assert_eq!(op, BinaryOp::Mul);
    assert_eq!(right.kind, ExprKind::Number(4.0));
    assert_eq!(binary_parts(left).0, BinaryOp::Pow);

    let pow_right = expr("2*3^4");
    assert_eq!(binary_parts(&pow_right).0, BinaryOp::Mul);
    assert_eq!(binary_parts(binary_parts(&pow_right).2).0, BinaryOp::Pow);

    let left_assoc_sub = expr("1-2-3");
    let (op, left, right) = binary_parts(&left_assoc_sub);
    assert_eq!(op, BinaryOp::Sub);
    assert_eq!(right.kind, ExprKind::Number(3.0));
    assert_eq!(binary_parts(left).0, BinaryOp::Sub);

    let left_assoc_div = expr("12/3/2");
    assert_eq!(binary_parts(&left_assoc_div).0, BinaryOp::Div);
    assert_eq!(
        binary_parts(binary_parts(&left_assoc_div).1).0,
        BinaryOp::Div
    );

    let concat_cmp = expr("\"a\"&1=2");
    let (op, left, right) = binary_parts(&concat_cmp);
    assert_eq!(op, BinaryOp::Eq);
    assert_eq!(binary_parts(left).0, BinaryOp::Concat);
    assert_eq!(right.kind, ExprKind::Number(2.0));
}

#[test]
fn unary_percent_and_all_operator_classes() {
    for (text, op) in [
        ("1+2", BinaryOp::Add),
        ("1-2", BinaryOp::Sub),
        ("2*3", BinaryOp::Mul),
        ("6/3", BinaryOp::Div),
        ("2^3", BinaryOp::Pow),
        ("\"a\"&\"b\"", BinaryOp::Concat),
        ("1=1", BinaryOp::Eq),
        ("1<>2", BinaryOp::Ne),
        ("1<2", BinaryOp::Lt),
        ("1>2", BinaryOp::Gt),
        ("1<=2", BinaryOp::Le),
        ("1>=2", BinaryOp::Ge),
        ("A1:B2", BinaryOp::Range),
        ("A1:B2 B2:C3", BinaryOp::Intersect),
        ("(A1,B2)", BinaryOp::Union),
    ] {
        let node = expr(text);
        assert_eq!(binary_parts(&node).0, op, "formula {text}");
    }

    let percent = expr("2^3%");
    let (op, left, right) = binary_parts(&percent);
    assert_eq!(op, BinaryOp::Pow);
    assert_eq!(left.kind, ExprKind::Number(2.0));
    assert!(matches!(right.kind, ExprKind::Percent(_)));

    let unary_percent = expr("-2%");
    assert!(matches!(
        unary_percent.kind,
        ExprKind::Percent(ref inner)
            if matches!(
                inner.kind,
                ExprKind::Unary {
                    op: UnaryOp::Minus,
                    ..
                }
            )
    ));

    let unary_percent_paren = expr("-(1%)");
    assert!(matches!(
        unary_percent_paren.kind,
        ExprKind::Unary {
            op: UnaryOp::Minus,
            ..
        }
    ));

    let plus = expr("+1");
    assert!(matches!(
        plus.kind,
        ExprKind::Unary {
            op: UnaryOp::Plus,
            ..
        }
    ));
    let double_neg = expr("--1");
    assert!(matches!(
        double_neg.kind,
        ExprKind::Unary {
            op: UnaryOp::Minus,
            ..
        }
    ));

    let pow_neg = expr("2^-3");
    let (op, _, right) = binary_parts(&pow_neg);
    assert_eq!(op, BinaryOp::Pow);
    assert!(matches!(
        right.kind,
        ExprKind::Unary {
            op: UnaryOp::Minus,
            ..
        }
    ));

    let refs_bind_tighter = expr("-A1:B2");
    assert!(matches!(
        refs_bind_tighter.kind,
        ExprKind::Unary {
            op: UnaryOp::Minus,
            ref operand,
        } if matches!(operand.kind, ExprKind::Binary { op: BinaryOp::Range, .. })
    ));
}

#[test]
fn cell_references_qualifiers_external_and_3d() {
    let formula = parse("$A$1");
    match &formula.expr().kind {
        ExprKind::CellRef(cell) => {
            assert_eq!(cell.col, 1);
            assert_eq!(cell.row, 1);
            assert!(cell.col_abs);
            assert!(cell.row_abs);
            assert!(cell.qualifier.is_none());
        }
        other => panic!("unexpected {other:?}"),
    }

    let qualified = expr("Sheet1!A1");
    match &qualified.kind {
        ExprKind::CellRef(cell) => {
            let qualifier = cell.qualifier.as_ref().expect("qualifier");
            assert_eq!(qualifier.workbook, None);
            assert_eq!(qualifier.sheets, SheetRange::Single("Sheet1".to_string()));
        }
        other => panic!("unexpected {other:?}"),
    }

    let quoted = expr("'Sheet 1'!A1");
    match &quoted.kind {
        ExprKind::CellRef(cell) => {
            assert_eq!(
                cell.qualifier.as_ref().unwrap().sheets,
                SheetRange::Single("Sheet 1".to_string())
            );
        }
        other => panic!("unexpected {other:?}"),
    }

    let escaped = expr("'O''Brien'!$B$2");
    match &escaped.kind {
        ExprKind::CellRef(cell) => {
            let qualifier = cell.qualifier.as_ref().unwrap();
            assert_eq!(qualifier.sheets, SheetRange::Single("O'Brien".to_string()));
            assert!(cell.col_abs && cell.row_abs);
            assert_eq!(cell.col, 2);
            assert_eq!(cell.row, 2);
        }
        other => panic!("unexpected {other:?}"),
    }

    let external = expr("[Book.xlsx]Sheet1!$A$1");
    match &external.kind {
        ExprKind::CellRef(cell) => {
            let qualifier = cell.qualifier.as_ref().unwrap();
            assert_eq!(qualifier.workbook.as_deref(), Some("Book.xlsx"));
            assert_eq!(qualifier.sheets, SheetRange::Single("Sheet1".to_string()));
        }
        other => panic!("unexpected {other:?}"),
    }

    let external_quoted = expr("'[Book.xlsx]Sheet 1'!A1");
    match &external_quoted.kind {
        ExprKind::CellRef(cell) => {
            let qualifier = cell.qualifier.as_ref().unwrap();
            assert_eq!(qualifier.workbook.as_deref(), Some("Book.xlsx"));
            assert_eq!(qualifier.sheets, SheetRange::Single("Sheet 1".to_string()));
        }
        other => panic!("unexpected {other:?}"),
    }

    let three_d = expr("'Sheet 1:Sheet 3'!A1:B2");
    let (op, left, right) = binary_parts(&three_d);
    assert_eq!(op, BinaryOp::Range);
    match &left.kind {
        ExprKind::CellRef(cell) => {
            assert_eq!(
                cell.qualifier.as_ref().unwrap().sheets,
                SheetRange::Range {
                    first: "Sheet 1".to_string(),
                    last: "Sheet 3".to_string()
                }
            );
        }
        other => panic!("unexpected {other:?}"),
    }
    match &right.kind {
        ExprKind::CellRef(cell) => {
            assert_eq!((cell.col, cell.row), (2, 2));
            assert!(cell.qualifier.is_none());
        }
        other => panic!("unexpected {other:?}"),
    }

    let unquoted_three_d = expr("Sheet1:Sheet3!A1");
    match &unquoted_three_d.kind {
        ExprKind::CellRef(cell) => {
            assert_eq!(
                cell.qualifier.as_ref().unwrap().sheets,
                SheetRange::Range {
                    first: "Sheet1".to_string(),
                    last: "Sheet3".to_string()
                }
            );
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn whole_column_and_row_references() {
    let columns = expr("$A:$C");
    let (op, left, right) = binary_parts(&columns);
    assert_eq!(op, BinaryOp::Range);
    match (&left.kind, &right.kind) {
        (ExprKind::ColumnRef(left), ExprKind::ColumnRef(right)) => {
            assert_eq!((left.col, left.abs), (1, true));
            assert_eq!((right.col, right.abs), (3, true));
        }
        other => panic!("unexpected {other:?}"),
    }

    let rows = expr("SUM(1:$3)");
    match &rows.kind {
        ExprKind::Call { args, .. } => {
            let (op, left, right) = binary_parts(&args[0]);
            assert_eq!(op, BinaryOp::Range);
            match (&left.kind, &right.kind) {
                (ExprKind::RowRef(left), ExprKind::RowRef(right)) => {
                    assert_eq!((left.row, left.abs), (1, false));
                    assert_eq!((right.row, right.abs), (3, true));
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        other => panic!("unexpected {other:?}"),
    }

    let qualified = expr("Sheet1!$A:$A");
    match &qualified.kind {
        ExprKind::Binary { op, left, right } => {
            assert_eq!(*op, BinaryOp::Range);
            match (&left.kind, &right.kind) {
                (ExprKind::ColumnRef(left), ExprKind::ColumnRef(right)) => {
                    assert_eq!(
                        left.qualifier.as_ref().unwrap().sheets,
                        SheetRange::Single("Sheet1".to_string())
                    );
                    assert!(right.qualifier.is_none());
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn intersection_union_spill_and_implicit_intersection() {
    let intersect = expr("A1:B2 B2:C3");
    let (op, left, right) = binary_parts(&intersect);
    assert_eq!(op, BinaryOp::Intersect);
    assert_eq!(binary_parts(left).0, BinaryOp::Range);
    assert_eq!(binary_parts(right).0, BinaryOp::Range);

    let union = expr("(A1:A2,C1:C2)");
    let (op, left, right) = binary_parts(&union);
    assert_eq!(op, BinaryOp::Union);
    assert_eq!(binary_parts(left).0, BinaryOp::Range);
    assert_eq!(binary_parts(right).0, BinaryOp::Range);

    let spill = expr("A1#");
    assert!(matches!(
        spill.kind,
        ExprKind::Spill(ref inner) if matches!(inner.kind, ExprKind::CellRef(_))
    ));

    let spill_call = expr("SUM(A:A)#");
    assert!(matches!(spill_call.kind, ExprKind::Spill(_)));

    let implicit = expr("@A1:A10");
    match &implicit.kind {
        ExprKind::ImplicitIntersection(inner) => {
            assert_eq!(binary_parts(inner).0, BinaryOp::Range);
        }
        other => panic!("unexpected {other:?}"),
    }

    let implicit_spill = expr("@A1#");
    match &implicit_spill.kind {
        ExprKind::ImplicitIntersection(inner) => {
            assert!(matches!(inner.kind, ExprKind::Spill(_)));
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn array_constants_and_literals() {
    let array = expr("{1,-2;TRUE,\"x\"}");
    match &array.kind {
        ExprKind::Array(array) => {
            assert_eq!(array.rows.len(), 2);
            assert_eq!(array.rows[0].len(), 2);
            assert_eq!(array.rows[0][0].kind, ExprKind::Number(1.0));
            assert!(matches!(
                array.rows[0][1].kind,
                ExprKind::Unary {
                    op: UnaryOp::Minus,
                    ..
                }
            ));
            assert_eq!(array.rows[1][0].kind, ExprKind::Boolean(true));
            assert_eq!(array.rows[1][1].kind, ExprKind::Text("x".to_string()));
        }
        other => panic!("unexpected {other:?}"),
    }

    let errors = [
        "#DIV/0!",
        "#N/A",
        "#VALUE!",
        "#REF!",
        "#NAME?",
        "#NUM!",
        "#NULL!",
        "#SPILL!",
        "#CALC!",
        "#CONNECT!",
        "#BLOCKED!",
        "#FIELD!",
        "#UNKNOWN!",
        "#BUSY!",
        "#GETTING_DATA",
    ];
    for spelling in errors {
        let parsed = expr(&format!("={spelling}"));
        match parsed.kind {
            ExprKind::Error(literal) => assert_eq!(literal.as_str(), spelling),
            other => panic!("{spelling} parsed as {other:?}"),
        }
    }
    assert_eq!(expr("=#div/0!").kind, ExprKind::Error(ErrorLiteral::Div0));

    let text = expr("\"a\"\"b\"");
    assert_eq!(text.kind, ExprKind::Text("a\"b".to_string()));

    let boolean = expr("=TRUE");
    assert_eq!(boolean.kind, ExprKind::Boolean(true));
    let boolean_call = expr("=TRUE()");
    assert!(matches!(boolean_call.kind, ExprKind::Call { .. }));
}

#[test]
fn calls_missing_arguments_callable_and_unicode_identifiers() {
    let call = expr("SUM(1,,3)");
    match &call.kind {
        ExprKind::Call { callee, args } => {
            assert!(matches!(
                &callee.kind,
                ExprKind::Name(Name {
                    qualifier: None,
                    text
                }) if text == "SUM"
            ));
            assert_eq!(args.len(), 3);
            assert_eq!(args[1].kind, ExprKind::Missing);
        }
        other => panic!("unexpected {other:?}"),
    }

    for (text, expected_len, expected_missing) in [
        ("SUM(,1)", 2, vec![true, false]),
        ("SUM(1,)", 2, vec![false, true]),
        ("SUM(,)", 2, vec![true, true]),
        ("SUM(1;2)", 2, vec![false, false]),
        ("NOW()", 0, vec![]),
    ] {
        match expr(text).kind {
            ExprKind::Call { args, .. } => {
                assert_eq!(args.len(), expected_len, "{text}");
                let missing: Vec<bool> = args
                    .iter()
                    .map(|arg| matches!(arg.kind, ExprKind::Missing))
                    .collect();
                assert_eq!(missing, expected_missing, "{text}");
            }
            other => panic!("{text} parsed as {other:?}"),
        }
    }

    let callable = expr("LAMBDA(x,x+1)(2)");
    match &callable.kind {
        ExprKind::Call { callee, args } => {
            assert_eq!(args.len(), 1);
            assert_eq!(args[0].kind, ExprKind::Number(2.0));
            match &callee.kind {
                ExprKind::Call {
                    callee: inner_callee,
                    args: lambda_args,
                } => {
                    assert!(matches!(
                        &inner_callee.kind,
                        ExprKind::Name(Name { text, .. }) if text == "_xlfn.LAMBDA"
                    ));
                    assert_eq!(lambda_args.len(), 2);
                }
                other => panic!("unexpected callee {other:?}"),
            }
        }
        other => panic!("unexpected {other:?}"),
    }

    let function_like_cell = expr("LOG10(100)");
    assert!(matches!(function_like_cell.kind, ExprKind::Call { .. }));

    let unicode = expr("Συνάρτηση(名前)+1");
    assert_eq!(binary_parts(&unicode).0, BinaryOp::Add);
    let unicode_name = expr("名前");
    assert_eq!(
        unicode_name.kind,
        ExprKind::Name(Name {
            qualifier: None,
            text: "名前".to_string()
        })
    );

    let _ = parse("=Sheet1!MyName");
    let _ = parse("=foo.bar(1)");
}

#[test]
fn leading_equals_raw_retention_and_roundtrip_equality() {
    let with_equals = parse_formula("=SUM(A1:A2)+1").unwrap();
    let without_equals = parse_formula("SUM(A1:A2)+1").unwrap();
    assert_eq!(with_equals.raw(), "=SUM(A1:A2)+1");
    assert_eq!(without_equals.raw(), "SUM(A1:A2)+1");
    assert_eq!(with_equals, without_equals);
    assert_eq!(with_equals.to_string(), "SUM(A1:A2)+1");
    assert_eq!(parse_formula("  1+2  ").unwrap().to_string(), "1+2");
    assert_eq!(parse("=1+2").span().start, 1);
    assert_eq!("1+2".parse::<Formula>().unwrap().to_string(), "1+2");
}

#[test]
fn function_name_metadata_and_prefixes() {
    assert_eq!(strip_function_prefixes("_xlfn.XLOOKUP"), "XLOOKUP");
    assert_eq!(function_prefix_chain("_xlfn._xlws.FILTER"), "_xlfn._xlws.");
    assert_eq!(
        parse_function_prefixes("_XLFN.xlookup"),
        (vec![FunctionPrefix::Xlfn], "xlookup")
    );
    assert_eq!(
        add_function_prefixes("FILTER", &[FunctionPrefix::Xlfn, FunctionPrefix::Xlws]),
        "_xlfn._xlws.FILTER"
    );
    assert_eq!(
        lookup_function_metadata("_xlfn.XLOOKUP").map(|meta| meta.name),
        Some("XLOOKUP")
    );
    assert_eq!(
        lookup_function_metadata("betainv").map(|meta| meta.name),
        Some("BETA.INV")
    );
    assert_eq!(resolve_function_alias("BINOMDIST"), Some("BINOM.DIST"));
    assert_eq!(canonical_function_base("_xlfn.xlookup"), "XLOOKUP");
    assert!(is_future_function("FILTER"));
    assert!(!is_future_function("SUM"));
    assert!(!is_future_function("STDEVP"));
    assert_eq!(parse("STDEVP(A1:A3)").to_string(), "STDEVP(A1:A3)");
    assert_eq!(
        normalize_function_name("_xlpm.area"),
        "_xlpm.area".to_string()
    );
    assert_eq!(
        normalize_function_name("_xlfn.unknown"),
        "_xlfn.UNKNOWN".to_string()
    );
    assert_eq!(
        parse("_xlfn.XLOOKUP(A1,B1,C1)").to_string(),
        "_xlfn.XLOOKUP(A1,B1,C1)"
    );
    assert_eq!(
        parse("xlookup(A1,B1,C1)").to_string(),
        "_xlfn.XLOOKUP(A1,B1,C1)"
    );
    assert_eq!(
        parse("filter(A1:A3,A1:A3>0)").to_string(),
        "_xlfn._xlws.FILTER(A1:A3,A1:A3>0)"
    );
    assert_eq!(parse("_xlfn.UNKNOWN(1)").to_string(), "_xlfn.UNKNOWN(1)");
    assert_eq!(parse("_xlpm.area(D1,E1)").to_string(), "_xlpm.area(D1,E1)");
}

#[test]
fn r1c1_is_explicitly_rejected_not_misparsed_as_a1() {
    for text in ["R1C1", "RC1", "R1C", "R[1]C[-2]", "RC[-1]", "R1C1:R2C2"] {
        let error = parse_formula(text).unwrap_err();
        assert_eq!(error.kind, ParseErrorKind::UnsupportedR1C1, "{text}");
        assert_eq!(error.span.start, 0, "{text}");
    }
    let error = parse_formula("A1+R1C1").unwrap_err();
    assert_eq!(error.kind, ParseErrorKind::UnsupportedR1C1);
    assert_eq!(error.span.start, 3);
    // Names that merely contain R/C letters or digits stay identifiers.
    assert!(matches!(
        parse_formula("RC").unwrap().expr().kind,
        ExprKind::Name(_)
    ));
    assert!(matches!(
        parse_formula("Rate1").unwrap().expr().kind,
        ExprKind::Name(_)
    ));
    assert!(matches!(
        parse_formula("R1").unwrap().expr().kind,
        ExprKind::CellRef(_)
    ));
}

#[test]
fn out_of_bounds_cell_like_words_fall_back_to_names() {
    for text in ["XFE1", "A1048577", "$XFE$1", "A0"] {
        assert!(matches!(
            parse_formula(text).unwrap().expr().kind,
            ExprKind::Name(_)
        ));
    }
}

#[test]
fn deep_nesting_limits_return_errors_instead_of_stack_overflow() {
    let deep_parens = format!("{}1{}", "(".repeat(300), ")".repeat(300));
    let error = parse_formula(&deep_parens).unwrap_err();
    assert_eq!(error.kind, ParseErrorKind::NestingLimitExceeded);

    let deep_unary = format!("{}1", "-".repeat(500));
    let error = parse_formula(&deep_unary).unwrap_err();
    assert_eq!(error.kind, ParseErrorKind::NestingLimitExceeded);

    let deep_calls = format!("{}1{}", "SUM(".repeat(300), ")".repeat(300));
    let error = parse_formula(&deep_calls).unwrap_err();
    assert_eq!(error.kind, ParseErrorKind::NestingLimitExceeded);

    let limits = Limits {
        max_nesting_depth: 8,
        ..Limits::default()
    };
    let error = parse_formula_with_limits("(((((((((1)))))))))", &limits).unwrap_err();
    assert_eq!(error.kind, ParseErrorKind::NestingLimitExceeded);

    let node_limits = Limits {
        max_ast_nodes: 8,
        ..Limits::default()
    };
    let error = parse_formula_with_limits("1+2+3+4+5+6+7+8", &node_limits).unwrap_err();
    assert_eq!(error.kind, ParseErrorKind::NodeLimitExceeded);

    let array_limits = Limits {
        max_array_elements: 3,
        ..Limits::default()
    };
    let error = parse_formula_with_limits("{1,2,3,4}", &array_limits).unwrap_err();
    assert_eq!(error.kind, ParseErrorKind::ArrayLimitExceeded);
}

#[test]
fn malformed_inputs_report_categories_and_spans() {
    let cases: &[(&str, ParseErrorKind)] = &[
        ("", ParseErrorKind::EmptyFormula),
        ("   ", ParseErrorKind::EmptyFormula),
        ("=", ParseErrorKind::EmptyFormula),
        ("=1+", ParseErrorKind::UnexpectedEof),
        ("=1 2", ParseErrorKind::TrailingTokens),
        ("=A1 2", ParseErrorKind::InvalidReferenceOperand),
        ("=(1,2)", ParseErrorKind::InvalidReferenceOperand),
        ("=1#", ParseErrorKind::InvalidReferenceOperand),
        ("=1.5:2", ParseErrorKind::InvalidReferenceOperand),
        ("=A:1", ParseErrorKind::InvalidReferenceOperand),
        ("=\"a\":\"b\"", ParseErrorKind::InvalidReferenceOperand),
        ("=SUM(1", ParseErrorKind::UnexpectedEof),
        ("=SUM(1,2", ParseErrorKind::UnexpectedEof),
        ("=SUM(1 2)", ParseErrorKind::UnexpectedToken),
        ("=SUM(1))", ParseErrorKind::TrailingTokens),
        ("=(1", ParseErrorKind::ExpectedClosingParen),
        ("=()", ParseErrorKind::UnexpectedToken),
        ("={", ParseErrorKind::ExpectedClosingBrace),
        ("={}", ParseErrorKind::InvalidArrayConstant),
        ("={1,2;3}", ParseErrorKind::InvalidArrayConstant),
        ("={1,,2}", ParseErrorKind::InvalidArrayConstant),
        ("={1,2,}", ParseErrorKind::InvalidArrayConstant),
        ("={1;}", ParseErrorKind::InvalidArrayConstant),
        ("={A1}", ParseErrorKind::InvalidArrayConstant),
        ("=Sheet1!", ParseErrorKind::InvalidReference),
        ("='Sheet1' A1", ParseErrorKind::InvalidReference),
        ("='[Book.xlsx]'!A1", ParseErrorKind::InvalidReference),
        ("=Table1[]", ParseErrorKind::InvalidStructuredReference),
        (
            "=Table1[#Bogus]",
            ParseErrorKind::InvalidStructuredReference,
        ),
        ("=Table1[Col", ParseErrorKind::UnterminatedBracket),
        ("=#1", ParseErrorKind::UnexpectedToken),
        ("=1e9999", ParseErrorKind::InvalidNumber),
        ("=1?2", ParseErrorKind::InvalidCharacter),
        ("=@", ParseErrorKind::UnexpectedEof),
        ("=SUM(1,", ParseErrorKind::UnexpectedEof),
        ("=[Book.xlsx]!A1", ParseErrorKind::InvalidReference),
        ("=1+=", ParseErrorKind::UnexpectedToken),
    ];
    for (text, expected) in cases {
        let error = parse_formula(text).unwrap_err();
        assert_eq!(error.kind, *expected, "formula {text:?} -> {error}");
        assert!(error.span.start <= error.span.end, "formula {text:?}");
        assert!(!error.message().is_empty());
    }

    let error = parse_formula("=1?2").unwrap_err();
    assert_eq!(error.span, Span::new(2, 3));
    let error = parse_formula("=名前+").unwrap_err();
    assert_eq!(error.kind, ParseErrorKind::UnexpectedEof);
    assert_eq!(error.span, Span::new("=名前+".len(), "=名前+".len()));

    let limits = Limits {
        max_formula_bytes: 4,
        ..Limits::default()
    };
    let error = parse_formula_with_limits("=12345", &limits).unwrap_err();
    assert_eq!(error.kind, ParseErrorKind::FormulaTooLong);
    assert_eq!(error.code(), "formula.too_long");
    assert!(!error.to_string().is_empty());
}

#[test]
fn sheet_qualified_ref_error_parses_in_expressions_and_ranges() {
    let mul = parse_formula("='Solar - Utility PV - R&D'!#REF! * 2").unwrap();
    let (op, left, right) = binary_parts(mul.expr());
    assert_eq!(op, BinaryOp::Mul);
    assert!(matches!(&left.kind, ExprKind::Error(ErrorLiteral::Ref)));
    assert_eq!(right.kind, ExprKind::Number(2.0));

    let range = parse_formula("=Sheet1!#REF!:A1").unwrap();
    let (op, left, right) = binary_parts(range.expr());
    assert_eq!(op, BinaryOp::Range);
    assert!(matches!(&left.kind, ExprKind::Error(ErrorLiteral::Ref)));
    assert!(matches!(&right.kind, ExprKind::CellRef(_)));
}
