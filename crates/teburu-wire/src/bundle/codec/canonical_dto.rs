//! Direct zero-copy canonical JSON encoders for high-volume bundle DTOs.
//!
//! Writes directly into a `&mut Vec<u8>` buffer in canonical UTF-8 key order
//! (avoiding per-byte `io::Write` dispatch, per-byte `Sha256::update` calls,
//! and nested `StructWriter` copies) while preserving bit-for-bit parity with
//! [`crate::json::write_canonical_exact`].

use std::collections::BTreeMap;

use serde::ser::Serializer as _;

use crate::base64::encode as base64_encode;
use crate::json::{JsonError, JsonValue, write_canonical_exact};

use super::super::WorkbookBundle;
use super::super::dto::{
    BlobDescriptorDto, BundleKindDto, BundleManifestDto, CellContentDto, CellStateDto,
    CellValueDto, DocumentStateDto, EdgeRecordDto, FormulaDto, FormulaKindDto, NodeRecordDto,
    PackageEntryDto, SheetCellDto, SheetDto, WorkbookDto, ZipEntryMetadataDto,
};

const HEX_LOWER: &[u8; 16] = b"0123456789abcdef";

#[inline]
fn push_json_str(out: &mut Vec<u8>, value: &str) {
    let bytes = value.as_bytes();
    out.reserve(bytes.len() + 2);
    out.push(b'"');
    let mut start = 0usize;
    for (index, &byte) in bytes.iter().enumerate() {
        let escaped: &[u8] = match byte {
            b'"' => b"\\\"",
            b'\\' => b"\\\\",
            0x08 => b"\\b",
            0x0c => b"\\f",
            b'\n' => b"\\n",
            b'\r' => b"\\r",
            b'\t' => b"\\t",
            0x00..=0x1f => {
                if start < index {
                    out.extend_from_slice(&bytes[start..index]);
                }
                let seq = [
                    b'\\',
                    b'u',
                    b'0',
                    b'0',
                    HEX_LOWER[(byte >> 4) as usize],
                    HEX_LOWER[(byte & 0x0f) as usize],
                ];
                out.extend_from_slice(&seq);
                start = index + 1;
                continue;
            }
            _ => continue,
        };
        if start < index {
            out.extend_from_slice(&bytes[start..index]);
        }
        out.extend_from_slice(escaped);
        start = index + 1;
    }
    if start < bytes.len() {
        out.extend_from_slice(&bytes[start..]);
    }
    out.push(b'"');
}

#[inline]
fn push_u64(out: &mut Vec<u8>, mut value: u64) {
    let mut buf = [0u8; 20];
    let mut pos = buf.len();
    loop {
        pos -= 1;
        buf[pos] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    out.extend_from_slice(&buf[pos..]);
}

#[inline]
fn push_i64(out: &mut Vec<u8>, value: i64) {
    let mut buf = [0u8; 20];
    let mut pos = buf.len();
    let negative = value < 0;
    let mut mag = value.unsigned_abs();
    loop {
        pos -= 1;
        buf[pos] = b'0' + (mag % 10) as u8;
        mag /= 10;
        if mag == 0 {
            break;
        }
    }
    if negative {
        pos -= 1;
        buf[pos] = b'-';
    }
    out.extend_from_slice(&buf[pos..]);
}

#[inline]
fn push_f64_exact(out: &mut Vec<u8>, value: f64) -> Result<(), JsonError> {
    if !value.is_finite() {
        return Err(JsonError::NonFiniteNumber);
    }
    if value == 0.0 {
        out.extend_from_slice(b"0.0");
        return Ok(());
    }
    let mut serializer = serde_json::Serializer::new(out);
    serializer.serialize_f64(value).map_err(JsonError::Serde)
}

#[inline]
fn push_bool(out: &mut Vec<u8>, value: bool) {
    out.extend_from_slice(if value { b"true" } else { b"false" });
}

#[inline]
fn push_opt_str(out: &mut Vec<u8>, value: Option<&str>) {
    match value {
        Some(text) => push_json_str(out, text),
        None => out.extend_from_slice(b"null"),
    }
}

#[inline]
fn push_opt_u32(out: &mut Vec<u8>, value: Option<u32>) {
    match value {
        Some(number) => push_u64(out, u64::from(number)),
        None => out.extend_from_slice(b"null"),
    }
}

fn push_json_value_exact(out: &mut Vec<u8>, value: &JsonValue) -> Result<(), JsonError> {
    match value {
        JsonValue::Null => {
            out.extend_from_slice(b"null");
            Ok(())
        }
        JsonValue::Bool(flag) => {
            push_bool(out, *flag);
            Ok(())
        }
        JsonValue::Number(number) => {
            if number.is_u64()
                && let Some(u) = number.as_u64()
            {
                push_u64(out, u);
                Ok(())
            } else if number.is_i64()
                && let Some(i) = number.as_i64()
            {
                push_i64(out, i);
                Ok(())
            } else if let Some(f) = number.as_f64() {
                push_f64_exact(out, f)
            } else {
                Err(JsonError::NonFiniteNumber)
            }
        }
        JsonValue::String(text) => {
            push_json_str(out, text);
            Ok(())
        }
        JsonValue::Array(items) => {
            out.push(b'[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                push_json_value_exact(out, item)?;
            }
            out.push(b']');
            Ok(())
        }
        JsonValue::Object(map) => {
            out.push(b'{');
            for (index, (key, item)) in map.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                push_json_str(out, key);
                out.push(b':');
                push_json_value_exact(out, item)?;
            }
            out.push(b'}');
            Ok(())
        }
    }
}

