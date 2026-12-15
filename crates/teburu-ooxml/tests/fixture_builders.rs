//! Tests for the deterministic synthetic OOXML fixture builders (M3-26).

use teburu_core::{
    CalcMode, CellAddr, CellValue, DateSystem, DefinedNameScope, DocumentEdit, EditOutcome,
    ExcelError, FormulaKind, Limits, RangeRef, SheetKind, SheetVisibility,
};
use teburu_ooxml::fixtures::{
    CalcSettingsFixture, ConditionalFormattingFixture, DefinedNameFixture, RichTextRun,
    TableColumnFixture, TableFixture, WorkbookFixtureBuilder,
};
use teburu_ooxml::validate::{summarize_package, validate_bytes, validate_package};
use teburu_ooxml::{
    EmitOptions, NamespaceFlavor, OoxmlError, OoxmlWorkbookKind, emit_document, import_document,
    import_workbook, read_package,
};

fn assert_valid_and_f0(bytes: &[u8]) -> teburu_ooxml::OoxmlPackage {
    let report = validate_bytes(bytes, &Limits::default());
    assert!(
        report.is_valid(),
        "validation errors: {:#?}",
        report.errors()
    );
    let package = read_package(bytes, &Limits::default()).expect("valid package");
    assert_eq!(package.emit().expect("F0 emit"), bytes);
    package
}

fn addr(input: &str) -> CellAddr {
    CellAddr::parse_a1(input).expect("valid address")
}

#[test]
fn minimal_packages_cover_all_flavors_and_namespaces_deterministically() {
    for kind in [
        OoxmlWorkbookKind::Xlsx,
        OoxmlWorkbookKind::Xlsm,
        OoxmlWorkbookKind::Xltx,
        OoxmlWorkbookKind::Xltm,
    ] {
        for flavor in [NamespaceFlavor::Transitional, NamespaceFlavor::Strict] {
            let mut builder = WorkbookFixtureBuilder::new(kind, flavor);
            builder
                .sheet_mut(0)
                .expect("sheet")
                .set_value("A1", CellValue::Number(42.0))
                .expect("cell");
            let bytes = builder.build().expect("build minimal package");
            let again = builder.build().expect("rebuild deterministic");
            assert_eq!(bytes, again, "deterministic output for {kind} {flavor:?}");
            let package = assert_valid_and_f0(&bytes);
            assert_eq!(package.kind(), kind);
            assert_eq!(package.namespace_flavor(), flavor);
            assert_eq!(package.format().extension_hint, kind.extension_hint());
            let workbook = import_workbook(&package, &Limits::default()).expect("import");
            assert_eq!(workbook.sheets().len(), 1);
            assert_eq!(workbook.sheets()[0].name().as_str(), "Sheet1");
            assert_eq!(
                workbook.sheets()[0]
                    .cell(addr("A1"))
                    .and_then(|c| c.value()),
                Some(&CellValue::Number(42.0))
            );
            let document = import_document(&package, &Limits::default()).expect("document");
            assert!(document.is_f0_eligible());
            let emitted =
                emit_document(&document, EmitOptions::default(), &Limits::default()).expect("F0");
            assert_eq!(emitted.bytes, bytes);
            assert!(emitted.report.f0_byte_identical);
        }
    }
}

#[test]
fn features_shared_rich_and_inline_strings_import_and_validate() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let plain = builder.add_shared_string("plain value");
    let rich = builder.add_rich_shared_string(&[
        RichTextRun::bold("Bold"),
        RichTextRun::plain(" and "),
        RichTextRun::italic("italic"),
    ]);
    builder.enable_styles();
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet.set_shared_string("A1", plain).expect("shared");
    sheet.set_shared_string("B1", rich).expect("rich shared");
    sheet
        .set_inline_rich_string(
            "C1",
            &[
                RichTextRun::styled("A", true, false),
                RichTextRun::styled("B", false, true),
            ],
        )
        .expect("inline rich");
    sheet
        .set_value("D1", CellValue::text(" inline "))
        .expect("inline");
    sheet.set_style_index("D1", Some(0)).expect("style");
    let bytes = builder.build().expect("build");
    let package = assert_valid_and_f0(&bytes);
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    let grid = workbook.sheet_at(0).expect("sheet");
    assert_eq!(
        grid.cell(addr("A1")).and_then(|c| c.value()),
        Some(&CellValue::text("plain value"))
    );
    assert_eq!(
        grid.cell(addr("B1")).and_then(|c| c.value()),
        Some(&CellValue::text("Bold and italic"))
    );
    assert_eq!(
        grid.cell(addr("C1")).and_then(|c| c.value()),
        Some(&CellValue::text("AB"))
    );
    assert_eq!(
        grid.cell(addr("D1")).and_then(|c| c.value()),
        Some(&CellValue::text(" inline "))
    );
    assert_eq!(
        grid.cell(addr("D1"))
            .and_then(teburu_core::Cell::style_index),
        Some(0)
    );
    assert!(package.package().contains_name("xl/sharedStrings.xml"));
    assert!(package.package().contains_name("xl/styles.xml"));
}

