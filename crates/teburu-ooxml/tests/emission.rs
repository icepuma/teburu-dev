//! Integration tests for lossless XML patching, cell XML encoding, and
//! edited-workbook emission (F0/F1).

#[path = "emission/cell_updates.rs"]
mod cell_updates;
#[path = "emission/constraints.rs"]
mod constraints;
#[path = "emission/emission.rs"]
mod emission;
#[path = "emission/patch.rs"]
mod patch;
#[path = "emission/preservation.rs"]
mod preservation;
#[path = "emission/workbooks.rs"]
mod workbooks;

use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use teburu_core::{
    CellAddr, CellValue, DocumentEdit, ExcelError, FidelityReport, Formula, FormulaKind, Limits,
    Package, SheetId,
};
use teburu_ooxml::{
    CachedValueMode, CellPatch, EmitOptions, OoxmlError, WorksheetPatcher, emit_document,
    emit_document_borrowed, emit_document_with_default_options, import_workbook, patch_worksheet,
    read_package,
};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const MAIN_NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const STRICT_NS: &str = "http://purl.oclc.org/ooxml/spreadsheetml/main";
const REL_PREFIX: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const STRICT_REL_PREFIX: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";
const SHEET_CT: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml";
const WORKBOOK_CT: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";
const XLSM_CT: &str = "application/vnd.ms-excel.sheet.macroEnabled.main+xml";
const XLTX_CT: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.template.main+xml";
const SHARED_STRINGS_CT: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml";
const STYLES_CT: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml";
const CALC_CHAIN_CT: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.calcChain+xml";

fn a1(address: &str) -> CellAddr {
    CellAddr::parse_a1(address).expect("valid A1 address")
}

fn wild_path(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/wild/demo-set-1")
        .join(relative)
}

fn read_wild(relative: &str) -> Option<Vec<u8>> {
    std::fs::read(wild_path(relative)).ok()
}

fn zip_entries(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default();
    for (name, payload) in entries {
        writer
            .start_file(name.as_str(), options)
            .expect("start entry");
        writer.write_all(payload).expect("write entry");
    }
    writer.finish().expect("finish zip").into_inner()
}

fn content_types(workbook_ct: &str, overrides: &[(&str, &str)]) -> String {
    let mut xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/xl/workbook.xml" ContentType="{workbook_ct}"/>
"#
    );
    for (part, ct) in overrides {
        xml.push_str(&format!(
            "<Override PartName=\"{part}\" ContentType=\"{ct}\"/>\n"
        ));
    }
    xml.push_str("</Types>");
    xml
}

fn root_rels(rel_prefix: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rIdRoot" Type="{rel_prefix}/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#
    )
}

fn workbook_rels(rel_prefix: &str, rels: &[(&str, &str, &str)]) -> String {
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
"#,
    );
    for (id, rel_type, target) in rels {
        xml.push_str(&format!(
            "<Relationship Id=\"{id}\" Type=\"{rel_prefix}/{rel_type}\" Target=\"{target}\"/>\n"
        ));
    }
    xml.push_str("</Relationships>");
    xml
}

fn build_xlsx(
    workbook_xml: &str,
    wb_rels: &[(&str, &str, &str)],
    parts: &[(&str, Vec<u8>)],
    overrides: &[(&str, &str)],
) -> Vec<u8> {
    build_xlsx_with(
        WORKBOOK_CT,
        MAIN_NS,
        REL_PREFIX,
        workbook_xml,
        wb_rels,
        parts,
        overrides,
    )
}

fn build_xlsx_with(
    workbook_ct: &str,
    _namespace: &str,
    rel_prefix: &str,
    workbook_xml: &str,
    wb_rels: &[(&str, &str, &str)],
    parts: &[(&str, Vec<u8>)],
    overrides: &[(&str, &str)],
) -> Vec<u8> {
    let mut entries: Vec<(String, Vec<u8>)> = vec![
        (
            "[Content_Types].xml".to_owned(),
            content_types(workbook_ct, overrides).into_bytes(),
        ),
        ("_rels/.rels".to_owned(), root_rels(rel_prefix).into_bytes()),
        (
            "xl/_rels/workbook.xml.rels".to_owned(),
            workbook_rels(rel_prefix, wb_rels).into_bytes(),
        ),
        (
            "xl/workbook.xml".to_owned(),
            workbook_xml.as_bytes().to_vec(),
        ),
    ];
    for (name, payload) in parts {
        entries.push(((*name).to_owned(), payload.clone()));
    }
    zip_entries(&entries)
}

