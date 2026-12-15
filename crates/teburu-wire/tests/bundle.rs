//! Integration tests for lossless `WorkbookBundle` export/import.

use std::io::Cursor;

use serde::Serialize;
use teburu_core::address::{CellAddr, RangeRef, SheetName};
use teburu_core::date::DateSystem;
use teburu_core::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticLocation};
use teburu_core::document::{DocumentEdit, FidelityReport, OverlayKind, WorkbookDocument};
use teburu_core::ids::{Revision, SheetId, WorkbookId};
use teburu_core::limits::Limits;
use teburu_core::package::{
    CompressionMethod, Package, PackagePart, PartName, PartRole, ZipEntryMetadata,
};
use teburu_core::sha256::sha256_hex;
use teburu_core::sheet::{
    Cell, Formula, FormulaKind, Sheet, SheetData, SheetKind, SheetVisibility,
};
use teburu_core::value::{CellValue, ExcelError};
use teburu_core::workbook::{
    CalcMode, CalcSettings, DefinedName, DefinedNameScope, ExternalBookRef, ExternalLink,
    ExternalTargetMode, Table, TableColumn, Workbook, WorkbookMetadata,
};
use teburu_graph::WorkbookGraph;
use teburu_graph::model::NodeKind;
use teburu_graph::value::GraphValue;
use teburu_wire::base64::{decode, encode};
use teburu_wire::bundle::{
    BlobDescriptorDto, BundleCountsDto, BundleError, BundleJsonDto, BundleLimits,
    BundleNdjsonReader, BundleNdjsonWriter, BundleNdjsonWriter as NdjsonWriter, EdgeRecordDto,
    GraphBundleMetadata, NodeRecordDto, SCHEMA_ID, SCHEMA_VERSION, encode_ndjson_records,
    migrate_manifest_to_current,
};
use teburu_wire::json::{JsonLimits, JsonValue, parse_str, to_canonical_string_exact};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod as ZipCompression, ZipArchive, ZipWriter};

const MAIN_WORKBOOK_SEED: &[u8] = b"bundle-test-workbook-v1";

fn workbook_fixture() -> (Package, Workbook, WorkbookDocument, WorkbookGraph) {
    let package = package_fixture();
    let workbook = workbook_model();
    let limits = Limits::default().with_max_cells(500_000);
    let mut document =
        WorkbookDocument::new(package.clone(), workbook.clone(), limits).expect("document");
    let sheet1 = sheet_id(&workbook_id(), "Sheet1");
    let hidden = sheet_id(&workbook_id(), "HiddenData");
    let a1 = addr("A1");
    let b1 = addr("B1");
    let h1 = addr("H1");
    let b2 = addr("B2");
    let outcome = document
        .apply_edits([
            DocumentEdit::set_value(sheet1.clone(), a1, CellValue::number(9.0).expect("finite")),
            DocumentEdit::set_formula(
                sheet1.clone(),
                b1,
                Formula::normal("=SUM(A1:A3)+1")
                    .with_cached_value(CellValue::number(10.5).expect("finite")),
            ),
            DocumentEdit::clear(sheet1.clone(), h1),
            DocumentEdit::set_value(hidden.clone(), b2, CellValue::text("inserted")),
        ])
        .expect("apply edits");
    assert_eq!(outcome.applied, 4);
    assert_eq!(document.revision().get(), 4);

    document
        .set_overlay(
            &sheet1,
            a1,
            CellValue::number(10.0).expect("finite"),
            OverlayKind::RuntimeInput,
        )
        .expect("overlay");
    document
        .set_overlay(
            &sheet1,
            b1,
            CellValue::number(11.5).expect("finite"),
            OverlayKind::CalculationResult,
        )
        .expect("overlay");
    let mut fidelity = FidelityReport::new();
    fidelity.add_opaque_feature("drawing");
    fidelity.add_note("preserved opaque content");
    document.set_fidelity(fidelity);
    let mut capabilities = document.capabilities().clone();
    capabilities.has_vba_project = true;
    document.set_capabilities(capabilities);
    document.push_diagnostic(
        Diagnostic::warning(
            "TB-BUNDLE-TEST-001",
            DiagnosticCategory::Validation,
            "synthetic diagnostic",
            DiagnosticLocation::sheet_cell("Sheet1", a1),
        )
        .with_related(DiagnosticLocation::sheet("HiddenData"))
        .with_note("note"),
    );
    let graph = WorkbookGraph::from_document(&document).graph;
    (package, workbook, document, graph)
}

fn workbook_id() -> WorkbookId {
    let seed = String::from_utf8_lossy(MAIN_WORKBOOK_SEED);
    WorkbookId::derive_str(&[seed.as_ref()])
}

