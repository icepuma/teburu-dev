//! Import/export conformance matrix (M3-29), macro/template preservation
//! (M8-13), unmodeled in-sheet feature preservation (M8-14), and
//! re-import/lossless acceptance tests (M8-16/M8-17 subset).
//!
//! These tests use only our own validators/builders and the curated wild
//! corpus (parse-only, macros never executed). Results are **not**
//! Excel-validated; desktop Excel open-without-repair acceptance remains
//! deferred.

#[path = "matrix_conformance/synthetic.rs"]
mod synthetic;
#[path = "matrix_conformance/wild.rs"]
mod wild;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use teburu_core::{
    CellAddr, CellValue, DocumentEdit, EditOutcome, Limits, SheetKind, SheetVisibility, sha256_hex,
};
use teburu_ooxml::fixtures::{
    CalcSettingsFixture, ConditionalFormattingFixture, DefinedNameFixture, RichTextRun,
    TableColumnFixture, TableFixture, WorkbookFixtureBuilder,
};
use teburu_ooxml::validate::{
    SummaryChangeKind, SummarySection, XmlChangeWhitelist, diff_package_parts, diff_summaries,
    summarize_document, summarize_package, summarize_workbook, tokenize_xml, validate_bytes,
    validate_package, verify_untouched_parts, verify_xml_diff,
};
use teburu_ooxml::{
    EmitOptions, NamespaceFlavor, OoxmlError, OoxmlWorkbookKind, emit_document, import_document,
    import_workbook, read_package,
};
use teburu_wire::json::{JsonLimits, JsonValue, parse_bytes};

fn addr(input: &str) -> CellAddr {
    CellAddr::parse_a1(input).expect("valid address")
}

fn wild_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/wild/demo-set-1")
}

struct WildEntry {
    id: String,
    category: String,
    local_path: String,
    bytes: u64,
    sha256: String,
}

fn wild_manifest_workbooks() -> Vec<WildEntry> {
    let root = wild_root();
    let manifest_path = root.join("manifest.json");
    let manifest_bytes = std::fs::read(&manifest_path).expect("read wild manifest");
    let value = parse_bytes(&manifest_bytes, &JsonLimits::DEFAULT).expect("parse wild manifest");
    let root_object = value.as_object().expect("manifest object");
    assert_eq!(
        root_object.get("schema").and_then(JsonValue::as_str),
        Some("teburu.wild-corpus.v1")
    );
    let files = root_object
        .get("files")
        .and_then(JsonValue::as_array)
        .expect("manifest files array");
    let mut entries = Vec::new();
    for file in files {
        let object = file.as_object().expect("file object");
        let local_path = object
            .get("local_path")
            .and_then(JsonValue::as_str)
            .expect("local_path")
            .to_owned();
        let is_package = Path::new(&local_path)
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "xlsx" | "xlsm" | "xltx" | "xltm"
                )
            });
        if !is_package {
            continue;
        }
        entries.push(WildEntry {
            id: object
                .get("id")
                .and_then(JsonValue::as_str)
                .expect("id")
                .to_owned(),
            category: object
                .get("category")
                .and_then(JsonValue::as_str)
                .expect("category")
                .to_owned(),
            local_path,
            bytes: object
                .get("bytes")
                .and_then(JsonValue::as_u64)
                .expect("bytes"),
            sha256: object
                .get("sha256")
                .and_then(JsonValue::as_str)
                .expect("sha256")
                .to_owned(),
        });
    }
    entries
}

fn edit_first_worksheet_cell(
    document: &mut teburu_core::WorkbookDocument,
    address: &str,
    value: CellValue,
) -> Result<EditOutcome, teburu_core::DocumentError> {
    let sheet_id = document
        .workbook()
        .sheets()
        .iter()
        .find(|sheet| sheet.kind() == SheetKind::Worksheet)
        .expect("worksheet sheet")
        .id()
        .clone();
    document.apply_edit(DocumentEdit::set_value(sheet_id, addr(address), value))
}

