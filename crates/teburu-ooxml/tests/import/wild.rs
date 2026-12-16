use super::*;

#[test]
fn imports_wild_formualizer_date1904_fixture() {
    let Some(bytes) = read_wild("formualizer/date1904_x15.xlsx") else {
        return;
    };
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(workbook.calc_settings().date_system(), DateSystem::Date1904);
    assert!(workbook.calc_settings().full_calc_on_load());
    assert_eq!(cell_number(&workbook, "Dates", "A1"), 43844.0);
    assert_eq!(cell_number(&workbook, "Dates", "A2"), 1.0);
    let b1 = workbook
        .sheet_by_name("Dates")
        .and_then(|sheet| sheet.cell(a1("B1")))
        .and_then(|cell| cell.formula())
        .expect("B1 formula");
    assert_eq!(b1.raw_text(), "YEAR(A1)");
    assert_eq!(b1.cached_value(), None);
    let c1 = workbook
        .sheet_by_name("Dates")
        .and_then(|sheet| sheet.cell(a1("C1")))
        .and_then(|cell| cell.formula())
        .expect("C1 formula");
    assert_eq!(c1.raw_text(), "A1+1");
    assert_eq!(c1.cached_value(), None);
    assert_eq!(
        import_workbook(&package, &Limits::default()).expect("repeat"),
        workbook
    );
    let document = import_document(&package, &Limits::default()).expect("doc");
    assert!(document.is_f0_eligible());
    assert_eq!(package.emit().expect("F0"), bytes);
}

#[test]
fn imports_wild_ironcalc_xlookup_fixture() {
    let Some(bytes) = read_wild("ironcalc/calc_XLOOKUP.xlsx") else {
        return;
    };
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(workbook.sheets().len(), 10);
    assert_eq!(workbook.sheets()[0].name().as_str(), "Errors");
    assert_eq!(workbook.sheets()[9].name().as_str(), "MultipleElements");

    let errors_sheet = workbook.sheet_by_name("Errors").expect("Errors");
    assert_eq!(cell_text(&workbook, "Errors", "A1"), "Country");
    let h3 = errors_sheet.cell(a1("H3")).expect("H3");
    assert!(matches!(h3.content(), CellContent::Formula(_)));
    let formula = h3.formula().expect("formula");
    assert_eq!(formula.raw_text(), "_xlfn.XLOOKUP(E2,A:A,TRUE)");
    assert_eq!(
        formula.cached_value(),
        Some(&CellValue::error(ExcelError::Value))
    );
    let n1 = errors_sheet
        .cell(a1("N1"))
        .and_then(|cell| cell.formula())
        .expect("N1 formula");
    assert_eq!(n1.raw_text(), "_xlfn.XLOOKUP(,L:L,M:M,,1,2)");
    assert_eq!(
        n1.cached_value(),
        Some(&CellValue::number(6.0).expect("finite"))
    );

    let exact = workbook.sheet_by_name("ExactMatch").expect("ExactMatch");
    let y1 = exact
        .cell(a1("Y1"))
        .and_then(|cell| cell.formula())
        .expect("Y1");
    let shared = match y1.kind() {
        FormulaKind::Shared {
            index,
            master,
            range,
        } => (index, master, range),
        other => panic!("expected shared formula, got {other:?}"),
    };
    assert_eq!(shared.0, 0);
    assert_eq!(shared.1, Some(a1("Y1")));
    assert_eq!(shared.2, Some(RangeRef::parse_a1("Y1:Y24").expect("range")));
    let exact_cells = exact.cell_count();
    assert!(exact_cells > 150, "{exact_cells}");

    let document = import_document(&package, &Limits::default()).expect("doc");
    assert!(document.is_f0_eligible());
    assert_eq!(
        import_workbook(&package, &Limits::default()).expect("repeat"),
        workbook
    );
    assert_eq!(package.emit().expect("F0"), bytes);
}

