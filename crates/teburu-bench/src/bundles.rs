use super::{
    ImportedWorkbook, JsonLimits, JsonValue, Prepared, WorkbookDocument, base64, dense_xlsx,
    export_bundle_json, export_bundle_ndjson, export_bundle_zip_bytes, export_graph_only_json,
    import_bundle_json, import_bundle_ndjson, import_bundle_zip_bytes, mix_bytes, parse_str,
    sha256_hex, to_canonical_string,
};

pub(super) fn prepare_bundle_json_export(quick: bool) -> Result<Prepared, String> {
    let (bytes, document) = bundle_document(quick)?;
    let input_bytes = bytes.len() as u64;
    let probe = export_bundle_json(&document).map_err(|error| error.to_string())?;
    let output_bytes = probe.len() as u64;
    let memory = document
        .workbook()
        .sheets()
        .iter()
        .map(|sheet| sheet.data().memory_estimate_bytes() as u64)
        .sum();
    Ok(Prepared {
        step: Box::new(move || {
            let json = export_bundle_json(&document).map_err(|error| error.to_string())?;
            Ok(json.len() as u64 ^ mix_bytes(0, json.as_bytes()))
        }),
        input_bytes,
        output_bytes,
        memory_proxy_bytes: memory,
        notes: "includes graph projection + canonical JSON/base64 blobs".to_owned(),
    })
}

