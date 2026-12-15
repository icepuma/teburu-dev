//! Canonical printer tests and corpus parse → print → parse properties.

use teburu_formula::{Formula, format_number, parse_formula, print_formula};

#[test]
fn canonical_spacing_parentheses_and_escaping() {
    let cases = [
        ("=  1 + 2 * 3 ", "1+2*3"),
        ("=(1+2)*3", "(1+2)*3"),
        ("=((1+2))*3", "(1+2)*3"),
        ("=1+(2+3)", "1+(2+3)"),
        ("=1+(2*3)", "1+2*3"),
        ("=(1*2)+3", "1*2+3"),
        ("=-(1+2)", "-(1+2)"),
        ("=(-1)^2", "-1^2"),
        ("=-1^2", "-1^2"),
        ("=2^3^2", "2^3^2"),
        ("=2^(3^2)", "2^(3^2)"),
        ("=2^-3", "2^-3"),
        ("=2^(3%)", "2^3%"),
        ("=(2^3)%", "(2^3)%"),
        ("=-(1%)", "-(1%)"),
        ("=(A1,B2)", "(A1,B2)"),
        ("=SUM((A1:A2,C1:C2))", "SUM((A1:A2,C1:C2))"),
        ("=A1 (B1)", "A1 B1"),
        ("=A1:B2 B2:C3", "A1:B2 B2:C3"),
        ("=@A1:A10", "@A1:A10"),
        ("=@(A1:B2)", "@A1:B2"),
        ("=A1#", "A1#"),
        ("=\"a\"\"b\"", "\"a\"\"b\""),
        ("=SUM(1;2)", "SUM(1,2)"),
        ("=SUM(1,,3)", "SUM(1,,3)"),
        ("=SUM(1,)", "SUM(1,)"),
    ];
    for (input, expected) in cases {
        let formula = parse_formula(input).unwrap_or_else(|error| panic!("{input}: {error}"));
        assert_eq!(formula.to_string(), expected, "input {input:?}");
        assert_eq!(print_formula(&formula), expected);
        let reparsed = parse_formula(&formula.to_string()).expect("printed formula parses");
        assert_eq!(reparsed, formula, "roundtrip AST for {input:?}");
    }

    let leading = parse_formula("=1+2").unwrap();
    assert_eq!(leading.raw(), "=1+2");
    assert_eq!(leading.to_string(), "1+2");
    assert_eq!(leading.canonical(), "1+2");
}

#[test]
fn number_canonicalization_roundtrips() {
    let values = [
        0.0,
        1.0,
        0.5,
        0.1,
        123.456,
        1e10,
        1e20,
        1e300,
        1e-10,
        1e-300,
        1.234_567_890_123_456_7e30,
        5e-324,
        f64::MAX,
    ];
    for value in values {
        let text = format_number(value);
        let parsed = parse_formula(&text)
            .unwrap_or_else(|error| panic!("{value:?} formatted {text:?}: {error}"));
        match parsed.expr().kind {
            teburu_formula::ExprKind::Number(roundtripped) => {
                assert_eq!(
                    roundtripped.to_bits(),
                    value.to_bits(),
                    "{value:?} formatted {text:?}"
                );
            }
            ref other => panic!("formatted number parsed as {other:?}"),
        }
    }
    assert_eq!(format_number(1.0), "1");
    assert_eq!(format_number(1e300), "1e300");
    assert_eq!(format_number(f64::NAN), "#NUM!");
}

#[test]
fn sheet_quoting_rules_roundtrip() {
    let cases = [
        ("=Sheet1!A1", "Sheet1!A1"),
        ("='Sheet 1'!A1", "'Sheet 1'!A1"),
        ("='O''Brien'!A1", "'O''Brien'!A1"),
        ("=Sheet1:Sheet3!A1", "Sheet1:Sheet3!A1"),
        ("='Sheet 1:Sheet 3'!A1:B2", "'Sheet 1:Sheet 3'!A1:B2"),
        ("=Συνάρτηση!A1", "Συνάρτηση!A1"),
        ("=[Book.xlsx]Sheet1!A1", "[Book.xlsx]Sheet1!A1"),
        ("='[Book.xlsx]Sheet 1'!A1", "'[Book.xlsx]Sheet 1'!A1"),
        ("='[My Book.xlsx]Sheet1'!A1", "'[My Book.xlsx]Sheet1'!A1"),
        (
            "='[O''Brien.xlsx]Sheet''1'!A1",
            "'[O''Brien.xlsx]Sheet''1'!A1",
        ),
    ];
    for (input, expected) in cases {
        let formula = parse_formula(input).unwrap_or_else(|error| panic!("{input}: {error}"));
        assert_eq!(formula.to_string(), expected);
        assert_eq!(parse_formula(expected).unwrap(), formula);
    }

    for raw in [
        "A1",
        "TRUE",
        "FALSE",
        "ABC1",
        "R1C1",
        "with space",
        "O'Brien",
        "1sheet",
        "RC1",
    ] {
        let escaped = raw.replace('\'', "''");
        let formula = parse_formula(&format!("'{escaped}'!B2")).unwrap();
        let printed = formula.to_string();
        assert_eq!(
            parse_formula(&printed).unwrap(),
            formula,
            "sheet {raw:?} printed {printed:?}"
        );
    }
}

