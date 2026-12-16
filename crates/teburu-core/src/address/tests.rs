use super::{
    AddressError, CellAddr, CellRef, ColumnRef, MAX_COLS, MAX_ROWS, MAX_SHEET_NAME_LEN,
    QualifiedCellRef, QualifiedRangeRef, RangeRef, RowRef, SheetName, SheetNameError,
    SheetQualifier, column_from_letters, column_to_letters,
};
use std::str::FromStr;

fn addr(a1: &str) -> CellAddr {
    CellAddr::parse_a1(a1).expect("valid test address")
}

fn sheet(name: &str) -> SheetName {
    SheetName::new(name).expect("valid test sheet name")
}

#[test]
fn excel_grid_limits_match_excel() {
    assert_eq!(MAX_ROWS, 1_048_576);
    assert_eq!(MAX_COLS, 16_384);
    assert_eq!(MAX_SHEET_NAME_LEN, 31);
    assert_eq!(column_to_letters(MAX_COLS).expect("XFD"), "XFD");
    assert_eq!(addr("XFD1048576").row(), MAX_ROWS);
    assert_eq!(addr("XFD1048576").col(), MAX_COLS);
}

#[test]
fn cell_addr_validates_bounds() {
    assert_eq!(CellAddr::new(1, 1).expect("A1").to_a1(), "A1");
    assert_eq!(
        CellAddr::new(MAX_ROWS, MAX_COLS)
            .expect("bottom-right")
            .to_a1(),
        "XFD1048576"
    );
    assert_eq!(
        CellAddr::new(0, 1),
        Err(AddressError::RowOutOfBounds { row: 0 })
    );
    assert_eq!(
        CellAddr::new(MAX_ROWS + 1, 1),
        Err(AddressError::RowOutOfBounds { row: MAX_ROWS + 1 })
    );
    assert_eq!(
        CellAddr::new(1, 0),
        Err(AddressError::ColumnOutOfBounds { col: 0 })
    );
    assert_eq!(
        CellAddr::new(1, MAX_COLS + 1),
        Err(AddressError::ColumnOutOfBounds { col: MAX_COLS + 1 })
    );
}

#[test]
fn cell_addr_zero_based_round_trip() {
    let a1 = CellAddr::from_zero_based(0, 0).expect("A1");
    assert_eq!(a1, addr("A1"));
    assert_eq!(a1.to_zero_based(), (0, 0));
    let br = CellAddr::from_zero_based(MAX_ROWS - 1, MAX_COLS - 1).expect("XFD1048576");
    assert_eq!(br.to_zero_based(), (MAX_ROWS - 1, MAX_COLS - 1));
    assert_eq!(
        CellAddr::from_zero_based(MAX_ROWS, 0),
        Err(AddressError::RowOutOfBounds { row: MAX_ROWS + 1 })
    );
    assert_eq!(
        CellAddr::from_zero_based(0, MAX_COLS),
        Err(AddressError::ColumnOutOfBounds { col: MAX_COLS + 1 })
    );
    assert_eq!(
        CellAddr::from_zero_based(u32::MAX, u32::MAX),
        Err(AddressError::RowOutOfBounds { row: u32::MAX })
    );
}

