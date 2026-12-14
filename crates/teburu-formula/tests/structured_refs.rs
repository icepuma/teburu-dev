//! Structured-reference parser and printer tests.

use teburu_formula::{
    ExprKind, ParseErrorKind, Span, StructuredColumn, StructuredCompoundItem, StructuredKeyword,
    StructuredReference, StructuredSpecifier, parse_formula, parse_structured_reference,
};

fn parse(text: &str) -> StructuredReference {
    parse_structured_reference(text).unwrap_or_else(|error| panic!("{text:?} failed: {error}"))
}

fn assert_roundtrip(reference: &StructuredReference) {
    let printed = reference.to_formula_text();
    let reparsed = parse(&printed);
    assert_eq!(&reparsed, reference, "printed {printed:?}");
    assert_eq!(reparsed.to_formula_text(), printed);
}

#[test]
fn simple_and_this_row_specifiers() {
    let simple = parse("Table1[Col]");
    assert_eq!(simple.table.as_deref(), Some("Table1"));
    assert_eq!(
        simple.specifier,
        StructuredSpecifier::Column(StructuredColumn::new("Col"))
    );
    assert_eq!(simple.to_formula_text(), "Table1[Col]");
    assert_roundtrip(&simple);

    let spaced = parse("Table1[Col One]");
    assert_eq!(
        spaced.specifier,
        StructuredSpecifier::Column(StructuredColumn::new("Col One"))
    );
    assert_roundtrip(&spaced);

    let this_row = parse("[@Col]");
    assert_eq!(this_row.table, None);
    assert_eq!(
        this_row.specifier,
        StructuredSpecifier::ThisRow(Some(StructuredColumn::new("Col")))
    );
    assert_roundtrip(&this_row);

    let this_row_space = parse("[@Col Name]");
    assert_eq!(this_row_space.to_formula_text(), "[@[Col Name]]");
    assert_roundtrip(&this_row_space);

    let this_row_double = parse("[@[Col Name]]");
    assert_eq!(this_row_double, this_row_space);

    let this_row_all = parse("Table1[@]");
    assert_eq!(this_row_all.specifier, StructuredSpecifier::ThisRow(None));
    assert_roundtrip(&this_row_all);
}

#[test]
fn keyword_specifiers_and_compound_specifiers() {
    for (text, keyword) in [
        ("[#All]", StructuredKeyword::All),
        ("[#Data]", StructuredKeyword::Data),
        ("[#Headers]", StructuredKeyword::Headers),
        ("[#Totals]", StructuredKeyword::Totals),
        ("[#This Row]", StructuredKeyword::ThisRow),
        ("[#ThisRow]", StructuredKeyword::ThisRow),
    ] {
        let reference = parse(text);
        assert_eq!(reference.specifier, StructuredSpecifier::Keyword(keyword));
        assert_roundtrip(&reference);
    }

    let headers_col = parse("Table1[[#Headers],[Col]]");
    assert_eq!(
        headers_col.specifier,
        StructuredSpecifier::Compound(vec![
            StructuredCompoundItem::Keyword(StructuredKeyword::Headers),
            StructuredCompoundItem::Column(StructuredColumn::new("Col")),
        ])
    );
    assert_eq!(headers_col.to_formula_text(), "Table1[[#Headers],[Col]]");
    assert_roundtrip(&headers_col);

    let this_row_col = parse("Table1[[#This Row],[Col]]");
    assert_eq!(
        this_row_col.specifier,
        StructuredSpecifier::Compound(vec![
            StructuredCompoundItem::Keyword(StructuredKeyword::ThisRow),
            StructuredCompoundItem::Column(StructuredColumn::new("Col")),
        ])
    );
    assert_roundtrip(&this_row_col);

    let column_range = parse("Table1[[#Data],[Col1]:[Col2]]");
    assert_eq!(
        column_range.specifier,
        StructuredSpecifier::Compound(vec![
            StructuredCompoundItem::Keyword(StructuredKeyword::Data),
            StructuredCompoundItem::ColumnRange {
                start: StructuredColumn::new("Col1"),
                end: StructuredColumn::new("Col2"),
            },
        ])
    );
    assert_roundtrip(&column_range);

    let this_row_range = parse("Table1[[#This Row],[Col1]:[Col2]]");
    assert_eq!(
        this_row_range.specifier,
        StructuredSpecifier::Compound(vec![
            StructuredCompoundItem::Keyword(StructuredKeyword::ThisRow),
            StructuredCompoundItem::ColumnRange {
                start: StructuredColumn::new("Col1"),
                end: StructuredColumn::new("Col2"),
            },
        ])
    );
    assert_roundtrip(&this_row_range);

    let multi = parse("Table1[[#Headers],[#Data],[Col]]");
    assert_eq!(
        multi.specifier,
        StructuredSpecifier::Compound(vec![
            StructuredCompoundItem::Keyword(StructuredKeyword::Headers),
            StructuredCompoundItem::Keyword(StructuredKeyword::Data),
            StructuredCompoundItem::Column(StructuredColumn::new("Col")),
        ])
    );
    assert_roundtrip(&multi);

    let single_bracketed = parse("Table1[[Col]]");
    assert_eq!(
        single_bracketed.specifier,
        StructuredSpecifier::Compound(vec![StructuredCompoundItem::Column(StructuredColumn::new(
            "Col"
        ))])
    );
    assert_roundtrip(&single_bracketed);
}

