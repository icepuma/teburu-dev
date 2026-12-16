use super::*;

#[test]
fn preserves_unknown_parts_and_reports_opaque_capabilities() {
    let mut entries = minimal_xlsx_entries();
    entries.push(TestEntry::stored(
        "custom/opaque.bin",
        b"\x00\x01opaque".to_vec(),
    ));
    entries.push(TestEntry::new(
        "xl/externalLinks/externalLink1.xml",
        b"<externalLink/>".to_vec(),
    ));
    entries.push(TestEntry::new(
        "xl/charts/chart1.xml",
        b"<chartSpace/>".to_vec(),
    ));
    entries.push(TestEntry::new(
        "xl/pivotTables/pivotTable1.xml",
        b"<pivotTableDefinition/>".to_vec(),
    ));
    entries.push(TestEntry::new("xl/tables/table1.xml", b"<table/>".to_vec()));
    let bytes = build_zip(&entries);
    let package = read_package(&bytes, &Limits::default()).expect("package");
    assert_eq!(
        package
            .package()
            .part_by_name("custom/opaque.bin")
            .expect("opaque part")
            .payload(),
        b"\x00\x01opaque"
    );
    assert_eq!(
        package
            .package()
            .part_by_name("custom/opaque.bin")
            .expect("opaque part")
            .role(),
        None
    );
    let capabilities = package.capabilities();
    assert_eq!(
        capabilities.opaque_parts,
        vec![PartName::new("custom/opaque.bin").expect("part")]
    );
    assert_eq!(capabilities.opaque_part_count(), 1);
    assert!(capabilities.has_external_links);
    assert!(capabilities.has_charts);
    assert!(capabilities.has_pivot_tables);
    assert!(capabilities.has_tables);
    assert_eq!(package.emit().expect("F0"), bytes);
}

#[test]
fn exposes_raw_vba_project_read_only() {
    let mut entries = workbook_entries(
        CONTENT_TYPE_WORKBOOK_XLSM,
        "http://schemas.openxmlformats.org/spreadsheetml/2006/main",
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    );
    let vba_bytes = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1fake-vba-project".to_vec();
    entries.push(TestEntry::stored("xl/vbaProject.bin", vba_bytes.clone()));
    let bytes = build_zip(&entries);
    let package = read_package(&bytes, &Limits::default()).expect("xlsm");
    assert_eq!(package.kind(), OoxmlWorkbookKind::Xlsm);
    assert!(package.capabilities().has_vba_project);
    assert_eq!(
        package.package().vba_project_bytes(),
        Some(vba_bytes.as_slice())
    );
    assert_eq!(package.vba_project_bytes(), Some(vba_bytes.as_slice()));
    let view = package.vba_project().expect("vba view");
    assert_eq!(view.name().as_str(), "xl/vbaProject.bin");
    assert_eq!(view.bytes(), vba_bytes.as_slice());
    assert_eq!(view.len(), vba_bytes.len());
    assert!(!view.is_empty());
    assert_eq!(view.sha256(), sha256_hex(&vba_bytes));
    assert_eq!(package.emit().expect("F0"), bytes);

    let mut dirty = package;
    assert!(
        dirty
            .replace_part_payload("xl/workbook.xml", b"<workbook/>".to_vec())
            .expect("replace")
    );
    let emitted = dirty.emit().expect("emit dirty");
    let reimported = read_package(&emitted, &Limits::default()).expect("reimport");
    assert_eq!(
        reimported.package().vba_project_bytes(),
        Some(vba_bytes.as_slice())
    );
}

#[test]
fn emits_original_bytes_exactly_for_pristine_package() {
    let entries = vec![
        TestEntry::stored("xl/", Vec::new()),
        TestEntry::new(
            "[Content_Types].xml",
            content_types_xml(CONTENT_TYPE_WORKBOOK_XLSX),
        ),
        TestEntry::new(
            "_rels/.rels",
            root_rels_xml("http://schemas.openxmlformats.org/officeDocument/2006/relationships"),
        ),
        TestEntry::new(
            "xl/_rels/workbook.xml.rels",
            workbook_rels_xml("http://schemas.openxmlformats.org/officeDocument/2006/relationships"),
        ),
        TestEntry::new(
            "xl/workbook.xml",
            workbook_xml("http://schemas.openxmlformats.org/spreadsheetml/2006/main"),
        ),
        TestEntry::new(
            "xl/worksheets/sheet1.xml",
            b"<?xml version=\"1.0\"?><worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"/>".to_vec(),
        ),
    ];
    let bytes = build_zip_with_comment(&entries, "archive comment");
    let package = read_package(&bytes, &Limits::default()).expect("package");
    assert_eq!(
        package.archive_comment(),
        Some(b"archive comment".as_slice())
    );
    assert_eq!(package.emit_original(), Some(bytes.as_slice()));
    assert_eq!(package.emit().expect("emit"), bytes);
}

