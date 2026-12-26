//! Facade bundle lossless export/import, F0 emission, graph-only read-only,
//! missing-blob fail-closed, and edited emission tests (M2-23/M2-25/M7-06/
//! M7-08/M7-13).

mod common;

use common::{quote_workbook, synthetic_workbook, synthetic_xlsx_bytes, wild_path};
use teburu::bundle::{
    BundleError, emit_bundle, export_bundle_json, export_bundle_json_bytes, export_bundle_ndjson,
    export_bundle_zip_bytes, export_graph_only_json, export_graph_only_ndjson,
    export_graph_only_zip_bytes, graph_only_bundle_from_document, import_bundle_json,
    import_bundle_json_bytes, import_bundle_ndjson, import_bundle_zip_bytes,
    verify_restored_bundle_blobs,
};
use teburu::teburu_core::{CellAddr, CellValue, DocumentEdit, Limits, sha256_hex};
use teburu::teburu_ooxml::validate::validate_bytes;
use teburu::teburu_wire::json::{JsonValue, parse_str};
use teburu::workbook::ImportedWorkbook;

fn assert_f0_roundtrip(bytes: &[u8]) {
    let imported = ImportedWorkbook::from_bytes(bytes).expect("import");
    assert!(imported.is_f0_eligible());
    assert!(imported.emit().expect("direct emit").bytes == bytes);
    let document = imported.document();

    let json = export_bundle_json(document).expect("json bundle");
    assert!(json.contains("teburu.bundle.v2"));
    let restored_json = import_bundle_json(&json).expect("restore json");
    assert!(!restored_json.is_read_only());
    restored_json.require_emittable().expect("full bundle");
    assert_eq!(
        export_bundle_json(restored_json.document().expect("document")).expect("re-export json"),
        json
    );
    let emitted_json = emit_bundle(&restored_json).expect("emit json bundle");
    assert_eq!(emitted_json.bytes, bytes);
    assert!(emitted_json.report.f0_byte_identical);
    assert!(emitted_json.report.pass_through);

    let json_bytes = export_bundle_json_bytes(document).expect("json bytes");
    assert_eq!(json_bytes, json.as_bytes());
    assert_eq!(
        import_bundle_json_bytes(&json_bytes)
            .expect("restore json bytes")
            .document()
            .expect("doc"),
        document
    );

    let map = export_bundle_ndjson(document).expect("ndjson map");
    assert!(map.contains_key("manifest.json"));
    assert!(map.contains_key("nodes.ndjson"));
    assert!(map.contains_key("edges.ndjson"));
    assert!(map.contains_key("package_entries.ndjson"));
    assert!(map.keys().any(|name| name.starts_with("blobs/")));
    let restored_nd = import_bundle_ndjson(&map).expect("restore ndjson");
    assert_eq!(
        restored_nd.document().expect("doc"),
        restored_json.document().expect("doc")
    );
    assert_eq!(restored_nd.graph_nodes(), restored_json.graph_nodes());
    assert_eq!(restored_nd.graph_edges(), restored_json.graph_edges());
    assert_eq!(emit_bundle(&restored_nd).expect("emit ndjson").bytes, bytes);
    let map_repeat = export_bundle_ndjson(document).expect("ndjson repeat");
    assert_eq!(map_repeat, map);

    let zip = export_bundle_zip_bytes(document).expect("zip bytes");
    let zip_repeat = export_bundle_zip_bytes(document).expect("zip repeat");
    assert_eq!(zip, zip_repeat);
    let restored_zip = import_bundle_zip_bytes(&zip).expect("restore zip");
    assert_eq!(
        restored_zip.document().expect("doc"),
        restored_json.document().expect("doc")
    );
    assert_eq!(emit_bundle(&restored_zip).expect("emit zip").bytes, bytes);
}

#[test]
fn synthetic_import_bundle_json_ndjson_zip_emit_f0() {
    let bytes = synthetic_xlsx_bytes();
    assert_f0_roundtrip(&bytes);
    let imported = ImportedWorkbook::from_bytes(&bytes).expect("import");
    assert!(!imported.capabilities().has_vba_project);
    assert!(imported.capabilities().part_count > 0);
    let _ = imported.fidelity().opaque_features();
    let _ = imported.fidelity().edit_blockers();
    let _ = imported.fidelity().notes();
    let _ = imported.diagnostics();
    let graph = imported.graph();
    assert!(graph.node_count() >= 4);
    let evaluation = imported.evaluate().expect("evaluate");
    assert!(!evaluation.values.is_empty());
}