#[test]
fn imports_wild_calamine_shared_formulas_fixture() {
    let Some(bytes) = read_wild("calamine/shared_formulas.xlsx") else {
        return;
    };
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(workbook.sheets().len(), 2);
    let sheet = workbook.sheet_by_name("Sheet1").expect("Sheet1");
    assert!(sheet.cell_count() > 1000);

    let range = RangeRef::parse_a1("B2:B65").expect("range");
    let master = sheet
        .cell(a1("B2"))
        .and_then(|cell| cell.formula())
        .expect("master");
    assert_eq!(master.raw_text(), "$A2*C$1+A2");
    assert_eq!(
        master.kind(),
        FormulaKind::shared(0, Some(a1("B2")), Some(range))
    );
    assert_eq!(
        master.cached_value(),
        Some(&CellValue::number(8.0).expect("finite"))
    );
    let member = sheet
        .cell(a1("B3"))
        .and_then(|cell| cell.formula())
        .expect("member");
    assert_eq!(member.raw_text(), "");
    assert_eq!(
        member.kind(),
        FormulaKind::shared(0, Some(a1("B2")), Some(range))
    );
    assert_eq!(
        member.cached_value(),
        Some(&CellValue::number(12.0).expect("finite"))
    );

    let array = sheet
        .cell(a1("F1"))
        .and_then(|cell| cell.formula())
        .expect("array");
    assert_eq!(
        array.kind(),
        FormulaKind::array(Some(RangeRef::parse_a1("F1:F3").expect("range")))
    );
    assert_eq!(array.raw_text(), "A1:A3*2");

    let boolean = sheet
        .cell(a1("D1"))
        .and_then(|cell| cell.formula())
        .expect("D1");
    assert_eq!(boolean.raw_text(), "IF(A1>=100,A1>B1,A1<=C$1)");
    assert_eq!(boolean.cached_value(), Some(&CellValue::boolean(true)));

    let data_sheet = workbook.sheet_by_name("Data").expect("Data");
    let data_member = data_sheet
        .cell(a1("B2"))
        .and_then(|cell| cell.formula())
        .expect("Data B2");
    assert_eq!(
        data_member.kind(),
        FormulaKind::shared(
            0,
            Some(a1("B1")),
            Some(RangeRef::parse_a1("B1:B32").expect("range"))
        )
    );
    assert_eq!(
        data_member.cached_value(),
        Some(&CellValue::number(20.0).expect("finite"))
    );
    let document = import_document(&package, &Limits::default()).expect("doc");
    assert!(document.is_f0_eligible());
    assert_eq!(package.emit().expect("F0"), bytes);
}

#[test]
fn imports_wild_calamine_rich_text_shared_strings_fixture() {
    let Some(bytes) = read_wild("calamine/rich_text_shared_strings.xlsx") else {
        return;
    };
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(workbook.sheets().len(), 3);
    assert_eq!(cell_text(&workbook, "Feuil1", "A1"), "test1");
    assert_eq!(cell_text(&workbook, "Feuil1", "A2"), "test2 other");
    assert_eq!(cell_text(&workbook, "Feuil1", "A3"), "test3 aaa");
    assert_eq!(cell_text(&workbook, "Feuil1", "A4"), "test4");
    assert_eq!(
        workbook
            .sheet_by_name("Feuil1")
            .expect("sheet")
            .cell_count(),
        4
    );
    assert_eq!(package.emit().expect("F0"), bytes);
}