fn push_properties(
    out: &mut Vec<u8>,
    properties: &BTreeMap<String, JsonValue>,
) -> Result<(), JsonError> {
    out.push(b'{');
    for (index, (key, value)) in properties.iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        push_json_str(out, key);
        out.push(b':');
        push_json_value_exact(out, value)?;
    }
    out.push(b'}');
    Ok(())
}

pub(crate) fn push_node_record_canonical(
    node: &NodeRecordDto,
    out: &mut Vec<u8>,
) -> Result<(), JsonError> {
    // Keys in UTF-8 order: id, kind, label, properties
    out.extend_from_slice(b"{\"id\":");
    push_json_str(out, &node.id);
    out.extend_from_slice(b",\"kind\":");
    push_json_str(out, &node.kind);
    out.extend_from_slice(b",\"label\":");
    push_json_str(out, &node.label);
    out.extend_from_slice(b",\"properties\":");
    push_properties(out, &node.properties)?;
    out.push(b'}');
    Ok(())
}

pub(crate) fn push_edge_record_canonical(
    edge: &EdgeRecordDto,
    out: &mut Vec<u8>,
) -> Result<(), JsonError> {
    // Keys in UTF-8 order: from, id, kind, ordinal, properties, to
    out.extend_from_slice(b"{\"from\":");
    push_json_str(out, &edge.from);
    out.extend_from_slice(b",\"id\":");
    push_json_str(out, &edge.id);
    out.extend_from_slice(b",\"kind\":");
    push_json_str(out, &edge.kind);
    out.extend_from_slice(b",\"ordinal\":");
    push_u64(out, u64::from(edge.ordinal));
    out.extend_from_slice(b",\"properties\":");
    push_properties(out, &edge.properties)?;
    out.extend_from_slice(b",\"to\":");
    push_json_str(out, &edge.to);
    out.push(b'}');
    Ok(())
}

pub(crate) fn push_blob_descriptor_canonical(descriptor: &BlobDescriptorDto, out: &mut Vec<u8>) {
    // Keys in UTF-8 order: media_type, sha256, size
    out.extend_from_slice(b"{\"media_type\":");
    push_json_str(out, &descriptor.media_type);
    out.extend_from_slice(b",\"sha256\":");
    push_json_str(out, &descriptor.sha256);
    out.extend_from_slice(b",\"size\":");
    push_u64(out, descriptor.size);
    out.push(b'}');
}

fn push_zip_metadata_canonical(meta: &ZipEntryMetadataDto, out: &mut Vec<u8>) {
    out.extend_from_slice(b"{\"comment_base64\":");
    push_opt_str(out, meta.comment_base64.as_deref());
    out.extend_from_slice(b",\"compressed_size\":");
    push_u64(out, meta.compressed_size);
    out.extend_from_slice(b",\"compression_method\":");
    push_u64(out, u64::from(meta.compression_method));
    out.extend_from_slice(b",\"crc32\":");
    push_u64(out, u64::from(meta.crc32));
    out.extend_from_slice(b",\"dos_date\":");
    push_u64(out, u64::from(meta.dos_date));
    out.extend_from_slice(b",\"dos_time\":");
    push_u64(out, u64::from(meta.dos_time));
    out.extend_from_slice(b",\"extra_base64\":");
    push_opt_str(out, meta.extra_base64.as_deref());
    out.extend_from_slice(b",\"flags\":");
    push_u64(out, u64::from(meta.flags));
    out.extend_from_slice(b",\"uncompressed_size\":");
    push_u64(out, meta.uncompressed_size);
    out.push(b'}');
}

