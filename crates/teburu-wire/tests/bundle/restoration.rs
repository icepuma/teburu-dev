use super::*;

#[test]
fn large_ish_graph_roundtrips_through_all_encodings() {
    let id = WorkbookId::derive(&[b"large-graph"]);
    let sheet_id = SheetId::derive_for_workbook(&id, "Data");
    let mut data = SheetData::new();
    for row in 1..=120u32 {
        let value = CellAddr::new(row, 1).expect("addr");
        let formula = CellAddr::new(row, 2).expect("addr");
        data.set_value(value, CellValue::number(f64::from(row)).expect("finite"));
        data.insert(
            formula,
            Cell::from_formula(Formula::normal(format!("=A{row}+1"))),
        );
    }
    let sheet = Sheet::new(
        sheet_id,
        SheetName::new("Data").expect("name"),
        SheetKind::Worksheet,
    )
    .with_data(data);
    let mut workbook = Workbook::new(id);
    workbook.add_sheet(sheet).expect("sheet");
    let package = Package::from_parts(
        vec![PackagePart::new(
            PartName::new("xl/workbook.xml").expect("name"),
            b"<workbook/>".to_vec(),
        )],
        None,
    )
    .expect("package");
    let document = WorkbookDocument::new(package.clone(), workbook.clone(), Limits::default())
        .expect("document");
    let graph = WorkbookGraph::from_document(&document).graph;
    assert!(graph.node_count() > 250);
    let bundle =
        teburu_wire::WorkbookBundle::from_parts(&package, &workbook, &graph).expect("bundle");
    let json = bundle.to_canonical_json_string().expect("json");
    let map = bundle.to_directory_map().expect("map");
    let zip = bundle.to_zip_bytes().expect("zip");
    assert_eq!(
        teburu_wire::WorkbookBundle::from_json_str(&json).expect("json"),
        bundle
    );
    assert_eq!(
        teburu_wire::WorkbookBundle::from_directory_map(&map).expect("dir"),
        bundle
    );
    assert_eq!(
        teburu_wire::WorkbookBundle::from_zip_bytes(&zip).expect("zip"),
        bundle
    );
    let restored = teburu_wire::WorkbookBundle::from_zip_bytes(&zip)
        .expect("zip")
        .restore()
        .expect("restore");
    assert_eq!(restored.nodes, graph.nodes());
    assert_eq!(restored.edges, graph.edges());
    assert_eq!(restored.workbook().expect("workbook"), &workbook);
}

#[test]
fn bundle_blob_display_and_helpers() {
    let blob = teburu_wire::BundleBlob::from_bytes(b"hello".to_vec(), "text/plain");
    assert_eq!(blob.sha256, sha256_hex(b"hello"));
    assert_eq!(blob.size, 5);
    assert!(blob.to_string().contains(&blob.sha256));
    assert!(!format!("{blob:?}").is_empty());
}

#[test]
fn restored_bundle_into_parts_returns_domain_objects() {
    let (bundle, _, _, _, _) = sample_bundle();
    let restored = bundle.restore().expect("restore");
    let (package, workbook, document) = restored.into_parts().expect("parts");
    assert_eq!(
        package,
        *bundle.restore().expect("again").package().expect("package")
    );
    assert_eq!(
        workbook,
        *bundle
            .restore()
            .expect("again")
            .workbook()
            .expect("workbook")
    );
    assert_eq!(document.workbook(), &workbook);
}

#[test]
fn format_helpers_and_restore_limits_work() {
    let (bundle, _, _, _, _) = sample_bundle();
    let json =
        teburu_wire::encode_bundle(&bundle, teburu_wire::BundleFormat::Json).expect("encode json");
    let decoded =
        teburu_wire::decode_bundle(&json, teburu_wire::BundleFormat::Json).expect("decode json");
    assert_eq!(decoded, bundle);
    let zip = teburu_wire::encode_bundle(&bundle, teburu_wire::BundleFormat::ZipContainer)
        .expect("encode zip");
    let decoded_zip = teburu_wire::decode_bundle(&zip, teburu_wire::BundleFormat::ZipContainer)
        .expect("decode zip");
    assert_eq!(decoded_zip, bundle);
    let restored = bundle
        .restore_with_limits(&Limits::default().with_max_cells(100_000))
        .expect("restore with limits");
    assert_eq!(
        restored.document().expect("document").limits().max_cells,
        100_000
    );
    assert_eq!(
        restored.document().expect("document").revision(),
        Revision::new(4)
    );
}

