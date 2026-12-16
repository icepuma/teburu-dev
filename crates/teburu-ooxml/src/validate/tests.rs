use super::*;

fn minimal_package_bytes() -> Vec<u8> {
    let mut entries = Vec::new();
    let ct = r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#;
    let root = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
    let wb = r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#;
    let wb_rels = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#;
    let sheet = r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1"><v>42</v></c></row></sheetData></worksheet>"#;
    for (name, payload) in [
        ("[Content_Types].xml", ct),
        ("_rels/.rels", root),
        ("xl/_rels/workbook.xml.rels", wb_rels),
        ("xl/workbook.xml", wb),
        ("xl/worksheets/sheet1.xml", sheet),
    ] {
        entries.push((name.to_owned(), payload.as_bytes().to_vec()));
    }
    crate::fixtures::ZipPackageBuilder::new()
        .add_entries(entries)
        .build()
        .expect("minimal fixture zip")
}

#[test]
fn validate_minimal_package_passes_without_errors_or_warnings() {
    let bytes = minimal_package_bytes();
    let report = validate_bytes(&bytes, &Limits::default());
    assert!(report.is_valid(), "{:?}", report.errors());
    assert_eq!(report.error_count(), 0);
    assert_eq!(report.warning_count(), 0);
    assert!(!report.has_code("SCHEMA_ORDER"));
    assert!(report.errors().is_empty());
}

#[test]
fn validate_reports_malformed_archive_with_typed_code() {
    let report = validate_bytes(b"not a zip", &Limits::default());
    assert!(!report.is_valid());
    assert_eq!(report.error_codes(), vec!["OPC_NOT_ZIP"]);
    assert_eq!(error_issue_code(&OoxmlError::NotZip), "OPC_NOT_ZIP");
    assert_eq!(
        error_issue_code(&OoxmlError::DtdForbidden {
            part: "x".to_owned()
        }),
        "DTD_FORBIDDEN"
    );
}

#[test]
fn validate_reports_invalid_limits() {
    let limits = Limits::default().with_max_xml_depth(0);
    let report = validate_bytes(b"", &limits);
    assert!(!report.is_valid());
    assert!(report.has_code("INVALID_LIMITS"));
}

#[test]
fn validate_detects_schema_order_and_namespace_errors() {
    let bytes = minimal_package_bytes();
    let package = crate::read_package(&bytes, &Limits::default()).expect("package");
    let mut mutated = package.clone();
    mutated
            .replace_part_payload(
                "xl/workbook.xml",
                r#"<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><calcPr/><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#
                    .as_bytes()
                    .to_vec(),
            )
            .expect("replace");
    let report = validate_package(&mutated, &Limits::default());
    assert!(!report.is_valid());
    assert!(report.has_code("SCHEMA_ORDER"), "{report:?}");

    let mut wrong_ns = package;
    wrong_ns
            .replace_part_payload(
                "xl/worksheets/sheet1.xml",
                r#"<?xml version="1.0"?><worksheet xmlns="urn:not-spreadsheetml"><sheetData/></worksheet>"#
                    .as_bytes()
                    .to_vec(),
            )
            .expect("replace");
    let report = validate_package(&wrong_ns, &Limits::default());
    assert!(report.has_code("NAMESPACE_INVALID"), "{report:?}");
}

#[test]
fn validate_detects_missing_content_type_and_relationship_targets() {
    let bytes = minimal_package_bytes();
    let mut package = crate::read_package(&bytes, &Limits::default()).expect("package");
    package
            .replace_part_payload(
                "xl/worksheets/sheet1.xml",
                r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData/></worksheet>"#
                    .as_bytes()
                    .to_vec(),
            )
            .expect("replace");
    package
        .insert_part(teburu_core::PackagePart::new(
            teburu_core::PartName::new("xl/unknown.bin").expect("name"),
            b"opaque".to_vec(),
        ))
        .expect("insert");
    let report = validate_package(&package, &Limits::default());
    assert!(report.has_code("CONTENT_TYPE_MISSING"), "{report:?}");

    let mut bad_rels = crate::read_package(&bytes, &Limits::default()).expect("package");
    bad_rels
            .replace_part_payload(
                "xl/_rels/workbook.xml.rels",
                r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/missing.xml"/></Relationships>"#
                    .as_bytes()
                    .to_vec(),
            )
            .expect("replace");
    let report = validate_package(&bad_rels, &Limits::default());
    assert!(report.has_code("RELATIONSHIP_TARGET_MISSING"), "{report:?}");
}

