//! Shared-string fixtures/tests, structural acceptance categories, re-import
//! idempotence across mutation modes, and seeded mutation fuzz tests
//! (M3-14..16, M8-16, M8-17, M8-19).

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

// ---------------------------------------------------------------------------
// Shared strings
// ---------------------------------------------------------------------------

#[test]
fn shared_strings_plain_rich_phonetic_fixture_import_and_raw_package_preservation() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let plain = builder.add_shared_string("plain value");
    let rich = builder.add_rich_shared_string(&[
        RichTextRun::bold("Bold"),
        RichTextRun::plain(" "),
        RichTextRun::italic("italic"),
    ]);
    let phonetic = builder.add_phonetic_shared_string("東京", "トウキョウ");
    let escaped = builder.add_shared_string("line1\nline2 & <tag>");
    builder.add_shared_string_fixture(SharedStringFixture::Plain(String::new()));
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet.set_shared_string("A1", plain).expect("A1");
    sheet.set_shared_string("A2", rich).expect("A2");
    sheet.set_shared_string("A3", phonetic).expect("A3");
    sheet.set_shared_string("A4", escaped).expect("A4");
    sheet.set_shared_string("A5", 4).expect("empty");
    sheet
        .set_inline_rich_string(
            "B1",
            &[
                RichTextRun::styled("in", true, false),
                RichTextRun::styled("line", false, true),
            ],
        )
        .expect("B1");
    let bytes = builder.build().expect("build");
    assert!(validate_bytes(&bytes, &Limits::default()).is_valid());
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let shared_raw = package
        .package()
        .part_by_name("xl/sharedStrings.xml")
        .expect("shared strings")
        .payload()
        .to_vec();
    let shared_text = std::str::from_utf8(&shared_raw).expect("utf8");
    assert!(shared_text.contains("<rPh"));
    assert!(shared_text.contains("トウキョウ"));
    assert!(shared_text.contains("<rPr><b/></rPr>"));
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    let sheet = workbook.sheet_at(0).expect("sheet");
    assert_eq!(
        sheet.cell(addr("A1")).and_then(|c| c.value()),
        Some(&CellValue::text("plain value"))
    );
    assert_eq!(
        sheet.cell(addr("A2")).and_then(|c| c.value()),
        Some(&CellValue::text("Bold italic"))
    );
    // Phonetic runs are ignored for resolved text but preserved raw in XML.
    assert_eq!(
        sheet.cell(addr("A3")).and_then(|c| c.value()),
        Some(&CellValue::text("東京"))
    );
    assert_eq!(
        sheet.cell(addr("A4")).and_then(|c| c.value()),
        Some(&CellValue::text("line1\nline2 & <tag>"))
    );
    assert_eq!(
        sheet.cell(addr("A5")).and_then(|c| c.value()),
        Some(&CellValue::text(""))
    );
    assert_eq!(
        sheet.cell(addr("B1")).and_then(|c| c.value()),
        Some(&CellValue::text("inline"))
    );

    // Editing an unrelated cell leaves sharedStrings.xml byte-identical.
    let mut doc = package.into_document(&Limits::default()).expect("doc");
    let sheet_id = sid(&doc, "Sheet1");
    doc.apply_edit(DocumentEdit::set_value(sheet_id, addr("Z10"), val(10.0)))
        .expect("edit");
    let emitted = emit_mode(&doc, CachedValueMode::PreserveCached);
    assert!(validate_bytes(&emitted, &Limits::default()).is_valid());
    let reimported = read_package(&emitted, &Limits::default()).expect("reimport");
    assert_eq!(
        reimported
            .package()
            .part_by_name("xl/sharedStrings.xml")
            .expect("shared after")
            .payload(),
        shared_raw.as_slice()
    );
}

