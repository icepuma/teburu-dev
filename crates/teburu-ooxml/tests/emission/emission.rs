use super::*;

#[test]
fn emit_f0_returns_exact_original_archive_for_unmodified_document() {
    let bytes = single_sheet_bytes(&worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#));
    let doc = import_doc(&bytes);
    let emitted = emit_ok(&doc, default_options());
    assert_eq!(emitted.bytes, bytes);
    assert!(emitted.report.pass_through);
    assert!(emitted.report.f0_byte_identical);
    assert!(emitted.report.output_equals_original);
    assert!(emitted.report.modified_parts.is_empty());
    assert!(emitted.report.changed_cells.is_empty());
    assert_eq!(
        emitted.report.original_archive_sha256.as_deref(),
        Some(teburu_core::sha256_hex(&bytes).as_str())
    );
    assert_eq!(
        emitted.report.output_sha256,
        teburu_core::sha256_hex(&bytes)
    );
    assert!(emitted.bytes().len() == bytes.len());
    assert!(emitted.report().pass_through);
}

#[test]
fn borrowed_emission_validates_limits_and_owns_patched_bytes() {
    let bytes = single_sheet_bytes(&worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#));
    let mut doc = import_doc(&bytes);
    let invalid = Limits::default().with_max_cells(0);
    assert!(matches!(
        emit_document_borrowed(&doc, default_options(), &invalid),
        Err(OoxmlError::InvalidLimits { .. })
    ));
    doc.apply_edit(DocumentEdit::set_value(
        sheet_id(&doc),
        a1("A1"),
        CellValue::Number(7.0),
    ))
    .unwrap();
    let view = emit_document_borrowed(&doc, default_options(), &Limits::default()).unwrap();
    assert!(matches!(view.bytes, std::borrow::Cow::Owned(_)));
    assert!(!view.report.pass_through);
    assert_ne!(view.bytes.as_ref(), bytes.as_slice());
    let ptr = view.bytes.as_ptr();
    let detached = view.into_owned();
    assert_eq!(detached.bytes.as_ptr(), ptr);
    assert_eq!(detached, emit_ok(&doc, default_options()));
    let updated = import_doc(&detached.bytes);
    assert_eq!(
        updated.cell(&sheet_id(&updated), a1("A1")).unwrap().value(),
        Some(&CellValue::Number(7.0))
    );
}

#[test]
fn emit_f0_ignores_runtime_overlays_and_returns_original_bytes() {
    let bytes = single_sheet_bytes(&worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#));
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.set_overlay(
        &sid,
        a1("A1"),
        CellValue::number(99.0).expect("finite"),
        teburu_core::OverlayKind::RuntimeInput,
    )
    .expect("overlay");
    assert!(doc.has_overlays());
    let view = emit_document_borrowed(&doc, default_options(), &Limits::default()).unwrap();
    assert!(matches!(view.bytes, std::borrow::Cow::Borrowed(_)));
    let emitted = emit_ok(&doc, default_options());
    assert_eq!(view.report, emitted.report);
    assert_eq!(emitted.bytes, bytes);
    assert!(emitted.report.pass_through);
    assert!(emitted.report.f0_byte_identical);
}

#[test]
fn emit_edit_then_revert_returns_original_archive_exactly() {
    let bytes = single_sheet_bytes(&worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#));
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_value(
        sid.clone(),
        a1("A1"),
        CellValue::number(2.0).expect("finite"),
    ))
    .expect("edit");
    doc.apply_edit(DocumentEdit::set_value(
        sid,
        a1("A1"),
        CellValue::number(1.0).expect("finite"),
    ))
    .expect("revert");
    assert!(doc.changes().is_empty());
    let emitted = emit_ok(&doc, default_options());
    assert_eq!(emitted.bytes, bytes);
    assert!(emitted.report.pass_through);
    assert_eq!(emitted.report.changed_cells.len(), 0);
}

#[test]
fn emit_rich_workbook_applies_edits_preserves_untouched_parts_and_calc_metadata() {
    let (bytes, _extras) = rich_workbook_fixture();
    let limits = Limits::default();
    let package = read_package(&bytes, &limits).expect("package");
    let mut doc = package.into_document(&limits).expect("doc");
    assert!(doc.is_f0_eligible());
    let sid = sheet_id(&doc);
    doc.apply_edits([
        DocumentEdit::set_value(
            sid.clone(),
            a1("A1"),
            CellValue::number(42.0).expect("finite"),
        ),
        DocumentEdit::set_formula(sid.clone(), a1("C2"), Formula::normal("=SUM(A1:B1)")),
        DocumentEdit::clear(sid.clone(), a1("A2")),
        DocumentEdit::set_value(sid, a1("D3"), CellValue::text("new & <text>")),
    ])
    .expect("batch edits");

    let emitted = emit_ok(&doc, default_options());
    assert_ne!(emitted.bytes, bytes);
    assert!(!emitted.report.f0_byte_identical);
    assert!(!emitted.report.output_equals_original);
    assert_eq!(emitted.report.changed_cells.len(), 4);
    assert!(
        emitted
            .report
            .changed_cells
            .iter()
            .any(|cell| cell.sheet_name == "Sheet1" && cell.addr == a1("C2"))
    );
    let modified_names: Vec<String> = emitted
        .report
        .modified_parts
        .iter()
        .map(|part| part.part.clone())
        .collect();
    for expected in [
        "xl/worksheets/sheet1.xml",
        "xl/workbook.xml",
        "xl/_rels/workbook.xml.rels",
        "[Content_Types].xml",
        "xl/calcChain.xml",
    ] {
        assert!(
            modified_names.iter().any(|name| name == expected),
            "expected {expected} in {modified_names:?}"
        );
    }
    assert!(emitted.report.calc_metadata_updated);
    assert!(emitted.report.calc_chain_removed);
    assert!(emitted.report.recalc_marked);
    assert!(emitted.report.vba_project_preserved);
    assert_eq!(
        emitted.report.vba_project_sha256,
        Some(teburu_core::sha256_hex(b"VBA-PROJECT-BYTES-\x00\xFF"))
    );
    assert!(!emitted.report.excel_acceptance_verified);

    let emitted_pkg = read_package(&emitted.bytes, &limits).expect("emitted archive valid");
    let original_pkg = read_package(&bytes, &limits).expect("original package");
    assert_untouched_parts_identical(
        original_pkg.package(),
        emitted_pkg.package(),
        &modified_names,
    );
    assert!(part_payload(emitted_pkg.package(), "xl/calcChain.xml").is_none());
    let workbook_after =
        std::str::from_utf8(part_payload(emitted_pkg.package(), "xl/workbook.xml").expect("wb"))
            .expect("utf8");
    assert!(workbook_after.contains(r#"calcMode="manual""#));
    assert!(workbook_after.contains(r#"iterate="1""#));
    assert!(workbook_after.contains(r#"iterateCount="17""#));
    assert!(workbook_after.contains(r#"iterateDelta="0.0005""#));
    assert!(workbook_after.contains(r#"calcId="171027""#));
    assert!(workbook_after.contains(r#"fullCalcOnLoad="1""#));
    assert!(workbook_after.contains(r#"forceFullCalc="1""#));
    assert!(workbook_after.contains("<!-- workbook comment -->"));
    assert!(workbook_after.contains("<?wb-pi keep=\"yes\"?>"));
    assert!(workbook_after.contains(r#"<x15:opaque/>"#));
    let rels_after = std::str::from_utf8(
        part_payload(emitted_pkg.package(), "xl/_rels/workbook.xml.rels").expect("rels"),
    )
    .expect("utf8");
    assert!(!rels_after.contains("calcChain"));
    assert!(rels_after.contains("worksheets/sheet1.xml"));
    let ct_after = std::str::from_utf8(
        part_payload(emitted_pkg.package(), "[Content_Types].xml").expect("ct"),
    )
    .expect("utf8");
    assert!(!ct_after.contains("calcChain"));
    assert!(ct_after.contains("<!-- ct comment -->"));
    let sheet_after = std::str::from_utf8(
        part_payload(emitted_pkg.package(), "xl/worksheets/sheet1.xml").expect("sheet"),
    )
    .expect("utf8");
    assert!(sheet_after.contains("<!-- sheet comment -->"));
    assert!(sheet_after.contains(r#"<c r="A1" s="1" customCell="keep"><v>42</v></c>"#));
    assert!(sheet_after.contains(r#"<f>SUM(A1:B1)</f>"#));
    assert!(sheet_after.contains("new &amp; &lt;text&gt;"));
    assert!(sheet_after.contains(r#"<mergeCell ref="A1:A2"/>"#));
    assert!(sheet_after.contains("<x14ac:opaque>token</x14ac:opaque>"));
    assert!(!sheet_after.contains(r#"r="A2""#));

    let workbook = import_workbook(&emitted_pkg, &limits).expect("reimport");
    assert_eq!(
        workbook
            .sheet(workbook.sheets()[0].id())
            .expect("sheet")
            .cell_count(),
        4
    );
    let workbook_doc = emitted_pkg.into_document(&limits).expect("doc");
    let sid2 = sheet_id(&workbook_doc);
    assert_eq!(
        workbook_doc
            .cell(&sid2, a1("A1"))
            .and_then(|cell| cell.value())
            .and_then(CellValue::as_number),
        Some(42.0)
    );
    assert_eq!(
        workbook_doc
            .cell(&sid2, a1("C2"))
            .and_then(|cell| cell.formula())
            .map(Formula::raw_text),
        Some("SUM(A1:B1)")
    );
    assert!(workbook_doc.cell(&sid2, a1("A2")).is_none());
    assert_eq!(
        workbook_doc
            .cell(&sid2, a1("D3"))
            .and_then(|cell| cell.value())
            .and_then(CellValue::as_text),
        Some("new & <text>")
    );
    assert_eq!(
        workbook_doc
            .cell(&sid2, a1("A1"))
            .and_then(teburu_core::Cell::style_index),
        Some(1)
    );

    // Deterministic repeated emission.
    let again = emit_ok(&doc, default_options());
    assert_eq!(again.bytes, emitted.bytes);
    assert_eq!(again.report, emitted.report);
}

#[test]
fn emit_value_edit_on_formula_workbook_marks_recalculation() {
    let bytes = single_sheet_bytes(&worksheet_xml(
        r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><f>A1*2</f><v>2</v></c></row>"#,
    ));
    let doc0 = import_doc(&bytes);
    let sid = sheet_id(&doc0);
    // Minimal workbook has no calcPr; emission inserts one.
    let mut doc = doc0;
    doc.apply_edit(DocumentEdit::set_value(
        sid,
        a1("A1"),
        CellValue::number(3.0).expect("finite"),
    ))
    .expect("edit");
    let emitted = emit_ok(&doc, default_options());
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("package");
    let workbook_xml =
        std::str::from_utf8(part_payload(pkg.package(), "xl/workbook.xml").expect("workbook"))
            .expect("utf8");
    assert!(workbook_xml.contains(r#"<calcPr fullCalcOnLoad="1" forceFullCalc="1"/>"#));
    assert!(emitted.report.calc_metadata_updated);
    assert!(emitted.report.recalc_marked);
    let doc2 = pkg.into_document(&Limits::default()).expect("doc");
    let sid = sheet_id(&doc2);
    assert_eq!(
        doc2.cell(&sid, a1("B1"))
            .and_then(|cell| cell.formula())
            .and_then(Formula::cached_value)
            .and_then(CellValue::as_number),
        Some(2.0)
    );
}

#[test]
fn emit_value_edit_on_formula_free_workbook_leaves_workbook_xml_untouched() {
    let bytes = single_sheet_bytes(&worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#));
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_value(
        sid,
        a1("B2"),
        CellValue::number(5.0).expect("finite"),
    ))
    .expect("edit");
    let emitted = emit_ok(&doc, default_options());
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("package");
    let original = read_package(&bytes, &Limits::default()).expect("original");
    assert_eq!(
        part_payload(pkg.package(), "xl/workbook.xml"),
        part_payload(original.package(), "xl/workbook.xml")
    );
    assert_eq!(
        part_payload(pkg.package(), "xl/_rels/workbook.xml.rels"),
        part_payload(original.package(), "xl/_rels/workbook.xml.rels")
    );
    assert!(!emitted.report.calc_metadata_updated);
    assert!(!emitted.report.recalc_marked);
    assert!(!emitted.report.calc_chain_removed);
}

#[test]
fn emit_calc_pr_absent_is_inserted_before_ext_lst_and_preserves_other_bytes() {
    let workbook = format!(
        r#"<?xml version="1.0"?><workbook xmlns="{MAIN_NS}" xmlns:r="{REL_PREFIX}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets><extLst><ext uri="{{E}}"><m xmlns="urn:m">x</m></ext></extLst></workbook>"#
    );
    let bytes = build_xlsx(
        &workbook,
        &[("rId1", "worksheet", "worksheets/sheet1.xml")],
        &[(
            "xl/worksheets/sheet1.xml",
            worksheet_xml(r#"<row r="1"><c r="A1"><f>1+1</f><v>2</v></c></row>"#).into_bytes(),
        )],
        &[("/xl/worksheets/sheet1.xml", SHEET_CT)],
    );
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_formula(
        sid,
        a1("A1"),
        Formula::normal("2+2"),
    ))
    .expect("edit");
    let emitted = emit_ok(&doc, default_options());
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("package");
    let wb = std::str::from_utf8(part_payload(pkg.package(), "xl/workbook.xml").expect("wb"))
        .expect("utf8");
    let calc_pos = wb
        .find("<calcPr fullCalcOnLoad=\"1\" forceFullCalc=\"1\"/>")
        .expect("calcPr");
    let ext_pos = wb.find("<extLst>").expect("extLst");
    assert!(calc_pos < ext_pos);
    assert!(wb.contains(r#"<m xmlns="urn:m">x</m>"#));
}

#[test]
fn emit_calc_pr_strict_prefixed_workbook_insert_uses_root_prefix() {
    let workbook = format!(
        r#"<?xml version="1.0"?><x:workbook xmlns:x="{STRICT_NS}" xmlns:r="{STRICT_REL_PREFIX}"><x:sheets><x:sheet name="Sheet1" sheetId="1" r:id="rId1"/></x:sheets></x:workbook>"#
    );
    let sheet = format!(
        r#"<?xml version="1.0"?><x:worksheet xmlns:x="{STRICT_NS}"><x:sheetData><x:row r="1"><x:c r="A1"><x:f>1+1</x:f><x:v>2</x:v></x:c></x:row></x:sheetData></x:worksheet>"#
    );
    let bytes = build_xlsx_with(
        WORKBOOK_CT,
        STRICT_NS,
        STRICT_REL_PREFIX,
        &workbook,
        &[("rId1", "worksheet", "worksheets/sheet1.xml")],
        &[("xl/worksheets/sheet1.xml", sheet.into_bytes())],
        &[("/xl/worksheets/sheet1.xml", SHEET_CT)],
    );
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_formula(
        sid,
        a1("A1"),
        Formula::normal("3+3"),
    ))
    .expect("edit");
    let emitted = emit_ok(&doc, default_options());
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("strict package");
    assert_eq!(
        pkg.namespace_flavor(),
        teburu_ooxml::NamespaceFlavor::Strict
    );
    let wb = std::str::from_utf8(part_payload(pkg.package(), "xl/workbook.xml").expect("wb"))
        .expect("utf8");
    assert!(
        wb.contains(r#"<x:calcPr fullCalcOnLoad="1" forceFullCalc="1"/>"#),
        "{wb}"
    );
    let sheet_xml = std::str::from_utf8(
        part_payload(pkg.package(), "xl/worksheets/sheet1.xml").expect("sheet"),
    )
    .expect("utf8");
    assert!(sheet_xml.contains("<x:f>3+3</x:f>"));
}

#[test]
fn emit_calc_pr_already_marked_is_left_byte_identical() {
    let workbook = format!(
        r#"<?xml version="1.0"?>
<!-- keep --><workbook xmlns="{MAIN_NS}" xmlns:r="{REL_PREFIX}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets><calcPr calcId="99" calcMode="auto" fullCalcOnLoad="1" forceFullCalc="1"/></workbook>"#
    );
    let bytes = build_xlsx(
        &workbook,
        &[("rId1", "worksheet", "worksheets/sheet1.xml")],
        &[(
            "xl/worksheets/sheet1.xml",
            worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#).into_bytes(),
        )],
        &[("/xl/worksheets/sheet1.xml", SHEET_CT)],
    );
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_value(
        sid,
        a1("A1"),
        CellValue::number(2.0).expect("finite"),
    ))
    .expect("edit");
    // Force calc-affecting through a formula cell edit? This workbook has no
    // formula, so add a formula edit too.
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_formula(
        sid,
        a1("B1"),
        Formula::normal("1+1"),
    ))
    .expect("formula edit");
    let emitted = emit_ok(&doc, default_options());
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("package");
    let original = read_package(&bytes, &Limits::default()).expect("orig");
    assert_eq!(
        part_payload(pkg.package(), "xl/workbook.xml"),
        part_payload(original.package(), "xl/workbook.xml")
    );
    assert!(!emitted.report.calc_metadata_updated);
    assert!(emitted.report.recalc_marked);
    assert!(
        emitted
            .report
            .notes
            .iter()
            .any(|n| n.contains("already marks"))
    );
}

#[test]
fn emit_calc_chain_removal_preserves_surrounding_relationship_and_content_type_xml() {
    let workbook = format!(
        r#"<?xml version="1.0"?><workbook xmlns="{MAIN_NS}" xmlns:r="{REL_PREFIX}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets><calcPr calcId="1"/></workbook>"#
    );
    let mut entries: Vec<(String, Vec<u8>)> = vec![
        (
            "[Content_Types].xml".to_owned(),
            format!(
                r#"<?xml version="1.0"?>
<!-- c --><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="{WORKBOOK_CT}"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="{SHEET_CT}"/><!-- before chain --><Override PartName="/xl/calcChain.xml" ContentType="{CALC_CHAIN_CT}"/><!-- after chain --></Types>"#
            )
            .into_bytes(),
        ),
        ("_rels/.rels".to_owned(), root_rels(REL_PREFIX).into_bytes()),
        (
            "xl/_rels/workbook.xml.rels".to_owned(),
            format!(
                r#"<?xml version="1.0"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><!-- keep1 --><Relationship Id="rId1" Type="{REL_PREFIX}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId4" Type="{REL_PREFIX}/calcChain" Target="calcChain.xml"/><!-- keep2 --></Relationships>"#
            )
            .into_bytes(),
        ),
        ("xl/workbook.xml".to_owned(), workbook.into_bytes()),
        (
            "xl/worksheets/sheet1.xml".to_owned(),
            worksheet_xml(r#"<row r="1"><c r="A1"><f>1+1</f><v>2</v></c></row>"#).into_bytes(),
        ),
        (
            "xl/calcChain.xml".to_owned(),
            format!(r#"<calcChain xmlns="{MAIN_NS}"><c r="A1" i="1"/></calcChain>"#).into_bytes(),
        ),
    ];
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let bytes = zip_entries(&entries);
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_formula(
        sid,
        a1("A1"),
        Formula::normal("2+2"),
    ))
    .expect("edit");
    let emitted = emit_ok(&doc, default_options());
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("valid emitted");
    let rels = std::str::from_utf8(
        part_payload(pkg.package(), "xl/_rels/workbook.xml.rels").expect("rels"),
    )
    .expect("utf8");
    assert!(rels.contains("<!-- keep1 -->"));
    assert!(rels.contains("<!-- keep2 -->"));
    assert!(!rels.contains("calcChain"));
    assert!(rels.contains("worksheets/sheet1.xml"));
    let ct = std::str::from_utf8(part_payload(pkg.package(), "[Content_Types].xml").expect("ct"))
        .expect("utf8");
    assert!(ct.contains("<!-- before chain -->"));
    assert!(ct.contains("<!-- after chain -->"));
    assert!(!ct.contains("calcChain"));
    assert!(ct.contains("spreadsheetml.worksheet+xml"));
}

#[test]
fn emit_preserve_cached_formula_preserves_untouched_cache_and_drops_changed_cache() {
    let bytes = single_sheet_bytes(&worksheet_xml(
        r#"<row r="1"><c r="A1"><f>1+1</f><v>2</v></c><c r="B1"><f>2+2</f><v>4</v></c></row>"#,
    ));
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    // Changed formula with supplied cached value: default mode must not write it.
    doc.apply_edit(DocumentEdit::set_formula(
        sid.clone(),
        a1("A1"),
        Formula::normal("3+3").with_cached_value(CellValue::number(6.0).expect("finite")),
    ))
    .expect("edit formula");
    let emitted = emit_document_with_default_options(&doc, &Limits::default()).expect("emit");
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("package");
    let sheet = std::str::from_utf8(
        part_payload(pkg.package(), "xl/worksheets/sheet1.xml").expect("sheet"),
    )
    .expect("utf8");
    assert!(sheet.contains(r#"<c r="A1"><f>3+3</f></c>"#), "{sheet}");
    assert!(
        sheet.contains(r#"<c r="B1"><f>2+2</f><v>4</v></c>"#),
        "{sheet}"
    );
    let doc = pkg.into_document(&Limits::default()).expect("doc");
    let sid = sheet_id(&doc);
    assert_eq!(
        doc.cell(&sid, a1("B1"))
            .and_then(|cell| cell.cached_value())
            .and_then(CellValue::as_number),
        Some(4.0)
    );
    assert!(
        doc.cell(&sid, a1("A1"))
            .and_then(|cell| cell.cached_value())
            .is_none()
    );
}
