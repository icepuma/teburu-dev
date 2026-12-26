use std::collections::BTreeMap;

use serde::ser::{Serialize, SerializeMap, SerializeSeq, Serializer};
use teburu::teburu_graph::{Edge, GraphValue, Node, Properties};
use teburu::teburu_ooxml::{NamespaceFlavor, OoxmlWorkbookKind};
use teburu::teburu_wire::bundle::DiagnosticDto;
use wasm_bindgen::{JsCast, JsValue};

use super::WorkbookHandle;
use crate::error::WasmError;
use crate::util::diagnostics_to_dtos;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct WorkbookInfoView<'a> {
    format: Option<FormatView<'a>>,
    revision: u64,
    workbook_id: String,
    f0_eligible: bool,
    readiness: &'a str,
    capabilities: CapabilitiesView<'a>,
    fidelity: FidelityView<'a>,
    diagnostics: Vec<DiagnosticDto>,
    sheet_count: usize,
    cell_count: u64,
    has_vba_project: bool,
    sheets: Vec<SheetInfoView<'a>>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct FormatView<'a> {
    kind: &'static str,
    namespace: &'static str,
    extension: &'a str,
    workbook_part: &'a str,
    content_type: &'a str,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct SheetInfoView<'a> {
    id: String,
    name: &'a str,
    kind: &'a str,
    visibility: &'a str,
    cell_count: usize,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CapabilitiesView<'a> {
    has_vba_project: bool,
    has_external_links: bool,
    has_tables: bool,
    has_defined_names: bool,
    has_shared_formulas: bool,
    has_array_formulas: bool,
    has_dynamic_array_formulas: bool,
    has_data_table_formulas: bool,
    has_non_worksheet_sheets: bool,
    has_hidden_sheets: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    ooxml: Option<OoxmlCapabilitiesView<'a>>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct OoxmlCapabilitiesView<'a> {
    part_count: usize,
    relationship_part_count: usize,
    worksheet_count: usize,
    has_vba_project: bool,
    has_external_links: bool,
    has_tables: bool,
    has_charts: bool,
    has_drawings: bool,
    has_pivot_tables: bool,
    has_pivot_caches: bool,
    has_slicers: bool,
    has_connections: bool,
    has_query_tables: bool,
    has_comments: bool,
    has_threaded_comments: bool,
    has_signatures: bool,
    has_custom_xml: bool,
    has_active_x: bool,
    has_web_extensions: bool,
    opaque_parts: Vec<&'a str>,
    opaque_part_count: usize,
    has_opaque_parts: bool,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FidelityView<'a> {
    opaque_features: &'a [String],
    edit_blockers: &'a [String],
    notes: &'a [String],
    blocks_edits: bool,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct EmitReportView {
    bytes: usize,
    f0_byte_identical: bool,
    output_equals_original: bool,
    pass_through: bool,
    original_archive_sha256: Option<String>,
    output_sha256: String,
    modified_parts: Vec<ModifiedPartView>,
    removed_parts: Vec<String>,
    changed_cells: Vec<String>,
    preserved_opaque_features: Vec<String>,
    notes: Vec<String>,
    warnings: Vec<String>,
    vba_project_preserved: bool,
    vba_project_sha256: Option<String>,
    calc_metadata_updated: bool,
    calc_chain_removed: bool,
    recalc_marked: bool,
    excel_acceptance_verified: bool,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ModifiedPartView {
    part: String,
    kind: &'static str,
    before_sha256: Option<String>,
    after_sha256: Option<String>,
}

impl<'a> WorkbookInfoView<'a> {
    pub(super) fn from_handle(workbook: &'a WorkbookHandle) -> Self {
        Self {
            format: workbook.info.as_ref().map(|info| FormatView {
                kind: ooxml_kind(info.kind()),
                namespace: namespace_name(info.namespace_flavor()),
                extension: info.extension_hint(),
                workbook_part: info.workbook_part().as_str(),
                content_type: info.workbook_content_type(),
            }),
            revision: workbook.document.revision().get(),
            workbook_id: workbook
                .document
                .workbook()
                .id()
                .to_text()
                .as_str()
                .to_owned(),
            f0_eligible: workbook.document.is_f0_eligible(),
            readiness: workbook.document.emission_readiness().as_str(),
            capabilities: CapabilitiesView::from_handle(workbook),
            fidelity: FidelityView::from_handle(workbook),
            diagnostics: diagnostics_to_dtos(workbook.document.diagnostics()),
            sheet_count: workbook.document.workbook().sheets().len(),
            cell_count: workbook.document.workbook().cell_count(),
            has_vba_project: workbook.document.package().vba_project_bytes().is_some(),
            sheets: workbook
                .document
                .workbook()
                .sheets()
                .iter()
                .map(|sheet| SheetInfoView {
                    id: sheet.id().to_text().as_str().to_owned(),
                    name: sheet.name().as_str(),
                    kind: sheet.kind().as_str(),
                    visibility: sheet.visibility().as_str(),
                    cell_count: sheet.cell_count(),
                })
                .collect(),
        }
    }
}

impl<'a> CapabilitiesView<'a> {
    pub(super) fn from_handle(workbook: &'a WorkbookHandle) -> Self {
        let technical = workbook.document.capabilities();
        let ooxml = workbook.info.as_ref().map(|info| {
            let caps = info.capabilities();
            OoxmlCapabilitiesView {
                part_count: caps.part_count,
                relationship_part_count: caps.relationship_part_count,
                worksheet_count: caps.worksheet_count,
                has_vba_project: caps.has_vba_project,
                has_external_links: caps.has_external_links,
                has_tables: caps.has_tables,
                has_charts: caps.has_charts,
                has_drawings: caps.has_drawings,
                has_pivot_tables: caps.has_pivot_tables,
                has_pivot_caches: caps.has_pivot_caches,
                has_slicers: caps.has_slicers,
                has_connections: caps.has_connections,
                has_query_tables: caps.has_query_tables,
                has_comments: caps.has_comments,
                has_threaded_comments: caps.has_threaded_comments,
                has_signatures: caps.has_signatures,
                has_custom_xml: caps.has_custom_xml,
                has_active_x: caps.has_active_x,
                has_web_extensions: caps.has_web_extensions,
                opaque_parts: caps
                    .opaque_parts
                    .iter()
                    .map(teburu::teburu_core::PartName::as_str)
                    .collect(),
                opaque_part_count: caps.opaque_part_count(),
                has_opaque_parts: caps.has_opaque_parts(),
            }
        });
        Self {
            has_vba_project: technical.has_vba_project,
            has_external_links: technical.has_external_links,
            has_tables: technical.has_tables,
            has_defined_names: technical.has_defined_names,
            has_shared_formulas: technical.has_shared_formulas,
            has_array_formulas: technical.has_array_formulas,
            has_dynamic_array_formulas: technical.has_dynamic_array_formulas,
            has_data_table_formulas: technical.has_data_table_formulas,
            has_non_worksheet_sheets: technical.has_non_worksheet_sheets,
            has_hidden_sheets: technical.has_hidden_sheets,
            ooxml,
        }
    }
}

impl<'a> FidelityView<'a> {
    pub(super) fn from_handle(workbook: &'a WorkbookHandle) -> Self {
        let fidelity = workbook.document.fidelity();
        Self {
            opaque_features: fidelity.opaque_features(),
            edit_blockers: fidelity.edit_blockers(),
            notes: fidelity.notes(),
            blocks_edits: fidelity.blocks_edits(),
        }
    }
}

impl EmitReportView {
    pub(super) fn from_emitted(emitted: &teburu::teburu_ooxml::EmittedWorkbook) -> Self {
        let report = emitted.report();
        Self {
            bytes: emitted.len(),
            f0_byte_identical: report.f0_byte_identical,
            output_equals_original: report.output_equals_original,
            pass_through: report.pass_through,
            original_archive_sha256: report.original_archive_sha256.clone(),
            output_sha256: report.output_sha256.clone(),
            modified_parts: report
                .modified_parts
                .iter()
                .map(|part| ModifiedPartView {
                    part: part.part.clone(),
                    kind: part.kind.as_str(),
                    before_sha256: part.before_sha256.clone(),
                    after_sha256: part.after_sha256.clone(),
                })
                .collect(),
            removed_parts: report.removed_parts.clone(),
            changed_cells: report
                .changed_cells
                .iter()
                .map(ToString::to_string)
                .collect(),
            preserved_opaque_features: report.preserved_opaque_features.clone(),
            notes: report.notes.clone(),
            warnings: report.warnings.clone(),
            vba_project_preserved: report.vba_project_preserved,
            vba_project_sha256: report.vba_project_sha256.clone(),
            calc_metadata_updated: report.calc_metadata_updated,
            calc_chain_removed: report.calc_chain_removed,
            recalc_marked: report.recalc_marked,
            excel_acceptance_verified: report.excel_acceptance_verified,
        }
    }
}

/// Zero-copy serializable view of a graph [`Node`].
pub(crate) struct NodeView<'a>(pub(crate) &'a Node);

impl Serialize for NodeView<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let node = self.0;
        let mut map = serializer.serialize_map(Some(4))?;
        map.serialize_entry("id", node.id.to_text().as_str())?;
        map.serialize_entry("kind", node.kind.as_str())?;
        map.serialize_entry("label", node.label.as_str())?;
        map.serialize_entry("properties", &PropertiesView(&node.properties))?;
        map.end()
    }
}

/// Zero-copy serializable view of a graph [`Edge`].
pub(crate) struct EdgeView<'a>(pub(crate) &'a Edge);

