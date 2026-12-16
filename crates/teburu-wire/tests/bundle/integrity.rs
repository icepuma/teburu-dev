use super::*;

#[test]
fn rejects_graph_only_with_workbook_payload_sections() {
    let (bundle, _, _, _, _) = sample_bundle();
    let mut dto = json_dto(&bundle);
    dto.manifest.kind = teburu_wire::bundle::BundleKindDto::GraphOnly;
    refresh_integrity(&mut dto);
    let text = encode_dto(&dto);
    assert!(matches!(
        decode_error(&text),
        BundleError::InvalidField { .. }
    ));
}

#[test]
fn rejects_malformed_ndjson_and_unsafe_directory_entries() {
    let (bundle, _, _, _, _) = sample_bundle();
    let map = bundle.to_directory_map().expect("map");

    let mut bad = map.clone();
    bad.insert("nodes.ndjson".to_owned(), b"{broken}\n".to_vec());
    assert!(matches!(
        teburu_wire::WorkbookBundle::from_directory_map(&bad),
        Err(BundleError::Ndjson { .. } | BundleError::Json { .. })
    ));

    let mut bad = map.clone();
    bad.insert("../escape".to_owned(), b"x".to_vec());
    assert!(matches!(
        teburu_wire::WorkbookBundle::from_directory_map(&bad),
        Err(BundleError::InvalidEntryPath { .. })
    ));

    let mut bad = map.clone();
    bad.insert("unexpected.txt".to_owned(), b"x".to_vec());
    assert!(matches!(
        teburu_wire::WorkbookBundle::from_directory_map(&bad),
        Err(BundleError::UnexpectedEntry { .. })
    ));

    let mut bad = map.clone();
    bad.remove("manifest.json");
    assert!(matches!(
        teburu_wire::WorkbookBundle::from_directory_map(&bad),
        Err(BundleError::MissingEntry { entry }) if entry == "manifest.json"
    ));

    let mut bad = map.clone();
    let blob_key = bundle
        .blobs()
        .iter()
        .map(|blob| format!("blobs/{}", blob.sha256))
        .next()
        .expect("blob key");
    bad.insert(blob_key, b"tampered".to_vec());
    assert!(matches!(
        teburu_wire::WorkbookBundle::from_directory_map(&bad),
        Err(BundleError::BlobSizeMismatch { .. } | BundleError::BlobHashMismatch { .. })
    ));

    let mut bad = map.clone();
    bad.remove(&format!("blobs/{}", bundle.blobs()[0].sha256));
    assert!(matches!(
        teburu_wire::WorkbookBundle::from_directory_map(&bad),
        Err(BundleError::MissingEntry { .. })
    ));
}

#[test]
fn rejects_graph_only_directory_with_extra_blob_entry() {
    let (_, _, _, graph) = workbook_fixture();
    let bundle = teburu_wire::WorkbookBundle::from_graph(&graph).expect("graph bundle");
    let mut map = bundle.to_directory_map().expect("map");
    map.insert(format!("blobs/{}", "0".repeat(64)), b"x".to_vec());
    assert!(matches!(
        teburu_wire::WorkbookBundle::from_directory_map(&map),
        Err(BundleError::UnexpectedEntry { .. })
    ));
}

#[test]
fn rejects_truncated_and_unsafe_zip_containers() {
    let (bundle, _, _, _, _) = sample_bundle();
    let zip = bundle.to_zip_bytes().expect("zip");
    assert!(teburu_wire::WorkbookBundle::from_zip_bytes(&zip[..zip.len() / 2]).is_err());
    assert!(teburu_wire::WorkbookBundle::from_zip_bytes(b"not a zip").is_err());

    // Build a zip with a path-traversal entry.
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(ZipCompression::Stored);
    writer.start_file("../escape", options).expect("start");
    std::io::Write::write_all(&mut writer, b"evil").expect("write");
    let malicious = writer.finish().expect("finish").into_inner();
    assert!(matches!(
        teburu_wire::WorkbookBundle::from_zip_bytes(&malicious),
        Err(BundleError::InvalidEntryPath { .. })
    ));

    // Build a zip with an unexpected extra entry.
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    writer.start_file("extra.txt", options).expect("start");
    std::io::Write::write_all(&mut writer, b"extra").expect("write");
    let unexpected = writer.finish().expect("finish").into_inner();
    assert!(matches!(
        teburu_wire::WorkbookBundle::from_zip_bytes(&unexpected),
        Err(BundleError::UnexpectedEntry { .. })
    ));
}

