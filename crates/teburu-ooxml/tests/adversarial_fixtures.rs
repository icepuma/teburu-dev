//! Adversarial synthetic fixture integration tests (M3-27): typed rejection,
//! fail-closed bounds, and no panics on hostile inputs.

use teburu_core::Limits;
use teburu_ooxml::fixtures::adversarial::{
    absolute_name_zip_fixture, billion_laughs_sheet_fixture, case_conflict_zip_fixture,
    corrupt_content_types_fixture, corrupt_entry_count_zip_fixture, corrupt_relationships_fixture,
    crc_mismatch_zip_fixture, dtd_workbook_fixture, duplicate_entry_zip_fixture,
    duplicate_relationship_id_fixture, encrypted_entry_zip_fixture, encrypted_ole_fixture,
    invalid_name_zip_fixture, malformed_sheet_xml_fixture, many_entries_zip_fixture,
    minimal_xlsx_fixture, path_traversal_zip_fixture, signed_package_fixture,
    truncated_minimal_package_fixture, unsupported_compression_zip_fixture, xxe_workbook_fixture,
    zip_bomb_fixture,
};
use teburu_ooxml::fixtures::{RawZipBuilder, WorkbookFixtureBuilder};
use teburu_ooxml::validate::validate_bytes;
use teburu_ooxml::{
    FormatDetection, NamespaceFlavor, OoxmlError, OoxmlWorkbookKind, detect_format,
    import_document, import_workbook, read_package,
};

#[test]
fn synthetic_encrypted_ole_is_detected_and_rejected_typed() {
    let bytes = encrypted_ole_fixture();
    assert_eq!(detect_format(&bytes), FormatDetection::OleOrEncrypted);
    let error = read_package(&bytes, &Limits::default()).expect_err("OLE rejected");
    assert_eq!(error, OoxmlError::OleOrEncryptedContainer);
    let report = validate_bytes(&bytes, &Limits::default());
    assert!(!report.is_valid());
    assert!(report.has_code("OPC_OLE_OR_ENCRYPTED"));
}

#[test]
fn zip_bomb_is_rejected_by_entry_and_total_limits_without_expansion() {
    let uncompressed_size = 2 * 1024 * 1024;
    let bytes = zip_bomb_fixture(uncompressed_size).expect("zip bomb fixture");
    assert!(
        bytes.len() < uncompressed_size / 20,
        "fixture should be highly compressible ({} bytes compressed vs {uncompressed_size})",
        bytes.len()
    );

    let entry_limits = Limits::default()
        .with_max_entry_bytes(64 * 1024)
        .with_max_uncompressed_bytes(128 * 1024);
    let error = read_package(&bytes, &entry_limits).expect_err("entry limit rejects bomb");
    assert!(
        matches!(
            error,
            OoxmlError::PartTooLarge { .. } | OoxmlError::TotalUncompressedTooLarge { .. }
        ),
        "unexpected error: {error}"
    );
    let report = validate_bytes(&bytes, &entry_limits);
    assert!(!report.is_valid());
    assert!(report.has_code("LIMIT_ENTRY_BYTES") || report.has_code("LIMIT_UNCOMPRESSED_BYTES"));

    let total_limits = Limits::default()
        .with_max_entry_bytes(4 * 1024 * 1024)
        .with_max_uncompressed_bytes(512 * 1024);
    let error = read_package(&bytes, &total_limits).expect_err("total limit rejects bomb");
    assert!(
        matches!(
            error,
            OoxmlError::TotalUncompressedTooLarge { .. } | OoxmlError::PartTooLarge { .. }
        ),
        "unexpected error: {error}"
    );

    let archive_limits = Limits::default().with_max_archive_bytes(32);
    assert!(matches!(
        read_package(&bytes, &archive_limits),
        Err(OoxmlError::ArchiveTooLarge { .. })
    ));
}