#[test]
fn features_all_formula_forms_and_metadata_skeleton() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.enable_metadata_skeleton();
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet
        .set_formula_cached("A1", "1+2", Some(CellValue::Number(3.0)))
        .expect("normal");
    sheet
        .set_formula_cached("B1", "\"a\"&\"b\"", Some(CellValue::text("ab")))
        .expect("text cache");
    sheet
        .set_formula_cached("C1", "1/0", Some(CellValue::error(ExcelError::Div0)))
        .expect("error cache");
    sheet
        .set_shared_formula_master("A2", 0, "A2:A4", "B2+1")
        .expect("shared master");
    sheet
        .set_shared_formula_member("A3", 0, Some(CellValue::Number(20.0)))
        .expect("shared member");
    sheet
        .set_array_formula("B2", "B2:C3", "SEQUENCE(2,2)")
        .expect("array");
    sheet
        .set_data_table_formula("C2", "C2:D3", true, true, "TABLE(1,2)")
        .expect("data table");
    sheet
        .set_dynamic_array_formula("D2", "D2:D4", "_xlfn.SEQUENCE(3)")
        .expect("dynamic");
    sheet.set_cell_metadata("D2", Some(1), None).expect("cm");
    let bytes = builder.build().expect("build");
    let package = assert_valid_and_f0(&bytes);
    assert!(package.package().contains_name("xl/metadata.xml"));
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    let grid = workbook.sheet_at(0).expect("sheet");
    let a1 = grid
        .cell(addr("A1"))
        .and_then(|cell| cell.formula())
        .expect("A1");
    assert_eq!(a1.raw_text(), "1+2");
    assert_eq!(a1.kind(), FormulaKind::Normal);
    assert_eq!(a1.cached_value(), Some(&CellValue::Number(3.0)));
    assert_eq!(
        grid.cell(addr("B1"))
            .and_then(|cell| cell.cached_value())
            .cloned(),
        Some(CellValue::text("ab"))
    );
    assert_eq!(
        grid.cell(addr("C1"))
            .and_then(|cell| cell.cached_value())
            .cloned(),
        Some(CellValue::error(ExcelError::Div0))
    );
    let shared = grid
        .cell(addr("A2"))
        .and_then(|cell| cell.formula())
        .expect("shared master");
    assert_eq!(
        shared.kind(),
        FormulaKind::shared(
            0,
            Some(addr("A2")),
            Some(RangeRef::parse_a1("A2:A4").expect("range"))
        )
    );
    let member = grid
        .cell(addr("A3"))
        .and_then(|cell| cell.formula())
        .expect("shared member");
    assert_eq!(member.raw_text(), "");
    assert_eq!(
        member.kind(),
        FormulaKind::shared(
            0,
            Some(addr("A2")),
            Some(RangeRef::parse_a1("A2:A4").expect("range"))
        )
    );
    assert_eq!(
        grid.cell(addr("B2"))
            .and_then(|cell| cell.formula())
            .map(teburu_core::Formula::kind),
        Some(FormulaKind::array(Some(
            RangeRef::parse_a1("B2:C3").expect("range")
        )))
    );
    assert_eq!(
        grid.cell(addr("C2"))
            .and_then(|cell| cell.formula())
            .map(teburu_core::Formula::kind),
        Some(FormulaKind::data_table(
            Some(RangeRef::parse_a1("C2:D3").expect("range")),
            true,
            true
        ))
    );
    assert_eq!(
        grid.cell(addr("D2"))
            .and_then(|cell| cell.formula())
            .map(teburu_core::Formula::kind),
        Some(FormulaKind::dynamic_array(Some(
            RangeRef::parse_a1("D2:D4").expect("range")
        )))
    );
    assert_eq!(
        grid.cell(addr("D2"))
            .and_then(teburu_core::Cell::metadata_cm),
        Some(1)
    );
    let document = import_document(&package, &Limits::default()).expect("document");
    assert!(document.capabilities().has_shared_formulas);
    assert!(document.capabilities().has_array_formulas);
    assert!(document.capabilities().has_data_table_formulas);
    assert!(document.capabilities().has_dynamic_array_formulas);
}

