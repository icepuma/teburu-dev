use super::*;

#[test]
fn dirty_emit_preserves_valid_utf8_comment_and_skips_non_utf8_rewrite_comment() {
    let bytes = minimal_xlsx_bytes();
    let mut package = read_package(&bytes, &Limits::default()).expect("package");
    let replacement = PackagePart::new(
        PartName::new("xl/workbook.xml").expect("part"),
        b"<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"/>".to_vec(),
    )
    .with_metadata(ZipEntryMetadata {
        compression_method: CoreCompression::Stored,
        comment: Some(vec![0xFF, 0xFE]),
        ..ZipEntryMetadata::default()
    });
    package
        .package_mut()
        .replace_part(replacement)
        .expect("replace");
    let emitted = package.emit().expect("emit");
    let reimported = read_package(&emitted, &Limits::default()).expect("reimport");
    let workbook = reimported
        .package()
        .part_by_name("xl/workbook.xml")
        .expect("workbook");
    assert_eq!(workbook.metadata().comment, None);
    assert_eq!(
        workbook.metadata().compression_method,
        CoreCompression::Stored
    );
}

#[test]
fn tampered_duplicate_names_return_typed_error() {
    let bytes = build_zip(&[
        TestEntry::stored("a.txt", b"same-data".to_vec()),
        TestEntry::stored("b.txt", b"other".to_vec()),
    ]);
    let mut tampered = bytes;
    replace_all(&mut tampered, b"b.txt", b"a.txt");
    assert_eq!(
        read_package(&tampered, &Limits::default()),
        Err(OoxmlError::DuplicateZipEntry)
    );
}

#[test]
fn reads_wild_fixtures_and_emits_f0_exactly() {
    let cases: [(&str, OoxmlWorkbookKind, NamespaceFlavor); 4] = [
        (
            "opencalc/minimal.xlsx",
            OoxmlWorkbookKind::Xlsx,
            NamespaceFlavor::Transitional,
        ),
        (
            "formualizer/date1904_x15.xlsx",
            OoxmlWorkbookKind::Xlsx,
            NamespaceFlavor::Transitional,
        ),
        (
            "poi/SampleSS.strict.xlsx",
            OoxmlWorkbookKind::Xlsx,
            NamespaceFlavor::Strict,
        ),
        (
            "calamine/vba.xlsm",
            OoxmlWorkbookKind::Xlsm,
            NamespaceFlavor::Transitional,
        ),
    ];
    for (relative, kind, flavor) in cases {
        let Some(bytes) = read_wild(relative) else {
            continue;
        };
        let package = read_package(&bytes, &Limits::default())
            .unwrap_or_else(|error| panic!("{relative}: {error}"));
        assert_eq!(package.kind(), kind, "{relative}");
        assert_eq!(package.namespace_flavor(), flavor, "{relative}");
        assert_eq!(package.emit().expect("F0 emit"), bytes, "{relative}");
        assert_eq!(
            package.emit_original(),
            Some(bytes.as_slice()),
            "{relative}"
        );
        if relative.ends_with(".xlsm") {
            assert!(package.capabilities().has_vba_project, "{relative}");
            let vba = package.vba_project().expect("vba project");
            assert!(!vba.is_empty(), "{relative}");
            assert_eq!(vba.sha256(), sha256_hex(vba.bytes()), "{relative}");
        }
    }
}

#[test]
fn reads_wild_template_and_feature_fixtures() {
    let Some(template) = read_wild("poi/test.xltx") else {
        return;
    };
    let package = read_package(&template, &Limits::default()).expect("xltx");
    assert_eq!(package.kind(), OoxmlWorkbookKind::Xltx);
    assert_eq!(package.emit().expect("F0"), template);

    if let Some(bytes) = read_wild("wolfxl/external_links_basic.xlsx") {
        let package = read_package(&bytes, &Limits::default()).expect("external links");
        assert!(package.capabilities().has_external_links);
        assert_eq!(package.emit().expect("F0"), bytes);
    }
    if let Some(bytes) = read_wild("wolfxl/pivot_chart_slicers.xlsx") {
        let package = read_package(&bytes, &Limits::default()).expect("pivot/chart/slicer");
        assert!(package.capabilities().has_pivot_tables);
        assert!(package.capabilities().has_charts);
        assert!(package.capabilities().has_drawings);
        assert!(package.capabilities().has_tables);
        assert!(package.capabilities().has_slicers);
        assert_eq!(package.emit().expect("F0"), bytes);
    }
}