#[test]
fn shared_strings_cells_edited_to_new_strings_use_inline_and_never_rewrite_dictionary() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let shared = builder.add_shared_string("old shared");
    builder
        .sheet_mut(0)
        .expect("sheet")
        .set_shared_string("A1", shared)
        .expect("A1");
    let bytes = builder.build().expect("build");
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let original_shared = package
        .package()
        .part_by_name("xl/sharedStrings.xml")
        .expect("shared")
        .payload()
        .to_vec();
    let mut doc = package.into_document(&Limits::default()).expect("doc");
    let sheet = sid(&doc, "Sheet1");
    doc.apply_edits([
        DocumentEdit::set_value(sheet.clone(), addr("A1"), CellValue::text("new & string")),
        DocumentEdit::set_value(sheet.clone(), addr("B1"), CellValue::text(" spaced ")),
        DocumentEdit::set_value(sheet.clone(), addr("C2"), CellValue::text("")),
    ])
    .expect("edits");
    let emitted = emit_mode(&doc, CachedValueMode::PreserveCached);
    assert!(validate_bytes(&emitted, &Limits::default()).is_valid());
    let reimported = read_package(&emitted, &Limits::default()).expect("reimport");
    assert_eq!(
        reimported
            .package()
            .part_by_name("xl/sharedStrings.xml")
            .expect("shared")
            .payload(),
        original_shared.as_slice()
    );
    let sheet_text = std::str::from_utf8(
        reimported
            .package()
            .part_by_name("xl/worksheets/sheet1.xml")
            .expect("sheet")
            .payload(),
    )
    .expect("utf8");
    assert!(
        sheet_text.contains(r#"t="inlineStr"><is><t>new &amp; string</t></is>"#),
        "{sheet_text}"
    );
    assert!(
        sheet_text.contains(r#"<t xml:space="preserve"> spaced </t>"#),
        "{sheet_text}"
    );
    let imported = import_workbook(&reimported, &Limits::default()).expect("import");
    let grid = imported.sheet_at(0).expect("sheet");
    assert_eq!(
        grid.cell(addr("A1")).and_then(|c| c.value()),
        Some(&CellValue::text("new & string"))
    );
    assert_eq!(
        grid.cell(addr("B1")).and_then(|c| c.value()),
        Some(&CellValue::text(" spaced "))
    );
    assert_eq!(
        grid.cell(addr("C2")).and_then(|c| c.value()),
        Some(&CellValue::text(""))
    );
}

#[test]
fn shared_strings_fixture_rich_runs_preserved_when_editing_other_cells_in_all_modes() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let rich = builder.add_rich_shared_string(&[
        RichTextRun::bold("Bold"),
        RichTextRun::plain(" "),
        RichTextRun::italic("Italic"),
    ]);
    builder
        .sheet_mut(0)
        .expect("sheet")
        .set_shared_string("A1", rich)
        .expect("A1");
    let bytes = builder.build().expect("build");
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let shared_before = package
        .package()
        .part_by_name("xl/sharedStrings.xml")
        .expect("shared")
        .payload()
        .to_vec();
    for mode in [
        CachedValueMode::PreserveCached,
        CachedValueMode::MarkRecalc,
        CachedValueMode::WriteComputed,
    ] {
        let mut doc = package
            .clone()
            .into_document(&Limits::default())
            .expect("doc");
        let sheet = sid(&doc, "Sheet1");
        doc.apply_edit(DocumentEdit::set_value(
            sheet,
            addr("B2"),
            CellValue::text("new"),
        ))
        .expect("edit");
        let emitted = emit_mode(&doc, mode);
        assert!(validate_bytes(&emitted, &Limits::default()).is_valid());
        let reimported = read_package(&emitted, &Limits::default()).expect("reimport");
        assert_eq!(
            reimported
                .package()
                .part_by_name("xl/sharedStrings.xml")
                .expect("shared")
                .payload(),
            shared_before.as_slice(),
            "{mode}"
        );
    }
}

#[test]
fn shared_strings_out_of_range_and_malformed_remain_typed_with_fixture_builder() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let index = builder.add_shared_string("only");
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet.set_shared_string("A1", index).expect("valid");
    let bytes = builder.build().expect("build");
    assert!(validate_bytes(&bytes, &Limits::default()).is_valid());
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let imported = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(
        imported
            .sheet_at(0)
            .and_then(|s| s.cell(addr("A1")))
            .and_then(|c| c.value()),
        Some(&CellValue::text("only"))
    );
    let mut bad =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let index = bad.add_shared_string("only");
    let sheet = bad.sheet_mut(0).expect("sheet");
    sheet.set_shared_string("A1", index).expect("valid");
    sheet
        .set_shared_string("A2", 99)
        .expect("builder stores index");
    let error = bad.build().expect_err("out of range index fails build");
    assert!(matches!(error, OoxmlError::InvalidSharedStrings { .. }));
}

// ---------------------------------------------------------------------------
// Structural acceptance categories and re-import idempotence
// ---------------------------------------------------------------------------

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

#[test]
fn reimport_idempotence_matrix_plain_value_formula_clear_and_all_cached_modes() {
    for (name, bytes, _) in category_fixtures() {
        if name != "plain" {
            continue;
        }
        for mode in [
            CachedValueMode::PreserveCached,
            CachedValueMode::MarkRecalc,
            CachedValueMode::WriteComputed,
        ] {
            let mut doc = import_document(
                &read_package(&bytes, &Limits::default()).expect("pkg"),
                &Limits::default(),
            )
            .expect("doc");
            let sheet = sid(&doc, "Sheet1");
            doc.apply_edits([
                DocumentEdit::set_value(sheet.clone(), addr("C1"), val(12.5)),
                DocumentEdit::set_formula(
                    sheet.clone(),
                    addr("C2"),
                    Formula::normal("=SUM(A1:A2)").with_cached_value(val(3.0)),
                ),
                DocumentEdit::set_formula(sheet.clone(), addr("C3"), Formula::normal("=A1*2")),
                DocumentEdit::clear(sheet.clone(), addr("A2")),
            ])
            .expect("edits");
            assert_reimport_equivalence_and_f0(&mut doc, name, mode);
        }
    }
}

