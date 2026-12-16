use super::*;

#[test]
fn full_bundle_roundtrips_canonical_json_and_restores_document_exactly() {
    let (bundle, package, workbook, document, graph) = sample_bundle();
    assert!(bundle.is_full());
    assert_eq!(bundle.kind(), teburu_wire::bundle::BundleKindDto::Full);
    let json = bundle.to_canonical_json_string().expect("json");
    let bytes = bundle.to_json_bytes().expect("bytes");
    assert_eq!(json.as_bytes(), bytes.as_slice());
    let decoded = teburu_wire::WorkbookBundle::from_json_str(&json).expect("decode");
    assert_eq!(decoded, bundle);
    assert_eq!(decoded.to_canonical_json_string().expect("re-json"), json);
    let restored = decoded.restore().expect("restore");
    assert!(!restored.read_only);
    assert!(!restored.is_graph_only());
    restored.require_emittable().expect("emittable");
    assert_eq!(restored.package().expect("package"), &package);
    assert_eq!(restored.workbook().expect("workbook"), document.workbook());
    assert_eq!(
        restored.revision(),
        document.revision(),
        "revision must round-trip"
    );
    assert_eq!(restored.document().expect("document"), &document);
    let _ = workbook;
    assert_eq!(restored.nodes, graph.nodes());
    assert_eq!(restored.edges, graph.edges());
    assert_eq!(restored.capabilities(), document.capabilities());
    assert_eq!(restored.fidelity(), document.fidelity());
    assert_eq!(restored.diagnostics(), document.diagnostics());
    restored.validate_graph().expect("graph valid");
}

#[test]
fn from_parts_roundtrip_preserves_package_workbook_graph_revision_and_archive() {
    let (package, _, document, graph) = workbook_fixture();
    let workbook = document.workbook().clone();
    let bundle = teburu_wire::WorkbookBundle::from_parts(&package, &workbook, &graph)
        .expect("bundle from parts");
    assert_eq!(bundle.revision(), document.revision());
    let json = bundle.to_canonical_json_string().expect("json");
    let restored = teburu_wire::WorkbookBundle::from_json_str(&json)
        .expect("decode")
        .restore()
        .expect("restore");
    assert_eq!(restored.package().expect("package"), &package);
    assert_eq!(restored.workbook().expect("workbook"), &workbook);
    assert_eq!(restored.revision(), document.revision());
    assert_eq!(
        restored.package().expect("package").original_archive(),
        package.original_archive()
    );
    assert_eq!(restored.nodes, graph.nodes());
    assert_eq!(restored.edges, graph.edges());
}

#[test]
fn from_parts_with_revision_overrides_revision() {
    let (package, _, document, graph) = workbook_fixture();
    let bundle = teburu_wire::WorkbookBundle::from_parts_with_revision(
        &package,
        document.workbook(),
        &graph,
        Revision::new(42),
    )
    .expect("bundle");
    assert_eq!(bundle.revision(), Revision::new(42));
    let restored =
        teburu_wire::WorkbookBundle::from_json_bytes(&bundle.to_json_bytes().expect("bytes"))
            .expect("decode")
            .restore()
            .expect("restore");
    assert_eq!(restored.revision(), Revision::new(42));
    assert_eq!(
        restored.document().expect("document").revision(),
        Revision::new(42)
    );
}

#[test]
fn graph_records_preserve_ids_ordinals_properties_and_rebuild() {
    let (bundle, _, _, _, graph) = sample_bundle();
    let restored = teburu_wire::WorkbookBundle::from_json_str(
        &bundle.to_canonical_json_string().expect("json"),
    )
    .expect("decode")
    .restore()
    .expect("restore");
    assert_eq!(restored.nodes, graph.nodes());
    assert_eq!(restored.edges, graph.edges());
    let rebuilt = restored.rebuild_graph().expect("rebuild graph");
    assert_eq!(rebuilt, graph);
}

