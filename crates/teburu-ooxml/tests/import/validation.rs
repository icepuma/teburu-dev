use super::*;

#[test]
fn rejects_invalid_defined_names_and_local_sheet_ids() {
    let sheets = r#"<sheets><sheet name="One" sheetId="1" r:id="rId1"/><sheet name="Two" sheetId="2" r:id="rId2"/></sheets>"#;
    let part = |sheet_xml: &str| -> Vec<u8> {
        build_xlsx(
            &format!("{sheets}{sheet_xml}"),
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
        )
    };

    let error = import_bytes(&part(
        r#"<definedNames><definedName name="Bad" localSheetId="2">One!$A$1</definedName></definedNames>"#,
    ))
    .expect_err("localSheetId out of range");
    assert!(matches!(error, OoxmlError::InvalidWorkbook { .. }));

    for bad_name in ["A1", "1Bad", "Has Space", ""] {
        let xml = format!(
            r#"<definedNames><definedName name="{bad_name}">One!$A$1</definedName></definedNames>"#
        );
        let error = import_bytes(&part(&xml)).expect_err("invalid defined name");
        assert!(
            matches!(
                error,
                OoxmlError::Workbook {
                    error: WorkbookError::InvalidDefinedName { .. }
                }
            ),
            "{bad_name}: {error:?}"
        );
    }

    let duplicate = r#"<definedNames><definedName name="Rate">One!$A$1</definedName><definedName name="rate">One!$A$2</definedName></definedNames>"#;
    let error = import_bytes(&part(duplicate)).expect_err("duplicate name");
    assert!(matches!(
        error,
        OoxmlError::Workbook {
            error: WorkbookError::DuplicateDefinedName { .. }
        }
    ));

    let empty = r#"<definedNames><definedName name="Rate"></definedName></definedNames>"#;
    let error = import_bytes(&part(empty)).expect_err("empty refers_to");
    assert!(matches!(
        error,
        OoxmlError::Workbook {
            error: WorkbookError::InvalidDefinedName { .. }
        }
    ));
}

