//! Direct canonical JSON writers for `PackedGraph` node and edge records.

use teburu_core::value::CellValue;
use teburu_graph::{EdgeKind, GraphValue, Node, PackedEdgeRef, PackedNodeRef};
use teburu_wire::bundle::BundleError;

use super::{
    HEX_LOWER, format_a1_buf, json_err, push_bool, push_f64_exact, push_i64, push_json_str,
    push_json_str_body, push_u64,
};

fn push_digest_id(out: &mut Vec<u8>, prefix: &[u8; 3], digest: &[u8; 32]) {
    let mut buf = [0u8; 69];
    buf[0] = b'"';
    buf[1..4].copy_from_slice(prefix);
    for (index, &byte) in digest.iter().enumerate() {
        buf[4 + index * 2] = HEX_LOWER[(byte >> 4) as usize];
        buf[4 + index * 2 + 1] = HEX_LOWER[(byte & 0x0f) as usize];
    }
    buf[68] = b'"';
    out.extend_from_slice(&buf);
}

pub(super) fn push_graph_value(out: &mut Vec<u8>, value: &GraphValue) -> Result<(), BundleError> {
    match value {
        GraphValue::Null => out.extend_from_slice(b"null"),
        GraphValue::Bool(flag) => push_bool(out, *flag),
        GraphValue::Int(number) => push_i64(out, *number),
        GraphValue::Number(number) => {
            if !number.is_finite() {
                return Err(BundleError::NonFiniteNumber {
                    context: "graph property".to_owned(),
                });
            }
            push_f64_exact(out, *number).map_err(|e| json_err("write bundle ndjson", e))?;
        }
        GraphValue::String(text) => push_json_str(out, text),
        GraphValue::Array(items) => {
            out.push(b'[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                push_graph_value(out, item)?;
            }
            out.push(b']');
        }
        GraphValue::Map(entries) => {
            out.push(b'{');
            for (index, (key, item)) in entries.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                push_json_str(out, key);
                out.push(b':');
                push_graph_value(out, item)?;
            }
            out.push(b'}');
        }
    }
    Ok(())
}

pub(super) fn push_cell_graph_value_pair(
    out: &mut Vec<u8>,
    value_key: &[u8],
    kind_key: &[u8],
    value: &CellValue,
) -> Result<(), BundleError> {
    out.extend_from_slice(value_key);
    let kind_str: &[u8] = match value {
        CellValue::Empty => {
            out.extend_from_slice(b"null");
            b"\"empty\""
        }
        CellValue::Number(number) if number.is_finite() => {
            push_f64_exact(out, *number).map_err(|e| json_err("write bundle ndjson", e))?;
            b"\"number\""
        }
        CellValue::Number(_) => {
            out.extend_from_slice(b"null");
            b"\"non_finite\""
        }
        CellValue::Text(text) => {
            push_json_str(out, text);
            b"\"text\""
        }
        CellValue::Bool(flag) => {
            push_bool(out, *flag);
            b"\"bool\""
        }
        CellValue::Error(error) => {
            push_json_str(out, error.as_str());
            b"\"error\""
        }
    };
    out.extend_from_slice(kind_key);
    out.extend_from_slice(kind_str);
    Ok(())
}

fn push_owned_node(out: &mut Vec<u8>, node: &Node) -> Result<(), BundleError> {
    out.extend_from_slice(b"{\"id\":");
    push_json_str(out, node.id.to_text().as_str());
    out.extend_from_slice(b",\"kind\":");
    push_json_str(out, node.kind.as_str());
    out.extend_from_slice(b",\"label\":");
    push_json_str(out, &node.label);
    out.extend_from_slice(b",\"properties\":{");
    for (index, (key, value)) in node.properties.iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        push_json_str(out, key);
        out.push(b':');
        push_graph_value(out, value)?;
    }
    out.extend_from_slice(b"}}");
    Ok(())
}