#[test]
fn zero_float_and_integer_zero_graph_values_remain_distinct() {
    let (_, _, document, graph) = workbook_fixture();
    let path = teburu_wire::WorkbookBundle::from_document(&document, &graph)
        .expect("bundle")
        .to_canonical_json_string()
        .expect("json");
    let decoded = teburu_wire::WorkbookBundle::from_json_str(&path).expect("decode");
    let restored = decoded.restore().expect("restore");
    let cell = restored
        .nodes
        .iter()
        .find(|node| node.kind == NodeKind::Cell && node.label == "Sheet1!A2")
        .expect("A2 cell node");
    assert_eq!(cell.property("value"), Some(&GraphValue::Number(0.0)));
    let workbook_node = restored
        .nodes
        .iter()
        .find(|node| node.kind == NodeKind::Workbook)
        .expect("workbook node");
    assert!(matches!(
        workbook_node.property("cell_count"),
        Some(GraphValue::Int(_))
    ));
    assert_eq!(restored.nodes, graph.nodes());
}

#[test]
fn canonical_json_preserves_float_zero_spelling_in_document() {
    let (bundle, _, _, _, _) = sample_bundle();
    let json = bundle.to_canonical_json_string().expect("json");
    assert!(
        json.contains("\"iterate_delta\":0.0"),
        "float zero must stay a float: {json}"
    );
    let restored = teburu_wire::WorkbookBundle::from_json_str(&json)
        .expect("decode")
        .restore()
        .expect("restore");
    assert_eq!(
        restored
            .workbook()
            .expect("workbook")
            .calc_settings()
            .iterate_delta(),
        0.0
    );
}

#[test]
fn bundle_roundtrip_preserves_baseline_revision_and_reverted_dirty_state() {
    let (package, workbook, _, _) = workbook_fixture();
    let limits = Limits::default().with_max_cells(500_000);
    let mut document = WorkbookDocument::new(package, workbook, limits).expect("document");
    let sheet = sheet_id(&workbook_id(), "Sheet1");
    let a1 = addr("A1");
    for value in [42.0, 43.0, 1.5] {
        document
            .apply_edit(DocumentEdit::set_value(
                sheet.clone(),
                a1,
                CellValue::number(value).expect("finite"),
            ))
            .expect("edit");
    }
    assert_eq!(document.revision(), Revision::new(3));
    assert_eq!(document.baseline_revision(), Revision::new(0));
    assert!(document.changes().is_empty());
    assert!(!document.is_pristine());
    assert!(!document.is_f0_eligible());

    let roundtrip = |document: &WorkbookDocument| {
        let graph = WorkbookGraph::from_document(document).graph;
        let bundle = teburu_wire::WorkbookBundle::from_document(document, &graph).expect("bundle");
        let json = bundle.to_canonical_json_string().expect("json");
        teburu_wire::WorkbookBundle::from_json_str(&json)
            .expect("decode")
            .restore()
            .expect("restore")
            .into_document()
            .expect("document")
    };

    let restored = roundtrip(&document);
    assert_eq!(restored, document);
    assert_eq!(restored.baseline_revision(), Revision::new(0));
    assert_eq!(restored.revision(), Revision::new(3));
    assert!(!restored.is_pristine());
    assert!(!restored.is_f0_eligible());

    let mut edited = restored;
    edited
        .apply_edit(DocumentEdit::set_value(
            sheet,
            a1,
            CellValue::number(42.0).expect("finite"),
        ))
        .expect("edit");
    assert_eq!(edited.revision(), Revision::new(4));
    assert_eq!(edited.baseline_revision(), Revision::new(0));
    assert_eq!(edited.changes().len(), 1);
    let restored_again = roundtrip(&edited);
    assert_eq!(restored_again, edited);
    assert_eq!(restored_again.baseline_revision(), Revision::new(0));
    assert_eq!(restored_again.revision(), Revision::new(4));
}