pub(crate) fn push_package_entry_canonical(entry: &PackageEntryDto, out: &mut Vec<u8>) {
    // Keys: blob, content_type, dirty, metadata, name, order, role
    out.extend_from_slice(b"{\"blob\":");
    push_json_str(out, &entry.blob);
    out.extend_from_slice(b",\"content_type\":");
    push_opt_str(out, entry.content_type.as_deref());
    out.extend_from_slice(b",\"dirty\":");
    push_bool(out, entry.dirty);
    out.extend_from_slice(b",\"metadata\":");
    push_zip_metadata_canonical(&entry.metadata, out);
    out.extend_from_slice(b",\"name\":");
    push_json_str(out, &entry.name);
    out.extend_from_slice(b",\"order\":");
    push_u64(out, entry.order);
    out.extend_from_slice(b",\"role\":");
    push_opt_str(out, entry.role.as_deref());
    out.push(b'}');
}

fn push_cell_value_canonical(value: &CellValueDto, out: &mut Vec<u8>) -> Result<(), JsonError> {
    match value {
        CellValueDto::Empty => out.extend_from_slice(b"{\"kind\":\"empty\"}"),
        CellValueDto::Number { value } => {
            out.extend_from_slice(b"{\"kind\":\"number\",\"value\":");
            push_f64_exact(out, *value)?;
            out.push(b'}');
        }
        CellValueDto::Text { value } => {
            out.extend_from_slice(b"{\"kind\":\"text\",\"value\":");
            push_json_str(out, value);
            out.push(b'}');
        }
        CellValueDto::Bool { value } => {
            out.extend_from_slice(b"{\"kind\":\"bool\",\"value\":");
            push_bool(out, *value);
            out.push(b'}');
        }
        CellValueDto::Error { value } => {
            out.extend_from_slice(b"{\"kind\":\"error\",\"value\":");
            push_json_str(out, value);
            out.push(b'}');
        }
    }
    Ok(())
}

fn push_formula_kind_canonical(kind: &FormulaKindDto, out: &mut Vec<u8>) {
    match kind {
        FormulaKindDto::Normal => out.extend_from_slice(b"{\"kind\":\"normal\"}"),
        FormulaKindDto::Shared {
            index,
            master,
            range,
        } => {
            out.extend_from_slice(b"{\"index\":");
            push_u64(out, u64::from(*index));
            out.extend_from_slice(b",\"kind\":\"shared\",\"master\":");
            push_opt_str(out, master.as_deref());
            out.extend_from_slice(b",\"range\":");
            push_opt_str(out, range.as_deref());
            out.push(b'}');
        }
        FormulaKindDto::Array { range } => {
            out.extend_from_slice(b"{\"kind\":\"array\",\"range\":");
            push_opt_str(out, range.as_deref());
            out.push(b'}');
        }
        FormulaKindDto::DataTable {
            range,
            two_dimensional,
            row_input,
        } => {
            out.extend_from_slice(b"{\"kind\":\"data_table\",\"range\":");
            push_opt_str(out, range.as_deref());
            out.extend_from_slice(b",\"row_input\":");
            push_bool(out, *row_input);
            out.extend_from_slice(b",\"two_dimensional\":");
            push_bool(out, *two_dimensional);
            out.push(b'}');
        }
        FormulaKindDto::DynamicArray { range } => {
            out.extend_from_slice(b"{\"kind\":\"dynamic_array\",\"range\":");
            push_opt_str(out, range.as_deref());
            out.push(b'}');
        }
    }
}

fn push_formula_canonical(formula: &FormulaDto, out: &mut Vec<u8>) -> Result<(), JsonError> {
    out.extend_from_slice(b"{\"cached\":");
    match &formula.cached {
        Some(cached) => push_cell_value_canonical(cached, out)?,
        None => out.extend_from_slice(b"null"),
    }
    out.extend_from_slice(b",\"kind\":");
    push_formula_kind_canonical(&formula.kind, out);
    out.extend_from_slice(b",\"raw_text\":");
    push_json_str(out, &formula.raw_text);
    out.push(b'}');
    Ok(())
}

