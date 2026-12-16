//! Semantic import tests: synthetic workbooks and curated wild-corpus
//! fixtures. Import is parse-only and never follows links or executes macros.

use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use teburu_core::{
    CalcMode, CellAddr, CellContent, CellValue, CivilDate, CivilTime, DateSystem, DefinedNameScope,
    DocumentError, EditOutcome, ExcelError, ExternalTargetMode, FormulaKind, Limits, RangeRef,
    SheetId, SheetKind, SheetVisibility, Workbook, WorkbookError,
};
use teburu_ooxml::{
    CONTENT_TYPE_WORKBOOK_XLSM, CONTENT_TYPE_WORKBOOK_XLSX, OoxmlError, OoxmlPackage,
    import_document, import_workbook, read_document_owned, read_package,
};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const MAIN_REL_PREFIX: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const MAIN_NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const WORKSHEET_CT: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml";
const SHARED_STRINGS_CT: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml";
const TABLE_CT: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml";
const EXTERNAL_LINK_CT: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.externalLink+xml";
const CHART_SHEET_CT: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.chartsheet+xml";
const DIALOG_SHEET_CT: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.dialogsheet+xml";
const MACRO_SHEET_CT: &str = "application/vnd.ms-excel.macrosheet+xml";
const CHART_PART_CT: &str = "application/vnd.openxmlformats-officedocument.drawingml.chart+xml";

fn wild_path(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/wild/demo-set-1")
        .join(relative)
}

fn read_wild(relative: &str) -> Option<Vec<u8>> {
    std::fs::read(wild_path(relative)).ok()
}

fn collect_workbooks(directory: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_workbooks(&path, out);
        } else if path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                matches!(
                    extension.to_ascii_lowercase().as_str(),
                    "xlsx" | "xlsm" | "xltx" | "xltm"
                )
            })
        {
            out.push(path);
        }
    }
}

fn zip_entries(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default();
    for (name, payload) in entries {
        writer.start_file(*name, options).expect("start zip entry");
        writer.write_all(payload).expect("write zip entry");
    }
    writer.finish().expect("finish zip").into_inner()
}

fn build_xlsx(
    workbook_xml: &str,
    workbook_rels: &[(&str, &str, &str)],
    parts: &[(&str, &str)],
    overrides: &[(&str, &str)],
) -> Vec<u8> {
    build_xlsx_with_kind(
        CONTENT_TYPE_WORKBOOK_XLSX,
        MAIN_NS,
        MAIN_REL_PREFIX,
        workbook_xml,
        workbook_rels,
        parts,
        overrides,
    )
}

fn build_xlsx_with_kind(
    workbook_content_type: &str,
    namespace: &str,
    rel_prefix: &str,
    workbook_xml: &str,
    workbook_rels: &[(&str, &str, &str)],
    parts: &[(&str, &str)],
    overrides: &[(&str, &str)],
) -> Vec<u8> {
    let mut content_types = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/xl/workbook.xml" ContentType="{workbook_content_type}"/>
"#
    );
    for (part, content_type) in overrides {
        content_types.push_str(&format!(
            r#"<Override PartName="{part}" ContentType="{content_type}"/>
"#
        ));
    }
    content_types.push_str("</Types>");

    let root_rels = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rIdRoot" Type="{rel_prefix}/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#
    );

    let mut wb_rels_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
