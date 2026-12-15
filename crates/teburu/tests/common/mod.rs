//! Shared facade integration-test helpers.

#![allow(dead_code, unreachable_pub)]

use std::path::{Path, PathBuf};

use teburu::teburu_core::{CellValue, Workbook};
use teburu::teburu_ooxml::fixtures::{DefinedNameFixture, WorkbookFixtureBuilder};
use teburu::teburu_ooxml::{NamespaceFlavor, OoxmlWorkbookKind};
use teburu::teburu_runtime::{
    BindingManifest, BindingTarget, BindingType, InputBinding, OutputBinding,
};
use teburu::workbook::ImportedWorkbook;

pub fn wild_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/wild/demo-set-1")
}

pub fn wild_path(relative: &str) -> PathBuf {
    wild_root().join(relative)
}

/// Synthetic workbook with inputs, formulas, an error formula, a defined name,
/// styles, and an extra opaque part.
pub fn synthetic_xlsx_bytes() -> Vec<u8> {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let sheet = builder.sheet_mut(0).expect("default sheet");
    sheet
        .set_value("A1", CellValue::number(2.0).expect("finite"))
        .expect("A1");
    sheet
        .set_value("A2", CellValue::number(9.5).expect("finite"))
        .expect("A2");
    sheet.set_formula("A3", "=A1*A2").expect("A3 formula");
    sheet
        .set_formula("B1", "=IF(A3>100,\"high\",\"low\")")
        .expect("B1 formula");
    sheet.set_formula("C1", "=1/0").expect("C1 error formula");
    sheet
        .set_value("D1", CellValue::text("hello world"))
        .expect("D1");
    builder.add_defined_name(DefinedNameFixture::workbook("Quantity", "=Sheet1!$A$1"));
    builder.enable_styles();
    builder.add_opaque_part(
        "customXml/opaque.bin",
        "application/octet-stream",
        vec![0, 1, 2, 3, 255],
    );
    builder.build().expect("synthetic workbook builds")
}

/// Clean quote workbook for runtime/CLI happy paths:
/// A1 quantity, A2 price, A3 =A1*A2 total, A4 =IF(A3>100,"high","low") label.
pub fn quote_xlsx_bytes() -> Vec<u8> {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let sheet = builder.sheet_mut(0).expect("default sheet");
    sheet
        .set_value("A1", CellValue::number(2.0).expect("finite"))
        .expect("A1");
    sheet
        .set_value("A2", CellValue::number(9.5).expect("finite"))
        .expect("A2");
    sheet.set_formula("A3", "=A1*A2").expect("A3");
    sheet
        .set_formula("A4", "=IF(A3>100,\"high\",\"low\")")
        .expect("A4");
    builder.build().expect("quote workbook builds")
}

pub fn synthetic_workbook() -> ImportedWorkbook {
    ImportedWorkbook::from_bytes(&synthetic_xlsx_bytes()).expect("import synthetic")
}

pub fn quote_workbook() -> ImportedWorkbook {
    ImportedWorkbook::from_bytes(&quote_xlsx_bytes()).expect("import quote")
}

pub fn synthetic_manifest() -> BindingManifest {
    BindingManifest::new()
        .with_input(
            InputBinding::new(
                "quantity",
                BindingTarget::cell("Sheet1", "A1").expect("target"),
                BindingType::Number,
            )
            .with_description("quantity input"),
        )
        .with_input(InputBinding::new(
            "price",
            BindingTarget::cell("Sheet1", "A2").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "total",
            BindingTarget::cell("Sheet1", "A3").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "label",
            BindingTarget::cell("Sheet1", "B1").expect("target"),
            BindingType::Text,
        ))
        .with_output(OutputBinding::new(
            "broken",
            BindingTarget::cell("Sheet1", "C1").expect("target"),
            BindingType::Any,
        ))
}

pub fn quote_manifest() -> BindingManifest {
    BindingManifest::new()
        .with_input(InputBinding::new(
            "quantity",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Number,
        ))
        .with_input(InputBinding::new(
            "price",
            BindingTarget::cell("Sheet1", "A2").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "total",
            BindingTarget::cell("Sheet1", "A3").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "label",
            BindingTarget::cell("Sheet1", "A4").expect("target"),
            BindingType::Text,
        ))
}

pub fn workbook_sheet_id(workbook: &Workbook, name: &str) -> teburu::teburu_core::SheetId {
    workbook
        .sheet_by_name(name)
        .expect("sheet exists")
        .id()
        .clone()
}
