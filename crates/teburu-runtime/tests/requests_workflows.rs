//! Input/capability request protocol and workflow suspend/resume tests.

mod common;

use common::{quote_manifest, quote_workbook, runtime, runtime_with};
use teburu_runtime::{
    BindingConstraints, BindingType, BlobValue, CapabilityKind, CapabilityPolicy,
    CapabilityRequest, CapabilityResult, ClipboardOperation, FormFieldSpec, FormSpec, HostProvider,
    HttpMethod, HttpRequestSpec, HttpResponse, InputKind, InputRequest, InputResponse, InputSpec,
    InputValue, MessageButton, MessageEvent, MessageIcon, MockHost, OutputValue, RequestId,
    RunOutcome, RuntimeError, RuntimeOptions, SessionState, VfsOperation, VfsResult,
    WorkbookRuntime, Workflow, WorkflowContext, WorkflowStep, codes,
};

struct PromptWorkflow {
    stage: u8,
}

impl Workflow for PromptWorkflow {
    fn step(&mut self, ctx: &mut WorkflowContext<'_>) -> WorkflowStep {
        match self.stage {
            0 => {
                self.stage = 1;
                ctx.emit_message(MessageEvent::info("starting prompt").with_title("Prompt"));
                WorkflowStep::request_input(InputRequest::new(
                    "ask_name",
                    InputSpec::prompt("full_name", "Enter your name")
                        .with_constraints(BindingConstraints::new().with_min_length(1)),
                ))
            }
            _ => {
                if ctx.was_declined("ask_name") {
                    return WorkflowStep::Failed {
                        code: Some("USER_DECLINED".to_owned()),
                        message: "user declined the prompt".to_owned(),
                    };
                }
                let value = ctx
                    .input("ask_name")
                    .map(|response| response.value.clone())
                    .unwrap_or(InputValue::Empty);
                let name = match value {
                    InputValue::Text(text) => text,
                    other => other.kind_name().to_owned(),
                };
                ctx.set_output("greeting", OutputValue::Text(format!("Hello, {name}")));
                ctx.emit_message(MessageEvent::info("done").with_title("Prompt"));
                WorkflowStep::completed()
            }
        }
    }
}

struct SequentialWorkflow {
    stage: u8,
    first: i64,
    second: i64,
}

impl SequentialWorkflow {
    fn new() -> Self {
        Self {
            stage: 0,
            first: 0,
            second: 0,
        }
    }
}

impl Workflow for SequentialWorkflow {
    fn step(&mut self, ctx: &mut WorkflowContext<'_>) -> WorkflowStep {
        match self.stage {
            0 => {
                self.stage = 1;
                WorkflowStep::request_input(InputRequest::new(
                    "first",
                    InputSpec::value("first", BindingType::Integer)
                        .with_constraints(BindingConstraints::new().with_min(1.0)),
                ))
            }
            1 => {
                if let Some(InputResponse {
                    value: InputValue::Integer(value),
                    ..
                }) = ctx.input("first")
                {
                    self.first = *value;
                }
                self.stage = 2;
                WorkflowStep::request_input(InputRequest::new(
                    "second",
                    InputSpec::value("second", BindingType::Integer),
                ))
            }
            2 => {
                if let Some(InputResponse {
                    value: InputValue::Integer(value),
                    ..
                }) = ctx.input("second")
                {
                    self.second = *value;
                }
                self.stage = 3;
                let request = CapabilityRequest::new(
                    "fetch",
                    CapabilityKind::Http(
                        HttpRequestSpec::get("https://example.com/data").with_timeout_ms(1000),
                    ),
                )
                .with_policy(
                    CapabilityPolicy::new()
                        .with_allowlist(["example.com"])
                        .with_require_consent(false),
                );
                WorkflowStep::request_capability(request)
            }
            _ => {
                if ctx.was_declined("fetch") {
                    return WorkflowStep::Failed {
                        code: Some("CAP_DECLINED".to_owned()),
                        message: "fetch declined".to_owned(),
                    };
                }
                match ctx.capability("fetch") {
                    Some(CapabilityResult::Http(response)) => {
                        let total = self.first + self.second + response.body.len() as i64;
                        ctx.set_output("total", OutputValue::Integer(total));
                        WorkflowStep::completed()
                    }
                    _ => WorkflowStep::failed("missing HTTP capability result"),
                }
            }
        }
    }
}

struct BothRequestsWorkflow {
    stage: u8,
}

impl Workflow for BothRequestsWorkflow {
    fn step(&mut self, ctx: &mut WorkflowContext<'_>) -> WorkflowStep {
        if self.stage == 0 {
            self.stage = 1;
            return WorkflowStep::Suspend {
                inputs: vec![InputRequest::new(
                    "a",
                    InputSpec::value("a", BindingType::Integer),
                )],
                capabilities: vec![CapabilityRequest::new(
                    "env_mode",
                    CapabilityKind::EnvironmentLookup {
                        name: "MODE".to_owned(),
                    },
                )],
            };
        }
        let a = match ctx.input("a") {
            Some(InputResponse {
                value: InputValue::Integer(value),
                ..
            }) => *value,
            _ => 0,
        };
        let mode = match ctx.capability("env_mode") {
            Some(CapabilityResult::EnvironmentLookup { value }) => {
                value.clone().unwrap_or_else(|| "none".to_owned())
            }
            _ => "missing".to_owned(),
        };
        ctx.set_output("summary", OutputValue::Text(format!("{a}:{mode}")));
        WorkflowStep::completed()
    }
}

struct CapabilityWorkflow {
    request: CapabilityRequest,
    stage: u8,
}

impl CapabilityWorkflow {
    fn new(request: CapabilityRequest) -> Self {
        Self { request, stage: 0 }
    }
}

impl Workflow for CapabilityWorkflow {
    fn step(&mut self, ctx: &mut WorkflowContext<'_>) -> WorkflowStep {
        if self.stage == 0 {
            self.stage = 1;
            return WorkflowStep::request_capability(self.request.clone());
        }
        let id = self.request.id.as_str();
        if ctx.was_declined(id) {
            return WorkflowStep::Failed {
                code: Some("CAP_DECLINED".to_owned()),
                message: "capability declined".to_owned(),
            };
        }
        let Some(result) = ctx.capability(id).cloned() else {
            return WorkflowStep::failed("missing capability result");
        };
        match &result {
            CapabilityResult::Vfs(result) => match result {
                VfsResult::Data(data) => {
                    ctx.set_output(
                        "vfs_data",
                        OutputValue::Text(String::from_utf8_lossy(data).into_owned()),
                    );
                    WorkflowStep::completed()
                }
                VfsResult::Written { bytes } => {
                    ctx.set_output("vfs_written", OutputValue::Integer(*bytes as i64));
                    WorkflowStep::completed()
                }
                VfsResult::Listing(entries) => {
                    ctx.set_output("vfs_listing", OutputValue::Text(entries.join(",")));
                    WorkflowStep::completed()
                }
                VfsResult::Exists(exists) => {
                    ctx.set_output("vfs_exists", OutputValue::Bool(*exists));
                    WorkflowStep::completed()
                }
                VfsResult::Created | VfsResult::Removed | VfsResult::Ok => {
                    ctx.set_output("vfs_ok", OutputValue::Bool(true));
                    WorkflowStep::completed()
                }
            },
            CapabilityResult::Http(response) => {
                ctx.set_output(
                    "http_status",
                    OutputValue::Integer(i64::from(response.status)),
                );
                ctx.set_output(
                    "http_body",
                    OutputValue::Text(String::from_utf8_lossy(&response.body).into_owned()),
                );
                WorkflowStep::completed()
            }
            CapabilityResult::EnvironmentLookup { value } => {
                ctx.set_output(
                    "env_value",
                    OutputValue::Text(value.clone().unwrap_or_else(|| "<none>".to_owned())),
                );
                WorkflowStep::completed()
            }
            CapabilityResult::Clipboard { text, bytes } => {
                ctx.set_output(
                    "clipboard_text",
                    OutputValue::Text(text.clone().unwrap_or_default()),
                );
                ctx.set_output(
                    "clipboard_bytes",
                    OutputValue::Integer(bytes.as_ref().map_or(0, |b| b.len() as i64)),
                );
                WorkflowStep::completed()
            }
            CapabilityResult::HostObject { handle, properties } => {
                ctx.set_output("host_handle", OutputValue::Text(handle.clone()));
                let joined = properties
                    .iter()
                    .map(|(key, value)| format!("{key}={value}"))
                    .collect::<Vec<_>>()
                    .join(";");
                ctx.set_output("host_props", OutputValue::Text(joined));
                WorkflowStep::completed()
            }
            CapabilityResult::ExternalData { payload } => {
                ctx.set_output("external_len", OutputValue::Integer(payload.len() as i64));
                WorkflowStep::completed()
            }
            CapabilityResult::Custom { value } => {
                let text = match value {
                    InputValue::Text(text) => text.clone(),
                    other => other.kind_name().to_owned(),
                };
                ctx.set_output("custom_value", OutputValue::Text(text));
                WorkflowStep::completed()
            }
            CapabilityResult::Denied { reason } => WorkflowStep::Failed {
                code: Some("CAP_DENIED".to_owned()),
                message: reason.clone(),
            },
            CapabilityResult::Failed { message } => WorkflowStep::Failed {
                code: Some("CAP_FAILED".to_owned()),
                message: message.clone(),
            },
            CapabilityResult::Timeout { message } => WorkflowStep::Failed {
                code: Some("CAP_TIMEOUT".to_owned()),
                message: message.clone(),
            },
        }
    }
}