#[test]
fn column_letters_known_values() {
    let cases = [
        (1, "A"),
        (2, "B"),
        (26, "Z"),
        (27, "AA"),
        (28, "AB"),
        (52, "AZ"),
        (53, "BA"),
        (702, "ZZ"),
        (703, "AAA"),
        (16384, "XFD"),
    ];
    for (number, letters) in cases {
        assert_eq!(column_to_letters(number).expect("in range"), letters);
        assert_eq!(column_from_letters(letters).expect("valid"), number);
        assert_eq!(
            column_from_letters(&letters.to_ascii_lowercase()).expect("case-insensitive"),
            number
        );
    }
    assert_eq!(
        column_to_letters(0),
        Err(AddressError::ColumnOutOfBounds { col: 0 })
    );
    assert_eq!(
        column_to_letters(MAX_COLS + 1),
        Err(AddressError::ColumnOutOfBounds { col: MAX_COLS + 1 })
    );
    assert_eq!(
        column_from_letters("XFE"),
        Err(AddressError::ColumnOutOfBounds { col: 16_385 })
    );
    assert_eq!(
        column_from_letters(""),
        Err(AddressError::InvalidColumnReference)
    );
    assert_eq!(
        column_from_letters("A1"),
        Err(AddressError::InvalidColumnReference)
    );
    assert_eq!(
        column_from_letters("ZZZZ"),
        Err(AddressError::ColumnOutOfBounds { col: 18_278 })
    );
    assert_eq!(
        column_from_letters("AAAA"),
        Err(AddressError::ColumnOutOfBounds { col: 18_279 })
    );
    assert_eq!(
        column_from_letters("ZZZZZZZZ"),
        Err(AddressError::ColumnOutOfBounds { col: 18_278 })
    );
}

#[test]
fn every_column_round_trips() {
    for col in 1..=MAX_COLS {
        let letters = column_to_letters(col).expect("valid column");
        assert_eq!(column_from_letters(&letters).expect("round trip"), col);
    }
}

#[test]
fn cell_addr_parse_and_format() {
    assert_eq!(addr("A1").row(), 1);
    assert_eq!(addr("a1").to_a1(), "A1");
    assert_eq!(addr("Z1").col(), 26);
    assert_eq!(addr("AA1").col(), 27);
    assert_eq!(addr("XFD1048576").col(), 16_384);
    assert_eq!(addr("b2").to_a1(), "B2");
    assert_eq!(addr("XFD1048576").to_string(), "XFD1048576");

    for invalid in [
        "", "$A$1", "A", "1", "A0", "A01", "A1048577", "XFE1", "A 1", "A-1",
    ] {
        assert!(
            CellAddr::parse_a1(invalid).is_err(),
            "{invalid:?} should be rejected"
        );
    }
    assert_eq!(
        CellAddr::parse_a1("XFE1"),
        Err(AddressError::ColumnOutOfBounds { col: 16_385 })
    );
    assert_eq!(
        CellAddr::parse_a1("A1048577"),
        Err(AddressError::RowOutOfBounds { row: 1_048_577 })
    );
}

#[test]
fn cell_ref_absolute_flags() {
    let cases = [
        ("A1", false, false),
        ("$A1", true, false),
        ("A$1", false, true),
        ("$A$1", true, true),
        ("a1", false, false),
    ];
    for (text, col_abs, row_abs) in cases {
        let parsed = CellRef::parse_a1(text).expect("valid cell ref");
        assert_eq!(parsed.addr(), addr("A1"));
        assert_eq!(parsed.col_absolute(), col_abs, "col flag for {text}");
        assert_eq!(parsed.row_absolute(), row_abs, "row flag for {text}");
        assert_eq!(parsed.is_absolute(), col_abs && row_abs);
    }

    let base = addr("B3");
    assert_eq!(CellRef::new(base).to_a1(), "B3");
    assert_eq!(CellRef::absolute(base).to_a1(), "$B$3");
    assert_eq!(CellRef::with_absolute(base, true, false).to_a1(), "$B3");
    assert_eq!(CellRef::with_absolute(base, false, true).to_a1(), "B$3");
    assert_eq!(
        CellRef::new(base)
            .with_col_absolute(true)
            .with_row_absolute(true)
            .to_a1(),
        "$B$3"
    );
    assert_eq!(CellRef::from(base), CellRef::new(base));
    assert_eq!(CellRef::parse_a1("$B$3"), Ok(CellRef::absolute(base)));
    assert_eq!(
        CellRef::parse_a1("b$3"),
        Ok(CellRef::with_absolute(base, false, true))
    );

    for invalid in ["", "$", "$$A1", "$A$$1", "A1$", "$1", "A$", "A0", "XFE1"] {
        assert!(
            CellRef::parse_a1(invalid).is_err(),
            "{invalid:?} should be rejected"
        );
    }
}