fn push_cell_content_canonical(
    content: &CellContentDto,
    out: &mut Vec<u8>,
) -> Result<(), JsonError> {
    match content {
        CellContentDto::Value { value } => {
            out.extend_from_slice(b"{\"kind\":\"value\",\"value\":");
            push_cell_value_canonical(value, out)?;
            out.push(b'}');
        }
        CellContentDto::Formula { formula } => {
            out.extend_from_slice(b"{\"formula\":");
            push_formula_canonical(formula, out)?;
            out.extend_from_slice(b",\"kind\":\"formula\"}");
        }
    }
    Ok(())
}

fn push_cell_state_canonical(cell: &CellStateDto, out: &mut Vec<u8>) -> Result<(), JsonError> {
    out.extend_from_slice(b"{\"content\":");
    push_cell_content_canonical(&cell.content, out)?;
    out.extend_from_slice(b",\"metadata_cm\":");
    push_opt_u32(out, cell.metadata_cm);
    out.extend_from_slice(b",\"metadata_vm\":");
    push_opt_u32(out, cell.metadata_vm);
    out.extend_from_slice(b",\"style_index\":");
    push_opt_u32(out, cell.style_index);
    out.push(b'}');
    Ok(())
}

fn push_sheet_cell_canonical(cell: &SheetCellDto, out: &mut Vec<u8>) -> Result<(), JsonError> {
    out.extend_from_slice(b"{\"address\":");
    push_json_str(out, &cell.address);
    out.extend_from_slice(b",\"cell\":");
    push_cell_state_canonical(&cell.cell, out)?;
    out.push(b'}');
    Ok(())
}

fn push_sheet_canonical(
    sheet: &SheetDto,
    out: &mut Vec<u8>,
    mut on_chunk: impl FnMut(&mut Vec<u8>),
) -> Result<(), JsonError> {
    out.extend_from_slice(b"{\"cells\":[");
    for (index, cell) in sheet.cells.iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        push_sheet_cell_canonical(cell, out)?;
        if out.len() >= 60 * 1024 {
            on_chunk(out);
        }
    }
    out.extend_from_slice(b"],\"id\":");
    push_json_str(out, &sheet.id);
    out.extend_from_slice(b",\"kind\":");
    push_json_str(out, &sheet.kind);
    out.extend_from_slice(b",\"name\":");
    push_json_str(out, &sheet.name);
    out.extend_from_slice(b",\"visibility\":");
    push_json_str(out, &sheet.visibility);
    out.push(b'}');
    Ok(())
}

fn push_workbook_canonical(
    workbook: &WorkbookDto,
    out: &mut Vec<u8>,
    mut on_chunk: impl FnMut(&mut Vec<u8>),
) -> Result<(), JsonError> {
    out.extend_from_slice(b"{\"calc_settings\":");
    write_canonical_exact(&workbook.calc_settings, out)?;
    out.extend_from_slice(b",\"defined_names\":");
    write_canonical_exact(&workbook.defined_names, out)?;
    out.extend_from_slice(b",\"external_links\":");
    write_canonical_exact(&workbook.external_links, out)?;
    out.extend_from_slice(b",\"id\":");
    push_json_str(out, &workbook.id);
    out.extend_from_slice(b",\"metadata\":");
    write_canonical_exact(&workbook.metadata, out)?;
    out.extend_from_slice(b",\"sheets\":[");
    for (index, sheet) in workbook.sheets.iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        push_sheet_canonical(sheet, out, &mut on_chunk)?;
    }
    out.extend_from_slice(b"],\"tables\":");
    write_canonical_exact(&workbook.tables, out)?;
    out.push(b'}');
    Ok(())
}

pub(crate) fn push_document_state_canonical_chunked(
    document: &DocumentStateDto,
    out: &mut Vec<u8>,
    mut on_chunk: impl FnMut(&mut Vec<u8>),
) -> Result<(), JsonError> {
    out.extend_from_slice(b"{\"baseline_revision\":");
    push_u64(out, document.baseline_revision);
    out.extend_from_slice(b",\"changes\":");
    write_canonical_exact(&document.changes, out)?;
    if let Some(computation) = &document.computation {
        out.extend_from_slice(b",\"computation\":");
        write_canonical_exact(computation, out)?;
    }
    out.extend_from_slice(b",\"limits\":");
    write_canonical_exact(&document.limits, out)?;
    out.extend_from_slice(b",\"overlays\":");
    write_canonical_exact(&document.overlays, out)?;
    out.extend_from_slice(b",\"workbook\":");
    push_workbook_canonical(&document.workbook, out, &mut on_chunk)?;
    out.push(b'}');
    on_chunk(out);
    Ok(())
}

