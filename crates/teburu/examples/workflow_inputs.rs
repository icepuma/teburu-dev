//! Prompt/form/message and host-capability suspend/resume workflow example.
//!
//! Run with: `cargo run -p teburu --example workflow_inputs`

use std::collections::BTreeMap;

use teburu::runtime::Runtime;
use teburu::teburu_core::{
    CellAddr, CellValue, Formula, Limits, Package, Sheet, SheetId, SheetKind, SheetName, Workbook,
    WorkbookDocument, WorkbookId,
};
use teburu::teburu_runtime::{
    BindingManifest, BindingTarget, BindingType, CapabilityKind, CapabilityPolicy,
    CapabilityRequest, FormFieldSpec, FormSpec, InputBinding, InputRequest, InputResponse,
    InputSpec, InputValue, MessageEvent, MockHost, OutputBinding, OutputValue, RuntimeOptions,
    SessionState, Workflow, WorkflowContext, WorkflowStep,
};

struct OrderWorkflow {
    stage: u8,
    customer: String,
    priority: String,
}

impl Workflow for OrderWorkflow {
    fn step(&mut self, ctx: &mut WorkflowContext<'_>) -> WorkflowStep {
        match self.stage {
            0 => {
                self.stage = 1;
                ctx.emit_message(MessageEvent::info("Order workflow started").with_title("order"));
                WorkflowStep::request_input(InputRequest::new(
                    "customer",
                    InputSpec::prompt("customer", "Customer name?"),
                ))
            }
            1 => {
                self.stage = 2;
                if ctx.was_declined("customer") {
                    return WorkflowStep::failed("customer prompt declined");
                }
                self.customer = ctx
                    .input("customer")
                    .and_then(|response| response.value.as_text())
                    .unwrap_or("anonymous")
                    .to_owned();
                let form = FormSpec::new("Order details")
                    .with_field(FormFieldSpec::new(
                        "priority",
                        "Priority",
                        BindingType::Text,
                    ))
                    .with_field(FormFieldSpec::new(
                        "quantity",
                        "Quantity",
                        BindingType::Integer,
                    ));
                WorkflowStep::request_input(InputRequest::new(
                    "details",
                    InputSpec::form("details", form),
                ))
            }
            2 => {
                self.stage = 3;
                if ctx.was_declined("details") {
                    return WorkflowStep::failed("form declined");
                }
                self.priority = match ctx.input("details").map(|response| &response.value) {
                    Some(InputValue::Form(fields)) => fields
                        .get("priority")
                        .and_then(InputValue::as_text)
                        .unwrap_or("normal")
                        .to_owned(),
                    _ => "normal".to_owned(),
                };
                WorkflowStep::request_capability(
                    CapabilityRequest::new(
                        "env",
                        CapabilityKind::EnvironmentLookup {
                            name: "REGION".to_owned(),
                        },
                    )
                    .with_policy(
                        CapabilityPolicy::new()
                            .with_allowlist(["REGION"])
                            .with_require_consent(false),
                    ),
                )
            }
            _ => {
                let region = match ctx.capability("env") {
                    Some(teburu::teburu_runtime::CapabilityResult::EnvironmentLookup {
                        value: Some(value),
                    }) => value.clone(),
                    _ => "unknown".to_owned(),
                };
                ctx.set_output(
                    "summary",
                    OutputValue::Text(format!("{}|{}|{region}", self.customer, self.priority)),
                );
                ctx.emit_message(MessageEvent::info("Order complete").with_title("order_done"));
                WorkflowStep::completed()
            }
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let workbook_id = WorkbookId::derive(&[b"workflow-inputs-example"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
    let mut sheet = Sheet::new(sheet_id, SheetName::new("Sheet1")?, SheetKind::Worksheet);
    sheet
        .data_mut()
        .set_value(CellAddr::parse_a1("A1")?, CellValue::number(2.0)?);
    sheet.data_mut().insert(
        CellAddr::parse_a1("B1")?,
        teburu::teburu_core::Cell::from_formula(Formula::normal("=A1*10")),
    );
    let mut workbook = Workbook::new(workbook_id);
    workbook.add_sheet(sheet)?;
    let document = WorkbookDocument::new(
        Package::from_parts(Vec::new(), None)?,
        workbook,
        Limits::default(),
    )?;

    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "base",
            BindingTarget::cell("Sheet1", "A1")?,
            BindingType::Number,
        ))
        .with_input(InputBinding::new(
            "prompt_customer",
            BindingTarget::prompt_field("customer"),
            BindingType::Text,
        ))
        .with_input(InputBinding::new(
            "form_priority",
            BindingTarget::form_field("details", "priority"),
            BindingType::Text,
        ))
        .with_output(OutputBinding::new(
            "computed",
            BindingTarget::cell("Sheet1", "B1")?,
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "summary",
            BindingTarget::workflow_return("order"),
            BindingType::Text,
        ))
        .with_output(OutputBinding::new(
            "last_message",
            BindingTarget::message_event("order_done"),
            BindingType::Text,
        ));

    let host = MockHost::new()
        .with_environment("REGION", "eu")
        .with_input_response("customer", InputValue::text("Ada"));
    let mut runtime = Runtime::from_document(document, manifest, RuntimeOptions::default())?;
    runtime.inner_mut().set_host_provider(Box::new(host));
    runtime.set_inputs([
        ("base", InputValue::Number(3.0)),
        ("prompt_customer", InputValue::text("Ada")),
        ("form_priority", InputValue::text("high")),
    ])?;
    runtime.recalculate()?;
    runtime.inner_mut().register_workflow_simple("order", || {
        Box::new(OrderWorkflow {
            stage: 0,
            customer: String::new(),
            priority: String::new(),
        })
    })?;

    let outcome = runtime.run_workflow("order")?;
    println!("workflow state after start = {}", outcome.state.as_str());
    assert_eq!(outcome.state, SessionState::InputRequired);
    // `customer` was resolved synchronously by MockHost; the form remains
    // pending and is answered explicitly through provide_inputs.
    let mut fields = BTreeMap::new();
    fields.insert("priority".to_owned(), InputValue::text("high"));
    fields.insert("quantity".to_owned(), InputValue::Integer(2));
    let outcome =
        runtime.provide_inputs([InputResponse::new("details", InputValue::Form(fields))])?;
    println!("workflow state after form = {}", outcome.state.as_str());
    assert_eq!(outcome.state, SessionState::Completed);
    println!("computed = {:?}", runtime.read_output("computed")?);
    println!("summary = {:?}", runtime.read_output("summary")?);
    println!("message = {:?}", runtime.read_output("last_message")?);
    Ok(())
}