#[test]
fn column_and_row_refs_parse_and_format() {
    assert_eq!(ColumnRef::parse("A").expect("A").col(), 1);
    assert!(!ColumnRef::parse("A").expect("A").absolute());
    assert_eq!(ColumnRef::parse("$A").expect("$A").to_excel(), "$A");
    assert_eq!(
        ColumnRef::with_absolute(3, true).expect("C").to_string(),
        "$C"
    );
    assert_eq!(
        ColumnRef::new(0),
        Err(AddressError::ColumnOutOfBounds { col: 0 })
    );
    assert_eq!(
        ColumnRef::parse("$"),
        Err(AddressError::InvalidColumnReference)
    );
    assert_eq!(
        ColumnRef::parse("A1"),
        Err(AddressError::InvalidColumnReference)
    );

    assert_eq!(RowRef::parse("3").expect("3").row(), 3);
    assert!(!RowRef::parse("3").expect("3").absolute());
    assert_eq!(RowRef::parse("$3").expect("$3").to_excel(), "$3");
    assert_eq!(
        RowRef::with_absolute(MAX_ROWS, true).expect("max").row(),
        MAX_ROWS
    );
    assert_eq!(RowRef::new(0), Err(AddressError::RowOutOfBounds { row: 0 }));
    assert_eq!(
        RowRef::new(MAX_ROWS + 1),
        Err(AddressError::RowOutOfBounds { row: MAX_ROWS + 1 })
    );
    assert_eq!(RowRef::parse("$"), Err(AddressError::InvalidRowReference));
    assert_eq!(RowRef::parse("01"), Err(AddressError::InvalidRowReference));
    assert_eq!(RowRef::parse("A1"), Err(AddressError::InvalidRowReference));
}

#[test]
fn range_ref_cells_parse_format_and_bounds() {
    let range = RangeRef::parse_a1("A1:B2").expect("range");
    assert_eq!(range.top_left(), addr("A1"));
    assert_eq!(range.bottom_right(), addr("B2"));
    assert_eq!(range.row_count(), 2);
    assert_eq!(range.col_count(), 2);
    assert_eq!(range.cell_count(), 4);
    assert_eq!(range.to_string(), "A1:B2");
    assert!(!range.is_whole_columns());
    assert!(!range.is_whole_rows());
    assert!(range.contains(addr("A1")));
    assert!(range.contains(addr("B2")));
    assert!(!range.contains(addr("C2")));

    let absolute = RangeRef::parse_a1("$A$1:$B$2").expect("absolute range");
    assert_eq!(absolute.to_string(), "$A$1:$B$2");
    assert_eq!(
        absolute,
        RangeRef::cells(CellRef::absolute(addr("A1")), CellRef::absolute(addr("B2")))
            .expect("valid range")
    );

    let single = RangeRef::parse_a1("C3").expect("single");
    assert_eq!(single.to_string(), "C3");
    assert_eq!(single.top_left(), addr("C3"));
    assert_eq!(single.row_count(), 1);
    assert_eq!(single.col_count(), 1);
    assert_eq!(single.cell_count(), 1);
    assert_eq!(
        RangeRef::parse_a1("C3:C3").expect("explicit single"),
        single
    );
    assert_eq!(single.to_string(), "C3");

    let mixed_flags = RangeRef::parse_a1("$A1:B$2").expect("mixed flags");
    assert_eq!(mixed_flags.to_string(), "$A1:B$2");
    assert_eq!(
        RangeRef::parse_a1("a1:b2").expect("lowercase").to_string(),
        "A1:B2"
    );

    assert_eq!(
        RangeRef::parse_a1("B2:A1"),
        Err(AddressError::InvertedRange)
    );
    assert_eq!(
        RangeRef::parse_a1("A2:A1"),
        Err(AddressError::InvertedRange)
    );
    assert_eq!(RangeRef::parse_a1("C:A"), Err(AddressError::InvertedRange));
    assert_eq!(RangeRef::parse_a1("3:1"), Err(AddressError::InvertedRange));
    assert_eq!(RangeRef::parse_a1(""), Err(AddressError::Empty));
    assert_eq!(
        RangeRef::parse_a1("A1:"),
        Err(AddressError::InvalidRangeReference)
    );
    assert_eq!(
        RangeRef::parse_a1("A1:B2:C3"),
        Err(AddressError::InvalidRangeReference)
    );
    assert_eq!(
        RangeRef::parse_a1("A1:B"),
        Err(AddressError::InvalidRangeReference)
    );
    assert_eq!(
        RangeRef::parse_a1("1:A"),
        Err(AddressError::InvalidRangeReference)
    );
    assert_eq!(
        RangeRef::parse_a1("A1:XFE2"),
        Err(AddressError::ColumnOutOfBounds { col: 16_385 })
    );
    assert_eq!(
        RangeRef::parse_a1("A1:A1048577"),
        Err(AddressError::RowOutOfBounds { row: 1_048_577 })
    );
}