#[test]
fn imports_wild_poi_strict_sample_fixture() {
    let Some(bytes) = read_wild("poi/SampleSS.strict.xlsx") else {
        return;
    };
    let package = read_package(&bytes, &Limits::default()).expect("package");
    assert_eq!(
        package.namespace_flavor(),
        teburu_ooxml::NamespaceFlavor::Strict
    );
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(workbook.sheets().len(), 3);
    let names: Vec<&str> = workbook
        .sheets()
        .iter()
        .map(|sheet| sheet.name().as_str())
        .collect();
    assert_eq!(names, ["First Sheet", "Sheet Number 2", "Sheet3"]);
    assert_eq!(cell_number(&workbook, "Sheet Number 2", "A7"), 1.0);
    assert_eq!(cell_number(&workbook, "Sheet Number 2", "B7"), 10.0);
    assert_eq!(cell_number(&workbook, "Sheet Number 2", "C7"), 2.0);
    let d7 = workbook
        .sheet_by_name("Sheet Number 2")
        .and_then(|sheet| sheet.cell(a1("D7")))
        .and_then(|cell| cell.formula())
        .expect("D7 formula");
    assert_eq!(d7.raw_text(), "SUM(A7:C7)");
    assert_eq!(
        d7.cached_value(),
        Some(&CellValue::number(13.0).expect("finite"))
    );
    let document = import_document(&package, &Limits::default()).expect("doc");
    assert!(document.is_f0_eligible());
    assert_eq!(package.emit().expect("F0"), bytes);
}

#[test]
fn imports_wild_poi_structured_references_tables_fixture() {
    let Some(bytes) = read_wild("poi/StructuredReferences.xlsx") else {
        return;
    };
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(workbook.sheets().len(), 2);
    assert_eq!(workbook.tables().len(), 1);
    let table = &workbook.tables()[0];
    assert_eq!(table.id(), 1);
    assert_eq!(table.name(), "\\_Prime.1");
    assert_eq!(
        table.reference(),
        RangeRef::parse_a1("A1:C7").expect("range")
    );
    assert_eq!(table.columns().len(), 3);
    assert_eq!(table.columns()[0].id(), 5);
    assert_eq!(table.columns()[0].name(), "calc=#*#");
    let calc = table.columns()[0]
        .calculated_column_formula()
        .expect("calculated formula");
    assert_eq!(
        calc.raw_text(),
        "\\_Prime.1[[#This Row],[Number]]*\\_Prime.1[[#This Row],[Number]]"
    );
    assert_eq!(
        table.sheet(),
        workbook.sheet_by_name("Table").expect("Table sheet").id()
    );
    let formula = workbook
        .sheet_by_name("Table")
        .and_then(|sheet| sheet.cell(a1("A2")))
        .and_then(|cell| cell.formula())
        .expect("A2");
    assert_eq!(
        formula.raw_text(),
        "\\_Prime.1[[#This Row],[Number]]*\\_Prime.1[[#This Row],[Number]]"
    );
    let document = import_document(&package, &Limits::default()).expect("doc");
    assert!(document.is_f0_eligible());
    assert_eq!(package.emit().expect("F0"), bytes);
}

#[test]
fn imports_wild_elixcee_mixed_types_fixture() {
    let Some(bytes) = read_wild("elixcee/mixed_types.xlsx") else {
        return;
    };
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(cell_number(&workbook, "Sheet1", "A1"), 42.0);
    assert_eq!(cell_text(&workbook, "Sheet1", "B1"), "hello");
    let sheet = workbook.sheet_by_name("Sheet1").expect("sheet");
    assert_eq!(
        sheet
            .cell(a1("C1"))
            .and_then(|cell| cell.value().and_then(CellValue::as_bool)),
        Some(true)
    );
    let expected_decimal: f64 = "3.14".parse().expect("valid float");
    assert_eq!(cell_number(&workbook, "Sheet1", "A2"), expected_decimal);
    assert_eq!(cell_text(&workbook, "Sheet1", "B2"), "world");
    assert_eq!(
        sheet
            .cell(a1("C2"))
            .and_then(|cell| cell.value().and_then(CellValue::as_bool)),
        Some(false)
    );
    assert_eq!(cell_number(&workbook, "Sheet1", "A3"), 0.0);
    assert_eq!(cell_text(&workbook, "Sheet1", "B3"), "");
    assert_eq!(package.emit().expect("F0"), bytes);
}

