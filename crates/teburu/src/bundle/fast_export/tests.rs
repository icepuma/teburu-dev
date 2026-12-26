//! Unit tests for single-pass `PackedGraph`-backed canonical bundle export.

use std::collections::BTreeMap;

use teburu_core::address::{CellAddr, CellRef, RangeRef, SheetName};
use teburu_core::date::DateSystem;
use teburu_core::document::{DocumentEdit, OverlayKind, WorkbookDocument};
use teburu_core::ids::{SheetId, WorkbookId};
use teburu_core::limits::Limits;
use teburu_core::package::{
    CompressionMethod, Package, PackagePart, PartName, PartRole, ZipEntryMetadata,
};
use teburu_core::sheet::{Cell, CellContent, Formula, FormulaKind, Sheet, SheetKind};
use teburu_core::value::{CellValue, ExcelError};
use teburu_core::workbook::{
    CalcSettings, DefinedName, DefinedNameScope, ExternalBookRef, ExternalLink, Table, TableColumn,
    Workbook, WorkbookMetadata,
};
use teburu_graph::{GraphValue, Text, WorkbookGraph};
use teburu_wire::bundle::{BundleError, BundleFormat, BundleLimits, WorkbookBundle};

use super::graph::{push_cell_graph_value_pair, push_graph_value};
use super::{
    can_fast_export, export_json_bytes_fast, export_json_bytes_fast_with_limits,
    export_ndjson_fast, export_ndjson_fast_with_limits, push_f64_exact,
};
use crate::bundle::export_bundle_bytes;

fn a1(text: &str) -> CellAddr {
    CellAddr::parse_a1(text).expect("valid A1 address")
}

fn range(top_left: &str, bottom_right: &str) -> RangeRef {
    RangeRef::Cells {
        start: CellRef::new(a1(top_left)),
        end: CellRef::new(a1(bottom_right)),
    }
}

fn rich_pristine_document() -> WorkbookDocument {
    let wb_id = WorkbookId::derive_str(&["fast-export-rich"]);
    let sheet_id = SheetId::derive_for_workbook(&wb_id, "Data");
    let mut sheet = Sheet::new(
        sheet_id,
        SheetName::new("Data").expect("sheet name"),
        SheetKind::Worksheet,
    );
    let data = sheet.data_mut();

    data.insert(
        a1("A1"),
        Cell::new(CellContent::Value(CellValue::Empty))
            .with_style_index(1)
            .with_metadata_cm(2)
            .with_metadata_vm(3),
    );
    data.insert(
        a1("A2"),
        Cell::new(CellContent::Value(CellValue::number(0.0).expect("zero"))),
    );
    data.insert(
        a1("A3"),
        Cell::new(CellContent::Value(
            CellValue::number(-42.5).expect("finite number"),
        )),
    );
    data.insert(
        a1("A4"),
        Cell::new(CellContent::Value(CellValue::text(
            "quote\" slash\\ bs\x08 ff\x0c nl\n cr\r tab\t ctrl\x01",
        ))),
    );
    data.insert(
        a1("A5"),
        Cell::new(CellContent::Value(CellValue::Bool(true))),
    );
    data.insert(
        a1("A6"),
        Cell::new(CellContent::Value(CellValue::Bool(false))),
    );
    data.insert(
        a1("A7"),
        Cell::new(CellContent::Value(CellValue::Error(ExcelError::Div0))),
    );

    data.insert(
        a1("B1"),
        Cell::new(CellContent::Formula(Box::new(
            Formula::new("=A2+A3", FormulaKind::Normal)
                .with_cached(Some(CellValue::number(-42.5).expect("cached"))),
        )))
        .with_style_index(4)
        .with_metadata_cm(5)
        .with_metadata_vm(6),
    );
    data.insert(
        a1("B2"),
        Cell::new(CellContent::Formula(Box::new(
            Formula::new(
                "=A2",
                FormulaKind::shared(0, Some(a1("B2")), Some(range("B2", "B3"))),
            )
            .with_cached(Some(CellValue::Empty)),
        ))),
    );
    data.insert(
        a1("B3"),
        Cell::new(CellContent::Formula(Box::new(
            Formula::new("=A3", FormulaKind::shared(0, None, None)).with_cached(None),
        ))),
    );
    data.insert(
        a1("B4"),
        Cell::new(CellContent::Formula(Box::new(
            Formula::new("=A2:A3", FormulaKind::array(Some(range("B4", "B5"))))
                .with_cached(Some(CellValue::Bool(true))),
        ))),
    );
    data.insert(
        a1("B6"),
        Cell::new(CellContent::Formula(Box::new(
            Formula::new(
                "=A2:A3",
                FormulaKind::dynamic_array(Some(range("B6", "B7"))),
            )
            .with_cached(Some(CellValue::text("ok"))),
        ))),
    );
    data.insert(
        a1("C1"),
        Cell::new(CellContent::Formula(Box::new(
            Formula::new(
                "=A2",
                FormulaKind::data_table(Some(range("C1", "C2")), true, true),
            )
            .with_cached(Some(CellValue::Error(ExcelError::Ref))),
        ))),
    );

    let mut workbook = Workbook::new(wb_id)
        .with_metadata(
            WorkbookMetadata::new()
                .with_title("Fast Export Test")
                .with_creator("Teburu"),
        )
        .with_calc_settings(CalcSettings::new().with_date_system(DateSystem::Date1904));
    workbook.add_sheet(sheet).expect("add sheet");

    let custom_meta = ZipEntryMetadata {
        crc32: 0x1234_5678,
        compressed_size: 4,
        uncompressed_size: 4,
        compression_method: CompressionMethod::Stored,
        dos_time: 0x1020,
        dos_date: 0x5432,
        flags: 0,
        comment: Some(b"note".to_vec()),
        extra: Some(b"\x01\x02".to_vec()),
    };
    let parts = vec![
        PackagePart::new(PartName::new("xl/workbook.xml").expect("part"), b"<wb/>")
            .with_content_type("application/xml")
            .with_role(PartRole::Workbook),
        PackagePart::new(PartName::new("customXml/extra.bin").expect("part"), b"data")
            .with_content_type("application/octet-stream")
            .with_role(PartRole::Other("custom".to_owned()))
            .with_metadata(custom_meta),
    ];
    let package = Package::from_parts(parts, Some(b"PK\x05\x06archive".to_vec())).expect("package");

    WorkbookDocument::new(package, workbook, Limits::default()).expect("document")
}