#[test]
fn noop_replace_keeps_package_pristine_and_emits_f0() {
    let bytes = minimal_xlsx_bytes();
    let mut package = read_package(&bytes, &Limits::default()).expect("package");
    let sheet = package
        .package()
        .part_by_name("xl/worksheets/sheet1.xml")
        .expect("sheet")
        .payload()
        .to_vec();
    assert!(
        !package
            .replace_part_payload("xl/worksheets/sheet1.xml", sheet)
            .expect("replace")
    );
    assert!(package.is_pristine());
    assert_eq!(package.emit_original(), Some(bytes.as_slice()));
    assert_eq!(package.emit().expect("emit"), bytes);
    assert_eq!(
        package.replace_part_payload("missing.xml", b"x".to_vec()),
        Err(OoxmlError::PartNotFound {
            name: "missing.xml".to_owned()
        })
    );
}

#[test]
fn dirty_replace_preserves_untouched_payloads_order_and_metadata() {
    let timestamp = custom_timestamp();
    let entries = vec![
        TestEntry::stored("[Content_Types].xml", content_types_xml(CONTENT_TYPE_WORKBOOK_XLSX))
            .with_timestamp(timestamp)
            .with_comment("content types")
            .with_extra(0xCAFE, b"ct-extra".to_vec()),
        TestEntry::new(
            "_rels/.rels",
            root_rels_xml("http://schemas.openxmlformats.org/officeDocument/2006/relationships"),
        )
        .with_timestamp(timestamp)
        .with_extra(0xBEEF, b"rels-extra".to_vec()),
        TestEntry::stored(
            "xl/_rels/workbook.xml.rels",
            workbook_rels_xml("http://schemas.openxmlformats.org/officeDocument/2006/relationships"),
        )
        .with_timestamp(timestamp),
        TestEntry::stored(
            "xl/workbook.xml",
            workbook_xml("http://schemas.openxmlformats.org/spreadsheetml/2006/main"),
        )
        .with_timestamp(timestamp)
        .with_comment("workbook comment")
        .with_extra(0x1234, b"workbook-extra".to_vec()),
        TestEntry::new(
            "xl/worksheets/sheet1.xml",
            b"<?xml version=\"1.0\"?><worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData/></worksheet>".to_vec(),
        )
        .with_comment("sheet comment")
        .with_extra(0x5678, b"sheet-extra".to_vec()),
        TestEntry::stored("xl/media/data.bin", b"binary\x00data".to_vec()),
    ];
    let bytes = build_zip_with_comment(&entries, "archive comment");
    let mut package = read_package(&bytes, &Limits::default()).expect("package");
    let original_names: Vec<String> = package
        .package()
        .parts()
        .iter()
        .map(|part| part.name().to_string())
        .collect();
    let original_metadata: Vec<ZipEntryMetadata> = package
        .package()
        .parts()
        .iter()
        .map(|part| part.metadata().clone())
        .collect();
    let original_payloads: Vec<Vec<u8>> = package
        .package()
        .parts()
        .iter()
        .map(|part| part.payload().to_vec())
        .collect();

    let new_sheet = b"<?xml version=\"1.0\"?><worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData><row r=\"1\"/></sheetData></worksheet>".to_vec();
    assert!(
        package
            .replace_part_payload("xl/worksheets/sheet1.xml", new_sheet.clone())
            .expect("replace")
    );
    assert!(!package.is_pristine());
    assert_eq!(package.emit_original(), None);

    let emitted = package.emit().expect("emit dirty");
    let reimported = read_package(&emitted, &Limits::default()).expect("reimport emitted");
    assert_eq!(
        reimported.archive_comment(),
        Some(b"archive comment".as_slice())
    );
    let names: Vec<&str> = reimported
        .package()
        .parts()
        .iter()
        .map(|part| part.name().as_str())
        .collect();
    assert_eq!(
        names,
        original_names
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
    );
    for (index, part) in reimported.package().parts().iter().enumerate() {
        if part.name().as_str() == "xl/worksheets/sheet1.xml" {
            assert_eq!(part.payload(), new_sheet.as_slice());
            assert_eq!(
                part.metadata().compression_method,
                CoreCompression::Deflated
            );
            assert_eq!(
                part.metadata().comment.as_deref(),
                Some(b"sheet comment".as_slice())
            );
            assert_eq!(part.metadata().dos_time, original_metadata[index].dos_time);
            assert_eq!(part.metadata().dos_date, original_metadata[index].dos_date);
            assert_eq!(part.metadata().extra, original_metadata[index].extra);
        } else {
            assert_eq!(part.payload(), original_payloads[index].as_slice());
            assert_eq!(part.metadata(), &original_metadata[index]);
        }
    }
    assert_eq!(reimported.emit().expect("F0 of emitted"), emitted);
}