#[test]
fn range_ref_whole_columns_and_rows() {
    let cols = RangeRef::parse_a1("A:C").expect("whole columns");
    assert!(cols.is_whole_columns());
    assert!(!cols.is_whole_rows());
    assert_eq!(cols.to_string(), "A:C");
    assert_eq!(cols.top_left(), addr("A1"));
    assert_eq!(cols.bottom_right(), addr("C1048576"));
    assert_eq!(cols.row_count(), MAX_ROWS);
    assert_eq!(cols.col_count(), 3);
    assert_eq!(cols.cell_count(), 3 * u64::from(MAX_ROWS));
    assert!(cols.contains(addr("B500")));
    assert!(!cols.contains(addr("D1")));

    let abs_cols = RangeRef::parse_a1("$A:$C").expect("absolute columns");
    assert_eq!(abs_cols.to_string(), "$A:$C");
    assert_eq!(
        abs_cols,
        RangeRef::whole_columns(
            ColumnRef::with_absolute(1, true).expect("A"),
            ColumnRef::with_absolute(3, true).expect("C")
        )
        .expect("valid")
    );

    let rows = RangeRef::parse_a1("1:3").expect("whole rows");
    assert!(rows.is_whole_rows());
    assert!(!rows.is_whole_columns());
    assert_eq!(rows.to_string(), "1:3");
    assert_eq!(rows.top_left(), addr("A1"));
    assert_eq!(rows.bottom_right(), addr("XFD3"));
    assert_eq!(rows.row_count(), 3);
    assert_eq!(rows.col_count(), MAX_COLS);
    assert_eq!(rows.cell_count(), 3 * u64::from(MAX_COLS));
    assert!(rows.contains(addr("XFD2")));
    assert!(!rows.contains(addr("A4")));

    let abs_rows = RangeRef::parse_a1("$1:$3").expect("absolute rows");
    assert_eq!(abs_rows.to_string(), "$1:$3");
    assert_eq!(
        abs_rows,
        RangeRef::whole_rows(
            RowRef::with_absolute(1, true).expect("1"),
            RowRef::with_absolute(3, true).expect("3")
        )
        .expect("valid")
    );

    assert_eq!(
        RangeRef::parse_a1("A:A").expect("single col").to_string(),
        "A:A"
    );
    assert_eq!(
        RangeRef::parse_a1("1:1").expect("single row").to_string(),
        "1:1"
    );
    assert_eq!(
        RangeRef::parse_a1("XFD:XFD").expect("last col").col_count(),
        1
    );
    assert_eq!(
        RangeRef::parse_a1("XFE:XFE"),
        Err(AddressError::ColumnOutOfBounds { col: 16_385 })
    );
    assert_eq!(
        RangeRef::parse_a1("1:1048577"),
        Err(AddressError::RowOutOfBounds { row: 1_048_577 })
    );

    let from_addrs = RangeRef::from_addrs(addr("B2"), addr("C4")).expect("valid range");
    assert!(from_addrs.contains(addr("C4")));
    assert_eq!(
        RangeRef::from_addrs(addr("C4"), addr("B2")),
        Err(AddressError::InvertedRange)
    );
    assert_eq!(
        RangeRef::whole_columns(ColumnRef::new(3).expect("C"), ColumnRef::new(1).expect("A")),
        Err(AddressError::InvertedRange)
    );
    assert_eq!(
        RangeRef::whole_rows(RowRef::new(3).expect("3"), RowRef::new(1).expect("1")),
        Err(AddressError::InvertedRange)
    );
}