#[test]
fn rich_pristine_document_matches_slow_bundle_bit_for_bit() {
    let doc = rich_pristine_document();
    assert!(can_fast_export(&doc));

    let graph = WorkbookGraph::from_document(&doc);
    let slow_bundle = WorkbookBundle::from_document(&doc, &graph.graph).expect("slow bundle");
    let slow_json = slow_bundle.to_json_bytes().expect("slow json bytes");
    let slow_ndjson = slow_bundle.to_directory_map().expect("slow ndjson map");

    let fast_json = export_json_bytes_fast(&doc).expect("fast json bytes");
    let fast_ndjson = export_ndjson_fast(&doc).expect("fast ndjson map");
    let facade_json = export_bundle_bytes(&doc, BundleFormat::Json).expect("facade json");
    let facade_zip = export_bundle_bytes(&doc, BundleFormat::ZipContainer).expect("facade zip");

    assert_eq!(fast_json, slow_json);
    assert_eq!(facade_json, slow_json);
    assert_eq!(fast_ndjson, slow_ndjson);
    assert!(!facade_zip.is_empty());
}

#[test]
fn export_limits_fail_closed_across_all_budget_checks() {
    let doc = rich_pristine_document();

    let mut l = BundleLimits::default();
    l.core.max_archive_bytes = 4;
    assert!(matches!(
        export_ndjson_fast_with_limits(&doc, &l),
        Err(BundleError::LimitExceeded {
            limit: "max_archive_bytes",
            ..
        })
    ));

    let mut l = BundleLimits::default();
    l.core.max_archive_entries = 1;
    assert!(matches!(
        export_ndjson_fast_with_limits(&doc, &l),
        Err(BundleError::LimitExceeded {
            limit: "max_archive_entries",
            ..
        })
    ));

    let l = BundleLimits {
        max_package_entries: 1,
        ..BundleLimits::default()
    };
    assert!(matches!(
        export_ndjson_fast_with_limits(&doc, &l),
        Err(BundleError::LimitExceeded {
            limit: "max_package_entries",
            ..
        })
    ));

    let mut l = BundleLimits::default();
    l.core.max_cells = 1;
    assert!(matches!(
        export_ndjson_fast_with_limits(&doc, &l),
        Err(BundleError::LimitExceeded {
            limit: "max_cells",
            ..
        })
    ));

    let mut l = BundleLimits::default();
    l.core.max_entry_bytes = 2;
    assert!(matches!(
        export_ndjson_fast_with_limits(&doc, &l),
        Err(BundleError::LimitExceeded {
            limit: "max_entry_bytes",
            ..
        })
    ));

    let mut l = BundleLimits::default();
    l.core.max_uncompressed_bytes = 6;
    assert!(matches!(
        export_ndjson_fast_with_limits(&doc, &l),
        Err(BundleError::LimitExceeded {
            limit: "max_uncompressed_bytes",
            ..
        })
    ));

    let l = BundleLimits {
        max_blobs: 1,
        ..BundleLimits::default()
    };
    assert!(matches!(
        export_ndjson_fast_with_limits(&doc, &l),
        Err(BundleError::LimitExceeded {
            limit: "max_blobs",
            ..
        })
    ));

    let l = BundleLimits {
        max_blob_bytes: 2,
        ..BundleLimits::default()
    };
    assert!(matches!(
        export_ndjson_fast_with_limits(&doc, &l),
        Err(BundleError::LimitExceeded {
            limit: "max_blob_bytes",
            ..
        })
    ));

    let l = BundleLimits {
        max_total_blob_bytes: 6,
        ..BundleLimits::default()
    };
    assert!(matches!(
        export_ndjson_fast_with_limits(&doc, &l),
        Err(BundleError::LimitExceeded {
            limit: "max_total_blob_bytes",
            ..
        })
    ));

    let l = BundleLimits {
        max_nodes: 1,
        ..BundleLimits::default()
    };
    assert!(matches!(
        export_ndjson_fast_with_limits(&doc, &l),
        Err(BundleError::LimitExceeded {
            limit: "max_nodes",
            ..
        })
    ));

    let l = BundleLimits {
        max_edges: 1,
        ..BundleLimits::default()
    };
    assert!(matches!(
        export_ndjson_fast_with_limits(&doc, &l),
        Err(BundleError::LimitExceeded {
            limit: "max_edges",
            ..
        })
    ));

    let l = BundleLimits {
        max_bundle_bytes: 32,
        ..BundleLimits::default()
    };
    assert!(matches!(
        export_ndjson_fast_with_limits(&doc, &l),
        Err(BundleError::LimitExceeded {
            limit: "max_bundle_bytes",
            ..
        })
    ));
    assert!(matches!(
        export_json_bytes_fast_with_limits(&doc, &l),
        Err(BundleError::LimitExceeded {
            limit: "max_bundle_bytes",
            ..
        })
    ));
}