#[test]
fn selected_wild_corpus_import_bundle_emit_f0_parse_only() {
    let selections = [
        "opencalc/minimal.xlsx",
        "ironcalc/calc_arithmetic.xlsx",
        "wolfxl/calc_sum_chain.xlsx",
        "calamine/table-multiple.xlsx",
        "calamine/errors.xlsx",
        "poi/StructuredReferences.xlsx",
        "opencalc/vba-hello.xlsm",
    ];
    let mut tested = 0usize;
    for relative in selections {
        let path = wild_path(relative);
        let bytes =
            std::fs::read(&path).unwrap_or_else(|error| panic!("read fixture {relative}: {error}"));
        let imported = ImportedWorkbook::from_bytes(&bytes)
            .unwrap_or_else(|error| panic!("import fixture {relative}: {error}"));
        assert!(imported.is_f0_eligible(), "{relative}");
        let vba_before = imported.vba_project_bytes().map(<[u8]>::to_vec);

        let json = export_bundle_json(imported.document()).expect("export json");
        let restored_json = import_bundle_json(&json).expect("import json");
        assert_eq!(
            emit_bundle(&restored_json).expect("emit").bytes,
            bytes,
            "{relative}"
        );

        let map = export_bundle_ndjson(imported.document()).expect("export ndjson");
        let restored_nd = import_bundle_ndjson(&map).expect("import ndjson");
        assert_eq!(
            emit_bundle(&restored_nd).expect("emit").bytes,
            bytes,
            "{relative}"
        );

        let zip = export_bundle_zip_bytes(imported.document()).expect("export zip");
        let restored_zip = import_bundle_zip_bytes(&zip).expect("import zip");
        assert_eq!(
            emit_bundle(&restored_zip).expect("emit").bytes,
            bytes,
            "{relative}"
        );

        if let Some(before) = vba_before {
            let restored_vba = restored_json
                .document()
                .expect("doc")
                .package()
                .vba_project_bytes()
                .expect("vba preserved");
            assert_eq!(restored_vba, before.as_slice(), "{relative}: VBA bytes");
            assert_eq!(
                sha256_hex(restored_vba),
                sha256_hex(&before),
                "{relative}: VBA hash"
            );
        }
        tested += 1;
    }
    assert_eq!(tested, selections.len());
}

#[test]
fn graph_only_projection_roundtrips_and_is_read_only() {
    let imported = synthetic_workbook();
    let graph = imported.graph();

    let json = export_graph_only_json(&graph).expect("graph json");
    assert!(json.contains("\"kind\":\"graph_only\""));
    let restored = import_bundle_json(&json).expect("restore graph-only");
    assert!(restored.is_read_only());
    assert!(restored.is_graph_only());
    restored
        .require_emittable()
        .expect_err("graph-only is read-only");
    assert!(restored.package().is_err());
    assert!(restored.workbook().is_err());
    assert!(restored.document().is_err());
    assert!(restored.rebuild_graph().is_err());
    let error = emit_bundle(&restored).expect_err("emit refused");
    assert!(matches!(
        error,
        teburu::FacadeError::Bundle(BundleError::GraphOnlyReadOnly)
    ));
    let verify = verify_restored_bundle_blobs(&restored).expect_err("read-only refused");
    assert!(matches!(
        verify,
        teburu::FacadeError::Bundle(BundleError::GraphOnlyReadOnly)
    ));

    let map = export_graph_only_ndjson(&graph).expect("graph ndjson");
    let restored_nd = import_bundle_ndjson(&map).expect("restore graph ndjson");
    assert!(restored_nd.is_read_only());
    assert_eq!(restored_nd.graph_nodes(), restored.graph_nodes());
    assert_eq!(restored_nd.graph_edges(), restored.graph_edges());

    let zip = export_graph_only_zip_bytes(&graph).expect("graph zip");
    let restored_zip = import_bundle_zip_bytes(&zip).expect("restore graph zip");
    assert!(restored_zip.is_read_only());
    assert_eq!(restored_zip.graph_nodes(), restored.graph_nodes());

    let from_doc = graph_only_bundle_from_document(imported.document(), Some("xlsx"))
        .expect("graph-only from document")
        .to_canonical_json_string()
        .expect("json");
    let restored_doc = import_bundle_json(&from_doc).expect("restore graph-only doc");
    assert!(restored_doc.is_read_only());
    assert_eq!(restored_doc.manifest.kind, restored.manifest.kind);
}

