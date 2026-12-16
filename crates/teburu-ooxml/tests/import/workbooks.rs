use super::*;

#[test]
fn imports_workbook_document_with_capabilities_fidelity_and_f0() {
    let sheet_rels = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/table" Target="../tables/table1.xml"/>
</Relationships>"#;
    let table = r#"<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="1" name="DataTable" ref="A1:B2"><tableColumns count="2"><tableColumn id="1" name="A"/><tableColumn id="2" name="B"/></tableColumns></table>"#;
    let external = r#"<externalLink xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><externalBook r:id="rId1"><sheetNames><sheetName val="Ext"/></sheetNames></externalBook></externalLink>"#;
    let external_rels = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/externalLinkPath" Target="ext.xlsx" TargetMode="External"/>
</Relationships>"#;
    let workbook = r#"
<sheets>
<sheet name="Data" sheetId="1" r:id="rId1"/>
<sheet name="Hidden" sheetId="2" state="hidden" r:id="rId2"/>
<sheet name="Chart" sheetId="3" r:id="rId3"/>
</sheets>
<externalReferences><externalReference r:id="rId4"/></externalReferences>
<definedNames><definedName name="Rate">Data!$A$1</definedName></definedNames>"#;
    let bytes = build_xlsx(
        workbook,
        &[
            ("rId1", "worksheet", "worksheets/sheet1.xml"),
            ("rId2", "worksheet", "worksheets/sheet2.xml"),
            ("rId3", "chartsheet", "chartsheets/sheet1.xml"),
            ("rId4", "externalLink", "externalLinks/externalLink1.xml"),
        ],
        &[
            (
                "xl/worksheets/sheet1.xml",
                r#"<sheetData><row r="1"><c r="A1"><v>1</v></c><c r="B1"><f>A1+1</f><v>2</v></c></row></sheetData>"#,
            ),
            ("xl/worksheets/sheet2.xml", "<sheetData/>"),
            ("xl/chartsheets/sheet1.xml", "<chartsheet/>"),
            ("xl/worksheets/_rels/sheet1.xml.rels", sheet_rels),
            ("xl/tables/table1.xml", table),
            ("xl/externalLinks/externalLink1.xml", external),
            (
                "xl/externalLinks/_rels/externalLink1.xml.rels",
                external_rels,
            ),
            ("xl/charts/chart1.xml", "<chart/>"),
            ("custom/opaque.dat", "opaque"),
        ],
        &[
            ("/xl/worksheets/sheet1.xml", WORKSHEET_CT),
            ("/xl/worksheets/sheet2.xml", WORKSHEET_CT),
            ("/xl/chartsheets/sheet1.xml", CHART_SHEET_CT),
            ("/xl/tables/table1.xml", TABLE_CT),
            ("/xl/externalLinks/externalLink1.xml", EXTERNAL_LINK_CT),
            ("/xl/charts/chart1.xml", CHART_PART_CT),
        ],
    );
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    let document = import_document(&package, &Limits::default()).expect("document");
    assert_eq!(document.workbook(), &workbook);
    assert_eq!(document.package(), package.package());
    assert!(document.is_f0_eligible());
    assert_eq!(
        document.emission_readiness(),
        teburu_core::EmissionReadiness::PassThrough
    );
    assert_eq!(
        document.package().original_archive(),
        Some(bytes.as_slice())
    );
    assert_eq!(package.emit_original(), Some(bytes.as_slice()));

    let capabilities = document.capabilities();
    assert!(capabilities.has_tables);
    assert!(capabilities.has_external_links);
    assert!(capabilities.has_defined_names);
    assert!(capabilities.has_hidden_sheets);
    assert!(capabilities.has_non_worksheet_sheets);
    let fidelity = document.fidelity();
    assert!(fidelity.opaque_features().iter().any(|f| f == "charts"));
    assert!(
        fidelity
            .opaque_features()
            .iter()
            .any(|f| f == "external_link_cached_data")
    );
    assert!(
        fidelity
            .opaque_features()
            .iter()
            .any(|f| f == "opaque_part:custom/opaque.dat")
    );
    assert!(!fidelity.blocks_edits());
    assert!(
        fidelity
            .notes()
            .iter()
            .any(|note| note.contains("never followed"))
    );

    let consumed = package
        .clone()
        .into_document(&Limits::default())
        .expect("into");
    assert_eq!(consumed, document);
    assert!(consumed.is_f0_eligible());
}

