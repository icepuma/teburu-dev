//! Integration tests for the raw OPC package engine, detection, and emission.

use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use teburu_core::{
    CompressionMethod as CoreCompression, Limits, Package, PackagePart, PartName, PartRole,
    ZipEntryMetadata, sha256_hex,
};
use teburu_ooxml::{
    CONTENT_TYPE_WORKBOOK_XLSB, CONTENT_TYPE_WORKBOOK_XLSM, CONTENT_TYPE_WORKBOOK_XLSX,
    CONTENT_TYPE_WORKBOOK_XLTM, CONTENT_TYPE_WORKBOOK_XLTX, FormatDetection, NamespaceFlavor,
    OoxmlError, OoxmlWorkbookKind, RelationshipSource, RelationshipTarget, detect_format,
    emit_package, read_package, read_package_owned, relationships_part_for_part,
    source_for_relationships_part,
};
use zip::write::FullFileOptions;
use zip::{DateTime, ZipArchive, ZipWriter};

#[derive(Clone)]
struct TestEntry {
    name: String,
    data: Vec<u8>,
    compression: zip::CompressionMethod,
    timestamp: Option<DateTime>,
    comment: Option<String>,
    extra: Option<(u16, Vec<u8>)>,
}

impl TestEntry {
    fn new(name: impl Into<String>, data: impl Into<Vec<u8>>) -> Self {
        Self {
            name: name.into(),
            data: data.into(),
            compression: zip::CompressionMethod::Deflated,
            timestamp: None,
            comment: None,
            extra: None,
        }
    }

    fn stored(name: impl Into<String>, data: impl Into<Vec<u8>>) -> Self {
        Self {
            compression: zip::CompressionMethod::Stored,
            ..Self::new(name, data)
        }
    }

    fn with_timestamp(mut self, timestamp: DateTime) -> Self {
        self.timestamp = Some(timestamp);
        self
    }

    fn with_comment(mut self, comment: impl Into<String>) -> Self {
        self.comment = Some(comment.into());
        self
    }

    fn with_extra(mut self, header_id: u16, data: impl Into<Vec<u8>>) -> Self {
        self.extra = Some((header_id, data.into()));
        self
    }
}

fn build_zip(entries: &[TestEntry]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for entry in entries {
        let mut options = FullFileOptions::default().compression_method(entry.compression);
        if let Some(timestamp) = entry.timestamp {
            options = options.last_modified_time(timestamp);
        }
        if let Some(comment) = &entry.comment {
            options = options.with_file_comment(comment.clone());
        }
        if let Some((header_id, data)) = &entry.extra {
            options
                .add_extra_field(*header_id, data.clone(), false)
                .expect("valid extra field");
        }
        writer
            .start_file(entry.name.as_str(), options)
            .expect("start file");
        writer.write_all(&entry.data).expect("write payload");
    }
    writer.finish().expect("finish zip").into_inner()
}

fn build_zip_with_comment(entries: &[TestEntry], comment: &str) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    writer.set_comment(comment).expect("set archive comment");
    for entry in entries {
        let mut options = FullFileOptions::default().compression_method(entry.compression);
        if let Some(timestamp) = entry.timestamp {
            options = options.last_modified_time(timestamp);
        }
        if let Some(comment) = &entry.comment {
            options = options.with_file_comment(comment.clone());
        }
        if let Some((header_id, data)) = &entry.extra {
            options
                .add_extra_field(*header_id, data.clone(), false)
                .expect("valid extra field");
        }
        writer
            .start_file(entry.name.as_str(), options)
            .expect("start file");
        writer.write_all(&entry.data).expect("write payload");
    }
    writer.finish().expect("finish zip").into_inner()
}

fn content_types_xml(workbook_content_type: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/xl/workbook.xml" ContentType="{workbook_content_type}"/>
<Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
</Types>"#
    )
}

fn root_rels_xml(rel_type_prefix: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="{rel_type_prefix}/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#
    )
}

fn workbook_rels_xml(rel_type_prefix: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="{rel_type_prefix}/worksheet" Target="worksheets/sheet1.xml"/>
</Relationships>"#
    )
}

fn workbook_xml(namespace: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="{namespace}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#
    )
}

fn minimal_xlsx_entries() -> Vec<TestEntry> {
    let transitional_rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    vec![
        TestEntry::new(
            "[Content_Types].xml",
            content_types_xml(CONTENT_TYPE_WORKBOOK_XLSX),
        ),
        TestEntry::new("_rels/.rels", root_rels_xml(transitional_rel)),
        TestEntry::new(
            "xl/_rels/workbook.xml.rels",
            workbook_rels_xml(transitional_rel),
        ),
        TestEntry::new(
            "xl/workbook.xml",
            workbook_xml("http://schemas.openxmlformats.org/spreadsheetml/2006/main"),
        ),
        TestEntry::stored(
            "xl/worksheets/sheet1.xml",
            br#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData/><row/></worksheet>"#.to_vec(),
        ),
    ]
}

fn minimal_xlsx_bytes() -> Vec<u8> {
    build_zip(&minimal_xlsx_entries())
}

fn workbook_entries(kind_content_type: &str, namespace: &str, rel_prefix: &str) -> Vec<TestEntry> {
    vec![
        TestEntry::new("[Content_Types].xml", content_types_xml(kind_content_type)),
        TestEntry::new("_rels/.rels", root_rels_xml(rel_prefix)),
        TestEntry::new(
            "xl/_rels/workbook.xml.rels",
            workbook_rels_xml(rel_prefix),
        ),
        TestEntry::new("xl/workbook.xml", workbook_xml(namespace)),
        TestEntry::stored(
            "xl/worksheets/sheet1.xml",
            r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"/>"#
                .as_bytes()
                .to_vec(),
        ),
    ]
}

