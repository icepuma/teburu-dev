use super::*;

#[test]
fn shared_group_resolves_member_before_master() {
    let sheet = r#"<sheetData>
<row r="1"><c r="B1"><f t="shared" si="7"/><v>2</v></c></row>
<row r="2"><c r="A2"><f t="shared" ref="A2:A3" si="7">ROW()</f><v>2</v></c></row>
<row r="3"><c r="A3"><f t="shared" si="7"/><v>3</v></c></row>
</sheetData>"#;
    let workbook = import_sheet(sheet).expect("import");
    let grid = workbook.sheet_at(0).expect("sheet");
    let range = RangeRef::parse_a1("A2:A3").expect("range");
    for addr in ["B1", "A2", "A3"] {
        let formula = grid
            .cell(a1(addr))
            .and_then(|cell| cell.formula())
            .expect("formula");
        assert_eq!(
            formula.kind(),
            FormulaKind::shared(7, Some(a1("A2")), Some(range)),
            "{addr}"
        );
    }
    let member = grid
        .cell(a1("B1"))
        .and_then(|cell| cell.formula())
        .expect("formula");
    assert_eq!(member.raw_text(), "");
    assert_eq!(
        member.cached_value(),
        Some(&CellValue::number(2.0).expect("finite"))
    );
}

#[test]
fn shared_and_immediate_cells_use_one_budget() {
    let package = read_sheet_package(
        r#"<sheetData><row r="1">
<c r="A1" s="2" cm="3" vm="4"><f t="shared" si="7"/><v>5</v></c>
<c r="B1"><v>9</v></c><c r="C1"/><c r="D1" s="1"/>
<c r="E1"><f t="shared" si="7" ref="A1:E1">ROW()</f></c>
</row></sheetData>"#,
    );
    for limit in 1..4 {
        assert_eq!(
            import_workbook(&package, &Limits::default().with_max_cells(limit)),
            Err(OoxmlError::CellLimitExceeded { limit })
        );
    }
    let workbook =
        import_workbook(&package, &Limits::default().with_max_cells(4)).expect("exact budget");
    assert_eq!(workbook.cell_count(), 4);
    let sheet = workbook.sheet_at(0).expect("sheet");
    let member = sheet.cell(a1("A1")).expect("member");
    assert_eq!(member.style_index(), Some(2));
    assert_eq!(member.metadata_cm(), Some(3));
    assert_eq!(member.metadata_vm(), Some(4));
    assert!(sheet.cell(a1("C1")).is_none());
    assert_eq!(
        sheet
            .cell(a1("D1"))
            .and_then(teburu_core::Cell::style_index),
        Some(1)
    );
}

#[test]
fn rejects_shared_formula_without_si() {
    let error = invalid_worksheet_error(import_sheet(
        r#"<sheetData><row r="1"><c r="A1"><f t="shared">1+1</f><v>2</v></c></row></sheetData>"#,
    ));
    assert!(error.to_string().contains("si"));
}

#[test]
fn handles_missing_row_and_cell_references_merges_and_styled_blanks() {
    let sheet = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
<cols><col min="1" max="2" width="10"/></cols>
<sheetData>
<row><c><v>1</v></c><c><v>2</v></c></row>
<row r="3"><c r="B3" s="4"/><c><v>5</v></c><c r="E3" t="str"><v>text</v></c></row>
<row><c><v>6</v></c></row>
<row r="6"/>
<row><c><v>7</v></c></row>
</sheetData>
<mergeCells count="1"><mergeCell ref="A1:B1"/></mergeCells>
</worksheet>"#;
    // The sheet part already carries its root element; unwrap it by building a
    // package with the raw worksheet XML through a small custom assembly.
    let workbook = import_sheet(sheet).expect("import");
    let grid = workbook.sheet_at(0).expect("sheet");
    assert_eq!(cell_number(&workbook, "Sheet1", "A1"), 1.0);
    assert_eq!(cell_number(&workbook, "Sheet1", "B1"), 2.0);
    let b3 = grid.cell(a1("B3")).expect("B3");
    assert_eq!(b3.value(), Some(&CellValue::Empty));
    assert_eq!(b3.style_index(), Some(4));
    assert_eq!(cell_number(&workbook, "Sheet1", "C3"), 5.0);
    assert_eq!(cell_text(&workbook, "Sheet1", "E3"), "text");
    assert_eq!(cell_number(&workbook, "Sheet1", "A4"), 6.0);
    assert_eq!(cell_number(&workbook, "Sheet1", "A7"), 7.0);
    assert_eq!(grid.cell_count(), 7);
    assert!(grid.cell(a1("B3")).is_some());
}

