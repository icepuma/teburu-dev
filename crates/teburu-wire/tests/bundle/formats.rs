use super::*;

#[test]
fn json_directory_and_zip_decode_to_identical_logical_bundle() {
    let (bundle, _, _, _, _) = sample_bundle();
    let from_json = teburu_wire::WorkbookBundle::from_json_str(
        &bundle.to_canonical_json_string().expect("json"),
    )
    .expect("json decode");
    let map = bundle.to_directory_map().expect("map");
    let from_dir = teburu_wire::WorkbookBundle::from_directory_map(&map).expect("dir decode");
    let from_zip =
        teburu_wire::WorkbookBundle::from_zip_bytes(&bundle.to_zip_bytes().expect("zip encode"))
            .expect("zip decode");
    assert_eq!(from_json, bundle);
    assert_eq!(from_dir, bundle);
    assert_eq!(from_zip, bundle);
    assert_eq!(
        from_json.to_canonical_json_string().expect("json"),
        from_dir.to_canonical_json_string().expect("json")
    );
    assert_eq!(
        from_json.to_canonical_json_string().expect("json"),
        from_zip.to_canonical_json_string().expect("json")
    );
}

#[test]
fn directory_map_layout_has_expected_entries_only() {
    let (bundle, _, _, _, _) = sample_bundle();
    let map = bundle.to_directory_map().expect("map");
    let keys: Vec<String> = map.keys().cloned().collect();
    for required in [
        "manifest.json",
        "nodes.ndjson",
        "edges.ndjson",
        "package_entries.ndjson",
    ] {
        assert!(keys.iter().any(|key| key == required), "missing {required}");
    }
    for key in &keys {
        assert!(
            key == "manifest.json"
                || key == "nodes.ndjson"
                || key == "edges.ndjson"
                || key == "package_entries.ndjson"
                || key.starts_with("blobs/"),
            "unexpected key {key}"
        );
    }
    for blob in bundle.blobs() {
        assert_eq!(
            map.get(&format!("blobs/{}", blob.sha256)),
            Some(&blob.bytes)
        );
    }
}

#[test]
fn directory_map_contains_all_four_tables_even_when_empty() {
    let (bundle, _, _, _, _) = sample_bundle();
    let map = bundle.to_directory_map().expect("map");
    assert!(map.contains_key("manifest.json"));
    assert!(map.contains_key("nodes.ndjson"));
    assert!(map.contains_key("edges.ndjson"));
    assert!(map.contains_key("package_entries.ndjson"));
    let manifest = parse_str(
        std::str::from_utf8(map.get("manifest.json").expect("manifest")).expect("utf8"),
        &JsonLimits::DEFAULT,
    )
    .expect("manifest json");
    assert_eq!(
        manifest.get("schema").and_then(JsonValue::as_str),
        Some(SCHEMA_ID)
    );
    assert_eq!(
        manifest.get("schema_version").and_then(JsonValue::as_u64),
        Some(u64::from(SCHEMA_VERSION))
    );
}

#[test]
fn repeated_exports_are_byte_deterministic() {
    let (bundle, _, _, _, _) = sample_bundle();
    let json1 = bundle.to_json_bytes().expect("json1");
    let json2 = bundle.to_json_bytes().expect("json2");
    assert_eq!(json1, json2);
    let dir1 = bundle.to_directory_map().expect("dir1");
    let dir2 = bundle.to_directory_map().expect("dir2");
    assert_eq!(dir1, dir2);
    let zip1 = bundle.to_zip_bytes().expect("zip1");
    let zip2 = bundle.to_zip_bytes().expect("zip2");
    assert_eq!(zip1, zip2);
}

#[test]
fn zip_container_is_deterministic_and_has_fixed_metadata_and_order() {
    let (bundle, _, _, _, _) = sample_bundle();
    let zip = bundle.to_zip_bytes().expect("zip");
    let mut archive = ZipArchive::new(Cursor::new(zip.as_slice())).expect("zip archive");
    let mut names = Vec::new();
    for index in 0..archive.len() {
        let file = archive.by_index(index).expect("entry");
        names.push(file.name().expect("name").into_owned());
        let time = file.last_modified().expect("zip timestamp");
        assert_eq!(time.year(), 1980);
        assert_eq!(time.month(), 1);
        assert_eq!(time.day(), 1);
    }
    assert_eq!(
        &names[..4],
        [
            "manifest.json",
            "nodes.ndjson",
            "edges.ndjson",
            "package_entries.ndjson"
        ]
    );
    let mut blob_names: Vec<String> = bundle
        .blobs()
        .iter()
        .map(|blob| format!("blobs/{}", blob.sha256))
        .collect();
    blob_names.sort();
    let mut actual_blob_names = names[4..].to_vec();
    actual_blob_names.sort();
    assert_eq!(actual_blob_names, blob_names);
}

