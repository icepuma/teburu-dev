//! Transactional mutation integration, shared-formula conversion, dynamic
//! spills, formula emission/normalization, metadata inspection, cached-result
//! modes, VBA exposure, and guardrail tests (M3-14..16/22/25, M8-01..11).

use teburu_core::{
    CellAddr, CellEdit, CellValue, DocumentEdit, DocumentError, EditOutcome, EditProtection,
    ExcelError, FidelityReport, Formula, FormulaKind, Limits, RangeRef, Revision, SheetId,
    sha256_hex,
};
use teburu_ooxml::fixtures::WorkbookFixtureBuilder;
use teburu_ooxml::formula::{
    FormulaEditClass, FormulaFormKind, apply_edit_safely, canonical_formula_text,
    convert_shared_formula_member, expand_shared_formula_member, inspect_formula_cells,
    validate_formula_metadata,
};
use teburu_ooxml::validate::validate_bytes;
use teburu_ooxml::{
    CachedValueMode, EmitOptions, NamespaceFlavor, OoxmlError, OoxmlWorkbookKind,
    VbaProjectProtection, check_write_computed_eligibility, emit_document, patch_worksheet,
    read_package,
};

const MAIN_NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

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

fn import(bytes: &[u8]) -> teburu_core::WorkbookDocument {
    let package = read_package(bytes, &Limits::default()).expect("package");
    package.into_document(&Limits::default()).expect("document")
}

fn emit(doc: &teburu_core::WorkbookDocument, mode: CachedValueMode) -> Vec<u8> {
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

fn sheet_xml(body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="{MAIN_NS}"><sheetData>{body}</sheetData></worksheet>"#
    )
}

fn fixture_with_sheet_xml(body: &str) -> Vec<u8> {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder
        .sheet_mut(0)
        .expect("sheet")
        .set_value("Z99", val(0.0))
        .expect("anchor cell");
    builder.override_part("xl/worksheets/sheet1.xml", sheet_xml(body).into_bytes());
    builder.build().expect("build")
}

fn part_payload<'a>(package: &'a teburu_core::Package, name: &str) -> Option<&'a [u8]> {
    package
        .part_by_name(name)
        .map(teburu_core::PackagePart::payload)
}

// ---------------------------------------------------------------------------
// Transactional edits through ooxml documents and emission modes
// ---------------------------------------------------------------------------

#[test]
fn transaction_api_commits_and_emits_reimported_semantics() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder
        .sheet_mut(0)
        .expect("sheet")
        .set_value("A1", val(1.0))
        .expect("cell");
    let bytes = builder.build().expect("build");
    let mut doc = import(&bytes);
    let sheet = sid(&doc, "Sheet1");
    let mut tx = doc.begin_transaction();
    tx.set_value(&sheet, addr("B1"), CellValue::text("hello"))
        .set_formula(&sheet, addr("C1"), Formula::normal("=A1*2"))
        .set_formula_text(&sheet, addr("D1"), "=SUM(A1:B1)")
        .expect("formula text")
        .set_computed_result(&sheet, addr("A1"), val(99.0));
    let outcome = tx.commit().expect("commit");
    assert_eq!(outcome.applied, 3);
    assert_eq!(outcome.overlays_changed, 1);
    assert_eq!(doc.revision(), Revision::new(3));
    assert_eq!(doc.overlay_count(), 1);
    let emitted = emit(&doc, CachedValueMode::PreserveCached);
    assert!(validate_bytes(&emitted, &Limits::default()).is_valid());
    let reimported = import(&emitted);
    assert_eq!(reimported.revision(), Revision::ZERO);
    let sheet2 = sid(&reimported, "Sheet1");
    assert_eq!(
        reimported.cell(&sheet2, addr("B1")).and_then(|c| c.value()),
        Some(&CellValue::text("hello"))
    );
    assert_eq!(
        reimported
            .cell(&sheet2, addr("C1"))
            .and_then(|c| c.formula())
            .map(Formula::raw_text),
        Some("A1*2")
    );
    assert_eq!(
        reimported
            .cell(&sheet2, addr("D1"))
            .and_then(|c| c.formula())
            .map(Formula::raw_text),
        Some("SUM(A1:B1)")
    );
    assert!(reimported.overlay(&sheet2, addr("A1")).is_none());
    // Runtime overlay did not write to package.
    let pkg = read_package(&emitted, &Limits::default()).expect("reimport package");
    let text =
        std::str::from_utf8(part_payload(pkg.package(), "xl/worksheets/sheet1.xml").unwrap())
            .expect("utf8");
    assert!(!text.contains("<v>99</v>"));
}

#[test]
fn transaction_rollback_and_failed_commit_leave_archive_and_document_untouched() {
    let bytes = fixture_with_sheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    let mut doc = import(&bytes);
    let sheet = sid(&doc, "Sheet1");
    let before = doc.clone();
    let before_emit = emit(&doc, CachedValueMode::PreserveCached);

    let mut tx = doc.begin_transaction();
    tx.set_value(&sheet, addr("A1"), val(2.0));
    tx.rollback();
    assert_eq!(doc, before);
    assert_eq!(emit(&doc, CachedValueMode::PreserveCached), before_emit);
    assert_eq!(before_emit, bytes);

    let mut tx = doc.begin_transaction();
    tx.set_value(&sheet, addr("A1"), val(2.0))
        .set_formula(&sheet, addr("B1"), Formula::normal("1+1"))
        .set_value(&SheetId::derive(&[b"missing"]), addr("A1"), val(1.0));
    assert!(matches!(
        tx.commit(),
        Err(DocumentError::UnknownSheet { .. })
    ));
    assert_eq!(doc, before);
    assert_eq!(emit(&doc, CachedValueMode::PreserveCached), bytes);
}

#[test]
fn transaction_runtime_overlays_do_not_dirty_package_and_f0_holds() {
    let bytes = fixture_with_sheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    let mut doc = import(&bytes);
    let sheet = sid(&doc, "Sheet1");
    let mut tx = doc.begin_transaction();
    tx.set_runtime_input(&sheet, addr("A1"), val(10.0))
        .set_computed_result(&sheet, addr("B1"), CellValue::text("calc"));
    tx.commit().expect("overlays");
    assert_eq!(doc.revision(), Revision::ZERO);
    assert!(!doc.has_committed_edits());
    assert!(doc.has_overlays());
    let emitted = emit(&doc, CachedValueMode::PreserveCached);
    assert_eq!(emitted, bytes);
}