struct FormWorkflow {
    stage: u8,
}

impl Workflow for FormWorkflow {
    fn step(&mut self, ctx: &mut WorkflowContext<'_>) -> WorkflowStep {
        if self.stage == 0 {
            self.stage = 1;
            let form = FormSpec::new("Details")
                .with_description("Enter your details")
                .with_field(FormFieldSpec::new("name", "Name", BindingType::Text))
                .with_field(FormFieldSpec::new("age", "Age", BindingType::Integer).optional());
            return WorkflowStep::request_input(InputRequest::new(
                "details",
                InputSpec::form("details", form),
            ));
        }
        let value = ctx.input("details").map(|response| response.value.clone());
        if let Some(InputValue::Form(fields)) = value
            && let Some(InputValue::Text(name)) = fields.get("name")
        {
            ctx.set_output("form_name", OutputValue::Text(name.clone()));
            return WorkflowStep::completed();
        }
        WorkflowStep::failed("invalid form result")
    }
}

struct BlobWorkflow {
    stage: u8,
}

impl Workflow for BlobWorkflow {
    fn step(&mut self, ctx: &mut WorkflowContext<'_>) -> WorkflowStep {
        if self.stage == 0 {
            self.stage = 1;
            return WorkflowStep::request_input(InputRequest::new(
                "upload",
                InputSpec::file_blob("upload", ["text/plain"]).with_max_bytes(4),
            ));
        }
        let value = ctx.input("upload").map(|response| response.value.clone());
        match value {
            Some(InputValue::Blob(blob)) => {
                ctx.set_output("blob_len", OutputValue::Integer(blob.data.len() as i64));
                ctx.set_output(
                    "blob_text",
                    OutputValue::Text(String::from_utf8_lossy(&blob.data).into_owned()),
                );
                WorkflowStep::completed()
            }
            _ => WorkflowStep::failed("not a blob"),
        }
    }
}

struct ButtonWorkflow {
    stage: u8,
}

impl Workflow for ButtonWorkflow {
    fn step(&mut self, ctx: &mut WorkflowContext<'_>) -> WorkflowStep {
        if self.stage == 0 {
            self.stage = 1;
            return WorkflowStep::request_input(InputRequest::new(
                "choice",
                InputSpec::message_button(
                    "choice",
                    "Proceed?",
                    vec![
                        MessageButton::new("yes", "Yes"),
                        MessageButton::new("no", "No"),
                    ],
                )
                .with_icon(MessageIcon::Question)
                .with_default_button("yes"),
            ));
        }
        let selected = match ctx.input("choice").map(|response| &response.value) {
            Some(InputValue::Text(id)) => id.clone(),
            Some(InputValue::Integer(index)) => format!("index:{index}"),
            Some(other) => other.kind_name().to_owned(),
            None => "none".to_owned(),
        };
        ctx.set_output("selected", OutputValue::Text(selected));
        WorkflowStep::completed()
    }
}

struct ChattyWorkflow;

impl Workflow for ChattyWorkflow {
    fn step(&mut self, ctx: &mut WorkflowContext<'_>) -> WorkflowStep {
        ctx.emit_message(MessageEvent::info("one"));
        ctx.emit_message(MessageEvent::info("two"));
        ctx.emit_message(MessageEvent::info("three"));
        WorkflowStep::completed()
    }
}

struct InfiniteWorkflow {
    counter: u64,
}

impl Workflow for InfiniteWorkflow {
    fn step(&mut self, ctx: &mut WorkflowContext<'_>) -> WorkflowStep {
        let _ = ctx;
        self.counter += 1;
        WorkflowStep::request_input(InputRequest::new(
            format!("q{}", self.counter),
            InputSpec::value("loop", BindingType::Integer),
        ))
    }
}

struct AlwaysProvider;

impl HostProvider for AlwaysProvider {
    fn provide_input(&mut self, request: &InputRequest) -> Option<InputResponse> {
        Some(InputResponse::new(
            request.id.clone(),
            InputValue::integer(1),
        ))
    }
}

#[test]
fn input_spec_validation_kinds_and_defaults() {
    let system = teburu_core::date::DateSystem::Date1900;
    let prompt = InputSpec::prompt("name", "Name?")
        .with_constraints(BindingConstraints::new().with_min_length(2))
        .with_default(InputValue::text("Ada"));
    assert_eq!(prompt.validate_definition(system), Ok(()));
    assert!(
        prompt
            .validate_response(&InputValue::text("A"), system)
            .is_err()
    );
    assert!(
        prompt
            .validate_response(&InputValue::integer(3), system)
            .is_err()
    );

    let button = InputSpec::message_button(
        "choice",
        "Proceed?",
        vec![
            MessageButton::new("yes", "Yes"),
            MessageButton::new("no", "No"),
        ],
    );
    assert!(button.validate_definition(system).is_ok());
    assert!(
        button
            .validate_response(&InputValue::text("yes"), system)
            .is_ok()
    );
    assert!(
        button
            .validate_response(&InputValue::integer(2), system)
            .is_ok()
    );
    assert!(
        button
            .validate_response(&InputValue::integer(0), system)
            .is_err()
    );
    assert!(
        button
            .validate_response(&InputValue::text("maybe"), system)
            .is_err()
    );

    let blob = InputSpec::file_blob("file", ["text/plain"]).with_max_bytes(3);
    assert!(blob.validate_definition(system).is_ok());
    assert!(
        blob.validate_response(
            &InputValue::Blob(
                BlobValue::new("a.txt", b"abc".to_vec()).with_media_type("text/plain")
            ),
            system,
        )
        .is_ok()
    );
    assert!(
        blob.validate_response(
            &InputValue::Blob(
                BlobValue::new("a.txt", b"abcd".to_vec()).with_media_type("text/plain")
            ),
            system,
        )
        .is_err()
    );
    assert!(
        blob.validate_response(
            &InputValue::Blob(
                BlobValue::new("a.bin", b"abc".to_vec()).with_media_type("application/pdf")
            ),
            system,
        )
        .is_err()
    );

    let bad_form = InputSpec::form(
        "f",
        FormSpec::new("F")
            .with_field(FormFieldSpec::new("a", "A", BindingType::Text))
            .with_field(FormFieldSpec::new("a", "A2", BindingType::Text)),
    );
    assert!(bad_form.validate_definition(system).is_err());

    // Message event -> button input spec conversion.
    let event = MessageEvent::warning("Careful").with_buttons([MessageButton::new("ok", "OK")]);
    let converted = event.to_button_input_spec("ack");
    assert!(matches!(converted.kind, InputKind::MessageButton { .. }));
    assert!(converted.validate_definition(system).is_ok());
}