#[test]
fn reimport_idempotence_matrix_all_categories_unrelated_edit_and_modes() {
    for (name, bytes, _) in category_fixtures() {
        let package = read_package(&bytes, &Limits::default()).expect("package");
        for mode in [
            CachedValueMode::PreserveCached,
            CachedValueMode::MarkRecalc,
            CachedValueMode::WriteComputed,
        ] {
            let mut doc = package
                .clone()
                .into_document(&Limits::default())
                .expect("doc");
            let sheet = sid(&doc, "Sheet1");
            doc.apply_edit(DocumentEdit::set_value(
                sheet,
                addr("AA50"),
                CellValue::text(format!("{name}-{mode}")),
            ))
            .expect("edit");
            assert_reimport_equivalence_and_f0(&mut doc, name, mode);
        }
    }
}

#[test]
fn reimport_idempotence_shared_formula_member_conversion() {
    let bytes = category_fixtures()
        .into_iter()
        .find(|(name, _, _)| *name == "shared-formulas")
        .expect("fixture")
        .1;
    let mut doc = import_document(
        &read_package(&bytes, &Limits::default()).expect("pkg"),
        &Limits::default(),
    )
    .expect("doc");
    let sheet = sid(&doc, "Sheet1");
    teburu_ooxml::convert_shared_formula_member(&mut doc, &sheet, addr("B2"), &Limits::default())
        .expect("convert");
    assert_reimport_equivalence_and_f0(
        &mut doc,
        "shared-formulas",
        CachedValueMode::PreserveCached,
    );
    assert_reimport_equivalence_and_f0(&mut doc, "shared-formulas", CachedValueMode::MarkRecalc);
}

#[test]
fn reimport_idempotence_dynamic_spill_anchor_edit() {
    let bytes = category_fixtures()
        .into_iter()
        .find(|(name, _, _)| *name == "dynamic-spills")
        .expect("fixture")
        .1;
    let mut doc = import_document(
        &read_package(&bytes, &Limits::default()).expect("pkg"),
        &Limits::default(),
    )
    .expect("doc");
    let sheet = sid(&doc, "Sheet1");
    let error = doc
        .apply_edit(DocumentEdit::set_value(
            sheet.clone(),
            addr("D2"),
            val(99.0),
        ))
        .expect_err("spill child refused");
    assert!(matches!(error, DocumentError::SpillOwnedCell { .. }));
    doc.apply_spill_anchor_edit(&sheet, addr("D1"), CellEdit::SetValue(val(8.0)))
        .expect("anchor edit");
    assert_reimport_equivalence_and_f0(&mut doc, "dynamic", CachedValueMode::PreserveCached);
    assert_reimport_equivalence_and_f0(&mut doc, "dynamic", CachedValueMode::MarkRecalc);
}

#[test]
fn structural_acceptance_untouched_parts_and_tokens_preserved_for_all_categories() {
    for (name, bytes, _) in category_fixtures() {
        let limits = Limits::default();
        assert!(
            validate_bytes(&bytes, &limits).is_valid(),
            "{name}: source fixture valid"
        );
        let package = read_package(&bytes, &limits).expect("package");
        let mut doc = package.clone().into_document(&limits).expect("doc");
        let sheet = sid(&doc, "Sheet1");
        doc.apply_edit(DocumentEdit::set_value(
            sheet,
            addr("AB99"),
            CellValue::text("acceptance"),
        ))
        .expect("edit");
        let emitted = emit_document(&doc, EmitOptions::default(), &limits).expect("emit");
        assert!(validate_bytes(&emitted.bytes, &limits).is_valid(), "{name}");
        let reimported = read_package(&emitted.bytes, &limits).expect("reimport");
        // Only worksheet/workbook/calc-chain/content-types/relationships plus
        // calculated metadata parts may change; untouched parts stay identical.
        let hash_diff = diff_package_parts(package.package(), reimported.package());
        for part_name in hash_diff.changed_names() {
            let allowed = part_name.starts_with("xl/worksheets/")
                || part_name == "xl/workbook.xml"
                || part_name == "xl/calcChain.xml"
                || part_name == "[Content_Types].xml"
                || part_name == "xl/_rels/workbook.xml.rels"
                || part_name == "xl/metadata.xml";
            assert!(allowed, "{name}: unexpected modified part {part_name:?}");
        }
        // Tokenization remains lossless for edited and untouched XML parts.
        for part in package.package().parts() {
            if !part.name().as_str().ends_with(".xml") {
                continue;
            }
            let Some(after) = reimported.package().part_by_name(part.name().as_str()) else {
                continue;
            };
            let Ok(tokens) = tokenize_xml(after.payload()) else {
                continue;
            };
            let reconstructed: String = tokens.iter().map(|token| token.text.as_str()).collect();
            assert_eq!(
                reconstructed.as_bytes(),
                after.payload(),
                "{name}: lossless tokenization {}",
                part.name()
            );
        }
        // Untouched parts helper agrees with the allowed change set.
        let allowed_names: BTreeSet<String> = hash_diff.changed_names().into_iter().collect();
        let allowed_refs: Vec<&str> = allowed_names.iter().map(String::as_str).collect();
        let _ = verify_untouched_parts(package.package(), reimported.package(), &allowed_refs)
            .unwrap_or_else(|diff| {
                panic!(
                    "{name}: unexpected untouched part changes: {:?}",
                    diff.unexpected_changes(&allowed_refs)
                )
            });
    }
}

