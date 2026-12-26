use super::*;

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
fn inspect_formulas_infers_omitted_r_checks_shared_ranges_and_merges_metadata() {
    let sheet_body = concat!(
        r#"<row r="1">"#,
        r#"<c><f>1+1</f></c>"#,
        r#"<c/>"#,
        r#"<c><f>2+2</f></c>"#,
        r#"<c r="E1" cm="1"><v>9</v></c>"#,
        r#"<c vm="1"><f>3+3</f></c>"#,
        r#"</row>"#,
        r#"<row r="2">"#,
        r#"<c r="A2"><f t="shared" ref="A2:B2" si="0">1+1</f></c>"#,
        r#"<c r="B2"><f t="shared" si="0"/></c>"#,
        r#"<c r="C2"><f t="shared" si="0"/></c>"#,
        r#"<c r="D2"><f t="shared" ref="D2:E2" si="1">1</f></c>"#,
        r#"<c r="E2"><f t="shared" ref="D2:E2" si="1">2</f></c>"#,
        r#"<c r="F2"><f t="shared" si="1"/></c>"#,
        r#"</row>"#,
    );
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder
        .sheet_mut(0)
        .expect("sheet")
        .set_value("Z99", val(0.0))
        .expect("anchor");
    builder.override_part(
        "xl/worksheets/sheet1.xml",
        sheet_xml(sheet_body).into_bytes(),
    );
    builder.add_opaque_part(
        "xl/metadata.xml",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheetMetadata+xml",
        format!(
            r#"<?xml version="1.0"?><metadata xmlns="{MAIN_NS}"><cellMetadata count="1"/></metadata>"#
        )
        .into_bytes(),
    );
    builder.add_opaque_part(
        "xl/sheetMetadata.xml",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheetMetadata+xml",
        format!(
            r#"<?xml version="1.0"?><metadata xmlns="{MAIN_NS}"><cellMetadata count="1"/><valueMetadata count="1"/></metadata>"#
        )
        .into_bytes(),
    );
    let bytes = builder.build().expect("build");
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let inspection = inspect_formula_cells(&package, &Limits::default()).expect("inspect");

    let by_addr = |a1: &str| {
        inspection
            .formulas
            .iter()
            .find(|f| f.addr == addr(a1))
            .expect(a1)
    };
    assert_eq!(by_addr("A1").edit_class, FormulaEditClass::EditableNormal);
    assert_eq!(by_addr("C1").edit_class, FormulaEditClass::EditableNormal);
    assert_eq!(by_addr("F1").edit_class, FormulaEditClass::EditableNormal);
    assert_eq!(
        by_addr("B2").edit_class,
        FormulaEditClass::ConvertibleSharedMember
    );
    assert_eq!(
        by_addr("C2").edit_class,
        FormulaEditClass::ReadOnly,
        "member outside master ref must not be convertible"
    );
    assert_eq!(
        by_addr("F2").edit_class,
        FormulaEditClass::ReadOnly,
        "duplicate masters must not mark member convertible"
    );
    assert_eq!(inspection.metadata.referenced_cm, vec![1]);
    assert_eq!(inspection.metadata.referenced_vm, vec![1]);
    assert_eq!(inspection.metadata.cell_metadata_count, Some(2));
    assert_eq!(inspection.metadata.value_metadata_count, Some(1));
    assert!(
        inspection
            .metadata
            .issues
            .iter()
            .any(|issue| issue.contains("multiple metadata parts")),
        "{:?}",
        inspection.metadata.issues
    );
}