fn sheet_id(workbook: &WorkbookId, name: &str) -> SheetId {
    SheetId::derive_for_workbook(workbook, name)
}

fn addr(a1: &str) -> CellAddr {
    CellAddr::parse_a1(a1).expect("valid address")
}

fn workbook_model() -> Workbook {
    let id = workbook_id();
    let sheet1_id = sheet_id(&id, "Sheet1");
    let hidden_id = sheet_id(&id, "HiddenData");
    let chart_id = sheet_id(&id, "Chart1");

    let mut sheet1_data = SheetData::new();
    sheet1_data.set_value(addr("A1"), CellValue::number(1.5).expect("finite number"));
    sheet1_data.set_value(addr("A2"), CellValue::number(0.0).expect("finite zero"));
    sheet1_data.set_value(addr("A3"), CellValue::number(-2.25).expect("finite"));
    sheet1_data.insert(
        addr("B1"),
        Cell::from_formula(
            Formula::normal("=SUM(A1:A3)")
                .with_cached_value(CellValue::number(3.5).expect("finite")),
        )
        .with_style_index(4)
        .with_metadata_cm(2)
        .with_metadata_vm(3),
    );
    let shared_range = RangeRef::parse_a1("C1:C3").expect("range");
    sheet1_data.insert(
        addr("C1"),
        Cell::from_formula(Formula::new(
            "=A1+1",
            FormulaKind::shared(7, Some(addr("C1")), Some(shared_range)),
        )),
    );
    sheet1_data.insert(
        addr("D1"),
        Cell::from_formula(Formula::new(
            "=A1:B2",
            FormulaKind::array(Some(RangeRef::parse_a1("D1:E2").expect("range"))),
        )),
    );
    sheet1_data.insert(
        addr("E1"),
        Cell::from_formula(Formula::new(
            "=TABLE(A1,B1)",
            FormulaKind::data_table(
                Some(RangeRef::parse_a1("E1:F2").expect("range")),
                true,
                false,
            ),
        )),
    );
    sheet1_data.insert(
        addr("F1"),
        Cell::from_formula(Formula::new(
            "=SEQUENCE(3)",
            FormulaKind::dynamic_array(Some(RangeRef::parse_a1("F1:F3").expect("range"))),
        )),
    );
    sheet1_data.set_value(addr("G1"), CellValue::boolean(true));
    sheet1_data.set_value(addr("G2"), CellValue::text("hello bundle"));
    sheet1_data.set_value(addr("G3"), CellValue::error(ExcelError::Div0));
    sheet1_data.set_value(addr("H1"), CellValue::text("remove me"));
    sheet1_data.insert(
        addr("I1"),
        Cell::from_value(CellValue::Empty)
            .with_style_index(9)
            .with_metadata_cm(5)
            .with_metadata_vm(6),
    );
    let sheet1 = Sheet::new(
        sheet1_id.clone(),
        SheetName::new("Sheet1").expect("sheet name"),
        SheetKind::Worksheet,
    )
    .with_data(sheet1_data);

    let mut hidden_data = SheetData::new();
    hidden_data.set_value(addr("A1"), CellValue::text("hidden value"));
    let hidden = Sheet::new(
        hidden_id.clone(),
        SheetName::new("HiddenData").expect("sheet name"),
        SheetKind::Worksheet,
    )
    .with_visibility(SheetVisibility::Hidden)
    .with_data(hidden_data);

    let chart = Sheet::new(
        chart_id,
        SheetName::new("Chart1").expect("sheet name"),
        SheetKind::ChartSheet,
    )
    .with_visibility(SheetVisibility::VeryHidden);

    let mut workbook = Workbook::new(id)
        .with_metadata(
            WorkbookMetadata::new()
                .with_title("Bundle Fixture")
                .with_creator("Teburu Tests"),
        )
        .with_calc_settings(
            CalcSettings::new()
                .with_mode(CalcMode::Manual)
                .with_iterate(true)
                .with_iterate_count(25)
                .with_iterate_delta(0.0)
                .with_full_calc_on_load(true)
                .with_date_system(DateSystem::Date1904),
        );
    workbook.add_sheet(sheet1).expect("add sheet1");
    workbook.add_sheet(hidden).expect("add hidden sheet");
    workbook.add_sheet(chart).expect("add chart sheet");

    workbook
        .add_defined_name(
            DefinedName::new("Rate", DefinedNameScope::Workbook, "Sheet1!$A$1")
                .expect("defined name")
                .with_hidden(true)
                .with_comment("tax rate"),
        )
        .expect("add workbook name");
    workbook
        .add_defined_name(
            DefinedName::new(
                "LocalRate",
                DefinedNameScope::Sheet(sheet1_id.clone()),
                "Sheet1!$A$2",
            )
            .expect("defined name")
            .with_builtin(true),
        )
        .expect("add sheet name");

    let table_range = RangeRef::parse_a1("A1:B3").expect("table range");
    let columns = vec![
        TableColumn::new(1, "Amount").expect("column"),
        TableColumn::new(2, "Double")
            .expect("column")
            .with_calculated_column_formula(Formula::normal("=[@Amount]*2"))
            .with_totals_row_function("sum")
            .with_totals_row_label("Total"),
    ];
    workbook
        .add_table(
            Table::new(1, "SalesTable", sheet1_id, table_range, columns)
                .expect("table")
                .with_header_row_count(1)
                .with_totals_row_count(1),
        )
        .expect("add table");

    let book = ExternalBookRef::new("other.xlsx")
        .expect("external book")
        .with_relationship_id("rId9")
        .with_target_mode(ExternalTargetMode::External)
        .with_sheet_names(["Data", "Summary"]);
    workbook
        .add_external_link(ExternalLink::new(1, book).expect("link"))
        .expect("add link");

    workbook.validate().expect("valid workbook");
    workbook
}

