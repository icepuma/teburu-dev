use super::*;

#[test]
fn detect_format_variants_are_typed() {
    assert_eq!(detect_format(b"not a zip"), FormatDetection::NotZip);
    assert_eq!(
        detect_format(&teburu_ooxml::OLE_CFB_MAGIC),
        FormatDetection::OleOrEncrypted
    );
    assert_eq!(detect_format(&minimal_xlsx_bytes()), FormatDetection::Ooxml);
}

#[test]
fn reads_minimal_xlsx_and_resolves_workbook_metadata() {
    let bytes = minimal_xlsx_bytes();
    let package = read_package(&bytes, &Limits::default()).expect("minimal xlsx");
    assert_eq!(package.kind(), OoxmlWorkbookKind::Xlsx);
    assert_eq!(package.namespace_flavor(), NamespaceFlavor::Transitional);
    assert_eq!(package.workbook_part().as_str(), "xl/workbook.xml");
    assert_eq!(
        package.info().workbook_content_type(),
        CONTENT_TYPE_WORKBOOK_XLSX
    );
    assert_eq!(package.info().extension_hint(), "xlsx");
    assert!(package.is_pristine());
    assert!(!package.capabilities().has_opaque_parts());
    assert_eq!(package.capabilities().worksheet_count, 1);
    assert_eq!(package.package().len(), 5);
    let names: Vec<&str> = package
        .package()
        .parts()
        .iter()
        .map(|part| part.name().as_str())
        .collect();
    assert_eq!(
        names,
        [
            "[Content_Types].xml",
            "_rels/.rels",
            "xl/_rels/workbook.xml.rels",
            "xl/workbook.xml",
            "xl/worksheets/sheet1.xml"
        ]
    );
    assert_eq!(
        package
            .package()
            .part_by_name("xl/workbook.xml")
            .expect("workbook")
            .role(),
        Some(&PartRole::Workbook)
    );
    assert_eq!(
        package
            .package()
            .part_by_name("xl/worksheets/sheet1.xml")
            .expect("sheet")
            .role(),
        Some(&PartRole::Worksheet)
    );
    assert_eq!(
        package
            .package()
            .part_by_name("[Content_Types].xml")
            .expect("ct")
            .role(),
        Some(&PartRole::ContentTypes)
    );
    assert_eq!(
        package
            .package()
            .part_by_name("_rels/.rels")
            .expect("rels")
            .role(),
        Some(&PartRole::Relationships)
    );
}

#[test]
fn read_package_owned_matches_borrowed_reader_and_f0() {
    let bytes = minimal_xlsx_bytes();
    let borrowed = read_package(&bytes, &Limits::default()).expect("borrowed");
    let owned = read_package_owned(bytes.clone(), &Limits::default()).expect("owned");
    assert_eq!(borrowed.package(), owned.package());
    assert_eq!(owned.emit_original(), Some(bytes.as_slice()));
    assert_eq!(owned.emit().expect("emit"), bytes);
}

#[test]
fn detects_transitional_and_strict_namespaces() {
    let strict_rel = "http://purl.oclc.org/ooxml/officeDocument/relationships";
    let strict_ns = "http://purl.oclc.org/ooxml/spreadsheetml/main";
    let strict = build_zip(&workbook_entries(
        CONTENT_TYPE_WORKBOOK_XLSX,
        strict_ns,
        strict_rel,
    ));
    let package = read_package(&strict, &Limits::default()).expect("strict");
    assert_eq!(package.namespace_flavor(), NamespaceFlavor::Strict);
    assert_eq!(package.format().extension_hint, "xlsx");

    let transitional = minimal_xlsx_bytes();
    let package = read_package(&transitional, &Limits::default()).expect("transitional");
    assert_eq!(package.namespace_flavor(), NamespaceFlavor::Transitional);
}