#[test]
fn sheet_name_validation_follows_excel_rules() {
    let max_length_name = "a".repeat(MAX_SHEET_NAME_LEN);
    for valid in [
        "Sheet1",
        "It's",
        "Sales 2024",
        "Hi!",
        "A_B.C",
        "_private",
        max_length_name.as_str(),
    ] {
        assert!(SheetName::new(valid).is_ok(), "{valid:?} should be valid");
    }
    assert_eq!(SheetName::new(""), Err(SheetNameError::Empty));
    assert_eq!(
        SheetName::new("a".repeat(MAX_SHEET_NAME_LEN + 1)),
        Err(SheetNameError::TooLong {
            length: MAX_SHEET_NAME_LEN + 1
        })
    );
    for ch in [':', '\\', '/', '?', '*', '[', ']', '\n', '\t'] {
        let name = format!("bad{ch}name");
        assert_eq!(
            SheetName::new(name),
            Err(SheetNameError::ForbiddenCharacter(ch))
        );
    }
    assert_eq!(
        SheetName::new("'leading"),
        Err(SheetNameError::LeadingOrTrailingApostrophe)
    );
    assert_eq!(
        SheetName::new("trailing'"),
        Err(SheetNameError::LeadingOrTrailingApostrophe)
    );
}

#[test]
fn sheet_name_quoting_and_escaping() {
    let cases = [
        ("Sheet1", false, "Sheet1"),
        ("_hidden", false, "_hidden"),
        ("Sheet.1", false, "Sheet.1"),
        ("Sheet 1", true, "'Sheet 1'"),
        ("It's", true, "'It''s'"),
        ("A1", true, "'A1'"),
        ("TRUE", true, "'TRUE'"),
        ("false", true, "'false'"),
        ("Hi!", true, "'Hi!'"),
        ("Données", true, "'Données'"),
        ("2024", true, "'2024'"),
        ("1Sheet", true, "'1Sheet'"),
    ];
    for (raw, quoted, token) in cases {
        let name = sheet(raw);
        assert_eq!(name.needs_quoting(), quoted, "needs_quoting for {raw:?}");
        assert_eq!(name.formula_token(), token, "formula_token for {raw:?}");
        assert_eq!(name.to_string(), raw);
        assert_eq!(name.as_str(), raw);
        assert_eq!(name.clone().into_string(), raw);
    }
}