#[test]
fn parses_calc_settings_variants() {
    let bytes = single_sheet_bytes_with_sections(
        r#"<workbookPr date1904="0"/>"#,
        r#"<calcPr calcMode="autoNoTable" iterate="1" iterateCount="25" iterateDelta="0.0001" fullCalcOnLoad="true"/>"#,
        "<sheetData/>",
    );
    let workbook = import_bytes(&bytes).expect("import");
    let settings = workbook.calc_settings();
    assert_eq!(settings.mode(), CalcMode::AutomaticExceptTables);
    assert!(settings.iterate());
    assert_eq!(settings.iterate_count(), 25);
    assert_eq!(settings.iterate_delta(), 0.0001);
    assert!(settings.full_calc_on_load());
    assert_eq!(settings.date_system(), DateSystem::Date1900);

    let bytes = single_sheet_bytes_with_sections(
        "",
        r#"<calcPr calcMode="manual" iterate="false" fullCalcOnLoad="0"/>"#,
        "<sheetData/>",
    );
    let workbook = import_bytes(&bytes).expect("import");
    let settings = workbook.calc_settings();
    assert_eq!(settings.mode(), CalcMode::Manual);
    assert!(!settings.iterate());
    assert_eq!(settings.iterate_count(), 100);
    assert_eq!(settings.iterate_delta(), 0.001);
    assert!(!settings.full_calc_on_load());

    let invalid_mode =
        single_sheet_bytes_with_sections("", r#"<calcPr calcMode="weird"/>"#, "<sheetData/>");
    assert!(matches!(
        import_bytes(&invalid_mode),
        Err(OoxmlError::InvalidWorkbook { .. })
    ));
    let invalid_iterate =
        single_sheet_bytes_with_sections("", r#"<calcPr iterate="maybe"/>"#, "<sheetData/>");
    assert!(matches!(
        import_bytes(&invalid_iterate),
        Err(OoxmlError::InvalidWorkbook { .. })
    ));
    let zero_count =
        single_sheet_bytes_with_sections("", r#"<calcPr iterateCount="0"/>"#, "<sheetData/>");
    assert!(matches!(
        import_bytes(&zero_count),
        Err(OoxmlError::Workbook {
            error: WorkbookError::InvalidCalcSettings { .. }
        })
    ));
    let negative_delta =
        single_sheet_bytes_with_sections("", r#"<calcPr iterateDelta="-0.5"/>"#, "<sheetData/>");
    assert!(matches!(
        import_bytes(&negative_delta),
        Err(OoxmlError::Workbook {
            error: WorkbookError::InvalidCalcSettings { .. }
        })
    ));
}

#[test]
fn rejects_invalid_sheet_attributes_and_unresolved_relationships() {
    let cases = [
        r#"<sheets><sheet name="A" r:id="rId1"/></sheets>"#,
        r#"<sheets><sheet name="A" sheetId="1"/></sheets>"#,
        r#"<sheets><sheet name="A" sheetId="1" state="weird" r:id="rId1"/></sheets>"#,
        r#"<sheets><sheet name="A" sheetId="0" r:id="rId1"/></sheets>"#,
        r#"<sheets><sheet name="A" sheetId="1" r:id="rId1"/><sheet name="B" sheetId="1" r:id="rId1"/></sheets>"#,
        r#"<sheets><sheet name="A" sheetId="1" r:id="rIdMissing"/></sheets>"#,
    ];
    for workbook_xml in cases {
        let bytes = build_xlsx(
            workbook_xml,
            &[("rId1", "worksheet", "worksheets/sheet1.xml")],
            &[("xl/worksheets/sheet1.xml", "<sheetData/>")],
            &[("/xl/worksheets/sheet1.xml", WORKSHEET_CT)],
        );
        let package = read_package(&bytes, &Limits::default()).expect("package");
        let error = import_workbook(&package, &Limits::default()).expect_err("invalid sheet");
        assert!(
            matches!(error, OoxmlError::InvalidWorkbook { .. }),
            "{error:?}"
        );
    }
}

#[test]
fn rejects_duplicate_sheet_names_hidden_only_and_empty_workbooks() {
    for workbook_xml in [
        r#"<sheets><sheet name="Data" sheetId="1" r:id="rId1"/><sheet name="Data" sheetId="2" r:id="rId2"/></sheets>"#,
        r#"<sheets><sheet name="Data" sheetId="1" r:id="rId1"/><sheet name="data" sheetId="2" r:id="rId2"/></sheets>"#,
    ] {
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
        let package = read_package(&bytes, &Limits::default()).expect("package");
        let error = import_workbook(&package, &Limits::default()).expect_err("duplicate name");
        assert!(matches!(
            error,
            OoxmlError::Workbook {
                error: WorkbookError::DuplicateSheetName { .. }
            }
        ));
    }

    let hidden = r#"<sheets><sheet name="Hidden" sheetId="1" state="hidden" r:id="rId1"/><sheet name="Secret" sheetId="2" state="veryHidden" r:id="rId2"/></sheets>"#;
    let bytes = build_xlsx(
        hidden,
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
    let package = read_package(&bytes, &Limits::default()).expect("package");
    assert!(matches!(
        import_workbook(&package, &Limits::default()),
        Err(OoxmlError::Workbook {
            error: WorkbookError::NoVisibleSheet
        })
    ));

    let empty = build_xlsx("<sheets/>", &[], &[], &[]);
    let package = read_package(&empty, &Limits::default()).expect("package");
    assert!(matches!(
        import_workbook(&package, &Limits::default()),
        Err(OoxmlError::Workbook {
            error: WorkbookError::NoSheets
        })
    ));

    let long_name = "x".repeat(40);
    let long_workbook =
        format!(r#"<sheets><sheet name="{long_name}" sheetId="1" r:id="rId1"/></sheets>"#);
    let long_bytes = build_xlsx(
        &long_workbook,
        &[("rId1", "worksheet", "worksheets/sheet1.xml")],
        &[("xl/worksheets/sheet1.xml", "<sheetData/>")],
        &[("/xl/worksheets/sheet1.xml", WORKSHEET_CT)],
    );
    let long_package = read_package(&long_bytes, &Limits::default()).expect("package");
    assert!(matches!(
        import_workbook(&long_package, &Limits::default()),
        Err(OoxmlError::InvalidWorkbook { .. })
    ));
}

#[test]
fn parses_tables_with_columns_totals_and_calculated_formulas() {
    let sheet_rels = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/table" Target="../tables/table1.xml"/>
<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/table" Target="../tables/table2.xml"/>
</Relationships>"#;
    let table1 = r#"<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="3" name="SalesTable" displayName="SalesTable" ref="A1:C4" headerRowCount="1" totalsRowCount="1" totalsRowShown="1">
<autoFilter ref="A1:C3"/>
<tableColumns count="3">
<tableColumn id="5" name="Item" totalsRowLabel="Total"/>
<tableColumn id="1" name="Qty" totalsRowFunction="sum"/>
<tableColumn id="2" name="Amount"><calculatedColumnFormula>SalesTable[[#This Row],[Qty]]*[Price]</calculatedColumnFormula></tableColumn>
</tableColumns>
<tableStyleInfo name="TableStyleMedium2"/>
</table>"#;
    let table2 = r#"<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="4" name="Other" displayName="Other" ref="A6:B7" headerRowCount="0" totalsRowCount="0">
<tableColumns count="2">
<tableColumn id="1" name="One"/><tableColumn id="2" name="Two"/>
</tableColumns></table>"#;
    let package = read_sheet_rels_targeting_tables(
        &[("rId1", "worksheet", "worksheets/sheet1.xml")],
        &[
            ("xl/worksheets/sheet1.xml", "<sheetData/>"),
            ("xl/worksheets/_rels/sheet1.xml.rels", sheet_rels),
            ("xl/tables/table1.xml", table1),
            ("xl/tables/table2.xml", table2),
        ],
        &[
            ("/xl/worksheets/sheet1.xml", WORKSHEET_CT),
            ("/xl/tables/table1.xml", TABLE_CT),
            ("/xl/tables/table2.xml", TABLE_CT),
        ],
    );
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(workbook.tables().len(), 2);
    let sheet_id = workbook
        .sheet_by_name("Sheet1")
        .expect("sheet")
        .id()
        .clone();
    let sales = &workbook.tables()[0];
    assert_eq!(sales.id(), 3);
    assert_eq!(sales.name(), "SalesTable");
    assert_eq!(sales.sheet(), &sheet_id);
    assert_eq!(
        sales.reference(),
        RangeRef::parse_a1("A1:C4").expect("range")
    );
    assert_eq!(sales.header_row_count(), 1);
    assert_eq!(sales.totals_row_count(), 1);
    assert_eq!(sales.columns().len(), 3);
    assert_eq!(sales.columns()[0].id(), 5);
    assert_eq!(sales.columns()[0].name(), "Item");
    assert_eq!(sales.columns()[0].totals_row_label(), Some("Total"));
    assert_eq!(sales.columns()[1].name(), "Qty");
    assert_eq!(sales.columns()[1].totals_row_function(), Some("sum"));
    let calc = sales.columns()[2]
        .calculated_column_formula()
        .expect("calculated formula");
    assert_eq!(calc.raw_text(), "SalesTable[[#This Row],[Qty]]*[Price]");
    assert_eq!(calc.kind(), FormulaKind::Normal);

    let other = &workbook.tables()[1];
    assert_eq!(other.name(), "Other");
    assert_eq!(other.header_row_count(), 0);
    assert_eq!(other.totals_row_count(), 0);
    assert_eq!(workbook.validate(), Ok(()));
    assert_eq!(
        package
            .package()
            .part_by_name("xl/tables/table1.xml")
            .expect("table part")
            .payload(),
        table1.as_bytes()
    );
}

#[test]
fn rejects_invalid_table_parts_and_core_table_validation_errors() {
    let sheet_rels = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/table" Target="../tables/table1.xml"/>
</Relationships>"#;

    // Malformed table XML.
    let malformed = read_sheet_rels_targeting_tables(
        &[("rId1", "worksheet", "worksheets/sheet1.xml")],
        &[
            ("xl/worksheets/sheet1.xml", "<sheetData/>"),
            ("xl/worksheets/_rels/sheet1.xml.rels", sheet_rels),
            (
                "xl/tables/table1.xml",
                r#"<table id="1" name="T" ref="A1:A2"><tableColumns count="1"><tableColumn id="1" name="A"/></tableColumns>"#,
            ),
        ],
        &[
            ("/xl/worksheets/sheet1.xml", WORKSHEET_CT),
            ("/xl/tables/table1.xml", TABLE_CT),
        ],
    );
    let error = import_workbook(&malformed, &Limits::default()).expect_err("malformed table");
    assert!(matches!(error, OoxmlError::Xml { ref part, .. } if part == "xl/tables/table1.xml"));

    // Missing id.
    let missing_id = read_sheet_rels_targeting_tables(
        &[("rId1", "worksheet", "worksheets/sheet1.xml")],
        &[
            ("xl/worksheets/sheet1.xml", "<sheetData/>"),
            ("xl/worksheets/_rels/sheet1.xml.rels", sheet_rels),
            (
                "xl/tables/table1.xml",
                r#"<table name="T" ref="A1:A2"><tableColumns count="1"><tableColumn id="1" name="A"/></tableColumns></table>"#,
            ),
        ],
        &[
            ("/xl/worksheets/sheet1.xml", WORKSHEET_CT),
            ("/xl/tables/table1.xml", TABLE_CT),
        ],
    );
    let error = import_workbook(&missing_id, &Limits::default()).expect_err("missing id");
    assert!(matches!(error, OoxmlError::InvalidTable { .. }));

    // Width mismatch validated by core Table.
    let width_mismatch = read_sheet_rels_targeting_tables(
        &[("rId1", "worksheet", "worksheets/sheet1.xml")],
        &[
            ("xl/worksheets/sheet1.xml", "<sheetData/>"),
            ("xl/worksheets/_rels/sheet1.xml.rels", sheet_rels),
            (
                "xl/tables/table1.xml",
                r#"<table id="1" name="T" ref="A1:B2"><tableColumns count="1"><tableColumn id="1" name="A"/></tableColumns></table>"#,
            ),
        ],
        &[
            ("/xl/worksheets/sheet1.xml", WORKSHEET_CT),
            ("/xl/tables/table1.xml", TABLE_CT),
        ],
    );
    let error = import_workbook(&width_mismatch, &Limits::default()).expect_err("width");
    assert!(matches!(
        error,
        OoxmlError::Workbook {
            error: WorkbookError::InvalidTable { .. }
        }
    ));

    // Invalid table name validated by core Table.
    let bad_name = read_sheet_rels_targeting_tables(
        &[("rId1", "worksheet", "worksheets/sheet1.xml")],
        &[
            ("xl/worksheets/sheet1.xml", "<sheetData/>"),
            ("xl/worksheets/_rels/sheet1.xml.rels", sheet_rels),
            (
                "xl/tables/table1.xml",
                r#"<table id="1" name="Bad Name" ref="A1:A2"><tableColumns count="1"><tableColumn id="1" name="A"/></tableColumns></table>"#,
            ),
        ],
        &[
            ("/xl/worksheets/sheet1.xml", WORKSHEET_CT),
            ("/xl/tables/table1.xml", TABLE_CT),
        ],
    );
    let error = import_workbook(&bad_name, &Limits::default()).expect_err("bad name");
    assert!(matches!(
        error,
        OoxmlError::Workbook {
            error: WorkbookError::InvalidTable { .. }
        }
    ));
}

#[test]
fn resolves_external_links_with_external_and_internal_targets() {
    let workbook = r#"
<sheets><sheet name="Sheet" sheetId="1" r:id="rId1"/></sheets>
<externalReferences><externalReference r:id="rId2"/><externalReference r:id="rId3"/></externalReferences>"#;
    let external1 = r#"<externalLink xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><externalBook r:id="rId1"><sheetNames><sheetName val="Sheet1"/><sheetName val="Sheet 2"/></sheetNames><sheetDataSet><sheetData sheetId="0"><row r="1"><cell r="A1"><v>99</v></cell></row></sheetData></sheetDataSet></externalBook></externalLink>"#;
    let external1_rels = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/externalLinkPath" Target="ext.xlsx" TargetMode="External"/>
</Relationships>"#;
    let external2 = r#"<externalLink xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><externalBook r:id="rId1"><sheetNames><sheetName val="Internal"/></sheetNames></externalBook></externalLink>"#;
    let external2_rels = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/externalLinkPath" Target="/xl/worksheets/sheet1.xml"/>
</Relationships>"#;
    let bytes = build_xlsx(
        workbook,
        &[
            ("rId1", "worksheet", "worksheets/sheet1.xml"),
            ("rId2", "externalLink", "externalLinks/externalLink1.xml"),
            ("rId3", "externalLink", "externalLinks/externalLink2.xml"),
        ],
        &[
            ("xl/worksheets/sheet1.xml", "<sheetData/>"),
            ("xl/externalLinks/externalLink1.xml", external1),
            (
                "xl/externalLinks/_rels/externalLink1.xml.rels",
                external1_rels,
            ),
            ("xl/externalLinks/externalLink2.xml", external2),
            (
                "xl/externalLinks/_rels/externalLink2.xml.rels",
                external2_rels,
            ),
        ],
        &[
            ("/xl/worksheets/sheet1.xml", WORKSHEET_CT),
            ("/xl/externalLinks/externalLink1.xml", EXTERNAL_LINK_CT),
            ("/xl/externalLinks/externalLink2.xml", EXTERNAL_LINK_CT),
        ],
    );
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(workbook.external_links().len(), 2);
    let link1 = &workbook.external_links()[0];
    assert_eq!(link1.index(), 1);
    assert_eq!(link1.book().target(), "ext.xlsx");
    assert_eq!(link1.book().relationship_id(), Some("rId1"));
    assert_eq!(
        link1.book().target_mode(),
        Some(ExternalTargetMode::External)
    );
    assert_eq!(link1.book().sheet_names(), ["Sheet1", "Sheet 2"]);
    let link2 = &workbook.external_links()[1];
    assert_eq!(link2.index(), 2);
    assert_eq!(link2.book().target(), "xl/worksheets/sheet1.xml");
    assert_eq!(
        link2.book().target_mode(),
        Some(ExternalTargetMode::Internal)
    );
    assert_eq!(link2.book().sheet_names(), ["Internal"]);
    assert_eq!(
        package
            .package()
            .part_by_name("xl/externalLinks/externalLink1.xml")
            .expect("part")
            .payload(),
        external1.as_bytes()
    );
    let document = import_document(&package, &Limits::default()).expect("document");
    assert!(document.capabilities().has_external_links);
}

#[test]
fn rejects_external_links_with_missing_relationships_and_malformed_xml() {
    let workbook = r#"<sheets><sheet name="Sheet" sheetId="1" r:id="rId1"/></sheets><externalReferences><externalReference r:id="rId2"/></externalReferences>"#;
    let rels_ok = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/externalLinkPath" Target="ext.xlsx" TargetMode="External"/>
</Relationships>"#;
    let build = |part_xml: &str, link_rels: &str| {
        let bytes = build_xlsx(
            workbook,
            &[
                ("rId1", "worksheet", "worksheets/sheet1.xml"),
                ("rId2", "externalLink", "externalLinks/externalLink1.xml"),
            ],
            &[
                ("xl/worksheets/sheet1.xml", "<sheetData/>"),
                ("xl/externalLinks/externalLink1.xml", part_xml),
                ("xl/externalLinks/_rels/externalLink1.xml.rels", link_rels),
            ],
            &[
                ("/xl/worksheets/sheet1.xml", WORKSHEET_CT),
                ("/xl/externalLinks/externalLink1.xml", EXTERNAL_LINK_CT),
            ],
        );
        read_package(&bytes, &Limits::default()).expect("package")
    };

    let missing_rel = build(
        r#"<externalLink xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><externalBook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:id="rId9"><sheetNames/></externalBook></externalLink>"#,
        rels_ok,
    );
    assert!(matches!(
        import_workbook(&missing_rel, &Limits::default()),
        Err(OoxmlError::InvalidExternalLink { .. })
    ));

    let missing_id = build(
        r#"<externalLink xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><externalBook><sheetNames/></externalBook></externalLink>"#,
        rels_ok,
    );
    assert!(matches!(
        import_workbook(&missing_id, &Limits::default()),
        Err(OoxmlError::InvalidExternalLink { .. })
    ));

    let malformed = build(r#"<externalLink><externalBook"#, rels_ok);
    assert!(matches!(
        import_workbook(&malformed, &Limits::default()),
        Err(OoxmlError::Xml { ref part, .. }) if part == "xl/externalLinks/externalLink1.xml"
    ));

    let missing_workbook_rel = read_package(
        &build_xlsx(
            r#"<sheets><sheet name="Sheet" sheetId="1" r:id="rId1"/></sheets><externalReferences><externalReference r:id="rId9"/></externalReferences>"#,
            &[("rId1", "worksheet", "worksheets/sheet1.xml")],
            &[("xl/worksheets/sheet1.xml", "<sheetData/>")],
            &[("/xl/worksheets/sheet1.xml", WORKSHEET_CT)],
        ),
        &Limits::default(),
    )
    .expect("package");
    assert!(matches!(
        import_workbook(&missing_workbook_rel, &Limits::default()),
        Err(OoxmlError::InvalidWorkbook { .. })
    ));
}

#[test]
fn rejects_a_worksheet_part_used_by_two_sheets() {
    let bytes = build_xlsx(
        r#"<sheets><sheet name="A" sheetId="1" r:id="rId1"/><sheet name="B" sheetId="2" r:id="rId2"/></sheets>"#,
        &[
            ("rId1", "worksheet", "worksheets/sheet1.xml"),
            ("rId2", "worksheet", "/xl/worksheets/sheet1.xml"),
        ],
        &[("xl/worksheets/sheet1.xml", "<sheetData/>")],
        &[("/xl/worksheets/sheet1.xml", WORKSHEET_CT)],
    );
    let error = import_bytes(&bytes).expect_err("shared worksheet part");
    assert!(
        matches!(&error, OoxmlError::InvalidWorkbook { detail, .. }
            if detail.contains("\"B\"") && detail.contains("xl/worksheets/sheet1.xml")),
        "{error:?}"
    );
}

#[test]
fn content_type_overrides_report_duplicates_before_case_conflicts() {
    for (second, exact) in [("/xl/A.xml", true), ("/xl/a.XML", false)] {
        let bytes = build_xlsx(
            r#"<sheets><sheet name="A" sheetId="1" r:id="rId1"/></sheets>"#,
            &[("rId1", "worksheet", "worksheets/sheet1.xml")],
            &[("xl/worksheets/sheet1.xml", "<sheetData/>")],
            &[("/xl/A.xml", "a/b"), ("/xl/z.xml", "a/b"), (second, "a/b")],
        );
        let error = read_package(&bytes, &Limits::default()).expect_err("conflict");
        if exact {
            assert!(
                matches!(error, OoxmlError::DuplicateContentTypeOverride { part } if part == "xl/A.xml")
            );
        } else {
            assert!(
                matches!(error, OoxmlError::CaseConflict { existing, incoming }
                if existing == "xl/A.xml" && incoming == "xl/a.XML")
            );
        }
    }
}
