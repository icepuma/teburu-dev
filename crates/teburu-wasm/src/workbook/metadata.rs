use super::{
    BTreeMap, Edge, GraphValue, JsCast, JsValue, JsonValue, NamespaceFlavor, Node,
    OoxmlWorkbookKind, WasmError, WorkbookHandle, diagnostics_json, json,
};

pub(super) fn info_json(workbook: &WorkbookHandle) -> Result<JsonValue, WasmError> {
    let mut value = json!({
        "format": workbook.info.as_ref().map(|info| json!({
            "kind": ooxml_kind(info.kind()),
            "namespace": namespace_name(info.namespace_flavor()),
            "extension": info.extension_hint(),
            "workbookPart": info.workbook_part().as_str(),
            "contentType": info.workbook_content_type(),
        })),
        "revision": workbook.document.revision().get(),
        "workbookId": workbook.document.workbook().id().to_text().as_str(),
        "f0Eligible": workbook.document.is_f0_eligible(),
        "readiness": workbook.document.emission_readiness().as_str(),
        "capabilities": capabilities_json(workbook)?,
        "fidelity": fidelity_json(workbook)?,
        "diagnostics": diagnostics_json(workbook.document.diagnostics())?,
        "sheetCount": workbook.document.workbook().sheets().len(),
        "cellCount": workbook.document.workbook().cell_count(),
        "hasVbaProject": workbook.document.package().vba_project_bytes().is_some(),
    });
    if let Some(object) = value.as_object_mut() {
        object.insert(
            "sheets".to_owned(),
            json!(
                workbook
                    .document
                    .workbook()
                    .sheets()
                    .iter()
                    .map(|sheet| json!({
                        "id": sheet.id().to_text().as_str(),
                        "name": sheet.name().as_str(),
                        "kind": sheet.kind().as_str(),
                        "visibility": sheet.visibility().as_str(),
                        "cellCount": sheet.cell_count(),
                    }))
                    .collect::<Vec<_>>()
            ),
        );
    }
    Ok(value)
}

pub(super) fn capabilities_json(workbook: &WorkbookHandle) -> Result<JsonValue, WasmError> {
    let technical = &workbook.document.capabilities();
    let mut value = json!({
        "hasVbaProject": technical.has_vba_project,
        "hasExternalLinks": technical.has_external_links,
        "hasTables": technical.has_tables,
        "hasDefinedNames": technical.has_defined_names,
        "hasSharedFormulas": technical.has_shared_formulas,
        "hasArrayFormulas": technical.has_array_formulas,
        "hasDynamicArrayFormulas": technical.has_dynamic_array_formulas,
        "hasDataTableFormulas": technical.has_data_table_formulas,
        "hasNonWorksheetSheets": technical.has_non_worksheet_sheets,
        "hasHiddenSheets": technical.has_hidden_sheets,
    });
    if let (Some(info), Some(object)) = (&workbook.info, value.as_object_mut()) {
        let caps = info.capabilities();
        let ooxml = json!({
            "partCount": caps.part_count,
            "relationshipPartCount": caps.relationship_part_count,
            "worksheetCount": caps.worksheet_count,
            "hasVbaProject": caps.has_vba_project,
            "hasExternalLinks": caps.has_external_links,
            "hasTables": caps.has_tables,
            "hasCharts": caps.has_charts,
            "hasDrawings": caps.has_drawings,
            "hasPivotTables": caps.has_pivot_tables,
            "hasPivotCaches": caps.has_pivot_caches,
            "hasSlicers": caps.has_slicers,
            "hasConnections": caps.has_connections,
            "hasQueryTables": caps.has_query_tables,
            "hasComments": caps.has_comments,
            "hasThreadedComments": caps.has_threaded_comments,
            "hasSignatures": caps.has_signatures,
            "hasCustomXml": caps.has_custom_xml,
            "hasActiveX": caps.has_active_x,
            "hasWebExtensions": caps.has_web_extensions,
            "opaqueParts": caps.opaque_parts.iter().map(teburu::teburu_core::PartName::as_str).collect::<Vec<_>>(),
            "opaquePartCount": caps.opaque_part_count(),
            "hasOpaqueParts": caps.has_opaque_parts(),
        });
        object.insert("ooxml".to_owned(), ooxml);
    }
    Ok(value)
}

