//! Transactional mutation integration, shared-formula conversion, dynamic
//! spills, formula emission/normalization, metadata inspection, cached-result
//! modes, VBA exposure, and guardrail tests (M3-14..16/22/25, M8-01..11).

#[path = "mutation_features/edits.rs"]
mod edits;
#[path = "mutation_features/formulas.rs"]
mod formulas;
#[path = "mutation_features/protection.rs"]
mod protection;

use teburu_core::{
    CellAddr, CellEdit, CellValue, DocumentEdit, DocumentError, EditOutcome, EditProtection,
    ExcelError, FidelityReport, Formula, FormulaKind, Limits, RangeRef, Revision, SheetId,
    sha256_hex,
};
use teburu_ooxml::fixtures::WorkbookFixtureBuilder;
use teburu_ooxml::formula::{
    FormulaEditClass, FormulaFormKind, apply_edit_safely, canonical_formula_text,
    convert_shared_formula_member, expand_shared_formula_member, inspect_formula_cells,
    validate_formula_metadata,
};
use teburu_ooxml::validate::validate_bytes;
use teburu_ooxml::{
    CachedValueMode, EmitOptions, NamespaceFlavor, OoxmlError, OoxmlWorkbookKind,
    VbaProjectProtection, check_write_computed_eligibility, emit_document, patch_worksheet,
    read_package,
};

const MAIN_NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

fn addr(a1: &str) -> CellAddr {
    CellAddr::parse_a1(a1).expect("address")
}

fn val(value: f64) -> CellValue {
    CellValue::number(value).expect("finite")
}

fn sid(doc: &teburu_core::WorkbookDocument, name: &str) -> SheetId {
    doc.workbook()
        .sheet_by_name(name)
        .expect("sheet")
        .id()
        .clone()
}

fn import(bytes: &[u8]) -> teburu_core::WorkbookDocument {
    let package = read_package(bytes, &Limits::default()).expect("package");
    package.into_document(&Limits::default()).expect("document")
}

fn emit(doc: &teburu_core::WorkbookDocument, mode: CachedValueMode) -> Vec<u8> {
    emit_document(
        doc,
        EmitOptions {
            cached_values: mode,
        },
        &Limits::default(),
    )
    .expect("emit")
    .bytes
}

fn sheet_xml(body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="{MAIN_NS}"><sheetData>{body}</sheetData></worksheet>"#
    )
}

fn fixture_with_sheet_xml(body: &str) -> Vec<u8> {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder
        .sheet_mut(0)
        .expect("sheet")
        .set_value("Z99", val(0.0))
        .expect("anchor cell");
    builder.override_part("xl/worksheets/sheet1.xml", sheet_xml(body).into_bytes());
    builder.build().expect("build")
}

fn part_payload<'a>(package: &'a teburu_core::Package, name: &str) -> Option<&'a [u8]> {
    package
        .part_by_name(name)
        .map(teburu_core::PackagePart::payload)
}

fn shared_fixture() -> Vec<u8> {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet.set_value("A1", val(3.0)).expect("A1");
    sheet.set_value("A2", val(4.0)).expect("A2");
    sheet.set_value("A3", val(5.0)).expect("A3");
    sheet
        .set_shared_formula_master("B1", 0, "B1:B3", "A1*2")
        .expect("master");
    sheet
        .set_shared_formula_member("B2", 0, Some(val(8.0)))
        .expect("member");
    sheet
        .set_shared_formula_member("B3", 0, Some(val(10.0)))
        .expect("member");
    builder.build().expect("build")
}

fn spill_fixture() -> Vec<u8> {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.enable_metadata_skeleton();
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet.set_value("A1", val(1.0)).expect("A1");
    sheet.set_value("A2", val(2.0)).expect("A2");
    sheet
        .set_dynamic_array_formula("C1", "C1:C3", "_xlfn.SEQUENCE(3)")
        .expect("anchor");
    sheet.set_value("C2", val(2.0)).expect("child");
    sheet.set_value("C3", val(3.0)).expect("child");
    builder.build().expect("build")
}

fn dummy_vba() -> Vec<u8> {
    let mut bytes = teburu_ooxml::OLE_CFB_MAGIC.to_vec();
    bytes.extend_from_slice(&[0x00, 0xFF, b'<', b'&', b'>', 0x7F, 0x80, 0x01]);
    bytes.extend_from_slice(b"teburu raw macro project");
    bytes
}