#[test]
fn graph_only_into_parts_and_workbook_accessors_fail_read_only() {
    let (_, _, _, graph) = workbook_fixture();
    let restored = teburu_wire::WorkbookBundle::from_graph(&graph)
        .expect("graph")
        .restore()
        .expect("restore");
    assert!(restored.is_read_only());
    assert!(matches!(
        restored.into_package(),
        Err(BundleError::GraphOnlyReadOnly)
    ));
    let restored = teburu_wire::WorkbookBundle::from_graph(&graph)
        .expect("graph")
        .restore()
        .expect("restore");
    assert!(matches!(
        restored.into_workbook(),
        Err(BundleError::GraphOnlyReadOnly)
    ));
    let restored = teburu_wire::WorkbookBundle::from_graph(&graph)
        .expect("graph")
        .restore()
        .expect("restore");
    assert!(matches!(
        restored.into_parts(),
        Err(BundleError::GraphOnlyReadOnly)
    ));
}

#[test]
fn restored_document_reexports_to_byte_identical_canonical_json() {
    let (bundle, _, _, _, _) = sample_bundle();
    let original = bundle.to_canonical_json_string().expect("json");
    let restored = teburu_wire::WorkbookBundle::from_json_str(&original)
        .expect("decode")
        .restore()
        .expect("restore");
    let document = restored.document().expect("document");
    let graph = restored.rebuild_graph().expect("rebuild graph");
    let reexported =
        teburu_wire::WorkbookBundle::from_document(document, &graph).expect("reexport");
    assert_eq!(
        reexported.to_canonical_json_string().expect("json"),
        original
    );
}

#[test]
fn golden_v2_fixture_canonical_hash_is_stable() {
    let (bundle, _, _, _, _) = sample_bundle();
    let json = bundle.to_canonical_json_string().expect("canonical json");
    let digest = sha256_hex(json.as_bytes());
    assert_eq!(
        digest, "f1b85ddde370201b4e30abe2e239e6ed61a5053b34f3d3bf27645f16021eaeaf",
        "v2 canonical bundle golden hash changed"
    );
}

#[test]
fn json_value_model_roundtrip_is_stable() {
    let (bundle, _, _, _, _) = sample_bundle();
    let value = json_value(&bundle);
    let text = to_canonical_string_exact(&value).expect("canonical");
    assert_eq!(text, bundle.to_canonical_json_string().expect("json"));
    let reparsed = parse_str(&text, &JsonLimits::DEFAULT).expect("parse");
    assert_eq!(reparsed, value);
}

fn styled_document() -> (SheetId, WorkbookDocument) {
    let id = WorkbookId::derive_str(&["old-bundle"]);
    let sheet_id = SheetId::derive_for_workbook(&id, "S");
    let mut data = SheetData::new();
    data.insert(
        addr("A1"),
        Cell::from_value(CellValue::Number(1.0)).with_style_index(3),
    );
    data.set_value(addr("B1"), CellValue::Number(2.0));
    let mut workbook = Workbook::new(id);
    let sheet = Sheet::new(
        sheet_id.clone(),
        SheetName::new("S").expect("name"),
        SheetKind::Worksheet,
    );
    workbook.add_sheet(sheet.with_data(data)).expect("sheet");
    let part = PackagePart::new(
        PartName::new("xl/workbook.xml").expect("name"),
        b"<workbook/>".to_vec(),
    );
    let package = Package::from_parts(vec![part], None).expect("package");
    let document = WorkbookDocument::new(package, workbook, Limits::default()).expect("document");
    (sheet_id, document)
}

/// Version 0.3.0 wrote this bundle after `Clear` removed the styled cell A1.
#[test]
fn bundle_from_0_3_0_restores_a_removed_styled_cell() {
    let json = include_str!("data/styled-cell-removed-0.3.0.json");
    let bundle = teburu_wire::WorkbookBundle::from_json_str(json).expect("decode");
    let restored = bundle
        .restore()
        .expect("restore")
        .document
        .expect("document");
    let (sheet, mut expected) = styled_document();
    expected.remove_cell(&sheet, addr("A1")).expect("remove");
    assert_eq!(restored, expected);
    assert!(restored.cell(&sheet, addr("A1")).is_none());
    let graph = WorkbookGraph::from_document(&restored).graph;
    let again = teburu_wire::WorkbookBundle::from_document(&restored, &graph).expect("bundle");
    assert_eq!(again.to_canonical_json_string().expect("json"), json);
}

#[test]
fn bundle_restores_a_cleared_cell_with_its_style() {
    let (sheet, mut document) = styled_document();
    document
        .apply_edit(DocumentEdit::clear(sheet.clone(), addr("A1")))
        .expect("clear");
    let graph = WorkbookGraph::from_document(&document).graph;
    let bundle = teburu_wire::WorkbookBundle::from_document(&document, &graph).expect("bundle");
    let json = bundle.to_json_bytes().expect("json");
    let restored = teburu_wire::WorkbookBundle::from_json_bytes(&json)
        .expect("decode")
        .restore()
        .expect("restore")
        .document
        .expect("document");
    assert_eq!(restored, document);
    let cell = restored.cell(&sheet, addr("A1")).expect("styled blank");
    assert_eq!(cell.value(), Some(&CellValue::Empty));
    assert_eq!(cell.style_index(), Some(3));
}