fn name(value: &str) -> PartName {
    PartName::new(value).expect("part name")
}

fn rich_metadata() -> ZipEntryMetadata {
    ZipEntryMetadata {
        crc32: 0xdead_beef,
        compressed_size: 17,
        uncompressed_size: 42,
        compression_method: CompressionMethod::Deflated,
        dos_time: 0x6c20,
        dos_date: 0x5a21,
        flags: 0x0800,
        comment: Some(b"entry-comment-\xff".to_vec()),
        extra: Some(vec![0x01, 0x02, 0xfe, 0xff]),
    }
}

fn package_fixture() -> Package {
    let shared_payload = b"<shared/>".to_vec();
    let mut parts = vec![
        PackagePart::new(name("[Content_Types].xml"), b"<Types/>".to_vec())
            .with_content_type("application/xml")
            .with_role(PartRole::ContentTypes),
        PackagePart::new(name("_rels/.rels"), b"<Relationships/>".to_vec())
            .with_content_type("application/vnd.openxmlformats-package.relationships+xml")
            .with_role(PartRole::Relationships),
        PackagePart::new(name("xl/workbook.xml"), b"<workbook/>".to_vec())
            .with_content_type(
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml",
            )
            .with_role(PartRole::Workbook)
            .with_metadata(rich_metadata()),
        PackagePart::new(
            name("xl/worksheets/sheet1.xml"),
            b"<worksheet name=\"Sheet1\"/>".to_vec(),
        )
        .with_content_type(
            "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml",
        )
        .with_role(PartRole::Worksheet),
        PackagePart::new(
            name("xl/worksheets/sheet2.xml"),
            b"<worksheet name=\"Hidden\"/>".to_vec(),
        )
        .with_content_type(
            "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml",
        )
        .with_role(PartRole::Worksheet),
        PackagePart::new(name("xl/styles.xml"), shared_payload.clone())
            .with_content_type(
                "application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml",
            )
            .with_role(PartRole::Styles),
        PackagePart::new(name("xl/theme/theme1.xml"), shared_payload)
            .with_content_type("application/vnd.openxmlformats-officedocument.theme+xml")
            .with_role(PartRole::Theme),
        PackagePart::new(
            name("xl/vbaProject.bin"),
            b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1VBA".to_vec(),
        )
        .with_content_type("application/vnd.ms-office.vbaProject")
        .with_role(PartRole::VbaProject),
        PackagePart::new(name("custom/unknown.bin"), vec![0, 1, 2, 0xff, 0x00, 0x7f])
            .with_role(PartRole::Other("custom_part".to_owned())),
    ];
    parts.push(PackagePart::new(
        name("custom/second.xml"),
        b"<custom/>".to_vec(),
    ));
    Package::from_parts(
        parts,
        Some(b"PK\x03\x04synthetic-original-archive-bytes".to_vec()),
    )
    .expect("package fixture")
}

fn package_with_dirty_part() -> Package {
    let mut part = PackagePart::new(name("xl/workbook.xml"), b"<workbook/>".to_vec())
        .with_role(PartRole::Workbook)
        .with_content_type("application/xml")
        .with_metadata(rich_metadata());
    part.mark_dirty();
    Package::from_parts(
        vec![
            PackagePart::new(name("[Content_Types].xml"), b"<Types/>".to_vec()),
            part,
        ],
        Some(b"dirty-archive".to_vec()),
    )
    .expect("dirty package")
}

fn sample_bundle() -> (
    teburu_wire::WorkbookBundle,
    Package,
    Workbook,
    WorkbookDocument,
    WorkbookGraph,
) {
    let (package, workbook, document, graph) = workbook_fixture();
    let bundle = teburu_wire::WorkbookBundle::from_document(&document, &graph)
        .expect("bundle from document");
    (bundle, package, workbook, document, graph)
}

