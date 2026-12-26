use super::*;

#[test]
fn emit_preserve_cached_preserves_xml_when_raw_formula_text_is_unchanged() {
    let bytes = single_sheet_bytes(&worksheet_xml(
        r#"<row r="1"><c r="A1"><f>1+1</f><v>2</v></c></row>"#,
    ));
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_formula(
        sid,
        a1("A1"),
        Formula::normal("1+1").with_cached_value(CellValue::number(99.0).expect("finite")),
    ))
    .expect("cached-only edit");
    assert!(!doc.changes().is_empty());
    let emitted = emit_ok(&doc, default_options());
    // The worksheet itself is byte-identical (cache preserved); calc metadata
    // may still be marked for recalculation because the workbook has formulas.
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("package");
    let original_pkg = read_package(&bytes, &Limits::default()).expect("orig");
    assert_eq!(
        part_payload(pkg.package(), "xl/worksheets/sheet1.xml"),
        part_payload(original_pkg.package(), "xl/worksheets/sheet1.xml")
    );
    assert!(
        !emitted
            .report
            .modified_parts
            .iter()
            .any(|part| part.part == "xl/worksheets/sheet1.xml")
    );
    assert!(
        emitted
            .report
            .changed_cells
            .iter()
            .any(|cell| cell.addr == a1("A1"))
    );
}