#[test]
fn workflow_suspends_on_input_request_with_observable_messages() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.register_workflow_simple("prompt", || Box::new(PromptWorkflow { stage: 0 }))
        .expect("register");
    let outcome = rt.run_workflow("prompt").expect("run");
    assert_eq!(outcome.state, SessionState::InputRequired);
    assert_eq!(rt.session_state(), SessionState::InputRequired);
    assert_eq!(outcome.pending_inputs.len(), 1);
    assert_eq!(outcome.pending_inputs[0].id, RequestId::new("ask_name"));
    assert_eq!(outcome.pending_inputs[0].name(), "full_name");
    assert_eq!(outcome.messages.len(), 1);
    assert_eq!(outcome.messages[0].text, "starting prompt");
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|d| d.code == codes::REQ_INPUT_REQUIRED)
    );
    assert!(rt.pending_capabilities().is_empty());
    assert!(rt.declared_inputs("prompt").is_some());

    let outcome = rt
        .provide_input(InputResponse::new("ask_name", InputValue::text("Ada")))
        .expect("provide");
    assert_eq!(outcome.state, SessionState::Completed);
    assert!(outcome.is_completed());
    assert!(outcome.pending_inputs.is_empty());
    assert_eq!(outcome.messages.len(), 2);
    assert_eq!(
        outcome.outputs.get("greeting"),
        Some(&OutputValue::Text("Hello, Ada".to_owned()))
    );
    assert_eq!(
        rt.workflow_output("greeting"),
        Some(&OutputValue::Text("Hello, Ada".to_owned()))
    );
    assert!(rt.session_diagnostics().is_empty());
}

#[test]
fn prefilled_and_host_provided_runs_equal_paused_resumed_run() {
    let mut paused = runtime(quote_workbook().build_document(), quote_manifest());
    paused
        .register_workflow_simple("prompt", || Box::new(PromptWorkflow { stage: 0 }))
        .expect("register");
    let suspended = paused.run_workflow("prompt").expect("run");
    assert!(suspended.is_waiting());
    let resumed = paused
        .provide_input(InputResponse::new("ask_name", InputValue::text("Ada")))
        .expect("resume");

    let mut prefilled_id = runtime(quote_workbook().build_document(), quote_manifest());
    prefilled_id
        .register_workflow_simple("prompt", || Box::new(PromptWorkflow { stage: 0 }))
        .expect("register");
    prefilled_id.prefill_input("ask_name", InputValue::text("Ada"));
    let by_id = prefilled_id.run_workflow("prompt").expect("run");
    assert_eq!(by_id.state, SessionState::Completed);
    assert_eq!(by_id.outputs, resumed.outputs);
    assert_eq!(by_id.messages, resumed.messages);

    let mut prefilled_name = runtime(quote_workbook().build_document(), quote_manifest());
    prefilled_name
        .register_workflow_simple("prompt", || Box::new(PromptWorkflow { stage: 0 }))
        .expect("register");
    prefilled_name.prefill_input("full_name", InputValue::text("Ada"));
    let by_name = prefilled_name.run_workflow("prompt").expect("run");
    assert_eq!(by_name.state, SessionState::Completed);
    assert_eq!(by_name.outputs, resumed.outputs);

    let mut host_rt = runtime(quote_workbook().build_document(), quote_manifest());
    host_rt
        .register_workflow_simple("prompt", || Box::new(PromptWorkflow { stage: 0 }))
        .expect("register");
    host_rt.set_host_provider(Box::new(
        MockHost::new().with_input_response("full_name", InputValue::text("Ada")),
    ));
    let hosted = host_rt.run_workflow("prompt").expect("run");
    assert_eq!(hosted.state, SessionState::Completed);
    assert_eq!(hosted.outputs, resumed.outputs);
}

#[test]
fn multiple_sequential_requests_and_capabilities() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.register_workflow_simple("seq", || Box::new(SequentialWorkflow::new()))
        .expect("register");
    let outcome = rt.run_workflow("seq").expect("run");
    assert_eq!(outcome.state, SessionState::InputRequired);
    assert_eq!(outcome.pending_inputs[0].id, RequestId::new("first"));

    let outcome = rt
        .provide_input(InputResponse::new("first", InputValue::integer(2)))
        .expect("first");
    assert_eq!(outcome.state, SessionState::InputRequired);
    assert_eq!(outcome.pending_inputs[0].id, RequestId::new("second"));

    let outcome = rt
        .provide_input(InputResponse::new("second", InputValue::integer(3)))
        .expect("second");
    assert_eq!(outcome.state, SessionState::CapabilityRequired);
    assert_eq!(outcome.pending_capabilities.len(), 1);
    assert_eq!(outcome.pending_capabilities[0].id, RequestId::new("fetch"));
    assert_eq!(outcome.pending_capabilities[0].capability_name(), "http");
    assert!(outcome.pending_inputs.is_empty());

    let outcome = rt
        .provide_capability_result(
            "fetch",
            CapabilityResult::Http(HttpResponse::new(200, b"abcde".to_vec())),
        )
        .expect("capability");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("total"),
        Some(&OutputValue::Integer(10))
    );
}

#[test]
fn simultaneous_input_and_capability_requests_resolve_atomically() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.register_workflow_simple("both", || Box::new(BothRequestsWorkflow { stage: 0 }))
        .expect("register");
    let outcome = rt.run_workflow("both").expect("run");
    assert_eq!(outcome.state, SessionState::InputRequired);
    assert_eq!(outcome.pending_inputs.len(), 1);
    assert_eq!(outcome.pending_capabilities.len(), 1);

    let outcome = rt
        .provide_input(InputResponse::new("a", InputValue::integer(5)))
        .expect("input only");
    assert_eq!(outcome.state, SessionState::CapabilityRequired);
    assert!(outcome.pending_inputs.is_empty());
    assert_eq!(outcome.pending_capabilities.len(), 1);

    let outcome = rt
        .provide_capability_result(
            "env_mode",
            CapabilityResult::EnvironmentLookup {
                value: Some("prod".to_owned()),
            },
        )
        .expect("capability");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("summary"),
        Some(&OutputValue::Text("5:prod".to_owned()))
    );
}