pub(crate) fn push_manifest_canonical(
    manifest: &BundleManifestDto,
    out: &mut Vec<u8>,
) -> Result<(), JsonError> {
    out.extend_from_slice(b"{\"blob_descriptors\":[");
    for (index, descriptor) in manifest.blob_descriptors.iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        push_blob_descriptor_canonical(descriptor, out);
    }
    out.extend_from_slice(b"],\"capabilities\":");
    write_canonical_exact(&manifest.capabilities, out)?;
    out.extend_from_slice(b",\"counts\":");
    write_canonical_exact(&manifest.counts, out)?;
    out.extend_from_slice(b",\"diagnostics\":");
    write_canonical_exact(&manifest.diagnostics, out)?;
    out.extend_from_slice(b",\"document\":");
    match &manifest.document {
        Some(document) => push_document_state_canonical_chunked(document, out, |_| {})?,
        None => out.extend_from_slice(b"null"),
    }
    out.extend_from_slice(b",\"fidelity\":");
    write_canonical_exact(&manifest.fidelity, out)?;
    out.extend_from_slice(b",\"hashes\":");
    write_canonical_exact(&manifest.hashes, out)?;
    out.extend_from_slice(b",\"kind\":");
    match manifest.kind {
        BundleKindDto::Full => out.extend_from_slice(b"\"full\""),
        BundleKindDto::GraphOnly => out.extend_from_slice(b"\"graph_only\""),
    }
    out.extend_from_slice(b",\"original_archive_blob\":");
    push_opt_str(out, manifest.original_archive_blob.as_deref());
    if let Some(persist) = manifest.persist_computed_values {
        out.extend_from_slice(b",\"persist_computed_values\":");
        push_bool(out, persist);
    }
    out.extend_from_slice(b",\"revision\":");
    push_u64(out, manifest.revision);
    out.extend_from_slice(b",\"schema\":");
    push_json_str(out, &manifest.schema);
    out.extend_from_slice(b",\"schema_version\":");
    push_u64(out, u64::from(manifest.schema_version));
    out.extend_from_slice(b",\"source_format\":");
    push_opt_str(out, manifest.source_format.as_deref());
    out.extend_from_slice(b",\"source_sha256\":");
    push_opt_str(out, manifest.source_sha256.as_deref());
    out.extend_from_slice(b",\"workbook_id\":");
    push_json_str(out, &manifest.workbook_id);
    out.push(b'}');
    Ok(())
}

pub(crate) fn push_bundle_json_canonical(
    bundle: &WorkbookBundle,
    out: &mut Vec<u8>,
) -> Result<(), JsonError> {
    out.extend_from_slice(b"{\"blobs\":[");
    for (index, blob) in bundle.blobs.iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        out.extend_from_slice(b"{\"data_base64\":");
        let encoded = base64_encode(&blob.bytes);
        push_json_str(out, &encoded);
        out.extend_from_slice(b",\"media_type\":");
        push_json_str(out, &blob.media_type);
        out.extend_from_slice(b",\"sha256\":");
        push_json_str(out, &blob.sha256);
        out.extend_from_slice(b",\"size\":");
        push_u64(out, blob.size);
        out.push(b'}');
    }
    out.extend_from_slice(b"],\"edges\":[");
    for (index, edge) in bundle.edges.iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        push_edge_record_canonical(edge, out)?;
    }
    out.extend_from_slice(b"],\"manifest\":");
    push_manifest_canonical(&bundle.manifest, out)?;
    out.extend_from_slice(b",\"nodes\":[");
    for (index, node) in bundle.nodes.iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        push_node_record_canonical(node, out)?;
    }
    out.extend_from_slice(b"],\"package_entries\":[");
    for (index, entry) in bundle.package_entries.iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        push_package_entry_canonical(entry, out);
    }
    out.extend_from_slice(b"]}");
    Ok(())
}