#[test]
fn features_tables_defined_names_external_links_and_calc_settings() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.add_worksheet("Data");
    let mut table = TableFixture::new(1, "Sales", "A1:C4")
        .with_totals_row(true)
        .with_column(TableColumnFixture::new(1, "Qty").with_totals_function("sum"))
        .with_column(
            TableColumnFixture::new(2, "Price")
                .with_totals_function("sum")
                .with_totals_label("Total"),
        )
        .with_column(
            TableColumnFixture::new(3, "Total").with_calculated_formula("[@Qty]*[@Price]"),
        );
    let sheet = builder.sheet_mut(1).expect("sheet");
    for (cell, value) in [
        ("A1", "Qty"),
        ("B1", "Price"),
        ("C1", "Total"),
        ("A2", "2"),
        ("B2", "3"),
        ("C2", "6"),
    ] {
        sheet.set_value(cell, CellValue::text(value)).expect("cell");
    }
    // Tables with an explicit totals row must fit the reference range.
    table.header_row_count = 1;
    table.totals_row_count = 1;
    sheet.add_table(table);
    builder.add_defined_name(DefinedNameFixture::workbook("GlobalTotal", "Data!$C$2"));
    builder.add_defined_name(
        DefinedNameFixture::sheet(1, "LocalQty", "Data!$A$2")
            .with_hidden(true)
            .with_comment("local name comment"),
    );
    builder.add_defined_name(DefinedNameFixture::workbook(
        "_xlnm.Print_Area",
        "Data!$A$1:$C$4",
    ));
    let link_index = builder.add_external_link("file:///C:/external.xlsx", &["Sheet1", "Other"]);
    assert_eq!(link_index, 1);
    builder.set_calc_settings(CalcSettingsFixture {
        mode: CalcMode::Manual,
        iterate: true,
        iterate_count: 42,
        iterate_delta: 0.01,
        full_calc_on_load: true,
        date_1904: true,
    });
    let bytes = builder.build().expect("build");
    let package = assert_valid_and_f0(&bytes);
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(workbook.tables().len(), 1);
    let table = &workbook.tables()[0];
    assert_eq!(table.name(), "Sales");
    assert_eq!(table.id(), 1);
    assert_eq!(table.totals_row_count(), 1);
    assert_eq!(table.columns().len(), 3);
    assert_eq!(table.columns()[0].totals_row_function(), Some("sum"));
    assert_eq!(table.columns()[1].totals_row_label(), Some("Total"));
    assert_eq!(
        table.columns()[2]
            .calculated_column_formula()
            .map(teburu_core::Formula::raw_text),
        Some("[@Qty]*[@Price]")
    );
    assert_eq!(workbook.defined_names().len(), 3);
    let global = workbook
        .defined_name(&DefinedNameScope::Workbook, "GlobalTotal")
        .expect("global name");
    assert_eq!(global.refers_to(), "Data!$C$2");
    let local_sheet_id = workbook.sheets()[1].id().clone();
    let local = workbook
        .defined_name(&DefinedNameScope::Sheet(local_sheet_id), "LocalQty")
        .expect("local name");
    assert!(local.is_hidden());
    assert_eq!(local.comment(), Some("local name comment"));
    let builtin = workbook
        .defined_name(&DefinedNameScope::Workbook, "_xlnm.Print_Area")
        .expect("builtin");
    assert!(builtin.is_builtin());
    assert_eq!(workbook.external_links().len(), 1);
    let link = &workbook.external_links()[0];
    assert_eq!(link.index(), 1);
    assert_eq!(link.book().target(), "file:///C:/external.xlsx");
    assert_eq!(link.book().sheet_names(), ["Sheet1", "Other"]);
    let calc = workbook.calc_settings();
    assert_eq!(calc.mode(), CalcMode::Manual);
    assert!(calc.iterate());
    assert_eq!(calc.iterate_count(), 42);
    assert!((calc.iterate_delta() - 0.01).abs() < f64::EPSILON);
    assert!(calc.full_calc_on_load());
    assert_eq!(calc.date_system(), DateSystem::Date1904);
    let summary = summarize_package(&package, &Limits::default()).expect("summary");
    assert_eq!(summary.tables.len(), 1);
    assert_eq!(summary.defined_names.len(), 3);
    assert_eq!(summary.external_links.len(), 1);
    assert_eq!(summary.calc_settings.mode, CalcMode::Manual);
    assert_eq!(summary.sheet("Data").expect("sheet").cell_count(), 6);
}