#[test]
fn document_releases_worksheet_until_raw_access_or_edit() {
    const PATH: &str = "xl/worksheets/sheet1.xml";
    let limits = Limits::default();
    let bytes = single_sheet_xlsx(
        r#"<sheetData><!--preserve--><row r="1"><c r="A1"><v>1</v></c></row></sheetData>"#,
    );
    let source = read_package(&bytes, &limits).expect("package");
    let original = source.package().part_by_name(PATH).expect("source");
    let document = import_document(&source, &limits).expect("document");
    let part = document.package().part_by_name(PATH).expect("worksheet");
    assert!(original.is_payload_resident());
    assert!(!part.is_payload_resident());
    assert_eq!(part.payload_len(), original.payload_len());
    let output = teburu_ooxml::emit_document_with_default_options(&document, &limits).expect("F0");
    assert_eq!(output.bytes, bytes);
    assert!(!part.is_payload_resident());

    let mut edited = document.clone();
    let id = edited.workbook().sheets()[0].id().clone();
    edited
        .apply_edit(teburu_core::DocumentEdit::set_value(
            id,
            a1("A1"),
            CellValue::Number(42.0),
        ))
        .expect("edit");
    let result = teburu_ooxml::emit_document_with_default_options(&edited, &limits).expect("F1");
    let reloaded = read_package(&result.bytes, &limits).expect("round trip");
    let xml = reloaded
        .package()
        .part_by_name(PATH)
        .expect("worksheet")
        .payload();
    assert!(
        std::str::from_utf8(xml)
            .expect("xml")
            .contains("<!--preserve-->")
    );
    let workbook = import_workbook(&reloaded, &limits).expect("model");
    assert_eq!(
        workbook.sheets()[0]
            .cell(a1("A1"))
            .and_then(teburu_core::Cell::value),
        Some(&CellValue::Number(42.0))
    );
    assert!(!part.is_payload_resident());
    assert_eq!(part.payload(), original.payload());
    assert!(part.is_payload_resident());
    assert!(document.is_f0_eligible());
}

