use super::*;

#[test]
fn resolves_relationships_and_lookup_helpers() {
    let bytes = minimal_xlsx_bytes();
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let metadata = package.metadata();

    assert_eq!(
        metadata
            .content_type_for_part_name("xl/workbook.xml")
            .expect("workbook ct"),
        CONTENT_TYPE_WORKBOOK_XLSX
    );
    assert_eq!(
        metadata
            .content_type_for_part_name("xl/worksheets/sheet1.xml")
            .expect("sheet ct"),
        "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"
    );
    assert_eq!(
        metadata
            .content_type_for_part_name("some/unknown.xml")
            .expect("default xml"),
        "application/xml"
    );
    assert_eq!(
        metadata
            .content_type_for_part_name("some/UPPER.XML")
            .expect("case-insensitive extension default"),
        "application/xml"
    );
    assert_eq!(metadata.content_type_for_part_name("no-extension"), None);
    assert_eq!(
        relationships_part_for_part(&PartName::new("foo.xml").expect("part"))
            .expect("root rels name")
            .as_str(),
        "_rels/foo.xml.rels"
    );
    assert_eq!(
        source_for_relationships_part(&PartName::new("_rels/foo.xml.rels").expect("part")),
        Some(RelationshipSource::Part(
            PartName::new("foo.xml").expect("part")
        ))
    );

    let root = metadata.package_relationships().expect("root rels");
    assert_eq!(root.source(), &RelationshipSource::Package);
    let office = root.by_id("rId1").expect("rId1");
    assert_eq!(
        office.target(),
        &RelationshipTarget::Internal(PartName::new("xl/workbook.xml").expect("part"))
    );
    assert!(office.type_ends_with("/officeDocument"));
    assert!(!office.is_external());

    let workbook = PartName::new("xl/workbook.xml").expect("part");
    let workbook_rels = metadata
        .relationships_for_part(&workbook)
        .expect("workbook rels");
    let worksheet = workbook_rels
        .by_type_suffix("/worksheet")
        .next()
        .expect("worksheet");
    assert_eq!(
        worksheet.target().as_part().expect("part").as_str(),
        "xl/worksheets/sheet1.xml"
    );

    let rels_part = relationships_part_for_part(&workbook).expect("rels part name");
    assert_eq!(rels_part.as_str(), "xl/_rels/workbook.xml.rels");
    assert_eq!(
        source_for_relationships_part(&rels_part),
        Some(RelationshipSource::Part(workbook))
    );
    let root_rels_part = PartName::new("_rels/.rels").expect("part");
    assert_eq!(
        source_for_relationships_part(&root_rels_part),
        Some(RelationshipSource::Package)
    );
    assert_eq!(
        source_for_relationships_part(&PartName::new("xl/not-a-rels-part.bin").expect("part")),
        None
    );
}