#[test]
fn features_sheet_kinds_and_visibility_import_without_misparsing() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsm, NamespaceFlavor::Transitional);
    let hidden = builder.add_sheet("Hidden", SheetKind::Worksheet, SheetVisibility::Hidden);
    let very_hidden = builder.add_sheet(
        "VeryHidden",
        SheetKind::Worksheet,
        SheetVisibility::VeryHidden,
    );
    let chart = builder.add_sheet("Chart1", SheetKind::ChartSheet, SheetVisibility::Visible);
    let dialog = builder.add_sheet("Dialog1", SheetKind::DialogSheet, SheetVisibility::Visible);
    let macro_sheet = builder.add_sheet("Macro1", SheetKind::MacroSheet, SheetVisibility::Visible);
    builder
        .sheet_mut(hidden)
        .expect("sheet")
        .set_value("A1", CellValue::Number(7.0))
        .expect("cell");
    builder
        .sheet_mut(very_hidden)
        .expect("sheet")
        .set_formula("A1", "Hidden!A1*2")
        .expect("formula");
    builder
        .sheet_mut(macro_sheet)
        .expect("sheet")
        .set_value("A1", CellValue::Number(1.0))
        .expect("macro sheet cell");
    let bytes = builder.build().expect("build");
    let package = assert_valid_and_f0(&bytes);
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    let kinds: Vec<(String, SheetKind, SheetVisibility)> = workbook
        .sheets()
        .iter()
        .map(|sheet| {
            (
                sheet.name().as_str().to_owned(),
                sheet.kind(),
                sheet.visibility(),
            )
        })
        .collect();
    assert_eq!(
        kinds,
        vec![
            (
                "Sheet1".to_owned(),
                SheetKind::Worksheet,
                SheetVisibility::Visible
            ),
            (
                "Hidden".to_owned(),
                SheetKind::Worksheet,
                SheetVisibility::Hidden
            ),
            (
                "VeryHidden".to_owned(),
                SheetKind::Worksheet,
                SheetVisibility::VeryHidden
            ),
            (
                "Chart1".to_owned(),
                SheetKind::ChartSheet,
                SheetVisibility::Visible
            ),
            (
                "Dialog1".to_owned(),
                SheetKind::DialogSheet,
                SheetVisibility::Visible
            ),
            (
                "Macro1".to_owned(),
                SheetKind::MacroSheet,
                SheetVisibility::Visible
            ),
        ]
    );
    assert_eq!(
        workbook.sheets()[hidden]
            .cell(addr("A1"))
            .and_then(|c| c.value()),
        Some(&CellValue::Number(7.0))
    );
    assert_eq!(workbook.sheets()[chart].cell_count(), 0);
    assert_eq!(workbook.sheets()[dialog].cell_count(), 0);
    assert_eq!(workbook.sheets()[macro_sheet].cell_count(), 0);
}