#[test]
fn rejects_safe_wild_adversarial_fixtures_with_typed_errors() {
    let Some(path_traversal) = read_wild("opencalc/adversarial/path-traversal.xlsx") else {
        return;
    };
    assert!(matches!(
        read_package(&path_traversal, &Limits::default()),
        Err(OoxmlError::InvalidPartName { .. })
    ));

    let Some(missing_ct) = read_wild("opencalc/adversarial/content-types-missing.xlsx") else {
        return;
    };
    assert_eq!(
        read_package(&missing_ct, &Limits::default()),
        Err(OoxmlError::MissingContentTypes)
    );

    let Some(missing_target) = read_wild("opencalc/adversarial/rel-target-missing.xlsx") else {
        return;
    };
    assert!(matches!(
        read_package(&missing_target, &Limits::default()),
        Err(OoxmlError::MissingRelationshipTarget { .. })
    ));

    let Some(encrypted_aes) = read_wild("excelize/adversarial/encryptAES.xlsx") else {
        return;
    };
    assert_eq!(
        read_package(&encrypted_aes, &Limits::default()),
        Err(OoxmlError::OleOrEncryptedContainer)
    );

    let Some(password_protected) = read_wild("calamine/password_protected.xlsx") else {
        return;
    };
    assert_eq!(
        read_package(&password_protected, &Limits::default()),
        Err(OoxmlError::OleOrEncryptedContainer)
    );

    let Some(backslash) = read_wild("calamine/backward_slash_part_name.xlsx") else {
        return;
    };
    assert!(matches!(
        read_package(&backslash, &Limits::default()),
        Err(OoxmlError::InvalidPartName { .. })
    ));
}

#[test]
fn writer_roundtrip_preserves_unchanged_archive_metadata_when_rewriting_one_part() {
    let timestamp = custom_timestamp();
    let entries = vec![
        TestEntry::stored("[Content_Types].xml", content_types_xml(CONTENT_TYPE_WORKBOOK_XLSX))
            .with_timestamp(timestamp)
            .with_comment("ct comment")
            .with_extra(0xCAFE, b"ct-extra".to_vec()),
        TestEntry::new(
            "_rels/.rels",
            root_rels_xml("http://schemas.openxmlformats.org/officeDocument/2006/relationships"),
        )
        .with_timestamp(timestamp),
        TestEntry::stored(
            "xl/_rels/workbook.xml.rels",
            workbook_rels_xml("http://schemas.openxmlformats.org/officeDocument/2006/relationships"),
        )
        .with_timestamp(timestamp),
        TestEntry::stored(
            "xl/workbook.xml",
            workbook_xml("http://schemas.openxmlformats.org/spreadsheetml/2006/main"),
        )
        .with_timestamp(timestamp),
        TestEntry::new(
            "xl/worksheets/sheet1.xml",
            b"<?xml version=\"1.0\"?><worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"/>".to_vec(),
        )
        .with_timestamp(timestamp),
    ];
    let original = build_zip(&entries);
    let mut package = read_package(&original, &Limits::default()).expect("package");
    let before: Vec<(String, Vec<u8>, ZipEntryMetadata)> = package
        .package()
        .parts()
        .iter()
        .map(|part| {
            (
                part.name().to_string(),
                part.payload().to_vec(),
                part.metadata().clone(),
            )
        })
        .collect();

    package
        .replace_part_payload("xl/workbook.xml", b"<workbook/>".to_vec())
        .expect("replace");
    let emitted = package.emit().expect("emit");
    let reimported = read_package(&emitted, &Limits::default()).expect("reimport");
    for (index, part) in reimported.package().parts().iter().enumerate() {
        let (name, payload, metadata) = &before[index];
        assert_eq!(part.name().as_str(), name);
        if name == "xl/workbook.xml" {
            assert_eq!(part.payload(), b"<workbook/>");
        } else {
            assert_eq!(part.payload(), payload.as_slice());
            assert_eq!(part.metadata(), metadata);
        }
    }
}

#[test]
fn zip_archive_reader_can_read_emitted_dirty_archive_with_std_zip_api() {
    let bytes = minimal_xlsx_bytes();
    let mut package = read_package(&bytes, &Limits::default()).expect("package");
    package
        .replace_part_payload("xl/worksheets/sheet1.xml", b"<worksheet/>".to_vec())
        .expect("replace");
    let emitted = package.emit().expect("emit");
    let mut archive = ZipArchive::new(Cursor::new(emitted)).expect("read emitted zip");
    let mut payload = String::new();
    archive
        .by_name("xl/worksheets/sheet1.xml")
        .expect("sheet")
        .read_to_string(&mut payload)
        .expect("read sheet");
    assert_eq!(payload, "<worksheet/>");
    assert_eq!(archive.len(), 5);
}

#[test]
fn package_wrapper_accessors_and_into_package_roundtrip() {
    let bytes = minimal_xlsx_bytes();
    let package = read_package(&bytes, &Limits::default()).expect("package");
    assert_eq!(package.limits(), &Limits::default());
    assert!(package.has_original_archive());
    assert_eq!(package.original_archive(), Some(bytes.as_slice()));
    assert_eq!(package.opc(), package.metadata());
    assert_eq!(package.info().kind(), OoxmlWorkbookKind::Xlsx);
    assert_eq!(package.info().format(), package.format());
    assert!(
        package
            .content_type_for(&PartName::new("xl/workbook.xml").expect("part"))
            .is_some()
    );
    let core_package = package.into_package();
    assert_eq!(core_package.original_archive(), Some(bytes.as_slice()));
    assert!(core_package.is_pristine());
}