#[test]
fn imports_wild_wolfxl_external_links_fixture() {
    let Some(bytes) = read_wild("wolfxl/external_links_basic.xlsx") else {
        return;
    };
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(workbook.external_links().len(), 1);
    let book = workbook.external_links()[0].book();
    assert_eq!(workbook.external_links()[0].index(), 1);
    assert_eq!(book.target(), "ext.xlsx");
    assert_eq!(book.relationship_id(), Some("rId1"));
    assert_eq!(book.target_mode(), Some(ExternalTargetMode::External));
    assert_eq!(book.sheet_names(), ["Sheet1"]);
    let formula = workbook
        .sheet_by_name("Sheet")
        .and_then(|sheet| sheet.cell(a1("A1")))
        .and_then(|cell| cell.formula())
        .expect("A1 formula");
    assert_eq!(formula.raw_text(), "='[ext.xlsx]Sheet1'!$A$1");
    assert_eq!(
        formula.cached_value(),
        Some(&CellValue::number(99.0).expect("finite"))
    );
    let document = import_document(&package, &Limits::default()).expect("doc");
    assert!(document.is_f0_eligible());
    assert_eq!(package.emit().expect("F0"), bytes);
}

#[test]
fn imports_wild_vba_and_macro_sheets_parse_only() {
    let Some(vba_bytes) = read_wild("calamine/vba.xlsm") else {
        return;
    };
    let vba_package = read_package(&vba_bytes, &Limits::default()).expect("vba package");
    assert!(vba_package.vba_project().is_some());
    let vba_workbook = import_workbook(&vba_package, &Limits::default()).expect("vba import");
    assert_eq!(vba_workbook.sheets().len(), 3);
    let vba_document = import_document(&vba_package, &Limits::default()).expect("vba doc");
    assert!(vba_document.capabilities().has_vba_project);
    assert!(
        vba_document
            .fidelity()
            .opaque_features()
            .iter()
            .any(|feature| feature == "vba_project")
    );
    assert!(vba_document.is_f0_eligible());
    assert_eq!(vba_package.emit().expect("F0"), vba_bytes);

    let Some(macro_bytes) = read_wild("calamine/macro_sheets.xlsm") else {
        return;
    };
    let macro_package = read_package(&macro_bytes, &Limits::default()).expect("macro package");
    let macro_workbook = import_workbook(&macro_package, &Limits::default()).expect("macro import");
    let kinds: Vec<SheetKind> = macro_workbook
        .sheets()
        .iter()
        .map(teburu_core::Sheet::kind)
        .collect();
    assert_eq!(
        kinds,
        [
            SheetKind::Worksheet,
            SheetKind::MacroSheet,
            SheetKind::MacroSheet
        ]
    );
    assert_eq!(macro_workbook.sheets()[1].name().as_str(), "Macro1");
    assert_eq!(macro_workbook.sheets()[2].name().as_str(), "Intl1");
    assert!(macro_workbook.sheets()[1].data().is_empty());
    assert!(macro_workbook.sheets()[2].data().is_empty());
    let macro_document = import_document(&macro_package, &Limits::default()).expect("macro doc");
    assert!(macro_document.capabilities().has_non_worksheet_sheets);
    assert_eq!(macro_package.emit().expect("F0"), macro_bytes);
}

#[test]
fn imports_wild_strict_iso_paths_defined_name_and_shared_strings() {
    let Some(bytes) = read_wild("calamine/strict_iso_paths.xlsx") else {
        return;
    };
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(workbook.sheets().len(), 1);
    assert_eq!(workbook.sheets()[0].name().as_str(), "ml_out");
    assert_eq!(cell_text(&workbook, "ml_out", "B1"), "Thickness");
    assert!(workbook.sheets()[0].cell_count() > 1000);
    assert_eq!(workbook.defined_names().len(), 1);
    let name = &workbook.defined_names()[0];
    assert_eq!(name.name(), "_xlnm._FilterDatabase");
    assert!(name.is_builtin());
    assert!(name.is_hidden());
    assert_eq!(
        name.scope(),
        &DefinedNameScope::Sheet(workbook.sheets()[0].id().clone())
    );
    assert_eq!(name.refers_to(), "ml_out!$A$1:$R$76");
    let document = import_document(&package, &Limits::default()).expect("doc");
    assert!(document.is_f0_eligible());
    assert_eq!(package.emit().expect("F0"), bytes);
}