#[test]
fn sheet_qualifier_parse_and_display() {
    let (single, rest) = SheetQualifier::parse_prefix("Sheet1!A1").expect("single prefix");
    assert_eq!(single, SheetQualifier::single(sheet("Sheet1")));
    assert!(!single.is_3d());
    assert_eq!(single.start_sheet().as_str(), "Sheet1");
    assert!(single.end_sheet().is_none());
    assert_eq!(rest, "A1");
    assert_eq!(single.to_string(), "Sheet1");

    let (escaped, rest) = SheetQualifier::parse_prefix("'It''s'!$A$1").expect("quoted prefix");
    assert_eq!(escaped.to_string(), "'It''s'");
    assert_eq!(escaped.start_sheet().as_str(), "It's");
    assert_eq!(rest, "$A$1");

    let (three_d, rest) = SheetQualifier::parse_prefix("Sheet1:Sheet3!A1").expect("3d prefix");
    assert_eq!(
        three_d,
        SheetQualifier::range_3d(sheet("Sheet1"), sheet("Sheet3"))
    );
    assert!(three_d.is_3d());
    assert_eq!(three_d.start_sheet().as_str(), "Sheet1");
    assert_eq!(three_d.end_sheet().map(SheetName::as_str), Some("Sheet3"));
    assert_eq!(three_d.to_string(), "Sheet1:Sheet3");
    assert_eq!(rest, "A1");

    let (quoted_3d, rest) = SheetQualifier::parse_prefix("'Jan 1':'Jan 3'!B2").expect("quoted 3d");
    assert_eq!(quoted_3d.to_string(), "'Jan 1':'Jan 3'");
    assert_eq!(rest, "B2");

    let (bang_name, rest) = SheetQualifier::parse_prefix("'Hi!'!A1").expect("bang sheet");
    assert_eq!(bang_name.start_sheet().as_str(), "Hi!");
    assert_eq!(rest, "A1");

    for invalid in [
        "",
        "Sheet1",
        "Sheet1:",
        "'unterminated!A1",
        "My Sheet!A1",
        "A1!B2",
    ] {
        assert!(
            SheetQualifier::parse_prefix(invalid).is_err(),
            "{invalid:?} should fail"
        );
    }
    assert_eq!(
        SheetQualifier::parse_prefix("'bad[name'!A1"),
        Err(AddressError::InvalidSheetName(
            SheetNameError::ForbiddenCharacter('[')
        ))
    );
}

#[test]
fn qualified_cell_ref_parse_format_round_trip() {
    let cases = [
        ("Sheet1!A1", "Sheet1!A1"),
        ("Sheet1!$A$1", "Sheet1!$A$1"),
        ("'It''s'!$A$1", "'It''s'!$A$1"),
        ("'A1'!B2", "'A1'!B2"),
        ("'Sales 2024'!C3", "'Sales 2024'!C3"),
        ("'Hi!'!D4", "'Hi!'!D4"),
        ("Sheet_1!a1", "Sheet_1!A1"),
        ("Sheet.1!$b3", "Sheet.1!$B3"),
        ("Sheet1:Sheet3!A1", "Sheet1:Sheet3!A1"),
        ("'Jan 1':'Jan 3'!$A$1", "'Jan 1':'Jan 3'!$A$1"),
    ];
    for (input, canonical) in cases {
        let parsed = QualifiedCellRef::parse(input).expect("valid qualified cell");
        assert_eq!(parsed.to_string(), canonical, "format {input}");
        assert_eq!(
            QualifiedCellRef::parse(&parsed.to_string()).expect("round trip"),
            parsed
        );
        assert_eq!(QualifiedCellRef::from_str(input).expect("FromStr"), parsed);
    }

    let sheet1 = sheet("Sheet1");
    let manual = QualifiedCellRef::new(sheet1.clone(), CellRef::absolute(addr("A1")));
    assert_eq!(manual.to_string(), "Sheet1!$A$1");
    let three_d = QualifiedCellRef::three_d(sheet1, sheet("Sheet3"), CellRef::new(addr("B2")));
    assert_eq!(three_d.to_string(), "Sheet1:Sheet3!B2");
    assert_eq!(three_d.sheet().start_sheet().as_str(), "Sheet1");
    assert_eq!(three_d.cell(), CellRef::new(addr("B2")));
    let explicit = QualifiedCellRef::with_qualifier(
        SheetQualifier::single(sheet("Data")),
        CellRef::new(addr("A1")),
    );
    assert_eq!(explicit.to_string(), "Data!A1");

    for invalid in [
        "Sheet1!",
        "!A1",
        "Sheet1!A0",
        "Sheet1!XFE1",
        "Sheet1!A1:B2",
        "My Sheet!A1",
        "A1!B2",
        "'It's'!A1",
        "Sheet1!$A$",
        "Sheet1:A1",
    ] {
        assert!(
            QualifiedCellRef::parse(invalid).is_err(),
            "{invalid:?} should fail"
        );
    }
    assert_eq!(
        QualifiedCellRef::parse("A1!B2"),
        Err(AddressError::UnquotedSheetName)
    );
}

