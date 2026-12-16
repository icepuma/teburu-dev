use super::*;

#[test]
fn emit_wild_shared_formula_cell_is_blocked_while_other_cells_edit() {
    let Some(bytes) = read_wild("poi/TestShiftRowSharedFormula.xlsx") else {
        return;
    };
    let limits = Limits::default();
    let pkg = read_package(&bytes, &limits).expect("package");
    let mut doc = pkg.clone().into_document(&limits).expect("doc");
    let sid = doc.workbook().sheets()[0].id().clone();
    // Locate a shared formula cell from the semantic model.
    let shared_addr = doc
        .workbook()
        .sheets()
        .iter()
        .flat_map(|sheet| sheet.data().iter())
        .find_map(|(addr, cell)| {
            cell.formula()
                .filter(|formula| formula.kind().is_shared())
                .map(|_| addr)
        });
    let Some(shared_addr) = shared_addr else {
        return;
    };
    let error = doc
        .apply_edit(DocumentEdit::set_value(
            sid.clone(),
            shared_addr,
            CellValue::number(1.0).expect("finite"),
        ))
        .expect_err("core rejects shared formula edit");
    assert!(matches!(
        error,
        teburu_core::DocumentError::UnsupportedEdit { .. }
    ));

    // Direct raw worksheet patcher must fail closed on the shared member too.
    let sheet_xml = std::str::from_utf8(
        part_payload(pkg.package(), "xl/worksheets/sheet1.xml").expect("sheet"),
    )
    .expect("utf8");
    let patch_error = patch_worksheet(
        sheet_xml.as_bytes(),
        &[CellPatch::SetValue {
            addr: shared_addr,
            value: CellValue::number(1.0).expect("finite"),
        }],
        &default_options(),
        &limits,
    )
    .expect_err("raw patcher must fail closed on shared formula member");
    assert!(
        matches!(patch_error, OoxmlError::UnsupportedEdit { .. }),
        "{patch_error:?}"
    );

    // Edit a non-shared cell; emission must preserve shared formula tokens
    // byte-for-byte.
    let mut patcher_doc = doc.clone();
    patcher_doc
        .apply_edit(DocumentEdit::set_value(
            sid,
            a1("ZZ999"),
            CellValue::number(7.0).expect("finite"),
        ))
        .expect("non-shared edit");
    let emitted = emit_document_with_default_options(&patcher_doc, &limits).expect("emit");
    let emitted_pkg = read_package(&emitted.bytes, &limits).expect("valid");
    let sheet_after = std::str::from_utf8(
        part_payload(emitted_pkg.package(), "xl/worksheets/sheet1.xml").expect("sheet"),
    )
    .expect("utf8");
    assert!(sheet_after.contains(r#"t="shared""#));
    let reimported = import_workbook(&emitted_pkg, &limits).expect("reimport");
    assert!(
        reimported.sheets()[0]
            .data()
            .iter()
            .any(|(_, cell)| cell.formula().is_some_and(|f| f.kind().is_shared()))
    );
}

#[test]
fn emit_wild_array_fixture_preserves_array_formula_while_editing_other_cell() {
    let Some(bytes) = read_wild("opencalc/xlsxwriter-array.xlsx") else {
        return;
    };
    let limits = Limits::default();
    let original_pkg = read_package(&bytes, &limits).expect("package");
    let mut doc = original_pkg.clone().into_document(&limits).expect("doc");
    let sid = sheet_id(&doc);
    let error = doc
        .apply_edit(DocumentEdit::set_value(
            sid.clone(),
            a1("D1"),
            CellValue::number(9.0).expect("finite"),
        ))
        .expect_err("core rejects array formula edit");
    assert!(matches!(
        error,
        teburu_core::DocumentError::UnsupportedEdit { .. }
    ));
    doc.apply_edit(DocumentEdit::set_value(
        sid,
        a1("A1"),
        CellValue::number(100.0).expect("finite"),
    ))
    .expect("edit A1");
    let emitted = emit_ok(&doc, default_options());
    let emitted_pkg = read_package(&emitted.bytes, &limits).expect("valid");
    let modified: Vec<String> = emitted
        .report
        .modified_parts
        .iter()
        .map(|part| part.part.clone())
        .collect();
    assert_untouched_parts_identical(original_pkg.package(), emitted_pkg.package(), &modified);
    let sheet = std::str::from_utf8(
        part_payload(emitted_pkg.package(), "xl/worksheets/sheet1.xml").expect("sheet"),
    )
    .expect("utf8");
    assert!(
        sheet.contains(r#"<f t="array" ref="D1">SUM(A1:A3*B1:B3)</f><v>0</v>"#),
        "{sheet}"
    );
    assert!(sheet.contains(r#"<c r="A1"><v>100</v></c>"#));
    let workbook = import_workbook(&emitted_pkg, &limits).expect("reimport");
    assert!(
        workbook.sheets()[0]
            .data()
            .iter()
            .any(|(_, cell)| cell.formula().is_some_and(|f| f.kind().is_array()))
    );
}

#[test]
fn emit_wild_umya_prefixed_bom_fixture_roundtrips_with_untouched_parts() {
    let Some(bytes) = read_wild("umya/59021.xlsx") else {
        return;
    };
    let limits = Limits::default();
    let original_pkg = read_package(&bytes, &limits).expect("package");
    let mut doc = original_pkg.clone().into_document(&limits).expect("doc");
    let sheet = doc.workbook().sheets()[0].clone();
    let sid = sheet.id().clone();
    let existing = sheet.data().iter().next().map(|(addr, _)| addr);
    let target = existing.unwrap_or_else(|| a1("A1"));
    doc.apply_edit(DocumentEdit::set_value(
        sid,
        target,
        CellValue::number(123.0).expect("finite"),
    ))
    .expect("edit");
    let emitted = emit_ok(&doc, default_options());
    let emitted_pkg = read_package(&emitted.bytes, &limits).expect("valid");
    let modified: Vec<String> = emitted
        .report
        .modified_parts
        .iter()
        .map(|part| part.part.clone())
        .collect();
    assert_untouched_parts_identical(original_pkg.package(), emitted_pkg.package(), &modified);
    let doc2 = emitted_pkg.into_document(&limits).expect("reimport");
    let sid2 = sheet_id(&doc2);
    assert_eq!(
        doc2.cell(&sid2, target)
            .and_then(|c| c.value())
            .and_then(CellValue::as_number),
        Some(123.0)
    );
}

#[test]
fn emit_macro_enabled_and_template_packages_preserve_vba_and_content_types() {
    for (ct, namespace, rel_prefix) in [
        (XLSM_CT, MAIN_NS, REL_PREFIX),
        (XLTX_CT, MAIN_NS, REL_PREFIX),
    ] {
        let workbook = format!(
            r#"<?xml version="1.0"?><workbook xmlns="{namespace}" xmlns:r="{rel_prefix}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#
        );
        let vba = b"vba-bytes-\x00\x01\xFF".to_vec();
        let bytes = build_xlsx_with(
            ct,
            namespace,
            rel_prefix,
            &workbook,
            &[("rId1", "worksheet", "worksheets/sheet1.xml")],
            &[
                (
                    "xl/worksheets/sheet1.xml",
                    worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#).into_bytes(),
                ),
                ("xl/vbaProject.bin", vba.clone()),
            ],
            &[("/xl/worksheets/sheet1.xml", SHEET_CT)],
        );
        let mut doc = import_doc(&bytes);
        let sid = sheet_id(&doc);
        doc.apply_edit(DocumentEdit::set_value(
            sid,
            a1("A1"),
            CellValue::number(9.0).expect("finite"),
        ))
        .expect("edit");
        let emitted = emit_ok(&doc, default_options());
        let pkg = read_package(&emitted.bytes, &Limits::default()).expect("valid");
        assert_eq!(pkg.package().vba_project_bytes(), Some(vba.as_slice()));
        assert!(emitted.report.vba_project_preserved);
        assert_eq!(
            emitted.report.vba_project_sha256,
            Some(teburu_core::sha256_hex(&vba))
        );
        assert_eq!(pkg.kind().content_type(), ct);
    }
}

#[test]
fn emit_utf16_worksheet_package_roundtrips() {
    let workbook = format!(
        r#"<?xml version="1.0"?><workbook xmlns="{MAIN_NS}" xmlns:r="{REL_PREFIX}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#
    );
    let sheet_str = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?><worksheet xmlns="{MAIN_NS}"><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData></worksheet>"#
    );
    let bytes = build_xlsx(
        &workbook,
        &[("rId1", "worksheet", "worksheets/sheet1.xml")],
        &[("xl/worksheets/sheet1.xml", utf16le_with_bom(&sheet_str))],
        &[("/xl/worksheets/sheet1.xml", SHEET_CT)],
    );
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_value(
        sid,
        a1("A1"),
        CellValue::text("utf16 text"),
    ))
    .expect("edit");
    let emitted = emit_ok(&doc, default_options());
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("valid");
    let sheet = part_payload(pkg.package(), "xl/worksheets/sheet1.xml").expect("sheet");
    assert!(sheet.starts_with(&[0xFF, 0xFE]));
    let decoded = decode_utf16le(sheet);
    assert!(decoded.contains("utf16 text"));
    let doc2 = pkg.into_document(&Limits::default()).expect("doc");
    assert_eq!(
        doc2.cell(&sheet_id(&doc2), a1("A1"))
            .and_then(|c| c.value())
            .and_then(CellValue::as_text),
        Some("utf16 text")
    );
}

#[test]
fn emit_fails_closed_on_malformed_worksheet_missing_sheet_part_and_limits() {
    // Malformed worksheet part: construct document with same workbook model.
    let valid_bytes =
        single_sheet_bytes(&worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#));
    let valid_doc = import_doc(&valid_bytes);
    let workbook = valid_doc.workbook().clone();
    let sid = sheet_id(&valid_doc);
    let malformed_sheet =
        format!(r#"<worksheet xmlns="{MAIN_NS}"><sheetData><row r="1"><c r="A1">"#);
    let malformed_bytes = single_sheet_bytes(&malformed_sheet);
    let malformed_pkg = read_package(&malformed_bytes, &Limits::default()).expect("zip package");
    let mut malformed_doc = teburu_core::WorkbookDocument::new(
        malformed_pkg.package().clone(),
        workbook.clone(),
        Limits::default(),
    )
    .expect("core doc");
    malformed_doc
        .apply_edit(DocumentEdit::set_value(
            sid.clone(),
            a1("A1"),
            CellValue::number(2.0).expect("finite"),
        ))
        .expect("edit");
    let error = emit_document(&malformed_doc, default_options(), &Limits::default())
        .expect_err("malformed worksheet");
    assert!(matches!(error, OoxmlError::Xml { .. }), "{error:?}");

    // Missing worksheet part in package while semantic model has the sheet.
    let original_pkg = read_package(&valid_bytes, &Limits::default()).expect("package");
    let mut parts: Vec<teburu_core::PackagePart> = Vec::new();
    for part in original_pkg.package().parts() {
        if part.name().as_str() != "xl/worksheets/sheet1.xml" {
            parts.push(part.clone());
        }
    }
    // Also remove content type override for missing worksheet so package is valid.
    let ct_index = parts
        .iter()
        .position(|part| part.name().as_str() == "[Content_Types].xml")
        .expect("ct");
    let ct_payload = std::str::from_utf8(parts[ct_index].payload())
        .expect("utf8")
        .replace(
            &format!(
                r#"<Override PartName="/xl/worksheets/sheet1.xml" ContentType="{SHEET_CT}"/>"#
            ),
            "",
        );
    parts[ct_index] =
        teburu_core::PackagePart::new(parts[ct_index].name().clone(), ct_payload.into_bytes())
            .with_role(teburu_core::PartRole::ContentTypes)
            .with_content_type("application/xml");
    // Remove the worksheet relationship too so the workbook relationship graph validates.
    let rel_index = parts
        .iter()
        .position(|part| part.name().as_str() == "xl/_rels/workbook.xml.rels")
        .expect("rels");
    let rels_payload = std::str::from_utf8(parts[rel_index].payload())
        .expect("utf8")
        .replace(
            &format!(
                r#"<Relationship Id="rId1" Type="{REL_PREFIX}/worksheet" Target="worksheets/sheet1.xml"/>"#
            ),
            "",
        );
    parts[rel_index] =
        teburu_core::PackagePart::new(parts[rel_index].name().clone(), rels_payload.into_bytes())
            .with_role(teburu_core::PartRole::Relationships)
            .with_content_type("application/vnd.openxmlformats-package.relationships+xml");
    let missing_pkg = Package::from_parts(parts, Some(valid_bytes.clone())).expect("package");
    let mut missing_doc =
        teburu_core::WorkbookDocument::new(missing_pkg, workbook, Limits::default()).expect("doc");
    missing_doc
        .apply_edit(DocumentEdit::set_value(
            sid,
            a1("A1"),
            CellValue::number(3.0).expect("finite"),
        ))
        .expect("edit");
    let error = emit_document(&missing_doc, default_options(), &Limits::default())
        .expect_err("missing sheet part");
    assert!(
        matches!(
            error,
            OoxmlError::InvalidWorkbook { .. } | OoxmlError::PartNotFound { .. }
        ),
        "{error:?}"
    );

    // Export limit failure returns no bytes.
    let mut doc = import_doc(&valid_bytes);
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_value(
        sid,
        a1("A1"),
        CellValue::number(4.0).expect("finite"),
    ))
    .expect("edit");
    let error = emit_document(
        &doc,
        default_options(),
        &Limits::default().with_max_export_bytes(10),
    )
    .expect_err("export cap");
    assert!(
        matches!(error, OoxmlError::ExportTooLarge { .. }),
        "{error:?}"
    );

    let error = emit_document(
        &doc,
        default_options(),
        &Limits::default().with_max_xml_depth(0),
    )
    .expect_err("invalid limits");
    assert!(
        matches!(error, OoxmlError::InvalidLimits { .. }),
        "{error:?}"
    );
}

#[test]
fn patch_write_computed_fails_closed_for_cells_with_cm_or_vm_metadata() {
    let xml = format!(
        r#"<worksheet xmlns="{MAIN_NS}"><sheetData><row r="1"><c r="A1" cm="1" vm="2"><f>SEQUENCE(2)</f><v>1</v></c></row></sheetData></worksheet>"#
    );
    let error = patch_worksheet(
        xml.as_bytes(),
        &[CellPatch::SetFormula {
            addr: a1("A1"),
            formula: Formula::normal("SEQUENCE(2)")
                .with_cached_value(CellValue::number(1.0).expect("finite")),
        }],
        &EmitOptions {
            cached_values: CachedValueMode::WriteComputed,
        },
        &Limits::default(),
    )
    .expect_err("metadata cache write must fail closed");
    assert!(
        matches!(error, OoxmlError::UnsupportedEdit { .. }),
        "{error:?}"
    );
    // MarkRecalc writes the formula without a cached value and preserves metadata attrs.
    let recalc = patch_worksheet(
        xml.as_bytes(),
        &[CellPatch::SetFormula {
            addr: a1("A1"),
            formula: Formula::normal("SEQUENCE(2)"),
        }],
        &EmitOptions {
            cached_values: CachedValueMode::MarkRecalc,
        },
        &Limits::default(),
    )
    .expect("formula-only recalc");
    let text = std::str::from_utf8(&recalc).expect("utf8");
    assert!(
        text.contains(r#"<c r="A1" cm="1" vm="2"><f>_xlfn._xlws.SEQUENCE(2)</f></c>"#),
        "{text}"
    );
}