#[test]
fn package_parts_order_metadata_content_types_roles_and_dirty_flags_roundtrip() {
    let package = package_with_dirty_part();
    let workbook = workbook_model_without_sheets_needed();
    let document = WorkbookDocument::new(package.clone(), workbook.clone(), Limits::default())
        .expect("document");
    let graph = WorkbookGraph::from_document(&document).graph;
    let bundle =
        teburu_wire::WorkbookBundle::from_parts(&package, &workbook, &graph).expect("bundle");
    let json = bundle.to_canonical_json_string().expect("json");
    let restored = teburu_wire::WorkbookBundle::from_json_str(&json)
        .expect("decode")
        .restore()
        .expect("restore");
    let restored_package = restored.package().expect("package");
    assert_eq!(restored_package, &package);
    let parts = restored_package.parts();
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[1].name().as_str(), "xl/workbook.xml");
    assert!(parts[1].is_dirty());
    assert_eq!(
        parts[1].metadata().comment,
        Some(b"entry-comment-\xff".to_vec())
    );
    assert_eq!(
        parts[1].metadata().extra,
        Some(vec![0x01, 0x02, 0xfe, 0xff])
    );
    assert_eq!(
        parts[1].metadata().compression_method,
        CompressionMethod::Deflated
    );
    assert_eq!(
        restored_package.original_archive(),
        Some(b"dirty-archive".as_slice())
    );
}

#[test]
fn blobs_are_content_addressed_deduplicated_and_sized() {
    let (bundle, package, _, _, _) = sample_bundle();
    let blobs = bundle.blobs();
    let unique_shas: std::collections::BTreeSet<&str> =
        blobs.iter().map(|blob| blob.sha256.as_str()).collect();
    assert_eq!(unique_shas.len(), blobs.len());
    for blob in blobs {
        assert_eq!(blob.sha256, sha256_hex(&blob.bytes));
        assert_eq!(blob.size as usize, blob.bytes.len());
    }
    // Two package parts share `b"<shared/>"`, so blobs must be fewer than
    // entries + archive.
    assert!(blobs.len() < package.parts().len() + 1);
    let shared = bundle
        .blob(&sha256_hex(b"<shared/>"))
        .expect("deduplicated shared blob");
    assert_eq!(
        shared.media_type,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"
    );
    assert_eq!(shared.bytes, b"<shared/>");
    let archive = package.original_archive().expect("archive");
    let archive_blob = bundle.blob(&sha256_hex(archive)).expect("archive blob");
    assert_eq!(archive_blob.media_type, "application/zip");
    let entries = bundle.package_entries();
    assert_eq!(entries.len(), package.parts().len());
    for (index, entry) in entries.iter().enumerate() {
        assert_eq!(entry.order, index as u64);
        assert_eq!(entry.name, package.parts()[index].name().as_str());
        assert_eq!(
            entry.content_type.as_deref(),
            package.parts()[index].content_type()
        );
        assert_eq!(entry.blob, sha256_hex(package.parts()[index].payload()));
    }
}

#[test]
fn full_bundle_with_archive_keeps_original_archive_bytes_across_encodings() {
    let (bundle, package, _, _, _) = sample_bundle();
    let archive = package.original_archive().expect("archive");
    let json = bundle.to_canonical_json_string().expect("json");
    let map = bundle.to_directory_map().expect("directory map");
    let zip = bundle.to_zip_bytes().expect("zip");
    for imported in [
        teburu_wire::WorkbookBundle::from_json_str(&json).expect("json"),
        teburu_wire::WorkbookBundle::from_directory_map(&map).expect("dir"),
        teburu_wire::WorkbookBundle::from_zip_bytes(&zip).expect("zip"),
    ] {
        let restored = imported.restore().expect("restore");
        assert_eq!(
            restored.package().expect("package").original_archive(),
            Some(archive)
        );
        assert_eq!(
            imported.manifest().original_archive_blob.as_deref(),
            Some(sha256_hex(archive).as_str())
        );
    }
}
