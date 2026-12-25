use super::*;

#[test]
fn rejects_missing_schema_fields_and_malformed_manifest() {
    let (bundle, _, _, _, _) = sample_bundle();
    let mut value = json_value(&bundle);
    value
        .get_mut("manifest")
        .and_then(JsonValue::as_object_mut)
        .expect("manifest")
        .remove("schema_version");
    let text = to_canonical_string_exact(&value).expect("json");
    assert!(matches!(
        decode_error(&text),
        BundleError::MalformedManifest { .. }
    ));
    let mut value = json_value(&bundle);
    if let Some(object) = value.as_object_mut() {
        object.remove("manifest");
    }
    let text = to_canonical_string_exact(&value).expect("json");
    assert!(matches!(
        decode_error(&text),
        BundleError::MalformedManifest { .. }
    ));
}

#[test]
fn rejects_count_and_hash_mismatches() {
    let (bundle, _, _, _, _) = sample_bundle();
    let mut dto = json_dto(&bundle);
    dto.manifest.counts.nodes += 1;
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::CountMismatch {
            section: "nodes",
            ..
        }
    ));

    let mut dto = json_dto(&bundle);
    dto.manifest.hashes.nodes = "0".repeat(64);
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::HashMismatch {
            section: "nodes",
            ..
        }
    ));

    let mut dto = json_dto(&bundle);
    dto.manifest.hashes.package_entries = "f".repeat(64);
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::HashMismatch {
            section: "package_entries",
            ..
        }
    ));

    let mut dto = json_dto(&bundle);
    dto.manifest.hashes.document = Some("a".repeat(64));
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::HashMismatch {
            section: "document",
            ..
        }
    ));
}

#[test]
fn rejects_duplicate_node_and_edge_ids() {
    let (bundle, _, _, _, _) = sample_bundle();
    let mut dto = json_dto(&bundle);
    let duplicate = dto.nodes[0].clone();
    dto.nodes.push(duplicate);
    refresh_integrity(&mut dto);
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::DuplicateNodeId { .. }
    ));

    let mut dto = json_dto(&bundle);
    let duplicate = dto.edges[0].clone();
    dto.edges.push(duplicate);
    refresh_integrity(&mut dto);
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::DuplicateEdgeId { .. }
    ));
}

#[test]
fn rejects_duplicate_and_misordered_package_entries_and_path_traversal() {
    let (bundle, _, _, _, _) = sample_bundle();
    let mut dto = json_dto(&bundle);
    dto.package_entries[1].name = dto.package_entries[0].name.clone();
    refresh_integrity(&mut dto);
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::DuplicatePackageEntry { .. }
    ));

    let mut dto = json_dto(&bundle);
    dto.package_entries[1].order = 7;
    refresh_integrity(&mut dto);
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::PackageEntryOrderMismatch {
            index: 1,
            declared: 7
        }
    ));

    for bad_name in [
        "../evil.xml",
        "xl/../../evil.xml",
        "/absolute.xml",
        "xl\\evil.xml",
        "a//b.xml",
    ] {
        let mut dto = json_dto(&bundle);
        dto.package_entries[0].name = bad_name.to_owned();
        refresh_integrity(&mut dto);
        let text = encode_dto(&dto);
        assert!(
            matches!(decode_error(&text), BundleError::InvalidPartName { .. }),
            "name {bad_name}"
        );
    }

    let mut dto = json_dto(&bundle);
    dto.package_entries[0].name = "/xl/leading.xml".to_owned();
    refresh_integrity(&mut dto);
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::InvalidPartName { .. }
    ));
}