"#
    .to_owned();
    for (id, rel_type, target) in workbook_rels {
        wb_rels_xml.push_str(&format!(
            r#"<Relationship Id="{id}" Type="{rel_prefix}/{rel_type}" Target="{target}"/>
"#
        ));
    }
    wb_rels_xml.push_str("</Relationships>");

    let workbook_doc = if workbook_xml.trim_start().starts_with("<?xml") {
        workbook_xml.to_owned()
    } else {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="{namespace}" xmlns:r="{rel_prefix}">{workbook_xml}</workbook>"#
        )
    };

    let mut owned_parts: Vec<(String, Vec<u8>)> = vec![
        ("[Content_Types].xml".to_owned(), content_types.into_bytes()),
        ("_rels/.rels".to_owned(), root_rels.into_bytes()),
        (
            "xl/_rels/workbook.xml.rels".to_owned(),
            wb_rels_xml.into_bytes(),
        ),
        ("xl/workbook.xml".to_owned(), workbook_doc.into_bytes()),
    ];
    for (name, payload) in parts {
        let trimmed = payload.trim_start();
        let payload = if name.starts_with("xl/worksheets/")
            && name.ends_with(".xml")
            && !trimmed.starts_with("<?xml")
            && !trimmed.starts_with("<!DOCTYPE")
            && !trimmed.starts_with("<worksheet")
        {
            format!(r#"<worksheet xmlns="{namespace}">{payload}</worksheet>"#)
        } else {
            (*payload).to_owned()
        };
        owned_parts.push(((*name).to_owned(), payload.into_bytes()));
    }
    let entries: Vec<(&str, &[u8])> = owned_parts
        .iter()
        .map(|(name, payload)| (name.as_str(), payload.as_slice()))
        .collect();
    zip_entries(&entries)
}

fn single_sheet_bytes_with_sections(before: &str, after: &str, sheet_xml: &str) -> Vec<u8> {
    let workbook = format!(
        r#"{before}<sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets>{after}"#
    );
    build_xlsx(
        &workbook,
        &[("rId1", "worksheet", "worksheets/sheet1.xml")],
        &[("xl/worksheets/sheet1.xml", sheet_xml)],
        &[("/xl/worksheets/sheet1.xml", WORKSHEET_CT)],
    )
}

fn single_sheet_xlsx(sheet_xml: &str) -> Vec<u8> {
    single_sheet_bytes_with_sections("", "", sheet_xml)
}

fn read_sheet_package(sheet_xml: &str) -> OoxmlPackage {
    let bytes = single_sheet_xlsx(sheet_xml);
    read_package(&bytes, &Limits::default()).expect("valid synthetic package")
}

fn read_shared_strings_package(shared_xml: &str, sheet_xml: &str) -> OoxmlPackage {
    let workbook = r#"<sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets>"#;
    let bytes = build_xlsx(
        workbook,
        &[
            ("rId1", "worksheet", "worksheets/sheet1.xml"),
            ("rId2", "sharedStrings", "sharedStrings.xml"),
        ],
        &[
            ("xl/worksheets/sheet1.xml", sheet_xml),
            ("xl/sharedStrings.xml", shared_xml),
        ],
        &[
            ("/xl/worksheets/sheet1.xml", WORKSHEET_CT),
            ("/xl/sharedStrings.xml", SHARED_STRINGS_CT),
        ],
    );
    read_package(&bytes, &Limits::default()).expect("valid shared strings package")
}

fn import_bytes(bytes: &[u8]) -> Result<Workbook, OoxmlError> {
    let package = read_package(bytes, &Limits::default()).expect("valid package");
    import_workbook(&package, &Limits::default())
}

fn import_sheet(sheet_xml: &str) -> Result<Workbook, OoxmlError> {
    import_bytes(&single_sheet_xlsx(sheet_xml))
}

fn a1(input: &str) -> CellAddr {
    CellAddr::parse_a1(input).expect("valid A1 address")
}

fn cell_number(workbook: &Workbook, sheet: &str, addr: &str) -> f64 {
    let sheet = workbook.sheet_by_name(sheet).expect("sheet");
    let cell = sheet.cell(a1(addr)).expect("cell");
    cell.value()
        .and_then(CellValue::as_number)
        .expect("numeric cell")
}

fn cell_text(workbook: &Workbook, sheet: &str, addr: &str) -> String {
    let sheet = workbook.sheet_by_name(sheet).expect("sheet");
    let cell = sheet.cell(a1(addr)).expect("cell");
    cell.value()
        .and_then(CellValue::as_text)
        .expect("text cell")
        .to_owned()
}