fn minimal_workbook_xml() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="{MAIN_NS}" xmlns:r="{REL_PREFIX}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#
    )
}

fn worksheet_xml(sheet_data: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="{MAIN_NS}"><sheetData>{sheet_data}</sheetData></worksheet>"#
    )
}

fn single_sheet_bytes(sheet_xml: &str) -> Vec<u8> {
    build_xlsx(
        &minimal_workbook_xml(),
        &[("rId1", "worksheet", "worksheets/sheet1.xml")],
        &[("xl/worksheets/sheet1.xml", sheet_xml.as_bytes().to_vec())],
        &[("/xl/worksheets/sheet1.xml", SHEET_CT)],
    )
}

fn import_doc(bytes: &[u8]) -> teburu_core::WorkbookDocument {
    let limits = Limits::default();
    let package = read_package(bytes, &limits).expect("valid package");
    package.into_document(&limits).expect("valid document")
}

fn sheet_id(document: &teburu_core::WorkbookDocument) -> SheetId {
    document.workbook().sheets()[0].id().clone()
}

fn default_options() -> EmitOptions {
    EmitOptions::default()
}

fn emit_ok(
    document: &teburu_core::WorkbookDocument,
    options: EmitOptions,
) -> teburu_ooxml::EmittedWorkbook {
    emit_document(document, options, &Limits::default()).expect("emit succeeds")
}

fn patch_default(xml: &str, patches: &[CellPatch]) -> Vec<u8> {
    patch_worksheet(
        xml.as_bytes(),
        patches,
        &default_options(),
        &Limits::default(),
    )
    .expect("patch succeeds")
}

fn part_payload<'a>(package: &'a Package, name: &str) -> Option<&'a [u8]> {
    package
        .part_by_name(name)
        .map(teburu_core::PackagePart::payload)
}

fn assert_untouched_parts_identical(
    original: &Package,
    emitted: &Package,
    modified_parts: &[String],
) {
    for part in original.parts() {
        let name = part.name().as_str();
        if modified_parts.iter().any(|modified| modified == name) {
            continue;
        }
        let after = part_payload(emitted, name).unwrap_or_else(|| panic!("missing part {name}"));
        assert_eq!(
            after,
            part.payload(),
            "untouched part {name} must be byte-identical"
        );
    }
}

fn utf16le_with_bom(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xFE];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

fn utf16be_with_bom(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFE, 0xFF];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_be_bytes());
    }
    bytes
}

fn decode_utf16le(bytes: &[u8]) -> String {
    let mut units = Vec::new();
    let mut index = 2;
    while index + 1 < bytes.len() {
        units.push(u16::from_le_bytes([bytes[index], bytes[index + 1]]));
        index += 2;
    }
    String::from_utf16(&units).expect("valid utf16")
}

fn decode_utf16be(bytes: &[u8]) -> String {
    let mut units = Vec::new();
    let mut index = 2;
    while index + 1 < bytes.len() {
        units.push(u16::from_be_bytes([bytes[index], bytes[index + 1]]));
        index += 2;
    }
    String::from_utf16(&units).expect("valid utf16")
}

fn rich_workbook_fixture() -> (Vec<u8>, Vec<(String, Vec<u8>)>) {
    let workbook = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<!-- workbook comment -->
<?wb-pi keep="yes"?>
<workbook xmlns="{MAIN_NS}" xmlns:r="{REL_PREFIX}" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" mc:Ignorable="x15" xmlns:x15="http://schemas.microsoft.com/office/spreadsheetml/2010/11/main">
  <fileVersion appName="xl" lastEdited="7"/>
  <bookViews><workbookView windowWidth="12345"/></bookViews>
  <sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets>
  <definedNames><definedName name="Rate">Sheet1!$A$1</definedName></definedNames>
  <calcPr calcId="171027" calcMode="manual" iterate="1" iterateCount="17" iterateDelta="0.0005" forceFullCalc="0"/>
  <extLst><ext uri="{{WB-EXT}}"><x15:opaque/></ext></extLst>
</workbook>"#
    );
    let sheet = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<!-- sheet comment -->