#[test]
fn rejects_missing_unreferenced_and_corrupt_blobs() {
    let (bundle, _, _, _, _) = sample_bundle();

    // Missing blob referenced by a package entry.
    let mut dto = json_dto(&bundle);
    dto.package_entries[0].blob = "0".repeat(64);
    refresh_integrity(&mut dto);
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::MissingBlob { .. }
    ));

    // Unreferenced blob: add a valid unreferenced blob record/descriptor.
    let mut dto = json_dto(&bundle);
    let extra_bytes = b"orphan blob".to_vec();
    let extra_sha = sha256_hex(&extra_bytes);
    dto.blobs.push(teburu_wire::bundle::BlobRecordDto {
        sha256: extra_sha.clone(),
        size: extra_bytes.len() as u64,
        media_type: "application/octet-stream".to_owned(),
        data_base64: encode(&extra_bytes),
    });
    dto.blobs.sort_by(|a, b| a.sha256.cmp(&b.sha256));
    dto.manifest.blob_descriptors.push(BlobDescriptorDto {
        sha256: extra_sha,
        size: extra_bytes.len() as u64,
        media_type: "application/octet-stream".to_owned(),
    });
    dto.manifest
        .blob_descriptors
        .sort_by(|a, b| a.sha256.cmp(&b.sha256));
    refresh_integrity(&mut dto);
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::UnreferencedBlob { .. }
    ));

    // Blob hash mismatch.
    let mut dto = json_dto(&bundle);
    let original = decode(&dto.blobs[0].data_base64).expect("decode blob");
    let mut tampered = original.clone();
    tampered[0] ^= 0xff;
    dto.blobs[0].data_base64 = encode(&tampered);
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::BlobHashMismatch { .. }
    ));

    // Blob size mismatch.
    let mut dto = json_dto(&bundle);
    dto.blobs[0].size += 1;
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::BlobSizeMismatch { .. }
    ));

    // Malformed base64.
    let mut dto = json_dto(&bundle);
    dto.blobs[0].data_base64 = "not base64!!".to_owned();
    let text = encode_dto(&dto);
    assert!(matches!(decode_error(&text), BundleError::Base64 { .. }));

    // Duplicate blob record (sorted adjacent so duplicate detection fires).
    let mut dto = json_dto(&bundle);
    let duplicate = dto.blobs[0].clone();
    dto.blobs.push(duplicate);
    dto.blobs.sort_by(|a, b| a.sha256.cmp(&b.sha256));
    refresh_integrity(&mut dto);
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::DuplicateBlob { .. }
    ));

    // Unsorted blobs.
    if bundle.blobs().len() >= 2 {
        let mut dto = json_dto(&bundle);
        dto.blobs.swap(0, 1);
        refresh_integrity(&mut dto);
        let text = encode_dto(&dto);
        assert!(matches!(
            decode_error(&text),
            BundleError::BlobMetadataMismatch { .. } | BundleError::DuplicateBlob { .. }
        ));
    }
}

#[test]
fn rejects_blob_descriptor_mismatches() {
    let (bundle, _, _, _, _) = sample_bundle();
    let mut dto = json_dto(&bundle);
    dto.manifest.blob_descriptors[0].media_type = "text/plain".to_owned();
    refresh_integrity(&mut dto);
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::BlobMetadataMismatch { .. }
    ));
}

#[test]
fn rejects_graph_invariant_violations() {
    let (bundle, _, _, _, _) = sample_bundle();
    // Dangling edge endpoint.
    let mut dto = json_dto(&bundle);
    dto.edges[0].to = format!("nd_{}", "f".repeat(64));
    refresh_integrity(&mut dto);
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::GraphInvariant { .. }
    ));

    // Unknown node kind tag.
    let mut dto = json_dto(&bundle);
    dto.nodes[0].kind = "not_a_node_kind".to_owned();
    refresh_integrity(&mut dto);
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::InvalidField { .. }
    ));
}

#[test]
fn rejects_invalid_graph_value_and_nonfinite_numbers() {
    let (bundle, _, _, _, _) = sample_bundle();
    let mut dto = json_dto(&bundle);
    let node = dto
        .nodes
        .iter_mut()
        .find(|node| node.kind == "workbook")
        .expect("workbook node");
    node.properties
        .insert("bad".to_owned(), JsonValue::String("not-number".to_owned()));
    // Wrong type for a required property triggers schema validation.
    node.properties.insert(
        "iterate_count".to_owned(),
        JsonValue::String("nope".to_owned()),
    );
    refresh_integrity(&mut dto);
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::GraphInvariant { .. }
    ));

    // Direct construction with non-finite cell value fails on export.
    let mut workbook = workbook_model_without_sheets_needed();
    let sheet = workbook
        .sheet_mut(&sheet_id(&workbook_id(), "Only"))
        .expect("sheet");
    sheet
        .data_mut()
        .insert(addr("A1"), Cell::from_value(CellValue::Number(f64::NAN)));
    let package = Package::new().with_original_archive(b"archive".to_vec());
    let document = WorkbookDocument::new(package.clone(), workbook.clone(), Limits::default())
        .expect("document");
    let graph = WorkbookGraph::from_document(&document).graph;
    assert!(matches!(
        teburu_wire::WorkbookBundle::from_parts(&package, &workbook, &graph),
        Err(BundleError::NonFiniteNumber { .. })
    ));
}

