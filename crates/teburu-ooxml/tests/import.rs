//! Semantic import tests: synthetic workbooks and curated wild-corpus
//! fixtures. Import is parse-only and never follows links or executes macros.

#[path = "import/cells.rs"]
mod cells;
#[path = "import/shared.rs"]
mod shared;
#[path = "import/validation.rs"]
mod validation;
#[path = "import/wild.rs"]
mod wild;
#[path = "import/workbooks.rs"]
mod workbooks;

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

fn invalid_worksheet_or_xml(sheet_xml: &str) -> OoxmlError {
    match import_sheet(sheet_xml) {
        Err(error) => error,
        Ok(_) => panic!("expected parse error"),
    }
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