fn synthetic_matrix_fixtures() -> Vec<(String, Vec<u8>, bool)> {
    let mut fixtures = Vec::new();

    let mut simple =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    simple
        .sheet_mut(0)
        .expect("sheet")
        .set_value("A1", CellValue::Number(1.0))
        .expect("cell");
    fixtures.push((
        "minimal-xlsx".to_owned(),
        simple.build().expect("minimal"),
        true,
    ));

    let mut strict = WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xltx, NamespaceFlavor::Strict);
    strict
        .sheet_mut(0)
        .expect("sheet")
        .set_formula("A1", "SUM(1,2)")
        .expect("formula");
    fixtures.push((
        "strict-xltx-formula".to_owned(),
        strict.build().expect("strict"),
        true,
    ));

    let mut rich =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    rich.enable_styles();
    rich.enable_metadata_skeleton();
    let shared = rich.add_shared_string("shared text");
    let rich_shared = rich.add_rich_shared_string(&[
        RichTextRun::bold("Bold"),
        RichTextRun::plain(" "),
        RichTextRun::italic("italic"),
    ]);
    let sheet = rich.sheet_mut(0).expect("sheet");
    sheet.set_shared_string("A1", shared).expect("shared");
    sheet.set_shared_string("A2", rich_shared).expect("rich");
    sheet
        .set_inline_rich_string("A3", &[RichTextRun::bold("inline")])
        .expect("inline rich");
    sheet
        .set_shared_formula_master("B2", 0, "B2:B4", "A2+1")
        .expect("shared");
    sheet
        .set_shared_formula_member("B3", 0, Some(CellValue::Number(2.0)))
        .expect("member");
    sheet
        .set_array_formula("C2", "C2:D3", "SEQUENCE(2,2)")
        .expect("array");
    sheet
        .set_data_table_formula("C4", "C4:D5", true, true, "TABLE(1,2)")
        .expect("data table");
    sheet
        .set_dynamic_array_formula("D2", "D2:D4", "_xlfn.SEQUENCE(3)")
        .expect("dynamic");
    sheet.set_cell_metadata("D2", Some(1), None).expect("cm");
    fixtures.push((
        "rich-formulas-strings".to_owned(),
        rich.build().expect("rich"),
        true,
    ));

    let mut tables =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    tables.add_worksheet("Data");
    let mut table = TableFixture::new(1, "Sales", "A1:C4")
        .with_totals_row(true)
        .with_column(TableColumnFixture::new(1, "Qty").with_totals_function("sum"))
        .with_column(
            TableColumnFixture::new(2, "Price")
                .with_totals_function("sum")
                .with_totals_label("Total"),
        )
        .with_column(
            TableColumnFixture::new(3, "Amount").with_calculated_formula("[@Qty]*[@Price]"),
        );
    table.header_row_count = 1;
    let sheet = tables.sheet_mut(1).expect("sheet");
    sheet.set_value("A1", CellValue::text("Qty")).expect("cell");
    sheet
        .set_value("B1", CellValue::text("Price"))
        .expect("cell");
    sheet
        .set_value("C1", CellValue::text("Amount"))
        .expect("cell");
    sheet.add_table(table);
    tables.add_defined_name(DefinedNameFixture::workbook("GlobalName", "Data!$A$1"));
    tables.add_defined_name(
        DefinedNameFixture::sheet(1, "LocalName", "Data!$B$1")
            .with_hidden(true)
            .with_comment("sheet local"),
    );
    tables.add_defined_name(DefinedNameFixture::workbook(
        "_xlnm.Print_Area",
        "Data!$A$1:$C$4",
    ));
    tables.add_external_link("file:///tmp/external.xlsx", &["Sheet1"]);
    tables.set_calc_settings(CalcSettingsFixture {
        mode: teburu_core::CalcMode::Manual,
        iterate: true,
        iterate_count: 25,
        iterate_delta: 0.005,
        full_calc_on_load: false,
        date_1904: false,
    });
    fixtures.push((
        "tables-names-calc".to_owned(),
        tables.build().expect("tables"),
        true,
    ));

    let mut sheets =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsm, NamespaceFlavor::Transitional);
    let hidden = sheets.add_sheet("Hidden", SheetKind::Worksheet, SheetVisibility::Hidden);
    let very_hidden = sheets.add_sheet(
        "VeryHidden",
        SheetKind::Worksheet,
        SheetVisibility::VeryHidden,
    );
    sheets.add_sheet("Chart1", SheetKind::ChartSheet, SheetVisibility::Visible);
    sheets.add_sheet("Dialog1", SheetKind::DialogSheet, SheetVisibility::Visible);
    sheets.add_sheet("Macro1", SheetKind::MacroSheet, SheetVisibility::Visible);
    sheets
        .sheet_mut(hidden)
        .expect("sheet")
        .set_value("A1", CellValue::Number(3.0))
        .expect("cell");
    sheets
        .sheet_mut(very_hidden)
        .expect("sheet")
        .set_value("A1", CellValue::text("hidden"))
        .expect("cell");
    sheets
        .sheet_mut(0)
        .expect("sheet")
        .add_comment("A1", "Author", "comment")
        .expect("comment");
    sheets.sheet_mut(0).expect("sheet").enable_drawing_chart();
    sheets
        .sheet_mut(0)
        .expect("sheet")
        .add_pivot_table("Pivot1");
    fixtures.push((
        "sheet-kinds-comments-drawings".to_owned(),
        sheets.build().expect("sheets"),
        true,
    ));

    let mut features =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    features.enable_connections();
    features.set_custom_xml("<root xmlns=\"urn:test\"><n>1</n></root>");
    features.add_opaque_part(
        "xl/future/opaque.bin",
        "application/vnd.teburu.opaque",
        b"opaque".to_vec(),
    );
    features.add_workbook_extension(
        "{AAAA}",
        r#"<x:workbookExt xmlns:x="urn:teburu:ext"><x:v>keep</x:v></x:workbookExt>"#,
    );
    features.add_shared_string("shared");
    let sheet = features.sheet_mut(0).expect("sheet");
    sheet.set_shared_string("A1", 0).expect("shared cell");
    sheet.add_list_data_validation("A2:A5", "\"a,b\"");
    sheet.add_conditional_formatting(ConditionalFormattingFixture::cell_is(
        "A2:A5",
        "greaterThan",
        "1",
        1,
    ));
    sheet
        .add_hyperlink("A1", "https://example.invalid")
        .expect("hyperlink");
    sheet.set_merged_cells(&["A1:B1"]);
    sheet.set_auto_filter("A1:C5");
    sheet.add_query_table("Query1");
    sheet.add_extension(
        "{BBBB}",
        r#"<x:sheetExt xmlns:x="urn:teburu:ext"><x:v>keep</x:v></x:sheetExt>"#,
    );
    fixtures.push((
        "features-dv-cf-customxml".to_owned(),
        features.build().expect("features"),
        true,
    ));

    let mut odd =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    odd.set_zip_dos_time(0x5821, 0x6C43);
    odd.set_zip_archive_comment("archive comment");
    odd.set_zip_entry_comment("entry comment");
    odd.add_zip_extra_field(0xCAFE, vec![9, 8, 7]);
    odd.add_zip_directory("xl/");
    odd.sheet_mut(0)
        .expect("sheet")
        .set_value("A1", CellValue::Bool(true))
        .expect("cell");
    fixtures.push((
        "odd-zip-metadata".to_owned(),
        odd.build().expect("odd"),
        true,
    ));

    let mut zip64 =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    zip64.set_zip64(true);
    zip64
        .sheet_mut(0)
        .expect("sheet")
        .set_value("A1", CellValue::Number(-2.5))
        .expect("cell");
    fixtures.push(("zip64".to_owned(), zip64.build().expect("zip64"), true));

    let mut macro_xlsm =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsm, NamespaceFlavor::Transitional);
    let mut vba = teburu_ooxml::OLE_CFB_MAGIC.to_vec();
    vba.extend_from_slice(b"dummy-vba-project-bytes-0123456789");
    macro_xlsm.set_vba_project(vba);
    macro_xlsm
        .sheet_mut(0)
        .expect("sheet")
        .set_value("A1", CellValue::Number(10.0))
        .expect("cell");
    fixtures.push((
        "macro-xlsm".to_owned(),
        macro_xlsm.build().expect("xlsm"),
        true,
    ));

    let mut macro_xltm =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xltm, NamespaceFlavor::Strict);
    macro_xltm.set_vba_project(teburu_ooxml::OLE_CFB_MAGIC);
    macro_xltm
        .sheet_mut(0)
        .expect("sheet")
        .set_value("A1", CellValue::Number(11.0))
        .expect("cell");
    fixtures.push((
        "macro-xltm-strict".to_owned(),
        macro_xltm.build().expect("xltm"),
        true,
    ));

    let mut signed =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    signed.enable_signature_marker();
    signed
        .sheet_mut(0)
        .expect("sheet")
        .set_value("A1", CellValue::Number(12.0))
        .expect("cell");
    fixtures.push((
        "signed-blocked".to_owned(),
        signed.build().expect("signed"),
        false,
    ));

    fixtures
}