impl Serialize for EdgeView<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let edge = self.0;
        let mut map = serializer.serialize_map(Some(6))?;
        map.serialize_entry("id", edge.id.to_text().as_str())?;
        map.serialize_entry("from", edge.from.to_text().as_str())?;
        map.serialize_entry("to", edge.to.to_text().as_str())?;
        map.serialize_entry("kind", edge.kind.as_str())?;
        map.serialize_entry("ordinal", &edge.ordinal)?;
        map.serialize_entry("properties", &PropertiesView(&edge.properties))?;
        map.end()
    }
}

struct PropertiesView<'a>(&'a Properties);

impl Serialize for PropertiesView<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (key, value) in self.0 {
            map.serialize_entry(key.as_str(), &GraphValueView(value))?;
        }
        map.end()
    }
}

struct GraphValueView<'a>(&'a GraphValue);

impl Serialize for GraphValueView<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            GraphValue::Null => serializer.serialize_unit(),
            GraphValue::Bool(flag) => serializer.serialize_bool(*flag),
            GraphValue::Int(integer) => serializer.serialize_i64(*integer),
            GraphValue::Number(number) => {
                if number.is_finite() {
                    serializer.serialize_f64(*number)
                } else {
                    serializer.serialize_unit()
                }
            }
            GraphValue::String(text) => serializer.serialize_str(text.as_str()),
            GraphValue::Array(items) => {
                let mut seq = serializer.serialize_seq(Some(items.len()))?;
                for item in items {
                    seq.serialize_element(&GraphValueView(item))?;
                }
                seq.end()
            }
            GraphValue::Map(entries) => {
                let mut map = serializer.serialize_map(Some(entries.len()))?;
                for (key, value) in entries {
                    map.serialize_entry(key.as_str(), &GraphValueView(value))?;
                }
                map.end()
            }
        }
    }
}