#[test]
fn structural_acceptance_tables_names_strict_and_extension_categories_preserve_raw_parts() {
    let fixtures = category_fixtures();
    let limits = Limits::default();
    for name in [
        "tables-names",
        "strict-ooxml",
        "charts-pivots-comments-extlst",
        "unknown-extensions",
    ] {
        let bytes = fixtures
            .iter()
            .find(|(fixture_name, _, _)| *fixture_name == name)
            .expect("fixture")
            .1
            .clone();
        let package = read_package(&bytes, &limits).expect("package");
        let mut doc = package.clone().into_document(&limits).expect("doc");
        let sheet = sid(&doc, "Sheet1");
        doc.apply_edit(DocumentEdit::set_value(sheet, addr("AC101"), val(123.0)))
            .expect("edit");
        let emitted = emit_document(&doc, EmitOptions::default(), &limits).expect("emit");
        let reimported = read_package(&emitted.bytes, &limits).expect("reimport");
        let preserved_parts: Vec<String> = package
            .package()
            .parts()
            .iter()
            .filter(|part| {
                let pname = part.name().as_str();
                !pname.starts_with("xl/worksheets/")
                    && pname != "xl/workbook.xml"
                    && pname != "xl/calcChain.xml"
                    && pname != "[Content_Types].xml"
                    && pname != "xl/_rels/workbook.xml.rels"
                    && pname != "xl/metadata.xml"
                    && pname != "xl/calcChain.xml"
            })
            .map(|part| part.name().to_string())
            .collect();
        let allowed: Vec<&str> = vec![
            "xl/worksheets/sheet1.xml",
            "xl/workbook.xml",
            "xl/calcChain.xml",
            "[Content_Types].xml",
            "xl/_rels/workbook.xml.rels",
            "xl/metadata.xml",
        ];
        let diff = verify_untouched_parts(package.package(), reimported.package(), &allowed)
            .unwrap_or_else(|diff| {
                panic!(
                    "{name}: unexpected changes {:?}",
                    diff.unexpected_changes(&allowed)
                )
            });
        for part in preserved_parts {
            assert!(
                !diff.changed_names().contains(&part),
                "{name}: preserved part {part} changed"
            );
            let before = package.package().part_by_name(&part).expect("before");
            let after = reimported.package().part_by_name(&part).expect("after");
            assert_eq!(before.payload(), after.payload(), "{name}: {part}");
        }
    }
}

#[test]
fn structural_acceptance_comments_extlst_and_unknown_markup_tokens_survive_edit() {
    let bytes = category_fixtures()
        .into_iter()
        .find(|(name, _, _)| *name == "charts-pivots-comments-extlst")
        .expect("fixture")
        .1;
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let original_sheet = package
        .package()
        .part_by_name("xl/worksheets/sheet1.xml")
        .expect("sheet")
        .payload()
        .to_vec();
    let mut doc = package
        .clone()
        .into_document(&Limits::default())
        .expect("doc");
    let sheet = sid(&doc, "Sheet1");
    doc.apply_edit(DocumentEdit::set_value(sheet, addr("A1"), val(55.0)))
        .expect("edit");
    let emitted = emit_document(&doc, EmitOptions::default(), &Limits::default()).expect("emit");
    let reimported = read_package(&emitted.bytes, &Limits::default()).expect("reimport");
    let after_sheet = reimported
        .package()
        .part_by_name("xl/worksheets/sheet1.xml")
        .expect("sheet")
        .payload();
    let before_text = std::str::from_utf8(&original_sheet).expect("utf8");
    let after_text = std::str::from_utf8(after_sheet).expect("utf8");
    for marker in [
        "<extLst>",
        "<x:keep xmlns:x=\"urn:teburu:ext\">token</x:keep>",
        "<drawing",
        "<legacyDrawing",
        "<pivot",
    ] {
        if before_text.contains(marker) || marker.starts_with("<x:keep") {
            assert!(
                after_text.contains(marker),
                "lost marker {marker}: {after_text}"
            );
        }
    }
    assert!(after_text.contains("token"));
    // Everything before A1's cell span must be byte-identical.
    let before_a1 = before_text.find("<c r=\"A1\"").expect("before A1");
    let after_a1 = after_text.find("<c r=\"A1\"").expect("after A1");
    assert_eq!(
        &before_text[..before_a1.min(after_a1)],
        &after_text[..before_a1.min(after_a1)]
    );
}