#[test]
fn imports_wild_calamine_errors_and_external_link_fixture() {
    let Some(bytes) = read_wild("calamine/errors.xlsx") else {
        return;
    };
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(workbook.sheets().len(), 3);
    assert_eq!(workbook.external_links().len(), 1);
    let book = workbook.external_links()[0].book();
    assert_eq!(book.target(), "Feuil8");
    assert_eq!(book.target_mode(), Some(ExternalTargetMode::External));
    assert_eq!(book.sheet_names(), ["Feuil8"]);
    let sheet = workbook.sheet_by_name("Feuil1").expect("Feuil1");
    assert_eq!(
        sheet
            .cell(a1("A1"))
            .and_then(|cell| cell.cached_value().and_then(CellValue::as_error)),
        Some(ExcelError::Div0)
    );
    let a2 = sheet
        .cell(a1("A2"))
        .and_then(|cell| cell.formula())
        .expect("A2");
    assert_eq!(a2.raw_text(), "A0");
    assert_eq!(a2.cached_value(), Some(&CellValue::error(ExcelError::Name)));
    assert_eq!(
        sheet
            .cell(a1("A7"))
            .and_then(|cell| cell.cached_value().and_then(CellValue::as_error)),
        Some(ExcelError::Na)
    );
    let external_payload = package
        .package()
        .part_by_name("xl/externalLinks/externalLink1.xml")
        .expect("external part")
        .payload();
    assert!(String::from_utf8_lossy(external_payload).contains("Feuil8"));
    let document = import_document(&package, &Limits::default()).expect("doc");
    assert!(document.is_f0_eligible());
    assert_eq!(package.emit().expect("F0"), bytes);
}

#[test]
fn imports_wild_calamine_nonstandard_xml_attributes_fixture() {
    let Some(bytes) = read_wild("calamine/nonstandard-xml-ns-prefix.xlsx") else {
        return;
    };
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(cell_text(&workbook, "Sheet1", "A1"), "a");
    assert_eq!(cell_text(&workbook, "Sheet1", "B1"), "b");
    assert_eq!(cell_number(&workbook, "Sheet1", "A2"), 1.0);
    assert_eq!(cell_number(&workbook, "Sheet1", "B3"), 4.0);
    assert_eq!(package.emit().expect("F0"), bytes);
}

#[test]
fn imports_wild_formualizer_tables_fixture() {
    let Some(bytes) = read_wild("formualizer/tables_xr.xlsx") else {
        return;
    };
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(workbook.tables().len(), 1);
    let table = &workbook.tables()[0];
    assert_eq!(table.name(), "Sales");
    assert_eq!(
        table.reference(),
        RangeRef::parse_a1("A1:B4").expect("range")
    );
    assert_eq!(table.columns().len(), 2);
    assert_eq!(table.columns()[0].name(), "Qty");
    assert_eq!(table.columns()[1].name(), "Price");
    assert_eq!(
        cell_text(&workbook, workbook.sheets()[0].name().as_str(), "A1"),
        "Qty"
    );
    assert_eq!(package.emit().expect("F0"), bytes);
}

