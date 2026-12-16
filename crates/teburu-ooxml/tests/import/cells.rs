use super::*;

#[test]
fn imports_minimal_workbook_and_preserves_package() {
    let bytes = single_sheet_xlsx(
        r#"<sheetData><row r="1"><c r="A1" t="n"><v>42</v></c></row></sheetData>"#,
    );
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let before: Vec<(String, Vec<u8>)> = package
        .package()
        .parts()
        .iter()
        .map(|part| (part.name().to_string(), part.payload().to_vec()))
        .collect();
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(workbook.sheets().len(), 1);
    let sheet = workbook.sheet_at(0).expect("sheet");
    assert_eq!(sheet.name().as_str(), "Sheet1");
    assert_eq!(sheet.kind(), SheetKind::Worksheet);
    assert_eq!(sheet.visibility(), SheetVisibility::Visible);
    assert_eq!(
        sheet.id(),
        &SheetId::derive_for_workbook(workbook.id(), "Sheet1")
    );
    assert_eq!(cell_number(&workbook, "Sheet1", "A1"), 42.0);
    assert_eq!(workbook.validate(), Ok(()));
    assert_eq!(package.emit_original(), Some(bytes.as_slice()));
    assert!(package.is_pristine());
    let after: Vec<(String, Vec<u8>)> = package
        .package()
        .parts()
        .iter()
        .map(|part| (part.name().to_string(), part.payload().to_vec()))
        .collect();
    assert_eq!(before, after);
}

#[test]
fn imports_sheet_order_visibility_and_stable_ids() {
    let workbook = r#"<sheets>
<sheet name="Data" sheetId="1" r:id="rId1"/>
<sheet name="Hidden" sheetId="2" state="hidden" r:id="rId2"/>
<sheet name="Secret" sheetId="3" state="veryHidden" r:id="rId3"/>
<sheet name="Output" sheetId="4" state="visible" r:id="rId4"/>
</sheets>"#;
    let bytes = build_xlsx(
        workbook,
        &[
            ("rId1", "worksheet", "worksheets/sheet1.xml"),
            ("rId2", "worksheet", "worksheets/sheet2.xml"),
            ("rId3", "worksheet", "worksheets/sheet3.xml"),
            ("rId4", "worksheet", "worksheets/sheet4.xml"),
        ],
        &[
            ("xl/worksheets/sheet1.xml", "<sheetData/>"),
            ("xl/worksheets/sheet2.xml", "<sheetData/>"),
            ("xl/worksheets/sheet3.xml", "<sheetData/>"),
            ("xl/worksheets/sheet4.xml", "<sheetData/>"),
        ],
        &[
            ("/xl/worksheets/sheet1.xml", WORKSHEET_CT),
            ("/xl/worksheets/sheet2.xml", WORKSHEET_CT),
            ("/xl/worksheets/sheet3.xml", WORKSHEET_CT),
            ("/xl/worksheets/sheet4.xml", WORKSHEET_CT),
        ],
    );
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    let names: Vec<&str> = workbook
        .sheets()
        .iter()
        .map(|sheet| sheet.name().as_str())
        .collect();
    assert_eq!(names, ["Data", "Hidden", "Secret", "Output"]);
    let visibilities: Vec<SheetVisibility> = workbook
        .sheets()
        .iter()
        .map(teburu_core::Sheet::visibility)
        .collect();
    assert_eq!(
        visibilities,
        [
            SheetVisibility::Visible,
            SheetVisibility::Hidden,
            SheetVisibility::VeryHidden,
            SheetVisibility::Visible,
        ]
    );
    for sheet in workbook.sheets() {
        assert_eq!(
            sheet.id(),
            &SheetId::derive_for_workbook(workbook.id(), sheet.name().as_str())
        );
    }
    assert_eq!(workbook.validate(), Ok(()));
}