#[test]
fn detects_xlsm_xltx_xltm_flavors() {
    let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let ns = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    for (content_type, kind, extension) in [
        (CONTENT_TYPE_WORKBOOK_XLSM, OoxmlWorkbookKind::Xlsm, "xlsm"),
        (CONTENT_TYPE_WORKBOOK_XLTX, OoxmlWorkbookKind::Xltx, "xltx"),
        (CONTENT_TYPE_WORKBOOK_XLTM, OoxmlWorkbookKind::Xltm, "xltm"),
    ] {
        let bytes = build_zip(&workbook_entries(content_type, ns, rel));
        let package = read_package(&bytes, &Limits::default()).expect("workbook flavor");
        assert_eq!(package.kind(), kind);
        assert_eq!(package.info().extension_hint(), extension);
        assert_eq!(
            package.kind().is_macro_enabled(),
            matches!(kind, OoxmlWorkbookKind::Xlsm | OoxmlWorkbookKind::Xltm)
        );
        assert_eq!(
            package.kind().is_template(),
            matches!(kind, OoxmlWorkbookKind::Xltx | OoxmlWorkbookKind::Xltm)
        );
    }
}

#[test]
fn rejects_non_zip_ole_and_empty_archives() {
    assert_eq!(
        read_package(b"plain text", &Limits::default()),
        Err(OoxmlError::NotZip)
    );
    let mut ole = teburu_ooxml::OLE_CFB_MAGIC.to_vec();
    ole.extend_from_slice(b"trailing bytes");
    assert_eq!(
        read_package(&ole, &Limits::default()),
        Err(OoxmlError::OleOrEncryptedContainer)
    );
    let empty = ZipWriter::new(Cursor::new(Vec::new()))
        .finish()
        .expect("empty zip")
        .into_inner();
    assert_eq!(detect_format(&empty), FormatDetection::Ooxml);
    assert_eq!(
        read_package(&empty, &Limits::default()),
        Err(OoxmlError::EmptyArchive)
    );
}

#[test]
fn rejects_missing_content_types_and_content_type_errors() {
    let mut entries = minimal_xlsx_entries();
    entries.remove(0);
    let bytes = build_zip(&entries);
    assert_eq!(
        read_package(&bytes, &Limits::default()),
        Err(OoxmlError::MissingContentTypes)
    );

    let duplicate_default = br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="XML" ContentType="text/xml"/></Types>"#;
    let mut entries = minimal_xlsx_entries();
    entries[0] = TestEntry::new("[Content_Types].xml", duplicate_default.to_vec());
    assert_eq!(
        read_package(&build_zip(&entries), &Limits::default()),
        Err(OoxmlError::DuplicateContentTypeDefault {
            extension: "xml".to_owned()
        })
    );

    let duplicate_override = br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/xl/workbook.xml" ContentType="application/xml"/><Override PartName="xl/workbook.xml" ContentType="text/xml"/></Types>"#;
    let mut entries = minimal_xlsx_entries();
    entries[0] = TestEntry::new("[Content_Types].xml", duplicate_override.to_vec());
    assert_eq!(
        read_package(&build_zip(&entries), &Limits::default()),
        Err(OoxmlError::DuplicateContentTypeOverride {
            part: "xl/workbook.xml".to_owned()
        })
    );

    let missing_override = br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/missing.xml" ContentType="application/xml"/></Types>"#;
    let mut entries = minimal_xlsx_entries();
    entries[0] = TestEntry::new("[Content_Types].xml", missing_override.to_vec());
    assert_eq!(
        read_package(&build_zip(&entries), &Limits::default()),
        Err(OoxmlError::ContentTypeOverrideMissingPart {
            part: "xl/missing.xml".to_owned()
        })
    );

    let invalid_override = br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="../escape.xml" ContentType="application/xml"/></Types>"#;
    let mut entries = minimal_xlsx_entries();
    entries[0] = TestEntry::new("[Content_Types].xml", invalid_override.to_vec());
    assert!(matches!(
        read_package(&build_zip(&entries), &Limits::default()),
        Err(OoxmlError::InvalidContentTypeEntry { .. })
    ));
}

#[test]
fn rejects_non_spreadsheetml_and_xlsb_content_types() {
    let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let ns = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

    let docx = build_zip(&workbook_entries(
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
        ns,
        rel,
    ));
    assert!(matches!(
        read_package(&docx, &Limits::default()),
        Err(OoxmlError::UnsupportedWorkbookContentType { .. })
    ));

    let xlsb = build_zip(&workbook_entries(CONTENT_TYPE_WORKBOOK_XLSB, ns, rel));
    assert_eq!(
        read_package(&xlsb, &Limits::default()),
        Err(OoxmlError::BinaryWorkbookUnsupported)
    );
}