#[test]
fn structured_references_print_canonically_and_roundtrip() {
    let cases = [
        ("=Table1[Col]", "Table1[Col]"),
        ("=Table1[[#Headers],[Col]]", "Table1[[#Headers],[Col]]"),
        ("=Table1[@]", "Table1[@]"),
        ("=[@Col]", "[@Col]"),
        ("=[@Col Name]", "[@[Col Name]]"),
        ("=Table1[@[Col]]", "Table1[@Col]"),
        ("=Table1['#Headers]", "Table1['#Headers]"),
        ("=Table1[Total '] Amount]", "Table1[Total '] Amount]"),
        (
            "=Table1[[#Data],[Col1]:[Col2]]",
            "Table1[[#Data],[Col1]:[Col2]]",
        ),
    ];
    for (input, expected) in cases {
        let formula = parse_formula(input).unwrap();
        assert_eq!(formula.to_string(), expected, "input {input:?}");
        assert_eq!(parse_formula(expected).unwrap(), formula);
    }
}

#[test]
fn function_prefixes_and_unknown_functions_are_stable() {
    let cases = [
        ("=sum(1,2)", "SUM(1,2)"),
        ("=XLOOKUP(A1,B1:B2,C1:C2)", "_xlfn.XLOOKUP(A1,B1:B2,C1:C2)"),
        (
            "=_xlfn.XLOOKUP(A1,B1:B2,C1:C2)",
            "_xlfn.XLOOKUP(A1,B1:B2,C1:C2)",
        ),
        (
            "=FILTER(A1:A3,A1:A3>0)",
            "_xlfn._xlws.FILTER(A1:A3,A1:A3>0)",
        ),
        (
            "=_xlws.FILTER(A1:A3,A1:A3>0)",
            "_xlws.FILTER(A1:A3,A1:A3>0)",
        ),
        ("=_xlfn.CUSTOM(1)", "_xlfn.CUSTOM(1)"),
        ("=_xlfn._xlws.CUSTOM(1)", "_xlfn._xlws.CUSTOM(1)"),
        ("=LAMBDA(x,x+1)(2)", "_xlfn.LAMBDA(x,x+1)(2)"),
        ("=_xlpm.area(D1,E1)", "_xlpm.area(D1,E1)"),
        ("=LOG10(100)", "LOG10(100)"),
    ];
    for (input, expected) in cases {
        let formula = parse_formula(input).unwrap();
        assert_eq!(formula.to_string(), expected);
        let printed = formula.to_string();
        assert_eq!(parse_formula(&printed).unwrap().to_string(), printed);
    }
}

#[test]
fn corpus_parse_print_parse_is_stable() {
    let corpus = include_str!("corpus/formulas.txt");
    let mut count = 0usize;
    for (index, line) in corpus.lines().enumerate() {
        let text = line.trim_end();
        if text.is_empty() {
            continue;
        }
        count += 1;
        let formula = parse_formula(text)
            .unwrap_or_else(|error| panic!("corpus line {} {text:?}: {error}", index + 1));
        let printed = formula.to_string();
        let reparsed = parse_formula(&printed).unwrap_or_else(|error| {
            panic!(
                "corpus line {} {text:?} printed {printed:?}: {error}",
                index + 1
            )
        });
        assert_eq!(
            reparsed,
            formula,
            "AST mismatch for corpus line {} {text:?} -> {printed:?}",
            index + 1
        );
        assert_eq!(
            reparsed.to_string(),
            printed,
            "printer not idempotent for {text:?}"
        );
        assert_eq!(print_formula(&reparsed), printed);
        assert!(!formula.raw().is_empty());
    }
    assert!(count >= 60, "corpus unexpectedly small: {count}");
}

#[test]
fn manually_constructed_formula_inspection_helpers() {
    let formula = Formula::parse("=A1+1").unwrap();
    assert_eq!(formula.span(), formula.expr().span());
    assert!(formula.expr().structurally_eq(formula.root()));
    let cloned = formula.clone();
    assert_eq!(cloned, formula);
    assert_eq!(format!("{}", formula.expr()), "A1+1");
}

#[test]
fn trim_reference_operators_lower_to_canonical_calls() {
    for (input, expected) in [
        ("A1.:.E10", "TRIMRANGE(A1:E10,3,3)"),
        ("SUM(A1:.E10)", "SUM(TRIMRANGE(A1:E10,2,2))"),
        ("'My Sheet'!$A$1.:Z10", "TRIMRANGE('My Sheet'!$A$1:Z10,1,1)"),
        ("A.:.Z", "TRIMRANGE(A:Z,3,3)"),
        ("1.:.9", "TRIMRANGE(1:9,3,3)"),
        ("SUM(.5,foo.bar,1.25)", "SUM(0.5,foo.bar,1.25)"),
    ] {
        let formula = parse_formula(input).unwrap();
        assert_eq!(print_formula(&formula), expected);
        assert_eq!(formula.expr(), parse_formula(expected).unwrap().expr());
    }
    for invalid in ["A1.:.", ".:B1", "A1.:..B1", "A1:.B0:.", "A1.:.2"] {
        assert!(parse_formula(invalid).is_err(), "{invalid}");
    }
}