#[test]
fn rejects_invalid_row_and_cell_references() {
    let cases: [(&str, &str); 5] = [
        (
            "out of order row",
            r#"<sheetData><row r="2"/><row r="1"><c r="A1"><v>1</v></c></row></sheetData>"#,
        ),
        (
            "out of order cell",
            r#"<sheetData><row r="1"><c r="B1"><v>1</v></c><c r="A1"><v>2</v></c></row></sheetData>"#,
        ),
        (
            "row mismatch",
            r#"<sheetData><row r="1"><c r="A2"><v>1</v></c></row></sheetData>"#,
        ),
        (
            "out of bounds cell",
            r#"<sheetData><row r="1"><c r="XFE1"><v>1</v></c></row></sheetData>"#,
        ),
        (
            "zero row",
            r#"<sheetData><row r="0"><c r="A1"><v>1</v></c></row></sheetData>"#,
        ),
    ];
    for (label, sheet) in cases {
        let error = invalid_worksheet_error(import_sheet(sheet));
        assert!(
            matches!(error, OoxmlError::InvalidWorksheet { .. }),
            "{label}: {error:?}"
        );
    }
}

#[test]
fn enforces_max_cells_limit_across_sheets() {
    let workbook = r#"<sheets>
<sheet name="One" sheetId="1" r:id="rId1"/>
<sheet name="Two" sheetId="2" r:id="rId2"/>
</sheets>"#;
    let bytes = build_xlsx(
        workbook,
        &[
            ("rId1", "worksheet", "worksheets/sheet1.xml"),
            ("rId2", "worksheet", "worksheets/sheet2.xml"),
        ],
        &[
            (
                "xl/worksheets/sheet1.xml",
                r#"<sheetData><row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>2</v></c></row></sheetData>"#,
            ),
            (
                "xl/worksheets/sheet2.xml",
                r#"<sheetData><row r="1"><c r="A1"><v>3</v></c></row></sheetData>"#,
            ),
        ],
        &[
            ("/xl/worksheets/sheet1.xml", WORKSHEET_CT),
            ("/xl/worksheets/sheet2.xml", WORKSHEET_CT),
        ],
    );
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let limit_two = Limits::default().with_max_cells(2);
    assert_eq!(
        import_workbook(&package, &limit_two),
        Err(OoxmlError::CellLimitExceeded { limit: 2 })
    );
    let limit_three = Limits::default().with_max_cells(3);
    let imported = import_workbook(&package, &limit_three).expect("import");
    assert_eq!(imported.cell_count(), 3);
    assert!(matches!(
        read_document_owned(bytes.clone(), &limit_two),
        Err(OoxmlError::CellLimitExceeded { limit: 2 })
    ));
    let (info, doc) = read_document_owned(bytes, &limit_three).expect("one sheet at a time");
    assert_eq!(&info, package.info());
    assert_eq!(doc.workbook(), &imported);
    for name in ["xl/worksheets/sheet1.xml", "xl/worksheets/sheet2.xml"] {
        assert!(
            !doc.package()
                .part_by_name(name)
                .expect("sheet")
                .is_payload_resident()
        );
    }
    assert_eq!(doc.package(), package.package());
}

#[test]
fn sequential_import_uses_workbook_order_and_late_shared_strings() {
    let bytes = build_xlsx(
        r#"<sheets><sheet name="One" sheetId="1" r:id="rId1"/><sheet name="Two" sheetId="2" r:id="rId2"/></sheets>"#,
        &[
            ("rId1", "worksheet", "worksheets/sheet1.xml"),
            ("rId2", "worksheet", "worksheets/sheet2.xml"),
            ("rId3", "sharedStrings", "sharedStrings.xml"),
        ],
        &[
            ("xl/worksheets/sheet2.xml", "<sheetData/>"),
            (
                "xl/worksheets/sheet1.xml",
                r#"<sheetData><row r="1"><c r="A1" t="s"><v>0</v></c></row></sheetData>"#,
            ),
            (
                "xl/sharedStrings.xml",
                r#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><si><t>late</t></si></sst>"#,
            ),
        ],
        &[
            ("/xl/worksheets/sheet1.xml", WORKSHEET_CT),
            ("/xl/worksheets/sheet2.xml", WORKSHEET_CT),
            ("/xl/sharedStrings.xml", SHARED_STRINGS_CT),
        ],
    );
    let limits = Limits::default();
    let eager = read_package(&bytes, &limits).expect("package");
    let (_, doc) = read_document_owned(bytes.clone(), &limits).expect("sequential");
    assert_eq!(
        doc.workbook(),
        &import_workbook(&eager, &limits).expect("eager")
    );
    assert_eq!(
        doc.workbook().sheets()[0]
            .cell(a1("A1"))
            .and_then(teburu_core::Cell::value),
        Some(&CellValue::text("late"))
    );
    let out = teburu_ooxml::emit_document_with_default_options(&doc, &limits).expect("F0");
    assert_eq!(out.bytes, bytes);
    assert_eq!(doc.package(), eager.package());
}