fn ooxml_kind(kind: OoxmlWorkbookKind) -> &'static str {
    match kind {
        OoxmlWorkbookKind::Xlsx => "xlsx",
        OoxmlWorkbookKind::Xlsm => "xlsm",
        OoxmlWorkbookKind::Xltx => "xltx",
        OoxmlWorkbookKind::Xltm => "xltm",
    }
}

fn namespace_name(flavor: NamespaceFlavor) -> &'static str {
    match flavor {
        NamespaceFlavor::Transitional => "transitional",
        NamespaceFlavor::Strict => "strict",
        NamespaceFlavor::Unknown => "unknown",
    }
}

const INITIAL_BYTE_ARRAY_CAP: usize = 64 * 1024;

/// Converts a JS object `{path: Uint8Array}` to a `BTreeMap`.
pub(crate) fn js_byte_map_to_btree(
    value: &JsValue,
) -> Result<BTreeMap<String, Vec<u8>>, WasmError> {
    if !value.is_object() || js_sys::Array::is_array(value) {
        return Err(WasmError::invalid_argument(
            "expected an object mapping entry paths to Uint8Array values",
        ));
    }
    let keys = js_sys::Object::keys(&js_sys::Object::from(value.clone()));
    let mut map = BTreeMap::new();
    for index in 0..keys.length() {
        let key_value = keys.get(index);
        let Some(key) = key_value.as_string() else {
            continue;
        };
        let entry = js_sys::Reflect::get(value, &key_value).map_err(|error| {
            WasmError::invalid_argument(crate::util::js_value_to_string(&error))
        })?;
        if entry.is_string() {
            let Some(text) = entry.as_string() else {
                return Err(WasmError::invalid_argument(
                    "entry path value must be a string or Uint8Array",
                ));
            };
            map.insert(key, text.into_bytes());
        } else if entry.is_instance_of::<js_sys::ArrayBuffer>() {
            let bytes = js_sys::Uint8Array::new(&entry).to_vec();
            map.insert(key, bytes);
        } else if js_sys::ArrayBuffer::is_view(&entry) {
            let buffer =
                js_sys::Reflect::get(&entry, &JsValue::from_str("buffer")).map_err(|error| {
                    WasmError::invalid_argument(crate::util::js_value_to_string(&error))
                })?;
            let offset_value = js_sys::Reflect::get(&entry, &JsValue::from_str("byteOffset"))
                .map_err(|error| {
                    WasmError::invalid_argument(crate::util::js_value_to_string(&error))
                })?;
            let length_value = js_sys::Reflect::get(&entry, &JsValue::from_str("byteLength"))
                .map_err(|error| {
                    WasmError::invalid_argument(crate::util::js_value_to_string(&error))
                })?;
            let byte_offset = u32_from_js(&offset_value, "byteOffset")?;
            let byte_length = u32_from_js(&length_value, "byteLength")?;
            let bytes = js_sys::Uint8Array::new_with_byte_offset_and_length(
                &buffer,
                byte_offset,
                byte_length,
            )
            .to_vec();
            map.insert(key, bytes);
        } else if js_sys::Array::is_array(&entry) {
            let array: &js_sys::Array = entry.unchecked_ref();
            let len = array.length();
            let mut bytes = Vec::new();
            let initial = usize::try_from(len)
                .unwrap_or(INITIAL_BYTE_ARRAY_CAP)
                .min(INITIAL_BYTE_ARRAY_CAP);
            bytes.try_reserve(initial).map_err(|_| {
                WasmError::invalid_argument("byte array entry exceeds available memory")
            })?;
            for element_index in 0..len {
                let item = array.get(element_index);
                let number = item.as_f64().ok_or_else(|| {
                    WasmError::invalid_argument("byte array entries must be numbers")
                })?;
                let byte = byte_from_f64(number)?;
                if bytes.len() == bytes.capacity() {
                    bytes.try_reserve(1).map_err(|_| {
                        WasmError::invalid_argument("byte array entry exceeds available memory")
                    })?;
                }
                bytes.push(byte);
            }
            map.insert(key, bytes);
        } else {
            return Err(WasmError::invalid_argument(format!(
                "entry {key:?} must be a Uint8Array, byte array, or string"
            )));
        }
    }
    Ok(map)
}