#[test]
fn emit_write_computed_writes_cached_values_and_marks_recalc() {
    let bytes = single_sheet_bytes(&worksheet_xml(
        r#"<row r="1"><c r="A1"><f>1</f><v>1</v></c></row>"#,
    ));
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edits([
        DocumentEdit::set_formula(
            sid.clone(),
            a1("A1"),
            Formula::normal("=1+1").with_cached_value(CellValue::number(2.0).expect("finite")),
        ),
        DocumentEdit::set_formula(
            sid.clone(),
            a1("B1"),
            Formula::normal("=\"a&b\"").with_cached_value(CellValue::text("a&b")),
        ),
        DocumentEdit::set_formula(
            sid.clone(),
            a1("C1"),
            Formula::normal("=TRUE").with_cached_value(CellValue::boolean(true)),
        ),
        DocumentEdit::set_formula(
            sid.clone(),
            a1("D1"),
            Formula::normal("=1/0").with_cached_value(CellValue::error(ExcelError::Div0)),
        ),
        DocumentEdit::set_formula(sid.clone(), a1("E1"), Formula::normal("=1+2")),
    ])
    .expect("edits");
    let emitted = emit_ok(
        &doc,
        EmitOptions {
            cached_values: CachedValueMode::WriteComputed,
        },
    );
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("package");
    let sheet = std::str::from_utf8(
        part_payload(pkg.package(), "xl/worksheets/sheet1.xml").expect("sheet"),
    )
    .expect("utf8");
    assert!(
        sheet.contains(r#"<c r="B1" t="str"><f>"a&amp;b"</f><v>a&amp;b</v></c>"#),
        "{sheet}"
    );
    assert!(
        sheet.contains(r#"<c r="C1" t="b"><f>TRUE</f><v>1</v></c>"#),
        "{sheet}"
    );
    assert!(
        sheet.contains(r#"<c r="D1" t="e"><f>1/0</f><v>#DIV/0!</v></c>"#),
        "{sheet}"
    );
    assert!(sheet.contains(r#"<c r="E1"><f>1+2</f></c>"#), "{sheet}");
    let doc2 = pkg.into_document(&Limits::default()).expect("doc");
    let sid = sheet_id(&doc2);
    assert_eq!(
        doc2.cell(&sid, a1("B1"))
            .and_then(|c| c.cached_value())
            .and_then(CellValue::as_text),
        Some("a&b")
    );
    assert_eq!(
        doc2.cell(&sid, a1("C1"))
            .and_then(|c| c.cached_value())
            .and_then(CellValue::as_bool),
        Some(true)
    );
    assert_eq!(
        doc2.cell(&sid, a1("D1"))
            .and_then(|c| c.cached_value())
            .and_then(CellValue::as_error),
        Some(ExcelError::Div0)
    );
    assert!(emitted.report.recalc_marked);
}

#[test]
fn emit_mark_recalc_drops_cached_value_even_for_unchanged_formula_text() {
    let bytes = single_sheet_bytes(&worksheet_xml(
        r#"<row r="1"><c r="A1"><f>1+1</f><v>2</v></c></row>"#,
    ));
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_formula(
        sid,
        a1("A1"),
        Formula::normal("1+1").with_cached_value(CellValue::number(5.0).expect("finite")),
    ))
    .expect("edit");
    let emitted = emit_ok(
        &doc,
        EmitOptions {
            cached_values: CachedValueMode::MarkRecalc,
        },
    );
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("package");
    let sheet = std::str::from_utf8(
        part_payload(pkg.package(), "xl/worksheets/sheet1.xml").expect("sheet"),
    )
    .expect("utf8");
    assert!(sheet.contains(r#"<c r="A1"><f>1+1</f></c>"#), "{sheet}");
    assert!(!sheet.contains("<v>2</v>"));
}

#[test]
fn emit_blocks_edits_when_fidelity_report_has_blocker() {
    let bytes = single_sheet_bytes(&worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#));
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_value(
        sid,
        a1("A1"),
        CellValue::number(2.0).expect("finite"),
    ))
    .expect("edit");
    let mut fidelity = FidelityReport::new();
    fidelity.add_edit_blocker("digital signature present: edits would invalidate it");
    let doc = doc.with_fidelity(fidelity);
    let error = emit_document(&doc, default_options(), &Limits::default()).expect_err("blocked");
    assert!(
        matches!(error, OoxmlError::UnsupportedEdit { .. }),
        "{error:?}"
    );
}

#[test]
fn emit_prefixed_bom_worksheet_reimports_and_preserves_bom_prefix() {
    let workbook = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><workbook xmlns="{MAIN_NS}" xmlns:r="{REL_PREFIX}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets><calcPr calcId="1"/></workbook>"#
    );
    let sheet_text = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><x:worksheet xmlns:x="{MAIN_NS}"><x:sheetData><x:row r="1"><x:c r="A1"><x:v>1</x:v></x:c></x:row></x:sheetData></x:worksheet>"#
    );
    let mut sheet_bytes = vec![0xEF, 0xBB, 0xBF];
    sheet_bytes.extend_from_slice(sheet_text.as_bytes());
    let bytes = build_xlsx(
        &workbook,
        &[("rId1", "worksheet", "worksheets/sheet1.xml")],
        &[("xl/worksheets/sheet1.xml", sheet_bytes)],
        &[("/xl/worksheets/sheet1.xml", SHEET_CT)],
    );
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_value(
        sid,
        a1("A1"),
        CellValue::number(7.0).expect("finite"),
    ))
    .expect("edit");
    let emitted = emit_ok(&doc, default_options());
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("package");
    let sheet = part_payload(pkg.package(), "xl/worksheets/sheet1.xml").expect("sheet");
    assert!(sheet.starts_with(&[0xEF, 0xBB, 0xBF]));
    let text = std::str::from_utf8(&sheet[3..]).expect("utf8");
    assert!(text.contains("<x:c r=\"A1\"><x:v>7</x:v></x:c>"), "{text}");
    let doc2 = pkg.into_document(&Limits::default()).expect("doc");
    assert_eq!(
        doc2.cell(&sheet_id(&doc2), a1("A1"))
            .and_then(|c| c.value())
            .and_then(CellValue::as_number),
        Some(7.0)
    );
}

#[test]
fn emit_untouched_cell_xml_byte_identical_when_patching_one_cell_in_poi_wild_fixture() {
    let Some(bytes) = read_wild("poi/simple-monthly-budget.xlsx") else {
        return;
    };
    let limits = Limits::default();
    let original_pkg = read_package(&bytes, &limits).expect("wild package");
    let mut doc = original_pkg.clone().into_document(&limits).expect("doc");
    let sid = doc.workbook().sheets()[0].id().clone();
    // Clear an existing cell, change a value, add a new cell/formula.
    let existing_cell = doc.workbook().sheets()[0]
        .data()
        .keys()
        .find(|addr| *addr != a1("A1"))
        .expect("existing cell");
    doc.apply_edits([
        DocumentEdit::set_value(sid.clone(), a1("A1"), CellValue::text("edited title")),
        DocumentEdit::clear(sid.clone(), existing_cell),
        DocumentEdit::set_formula(sid.clone(), a1("Z100"), Formula::normal("SUM(1,2)")),
    ])
    .expect("edits");
    let emitted = emit_document_with_default_options(&doc, &limits).expect("emit wild");
    let emitted_pkg = read_package(&emitted.bytes, &limits).expect("emitted valid");
    let modified: Vec<String> = emitted
        .report
        .modified_parts
        .iter()
        .map(|part| part.part.clone())
        .collect();
    assert_untouched_parts_identical(original_pkg.package(), emitted_pkg.package(), &modified);
    assert!(
        modified
            .iter()
            .any(|name| name == "xl/worksheets/sheet1.xml")
    );
    assert!(modified.iter().any(|name| name == "xl/calcChain.xml"));
    assert!(emitted.report.calc_chain_removed);
    let shared_before =
        part_payload(original_pkg.package(), "xl/sharedStrings.xml").expect("shared");
    let shared_after = part_payload(emitted_pkg.package(), "xl/sharedStrings.xml").expect("shared");
    assert_eq!(shared_before, shared_after);
    let sheet_after = std::str::from_utf8(
        part_payload(emitted_pkg.package(), "xl/worksheets/sheet1.xml").expect("sheet"),
    )
    .expect("utf8");
    assert!(sheet_after.contains(r#"<is><t>edited title</t></is>"#));
    assert!(sheet_after.contains("<f>SUM(1,2)</f>"));
    assert!(!sheet_after.contains("shared"));
    // Wild drawing/chart/table/customXml parts remain byte-identical.
    for part in [
        "xl/charts/chart1.xml",
        "xl/drawings/drawing1.xml",
        "xl/tables/table1.xml",
        "xl/tables/table2.xml",
        "customXml/item1.xml",
        "xl/printerSettings/printerSettings1.bin",
    ] {
        if let (Some(before), Some(after)) = (
            part_payload(original_pkg.package(), part),
            part_payload(emitted_pkg.package(), part),
        ) {
            assert_eq!(before, after, "{part}");
        }
    }
    let doc2 = emitted_pkg.into_document(&limits).expect("reimport doc");
    let sid2 = sheet_id(&doc2);
    assert_eq!(
        doc2.cell(&sid2, a1("A1"))
            .and_then(|c| c.value())
            .and_then(CellValue::as_text),
        Some("edited title")
    );
    // The cleared cell is styled in this workbook, so it stays as a styled blank.
    let baseline = original_pkg.into_document(&limits).expect("doc");
    let style = baseline
        .cell(&sid, existing_cell)
        .and_then(teburu_core::Cell::style_index);
    assert!(style.is_some());
    let cleared = doc2.cell(&sid2, existing_cell).expect("styled blank");
    assert_eq!(cleared.value(), Some(&CellValue::Empty));
    assert_eq!(cleared.style_index(), style);
    assert_eq!(
        doc2.cell(&sid2, a1("Z100"))
            .and_then(|c| c.formula())
            .map(Formula::raw_text),
        Some("SUM(1,2)")
    );
}

#[test]
fn emit_minimal_wild_fixture_edits_add_cell_and_preserve_all_other_parts() {
    let Some(bytes) = read_wild("opencalc/minimal.xlsx") else {
        return;
    };
    let limits = Limits::default();
    let original_pkg = read_package(&bytes, &limits).expect("wild package");
    let mut doc = original_pkg.clone().into_document(&limits).expect("doc");
    let sid = sheet_id(&doc);
    doc.apply_edits([
        DocumentEdit::set_value(
            sid.clone(),
            a1("A1"),
            CellValue::number(99.0).expect("finite"),
        ),
        DocumentEdit::set_value(sid, a1("B2"), CellValue::text("added")),
    ])
    .expect("edits");
    let emitted = emit_ok(&doc, default_options());
    let emitted_pkg = read_package(&emitted.bytes, &limits).expect("emitted");
    let modified: Vec<String> = emitted
        .report
        .modified_parts
        .iter()
        .map(|part| part.part.clone())
        .collect();
    assert_eq!(modified, vec!["xl/worksheets/sheet1.xml".to_owned()]);
    assert_eq!(
        part_payload(emitted_pkg.package(), "xl/workbook.xml"),
        part_payload(original_pkg.package(), "xl/workbook.xml")
    );
    assert_untouched_parts_identical(original_pkg.package(), emitted_pkg.package(), &modified);
    let text = std::str::from_utf8(
        part_payload(emitted_pkg.package(), "xl/worksheets/sheet1.xml").expect("sheet"),
    )
    .expect("utf8");
    assert!(text.contains(r#"<c r="A1" t="n"><v>99</v></c>"#), "{text}");
    assert!(
        text.contains(r#"<c r="B2" t="inlineStr"><is><t>added</t></is></c>"#),
        "{text}"
    );
}

#[test]
fn emit_multi_sheet_owned_document_keeps_untouched_worksheet_replay_non_resident() {
    let workbook = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="{MAIN_NS}" xmlns:r="{REL_PREFIX}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/><sheet name="Sheet2" sheetId="2" r:id="rId2"/></sheets></workbook>"#
    );
    let sheet1 = worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#).into_bytes();
    let sheet2 = worksheet_xml(r#"<row r="1"><c r="A1"><v>2</v></c></row>"#).into_bytes();
    let bytes = build_xlsx(
        &workbook,
        &[
            ("rId1", "worksheet", "worksheets/sheet1.xml"),
            ("rId2", "worksheet", "worksheets/sheet2.xml"),
        ],
        &[
            ("xl/worksheets/sheet1.xml", sheet1),
            ("xl/worksheets/sheet2.xml", sheet2),
        ],
        &[
            ("/xl/worksheets/sheet1.xml", SHEET_CT),
            ("/xl/worksheets/sheet2.xml", SHEET_CT),
        ],
    );
    let limits = Limits::default();
    let (_, mut doc) = teburu_ooxml::read_document_owned(bytes, &limits).expect("owned doc");
    let sheet1_part = doc
        .package()
        .part_by_name("xl/worksheets/sheet1.xml")
        .expect("sheet1");
    let sheet2_part = doc
        .package()
        .part_by_name("xl/worksheets/sheet2.xml")
        .expect("sheet2");
    assert!(!sheet1_part.is_payload_resident());
    assert!(!sheet2_part.is_payload_resident());

    let sid1 = doc.workbook().sheets()[0].id().clone();
    doc.apply_edit(DocumentEdit::set_value(
        sid1,
        a1("A1"),
        CellValue::number(42.0).expect("finite"),
    ))
    .expect("edit");
    let emitted = emit_ok(&doc, default_options());
    assert_eq!(
        emitted
            .report
            .modified_parts
            .iter()
            .map(|p| p.part.as_str())
            .collect::<Vec<_>>(),
        vec!["xl/worksheets/sheet1.xml"]
    );
    // Untouched sheet2 must remain non-resident (never decompressed or cached).
    assert!(
        !doc.package()
            .part_by_name("xl/worksheets/sheet2.xml")
            .expect("sheet2")
            .is_payload_resident(),
        "F1 emit unexpectedly materialized untouched worksheet payload"
    );
}
