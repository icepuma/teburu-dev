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