#[test]
fn replacement_worksheet_is_never_reloaded_from_original_archive() {
    const PATH: &str = "xl/worksheets/sheet1.xml";
    let mut package = read_sheet_package("<sheetData/>");
    let updated =
        read_sheet_package(r#"<sheetData><row r="1"><c r="A1"><v>7</v></c></row></sheetData>"#);
    let bytes = updated
        .package()
        .part_by_name(PATH)
        .expect("worksheet")
        .payload();
    package.replace_part_payload(PATH, bytes).expect("replace");
    let doc = package.into_document(&Limits::default()).expect("document");
    let part = doc.package().part_by_name(PATH).expect("worksheet");
    assert!(part.is_payload_resident());
    assert_eq!(part.payload(), bytes);
    assert!(!doc.is_f0_eligible());
}

#[test]
fn imported_document_accepts_edits_and_signatures_block_edits() {
    let bytes =
        single_sheet_xlsx(r#"<sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData>"#);
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let mut document = package
        .clone()
        .into_document(&Limits::default())
        .expect("document");
    assert!(document.is_f0_eligible());
    let sheet_id = document
        .workbook()
        .sheets()
        .first()
        .expect("sheet")
        .id()
        .clone();
    let outcome = document
        .apply_edit(teburu_core::DocumentEdit::set_value(
            sheet_id,
            a1("B1"),
            CellValue::number(9.0).expect("finite"),
        ))
        .expect("edit");
    assert_eq!(outcome, EditOutcome::Applied);
    assert!(!document.is_f0_eligible());
    assert_eq!(document.revision().get(), 1);

    let signed_bytes = build_xlsx(
        r#"<sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets>"#,
        &[("rId1", "worksheet", "worksheets/sheet1.xml")],
        &[
            ("xl/worksheets/sheet1.xml", "<sheetData/>"),
            ("_xmlsignatures/sig1.xml", "<Signature/>"),
        ],
        &[
            ("/xl/worksheets/sheet1.xml", WORKSHEET_CT),
            (
                "/_xmlsignatures/sig1.xml",
                "application/vnd.openxmlformats-package.digital-signature-xmlsignature+xml",
            ),
        ],
    );
    let signed_package = read_package(&signed_bytes, &Limits::default()).expect("package");
    let mut signed_document = import_document(&signed_package, &Limits::default()).expect("doc");
    assert!(signed_document.is_f0_eligible());
    assert!(signed_document.fidelity().blocks_edits());
    let signed_sheet = signed_document
        .workbook()
        .sheets()
        .first()
        .expect("sheet")
        .id()
        .clone();
    let error = signed_document
        .apply_edit(teburu_core::DocumentEdit::set_value(
            signed_sheet,
            a1("A1"),
            CellValue::number(1.0).expect("finite"),
        ))
        .expect_err("blocked");
    assert!(matches!(error, DocumentError::UnsupportedEdit { .. }));
}

#[test]
fn imports_synthetic_xlsm_and_preserves_vba_project() {
    let vba = "FAKE-VBA-PROJECT-BYTES";
    let workbook = r#"<sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets>"#;
    let bytes = build_xlsx_with_kind(
        CONTENT_TYPE_WORKBOOK_XLSM,
        MAIN_NS,
        MAIN_REL_PREFIX,
        workbook,
        &[("rId1", "worksheet", "worksheets/sheet1.xml")],
        &[
            ("xl/worksheets/sheet1.xml", "<sheetData/>"),
            ("xl/vbaProject.bin", vba),
        ],
        &[
            ("/xl/worksheets/sheet1.xml", WORKSHEET_CT),
            ("/xl/vbaProject.bin", "application/vnd.ms-office.vbaProject"),
        ],
    );
    let package = read_package(&bytes, &Limits::default()).expect("package");
    assert_eq!(package.vba_project().expect("vba").bytes(), vba.as_bytes());
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(workbook.sheets().len(), 1);
    let document = import_document(&package, &Limits::default()).expect("document");
    assert!(document.capabilities().has_vba_project);
    assert!(
        document
            .fidelity()
            .opaque_features()
            .iter()
            .any(|feature| feature == "vba_project")
    );
    assert!(document.is_f0_eligible());
    assert_eq!(package.emit().expect("emit"), bytes);
    assert_eq!(package.vba_project().expect("vba").bytes(), vba.as_bytes());
}

#[test]
fn rejects_invalid_limits_on_import() {
    let bytes = single_sheet_xlsx("<sheetData/>");
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let invalid_depth = Limits::default().with_max_xml_depth(0);
    assert_eq!(
        import_workbook(&package, &invalid_depth),
        Err(OoxmlError::InvalidLimits {
            field: "max_xml_depth"
        })
    );
    let invalid_cells = Limits::default().with_max_cells(0);
    assert_eq!(
        import_workbook(&package, &invalid_cells),
        Err(OoxmlError::InvalidLimits { field: "max_cells" })
    );
    let small_entry = Limits::default().with_max_entry_bytes(1);
    assert!(matches!(
        import_workbook(&package, &small_entry),
        Err(OoxmlError::PartTooLarge { limit: 1, .. })
    ));
    let small_archive = Limits::default().with_max_archive_bytes(1);
    assert!(matches!(
        import_workbook(&package, &small_archive),
        Err(OoxmlError::ArchiveTooLarge { limit: 1, .. })
    ));
    let few_entries = Limits::default().with_max_archive_entries(1);
    assert!(matches!(
        import_workbook(&package, &few_entries),
        Err(OoxmlError::TooManyEntries { limit: 1, .. })
    ));
}

#[test]
fn import_is_deterministic_and_does_not_mutate_package() {
    let shared = r#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><si><t>alpha</t></si></sst>"#;
    let sheet = r#"<sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="str"><f>A1&amp;"x"</f><v>alphax</v></c></row></sheetData>"#;
    let package = read_shared_strings_package(shared, sheet);
    let bytes = package.emit().expect("F0");
    let before: Vec<(String, Vec<u8>)> = package
        .package()
        .parts()
        .iter()
        .map(|part| (part.name().to_string(), part.payload().to_vec()))
        .collect();
    let first = import_workbook(&package, &Limits::default()).expect("first");
    let second = import_workbook(&package, &Limits::default()).expect("second");
    assert_eq!(first, second);
    let first_doc = import_document(&package, &Limits::default()).expect("first doc");
    let second_doc = import_document(&package, &Limits::default()).expect("second doc");
    assert_eq!(first_doc, second_doc);
    assert_eq!(first_doc.workbook(), &first);
    assert!(first_doc.is_f0_eligible());
    assert_eq!(package.emit().expect("F0"), bytes);
    let after: Vec<(String, Vec<u8>)> = package
        .package()
        .parts()
        .iter()
        .map(|part| (part.name().to_string(), part.payload().to_vec()))
        .collect();
    assert_eq!(before, after);
}

#[test]
fn unsupported_compression_is_rejected_by_package_reader() {
    let mut bytes = single_sheet_xlsx("<sheetData/>");
    let method = 12u16.to_le_bytes();
    bytes[8..10].copy_from_slice(&method);
    let central = find_all(&bytes, b"PK\x01\x02")
        .first()
        .copied()
        .expect("central directory");
    bytes[central + 10..central + 12].copy_from_slice(&method);
    let error = read_package(&bytes, &Limits::default()).expect_err("compression");
    assert!(matches!(
        error,
        OoxmlError::UnsupportedCompression { method: 12, .. }
    ));
}

#[test]
fn imports_wild_opencalc_minimal_and_f0() {
    let Some(bytes) = read_wild("opencalc/minimal.xlsx") else {
        return;
    };
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(workbook.sheets().len(), 1);
    assert_eq!(workbook.sheets()[0].name().as_str(), "Sheet1");
    assert_eq!(cell_number(&workbook, "Sheet1", "A1"), 42.0);
    let document = import_document(&package, &Limits::default()).expect("doc");
    assert!(document.is_f0_eligible());
    assert_eq!(package.emit().expect("F0"), bytes);
}