#[test]
fn wild_new_error_values_and_hostile_names_fail_with_typed_errors() {
    let Some(bytes) = read_wild("calamine/new_error_values.xlsx") else {
        return;
    };
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let workbook = import_workbook(&package, &Limits::default()).expect("new error values import");
    let has_python_error = workbook.sheets().iter().any(|sheet| {
        sheet.data().values().any(|cell| {
            cell.value()
                .and_then(CellValue::as_error)
                .is_some_and(|error| error == ExcelError::Python)
        })
    });
    assert!(
        has_python_error,
        "expected a #PYTHON! error cell in fixture"
    );
    assert_eq!(package.emit().expect("F0"), bytes);

    let Some(hostile_bytes) = read_wild("opencalc/hostile-names.xlsx") else {
        return;
    };
    let hostile_package =
        read_package(&hostile_bytes, &Limits::default()).expect("hostile package");
    let error =
        import_workbook(&hostile_package, &Limits::default()).expect_err("invalid long sheet name");
    assert!(matches!(error, OoxmlError::InvalidWorkbook { .. }));
}

#[test]
fn wild_shared_string_out_of_range_is_typed() {
    let Some(bytes) = read_wild("opencalc/adversarial/shared-string-out-of-range.xlsx") else {
        return;
    };
    let package = match read_package(&bytes, &Limits::default()) {
        Ok(package) => package,
        Err(error) => {
            assert!(!error.to_string().is_empty());
            return;
        }
    };
    let error = import_workbook(&package, &Limits::default()).expect_err("out of range");
    assert!(matches!(
        error,
        OoxmlError::SharedStringOutOfRange { .. } | OoxmlError::InvalidWorksheet { .. }
    ));
}

#[test]
fn wild_corpus_import_is_parse_only_typed_and_f0_for_successes() {
    let root = wild_path("");
    if !root.is_dir() {
        return;
    }
    let mut files = Vec::new();
    collect_workbooks(&root, &mut files);
    assert!(!files.is_empty(), "wild corpus fixtures should be present");
    let mut imported = 0usize;
    for path in files {
        let bytes = std::fs::read(&path).expect("read wild fixture");
        let package = match read_package(&bytes, &Limits::default()) {
            Ok(package) => package,
            Err(error) => {
                assert!(
                    !error.to_string().is_empty(),
                    "{}: typed error should have a message",
                    path.display()
                );
                continue;
            }
        };
        match import_workbook(&package, &Limits::default()) {
            Ok(workbook) => {
                assert_eq!(
                    import_workbook(&package, &Limits::default()).expect("repeat"),
                    workbook,
                    "{}",
                    path.display()
                );
                assert_eq!(workbook.validate(), Ok(()), "{}", path.display());
                let document = import_document(&package, &Limits::default()).expect("document");
                assert!(document.is_f0_eligible(), "{}", path.display());
                assert_eq!(document.workbook(), &workbook, "{}", path.display());
                assert_eq!(package.emit().expect("F0"), bytes, "{}", path.display());
                imported += 1;
            }
            Err(error) => {
                assert!(
                    !error.to_string().is_empty(),
                    "{}: typed import error should have a message",
                    path.display()
                );
            }
        }
    }
    assert!(
        imported > 50,
        "expected most wild fixtures to import: {imported}"
    );
}

#[test]
fn calamine_import_outcomes_preserve_valid_files_and_reject_invalid_fields() {
    let limits = Limits::default();
    for file in [
        "bool_cell_values",
        "inlineStr_cdata",
        "shared_formula_large_index",
        "whitespace_trim",
        "xlsx_v_whitespace",
        "renamed_workbook_part",
        "table_header_totals_rows",
    ] {
        let bytes = read_wild(&format!("calamine/{file}.xlsx")).expect("committed fixture");
        let package = read_package(&bytes, &limits).expect("valid ZIP package");
        let result = import_document(&package, &limits);
        match file {
            "bool_cell_values" => assert!(
                matches!(result,Err(OoxmlError::InvalidWorksheet{detail,..}) if detail.contains("invalid boolean cell value") && detail.contains("FALSE"))
            ),
            "shared_formula_large_index" => assert!(
                matches!(result,Err(OoxmlError::InvalidWorksheet{detail,..}) if detail.contains("invalid shared formula index"))
            ),
            "table_header_totals_rows" => assert!(matches!(
                result,
                Err(OoxmlError::Workbook {
                    error: WorkbookError::InvalidTable { .. }
                })
            )),
            _ => assert!(
                result
                    .unwrap_or_else(|error| panic!("{file}: {error}"))
                    .is_f0_eligible()
            ),
        }
    }
}