#[test]
fn oversized_entry_counts_and_corrupt_eocd_count_are_bounded_typed() {
    let bytes = many_entries_zip_fixture(32).expect("many entries");
    let limits = Limits::default().with_max_archive_entries(8);
    let error = read_package(&bytes, &limits).expect_err("entry count limit");
    assert!(
        matches!(
            error,
            OoxmlError::TooManyEntries {
                count: 32,
                limit: 8
            }
        ),
        "unexpected error: {error}"
    );
    let report = validate_bytes(&bytes, &limits);
    assert!(!report.is_valid());
    assert!(report.has_code("LIMIT_ENTRY_COUNT"));

    let corrupt = corrupt_entry_count_zip_fixture(60_000).expect("corrupt EOCD");
    let result = read_package(&corrupt, &Limits::default());
    assert!(result.is_err(), "corrupt entry count must fail typed");
    if let Err(error) = result {
        assert!(!error.to_string().is_empty());
        assert!(
            matches!(
                error,
                OoxmlError::InvalidArchive { .. }
                    | OoxmlError::TooManyEntries { .. }
                    | OoxmlError::EmptyArchive
            ),
            "unexpected error: {error}"
        );
    }
}

#[test]
fn path_traversal_absolute_backslash_and_percent_encoded_names_are_rejected() {
    let names = [
        "../escaped.xml",
        "../../escaped.xml",
        "/absolute.xml",
        "xl\\worksheets\\sheet1.xml",
        "xl/%2e%2e/escaped.xml",
        "xl/%2fescaped.xml",
        "C:/windows.xml",
        "xl/evil.xml?x=1",
    ];
    for name in names {
        let bytes = invalid_name_zip_fixture(name).expect("raw zip");
        let error = read_package(&bytes, &Limits::default())
            .expect_err(&format!("invalid name {name:?} is rejected"));
        assert!(
            matches!(error, OoxmlError::InvalidPartName { .. }),
            "{name:?}: unexpected error: {error}"
        );
        let report = validate_bytes(&bytes, &Limits::default());
        assert!(!report.is_valid());
        assert!(report.has_code("OPC_INVALID_PART_NAME"), "{report:?}");
    }
    let traversal = path_traversal_zip_fixture().expect("traversal");
    assert!(matches!(
        read_package(&traversal, &Limits::default()),
        Err(OoxmlError::InvalidPartName { .. })
    ));
    let absolute = absolute_name_zip_fixture().expect("absolute");
    assert!(matches!(
        read_package(&absolute, &Limits::default()),
        Err(OoxmlError::InvalidPartName { .. })
    ));
}

#[test]
fn duplicate_and_case_conflicting_entries_are_rejected_typed() {
    let duplicate = duplicate_entry_zip_fixture().expect("duplicate");
    let error = read_package(&duplicate, &Limits::default()).expect_err("duplicate rejected");
    assert!(
        matches!(
            error,
            OoxmlError::DuplicateZipEntry
                | OoxmlError::DuplicatePart { .. }
                | OoxmlError::InvalidArchive { .. }
        ),
        "unexpected error: {error}"
    );
    let report = validate_bytes(&duplicate, &Limits::default());
    assert!(!report.is_valid());
    assert!(
        report.has_code("OPC_DUPLICATE_PART") || report.has_code("OPC_INVALID_ARCHIVE"),
        "{report:?}"
    );

    let case_conflict = case_conflict_zip_fixture().expect("case conflict");
    let error = read_package(&case_conflict, &Limits::default()).expect_err("case conflict");
    assert!(
        matches!(
            error,
            OoxmlError::CaseConflict { .. }
                | OoxmlError::DuplicateZipEntry
                | OoxmlError::InvalidArchive { .. }
        ),
        "unexpected error: {error}"
    );
    let report = validate_bytes(&case_conflict, &Limits::default());
    assert!(!report.is_valid());
    assert!(
        report.has_code("OPC_CASE_CONFLICT") || report.has_code("OPC_INVALID_ARCHIVE"),
        "{report:?}"
    );
}