#[test]
fn sequential_import_checks_referenced_and_unreferenced_worksheet_crc() {
    let bytes = build_xlsx(
        r#"<sheets><sheet name="One" sheetId="1" r:id="rId1"/></sheets>"#,
        &[("rId1", "worksheet", "worksheets/sheet1.xml")],
        &[
            ("xl/worksheets/unused.xml", "<sheetData/>"),
            ("xl/worksheets/sheet1.xml", "<sheetData/>"),
        ],
        &[
            ("/xl/worksheets/unused.xml", WORKSHEET_CT),
            ("/xl/worksheets/sheet1.xml", WORKSHEET_CT),
        ],
    );
    let limits = Limits::default();
    let (_, doc) = read_document_owned(bytes.clone(), &limits).expect("valid archive");
    let orphan = doc
        .package()
        .part_by_name("xl/worksheets/unused.xml")
        .expect("unused");
    assert!(!orphan.is_payload_resident());
    let offset = bytes
        .windows(4)
        .position(|w| w == b"PK\x01\x02")
        .expect("central directory");
    for name in ["xl/worksheets/unused.xml", "xl/worksheets/sheet1.xml"] {
        let mut corrupt = bytes.clone();
        let name_at = corrupt[offset..]
            .windows(name.len())
            .position(|w| w == name.as_bytes())
            .expect("directory entry");
        corrupt[offset + name_at - 46 + 16] ^= 1;
        assert!(
            matches!(read_document_owned(corrupt, &limits), Err(OoxmlError::CrcMismatch { part, .. }) if part == name)
        );
    }
}

#[test]
fn enforces_xml_depth_malformed_xml_and_dtd() {
    let nested = r#"<sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData><extLst><a><b><c><d/></c></b></a></extLst>"#;
    let package = read_sheet_package(nested);
    let depth_limit = Limits::default().with_max_xml_depth(4);
    let error = import_workbook(&package, &depth_limit).expect_err("depth");
    assert!(matches!(
        error,
        OoxmlError::XmlDepthExceeded {
            ref part,
            limit: 4
        } if part == "xl/worksheets/sheet1.xml"
    ));

    let malformed = r#"<worksheet><sheetData><row r="1"><c r="A1"><v>1"#;
    let error = invalid_worksheet_or_xml(malformed);
    assert!(matches!(error, OoxmlError::Xml { .. }), "{error:?}");

    let dtd = r#"<!DOCTYPE worksheet [<!ENTITY x "boom">]><worksheet><sheetData/></worksheet>"#;
    let error = import_sheet(dtd).expect_err("dtd");
    assert!(matches!(error, OoxmlError::DtdForbidden { .. }));
}

#[test]
fn parses_defined_names_global_local_builtin_hidden_and_comments() {
    let workbook_xml = r#"
<sheets>
<sheet name="Data" sheetId="1" r:id="rId1"/>
<sheet name="Params" sheetId="2" r:id="rId2"/>
</sheets>
<definedNames>
<definedName name="GlobalRate" comment="rate per day">Params!$A$1</definedName>
<definedName name="LocalName" localSheetId="0" hidden="1">Data!$A$1:$A$2</definedName>
<definedName name="_xlnm._FilterDatabase" localSheetId="0" hidden="true">Data!$A$1:$B$2</definedName>
<definedName name="_xlnm.Print_Area" localSheetId="1">Params!$A$1:$B$5</definedName>
<definedName name="Unicode_名前">Data!$B$1</definedName>
<definedName name="Escaped" comment="a &amp; b">Data!$A$1&amp;"&lt;x&gt;"</definedName>
</definedNames>"#;
    let bytes = build_xlsx(
        workbook_xml,
        &[
            ("rId1", "worksheet", "worksheets/sheet1.xml"),
            ("rId2", "worksheet", "worksheets/sheet2.xml"),
        ],
        &[
            ("xl/worksheets/sheet1.xml", "<sheetData/>"),
            ("xl/worksheets/sheet2.xml", "<sheetData/>"),
        ],
        &[
            ("/xl/worksheets/sheet1.xml", WORKSHEET_CT),
            ("/xl/worksheets/sheet2.xml", WORKSHEET_CT),
        ],
    );
    let workbook = import_bytes(&bytes).expect("import");
    let names = workbook.defined_names();
    assert_eq!(names.len(), 6);

    let global = &names[0];
    assert_eq!(global.name(), "GlobalRate");
    assert_eq!(global.scope(), &DefinedNameScope::Workbook);
    assert!(!global.is_hidden());
    assert!(!global.is_builtin());
    assert_eq!(global.refers_to(), "Params!$A$1");
    assert_eq!(global.comment(), Some("rate per day"));

    let data_id = workbook.sheet_by_name("Data").expect("Data").id().clone();
    let params_id = workbook
        .sheet_by_name("Params")
        .expect("Params")
        .id()
        .clone();
    let local = &names[1];
    assert_eq!(local.scope(), &DefinedNameScope::Sheet(data_id.clone()));
    assert!(local.is_hidden());
    assert!(!local.is_builtin());

    let filter = &names[2];
    assert_eq!(filter.name(), "_xlnm._FilterDatabase");
    assert_eq!(filter.scope(), &DefinedNameScope::Sheet(data_id));
    assert!(filter.is_hidden());
    assert!(filter.is_builtin());

    let print_area = &names[3];
    assert_eq!(print_area.scope(), &DefinedNameScope::Sheet(params_id));
    assert!(print_area.is_builtin());
    assert!(!print_area.is_hidden());

    assert_eq!(names[4].name(), "Unicode_名前");
    assert_eq!(names[5].comment(), Some("a & b"));
    assert_eq!(names[5].refers_to(), "Data!$A$1&\"<x>\"");
    assert_eq!(workbook.validate(), Ok(()));
}