#[test]
fn structural_acceptance_transaction_and_overlay_matrix_on_synthetic_categories() {
    for (name, bytes, _) in category_fixtures() {
        let package = read_package(&bytes, &Limits::default()).expect("package");
        let mut doc = package
            .clone()
            .into_document(&Limits::default())
            .expect("doc");
        let sheet = sid(&doc, "Sheet1");
        let mut tx = doc.begin_transaction();
        tx.set_value(&sheet, addr("AD200"), val(4.5))
            .set_computed_result(&sheet, addr("AE200"), val(9.0));
        let outcome = tx.commit().expect("transaction");
        assert_eq!(outcome.applied, 1, "{name}");
        assert_eq!(outcome.overlays_changed, 1, "{name}");
        let emitted =
            emit_document(&doc, EmitOptions::default(), &Limits::default()).expect("emit");
        assert!(
            validate_bytes(&emitted.bytes, &Limits::default()).is_valid(),
            "{name}"
        );
        // Overlay only document emits original bytes F0.
        let mut overlay_only = package
            .clone()
            .into_document(&Limits::default())
            .expect("doc");
        let sheet2 = sid(&overlay_only, "Sheet1");
        overlay_only
            .set_overlay(&sheet2, addr("AD200"), val(1.0), OverlayKind::RuntimeInput)
            .expect("overlay");
        assert_eq!(
            emit_mode(&overlay_only, CachedValueMode::PreserveCached),
            bytes,
            "{name}"
        );
    }
}

// ---------------------------------------------------------------------------
// Seeded property/fuzz mutation tests and wild-corpus smoke
// ---------------------------------------------------------------------------

#[test]
fn seeded_fuzz_transactional_mutations_validate_reimport_or_fail_typed() {
    let bytes = simple_workbook();
    let limits = Limits::default();
    let package = read_package(&bytes, &limits).expect("package");
    let mut state = 0xDEAD_BEEFu64;
    let mut next = || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        state
    };
    let sheet = "Sheet1";
    for iteration in 0..40 {
        let mut doc = package.clone().into_document(&limits).expect("doc");
        let sheet_id = sid(&doc, sheet);
        let before = doc.clone();
        let count = (next() % 5 + 1) as usize;
        let mut tx = doc.begin_transaction();
        for _ in 0..count {
            let row = ((next() % 40) + 1) as u32;
            let col = ((next() % 12) + 1) as u32;
            let target = CellAddr::new(row, col).expect("addr");
            match next() % 7 {
                0 => {
                    tx.set_value(&sheet_id, target, val((next() % 1000) as f64 / 3.0));
                }
                1 => {
                    let formula = format!("={}+{}*{}", target.to_a1(), next() % 9, next() % 5);
                    // Avoid self-reference for deterministic emission; parser
                    // accepts self refs, but keep formulas simple.
                    let formula = if formula.contains(&format!("={}", target.to_a1())) {
                        format!("={}+{}", next() % 7, next() % 4)
                    } else {
                        formula
                    };
                    tx.set_formula(&sheet_id, target, Formula::normal(formula));
                }
                2 => {
                    tx.clear(&sheet_id, target);
                }
                3 => {
                    tx.set_formula(
                        &sheet_id,
                        target,
                        Formula::normal("=XLOOKUP(A1,A1:A2,A1:A2)"),
                    );
                }
                4 => {
                    tx.set_computed_result(&sheet_id, target, CellValue::text("overlay"));
                }
                5 => {
                    tx.set_cached_value(&sheet_id, target, Some(val(3.0)));
                }
                _ => {
                    // Invalid operation triggers atomic rollback.
                    tx.set_value(&SheetId::derive(&[b"missing-sheet"]), target, val(1.0));
                }
            }
        }
        match tx.commit() {
            Ok(outcome) => {
                assert_eq!(outcome.revision, doc.revision(), "iteration {iteration}");
                let emitted = emit_document(&doc, EmitOptions::default(), &limits)
                    .unwrap_or_else(|error| panic!("iteration {iteration}: emit {error}"));
                let validation = validate_bytes(&emitted.bytes, &limits);
                assert!(
                    validation.is_valid(),
                    "iteration {iteration}: invalid emitted bytes: {:#?}",
                    validation.errors()
                );
                let reimported = read_package(&emitted.bytes, &limits).expect("reimport");
                assert!(
                    import_workbook(&reimported, &limits).is_ok(),
                    "iteration {iteration}: reimport"
                );
                assert_eq!(
                    emit_document(
                        &reimported.into_document(&limits).expect("doc"),
                        EmitOptions::default(),
                        &limits
                    )
                    .expect("reemit")
                    .bytes,
                    emitted.bytes,
                    "iteration {iteration}: F0 idempotence"
                );
            }
            Err(_) => {
                assert_eq!(
                    doc, before,
                    "iteration {iteration}: failed tx must roll back"
                );
                assert_eq!(
                    emit_document(&doc, EmitOptions::default(), &limits)
                        .expect("F0")
                        .bytes,
                    bytes,
                    "iteration {iteration}: archive untouched"
                );
            }
        }
    }
}