#[test]
fn imports_hidden_rows_and_preserves_guides_separately_from_text() {
    let shared = r#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><si><t>東京</t><rPh sb="0" eb="1"><t>トウ</t></rPh><rPh sb="1" eb="2"><t>キョウ</t></rPh></si><si><t>plain</t></si></sst>"#;
    let xml = r#"<sheetData><row r="1" hidden="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row><row r="2" hidden="false"><c r="A2" t="inlineStr"><is><t>漢</t><rPh sb="0" eb="1"><t>カン</t></rPh></is></c></row><row r="9" hidden="true"/></sheetData>"#;
    let workbook = import_workbook(
        &read_shared_strings_package(shared, xml),
        &Limits::default(),
    )
    .unwrap();
    let data = workbook.sheet_at(0).unwrap().data();
    assert_eq!(cell_text(&workbook, "Sheet1", "A1"), "東京");
    assert_eq!(data.phonetic(a1("A1")), Some("トウキョウ"));
    assert_eq!(data.phonetic(a1("B1")), None);
    assert_eq!(data.phonetic(a1("A2")), Some("カン"));
    assert!(data.is_row_hidden(1));
    assert!(!data.is_row_hidden(2));
    assert!(data.is_row_hidden(9));
    assert_eq!(data.bounds().unwrap().max_row(), 2);
    assert!(import_sheet(r#"<sheetData><row hidden="maybe"/></sheetData>"#).is_err());
}

#[test]
fn phonetic_runs_replace_only_their_utf16_spans() {
    let shared = r#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><si><r><t>😀東</t></r><r><t>＆京!</t></r><rPh sb="2" eb="3"><t>トウ</t></rPh><rPh sb="4" eb="5"><t>キョウ</t></rPh></si></sst>"#;
    let xml = r#"<sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="inlineStr"><is><t>A&amp;大阪!</t><rPh sb="2" eb="4"><t>オオサカ</t></rPh></is></c></row></sheetData>"#;
    let workbook = import_workbook(
        &read_shared_strings_package(shared, xml),
        &Limits::default(),
    )
    .unwrap();
    let data = workbook.sheet_at(0).unwrap().data();
    assert_eq!(data.phonetic(a1("A1")), Some("😀トウ＆キョウ!"));
    assert_eq!(data.phonetic(a1("B1")), Some("A&オオサカ!"));
    assert_eq!(cell_text(&workbook, "Sheet1", "A1"), "😀東＆京!");
}

#[test]
fn phonetic_runs_reject_overlaps_and_invalid_utf16_boundaries() {
    for attrs in [
        r#"sb="0" eb="1""#,
        r#"sb="1" eb="2""#,
        r#"sb="2" eb="2""#,
        r#"sb="2" eb="4""#,
        r#"sb="2""#,
        r#"sb="x" eb="2""#,
    ] {
        let xml = format!(
            r#"<sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>😀東</t><rPh {attrs}><t>bad</t></rPh></is></c></row></sheetData>"#
        );
        assert!(
            matches!(import_sheet(&xml), Err(OoxmlError::Xml { .. })),
            "{attrs}"
        );
    }
    let xml = r#"<sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>東京</t><rPh sb="0" eb="2"><t>トウキョウ</t></rPh><rPh sb="1" eb="2"><t>キョウ</t></rPh></is></c></row></sheetData>"#;
    assert!(matches!(import_sheet(xml), Err(OoxmlError::Xml { .. })));
}