pub(super) fn fidelity_json(workbook: &WorkbookHandle) -> Result<JsonValue, WasmError> {
    let fidelity = workbook.document.fidelity();
    Ok(json!({
        "opaqueFeatures": fidelity.opaque_features(),
        "editBlockers": fidelity.edit_blockers(),
        "notes": fidelity.notes(),
        "blocksEdits": fidelity.blocks_edits(),
    }))
}

pub(super) fn emission_report_json(emitted: &teburu::teburu_ooxml::EmittedWorkbook) -> JsonValue {
    let report = emitted.report();
    json!({
        "bytes": emitted.len(),
        "f0ByteIdentical": report.f0_byte_identical,
        "outputEqualsOriginal": report.output_equals_original,
        "passThrough": report.pass_through,
        "originalArchiveSha256": report.original_archive_sha256,
        "outputSha256": report.output_sha256,
        "modifiedParts": report.modified_parts.iter().map(|part| json!({
            "part": part.part,
            "kind": part.kind.as_str(),
            "beforeSha256": part.before_sha256,
            "afterSha256": part.after_sha256,
        })).collect::<Vec<_>>(),
        "removedParts": report.removed_parts,
        "changedCells": report.changed_cells.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "preservedOpaqueFeatures": report.preserved_opaque_features,
        "notes": report.notes,
        "warnings": report.warnings,
        "vbaProjectPreserved": report.vba_project_preserved,
        "vbaProjectSha256": report.vba_project_sha256,
        "calcMetadataUpdated": report.calc_metadata_updated,
        "calcChainRemoved": report.calc_chain_removed,
        "recalcMarked": report.recalc_marked,
        "excelAcceptanceVerified": report.excel_acceptance_verified,
    })
}

pub(crate) fn node_json(node: &Node) -> JsonValue {
    let mut record = serde_json::Map::new();
    record.insert("id".into(), node.id.to_text().as_str().into());
    record.insert("kind".into(), node.kind.as_str().into());
    record.insert("label".into(), node.label.as_str().into());
    record.insert("properties".into(), properties_json(&node.properties));
    JsonValue::Object(record)
}

pub(crate) fn edge_json(edge: &Edge) -> JsonValue {
    let mut record = serde_json::Map::new();
    record.insert("id".into(), edge.id.to_text().as_str().into());
    record.insert("from".into(), edge.from.to_text().as_str().into());
    record.insert("to".into(), edge.to.to_text().as_str().into());
    record.insert("kind".into(), edge.kind.as_str().into());
    record.insert("ordinal".into(), edge.ordinal.into());
    record.insert("properties".into(), properties_json(&edge.properties));
    JsonValue::Object(record)
}

pub(crate) fn properties_json(properties: &teburu::teburu_graph::Properties) -> JsonValue {
    let mut map = serde_json::Map::new();
    for (key, value) in properties {
        map.insert(key.to_string(), graph_value_json(value));
    }
    JsonValue::Object(map)
}

pub(crate) fn graph_value_json(value: &GraphValue) -> JsonValue {
    match value {
        GraphValue::Null => JsonValue::Null,
        GraphValue::Bool(flag) => JsonValue::Bool(*flag),
        GraphValue::Int(integer) => json!(*integer),
        GraphValue::Number(number) => {
            serde_json::Number::from_f64(*number).map_or(JsonValue::Null, JsonValue::Number)
        }
        GraphValue::String(text) => JsonValue::String(text.to_string()),
        GraphValue::Array(items) => JsonValue::Array(items.iter().map(graph_value_json).collect()),
        GraphValue::Map(entries) => {
            let mut map = serde_json::Map::new();
            for (key, value) in entries {
                map.insert(key.to_string(), graph_value_json(value));
            }
            JsonValue::Object(map)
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
        } else if js_sys::ArrayBuffer::is_view(&entry)
            || entry.is_instance_of::<js_sys::ArrayBuffer>()
        {
            let bytes = js_sys::Uint8Array::new(&entry).to_vec();
            map.insert(key, bytes);
        } else if js_sys::Array::is_array(&entry) {
            let array = js_sys::Array::from(&entry);
            let mut bytes = Vec::with_capacity(array.length() as usize);
            for item in array.iter() {
                let number = item.as_f64().ok_or_else(|| {
                    WasmError::invalid_argument("byte array entries must be numbers")
                })?;
                bytes.push(number as u8);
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