#[test]
fn seeded_fuzz_invalid_and_unsupported_operations_never_mutate_archive() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet.set_value("A1", val(1.0)).expect("A1");
    sheet
        .set_dynamic_array_formula("B1", "B1:B3", "_xlfn.SEQUENCE(3)")
        .expect("dynamic");
    sheet.set_value("B2", val(2.0)).expect("B2");
    sheet
        .set_shared_formula_master("C1", 0, "C1:C2", "A1*2")
        .expect("master");
    sheet
        .set_shared_formula_member("C2", 0, Some(val(4.0)))
        .expect("member");
    let bytes = builder.build().expect("build");
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let mut doc = package.into_document(&Limits::default()).expect("doc");
    let sheet_id = sid(&doc, "Sheet1");
    let valid_emitted = emit_document(&doc, EmitOptions::default(), &Limits::default())
        .expect("F0")
        .bytes;
    assert_eq!(valid_emitted, bytes);

    let invalid_ops = vec![
        DocumentEdit::set_value(SheetId::derive(&[b"missing"]), addr("A1"), val(2.0)),
        DocumentEdit::set_value(sheet_id.clone(), addr("B2"), val(9.0)),
        DocumentEdit::set_value(sheet_id.clone(), addr("B3"), val(9.0)),
        DocumentEdit::set_value(sheet_id.clone(), addr("B1"), val(9.0)),
        DocumentEdit::set_formula(sheet_id.clone(), addr("C1"), Formula::normal("1+1")),
        DocumentEdit::set_value(sheet_id.clone(), addr("C2"), val(9.0)),
        DocumentEdit::set_formula(sheet_id.clone(), addr("C2"), Formula::normal("1+1")),
        DocumentEdit::set_formula(sheet_id.clone(), addr("A2"), Formula::normal("=SUM(")),
        DocumentEdit::set_formula(
            sheet_id.clone(),
            addr("A3"),
            Formula::new("1+1", FormulaKind::array(None)),
        ),
    ];
    for (index, edit) in invalid_ops.into_iter().enumerate() {
        let before = doc.clone();
        let result = doc.apply_edit(edit.clone());
        if index == 7 {
            // Syntactically invalid formula passes core basic validation and
            // fails closed at emission before producing bytes.
            assert!(result.is_ok(), "core basic validation for index 7");
            let error = emit_document(&doc, EmitOptions::default(), &Limits::default())
                .expect_err("invalid formula emit");
            assert!(matches!(error, OoxmlError::InvalidFormula { .. }));
            // Restore via revert edit.
            doc = before.clone();
        } else {
            assert!(result.is_err(), "index {index}: expected typed failure");
            assert_eq!(doc, before, "index {index}: exact state untouched");
        }
        assert_eq!(
            emit_document(&doc, EmitOptions::default(), &Limits::default())
                .expect("F0 unchanged")
                .bytes,
            bytes,
            "index {index}: archive untouched"
        );
    }
    // Structural changes always fail typed and leave state untouched.
    let before = doc.clone();
    assert!(matches!(
        doc.apply_structural_change(teburu_core::StructuralChange::InsertRows {
            sheet: sheet_id,
            at_row: 1,
            count: 1,
        }),
        Err(DocumentError::UnsupportedStructuralChange { .. })
    ));
    assert_eq!(doc, before);
}