#[test]
fn invalid_extra_missing_and_conflicting_responses_are_atomic() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.register_workflow("prompt", Vec::new(), || Box::new(SequentialWorkflow::new()))
        .expect("register");
    rt.run_workflow("prompt").expect("run");
    // Request is `first` with Integer and min >= 1.
    let pending_before = rt.pending_inputs().to_vec();
    assert!(matches!(
        rt.provide_input(InputResponse::new("first", InputValue::text("bad"))),
        Err(RuntimeError::InvalidResponse { .. })
    ));
    assert_eq!(rt.pending_inputs(), pending_before.as_slice());
    assert!(matches!(
        rt.provide_input(InputResponse::new("first", InputValue::integer(0))),
        Err(RuntimeError::InvalidResponse { .. })
    ));
    assert_eq!(rt.pending_inputs(), pending_before.as_slice());
    assert!(matches!(
        rt.provide_input(InputResponse::new("unknown", InputValue::integer(1))),
        Err(RuntimeError::UnknownRequest { .. })
    ));
    assert!(matches!(
        rt.provide_inputs([
            InputResponse::new("first", InputValue::integer(2)),
            InputResponse::new("unknown", InputValue::integer(2)),
        ]),
        Err(RuntimeError::UnknownRequest { .. })
    ));
    assert_eq!(rt.pending_inputs(), pending_before.as_slice());
    assert!(matches!(
        rt.provide_inputs([
            InputResponse::new("first", InputValue::integer(2)),
            InputResponse::new("first", InputValue::integer(3)),
        ]),
        Err(RuntimeError::DuplicateResponse { .. })
    ));
    assert_eq!(rt.pending_inputs(), pending_before.as_slice());
    assert!(matches!(
        rt.provide_capability_result("first", CapabilityResult::EnvironmentLookup { value: None }),
        Err(RuntimeError::RequestKindMismatch { .. })
    ));
    assert_eq!(rt.pending_inputs(), pending_before.as_slice());

    // Valid response transitions to the next request.
    let outcome = rt
        .provide_input(InputResponse::new("first", InputValue::integer(2)))
        .expect("valid");
    assert_eq!(outcome.pending_inputs[0].id, RequestId::new("second"));

    // Idempotent repeat of the already-consumed response.
    let idempotent = rt
        .provide_input(InputResponse::new("first", InputValue::integer(2)))
        .expect("idempotent");
    assert_eq!(idempotent.state, SessionState::InputRequired);
    assert_eq!(idempotent.pending_inputs[0].id, RequestId::new("second"));
    // Conflicting repeat is rejected.
    assert!(matches!(
        rt.provide_input(InputResponse::new("first", InputValue::integer(9))),
        Err(RuntimeError::RequestAlreadyResolved { .. })
    ));

    let completed = rt
        .provide_input(InputResponse::new("second", InputValue::integer(3)))
        .expect("second");
    assert_eq!(completed.state, SessionState::CapabilityRequired);
    // Repeating an input response after completion is idempotent.
    let again = rt
        .provide_input(InputResponse::new("second", InputValue::integer(3)))
        .expect("idempotent after completion");
    assert_eq!(again.state, SessionState::CapabilityRequired);
    assert!(matches!(
        rt.provide_capability_result("fetch", CapabilityResult::EnvironmentLookup { value: None }),
        Err(RuntimeError::InvalidCapabilityResponse { .. })
    ));
    let done = rt
        .provide_capability_result(
            "fetch",
            CapabilityResult::Http(HttpResponse::new(200, b"xyz".to_vec())),
        )
        .expect("capability");
    assert_eq!(done.state, SessionState::Completed);
    let repeat = rt
        .provide_capability_result(
            "fetch",
            CapabilityResult::Http(HttpResponse::new(200, b"xyz".to_vec())),
        )
        .expect("idempotent capability");
    assert_eq!(repeat.state, SessionState::Completed);
    assert!(matches!(
        rt.provide_capability_result(
            "fetch",
            CapabilityResult::Http(HttpResponse::new(500, Vec::new()))
        ),
        Err(RuntimeError::RequestAlreadyResolved { .. })
    ));
}

#[test]
fn decline_input_and_cancel_semantics() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.register_workflow_simple("prompt", || Box::new(PromptWorkflow { stage: 0 }))
        .expect("register");
    rt.run_workflow("prompt").expect("run");
    let outcome = rt.decline_input("ask_name").expect("decline");
    assert_eq!(outcome.state, SessionState::Failed);
    assert_eq!(outcome.diagnostics[0].code, "USER_DECLINED");
    // Idempotent decline returns the same failed outcome.
    let repeat = rt.decline_input("ask_name").expect("idempotent decline");
    assert_eq!(repeat.state, SessionState::Failed);
    assert!(matches!(
        rt.provide_input(InputResponse::new("ask_name", InputValue::text("Ada"))),
        Err(RuntimeError::RequestAlreadyResolved { .. })
    ));

    let mut cancel_rt = runtime(quote_workbook().build_document(), quote_manifest());
    cancel_rt
        .register_workflow_simple("prompt", || Box::new(PromptWorkflow { stage: 0 }))
        .expect("register");
    cancel_rt.run_workflow("prompt").expect("run");
    assert_eq!(cancel_rt.session_state(), SessionState::InputRequired);
    let cancelled = cancel_rt.cancel().expect("cancel");
    assert_eq!(cancelled.state, SessionState::Ready);
    assert!(cancelled.pending_inputs.is_empty());
    assert!(cancel_rt.pending_inputs().is_empty());
    assert!(matches!(
        cancel_rt.provide_input(InputResponse::new("ask_name", InputValue::text("Ada"))),
        Err(RuntimeError::UnknownRequest { .. })
    ));
    // A new run starts cleanly.
    let restarted = cancel_rt.run_workflow("prompt").expect("restart");
    assert_eq!(restarted.state, SessionState::InputRequired);
}

#[test]
fn reset_invalidates_pending_requests() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.register_workflow_simple("prompt", || Box::new(PromptWorkflow { stage: 0 }))
        .expect("register");
    rt.run_workflow("prompt").expect("run");
    assert_eq!(rt.session_state(), SessionState::InputRequired);
    assert!(!rt.pending_inputs().is_empty());
    rt.reset();
    assert_eq!(rt.session_state(), SessionState::Ready);
    assert!(rt.pending_inputs().is_empty());
    assert!(rt.messages().is_empty());
    assert!(matches!(
        rt.provide_input(InputResponse::new("ask_name", InputValue::text("Ada"))),
        Err(RuntimeError::UnknownRequest { .. })
    ));
    assert!(matches!(
        rt.decline_input("ask_name"),
        Err(RuntimeError::UnknownRequest { .. })
    ));
}

#[test]
fn response_after_reset_reports_unknown_and_snapshot_restore_cancels_workflow() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.register_workflow_simple("prompt", || Box::new(PromptWorkflow { stage: 0 }))
        .expect("register");
    rt.run_workflow("prompt").expect("run");
    let snapshot = rt.snapshot();
    rt.provide_input(InputResponse::new("ask_name", InputValue::text("Ada")))
        .expect("resume");
    assert_eq!(rt.session_state(), SessionState::Completed);
    rt.restore(snapshot).expect("restore");
    assert_eq!(rt.session_state(), SessionState::Ready);
    assert!(rt.pending_inputs().is_empty());
    assert!(matches!(
        rt.provide_input(InputResponse::new("ask_name", InputValue::text("Ada"))),
        Err(RuntimeError::UnknownRequest { .. })
    ));
}