#[test]
fn resolves_relative_absolute_and_external_relationship_targets() {
    let rel_prefix = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let entries = vec![
        TestEntry::new(
            "[Content_Types].xml",
            content_types_xml(CONTENT_TYPE_WORKBOOK_XLSX),
        ),
        TestEntry::new("_rels/.rels", root_rels_xml(rel_prefix)),
        TestEntry::new(
            "xl/_rels/workbook.xml.rels",
            format!(
                r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
                <Relationship Id="rId1" Type="{rel_prefix}/worksheet" Target="worksheets/sheet1.xml"/>
                <Relationship Id="rId2" Type="{rel_prefix}/theme" Target="/xl/theme/theme1.xml"/>
                <Relationship Id="rId3" Type="{rel_prefix}/hyperlink" Target="https://example.com/docs" TargetMode="External"/>
                </Relationships>"#
            ),
        ),
        TestEntry::new(
            "xl/workbook.xml",
            workbook_xml("http://schemas.openxmlformats.org/spreadsheetml/2006/main"),
        ),
        TestEntry::stored(
            "xl/worksheets/sheet1.xml",
            r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"/>"#
                .as_bytes()
                .to_vec(),
        ),
        TestEntry::new("xl/theme/theme1.xml", b"<theme/>".to_vec()),
        TestEntry::new(
            "xl/drawings/drawing1.xml",
            b"<drawing/>".to_vec(),
        ),
        TestEntry::new(
            "xl/drawings/_rels/drawing1.xml.rels",
            format!(
                r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{rel_prefix}/image" Target="../media/image1.png"/></Relationships>"#
            ),
        ),
        TestEntry::new("xl/media/image1.png", b"PNG".to_vec()),
    ];
    let bytes = build_zip(&entries);
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let workbook = PartName::new("xl/workbook.xml").expect("part");
    let rels = package
        .relationships_for_part(&workbook)
        .expect("workbook rels");
    assert_eq!(
        rels.by_id("rId2")
            .expect("rId2")
            .target()
            .as_part()
            .expect("part")
            .as_str(),
        "xl/theme/theme1.xml"
    );
    let external = rels.by_id("rId3").expect("rId3");
    assert!(external.is_external());
    assert_eq!(
        external.target().as_external(),
        Some("https://example.com/docs")
    );
    assert_eq!(external.raw_target(), "https://example.com/docs");

    let drawing = PartName::new("xl/drawings/drawing1.xml").expect("part");
    let drawing_rels = package
        .relationships_for_part(&drawing)
        .expect("drawing rels");
    assert_eq!(
        drawing_rels
            .by_id("rId1")
            .expect("rId1")
            .target()
            .as_part()
            .expect("part")
            .as_str(),
        "xl/media/image1.png"
    );
    assert!(package.capabilities().has_drawings);
    assert!(!package.capabilities().has_opaque_parts());
}

#[test]
fn rejects_invalid_relationship_targets_and_duplicates() {
    let rel_prefix = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

    let mut entries = minimal_xlsx_entries();
    entries[2] = TestEntry::new(
        "xl/_rels/workbook.xml.rels",
        format!(
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{rel_prefix}/worksheet" Target="../../escape.xml"/></Relationships>"#
        ),
    );
    assert!(matches!(
        read_package(&build_zip(&entries), &Limits::default()),
        Err(OoxmlError::InvalidRelationshipTarget { .. })
    ));

    let mut entries = minimal_xlsx_entries();
    entries[2] = TestEntry::new(
        "xl/_rels/workbook.xml.rels",
        format!(
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{rel_prefix}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId1" Type="{rel_prefix}/style" Target="styles.xml"/></Relationships>"#
        ),
    );
    assert_eq!(
        read_package(&build_zip(&entries), &Limits::default()),
        Err(OoxmlError::DuplicateRelationshipId {
            part: "xl/_rels/workbook.xml.rels".to_owned(),
            id: "rId1".to_owned()
        })
    );

    let mut entries = minimal_xlsx_entries();
    entries[2] = TestEntry::new(
        "xl/_rels/workbook.xml.rels",
        format!(
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{rel_prefix}/worksheet" Target="worksheets/missing.xml"/></Relationships>"#
        ),
    );
    assert_eq!(
        read_package(&build_zip(&entries), &Limits::default()),
        Err(OoxmlError::MissingRelationshipTarget {
            part: "xl/_rels/workbook.xml.rels".to_owned(),
            id: "rId1".to_owned(),
            target: "xl/worksheets/missing.xml".to_owned()
        })
    );

    let mut entries = minimal_xlsx_entries();
    entries[1] = TestEntry::new(
        "_rels/.rels",
        format!(
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{rel_prefix}/officeDocument" Target="../xl/workbook.xml"/></Relationships>"#
        ),
    );
    assert!(matches!(
        read_package(&build_zip(&entries), &Limits::default()),
        Err(OoxmlError::InvalidRelationshipTarget { .. })
    ));

    let mut entries = minimal_xlsx_entries();
    entries[1] = TestEntry::new(
        "_rels/.rels",
        format!(
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{rel_prefix}/officeDocument" Target="https://example.com/workbook.xml" TargetMode="External"/></Relationships>"#
        ),
    );
    assert!(matches!(
        read_package(&build_zip(&entries), &Limits::default()),
        Err(OoxmlError::InvalidRelationshipTarget { .. })
    ));

    let mut entries = minimal_xlsx_entries();
    entries[1] = TestEntry::new(
        "_rels/.rels",
        format!(
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{rel_prefix}/officeDocument" Target="xl/workbook.xml" TargetMode="Bogus"/></Relationships>"#
        ),
    );
    assert!(matches!(
        read_package(&build_zip(&entries), &Limits::default()),
        Err(OoxmlError::InvalidRelationship { .. })
    ));
}

