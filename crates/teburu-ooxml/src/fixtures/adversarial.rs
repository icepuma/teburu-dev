//! Deterministic adversarial synthetic fixtures (M3-27).
//!
//! These helpers build intentionally hostile or corrupt inputs for typed
//! rejection and bounded-resource tests. They are never meant to be opened by
//! desktop applications.

use crate::detect::{NamespaceFlavor, OLE_CFB_MAGIC, OoxmlWorkbookKind};
use crate::error::OoxmlResult;
use crate::fixtures::workbook::WorkbookFixtureBuilder;
use crate::fixtures::zip::{RawZipBuilder, RawZipEntry};

fn minimal_builder() -> WorkbookFixtureBuilder {
    WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional)
}

/// Returns a minimal `.xlsx` fixture (`Sheet1` containing `A1 = 42`? no, empty
/// minimal sheet) for tests.
///
/// # Errors
///
/// Returns typed errors from the fixture builder.
pub fn minimal_xlsx_fixture() -> OoxmlResult<Vec<u8>> {
    minimal_builder().build()
}

/// Returns a synthetic OLE/CFB container beginning with the CFB magic followed
/// by deterministic zero bytes (models an encrypted Office wrapper / `.xls`).
#[must_use]
pub fn encrypted_ole_fixture() -> Vec<u8> {
    let mut bytes = OLE_CFB_MAGIC.to_vec();
    bytes.resize(512, 0);
    bytes
}

/// Returns a structurally valid workbook package with an extra highly
/// compressible part of `uncompressed_size` zero bytes (ZIP-bomb payload).
///
/// Callers should read it with tight [`teburu_core::Limits`] to assert fail-closed
/// rejection without unbounded allocation.
///
/// # Errors
///
/// Returns typed errors from the fixture builder.
pub fn zip_bomb_fixture(uncompressed_size: usize) -> OoxmlResult<Vec<u8>> {
    let mut builder = minimal_builder();
    builder.add_opaque_part(
        "xl/bomb.bin",
        "application/octet-stream",
        vec![0u8; uncompressed_size],
    );
    builder.build()
}

/// Returns a package whose worksheet XML is malformed (truncated markup).
///
/// # Errors
///
/// Returns typed errors from the fixture builder.
pub fn malformed_sheet_xml_fixture() -> OoxmlResult<Vec<u8>> {
    let mut builder = minimal_builder();
    builder.override_part(
        "xl/worksheets/sheet1.xml",
        br#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1"><v>1</v></c>"#,
    );
    builder.build()
}

/// Returns a package whose workbook XML contains a DTD declaration.
///
/// # Errors
///
/// Returns typed errors from the fixture builder.
pub fn dtd_workbook_fixture() -> OoxmlResult<Vec<u8>> {
    let mut builder = minimal_builder();
    builder.override_part(
        "xl/workbook.xml",
        br#"<?xml version="1.0"?><!DOCTYPE workbook [<!ENTITY x "y">]><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
    );
    builder.build()
}

/// Returns a package whose workbook XML declares an external entity (XXE).
///
/// # Errors
///
/// Returns typed errors from the fixture builder.
pub fn xxe_workbook_fixture() -> OoxmlResult<Vec<u8>> {
    let mut builder = minimal_builder();
    builder.override_part(
        "xl/workbook.xml",
        br#"<?xml version="1.0"?><!DOCTYPE workbook [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="&xxe;" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
    );
    builder.build()
}

/// Returns a package whose worksheet XML contains a billion-laughs DTD entity
/// chain.
///
/// # Errors
///
/// Returns typed errors from the fixture builder.
pub fn billion_laughs_sheet_fixture() -> OoxmlResult<Vec<u8>> {
    let mut builder = minimal_builder();
    let laughs = r#"<?xml version="1.0"?><!DOCTYPE worksheet [<!ENTITY a "aaaaaaaaaa"><!ENTITY b "&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;"><!ENTITY c "&b;&b;&b;&b;&b;&b;&b;&b;&b;&b;"><!ENTITY d "&c;&c;&c;&c;&c;&c;&c;&c;&c;&c;">]><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>&d;</t></is></c></row></sheetData></worksheet>"#;
    builder.override_part("xl/worksheets/sheet1.xml", laughs);
    builder.build()
}

/// Returns a raw ZIP archive whose only entry has the supplied name (for
/// traversal/absolute/backslash/percent-encoded name rejection tests).
///
/// # Errors
///
/// Returns typed errors from the raw ZIP builder.
pub fn invalid_name_zip_fixture(name: &str) -> OoxmlResult<Vec<u8>> {
    RawZipBuilder::new()
        .entry(name, b"payload".to_vec())
        .build()
}

/// Returns a raw ZIP archive with an absolute entry name (`/xl/evil.xml`).
///
/// # Errors
///
/// Returns typed errors from the raw ZIP builder.
pub fn absolute_name_zip_fixture() -> OoxmlResult<Vec<u8>> {
    invalid_name_zip_fixture("/xl/evil.xml")
}