#[test]
fn form_and_blob_requests_validate_responses_atomically() {
    let mut form_rt = runtime(quote_workbook().build_document(), quote_manifest());
    form_rt
        .register_workflow_simple("form", || Box::new(FormWorkflow { stage: 0 }))
        .expect("register");
    let outcome = form_rt.run_workflow("form").expect("run");
    assert_eq!(outcome.state, SessionState::InputRequired);
    let pending = form_rt.pending_inputs().to_vec();
    // Missing required field.
    let missing = InputValue::Form(std::collections::BTreeMap::new());
    assert!(matches!(
        form_rt.provide_input(InputResponse::new("details", missing)),
        Err(RuntimeError::InvalidResponse { .. })
    ));
    assert_eq!(form_rt.pending_inputs(), pending.as_slice());
    // Unexpected field.
    let unexpected = InputValue::Form(std::collections::BTreeMap::from([
        ("name".to_owned(), InputValue::text("Ada")),
        ("extra".to_owned(), InputValue::boolean(true)),
    ]));
    assert!(matches!(
        form_rt.provide_input(InputResponse::new("details", unexpected)),
        Err(RuntimeError::InvalidResponse { .. })
    ));
    assert_eq!(form_rt.pending_inputs(), pending.as_slice());
    let valid = InputValue::Form(std::collections::BTreeMap::from([
        ("name".to_owned(), InputValue::text("Ada")),
        ("age".to_owned(), InputValue::integer(37)),
    ]));
    let done = form_rt
        .provide_input(InputResponse::new("details", valid))
        .expect("valid form");
    assert_eq!(done.state, SessionState::Completed);
    assert_eq!(
        done.outputs.get("form_name"),
        Some(&OutputValue::Text("Ada".to_owned()))
    );

    let mut blob_rt = runtime(quote_workbook().build_document(), quote_manifest());
    blob_rt
        .register_workflow_simple("blob", || Box::new(BlobWorkflow { stage: 0 }))
        .expect("register");
    blob_rt.run_workflow("blob").expect("run");
    let pending = blob_rt.pending_inputs().to_vec();
    assert!(matches!(
        blob_rt.provide_input(InputResponse::new(
            "upload",
            InputValue::Blob(
                BlobValue::new("a.txt", b"abcde".to_vec()).with_media_type("text/plain")
            )
        )),
        Err(RuntimeError::InvalidResponse { .. })
    ));
    assert_eq!(blob_rt.pending_inputs(), pending.as_slice());
    assert!(matches!(
        blob_rt.provide_input(InputResponse::new(
            "upload",
            InputValue::Blob(
                BlobValue::new("a.bin", b"abc".to_vec()).with_media_type("application/pdf")
            )
        )),
        Err(RuntimeError::InvalidResponse { .. })
    ));
    let done = blob_rt
        .provide_input(InputResponse::new(
            "upload",
            InputValue::Blob(
                BlobValue::new("a.txt", b"abc".to_vec()).with_media_type("text/plain"),
            ),
        ))
        .expect("valid blob");
    assert_eq!(done.state, SessionState::Completed);
    assert_eq!(done.outputs.get("blob_len"), Some(&OutputValue::Integer(3)));
    assert_eq!(
        done.outputs.get("blob_text"),
        Some(&OutputValue::Text("abc".to_owned()))
    );
}

#[test]
fn message_button_request_response_validation() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.register_workflow_simple("button", || Box::new(ButtonWorkflow { stage: 0 }))
        .expect("register");
    rt.run_workflow("button").expect("run");
    assert!(matches!(
        rt.provide_input(InputResponse::new("choice", InputValue::text("maybe"))),
        Err(RuntimeError::InvalidResponse { .. })
    ));
    let done = rt
        .provide_input(InputResponse::new("choice", InputValue::integer(2)))
        .expect("button index");
    assert_eq!(done.state, SessionState::Completed);
    assert_eq!(
        done.outputs.get("selected"),
        Some(&OutputValue::Text("index:2".to_owned()))
    );

    let mut text_rt = runtime(quote_workbook().build_document(), quote_manifest());
    text_rt
        .register_workflow_simple("button", || Box::new(ButtonWorkflow { stage: 0 }))
        .expect("register");
    text_rt.run_workflow("button").expect("run");
    let done = text_rt
        .provide_input(InputResponse::new("choice", InputValue::text("yes")))
        .expect("button id");
    assert_eq!(
        done.outputs.get("selected"),
        Some(&OutputValue::Text("yes".to_owned()))
    );
}

#[test]
fn messages_are_bounded_and_failure_limits_are_typed() {
    let mut rt = runtime_with(
        quote_workbook().build_document(),
        quote_manifest(),
        RuntimeOptions::new().with_max_messages(2),
    );
    rt.register_workflow_simple("chatty", || Box::new(ChattyWorkflow))
        .expect("register");
    let error = rt.run_workflow("chatty").expect_err("message limit");
    assert_eq!(error, RuntimeError::MessageLimitExceeded { maximum: 2 });
    assert_eq!(rt.session_state(), SessionState::Failed);
    assert!(
        rt.session_diagnostics()
            .iter()
            .any(|d| d.code == codes::LIMIT_EXCEEDED)
    );

    let mut loop_rt = runtime_with(
        quote_workbook().build_document(),
        quote_manifest(),
        RuntimeOptions::new().with_max_workflow_iterations(5),
    )
    .with_host_provider(Box::new(AlwaysProvider));
    loop_rt
        .register_workflow_simple("loop", || Box::new(InfiniteWorkflow { counter: 0 }))
        .expect("register");
    let error = loop_rt.run_workflow("loop").expect_err("iteration limit");
    assert_eq!(
        error,
        RuntimeError::WorkflowIterationLimitExceeded { limit: 5 }
    );
    assert_eq!(loop_rt.session_state(), SessionState::Failed);
}

#[test]
fn workflow_registration_and_run_errors_are_typed() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    assert!(matches!(
        rt.run_workflow("missing"),
        Err(RuntimeError::UnknownWorkflow { .. })
    ));
    rt.register_workflow(
        "with_specs",
        vec![InputSpec::value("declared", BindingType::Integer)],
        || Box::new(PromptWorkflow { stage: 0 }),
    )
    .expect("register");
    assert_eq!(
        rt.declared_inputs("with_specs").map(|specs| specs.len()),
        Some(1)
    );
    assert_eq!(rt.workflows(), vec!["with_specs"]);
    assert!(matches!(
        rt.register_workflow_simple("with_specs", || Box::new(PromptWorkflow { stage: 0 })),
        Err(RuntimeError::DuplicateWorkflow { .. })
    ));
    assert!(matches!(
        rt.register_workflow_simple("invalid", || Box::new(PromptWorkflow { stage: 0 })),
        Ok(())
    ));
    assert!(matches!(
        rt.register_workflow(
            "dup_specs",
            vec![
                InputSpec::value("x", BindingType::Integer),
                InputSpec::value("x", BindingType::Integer),
            ],
            || Box::new(PromptWorkflow { stage: 0 }),
        ),
        Err(RuntimeError::InvalidWorkflowSpec { .. })
    ));
    assert!(matches!(
        rt.register_workflow(
            "bad_default",
            vec![InputSpec::value("x", BindingType::Integer).with_default(InputValue::text("no"))],
            || Box::new(PromptWorkflow { stage: 0 }),
        ),
        Err(RuntimeError::InvalidWorkflowSpec { .. })
    ));
    rt.run_workflow("with_specs").expect("run");
    assert!(matches!(
        rt.run_workflow("with_specs"),
        Err(RuntimeError::RunActive { .. })
    ));
}

#[test]
fn invalid_prefilled_response_fails_run_with_diagnostic() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.register_workflow_simple("seq", || Box::new(SequentialWorkflow::new()))
        .expect("register");
    rt.prefill_input("first", InputValue::text("wrong type"));
    let error = rt.run_workflow("seq").expect_err("invalid prefill");
    assert!(matches!(error, RuntimeError::InvalidResponse { .. }));
    assert_eq!(rt.session_state(), SessionState::Failed);
    assert!(
        rt.session_diagnostics()
            .iter()
            .any(|d| d.code == codes::REQ_INVALID_RESPONSE)
    );
}