#[test]
fn rejects_dtd_malformed_xml_and_xml_depth() {
    let mut entries = minimal_xlsx_entries();
    entries[0] = TestEntry::new(
        "[Content_Types].xml",
        br#"<?xml version="1.0"?><!DOCTYPE Types [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="&xxe;"/></Types>"#.to_vec(),
    );
    assert_eq!(
        read_package(&build_zip(&entries), &Limits::default()),
        Err(OoxmlError::DtdForbidden {
            part: "[Content_Types].xml".to_owned()
        })
    );

    let mut entries = minimal_xlsx_entries();
    entries[1] = TestEntry::new(
        "_rels/.rels",
        b"<Relationships><Relationship Id=\"broken".to_vec(),
    );
    assert!(matches!(
        read_package(&build_zip(&entries), &Limits::default()),
        Err(OoxmlError::Xml { .. })
    ));

    let mut entries = minimal_xlsx_entries();
    entries[0] = TestEntry::new(
        "[Content_Types].xml",
        br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/xml"><Deep/></Override></Types>"#.to_vec(),
    );
    let limits = Limits::default().with_max_xml_depth(2);
    assert_eq!(
        read_package(&build_zip(&entries), &limits),
        Err(OoxmlError::XmlDepthExceeded {
            part: "[Content_Types].xml".to_owned(),
            limit: 2
        })
    );
}

#[test]
fn content_types_fallback_locates_workbook_without_office_document_relationship() {
    let mut entries = minimal_xlsx_entries();
    entries[1] = TestEntry::new(
        "_rels/.rels",
        br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"/>"#.to_vec(),
    );
    let package = read_package(&build_zip(&entries), &Limits::default()).expect("fallback");
    assert_eq!(package.workbook_part().as_str(), "xl/workbook.xml");
}

#[test]
fn rejects_missing_root_relationships_when_content_types_cannot_resolve_workbook() {
    let mut entries = minimal_xlsx_entries();
    entries.remove(1);
    entries[0] = TestEntry::new(
        "[Content_Types].xml",
        br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/></Types>"#.to_vec(),
    );
    assert_eq!(
        read_package(&build_zip(&entries), &Limits::default()),
        Err(OoxmlError::MissingRootRelationships)
    );
}

#[test]
fn rejects_zip_entry_names_that_are_invalid_absolute_or_backslash() {
    for (entry_name, reason) in [
        ("../escape.xml", "traversal"),
        ("/xl/workbook.xml", "absolute"),
        ("xl\\workbook.xml", "backslash"),
        ("C:/workbook.xml", "colon"),
        ("xl/%2e%2e/workbook.xml", "encoded"),
    ] {
        let bytes = build_zip(&[TestEntry::stored(entry_name, b"payload".to_vec())]);
        let result = read_package(&bytes, &Limits::default());
        assert!(
            matches!(result, Err(OoxmlError::InvalidPartName { .. })),
            "{reason}: expected InvalidPartName, got {result:?}"
        );
    }
}

#[test]
fn rejects_duplicate_names_and_case_conflicts() {
    let zip = build_zip(&[
        TestEntry::stored("a.xml", b"one".to_vec()),
        TestEntry::stored("b.xml", b"two".to_vec()),
    ]);
    let mut duplicate = zip.clone();
    replace_all(&mut duplicate, b"b.xml", b"a.xml");
    assert_eq!(
        read_package(&duplicate, &Limits::default()),
        Err(OoxmlError::DuplicateZipEntry)
    );

    let conflict = build_zip(&[
        TestEntry::stored("xl/A.xml", b"upper".to_vec()),
        TestEntry::stored("xl/a.xml", b"lower".to_vec()),
    ]);
    assert_eq!(
        read_package(&conflict, &Limits::default()),
        Err(OoxmlError::CaseConflict {
            existing: "xl/A.xml".to_owned(),
            incoming: "xl/a.xml".to_owned()
        })
    );
}

