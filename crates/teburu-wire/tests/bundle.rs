//! Integration tests for lossless `WorkbookBundle` export/import.

#[path = "bundle/formats.rs"]
mod formats;
#[path = "bundle/integrity.rs"]
mod integrity;
#[path = "bundle/restoration.rs"]
mod restoration;
#[path = "bundle/roundtrip.rs"]
mod roundtrip;
#[path = "bundle/validation.rs"]
mod validation;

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