/// Converts a `BTreeMap<String, Vec<u8>>` to a JS object `{path: Uint8Array}`.
pub(crate) fn btree_byte_map_to_js(map: &BTreeMap<String, Vec<u8>>) -> Result<JsValue, WasmError> {
    let object = js_sys::Object::new();
    for (key, bytes) in map {
        let array = js_sys::Uint8Array::from(bytes.as_slice());
        js_sys::Reflect::set(&object, &JsValue::from_str(key), &array).map_err(|error| {
            WasmError::invalid_argument(crate::util::js_value_to_string(&error))
        })?;
    }
    Ok(object.into())
}

fn byte_from_f64(number: f64) -> Result<u8, WasmError> {
    if !number.is_finite() || number.fract() != 0.0 || !(0.0..=255.0).contains(&number) {
        return Err(WasmError::invalid_argument(format!(
            "byte array entry {number} must be an integer in 0..=255"
        )));
    }
    let integer = number as i64;
    u8::try_from(integer).map_err(|_| {
        WasmError::invalid_argument(format!(
            "byte array entry {number} must be an integer in 0..=255"
        ))
    })
}

fn u32_from_js(value: &JsValue, field: &str) -> Result<u32, WasmError> {
    let number = value.as_f64().ok_or_else(|| {
        WasmError::invalid_argument(format!("ArrayBufferView {field} must be a number"))
    })?;
    if !number.is_finite() || number.fract() != 0.0 || number < 0.0 || number > f64::from(u32::MAX)
    {
        return Err(WasmError::invalid_argument(format!(
            "ArrayBufferView {field} {number} must be an integer in 0..={}",
            u32::MAX
        )));
    }
    u32::try_from(number as i64).map_err(|_| {
        WasmError::invalid_argument(format!(
            "ArrayBufferView {field} {number} must be an integer in 0..={}",
            u32::MAX
        ))
    })
}