#[test]
fn qualified_range_ref_parse_format_round_trip() {
    let cases = [
        ("Sheet1!A1:B2", "Sheet1!A1:B2"),
        ("Sheet1!$A$1:$B$2", "Sheet1!$A$1:$B$2"),
        ("'It''s'!$A$1:$B$2", "'It''s'!$A$1:$B$2"),
        ("'Sales 2024'!A1", "'Sales 2024'!A1"),
        ("Sheet2!A:C", "Sheet2!A:C"),
        ("Sheet2!$A:$C", "Sheet2!$A:$C"),
        ("'Data 2024'!1:3", "'Data 2024'!1:3"),
        ("'Data 2024'!$1:$3", "'Data 2024'!$1:$3"),
        ("Sheet1:Sheet3!A1:B2", "Sheet1:Sheet3!A1:B2"),
        ("'Jan 1':'Jan 3'!A1", "'Jan 1':'Jan 3'!A1"),
        ("Sheet1!a1:b2", "Sheet1!A1:B2"),
    ];
    for (input, canonical) in cases {
        let parsed = QualifiedRangeRef::parse(input).expect("valid qualified range");
        assert_eq!(parsed.to_string(), canonical, "format {input}");
        assert_eq!(
            QualifiedRangeRef::parse(&parsed.to_string()).expect("round trip"),
            parsed
        );
        assert_eq!(QualifiedRangeRef::from_str(input).expect("FromStr"), parsed);
    }

    let manual =
        QualifiedRangeRef::new(sheet("Sheet1"), RangeRef::parse_a1("A1:B2").expect("range"));
    assert_eq!(manual.range().to_string(), "A1:B2");
    assert_eq!(manual.sheet().start_sheet().as_str(), "Sheet1");
    let three_d = QualifiedRangeRef::three_d(
        sheet("Jan 1"),
        sheet("Jan 3"),
        RangeRef::parse_a1("$A$1:$A$5").expect("range"),
    );
    assert_eq!(three_d.to_string(), "'Jan 1':'Jan 3'!$A$1:$A$5");

    for invalid in [
        "Sheet1!",
        "!A1:B2",
        "Sheet1!B2:A1",
        "Sheet1!A1:B2:C3",
        "My Sheet!A1:B2",
        "Sheet1!XFE1:XFE2",
    ] {
        assert!(
            QualifiedRangeRef::parse(invalid).is_err(),
            "{invalid:?} should fail"
        );
    }
}