#[test]
fn rejects_encrypted_zip_entries_unsupported_compression_and_crc_mismatch() {
    let stored = build_zip(&[TestEntry::stored("xl/workbook.xml", b"payload".to_vec())]);

    let mut encrypted = stored.clone();
    patch_flags(&mut encrypted, 0x0001);
    assert_eq!(
        read_package(&encrypted, &Limits::default()),
        Err(OoxmlError::EncryptedEntry {
            part: "xl/workbook.xml".to_owned()
        })
    );

    let mut unsupported = stored.clone();
    patch_compression(&mut unsupported, 12);
    assert_eq!(
        read_package(&unsupported, &Limits::default()),
        Err(OoxmlError::UnsupportedCompression {
            part: "xl/workbook.xml".to_owned(),
            method: 12
        })
    );

    let mut crc_bad = stored.clone();
    let payload_start = find_all(&crc_bad, b"payload")
        .first()
        .copied()
        .expect("payload bytes");
    crc_bad[payload_start] ^= 0xFF;
    assert!(matches!(
        read_package(&crc_bad, &Limits::default()),
        Err(OoxmlError::CrcMismatch { ref part, .. }) if part == "xl/workbook.xml"
    ));
}

#[test]
fn enforces_archive_entry_part_and_total_limits() {
    let bytes = minimal_xlsx_bytes();
    let size = bytes.len() as u64;

    assert_eq!(
        read_package(&bytes, &Limits::default().with_max_archive_bytes(size - 1)),
        Err(OoxmlError::ArchiveTooLarge {
            size,
            limit: size - 1
        })
    );
    assert_eq!(
        read_package(&bytes, &Limits::default().with_max_archive_entries(2)),
        Err(OoxmlError::TooManyEntries { count: 5, limit: 2 })
    );
    let result = read_package(&bytes, &Limits::default().with_max_entry_bytes(5));
    assert!(matches!(
        result,
        Err(OoxmlError::PartTooLarge { limit: 5, .. })
    ));
    let result = read_package(&bytes, &Limits::default().with_max_uncompressed_bytes(10));
    assert!(matches!(
        result,
        Err(OoxmlError::TotalUncompressedTooLarge { limit: 10, .. })
    ));
    assert_eq!(
        read_package(&bytes, &Limits::default().with_max_archive_bytes(0)),
        Err(OoxmlError::InvalidLimits {
            field: "max_archive_bytes"
        })
    );
}

#[test]
fn rejects_highly_compressible_zip_bomb_without_allocating_limit_excess() {
    let bomb_payload = vec![b'A'; 1024 * 1024];
    let bytes = build_zip(&[TestEntry::new("bomb.bin", bomb_payload)]);
    assert!(bytes.len() < 4 * 1024, "bomb should compress well");
    let limits = Limits::default().with_max_entry_bytes(64 * 1024);
    let result = read_package(&bytes, &limits);
    assert!(matches!(
        result,
        Err(OoxmlError::PartTooLarge { limit: 65_536, .. })
    ));

    let limits = Limits::default()
        .with_max_entry_bytes(2 * 1024 * 1024)
        .with_max_uncompressed_bytes(64 * 1024);
    let result = read_package(&bytes, &limits);
    assert!(matches!(
        result,
        Err(OoxmlError::TotalUncompressedTooLarge { limit: 65_536, .. })
    ));
}

#[test]
fn directory_entries_are_validated_and_skipped() {
    let mut entries = vec![TestEntry::stored("xl/", Vec::new())];
    entries.extend(minimal_xlsx_entries());
    let bytes = build_zip(&entries);
    let package = read_package(&bytes, &Limits::default()).expect("package with dir entry");
    assert_eq!(package.package().len(), 5);
    assert!(package.package().part_by_name("xl/").is_none());
    assert_eq!(package.emit().expect("F0"), bytes);

    let bad_dir = build_zip(&[TestEntry::stored("../", Vec::new())]);
    assert!(matches!(
        read_package(&bad_dir, &Limits::default()),
        Err(OoxmlError::InvalidPartName { .. })
    ));
}