#[cfg(feature = "full-functions")]
pub(super) fn style_tables(
    styles: &teburu::teburu_ooxml::styles::CellStyles,
) -> Result<JsValue, JsValue> {
    use teburu::teburu_ooxml::styles::Color;

    #[derive(serde::Serialize)]
    struct ColorView {
        rgb: Option<u32>,
        theme: Option<u32>,
        indexed: Option<u32>,
        tint: Option<f64>,
    }

    #[derive(serde::Serialize)]
    struct FontView<'a> {
        name: Option<&'a str>,
        size: Option<f64>,
        bold: bool,
        italic: bool,
        underline: bool,
        strike: bool,
        color: Option<ColorView>,
    }

    #[derive(serde::Serialize)]
    struct BorderEdgeView<'a> {
        style: Option<&'a str>,
        color: Option<ColorView>,
    }

    #[derive(serde::Serialize)]
    struct FormatView<'a> {
        font: u32,
        fill: u32,
        border: u32,
        number: u32,
        horizontal: Option<&'a str>,
        vertical: Option<&'a str>,
        wrap: bool,
    }

    struct NumberFormatMap<'a>(&'a BTreeMap<u32, String>);

    impl Serialize for NumberFormatMap<'_> {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            let mut map = serializer.serialize_map(Some(self.0.len()))?;
            for (id, code) in self.0 {
                map.serialize_entry(&id.to_string(), code)?;
            }
            map.end()
        }
    }

    #[derive(serde::Serialize)]
    struct StyleTablesView<'a> {
        fonts: Vec<FontView<'a>>,
        borders: Vec<[BorderEdgeView<'a>; 4]>,
        formats: Vec<FormatView<'a>>,
        fills: Vec<Option<ColorView>>,
        numbers: NumberFormatMap<'a>,
        theme: &'a [Option<u32>; 12],
    }

    let color = |c: &Option<Color>| {
        c.as_ref().map(|c| ColorView {
            rgb: c.rgb,
            theme: c.theme,
            indexed: c.indexed,
            tint: c.tint,
        })
    };
    let view = StyleTablesView {
        fonts: styles
            .fonts
            .iter()
            .map(|f| FontView {
                name: f.name.as_deref(),
                size: f.size,
                bold: f.bold,
                italic: f.italic,
                underline: f.underline,
                strike: f.strike,
                color: color(&f.color),
            })
            .collect(),
        borders: styles
            .borders
            .iter()
            .map(|b| {
                b.each_ref().map(|edge| BorderEdgeView {
                    style: edge.style.as_deref(),
                    color: color(&edge.color),
                })
            })
            .collect(),
        formats: styles
            .formats
            .iter()
            .map(|f| FormatView {
                font: f.font,
                fill: f.fill,
                border: f.border,
                number: f.number,
                horizontal: f.horizontal.as_deref(),
                vertical: f.vertical.as_deref(),
                wrap: f.wrap,
            })
            .collect(),
        fills: styles.fills.iter().map(color).collect(),
        numbers: NumberFormatMap(&styles.numbers),
        theme: &styles.theme,
    };
    crate::util::to_js_serializable(&view).map_err(|error| error.to_js())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_from_f64_validates_exact_u8_range() {
        assert_eq!(byte_from_f64(0.0).expect("0"), 0);
        assert_eq!(byte_from_f64(-0.0).expect("-0"), 0);
        assert_eq!(byte_from_f64(255.0).expect("255"), 255);
        for invalid in [f64::NAN, f64::INFINITY, -1.0, 1.5, 256.0, 1000.0] {
            let err = byte_from_f64(invalid).expect_err("invalid byte must fail");
            assert_eq!(err.code, "teburu.invalid_argument");
        }
    }
}