fn wild_path(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/wild/demo-set-1")
        .join(relative)
}

fn read_wild(relative: &str) -> Option<Vec<u8>> {
    std::fs::read(wild_path(relative)).ok()
}

fn find_all(haystack: &[u8], needle: &[u8]) -> Vec<usize> {
    let mut positions = Vec::new();
    if needle.is_empty() || haystack.len() < needle.len() {
        return positions;
    }
    let mut start = 0;
    while start + needle.len() <= haystack.len() {
        if let Some(offset) = haystack[start..]
            .windows(needle.len())
            .position(|window| window == needle)
        {
            positions.push(start + offset);
            start += offset + 1;
        } else {
            break;
        }
    }
    positions
}

fn replace_all(haystack: &mut [u8], needle: &[u8], replacement: &[u8]) {
    assert_eq!(needle.len(), replacement.len());
    for position in find_all(haystack, needle) {
        haystack[position..position + needle.len()].copy_from_slice(replacement);
    }
}

fn patch_flags(bytes: &mut [u8], flag: u16) {
    // Single-entry archives have a local header at 0 and one central header.
    bytes[6] |= (flag & 0x00FF) as u8;
    bytes[7] |= (flag >> 8) as u8;
    let central = find_all(bytes, b"PK\x01\x02")
        .first()
        .copied()
        .expect("central directory header");
    bytes[central + 8] |= (flag & 0x00FF) as u8;
    bytes[central + 9] |= (flag >> 8) as u8;
}

fn patch_compression(bytes: &mut [u8], method: u16) {
    let method_le = method.to_le_bytes();
    bytes[8..10].copy_from_slice(&method_le);
    let central = find_all(bytes, b"PK\x01\x02")
        .first()
        .copied()
        .expect("central directory header");
    bytes[central + 10..central + 12].copy_from_slice(&method_le);
}

fn custom_timestamp() -> DateTime {
    DateTime::from_date_and_time(2024, 5, 6, 7, 8, 10).expect("valid timestamp")
}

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

fn collect_wild_workbooks(directory: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_wild_workbooks(&path, out);
        } else if path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                matches!(
                    extension.to_ascii_lowercase().as_str(),
                    "xlsx" | "xlsm" | "xltx" | "xltm"
                )
            })
        {
            out.push(path);
        }
    }
}

#[test]
fn reads_all_wild_corpus_workbooks_parse_only_or_fail_with_typed_errors() {
    let root = wild_path("");
    if !root.is_dir() {
        return;
    }
    let mut files = Vec::new();
    collect_wild_workbooks(&root, &mut files);
    assert!(!files.is_empty(), "wild corpus fixtures should be present");
    for path in files {
        let bytes = std::fs::read(&path).expect("read wild fixture");
        match read_package(&bytes, &Limits::default()) {
            Ok(package) => {
                assert_eq!(
                    package.emit().expect("F0 emit"),
                    bytes,
                    "{}",
                    path.display()
                );
                assert!(package.capabilities().part_count > 0, "{}", path.display());
            }
            Err(error) => {
                assert!(
                    !error.to_string().is_empty(),
                    "{}: typed error should have a message",
                    path.display()
                );
            }
        }
    }
}

#[test]
fn dirty_emit_on_wild_strict_fixture_preserves_untouched_parts() {
    let Some(bytes) = read_wild("poi/SampleSS.strict.xlsx") else {
        return;
    };
    let mut package = read_package(&bytes, &Limits::default()).expect("strict fixture");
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
    assert!(package
        .replace_part_payload(
            "xl/worksheets/sheet1.xml",
            r#"<?xml version="1.0"?><worksheet xmlns="http://purl.oclc.org/ooxml/spreadsheetml/main"/>"#
                .as_bytes()
                .to_vec(),
        )
        .expect("replace sheet"));
    let emitted = package.emit().expect("emit dirty wild fixture");
    let reimported = read_package(&emitted, &Limits::default()).expect("reimport");
    assert_eq!(reimported.package().len(), before.len());
    for (index, part) in reimported.package().parts().iter().enumerate() {
        let (name, payload, metadata) = &before[index];
        assert_eq!(part.name().as_str(), name);
        if name == "xl/worksheets/sheet1.xml" {
            assert!(part.payload().starts_with(b"<?xml"));
        } else {
            assert_eq!(part.payload(), payload.as_slice());
            let actual = part.metadata();
            assert_eq!(actual.crc32, metadata.crc32);
            assert_eq!(actual.compressed_size, metadata.compressed_size);
            assert_eq!(actual.uncompressed_size, metadata.uncompressed_size);
            assert_eq!(actual.compression_method, metadata.compression_method);
            assert_eq!(actual.dos_time, metadata.dos_time);
            assert_eq!(actual.dos_date, metadata.dos_date);
            assert_eq!(actual.comment, metadata.comment);
            assert_eq!(actual.extra, metadata.extra);
        }
    }
}

#[test]
fn reads_wild_adversarial_xxe_fixture_safely_if_present() {
    let Some(bytes) = read_wild("poi/adversarial/xxe_in_schema.xlsx") else {
        return;
    };
    match read_package(&bytes, &Limits::default()) {
        Ok(package) => {
            assert_eq!(package.emit().expect("F0"), bytes);
        }
        Err(error) => {
            assert!(!error.to_string().is_empty());
        }
    }
}