#[test]
fn inspect_formulas_recognizes_xldapr_dynamic_arrays_and_empty_tag_shared_members() {
    let sheet_body = concat!(
        r#"<row r="1">"#,
        r#"<c r="A1" cm="1"><f t="array" ref="A1:A3">_xlfn.SEQUENCE(3)</f><v>1</v></c>"#,
        r#"<c r="B1"><f t="shared" ref="B1:B3" si="0">A1*2</f><v>2</v></c>"#,
        r#"</row>"#,
        r#"<row r="2">"#,
        r#"<c r="A2"><f>1+1</f><v>2</v></c>"#,
        r#"<c r="B2"><f t="shared" si="0"></f><v>4</v></c>"#,
        r#"</row>"#,
        r#"<row r="3">"#,
        r#"<c r="A3"><v>3</v></c>"#,
        r#"<c r="B3"><f t="shared" si="0"> </f><v>6</v></c>"#,
        r#"</row>"#,
    );
    let metadata_xml = format!(
        concat!(
            r#"<?xml version="1.0" encoding="UTF-8"?>"#,
            r#"<metadata xmlns="{ns}" xmlns:xda="http://schemas.microsoft.com/office/spreadsheetml/2017/dynamicarray">"#,
            r#"<metadataTypes count="1"><metadataType name="XLDAPR"/></metadataTypes>"#,
            r#"<futureMetadata name="XLDAPR" count="1"><bk><extLst><ext uri="{{BDBED569-4797-4DF1-A0F4-6AAB3CD982D8}}"><xda:dynamicArrayProperties fDynamic="1"/></ext></extLst></bk></futureMetadata>"#,
            r#"<cellMetadata count="1"><bk><rc t="1" v="0"/></bk></cellMetadata>"#,
            r#"</metadata>"#,
        ),
        ns = MAIN_NS,
    );
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder
        .sheet_mut(0)
        .expect("sheet")
        .set_value("Z99", val(0.0))
        .expect("anchor");
    builder.override_part(
        "xl/worksheets/sheet1.xml",
        sheet_xml(sheet_body).into_bytes(),
    );
    builder.add_opaque_part(
        "xl/metadata.xml",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheetMetadata+xml",
        metadata_xml.into_bytes(),
    );
    let bytes = builder.build().expect("build");
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let inspection = inspect_formula_cells(&package, &Limits::default()).expect("inspect");
    let part = teburu_core::PartName::new("xl/worksheets/sheet1.xml").expect("part");

    let a1 = inspection.get(&part, addr("A1")).expect("A1");
    assert_eq!(a1.form, FormulaFormKind::DynamicArray);
    assert_eq!(a1.edit_class, FormulaEditClass::ReadOnly);
    assert_eq!(a1.cm, Some(1));

    let a2 = inspection.get(&part, addr("A2")).expect("A2");
    assert_eq!(a2.edit_class, FormulaEditClass::ReadOnly);
    assert_eq!(
        a2.reason,
        Some("spill-owned cell inside a dynamic-array range is read-only")
    );

    for cell_ref in ["B2", "B3"] {
        let member = inspection.get(&part, addr(cell_ref)).expect(cell_ref);
        assert_eq!(member.form, FormulaFormKind::SharedMember);
        assert_eq!(
            member.edit_class,
            FormulaEditClass::ConvertibleSharedMember,
            "{cell_ref} should not be treated as a duplicate master: {member:?}"
        );
    }

    // Zero limits must be rejected by validate_formula_metadata.
    let zero_limits = Limits {
        max_xml_depth: 0,
        ..Limits::default()
    };
    let err = validate_formula_metadata(&package, &zero_limits).expect_err("zero limits");
    assert!(matches!(err, OoxmlError::InvalidLimits { .. }), "{err:?}");
}

#[test]
fn import_workbook_fails_closed_on_malformed_or_dtd_metadata_xml() {
    for (label, xml, expect_dtd) in [
        ("dtd", br#"<!DOCTYPE metadata><metadata/>"#.as_slice(), true),
        (
            "malformed",
            br#"<metadata><cellMetadata></metadata>"#.as_slice(),
            false,
        ),
    ] {
        let mut builder =
            WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
        builder
            .sheet_mut(0)
            .expect("sheet")
            .set_value("A1", val(1.0))
            .expect("cell");
        builder.add_opaque_part(
            "xl/metadata.xml",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheetMetadata+xml",
            xml.to_vec(),
        );
        let bytes = builder.build().expect("build");
        let package = read_package(&bytes, &Limits::default()).expect("package");
        let err = teburu_ooxml::import_workbook(&package, &Limits::default())
            .expect_err(&format!("{label} metadata must fail closed"));
        if expect_dtd {
            assert!(matches!(err, OoxmlError::DtdForbidden { .. }), "{err:?}");
        } else {
            assert!(matches!(err, OoxmlError::Xml { .. }), "{err:?}");
        }
    }
}