#[test]
fn seeded_wild_corpus_mutations_are_bounded_typed_and_never_panic() {
    let limits = Limits::default();
    let paths = [
        "opencalc/minimal.xlsx",
        "poi/StructuredReferences.xlsx",
        "poi/SampleSS.strict.xlsx",
        "calamine/shared_formulas.xlsx",
        "calamine/rich_text_shared_strings.xlsx",
        "calamine/vba.xlsm",
        "poi/WithDrawing.xlsx",
        "poi/ExcelPivotTableSample.xlsx",
        "wolfxl/pivot_cf_table.xlsx",
        "excelize/SharedStrings.xlsx",
    ];
    let mut state = 0x5EED_C0DEu64;
    let mut next = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        state
    };
    let mut checked = 0usize;
    for path in paths {
        let Some(bytes) = read_wild(path) else {
            continue;
        };
        let package = match read_package(&bytes, &limits) {
            Ok(package) => package,
            Err(error) => {
                assert!(!error.to_string().is_empty());
                continue;
            }
        };
        // Wild macros are never executed or rewritten here (parse-only).
        let mut doc = match package.clone().into_document(&limits) {
            Ok(doc) => doc,
            Err(_) => continue,
        };
        let baseline_bytes = emit_document(&doc, EmitOptions::default(), &limits)
            .expect("wild F0")
            .bytes;
        assert_eq!(baseline_bytes, bytes, "{path}: F0");
        if doc.fidelity().blocks_edits() {
            continue;
        }
        let Some(sheet) = doc
            .workbook()
            .sheets()
            .iter()
            .find(|sheet| sheet.kind() == teburu_core::SheetKind::Worksheet)
            .map(|sheet| sheet.id().clone())
        else {
            continue;
        };
        for _ in 0..4 {
            let row = ((next() % 80) + 1) as u32;
            let col = ((next() % 20) + 1) as u32;
            let target = CellAddr::new(row, col).expect("addr");
            let before = doc.clone();
            let result: Result<(), DocumentError> = match next() % 4 {
                0 => doc
                    .apply_edit(DocumentEdit::set_value(
                        sheet.clone(),
                        target,
                        val((next() % 100) as f64),
                    ))
                    .map(|_| ()),
                1 => doc
                    .apply_formula_text(&sheet, target, &format!("={}+1", (next() % 100) as u32))
                    .map(|_| ()),
                2 => doc
                    .apply_edit(DocumentEdit::clear(sheet.clone(), target))
                    .map(|_| ()),
                _ => doc
                    .apply_spill_anchor_edit(&sheet, target, CellEdit::Clear)
                    .map(|_| ()),
            };
            match result {
                Ok(_) => {
                    if let Ok(emitted) = emit_document(&doc, EmitOptions::default(), &limits) {
                        let report = validate_bytes(&emitted.bytes, &limits);
                        assert!(
                            report.is_valid(),
                            "{path}: emitted failed validator: {:#?}",
                            report.errors()
                        );
                        let reimported =
                            read_package(&emitted.bytes, &limits).expect("reimport wild");
                        assert_eq!(
                            reimported.emit().expect("F0 reimported"),
                            emitted.bytes,
                            "{path}"
                        );
                        checked += 1;
                    } else {
                        // Emission may fail closed for unprovable layouts; the
                        // document must remain usable/valid.
                        assert_eq!(doc.workbook().validate(), Ok(()));
                    }
                }
                Err(error) => {
                    // Failed mutation is typed and leaves state untouched.
                    assert!(!error.to_string().is_empty());
                    assert_eq!(doc, before, "{path}: failed edit mutated document");
                }
            }
        }
        // Macro-enabled wild fixtures preserve VBA bytes when present.
        if let Some(vba) = package.vba_project() {
            assert_eq!(
                doc.package().vba_project_bytes(),
                Some(vba.bytes()),
                "{path}: VBA untouched"
            );
            assert_eq!(
                sha256_hex(vba.bytes()),
                vba.metadata().sha256,
                "{path}: VBA hash stable"
            );
        }
    }
    assert!(
        checked > 0,
        "expected at least one wild seeded mutation to validate"
    );
}

#[test]
fn emit_report_changed_parts_and_cells_are_deterministically_sorted() {
    let bytes = simple_workbook();
    let mut doc = import_document(
        &read_package(&bytes, &Limits::default()).expect("pkg"),
        &Limits::default(),
    )
    .expect("doc");
    let sheet = sid(&doc, "Sheet1");
    let mut tx = doc.begin_transaction();
    tx.set_value(&sheet, addr("Z1"), val(1.0))
        .set_value(&sheet, addr("A5"), val(2.0))
        .set_formula(&sheet, addr("C1"), Formula::normal("=A1+1"));
    tx.commit().expect("commit");
    let emitted = emit_document(&doc, EmitOptions::default(), &Limits::default()).expect("emit");
    let part_names: Vec<&str> = emitted
        .report
        .modified_parts
        .iter()
        .map(|part| part.part.as_str())
        .collect();
    let mut sorted_parts = part_names.clone();
    sorted_parts.sort_unstable();
    assert_eq!(part_names, sorted_parts);
    let cell_keys: Vec<(u32, u32, String)> = emitted
        .report
        .changed_cells
        .iter()
        .map(|cell| (cell.addr.row(), cell.addr.col(), cell.sheet_name.clone()))
        .collect();
    let mut sorted_cells = cell_keys.clone();
    sorted_cells.sort();
    assert_eq!(cell_keys, sorted_cells);
    assert_eq!(emitted.report.changed_cells.len(), 3);
    assert!(emitted.report.calc_metadata_updated || emitted.report.recalc_marked);
    assert!(!emitted.report.excel_acceptance_verified);
}

#[test]
fn repeated_emit_and_reimport_is_byte_stable_across_all_mutation_modes() {
    let bytes = simple_workbook();
    let package = read_package(&bytes, &Limits::default()).expect("package");
    for mode in [
        CachedValueMode::PreserveCached,
        CachedValueMode::MarkRecalc,
        CachedValueMode::WriteComputed,
    ] {
        let mut doc = package
            .clone()
            .into_document(&Limits::default())
            .expect("doc");
        let sheet = sid(&doc, "Sheet1");
        doc.apply_edits([
            DocumentEdit::set_formula(
                sheet.clone(),
                addr("C1"),
                Formula::normal("=A1+A2").with_cached_value(val(3.0)),
            ),
            DocumentEdit::set_value(sheet.clone(), addr("D1"), CellValue::text("stable")),
        ])
        .expect("edits");
        let first = emit_mode(&doc, mode);
        let second = emit_mode(&doc, mode);
        assert_eq!(first, second, "{mode}: deterministic emit");
        let doc2 = read_package(&first, &Limits::default())
            .expect("reimport")
            .into_document(&Limits::default())
            .expect("doc2");
        assert_eq!(
            emit_mode(&doc2, CachedValueMode::PreserveCached),
            first,
            "{mode}"
        );
    }
}