#[test]
fn rejects_invalid_document_changes_overlays_and_workbook_state() {
    let (bundle, _, _, _, _) = sample_bundle();
    let mut dto = json_dto(&bundle);
    let doc = dto.manifest.document.as_mut().expect("document");
    doc.changes[0].sheet_id = format!("sh_{}", "0".repeat(64));
    refresh_integrity(&mut dto);
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::InvalidDocument { .. }
    ));

    let mut dto = json_dto(&bundle);
    let doc = dto.manifest.document.as_mut().expect("document");
    doc.overlays[0].kind = "bogus_kind".to_owned();
    refresh_integrity(&mut dto);
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::InvalidField { .. }
    ));

    let mut dto = json_dto(&bundle);
    let doc = dto.manifest.document.as_mut().expect("document");
    doc.workbook.metadata.title = Some("changed".to_owned());
    // Update the workbook change current cell rather than the canonical workbook
    // to force a replay mismatch.
    doc.changes[0].current = None;
    refresh_integrity(&mut dto);
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::InvalidDocument { .. }
    ));

    let mut dto = json_dto(&bundle);
    dto.manifest
        .document
        .as_mut()
        .expect("document")
        .workbook
        .id = format!("wb_{}", "1".repeat(64));
    refresh_integrity(&mut dto);
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::InvalidDocument { .. }
    ));
}

#[test]
fn rejects_invalid_manifest_blob_reference_relations() {
    let (bundle, _, _, _, _) = sample_bundle();
    let mut dto = json_dto(&bundle);
    dto.manifest.source_sha256 = None;
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::InvalidField { .. }
    ));

    let mut dto = json_dto(&bundle);
    dto.manifest.original_archive_blob = None;
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::InvalidField { .. }
    ));

    let mut dto = json_dto(&bundle);
    dto.manifest.original_archive_blob = Some("0".repeat(64));
    dto.manifest.source_sha256 = Some("0".repeat(64));
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::MissingBlob { .. }
    ));
}

#[test]
fn bundle_rejects_pending_name_edits_without_dropping_them() {
    let (_, _, mut document, _) = workbook_fixture();
    let mut signed = document
        .clone()
        .with_edit_protection(teburu_core::EditProtection::DigitalSignature);
    let revision = signed.revision();
    assert!(matches!(
        signed.set_name_reference(&DefinedNameScope::Workbook, "Rate", "2"),
        Err(teburu_core::DocumentError::WorkbookProtected { .. })
    ));
    assert_eq!(signed.revision(), revision);
    assert!(signed.changed_name_indices().is_empty());

    document
        .set_name_reference(&DefinedNameScope::Workbook, "Rate", "2")
        .unwrap();
    let graph = WorkbookGraph::from_document(&document).graph;
    assert!(matches!(
        teburu_wire::WorkbookBundle::from_document(&document, &graph),
        Err(BundleError::InvalidField {
            field: "defined_names",
            ..
        })
    ));
    assert_eq!(document.changed_name_indices().len(), 1);
}

#[test]
fn canonical_serializer_matches_value_semantics_and_single_pass_restore() {
    use std::collections::BTreeMap;
    use teburu_wire::bundle::{BundleFormat, BundleLimits};
    use teburu_wire::json::{
        JsonError, to_canonical_string, to_canonical_string_exact, write_canonical_exact,
    };

    #[derive(serde::Serialize)]
    struct Unsorted {
        zeta: f64,
        alpha: f64,
        middle: BTreeMap<String, f64>,
    }
    let mut middle = BTreeMap::new();
    middle.insert("b".to_owned(), -0.0);
    middle.insert("a".to_owned(), 1.5);
    let sample = Unsorted {
        zeta: -0.0,
        alpha: 0.0,
        middle,
    };
    assert_eq!(
        to_canonical_string(&sample).expect("canonical"),
        r#"{"alpha":0,"middle":{"a":1.5,"b":0},"zeta":0}"#
    );
    assert_eq!(
        to_canonical_string_exact(&sample).expect("canonical exact"),
        r#"{"alpha":0.0,"middle":{"a":1.5,"b":0.0},"zeta":0.0}"#
    );
    let mut streamed = Vec::new();
    write_canonical_exact(&sample, &mut streamed).expect("stream exact");
    assert_eq!(
        String::from_utf8(streamed).expect("utf8"),
        r#"{"alpha":0.0,"middle":{"a":1.5,"b":0.0},"zeta":0.0}"#
    );
    let nan = Unsorted {
        zeta: f64::NAN,
        alpha: 1.0,
        middle: BTreeMap::new(),
    };
    assert!(matches!(
        to_canonical_string_exact(&nan),
        Err(JsonError::NonFiniteNumber)
    ));

    let (bundle, _, _, _, _) = sample_bundle();
    let json = bundle.to_json_bytes().expect("json");
    let zip = bundle.to_zip_bytes().expect("zip");
    let map = bundle.to_directory_map().expect("dir map");
    let limits = BundleLimits::default();
    let from_json =
        teburu_wire::WorkbookBundle::restore_from_bytes(&json, BundleFormat::Json, &limits)
            .expect("single-pass json");
    let from_zip =
        teburu_wire::WorkbookBundle::restore_from_bytes(&zip, BundleFormat::ZipContainer, &limits)
            .expect("single-pass zip");
    let from_map = teburu_wire::WorkbookBundle::restore_from_directory_map(&map, &limits)
        .expect("single-pass map");
    assert_eq!(
        from_json.document().expect("json doc"),
        from_zip.document().expect("zip doc")
    );
    assert_eq!(
        from_json.document().expect("json doc"),
        from_map.document().expect("map doc")
    );
}