<worksheet xmlns="{MAIN_NS}" xmlns:r="{REL_PREFIX}" xmlns:x14ac="http://schemas.microsoft.com/office/spreadsheetml/2009/9/ac">
  <dimension ref="A1:C2"/>
  <sheetViews><sheetView workbookViewId="0"/></sheetViews>
  <sheetData>
    <row r="1" customHeight="1"><c r="A1" s="1" customCell="keep"><v>10</v></c></row>
    <row r="2"><c r="A2" t="s"><v>0</v></c><c r="B2"><f>SUM(A1,2)</f><v>12</v></c></row>
  </sheetData>
  <mergeCells count="1"><mergeCell ref="A1:A2"/></mergeCells>
  <extLst><ext uri="{{SHEET-EXT}}"><x14ac:opaque>token</x14ac:opaque></ext></extLst>
</worksheet>"#
    );
    let shared = format!(
        r#"<?xml version="1.0"?><sst xmlns="{MAIN_NS}" count="1" uniqueCount="1"><si><t>shared text</t></si></sst>"#
    );
    let styles =
        format!(r#"<?xml version="1.0"?><styleSheet xmlns="{MAIN_NS}"><cellXfs/></styleSheet>"#);
    let calc_chain = format!(
        r#"<?xml version="1.0"?><calcChain xmlns="{MAIN_NS}"><c r="B2" i="1"/></calcChain>"#
    );
    let opaque = b"opaque-binary-\x00\x01".to_vec();
    let vba = b"VBA-PROJECT-BYTES-\x00\xFF".to_vec();
    let workbook_rels_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="{REL_PREFIX}/worksheet" Target="worksheets/sheet1.xml"/>
<Relationship Id="rId2" Type="{REL_PREFIX}/sharedStrings" Target="sharedStrings.xml"/>
<Relationship Id="rId3" Type="{REL_PREFIX}/styles" Target="styles.xml"/>
<Relationship Id="rId4" Type="{REL_PREFIX}/calcChain" Target="calcChain.xml"/>
</Relationships>"#
    );
    let mut entries: Vec<(String, Vec<u8>)> = vec![
        (
            "[Content_Types].xml".to_owned(),
            content_types(
                WORKBOOK_CT,
                &[
                    ("/xl/worksheets/sheet1.xml", SHEET_CT),
                    ("/xl/sharedStrings.xml", SHARED_STRINGS_CT),
                    ("/xl/styles.xml", STYLES_CT),
                    ("/xl/calcChain.xml", CALC_CHAIN_CT),
                ],
            )
            .replace("</Types>", "<!-- ct comment --></Types>")
            .into_bytes(),
        ),
        ("_rels/.rels".to_owned(), root_rels(REL_PREFIX).into_bytes()),
        (
            "xl/_rels/workbook.xml.rels".to_owned(),
            workbook_rels_xml.into_bytes(),
        ),
        ("xl/workbook.xml".to_owned(), workbook.into_bytes()),
        ("xl/worksheets/sheet1.xml".to_owned(), sheet.into_bytes()),
        ("xl/sharedStrings.xml".to_owned(), shared.into_bytes()),
        ("xl/styles.xml".to_owned(), styles.into_bytes()),
        ("xl/calcChain.xml".to_owned(), calc_chain.into_bytes()),
        ("xl/media/data.bin".to_owned(), opaque.clone()),
        ("xl/vbaProject.bin".to_owned(), vba.clone()),
    ];
    let bytes = zip_entries(&entries);
    entries.clear();
    (
        bytes,
        vec![
            ("xl/media/data.bin".to_owned(), opaque),
            ("xl/vbaProject.bin".to_owned(), vba),
        ],
    )
}