pub(super) fn prepare_bundle_json_import(quick: bool) -> Result<Prepared, String> {
    let (bytes, document) = bundle_document(quick)?;
    let json = export_bundle_json(&document).map_err(|error| error.to_string())?;
    let input_bytes = json.len() as u64;
    let memory = json.len() as u64;
    Ok(Prepared {
        step: Box::new(move || {
            let restored = import_bundle_json(&json).map_err(|error| error.to_string())?;
            let doc = restored.document().map_err(|error| error.to_string())?;
            Ok(doc.revision().get() ^ input_bytes)
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: memory,
        notes: format!("source xlsx bytes={}", bytes.len()),
    })
}

pub(super) fn prepare_bundle_ndjson_export(quick: bool) -> Result<Prepared, String> {
    let (bytes, document) = bundle_document(quick)?;
    let input_bytes = bytes.len() as u64;
    let probe = export_bundle_ndjson(&document).map_err(|error| error.to_string())?;
    let output_bytes: u64 = probe.values().map(|value| value.len() as u64).sum();
    Ok(Prepared {
        step: Box::new(move || {
            let entries = export_bundle_ndjson(&document).map_err(|error| error.to_string())?;
            let total: u64 = entries.values().map(|value| value.len() as u64).sum();
            Ok(total ^ entries.len() as u64)
        }),
        input_bytes,
        output_bytes,
        memory_proxy_bytes: input_bytes * 3,
        notes: "in-memory NDJSON tables + raw blob files directory map".to_owned(),
    })
}

pub(super) fn prepare_bundle_ndjson_import(quick: bool) -> Result<Prepared, String> {
    let (bytes, document) = bundle_document(quick)?;
    let entries = export_bundle_ndjson(&document).map_err(|error| error.to_string())?;
    let input_bytes: u64 = entries.values().map(|value| value.len() as u64).sum();
    Ok(Prepared {
        step: Box::new(move || {
            let restored = import_bundle_ndjson(&entries).map_err(|error| error.to_string())?;
            let doc = restored.document().map_err(|error| error.to_string())?;
            Ok(doc.revision().get() ^ input_bytes)
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: input_bytes,
        notes: format!("source xlsx bytes={}", bytes.len()),
    })
}

pub(super) fn prepare_bundle_zip_export(quick: bool) -> Result<Prepared, String> {
    let (bytes, document) = bundle_document(quick)?;
    let input_bytes = bytes.len() as u64;
    let probe = export_bundle_zip_bytes(&document).map_err(|error| error.to_string())?;
    let output_bytes = probe.len() as u64;
    Ok(Prepared {
        step: Box::new(move || {
            let zip = export_bundle_zip_bytes(&document).map_err(|error| error.to_string())?;
            Ok(zip.len() as u64 ^ mix_bytes(1, &zip))
        }),
        input_bytes,
        output_bytes,
        memory_proxy_bytes: input_bytes * 2,
        notes: "deterministic ZIP container of NDJSON tables + blobs".to_owned(),
    })
}

pub(super) fn prepare_bundle_zip_import(quick: bool) -> Result<Prepared, String> {
    let (bytes, document) = bundle_document(quick)?;
    let zip = export_bundle_zip_bytes(&document).map_err(|error| error.to_string())?;
    let input_bytes = zip.len() as u64;
    Ok(Prepared {
        step: Box::new(move || {
            let restored = import_bundle_zip_bytes(&zip).map_err(|error| error.to_string())?;
            let doc = restored.document().map_err(|error| error.to_string())?;
            Ok(doc.revision().get() ^ input_bytes)
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: input_bytes,
        notes: format!("source xlsx bytes={}", bytes.len()),
    })
}

pub(super) fn prepare_bundle_graph_only(quick: bool) -> Result<Prepared, String> {
    let (bytes, document) = bundle_document(quick)?;
    let graph = teburu::teburu_graph::WorkbookGraph::from_document(&document).graph;
    let input_bytes = bytes.len() as u64;
    let probe = export_graph_only_json(&graph).map_err(|error| error.to_string())?;
    let output_bytes = probe.len() as u64;
    let memory = graph.node_count() as u64 * 128;
    Ok(Prepared {
        step: Box::new(move || {
            let json = export_graph_only_json(&graph).map_err(|error| error.to_string())?;
            Ok(json.len() as u64 ^ mix_bytes(2, json.as_bytes()))
        }),
        input_bytes,
        output_bytes,
        memory_proxy_bytes: memory,
        notes: "nodes/edges only; no package blobs".to_owned(),
    })
}

pub(super) fn prepare_wire_blob_codec(quick: bool) -> Result<Prepared, String> {
    let size = if quick { 64 * 1024 } else { 512 * 1024 };
    let blob: Vec<u8> = (0..size)
        .map(|index| ((index * 31 + 17) % 251) as u8)
        .collect();
    let input_bytes = blob.len() as u64;
    let blob = std::sync::Arc::new(blob);
    Ok(Prepared {
        step: Box::new(move || {
            let encoded = base64::encode(&blob);
            let decoded = base64::decode(&encoded).map_err(|error| error.to_string())?;
            if decoded != *blob {
                return Err("base64 round-trip mismatch".to_owned());
            }
            let digest = sha256_hex(&decoded);
            Ok(mix_bytes(3, digest.as_bytes()) ^ decoded.len() as u64)
        }),
        input_bytes,
        output_bytes: input_bytes * 4 / 3,
        memory_proxy_bytes: input_bytes * 3,
        notes: "blob content-addressing hot path (base64 + SHA-256)".to_owned(),
    })
}

pub(super) fn prepare_wire_json_canonical(quick: bool) -> Result<Prepared, String> {
    let rows = if quick { 200 } else { 1500 };
    let mut items = Vec::with_capacity(rows);
    for index in 0..rows {
        items.push(serde_json::json!({
            "id": index,
            "name": format!("row-{index:05}"),
            "value": (index as f64) * 1.5,
            "flags": [index % 2 == 0, index % 3 == 0],
        }));
    }
    let value = JsonValue::Array(items);
    let text = to_canonical_string(&value).map_err(|error| error.to_string())?;
    let input_bytes = text.len() as u64;
    let text = std::sync::Arc::new(text);
    Ok(Prepared {
        step: Box::new(move || {
            let parsed =
                parse_str(&text, &JsonLimits::DEFAULT).map_err(|error| error.to_string())?;
            let canonical = to_canonical_string(&parsed).map_err(|error| error.to_string())?;
            Ok(canonical.len() as u64 ^ mix_bytes(4, canonical.as_bytes()))
        }),
        input_bytes,
        output_bytes: input_bytes,
        memory_proxy_bytes: input_bytes * 2,
        notes: "wire canonical parse/re-encode plumbing".to_owned(),
    })
}

fn bundle_document(quick: bool) -> Result<(Vec<u8>, WorkbookDocument), String> {
    let dataset = if quick {
        dense_xlsx(16, 6)
    } else {
        dense_xlsx(80, 8)
    }
    .map_err(|error| error.to_string())?;
    let imported =
        ImportedWorkbook::from_bytes(&dataset.bytes).map_err(|error| error.to_string())?;
    Ok((dataset.bytes, imported.into_document()))
}