#[test]
fn codec_capability_workflow_http_response_and_denial_via_host() {
    let request = CapabilityRequest::new(
        "http_req",
        CapabilityKind::Http(HttpRequestSpec::new(
            HttpMethod::Get,
            "https://api.example.com/data",
        )),
    )
    .with_policy(
        CapabilityPolicy::new()
            .with_allowlist(["api.example.com"])
            .with_require_consent(false),
    );
    let mut host = MockHost::new()
        .with_http_response(
            HttpMethod::Get,
            "https://api.example.com/data",
            HttpResponse::new(200, b"payload".to_vec()).with_header("content-type", "text/plain"),
        )
        .denying_http_host("blocked.example.com");
    let result = host.resolve_capability(&request).expect("mock resolves");
    assert!(matches!(result, CapabilityResult::Http(_)));
    assert!(request.kind.request_size_bytes() > 0);

    let mut rt = runtime(quote_workbook().build_document(), quote_manifest()).with_host_provider(
        Box::new(MockHost::new().with_http_response(
            HttpMethod::Get,
            "https://api.example.com/data",
            HttpResponse::new(200, b"payload".to_vec()),
        )),
    );
    rt.register_workflow("fetch", Vec::new(), move || {
        Box::new(CapabilityWorkflow::new(request.clone()))
    })
    .expect("register");
    let outcome = rt.run_workflow("fetch").expect("run");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("http_status"),
        Some(&OutputValue::Integer(200))
    );
    assert_eq!(
        outcome.outputs.get("http_body"),
        Some(&OutputValue::Text("payload".to_owned()))
    );

    let blocked_request = CapabilityRequest::new(
        "http_blocked",
        CapabilityKind::Http(HttpRequestSpec::get("https://blocked.example.com/")),
    )
    .with_policy(
        CapabilityPolicy::new()
            .with_allowlist(["blocked.example.com"])
            .with_require_consent(false),
    );
    let mut denied_rt = runtime(quote_workbook().build_document(), quote_manifest())
        .with_host_provider(Box::new(
            MockHost::new().denying_http_host("blocked.example.com"),
        ));
    denied_rt
        .register_workflow("blocked", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(blocked_request.clone()))
        })
        .expect("register");
    let outcome = denied_rt.run_workflow("blocked").expect("run denied");
    assert_eq!(outcome.state, SessionState::Failed);
    assert!(outcome.diagnostics.iter().any(|d| d.code == "CAP_DENIED"));

    // Allowlist denial comes from MockHost's enforcement of request policy.
    let disallowed_request = CapabilityRequest::new(
        "http_disallowed",
        CapabilityKind::Http(HttpRequestSpec::get("https://api.example.com/data")),
    )
    .with_policy(
        CapabilityPolicy::new()
            .with_allowlist(["other.example.com"])
            .with_require_consent(false),
    );
    let mut allow_rt = runtime(quote_workbook().build_document(), quote_manifest())
        .with_host_provider(Box::new(MockHost::new().with_http_response(
            HttpMethod::Get,
            "https://api.example.com/data",
            HttpResponse::new(200, b"should not resolve".to_vec()),
        )));
    allow_rt
        .register_workflow("disallowed", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(disallowed_request.clone()))
        })
        .expect("register");
    let outcome = allow_rt.run_workflow("disallowed").expect("run denied");
    assert_eq!(outcome.state, SessionState::Failed);
    assert!(outcome.diagnostics.iter().any(|d| d.code == "CAP_DENIED"));
}

#[test]
fn capability_response_validation_limits_redirects_and_atomicity() {
    let request = CapabilityRequest::new(
        "http_req",
        CapabilityKind::Http(HttpRequestSpec::get("https://example.com/data")),
    )
    .with_policy(
        CapabilityPolicy::new()
            .with_allowlist(["example.com"])
            .with_require_consent(false),
    );
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.register_workflow("fetch", Vec::new(), move || {
        Box::new(CapabilityWorkflow::new(request.clone()))
    })
    .expect("register");
    let outcome = rt.run_workflow("fetch").expect("run");
    assert_eq!(outcome.state, SessionState::CapabilityRequired);
    let pending = rt.pending_capabilities().to_vec();

    // Wrong result kind.
    assert!(matches!(
        rt.provide_capability_result(
            "http_req",
            CapabilityResult::EnvironmentLookup { value: None }
        ),
        Err(RuntimeError::InvalidCapabilityResponse { .. })
    ));
    assert_eq!(rt.pending_capabilities(), pending.as_slice());
    // Redirect not allowed by policy.
    assert!(matches!(
        rt.provide_capability_result(
            "http_req",
            CapabilityResult::Http(
                HttpResponse::new(200, b"ok".to_vec())
                    .with_final_url("https://example.com/redirected")
            )
        ),
        Err(RuntimeError::InvalidCapabilityResponse { .. })
    ));
    assert_eq!(rt.pending_capabilities(), pending.as_slice());
    // Invalid HTTP status.
    assert!(matches!(
        rt.provide_capability_result(
            "http_req",
            CapabilityResult::Http(HttpResponse::new(999, Vec::new()))
        ),
        Err(RuntimeError::InvalidCapabilityResponse { .. })
    ));
    // Body size limit.
    let mut small_limit_rt = runtime_with(
        quote_workbook().build_document(),
        quote_manifest(),
        RuntimeOptions::new()
            .with_limits(teburu_core::limits::Limits::default().with_max_network_response_bytes(2)),
    );
    let request = CapabilityRequest::new(
        "http_req",
        CapabilityKind::Http(HttpRequestSpec::get("https://example.com/data")),
    )
    .with_policy(
        CapabilityPolicy::new()
            .with_allowlist(["example.com"])
            .with_require_consent(false),
    );
    small_limit_rt
        .register_workflow("fetch", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(request.clone()))
        })
        .expect("register");
    small_limit_rt.run_workflow("fetch").expect("run");
    assert!(matches!(
        small_limit_rt.provide_capability_result(
            "http_req",
            CapabilityResult::Http(HttpResponse::new(200, b"abc".to_vec()))
        ),
        Err(RuntimeError::InvalidCapabilityResponse { .. })
    ));
    assert_eq!(small_limit_rt.pending_capabilities().len(), 1);

    // Valid response completes.
    let done = rt
        .provide_capability_result(
            "http_req",
            CapabilityResult::Http(HttpResponse::new(200, b"ok".to_vec())),
        )
        .expect("valid http");
    assert_eq!(done.state, SessionState::Completed);

    // Request size limit is enforced when the workflow issues the request.
    let oversized_template = CapabilityRequest::new(
        "http_req",
        CapabilityKind::Http(HttpRequestSpec::get("https://example.com/data")),
    )
    .with_policy(
        CapabilityPolicy::new()
            .with_allowlist(["example.com"])
            .with_require_consent(false),
    );
    let mut request_limit_rt = runtime_with(
        quote_workbook().build_document(),
        quote_manifest(),
        RuntimeOptions::new()
            .with_limits(teburu_core::limits::Limits::default().with_max_network_request_bytes(4)),
    );
    request_limit_rt
        .register_workflow("fetch", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(oversized_template.clone()))
        })
        .expect("register");
    let error = request_limit_rt
        .run_workflow("fetch")
        .expect_err("request exceeds max bytes");
    assert!(matches!(error, RuntimeError::InvalidWorkflowRequest { .. }));
    assert_eq!(request_limit_rt.session_state(), SessionState::Failed);
}

#[test]
fn network_request_count_limit_is_enforced() {
    let doc = quote_workbook().build_document();
    let mut rt = runtime_with(
        doc,
        quote_manifest(),
        RuntimeOptions::new()
            .with_limits(teburu_core::limits::Limits::default().with_max_network_requests(1)),
    );
    struct TwoHttpWorkflow {
        stage: u8,
    }
    impl Workflow for TwoHttpWorkflow {
        fn step(&mut self, ctx: &mut WorkflowContext<'_>) -> WorkflowStep {
            let _ = ctx;
            if self.stage == 0 {
                self.stage = 1;
                WorkflowStep::request_capabilities(vec![
                    CapabilityRequest::new(
                        "a",
                        CapabilityKind::Http(HttpRequestSpec::get("https://example.com/a")),
                    ),
                    CapabilityRequest::new(
                        "b",
                        CapabilityKind::Http(HttpRequestSpec::get("https://example.com/b")),
                    ),
                ])
            } else {
                WorkflowStep::completed()
            }
        }
    }
    rt.register_workflow_simple("two", || Box::new(TwoHttpWorkflow { stage: 0 }))
        .expect("register");
    let error = rt.run_workflow("two").expect_err("network limit");
    assert!(matches!(
        error,
        RuntimeError::LimitExceeded {
            limit: "max_network_requests",
            actual: 2,
            maximum: 1
        }
    ));
    assert_eq!(rt.session_state(), SessionState::Failed);
}