#[test]
fn validate_detects_dtd_xml_depth_and_duplicate_schema_elements() {
    let bytes = minimal_package_bytes();
    let mut dtd = crate::read_package(&bytes, &Limits::default()).expect("package");
    dtd.replace_part_payload(
            "xl/worksheets/sheet1.xml",
            b"<!DOCTYPE worksheet [<!ENTITY x 'y'>]><worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData/></worksheet>".to_vec(),
        )
        .expect("replace");
    let report = validate_package(&dtd, &Limits::default());
    assert!(report.has_code("DTD_FORBIDDEN"), "{report:?}");

    let mut dup_sheet = crate::read_package(&bytes, &Limits::default()).expect("package");
    dup_sheet
            .replace_part_payload(
                "xl/worksheets/sheet1.xml",
                r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData/><sheetData/></worksheet>"#
                    .as_bytes()
                    .to_vec(),
            )
            .expect("replace");
    let report = validate_package(&dup_sheet, &Limits::default());
    assert!(report.has_code("SCHEMA_DUPLICATE_ELEMENT"), "{report:?}");
}

#[test]
fn summary_snapshot_diff_detects_cell_and_calc_changes() {
    let bytes = minimal_package_bytes();
    let package = crate::read_package(&bytes, &Limits::default()).expect("package");
    let summary = summarize_package(&package, &Limits::default()).expect("summary");
    assert_eq!(summary.sheets.len(), 1);
    assert_eq!(summary.sheets[0].name, "Sheet1");
    assert_eq!(summary.cell_count(), 1);
    assert_eq!(summary.formula_count(), 0);
    assert_eq!(
        summary.sheets[0].cells[0].value,
        Some(CellValue::Number(42.0))
    );
    assert!(summary.sheet("Sheet1").is_some());
    assert!(summary.sheet("missing").is_none());
    let diff = diff_summaries(&summary, &summary);
    assert!(diff.is_empty());
    assert_eq!(diff.len(), 0);

    let mut document = package.into_document(&Limits::default()).expect("document");
    let sheet_id = document.workbook().sheets()[0].id().clone();
    let addr = CellAddr::parse_a1("A1").expect("addr");
    document
        .apply_edit(teburu_core::DocumentEdit::set_value(
            sheet_id,
            addr,
            CellValue::text("changed"),
        ))
        .expect("edit");
    let after = summarize_document(&document);
    let diff = diff_summaries(&summary, &after);
    assert_eq!(diff.len(), 1);
    let change = &diff.changes[0];
    assert_eq!(change.section, SummarySection::Cell);
    assert_eq!(change.key, "Sheet1!A1");
    assert_eq!(change.kind, SummaryChangeKind::Changed);
    assert_eq!(diff.changes_in(SummarySection::Cell).count(), 1);
}

#[test]
fn part_hash_comparison_detects_added_removed_and_changed_parts() {
    let bytes = minimal_package_bytes();
    let package = crate::read_package(&bytes, &Limits::default()).expect("package");
    let hashes = package_part_hashes(package.package());
    assert_eq!(hashes.len(), package.package().len());
    assert!(hashes.iter().all(|hash| hash.sha256.len() == 64));

    let mut changed = package.clone();
    changed
        .replace_part_payload("xl/worksheets/sheet1.xml", b"<worksheet/>".to_vec())
        .expect("replace");
    changed
        .insert_part(teburu_core::PackagePart::new(
            teburu_core::PartName::new("xl/extra.xml").expect("name"),
            b"<extra/>".to_vec(),
        ))
        .expect("insert");
    changed.remove_part("xl/workbook.xml").expect("remove");
    let diff = diff_package_parts(package.package(), changed.package());
    assert!(!diff.is_empty());
    assert_eq!(
        diff.changed_names(),
        vec![
            "xl/extra.xml".to_owned(),
            "xl/workbook.xml".to_owned(),
            "xl/worksheets/sheet1.xml".to_owned()
        ]
    );
    assert!(diff.unexpected_changes(&["xl/worksheets/sheet1.xml"]).len() == 2);
    let mismatch = verify_untouched_parts(
        package.package(),
        changed.package(),
        &["xl/worksheets/sheet1.xml"],
    )
    .expect_err("unexpected changes");
    assert_eq!(mismatch.changed_names().len(), 3);
    assert!(
        verify_untouched_parts(
            package.package(),
            changed.package(),
            &[
                "xl/worksheets/sheet1.xml",
                "xl/extra.xml",
                "xl/workbook.xml"
            ]
        )
        .is_ok()
    );
}

