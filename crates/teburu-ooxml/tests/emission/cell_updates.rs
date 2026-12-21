use super::*;

#[test]
fn patch_update_existing_cell_without_r_keeps_missing_r_and_handles_cm_vm_unknown_attrs() {
    let xml = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c s="9" cm="4" vm="5" weird="yes"><v>5</v></c></row></sheetData></worksheet>"#;
    let out = patch_default(
        xml,
        &[CellPatch::SetFormula {
            addr: a1("A1"),
            formula: Formula::normal("=1+2"),
        }],
    );
    let text = std::str::from_utf8(&out).expect("utf8");
    assert!(
        text.contains(r#"<c s="9" cm="4" vm="5" weird="yes"><f>1+2</f></c>"#),
        "{text}"
    );
}

#[test]
fn patch_new_cell_includes_style_and_metadata_from_core_cell() {
    let xml = worksheet_xml(r#"<row r="1"><c r="A1" s="7"/></row>"#);
    let bytes = single_sheet_bytes(&xml);
    let limits = Limits::default();
    let package = read_package(&bytes, &limits).expect("package");
    let mut doc = package.into_document(&limits).expect("doc");
    let sid = sheet_id(&doc);
    assert!(
        doc.apply_edit(DocumentEdit::set_value(
            sid,
            a1("A1"),
            CellValue::number(12.0).expect("finite"),
        ))
        .expect("edit")
        .is_applied()
    );
    let emitted = emit_ok(&doc, default_options());
    let pkg = read_package(&emitted.bytes, &limits).expect("package");
    let sheet = std::str::from_utf8(
        part_payload(pkg.package(), "xl/worksheets/sheet1.xml").expect("sheet"),
    )
    .expect("utf8");
    assert!(
        sheet.contains(r#"<c r="A1" s="7"><v>12</v></c>"#),
        "{sheet}"
    );
    let doc2 = pkg.into_document(&limits).expect("doc");
    assert_eq!(
        doc2.cell(&sheet_id(&doc2), a1("A1"))
            .and_then(teburu_core::Cell::style_index),
        Some(7)
    );
}

#[test]
fn patch_supported_custom_patcher_keeps_unknown_worksheet_root_attributes() {
    let xml = format!(
        r#"<?xml version="1.0"?><worksheet xmlns="{MAIN_NS}" xmlns:r="{REL_PREFIX}" custom="keep" xml:space="preserve"><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData></worksheet>"#
    );
    let out = patch_default(
        &xml,
        &[CellPatch::SetValue {
            addr: a1("B1"),
            value: CellValue::text("x"),
        }],
    );
    let text = std::str::from_utf8(&out).expect("utf8");
    assert!(text.starts_with(
        r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" custom="keep" xml:space="preserve">"#
    ));
}

#[test]
fn patch_formula_with_cr_and_unicode_escapes_safely_and_roundtrips() {
    let xml = worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    let formula_text = "=CONCAT(\"α\",\"β\")";
    let out = patch_default(
        &xml,
        &[CellPatch::SetFormula {
            addr: a1("A1"),
            formula: Formula::normal(formula_text),
        }],
    );
    let text = std::str::from_utf8(&out).expect("utf8");
    assert!(
        text.contains("<f>_xlfn.CONCAT(\"α\",\"β\")</f>"),
        "post-2007 functions must be emitted with _xlfn prefixes: {text}"
    );
    let bytes = single_sheet_bytes(text);
    let doc = import_doc(&bytes);
    assert_eq!(
        doc.cell(&sheet_id(&doc), a1("A1"))
            .and_then(|c| c.formula())
            .map(Formula::raw_text),
        Some("_xlfn.CONCAT(\"α\",\"β\")")
    );
}

#[test]
fn patch_empty_value_clears_existing_cell_via_public_patcher() {
    let xml = worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>2</v></c></row>"#);
    let mut patcher = WorksheetPatcher::new(xml.as_bytes(), &Limits::default()).expect("scan");
    patcher
        .set_value(a1("A1"), CellValue::Empty)
        .expect("empty clears");
    let out = patcher
        .finish(&default_options(), &Limits::default())
        .expect("finish");
    let text = std::str::from_utf8(&out).expect("utf8");
    assert!(!text.contains("A1"));
    assert!(text.contains(r#"<c r="B1"><v>2</v></c>"#));
}

#[test]
fn patch_compiled_report_modified_part_hashes_match_payloads() {
    let bytes = single_sheet_bytes(&worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#));
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_value(
        sid,
        a1("A1"),
        CellValue::number(2.0).expect("finite"),
    ))
    .expect("edit");
    let emitted = emit_ok(&doc, default_options());
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("package");
    for modified in &emitted.report.modified_parts {
        let after = pkg
            .package()
            .part_by_name(&modified.part)
            .expect("modified part present");
        assert_eq!(
            modified.after_sha256.as_deref(),
            Some(teburu_core::sha256_hex(after.payload()).as_str())
        );
    }
    assert_eq!(
        emitted.report.output_sha256,
        teburu_core::sha256_hex(&emitted.bytes)
    );
}

#[test]
fn patch_unmodified_worksheets_produce_no_modified_parts_for_cached_only_preserve() {
    let bytes = single_sheet_bytes(&worksheet_xml(
        r#"<row r="1"><c r="A1"><f>1+1</f><v>2</v></c></row>"#,
    ));
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_formula(
        sid,
        a1("A1"),
        Formula::normal("1+1").with_cached_value(CellValue::number(8.0).expect("finite")),
    ))
    .expect("edit");
    let emitted = emit_ok(&doc, default_options());
    assert!(
        !emitted
            .report
            .modified_parts
            .iter()
            .any(|part| part.part == "xl/worksheets/sheet1.xml")
    );
    assert_eq!(emitted.report.changed_cells.len(), 1);
}

#[test]
fn patch_sets_and_clears_with_boolean_and_error_forms_roundtrip_via_package() {
    let xml = worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    let patches = [
        CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::boolean(false),
        },
        CellPatch::SetValue {
            addr: a1("B1"),
            value: CellValue::error(ExcelError::Ref),
        },
        CellPatch::SetValue {
            addr: a1("C1"),
            value: CellValue::text(""),
        },
    ];
    let out = patch_default(&xml, &patches);
    let bytes = single_sheet_bytes(std::str::from_utf8(&out).expect("utf8"));
    let doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    assert_eq!(
        doc.cell(&sid, a1("A1"))
            .and_then(|c| c.value())
            .and_then(CellValue::as_bool),
        Some(false)
    );
    assert_eq!(
        doc.cell(&sid, a1("B1"))
            .and_then(|c| c.value())
            .and_then(CellValue::as_error),
        Some(ExcelError::Ref)
    );
    assert_eq!(
        doc.cell(&sid, a1("C1"))
            .and_then(|c| c.value())
            .and_then(CellValue::as_text),
        Some("")
    );
}

#[test]
fn patch_does_not_remove_shared_strings_part_and_old_shared_cell_becomes_inline() {
    let workbook = minimal_workbook_xml();
    let shared = format!(
        r#"<?xml version="1.0"?><sst xmlns="{MAIN_NS}" count="1" uniqueCount="1"><si><t>old</t></si></sst>"#
    );
    let sheet = format!(
        r#"<?xml version="1.0"?><worksheet xmlns="{MAIN_NS}"><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c></row></sheetData></worksheet>"#
    );
    let bytes = build_xlsx(
        &workbook,
        &[
            ("rId1", "worksheet", "worksheets/sheet1.xml"),
            ("rId2", "sharedStrings", "sharedStrings.xml"),
        ],
        &[
            ("xl/worksheets/sheet1.xml", sheet.into_bytes()),
            ("xl/sharedStrings.xml", shared.into_bytes()),
        ],
        &[
            ("/xl/worksheets/sheet1.xml", SHEET_CT),
            ("/xl/sharedStrings.xml", SHARED_STRINGS_CT),
        ],
    );
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_value(
        sid,
        a1("A1"),
        CellValue::text("new"),
    ))
    .expect("edit");
    let emitted = emit_ok(&doc, default_options());
    let original = read_package(&bytes, &Limits::default()).expect("orig");
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("valid");
    assert_eq!(
        part_payload(pkg.package(), "xl/sharedStrings.xml"),
        part_payload(original.package(), "xl/sharedStrings.xml")
    );
    let sheet_text = std::str::from_utf8(
        part_payload(pkg.package(), "xl/worksheets/sheet1.xml").expect("sheet"),
    )
    .expect("utf8");
    assert!(sheet_text.contains(r#"<c r="A1" t="inlineStr"><is><t>new</t></is></c>"#));
}

#[test]
fn patch_formula_cell_with_original_cache_keeps_unknown_sheet_parts_byte_identical() {
    let workbook = minimal_workbook_xml();
    let sheet = format!(
        r#"<?xml version="1.0"?><worksheet xmlns="{MAIN_NS}"><sheetData><row r="1"><c r="A1"><f>1+1</f><v>2</v></c></row></sheetData></worksheet>"#
    );
    let bytes = build_xlsx(
        &workbook,
        &[("rId1", "worksheet", "worksheets/sheet1.xml")],
        &[
            ("xl/worksheets/sheet1.xml", sheet.into_bytes()),
            ("docProps/core.xml", b"<core/>".to_vec()),
        ],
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
    let original = read_package(&bytes, &Limits::default()).expect("orig");
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("valid");
    let modified: Vec<String> = emitted
        .report
        .modified_parts
        .iter()
        .map(|part| part.part.clone())
        .collect();
    assert_untouched_parts_identical(original.package(), pkg.package(), &modified);
    assert_eq!(
        part_payload(pkg.package(), "docProps/core.xml"),
        Some(b"<core/>".as_slice())
    );
}

#[test]
fn patch_cell_reference_out_of_grid_bounds_is_rejected_by_patcher_api() {
    let xml = worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    let too_large = CellAddr::new(1_048_577, 1).expect_err("out of bounds address");
    let _ = too_large;
    // Crafted XML with out-of-bounds row reference fails scanning.
    let bad = format!(
        r#"<worksheet xmlns="{MAIN_NS}"><sheetData><row r="1048577"/></sheetData></worksheet>"#
    );
    let error = patch_worksheet(
        bad.as_bytes(),
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::number(1.0).expect("finite"),
        }],
        &default_options(),
        &Limits::default(),
    )
    .expect_err("bad row");
    assert!(
        matches!(error, OoxmlError::InvalidWorksheet { .. }),
        "{error:?}"
    );
    assert!(patch_worksheet(xml.as_bytes(), &[], &default_options(), &Limits::default()).is_ok());
}

#[test]
fn patch_preserves_existing_shared_formula_master_outside_changed_cell() {
    let xml = format!(
        r#"<?xml version="1.0"?><worksheet xmlns="{MAIN_NS}"><sheetData><row r="1"><c r="A1"><f t="shared" ref="A1:A2" si="0">B1</f><v>1</v></c></row><row r="2"><c r="A2"><f t="shared" si="0"/><v>2</v></c></row><row r="3"><c r="A3"><v>3</v></c></row></sheetData></worksheet>"#
    );
    let out = patch_default(
        &xml,
        &[CellPatch::SetValue {
            addr: a1("A3"),
            value: CellValue::number(4.0).expect("finite"),
        }],
    );
    let text = std::str::from_utf8(&out).expect("utf8");
    assert!(text.contains(r#"<c r="A1"><f t="shared" ref="A1:A2" si="0">B1</f><v>1</v></c>"#));
    assert!(text.contains(r#"<c r="A2"><f t="shared" si="0"/><v>2</v></c>"#));
    assert!(text.contains(r#"<c r="A3"><v>4</v></c>"#));
}

#[test]
fn patch_preserves_formula_cell_ordering_when_row_has_multiple_new_cells() {
    let xml = worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c><c r="E1"><v>5</v></c></row>"#);
    let patches = [
        CellPatch::SetValue {
            addr: a1("D1"),
            value: CellValue::number(4.0).expect("finite"),
        },
        CellPatch::SetValue {
            addr: a1("B1"),
            value: CellValue::number(2.0).expect("finite"),
        },
        CellPatch::SetValue {
            addr: a1("C1"),
            value: CellValue::number(3.0).expect("finite"),
        },
    ];
    let out = patch_default(&xml, &patches);
    let text = std::str::from_utf8(&out).expect("utf8");
    let mut last = 0;
    for label in ["A1", "B1", "C1", "D1", "E1"] {
        let pos = text
            .find(&format!(r#"r="{label}""#))
            .unwrap_or_else(|| panic!("{label}"));
        assert!(pos >= last, "cells out of order: {text}");
        last = pos;
    }
}

#[test]
fn patch_dimension_not_modified_when_edit_inside_bounds_or_only_clears() {
    let xml = format!(
        r#"<worksheet xmlns="{MAIN_NS}"><dimension ref="A1:C3"/><sheetData><row r="2"><c r="B2"><v>1</v></c></row></sheetData></worksheet>"#
    );
    let out = patch_default(
        &xml,
        &[
            CellPatch::SetValue {
                addr: a1("B2"),
                value: CellValue::number(9.0).expect("finite"),
            },
            CellPatch::Clear { addr: a1("B2") },
        ],
    );
    let text = std::str::from_utf8(&out).expect("utf8");
    assert!(text.contains(r#"<dimension ref="A1:C3"/>"#));
}

#[test]
fn patch_declines_unprovable_dimension_and_unknown_sheet_data_ordering() {
    // Unknown SpreadsheetML child when sheetData is missing -> fail closed.
    let xml = format!(r#"<worksheet xmlns="{MAIN_NS}"><futureSpreadsheetChild/></worksheet>"#);
    let error = patch_worksheet(
        xml.as_bytes(),
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::number(1.0).expect("finite"),
        }],
        &default_options(),
        &Limits::default(),
    )
    .expect_err("unknown child ordering");
    assert!(
        matches!(error, OoxmlError::UnsupportedEdit { .. }),
        "{error:?}"
    );

    // Malformed dimension ref fails closed when expansion is required.
    let bad_dim = format!(
        r#"<worksheet xmlns="{MAIN_NS}"><dimension ref="not-a-range"/><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData></worksheet>"#
    );
    let error = patch_worksheet(
        bad_dim.as_bytes(),
        &[CellPatch::SetValue {
            addr: a1("Z9"),
            value: CellValue::number(2.0).expect("finite"),
        }],
        &default_options(),
        &Limits::default(),
    )
    .expect_err("bad dimension");
    assert!(
        matches!(error, OoxmlError::UnsupportedEdit { .. }),
        "{error:?}"
    );
}

#[test]
fn patch_comments_and_pi_between_rows_survive_cell_and_row_insertion() {
    let xml = format!(
        r#"<worksheet xmlns="{MAIN_NS}"><sheetData>
<!-- before rows -->
<row r="1"><c r="A1"><v>1</v></c></row>
<?row-pi keep?>
<row r="3"><c r="C3"><v>3</v></c></row>
</sheetData></worksheet>"#
    );
    let out = patch_default(
        &xml,
        &[
            CellPatch::SetValue {
                addr: a1("B2"),
                value: CellValue::number(2.0).expect("finite"),
            },
            CellPatch::SetValue {
                addr: a1("A2"),
                value: CellValue::number(3.0).expect("finite"),
            },
        ],
    );
    let text = std::str::from_utf8(&out).expect("utf8");
    assert!(text.contains("<!-- before rows -->"));
    assert!(text.contains("<?row-pi keep?>"));
    let row2 = text.find(r#"<row r="2">"#).expect("row2");
    let row3 = text.find(r#"<row r="3">"#).expect("row3");
    assert!(row2 < row3);
    assert!(text.contains(r#"<row r="2"><c r="A2"><v>3</v></c><c r="B2"><v>2</v></c></row>"#));
}

#[test]
fn text_that_looks_like_a_character_escape_survives_a_round_trip() {
    let xml = worksheet_xml(
        r#"<row r="1"><c r="A1" t="inlineStr"><is><t>keep_x000D_</t></is></c></row>"#,
    );
    let mut doc = import_doc(&single_sheet_bytes(&xml));
    let sid = sheet_id(&doc);
    let texts = [
        "_x0041_",
        "_x0041_x0042_",
        "__x005F_",
        "_x000D_\r",
        "_x0001_",
        "é_x00e9_",
    ];
    let cells: Vec<_> = (2u32..)
        .zip(texts)
        .map(|(col, text)| (CellAddr::new(1, col).expect("address"), text))
        .collect();
    for (addr, text) in &cells {
        doc.apply_edit(DocumentEdit::set_value(
            sid.clone(),
            *addr,
            CellValue::text(*text),
        ))
        .expect("edit");
    }
    let emitted = emit_ok(&doc, default_options());
    let package = read_package(&emitted.bytes, &Limits::default()).expect("package");
    let part = package
        .package()
        .part_by_name("xl/worksheets/sheet1.xml")
        .expect("sheet");
    let text = std::str::from_utf8(part.payload()).expect("utf8");
    assert!(text.contains("<t>keep_x000D_</t>"), "{text}");
    assert!(text.contains("<t>_x005F_x0041_</t>"), "{text}");
    let again = import_doc(&emitted.bytes);
    for (addr, text) in cells {
        let cell = again.cell(&sid, addr).expect("cell");
        assert_eq!(cell.value(), Some(&CellValue::text(text)));
    }
    let kept = again.cell(&sid, a1("A1")).expect("cell");
    assert_eq!(kept.value(), Some(&CellValue::text("keep\r")));
}

#[test]
fn clearing_emits_the_style_and_removing_deletes_the_cell() {
    let xml = worksheet_xml(
        r#"<row r="1"><c r="A1" s="0" cm="1" vm="2" t="str"><f>1</f><v>q</v></c><c r="B1" s="0"/><c r="C1" s="0"><v>1</v></c><c r="D1"><v>4</v></c></row>"#,
    );
    let mut doc = import_doc(&single_sheet_bytes(&xml));
    let sid = sheet_id(&doc);
    for cell in ["A1", "B1", "D1"] {
        doc.apply_edit(DocumentEdit::clear(sid.clone(), a1(cell)))
            .expect("clear");
    }
    doc.remove_cell(&sid, a1("C1")).expect("remove");
    let emitted = emit_ok(&doc, default_options());
    let package = read_package(&emitted.bytes, &Limits::default()).expect("package");
    let part = package
        .package()
        .part_by_name("xl/worksheets/sheet1.xml")
        .expect("sheet");
    let text = std::str::from_utf8(part.payload()).expect("utf8");
    assert!(
        text.contains(r#"<row r="1"><c r="A1" s="0"></c><c r="B1" s="0"/></row>"#),
        "{text}"
    );
    let again = import_doc(&emitted.bytes);
    assert_eq!(
        again.workbook().sheets()[0].data(),
        doc.workbook().sheets()[0].data()
    );
}