#[test]
fn features_comments_drawings_charts_and_pivots_preserved_as_opaque() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet
        .add_comment("A1", "Alice", "Review this cell")
        .expect("comment");
    sheet
        .add_comment("A1", "Bob", "Second comment")
        .expect("second comment");
    sheet.enable_drawing_chart();
    sheet.add_pivot_table("PivotSales");
    sheet
        .set_value("A1", CellValue::Number(10.0))
        .expect("cell");
    let bytes = builder.build().expect("build");
    let package = assert_valid_and_f0(&bytes);
    assert!(package.package().contains_name("xl/comments1.xml"));
    assert!(
        package
            .package()
            .contains_name("xl/drawings/vmlDrawing1.vml")
    );
    assert!(package.package().contains_name("xl/drawings/drawing1.xml"));
    assert!(package.package().contains_name("xl/charts/chart1.xml"));
    assert!(
        package
            .package()
            .contains_name("xl/pivotTables/pivotTable1.xml")
    );
    assert!(
        package
            .package()
            .contains_name("xl/pivotCache/pivotCacheDefinition1.xml")
    );
    assert!(
        package
            .package()
            .contains_name("xl/pivotCache/pivotCacheRecords1.xml")
    );
    let caps = package.capabilities();
    assert!(caps.has_comments);
    assert!(caps.has_drawings);
    assert!(caps.has_charts);
    assert!(caps.has_pivot_tables);
    assert!(caps.has_pivot_caches);
    let document = import_document(&package, &Limits::default()).expect("document");
    let features = document.fidelity().opaque_features();
    for expected in [
        "comments",
        "drawings",
        "charts",
        "pivot_tables",
        "pivot_caches",
    ] {
        assert!(
            features.iter().any(|feature| feature == expected),
            "missing opaque feature {expected}: {features:?}"
        );
    }
    assert_eq!(
        validate_package(&package, &Limits::default()).error_count(),
        0
    );
}

#[test]
fn features_data_validation_conditional_formatting_hyperlinks_merges_autofilter_and_extlst() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.enable_styles();
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet
        .set_value("A1", CellValue::text("Header"))
        .expect("cell");
    sheet
        .set_value("A2", CellValue::text("alpha"))
        .expect("cell");
    sheet.add_list_data_validation("A2:A10", "\"alpha,beta,gamma\"");
    sheet.add_conditional_formatting(ConditionalFormattingFixture::cell_is(
        "A2:A10",
        "equal",
        "\"alpha\"",
        1,
    ));
    sheet
        .add_hyperlink("A1", "https://example.invalid/docs")
        .expect("hyperlink");
    sheet.set_merged_cells(&["A1:B1"]);
    sheet.set_auto_filter("A1:B10");
    sheet.add_extension(
        "{11111111-2222-3333-4444-555555555555}",
        r#"<x:futureFeature xmlns:x="urn:teburu:future"><x:token keep="yes">opaque</x:token></x:futureFeature>"#,
    );
    let bytes = builder.build().expect("build");
    let package = assert_valid_and_f0(&bytes);
    let sheet_payload = package
        .package()
        .part_by_name("xl/worksheets/sheet1.xml")
        .expect("sheet part")
        .payload();
    let sheet_text = std::str::from_utf8(sheet_payload).expect("utf8");
    assert!(sheet_text.contains("<dataValidations count=\"1\">"));
    assert!(sheet_text.contains("<conditionalFormatting sqref=\"A2:A10\">"));
    assert!(sheet_text.contains("<hyperlinks>"));
    assert!(sheet_text.contains("<mergeCells count=\"1\">"));
    assert!(sheet_text.contains("<autoFilter ref=\"A1:B10\"/>"));
    assert!(sheet_text.contains("<x:futureFeature"));
    assert!(sheet_text.contains("<x:token keep=\"yes\">opaque</x:token>"));
    // The worksheet extLst must be the last direct child per schema order.
    assert!(sheet_text.ends_with("</extLst></worksheet>"));
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(
        workbook.sheets()[0]
            .cell(addr("A2"))
            .and_then(|c| c.value()),
        Some(&CellValue::text("alpha"))
    );
}

#[test]
fn features_connections_query_tables_custom_xml_and_opaque_parts() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.enable_connections();
    builder.set_custom_xml(r#"<root xmlns="urn:teburu:custom"><value>cached</value></root>"#);
    builder.add_opaque_part(
        "xl/future/feature.bin",
        "application/vnd.teburu.unknown",
        b"opaque-bytes".to_vec(),
    );
    builder
        .sheet_mut(0)
        .expect("sheet")
        .add_query_table("Query1");
    let bytes = builder.build().expect("build");
    let package = assert_valid_and_f0(&bytes);
    let caps = package.capabilities();
    assert!(caps.has_connections);
    assert!(caps.has_query_tables);
    assert!(caps.has_custom_xml);
    assert!(
        caps.opaque_parts
            .iter()
            .any(|part| part.as_str() == "xl/future/feature.bin"),
        "opaque parts: {:?}",
        caps.opaque_parts
    );
    assert!(package.package().contains_name("xl/connections.xml"));
    assert!(
        package
            .package()
            .contains_name("xl/queryTables/queryTable1.xml")
    );
    assert!(package.package().contains_name("customXml/item1.xml"));
    assert!(package.package().contains_name("customXml/itemProps1.xml"));
    let document = import_document(&package, &Limits::default()).expect("document");
    let features = document.fidelity().opaque_features();
    for expected in [
        "connections",
        "query_tables",
        "custom_xml",
        "opaque_part:xl/future/feature.bin",
    ] {
        assert!(
            features.iter().any(|feature| feature == expected),
            "missing {expected}: {features:?}"
        );
    }
}