#[test]
fn bundle_limits_enforce_base64_and_pre_hash_container_limits() {
    use teburu_wire::base64::Base64Limits;
    use teburu_wire::bundle::BundleLimits;
    use teburu_wire::json::JsonValue;

    let (bundle, _, _, _, _) = sample_bundle();
    let map = bundle.to_directory_map().expect("dir map");
    let zip = bundle.to_zip_bytes().expect("zip");

    let low_nodes = BundleLimits::default().with_max_nodes(1);
    assert!(matches!(
        teburu_wire::WorkbookBundle::from_directory_map_with_limits(&map, &low_nodes),
        Err(BundleError::LimitExceeded {
            limit: "max_nodes",
            ..
        })
    ));

    let low_blobs = BundleLimits::default().with_max_blobs(1);
    assert!(matches!(
        teburu_wire::WorkbookBundle::from_directory_map_with_limits(&map, &low_blobs),
        Err(BundleError::LimitExceeded {
            limit: "max_blobs",
            ..
        })
    ));
    assert!(matches!(
        teburu_wire::WorkbookBundle::from_zip_bytes_with_limits(&zip, &low_blobs),
        Err(BundleError::LimitExceeded {
            limit: "max_blobs",
            ..
        })
    ));

    let total_blob_size: usize = bundle.blobs().iter().map(|blob| blob.bytes.len()).sum();
    if total_blob_size > 1 {
        let low_total = BundleLimits::default().with_max_total_blob_bytes(total_blob_size - 1);
        assert!(matches!(
            teburu_wire::WorkbookBundle::from_directory_map_with_limits(&map, &low_total),
            Err(BundleError::LimitExceeded {
                limit: "max_total_blob_bytes",
                ..
            })
        ));
        assert!(matches!(
            teburu_wire::WorkbookBundle::from_zip_bytes_with_limits(&zip, &low_total),
            Err(BundleError::LimitExceeded {
                limit: "max_total_blob_bytes",
                ..
            })
        ));
    }

    // Lowered caller Base64 limit must reject package entry metadata.extra_base64.
    let mut json_value: JsonValue =
        serde_json::from_slice(&bundle.to_json_bytes().expect("json")).expect("parse");
    let extra = teburu_wire::base64::encode(b"0123456789abcdef");
    json_value["package_entries"][0]["metadata"]["extra_base64"] = JsonValue::String(extra);
    let pe_hash = teburu_core::sha256::sha256_hex(
        json_value["package_entries"]
            .as_array()
            .expect("entries")
            .iter()
            .map(|entry| {
                format!(
                    "{}\n",
                    teburu_wire::json::to_canonical_string_exact(entry).expect("entry")
                )
            })
            .collect::<String>()
            .as_bytes(),
    );
    json_value["manifest"]["hashes"]["package_entries"] = JsonValue::String(pe_hash);
    let encoded =
        teburu_wire::json::to_canonical_string_exact(&json_value).expect("reencoded json");
    let tight_base64 = BundleLimits::default().with_base64_limits(Base64Limits {
        max_encoded_bytes: 16,
        max_decoded_bytes: 8,
    });
    assert!(matches!(
        teburu_wire::WorkbookBundle::from_json_str_with_limits(&encoded, &tight_base64),
        Err(BundleError::Base64 { .. })
    ));
}
