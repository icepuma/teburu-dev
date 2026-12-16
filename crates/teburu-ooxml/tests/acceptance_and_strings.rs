//! Shared-string fixtures/tests, structural acceptance categories, re-import
//! idempotence across mutation modes, and seeded mutation fuzz tests
//! (M3-14..16, M8-16, M8-17, M8-19).

#[path = "acceptance_and_strings/robustness.rs"]
mod robustness;
#[path = "acceptance_and_strings/roundtrip.rs"]
mod roundtrip;
#[path = "acceptance_and_strings/strings.rs"]
mod strings;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use teburu_core::{
    CellAddr, CellEdit, CellValue, DocumentEdit, DocumentError, Formula, FormulaKind, Limits,
    OverlayKind, RangeRef, SheetId, sha256_hex,
};
use teburu_ooxml::fixtures::{
    CalcSettingsFixture, ConditionalFormattingFixture, DefinedNameFixture, RichTextRun,
    SharedStringFixture, TableColumnFixture, TableFixture, WorkbookFixtureBuilder,
};
use teburu_ooxml::validate::{
    SummarySection, diff_package_parts, diff_summaries, summarize_document, summarize_package,
    tokenize_xml, validate_bytes, verify_untouched_parts,
};
use teburu_ooxml::{
    CachedValueMode, EmitOptions, NamespaceFlavor, OoxmlError, OoxmlWorkbookKind, emit_document,
    import_document, import_workbook, read_package,
};

fn addr(a1: &str) -> CellAddr {
    CellAddr::parse_a1(a1).expect("address")
}

fn val(value: f64) -> CellValue {
    CellValue::number(value).expect("finite")
}

fn sid(doc: &teburu_core::WorkbookDocument, name: &str) -> SheetId {
    doc.workbook()
        .sheet_by_name(name)
        .expect("sheet")
        .id()
        .clone()
}

fn emit_mode(doc: &teburu_core::WorkbookDocument, mode: CachedValueMode) -> Vec<u8> {
    emit_document(
        doc,
        EmitOptions {
            cached_values: mode,
        },
        &Limits::default(),
    )
    .expect("emit")
    .bytes
}

fn wild_path(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/wild/demo-set-1")
        .join(relative)
}

fn read_wild(relative: &str) -> Option<Vec<u8>> {
    let path = wild_path(relative);
    if path.is_file() {
        std::fs::read(path).ok()
    } else {
        None
    }
}

fn simple_workbook() -> Vec<u8> {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet.set_value("A1", val(1.0)).expect("A1");
    sheet.set_value("A2", val(2.0)).expect("A2");
    sheet.set_value("B1", CellValue::text("text")).expect("B1");
    builder.build().expect("build")
}

