//! Single-pass canonical bundle export backed by [`teburu_graph::PackedGraph`].
//!
//! Avoids materializing an owned `WorkbookGraph`, intermediate `NodeRecordDto` /
//! `EdgeRecordDto` / `SheetCellDto` vectors, and double-pass section hashing
//! for pristine workbooks while preserving bit-for-bit identical canonical JSON
//! and NDJSON output.

mod graph;

use std::borrow::Cow;
use std::collections::BTreeMap;

use teburu_core::address::CellAddr;
use teburu_core::date::DateSystem;
use teburu_core::document::WorkbookDocument;
use teburu_core::package::{PackagePart, PartRole, ZipEntryMetadata};
use teburu_core::sha256::{Sha256, sha256_hex};
use teburu_core::sheet::{Cell, CellContent, FormulaKind};
use teburu_core::value::CellValue;
use teburu_graph::PackedGraph;
use teburu_wire::base64::encode as base64_encode;
use teburu_wire::bundle::{
    BlobDescriptorDto, BundleBlob, BundleCountsDto, BundleError, BundleHashesDto, BundleKindDto,
    BundleLimits, BundleManifestDto, FidelityReportDto, LimitsDto, WorkbookCapabilitiesDto,
};
use teburu_wire::json::{JsonError, write_canonical_exact};

use self::graph::{push_packed_edge, push_packed_node};

pub(super) const HEX_LOWER: &[u8; 16] = b"0123456789abcdef";
const HASH_CHUNK_BYTES: usize = 60 * 1024;

pub(super) fn can_fast_export(document: &WorkbookDocument) -> bool {
    let workbook = document.workbook();
    document.changed_name_indices().is_empty()
        && document.changes().is_empty()
        && document.overlays().next().is_none()
        && document.diagnostics().is_empty()
        && workbook.defined_names().is_empty()
        && workbook.tables().is_empty()
        && workbook.external_links().is_empty()
}

pub(super) fn json_err(context: &'static str, source: JsonError) -> BundleError {
    BundleError::Json { context, source }
}

pub(super) fn push_json_str(out: &mut Vec<u8>, value: &str) {
    out.reserve(value.len() + 2);
    out.push(b'"');
    push_json_str_body(out, value);
    out.push(b'"');
}

pub(super) fn push_json_str_body(out: &mut Vec<u8>, value: &str) {
    let bytes = value.as_bytes();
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
}