#[test]
fn missing_and_corrupted_blobs_fail_closed_on_import_and_emit() {
    let bytes = synthetic_xlsx_bytes();
    let imported = ImportedWorkbook::from_bytes(&bytes).expect("import");
    let document = imported.document();

    // Missing blob file in NDJSON container.
    let mut map = export_bundle_ndjson(document).expect("ndjson map");
    let missing_key = map
        .keys()
        .find(|name| name.starts_with("blobs/"))
        .cloned()
        .expect("at least one blob");
    map.remove(&missing_key);
    let error = import_bundle_ndjson(&map).expect_err("missing blob entry");
    assert!(matches!(error, teburu::FacadeError::Bundle(_)));

    // Corrupt blob bytes in single-file JSON: hash check fails closed.
    let json = export_bundle_json(document).expect("json");
    let mut value = parse_str(&json, &Default::default()).expect("parse json");
    let blobs = value
        .as_object_mut()
        .and_then(|object| object.get_mut("blobs"))
        .and_then(JsonValue::as_array_mut)
        .expect("blobs array");
    let first = blobs.first_mut().expect("blob");
    let object = first.as_object_mut().expect("blob object");
    let data = object
        .get("data_base64")
        .and_then(JsonValue::as_str)
        .expect("base64");
    let replacement = if data.starts_with('A') { "B" } else { "A" };
    let corrupted = format!("{replacement}{}", &data[1..]);
    object.insert("data_base64".to_owned(), JsonValue::String(corrupted));
    let tampered = serde_json::to_string(&value).expect("json");
    let error = import_bundle_json(&tampered).expect_err("corrupt blob");
    assert!(matches!(
        error,
        teburu::FacadeError::Bundle(
            BundleError::BlobHashMismatch { .. } | BundleError::HashMismatch { .. }
        )
    ));

    // Missing blob in ZIP container: remove a blob entry and re-pack.
    let zip = export_bundle_zip_bytes(document).expect("zip");
    let mut zip_map = import_zip_to_map(&zip);
    let blob_key = zip_map
        .keys()
        .find(|name| name.starts_with("blobs/"))
        .cloned()
        .expect("blob entry");
    zip_map.remove(&blob_key);
    let tampered_zip = map_to_zip(&zip_map);
    let error = import_bundle_zip_bytes(&tampered_zip).expect_err("missing zip blob");
    assert!(matches!(error, teburu::FacadeError::Bundle(_)));

    // Missing/corrupt blobs after restore fail closed before emission.
    let restored = import_bundle_json(&json).expect("restore");
    verify_restored_bundle_blobs(&restored).expect("valid blobs");

    let mut missing = restored.clone();
    missing.blobs.clear();
    let error = emit_bundle(&missing).expect_err("missing blobs");
    assert!(matches!(
        error,
        teburu::FacadeError::Bundle(
            BundleError::MissingBlob { .. } | BundleError::GraphOnlyReadOnly
        )
    ));

    let mut corrupted_restored = restored.clone();
    if let Some(blob) = corrupted_restored.blobs.first_mut()
        && let Some(byte) = blob.bytes.first_mut()
    {
        *byte ^= 0xFF;
    }
    let error = emit_bundle(&corrupted_restored).expect_err("corrupt restored blob");
    assert!(matches!(
        error,
        teburu::FacadeError::Bundle(BundleError::BlobHashMismatch { .. })
    ));

    let mut wrong_blob = restored.clone();
    if let Some(blob) = wrong_blob.blobs.first_mut() {
        blob.bytes = b"not the original content".to_vec();
        blob.size = blob.bytes.len() as u64;
    }
    let error = emit_bundle(&wrong_blob).expect_err("wrong restored blob");
    assert!(matches!(
        error,
        teburu::FacadeError::Bundle(
            BundleError::BlobHashMismatch { .. }
                | BundleError::BlobSizeMismatch { .. }
                | BundleError::MissingBlob { .. }
        )
    ));

    // Manually constructed bogus restored bundle with missing package archive.
    let mut bogus = restored.clone();
    let archive_sha = bogus
        .manifest
        .original_archive_blob
        .clone()
        .expect("archive blob");
    bogus.blobs.retain(|blob| blob.sha256 != archive_sha);
    let error = emit_bundle(&bogus).expect_err("missing archive blob");
    assert!(matches!(
        error,
        teburu::FacadeError::Bundle(BundleError::MissingBlob { .. })
    ));
}

fn import_zip_to_map(bytes: &[u8]) -> std::collections::BTreeMap<String, Vec<u8>> {
    let reader = std::io::Cursor::new(bytes);
    let mut archive = zip::ZipArchive::new(reader).expect("zip archive");
    let mut map = std::collections::BTreeMap::new();
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).expect("zip entry");
        let mut payload = Vec::new();
        std::io::Read::read_to_end(&mut file, &mut payload).expect("read zip entry");
        let name = file.name().expect("zip entry name").into_owned();
        map.insert(name, payload);
    }
    map
}

fn map_to_zip(map: &std::collections::BTreeMap<String, Vec<u8>>) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    for (name, payload) in map {
        writer.start_file(name, options).expect("start file");
        std::io::Write::write_all(&mut writer, payload).expect("write payload");
    }
    writer.finish().expect("finish zip").into_inner()
}

