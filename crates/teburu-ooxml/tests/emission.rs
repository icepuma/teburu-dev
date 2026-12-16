//! Integration tests for lossless XML patching, cell XML encoding, and
//! edited-workbook emission (F0/F1).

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

// ---------------------------------------------------------------------------
// Lossless XML token preservation and surgical patching
// ---------------------------------------------------------------------------

#[test]
fn patch_preserves_declaration_whitespace_comments_pis_cdata_entities_and_unknown_tokens() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<!-- top comment -->
<?custom-pi keep="this"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:m="urn:meta">
  <dimension ref="A1:C2"/>
  <sheetData>
    <!-- row comment -->
    <row r="1" customRow="yes">
      <c r="A1" s="2" customCell="keep me" t="n"><v>1</v></c>
      <c r="B1"><v><![CDATA[12]]></v></c>
      <c r="C1"><f>A1 &amp; B1</f><v>3</v></c>
    </row>
    <row r="2">
      <c r="A2" t="inlineStr"><is><t>a &lt;tag&gt; &amp; more</t></is></c>
    </row>
  </sheetData>
  <mergeCells count="1"><mergeCell ref="A2:A2"/></mergeCells>
  <extLst><ext uri="{X}"><m:opaque data="???"/></ext></extLst>
</worksheet>
"#;
    let out = patch_default(
        xml,
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::number(7.0).expect("finite"),
        }],
    );
    let out_text = std::str::from_utf8(&out).expect("utf8");
    let expected = xml.replace(
        r#"<c r="A1" s="2" customCell="keep me" t="n"><v>1</v></c>"#,
        r#"<c r="A1" s="2" customCell="keep me" t="n"><v>7</v></c>"#,
    );
    assert_eq!(out_text, expected);
    assert!(out_text.contains("<![CDATA[12]]>"));
    assert!(out_text.contains("A1 &amp; B1"));
    assert!(out_text.contains("a &lt;tag&gt; &amp; more"));
    assert!(out_text.contains("<!-- row comment -->"));
    assert!(out_text.contains("<?custom-pi keep=\"this\"?>"));
    assert!(out_text.contains(r#"<m:opaque data="???"/>"#));
}

#[test]
fn patch_preserves_attribute_order_quotes_and_cell_metadata_attrs() {
    let xml = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c t='n' r='A1' s='3' cm='2' vm='4' custom="x"> <v>1</v> </c></row></sheetData></worksheet>"#;
    let out = patch_default(
        xml,
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::boolean(true),
        }],
    );
    let out_text = std::str::from_utf8(&out).expect("utf8");
    assert!(
        out_text.contains(r#"<c t='b' r='A1' s='3' cm='2' vm='4' custom="x"> <v>1</v> </c>"#),
        "{out_text}"
    );
    // Existing whitespace/comments inside cell body are preserved: only <v> span changes.
    assert!(out_text.contains("<v>1</v>"));
}