#[test]
fn mock_host_vfs_operations_confinement_and_quotas() {
    let host = MockHost::new()
        .with_vfs_root("/data")
        .with_vfs_dir("/data/in")
        .with_vfs_file("/data/in/input.txt", b"hello".to_vec())
        .with_clipboard_text("clipboard text")
        .with_environment("MODE", "test")
        .with_host_object("Scripting.Dictionary", [("count", "0")])
        .with_external_data("prices", b"12345".to_vec())
        .with_custom_capability("token", InputValue::text("abc"));
    let runtime_host = host.clone();

    let mut rt = runtime(quote_workbook().build_document(), quote_manifest())
        .with_host_provider(Box::new(host));
    let read_request = CapabilityRequest::new(
        "read",
        CapabilityKind::Vfs(VfsOperation::Read {
            path: "/data/in/input.txt".to_owned(),
        }),
    );
    rt.register_workflow("read", Vec::new(), move || {
        Box::new(CapabilityWorkflow::new(read_request.clone()))
    })
    .expect("register");
    let outcome = rt.run_workflow("read").expect("run read");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("vfs_data"),
        Some(&OutputValue::Text("hello".to_owned()))
    );
    assert!(runtime_host.clipboard_text() == Some("clipboard text"));

    // Confinement: paths outside configured roots are denied.
    let escape_request = CapabilityRequest::new(
        "escape",
        CapabilityKind::Vfs(VfsOperation::Read {
            path: "/etc/passwd".to_owned(),
        }),
    );
    let mut escape_rt = runtime(quote_workbook().build_document(), quote_manifest())
        .with_host_provider(Box::new(MockHost::new().with_vfs_root("/data")));
    escape_rt
        .register_workflow("escape", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(escape_request.clone()))
        })
        .expect("register");
    let outcome = escape_rt.run_workflow("escape").expect("run escape");
    assert_eq!(outcome.state, SessionState::Failed);
    assert!(outcome.diagnostics.iter().any(|d| d.code == "CAP_DENIED"));

    // Traversal is rejected by path normalization.
    assert!(teburu_runtime::normalize_vfs_path("/data/../secret").is_err());
    assert!(teburu_runtime::normalize_vfs_path("relative").is_err());

    // Read-only mount denies writes.
    let write_request = CapabilityRequest::new(
        "write",
        CapabilityKind::Vfs(VfsOperation::Write {
            path: "/data/out.txt".to_owned(),
            data: b"new data".to_vec(),
        }),
    );
    let mut read_only_rt = runtime(quote_workbook().build_document(), quote_manifest())
        .with_host_provider(Box::new(
            MockHost::new().with_vfs_root("/data").read_only_vfs(true),
        ));
    read_only_rt
        .register_workflow("write", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(write_request.clone()))
        })
        .expect("register");
    let outcome = read_only_rt.run_workflow("write").expect("run write");
    assert_eq!(outcome.state, SessionState::Failed);
    assert!(outcome.diagnostics.iter().any(|d| d.code == "CAP_DENIED"));

    // Write succeeds on writable host and response byte limit is enforced.
    let write_request = CapabilityRequest::new(
        "write",
        CapabilityKind::Vfs(VfsOperation::Write {
            path: "/data/out.txt".to_owned(),
            data: b"new data".to_vec(),
        }),
    );
    let writable_host = MockHost::new()
        .with_vfs_root("/data")
        .with_max_vfs_total_bytes(100);
    let mut write_rt = runtime(quote_workbook().build_document(), quote_manifest())
        .with_host_provider(Box::new(writable_host));
    write_rt
        .register_workflow("write", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(write_request.clone()))
        })
        .expect("register");
    let outcome = write_rt.run_workflow("write").expect("run write");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("vfs_written"),
        Some(&OutputValue::Integer(8))
    );

    // Too-large capability response is rejected atomically.
    let mut pending_rt = runtime(quote_workbook().build_document(), quote_manifest());
    let read_request = CapabilityRequest::new(
        "read",
        CapabilityKind::Vfs(VfsOperation::Read {
            path: "/data/in/input.txt".to_owned(),
        }),
    );
    pending_rt
        .register_workflow("read", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(read_request.clone()))
        })
        .expect("register");
    pending_rt.run_workflow("read").expect("run");
    assert!(matches!(
        pending_rt
            .provide_capability_result("read", CapabilityResult::Vfs(VfsResult::Exists(true))),
        Err(RuntimeError::InvalidCapabilityResponse { .. })
    ));
    let write_result = pending_rt
        .provide_capability_result(
            "read",
            CapabilityResult::Vfs(VfsResult::Data(b"hello".to_vec())),
        )
        .expect("valid vfs data");
    assert_eq!(write_result.state, SessionState::Completed);
}

#[test]
fn mock_host_environment_clipboard_host_objects_external_and_custom() {
    let host = MockHost::new()
        .with_environment("MODE", "test")
        .with_clipboard_text("clip text")
        .with_clipboard_bytes(b"clip bytes".to_vec())
        .with_host_object("Scripting.Dictionary", [("count", "0")])
        .with_external_data("prices", b"12345".to_vec())
        .with_custom_capability("token", InputValue::text("abc"))
        .fail_capability("failing", "boom")
        .timeout_capability("slow");
    let make_rt = || {
        runtime(quote_workbook().build_document(), quote_manifest())
            .with_host_provider(Box::new(host.clone()))
    };
    let run_capability = |rt: &mut WorkbookRuntime, request: CapabilityRequest| -> RunOutcome {
        let name = format!("wf_{}", request.id);
        rt.register_workflow(name.clone(), Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(request.clone()))
        })
        .expect("register");
        rt.run_workflow(&name).expect("run")
    };

    let mut rt = make_rt();
    let env = run_capability(
        &mut rt,
        CapabilityRequest::new(
            "env",
            CapabilityKind::EnvironmentLookup {
                name: "MODE".to_owned(),
            },
        ),
    );
    assert_eq!(
        env.outputs.get("env_value"),
        Some(&OutputValue::Text("test".to_owned()))
    );

    let clip = run_capability(
        &mut rt,
        CapabilityRequest::new(
            "clip",
            CapabilityKind::Clipboard(ClipboardOperation::ReadText),
        ),
    );
    assert_eq!(
        clip.outputs.get("clipboard_text"),
        Some(&OutputValue::Text("clip text".to_owned()))
    );

    let obj = run_capability(
        &mut rt,
        CapabilityRequest::new(
            "obj",
            CapabilityKind::HostObject {
                class: "Scripting.Dictionary".to_owned(),
                arguments: Vec::new(),
            },
        ),
    );
    assert_eq!(
        obj.outputs.get("host_handle"),
        Some(&OutputValue::Text("obj:Scripting.Dictionary".to_owned()))
    );
    assert_eq!(
        obj.outputs.get("host_props"),
        Some(&OutputValue::Text("count=0".to_owned()))
    );

    let external = run_capability(
        &mut rt,
        CapabilityRequest::new(
            "external",
            CapabilityKind::ExternalData {
                source: "prices".to_owned(),
                query: Some("latest".to_owned()),
            },
        ),
    );
    assert_eq!(
        external.outputs.get("external_len"),
        Some(&OutputValue::Integer(5))
    );

    let custom = run_capability(
        &mut rt,
        CapabilityRequest::new(
            "custom",
            CapabilityKind::Custom {
                name: "token".to_owned(),
                parameters: std::collections::BTreeMap::new(),
            },
        ),
    );
    assert_eq!(
        custom.outputs.get("custom_value"),
        Some(&OutputValue::Text("abc".to_owned()))
    );

    // Mock failure and timeout simulation surface as workflow failures.
    let failing = run_capability(
        &mut rt,
        CapabilityRequest::new(
            "failing",
            CapabilityKind::Custom {
                name: "failing".to_owned(),
                parameters: std::collections::BTreeMap::new(),
            },
        ),
    );
    assert_eq!(failing.state, SessionState::Failed);
    assert!(failing.diagnostics.iter().any(|d| d.code == "CAP_FAILED"));

    let slow = run_capability(
        &mut rt,
        CapabilityRequest::new(
            "slow",
            CapabilityKind::Custom {
                name: "slow".to_owned(),
                parameters: std::collections::BTreeMap::new(),
            },
        ),
    );
    assert_eq!(slow.state, SessionState::Failed);
    assert!(slow.diagnostics.iter().any(|d| d.code == "CAP_TIMEOUT"));

    // Write clipboard updates mock state.
    let mut write_rt = make_rt();
    let write = run_capability(
        &mut write_rt,
        CapabilityRequest::new(
            "clip_write",
            CapabilityKind::Clipboard(ClipboardOperation::WriteText {
                text: "new clip".to_owned(),
            }),
        ),
    );
    assert_eq!(write.state, SessionState::Completed);
    assert_eq!(
        write.outputs.get("clipboard_text"),
        Some(&OutputValue::Text("new clip".to_owned()))
    );
}