#[test]
fn features_macro_template_vba_project_bytes_are_read_only_and_preserved() {
    let vba_bytes = {
        let mut bytes = teburu_ooxml::OLE_CFB_MAGIC.to_vec();
        bytes.extend_from_slice(b"teburu-synthetic-vba-project-payload");
        bytes
    };
    for kind in [OoxmlWorkbookKind::Xlsm, OoxmlWorkbookKind::Xltm] {
        let mut builder = WorkbookFixtureBuilder::new(kind, NamespaceFlavor::Transitional);
        builder.set_vba_project(vba_bytes.clone());
        builder
            .sheet_mut(0)
            .expect("sheet")
            .set_value("A1", CellValue::Number(1.0))
            .expect("cell");
        let bytes = builder.build().expect("build");
        let package = assert_valid_and_f0(&bytes);
        assert_eq!(package.kind(), kind);
        let vba = package.vba_project().expect("vba project exposed");
        assert_eq!(vba.bytes(), vba_bytes.as_slice());
        assert_eq!(vba.name().as_str(), "xl/vbaProject.bin");
        assert_eq!(vba.sha256().len(), 64);
        let document = import_document(&package, &Limits::default()).expect("document");
        assert!(document.capabilities().has_vba_project);
        assert!(
            document
                .fidelity()
                .opaque_features()
                .iter()
                .any(|feature| feature == "vba_project")
        );
        let mut document = document;
        let sheet_id = document.workbook().sheets()[0].id().clone();
        assert_eq!(
            document.apply_edit(DocumentEdit::set_value(
                sheet_id,
                addr("A1"),
                CellValue::Number(2.0),
            )),
            Ok(EditOutcome::Applied)
        );
        let emitted = emit_document(&document, EmitOptions::default(), &Limits::default())
            .expect("emit edited macro package");
        assert!(emitted.report.vba_project_preserved);
        assert_eq!(
            emitted.report.vba_project_sha256,
            Some(vba.sha256().to_owned())
        );
        let reimported = assert_valid_and_f0(&emitted.bytes);
        assert_eq!(reimported.kind(), kind);
        assert_eq!(
            reimported.vba_project().expect("vba after emit").bytes(),
            vba_bytes.as_slice()
        );
        assert_eq!(
            reimported
                .package()
                .part_by_name("xl/vbaProject.bin")
                .expect("part")
                .payload(),
            vba_bytes.as_slice()
        );
    }
}

#[test]
fn features_signed_package_marker_blocks_edits_but_allows_f0() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.enable_signature_marker();
    builder
        .sheet_mut(0)
        .expect("sheet")
        .set_value("A1", CellValue::Number(1.0))
        .expect("cell");
    let bytes = builder.build().expect("build");
    let package = assert_valid_and_f0(&bytes);
    assert!(package.capabilities().has_signatures);
    let mut document = import_document(&package, &Limits::default()).expect("document");
    assert!(document.fidelity().blocks_edits());
    let sheet_id = document.workbook().sheets()[0].id().clone();
    let error = document
        .apply_edit(DocumentEdit::set_value(
            sheet_id,
            addr("A1"),
            CellValue::Number(2.0),
        ))
        .expect_err("signature edit blocker");
    assert!(matches!(
        error,
        teburu_core::DocumentError::UnsupportedEdit { .. }
    ));
    let emitted =
        emit_document(&document, EmitOptions::default(), &Limits::default()).expect("F0 signed");
    assert_eq!(emitted.bytes, bytes);
    assert!(emitted.report.f0_byte_identical);
}