#[test]
fn rejects_zip_with_blob_path_traversal_in_name() {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(ZipCompression::Stored);
    writer
        .start_file("blobs/../escape", options)
        .expect("start");
    let zip = writer.finish().expect("finish").into_inner();
    assert!(matches!(
        teburu_wire::WorkbookBundle::from_zip_bytes(&zip),
        Err(BundleError::InvalidEntryPath { .. })
    ));
}

#[test]
fn enforces_bundle_node_edge_and_entry_limits() {
    let (bundle, _, _, _, _) = sample_bundle();
    let json = bundle.to_json_bytes().expect("json");
    let limits = BundleLimits::default().with_max_nodes(1);
    assert_limit_err(
        teburu_wire::WorkbookBundle::from_json_bytes_with_limits(&json, &limits)
            .expect_err("node limit"),
        "max_nodes",
    );
    let limits = BundleLimits::default().with_max_edges(1);
    assert_limit_err(
        teburu_wire::WorkbookBundle::from_json_bytes_with_limits(&json, &limits)
            .expect_err("edge limit"),
        "max_edges",
    );
    let limits = BundleLimits::default().with_max_package_entries(1);
    assert_limit_err(
        teburu_wire::WorkbookBundle::from_json_bytes_with_limits(&json, &limits)
            .expect_err("entry limit"),
        "max_package_entries",
    );
    let limits = BundleLimits::default().with_max_blobs(1);
    assert_limit_err(
        teburu_wire::WorkbookBundle::from_json_bytes_with_limits(&json, &limits)
            .expect_err("blob count limit"),
        "max_blobs",
    );
    let limits = BundleLimits::default().with_max_blob_bytes(4);
    assert_limit_err(
        teburu_wire::WorkbookBundle::from_json_bytes_with_limits(&json, &limits)
            .expect_err("blob size limit"),
        "max_blob_bytes",
    );
    let limits = BundleLimits::default().with_max_bundle_bytes(16);
    assert_limit_err(
        teburu_wire::WorkbookBundle::from_json_bytes_with_limits(&json, &limits)
            .expect_err("bundle bytes limit"),
        "max_bundle_bytes",
    );
    let limits = BundleLimits::default().with_max_bundle_bytes(16);
    assert_limit_err(
        bundle
            .to_json_bytes_with_limits(&limits)
            .expect_err("output limit"),
        "max_bundle_bytes",
    );
    let limits = BundleLimits::default().with_max_nodes(1);
    let (package, _, document, graph) = workbook_fixture();
    assert_limit_err(
        teburu_wire::WorkbookBundle::from_parts_with_revision_and_limits(
            &package,
            document.workbook(),
            &graph,
            Revision::new(1),
            &limits,
        )
        .expect_err("export node limit"),
        "max_nodes",
    );
    let _ = bundle;
}

#[test]
fn enforces_core_and_zip_limits() {
    let (bundle, _, _, _, _) = sample_bundle();
    let json = bundle.to_json_bytes().expect("json");
    let zip = bundle.to_zip_bytes().expect("zip");
    let limits = BundleLimits::default().with_core_limits(Limits::default().with_max_cells(1));
    assert_limit_err(
        teburu_wire::WorkbookBundle::from_json_bytes_with_limits(&json, &limits)
            .expect_err("cells limit"),
        "max_cells",
    );
    let limits = BundleLimits::default().with_max_zip_entries(2);
    assert_limit_err(
        teburu_wire::WorkbookBundle::from_zip_bytes_with_limits(&zip, &limits)
            .expect_err("zip entries limit"),
        "max_zip_entries",
    );
    let limits = BundleLimits::default().with_max_zip_uncompressed_bytes(4);
    assert_limit_err(
        teburu_wire::WorkbookBundle::from_zip_bytes_with_limits(&zip, &limits)
            .expect_err("zip uncompressed limit"),
        "max_zip_uncompressed_bytes",
    );
    let limits = BundleLimits::default().with_max_total_blob_bytes(4);
    assert_limit_err(
        teburu_wire::WorkbookBundle::from_json_bytes_with_limits(&json, &limits)
            .expect_err("total blob limit"),
        "max_total_blob_bytes",
    );
    let (package, _, document, graph) = workbook_fixture();
    let limits_for_export =
        BundleLimits::default().with_core_limits(Limits::default().with_max_archive_bytes(4));
    assert_limit_err(
        teburu_wire::WorkbookBundle::from_parts_with_revision_and_limits(
            &package,
            document.workbook(),
            &graph,
            Revision::new(1),
            &limits_for_export,
        )
        .expect_err("archive limit"),
        "max_archive_bytes",
    );
}

