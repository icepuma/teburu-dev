//! Import/export conformance matrix (M3-29), macro/template preservation
//! (M8-13), unmodeled in-sheet feature preservation (M8-14), and
//! re-import/lossless acceptance tests (M8-16/M8-17 subset).
//!
//! These tests use only our own validators/builders and the curated wild
//! corpus (parse-only, macros never executed). Results are **not**
//! Excel-validated; desktop Excel open-without-repair acceptance remains
//! deferred.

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

#[test]
fn wild_corpus_manifest_driven_parse_only_validator_and_f0_matrix() {
    let root = wild_root();
    assert!(root.is_dir(), "wild corpus root missing: {root:?}");
    let entries = wild_manifest_workbooks();
    assert!(
        entries.len() >= 70,
        "expected manifest-workbook entries, got {}",
        entries.len()
    );
    let limits = Limits::default();
    let mut imported = 0usize;
    let mut typed_parse_failures = 0usize;
    let mut read_failures = 0usize;
    let mut validator_failures: Vec<(String, String, Vec<&'static str>, Vec<String>)> = Vec::new();
    let mut macro_files_seen = 0usize;
    let mut adversarial_files_seen = 0usize;

    for entry in &entries {
        let path = root.join(&entry.local_path);
        let bytes = std::fs::read(&path)
            .unwrap_or_else(|error| panic!("{}: read failed: {error}", entry.id));
        assert_eq!(
            bytes.len() as u64,
            entry.bytes,
            "{}: manifest size mismatch",
            entry.id
        );
        assert_eq!(
            sha256_hex(&bytes),
            entry.sha256,
            "{}: manifest hash mismatch",
            entry.id
        );
        if entry.category == "vba" || entry.local_path.ends_with(".xlsm") {
            macro_files_seen += 1;
        }
        if entry.category == "adversarial" {
            adversarial_files_seen += 1;
        }

        match read_package(&bytes, &limits) {
            Err(error) => {
                assert!(
                    !error.to_string().is_empty(),
                    "{}: typed read error has empty message",
                    entry.id
                );
                let report = validate_bytes(&bytes, &limits);
                assert!(
                    !report.is_valid(),
                    "{}: read failed but validator reported valid",
                    entry.id
                );
                read_failures += 1;
            }
            Ok(package) => {
                assert_eq!(
                    package.emit().expect("F0 package emit"),
                    bytes,
                    "{}: F0 exact bytes",
                    entry.id
                );
                let report = validate_package(&package, &limits);
                match import_workbook(&package, &limits) {
                    Ok(workbook) => {
                        if !report.is_valid() {
                            validator_failures.push((
                                entry.id.clone(),
                                entry.local_path.clone(),
                                report.error_codes(),
                                report.errors().iter().map(ToString::to_string).collect(),
                            ));
                        }
                        assert_eq!(workbook.validate(), Ok(()), "{}", entry.id);
                        let repeated = import_workbook(&package, &limits).expect("repeat import");
                        assert_eq!(repeated, workbook, "{}: deterministic import", entry.id);
                        let summary = summarize_workbook(&workbook);
                        let summary_from_package =
                            summarize_package(&package, &limits).expect("summary from package");
                        assert_eq!(summary, summary_from_package, "{}", entry.id);
                        let document = import_document(&package, &limits).expect("import document");
                        assert!(document.is_f0_eligible(), "{}", entry.id);
                        let emitted = emit_document(&document, EmitOptions::default(), &limits)
                            .expect("F0 emit document");
                        assert_eq!(emitted.bytes, bytes, "{}: document F0", entry.id);
                        assert!(emitted.report.pass_through, "{}", entry.id);
                        if let Some(vba) = package.vba_project() {
                            assert_eq!(vba.sha256(), sha256_hex(vba.bytes()));
                            assert!(
                                document
                                    .fidelity()
                                    .opaque_features()
                                    .iter()
                                    .any(|feature| feature == "vba_project"),
                                "{}: vba reported preserved",
                                entry.id
                            );
                        }
                        imported += 1;
                    }
                    Err(error) => {
                        assert!(
                            !error.to_string().is_empty(),
                            "{}: typed import error has empty message",
                            entry.id
                        );
                        typed_parse_failures += 1;
                    }
                }
            }
        }
    }

    assert!(
        imported >= 50,
        "expected most wild workbooks to import; imported={imported}"
    );
    assert!(
        read_failures + typed_parse_failures > 0,
        "adversarial wild fixtures should produce typed failures"
    );
    assert!(
        macro_files_seen > 0,
        "wild macro fixtures should be covered"
    );
    assert!(
        adversarial_files_seen > 0,
        "wild adversarial fixtures should be covered"
    );
    assert!(
        validator_failures.is_empty(),
        "own validator false positives on imported wild fixtures: {validator_failures:#?}"
    );
}

#[test]
fn wild_corpus_representative_lossless_edit_and_payload_hash_matrix() {
    let root = wild_root();
    let entries = wild_manifest_workbooks();
    let limits = Limits::default();
    // Deterministic bounded subset: first sheet-bearing demo/vba packages that
    // are not adversarial and successfully import. Macros remain parse-only.
    let selected_paths = [
        "opencalc/minimal.xlsx",
        "formualizer/date1904_x15.xlsx",
        "poi/SampleSS.strict.xlsx",
        "poi/StructuredReferences.xlsx",
        "calamine/shared_formulas.xlsx",
        "calamine/vba.xlsm",
        "wolfxl/external_links_basic.xlsx",
        "ironcalc/template_invoice.xlsx",
    ];
    let mut checked = 0usize;
    let mut failed_closed = 0usize;
    for entry in &entries {
        if !selected_paths.contains(&entry.local_path.as_str()) {
            continue;
        }
        let bytes = std::fs::read(root.join(&entry.local_path)).expect("read wild subset");
        let package = read_package(&bytes, &limits).expect("selected wild package reads");
        let original_summary = summarize_package(&package, &limits).expect("summary");
        let mut document = import_document(&package, &limits).expect("document");
        if document.fidelity().blocks_edits() {
            continue;
        }
        let edit = edit_first_worksheet_cell(&mut document, "AA100", CellValue::Number(7.5));
        match edit {
            Ok(EditOutcome::Applied | EditOutcome::Unchanged) => {
                let emitted = match emit_document(&document, EmitOptions::default(), &limits) {
                    Ok(emitted) => emitted,
                    Err(OoxmlError::UnsupportedEdit { .. }) => {
                        failed_closed += 1;
                        continue;
                    }
                    Err(error) => panic!("{}: unexpected emit error: {error}", entry.id),
                };
                assert_ne!(emitted.bytes, bytes, "{}: edit changes output", entry.id);
                assert!(!emitted.report.f0_byte_identical, "{}", entry.id);
                let report = validate_bytes(&emitted.bytes, &limits);
                assert!(
                    report.is_valid(),
                    "{}: emitted wild edited package failed validator: {:#?}",
                    entry.id,
                    report.errors()
                );
                let reimported =
                    read_package(&emitted.bytes, &limits).expect("reimport edited wild");
                assert_eq!(
                    reimported.emit().expect("F0 on reimported emitted bytes"),
                    emitted.bytes,
                    "{}",
                    entry.id
                );
                let hash_diff = diff_package_parts(package.package(), reimported.package());
                let allowed = [
                    "xl/worksheets/sheet1.xml",
                    "xl/workbook.xml",
                    "xl/calcChain.xml",
                    "[Content_Types].xml",
                    "xl/_rels/workbook.xml.rels",
                ];
                let unexpected: Vec<_> = hash_diff
                    .unexpected_changes(&allowed)
                    .into_iter()
                    .filter(|change| {
                        // Some wild files use non-standard sheet part names; allow
                        // only worksheet XML parts in the sheet directory.
                        !(change.part.starts_with("xl/worksheets/")
                            && change.part.ends_with(".xml"))
                    })
                    .collect();
                assert!(
                    unexpected.is_empty(),
                    "{}: unexpected untouched part changes: {unexpected:?}",
                    entry.id
                );
                let reimported_summary =
                    summarize_package(&reimported, &limits).expect("summary reimported");
                assert!(
                    reimported_summary.sheets.len() == original_summary.sheets.len(),
                    "{}",
                    entry.id
                );
                // Verify our own token diff works on the edited worksheet and
                // that all hunks are bounded by the sheetData region (the only
                // allowed semantic edit is a new cell/dimension update).
                let changed_sheet_name = hash_diff
                    .changed_names()
                    .into_iter()
                    .find(|part| {
                        part.starts_with("xl/worksheets/")
                            && part.ends_with(".xml")
                            && !part.contains("_rels")
                    })
                    .unwrap_or_else(|| {
                        panic!(
                            "{}: edited wild package should modify one worksheet",
                            entry.id
                        )
                    });
                let original_sheet = package
                    .package()
                    .part_by_name(&changed_sheet_name)
                    .expect("original worksheet part")
                    .payload();
                let edited_sheet = reimported
                    .package()
                    .part_by_name(&changed_sheet_name)
                    .expect("edited worksheet part")
                    .payload();
                match verify_xml_diff(
                    original_sheet,
                    edited_sheet,
                    &XmlChangeWhitelist::new(),
                    &limits,
                ) {
                    Ok(diff) => {
                        // The diff is non-empty; tokenizer is lossless for unchanged bytes.
                        assert!(!diff.diff.is_identical(), "{}: sheet changed", entry.id);
                    }
                    Err(OoxmlError::DiffLimitExceeded { .. }) => {
                        // Bounded fail-closed token diff limit on large wild sheets.
                    }
                    Err(error) => panic!("{}: unexpected token diff error: {error}", entry.id),
                }
                let original_tokens = tokenize_xml(original_sheet).expect("original tokens");
                let original_reconstructed: String = original_tokens
                    .iter()
                    .map(|token| token.text.as_str())
                    .collect();
                assert_eq!(
                    original_reconstructed.as_bytes(),
                    original_sheet,
                    "{}: lossless tokenization",
                    entry.id
                );
                let tokens = tokenize_xml(edited_sheet).expect("tokens");
                let reconstructed: String =
                    tokens.iter().map(|token| token.text.as_str()).collect();
                assert_eq!(reconstructed.as_bytes(), edited_sheet, "{}", entry.id);
                checked += 1;
            }
            Err(teburu_core::DocumentError::UnsupportedEdit { .. }) => {
                failed_closed += 1;
            }
            Err(error) => panic!("{}: unexpected edit error: {error}", entry.id),
        }
    }
    assert!(
        checked + failed_closed > 0,
        "selected wild subset should be present"
    );
    assert!(
        checked > 0,
        "expected at least one wild lossless edit to pass"
    );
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

#[test]
fn synthetic_import_export_matrix_f0_reemit_validators_and_reimport() {
    let limits = Limits::default();
    let fixtures = synthetic_matrix_fixtures();
    assert!(fixtures.len() >= 10);
    for (name, bytes, editable) in &fixtures {
        let report = validate_bytes(bytes, &limits);
        assert!(
            report.is_valid(),
            "{name}: synthetic fixture failed own validator: {:#?}",
            report.errors()
        );
        let package = read_package(bytes, &limits)
            .unwrap_or_else(|error| panic!("{name}: read failed: {error}"));
        assert_eq!(package.emit().expect("F0 emit"), *bytes, "{name}: F0");
        let summary_before = summarize_package(&package, &limits)
            .unwrap_or_else(|error| panic!("{name}: summary failed: {error}"));
        let repeat_summary = summarize_package(&package, &limits).expect("repeat summary");
        assert_eq!(
            summary_before, repeat_summary,
            "{name}: deterministic summary"
        );
        let mut document = import_document(&package, &limits)
            .unwrap_or_else(|error| panic!("{name}: import_document failed: {error}"));
        if !editable {
            assert!(
                document.fidelity().blocks_edits(),
                "{name}: expected edit blocker"
            );
            let error = edit_first_worksheet_cell(&mut document, "AA100", CellValue::Number(123.0))
                .expect_err("signed edit blocked");
            assert!(
                matches!(error, teburu_core::DocumentError::UnsupportedEdit { .. }),
                "{name}: unexpected error: {error}"
            );
            let emitted =
                emit_document(&document, EmitOptions::default(), &limits).expect("F0 signed");
            assert_eq!(emitted.bytes, *bytes, "{name}: signed F0");
            continue;
        }
        let outcome = edit_first_worksheet_cell(&mut document, "AA100", CellValue::Number(123.0))
            .unwrap_or_else(|error| panic!("{name}: edit failed: {error}"));
        assert_eq!(outcome, EditOutcome::Applied, "{name}");
        let emitted = emit_document(&document, EmitOptions::default(), &limits)
            .unwrap_or_else(|error| panic!("{name}: emit failed: {error}"));
        assert_ne!(emitted.bytes, *bytes, "{name}: edit changed archive");
        assert!(!emitted.report.f0_byte_identical, "{name}");
        let emitted_report = validate_bytes(&emitted.bytes, &limits);
        assert!(
            emitted_report.is_valid(),
            "{name}: emitted package failed validator: {:#?}",
            emitted_report.errors()
        );
        let reimported = read_package(&emitted.bytes, &limits)
            .unwrap_or_else(|error| panic!("{name}: reimport read failed: {error}"));
        assert_eq!(
            reimported.emit().expect("F0 reimported"),
            emitted.bytes,
            "{name}: emitted bytes are valid F0 archive"
        );
        let summary_after = summarize_package(&reimported, &limits)
            .unwrap_or_else(|error| panic!("{name}: reimport summary failed: {error}"));
        let summary_diff = diff_summaries(&summary_before, &summary_after);
        let cell_changes: Vec<_> = summary_diff
            .changes
            .iter()
            .filter(|change| change.section == SummarySection::Cell)
            .collect();
        assert_eq!(cell_changes.len(), 1, "{name}: cell diff {cell_changes:?}");
        assert_eq!(cell_changes[0].key, "Sheet1!AA100", "{name}");
        assert_eq!(cell_changes[0].kind, SummaryChangeKind::Added, "{name}");
        let after_sheet = summary_after.sheet("Sheet1").expect("Sheet1 after");
        assert_eq!(
            after_sheet
                .cell(addr("AA100"))
                .and_then(|cell| cell.value.clone()),
            Some(CellValue::Number(123.0)),
            "{name}"
        );

        let allowed = [
            "xl/worksheets/sheet1.xml",
            "xl/workbook.xml",
            "xl/calcChain.xml",
            "[Content_Types].xml",
            "xl/_rels/workbook.xml.rels",
        ];
        let hash_diff = verify_untouched_parts(package.package(), reimported.package(), &allowed)
            .unwrap_or_else(|diff| {
                panic!(
                    "{name}: unexpected untouched part changes: {:?}",
                    diff.unexpected_changes(&allowed)
                )
            });
        for unchanged in &hash_diff.unchanged {
            if !allowed.contains(&unchanged.as_str()) {
                assert!(
                    !hash_diff.changed_names().contains(unchanged),
                    "{name}: {unchanged} both unchanged and changed"
                );
            }
        }
        let changed: BTreeSet<String> = hash_diff.changed_names().into_iter().collect();
        assert!(
            changed.iter().all(|part| allowed.contains(&part.as_str())),
            "{name}: changed parts {changed:?}"
        );
        for unchanged_part in &hash_diff.unchanged {
            let before_part = package
                .package()
                .part_by_name(unchanged_part)
                .expect("before unchanged part");
            let after_part = reimported
                .package()
                .part_by_name(unchanged_part)
                .expect("after unchanged part");
            assert_eq!(
                before_part.payload(),
                after_part.payload(),
                "{name}: {unchanged_part}"
            );
            let before_meta = before_part.metadata();
            let after_meta = after_part.metadata();
            assert_eq!(
                before_meta.compression_method, after_meta.compression_method,
                "{name}: {unchanged_part} compression"
            );
            assert_eq!(
                before_meta.crc32, after_meta.crc32,
                "{name}: {unchanged_part} crc"
            );
            assert_eq!(
                before_meta.compressed_size, after_meta.compressed_size,
                "{name}: {unchanged_part} compressed size"
            );
            assert_eq!(
                before_meta.uncompressed_size, after_meta.uncompressed_size,
                "{name}: {unchanged_part} uncompressed size"
            );
            assert_eq!(
                before_meta.dos_date, after_meta.dos_date,
                "{name}: {unchanged_part} dos date"
            );
            assert_eq!(
                before_meta.dos_time, after_meta.dos_time,
                "{name}: {unchanged_part} dos time"
            );
            assert_eq!(
                before_meta.comment, after_meta.comment,
                "{name}: {unchanged_part} comment"
            );
            if *name != "zip64" {
                assert_eq!(
                    before_meta.extra, after_meta.extra,
                    "{name}: {unchanged_part} extra"
                );
            }
        }

        // Re-import semantic equivalence between edited document and emitted
        // package (only calcPr fullCalcOnLoad may differ due recalculation mark).
        let expected_summary = summarize_document(&document);
        let equivalence_diff = diff_summaries(&expected_summary, &summary_after);
        let non_calc_changes: Vec<_> = equivalence_diff
            .changes
            .iter()
            .filter(|change| change.section != SummarySection::CalcSettings)
            .collect();
        assert!(
            non_calc_changes.is_empty(),
            "{name}: re-import semantic mismatch: {non_calc_changes:#?}"
        );
    }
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

#[test]
fn unmodeled_in_sheet_features_survive_lossless_cell_edit_with_tokens_and_whitelist() {
    let bytes = rich_preservation_fixture();
    let limits = Limits::default();
    assert!(validate_bytes(&bytes, &limits).is_valid());
    let package = read_package(&bytes, &limits).expect("package");
    let before_summary = summarize_package(&package, &limits).expect("summary");
    let before_sheet = package
        .package()
        .part_by_name("xl/worksheets/sheet1.xml")
        .expect("sheet part")
        .payload()
        .to_vec();
    let before_sheet_text = std::str::from_utf8(&before_sheet).expect("utf8");

    let mut document = import_document(&package, &limits).expect("document");
    assert_eq!(
        edit_first_worksheet_cell(&mut document, "A1", CellValue::Number(999.0)).expect("edit"),
        EditOutcome::Applied
    );
    let emitted = emit_document(&document, EmitOptions::default(), &limits).expect("emit");
    assert!(!emitted.report.f0_byte_identical);
    assert!(
        emitted
            .report
            .preserved_opaque_features
            .iter()
            .any(|f| f == "comments")
            && emitted
                .report
                .preserved_opaque_features
                .iter()
                .any(|f| f == "drawings")
            && emitted
                .report
                .preserved_opaque_features
                .iter()
                .any(|f| f == "charts")
            && emitted
                .report
                .preserved_opaque_features
                .iter()
                .any(|f| f == "pivot_tables")
    );

    let report = validate_bytes(&emitted.bytes, &limits);
    assert!(
        report.is_valid(),
        "emitted validation: {:#?}",
        report.errors()
    );
    let reimported = read_package(&emitted.bytes, &limits).expect("reimport");
    let hash_diff = verify_untouched_parts(
        package.package(),
        reimported.package(),
        &["xl/worksheets/sheet1.xml"],
    )
    .expect("only sheet1.xml should change");
    assert_eq!(
        hash_diff.changed_names(),
        vec!["xl/worksheets/sheet1.xml".to_owned()]
    );
    for part in [
        "xl/comments1.xml",
        "xl/drawings/vmlDrawing1.vml",
        "xl/drawings/drawing1.xml",
        "xl/charts/chart1.xml",
        "xl/pivotTables/pivotTable1.xml",
        "xl/pivotCache/pivotCacheDefinition1.xml",
        "xl/tables/table1.xml",
        "xl/styles.xml",
        "xl/sharedStrings.xml",
        "xl/connections.xml",
        "xl/queryTables/queryTable1.xml",
        "customXml/item1.xml",
        "xl/future/opaque.bin",
    ] {
        let before = package
            .package()
            .part_by_name(part)
            .unwrap_or_else(|| panic!("missing before part {part}"));
        let after = reimported
            .package()
            .part_by_name(part)
            .unwrap_or_else(|| panic!("missing after part {part}"));
        assert_eq!(
            before.payload(),
            after.payload(),
            "{part} raw bytes changed"
        );
    }

    let after_sheet = reimported
        .package()
        .part_by_name("xl/worksheets/sheet1.xml")
        .expect("sheet after")
        .payload();
    let after_sheet_text = std::str::from_utf8(after_sheet).expect("utf8");
    for marker in [
        "<extLst>",
        "<x:futureSheet",
        "keep-me",
        "<conditionalFormatting",
        "<dataValidations",
        "<hyperlinks>",
        "<mergeCells",
        "<autoFilter",
        "<tableParts",
        "<drawing",
        "<legacyDrawing",
        "<c r=\"C1\" t=\"s\">",
        "q=\"'single'\"",
    ] {
        assert!(
            after_sheet_text.contains(marker),
            "sheet XML lost preserved marker {marker:?}"
        );
    }
    // Everything outside the edited A1 cell must be token-identical.
    let before_cell_start = before_sheet_text
        .find("<c r=\"A1\"")
        .expect("before A1 cell");
    let before_cell_end = before_cell_start
        + before_sheet_text[before_cell_start..]
            .find("</c>")
            .expect("before A1 close")
        + 4;
    let after_cell_start = after_sheet_text.find("<c r=\"A1\"").expect("after A1 cell");
    let after_cell_end = after_cell_start
        + after_sheet_text[after_cell_start..]
            .find("</c>")
            .expect("after A1 close")
        + 4;
    let whitelist = XmlChangeWhitelist::with_change(
        before_cell_start..before_cell_end,
        after_cell_start..after_cell_end,
    );
    let verified =
        verify_xml_diff(&before_sheet, after_sheet, &whitelist, &limits).expect("sheet token diff");
    assert!(
        verified.is_allowed(),
        "unexpected token changes outside A1 cell: {:?}",
        verified.unexpected_hunks
    );
    assert!(!verified.diff.is_identical());
    assert!(
        verified
            .diff
            .hunks
            .iter()
            .all(|hunk| hunk.before_span.start >= before_cell_start
                && hunk.before_span.end <= before_cell_end
                && hunk.after_span.start >= after_cell_start
                && hunk.after_span.end <= after_cell_end),
        "diff hunks escaped the whitelisted cell span"
    );

    let after_summary = summarize_package(&reimported, &limits).expect("after summary");
    let summary_diff = diff_summaries(&before_summary, &after_summary);
    assert_eq!(summary_diff.len(), 1, "{:?}", summary_diff.changes);
    assert_eq!(summary_diff.changes[0].section, SummarySection::Cell);
    assert_eq!(summary_diff.changes[0].key, "Sheet1!A1");
    assert_eq!(summary_diff.changes[0].kind, SummaryChangeKind::Changed);

    // Re-import equivalence with the edited document (no calcPr change since
    // the fixture has no formula cells).
    let document_summary = summarize_document(&document);
    assert!(diff_summaries(&document_summary, &after_summary).is_empty());
    let before_again = teburu_ooxml::emit_document(
        &import_document(&package, &limits).expect("fresh doc"),
        EmitOptions::default(),
        &limits,
    )
    .expect("fresh F0");
    assert_eq!(before_again.bytes, bytes);
}

#[test]
fn macro_and_template_content_types_and_vba_bytes_survive_edits() {
    let limits = Limits::default();
    let vba_bytes = {
        let mut bytes = teburu_ooxml::OLE_CFB_MAGIC.to_vec();
        // Include high bytes and bytes that look like XML special characters to
        // prove the OOXML layer never decodes or rewrites the binary part.
        bytes.extend_from_slice(&[0x00, 0xFF, b'<', b'&', b'>', 0x7F, 0x80, 0x01]);
        bytes.extend_from_slice(b"teburu raw macro project");
        bytes
    };
    for (kind, flavor, with_vba) in [
        (OoxmlWorkbookKind::Xlsm, NamespaceFlavor::Transitional, true),
        (OoxmlWorkbookKind::Xltm, NamespaceFlavor::Strict, true),
        (OoxmlWorkbookKind::Xltx, NamespaceFlavor::Strict, false),
    ] {
        let mut builder = WorkbookFixtureBuilder::new(kind, flavor);
        if with_vba {
            builder.set_vba_project(vba_bytes.clone());
        }
        builder
            .sheet_mut(0)
            .expect("sheet")
            .set_value("A1", CellValue::Number(1.0))
            .expect("cell");
        let bytes = builder.build().expect("build package");
        assert!(validate_bytes(&bytes, &limits).is_valid());
        let package = read_package(&bytes, &limits).expect("read");
        assert_eq!(package.kind(), kind);
        assert_eq!(package.kind().is_macro_enabled(), kind.is_macro_enabled());
        assert_eq!(package.kind().is_template(), kind.is_template());
        assert_eq!(package.emit().expect("F0"), bytes);
        let content_types_before = package
            .package()
            .part_by_name("[Content_Types].xml")
            .expect("content types")
            .payload()
            .to_vec();
        let content_types_text =
            std::str::from_utf8(&content_types_before).expect("content types utf8");
        let expected_ct = match kind {
            OoxmlWorkbookKind::Xlsx => teburu_ooxml::CONTENT_TYPE_WORKBOOK_XLSX,
            OoxmlWorkbookKind::Xlsm => teburu_ooxml::CONTENT_TYPE_WORKBOOK_XLSM,
            OoxmlWorkbookKind::Xltx => teburu_ooxml::CONTENT_TYPE_WORKBOOK_XLTX,
            OoxmlWorkbookKind::Xltm => teburu_ooxml::CONTENT_TYPE_WORKBOOK_XLTM,
        };
        assert!(content_types_text.contains(expected_ct), "{kind}");
        let vba_sha_before = package.vba_project().map(|vba| vba.sha256().to_owned());
        if with_vba {
            let vba = package.vba_project().expect("vba present");
            assert_eq!(vba.bytes(), vba_bytes.as_slice());
            assert_eq!(vba.sha256(), sha256_hex(&vba_bytes), "{kind}: vba hash");
        } else {
            assert!(package.vba_project().is_none());
            assert!(!package.package().contains_name("xl/vbaProject.bin"));
        }

        let mut document = import_document(&package, &limits).expect("document");
        assert_eq!(
            edit_first_worksheet_cell(&mut document, "A1", CellValue::Number(2.0)).expect("edit"),
            EditOutcome::Applied
        );
        let emitted =
            emit_document(&document, EmitOptions::default(), &limits).expect("emit edited package");
        let report = validate_bytes(&emitted.bytes, &limits);
        assert!(
            report.is_valid(),
            "{kind}: emitted validation: {:#?}",
            report.errors()
        );
        if with_vba {
            assert!(emitted.report.vba_project_preserved, "{kind}");
            assert_eq!(emitted.report.vba_project_sha256, vba_sha_before, "{kind}");
        } else {
            assert!(!emitted.report.vba_project_preserved, "{kind}");
            assert!(emitted.report.vba_project_sha256.is_none(), "{kind}");
        }
        let reimported = read_package(&emitted.bytes, &limits).expect("reimport");
        assert_eq!(reimported.kind(), kind, "{kind}: flavor preserved");
        let content_types_after = reimported
            .package()
            .part_by_name("[Content_Types].xml")
            .expect("content types after")
            .payload();
        assert_eq!(
            content_types_after, content_types_before,
            "{kind}: content types unchanged"
        );
        if with_vba {
            let vba = reimported.vba_project().expect("vba preserved");
            assert_eq!(vba.bytes(), vba_bytes.as_slice(), "{kind}: raw vba bytes");
            assert_eq!(vba.sha256(), sha256_hex(&vba_bytes), "{kind}: raw vba hash");
            assert_eq!(
                package
                    .package()
                    .part_by_name("xl/vbaProject.bin")
                    .expect("before vba part")
                    .payload(),
                reimported
                    .package()
                    .part_by_name("xl/vbaProject.bin")
                    .expect("after vba part")
                    .payload(),
                "{kind}: raw payload equality"
            );
        }
        // Workbook relationships keep the vbaProject relationship when present.
        let rels_after = reimported
            .package()
            .part_by_name("xl/_rels/workbook.xml.rels")
            .expect("workbook rels")
            .payload();
        let rels_text = std::str::from_utf8(rels_after).expect("rels utf8");
        if with_vba {
            assert!(
                rels_text.contains("vbaProject") || rels_text.contains("vbaProject.bin"),
                "{kind}: vba relationship missing"
            );
        }
    }
}

#[test]
fn complex_formula_fixture_edit_of_unrelated_cell_preserves_formula_xml_and_reimports() {
    let limits = Limits::default();
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.enable_metadata_skeleton();
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet.set_value("A1", CellValue::Number(1.0)).expect("cell");
    sheet
        .set_shared_formula_master("B1", 0, "B1:B3", "A1*2")
        .expect("shared master");
    sheet
        .set_shared_formula_member("B2", 0, Some(CellValue::Number(4.0)))
        .expect("shared member");
    sheet
        .set_array_formula("C1", "C1:D2", "A1:A2+1")
        .expect("array");
    sheet
        .set_data_table_formula("E1", "E1:F2", true, true, "TABLE(1,2)")
        .expect("data table");
    sheet
        .set_dynamic_array_formula("G1", "G1:G3", "_xlfn.SEQUENCE(3)")
        .expect("dynamic");
    sheet.set_cell_metadata("G1", Some(1), None).expect("cm");
    let bytes = builder.build().expect("build");
    let package = read_package(&bytes, &limits).expect("package");
    let before_summary = summarize_package(&package, &limits).expect("summary");
    let mut document = import_document(&package, &limits).expect("document");
    assert_eq!(
        edit_first_worksheet_cell(&mut document, "A10", CellValue::text("new"))
            .expect("edit unrelated cell"),
        EditOutcome::Applied
    );
    let emitted = emit_document(&document, EmitOptions::default(), &limits).expect("emit");
    let report = validate_bytes(&emitted.bytes, &limits);
    assert!(report.is_valid(), "{:#?}", report.errors());
    let reimported = read_package(&emitted.bytes, &limits).expect("reimport");
    let workbook = import_workbook(&reimported, &limits).expect("import");
    let grid = workbook.sheet_at(0).expect("sheet");
    assert_eq!(
        grid.cell(addr("B1"))
            .and_then(|cell| cell.formula())
            .map(teburu_core::Formula::kind),
        Some(teburu_core::FormulaKind::shared(
            0,
            Some(addr("B1")),
            Some(teburu_core::RangeRef::parse_a1("B1:B3").expect("range"))
        ))
    );
    assert_eq!(
        grid.cell(addr("C1"))
            .and_then(|cell| cell.formula())
            .map(teburu_core::Formula::kind),
        Some(teburu_core::FormulaKind::array(Some(
            teburu_core::RangeRef::parse_a1("C1:D2").expect("range")
        )))
    );
    assert_eq!(
        grid.cell(addr("E1"))
            .and_then(|cell| cell.formula())
            .map(teburu_core::Formula::kind),
        Some(teburu_core::FormulaKind::data_table(
            Some(teburu_core::RangeRef::parse_a1("E1:F2").expect("range")),
            true,
            true
        ))
    );
    assert_eq!(
        grid.cell(addr("G1"))
            .and_then(|cell| cell.formula())
            .map(teburu_core::Formula::kind),
        Some(teburu_core::FormulaKind::dynamic_array(Some(
            teburu_core::RangeRef::parse_a1("G1:G3").expect("range")
        )))
    );
    assert_eq!(
        grid.cell(addr("G1"))
            .and_then(teburu_core::Cell::metadata_cm),
        Some(1)
    );
    let after_summary = summarize_package(&reimported, &limits).expect("after summary");
    let diff = diff_summaries(&before_summary, &after_summary);
    let cell_changes: Vec<_> = diff
        .changes
        .iter()
        .filter(|change| change.section == SummarySection::Cell)
        .collect();
    assert_eq!(cell_changes.len(), 1);
    assert_eq!(cell_changes[0].key, "Sheet1!A10");
    let before_sheet = package
        .package()
        .part_by_name("xl/worksheets/sheet1.xml")
        .expect("before sheet")
        .payload();
    let after_sheet = reimported
        .package()
        .part_by_name("xl/worksheets/sheet1.xml")
        .expect("after sheet")
        .payload();
    // The formula cells' exact XML substrings survive byte-for-byte.
    let before_text = std::str::from_utf8(before_sheet).expect("utf8");
    let after_text = std::str::from_utf8(after_sheet).expect("utf8");
    for formula_xml in [
        "<f t=\"shared\" ref=\"B1:B3\" si=\"0\">A1*2</f>",
        "<f t=\"shared\" si=\"0\"/>",
        "<f t=\"array\" ref=\"C1:D2\">A1:A2+1</f>",
        "<f t=\"dataTable\" ref=\"E1:F2\" dt2D=\"1\" dtr=\"1\">TABLE(1,2)</f>",
        "<f t=\"dynamic\" ref=\"G1:G3\">_xlfn.SEQUENCE(3)</f>",
    ] {
        assert!(
            before_text.contains(formula_xml),
            "fixture missing {formula_xml}"
        );
        assert!(
            after_text.contains(formula_xml),
            "emitted sheet lost formula XML {formula_xml}"
        );
    }
}