#[test]
fn scoped_name_only_edit_survives_emission_and_preserves_attributes() {
    let bytes = build_xlsx(
        r#"<sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets>
<definedNames><definedName name="Rate">1</definedName>
<definedName name="Rate" localSheetId="0" hidden="1" comment="keep">Data!$A$1</definedName></definedNames>"#,
        &[("rId1", "worksheet", "worksheets/sheet1.xml")],
        &[("xl/worksheets/sheet1.xml", "<sheetData/>")],
        &[("/xl/worksheets/sheet1.xml", WORKSHEET_CT)],
    );
    let limits = Limits::default();
    let (_, mut doc) = read_document_owned(bytes, &limits).unwrap();
    let scope = doc.workbook().defined_names()[1].scope().clone();
    assert!(doc.set_name_reference(&scope, "missing", "1").is_err());
    assert!(!doc.has_committed_edits());
    doc.set_name_reference(&scope, "rate", "Data!$A$2<3")
        .unwrap();
    assert!(doc.has_committed_edits());
    let saved = teburu_ooxml::emit_document_with_default_options(&doc, &limits).unwrap();
    let wb = import_bytes(saved.bytes()).unwrap();
    let names = wb.defined_names();
    assert_eq!(names[0].refers_to(), "1");
    assert_eq!(names[1].refers_to(), "Data!$A$2<3");
    assert!(names[1].is_hidden());
    assert_eq!(names[1].comment(), Some("keep"));
}

#[test]
fn copied_shared_text_counts_against_the_uncompressed_limit() {
    let shared = format!(
        r#"<sst xmlns="{MAIN_NS}"><si><t>{}</t></si></sst>"#,
        "x".repeat(1 << 20)
    );
    let limits = Limits::default().with_max_uncompressed_bytes(4 << 20);
    let import = |cells: &str| {
        let package = read_shared_strings_package(&shared, cells);
        import_workbook(&package, &limits)
    };
    let rows = |count: u32, cell: &dyn Fn(u32) -> String| {
        let rows: String = (1..=count)
            .map(|row| format!(r#"<row r="{row}">{}</row>"#, cell(row)))
            .collect();
        format!("<sheetData>{rows}</sheetData>")
    };
    let styled = |row| format!(r#"<c r="A{row}" s="1" t="s"><v>0</v></c>"#);
    let events = |row| format!(r#"<c r="A{row}" t="s" s="1"><v>0</v></c>"#);
    let cached = |row| format!(r#"<c r="A{row}" t="s"><f>B1</f><v>0</v></c>"#);
    let forms: [&dyn Fn(u32) -> String; 3] = [&styled, &events, &cached];
    for form in forms {
        import(&rows(4, form)).expect("copies within the limit");
        assert!(matches!(
            import(&rows(5, form)),
            Err(OoxmlError::TotalUncompressedTooLarge { size, limit })
                if size == 5 << 20 && limit == 4 << 20
        ));
    }
    // Unstyled references share one string and need no budget.
    let plain = |row| format!(r#"<c r="A{row}" t="s"><v>0</v></c>"#);
    let workbook = import(&rows(300, &plain)).expect("shared references");
    assert_eq!(workbook.cell_count(), 300);
}