#[test]
fn odd_zip_metadata_and_zip64_roundtrip_and_preserve_metadata() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.set_zip_dos_time(0x5821, 0x6C43);
    builder.set_zip_archive_comment("teburu archive comment");
    builder.set_zip_entry_comment("entry comment");
    builder.add_zip_extra_field(0xCAFE, vec![1, 2, 3, 4]);
    builder.add_zip_directory("xl/");
    builder
        .sheet_mut(0)
        .expect("sheet")
        .set_value("A1", CellValue::Number(5.0))
        .expect("cell");
    let bytes = builder.build().expect("odd metadata build");
    let package = read_package(&bytes, &Limits::default()).expect("read odd metadata");
    assert_eq!(
        package.archive_comment(),
        Some(&b"teburu archive comment"[..])
    );
    let original_metadata: Vec<_> = package
        .package()
        .parts()
        .iter()
        .map(|part| (part.name().to_string(), part.metadata().clone()))
        .collect();
    let sheet_meta = package
        .package()
        .part_by_name("xl/worksheets/sheet1.xml")
        .expect("sheet")
        .metadata();
    assert_eq!(sheet_meta.dos_date, 0x5821);
    assert_eq!(sheet_meta.dos_time, 0x6C43);
    assert_eq!(sheet_meta.comment.as_deref(), Some(&b"entry comment"[..]));
    assert_eq!(
        sheet_meta.extra.as_deref(),
        Some(&[0xFE, 0xCA, 0x04, 0x00, 1, 2, 3, 4][..])
    );
    let report = validate_bytes(&bytes, &Limits::default());
    assert!(report.is_valid(), "{:?}", report.errors());
    assert_eq!(package.emit().expect("F0"), bytes);
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(
        workbook.sheets()[0]
            .cell(addr("A1"))
            .and_then(|c| c.value()),
        Some(&CellValue::Number(5.0))
    );

    let mut document = import_document(&package, &Limits::default()).expect("document");
    let sheet_id = document.workbook().sheets()[0].id().clone();
    document
        .apply_edit(DocumentEdit::set_value(
            sheet_id,
            addr("B1"),
            CellValue::text("edited"),
        ))
        .expect("edit");
    let emitted = emit_document(&document, EmitOptions::default(), &Limits::default())
        .expect("dirty emit odd metadata");
    let reimported = read_package(&emitted.bytes, &Limits::default()).expect("reimport odd");
    assert_eq!(
        reimported.archive_comment(),
        Some(&b"teburu archive comment"[..])
    );
    for (name, metadata) in &original_metadata {
        if name == "xl/worksheets/sheet1.xml" {
            continue;
        }
        let part = reimported
            .package()
            .part_by_name(name)
            .unwrap_or_else(|| panic!("missing part {name}"));
        assert_eq!(
            part.metadata().compression_method,
            metadata.compression_method
        );
        assert_eq!(part.metadata().dos_date, metadata.dos_date);
        assert_eq!(part.metadata().dos_time, metadata.dos_time);
        assert_eq!(part.metadata().comment, metadata.comment);
        assert_eq!(part.metadata().extra, metadata.extra);
    }

    let mut zip64_builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    zip64_builder.set_zip64(true);
    zip64_builder
        .sheet_mut(0)
        .expect("sheet")
        .set_value("A1", CellValue::Number(9.0))
        .expect("cell");
    let zip64_bytes = zip64_builder.build().expect("zip64 build");
    // ZIP64 extra field header id 0x0001 should appear in the archive bytes.
    assert!(
        zip64_bytes
            .windows(4)
            .any(|window| window == [0x01, 0x00, 0x08, 0x00]
                || window == [0x01, 0x00, 0x10, 0x00]
                || window == [0x01, 0x00, 0x00, 0x00]),
        "expected ZIP64 extra field in archive"
    );
    let zip64_package = assert_valid_and_f0(&zip64_bytes);
    assert_eq!(zip64_package.kind(), OoxmlWorkbookKind::Xlsx);
}