#[test]
fn shared_formula_import_member_before_master_fixture_and_conversion() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet.set_value("A1", val(1.0)).expect("A1");
    sheet.set_value("A2", val(2.0)).expect("A2");
    sheet
        .set_shared_formula_master("B2", 0, "B1:B2", "A2*2")
        .expect("master");
    sheet
        .set_shared_formula_member("B1", 0, Some(val(0.0)))
        .expect("member");
    let bytes = builder.build().expect("build");
    let mut doc = import_document(
        &read_package(&bytes, &Limits::default()).expect("pkg"),
        &Limits::default(),
    )
    .expect("doc");
    let sheet_id = sid(&doc, "Sheet1");
    let range = RangeRef::parse_a1("B1:B2").expect("range");
    for target in ["B1", "B2"] {
        assert_eq!(
            doc.cell(&sheet_id, addr(target))
                .and_then(|c| c.formula())
                .map(Formula::kind),
            Some(FormulaKind::shared(0, Some(addr("B2")), Some(range)))
        );
    }
    // B1 is above the master -> relative reference A2 shifts to A1.
    let expanded =
        teburu_ooxml::expand_shared_formula_member(&doc, &sheet_id, addr("B1"), &Limits::default())
            .expect("expand");
    assert_eq!(expanded.raw_text(), "A1*2");
    teburu_ooxml::convert_shared_formula_member(
        &mut doc,
        &sheet_id,
        addr("B1"),
        &Limits::default(),
    )
    .expect("convert");
    assert_reimport_equivalence_and_f0(
        &mut doc,
        "shared-before-master",
        CachedValueMode::MarkRecalc,
    );
}

#[test]
fn cached_date_and_error_values_survive_write_computed_roundtrip() {
    let bytes = simple_workbook();
    let mut doc = import_document(
        &read_package(&bytes, &Limits::default()).expect("pkg"),
        &Limits::default(),
    )
    .expect("doc");
    let sheet = sid(&doc, "Sheet1");
    doc.apply_edits([
        DocumentEdit::set_formula(
            sheet.clone(),
            addr("C1"),
            Formula::normal("=DATE(2024,2,29)").with_cached_value(val(45_351.5)),
        ),
        DocumentEdit::set_formula(
            sheet.clone(),
            addr("C2"),
            Formula::normal("=1/0")
                .with_cached_value(CellValue::error(teburu_core::ExcelError::Div0)),
        ),
    ])
    .expect("edits");
    let emitted = emit_document(
        &doc,
        EmitOptions {
            cached_values: CachedValueMode::WriteComputed,
        },
        &Limits::default(),
    )
    .expect("emit");
    assert!(validate_bytes(&emitted.bytes, &Limits::default()).is_valid());
    let reimported = import_document(
        &read_package(&emitted.bytes, &Limits::default()).expect("pkg"),
        &Limits::default(),
    )
    .expect("doc");
    let sheet2 = sid(&reimported, "Sheet1");
    assert_eq!(
        reimported
            .cell(&sheet2, addr("C1"))
            .and_then(|c| c.cached_value()),
        Some(&val(45_351.5))
    );
    assert_eq!(
        reimported
            .cell(&sheet2, addr("C2"))
            .and_then(|c| c.cached_value()),
        Some(&CellValue::error(teburu_core::ExcelError::Div0))
    );
    assert_eq!(
        teburu_core::sha256_hex(&emitted.bytes),
        emitted.report.output_sha256
    );
}

#[test]
fn wild_macro_fixture_stays_parse_only_and_bytes_preserved_after_edit() {
    let Some(bytes) = read_wild("calamine/vba.xlsm") else {
        return;
    };
    let limits = Limits::default();
    let package = read_package(&bytes, &limits).expect("wild vba package");
    let Some(vba) = package.vba_project() else {
        return;
    };
    assert!(vba.metadata().cfb_container);
    let vba_before = vba.bytes().to_vec();
    let mut doc = package.clone().into_document(&limits).expect("doc");
    assert!(!doc.fidelity().blocks_edits());
    let sheet = doc
        .workbook()
        .sheets()
        .iter()
        .find(|sheet| sheet.kind() == teburu_core::SheetKind::Worksheet)
        .expect("sheet")
        .id()
        .clone();
    let _ = doc.apply_edit(DocumentEdit::set_value(
        sheet,
        addr("AA200"),
        CellValue::text("parse-only-edit"),
    ));
    if doc.has_committed_edits()
        && let Ok(emitted) = emit_document(&doc, EmitOptions::default(), &limits)
    {
        let reimported = read_package(&emitted.bytes, &limits).expect("reimport");
        assert_eq!(
            reimported.package().vba_project_bytes(),
            Some(vba_before.as_slice())
        );
    }
    // Never modify raw VBA bytes.
    assert_eq!(package.vba_project_bytes(), Some(vba_before.as_slice()));
}