#[test]
fn cached_value_write_mode_preserves_original_caches_by_default_and_marks_recalc() {
    let bytes = fixture_with_sheet_xml(
        r#"<row r="1"><c r="A1"><f>1</f><v>1</v></c><c r="B1"><f>1+1</f><v>2</v></c></row>"#,
    );
    let mut doc = import(&bytes);
    let sheet = sid(&doc, "Sheet1");
    // Change a formula's cached value only; PreserveCached keeps original XML.
    assert_eq!(
        doc.set_formula_cached_value(&sheet, addr("B1"), Some(val(99.0))),
        Ok(EditOutcome::Applied)
    );
    let preserved = emit(&doc, CachedValueMode::PreserveCached);
    let pkg = read_package(&preserved, &Limits::default()).expect("pkg");
    let sheet_xml_text =
        std::str::from_utf8(part_payload(pkg.package(), "xl/worksheets/sheet1.xml").unwrap())
            .unwrap();
    assert!(sheet_xml_text.contains(r#"<c r="B1"><f>1+1</f><v>2</v></c>"#));
    assert!(sheet_xml_text.contains(r#"<c r="A1"><f>1</f><v>1</v></c>"#));
    assert!(sheet_xml_text.contains("A1") && !sheet_xml_text.contains("<v>99</v>"));

    let recalc = emit(&doc, CachedValueMode::MarkRecalc);
    let pkg = read_package(&recalc, &Limits::default()).expect("pkg");
    let sheet_xml_text =
        std::str::from_utf8(part_payload(pkg.package(), "xl/worksheets/sheet1.xml").unwrap())
            .unwrap();
    assert!(sheet_xml_text.contains(r#"<c r="B1"><f>1+1</f></c>"#));
    assert!(sheet_xml_text.contains(r#"<c r="A1"><f>1</f><v>1</v></c>"#));
}

#[test]
fn write_computed_mode_writes_all_scalar_cache_types_and_dates_with_style() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.enable_styles();
    let sheet_b = builder.sheet_mut(0).expect("sheet");
    sheet_b
        .set_formula_cached("A1", "1+1", Some(val(2.0)))
        .expect("A1");
    sheet_b.set_style_index("A1", Some(0)).expect("style");
    sheet_b.set_formula("B1", "1+1").expect("B1");
    sheet_b.set_formula("C1", "1+1").expect("C1");
    sheet_b.set_formula("D1", "1+1").expect("D1");
    sheet_b.set_formula("E1", "1+1").expect("E1");
    sheet_b.set_formula("F1", "1+1").expect("F1");
    let bytes = builder.build().expect("build");
    let mut doc = import(&bytes);
    let sheet = sid(&doc, "Sheet1");
    let date_serial = val(45_351.5);
    doc.apply_edits([
        DocumentEdit::set_formula(
            sheet.clone(),
            addr("A1"),
            Formula::normal("1+2").with_cached_value(val(3.0)),
        ),
        DocumentEdit::set_formula(
            sheet.clone(),
            addr("B1"),
            Formula::normal("=\"a&b<\"").with_cached_value(CellValue::text("a&b<")),
        ),
        DocumentEdit::set_formula(
            sheet.clone(),
            addr("C1"),
            Formula::normal("=TRUE").with_cached_value(CellValue::boolean(true)),
        ),
        DocumentEdit::set_formula(
            sheet.clone(),
            addr("D1"),
            Formula::normal("=1/0").with_cached_value(CellValue::error(ExcelError::Div0)),
        ),
        DocumentEdit::set_formula(sheet.clone(), addr("E1"), Formula::normal("=1+2")),
        DocumentEdit::set_formula(
            sheet.clone(),
            addr("F1"),
            Formula::normal("=DATE(2024,2,29)").with_cached_value(date_serial.clone()),
        ),
    ])
    .expect("edits");
    // DATE is post-2007? No, DATE is classic, no prefix.
    let eligibility =
        check_write_computed_eligibility(&doc, &Limits::default()).expect("eligibility");
    assert!(eligibility.eligible, "{:?}", eligibility.issues);
    let emitted = emit_document(
        &doc,
        EmitOptions {
            cached_values: CachedValueMode::WriteComputed,
        },
        &Limits::default(),
    )
    .expect("emit");
    assert!(validate_bytes(&emitted.bytes, &Limits::default()).is_valid());
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("pkg");
    let sheet_text =
        std::str::from_utf8(part_payload(pkg.package(), "xl/worksheets/sheet1.xml").unwrap())
            .unwrap();
    assert!(
        sheet_text.contains(r#"<c r="A1" s="0"><f>1+2</f><v>3</v></c>"#),
        "{sheet_text}"
    );
    assert!(sheet_text.contains(r#"<c r="B1" t="str"><f>"a&amp;b&lt;"</f><v>a&amp;b&lt;</v></c>"#));
    assert!(sheet_text.contains(r#"<c r="C1" t="b"><f>TRUE</f><v>1</v></c>"#));
    assert!(sheet_text.contains(r#"<c r="D1" t="e"><f>1/0</f><v>#DIV/0!</v></c>"#));
    assert!(sheet_text.contains(r#"<c r="E1"><f>1+2</f></c>"#));
    assert!(sheet_text.contains(r#"<c r="F1"><f>DATE(2024,2,29)</f><v>45351.5</v></c>"#));
    let reimported = import(&emitted.bytes);
    let sid2 = sid(&reimported, "Sheet1");
    assert_eq!(
        reimported
            .cell(&sid2, addr("A1"))
            .and_then(|c| c.cached_value()),
        Some(&val(3.0))
    );
    assert_eq!(
        reimported
            .cell(&sid2, addr("A1"))
            .and_then(teburu_core::Cell::style_index),
        Some(0)
    );
    assert_eq!(
        reimported
            .cell(&sid2, addr("B1"))
            .and_then(|c| c.cached_value()),
        Some(&CellValue::text("a&b<"))
    );
    assert_eq!(
        reimported
            .cell(&sid2, addr("C1"))
            .and_then(|c| c.cached_value()),
        Some(&CellValue::boolean(true))
    );
    assert_eq!(
        reimported
            .cell(&sid2, addr("D1"))
            .and_then(|c| c.cached_value()),
        Some(&CellValue::error(ExcelError::Div0))
    );
    assert_eq!(
        reimported
            .cell(&sid2, addr("F1"))
            .and_then(|c| c.cached_value()),
        Some(&date_serial)
    );
}

#[test]
fn write_computed_rejects_metadata_convertions_and_invalid_targets_fail_closed() {
    // Cell carrying cm metadata rejects document WriteComputed.
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.enable_metadata_skeleton();
    let sheet_b = builder.sheet_mut(0).expect("sheet");
    sheet_b
        .set_formula_cached("A1", "1", Some(val(1.0)))
        .expect("formula");
    sheet_b.set_cell_metadata("A1", Some(1), None).expect("cm");
    let bytes = builder.build().expect("build");
    let mut doc = import(&bytes);
    let sheet = sid(&doc, "Sheet1");
    doc.apply_edit(DocumentEdit::set_formula(
        sheet,
        addr("A1"),
        Formula::normal("1+1").with_cached_value(val(2.0)),
    ))
    .expect("edit");
    let eligibility = check_write_computed_eligibility(&doc, &Limits::default()).expect("check");
    assert!(!eligibility.eligible);
    assert!(
        eligibility
            .issues
            .iter()
            .any(|issue| issue.addr == addr("A1"))
    );
    let error = emit_document(
        &doc,
        EmitOptions {
            cached_values: CachedValueMode::WriteComputed,
        },
        &Limits::default(),
    )
    .expect_err("cm metadata write computed rejected");
    assert!(
        matches!(error, OoxmlError::UnsupportedEdit { .. }),
        "{error:?}"
    );

    // Dynamic-array anchor conversion to a normal formula with cached value is
    // rejected for WriteComputed but works for MarkRecalc/PreserveCached.
    let spill_bytes = fixture_with_sheet_xml(
        r#"<row r="1"><c r="A1"><f t="dynamic" ref="A1:A2">SEQUENCE(2)</f><v>1</v></c></row><row r="2"><c r="A2"><v>2</v></c></row>"#,
    );
    let mut spill_doc = import(&spill_bytes);
    let sheet = sid(&spill_doc, "Sheet1");
    spill_doc
        .apply_spill_anchor_edit(
            &sheet,
            addr("A1"),
            CellEdit::SetFormula(Formula::normal("1+1").with_cached_value(val(2.0))),
        )
        .expect("anchor conversion");
    let eligibility =
        check_write_computed_eligibility(&spill_doc, &Limits::default()).expect("check");
    assert!(!eligibility.eligible);
    assert!(
        eligibility
            .issues
            .iter()
            .any(|issue| issue.reason.contains("converted"))
    );
    let error = emit_document(
        &spill_doc,
        EmitOptions {
            cached_values: CachedValueMode::WriteComputed,
        },
        &Limits::default(),
    )
    .expect_err("conversion rejected");
    assert!(matches!(error, OoxmlError::UnsupportedEdit { .. }));
    let emitted = emit(&spill_doc, CachedValueMode::MarkRecalc);
    assert!(validate_bytes(&emitted, &Limits::default()).is_valid());
}

// ---------------------------------------------------------------------------
// Shared formula conversion and edge cases
// ---------------------------------------------------------------------------

fn shared_fixture() -> Vec<u8> {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet.set_value("A1", val(3.0)).expect("A1");
    sheet.set_value("A2", val(4.0)).expect("A2");
    sheet.set_value("A3", val(5.0)).expect("A3");
    sheet
        .set_shared_formula_master("B1", 0, "B1:B3", "A1*2")
        .expect("master");
    sheet
        .set_shared_formula_member("B2", 0, Some(val(8.0)))
        .expect("member");
    sheet
        .set_shared_formula_member("B3", 0, Some(val(10.0)))
        .expect("member");
    builder.build().expect("build")
}

#[test]
fn shared_formula_member_expands_and_emits_as_normal_formula_with_reimport() {
    let bytes = shared_fixture();
    let mut doc = import(&bytes);
    let sheet = sid(&doc, "Sheet1");
    let range = RangeRef::parse_a1("B1:B3").expect("range");
    assert_eq!(
        doc.cell(&sheet, addr("B2"))
            .and_then(|cell| cell.formula())
            .map(Formula::kind),
        Some(FormulaKind::shared(0, Some(addr("B1")), Some(range)))
    );
    let expanded = expand_shared_formula_member(&doc, &sheet, addr("B2"), &Limits::default())
        .expect("expanded");
    assert_eq!(expanded.kind(), FormulaKind::Normal);
    assert_eq!(expanded.raw_text(), "A2*2");
    assert_eq!(expanded.cached_value(), Some(&val(8.0)));

    let outcome = convert_shared_formula_member(&mut doc, &sheet, addr("B2"), &Limits::default())
        .expect("convert");
    assert_eq!(outcome, EditOutcome::Applied);
    assert_eq!(doc.revision(), Revision::new(1));
    let emitted = emit(&doc, CachedValueMode::PreserveCached);
    assert!(validate_bytes(&emitted, &Limits::default()).is_valid());
    let reimported = import(&emitted);
    let sheet2 = sid(&reimported, "Sheet1");
    assert_eq!(
        reimported
            .cell(&sheet2, addr("B2"))
            .and_then(|c| c.formula())
            .map(|f| (f.raw_text(), f.kind())),
        Some(("A2*2", FormulaKind::Normal))
    );
    // Untouched shared master/member remain shared and byte-preserved.
    assert!(
        reimported
            .cell(&sheet2, addr("B3"))
            .and_then(|c| c.formula())
            .unwrap()
            .kind()
            .is_shared()
    );
    let pkg = read_package(&emitted, &Limits::default()).expect("pkg");
    let sheet_text =
        std::str::from_utf8(part_payload(pkg.package(), "xl/worksheets/sheet1.xml").unwrap())
            .unwrap();
    assert!(sheet_text.contains(r#"<f t="shared" ref="B1:B3" si="0">A1*2</f>"#));
    assert!(!sheet_text.contains(r#"<c r="B2" s="0"><f>A2*2</f></c>"#));
    assert!(
        sheet_text.contains("<c r=\"B2\"><f>A2*2</f></c>"),
        "{sheet_text}"
    );
    // Re-emitting reimported archive is F0 identical.
    let doc2 = import(&emitted);
    assert_eq!(emit(&doc2, CachedValueMode::PreserveCached), emitted);
}

#[test]
fn shared_member_formula_edit_safely_converts_while_value_and_master_edits_fail_closed() {
    let bytes = shared_fixture();
    let mut doc = import(&bytes);
    let sheet = sid(&doc, "Sheet1");
    let edit = DocumentEdit::set_formula(sheet.clone(), addr("B3"), Formula::normal("=A3*3"));
    assert_eq!(
        apply_edit_safely(&mut doc, edit, &Limits::default()).expect("safe edit"),
        EditOutcome::Applied
    );
    let emitted = emit(&doc, CachedValueMode::PreserveCached);
    assert!(validate_bytes(&emitted, &Limits::default()).is_valid());
    let reimported = import(&emitted);
    let sheet2 = sid(&reimported, "Sheet1");
    assert_eq!(
        reimported
            .cell(&sheet2, addr("B3"))
            .and_then(|c| c.formula())
            .map(|f| (f.raw_text(), f.kind())),
        Some(("A3*3", FormulaKind::Normal))
    );

    // Value/clear edits on shared members fail closed.
    let before = doc.clone();
    for edit in [
        DocumentEdit::set_value(sheet.clone(), addr("B2"), val(1.0)),
        DocumentEdit::clear(sheet.clone(), addr("B2")),
    ] {
        let error = apply_edit_safely(&mut doc, edit, &Limits::default()).expect_err("unsafe");
        assert!(matches!(error, OoxmlError::UnsupportedEdit { .. }));
        assert_eq!(doc, before);
    }
    // Master edits fail closed in both the document and helper APIs.
    let error = apply_edit_safely(
        &mut doc,
        DocumentEdit::set_formula(sheet.clone(), addr("B1"), Formula::normal("A1+1")),
        &Limits::default(),
    )
    .expect_err("master");
    assert!(matches!(
        error,
        OoxmlError::SharedFormulaConflict { .. } | OoxmlError::Document { .. }
    ));
    assert_eq!(doc, before);
}

#[test]
fn shared_formula_missing_master_out_of_range_and_untranslatable_fail_closed() {
    // Missing master: member has si but no master cell/range.
    let missing =
        fixture_with_sheet_xml(r#"<row r="1"><c r="A1"><f t="shared" si="7"/><v>2</v></c></row>"#);
    let mut doc = import(&missing);
    let sheet = sid(&doc, "Sheet1");
    let before = doc.clone();
    let error = convert_shared_formula_member(&mut doc, &sheet, addr("A1"), &Limits::default())
        .expect_err("missing master");
    assert!(
        matches!(error, OoxmlError::SharedFormulaConflict { .. }),
        "{error:?}"
    );
    assert_eq!(doc, before);

    // Member outside declared shared range.
    let out_of_range = fixture_with_sheet_xml(
        r#"<row r="1"><c r="A1"><f t="shared" ref="A2:A3" si="0">B1+1</f><v>1</v></c></row>
           <row r="2"><c r="A2"><v>2</v></c></row>
           <row r="4"><c r="A4"><f t="shared" si="0"/><v>4</v></c></row>"#,
    );
    let mut doc = import(&out_of_range);
    let sheet = sid(&doc, "Sheet1");
    let error = convert_shared_formula_member(&mut doc, &sheet, addr("A4"), &Limits::default())
        .expect_err("out of range");
    assert!(
        matches!(error, OoxmlError::SharedFormulaConflict { .. }),
        "{error:?}"
    );

    // Untranslatable: master A2 has relative A1 reference and member A1 is above.
    let untranslatable = fixture_with_sheet_xml(
        r#"<row r="1"><c r="A1"><f t="shared" si="0"/><v>1</v></c></row>
           <row r="2"><c r="A2"><f t="shared" ref="A1:A2" si="0">A1+1</f><v>2</v></c></row>"#,
    );
    let mut doc = import(&untranslatable);
    let sheet = sid(&doc, "Sheet1");
    let before = doc.clone();
    let error = convert_shared_formula_member(&mut doc, &sheet, addr("A1"), &Limits::default())
        .expect_err("untranslatable");
    assert!(
        matches!(error, OoxmlError::InvalidFormula { .. }),
        "{error:?}"
    );
    assert_eq!(doc, before);
}

// ---------------------------------------------------------------------------
// Dynamic array spill mutation and metadata inspection
// ---------------------------------------------------------------------------

fn spill_fixture() -> Vec<u8> {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.enable_metadata_skeleton();
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet.set_value("A1", val(1.0)).expect("A1");
    sheet.set_value("A2", val(2.0)).expect("A2");
    sheet
        .set_dynamic_array_formula("C1", "C1:C3", "_xlfn.SEQUENCE(3)")
        .expect("anchor");
    sheet.set_value("C2", val(2.0)).expect("child");
    sheet.set_value("C3", val(3.0)).expect("child");
    builder.build().expect("build")
}

#[test]
fn dynamic_spill_anchor_edit_clears_children_emits_and_reimports_cleanly() {
    let bytes = spill_fixture();
    let mut doc = import(&bytes);
    let sheet = sid(&doc, "Sheet1");
    let before = doc.clone();
    let error = doc
        .apply_edit(DocumentEdit::set_value(sheet.clone(), addr("C2"), val(9.0)))
        .expect_err("spill child refused");
    assert!(matches!(error, DocumentError::SpillOwnedCell { .. }));
    assert_eq!(doc, before);

    let outcome = doc
        .apply_spill_anchor_edit(&sheet, addr("C1"), CellEdit::SetValue(val(7.0)))
        .expect("anchor edit");
    assert_eq!(outcome.cleared_children, vec![addr("C2"), addr("C3")]);
    let emitted = emit(&doc, CachedValueMode::PreserveCached);
    assert!(validate_bytes(&emitted, &Limits::default()).is_valid());
    let reimported = import(&emitted);
    let sheet2 = sid(&reimported, "Sheet1");
    assert_eq!(
        reimported.cell(&sheet2, addr("C1")).and_then(|c| c.value()),
        Some(&val(7.0))
    );
    assert!(reimported.cell(&sheet2, addr("C2")).is_none());
    assert!(reimported.cell(&sheet2, addr("C3")).is_none());
    assert_eq!(
        reimported.cell(&sheet2, addr("A2")).and_then(|c| c.value()),
        Some(&val(2.0))
    );
}

#[test]
fn dynamic_spill_anchor_clear_and_formula_conversion_roundtrip() {
    for edit in [
        CellEdit::Clear,
        CellEdit::SetFormula(Formula::normal("=SUM(A1:A2)")),
    ] {
        let bytes = spill_fixture();
        let mut doc = import(&bytes);
        let sheet = sid(&doc, "Sheet1");
        let outcome = doc
            .apply_spill_anchor_edit(&sheet, addr("C1"), edit.clone())
            .expect("anchor edit");
        assert_eq!(outcome.cleared_children, vec![addr("C2"), addr("C3")]);
        let emitted = emit(&doc, CachedValueMode::PreserveCached);
        assert!(validate_bytes(&emitted, &Limits::default()).is_valid());
        let reimported = import(&emitted);
        let sheet2 = sid(&reimported, "Sheet1");
        match edit {
            CellEdit::Clear => {
                assert!(reimported.cell(&sheet2, addr("C1")).is_none());
            }
            CellEdit::SetFormula(_) => {
                let cell = reimported.cell(&sheet2, addr("C1")).expect("anchor");
                assert_eq!(cell.formula().unwrap().kind(), FormulaKind::Normal);
                assert_eq!(cell.formula().unwrap().raw_text(), "SUM(A1:A2)");
            }
            _ => unreachable!(),
        }
        assert!(reimported.cell(&sheet2, addr("C2")).is_none());
    }
}

#[test]
fn dynamic_spill_anchor_with_cm_metadata_fails_closed() {
    let bytes = fixture_with_sheet_xml(
        r#"<row r="1"><c r="A1" cm="1"><f t="dynamic" ref="A1:A2">SEQUENCE(2)</f><v>1</v></c></row><row r="2"><c r="A2"><v>2</v></c></row>"#,
    );
    let mut doc = import(&bytes);
    let sheet = sid(&doc, "Sheet1");
    let before = doc.clone();
    let error = doc
        .apply_spill_anchor_edit(&sheet, addr("A1"), CellEdit::Clear)
        .expect_err("cm anchor");
    assert!(matches!(error, DocumentError::UnsupportedEdit { .. }));
    assert_eq!(doc, before);
    let inspection = inspect_formula_cells(
        &read_package(&bytes, &Limits::default()).expect("pkg"),
        &Limits::default(),
    )
    .expect("inspect");
    let form = inspection
        .get(
            &teburu_core::PartName::new("xl/worksheets/sheet1.xml").expect("part"),
            addr("A1"),
        )
        .expect("form");
    assert_eq!(form.edit_class, FormulaEditClass::ReadOnly);
    assert_eq!(form.cm, Some(1));
}

#[test]
fn formula_inspection_detects_array_datatable_dynamic_shared_attributes_and_metadata() {
    let bytes = fixture_with_sheet_xml(
        r#"<row r="1">
<c r="A1"><f t="array" ref="A1:B2" aca="1" ca="1">SUM(C1:C2)</f><v>1</v></c>
<c r="C1"><f t="dataTable" ref="C1:D2" dt2D="1" dtr="1" r1="E1" r2="E2">TABLE(E1,E2)</f><v>1</v></c>
<c r="E1"><f t="dynamic" ref="E1:E2">_xlfn.SEQUENCE(2)</f><v>1</v></c>
<c r="F1"><f t="shared" si="0" ref="F1:F2">1+1</f><v>2</v></c>
</row><row r="2"><c r="F2"><f t="shared" si="0"/><v>2</v></c></row>"#,
    );
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let inspection = inspect_formula_cells(&package, &Limits::default()).expect("inspect");
    let part = teburu_core::PartName::new("xl/worksheets/sheet1.xml").expect("part");
    let array = inspection.get(&part, addr("A1")).expect("array");
    assert_eq!(array.form, FormulaFormKind::Array);
    assert_eq!(array.reference.as_deref(), Some("A1:B2"));
    assert_eq!(array.aca, Some(true));
    assert_eq!(array.ca, Some(true));
    assert_eq!(array.edit_class, FormulaEditClass::ReadOnly);

    let data_table = inspection.get(&part, addr("C1")).expect("dt");
    assert_eq!(data_table.form, FormulaFormKind::DataTable);
    assert_eq!(data_table.dt2d, Some(true));
    assert_eq!(data_table.dtr, Some(true));
    assert_eq!(data_table.r1.as_deref(), Some("E1"));
    assert_eq!(data_table.r2.as_deref(), Some("E2"));
    assert_eq!(data_table.edit_class, FormulaEditClass::ReadOnly);

    let dynamic = inspection.get(&part, addr("E1")).expect("dynamic");
    assert_eq!(dynamic.form, FormulaFormKind::DynamicArray);
    assert_eq!(
        dynamic.edit_class,
        FormulaEditClass::SpillAnchorRecalculable
    );
    assert_eq!(dynamic.reference.as_deref(), Some("E1:E2"));

    let master = inspection.get(&part, addr("F1")).expect("master");
    assert_eq!(master.form, FormulaFormKind::SharedMaster);
    assert_eq!(master.si, Some(0));
    assert_eq!(master.edit_class, FormulaEditClass::ReadOnly);
    let member = inspection.get(&part, addr("F2")).expect("member");
    assert_eq!(member.form, FormulaFormKind::SharedMember);
    assert_eq!(member.edit_class, FormulaEditClass::ConvertibleSharedMember);

    // Unrelated edit preserves all complex formula markup verbatim.
    let mut doc = import(&bytes);
    let sheet = sid(&doc, "Sheet1");
    doc.apply_edit(DocumentEdit::set_value(
        sheet.clone(),
        addr("H10"),
        CellValue::text("new"),
    ))
    .expect("unrelated edit");
    let emitted = emit(&doc, CachedValueMode::PreserveCached);
    assert!(validate_bytes(&emitted, &Limits::default()).is_valid());
    let pkg = read_package(&emitted, &Limits::default()).expect("pkg");
    let text =
        std::str::from_utf8(part_payload(pkg.package(), "xl/worksheets/sheet1.xml").unwrap())
            .unwrap();
    for markup in [
        r#"<f t="array" ref="A1:B2" aca="1" ca="1">SUM(C1:C2)</f>"#,
        r#"<f t="dataTable" ref="C1:D2" dt2D="1" dtr="1" r1="E1" r2="E2">TABLE(E1,E2)</f>"#,
        r#"<f t="dynamic" ref="E1:E2">_xlfn.SEQUENCE(2)</f>"#,
        r#"<f t="shared" si="0" ref="F1:F2">1+1</f>"#,
        r#"<f t="shared" si="0"/>"#,
    ] {
        assert!(text.contains(markup), "missing {markup} in {text}");
    }
}

#[test]
fn formula_metadata_validation_detects_consistent_and_inconsistent_cm_vm_parts() {
    // Consistent fixture: metadata skeleton + cm=1.
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.enable_metadata_skeleton();
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet.set_formula("A1", "1+1").expect("formula");
    sheet.set_cell_metadata("A1", Some(1), None).expect("cm");
    let bytes = builder.build().expect("build");
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let metadata = validate_formula_metadata(&package, &Limits::default()).expect("metadata");
    assert!(
        metadata
            .metadata_parts
            .iter()
            .any(|p| p.as_str() == "xl/metadata.xml")
    );
    assert_eq!(metadata.cell_metadata_count, Some(1));
    assert_eq!(metadata.referenced_cm, vec![1]);
    assert!(metadata.issues.is_empty(), "{:?}", metadata.issues);

    // Out of range cm and referenced vm without count.
    let bad = fixture_with_sheet_xml(
        r#"<row r="1"><c r="A1" cm="9" vm="2"><f>1+1</f><v>2</v></c></row>"#,
    );
    let package = read_package(&bad, &Limits::default()).expect("package");
    let metadata = validate_formula_metadata(&package, &Limits::default()).expect("metadata");
    assert!(metadata.metadata_parts.is_empty());
    assert!(
        metadata
            .issues
            .iter()
            .any(|issue| issue.contains("no metadata part"))
    );
    assert_eq!(metadata.referenced_cm, vec![9]);
    assert_eq!(metadata.referenced_vm, vec![2]);
}

// ---------------------------------------------------------------------------
// Formula canonicalization / normalization emission
// ---------------------------------------------------------------------------

#[test]
fn formula_emission_canonicalizes_prefixes_arrays_structured_and_escapes() {
    let bytes = fixture_with_sheet_xml(
        r#"<row r="1"><c r="A1"><v>1</v></c></row><row r="2"><c r="A2"><v>2</v></c></row><row r="3"><c r="A3"><v>3</v></c></row>"#,
    );
    let mut doc = import(&bytes);
    let sheet = sid(&doc, "Sheet1");
    doc.apply_edits([
        DocumentEdit::set_formula_text(sheet.clone(), addr("B1"), "=SUM( 1 ; 2 )"),
        DocumentEdit::set_formula_text(sheet.clone(), addr("B2"), "=XLOOKUP(A1,A1:A3,A1:A3)"),
        DocumentEdit::set_formula_text(sheet.clone(), addr("B3"), "=FILTER(A1:A3,A1:A3>0)"),
        DocumentEdit::set_formula_text(sheet.clone(), addr("C1"), "={1, 2; 3, 4}"),
        DocumentEdit::set_formula_text(sheet.clone(), addr("C2"), "=IF(A1<2,\"a&b\",\"c\")"),
        DocumentEdit::set_formula_text(
            sheet.clone(),
            addr("C3"),
            "=_xlfn.LAMBDA(_xlpm.x,_xlpm.x+1)(1)",
        ),
    ])
    .expect("formula edits");
    let emitted = emit(&doc, CachedValueMode::PreserveCached);
    assert!(validate_bytes(&emitted, &Limits::default()).is_valid());
    let pkg = read_package(&emitted, &Limits::default()).expect("pkg");
    let text =
        std::str::from_utf8(part_payload(pkg.package(), "xl/worksheets/sheet1.xml").unwrap())
            .unwrap();
    assert!(text.contains("<f>SUM(1,2)</f>"), "{text}");
    assert!(
        text.contains("<f>_xlfn.XLOOKUP(A1,A1:A3,A1:A3)</f>"),
        "{text}"
    );
    assert!(
        text.contains("<f>_xlfn._xlws.FILTER(A1:A3,A1:A3&gt;0)</f>"),
        "{text}"
    );
    assert!(text.contains("<f>{1,2;3,4}</f>"), "{text}");
    assert!(
        text.contains("<f>IF(A1&lt;2,\"a&amp;b\",\"c\")</f>"),
        "{text}"
    );
    assert!(
        text.contains("<f>_xlfn.LAMBDA(_xlpm.x,_xlpm.x+1)(1)</f>"),
        "{text}"
    );
    let reimported = import(&emitted);
    let sid2 = sid(&reimported, "Sheet1");
    assert_eq!(
        reimported
            .cell(&sid2, addr("B2"))
            .and_then(|c| c.formula())
            .map(Formula::raw_text),
        Some("_xlfn.XLOOKUP(A1,A1:A3,A1:A3)")
    );
    assert_eq!(
        reimported
            .cell(&sid2, addr("C3"))
            .and_then(|c| c.formula())
            .map(Formula::raw_text),
        Some("_xlfn.LAMBDA(_xlpm.x,_xlpm.x+1)(1)")
    );
}

#[test]
fn untouched_formulas_retain_raw_text_and_xml_bytes_while_new_formulas_canonicalize() {
    let bytes = fixture_with_sheet_xml(
        r#"<row r="1"><c r="A1" t="str"><f>CONCAT(B1,B2)</f><v>ab</v></c><c r="B1" t="str"><v>a</v></c><c r="D1"><f>_xlfn.LAMBDA(_xlpm.x,_xlpm.x+1)(1)</f><v>2</v></c></row><row r="2"><c r="A2"><v>1</v></c><c r="B2" t="str"><v>b</v></c></row>"#,
    );
    let mut doc = import(&bytes);
    let sheet = sid(&doc, "Sheet1");
    // The imported raw formulas remain exactly as stored.
    assert_eq!(
        doc.cell(&sheet, addr("A1"))
            .and_then(|c| c.formula())
            .map(Formula::raw_text),
        Some("CONCAT(B1,B2)")
    );
    assert_eq!(
        doc.cell(&sheet, addr("D1"))
            .and_then(|c| c.formula())
            .map(Formula::raw_text),
        Some("_xlfn.LAMBDA(_xlpm.x,_xlpm.x+1)(1)")
    );
    doc.apply_edit(DocumentEdit::set_value(sheet.clone(), addr("E5"), val(5.0)))
        .expect("edit unrelated value");
    let emitted = emit(&doc, CachedValueMode::PreserveCached);
    assert!(validate_bytes(&emitted, &Limits::default()).is_valid());
    let pkg = read_package(&emitted, &Limits::default()).expect("pkg");
    let text =
        std::str::from_utf8(part_payload(pkg.package(), "xl/worksheets/sheet1.xml").unwrap())
            .unwrap();
    assert!(text.contains("<f>CONCAT(B1,B2)</f>"), "{text}");
    assert!(
        text.contains("<f>_xlfn.LAMBDA(_xlpm.x,_xlpm.x+1)(1)</f>"),
        "{text}"
    );
    assert!(!text.contains("_xlfn.CONCAT"), "{text}");

    // A newly authored formula in the same workbook is canonicalized.
    doc.apply_formula_text(&sheet, addr("E6"), "=CONCAT(A1,A2)")
        .expect("formula edit");
    let emitted = emit(&doc, CachedValueMode::PreserveCached);
    let pkg = read_package(&emitted, &Limits::default()).expect("pkg");
    let text =
        std::str::from_utf8(part_payload(pkg.package(), "xl/worksheets/sheet1.xml").unwrap())
            .unwrap();
    assert!(text.contains("<f>CONCAT(B1,B2)</f>"));
    assert!(text.contains("<f>_xlfn.CONCAT(A1,A2)</f>"), "{text}");
}

#[test]
fn invalid_long_and_r1c1_formulas_fail_closed_before_emission() {
    let bytes = fixture_with_sheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    let mut doc = import(&bytes);
    let sheet = sid(&doc, "Sheet1");
    doc.apply_formula_text(&sheet, addr("B1"), "=SUM(")
        .expect("core stages raw text basic validation only");
    let before_doc = doc.clone();
    let error = emit_document(&doc, EmitOptions::default(), &Limits::default())
        .expect_err("invalid formula emission");
    assert!(
        matches!(error, OoxmlError::InvalidFormula { .. }),
        "{error:?}"
    );
    if let OoxmlError::InvalidFormula { code, .. } = &error {
        assert_eq!(*code, "parse.unexpected_eof");
    }
    assert_eq!(doc, before_doc);
    assert_eq!(
        emit(&import(&bytes), CachedValueMode::PreserveCached),
        bytes
    );

    // Direct helper canonicalization returns typed codes.
    assert!(matches!(
        canonical_formula_text("=R1C1+1", &Limits::default()),
        Err(OoxmlError::InvalidFormula {
            code: "parse.unsupported_r1c1",
            ..
        })
    ));
    let long_formula = format!("={}", "1+".repeat(5000));
    let error = canonical_formula_text(&long_formula, &Limits::default()).expect_err("long");
    assert!(matches!(
        error,
        OoxmlError::InvalidFormula {
            code: "formula.too_long",
            ..
        }
    ));
    let limits = Limits::default().with_max_formula_depth(2);
    let error = canonical_formula_text("=((((1+2))))", &limits).expect_err("depth");
    assert!(matches!(
        error,
        OoxmlError::InvalidFormula {
            code: "limit.nesting_depth",
            ..
        }
    ));

    // Core rejects oversized formula text before mutating at all.
    let mut doc2 = import(&bytes);
    let before = doc2.clone();
    let long = format!(
        "=1{}",
        "+1".repeat(teburu_core::MAX_FORMULA_TEXT_BYTES / 2 + 1)
    );
    let error = doc2.apply_formula_text(&sid(&doc2, "Sheet1"), addr("A1"), &long);
    assert!(matches!(error, Err(DocumentError::FormulaTooLong { .. })));
    assert_eq!(doc2, before);

    // Direct patcher enforces formula parse limits/encoding too.
    let xml = sheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    let error = patch_worksheet(
        xml.as_bytes(),
        &[teburu_ooxml::CellPatch::SetFormula {
            addr: addr("A1"),
            formula: Formula::normal("=SUM("),
        }],
        &EmitOptions::default(),
        &limits,
    )
    .expect_err("invalid direct patch");
    assert!(matches!(error, OoxmlError::InvalidFormula { .. }));
}

// ---------------------------------------------------------------------------
// VBA project exposure, protection markers, and macro/template preservation
// ---------------------------------------------------------------------------

fn dummy_vba() -> Vec<u8> {
    let mut bytes = teburu_ooxml::OLE_CFB_MAGIC.to_vec();
    bytes.extend_from_slice(&[0x00, 0xFF, b'<', b'&', b'>', 0x7F, 0x80, 0x01]);
    bytes.extend_from_slice(b"teburu raw macro project");
    bytes
}

#[test]
fn vba_project_view_exposes_metadata_and_rejects_mutation() {
    let vba = dummy_vba();
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsm, NamespaceFlavor::Transitional);
    builder.set_vba_project(vba.clone());
    builder
        .sheet_mut(0)
        .expect("sheet")
        .set_value("A1", val(1.0))
        .expect("cell");
    let bytes = builder.build().expect("build");
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let view = package.vba_project().expect("vba view");
    assert_eq!(view.bytes(), vba.as_slice());
    assert_eq!(view.len(), vba.len());
    assert_eq!(view.size(), vba.len() as u64);
    assert_eq!(view.sha256(), sha256_hex(&vba));
    assert_eq!(
        view.content_type(),
        Some("application/vnd.ms-office.vbaProject")
    );
    assert_eq!(view.protection(), VbaProjectProtection::Unknown);
    let metadata = view.metadata();
    assert_eq!(metadata.size, vba.len());
    assert_eq!(metadata.sha256, sha256_hex(&vba));
    assert!(metadata.cfb_container);
    assert!(metadata.signature_parts.is_empty());
    assert!(!metadata.is_protected_marker());

    let mut package = package;
    let error = package
        .replace_part_payload("xl/vbaProject.bin", b"changed".to_vec())
        .expect_err("readonly replace");
    assert!(matches!(error, OoxmlError::VbaProjectReadOnly { .. }));
    let error = package
        .remove_part("xl/vbaProject.bin")
        .expect_err("readonly remove");
    assert!(matches!(error, OoxmlError::VbaProjectReadOnly { .. }));
    assert_eq!(
        package.vba_project().expect("still intact").bytes(),
        vba.as_slice()
    );

    // Direct core package mutation marking vba dirty is refused at emit.
    let mut dirty = package;
    let vba_part = dirty
        .package()
        .vba_project_part()
        .expect("vba part")
        .clone();
    let mut modified = vba_part.clone();
    modified.set_payload(b"tempered".to_vec());
    dirty
        .package_mut()
        .replace_part(modified)
        .expect("core replace");
    let error = dirty.emit().expect_err("dirty vba emit refused");
    assert!(matches!(error, OoxmlError::VbaProjectReadOnly { .. }));
}

#[test]
fn vba_protected_marker_and_macro_template_edits_preserve_raw_bytes() {
    let vba = dummy_vba();
    for kind in [
        OoxmlWorkbookKind::Xlsm,
        OoxmlWorkbookKind::Xltm,
        OoxmlWorkbookKind::Xltx,
    ] {
        let mut builder = WorkbookFixtureBuilder::new(kind, NamespaceFlavor::Transitional);
        if kind != OoxmlWorkbookKind::Xltx {
            builder.set_vba_project(vba.clone());
            builder.enable_vba_project_signature_marker(b"signature-marker".to_vec());
        }
        builder
            .sheet_mut(0)
            .expect("sheet")
            .set_value("A1", val(1.0))
            .expect("cell");
        let bytes = builder.build().expect("build");
        let package = read_package(&bytes, &Limits::default()).expect("read");
        assert!(validate_bytes(&bytes, &Limits::default()).is_valid());
        let mut doc = package
            .clone()
            .into_document(&Limits::default())
            .expect("doc");
        if kind != OoxmlWorkbookKind::Xltx {
            let view = doc.package().vba_project_part().expect("vba part");
            assert_eq!(view.payload(), vba.as_slice());
            let package_for_view = read_package(&bytes, &Limits::default()).expect("pkg");
            let package_view = package_for_view.vba_project().expect("view");
            assert_eq!(
                package_view.protection(),
                VbaProjectProtection::ProtectedMarker
            );
            assert!(package_view.is_protected_marker());
            assert_eq!(
                package_view.metadata().signature_parts,
                vec![teburu_core::PartName::new("xl/vbaProjectSignature.bin").expect("part")]
            );
        }
        let sheet = sid(&doc, "Sheet1");
        doc.apply_edit(DocumentEdit::set_value(sheet, addr("A2"), val(2.0)))
            .expect("edit macro/template doc");
        let emitted =
            emit_document(&doc, EmitOptions::default(), &Limits::default()).expect("emit edited");
        assert!(validate_bytes(&emitted.bytes, &Limits::default()).is_valid());
        let reimported = read_package(&emitted.bytes, &Limits::default()).expect("reimport");
        assert_eq!(reimported.kind(), kind);
        if kind != OoxmlWorkbookKind::Xltx {
            assert_eq!(
                reimported.vba_project().expect("vba").bytes(),
                vba.as_slice()
            );
            assert_eq!(
                part_payload(reimported.package(), "xl/vbaProjectSignature.bin"),
                Some(b"signature-marker".as_slice())
            );
            assert!(emitted.report.vba_project_preserved);
            assert_eq!(emitted.report.vba_project_sha256, Some(sha256_hex(&vba)));
        }
        assert_eq!(
            part_payload(reimported.package(), "[Content_Types].xml"),
            part_payload(package.package(), "[Content_Types].xml")
        );
    }
}

#[test]
fn irm_protection_marker_refuses_edits_and_preserves_f0() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.enable_irm_protection_marker();
    builder
        .sheet_mut(0)
        .expect("sheet")
        .set_value("A1", val(1.0))
        .expect("cell");
    let bytes = builder.build().expect("build");
    let package = read_package(&bytes, &Limits::default()).expect("read");
    assert!(package.capabilities().has_irm_protection);
    assert!(validate_bytes(&bytes, &Limits::default()).is_valid());
    let mut doc = package.into_document(&Limits::default()).expect("doc");
    assert_eq!(doc.edit_protection(), EditProtection::Irm);
    assert!(doc.fidelity().blocks_edits());
    let sheet = sid(&doc, "Sheet1");
    let error = doc
        .apply_edit(DocumentEdit::set_value(sheet.clone(), addr("A2"), val(2.0)))
        .expect_err("irm blocked");
    assert!(matches!(error, DocumentError::UnsupportedEdit { .. }));
    // Explicitly clearing fidelity still leaves typed protection guardrail.
    doc.set_fidelity(FidelityReport::new());
    let error = doc
        .apply_edit(DocumentEdit::set_value(sheet, addr("A2"), val(2.0)))
        .expect_err("typed protection");
    assert_eq!(
        error,
        DocumentError::WorkbookProtected {
            protection: EditProtection::Irm
        }
    );
    let emitted = emit_document(&doc, EmitOptions::default(), &Limits::default()).expect("F0");
    assert_eq!(emitted.bytes, bytes);
    assert_eq!(emitted.bytes, bytes);
}

#[test]
fn encrypted_ole_container_is_rejected_typed_and_protection_blocks_edits() {
    let ole = teburu_ooxml::fixtures::encrypted_ole_fixture();
    let error = read_package(&ole, &Limits::default()).expect_err("ole encrypted");
    assert!(matches!(error, OoxmlError::OleOrEncryptedContainer));
    let doc = import(&fixture_with_sheet_xml(
        r#"<row r="1"><c r="A1"><v>1</v></c></row>"#,
    ));
    let mut protected = doc.with_edit_protection(EditProtection::Encrypted);
    let sheet = sid(&protected, "Sheet1");
    assert_eq!(
        protected.apply_edit(DocumentEdit::set_value(sheet, addr("A1"), val(2.0),)),
        Err(DocumentError::WorkbookProtected {
            protection: EditProtection::Encrypted
        })
    );
    assert!(
        protected
            .cell(&sid(&protected, "Sheet1"), addr("A1"))
            .is_some()
    );
}

#[test]
fn write_computed_rejects_shared_formula_member_conversion() {
    let bytes = shared_fixture();
    let mut doc = import(&bytes);
    let sheet = sid(&doc, "Sheet1");
    teburu_ooxml::convert_shared_formula_member(&mut doc, &sheet, addr("B2"), &Limits::default())
        .expect("convert");
    let eligibility =
        check_write_computed_eligibility(&doc, &Limits::default()).expect("eligibility");
    assert!(!eligibility.eligible);
    assert!(
        eligibility
            .issues
            .iter()
            .any(|issue| issue.addr == addr("B2"))
    );
    let error = emit_document(
        &doc,
        EmitOptions {
            cached_values: CachedValueMode::WriteComputed,
        },
        &Limits::default(),
    )
    .expect_err("converted shared member");
    assert!(matches!(error, OoxmlError::UnsupportedEdit { .. }));
}

#[test]
fn signed_package_explicit_opt_in_requires_clearing_both_blockers() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.enable_signature_marker();
    builder
        .sheet_mut(0)
        .expect("sheet")
        .set_value("A1", val(1.0))
        .expect("cell");
    let bytes = builder.build().expect("build");
    let mut doc = import(&bytes);
    assert_eq!(doc.edit_protection(), EditProtection::DigitalSignature);
    assert!(doc.fidelity().blocks_edits());
    let sheet = sid(&doc, "Sheet1");
    assert!(matches!(
        doc.apply_edit(DocumentEdit::set_value(sheet.clone(), addr("A1"), val(2.0))),
        Err(DocumentError::UnsupportedEdit { .. })
    ));
    // Clearing only protection still hits the fidelity blocker.
    doc.set_edit_protection(EditProtection::None);
    assert!(matches!(
        doc.apply_edit(DocumentEdit::set_value(sheet.clone(), addr("A1"), val(2.0))),
        Err(DocumentError::UnsupportedEdit { .. })
    ));
    // Explicitly clearing both allows editing while preserving signature parts.
    doc.set_fidelity(FidelityReport::new());
    assert_eq!(
        doc.apply_edit(DocumentEdit::set_value(sheet, addr("A1"), val(2.0))),
        Ok(EditOutcome::Applied)
    );
    let emitted = emit_document(&doc, EmitOptions::default(), &Limits::default()).expect("emit");
    assert!(validate_bytes(&emitted.bytes, &Limits::default()).is_valid());
    let reimported = read_package(&emitted.bytes, &Limits::default()).expect("reimport");
    assert!(
        reimported
            .package()
            .contains_name("_xmlsignatures/origin.sigs")
    );
    assert!(reimported.capabilities().has_signatures);
}

#[test]
fn metadata_part_and_cm_formula_attributes_survive_preserve_cached_edit() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.enable_metadata_skeleton();
    let sheet_b = builder.sheet_mut(0).expect("sheet");
    sheet_b
        .set_formula_cached("A1", "_xlfn.SEQUENCE(2)", Some(val(1.0)))
        .expect("formula");
    sheet_b.set_cell_metadata("A1", Some(1), None).expect("cm");
    let bytes = builder.build().expect("build");
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let metadata_before = part_payload(package.package(), "xl/metadata.xml")
        .expect("metadata")
        .to_vec();
    let mut doc = package.into_document(&Limits::default()).expect("doc");
    let sheet = sid(&doc, "Sheet1");
    doc.apply_edit(DocumentEdit::set_formula(
        sheet,
        addr("A1"),
        Formula::normal("=_xlfn.SEQUENCE(3)").with_cached_value(val(1.0)),
    ))
    .expect("edit formula preserving cm");
    let emitted = emit_document(&doc, EmitOptions::default(), &Limits::default()).expect("emit");
    assert!(validate_bytes(&emitted.bytes, &Limits::default()).is_valid());
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("reimport");
    assert_eq!(
        part_payload(pkg.package(), "xl/metadata.xml").expect("metadata after"),
        metadata_before.as_slice()
    );
    let text =
        std::str::from_utf8(part_payload(pkg.package(), "xl/worksheets/sheet1.xml").unwrap())
            .unwrap();
    assert!(
        text.contains(r#"<c r="A1" cm="1"><f>_xlfn.SEQUENCE(3)</f></c>"#),
        "{text}"
    );
}

#[test]
fn raw_untouched_formula_separators_and_whitespace_survive_unrelated_edit() {
    let bytes = fixture_with_sheet_xml(
        r#"<row r="1"><c r="A1"><f>SUM( 1 ; 2 )</f><v>3</v></c><c r="B1"><v>1</v></c></row>"#,
    );
    let mut doc = import(&bytes);
    let sheet = sid(&doc, "Sheet1");
    doc.apply_edit(DocumentEdit::set_value(sheet.clone(), addr("C1"), val(5.0)))
        .expect("edit");
    let emitted = emit(&doc, CachedValueMode::PreserveCached);
    let pkg = read_package(&emitted, &Limits::default()).expect("pkg");
    let text =
        std::str::from_utf8(part_payload(pkg.package(), "xl/worksheets/sheet1.xml").unwrap())
            .unwrap();
    assert!(
        text.contains("<f>SUM( 1 ; 2 )</f>"),
        "raw formula preserved: {text}"
    );
    // New formula in same sheet canonicalizes separators.
    doc.apply_formula_text(&sheet, addr("D1"), "=SUM( 1 ; 2 )")
        .expect("formula");
    let emitted = emit(&doc, CachedValueMode::PreserveCached);
    let pkg = read_package(&emitted, &Limits::default()).expect("pkg");
    let text =
        std::str::from_utf8(part_payload(pkg.package(), "xl/worksheets/sheet1.xml").unwrap())
            .unwrap();
    assert!(text.contains("<f>SUM( 1 ; 2 )</f>"));
    assert!(text.contains("<f>SUM(1,2)</f>"), "{text}");
}

#[test]
fn document_package_exposes_vba_metadata_without_ooxml_wrapper() {
    let vba = dummy_vba();
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsm, NamespaceFlavor::Transitional);
    builder.set_vba_project(vba.clone());
    builder.enable_vba_project_signature_marker(b"sig".to_vec());
    builder
        .sheet_mut(0)
        .expect("sheet")
        .set_value("A1", val(1.0))
        .expect("cell");
    let bytes = builder.build().expect("build");
    let doc = import(&bytes);
    let metadata = doc
        .package()
        .vba_project_metadata()
        .expect("vba metadata from document package");
    assert_eq!(metadata.size, vba.len());
    assert_eq!(metadata.sha256, sha256_hex(&vba));
    assert!(metadata.cfb_container);
    assert_eq!(metadata.protection, VbaProjectProtection::ProtectedMarker);
    assert_eq!(
        doc.package().vba_project_part().expect("part").payload(),
        vba.as_slice()
    );
}