#[test]
fn malformed_xml_and_wrong_roots_are_rejected_typed() {
    let bytes = malformed_sheet_xml_fixture().expect("malformed sheet");
    let package = read_package(&bytes, &Limits::default()).expect("package reads");
    let error =
        import_workbook(&package, &Limits::default()).expect_err("malformed sheet rejected");
    assert!(
        matches!(error, OoxmlError::Xml { ref part, .. } if part == "xl/worksheets/sheet1.xml"),
        "unexpected error: {error}"
    );
    let report = validate_bytes(&bytes, &Limits::default());
    assert!(!report.is_valid());
    assert!(report.has_code("XML_MALFORMED"), "{report:?}");

    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.override_part(
        "xl/worksheets/sheet1.xml",
        r#"<?xml version="1.0"?><notWorksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"/>"#,
    );
    let wrong_root = builder.build().expect("wrong root package");
    let package = read_package(&wrong_root, &Limits::default()).expect("package reads");
    assert!(matches!(
        import_workbook(&package, &Limits::default()),
        Err(OoxmlError::InvalidWorksheet { .. })
    ));
    let report = validate_bytes(&wrong_root, &Limits::default());
    assert!(report.has_code("UNEXPECTED_ROOT_ELEMENT"), "{report:?}");
}

#[test]
fn dtd_xxe_and_billion_laughs_are_rejected_without_entity_expansion() {
    let dtd = dtd_workbook_fixture().expect("dtd");
    assert!(matches!(
        read_package(&dtd, &Limits::default()),
        Err(OoxmlError::DtdForbidden { .. })
    ));
    let report = validate_bytes(&dtd, &Limits::default());
    assert!(!report.is_valid());
    assert!(report.has_code("DTD_FORBIDDEN"), "{report:?}");

    let xxe = xxe_workbook_fixture().expect("xxe");
    assert!(matches!(
        read_package(&xxe, &Limits::default()),
        Err(OoxmlError::DtdForbidden { .. })
    ));
    let report = validate_bytes(&xxe, &Limits::default());
    assert!(!report.is_valid());
    assert!(report.has_code("DTD_FORBIDDEN"), "{report:?}");

    let laughs = billion_laughs_sheet_fixture().expect("laughs");
    let package = read_package(&laughs, &Limits::default()).expect("package metadata reads");
    let error = import_workbook(&package, &Limits::default()).expect_err("DTD rejected");
    assert!(
        matches!(error, OoxmlError::DtdForbidden { ref part } if part == "xl/worksheets/sheet1.xml"),
        "unexpected error: {error}"
    );
    let report = validate_bytes(&laughs, &Limits::default());
    assert!(!report.is_valid());
    assert!(report.has_code("DTD_FORBIDDEN"), "{report:?}");
}

#[test]
fn signed_package_marker_blocks_edits_and_preserves_f0() {
    let bytes = signed_package_fixture().expect("signed");
    let package = read_package(&bytes, &Limits::default()).expect("signed package reads");
    assert!(package.capabilities().has_signatures);
    assert!(validate_bytes(&bytes, &Limits::default()).is_valid());
    assert_eq!(package.emit().expect("F0"), bytes);
    let mut document = import_document(&package, &Limits::default()).expect("document");
    assert!(document.fidelity().blocks_edits());
    assert!(
        document
            .fidelity()
            .opaque_features()
            .iter()
            .any(|feature| feature == "digital_signatures")
    );
    let sheet_id = document.workbook().sheets()[0].id().clone();
    let addr = teburu_core::CellAddr::parse_a1("A1").expect("addr");
    let edit =
        teburu_core::DocumentEdit::set_value(sheet_id, addr, teburu_core::CellValue::Number(1.0));
    assert!(document.apply_edit(edit).is_err());
    assert_eq!(
        teburu_ooxml::emit_document(
            &document,
            teburu_ooxml::EmitOptions::default(),
            &Limits::default()
        )
        .expect("F0 signed emit")
        .bytes,
        bytes
    );
}