fn json_value(bundle: &teburu_wire::WorkbookBundle) -> JsonValue {
    parse_str(
        &bundle.to_canonical_json_string().expect("json"),
        &JsonLimits::DEFAULT,
    )
    .expect("json value")
}

fn json_dto(bundle: &teburu_wire::WorkbookBundle) -> BundleJsonDto {
    let value = json_value(bundle);
    serde_json::from_value(value).expect("bundle dto")
}

fn ndjson_hash<T: Serialize>(records: &[T]) -> String {
    let bytes = encode_ndjson_records(records).expect("ndjson encode");
    sha256_hex(&bytes)
}

fn refresh_integrity(dto: &mut BundleJsonDto) {
    dto.manifest.counts = BundleCountsDto {
        package_entries: dto.package_entries.len() as u64,
        nodes: dto.nodes.len() as u64,
        edges: dto.edges.len() as u64,
        blobs: dto.blobs.len() as u64,
    };
    dto.manifest.hashes.nodes = ndjson_hash(&dto.nodes);
    dto.manifest.hashes.edges = ndjson_hash(&dto.edges);
    dto.manifest.hashes.package_entries = ndjson_hash(&dto.package_entries);
    dto.manifest.hashes.blobs = ndjson_hash(&dto.manifest.blob_descriptors);
    dto.manifest.hashes.document = dto.manifest.document.as_ref().map(|doc| {
        sha256_hex(
            to_canonical_string_exact(doc)
                .expect("canonical document")
                .as_bytes(),
        )
    });
}

fn encode_dto(dto: &BundleJsonDto) -> String {
    to_canonical_string_exact(dto).expect("canonical bundle dto")
}

fn decode_error(input: &str) -> BundleError {
    teburu_wire::WorkbookBundle::from_json_str(input).expect_err("expected error")
}

fn assert_limit_err(error: BundleError, limit: &str) {
    match error {
        BundleError::LimitExceeded { limit: actual, .. } => assert_eq!(actual, limit),
        other => panic!("expected limit {limit}, got {other}"),
    }
}

// ---------------------------------------------------------------------------
// Round-trip and preservation tests
// ---------------------------------------------------------------------------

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

fn workbook_model_without_sheets_needed() -> Workbook {
    let id = workbook_id();
    let sheet = Sheet::new(
        sheet_id(&id, "Only"),
        SheetName::new("Only").expect("sheet name"),
        SheetKind::Worksheet,
    );
    let mut workbook = Workbook::new(id);
    workbook.add_sheet(sheet).expect("sheet");
    workbook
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

// ---------------------------------------------------------------------------
// Fail-closed decoding and integrity tests
// ---------------------------------------------------------------------------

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
    assert_eq!(SCHEMA_VERSION, 1);
    assert_eq!(SCHEMA_ID, "teburu.bundle.v1");
    let (bundle, _, _, _, _) = sample_bundle();
    let mut value = json_value(&bundle);
    value
        .get_mut("manifest")
        .and_then(JsonValue::as_object_mut)
        .expect("manifest")
        .insert("schema_version".to_owned(), JsonValue::from(2u64));
    let text = to_canonical_string_exact(&value).expect("json");
    assert!(matches!(
        decode_error(&text),
        BundleError::UnsupportedSchemaVersion {
            found: 2,
            supported: 1
        }
    ));

    let mut value = json_value(&bundle);
    value
        .get_mut("manifest")
        .and_then(JsonValue::as_object_mut)
        .expect("manifest")
        .insert(
            "schema".to_owned(),
            JsonValue::String("teburu.bundle.v2".to_owned()),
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
    let migrated = migrate_manifest_to_current(manifest).expect("v1 migration identity");
    assert_eq!(
        migrated.get("schema_version").and_then(JsonValue::as_u64),
        Some(1)
    );
}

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
        Err(BundleError::Ndjson { .. }) | Err(BundleError::Json { .. })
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
        Err(BundleError::BlobSizeMismatch { .. }) | Err(BundleError::BlobHashMismatch { .. })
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

// ---------------------------------------------------------------------------
// Limits tests
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Fuzz-like deterministic mutation smoke tests
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Larger graph smoke test
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Small API surface tests
// ---------------------------------------------------------------------------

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
fn golden_v1_fixture_canonical_hash_is_stable() {
    let (bundle, _, _, _, _) = sample_bundle();
    let json = bundle.to_canonical_json_string().expect("canonical json");
    let digest = sha256_hex(json.as_bytes());
    assert_eq!(
        digest, "cfec432d0930ff2428b16e1c8b4561d03cf96352e21ecfee20be59f38fa45449",
        "v1 canonical bundle golden hash changed"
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