#[test]
fn xml_tokenizer_splits_markup_comments_cdata_pi_and_text() {
    let xml =
        b"<?xml version=\"1.0\"?><!--c--><?pi x?><root a=\"b>c\">t<![CDATA[x<y]]><child/></root>";
    let tokens = tokenize_xml(xml).expect("tokens");
    let kinds: Vec<XmlTokenKind> = tokens.iter().map(|token| token.kind).collect();
    assert_eq!(
        kinds,
        vec![
            XmlTokenKind::Declaration,
            XmlTokenKind::Comment,
            XmlTokenKind::ProcessingInstruction,
            XmlTokenKind::StartTag,
            XmlTokenKind::Text,
            XmlTokenKind::CData,
            XmlTokenKind::EmptyTag,
            XmlTokenKind::EndTag,
        ]
    );
    assert_eq!(tokens[3].text, "<root a=\"b>c\">");
    assert_eq!(tokens[5].text, "<![CDATA[x<y]]>");
    let reconstructed: String = tokens.iter().map(|token| token.text.as_str()).collect();
    assert_eq!(reconstructed.as_bytes(), xml);
    let bom = tokenize_xml(b"\xEF\xBB\xBF<r/>").expect("bom tokens");
    assert_eq!(bom[0].kind, XmlTokenKind::Bom);
    assert_eq!(bom[0].span(), 0..3);
}

#[test]
fn xml_tokenizer_rejects_utf16_malformed_and_unterminated() {
    let utf16 = [0xFF, 0xFE, b'<', 0, b'/', 0, b'>', 0];
    assert!(matches!(
        tokenize_xml(&utf16),
        Err(OoxmlError::UnsupportedXmlEncoding { .. })
    ));
    assert!(matches!(
        tokenize_xml(b"<root"),
        Err(OoxmlError::Xml { .. })
    ));
    assert!(matches!(
        tokenize_xml(b"<!-- x"),
        Err(OoxmlError::Xml { .. })
    ));
    assert!(matches!(
        tokenize_xml(&[0xFF, 0xFE]),
        Err(OoxmlError::UnsupportedXmlEncoding { .. })
    ));
}

#[test]
fn xml_token_diff_and_whitelist_verify_span_preserving_edits() {
    let before = b"<worksheet><sheetData><row r=\"1\"><c r=\"A1\"><v>1</v></c></row></sheetData></worksheet>";
    let after = b"<worksheet><sheetData><row r=\"1\"><c r=\"A1\"><v>2</v></c></row></sheetData></worksheet>";
    let limits = Limits::default();
    let diff = diff_xml_tokens(before, after, &limits).expect("diff");
    assert!(!diff.is_identical());
    assert_eq!(diff.hunks.len(), 1);
    let hunk = &diff.hunks[0];
    assert_eq!(hunk.kind(), XmlTokenHunkKind::Replaced);
    assert_eq!(hunk.before_span, 46..47);
    assert_eq!(hunk.after_span, 46..47);
    assert_eq!(hunk.removed.len(), 1);
    assert_eq!(hunk.added.len(), 1);

    let empty_whitelist = XmlChangeWhitelist::new();
    let rejected = verify_xml_diff(before, after, &empty_whitelist, &limits).expect("verify");
    assert!(!rejected.is_allowed());
    assert_eq!(rejected.unexpected_hunks.len(), 1);

    let whitelist = XmlChangeWhitelist::with_change(46..47, 46..47);
    let accepted = verify_xml_diff(before, after, &whitelist, &limits).expect("verify");
    assert!(accepted.is_allowed());
    assert_eq!(accepted.allowed_hunks, vec![0]);

    let identical = diff_xml_tokens(before, before, &limits).expect("diff");
    assert!(identical.is_identical());
    assert!(identical.before_spans().is_empty());
    assert!(
        verify_xml_diff(before, before, &empty_whitelist, &limits)
            .expect("verify")
            .is_allowed()
    );
}

#[test]
fn xml_token_diff_handles_insertions_deletions_and_limits() {
    let limits = Limits::default();
    let before = b"<a><b/></a>";
    let after = b"<a><b/><c/></a>";
    let diff = diff_xml_tokens(before, after, &limits).expect("diff");
    assert_eq!(diff.hunks.len(), 1);
    assert_eq!(diff.hunks[0].kind(), XmlTokenHunkKind::Added);
    assert_eq!(diff.hunks[0].before_span, 7..7);
    assert_eq!(diff.hunks[0].after_span, 7..11);
    assert_eq!(diff.after_spans(), vec![7..11]);

    let small_tokens = XmlDiffLimits {
        max_tokens: 2,
        ..XmlDiffLimits::default()
    };
    assert!(matches!(
        diff_xml_tokens_with_options(before, after, &small_tokens),
        Err(OoxmlError::DiffLimitExceeded { .. })
    ));
    let small_lcs = XmlDiffLimits {
        max_tokens: 100,
        max_lcs_cells: 4,
    };
    assert!(matches!(
        diff_xml_tokens_with_options(before, after, &small_lcs),
        Err(OoxmlError::DiffLimitExceeded { .. })
    ));
    let oversize = Limits::default().with_max_entry_bytes(4);
    assert!(matches!(
        diff_xml_tokens(before, after, &oversize),
        Err(OoxmlError::DiffLimitExceeded { .. })
    ));
}