#[test]
fn corrupt_content_types_and_relationships_are_rejected_typed() {
    let content_types = corrupt_content_types_fixture().expect("corrupt ct");
    let error =
        read_package(&content_types, &Limits::default()).expect_err("missing override part");
    assert!(
        matches!(error, OoxmlError::ContentTypeOverrideMissingPart { .. }),
        "unexpected error: {error}"
    );
    let report = validate_bytes(&content_types, &Limits::default());
    assert!(!report.is_valid());
    assert!(report.has_code("CONTENT_TYPES"), "{report:?}");

    let relationships = corrupt_relationships_fixture().expect("corrupt rels");
    let error = read_package(&relationships, &Limits::default()).expect_err("missing rel target");
    assert!(
        matches!(error, OoxmlError::MissingRelationshipTarget { .. }),
        "unexpected error: {error}"
    );
    let report = validate_bytes(&relationships, &Limits::default());
    assert!(!report.is_valid());
    assert!(report.has_code("RELATIONSHIPS"), "{report:?}");

    let duplicates = duplicate_relationship_id_fixture().expect("duplicate rel id");
    let error = read_package(&duplicates, &Limits::default()).expect_err("duplicate rel id");
    assert!(
        matches!(error, OoxmlError::DuplicateRelationshipId { .. }),
        "unexpected error: {error}"
    );
    let report = validate_bytes(&duplicates, &Limits::default());
    assert!(!report.is_valid());
    assert!(report.has_code("RELATIONSHIPS"), "{report:?}");
}

#[test]
fn unsupported_compression_encrypted_entry_and_crc_mismatch_are_typed() {
    let unsupported = unsupported_compression_zip_fixture().expect("unsupported method");
    let error = read_package(&unsupported, &Limits::default()).expect_err("method 99");
    assert!(
        matches!(error, OoxmlError::UnsupportedCompression { method: 99, .. }),
        "unexpected error: {error}"
    );
    let report = validate_bytes(&unsupported, &Limits::default());
    assert!(report.has_code("ZIP_UNSUPPORTED_COMPRESSION"), "{report:?}");

    let encrypted = encrypted_entry_zip_fixture().expect("encrypted entry");
    let error = read_package(&encrypted, &Limits::default()).expect_err("encrypted entry");
    assert!(
        matches!(error, OoxmlError::EncryptedEntry { .. }),
        "unexpected error: {error}"
    );
    let report = validate_bytes(&encrypted, &Limits::default());
    assert!(report.has_code("ZIP_ENCRYPTED_ENTRY"), "{report:?}");

    let crc = crc_mismatch_zip_fixture().expect("crc mismatch");
    let error = read_package(&crc, &Limits::default()).expect_err("crc mismatch");
    assert!(
        matches!(error, OoxmlError::CrcMismatch { .. }),
        "unexpected error: {error}"
    );
    let report = validate_bytes(&crc, &Limits::default());
    assert!(report.has_code("ZIP_CRC_MISMATCH"), "{report:?}");
}

#[test]
fn truncated_and_non_zip_inputs_fail_typed_without_panics() {
    let valid = minimal_xlsx_fixture().expect("minimal fixture");
    assert!(read_package(&valid, &Limits::default()).is_ok());
    for keep in [
        0usize,
        1,
        4,
        16,
        valid.len() / 2,
        valid.len().saturating_sub(1),
    ] {
        let truncated = truncated_minimal_package_fixture(keep).expect("truncate");
        let result = read_package(&truncated, &Limits::default());
        assert!(result.is_err(), "truncation at {keep} must fail typed");
        if let Err(error) = result {
            assert!(!error.to_string().is_empty());
            assert!(
                matches!(
                    error,
                    OoxmlError::NotZip
                        | OoxmlError::EmptyArchive
                        | OoxmlError::InvalidArchive { .. }
                ),
                "unexpected error at {keep}: {error}"
            );
        }
        let report = validate_bytes(&truncated, &Limits::default());
        assert!(!report.is_valid());
    }
    for input in [
        b"".as_slice(),
        b"hello".as_slice(),
        b"PK\x03\x04garbage".as_slice(),
        b"\xD0\xCF\x11\xE0".as_slice(),
        b"PK\x05\x06".as_slice(),
    ] {
        let result = read_package(input, &Limits::default());
        assert!(result.is_err());
        let report = validate_bytes(input, &Limits::default());
        assert!(!report.is_valid());
    }
}