#[test]
fn dirty_insert_and_remove_parts_preserve_order_and_metadata() {
    let mut entries = minimal_xlsx_entries();
    entries.push(TestEntry::stored(
        "xl/custom/remove-me.bin",
        b"remove me".to_vec(),
    ));
    let bytes = build_zip(&entries);
    let mut package = read_package(&bytes, &Limits::default()).expect("package");
    let timestamp = custom_timestamp();
    let added = PackagePart::new(
        PartName::new("xl/custom/added.bin").expect("part"),
        b"added payload".to_vec(),
    )
    .with_metadata(ZipEntryMetadata {
        compression_method: CoreCompression::Deflated,
        dos_time: timestamp.timepart(),
        dos_date: timestamp.datepart(),
        comment: Some(b"added note".to_vec()),
        extra: Some(vec![0x34, 0x12, 0x03, 0x00, b'a', b'b', b'c']),
        ..ZipEntryMetadata::default()
    });
    package.insert_part(added).expect("insert");
    package
        .remove_part("xl/custom/remove-me.bin")
        .expect("remove")
        .expect("removed part");

    let emitted = package.emit().expect("emit");
    let reimported = read_package(&emitted, &Limits::default()).expect("reimport");
    let names: Vec<&str> = reimported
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
            "xl/worksheets/sheet1.xml",
            "xl/custom/added.bin"
        ]
    );
    let added = reimported
        .package()
        .part_by_name("xl/custom/added.bin")
        .expect("added part");
    assert_eq!(added.payload(), b"added payload");
    assert_eq!(
        added.metadata().compression_method,
        CoreCompression::Deflated
    );
    assert_eq!(added.metadata().dos_time, timestamp.timepart());
    assert_eq!(added.metadata().dos_date, timestamp.datepart());
    assert_eq!(
        added.metadata().comment.as_deref(),
        Some(b"added note".as_slice())
    );
    assert_eq!(
        added.metadata().extra.as_deref(),
        Some(&[0x34, 0x12, 0x03, 0x00, b'a', b'b', b'c'][..])
    );
    assert!(
        reimported
            .package()
            .part_by_name("xl/custom/remove-me.bin")
            .is_none()
    );
}

#[test]
fn emit_errors_for_invalid_package_state_and_limits() {
    let limits = Limits::default();
    assert_eq!(
        emit_package(&Package::new(), &limits),
        Err(OoxmlError::EmptyPackage)
    );

    let no_ct = Package::from_parts(
        vec![PackagePart::new(
            PartName::new("xl/workbook.xml").expect("part"),
            b"<workbook/>".to_vec(),
        )],
        None,
    )
    .expect("package");
    assert_eq!(
        emit_package(&no_ct, &limits),
        Err(OoxmlError::MissingContentTypes)
    );

    let bytes = minimal_xlsx_bytes();
    let mut package = read_package(&bytes, &limits).expect("package");
    assert!(
        package
            .replace_part_payload("xl/workbook.xml", vec![b'x'; 100])
            .expect("replace")
    );
    assert!(matches!(
        package.emit_with_limits(&limits.clone().with_max_entry_bytes(10)),
        Err(OoxmlError::PartTooLarge { limit: 10, .. })
    ));
    assert!(matches!(
        package.emit_with_limits(&limits.clone().with_max_uncompressed_bytes(10)),
        Err(OoxmlError::PartTooLarge { .. } | OoxmlError::TotalUncompressedTooLarge { .. })
    ));
    assert!(matches!(
        package.emit_with_limits(&limits.clone().with_max_export_bytes(10)),
        Err(OoxmlError::ExportTooLarge { limit: 10, .. })
    ));
    assert!(matches!(
        package.emit_with_limits(&limits.clone().with_max_archive_entries(1)),
        Err(OoxmlError::TooManyEntries { limit: 1, .. })
    ));
    assert_eq!(
        package.emit_with_limits(&limits.clone().with_max_archive_bytes(0)),
        Err(OoxmlError::InvalidLimits {
            field: "max_archive_bytes"
        })
    );
}

#[test]
fn emit_rejects_unsupported_compression_encrypted_flag_and_bad_extra_on_rewrite() {
    let bytes = minimal_xlsx_bytes();
    let limits = Limits::default();

    for (metadata, check) in [
        (
            ZipEntryMetadata {
                compression_method: CoreCompression::Other(99),
                ..ZipEntryMetadata::default()
            },
            "compression",
        ),
        (
            ZipEntryMetadata {
                flags: 0x0001,
                ..ZipEntryMetadata::default()
            },
            "encrypted",
        ),
        (
            ZipEntryMetadata {
                extra: Some(vec![0x01, 0x02, 0x03]),
                ..ZipEntryMetadata::default()
            },
            "extra",
        ),
    ] {
        let mut package = read_package(&bytes, &limits).expect("package");
        let replacement = PackagePart::new(
            PartName::new("xl/workbook.xml").expect("part"),
            b"<workbook/>".to_vec(),
        )
        .with_metadata(metadata);
        package
            .package_mut()
            .replace_part(replacement)
            .expect("replace");
        let result = package.emit();
        match check {
            "compression" => assert!(matches!(
                result,
                Err(OoxmlError::UnsupportedCompression { method: 99, .. })
            )),
            "encrypted" => assert!(matches!(result, Err(OoxmlError::EncryptedEntry { .. }))),
            _ => assert!(matches!(
                result,
                Err(OoxmlError::InvalidEntryMetadata { .. })
            )),
        }
    }
}