fn rich_preservation_fixture() -> Vec<u8> {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.enable_styles();
    builder.enable_connections();
    builder.set_custom_xml("<root xmlns=\"urn:teburu\"><keep>1</keep></root>");
    builder.add_opaque_part(
        "xl/future/opaque.bin",
        "application/vnd.teburu.opaque",
        b"opaque-raw-bytes".to_vec(),
    );
    let shared = builder.add_rich_shared_string(&[
        RichTextRun::bold("Bold"),
        RichTextRun::plain(" "),
        RichTextRun::italic("Italic"),
    ]);
    builder.add_defined_name(DefinedNameFixture::workbook("PreservedName", "Sheet1!$A$1"));
    builder.add_defined_name(
        DefinedNameFixture::sheet(0, "LocalPreserved", "Sheet1!$B$1").with_comment("local"),
    );
    builder.add_external_link("file:///tmp/other.xlsx", &["ExternalSheet"]);
    builder.add_workbook_extension(
        "{AAAAAAAA-0000-0000-0000-000000000001}",
        r#"<x:futureWorkbook xmlns:x="urn:teburu:future"><x:keep attr="1">wb</x:keep></x:futureWorkbook>"#,
    );
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet
        .set_value("A1", CellValue::Number(1.0))
        .expect("value");
    sheet.set_shared_string("C1", shared).expect("shared");
    sheet
        .add_comment("B2", "Reviewer", "keep this comment")
        .expect("comment");
    sheet.enable_drawing_chart();
    sheet.add_pivot_table("PivotKeep");
    sheet.add_table(
        TableFixture::new(1, "KeepTable", "A3:B5")
            .with_column(TableColumnFixture::new(1, "Name"))
            .with_column(TableColumnFixture::new(2, "Value").with_totals_function("sum")),
    );
    sheet
        .set_value("A3", CellValue::text("Name"))
        .expect("cell");
    sheet
        .set_value("B3", CellValue::text("Value"))
        .expect("cell");
    sheet.set_value("A4", CellValue::text("x")).expect("cell");
    sheet.set_value("B4", CellValue::Number(2.0)).expect("cell");
    sheet.add_list_data_validation("B4:B10", "\"1,2,3\"");
    sheet.add_conditional_formatting(ConditionalFormattingFixture::cell_is(
        "B4:B10",
        "greaterThan",
        "0",
        1,
    ));
    sheet
        .add_hyperlink("D1", "https://example.invalid/keep")
        .expect("hyperlink");
    sheet.set_merged_cells(&["D1:E1"]);
    sheet.set_auto_filter("A3:B5");
    sheet.add_query_table("KeepQuery");
    sheet.add_extension(
        "{BBBBBBBB-0000-0000-0000-000000000002}",
        r#"<x:futureSheet xmlns:x="urn:teburu:future"><x:keep xmlns="urn:teburu:ns" q="'single'">keep-me</x:keep></x:futureSheet>"#,
    );
    builder.build().expect("rich preservation fixture")
}