#[test]
fn classifies_non_worksheet_sheet_kinds_without_cell_parsing() {
    let workbook = r#"<sheets>
<sheet name="Calc" sheetId="1" r:id="rId1"/>
<sheet name="Chart" sheetId="2" r:id="rId2"/>
<sheet name="Dialog" sheetId="3" r:id="rId3"/>
<sheet name="Macro" sheetId="4" r:id="rId4"/>
</sheets>"#;
    let invalid_cells =
        r#"<sheetData><row r="1"><c r="A1" t="bogus"><v>x</v></c></row></sheetData>"#;
    let bytes = build_xlsx(
        workbook,
        &[
            ("rId1", "worksheet", "worksheets/sheet1.xml"),
            ("rId2", "chartsheet", "chartsheets/sheet1.xml"),
            ("rId3", "dialogsheet", "dialogsheets/sheet1.xml"),
            ("rId4", "xlMacrosheet", "macrosheets/sheet1.xml"),
        ],
        &[
            (
                "xl/worksheets/sheet1.xml",
                r#"<sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData>"#,
            ),
            ("xl/chartsheets/sheet1.xml", invalid_cells),
            ("xl/dialogsheets/sheet1.xml", invalid_cells),
            ("xl/macrosheets/sheet1.xml", invalid_cells),
        ],
        &[
            ("/xl/worksheets/sheet1.xml", WORKSHEET_CT),
            ("/xl/chartsheets/sheet1.xml", CHART_SHEET_CT),
            ("/xl/dialogsheets/sheet1.xml", DIALOG_SHEET_CT),
            ("/xl/macrosheets/sheet1.xml", MACRO_SHEET_CT),
        ],
    );
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    let kinds: Vec<SheetKind> = workbook
        .sheets()
        .iter()
        .map(teburu_core::Sheet::kind)
        .collect();
    assert_eq!(
        kinds,
        [
            SheetKind::Worksheet,
            SheetKind::ChartSheet,
            SheetKind::DialogSheet,
            SheetKind::MacroSheet,
        ]
    );
    assert_eq!(workbook.cell_count(), 1);
    let document = import_document(&package, &Limits::default()).expect("document");
    assert!(document.capabilities().has_non_worksheet_sheets);
    assert!(document.is_f0_eligible());
}

#[test]
fn imports_shared_strings_plain_rich_phonetic_and_escaped() {
    let shared = r#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="5" uniqueCount="5">
<si><t>plain</t></si>
<si><r><rPr><b/></rPr><t>rich</t></r><r><t xml:space="preserve"> text</t></r><rPh sb="0" eb="1"><t>phonetic</t></rPh></si>
<si><t xml:space="preserve">  spaced  </t></si>
<si><t>escaped &lt;tag&gt; &amp; &quot;q&quot;</t></si>
<si><r><t>a</t></r><r><t>b</t></r><phoneticPr fontId="1"/></si>
</sst>"#;
    let sheet = r#"<sheetData><row r="1">
<c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1" t="s"><v>2</v></c><c r="D1" t="s"><v>3</v></c><c r="E1" t="s"><v>4</v></c>
</row></sheetData>"#;
    let package = read_shared_strings_package(shared, sheet);
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(cell_text(&workbook, "Sheet1", "A1"), "plain");
    assert_eq!(cell_text(&workbook, "Sheet1", "B1"), "rich text");
    assert_eq!(cell_text(&workbook, "Sheet1", "C1"), "  spaced  ");
    assert_eq!(
        cell_text(&workbook, "Sheet1", "D1"),
        "escaped <tag> & \"q\""
    );
    assert_eq!(cell_text(&workbook, "Sheet1", "E1"), "ab");
}

#[test]
fn imports_all_cell_types_styles_metadata_and_dates() {
    let sheet = r#"<sheetData>
<row r="1">
<c r="A1" t="n" s="1" cm="2" vm="3"><v>3.5</v></c>
<c r="B1" t="str"><v>formula-result</v></c>
<c r="C1" t="inlineStr"><is><r><t>in</t></r><r><t>line</t></r><rPh><t>ignored</t></rPh></is></c>
<c r="D1" t="b"><v>1</v></c>
<c r="E1" t="b"><v>0</v></c>
<c r="F1" t="e"><v>#DIV/0!</v></c>
<c r="G1" t="d"><v>2024-01-15</v></c>
<c r="H1" t="d"><v>2024-01-15T12:00:00Z</v></c>
<c r="I1" t="str"><v></v></c>
</row>
</sheetData>"#;
    let workbook = import_sheet(sheet).expect("import");
    let sheet = workbook.sheet_at(0).expect("sheet");
    let a1_cell = sheet.cell(a1("A1")).expect("A1");
    assert_eq!(
        a1_cell.value(),
        Some(&CellValue::number(3.5).expect("finite"))
    );
    assert_eq!(a1_cell.style_index(), Some(1));
    assert_eq!(a1_cell.metadata_cm(), Some(2));
    assert_eq!(a1_cell.metadata_vm(), Some(3));
    assert_eq!(cell_text(&workbook, "Sheet1", "B1"), "formula-result");
    assert_eq!(cell_text(&workbook, "Sheet1", "C1"), "inline");
    assert_eq!(
        sheet
            .cell(a1("D1"))
            .and_then(|c| c.value().and_then(CellValue::as_bool)),
        Some(true)
    );
    assert_eq!(
        sheet
            .cell(a1("E1"))
            .and_then(|c| c.value().and_then(CellValue::as_bool)),
        Some(false)
    );
    assert_eq!(
        sheet
            .cell(a1("F1"))
            .and_then(|c| c.value().and_then(CellValue::as_error)),
        Some(ExcelError::Div0)
    );
    let date = CivilDate::new(2024, 1, 15).expect("date");
    let date_serial = DateSystem::Date1900.date_to_serial(date).expect("serial");
    assert_eq!(cell_number(&workbook, "Sheet1", "G1"), date_serial);
    let noon = CivilTime::from_hms(12, 0, 0).expect("noon");
    let date_time_serial = DateSystem::Date1900
        .date_time_to_serial(date, noon)
        .expect("serial");
    assert_eq!(cell_number(&workbook, "Sheet1", "H1"), date_time_serial);
    assert_eq!(cell_text(&workbook, "Sheet1", "I1"), "");
}

