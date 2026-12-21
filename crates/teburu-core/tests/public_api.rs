//! Integration tests exercising the public `teburu_core` API surface.

use teburu_core::{
    AddressError, CellAddr, CellRef, CellValue, CivilDate, CivilTime, DateError, DateSystem,
    Diagnostic, DiagnosticCategory, DiagnosticLocation, ExcelError, IdDomain, Limits, Revision,
    Severity, SheetId, SheetName, SheetQualifier, WorkbookId, sha256_hex,
};

#[test]
fn identifiers_and_revisions_compose_across_modules() {
    let workbook = WorkbookId::derive(&[b"fixture", b"workbook.xlsx"]);
    let params = SheetId::derive_for_workbook(&workbook, "Parameters");
    let results = SheetId::derive_for_workbook(&workbook, "Results");
    assert_ne!(params, results);
    assert_eq!(params.to_text().len(), 67);
    assert!(params.to_text().starts_with(SheetId::PREFIX));
    assert_eq!(
        SheetId::parse(params.to_text().as_str()).expect("parse sheet id"),
        params
    );
    assert_eq!(IdDomain::Sheet.prefix(), SheetId::PREFIX);

    let mut revision = Revision::ZERO;
    revision = revision.next();
    revision = revision.next();
    assert_eq!(revision, Revision::new(2));
    assert_eq!(
        revision.to_string().parse::<Revision>().expect("parse"),
        revision
    );
}

#[test]
fn addresses_parse_and_format_canonically() {
    let parsed = CellRef::parse_a1("$B$3").expect("cell ref");
    assert_eq!(parsed.addr(), CellAddr::new(3, 2).expect("addr"));
    assert_eq!(parsed.to_string(), "$B$3");

    let sheet = SheetName::new("It's").expect("sheet name");
    assert_eq!(sheet.formula_token(), "'It''s'");
    let sheet = SheetName::new("Sheet1").expect("sheet name");
    let qualifier = SheetQualifier::range_3d(sheet, SheetName::new("Sheet3").expect("sheet"));
    assert_eq!(qualifier.to_string(), "Sheet1:Sheet3");

    let qualified = teburu_core::QualifiedCellRef::parse("'It''s'!$A$1").expect("qualified cell");
    assert_eq!(qualified.to_string(), "'It''s'!$A$1");
    assert_eq!(
        teburu_core::QualifiedRangeRef::parse("Data!A:C")
            .expect("qualified range")
            .to_string(),
        "Data!A:C"
    );
    assert_eq!(
        CellAddr::parse_a1("A0"),
        Err(AddressError::RowOutOfBounds { row: 0 })
    );
    let last_cell = CellAddr::parse_a1("XFD1048576").expect("last cell");
    assert_eq!(last_cell.row(), teburu_core::MAX_ROWS);
    assert_eq!(last_cell.col(), teburu_core::MAX_COLS);
    assert!(SheetName::new("a".repeat(teburu_core::MAX_SHEET_NAME_LEN + 1)).is_err());
}

#[test]
fn values_and_errors_round_trip() {
    let values = [
        CellValue::Empty,
        CellValue::number(-12.5).expect("finite"),
        CellValue::text("hello"),
        CellValue::boolean(true),
        CellValue::error(ExcelError::Spill),
    ];
    assert_eq!(values[1].as_number(), Some(-12.5));
    assert_eq!(values[2].as_text(), Some("hello"));
    assert_eq!(values[3].as_bool(), Some(true));
    assert_eq!(values[4].as_error(), Some(ExcelError::Spill));
    assert!(CellValue::number(f64::NAN).is_err());

    for error in ExcelError::ALL {
        let text = error.to_string();
        assert_eq!(text.parse::<ExcelError>().expect("parse error"), error);
    }
    assert_eq!(ExcelError::GettingData.to_string(), "#GETTING_DATA");
    let alias: teburu_core::ScalarValue = CellValue::boolean(false);
    assert_eq!(alias.as_bool(), Some(false));
}

#[test]
fn dates_handle_both_systems_and_the_1900_bug() {
    let system = DateSystem::Date1900;
    assert_eq!(
        system
            .date_to_serial(CivilDate::new(2000, 1, 1).expect("date"))
            .expect("serial"),
        36_526.0
    );
    assert_eq!(
        system.serial_to_date(60.0),
        Err(DateError::Excel1900LeapDay)
    );
    assert_eq!(
        system.serial_to_date(61.0).expect("march"),
        CivilDate::new(1900, 3, 1).expect("date")
    );
    assert_eq!(
        DateSystem::Date1904
            .serial_to_date(0.0)
            .expect("1904 epoch"),
        CivilDate::new(1904, 1, 1).expect("date")
    );

    let noon = CivilTime::from_hms(12, 0, 0).expect("noon");
    let serial = system
        .date_time_to_serial(CivilDate::new(2024, 2, 29).expect("leap day"), noon)
        .expect("serial");
    assert_eq!(serial, 45_351.5);
    let (date, time) = system.serial_to_date_time(serial).expect("round trip");
    assert_eq!(date, CivilDate::new(2024, 2, 29).expect("leap day"));
    assert_eq!(time, noon);
    assert_eq!(time.to_fraction(), 0.5);
}

#[test]
fn limits_and_diagnostics_are_deterministic() {
    let limits = Limits::default().with_max_cells(100).with_max_xml_depth(32);
    assert_eq!(limits.max_cells, 100);
    assert_eq!(limits.max_xml_depth, 32);
    assert!(limits.validate().is_ok());
    assert!(Limits::default().with_max_xml_depth(0).validate().is_err());

    let location =
        DiagnosticLocation::sheet_cell("Sheet1", CellAddr::parse_a1("C3").expect("cell"));
    let mut diagnostics = [
        Diagnostic::warning(
            "TB-LIMIT-001",
            DiagnosticCategory::Limit,
            "cell limit approaching",
            location.clone(),
        ),
        Diagnostic::error(
            "TB-BINDING-002",
            DiagnosticCategory::Binding,
            "missing input",
            DiagnosticLocation::input("rate"),
        ),
        Diagnostic::error(
            "TB-LIMIT-001",
            DiagnosticCategory::Limit,
            "cell limit exceeded",
            location.clone(),
        )
        .with_related(DiagnosticLocation::sheet_range(
            "Sheet1",
            teburu_core::RangeRef::parse_a1("A1:B2").expect("range"),
        ))
        .with_note("max_cells=100"),
    ];
    diagnostics.sort();
    assert_eq!(diagnostics[0].code, "TB-BINDING-002");
    assert_eq!(diagnostics[0].severity, Severity::Error);
    assert_eq!(diagnostics[1].severity, Severity::Error);
    assert_eq!(diagnostics[2].severity, Severity::Warning);
    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| diagnostic.to_string().contains(&diagnostic.code))
    );
    assert!(diagnostics[1].is_error());
    assert!(!diagnostics[0].is_warning());
}

#[test]
fn sha256_is_reexported_and_matches_known_vector() {
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let mut hasher = teburu_core::Sha256::new();
    hasher.update(b"abc");
    assert_eq!(hasher.finalize_hex(), sha256_hex(b"abc"));
    let raw = teburu_core::sha256(b"abc");
    let mut one_shot = teburu_core::Sha256::new();
    one_shot.update(b"abc");
    assert_eq!(raw, one_shot.finalize());
    assert_eq!(raw.len(), teburu_core::DIGEST_LEN);
}
