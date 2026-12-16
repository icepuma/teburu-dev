//! Runtime/facade VBA integration tests: synthetic `.xlsm` macro workbooks,
//! runtime-host object bridge, typed prompt/message/form/capability
//! suspend/resume, events, protection, transactional edits, emission and wire
//! snapshot round-trips.

#[path = "vba_runtime_integration/attachment.rs"]
mod attachment;
#[path = "vba_runtime_integration/capabilities.rs"]
mod capabilities;
#[path = "vba_runtime_integration/events.rs"]
mod events;
#[path = "vba_runtime_integration/execution.rs"]
mod execution;
#[path = "vba_runtime_integration/formulas.rs"]
mod formulas;
#[path = "vba_runtime_integration/limits.rs"]
mod limits;
#[path = "vba_runtime_integration/runtime.rs"]
mod runtime;
#[path = "vba_runtime_integration/snapshot.rs"]
mod snapshot;

use std::collections::BTreeMap;

use teburu::bundle::emit_document_default;
use teburu::runtime::Runtime;
use teburu::teburu_core::value::CellValue;
use teburu::teburu_ooxml::fixtures::WorkbookFixtureBuilder;
use teburu::teburu_ooxml::{NamespaceFlavor, OoxmlWorkbookKind};
use teburu::teburu_runtime::{
    BindingManifest, BindingTarget, BindingType, CapabilityKind, CapabilityRequest,
    CapabilityResult, InputBinding, InputKind, InputValue, OutputBinding, OutputValue,
    RuntimeOptions, SessionState, VfsResult,
};
use teburu::teburu_vba::{
    DeferAllHost, ExecutionLimits, FixtureModule, FixtureProtection, Value as VbaValue,
    VbaAttachOptions, VbaProjectBuilder,
};
use teburu::workbook::ImportedWorkbook;

fn manifest_with_output(output_sheet: &str, output_cell: &str) -> BindingManifest {
    BindingManifest::new().with_output(OutputBinding::new(
        "result",
        BindingTarget::cell(output_sheet, output_cell).expect("target"),
        BindingType::Any,
    ))
}

fn macro_xlsx(
    project_bytes: &[u8],
    configure: impl FnOnce(&mut WorkbookFixtureBuilder),
) -> Vec<u8> {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsm, NamespaceFlavor::Transitional);
    builder.set_vba_project(project_bytes.to_vec());
    configure(&mut builder);
    builder.build().expect("fixture xlsm")
}

fn basic_macro_project() -> Vec<u8> {
    VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Attribute VB_Name = \"Module1\"\r\n",
                "Option Explicit\r\n",
                "Public Function Main() As String\r\n",
                "    Sheet1.Range(\"A1\").Value = 10\r\n",
                "    Sheet1.Range(\"A2\").Formula = \"=A1*3\"\r\n",
                "    Sheet1.Range(\"B1\").Value = Application.WorksheetFunction.Sum(Sheet1.Range(\"A1:A2\").Value)\r\n",
                "    Main = CStr(Sheet1.Range(\"A2\").Value) & \"|\" & CStr(Application.Evaluate(\"A1+5\")) & \"|\" & CStr(Sheet1.Range(\"B1\").Value)\r\n",
                "End Function\r\n",
            ),
        ))
        .build()
        .expect("fixture project")
}

fn attach_default(runtime: &mut Runtime, project_bytes: &[u8]) {
    runtime
        .attach_vba(project_bytes, VbaAttachOptions::default())
        .expect("attach vba");
}

fn macro_project(module_source: &str) -> Vec<u8> {
    VbaProjectBuilder::new()
        .with_module(FixtureModule::standard("Module1", module_source))
        .build()
        .expect("project")
}