pub(super) fn push_u64(out: &mut Vec<u8>, mut value: u64) {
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

pub(super) fn push_i64(out: &mut Vec<u8>, value: i64) {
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

pub(super) fn push_f64_exact(out: &mut Vec<u8>, value: f64) -> Result<(), JsonError> {
    if !value.is_finite() {
        return Err(JsonError::NonFiniteNumber);
    }
    if value == 0.0 {
        out.extend_from_slice(b"0.0");
        return Ok(());
    }
    write_canonical_exact(&value, out)
}

pub(super) fn push_bool(out: &mut Vec<u8>, value: bool) {
    out.extend_from_slice(if value { b"true" } else { b"false" });
}

fn push_opt_str(out: &mut Vec<u8>, value: Option<&str>) {
    match value {
        Some(text) => push_json_str(out, text),
        None => out.extend_from_slice(b"null"),
    }
}

fn push_opt_u32(out: &mut Vec<u8>, value: Option<u32>) {
    match value {
        Some(number) => push_u64(out, u64::from(number)),
        None => out.extend_from_slice(b"null"),
    }
}

pub(super) fn format_a1_buf(addr: CellAddr, buf: &mut [u8; 16]) -> usize {
    let mut pos = 0usize;
    let mut col = addr.col();
    let mut col_buf = [0u8; 4];
    let mut col_pos = col_buf.len();
    while col > 0 {
        let rem = ((col - 1) % 26) as u8;
        col_pos -= 1;
        col_buf[col_pos] = b'A' + rem;
        col = (col - 1) / 26;
    }
    let col_slice = &col_buf[col_pos..];
    buf[pos..pos + col_slice.len()].copy_from_slice(col_slice);
    pos += col_slice.len();
    let mut row = addr.row();
    let mut row_buf = [0u8; 10];
    let mut row_pos = row_buf.len();
    loop {
        row_pos -= 1;
        row_buf[row_pos] = b'0' + (row % 10) as u8;
        row /= 10;
        if row == 0 {
            break;
        }
    }
    let row_slice = &row_buf[row_pos..];
    buf[pos..pos + row_slice.len()].copy_from_slice(row_slice);
    pos += row_slice.len();
    pos
}

fn push_cell_value_dto(out: &mut Vec<u8>, value: &CellValue) -> Result<(), BundleError> {
    match value {
        CellValue::Empty => out.extend_from_slice(b"{\"kind\":\"empty\"}"),
        CellValue::Number(number) => {
            if !number.is_finite() {
                return Err(BundleError::NonFiniteNumber {
                    context: "workbook.cell".to_owned(),
                });
            }
            out.extend_from_slice(b"{\"kind\":\"number\",\"value\":");
            push_f64_exact(out, *number).map_err(|e| json_err("encode document", e))?;
            out.push(b'}');
        }
        CellValue::Text(text) => {
            out.extend_from_slice(b"{\"kind\":\"text\",\"value\":");
            push_json_str(out, text);
            out.push(b'}');
        }
        CellValue::Bool(flag) => {
            out.extend_from_slice(b"{\"kind\":\"bool\",\"value\":");
            push_bool(out, *flag);
            out.push(b'}');
        }
        CellValue::Error(error) => {
            out.extend_from_slice(b"{\"kind\":\"error\",\"value\":");
            push_json_str(out, error.as_str());
            out.push(b'}');
        }
    }
    Ok(())
}

fn push_cell_dto(out: &mut Vec<u8>, addr: CellAddr, cell: &Cell) -> Result<(), BundleError> {
    let mut a1_buf = [0u8; 16];
    let a1_len = format_a1_buf(addr, &mut a1_buf);
    out.extend_from_slice(b"{\"address\":\"");
    out.extend_from_slice(&a1_buf[..a1_len]);
    out.extend_from_slice(b"\",\"cell\":{\"content\":");
    match cell.content() {
        CellContent::Value(value) => {
            out.extend_from_slice(b"{\"kind\":\"value\",\"value\":");
            push_cell_value_dto(out, value)?;
            out.push(b'}');
        }
        CellContent::Formula(formula) => {
            out.extend_from_slice(b"{\"formula\":{\"cached\":");
            match formula.cached_value() {
                Some(cached) => push_cell_value_dto(out, cached)?,
                None => out.extend_from_slice(b"null"),
            }
            out.extend_from_slice(b",\"kind\":");
            match formula.kind() {
                FormulaKind::Normal => out.extend_from_slice(b"{\"kind\":\"normal\"}"),
                FormulaKind::Shared {
                    index,
                    master,
                    range,
                } => {
                    out.extend_from_slice(b"{\"index\":");
                    push_u64(out, u64::from(index));
                    out.extend_from_slice(b",\"kind\":\"shared\",\"master\":");
                    match master {
                        Some(m) => {
                            let mut m_buf = [0u8; 16];
                            let m_len = format_a1_buf(m, &mut m_buf);
                            out.push(b'"');
                            out.extend_from_slice(&m_buf[..m_len]);
                            out.push(b'"');
                        }
                        None => out.extend_from_slice(b"null"),
                    }
                    out.extend_from_slice(b",\"range\":");
                    let range_text = range.map(|r| r.to_string());
                    push_opt_str(out, range_text.as_deref());
                    out.push(b'}');
                }
                FormulaKind::Array { range } => {
                    out.extend_from_slice(b"{\"kind\":\"array\",\"range\":");
                    let range_text = range.map(|r| r.to_string());
                    push_opt_str(out, range_text.as_deref());
                    out.push(b'}');
                }
                FormulaKind::DataTable {
                    range,
                    two_dimensional,
                    row_input,
                } => {
                    out.extend_from_slice(b"{\"kind\":\"data_table\",\"range\":");
                    let range_text = range.map(|r| r.to_string());
                    push_opt_str(out, range_text.as_deref());
                    out.extend_from_slice(b",\"row_input\":");
                    push_bool(out, row_input);
                    out.extend_from_slice(b",\"two_dimensional\":");
                    push_bool(out, two_dimensional);
                    out.push(b'}');
                }
                FormulaKind::DynamicArray { range } => {
                    out.extend_from_slice(b"{\"kind\":\"dynamic_array\",\"range\":");
                    let range_text = range.map(|r| r.to_string());
                    push_opt_str(out, range_text.as_deref());
                    out.push(b'}');
                }
            }
            out.extend_from_slice(b",\"raw_text\":");
            push_json_str(out, formula.raw_text());
            out.extend_from_slice(b"},\"kind\":\"formula\"}");
        }
    }
    out.extend_from_slice(b",\"metadata_cm\":");
    push_opt_u32(out, cell.metadata_cm());
    out.extend_from_slice(b",\"metadata_vm\":");
    push_opt_u32(out, cell.metadata_vm());
    out.extend_from_slice(b",\"style_index\":");
    push_opt_u32(out, cell.style_index());
    out.extend_from_slice(b"}}");
    Ok(())
}

fn encode_document_state_and_hash(
    document: &WorkbookDocument,
) -> Result<(Vec<u8>, String), BundleError> {
    let err = |e| json_err("encode document", e);
    let workbook = document.workbook();
    let settings = workbook.calc_settings();
    if !settings.iterate_delta().is_finite() {
        return Err(BundleError::NonFiniteNumber {
            context: "workbook.calc_settings.iterate_delta".to_owned(),
        });
    }
    let limits = document.limits();
    let limits_dto = LimitsDto {
        max_archive_bytes: limits.max_archive_bytes,
        max_archive_entries: limits.max_archive_entries,
        max_entry_bytes: limits.max_entry_bytes,
        max_uncompressed_bytes: limits.max_uncompressed_bytes,
        max_xml_depth: limits.max_xml_depth,
        max_cells: limits.max_cells,
        max_formula_depth: limits.max_formula_depth,
        max_formula_ast_nodes: limits.max_formula_ast_nodes,
        max_array_cells: limits.max_array_cells,
        max_eval_steps: limits.max_eval_steps,
        max_vba_steps: limits.max_vba_steps,
        max_inputs: limits.max_inputs,
        max_input_bytes: limits.max_input_bytes,
        max_network_requests: limits.max_network_requests,
        max_network_request_bytes: limits.max_network_request_bytes,
        max_network_response_bytes: limits.max_network_response_bytes,
        max_file_bytes: limits.max_file_bytes,
        max_vfs_total_bytes: limits.max_vfs_total_bytes,
        max_export_bytes: limits.max_export_bytes,
    };

    let mut out = Vec::with_capacity((workbook.cell_count() as usize).saturating_mul(160) + 1024);
    let mut hasher = Sha256::new();
    let mut hashed_up_to = 0usize;

    out.extend_from_slice(b"{\"baseline_revision\":");
    push_u64(&mut out, document.baseline_revision().get());
    out.extend_from_slice(b",\"changes\":[],\"limits\":");
    write_canonical_exact(&limits_dto, &mut out).map_err(err)?;
    out.extend_from_slice(b",\"overlays\":[],\"workbook\":{\"calc_settings\":{\"date_system\":");
    match settings.date_system() {
        DateSystem::Date1900 => out.extend_from_slice(b"\"1900\""),
        DateSystem::Date1904 => out.extend_from_slice(b"\"1904\""),
    }
    out.extend_from_slice(b",\"full_calc_on_load\":");
    push_bool(&mut out, settings.full_calc_on_load());
    out.extend_from_slice(b",\"iterate\":");
    push_bool(&mut out, settings.iterate());
    out.extend_from_slice(b",\"iterate_count\":");
    push_u64(&mut out, u64::from(settings.iterate_count()));
    out.extend_from_slice(b",\"iterate_delta\":");
    push_f64_exact(&mut out, settings.iterate_delta()).map_err(err)?;
    out.extend_from_slice(b",\"mode\":");
    push_json_str(&mut out, settings.mode().as_str());
    out.extend_from_slice(b"},\"defined_names\":[],\"external_links\":[],\"id\":");
    push_json_str(&mut out, workbook.id().to_text().as_str());
    out.extend_from_slice(b",\"metadata\":{\"creator\":");
    push_opt_str(&mut out, workbook.metadata().creator.as_deref());
    out.extend_from_slice(b",\"title\":");
    push_opt_str(&mut out, workbook.metadata().title.as_deref());
    out.extend_from_slice(b"},\"sheets\":[");
    for (sheet_idx, sheet) in workbook.sheets().iter().enumerate() {
        if sheet_idx > 0 {
            out.push(b',');
        }
        out.extend_from_slice(b"{\"cells\":[");
        for (cell_idx, (addr, cell)) in sheet.data().iter_compact().enumerate() {
            if cell_idx > 0 {
                out.push(b',');
            }
            push_cell_dto(&mut out, addr, &cell)?;
            if out.len() - hashed_up_to >= HASH_CHUNK_BYTES {
                hasher.update(&out[hashed_up_to..]);
                hashed_up_to = out.len();
            }
        }
        out.extend_from_slice(b"],\"id\":");
        push_json_str(&mut out, sheet.id().to_text().as_str());
        out.extend_from_slice(b",\"kind\":");
        push_json_str(&mut out, sheet.kind().as_str());
        out.extend_from_slice(b",\"name\":");
        push_json_str(&mut out, sheet.name().as_str());
        out.extend_from_slice(b",\"visibility\":");
        push_json_str(&mut out, sheet.visibility().as_str());
        out.push(b'}');
    }
    out.extend_from_slice(b"],\"tables\":[]}}");
    if hashed_up_to < out.len() {
        hasher.update(&out[hashed_up_to..]);
    }
    Ok((out, hasher.finalize_hex()))
}

fn part_role_wire(role: &PartRole) -> Cow<'_, str> {
    match role {
        PartRole::ContentTypes
        | PartRole::Relationships
        | PartRole::Workbook
        | PartRole::Worksheet
        | PartRole::SharedStrings
        | PartRole::Styles
        | PartRole::Theme
        | PartRole::Table
        | PartRole::VbaProject
        | PartRole::CalcChain
        | PartRole::Metadata
        | PartRole::Drawing
        | PartRole::Chart
        | PartRole::CustomXml => Cow::Borrowed(role.as_str()),
        PartRole::Other(name) => Cow::Owned(format!("other:{name}")),
    }
}

fn push_zip_metadata(out: &mut Vec<u8>, meta: &ZipEntryMetadata) {
    let comment_b64 = meta.comment.as_deref().map(base64_encode);
    let extra_b64 = meta.extra.as_deref().map(base64_encode);
    out.extend_from_slice(b"{\"comment_base64\":");
    push_opt_str(out, comment_b64.as_deref());
    out.extend_from_slice(b",\"compressed_size\":");
    push_u64(out, meta.compressed_size);
    out.extend_from_slice(b",\"compression_method\":");
    push_u64(out, u64::from(meta.compression_method.to_u16()));
    out.extend_from_slice(b",\"crc32\":");
    push_u64(out, u64::from(meta.crc32));
    out.extend_from_slice(b",\"dos_date\":");
    push_u64(out, u64::from(meta.dos_date));
    out.extend_from_slice(b",\"dos_time\":");
    push_u64(out, u64::from(meta.dos_time));
    out.extend_from_slice(b",\"extra_base64\":");
    push_opt_str(out, extra_b64.as_deref());
    out.extend_from_slice(b",\"flags\":");
    push_u64(out, u64::from(meta.flags));
    out.extend_from_slice(b",\"uncompressed_size\":");
    push_u64(out, meta.uncompressed_size);
    out.push(b'}');
}

fn push_package_entry(out: &mut Vec<u8>, order: u64, part: &PackagePart, blob_sha: &str) {
    out.extend_from_slice(b"{\"blob\":");
    push_json_str(out, blob_sha);
    out.extend_from_slice(b",\"content_type\":");
    push_opt_str(out, part.content_type());
    out.extend_from_slice(b",\"dirty\":");
    push_bool(out, part.is_dirty());
    out.extend_from_slice(b",\"metadata\":");
    push_zip_metadata(out, part.metadata());
    out.extend_from_slice(b",\"name\":");
    push_json_str(out, part.name().as_str());
    out.extend_from_slice(b",\"order\":");
    push_u64(out, order);
    out.extend_from_slice(b",\"role\":");
    let role = part.role().map(part_role_wire);
    push_opt_str(out, role.as_deref());
    out.push(b'}');
}

struct PreparedPackage {
    blobs: Vec<BundleBlob>,
    part_shas: Vec<String>,
    original_archive_blob: Option<String>,
    descriptors: Vec<BlobDescriptorDto>,
    blobs_hash: String,
}

fn prepare_package(
    document: &WorkbookDocument,
    limits: &BundleLimits,
) -> Result<PreparedPackage, BundleError> {
    let package = document.package();
    let workbook = document.workbook();
    limits.validate()?;
    workbook.validate()?;
    if let Some(archive) = package.original_archive()
        && archive.len() as u64 > limits.core.max_archive_bytes
    {
        return Err(BundleError::LimitExceeded {
            limit: "max_archive_bytes",
            actual: archive.len() as u64,
            maximum: limits.core.max_archive_bytes,
        });
    }
    if package.len() > limits.core.max_archive_entries as usize {
        return Err(BundleError::LimitExceeded {
            limit: "max_archive_entries",
            actual: package.len() as u64,
            maximum: u64::from(limits.core.max_archive_entries),
        });
    }
    if package.len() > limits.max_package_entries {
        return Err(BundleError::LimitExceeded {
            limit: "max_package_entries",
            actual: package.len() as u64,
            maximum: limits.max_package_entries as u64,
        });
    }
    let cells = workbook.cell_count();
    if cells > limits.core.max_cells {
        return Err(BundleError::LimitExceeded {
            limit: "max_cells",
            actual: cells,
            maximum: limits.core.max_cells,
        });
    }

    let mut blobs_map: BTreeMap<String, BundleBlob> = BTreeMap::new();
    let mut original_archive_blob = None;
    if let Some(archive) = package.original_archive() {
        let sha256 = sha256_hex(archive);
        blobs_map
            .entry(sha256.clone())
            .or_insert_with(|| BundleBlob {
                sha256: sha256.clone(),
                media_type: "application/zip".to_owned(),
                size: archive.len() as u64,
                bytes: archive.to_vec(),
            });
        original_archive_blob = Some(sha256);
    }
    let mut total_part_bytes = 0u64;
    let mut part_shas = Vec::with_capacity(package.parts().len());
    for part in package.parts() {
        let payload = part.payload();
        let size = payload.len() as u64;
        if size > limits.core.max_entry_bytes {
            return Err(BundleError::LimitExceeded {
                limit: "max_entry_bytes",
                actual: size,
                maximum: limits.core.max_entry_bytes,
            });
        }
        total_part_bytes = total_part_bytes.saturating_add(size);
        if total_part_bytes > limits.core.max_uncompressed_bytes {
            return Err(BundleError::LimitExceeded {
                limit: "max_uncompressed_bytes",
                actual: total_part_bytes,
                maximum: limits.core.max_uncompressed_bytes,
            });
        }
        let sha256 = sha256_hex(payload);
        blobs_map
            .entry(sha256.clone())
            .or_insert_with(|| BundleBlob {
                sha256: sha256.clone(),
                media_type: part
                    .content_type()
                    .unwrap_or("application/octet-stream")
                    .to_owned(),
                size,
                bytes: payload.to_vec(),
            });
        part_shas.push(sha256);
    }
    let blobs: Vec<BundleBlob> = blobs_map.into_values().collect();
    if blobs.len() > limits.max_blobs {
        return Err(BundleError::LimitExceeded {
            limit: "max_blobs",
            actual: blobs.len() as u64,
            maximum: limits.max_blobs as u64,
        });
    }
    let mut total_blob_bytes = 0u64;
    let mut descriptors = Vec::with_capacity(blobs.len());
    let mut desc_buf = Vec::with_capacity(blobs.len() * 128);
    for blob in &blobs {
        if blob.bytes.len() > limits.max_blob_bytes {
            return Err(BundleError::LimitExceeded {
                limit: "max_blob_bytes",
                actual: blob.bytes.len() as u64,
                maximum: limits.max_blob_bytes as u64,
            });
        }
        total_blob_bytes = total_blob_bytes.saturating_add(blob.bytes.len() as u64);
        if total_blob_bytes > limits.max_total_blob_bytes as u64 {
            return Err(BundleError::LimitExceeded {
                limit: "max_total_blob_bytes",
                actual: total_blob_bytes,
                maximum: limits.max_total_blob_bytes as u64,
            });
        }
        desc_buf.extend_from_slice(b"{\"media_type\":");
        push_json_str(&mut desc_buf, &blob.media_type);
        desc_buf.extend_from_slice(b",\"sha256\":");
        push_json_str(&mut desc_buf, &blob.sha256);
        desc_buf.extend_from_slice(b",\"size\":");
        push_u64(&mut desc_buf, blob.size);
        desc_buf.extend_from_slice(b"}\n");
        descriptors.push(BlobDescriptorDto {
            sha256: blob.sha256.clone(),
            size: blob.size,
            media_type: blob.media_type.clone(),
        });
    }
    Ok(PreparedPackage {
        blobs,
        part_shas,
        original_archive_blob,
        descriptors,
        blobs_hash: sha256_hex(&desc_buf),
    })
}

fn build_manifest(
    document: &WorkbookDocument,
    graph: &PackedGraph<'_>,
    prepared: &PreparedPackage,
    hashes: BundleHashesDto,
) -> BundleManifestDto {
    let cap = document.capabilities();
    let fid = document.fidelity();
    BundleManifestDto {
        schema: teburu_wire::bundle::SCHEMA_ID.to_owned(),
        schema_version: teburu_wire::bundle::SCHEMA_VERSION,
        kind: BundleKindDto::Full,
        workbook_id: document.workbook().id().to_string(),
        revision: document.revision().get(),
        source_format: None,
        source_sha256: prepared.original_archive_blob.clone(),
        original_archive_blob: prepared.original_archive_blob.clone(),
        counts: BundleCountsDto {
            package_entries: document.package().parts().len() as u64,
            nodes: graph.node_count() as u64,
            edges: graph.edge_count() as u64,
            blobs: prepared.blobs.len() as u64,
        },
        hashes,
        blob_descriptors: prepared.descriptors.clone(),
        capabilities: WorkbookCapabilitiesDto {
            has_vba_project: cap.has_vba_project,
            has_external_links: cap.has_external_links,
            has_tables: cap.has_tables,
            has_defined_names: cap.has_defined_names,
            has_shared_formulas: cap.has_shared_formulas,
            has_array_formulas: cap.has_array_formulas,
            has_dynamic_array_formulas: cap.has_dynamic_array_formulas,
            has_data_table_formulas: cap.has_data_table_formulas,
            has_non_worksheet_sheets: cap.has_non_worksheet_sheets,
            has_hidden_sheets: cap.has_hidden_sheets,
        },
        fidelity: FidelityReportDto {
            opaque_features: fid.opaque_features().to_vec(),
            edit_blockers: fid.edit_blockers().to_vec(),
            notes: fid.notes().to_vec(),
        },
        diagnostics: Vec::new(),
        document: None,
        persist_computed_values: None,
    }
}

fn push_manifest_with_raw_document(
    out: &mut Vec<u8>,
    manifest: &BundleManifestDto,
    document_json: &[u8],
) -> Result<(), BundleError> {
    let err = |e| json_err("encode manifest.json", e);
    out.extend_from_slice(b"{\"blob_descriptors\":");
    write_canonical_exact(&manifest.blob_descriptors, out).map_err(err)?;
    out.extend_from_slice(b",\"capabilities\":");
    write_canonical_exact(&manifest.capabilities, out).map_err(err)?;
    out.extend_from_slice(b",\"counts\":");
    write_canonical_exact(&manifest.counts, out).map_err(err)?;
    out.extend_from_slice(b",\"diagnostics\":[],\"document\":");
    out.extend_from_slice(document_json);
    out.extend_from_slice(b",\"fidelity\":");
    write_canonical_exact(&manifest.fidelity, out).map_err(err)?;
    out.extend_from_slice(b",\"hashes\":");
    write_canonical_exact(&manifest.hashes, out).map_err(err)?;
    out.extend_from_slice(b",\"kind\":\"full\",\"original_archive_blob\":");
    push_opt_str(out, manifest.original_archive_blob.as_deref());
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

fn check_graph_limits(graph: &PackedGraph<'_>, limits: &BundleLimits) -> Result<(), BundleError> {
    if graph.node_count() > limits.max_nodes {
        return Err(BundleError::LimitExceeded {
            limit: "max_nodes",
            actual: graph.node_count() as u64,
            maximum: limits.max_nodes as u64,
        });
    }
    if graph.edge_count() > limits.max_edges {
        return Err(BundleError::LimitExceeded {
            limit: "max_edges",
            actual: graph.edge_count() as u64,
            maximum: limits.max_edges as u64,
        });
    }
    Ok(())
}

pub(super) fn export_ndjson_fast(
    document: &WorkbookDocument,
) -> Result<BTreeMap<String, Vec<u8>>, BundleError> {
    export_ndjson_fast_with_limits(document, &BundleLimits::default())
}

pub(super) fn export_ndjson_fast_with_limits(
    document: &WorkbookDocument,
    limits: &BundleLimits,
) -> Result<BTreeMap<String, Vec<u8>>, BundleError> {
    let prepared = prepare_package(document, limits)?;
    let graph = PackedGraph::from_document(document);
    check_graph_limits(&graph, limits)?;

    let mut nodes_bytes = Vec::with_capacity(graph.node_count().saturating_mul(240));
    let mut nodes_hasher = Sha256::new();
    let mut hashed = 0usize;
    for node in graph.node_records() {
        push_packed_node(&mut nodes_bytes, node)?;
        nodes_bytes.push(b'\n');
        if nodes_bytes.len() - hashed >= HASH_CHUNK_BYTES {
            nodes_hasher.update(&nodes_bytes[hashed..]);
            hashed = nodes_bytes.len();
        }
    }
    if hashed < nodes_bytes.len() {
        nodes_hasher.update(&nodes_bytes[hashed..]);
    }
    let nodes_hash = nodes_hasher.finalize_hex();

    let mut edges_bytes = Vec::with_capacity(graph.edge_count().saturating_mul(220));
    let mut edges_hasher = Sha256::new();
    let mut hashed = 0usize;
    for edge in graph.edge_records() {
        push_packed_edge(&mut edges_bytes, edge)?;
        edges_bytes.push(b'\n');
        if edges_bytes.len() - hashed >= HASH_CHUNK_BYTES {
            edges_hasher.update(&edges_bytes[hashed..]);
            hashed = edges_bytes.len();
        }
    }
    if hashed < edges_bytes.len() {
        edges_hasher.update(&edges_bytes[hashed..]);
    }
    let edges_hash = edges_hasher.finalize_hex();

    let mut pkg_bytes = Vec::with_capacity(document.package().parts().len().saturating_mul(256));
    for (index, (part, sha)) in document
        .package()
        .parts()
        .iter()
        .zip(&prepared.part_shas)
        .enumerate()
    {
        push_package_entry(&mut pkg_bytes, index as u64, part, sha);
        pkg_bytes.push(b'\n');
    }
    let pkg_hash = sha256_hex(&pkg_bytes);
    let (doc_bytes, doc_hash) = encode_document_state_and_hash(document)?;
    let manifest = build_manifest(
        document,
        &graph,
        &prepared,
        BundleHashesDto {
            nodes: nodes_hash,
            edges: edges_hash,
            package_entries: pkg_hash,
            document: Some(doc_hash),
            blobs: prepared.blobs_hash.clone(),
        },
    );
    let mut manifest_bytes = Vec::with_capacity(doc_bytes.len() + 1024);
    push_manifest_with_raw_document(&mut manifest_bytes, &manifest, &doc_bytes)?;
    for bytes in [&manifest_bytes, &nodes_bytes, &edges_bytes, &pkg_bytes] {
        if bytes.len() > limits.max_bundle_bytes {
            return Err(BundleError::LimitExceeded {
                limit: "max_bundle_bytes",
                actual: bytes.len() as u64,
                maximum: limits.max_bundle_bytes as u64,
            });
        }
    }

    let mut map = BTreeMap::new();
    map.insert("manifest.json".to_owned(), manifest_bytes);
    map.insert("nodes.ndjson".to_owned(), nodes_bytes);
    map.insert("edges.ndjson".to_owned(), edges_bytes);
    map.insert("package_entries.ndjson".to_owned(), pkg_bytes);
    for blob in prepared.blobs {
        map.insert(format!("blobs/{}", blob.sha256), blob.bytes);
    }
    Ok(map)
}

pub(super) fn export_json_bytes_fast(document: &WorkbookDocument) -> Result<Vec<u8>, BundleError> {
    export_json_bytes_fast_with_limits(document, &BundleLimits::default())
}

pub(super) fn export_json_bytes_fast_with_limits(
    document: &WorkbookDocument,
    limits: &BundleLimits,
) -> Result<Vec<u8>, BundleError> {
    let prepared = prepare_package(document, limits)?;
    let graph = PackedGraph::from_document(document);
    check_graph_limits(&graph, limits)?;

    let mut edges_json = Vec::with_capacity(graph.edge_count().saturating_mul(220));
    let mut edges_hasher = Sha256::new();
    let mut hash_buf = Vec::with_capacity(HASH_CHUNK_BYTES + 2048);
    for (index, edge) in graph.edge_records().enumerate() {
        if index > 0 {
            edges_json.push(b',');
        }
        let start = edges_json.len();
        push_packed_edge(&mut edges_json, edge)?;
        hash_buf.extend_from_slice(&edges_json[start..]);
        hash_buf.push(b'\n');
        if hash_buf.len() >= HASH_CHUNK_BYTES {
            edges_hasher.update(&hash_buf);
            hash_buf.clear();
        }
    }
    if !hash_buf.is_empty() {
        edges_hasher.update(&hash_buf);
        hash_buf.clear();
    }
    let edges_hash = edges_hasher.finalize_hex();

    let mut nodes_json = Vec::with_capacity(graph.node_count().saturating_mul(240));
    let mut nodes_hasher = Sha256::new();
    for (index, node) in graph.node_records().enumerate() {
        if index > 0 {
            nodes_json.push(b',');
        }
        let start = nodes_json.len();
        push_packed_node(&mut nodes_json, node)?;
        hash_buf.extend_from_slice(&nodes_json[start..]);
        hash_buf.push(b'\n');
        if hash_buf.len() >= HASH_CHUNK_BYTES {
            nodes_hasher.update(&hash_buf);
            hash_buf.clear();
        }
    }
    if !hash_buf.is_empty() {
        nodes_hasher.update(&hash_buf);
        hash_buf.clear();
    }
    let nodes_hash = nodes_hasher.finalize_hex();

    let mut pkg_json = Vec::with_capacity(document.package().parts().len().saturating_mul(256));
    let mut pkg_hasher = Sha256::new();
    for (index, (part, sha)) in document
        .package()
        .parts()
        .iter()
        .zip(&prepared.part_shas)
        .enumerate()
    {
        if index > 0 {
            pkg_json.push(b',');
        }
        let start = pkg_json.len();
        push_package_entry(&mut pkg_json, index as u64, part, sha);
        hash_buf.extend_from_slice(&pkg_json[start..]);
        hash_buf.push(b'\n');
        if hash_buf.len() >= HASH_CHUNK_BYTES {
            pkg_hasher.update(&hash_buf);
            hash_buf.clear();
        }
    }
    if !hash_buf.is_empty() {
        pkg_hasher.update(&hash_buf);
    }
    let pkg_hash = pkg_hasher.finalize_hex();
    drop(hash_buf);

    let (doc_bytes, doc_hash) = encode_document_state_and_hash(document)?;
    let manifest = build_manifest(
        document,
        &graph,
        &prepared,
        BundleHashesDto {
            nodes: nodes_hash,
            edges: edges_hash,
            package_entries: pkg_hash,
            document: Some(doc_hash),
            blobs: prepared.blobs_hash.clone(),
        },
    );

    let mut out = Vec::with_capacity(
        edges_json.len() + nodes_json.len() + pkg_json.len() + doc_bytes.len() + 4096,
    );
    out.extend_from_slice(b"{\"blobs\":[");
    for (index, blob) in prepared.blobs.iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        out.extend_from_slice(b"{\"data_base64\":");
        let encoded = base64_encode(&blob.bytes);
        push_json_str(&mut out, &encoded);
        out.extend_from_slice(b",\"media_type\":");
        push_json_str(&mut out, &blob.media_type);
        out.extend_from_slice(b",\"sha256\":");
        push_json_str(&mut out, &blob.sha256);
        out.extend_from_slice(b",\"size\":");
        push_u64(&mut out, blob.size);
        out.push(b'}');
    }
    out.extend_from_slice(b"],\"edges\":[");
    out.extend_from_slice(&edges_json);
    drop(edges_json);
    out.extend_from_slice(b"],\"manifest\":");
    push_manifest_with_raw_document(&mut out, &manifest, &doc_bytes)?;
    drop(doc_bytes);
    out.extend_from_slice(b",\"nodes\":[");
    out.extend_from_slice(&nodes_json);
    drop(nodes_json);
    out.extend_from_slice(b"],\"package_entries\":[");
    out.extend_from_slice(&pkg_json);
    out.extend_from_slice(b"]}");

    if out.len() > limits.max_bundle_bytes {
        return Err(BundleError::LimitExceeded {
            limit: "max_bundle_bytes",
            actual: out.len() as u64,
            maximum: limits.max_bundle_bytes as u64,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