#[test]
fn mock_host_http_error_timeout_redirect_and_size_simulation() {
    let host = MockHost::new()
        .with_http_response(
            HttpMethod::Get,
            "https://example.com/ok",
            HttpResponse::new(200, b"ok".to_vec()),
        )
        .with_http_error(
            HttpMethod::Get,
            "https://example.com/err",
            "connection reset",
        )
        .with_http_timeout(HttpMethod::Get, "https://example.com/slow", "timed out")
        .with_http_response(
            HttpMethod::Get,
            "https://example.com/redirect",
            HttpResponse::new(302, Vec::new()).with_final_url("https://example.com/final"),
        );
    let policy = CapabilityPolicy::new()
        .with_allowlist(["example.com"])
        .with_require_consent(false);
    let run = |rt: &mut WorkbookRuntime, request: CapabilityRequest| -> RunOutcome {
        let name = format!("wf_{}", request.id);
        rt.register_workflow(name.clone(), Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(request.clone()))
        })
        .expect("register");
        rt.run_workflow(&name).expect("run")
    };

    let mut rt = runtime(quote_workbook().build_document(), quote_manifest())
        .with_host_provider(Box::new(host.clone()));
    let ok = run(
        &mut rt,
        CapabilityRequest::new(
            "ok",
            CapabilityKind::Http(HttpRequestSpec::get("https://example.com/ok")),
        )
        .with_policy(policy.clone()),
    );
    assert_eq!(
        ok.outputs.get("http_status"),
        Some(&OutputValue::Integer(200))
    );
    let err = run(
        &mut rt,
        CapabilityRequest::new(
            "err",
            CapabilityKind::Http(HttpRequestSpec::get("https://example.com/err")),
        )
        .with_policy(policy.clone()),
    );
    assert_eq!(err.state, SessionState::Failed);
    assert!(err.diagnostics.iter().any(|d| d.code == "CAP_FAILED"));
    let timeout = run(
        &mut rt,
        CapabilityRequest::new(
            "slow",
            CapabilityKind::Http(HttpRequestSpec::get("https://example.com/slow")),
        )
        .with_policy(policy.clone()),
    );
    assert_eq!(timeout.state, SessionState::Failed);
    assert!(timeout.diagnostics.iter().any(|d| d.code == "CAP_TIMEOUT"));

    // Redirects are rejected unless allowed by policy metadata.
    let redirect_request = CapabilityRequest::new(
        "redirect",
        CapabilityKind::Http(HttpRequestSpec::get("https://example.com/redirect")),
    )
    .with_policy(policy.clone());
    let mut redirect_rt = runtime(quote_workbook().build_document(), quote_manifest())
        .with_host_provider(Box::new(host.clone()));
    redirect_rt
        .register_workflow("redirect", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(redirect_request.clone()))
        })
        .expect("register");
    // Auto-resolved invalid capability response fails the run with an API error.
    let error = redirect_rt
        .run_workflow("redirect")
        .expect_err("redirect not allowed");
    assert!(matches!(
        error,
        RuntimeError::InvalidCapabilityResponse { .. }
    ));
    assert_eq!(redirect_rt.session_state(), SessionState::Failed);

    let allowed_redirect = CapabilityRequest::new(
        "redirect_ok",
        CapabilityKind::Http(HttpRequestSpec::get("https://example.com/redirect")),
    )
    .with_policy(policy.with_allow_redirects(true));
    let mut allowed_rt = runtime(quote_workbook().build_document(), quote_manifest())
        .with_host_provider(Box::new(host));
    allowed_rt
        .register_workflow("redirect_ok", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(allowed_redirect.clone()))
        })
        .expect("register");
    let outcome = allowed_rt
        .run_workflow("redirect_ok")
        .expect("run redirect");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("http_status"),
        Some(&OutputValue::Integer(302))
    );

    // MockHost can simulate response size policy via explicit oversized body.
    let small_rt = runtime_with(
        quote_workbook().build_document(),
        quote_manifest(),
        RuntimeOptions::new()
            .with_limits(teburu_core::limits::Limits::default().with_max_network_response_bytes(2)),
    );
    let mut small_rt = small_rt.with_host_provider(Box::new(MockHost::new().with_http_response(
        HttpMethod::Get,
        "https://example.com/big",
        HttpResponse::new(200, b"too big".to_vec()),
    )));
    let request = CapabilityRequest::new(
        "big",
        CapabilityKind::Http(HttpRequestSpec::get("https://example.com/big")),
    )
    .with_policy(CapabilityPolicy::new().with_allowlist(["example.com"]));
    // Use prefill to bypass host allowlist consent semantics and exercise size rejection.
    small_rt
        .register_workflow("big", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(request.clone()))
        })
        .expect("register");
    small_rt.prefill_capability(
        "big",
        CapabilityResult::Http(HttpResponse::new(200, b"too big".to_vec())),
    );
    assert!(matches!(
        small_rt.run_workflow("big"),
        Err(RuntimeError::InvalidCapabilityResponse { .. })
    ));
}

#[test]
fn session_export_captures_pending_requests_and_messages() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.register_workflow_simple("prompt", || Box::new(PromptWorkflow { stage: 0 }))
        .expect("register");
    rt.recalculate().expect("recalc");
    rt.run_workflow("prompt").expect("run");
    let export = rt.export_session().expect("export pending");
    assert_eq!(export.state, SessionState::InputRequired);
    assert_eq!(export.pending_inputs, vec![RequestId::new("ask_name")]);
    assert_eq!(export.messages.len(), 1);
    assert!(!export.dirty);
    assert!(export.outputs.contains_key("total"));
}

#[test]
fn capability_response_decline_via_protocol() {
    let request = CapabilityRequest::new(
        "cap",
        CapabilityKind::EnvironmentLookup {
            name: "X".to_owned(),
        },
    );
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.register_workflow("cap", Vec::new(), move || {
        Box::new(CapabilityWorkflow::new(request.clone()))
    })
    .expect("register");
    rt.run_workflow("cap").expect("run");
    assert_eq!(rt.session_state(), SessionState::CapabilityRequired);
    let outcome = rt.decline_capability("cap").expect("decline");
    assert_eq!(outcome.state, SessionState::Failed);
    assert!(outcome.diagnostics.iter().any(|d| d.code == "CAP_DECLINED"));
    assert_eq!(
        rt.decline_capability("cap").expect("idempotent").state,
        SessionState::Failed
    );
}