pub(super) fn push_packed_node(
    out: &mut Vec<u8>,
    node: PackedNodeRef<'_>,
) -> Result<(), BundleError> {
    match node {
        PackedNodeRef::Record(record) => push_owned_node(out, record),
        PackedNodeRef::Cell {
            digest,
            sheet,
            name,
            address,
            cell,
            references,
        } => {
            let mut a1_buf = [0u8; 16];
            let a1_len = format_a1_buf(address, &mut a1_buf);
            let a1 = &a1_buf[..a1_len];

            out.extend_from_slice(b"{\"id\":");
            push_digest_id(out, b"nd_", digest);
            out.extend_from_slice(b",\"kind\":\"cell\",\"label\":\"");
            push_json_str_body(out, name);
            out.push(b'!');
            out.extend_from_slice(a1);
            out.extend_from_slice(b"\",\"properties\":{\"address\":\"");
            out.extend_from_slice(a1);
            out.push(b'"');

            match cell.content() {
                teburu_core::sheet::CellContent::Value(value) => {
                    out.extend_from_slice(b",\"content_kind\":\"value\"");
                    if let Some(cm) = cell.metadata_cm() {
                        out.extend_from_slice(b",\"metadata_cm\":");
                        push_u64(out, u64::from(cm));
                    }
                    if let Some(vm) = cell.metadata_vm() {
                        out.extend_from_slice(b",\"metadata_vm\":");
                        push_u64(out, u64::from(vm));
                    }
                    out.extend_from_slice(b",\"sheet_id\":");
                    push_json_str(out, sheet.to_text().as_str());
                    out.extend_from_slice(b",\"sheet_name\":");
                    push_json_str(out, name);
                    if let Some(style) = cell.style_index() {
                        out.extend_from_slice(b",\"style_index\":");
                        push_u64(out, u64::from(style));
                    }
                    push_cell_graph_value_pair(out, b",\"value\":", b",\"value_kind\":", value)?;
                }
                teburu_core::sheet::CellContent::Formula(formula) => {
                    use teburu_core::sheet::FormulaKind;
                    if let Some(cached) = formula.cached_value() {
                        push_cell_graph_value_pair(
                            out,
                            b",\"cached_value\":",
                            b",\"cached_value_kind\":",
                            cached,
                        )?;
                    }
                    out.extend_from_slice(b",\"content_kind\":\"formula\"");
                    if let FormulaKind::DataTable {
                        two_dimensional,
                        row_input,
                        ..
                    } = formula.kind()
                    {
                        out.extend_from_slice(b",\"formula_data_table_2d\":");
                        push_bool(out, two_dimensional);
                        out.extend_from_slice(b",\"formula_data_table_row_input\":");
                        push_bool(out, row_input);
                    }
                    out.extend_from_slice(b",\"formula_dynamic\":false,\"formula_kind\":");
                    push_json_str(out, formula.kind().name());
                    out.extend_from_slice(
                        b",\"formula_opaque\":false,\"formula_parse_status\":\"parsed\"",
                    );
                    let range = match formula.kind() {
                        FormulaKind::Shared { range, .. }
                        | FormulaKind::Array { range }
                        | FormulaKind::DynamicArray { range }
                        | FormulaKind::DataTable { range, .. } => range,
                        FormulaKind::Normal => None,
                    };
                    if let Some(range) = range {
                        out.extend_from_slice(b",\"formula_range\":");
                        push_json_str(out, &range.to_string());
                    }
                    out.extend_from_slice(b",\"formula_raw\":");
                    push_json_str(out, formula.raw_text());
                    out.extend_from_slice(b",\"formula_reference_count\":");
                    push_i64(out, i64::try_from(references).unwrap_or(i64::MAX));
                    if let FormulaKind::Shared { index, master, .. } = formula.kind() {
                        out.extend_from_slice(b",\"formula_shared_index\":");
                        push_u64(out, u64::from(index));
                        if let Some(master) = master {
                            let mut m_buf = [0u8; 16];
                            let m_len = format_a1_buf(master, &mut m_buf);
                            out.extend_from_slice(b",\"formula_shared_master\":\"");
                            out.extend_from_slice(&m_buf[..m_len]);
                            out.push(b'"');
                        }
                    }
                    out.extend_from_slice(b",\"formula_volatile\":false");
                    if let Some(cm) = cell.metadata_cm() {
                        out.extend_from_slice(b",\"metadata_cm\":");
                        push_u64(out, u64::from(cm));
                    }
                    if let Some(vm) = cell.metadata_vm() {
                        out.extend_from_slice(b",\"metadata_vm\":");
                        push_u64(out, u64::from(vm));
                    }
                    out.extend_from_slice(b",\"sheet_id\":");
                    push_json_str(out, sheet.to_text().as_str());
                    out.extend_from_slice(b",\"sheet_name\":");
                    push_json_str(out, name);
                    if let Some(style) = cell.style_index() {
                        out.extend_from_slice(b",\"style_index\":");
                        push_u64(out, u64::from(style));
                    }
                }
            }
            out.extend_from_slice(b"}}");
            Ok(())
        }
        PackedNodeRef::Point {
            digest,
            sheet,
            name,
            address,
        } => {
            let mut a1_buf = [0u8; 16];
            let a1_len = format_a1_buf(address, &mut a1_buf);
            let a1 = &a1_buf[..a1_len];

            out.extend_from_slice(b"{\"id\":");
            push_digest_id(out, b"nd_", digest);
            out.extend_from_slice(b",\"kind\":\"range\",\"label\":\"");
            push_json_str_body(out, name);
            out.push(b'!');
            out.extend_from_slice(a1);
            out.extend_from_slice(b"\",\"properties\":{\"bottom_right\":\"");
            out.extend_from_slice(a1);
            out.extend_from_slice(b"\",\"bounds\":\"");
            out.extend_from_slice(a1);
            out.extend_from_slice(b"\",\"cell_count\":1,\"col_count\":1,\"display\":\"");
            push_json_str_body(out, name);
            out.push(b'!');
            out.extend_from_slice(a1);
            out.extend_from_slice(b"\",\"form\":\"cell\",\"range_key\":\"cell|single:");
            push_json_str_body(out, name);
            out.push(b'|');
            out.extend_from_slice(a1);
            out.extend_from_slice(b"|-\",\"resolution\":\"resolved\",\"row_count\":1,\"sheet\":");
            push_json_str(out, name);
            out.extend_from_slice(b",\"sheet_id\":");
            push_json_str(out, sheet.to_text().as_str());
            out.extend_from_slice(b",\"top_left\":\"");
            out.extend_from_slice(a1);
            out.extend_from_slice(b"\"}}");
            Ok(())
        }
    }
}