#[test]
fn source_format_metadata_roundtrips() {
    let (bundle, _, _, _, _) = sample_bundle();
    let bundle = bundle.with_source_format("xlsx");
    let json = bundle.to_canonical_json_string().expect("json");
    let decoded = teburu_wire::WorkbookBundle::from_json_str(&json).expect("decode");
    assert_eq!(decoded.manifest().source_format.as_deref(), Some("xlsx"));
    assert_eq!(decoded.to_canonical_json_string().expect("json"), json);
    let restored = decoded.restore().expect("restore");
    assert_eq!(restored.manifest.source_format.as_deref(), Some("xlsx"));
}

#[test]
fn graph_only_projection_roundtrips_and_is_read_only() {
    let (_, _, _, graph) = workbook_fixture();
    let bundle = teburu_wire::WorkbookBundle::from_graph(&graph).expect("graph bundle");
    assert!(bundle.is_graph_only());
    assert!(!bundle.is_full());
    assert!(bundle.package_entries().is_empty());
    assert!(bundle.blobs().is_empty());
    let json = bundle.to_canonical_json_string().expect("json");
    let restored = teburu_wire::WorkbookBundle::from_json_str(&json)
        .expect("decode")
        .restore()
        .expect("restore");
    assert!(restored.read_only);
    assert!(restored.is_graph_only());
    assert!(restored.package.is_none());
    assert!(restored.workbook.is_none());
    assert!(restored.document.is_none());
    assert_eq!(restored.nodes, graph.nodes());
    assert_eq!(restored.edges, graph.edges());
    assert!(matches!(
        restored.require_emittable(),
        Err(BundleError::GraphOnlyReadOnly)
    ));
    assert!(matches!(
        restored.package(),
        Err(BundleError::GraphOnlyReadOnly)
    ));
    assert!(matches!(
        restored.workbook(),
        Err(BundleError::GraphOnlyReadOnly)
    ));
    assert!(matches!(
        restored.document(),
        Err(BundleError::GraphOnlyReadOnly)
    ));
    assert!(matches!(
        restored.rebuild_graph(),
        Err(BundleError::GraphOnlyReadOnly)
    ));
    restored.validate_graph().expect("graph valid");
    assert!(matches!(
        restored.into_document(),
        Err(BundleError::GraphOnlyReadOnly)
    ));
    let map = bundle.to_directory_map().expect("map");
    assert!(!map.keys().any(|key| key.starts_with("blobs/")));
    assert_eq!(
        teburu_wire::WorkbookBundle::from_directory_map(&map).expect("dir"),
        bundle
    );
    let zip = bundle.to_zip_bytes().expect("zip");
    assert_eq!(
        teburu_wire::WorkbookBundle::from_zip_bytes(&zip).expect("zip decode"),
        bundle
    );
}

#[test]
fn full_bundle_to_graph_only_copies_nodes_edges_and_hides_blobs() {
    let (bundle, _, _, _, graph) = sample_bundle();
    let graph_only = bundle.to_graph_only().expect("graph-only projection");
    assert!(graph_only.is_graph_only());
    assert!(graph_only.blobs().is_empty());
    assert!(graph_only.package_entries().is_empty());
    assert!(graph_only.manifest().document.is_none());
    let restored = teburu_wire::WorkbookBundle::from_json_str(
        &graph_only.to_canonical_json_string().expect("json"),
    )
    .expect("decode")
    .restore()
    .expect("restore");
    assert!(restored.read_only);
    assert_eq!(restored.nodes, graph.nodes());
    assert_eq!(restored.edges, graph.edges());
    assert!(matches!(
        restored.require_emittable(),
        Err(BundleError::GraphOnlyReadOnly)
    ));
}

