//! Integration tests for the raw OPC package engine, detection, and emission.

#[path = "package/detection.rs"]
mod detection;
#[path = "package/emission.rs"]
mod emission;
#[path = "package/parts.rs"]
mod parts;
#[path = "package/validation.rs"]
mod validation;
#[path = "package/wild.rs"]
mod wild;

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