fn invalid_worksheet_error(result: Result<Workbook, OoxmlError>) -> OoxmlError {
    match result {
        Err(error @ OoxmlError::InvalidWorksheet { .. }) => error,
        other => panic!("expected InvalidWorksheet, got {other:?}"),
    }
}

fn read_sheet_rels_targeting_tables(
    workbook_rel_targets: &[(&str, &str, &str)],
    parts: &[(&str, &str)],
    overrides: &[(&str, &str)],
) -> OoxmlPackage {
    let workbook = r#"<sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets>"#;
    let bytes = build_xlsx(workbook, workbook_rel_targets, parts, overrides);
    read_package(&bytes, &Limits::default()).expect("valid package")
}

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

fn invalid_worksheet_or_xml(sheet_xml: &str) -> OoxmlError {
    match import_sheet(sheet_xml) {
        Err(error) => error,
        Ok(_) => panic!("expected parse error"),
    }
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
fn imports_workbook_document_with_capabilities_fidelity_and_f0() {
    let sheet_rels = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/table" Target="../tables/table1.xml"/>
</Relationships>"#;
    let table = r#"<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="1" name="DataTable" ref="A1:B2"><tableColumns count="2"><tableColumn id="1" name="A"/><tableColumn id="2" name="B"/></tableColumns></table>"#;
    let external = r#"<externalLink xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><externalBook r:id="rId1"><sheetNames><sheetName val="Ext"/></sheetNames></externalBook></externalLink>"#;
    let external_rels = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/externalLinkPath" Target="ext.xlsx" TargetMode="External"/>
</Relationships>"#;
    let workbook = r#"
<sheets>
<sheet name="Data" sheetId="1" r:id="rId1"/>
<sheet name="Hidden" sheetId="2" state="hidden" r:id="rId2"/>
<sheet name="Chart" sheetId="3" r:id="rId3"/>
</sheets>
<externalReferences><externalReference r:id="rId4"/></externalReferences>
<definedNames><definedName name="Rate">Data!$A$1</definedName></definedNames>"#;
    let bytes = build_xlsx(
        workbook,
        &[
            ("rId1", "worksheet", "worksheets/sheet1.xml"),
            ("rId2", "worksheet", "worksheets/sheet2.xml"),
            ("rId3", "chartsheet", "chartsheets/sheet1.xml"),
            ("rId4", "externalLink", "externalLinks/externalLink1.xml"),
        ],
        &[
            (
                "xl/worksheets/sheet1.xml",
                r#"<sheetData><row r="1"><c r="A1"><v>1</v></c><c r="B1"><f>A1+1</f><v>2</v></c></row></sheetData>"#,
            ),
            ("xl/worksheets/sheet2.xml", "<sheetData/>"),
            ("xl/chartsheets/sheet1.xml", "<chartsheet/>"),
            ("xl/worksheets/_rels/sheet1.xml.rels", sheet_rels),
            ("xl/tables/table1.xml", table),
            ("xl/externalLinks/externalLink1.xml", external),
            (
                "xl/externalLinks/_rels/externalLink1.xml.rels",
                external_rels,
            ),
            ("xl/charts/chart1.xml", "<chart/>"),
            ("custom/opaque.dat", "opaque"),
        ],
        &[
            ("/xl/worksheets/sheet1.xml", WORKSHEET_CT),
            ("/xl/worksheets/sheet2.xml", WORKSHEET_CT),
            ("/xl/chartsheets/sheet1.xml", CHART_SHEET_CT),
            ("/xl/tables/table1.xml", TABLE_CT),
            ("/xl/externalLinks/externalLink1.xml", EXTERNAL_LINK_CT),
            ("/xl/charts/chart1.xml", CHART_PART_CT),
        ],
    );
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    let document = import_document(&package, &Limits::default()).expect("document");
    assert_eq!(document.workbook(), &workbook);
    assert_eq!(document.package(), package.package());
    assert!(document.is_f0_eligible());
    assert_eq!(
        document.emission_readiness(),
        teburu_core::EmissionReadiness::PassThrough
    );
    assert_eq!(
        document.package().original_archive(),
        Some(bytes.as_slice())
    );
    assert_eq!(package.emit_original(), Some(bytes.as_slice()));

    let capabilities = document.capabilities();
    assert!(capabilities.has_tables);
    assert!(capabilities.has_external_links);
    assert!(capabilities.has_defined_names);
    assert!(capabilities.has_hidden_sheets);
    assert!(capabilities.has_non_worksheet_sheets);
    let fidelity = document.fidelity();
    assert!(fidelity.opaque_features().iter().any(|f| f == "charts"));
    assert!(
        fidelity
            .opaque_features()
            .iter()
            .any(|f| f == "external_link_cached_data")
    );
    assert!(
        fidelity
            .opaque_features()
            .iter()
            .any(|f| f == "opaque_part:custom/opaque.dat")
    );
    assert!(!fidelity.blocks_edits());
    assert!(
        fidelity
            .notes()
            .iter()
            .any(|note| note.contains("never followed"))
    );

    let consumed = package
        .clone()
        .into_document(&Limits::default())
        .expect("into");
    assert_eq!(consumed, document);
    assert!(consumed.is_f0_eligible());
}

#[test]
fn document_releases_worksheet_until_raw_access_or_edit() {
    const PATH: &str = "xl/worksheets/sheet1.xml";
    let limits = Limits::default();
    let bytes = single_sheet_xlsx(
        r#"<sheetData><!--preserve--><row r="1"><c r="A1"><v>1</v></c></row></sheetData>"#,
    );
    let source = read_package(&bytes, &limits).expect("package");
    let original = source.package().part_by_name(PATH).expect("source");
    let document = import_document(&source, &limits).expect("document");
    let part = document.package().part_by_name(PATH).expect("worksheet");
    assert!(original.is_payload_resident());
    assert!(!part.is_payload_resident());
    assert_eq!(part.payload_len(), original.payload_len());
    let output = teburu_ooxml::emit_document_with_default_options(&document, &limits).expect("F0");
    assert_eq!(output.bytes, bytes);
    assert!(!part.is_payload_resident());

    let mut edited = document.clone();
    let id = edited.workbook().sheets()[0].id().clone();
    edited
        .apply_edit(teburu_core::DocumentEdit::set_value(
            id,
            a1("A1"),
            CellValue::Number(42.0),
        ))
        .expect("edit");
    let result = teburu_ooxml::emit_document_with_default_options(&edited, &limits).expect("F1");
    let reloaded = read_package(&result.bytes, &limits).expect("round trip");
    let xml = reloaded
        .package()
        .part_by_name(PATH)
        .expect("worksheet")
        .payload();
    assert!(
        std::str::from_utf8(xml)
            .expect("xml")
            .contains("<!--preserve-->")
    );
    let workbook = import_workbook(&reloaded, &limits).expect("model");
    assert_eq!(
        workbook.sheets()[0]
            .cell(a1("A1"))
            .and_then(teburu_core::Cell::value),
        Some(&CellValue::Number(42.0))
    );
    assert!(!part.is_payload_resident());
    assert_eq!(part.payload(), original.payload());
    assert!(part.is_payload_resident());
    assert!(document.is_f0_eligible());
}

#[test]
fn replacement_worksheet_is_never_reloaded_from_original_archive() {
    const PATH: &str = "xl/worksheets/sheet1.xml";
    let mut package = read_sheet_package("<sheetData/>");
    let updated =
        read_sheet_package(r#"<sheetData><row r="1"><c r="A1"><v>7</v></c></row></sheetData>"#);
    let bytes = updated
        .package()
        .part_by_name(PATH)
        .expect("worksheet")
        .payload();
    package.replace_part_payload(PATH, bytes).expect("replace");
    let doc = package.into_document(&Limits::default()).expect("document");
    let part = doc.package().part_by_name(PATH).expect("worksheet");
    assert!(part.is_payload_resident());
    assert_eq!(part.payload(), bytes);
    assert!(!doc.is_f0_eligible());
}

#[test]
fn imported_document_accepts_edits_and_signatures_block_edits() {
    let bytes =
        single_sheet_xlsx(r#"<sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData>"#);
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let mut document = package
        .clone()
        .into_document(&Limits::default())
        .expect("document");
    assert!(document.is_f0_eligible());
    let sheet_id = document
        .workbook()
        .sheets()
        .first()
        .expect("sheet")
        .id()
        .clone();
    let outcome = document
        .apply_edit(teburu_core::DocumentEdit::set_value(
            sheet_id,
            a1("B1"),
            CellValue::number(9.0).expect("finite"),
        ))
        .expect("edit");
    assert_eq!(outcome, EditOutcome::Applied);
    assert!(!document.is_f0_eligible());
    assert_eq!(document.revision().get(), 1);

    let signed_bytes = build_xlsx(
        r#"<sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets>"#,
        &[("rId1", "worksheet", "worksheets/sheet1.xml")],
        &[
            ("xl/worksheets/sheet1.xml", "<sheetData/>"),
            ("_xmlsignatures/sig1.xml", "<Signature/>"),
        ],
        &[
            ("/xl/worksheets/sheet1.xml", WORKSHEET_CT),
            (
                "/_xmlsignatures/sig1.xml",
                "application/vnd.openxmlformats-package.digital-signature-xmlsignature+xml",
            ),
        ],
    );
    let signed_package = read_package(&signed_bytes, &Limits::default()).expect("package");
    let mut signed_document = import_document(&signed_package, &Limits::default()).expect("doc");
    assert!(signed_document.is_f0_eligible());
    assert!(signed_document.fidelity().blocks_edits());
    let signed_sheet = signed_document
        .workbook()
        .sheets()
        .first()
        .expect("sheet")
        .id()
        .clone();
    let error = signed_document
        .apply_edit(teburu_core::DocumentEdit::set_value(
            signed_sheet,
            a1("A1"),
            CellValue::number(1.0).expect("finite"),
        ))
        .expect_err("blocked");
    assert!(matches!(error, DocumentError::UnsupportedEdit { .. }));
}

#[test]
fn imports_synthetic_xlsm_and_preserves_vba_project() {
    let vba = "FAKE-VBA-PROJECT-BYTES";
    let workbook = r#"<sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets>"#;
    let bytes = build_xlsx_with_kind(
        CONTENT_TYPE_WORKBOOK_XLSM,
        MAIN_NS,
        MAIN_REL_PREFIX,
        workbook,
        &[("rId1", "worksheet", "worksheets/sheet1.xml")],
        &[
            ("xl/worksheets/sheet1.xml", "<sheetData/>"),
            ("xl/vbaProject.bin", vba),
        ],
        &[
            ("/xl/worksheets/sheet1.xml", WORKSHEET_CT),
            ("/xl/vbaProject.bin", "application/vnd.ms-office.vbaProject"),
        ],
    );
    let package = read_package(&bytes, &Limits::default()).expect("package");
    assert_eq!(package.vba_project().expect("vba").bytes(), vba.as_bytes());
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(workbook.sheets().len(), 1);
    let document = import_document(&package, &Limits::default()).expect("document");
    assert!(document.capabilities().has_vba_project);
    assert!(
        document
            .fidelity()
            .opaque_features()
            .iter()
            .any(|feature| feature == "vba_project")
    );
    assert!(document.is_f0_eligible());
    assert_eq!(package.emit().expect("emit"), bytes);
    assert_eq!(package.vba_project().expect("vba").bytes(), vba.as_bytes());
}

#[test]
fn rejects_invalid_limits_on_import() {
    let bytes = single_sheet_xlsx("<sheetData/>");
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let invalid_depth = Limits::default().with_max_xml_depth(0);
    assert_eq!(
        import_workbook(&package, &invalid_depth),
        Err(OoxmlError::InvalidLimits {
            field: "max_xml_depth"
        })
    );
    let invalid_cells = Limits::default().with_max_cells(0);
    assert_eq!(
        import_workbook(&package, &invalid_cells),
        Err(OoxmlError::InvalidLimits { field: "max_cells" })
    );
    let small_entry = Limits::default().with_max_entry_bytes(1);
    assert!(matches!(
        import_workbook(&package, &small_entry),
        Err(OoxmlError::PartTooLarge { limit: 1, .. })
    ));
    let small_archive = Limits::default().with_max_archive_bytes(1);
    assert!(matches!(
        import_workbook(&package, &small_archive),
        Err(OoxmlError::ArchiveTooLarge { limit: 1, .. })
    ));
    let few_entries = Limits::default().with_max_archive_entries(1);
    assert!(matches!(
        import_workbook(&package, &few_entries),
        Err(OoxmlError::TooManyEntries { limit: 1, .. })
    ));
}

#[test]
fn import_is_deterministic_and_does_not_mutate_package() {
    let shared = r#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><si><t>alpha</t></si></sst>"#;
    let sheet = r#"<sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="str"><f>A1&amp;"x"</f><v>alphax</v></c></row></sheetData>"#;
    let package = read_shared_strings_package(shared, sheet);
    let bytes = package.emit().expect("F0");
    let before: Vec<(String, Vec<u8>)> = package
        .package()
        .parts()
        .iter()
        .map(|part| (part.name().to_string(), part.payload().to_vec()))
        .collect();
    let first = import_workbook(&package, &Limits::default()).expect("first");
    let second = import_workbook(&package, &Limits::default()).expect("second");
    assert_eq!(first, second);
    let first_doc = import_document(&package, &Limits::default()).expect("first doc");
    let second_doc = import_document(&package, &Limits::default()).expect("second doc");
    assert_eq!(first_doc, second_doc);
    assert_eq!(first_doc.workbook(), &first);
    assert!(first_doc.is_f0_eligible());
    assert_eq!(package.emit().expect("F0"), bytes);
    let after: Vec<(String, Vec<u8>)> = package
        .package()
        .parts()
        .iter()
        .map(|part| (part.name().to_string(), part.payload().to_vec()))
        .collect();
    assert_eq!(before, after);
}

fn find_all(haystack: &[u8], needle: &[u8]) -> Vec<usize> {
    let mut positions = Vec::new();
    let mut start = 0;
    while start + needle.len() <= haystack.len() {
        if let Some(offset) = haystack[start..]
            .windows(needle.len())
            .position(|window| window == needle)
        {
            positions.push(start + offset);
            start += offset + 1;
        } else {
            break;
        }
    }
    positions
}

#[test]
fn unsupported_compression_is_rejected_by_package_reader() {
    let mut bytes = single_sheet_xlsx("<sheetData/>");
    let method = 12u16.to_le_bytes();
    bytes[8..10].copy_from_slice(&method);
    let central = find_all(&bytes, b"PK\x01\x02")
        .first()
        .copied()
        .expect("central directory");
    bytes[central + 10..central + 12].copy_from_slice(&method);
    let error = read_package(&bytes, &Limits::default()).expect_err("compression");
    assert!(matches!(
        error,
        OoxmlError::UnsupportedCompression { method: 12, .. }
    ));
}

#[test]
fn imports_wild_opencalc_minimal_and_f0() {
    let Some(bytes) = read_wild("opencalc/minimal.xlsx") else {
        return;
    };
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(workbook.sheets().len(), 1);
    assert_eq!(workbook.sheets()[0].name().as_str(), "Sheet1");
    assert_eq!(cell_number(&workbook, "Sheet1", "A1"), 42.0);
    let document = import_document(&package, &Limits::default()).expect("doc");
    assert!(document.is_f0_eligible());
    assert_eq!(package.emit().expect("F0"), bytes);
}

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