#[test]
fn graph_only_metadata_overrides_revision_and_source_format() {
    let (_, _, _, graph) = workbook_fixture();
    let metadata = GraphBundleMetadata {
        source_format: Some("xlsx".to_owned()),
        revision: Some(Revision::new(99)),
    };
    let bundle = teburu_wire::WorkbookBundle::from_graph_with_metadata(&graph, &metadata)
        .expect("graph bundle");
    assert_eq!(bundle.revision(), Revision::new(99));
    assert_eq!(bundle.manifest().source_format.as_deref(), Some("xlsx"));
    let json = bundle.to_canonical_json_string().expect("json");
    let decoded = teburu_wire::WorkbookBundle::from_json_str(&json).expect("decode");
    assert_eq!(decoded.revision(), Revision::new(99));
    assert_eq!(decoded.manifest().source_format.as_deref(), Some("xlsx"));
}

#[test]
fn streaming_ndjson_writer_and_reader_roundtrip_table_records() {
    let (bundle, _, _, _, _) = sample_bundle();
    let mut writer = BundleNdjsonWriter::new(Vec::new());
    for node in bundle.nodes() {
        writer.write_node(node).expect("write node");
    }
    writer.flush().expect("flush");
    let encoded = writer.into_inner();
    assert_eq!(
        encoded,
        encode_ndjson_records(bundle.nodes()).expect("ndjson")
    );
    let mut reader = BundleNdjsonReader::new(Cursor::new(encoded.as_slice()));
    let mut nodes: Vec<NodeRecordDto> = Vec::new();
    while let Some(node) = reader.read_node().expect("read node") {
        nodes.push(node);
    }
    assert_eq!(nodes, bundle.nodes());

    let mut writer = NdjsonWriter::new(Vec::new());
    for edge in bundle.edges() {
        writer.write_edge(edge).expect("write edge");
    }
    let edge_bytes = writer.into_inner();
    let mut edge_reader = BundleNdjsonReader::new(Cursor::new(edge_bytes.as_slice()));
    let mut edges: Vec<EdgeRecordDto> = Vec::new();
    while let Some(edge) = edge_reader.read_edge().expect("read edge") {
        edges.push(edge);
    }
    assert_eq!(edges, bundle.edges());

    let mut writer = NdjsonWriter::new(Vec::new());
    for entry in bundle.package_entries() {
        writer.write_package_entry(entry).expect("write entry");
    }
    let entry_bytes = writer.into_inner();
    let mut entry_reader = BundleNdjsonReader::new(Cursor::new(entry_bytes.as_slice()));
    let mut entries = Vec::new();
    while let Some(entry) = entry_reader.read_package_entry().expect("read entry") {
        entries.push(entry);
    }
    assert_eq!(entries, bundle.package_entries());
}

#[test]
fn streaming_ndjson_reader_reports_line_errors() {
    let mut reader = BundleNdjsonReader::new(Cursor::new(b"{bad}\n".as_slice()));
    assert!(matches!(
        reader.read_node(),
        Err(BundleError::Ndjson { .. })
    ));
    let mut reader = BundleNdjsonReader::new(Cursor::new(b"\n".as_slice()));
    assert!(matches!(
        reader.read_node(),
        Err(BundleError::Ndjson { .. })
    ));
    let mut reader = BundleNdjsonReader::new(Cursor::new(b"{\"id\":\"x\"}\n".as_slice()));
    assert!(matches!(reader.read_node(), Err(BundleError::Json { .. })));
}

#[test]
fn ndjson_directory_roundtrip_preserves_raw_blobs_and_manifest() {
    let (bundle, _, _, _, _) = sample_bundle();
    let map = bundle.to_directory_map().expect("map");
    let manifest_bytes = map.get("manifest.json").expect("manifest");
    assert!(!manifest_bytes.ends_with(b"\n"));
    let nodes_bytes = map.get("nodes.ndjson").expect("nodes");
    assert!(nodes_bytes.ends_with(b"\n"));
    let decoded = teburu_wire::WorkbookBundle::from_directory_map(&map).expect("decode");
    assert_eq!(
        decoded.to_canonical_json_string().expect("json"),
        bundle.to_canonical_json_string().expect("json")
    );
    let restored = decoded.restore().expect("restore");
    assert_eq!(
        restored.package().expect("package").original_archive(),
        bundle
            .blobs()
            .iter()
            .find(|blob| blob.media_type == "application/zip")
            .map(|blob| blob.bytes.as_slice())
    );
}