#[test]
fn property_round_trips_for_generated_references() {
    // Deterministic pseudo-random generation of addresses, flags, and ranges.
    let mut seed: u64 = 0x1234_5678_9abc_def0;
    let mut next = || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 16) as u32
    };
    let names = [
        sheet("Sheet1"),
        sheet("Sales 2024"),
        sheet("It's"),
        sheet("A1"),
        sheet("Données"),
    ];
    for index in 0..200u32 {
        let row1 = 1 + next() % MAX_ROWS;
        let row2 = 1 + next() % MAX_ROWS;
        let col1 = 1 + next() % MAX_COLS;
        let col2 = 1 + next() % MAX_COLS;
        let start = CellAddr::new(row1.min(row2), col1.min(col2)).expect("in bounds");
        let end = CellAddr::new(row1.max(row2), col1.max(col2)).expect("in bounds");
        let col_abs1 = next() % 2 == 0;
        let row_abs1 = next() % 2 == 0;
        let col_abs2 = next() % 2 == 0;
        let row_abs2 = next() % 2 == 0;
        let cell_start = CellRef::with_absolute(start, col_abs1, row_abs1);
        let cell_end = CellRef::with_absolute(end, col_abs2, row_abs2);
        let range = RangeRef::cells(cell_start, cell_end).expect("ascending");
        let text = range.to_string();
        assert_eq!(
            RangeRef::parse_a1(&text).expect("parse range"),
            range,
            "text {text}"
        );

        let name = names[(index as usize) % names.len()].clone();
        let qualified = QualifiedRangeRef::new(name.clone(), range);
        let qualified_text = qualified.to_string();
        assert_eq!(
            QualifiedRangeRef::parse(&qualified_text).expect("parse qualified"),
            qualified,
            "text {qualified_text}"
        );

        let cell = QualifiedCellRef::new(name, cell_start);
        let cell_text = cell.to_string();
        assert_eq!(
            QualifiedCellRef::parse(&cell_text).expect("parse qualified cell"),
            cell,
            "text {cell_text}"
        );

        // Whole rows/columns too.
        let row_lo = 1 + next() % MAX_ROWS;
        let row_hi = row_lo + next() % (MAX_ROWS - row_lo + 1);
        let rows = RangeRef::whole_rows(
            RowRef::with_absolute(row_lo, next() % 2 == 0).expect("row"),
            RowRef::with_absolute(row_hi, next() % 2 == 0).expect("row"),
        )
        .expect("ordered rows");
        let rows_text = rows.to_string();
        assert_eq!(RangeRef::parse_a1(&rows_text).expect("rows"), rows);

        let col_lo = 1 + next() % MAX_COLS;
        let col_hi = col_lo + next() % (MAX_COLS - col_lo + 1);
        let cols = RangeRef::whole_columns(
            ColumnRef::with_absolute(col_lo, next() % 2 == 0).expect("col"),
            ColumnRef::with_absolute(col_hi, next() % 2 == 0).expect("col"),
        )
        .expect("ordered cols");
        let cols_text = cols.to_string();
        assert_eq!(RangeRef::parse_a1(&cols_text).expect("cols"), cols);
    }
}

#[test]
fn error_display_is_informative() {
    assert!(
        AddressError::RowOutOfBounds { row: 0 }
            .to_string()
            .contains("1..=1048576")
    );
    assert!(
        AddressError::ColumnOutOfBounds { col: 0 }
            .to_string()
            .contains("1..=16384")
    );
    assert!(
        AddressError::InvertedRange
            .to_string()
            .contains("ascending")
    );
    assert!(
        SheetNameError::TooLong { length: 40 }
            .to_string()
            .contains("31")
    );
    assert!(
        SheetNameError::ForbiddenCharacter('[')
            .to_string()
            .contains('[')
    );
    assert!(
        AddressError::from(SheetNameError::Empty)
            .to_string()
            .contains("empty")
    );
}

#[test]
fn parse_traits_preserve_absolute_markers_and_report_overflow() {
    assert_eq!(
        "XFD1048576".parse::<CellAddr>().unwrap(),
        addr("XFD1048576")
    );
    assert_eq!("$A1".parse::<CellRef>().unwrap().to_string(), "$A1");
    assert_eq!("$AB".parse::<ColumnRef>().unwrap().to_string(), "$AB");
    assert_eq!("42".parse::<RowRef>().unwrap().to_string(), "42");
    assert_eq!(
        "A1:$B$3".parse::<RangeRef>().unwrap().to_string(),
        "A1:$B$3"
    );
    assert_eq!(
        "'Tax rate'!A1"
            .parse::<QualifiedCellRef>()
            .unwrap()
            .to_string(),
        "'Tax rate'!A1"
    );
    assert_eq!(
        "Data!A1:B2"
            .parse::<QualifiedRangeRef>()
            .unwrap()
            .to_string(),
        "Data!A1:B2"
    );
    assert_eq!("".parse::<ColumnRef>(), Err(AddressError::Empty));
    assert_eq!("".parse::<RowRef>(), Err(AddressError::Empty));
    for error in [
        "A4294967296".parse::<CellAddr>().unwrap_err(),
        "$A$4294967296".parse::<CellRef>().unwrap_err(),
        "4294967296".parse::<RowRef>().unwrap_err(),
    ] {
        assert_eq!(error, AddressError::NumericOverflow);
        assert!(error.to_string().contains("u32"));
    }
}
