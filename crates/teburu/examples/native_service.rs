//! Long-lived native Rust embedding loop: bind inputs/outputs, batch inputs,
//! incremental recalculation, validation, lossless bundle bytes, and emission.
//!
//! Run with: `cargo run -p teburu --example native_service`

use teburu::bundle::{emit_bundle, export_bundle_json_with_computation, import_bundle_json};
use teburu::runtime::Runtime;
use teburu::teburu_core::CellValue;
use teburu::teburu_ooxml::fixtures::WorkbookFixtureBuilder;
use teburu::teburu_ooxml::{NamespaceFlavor, OoxmlWorkbookKind};
use teburu::teburu_runtime::{
    BindingManifest, BindingTarget, BindingType, InputBinding, InputValue, OutputBinding,
    OutputValue, RuntimeOptions,
};
use teburu::workbook::ImportedWorkbook;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Synthetic workbook: A1 quantity, A2 price, A3 total, A4 label.
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet.set_value("A1", CellValue::number(2.0)?)?;
    sheet.set_value("A2", CellValue::number(9.5)?)?;
    sheet.set_formula("A3", "=A1*A2")?;
    sheet.set_formula("A4", "=IF(A3>100,\"high\",\"low\")")?;
    let bytes = builder.build()?;

    let imported = ImportedWorkbook::from_bytes(&bytes)?;
    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "quantity",
            BindingTarget::cell("Sheet1", "A1")?,
            BindingType::Number,
        ))
        .with_input(InputBinding::new(
            "price",
            BindingTarget::cell("Sheet1", "A2")?,
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "total",
            BindingTarget::cell("Sheet1", "A3")?,
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "label",
            BindingTarget::cell("Sheet1", "A4")?,
            BindingType::Text,
        ));

    // Long-lived runtime service with manual batch recalculation.
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        manifest.clone(),
        RuntimeOptions::default(),
    )?;
    runtime.set_inputs([
        ("quantity", InputValue::Number(5.0)),
        ("price", InputValue::Number(20.0)),
    ])?;
    let summary = runtime.recalculate()?;
    println!(
        "recalc evaluated={} changed={} full={} generation={}",
        summary.evaluated, summary.changed, summary.full, summary.generation
    );
    println!("total = {:?}", runtime.read_output("total")?);
    println!("label = {:?}", runtime.read_output("label")?);
    assert_eq!(runtime.read_output("total")?, OutputValue::Number(100.0));

    // Validation + error attribution surfaces structured diagnostics.
    let report = runtime.validate()?;
    println!(
        "validation ok={} diagnostics={}",
        report.ok,
        report.diagnostics.len()
    );

    // Export lossless bundle bytes with persisted computation values.
    let overlay = runtime.calculation_overlay().expect("overlay").clone();
    let bundle_json = export_bundle_json_with_computation(imported.document(), &overlay, true)?;
    let restored = import_bundle_json(&bundle_json)?;
    let fresh_runtime = Runtime::from_bundle(&restored, manifest, RuntimeOptions::default())?;
    println!(
        "restored fresh total = {:?}",
        fresh_runtime.read_output("total")?
    );
    assert!(!fresh_runtime.inner().is_dirty());
    let emitted = emit_bundle(&restored)?;
    println!(
        "emitted {} bytes (f0={})",
        emitted.bytes.len(),
        emitted.report.f0_byte_identical
    );
    Ok(())
}