#[test]
fn reader_and_writer_apis_work_for_json_bytes() {
    let (bundle, _, _, _, _) = sample_bundle();
    let mut writer = Vec::new();
    bundle.write_canonical_json(&mut writer).expect("write");
    let read = teburu_wire::WorkbookBundle::read_json(Cursor::new(writer)).expect("read");
    assert_eq!(read, bundle);
    let mut zip_writer = Vec::new();
    bundle.write_zip_bytes(&mut zip_writer).expect("write zip");
    let read = teburu_wire::WorkbookBundle::from_zip_bytes(&zip_writer).expect("read zip");
    assert_eq!(read, bundle);
}

#[test]
fn rejects_malformed_json_and_unknown_fields() {
    assert!(matches!(
        decode_error("{not json"),
        BundleError::Json { .. }
    ));
    let (bundle, _, _, _, _) = sample_bundle();
    let mut value = json_value(&bundle);
    if let Some(object) = value.as_object_mut() {
        object.insert("extra".to_owned(), JsonValue::Bool(true));
    }
    let text = to_canonical_string_exact(&value).expect("json");
    assert!(matches!(decode_error(&text), BundleError::Json { .. }));

    let mut value = json_value(&bundle);
    if let Some(manifest) = value.get_mut("manifest").and_then(JsonValue::as_object_mut) {
        manifest.insert("unknown_manifest_field".to_owned(), JsonValue::Null);
    }
    let text = to_canonical_string_exact(&value).expect("json");
    assert!(matches!(decode_error(&text), BundleError::Json { .. }));
}

#[test]
fn rejects_newer_and_unknown_schema_versions() {
    assert_eq!(SCHEMA_VERSION, 2);
    assert_eq!(SCHEMA_ID, "teburu.bundle.v2");
    let (bundle, _, _, _, _) = sample_bundle();
    let mut value = json_value(&bundle);
    value
        .get_mut("manifest")
        .and_then(JsonValue::as_object_mut)
        .expect("manifest")
        .insert("schema_version".to_owned(), JsonValue::from(3u64));
    let text = to_canonical_string_exact(&value).expect("json");
    assert!(matches!(
        decode_error(&text),
        BundleError::UnsupportedSchemaVersion {
            found: 3,
            supported: 2
        }
    ));

    let mut value = json_value(&bundle);
    value
        .get_mut("manifest")
        .and_then(JsonValue::as_object_mut)
        .expect("manifest")
        .insert(
            "schema".to_owned(),
            JsonValue::String("teburu.bundle.v1".to_owned()),
        );
    let text = to_canonical_string_exact(&value).expect("json");
    assert!(matches!(
        decode_error(&text),
        BundleError::UnsupportedSchema { .. }
    ));

    let mut value = json_value(&bundle);
    value
        .get_mut("manifest")
        .and_then(JsonValue::as_object_mut)
        .expect("manifest")
        .insert("schema_version".to_owned(), JsonValue::from(0u64));
    let text = to_canonical_string_exact(&value).expect("json");
    assert!(matches!(
        decode_error(&text),
        BundleError::UnsupportedSchemaVersion { found: 0, .. }
    ));

    let manifest = json_value(&bundle)
        .get("manifest")
        .cloned()
        .expect("manifest");
    let migrated = migrate_manifest_to_current(manifest).expect("current version identity");
    assert_eq!(
        migrated.get("schema_version").and_then(JsonValue::as_u64),
        Some(2)
    );
}

#[test]
fn version_1_bundles_decode_and_keep_their_bytes() {
    let (bundle, _, _, _, _) = sample_bundle();
    let mut value = json_value(&bundle);
    let manifest = value
        .get_mut("manifest")
        .and_then(JsonValue::as_object_mut)
        .expect("manifest");
    manifest.insert("schema_version".to_owned(), JsonValue::from(1u64));
    manifest.insert(
        "schema".to_owned(),
        JsonValue::String("teburu.bundle.v1".to_owned()),
    );
    let text = to_canonical_string_exact(&value).expect("json");
    let decoded = teburu_wire::WorkbookBundle::from_json_str(&text).expect("version 1 bundle");
    assert_eq!(decoded.manifest().schema_version, 1);
    assert_eq!(decoded.to_canonical_json_string().expect("json"), text);
    decoded.restore().expect("restore");
}
