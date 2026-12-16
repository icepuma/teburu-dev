//! Runtime/facade VBA bridge tests: calculation-backed workbook host, protocol
//! translation, wire-snapshot state restore, and runtime workflow integration.

#[path = "runtime_integration/host.rs"]
mod host;
#[path = "runtime_integration/requests.rs"]
mod requests;
#[path = "runtime_integration/sessions.rs"]
mod sessions;

use std::collections::BTreeMap;

use teburu_core::{
    Cell, CellAddr, CellValue, ExcelError, Formula, Limits, Package, RangeRef, Sheet, SheetId,
    SheetKind, SheetName, Workbook, WorkbookDocument, WorkbookId, WorkbookMetadata,
};
use teburu_runtime::binding::BindingManifest;
use teburu_runtime::request::{
    CapabilityKind as RuntimeCapabilityKind, CapabilityResult as RuntimeCapabilityResult,
    FormSpec as RuntimeFormSpec, InputKind as RuntimeInputKind,
    InputResponse as RuntimeInputResponse, VfsOperation as RuntimeVfsOperation,
};
use teburu_runtime::runtime::{
    RuntimeOptions, SessionState as RuntimeSessionState, WorkbookRuntime,
};
use teburu_runtime::value::{InputValue, OutputValue};
use teburu_vba::WorkbookHost;
use teburu_vba::{
    CapabilityKind, CapabilityPolicy, CapabilityRequest, CapabilityResult, DeferAllHost,
    ExecutionLimits, ExecutionReport, FixtureModule, FormFieldSpec, FormFieldType,
    FormFieldValidation, FormSpec, HostControlOperation, HostError, HostServices, HttpRequest,
    InteractionReply, Interpreter, NetworkEffect, PendingInteraction, PendingInteractionKind,
    PendingRequest, Program, RequestKind, RuntimePendingRequest, RuntimeWorkbookHost,
    SessionOutcome, SessionState, SessionStateSnapshot, SessionTaskSnapshot, Value, VbaAttachError,
    VbaAttachOptions, VbaInputRequest, VbaMessage, VbaProjectBuilder, VbaRuntimeBridge, VbaSession,
    calc_value_to_cell_value, capability_request_to_runtime, capability_result_from_runtime,
    form_spec_to_runtime, input_response_to_reply, input_value_to_vba_value,
    pending_to_runtime_request, report_diagnostics, runtime_error_to_diagnostic,
    vba_message_to_event, vba_value_to_output,
};

fn addr(a1: &str) -> CellAddr {
    CellAddr::parse_a1(a1).expect("valid cell")
}

fn range(a1: &str) -> RangeRef {
    RangeRef::parse_a1(a1).expect("valid range")
}

fn sample_document() -> WorkbookDocument {
    let workbook_id = WorkbookId::derive(&[b"vba-runtime-host-test"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
    let mut sheet = Sheet::new(
        sheet_id.clone(),
        SheetName::new("Sheet1").expect("sheet name"),
        SheetKind::Worksheet,
    );
    sheet
        .data_mut()
        .set_value(addr("A1"), CellValue::Number(10.0));
    sheet
        .data_mut()
        .set_value(addr("A2"), CellValue::Text("hello".to_string()));
    sheet
        .data_mut()
        .insert(addr("B1"), Cell::from_formula(Formula::normal("=A1*2")));
    let mut workbook =
        Workbook::new(workbook_id).with_metadata(WorkbookMetadata::new().with_title("RuntimeBook"));
    workbook.add_sheet(sheet).expect("add sheet");
    let package = Package::from_parts(Vec::new(), None).expect("package");
    WorkbookDocument::new(package, workbook, Limits::default()).expect("document")
}

fn host() -> RuntimeWorkbookHost {
    RuntimeWorkbookHost::new(sample_document())
}

fn restored_interpreter_for_invalid(program: &Program) -> Interpreter {
    let mut interpreter = Interpreter::with_host(
        program.clone(),
        ExecutionLimits::default(),
        Box::new(DeferAllHost::default()),
    );
    interpreter.enable_object_model();
    interpreter
}