#[test]
fn strict_namespace_builder_with_features_roundtrips_and_losslessly_edits() {
    let mut builder = WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsm, NamespaceFlavor::Strict);
    let shared = builder.add_shared_string("strict shared");
    builder.set_vba_project(teburu_ooxml::OLE_CFB_MAGIC);
    builder.add_defined_name(DefinedNameFixture::workbook("StrictName", "Sheet1!$A$1"));
    builder.add_workbook_extension(
        "{AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE}",
        r#"<x:unknown xmlns:x="urn:teburu:strict"><x:marker>keep-me</x:marker></x:unknown>"#,
    );
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet.set_shared_string("A1", shared).expect("shared cell");
    sheet.set_formula("B1", "1+1").expect("formula");
    sheet.add_extension(
        "{FFFFFFFF-1111-2222-3333-444444444444}",
        r#"<x:sheetExt xmlns:x="urn:teburu:strict"><x:keep/></x:sheetExt>"#,
    );
    let bytes = builder.build().expect("strict build");
    let package = assert_valid_and_f0(&bytes);
    assert_eq!(package.namespace_flavor(), NamespaceFlavor::Strict);
    let summary_before = summarize_package(&package, &Limits::default()).expect("summary");
    let mut document = import_document(&package, &Limits::default()).expect("document");
    let sheet_id = document.workbook().sheets()[0].id().clone();
    document
        .apply_edit(DocumentEdit::set_value(
            sheet_id,
            addr("C1"),
            CellValue::Number(123.0),
        ))
        .expect("edit");
    let emitted = emit_document(&document, EmitOptions::default(), &Limits::default())
        .expect("emit strict edited");
    assert!(!emitted.report.f0_byte_identical);
    let report = validate_bytes(&emitted.bytes, &Limits::default());
    assert!(report.is_valid(), "{:?}", report.errors());
    let reimported = read_package(&emitted.bytes, &Limits::default()).expect("reimport strict");
    assert_eq!(reimported.namespace_flavor(), NamespaceFlavor::Strict);
    let summary_after = summarize_package(&reimported, &Limits::default()).expect("summary after");
    let diff = teburu_ooxml::validate::diff_summaries(&summary_before, &summary_after);
    let cell_changes: Vec<_> = diff
        .changes
        .iter()
        .filter(|change| change.section == teburu_ooxml::validate::SummarySection::Cell)
        .collect();
    assert_eq!(cell_changes.len(), 1);
    assert_eq!(cell_changes[0].key, "Sheet1!C1");
    assert_eq!(
        cell_changes[0].kind,
        teburu_ooxml::validate::SummaryChangeKind::Added
    );
    let original_parts = package.package();
    let emitted_parts = reimported.package();
    let diff = teburu_ooxml::validate::verify_untouched_parts(
        original_parts,
        emitted_parts,
        &[
            "xl/worksheets/sheet1.xml",
            "xl/workbook.xml",
            "xl/calcChain.xml",
            "_rels/.rels",
            "xl/_rels/workbook.xml.rels",
            "[Content_Types].xml",
        ],
    );
    assert!(diff.is_ok(), "unexpected part changes: {diff:?}");
    let sheet_after = reimported
        .package()
        .part_by_name("xl/worksheets/sheet1.xml")
        .expect("sheet")
        .payload();
    let sheet_after_text = std::str::from_utf8(sheet_after).expect("utf8");
    assert!(sheet_after_text.contains("<x:keep/>"));
    let workbook_after = reimported
        .package()
        .part_by_name("xl/workbook.xml")
        .expect("workbook")
        .payload();
    let workbook_after_text = std::str::from_utf8(workbook_after).expect("utf8");
    assert!(workbook_after_text.contains("conformance=\"strict\""));
    assert!(workbook_after_text.contains("StrictName"));
    assert!(workbook_after_text.contains("keep-me"));
}

#[test]
fn fixture_builder_rejects_bad_shared_string_and_override_targets_typed() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder
        .sheet_mut(0)
        .expect("sheet")
        .set_shared_string("A1", 5)
        .expect("set cell");
    let error = builder.build().expect_err("out of range shared index");
    assert!(matches!(error, OoxmlError::InvalidSharedStrings { .. }));

    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.override_part("xl/missing.xml", b"x".to_vec());
    let error = builder.build().expect_err("missing override target");
    assert!(matches!(error, OoxmlError::PartNotFound { .. }));

    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder
        .sheet_mut(0)
        .expect("sheet")
        .set_value("not-an-address", CellValue::Number(1.0))
        .expect_err("invalid address");
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.add_defined_name(DefinedNameFixture::sheet(7, "BadScope", "Sheet1!$A$1"));
    let error = builder.build().expect_err("out of range sheet scope");
    assert!(matches!(error, OoxmlError::InvalidWorkbook { .. }));
}