#[test]
fn rejects_zero_limits() {
    let (bundle, _, _, _, _) = sample_bundle();
    let json = bundle.to_json_bytes().expect("json");
    for limits in [
        BundleLimits::default().with_max_nodes(0),
        BundleLimits::default().with_max_edges(0),
        BundleLimits::default().with_max_blobs(0),
        BundleLimits::default().with_max_bundle_bytes(0),
        BundleLimits::default().with_max_blob_bytes(0),
        BundleLimits::default().with_max_zip_entries(0),
    ] {
        assert!(matches!(
            teburu_wire::WorkbookBundle::from_json_bytes_with_limits(&json, &limits),
            Err(BundleError::InvalidLimit { .. })
        ));
    }
}

#[test]
fn enforces_json_and_ndjson_wire_limits() {
    let (bundle, _, _, _, _) = sample_bundle();
    let map = bundle.to_directory_map().expect("map");
    let mut limits = BundleLimits::default();
    limits.ndjson.max_line_bytes = 4;
    assert!(matches!(
        teburu_wire::WorkbookBundle::from_directory_map_with_limits(&map, &limits),
        Err(BundleError::Ndjson {
            source: teburu_wire::NdjsonError::LineTooLong { limit: 4, .. },
            ..
        })
    ));
    let mut limits = BundleLimits::default();
    limits.json.max_depth = 1;
    let json = bundle.to_json_bytes().expect("json");
    assert!(matches!(
        teburu_wire::WorkbookBundle::from_json_bytes_with_limits(&json, &limits),
        Err(BundleError::Json { .. })
    ));
}

#[test]
fn deterministic_mutations_never_panic_and_fail_closed() {
    let (bundle, _, _, _, _) = sample_bundle();
    let json = bundle.to_canonical_json_string().expect("json");
    let zip = bundle.to_zip_bytes().expect("zip");
    let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        state
    };
    let bytes = json.as_bytes();
    for case in 0..256usize {
        let mut mutated = bytes.to_vec();
        let index = (next() as usize) % mutated.len();
        mutated[index] ^= (next() as u8) | 1;
        let cut = (next() as usize) % (mutated.len() + 1);
        let _ =
            teburu_wire::WorkbookBundle::from_json_bytes(&mutated[..cut]).and_then(|b| b.restore());
        let _ = teburu_wire::WorkbookBundle::from_json_bytes(&mutated);
        let _ = case;
    }
    for case in 0..128usize {
        let mut mutated = zip.clone();
        let index = (next() as usize) % mutated.len();
        mutated[index] ^= (next() as u8) | 1;
        let cut = (next() as usize) % (mutated.len() + 1);
        let _ = teburu_wire::WorkbookBundle::from_zip_bytes(&mutated[..cut]);
        let _ = teburu_wire::WorkbookBundle::from_zip_bytes(&mutated);
        let _ = case;
    }
    // Arbitrary bytes must fail cleanly.
    for size in [0usize, 1, 2, 10, 128, 1024] {
        let mut bytes = vec![0u8; size];
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = ((index * 31 + size) & 0xff) as u8;
        }
        assert!(teburu_wire::WorkbookBundle::from_json_bytes(&bytes).is_err());
        assert!(teburu_wire::WorkbookBundle::from_zip_bytes(&bytes).is_err());
    }
}