#[test]
fn escaped_column_names_roundtrip() {
    let cases = [
        "Table1[Total '] Amount]",
        "Table1['#Headers]",
        "Table1[Col '' Name]",
        "Table1['@Col]",
        "Table1['[Col']] ",
    ];
    for raw in cases {
        let trimmed = raw.trim();
        let parsed = parse(trimmed);
        let printed = parsed.to_formula_text();
        let reparsed = parse(&printed);
        assert_eq!(reparsed, parsed, "raw {trimmed:?} printed {printed:?}");
    }

    let bracket_name = parse("Table1[Total '] Amount]");
    assert_eq!(
        bracket_name.specifier,
        StructuredSpecifier::Column(StructuredColumn::new("Total ] Amount"))
    );
    assert_eq!(bracket_name.to_formula_text(), "Table1[Total '] Amount]");

    let hash_name = parse("Table1['#Headers]");
    assert_eq!(
        hash_name.specifier,
        StructuredSpecifier::Column(StructuredColumn::new("#Headers"))
    );
    assert_eq!(hash_name.to_formula_text(), "Table1['#Headers]");

    let apostrophe = parse("Table1[Col '' Name]");
    assert_eq!(
        apostrophe.specifier,
        StructuredSpecifier::Column(StructuredColumn::new("Col ' Name"))
    );
    assert_roundtrip(&apostrophe);

    let nested = parse("Table1[[#Headers],[Col '] Name]]");
    assert_eq!(
        nested.specifier,
        StructuredSpecifier::Compound(vec![
            StructuredCompoundItem::Keyword(StructuredKeyword::Headers),
            StructuredCompoundItem::Column(StructuredColumn::new("Col ] Name")),
        ])
    );
    assert_eq!(nested.to_formula_text(), "Table1[[#Headers],[Col '] Name]]");
}

#[test]
fn structured_references_in_formulas() {
    let formula = parse_formula("=SUM(Table1[[#Headers],[Col]])").unwrap();
    let printed = formula.to_string();
    assert_eq!(printed, "SUM(Table1[[#Headers],[Col]])");
    match &formula.expr().kind {
        ExprKind::Call { args, .. } => {
            assert!(matches!(args[0].kind, ExprKind::StructuredRef(_)));
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn malformed_structured_references_return_spanned_errors() {
    let cases = [
        ("", ParseErrorKind::InvalidStructuredReference),
        ("   ", ParseErrorKind::InvalidStructuredReference),
        ("Table1", ParseErrorKind::InvalidStructuredReference),
        ("Table1[]", ParseErrorKind::InvalidStructuredReference),
        ("Table1[#Bogus]", ParseErrorKind::InvalidStructuredReference),
        (
            "Table1[[#Headers],]",
            ParseErrorKind::InvalidStructuredReference,
        ),
        (
            "Table1[[#Bogus],[Col]]",
            ParseErrorKind::InvalidStructuredReference,
        ),
        ("My Table[Col]", ParseErrorKind::InvalidStructuredReference),
        ("Table1[Col", ParseErrorKind::UnterminatedBracket),
        (
            "Table1[[#Headers],[Col]",
            ParseErrorKind::UnterminatedBracket,
        ),
        (
            "Table1[Col] trailing",
            ParseErrorKind::InvalidStructuredReference,
        ),
        ("Table1[Col]]", ParseErrorKind::InvalidStructuredReference),
        (
            "Table1[[#Headers],5]",
            ParseErrorKind::InvalidStructuredReference,
        ),
        (
            "Table1[#Headers]:[Col]",
            ParseErrorKind::InvalidStructuredReference,
        ),
    ];
    for (text, expected) in cases {
        let error = parse_structured_reference(text).unwrap_err();
        assert_eq!(error.kind, expected, "text {text:?} -> {error}");
        assert!(error.span.start <= error.span.end);
    }

    let error = parse_structured_reference("  Table1[#Bogus]").unwrap_err();
    assert_eq!(error.kind, ParseErrorKind::InvalidStructuredReference);
    assert_eq!(error.span, Span::new(9, 15));

    let error = parse_formula("=Table1[#Bogus]").unwrap_err();
    assert_eq!(error.kind, ParseErrorKind::InvalidStructuredReference);
    assert_eq!(error.span, Span::new(8, 14));
}