#[test]
fn xml_depth_limits_and_directory_payload_are_enforced() {
    let deep_xml = format!(
        r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">{}{}</worksheet>"#,
        "<a>".repeat(16),
        "</a>".repeat(16)
    );
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.override_part("xl/worksheets/sheet1.xml", deep_xml);
    let bytes = builder.build().expect("deep xml package");
    let shallow = Limits::default().with_max_xml_depth(4);
    let report = validate_bytes(&bytes, &shallow);
    assert!(!report.is_valid());
    assert!(
        report.has_code("XML_DEPTH") || report.has_code("XML_MALFORMED"),
        "{report:?}"
    );
    let package = read_package(&bytes, &Limits::default()).expect("package metadata reads");
    let error = import_workbook(&package, &shallow).expect_err("depth limit on import");
    assert!(
        matches!(
            error,
            OoxmlError::XmlDepthExceeded { .. } | OoxmlError::InvalidWorksheet { .. }
        ),
        "unexpected error: {error}"
    );

    let directory_with_data = RawZipBuilder::new()
        .entry("xl/", b"unexpected payload".to_vec())
        .build()
        .expect("raw directory zip");
    let error = read_package(&directory_with_data, &Limits::default())
        .expect_err("directory with payload rejected");
    assert!(
        matches!(error, OoxmlError::InvalidArchive { .. }),
        "unexpected error: {error}"
    );

    let traversing_directory = RawZipBuilder::new()
        .entry("../", Vec::new())
        .build()
        .expect("raw traversal dir");
    assert!(matches!(
        read_package(&traversing_directory, &Limits::default()),
        Err(OoxmlError::InvalidPartName { .. })
    ));
}

#[test]
fn hostile_inputs_never_panic_in_validator_or_reader() {
    let mut inputs: Vec<Vec<u8>> = vec![
        minimal_xlsx_fixture().expect("minimal"),
        encrypted_ole_fixture(),
        zip_bomb_fixture(1024).expect("bomb"),
        malformed_sheet_xml_fixture().expect("malformed"),
        dtd_workbook_fixture().expect("dtd"),
        xxe_workbook_fixture().expect("xxe"),
        billion_laughs_sheet_fixture().expect("laughs"),
        corrupt_content_types_fixture().expect("ct"),
        corrupt_relationships_fixture().expect("rels"),
        duplicate_relationship_id_fixture().expect("dup rel"),
        signed_package_fixture().expect("signed"),
        duplicate_entry_zip_fixture().expect("dup zip"),
        case_conflict_zip_fixture().expect("case zip"),
        unsupported_compression_zip_fixture().expect("method"),
        encrypted_entry_zip_fixture().expect("encrypted"),
        crc_mismatch_zip_fixture().expect("crc"),
        corrupt_entry_count_zip_fixture(99).expect("eocd"),
        many_entries_zip_fixture(5).expect("many"),
    ];
    inputs.push(vec![0xFF; 16]);
    inputs.push(b"<worksheet".to_vec());
    let limits = Limits::default().with_max_archive_entries(64);
    for (index, bytes) in inputs.iter().enumerate() {
        let report = validate_bytes(bytes, &limits);
        assert!(
            report.is_valid() || !report.errors().is_empty(),
            "case {index}: report must be coherent"
        );
        let _ = read_package(bytes, &limits);
    }
}

#[test]
fn invalid_limits_are_rejected_by_reader_validator_and_import() {
    let bytes = minimal_xlsx_fixture().expect("minimal");
    let bad_limits = Limits::default().with_max_xml_depth(0);
    assert!(matches!(
        read_package(&bytes, &bad_limits),
        Err(OoxmlError::InvalidLimits { .. })
    ));
    let report = validate_bytes(&bytes, &bad_limits);
    assert!(report.has_code("INVALID_LIMITS"));
    let package = read_package(&bytes, &Limits::default()).expect("good limits");
    assert!(matches!(
        import_workbook(&package, &bad_limits),
        Err(OoxmlError::InvalidLimits { .. })
    ));
    assert!(matches!(
        package.emit_with_limits(&bad_limits),
        Err(OoxmlError::InvalidLimits { .. })
    ));
}
