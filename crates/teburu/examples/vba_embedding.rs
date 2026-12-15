//! VBA embedding example: read-only project attach, explicit macro invocation,
//! workbook events, capability mock responses, typed diagnostics, and emission.
//!
//! Run with: `cargo run -p teburu --example vba_embedding`

use teburu::bundle::emit_document_default;
use teburu::runtime::Runtime;
use teburu::teburu_core::CellValue;
use teburu::teburu_ooxml::fixtures::WorkbookFixtureBuilder;
use teburu::teburu_ooxml::{NamespaceFlavor, OoxmlWorkbookKind};
use teburu::teburu_runtime::{
    BindingManifest, BindingTarget, BindingType, InputValue, OutputBinding, RuntimeOptions,
};
use teburu::teburu_vba::{
    DeferAllHost, FixtureModule, Value as VbaValue, VbaAttachOptions, VbaProjectBuilder,
};
use teburu::workbook::ImportedWorkbook;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Attribute VB_Name = \"Module1\"\r\n",
                "Option Explicit\r\n",
                "Public Function Main() As String\r\n",
                "    Sheet1.Range(\"A1\").Value = 10\r\n",
                "    Sheet1.Range(\"A2\").Formula = \"=A1*3\"\r\n",
                "    Main = CStr(Sheet1.Range(\"A2\").Value)\r\n",
                "End Function\r\n",
                "Public Sub Workbook_Open()\r\n",
                "    Sheet1.Range(\"B1\").Value = \"opened\"\r\n",
                "End Sub\r\n",
            ),
        ))
        .build()?;
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsm, NamespaceFlavor::Transitional);
    builder.set_vba_project(project_bytes.clone());
    builder
        .sheet_mut(0)
        .ok_or("fixture workbook is missing its default sheet")?
        .set_value("B1", CellValue::text("initial"))?;
    let workbook_bytes = builder.build()?;

    let imported = ImportedWorkbook::from_bytes(&workbook_bytes)?;
    let manifest = BindingManifest::new().with_output(OutputBinding::new(
        "result",
        BindingTarget::cell("Sheet1", "A2")?,
        BindingType::Number,
    ));
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        manifest,
        RuntimeOptions::default(),
    )?;
    let host = DeferAllHost {
        now_serial: Some(45_000.0),
        timer_seconds: Some(100.0),
        rng_seed: 42,
        ..DeferAllHost::default()
    };
    runtime.attach_vba(
        &project_bytes,
        VbaAttachOptions::default()
            .with_host(host)
            .with_default_factories(true),
    )?;
    println!(
        "attached VBA inventory procedures = {}",
        runtime
            .vba_inventory()
            .map(|inventory| inventory.procedures.len())
            .unwrap_or(0)
    );
    // Macros never auto-run on attach.
    assert!(runtime.vba_report().is_none());

    // Explicit macro invocation; result is typed.
    let outcome = runtime.run_macro("Module1.Main", &[])?;
    println!("macro state = {}", outcome.state.as_str());
    assert_eq!(
        runtime.vba_result(),
        Some(VbaValue::String("30".to_owned()))
    );
    runtime.recalculate()?;
    println!("result output = {:?}", runtime.read_output("result")?);

    // Prompt/message capabilities are ordinary suspend/resume inputs.
    runtime
        .inner_mut()
        .prefill_input("prompt", InputValue::text("Ada"));
    // Workbook_Open is explicit-only; never triggered automatically.
    let open = runtime.trigger_vba_workbook_open()?;
    println!("Workbook_Open state = {}", open.state.as_str());

    // Snapshot and report wire JSON remain available for service APIs.
    if let Some(report_json) = runtime.vba_report_json()? {
        println!("vba report bytes = {}", report_json.len());
    }
    let emitted = emit_document_default(runtime.base_document())?;
    println!(
        "emitted {} bytes; vba preserved = {}",
        emitted.bytes.len(),
        emitted.report.vba_project_preserved
    );
    Ok(())
}