#[test]
fn imports_inline_strings_with_runs_and_phonetics() {
    let workbook = import_sheet(
        r#"<sheetData><row r="1">
<c r="A1" t="inlineStr"><is><r><rPr><i/></rPr><t>Hello</t></r><r><t xml:space="preserve"> world</t></r><rPh sb="0" eb="1"><t>ignored</t></rPh></is></c>
<c r="B1" t="inlineStr"><is><t xml:space="preserve">  keep  </t></is></c>
<c r="C1" t="inlineStr"><is/></c>
<c r="D1" t="inlineStr"/>
</row></sheetData>"#,
    )
    .expect("import");
    let sheet = workbook.sheet_at(0).expect("sheet");
    assert_eq!(cell_text(&workbook, "Sheet1", "A1"), "Hello world");
    assert_eq!(cell_text(&workbook, "Sheet1", "B1"), "  keep  ");
    assert_eq!(cell_text(&workbook, "Sheet1", "C1"), "");
    assert!(sheet.cell(a1("D1")).is_none());
}

#[test]
fn imports_1904_date_system_and_converts_iso_dates() {
    let bytes = single_sheet_bytes_with_sections(
        r#"<workbookPr date1904="1"/>"#,
        "",
        r#"<sheetData><row r="1"><c r="A1" t="d"><v>1904-01-02</v></c><c r="B1" t="d"><v>2024-01-15T06:30:00</v></c></row></sheetData>"#,
    );
    let workbook = import_bytes(&bytes).expect("import");
    assert_eq!(workbook.calc_settings().date_system(), DateSystem::Date1904);
    let date = CivilDate::new(1904, 1, 2).expect("date");
    let serial = DateSystem::Date1904.date_to_serial(date).expect("serial");
    assert_eq!(cell_number(&workbook, "Sheet1", "A1"), serial);
    let date2 = CivilDate::new(2024, 1, 15).expect("date");
    let time = CivilTime::from_hms(6, 30, 0).expect("time");
    let serial2 = DateSystem::Date1904
        .date_time_to_serial(date2, time)
        .expect("serial");
    assert_eq!(cell_number(&workbook, "Sheet1", "B1"), serial2);
}