fn category_fixtures() -> Vec<(&'static str, Vec<u8>, bool)> {
    let mut fixtures = Vec::new();

    fixtures.push(("plain", simple_workbook(), true));

    let mut shared =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let sheet = shared.sheet_mut(0).expect("sheet");
    sheet.set_value("A1", val(1.0)).expect("A1");
    sheet.set_value("A2", val(2.0)).expect("A2");
    sheet.set_value("A3", val(3.0)).expect("A3");
    sheet
        .set_shared_formula_master("B1", 0, "B1:B3", "A1*2")
        .expect("master");
    sheet
        .set_shared_formula_member("B2", 0, Some(val(4.0)))
        .expect("member");
    sheet
        .set_shared_formula_member("B3", 0, Some(val(6.0)))
        .expect("member");
    fixtures.push(("shared-formulas", shared.build().expect("shared"), true));

    let mut dynamic =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    dynamic.enable_metadata_skeleton();
    let sheet = dynamic.sheet_mut(0).expect("sheet");
    sheet
        .set_dynamic_array_formula("D1", "D1:D3", "_xlfn.SEQUENCE(3)")
        .expect("dynamic");
    sheet.set_value("D2", val(2.0)).expect("child");
    sheet.set_value("D3", val(3.0)).expect("child");
    sheet.set_value("A1", val(1.0)).expect("A1");
    fixtures.push(("dynamic-spills", dynamic.build().expect("dynamic"), true));

    let mut tables =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let data = tables.add_worksheet("Data");
    let sheet = tables.sheet_mut(data).expect("sheet");
    sheet.set_value("A1", CellValue::text("Qty")).expect("A1");
    sheet.set_value("B1", CellValue::text("Price")).expect("B1");
    sheet
        .set_value("C1", CellValue::text("Amount"))
        .expect("C1");
    sheet.set_value("A2", val(2.0)).expect("A2");
    sheet.set_value("B2", val(3.0)).expect("B2");
    sheet.set_value("C2", val(6.0)).expect("C2");
    sheet.add_table(
        TableFixture::new(1, "Sales", "A1:C2")
            .with_column(TableColumnFixture::new(1, "Qty"))
            .with_column(TableColumnFixture::new(2, "Price"))
            .with_column(
                TableColumnFixture::new(3, "Amount").with_calculated_formula("[@Qty]*[@Price]"),
            ),
    );
    tables.add_defined_name(DefinedNameFixture::workbook("GlobalRate", "Data!$A$2"));
    tables.add_defined_name(
        DefinedNameFixture::sheet(data, "LocalRate", "Data!$B$2").with_comment("local"),
    );
    tables.set_calc_settings(CalcSettingsFixture {
        mode: teburu_core::CalcMode::Manual,
        iterate: true,
        iterate_count: 20,
        iterate_delta: 0.01,
        full_calc_on_load: false,
        date_1904: false,
    });
    fixtures.push(("tables-names", tables.build().expect("tables"), true));

    let mut strict = WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Strict);
    strict
        .sheet_mut(0)
        .expect("sheet")
        .set_formula("A1", "SUM(1,2)")
        .expect("formula");
    fixtures.push(("strict-ooxml", strict.build().expect("strict"), true));

    let mut macro_pkg =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsm, NamespaceFlavor::Transitional);
    let mut vba = teburu_ooxml::OLE_CFB_MAGIC.to_vec();
    vba.extend_from_slice(b"macro-bytes-\x00\xFF");
    macro_pkg.set_vba_project(vba);
    macro_pkg
        .sheet_mut(0)
        .expect("sheet")
        .set_value("A1", val(5.0))
        .expect("A1");
    fixtures.push(("macro-xlsm", macro_pkg.build().expect("macro"), true));

    let mut charts =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let sheet = charts.sheet_mut(0).expect("sheet");
    sheet.set_value("A1", val(1.0)).expect("A1");
    sheet
        .add_comment("A1", "Reviewer", "keep comment")
        .expect("comment");
    sheet.enable_drawing_chart();
    sheet.add_pivot_table("PivotKeep");
    sheet.add_extension(
        "{ABCDEF00-0000-0000-0000-000000000001}",
        r#"<x:keep xmlns:x="urn:teburu:ext">token</x:keep>"#,
    );
    fixtures.push((
        "charts-pivots-comments-extlst",
        charts.build().expect("charts"),
        true,
    ));

    let mut unknown =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    unknown.enable_connections();
    unknown.set_custom_xml(r#"<root xmlns="urn:test"><v>1</v></root>"#);
    unknown.add_opaque_part(
        "xl/future/opaque.bin",
        "application/vnd.teburu.opaque",
        b"opaque-bytes".to_vec(),
    );
    unknown.add_workbook_extension(
        "{BBBB}",
        r#"<x:wb xmlns:x="urn:teburu:ext"><x:keep>yes</x:keep></x:wb>"#,
    );
    let sheet = unknown.sheet_mut(0).expect("sheet");
    sheet.set_value("A1", val(2.0)).expect("A1");
    sheet.add_list_data_validation("A1:A5", "\"a,b\"");
    sheet.add_conditional_formatting(ConditionalFormattingFixture::cell_is(
        "A1:A5",
        "greaterThan",
        "0",
        1,
    ));
    sheet
        .add_hyperlink("A1", "https://example.invalid")
        .expect("hyperlink");
    sheet.set_merged_cells(&["A1:B1"]);
    sheet.set_auto_filter("A1:C5");
    sheet.add_query_table("Query1");
    fixtures.push((
        "unknown-extensions",
        unknown.build().expect("unknown"),
        true,
    ));

    fixtures
}

fn normalize_summary_formulas(summary: &mut teburu_ooxml::validate::WorkbookSummary) {
    for sheet in &mut summary.sheets {
        for cell in &mut sheet.cells {
            if let Some(formula) = cell.formula.as_mut() {
                if let Ok(canonical) =
                    teburu_ooxml::canonical_formula_text(&formula.raw_text, &Limits::default())
                {
                    formula.raw_text = canonical;
                }
                formula.cached_value = None;
            }
        }
    }
}

fn assert_reimport_equivalence_and_f0(
    doc: &mut teburu_core::WorkbookDocument,
    name: &str,
    mode: CachedValueMode,
) {
    let emitted = emit_mode(doc, mode);
    let limits = Limits::default();
    let report = validate_bytes(&emitted, &limits);
    assert!(
        report.is_valid(),
        "{name} {mode}: emitted validator errors: {:#?}",
        report.errors()
    );
    let reimported = read_package(&emitted, &limits).expect("reimport package");
    let reimported_pkg = reimported.clone();
    assert_eq!(
        reimported_pkg.emit().expect("F0 reemit"),
        emitted,
        "{name} {mode}: idempotent F0"
    );
    let mut expected = summarize_document(doc);
    let mut actual = summarize_package(&reimported, &limits).expect("summary");
    normalize_summary_formulas(&mut expected);
    normalize_summary_formulas(&mut actual);
    let diff = diff_summaries(&expected, &actual);
    let non_calc: Vec<_> = diff
        .changes
        .iter()
        .filter(|change| change.section != SummarySection::CalcSettings)
        .collect();
    assert!(
        non_calc.is_empty(),
        "{name} {mode}: reimport semantic mismatch: {non_calc:#?}"
    );
}
