use super::*;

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