#[test]
fn patch_updates_existing_cell_value_types_and_clears_cell() {
    let xml = worksheet_xml(
        r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>2</v></c><c r="C1" t="n"><v>3</v></c><c r="D1" t="b"><v>1</v></c><c r="E1" t="e"><v>#N/A</v></c></row>"#,
    );
    let patches = [
        CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::text("hi & <there> \"quoted\" 'x'"),
        },
        CellPatch::SetValue {
            addr: a1("B1"),
            value: CellValue::number(2.5).expect("finite"),
        },
        CellPatch::SetValue {
            addr: a1("C1"),
            value: CellValue::boolean(false),
        },
        CellPatch::SetValue {
            addr: a1("D1"),
            value: CellValue::error(ExcelError::Div0),
        },
        CellPatch::Clear { addr: a1("E1") },
    ];
    let out = patch_default(&xml, &patches);
    let out_text = std::str::from_utf8(&out).expect("utf8");
    assert!(out_text.contains(
        r#"<c r="A1" t="inlineStr"><is><t>hi &amp; &lt;there&gt; "quoted" 'x'</t></is></c>"#
    ));
    assert!(out_text.contains(r#"<c r="B1"><v>2.5</v></c>"#));
    assert!(out_text.contains(r#"<c r="C1" t="b"><v>0</v></c>"#));
    assert!(out_text.contains(r#"<c r="D1" t="e"><v>#DIV/0!</v></c>"#));
    assert!(!out_text.contains("E1"));
}

#[test]
fn patch_preserves_leading_trailing_whitespace_and_escapes_cr() {
    let xml = worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    let text = "  lead\ttrail  \r\n";
    let out = patch_default(
        &xml,
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::text(text),
        }],
    );
    let out_text = std::str::from_utf8(&out).expect("utf8");
    assert!(out_text.contains(r#"<is><t xml:space="preserve">"#));
    assert!(out_text.contains("&#xD;"));
    // Re-import through a package to verify exact round-trip.
    let bytes = single_sheet_bytes(out_text);
    let doc = import_doc(&bytes);
    let cell = doc.cell(&sheet_id(&doc), a1("A1")).expect("cell");
    assert_eq!(cell.value().and_then(CellValue::as_text), Some(text));
}

#[test]
fn patch_formula_strips_equals_escapes_text_and_drops_stale_cache_by_default() {
    let xml = worksheet_xml(
        r#"<row r="1"><c r="A1"><f>OLD()</f><v>99</v></c><c r="B1" t="str"><f>x</f><v>old</v></c></row>"#,
    );
    let out = patch_default(
        &xml,
        &[CellPatch::SetFormula {
            addr: a1("A1"),
            formula: Formula::normal("=IF(A1<2,\"a&b\",\"c\")")
                .with_cached_value(CellValue::number(5.0).expect("finite")),
        }],
    );
    let out_text = std::str::from_utf8(&out).expect("utf8");
    assert!(out_text.contains(r#"<c r="A1"><f>IF(A1&lt;2,"a&amp;b","c")</f></c>"#));
    assert!(!out_text.contains("OLD()"));
    assert!(!out_text.contains("<v>99</v>"));
    // Unrelated B1 formula/cache kept byte-identical.
    assert!(out_text.contains(r#"<c r="B1" t="str"><f>x</f><v>old</v></c>"#));
}

#[test]
fn patch_cached_formula_modes_write_computed_and_mark_recalc() {
    let xml = worksheet_xml(
        r#"<row r="1"><c r="A1"><f>1</f><v>1</v></c><c r="B1"><f>1</f><v>1</v></c><c r="C1"><f>1</f><v>1</v></c><c r="D1"><f>1</f><v>1</v></c></row>"#,
    );
    let patches = [
        CellPatch::SetFormula {
            addr: a1("A1"),
            formula: Formula::normal("1+1")
                .with_cached_value(CellValue::number(2.0).expect("finite")),
        },
        CellPatch::SetFormula {
            addr: a1("B1"),
            formula: Formula::normal("1+1").with_cached_value(CellValue::text("a&b")),
        },
        CellPatch::SetFormula {
            addr: a1("C1"),
            formula: Formula::normal("1+1").with_cached_value(CellValue::boolean(true)),
        },
        CellPatch::SetFormula {
            addr: a1("D1"),
            formula: Formula::normal("1+1").with_cached_value(CellValue::error(ExcelError::Na)),
        },
    ];
    let computed = patch_worksheet(
        xml.as_bytes(),
        &patches,
        &EmitOptions {
            cached_values: CachedValueMode::WriteComputed,
        },
        &Limits::default(),
    )
    .expect("write computed");
    let computed_text = std::str::from_utf8(&computed).expect("utf8");
    assert!(computed_text.contains(r#"<c r="A1"><f>1+1</f><v>2</v></c>"#));
    assert!(computed_text.contains(r#"<c r="B1" t="str"><f>1+1</f><v>a&amp;b</v></c>"#));
    assert!(computed_text.contains(r#"<c r="C1" t="b"><f>1+1</f><v>1</v></c>"#));
    assert!(computed_text.contains(r#"<c r="D1" t="e"><f>1+1</f><v>#N/A</v></c>"#));

    let recalc = patch_worksheet(
        xml.as_bytes(),
        &patches,
        &EmitOptions {
            cached_values: CachedValueMode::MarkRecalc,
        },
        &Limits::default(),
    )
    .expect("mark recalc");
    let recalc_text = std::str::from_utf8(&recalc).expect("utf8");
    assert!(recalc_text.contains(r#"<c r="A1"><f>1+1</f></c>"#));
    assert!(recalc_text.contains(r#"<c r="B1"><f>1+1</f></c>"#));
    assert!(!recalc_text.contains("<v>2</v>"));
}

#[test]
fn patch_inserts_cells_in_sorted_order_and_preserves_other_cells() {
    let xml = r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><dimension ref="A1:C2"/><sheetData><row r="1"><c r="A1"><v>1</v></c><c r="C1"><v>3</v></c></row></sheetData></worksheet>"#;
    let out = patch_default(
        xml,
        &[
            CellPatch::SetValue {
                addr: a1("B1"),
                value: CellValue::number(2.0).expect("finite"),
            },
            CellPatch::SetValue {
                addr: a1("B2"),
                value: CellValue::number(4.0).expect("finite"),
            },
            CellPatch::SetValue {
                addr: a1("D3"),
                value: CellValue::number(5.0).expect("finite"),
            },
        ],
    );
    let out_text = std::str::from_utf8(&out).expect("utf8");
    let a = out_text.find(r#"<c r="A1">"#).expect("A1");
    let b = out_text.find(r#"<c r="B1">"#).expect("B1");
    let c = out_text.find(r#"<c r="C1">"#).expect("C1");
    assert!(a < b && b < c, "{out_text}");
    let r1 = out_text.find(r#"<row r="1">"#).expect("row1");
    let r2 = out_text.find(r#"<row r="2">"#).expect("row2");
    let r3 = out_text.find(r#"<row r="3">"#).expect("row3");
    assert!(r1 < r2 && r2 < r3, "{out_text}");
    assert!(
        out_text.contains(r#"<dimension ref="A1:D3"/>"#),
        "{out_text}"
    );
    // Untouched prefix/suffix bytes survive.
    assert!(out_text.starts_with(r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><dimension ref="A1:D3"/><sheetData>"#));
    assert!(out_text.ends_with("</sheetData></worksheet>"));
}

#[test]
fn patch_expands_self_closing_row_sheet_data_and_root_elements() {
    let row_xml = worksheet_xml(r#"<row r="1"/>"#);
    let row_out = patch_default(
        &row_xml,
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::number(1.0).expect("finite"),
        }],
    );
    let row_text = std::str::from_utf8(&row_out).expect("utf8");
    assert!(row_text.contains(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#));

    let sd_xml = format!(r#"<worksheet xmlns="{MAIN_NS}"><sheetData/></worksheet>"#);
    let sd_out = patch_default(
        &sd_xml,
        &[CellPatch::SetValue {
            addr: a1("B2"),
            value: CellValue::number(2.0).expect("finite"),
        }],
    );
    let sd_text = std::str::from_utf8(&sd_out).expect("utf8");
    assert!(sd_text.contains(r#"<sheetData><row r="2"><c r="B2"><v>2</v></c></row></sheetData>"#));

    let missing_sd = format!(
        r#"<worksheet xmlns="{MAIN_NS}"><mergeCells count="1"><mergeCell ref="A1:A2"/></mergeCells></worksheet>"#
    );
    let missing_out = patch_default(
        &missing_sd,
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::number(3.0).expect("finite"),
        }],
    );
    let missing_text = std::str::from_utf8(&missing_out).expect("utf8");
    let sd_pos = missing_text.find("<sheetData>").expect("sheetData");
    let mc_pos = missing_text.find("<mergeCells").expect("mergeCells");
    assert!(sd_pos < mc_pos);
    assert!(missing_text.contains("<row r=\"1\"><c r=\"A1\"><v>3</v></c></row>"));

    let root_self = format!(r#"<worksheet xmlns="{MAIN_NS}"/>"#);
    let root_out = patch_default(
        &root_self,
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::number(4.0).expect("finite"),
        }],
    );
    let root_text = std::str::from_utf8(&root_out).expect("utf8");
    assert_eq!(
        root_text,
        format!(
            r#"<worksheet xmlns="{MAIN_NS}"><sheetData><row r="1"><c r="A1"><v>4</v></c></row></sheetData></worksheet>"#
        )
    );
}

#[test]
fn patch_sheet_data_self_closing_out_of_order_rows_updates_dimension_once() {
    let xml = format!(
        r#"<worksheet xmlns="{MAIN_NS}"><sheetData><row r="5"><c r="A5"><v>5</v></c></row></sheetData></worksheet>"#
    );
    let out = patch_default(
        &xml,
        &[
            CellPatch::SetValue {
                addr: a1("B1"),
                value: CellValue::number(1.0).expect("finite"),
            },
            CellPatch::SetValue {
                addr: a1("C2"),
                value: CellValue::number(2.0).expect("finite"),
            },
        ],
    );
    let text = std::str::from_utf8(&out).expect("utf8");
    let r1 = text.find(r#"<row r="1">"#).expect("row1");
    let r2 = text.find(r#"<row r="2">"#).expect("row2");
    let r5 = text.find(r#"<row r="5">"#).expect("row5");
    assert!(r1 < r2 && r2 < r5);
    // No dimension element existed; none is fabricated.
    assert!(!text.contains("<dimension"));
}

#[test]
fn patch_handles_rows_and_cells_without_r_and_updates_inferred_cells() {
    let xml = format!(
        r#"<worksheet xmlns="{MAIN_NS}"><sheetData><row><c><v>1</v></c><c><v>2</v></c></row></sheetData></worksheet>"#
    );
    let out = patch_default(
        &xml,
        &[
            CellPatch::SetValue {
                addr: a1("A1"),
                value: CellValue::number(9.0).expect("finite"),
            },
            CellPatch::SetValue {
                addr: a1("B1"),
                value: CellValue::number(8.0).expect("finite"),
            },
            CellPatch::SetValue {
                addr: a1("C1"),
                value: CellValue::number(7.0).expect("finite"),
            },
        ],
    );
    let text = std::str::from_utf8(&out).expect("utf8");
    assert!(text.contains("<c><v>9</v></c>"), "{text}");
    assert!(text.contains("<c><v>8</v></c>"), "{text}");
    assert!(text.contains(r#"<c r="C1"><v>7</v></c>"#), "{text}");
    let bytes = single_sheet_bytes(text);
    let doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    assert_eq!(
        doc.cell(&sid, a1("A1"))
            .and_then(|c| c.value())
            .and_then(CellValue::as_number),
        Some(9.0)
    );
    assert_eq!(
        doc.cell(&sid, a1("B1"))
            .and_then(|c| c.value())
            .and_then(CellValue::as_number),
        Some(8.0)
    );
    assert_eq!(
        doc.cell(&sid, a1("C1"))
            .and_then(|c| c.value())
            .and_then(CellValue::as_number),
        Some(7.0)
    );
}

#[test]
fn patch_preserves_unknown_cell_children_and_ext_lst_when_adding_value() {
    let xml = format!(
        r#"<worksheet xmlns="{MAIN_NS}" xmlns:x14="urn:x14"><sheetData><row r="1"><c r="A1" s="1"><extLst><ext uri="{{CELL-EXT}}"><x14:thing/></ext></extLst></c></row></sheetData></worksheet>"#
    );
    let out = patch_default(
        &xml,
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::text("value"),
        }],
    );
    let text = std::str::from_utf8(&out).expect("utf8");
    let is_pos = text.find("<is><t>value</t></is>").expect("inline string");
    let ext_pos = text.find("<extLst>").expect("extLst");
    assert!(is_pos < ext_pos, "{text}");
    assert!(text.contains(r#"<x14:thing/>"#));
    assert!(text.contains(r#"s="1""#));
}

#[test]
fn patch_style_only_blank_cell_expansion_preserves_style() {
    let xml = worksheet_xml(r#"<row r="1"><c r="A1" s="7"/></row>"#);
    let out = patch_default(
        &xml,
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::number(45000.0).expect("finite"),
        }],
    );
    let text = std::str::from_utf8(&out).expect("utf8");
    assert!(
        text.contains(r#"<c r="A1" s="7"><v>45000</v></c>"#),
        "{text}"
    );
}

#[test]
fn patch_strict_namespace_and_arbitrary_prefixes() {
    let xml = format!(
        r#"<?xml version="1.0"?><x:worksheet xmlns:x="{STRICT_NS}"><x:dimension ref="A1:A1"/><x:sheetData><x:row r="1"><x:c r="A1"><x:v>1</x:v></x:c></x:row></x:sheetData><x:extLst><x:ext uri="{{E}}"/></x:extLst></x:worksheet>"#
    );
    let out = patch_default(
        &xml,
        &[
            CellPatch::SetValue {
                addr: a1("A1"),
                value: CellValue::number(10.0).expect("finite"),
            },
            CellPatch::SetValue {
                addr: a1("B2"),
                value: CellValue::text("prefixed"),
            },
        ],
    );
    let text = std::str::from_utf8(&out).expect("utf8");
    assert!(text.starts_with(r#"<?xml version="1.0"?><x:worksheet xmlns:x="http://purl.oclc.org/ooxml/spreadsheetml/main">"#));
    assert!(
        text.contains(r#"<x:c r="A1"><x:v>10</x:v></x:c>"#),
        "{text}"
    );
    assert!(
        text.contains(r#"<x:sheetData><x:row r="1"><x:c r="A1"><x:v>10</x:v></x:c></x:row><x:row r="2"><x:c r="B2" t="inlineStr"><x:is><x:t>prefixed</x:t></x:is></x:c></x:row></x:sheetData>"#),
        "{text}"
    );
    assert!(text.contains(r#"<x:extLst><x:ext uri="{E}"/></x:extLst>"#));
    assert!(text.contains(r#"<x:dimension ref="A1:B2"/>"#));
}

#[test]
fn patch_worksheet_patcher_builder_matches_functional_api() {
    let xml = worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    let mut patcher = WorksheetPatcher::new(xml.as_bytes(), &Limits::default()).expect("scan");
    patcher
        .set_value(a1("A1"), CellValue::boolean(true))
        .expect("set value");
    patcher
        .set_formula(a1("B1"), Formula::normal("A1+1"))
        .expect("set formula");
    patcher.clear(a1("C1"));
    let built = patcher
        .finish(&default_options(), &Limits::default())
        .expect("finish");
    let direct = patch_default(
        &xml,
        &[
            CellPatch::SetValue {
                addr: a1("A1"),
                value: CellValue::boolean(true),
            },
            CellPatch::SetFormula {
                addr: a1("B1"),
                formula: Formula::normal("A1+1"),
            },
            CellPatch::Clear { addr: a1("C1") },
        ],
    );
    assert_eq!(built, direct);
}

#[test]
fn patch_is_deterministic_for_repeated_calls() {
    let xml = worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    let patches = [
        CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::text("x"),
        },
        CellPatch::SetFormula {
            addr: a1("C3"),
            formula: Formula::normal("SUM(A1:A2)"),
        },
    ];
    let first = patch_default(&xml, &patches);
    let second = patch_default(&xml, &patches);
    assert_eq!(first, second);
}

// ---------------------------------------------------------------------------
// Encodings, malformed XML, limits, and fail-closed patching
// ---------------------------------------------------------------------------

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

#[test]
fn patch_preserves_utf8_bom() {
    let xml = format!(
        "\u{FEFF}<?xml version=\"1.0\"?><worksheet xmlns=\"{MAIN_NS}\"><sheetData><row r=\"1\"><c r=\"A1\"><v>1</v></c></row></sheetData></worksheet>"
    );
    let out = patch_default(
        &xml,
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::number(2.0).expect("finite"),
        }],
    );
    assert!(out.starts_with(&[0xEF, 0xBB, 0xBF]));
    let text = std::str::from_utf8(&out[3..]).expect("utf8");
    assert!(text.contains("<v>2</v>"));
    assert!(text.contains("<?xml version=\"1.0\"?>"));
}

#[test]
fn patch_handles_utf16le_and_utf16be_without_losing_untouched_bytes() {
    let base = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?><worksheet xmlns="{MAIN_NS}"><sheetData><row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>2</v></c></row></sheetData></worksheet>"#
    );
    for (bytes, decode, little) in [
        (
            utf16le_with_bom(&base),
            decode_utf16le as fn(&[u8]) -> String,
            true,
        ),
        (
            utf16be_with_bom(&base),
            decode_utf16be as fn(&[u8]) -> String,
            false,
        ),
    ] {
        let out = patch_worksheet(
            &bytes,
            &[CellPatch::SetValue {
                addr: a1("A1"),
                value: CellValue::text("utf16 ✓"),
            }],
            &default_options(),
            &Limits::default(),
        )
        .expect("patch utf16");
        assert_eq!(
            &out[..2],
            if little { &[0xFF, 0xFE] } else { &[0xFE, 0xFF] }
        );
        let text = decode(&out);
        assert!(text.contains("<v>2</v>"));
        assert!(text.contains("utf16 ✓"));
        assert!(text.contains("encoding=\"UTF-16\""));
        // The untouched B1 cell bytes in the target encoding are unchanged by a
        // round-trip decode/encode of the source string.
        let expected = base.replace(
            "<c r=\"A1\"><v>1</v></c>",
            "<c r=\"A1\" t=\"inlineStr\"><is><t>utf16 ✓</t></is></c>",
        );
        assert_eq!(text, expected);
    }
}

#[test]
fn patch_rejects_unsupported_declared_encoding_and_malformed_utf() {
    let xml =
        format!(r#"<?xml version="1.0" encoding="ISO-8859-1"?><worksheet xmlns="{MAIN_NS}"/>"#);
    let error = patch_worksheet(xml.as_bytes(), &[], &default_options(), &Limits::default())
        .expect_err("unsupported encoding");
    assert!(
        matches!(error, OoxmlError::UnsupportedXmlEncoding { .. }),
        "{error:?}"
    );

    let bad_utf8 = b"<worksheet>\xFF</worksheet>";
    let error = patch_worksheet(bad_utf8, &[], &default_options(), &Limits::default())
        .expect_err("invalid utf8");
    assert!(matches!(error, OoxmlError::Xml { .. }), "{error:?}");

    let odd_utf16 = [0xFF, 0xFE, 0x3C, 0x00, 0x3F];
    let error = patch_worksheet(&odd_utf16, &[], &default_options(), &Limits::default())
        .expect_err("odd utf16");
    assert!(matches!(error, OoxmlError::Xml { .. }), "{error:?}");
}

#[test]
fn patch_fails_closed_on_malformed_non_worksheet_and_dtd_xml() {
    for input in [
        "<worksheet><sheetData></worksheet>",
        "<worksheet><sheetData><row r=\"1\"><c r=\"A1\"><v>1</c></row></sheetData></worksheet>",
        "<notworksheet/>",
        "<worksheet xmlns=\"urn:other\"><sheetData/></worksheet>",
        "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData><row r=\"2\"/><row r=\"1\"/></sheetData></worksheet>",
        "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData><row r=\"1\"><c r=\"B1\"/><c r=\"A1\"/></row></sheetData></worksheet>",
    ] {
        let result = patch_worksheet(
            input.as_bytes(),
            &[CellPatch::SetValue {
                addr: a1("A1"),
                value: CellValue::number(1.0).expect("finite"),
            }],
            &default_options(),
            &Limits::default(),
        );
        let error = result.expect_err("malformed or invalid worksheet must fail");
        assert!(
            matches!(
                error,
                OoxmlError::Xml { .. } | OoxmlError::InvalidWorksheet { .. }
            ),
            "{input}: {error:?}"
        );
    }
    let dtd = format!(
        r#"<!DOCTYPE worksheet [<!ENTITY x "boom">]><worksheet xmlns="{MAIN_NS}"><sheetData/></worksheet>"#
    );
    let error = patch_worksheet(dtd.as_bytes(), &[], &default_options(), &Limits::default())
        .expect_err("dtd");
    assert!(
        matches!(error, OoxmlError::DtdForbidden { .. }),
        "{error:?}"
    );

    let mut deep = String::from("<worksheet>");
    for _ in 0..10 {
        deep.push_str("<a>");
    }
    for _ in 0..10 {
        deep.push_str("</a>");
    }
    deep.push_str("</worksheet>");
    let deep = deep.replace("<worksheet>", &format!(r#"<worksheet xmlns="{MAIN_NS}">"#));
    let error = patch_worksheet(
        deep.as_bytes(),
        &[],
        &default_options(),
        &Limits::default().with_max_xml_depth(3),
    )
    .expect_err("depth");
    assert!(
        matches!(error, OoxmlError::XmlDepthExceeded { .. }),
        "{error:?}"
    );
}

#[test]
fn patch_fails_closed_on_complex_formula_cells() {
    for formula_markup in [
        r#"<f t="shared" si="0" ref="A1:A2">B1</f>"#,
        r#"<f t="array" ref="A1:A2">SUM(B1:B2)</f>"#,
        r#"<f t="dataTable" ref="A1:A2" dt2D="1" dtr="1"/>"#,
        r#"<f t="dynamic" ref="A1:A2">SEQUENCE(2)</f>"#,
    ] {
        let xml = format!(
            r#"<worksheet xmlns="{MAIN_NS}"><sheetData><row r="1"><c r="A1">{formula_markup}<v>1</v></c></row></sheetData></worksheet>"#
        );
        for patch in [
            CellPatch::SetValue {
                addr: a1("A1"),
                value: CellValue::number(5.0).expect("finite"),
            },
            CellPatch::SetFormula {
                addr: a1("A1"),
                formula: Formula::normal("1+1"),
            },
            CellPatch::Clear { addr: a1("A1") },
        ] {
            let error = patch_worksheet(
                xml.as_bytes(),
                &[patch],
                &default_options(),
                &Limits::default(),
            )
            .expect_err("complex formula cell must fail closed");
            assert!(
                matches!(error, OoxmlError::UnsupportedEdit { .. }),
                "{error:?}"
            );
        }
    }
    let xml = worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    for kind in [
        FormulaKind::shared(0, None, None),
        FormulaKind::array(None),
        FormulaKind::data_table(None, true, false),
        FormulaKind::dynamic_array(None),
    ] {
        let error = patch_worksheet(
            xml.as_bytes(),
            &[CellPatch::SetFormula {
                addr: a1("A1"),
                formula: Formula::new("1+1", kind),
            }],
            &default_options(),
            &Limits::default(),
        )
        .expect_err("complex formula kind must fail closed");
        assert!(
            matches!(error, OoxmlError::UnsupportedEdit { .. }),
            "{error:?}"
        );
    }
}

#[test]
fn patch_fails_closed_on_invalid_cell_values_and_text() {
    let xml = worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    let nan_error = patch_worksheet(
        xml.as_bytes(),
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::Number(f64::NAN),
        }],
        &default_options(),
        &Limits::default(),
    )
    .expect_err("non-finite number");
    assert!(
        matches!(nan_error, OoxmlError::InvalidCellValue { .. }),
        "{nan_error:?}"
    );

    let control_error = patch_worksheet(
        xml.as_bytes(),
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::text("bad\u{0001}char"),
        }],
        &default_options(),
        &Limits::default(),
    )
    .expect_err("illegal xml char");
    assert!(
        matches!(control_error, OoxmlError::InvalidCellValue { .. }),
        "{control_error:?}"
    );

    let empty_formula = patch_worksheet(
        xml.as_bytes(),
        &[CellPatch::SetFormula {
            addr: a1("A1"),
            formula: Formula::normal("=   "),
        }],
        &default_options(),
        &Limits::default(),
    )
    .expect_err("empty formula body");
    assert!(
        matches!(empty_formula, OoxmlError::InvalidCellValue { .. }),
        "{empty_formula:?}"
    );
}

#[test]
fn patch_enforces_output_and_entry_limits() {
    let xml = worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    let error = patch_worksheet(
        xml.as_bytes(),
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::text("expanded-text-value"),
        }],
        &default_options(),
        &Limits::default().with_max_entry_bytes(20),
    )
    .expect_err("entry limit");
    assert!(
        matches!(error, OoxmlError::PartTooLarge { .. }),
        "{error:?}"
    );

    let error = patch_worksheet(
        xml.as_bytes(),
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::number(2.0).expect("finite"),
        }],
        &default_options(),
        &Limits::default().with_max_export_bytes(10),
    )
    .expect_err("export limit");
    assert!(
        matches!(error, OoxmlError::ExportTooLarge { .. }),
        "{error:?}"
    );
}

#[test]
fn patch_never_panics_on_crafted_xml_inputs() {
    let crafted: [&[u8]; 12] = [
        b"",
        b"<",
        b"<>",
        b"<worksheet",
        b"<worksheet xmlns=",
        b"<worksheet xmlns=''>",
        b"<worksheet xmlns=\"x\"><sheetData><row r=\"0\"/></sheetData></worksheet>",
        b"<worksheet xmlns=\"x\"><sheetData><row r=\"99999999\"/></sheetData></worksheet>",
        b"<worksheet xmlns=\"x\"><sheetData><row r=\"1\"><c r=\"ZZZZ1\"/></row></sheetData></worksheet>",
        b"<worksheet xmlns=\"x\"><sheetData><row r=\"1\"><c r=\"A1\"><f t=\"shared\"/></c></row></sheetData></worksheet>",
        b"<?xml version=\"1.0\"?>",
        b"<worksheet><sheetData/></worksheet></worksheet>",
    ];
    for input in crafted {
        let _ = patch_worksheet(input, &[], &default_options(), &Limits::default());
    }
}

// ---------------------------------------------------------------------------
// Document emission, F0, calc metadata, calcChain, and fidelity reports
// ---------------------------------------------------------------------------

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

#[test]
fn emit_f0_returns_exact_original_archive_for_unmodified_document() {
    let bytes = single_sheet_bytes(&worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#));
    let doc = import_doc(&bytes);
    let emitted = emit_ok(&doc, default_options());
    assert_eq!(emitted.bytes, bytes);
    assert!(emitted.report.pass_through);
    assert!(emitted.report.f0_byte_identical);
    assert!(emitted.report.output_equals_original);
    assert!(emitted.report.modified_parts.is_empty());
    assert!(emitted.report.changed_cells.is_empty());
    assert_eq!(
        emitted.report.original_archive_sha256.as_deref(),
        Some(teburu_core::sha256_hex(&bytes).as_str())
    );
    assert_eq!(
        emitted.report.output_sha256,
        teburu_core::sha256_hex(&bytes)
    );
    assert!(emitted.bytes().len() == bytes.len());
    assert!(emitted.report().pass_through);
}

#[test]
fn borrowed_emission_validates_limits_and_owns_patched_bytes() {
    let bytes = single_sheet_bytes(&worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#));
    let mut doc = import_doc(&bytes);
    let invalid = Limits::default().with_max_cells(0);
    assert!(matches!(
        emit_document_borrowed(&doc, default_options(), &invalid),
        Err(OoxmlError::InvalidLimits { .. })
    ));
    doc.apply_edit(DocumentEdit::set_value(
        sheet_id(&doc),
        a1("A1"),
        CellValue::Number(7.0),
    ))
    .unwrap();
    let view = emit_document_borrowed(&doc, default_options(), &Limits::default()).unwrap();
    assert!(matches!(view.bytes, std::borrow::Cow::Owned(_)));
    assert!(!view.report.pass_through);
    assert_ne!(view.bytes.as_ref(), bytes.as_slice());
    let ptr = view.bytes.as_ptr();
    let detached = view.into_owned();
    assert_eq!(detached.bytes.as_ptr(), ptr);
    assert_eq!(detached, emit_ok(&doc, default_options()));
    let updated = import_doc(&detached.bytes);
    assert_eq!(
        updated.cell(&sheet_id(&updated), a1("A1")).unwrap().value(),
        Some(&CellValue::Number(7.0))
    );
}

#[test]
fn emit_f0_ignores_runtime_overlays_and_returns_original_bytes() {
    let bytes = single_sheet_bytes(&worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#));
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.set_overlay(
        &sid,
        a1("A1"),
        CellValue::number(99.0).expect("finite"),
        teburu_core::OverlayKind::RuntimeInput,
    )
    .expect("overlay");
    assert!(doc.has_overlays());
    let view = emit_document_borrowed(&doc, default_options(), &Limits::default()).unwrap();
    assert!(matches!(view.bytes, std::borrow::Cow::Borrowed(_)));
    let emitted = emit_ok(&doc, default_options());
    assert_eq!(view.report, emitted.report);
    assert_eq!(emitted.bytes, bytes);
    assert!(emitted.report.pass_through);
    assert!(emitted.report.f0_byte_identical);
}

#[test]
fn emit_edit_then_revert_returns_original_archive_exactly() {
    let bytes = single_sheet_bytes(&worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#));
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_value(
        sid.clone(),
        a1("A1"),
        CellValue::number(2.0).expect("finite"),
    ))
    .expect("edit");
    doc.apply_edit(DocumentEdit::set_value(
        sid,
        a1("A1"),
        CellValue::number(1.0).expect("finite"),
    ))
    .expect("revert");
    assert!(doc.changes().is_empty());
    let emitted = emit_ok(&doc, default_options());
    assert_eq!(emitted.bytes, bytes);
    assert!(emitted.report.pass_through);
    assert_eq!(emitted.report.changed_cells.len(), 0);
}

#[test]
fn emit_rich_workbook_applies_edits_preserves_untouched_parts_and_calc_metadata() {
    let (bytes, _extras) = rich_workbook_fixture();
    let limits = Limits::default();
    let package = read_package(&bytes, &limits).expect("package");
    let mut doc = package.into_document(&limits).expect("doc");
    assert!(doc.is_f0_eligible());
    let sid = sheet_id(&doc);
    doc.apply_edits([
        DocumentEdit::set_value(
            sid.clone(),
            a1("A1"),
            CellValue::number(42.0).expect("finite"),
        ),
        DocumentEdit::set_formula(sid.clone(), a1("C2"), Formula::normal("=SUM(A1:B1)")),
        DocumentEdit::clear(sid.clone(), a1("A2")),
        DocumentEdit::set_value(sid, a1("D3"), CellValue::text("new & <text>")),
    ])
    .expect("batch edits");

    let emitted = emit_ok(&doc, default_options());
    assert_ne!(emitted.bytes, bytes);
    assert!(!emitted.report.f0_byte_identical);
    assert!(!emitted.report.output_equals_original);
    assert_eq!(emitted.report.changed_cells.len(), 4);
    assert!(
        emitted
            .report
            .changed_cells
            .iter()
            .any(|cell| cell.sheet_name == "Sheet1" && cell.addr == a1("C2"))
    );
    let modified_names: Vec<String> = emitted
        .report
        .modified_parts
        .iter()
        .map(|part| part.part.clone())
        .collect();
    for expected in [
        "xl/worksheets/sheet1.xml",
        "xl/workbook.xml",
        "xl/_rels/workbook.xml.rels",
        "[Content_Types].xml",
        "xl/calcChain.xml",
    ] {
        assert!(
            modified_names.iter().any(|name| name == expected),
            "expected {expected} in {modified_names:?}"
        );
    }
    assert!(emitted.report.calc_metadata_updated);
    assert!(emitted.report.calc_chain_removed);
    assert!(emitted.report.recalc_marked);
    assert!(emitted.report.vba_project_preserved);
    assert_eq!(
        emitted.report.vba_project_sha256,
        Some(teburu_core::sha256_hex(b"VBA-PROJECT-BYTES-\x00\xFF"))
    );
    assert!(!emitted.report.excel_acceptance_verified);

    let emitted_pkg = read_package(&emitted.bytes, &limits).expect("emitted archive valid");
    let original_pkg = read_package(&bytes, &limits).expect("original package");
    assert_untouched_parts_identical(
        original_pkg.package(),
        emitted_pkg.package(),
        &modified_names,
    );
    assert!(part_payload(emitted_pkg.package(), "xl/calcChain.xml").is_none());
    let workbook_after =
        std::str::from_utf8(part_payload(emitted_pkg.package(), "xl/workbook.xml").expect("wb"))
            .expect("utf8");
    assert!(workbook_after.contains(r#"calcMode="manual""#));
    assert!(workbook_after.contains(r#"iterate="1""#));
    assert!(workbook_after.contains(r#"iterateCount="17""#));
    assert!(workbook_after.contains(r#"iterateDelta="0.0005""#));
    assert!(workbook_after.contains(r#"calcId="171027""#));
    assert!(workbook_after.contains(r#"fullCalcOnLoad="1""#));
    assert!(workbook_after.contains(r#"forceFullCalc="1""#));
    assert!(workbook_after.contains("<!-- workbook comment -->"));
    assert!(workbook_after.contains("<?wb-pi keep=\"yes\"?>"));
    assert!(workbook_after.contains(r#"<x15:opaque/>"#));
    let rels_after = std::str::from_utf8(
        part_payload(emitted_pkg.package(), "xl/_rels/workbook.xml.rels").expect("rels"),
    )
    .expect("utf8");
    assert!(!rels_after.contains("calcChain"));
    assert!(rels_after.contains("worksheets/sheet1.xml"));
    let ct_after = std::str::from_utf8(
        part_payload(emitted_pkg.package(), "[Content_Types].xml").expect("ct"),
    )
    .expect("utf8");
    assert!(!ct_after.contains("calcChain"));
    assert!(ct_after.contains("<!-- ct comment -->"));
    let sheet_after = std::str::from_utf8(
        part_payload(emitted_pkg.package(), "xl/worksheets/sheet1.xml").expect("sheet"),
    )
    .expect("utf8");
    assert!(sheet_after.contains("<!-- sheet comment -->"));
    assert!(sheet_after.contains(r#"<c r="A1" s="1" customCell="keep"><v>42</v></c>"#));
    assert!(sheet_after.contains(r#"<f>SUM(A1:B1)</f>"#));
    assert!(sheet_after.contains("new &amp; &lt;text&gt;"));
    assert!(sheet_after.contains(r#"<mergeCell ref="A1:A2"/>"#));
    assert!(sheet_after.contains("<x14ac:opaque>token</x14ac:opaque>"));
    assert!(!sheet_after.contains(r#"r="A2""#));

    let workbook = import_workbook(&emitted_pkg, &limits).expect("reimport");
    assert_eq!(
        workbook
            .sheet(workbook.sheets()[0].id())
            .expect("sheet")
            .cell_count(),
        4
    );
    let workbook_doc = emitted_pkg.into_document(&limits).expect("doc");
    let sid2 = sheet_id(&workbook_doc);
    assert_eq!(
        workbook_doc
            .cell(&sid2, a1("A1"))
            .and_then(|cell| cell.value())
            .and_then(CellValue::as_number),
        Some(42.0)
    );
    assert_eq!(
        workbook_doc
            .cell(&sid2, a1("C2"))
            .and_then(|cell| cell.formula())
            .map(Formula::raw_text),
        Some("SUM(A1:B1)")
    );
    assert!(workbook_doc.cell(&sid2, a1("A2")).is_none());
    assert_eq!(
        workbook_doc
            .cell(&sid2, a1("D3"))
            .and_then(|cell| cell.value())
            .and_then(CellValue::as_text),
        Some("new & <text>")
    );
    assert_eq!(
        workbook_doc
            .cell(&sid2, a1("A1"))
            .and_then(teburu_core::Cell::style_index),
        Some(1)
    );

    // Deterministic repeated emission.
    let again = emit_ok(&doc, default_options());
    assert_eq!(again.bytes, emitted.bytes);
    assert_eq!(again.report, emitted.report);
}

#[test]
fn emit_value_edit_on_formula_workbook_marks_recalculation() {
    let bytes = single_sheet_bytes(&worksheet_xml(
        r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><f>A1*2</f><v>2</v></c></row>"#,
    ));
    let doc0 = import_doc(&bytes);
    let sid = sheet_id(&doc0);
    // Minimal workbook has no calcPr; emission inserts one.
    let mut doc = doc0;
    doc.apply_edit(DocumentEdit::set_value(
        sid,
        a1("A1"),
        CellValue::number(3.0).expect("finite"),
    ))
    .expect("edit");
    let emitted = emit_ok(&doc, default_options());
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("package");
    let workbook_xml =
        std::str::from_utf8(part_payload(pkg.package(), "xl/workbook.xml").expect("workbook"))
            .expect("utf8");
    assert!(workbook_xml.contains(r#"<calcPr fullCalcOnLoad="1" forceFullCalc="1"/>"#));
    assert!(emitted.report.calc_metadata_updated);
    assert!(emitted.report.recalc_marked);
    let doc2 = pkg.into_document(&Limits::default()).expect("doc");
    let sid = sheet_id(&doc2);
    assert_eq!(
        doc2.cell(&sid, a1("B1"))
            .and_then(|cell| cell.formula())
            .and_then(Formula::cached_value)
            .and_then(CellValue::as_number),
        Some(2.0)
    );
}

#[test]
fn emit_value_edit_on_formula_free_workbook_leaves_workbook_xml_untouched() {
    let bytes = single_sheet_bytes(&worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#));
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_value(
        sid,
        a1("B2"),
        CellValue::number(5.0).expect("finite"),
    ))
    .expect("edit");
    let emitted = emit_ok(&doc, default_options());
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("package");
    let original = read_package(&bytes, &Limits::default()).expect("original");
    assert_eq!(
        part_payload(pkg.package(), "xl/workbook.xml"),
        part_payload(original.package(), "xl/workbook.xml")
    );
    assert_eq!(
        part_payload(pkg.package(), "xl/_rels/workbook.xml.rels"),
        part_payload(original.package(), "xl/_rels/workbook.xml.rels")
    );
    assert!(!emitted.report.calc_metadata_updated);
    assert!(!emitted.report.recalc_marked);
    assert!(!emitted.report.calc_chain_removed);
}

#[test]
fn emit_calc_pr_absent_is_inserted_before_ext_lst_and_preserves_other_bytes() {
    let workbook = format!(
        r#"<?xml version="1.0"?><workbook xmlns="{MAIN_NS}" xmlns:r="{REL_PREFIX}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets><extLst><ext uri="{{E}}"><m xmlns="urn:m">x</m></ext></extLst></workbook>"#
    );
    let bytes = build_xlsx(
        &workbook,
        &[("rId1", "worksheet", "worksheets/sheet1.xml")],
        &[(
            "xl/worksheets/sheet1.xml",
            worksheet_xml(r#"<row r="1"><c r="A1"><f>1+1</f><v>2</v></c></row>"#).into_bytes(),
        )],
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
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("package");
    let wb = std::str::from_utf8(part_payload(pkg.package(), "xl/workbook.xml").expect("wb"))
        .expect("utf8");
    let calc_pos = wb
        .find("<calcPr fullCalcOnLoad=\"1\" forceFullCalc=\"1\"/>")
        .expect("calcPr");
    let ext_pos = wb.find("<extLst>").expect("extLst");
    assert!(calc_pos < ext_pos);
    assert!(wb.contains(r#"<m xmlns="urn:m">x</m>"#));
}

#[test]
fn emit_calc_pr_strict_prefixed_workbook_insert_uses_root_prefix() {
    let workbook = format!(
        r#"<?xml version="1.0"?><x:workbook xmlns:x="{STRICT_NS}" xmlns:r="{STRICT_REL_PREFIX}"><x:sheets><x:sheet name="Sheet1" sheetId="1" r:id="rId1"/></x:sheets></x:workbook>"#
    );
    let sheet = format!(
        r#"<?xml version="1.0"?><x:worksheet xmlns:x="{STRICT_NS}"><x:sheetData><x:row r="1"><x:c r="A1"><x:f>1+1</x:f><x:v>2</x:v></x:c></x:row></x:sheetData></x:worksheet>"#
    );
    let bytes = build_xlsx_with(
        WORKBOOK_CT,
        STRICT_NS,
        STRICT_REL_PREFIX,
        &workbook,
        &[("rId1", "worksheet", "worksheets/sheet1.xml")],
        &[("xl/worksheets/sheet1.xml", sheet.into_bytes())],
        &[("/xl/worksheets/sheet1.xml", SHEET_CT)],
    );
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_formula(
        sid,
        a1("A1"),
        Formula::normal("3+3"),
    ))
    .expect("edit");
    let emitted = emit_ok(&doc, default_options());
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("strict package");
    assert_eq!(
        pkg.namespace_flavor(),
        teburu_ooxml::NamespaceFlavor::Strict
    );
    let wb = std::str::from_utf8(part_payload(pkg.package(), "xl/workbook.xml").expect("wb"))
        .expect("utf8");
    assert!(
        wb.contains(r#"<x:calcPr fullCalcOnLoad="1" forceFullCalc="1"/>"#),
        "{wb}"
    );
    let sheet_xml = std::str::from_utf8(
        part_payload(pkg.package(), "xl/worksheets/sheet1.xml").expect("sheet"),
    )
    .expect("utf8");
    assert!(sheet_xml.contains("<x:f>3+3</x:f>"));
}

#[test]
fn emit_calc_pr_already_marked_is_left_byte_identical() {
    let workbook = format!(
        r#"<?xml version="1.0"?>
<!-- keep --><workbook xmlns="{MAIN_NS}" xmlns:r="{REL_PREFIX}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets><calcPr calcId="99" calcMode="auto" fullCalcOnLoad="1" forceFullCalc="1"/></workbook>"#
    );
    let bytes = build_xlsx(
        &workbook,
        &[("rId1", "worksheet", "worksheets/sheet1.xml")],
        &[(
            "xl/worksheets/sheet1.xml",
            worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#).into_bytes(),
        )],
        &[("/xl/worksheets/sheet1.xml", SHEET_CT)],
    );
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_value(
        sid,
        a1("A1"),
        CellValue::number(2.0).expect("finite"),
    ))
    .expect("edit");
    // Force calc-affecting through a formula cell edit? This workbook has no
    // formula, so add a formula edit too.
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_formula(
        sid,
        a1("B1"),
        Formula::normal("1+1"),
    ))
    .expect("formula edit");
    let emitted = emit_ok(&doc, default_options());
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("package");
    let original = read_package(&bytes, &Limits::default()).expect("orig");
    assert_eq!(
        part_payload(pkg.package(), "xl/workbook.xml"),
        part_payload(original.package(), "xl/workbook.xml")
    );
    assert!(!emitted.report.calc_metadata_updated);
    assert!(emitted.report.recalc_marked);
    assert!(
        emitted
            .report
            .notes
            .iter()
            .any(|n| n.contains("already marks"))
    );
}

#[test]
fn emit_calc_chain_removal_preserves_surrounding_relationship_and_content_type_xml() {
    let workbook = format!(
        r#"<?xml version="1.0"?><workbook xmlns="{MAIN_NS}" xmlns:r="{REL_PREFIX}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets><calcPr calcId="1"/></workbook>"#
    );
    let mut entries: Vec<(String, Vec<u8>)> = vec![
        (
            "[Content_Types].xml".to_owned(),
            format!(
                r#"<?xml version="1.0"?>
<!-- c --><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="{WORKBOOK_CT}"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="{SHEET_CT}"/><!-- before chain --><Override PartName="/xl/calcChain.xml" ContentType="{CALC_CHAIN_CT}"/><!-- after chain --></Types>"#
            )
            .into_bytes(),
        ),
        ("_rels/.rels".to_owned(), root_rels(REL_PREFIX).into_bytes()),
        (
            "xl/_rels/workbook.xml.rels".to_owned(),
            format!(
                r#"<?xml version="1.0"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><!-- keep1 --><Relationship Id="rId1" Type="{REL_PREFIX}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId4" Type="{REL_PREFIX}/calcChain" Target="calcChain.xml"/><!-- keep2 --></Relationships>"#
            )
            .into_bytes(),
        ),
        ("xl/workbook.xml".to_owned(), workbook.into_bytes()),
        (
            "xl/worksheets/sheet1.xml".to_owned(),
            worksheet_xml(r#"<row r="1"><c r="A1"><f>1+1</f><v>2</v></c></row>"#).into_bytes(),
        ),
        (
            "xl/calcChain.xml".to_owned(),
            format!(r#"<calcChain xmlns="{MAIN_NS}"><c r="A1" i="1"/></calcChain>"#).into_bytes(),
        ),
    ];
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let bytes = zip_entries(&entries);
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_formula(
        sid,
        a1("A1"),
        Formula::normal("2+2"),
    ))
    .expect("edit");
    let emitted = emit_ok(&doc, default_options());
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("valid emitted");
    let rels = std::str::from_utf8(
        part_payload(pkg.package(), "xl/_rels/workbook.xml.rels").expect("rels"),
    )
    .expect("utf8");
    assert!(rels.contains("<!-- keep1 -->"));
    assert!(rels.contains("<!-- keep2 -->"));
    assert!(!rels.contains("calcChain"));
    assert!(rels.contains("worksheets/sheet1.xml"));
    let ct = std::str::from_utf8(part_payload(pkg.package(), "[Content_Types].xml").expect("ct"))
        .expect("utf8");
    assert!(ct.contains("<!-- before chain -->"));
    assert!(ct.contains("<!-- after chain -->"));
    assert!(!ct.contains("calcChain"));
    assert!(ct.contains("spreadsheetml.worksheet+xml"));
}

#[test]
fn emit_preserve_cached_formula_preserves_untouched_cache_and_drops_changed_cache() {
    let bytes = single_sheet_bytes(&worksheet_xml(
        r#"<row r="1"><c r="A1"><f>1+1</f><v>2</v></c><c r="B1"><f>2+2</f><v>4</v></c></row>"#,
    ));
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    // Changed formula with supplied cached value: default mode must not write it.
    doc.apply_edit(DocumentEdit::set_formula(
        sid.clone(),
        a1("A1"),
        Formula::normal("3+3").with_cached_value(CellValue::number(6.0).expect("finite")),
    ))
    .expect("edit formula");
    let emitted = emit_document_with_default_options(&doc, &Limits::default()).expect("emit");
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("package");
    let sheet = std::str::from_utf8(
        part_payload(pkg.package(), "xl/worksheets/sheet1.xml").expect("sheet"),
    )
    .expect("utf8");
    assert!(sheet.contains(r#"<c r="A1"><f>3+3</f></c>"#), "{sheet}");
    assert!(
        sheet.contains(r#"<c r="B1"><f>2+2</f><v>4</v></c>"#),
        "{sheet}"
    );
    let doc = pkg.into_document(&Limits::default()).expect("doc");
    let sid = sheet_id(&doc);
    assert_eq!(
        doc.cell(&sid, a1("B1"))
            .and_then(|cell| cell.cached_value())
            .and_then(CellValue::as_number),
        Some(4.0)
    );
    assert!(
        doc.cell(&sid, a1("A1"))
            .and_then(|cell| cell.cached_value())
            .is_none()
    );
}

#[test]
fn emit_preserve_cached_preserves_xml_when_raw_formula_text_is_unchanged() {
    let bytes = single_sheet_bytes(&worksheet_xml(
        r#"<row r="1"><c r="A1"><f>1+1</f><v>2</v></c></row>"#,
    ));
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_formula(
        sid,
        a1("A1"),
        Formula::normal("1+1").with_cached_value(CellValue::number(99.0).expect("finite")),
    ))
    .expect("cached-only edit");
    assert!(!doc.changes().is_empty());
    let emitted = emit_ok(&doc, default_options());
    // The worksheet itself is byte-identical (cache preserved); calc metadata
    // may still be marked for recalculation because the workbook has formulas.
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("package");
    let original_pkg = read_package(&bytes, &Limits::default()).expect("orig");
    assert_eq!(
        part_payload(pkg.package(), "xl/worksheets/sheet1.xml"),
        part_payload(original_pkg.package(), "xl/worksheets/sheet1.xml")
    );
    assert!(
        !emitted
            .report
            .modified_parts
            .iter()
            .any(|part| part.part == "xl/worksheets/sheet1.xml")
    );
    assert!(
        emitted
            .report
            .changed_cells
            .iter()
            .any(|cell| cell.addr == a1("A1"))
    );
}

#[test]
fn emit_write_computed_writes_cached_values_and_marks_recalc() {
    let bytes = single_sheet_bytes(&worksheet_xml(
        r#"<row r="1"><c r="A1"><f>1</f><v>1</v></c></row>"#,
    ));
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edits([
        DocumentEdit::set_formula(
            sid.clone(),
            a1("A1"),
            Formula::normal("=1+1").with_cached_value(CellValue::number(2.0).expect("finite")),
        ),
        DocumentEdit::set_formula(
            sid.clone(),
            a1("B1"),
            Formula::normal("=\"a&b\"").with_cached_value(CellValue::text("a&b")),
        ),
        DocumentEdit::set_formula(
            sid.clone(),
            a1("C1"),
            Formula::normal("=TRUE").with_cached_value(CellValue::boolean(true)),
        ),
        DocumentEdit::set_formula(
            sid.clone(),
            a1("D1"),
            Formula::normal("=1/0").with_cached_value(CellValue::error(ExcelError::Div0)),
        ),
        DocumentEdit::set_formula(sid.clone(), a1("E1"), Formula::normal("=1+2")),
    ])
    .expect("edits");
    let emitted = emit_ok(
        &doc,
        EmitOptions {
            cached_values: CachedValueMode::WriteComputed,
        },
    );
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("package");
    let sheet = std::str::from_utf8(
        part_payload(pkg.package(), "xl/worksheets/sheet1.xml").expect("sheet"),
    )
    .expect("utf8");
    assert!(
        sheet.contains(r#"<c r="B1" t="str"><f>"a&amp;b"</f><v>a&amp;b</v></c>"#),
        "{sheet}"
    );
    assert!(
        sheet.contains(r#"<c r="C1" t="b"><f>TRUE</f><v>1</v></c>"#),
        "{sheet}"
    );
    assert!(
        sheet.contains(r#"<c r="D1" t="e"><f>1/0</f><v>#DIV/0!</v></c>"#),
        "{sheet}"
    );
    assert!(sheet.contains(r#"<c r="E1"><f>1+2</f></c>"#), "{sheet}");
    let doc2 = pkg.into_document(&Limits::default()).expect("doc");
    let sid = sheet_id(&doc2);
    assert_eq!(
        doc2.cell(&sid, a1("B1"))
            .and_then(|c| c.cached_value())
            .and_then(CellValue::as_text),
        Some("a&b")
    );
    assert_eq!(
        doc2.cell(&sid, a1("C1"))
            .and_then(|c| c.cached_value())
            .and_then(CellValue::as_bool),
        Some(true)
    );
    assert_eq!(
        doc2.cell(&sid, a1("D1"))
            .and_then(|c| c.cached_value())
            .and_then(CellValue::as_error),
        Some(ExcelError::Div0)
    );
    assert!(emitted.report.recalc_marked);
}

#[test]
fn emit_mark_recalc_drops_cached_value_even_for_unchanged_formula_text() {
    let bytes = single_sheet_bytes(&worksheet_xml(
        r#"<row r="1"><c r="A1"><f>1+1</f><v>2</v></c></row>"#,
    ));
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_formula(
        sid,
        a1("A1"),
        Formula::normal("1+1").with_cached_value(CellValue::number(5.0).expect("finite")),
    ))
    .expect("edit");
    let emitted = emit_ok(
        &doc,
        EmitOptions {
            cached_values: CachedValueMode::MarkRecalc,
        },
    );
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("package");
    let sheet = std::str::from_utf8(
        part_payload(pkg.package(), "xl/worksheets/sheet1.xml").expect("sheet"),
    )
    .expect("utf8");
    assert!(sheet.contains(r#"<c r="A1"><f>1+1</f></c>"#), "{sheet}");
    assert!(!sheet.contains("<v>2</v>"));
}

#[test]
fn emit_blocks_edits_when_fidelity_report_has_blocker() {
    let bytes = single_sheet_bytes(&worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#));
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_value(
        sid,
        a1("A1"),
        CellValue::number(2.0).expect("finite"),
    ))
    .expect("edit");
    let mut fidelity = FidelityReport::new();
    fidelity.add_edit_blocker("digital signature present: edits would invalidate it");
    let doc = doc.with_fidelity(fidelity);
    let error = emit_document(&doc, default_options(), &Limits::default()).expect_err("blocked");
    assert!(
        matches!(error, OoxmlError::UnsupportedEdit { .. }),
        "{error:?}"
    );
}

#[test]
fn emit_prefixed_bom_worksheet_reimports_and_preserves_bom_prefix() {
    let workbook = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><workbook xmlns="{MAIN_NS}" xmlns:r="{REL_PREFIX}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets><calcPr calcId="1"/></workbook>"#
    );
    let sheet_text = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><x:worksheet xmlns:x="{MAIN_NS}"><x:sheetData><x:row r="1"><x:c r="A1"><x:v>1</x:v></x:c></x:row></x:sheetData></x:worksheet>"#
    );
    let mut sheet_bytes = vec![0xEF, 0xBB, 0xBF];
    sheet_bytes.extend_from_slice(sheet_text.as_bytes());
    let bytes = build_xlsx(
        &workbook,
        &[("rId1", "worksheet", "worksheets/sheet1.xml")],
        &[("xl/worksheets/sheet1.xml", sheet_bytes)],
        &[("/xl/worksheets/sheet1.xml", SHEET_CT)],
    );
    let mut doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    doc.apply_edit(DocumentEdit::set_value(
        sid,
        a1("A1"),
        CellValue::number(7.0).expect("finite"),
    ))
    .expect("edit");
    let emitted = emit_ok(&doc, default_options());
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("package");
    let sheet = part_payload(pkg.package(), "xl/worksheets/sheet1.xml").expect("sheet");
    assert!(sheet.starts_with(&[0xEF, 0xBB, 0xBF]));
    let text = std::str::from_utf8(&sheet[3..]).expect("utf8");
    assert!(text.contains("<x:c r=\"A1\"><x:v>7</x:v></x:c>"), "{text}");
    let doc2 = pkg.into_document(&Limits::default()).expect("doc");
    assert_eq!(
        doc2.cell(&sheet_id(&doc2), a1("A1"))
            .and_then(|c| c.value())
            .and_then(CellValue::as_number),
        Some(7.0)
    );
}

#[test]
fn emit_untouched_cell_xml_byte_identical_when_patching_one_cell_in_poi_wild_fixture() {
    let Some(bytes) = read_wild("poi/simple-monthly-budget.xlsx") else {
        return;
    };
    let limits = Limits::default();
    let original_pkg = read_package(&bytes, &limits).expect("wild package");
    let mut doc = original_pkg.clone().into_document(&limits).expect("doc");
    let sid = doc.workbook().sheets()[0].id().clone();
    // Clear an existing cell, change a value, add a new cell/formula.
    let existing_cell = doc.workbook().sheets()[0]
        .data()
        .keys()
        .find(|addr| *addr != a1("A1"))
        .expect("existing cell");
    doc.apply_edits([
        DocumentEdit::set_value(sid.clone(), a1("A1"), CellValue::text("edited title")),
        DocumentEdit::clear(sid.clone(), existing_cell),
        DocumentEdit::set_formula(sid.clone(), a1("Z100"), Formula::normal("SUM(1,2)")),
    ])
    .expect("edits");
    let emitted = emit_document_with_default_options(&doc, &limits).expect("emit wild");
    let emitted_pkg = read_package(&emitted.bytes, &limits).expect("emitted valid");
    let modified: Vec<String> = emitted
        .report
        .modified_parts
        .iter()
        .map(|part| part.part.clone())
        .collect();
    assert_untouched_parts_identical(original_pkg.package(), emitted_pkg.package(), &modified);
    assert!(
        modified
            .iter()
            .any(|name| name == "xl/worksheets/sheet1.xml")
    );
    assert!(modified.iter().any(|name| name == "xl/calcChain.xml"));
    assert!(emitted.report.calc_chain_removed);
    let shared_before =
        part_payload(original_pkg.package(), "xl/sharedStrings.xml").expect("shared");
    let shared_after = part_payload(emitted_pkg.package(), "xl/sharedStrings.xml").expect("shared");
    assert_eq!(shared_before, shared_after);
    let sheet_after = std::str::from_utf8(
        part_payload(emitted_pkg.package(), "xl/worksheets/sheet1.xml").expect("sheet"),
    )
    .expect("utf8");
    assert!(sheet_after.contains(r#"<is><t>edited title</t></is>"#));
    assert!(sheet_after.contains("<f>SUM(1,2)</f>"));
    assert!(!sheet_after.contains("shared"));
    // Wild drawing/chart/table/customXml parts remain byte-identical.
    for part in [
        "xl/charts/chart1.xml",
        "xl/drawings/drawing1.xml",
        "xl/tables/table1.xml",
        "xl/tables/table2.xml",
        "customXml/item1.xml",
        "xl/printerSettings/printerSettings1.bin",
    ] {
        if let (Some(before), Some(after)) = (
            part_payload(original_pkg.package(), part),
            part_payload(emitted_pkg.package(), part),
        ) {
            assert_eq!(before, after, "{part}");
        }
    }
    let doc2 = emitted_pkg.into_document(&limits).expect("reimport doc");
    let sid2 = sheet_id(&doc2);
    assert_eq!(
        doc2.cell(&sid2, a1("A1"))
            .and_then(|c| c.value())
            .and_then(CellValue::as_text),
        Some("edited title")
    );
    assert!(doc2.cell(&sid2, existing_cell).is_none());
    assert_eq!(
        doc2.cell(&sid2, a1("Z100"))
            .and_then(|c| c.formula())
            .map(Formula::raw_text),
        Some("SUM(1,2)")
    );
}

#[test]
fn emit_minimal_wild_fixture_edits_add_cell_and_preserve_all_other_parts() {
    let Some(bytes) = read_wild("opencalc/minimal.xlsx") else {
        return;
    };
    let limits = Limits::default();
    let original_pkg = read_package(&bytes, &limits).expect("wild package");
    let mut doc = original_pkg.clone().into_document(&limits).expect("doc");
    let sid = sheet_id(&doc);
    doc.apply_edits([
        DocumentEdit::set_value(
            sid.clone(),
            a1("A1"),
            CellValue::number(99.0).expect("finite"),
        ),
        DocumentEdit::set_value(sid, a1("B2"), CellValue::text("added")),
    ])
    .expect("edits");
    let emitted = emit_ok(&doc, default_options());
    let emitted_pkg = read_package(&emitted.bytes, &limits).expect("emitted");
    let modified: Vec<String> = emitted
        .report
        .modified_parts
        .iter()
        .map(|part| part.part.clone())
        .collect();
    assert_eq!(modified, vec!["xl/worksheets/sheet1.xml".to_owned()]);
    assert_eq!(
        part_payload(emitted_pkg.package(), "xl/workbook.xml"),
        part_payload(original_pkg.package(), "xl/workbook.xml")
    );
    assert_untouched_parts_identical(original_pkg.package(), emitted_pkg.package(), &modified);
    let text = std::str::from_utf8(
        part_payload(emitted_pkg.package(), "xl/worksheets/sheet1.xml").expect("sheet"),
    )
    .expect("utf8");
    assert!(text.contains(r#"<c r="A1" t="n"><v>99</v></c>"#), "{text}");
    assert!(
        text.contains(r#"<c r="B2" t="inlineStr"><is><t>added</t></is></c>"#),
        "{text}"
    );
}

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