#[test]
fn rejects_invalid_iso_dates_and_values() {
    for bad_date in [
        "not-a-date",
        "2024-02-30",
        "2024-1-5",
        "1904-01-01T25:00:00",
    ] {
        let sheet = format!(
            r#"<sheetData><row r="1"><c r="A1" t="d"><v>{bad_date}</v></c></row></sheetData>"#
        );
        let error = invalid_worksheet_error(import_sheet(&sheet));
        assert!(matches!(error, OoxmlError::InvalidWorksheet { .. }));
    }
    for bad_number in ["NaN", "inf", "-inf", "abc"] {
        let sheet =
            format!(r#"<sheetData><row r="1"><c r="A1"><v>{bad_number}</v></c></row></sheetData>"#);
        invalid_worksheet_error(import_sheet(&sheet));
    }
}

#[test]
fn imports_boolean_and_error_cells_and_rejects_unknown_errors() {
    let valid = import_sheet(
        r#"<sheetData><row r="1">
<c r="A1" t="e"><v>#SPILL!</v></c>
<c r="B1" t="e"><v>#CALC!</v></c>
<c r="C1" t="e"><v>#N/A</v></c>
<c r="D1" t="e"><v>#GETTING_DATA</v></c>
<c r="E1" t="e"><v>#VALUE!</v></c>
</row></sheetData>"#,
    )
    .expect("import");
    let sheet = valid.sheet_at(0).expect("sheet");
    let errors: Vec<ExcelError> = ["A1", "B1", "C1", "D1", "E1"]
        .iter()
        .map(|addr| {
            sheet
                .cell(a1(addr))
                .and_then(|cell| cell.value().and_then(CellValue::as_error))
                .expect("error cell")
        })
        .collect();
    assert_eq!(
        errors,
        [
            ExcelError::Spill,
            ExcelError::Calc,
            ExcelError::Na,
            ExcelError::GettingData,
            ExcelError::Value,
        ]
    );

    let python = import_sheet(
        r#"<sheetData><row r="1"><c r="A1" t="e"><v>#PYTHON!</v></c></row></sheetData>"#,
    )
    .expect("known Python error imports");
    let python_sheet = python.sheet_at(0).expect("sheet");
    assert_eq!(
        python_sheet
            .cell(a1("A1"))
            .and_then(|cell| cell.value().and_then(CellValue::as_error)),
        Some(ExcelError::Python)
    );

    let unknown = import_sheet(
        r#"<sheetData><row r="1"><c r="A1" t="e"><v>#BOGUS!</v></c></row></sheetData>"#,
    );
    let error = invalid_worksheet_error(unknown);
    assert!(error.to_string().contains("#BOGUS!"));

    for (raw, expected) in [
        ("0", false),
        ("1", true),
        (" false ", false),
        ("true", true),
    ] {
        let workbook = import_sheet(&format!(
            r#"<sheetData><row r="1"><c r="A1" t="b"><v>{raw}</v></c></row></sheetData>"#
        ))
        .expect("XML boolean");
        let value = workbook
            .sheet_at(0)
            .unwrap()
            .cell(a1("A1"))
            .unwrap()
            .value();
        assert_eq!(value, Some(&CellValue::boolean(expected)));
    }

    let bad_bool =
        import_sheet(r#"<sheetData><row r="1"><c r="A1" t="b"><v>2</v></c></row></sheetData>"#);
    invalid_worksheet_error(bad_bool);
}

#[test]
fn rejects_shared_string_out_of_range_and_invalid_indices() {
    let shared = r#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><si><t>only</t></si></sst>"#;
    let sheet = r#"<sheetData><row r="1"><c r="A1" t="s"><v>5</v></c></row></sheetData>"#;
    let package = read_shared_strings_package(shared, sheet);
    let error = import_workbook(&package, &Limits::default()).expect_err("out of range");
    assert_eq!(
        error,
        OoxmlError::SharedStringOutOfRange {
            part: "xl/worksheets/sheet1.xml".to_owned(),
            index: 5,
            count: 1,
        }
    );

    let no_shared =
        import_sheet(r#"<sheetData><row r="1"><c r="A1" t="s"><v>0</v></c></row></sheetData>"#)
            .expect_err("missing table");
    assert_eq!(
        no_shared,
        OoxmlError::SharedStringOutOfRange {
            part: "xl/worksheets/sheet1.xml".to_owned(),
            index: 0,
            count: 0,
        }
    );

    for bad in ["-1", "abc", ""] {
        let sheet =
            format!(r#"<sheetData><row r="1"><c r="A1" t="s"><v>{bad}</v></c></row></sheetData>"#);
        let package = read_shared_strings_package(shared, &sheet);
        let error = import_workbook(&package, &Limits::default()).expect_err("bad index");
        assert!(matches!(error, OoxmlError::InvalidWorksheet { .. }));
    }
}

#[test]
fn rejects_malformed_and_wrong_root_shared_strings() {
    let malformed = "<sst><si><t>unterminated</si></sst>";
    let sheet = r#"<sheetData/>"#;
    let package = read_shared_strings_package(malformed, sheet);
    let error = import_workbook(&package, &Limits::default()).expect_err("malformed");
    assert!(matches!(error, OoxmlError::Xml { ref part, .. } if part == "xl/sharedStrings.xml"));

    let wrong_root =
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"/>"#;
    let package = read_shared_strings_package(wrong_root, sheet);
    let error = import_workbook(&package, &Limits::default()).expect_err("wrong root");
    assert!(matches!(error, OoxmlError::InvalidSharedStrings { .. }));

    let dtd = r#"<!DOCTYPE sst [<!ENTITY x "boom">]><sst><si><t>&x;</t></si></sst>"#;
    let package = read_shared_strings_package(dtd, sheet);
    let error = import_workbook(&package, &Limits::default()).expect_err("dtd");
    assert!(matches!(error, OoxmlError::DtdForbidden { .. }));
}

#[test]
fn imports_formula_forms_and_preserves_raw_text_and_caches() {
    let sheet = r#"<sheetData>
<row r="1">
<c r="A1"><f>1+2</f><v>3</v></c>
<c r="B1" t="str"><f>"a"&amp;"b"</f><v>ab</v></c>
<c r="C1"><f>IF(1&lt;2,1,0)</f><v /></c>
<c r="D1" t="e"><f>1/0</f><v>#DIV/0!</v></c>
</row>
<row r="2">
<c r="A2"><f t="shared" ref="A2:A4" si="0">B2+1</f><v>10</v></c>
<c r="B2"><f t="array" ref="B2:C3">SEQUENCE(2,2)</f><v>1</v></c>
<c r="C2"><f t="dataTable" ref="C2:D3" dt2D="1" dtr="1">TABLE(1,2)</f><v>5</v></c>
<c r="D2"><f t="dynamic" ref="D2:D4">SEQUENCE(3)</f><v>7</v></c>
</row>
<row r="3">
<c r="A3"><f t="shared" si="0"/><v>20</v></c>
</row>
</sheetData>"#;
    let package = read_sheet_package(sheet);
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    let grid = workbook.sheet_at(0).expect("sheet");

    let a1_formula = grid
        .cell(a1("A1"))
        .and_then(|cell| cell.formula())
        .expect("A1 formula");
    assert_eq!(a1_formula.raw_text(), "1+2");
    assert_eq!(a1_formula.kind(), FormulaKind::Normal);
    assert_eq!(
        a1_formula.cached_value(),
        Some(&CellValue::number(3.0).expect("finite"))
    );

    let b1_formula = grid
        .cell(a1("B1"))
        .and_then(|cell| cell.formula())
        .expect("B1 formula");
    assert_eq!(b1_formula.raw_text(), "\"a\"&\"b\"");
    assert_eq!(b1_formula.cached_value(), Some(&CellValue::text("ab")));

    let c1_formula = grid
        .cell(a1("C1"))
        .and_then(|cell| cell.formula())
        .expect("C1 formula");
    assert_eq!(c1_formula.raw_text(), "IF(1<2,1,0)");
    assert_eq!(c1_formula.cached_value(), None);

    let d1_formula = grid
        .cell(a1("D1"))
        .and_then(|cell| cell.formula())
        .expect("D1 formula");
    assert_eq!(
        d1_formula.cached_value(),
        Some(&CellValue::error(ExcelError::Div0))
    );

    let shared_range = RangeRef::parse_a1("A2:A4").expect("range");
    let a2_formula = grid
        .cell(a1("A2"))
        .and_then(|cell| cell.formula())
        .expect("A2 formula");
    assert_eq!(a2_formula.raw_text(), "B2+1");
    assert_eq!(
        a2_formula.kind(),
        FormulaKind::shared(0, Some(a1("A2")), Some(shared_range))
    );
    assert_eq!(
        a2_formula.cached_value(),
        Some(&CellValue::number(10.0).expect("finite"))
    );

    let a3_formula = grid
        .cell(a1("A3"))
        .and_then(|cell| cell.formula())
        .expect("A3 formula");
    assert_eq!(a3_formula.raw_text(), "");
    assert_eq!(
        a3_formula.kind(),
        FormulaKind::shared(0, Some(a1("A2")), Some(shared_range))
    );
    assert_eq!(
        a3_formula.cached_value(),
        Some(&CellValue::number(20.0).expect("finite"))
    );

    let b2_formula = grid
        .cell(a1("B2"))
        .and_then(|cell| cell.formula())
        .expect("B2 formula");
    assert_eq!(
        b2_formula.kind(),
        FormulaKind::array(Some(RangeRef::parse_a1("B2:C3").expect("range")))
    );

    let c2_formula = grid
        .cell(a1("C2"))
        .and_then(|cell| cell.formula())
        .expect("C2 formula");
    assert_eq!(
        c2_formula.kind(),
        FormulaKind::data_table(
            Some(RangeRef::parse_a1("C2:D3").expect("range")),
            true,
            true,
        )
    );

    let d2_formula = grid
        .cell(a1("D2"))
        .and_then(|cell| cell.formula())
        .expect("D2 formula");
    assert_eq!(
        d2_formula.kind(),
        FormulaKind::dynamic_array(Some(RangeRef::parse_a1("D2:D4").expect("range")))
    );

    let document = import_document(&package, &Limits::default()).expect("document");
    assert!(document.capabilities().has_shared_formulas);
    assert!(document.capabilities().has_array_formulas);
    assert!(document.capabilities().has_data_table_formulas);
    assert!(document.capabilities().has_dynamic_array_formulas);
}