#[test]
fn graph_value_and_numeric_helpers_cover_all_variants_and_errors() {
    let mut out = Vec::new();
    let mut map: BTreeMap<Text, GraphValue> = BTreeMap::new();
    map.insert(Text::from("a"), GraphValue::Null);
    map.insert(Text::from("b"), GraphValue::Bool(true));
    map.insert(Text::from("c"), GraphValue::Int(-7));
    map.insert(Text::from("d"), GraphValue::Number(1.5));
    map.insert(Text::from("e"), GraphValue::String(Text::from("x\n\"y\"")));
    map.insert(
        Text::from("f"),
        GraphValue::Array(vec![GraphValue::Bool(false), GraphValue::Int(0)]),
    );
    push_graph_value(&mut out, &GraphValue::Map(map)).expect("encode map");
    assert_eq!(
        std::str::from_utf8(&out).expect("utf8"),
        r#"{"a":null,"b":true,"c":-7,"d":1.5,"e":"x\n\"y\"","f":[false,0]}"#
    );

    let mut nan_out = Vec::new();
    assert!(matches!(
        push_graph_value(&mut nan_out, &GraphValue::Number(f64::NAN)),
        Err(BundleError::NonFiniteNumber { .. })
    ));
    assert!(push_f64_exact(&mut nan_out, f64::INFINITY).is_err());

    let mut pair_out = Vec::new();
    for value in [
        CellValue::Empty,
        CellValue::number(0.0).expect("zero"),
        CellValue::number(3.5).expect("finite"),
        CellValue::text("hi"),
        CellValue::Bool(true),
        CellValue::Error(ExcelError::Na),
    ] {
        pair_out.clear();
        push_cell_graph_value_pair(&mut pair_out, b"\"v\":", b",\"k\":", &value)
            .expect("encode pair");
        assert!(!pair_out.is_empty());
    }
}

#[test]
fn can_fast_export_rejects_edits_overlays_names_tables_and_external_links() {
    let base = rich_pristine_document();
    let sheet_id = base.workbook().sheets()[0].id().clone();

    let mut edited = base.clone();
    edited
        .apply_edit(DocumentEdit::set_value(
            sheet_id.clone(),
            a1("D1"),
            CellValue::number(1.0).expect("num"),
        ))
        .expect("apply edit");
    assert!(!can_fast_export(&edited));

    let mut overlaid = base.clone();
    overlaid
        .set_overlay(
            &sheet_id,
            a1("A2"),
            CellValue::number(9.0).expect("num"),
            OverlayKind::RuntimeInput,
        )
        .expect("set overlay");
    assert!(!can_fast_export(&overlaid));

    let mut wb = base.workbook().clone();
    wb.add_defined_name(
        DefinedName::new("MyName", DefinedNameScope::Workbook, "Data!$A$2").expect("name"),
    )
    .expect("add name");
    let with_name =
        WorkbookDocument::new(base.package().clone(), wb, Limits::default()).expect("doc");
    assert!(!can_fast_export(&with_name));

    let mut wb = base.workbook().clone();
    let table = Table::new(
        1,
        "SalesTable",
        sheet_id,
        range("A1", "A2"),
        vec![TableColumn::new(1, "Col1").expect("col")],
    )
    .expect("table");
    wb.add_table(table).expect("add table");
    let with_table =
        WorkbookDocument::new(base.package().clone(), wb, Limits::default()).expect("doc");
    assert!(!can_fast_export(&with_table));

    let mut wb = base.workbook().clone();
    wb.add_external_link(
        ExternalLink::new(1, ExternalBookRef::new("other.xlsx").expect("book")).expect("link"),
    )
    .expect("add link");
    let with_link =
        WorkbookDocument::new(base.package().clone(), wb, Limits::default()).expect("doc");
    assert!(!can_fast_export(&with_link));
}