pub(super) fn push_packed_edge(
    out: &mut Vec<u8>,
    edge: PackedEdgeRef<'_>,
) -> Result<(), BundleError> {
    match edge {
        PackedEdgeRef::Record(record) => {
            out.extend_from_slice(b"{\"from\":");
            push_json_str(out, record.from.to_text().as_str());
            out.extend_from_slice(b",\"id\":");
            push_json_str(out, record.id.to_text().as_str());
            out.extend_from_slice(b",\"kind\":");
            push_json_str(out, record.kind.as_str());
            out.extend_from_slice(b",\"ordinal\":");
            push_u64(out, u64::from(record.ordinal));
            out.extend_from_slice(b",\"properties\":{");
            for (index, (key, value)) in record.properties.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                push_json_str(out, key);
                out.push(b':');
                push_graph_value(out, value)?;
            }
            out.extend_from_slice(b"},\"to\":");
            push_json_str(out, record.to.to_text().as_str());
            out.push(b'}');
            Ok(())
        }
        PackedEdgeRef::Local {
            digest,
            source,
            target,
            kind,
            ordinal,
        } => {
            out.extend_from_slice(b"{\"from\":");
            push_digest_id(out, b"nd_", source);
            out.extend_from_slice(b",\"id\":");
            push_digest_id(out, b"ed_", digest);
            out.extend_from_slice(b",\"kind\":");
            push_json_str(out, kind.as_str());
            out.extend_from_slice(b",\"ordinal\":");
            push_u64(out, u64::from(ordinal));
            if kind == EdgeKind::References {
                out.extend_from_slice(
                    b",\"properties\":{\"marker\":\"static\",\"reference_kind\":\"cell\",\"resolution\":\"resolved\"},\"to\":",
                );
            } else {
                out.extend_from_slice(b",\"properties\":{},\"to\":");
            }
            push_digest_id(out, b"nd_", target);
            out.push(b'}');
            Ok(())
        }
    }
}