/// Returns a raw ZIP archive with a path-traversal entry name.
///
/// # Errors
///
/// Returns typed errors from the raw ZIP builder.
pub fn path_traversal_zip_fixture() -> OoxmlResult<Vec<u8>> {
    invalid_name_zip_fixture("../../escaped.xml")
}

/// Returns a raw ZIP archive with duplicate entry names.
///
/// # Errors
///
/// Returns typed errors from the raw ZIP builder.
pub fn duplicate_entry_zip_fixture() -> OoxmlResult<Vec<u8>> {
    RawZipBuilder::new()
        .entry("xl/workbook.xml", b"one".to_vec())
        .entry("xl/workbook.xml", b"two".to_vec())
        .build()
}

/// Returns a raw ZIP archive with case-conflicting entry names.
///
/// # Errors
///
/// Returns typed errors from the raw ZIP builder.
pub fn case_conflict_zip_fixture() -> OoxmlResult<Vec<u8>> {
    RawZipBuilder::new()
        .entry("xl/workbook.xml", b"one".to_vec())
        .entry("xl/Workbook.xml", b"two".to_vec())
        .build()
}

/// Returns a raw ZIP archive with an entry using unsupported compression
/// method `99`.
///
/// # Errors
///
/// Returns typed errors from the raw ZIP builder.
pub fn unsupported_compression_zip_fixture() -> OoxmlResult<Vec<u8>> {
    RawZipBuilder::new()
        .add_raw_entry(RawZipEntry::stored("xl/data.xml", b"x".to_vec()).with_method(99))
        .build()
}

/// Returns a raw ZIP archive with the ZIP encryption flag set on an entry.
///
/// # Errors
///
/// Returns typed errors from the raw ZIP builder.
pub fn encrypted_entry_zip_fixture() -> OoxmlResult<Vec<u8>> {
    RawZipBuilder::new()
        .add_raw_entry(RawZipEntry::stored("xl/data.xml", b"x".to_vec()).with_flags(0x0001))
        .build()
}

/// Returns a raw ZIP archive with a deliberately wrong CRC-32.
///
/// # Errors
///
/// Returns typed errors from the raw ZIP builder.
pub fn crc_mismatch_zip_fixture() -> OoxmlResult<Vec<u8>> {
    RawZipBuilder::new()
        .add_raw_entry(RawZipEntry::stored("xl/data.xml", b"hello".to_vec()).with_crc32(0))
        .build()
}

/// Returns a raw ZIP archive with `count` distinct stored entries.
///
/// # Errors
///
/// Returns typed errors from the raw ZIP builder (for example when `count`
/// exceeds the 16-bit entry count).
pub fn many_entries_zip_fixture(count: usize) -> OoxmlResult<Vec<u8>> {
    let mut builder = RawZipBuilder::new();
    for index in 0..count {
        builder.entry(format!("part{index}.xml"), b"x".to_vec());
    }
    builder.build()
}

/// Returns a raw ZIP archive with a corrupted EOCD declared entry count.
///
/// # Errors
///
/// Returns typed errors from the raw ZIP builder.
pub fn corrupt_entry_count_zip_fixture(declared_count: u16) -> OoxmlResult<Vec<u8>> {
    RawZipBuilder::new()
        .entry("xl/data.xml", b"x".to_vec())
        .override_eocd_entry_count(declared_count)
        .build()
}

/// Returns a package with a content-type override pointing at a missing part.
///
/// # Errors
///
/// Returns typed errors from the fixture builder.
pub fn corrupt_content_types_fixture() -> OoxmlResult<Vec<u8>> {
    let mut builder = minimal_builder();
    builder.override_part(
        "[Content_Types].xml",
        r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/missing.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#,
    );
    builder.build()
}

/// Returns a package whose workbook relationships target a missing worksheet.
///
/// # Errors
///
/// Returns typed errors from the fixture builder.
pub fn corrupt_relationships_fixture() -> OoxmlResult<Vec<u8>> {
    let mut builder = minimal_builder();
    builder.override_part(
        "xl/_rels/workbook.xml.rels",
        r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/missing.xml"/></Relationships>"#,
    );
    builder.build()
}

/// Returns a package with a duplicate relationship id in workbook
/// relationships.
///
/// # Errors
///
/// Returns typed errors from the fixture builder.
pub fn duplicate_relationship_id_fixture() -> OoxmlResult<Vec<u8>> {
    let mut builder = minimal_builder();
    builder.override_part(
        "xl/_rels/workbook.xml.rels",
        r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#,
    );
    builder.build()
}

/// Returns a package with a synthetic `_xmlsignatures/*` marker.
///
/// # Errors
///
/// Returns typed errors from the fixture builder.
pub fn signed_package_fixture() -> OoxmlResult<Vec<u8>> {
    let mut builder = minimal_builder();
    builder.enable_signature_marker();
    builder.build()
}

/// Returns a package truncated to `keep_bytes` from a valid minimal archive.
///
/// # Errors
///
/// Returns typed errors from the fixture builder.
pub fn truncated_minimal_package_fixture(keep_bytes: usize) -> OoxmlResult<Vec<u8>> {
    let mut bytes = minimal_xlsx_fixture()?;
    bytes.truncate(keep_bytes.min(bytes.len()));
    Ok(bytes)
}