#[test]
fn edited_document_bundle_roundtrip_emits_f1_and_reimports() {
    let bytes = synthetic_xlsx_bytes();
    let imported = synthetic_workbook();
    let sheet_id = imported
        .workbook()
        .sheet_by_name("Sheet1")
        .expect("sheet")
        .id()
        .clone();
    let mut document = imported.into_document();
    document
        .apply_edit(DocumentEdit::set_value(
            sheet_id,
            CellAddr::parse_a1("A1").expect("A1"),
            CellValue::number(7.0).expect("finite"),
        ))
        .expect("apply edit");
    assert!(document.revision().get() >= 1);
    assert!(!document.is_f0_eligible());

    let json = export_bundle_json(&document).expect("bundle json");
    let restored = import_bundle_json(&json).expect("restore edited bundle");
    let restored_document = restored.document().expect("document");
    assert_eq!(restored_document.revision(), document.revision());
    let emitted = emit_bundle(&restored).expect("emit edited bundle");
    assert_ne!(
        emitted.bytes, bytes,
        "edited emission must differ from input"
    );
    assert!(!emitted.report.f0_byte_identical);
    assert!(!emitted.report.pass_through);
    assert!(
        emitted
            .report
            .modified_part_names()
            .iter()
            .any(|part| part.contains("sheet1.xml"))
    );

    let validation = validate_bytes(&emitted.bytes, &Limits::default());
    assert!(
        validation.is_valid(),
        "edited emission failed own validators: {:?}",
        validation.errors()
    );
    let reimported = ImportedWorkbook::from_bytes(&emitted.bytes).expect("reimport emitted");
    let a1 = reimported
        .workbook()
        .sheet_by_name("Sheet1")
        .expect("sheet")
        .cell(CellAddr::parse_a1("A1").expect("A1"))
        .expect("A1")
        .value()
        .and_then(CellValue::as_number);
    assert_eq!(a1, Some(7.0));
    // Opaque part preserved byte-for-byte through edited emission.
    assert_eq!(
        reimported
            .package()
            .part_by_name("customXml/opaque.bin")
            .expect("opaque part")
            .payload(),
        &[0, 1, 2, 3, 255]
    );

    // Re-importing emitted output and bundling again roundtrips to edited state.
    let emitted_bundle = export_bundle_json(reimported.document()).expect("emitted bundle");
    let emitted_restored = import_bundle_json(&emitted_bundle).expect("restore emitted");
    assert_eq!(
        emit_bundle(&emitted_restored).expect("re-emit").bytes,
        emitted.bytes
    );
}

#[test]
fn invalid_bundle_json_and_newer_schema_rejected() {
    for input in ["", "{", "null", "[]", r#"{"manifest":{}}"#] {
        let error = import_bundle_json(input).expect_err("invalid bundle");
        assert!(matches!(error, teburu::FacadeError::Bundle(_)));
    }
    let imported = quote_workbook();
    let json = export_bundle_json(imported.document()).expect("bundle json");
    let newer = json.replacen("\"schema_version\":2", "\"schema_version\":3", 1);
    let error = import_bundle_json(&newer).expect_err("newer schema");
    assert!(matches!(error, teburu::FacadeError::Bundle(_)));
    let unknown_field = json.replacen('{', "{\"extra\":1,", 1);
    let error = import_bundle_json(&unknown_field).expect_err("unknown field");
    assert!(matches!(error, teburu::FacadeError::Bundle(_)));
}

#[test]
fn fast_packed_export_matches_bundle_from_document_bit_for_bit() {
    let dense = teburu_testkit::dense_xlsx(64, 8).expect("dense fixture");
    let quote_bytes = {
        let imported = quote_workbook();
        imported.emit().expect("emit quote").bytes
    };
    for bytes in [dense.bytes, synthetic_xlsx_bytes(), quote_bytes] {
        let doc = ImportedWorkbook::from_bytes(&bytes)
            .expect("import")
            .into_document();
        let slow_bundle = teburu::bundle::bundle_from_document(&doc).expect("slow bundle");
        let slow_json = slow_bundle.to_canonical_json_string().expect("slow json");
        let slow_map = slow_bundle.to_directory_map().expect("slow map");

        let fast_json = export_bundle_json(&doc).expect("fast json");
        let fast_bytes = export_bundle_json_bytes(&doc).expect("fast json bytes");
        let fast_map = export_bundle_ndjson(&doc).expect("fast map");

        assert_eq!(fast_json, slow_json);
        assert_eq!(fast_bytes, slow_json.as_bytes());
        assert_eq!(fast_map, slow_map);

        // Single-pass runtime_from_bundle_json produces a working runtime.
        let mut rt = teburu::workbook::runtime_from_bundle_json(
            &fast_json,
            teburu::runtime::BindingManifest::new(),
            teburu::runtime::RuntimeOptions::default(),
        )
        .expect("runtime from bundle json");
        rt.recalculate().expect("recalc restored runtime");
    }
}
