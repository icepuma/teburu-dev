//! Input/capability request protocol and workflow suspend/resume tests.

#[path = "requests_workflows/capabilities.rs"]
mod capabilities;
#[path = "requests_workflows/host.rs"]
mod host;
#[path = "requests_workflows/requests.rs"]
mod requests;
#[path = "requests_workflows/workflows.rs"]
mod workflows;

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
        if self.stage == 0 {
            self.stage = 1;
            ctx.emit_message(MessageEvent::info("starting prompt").with_title("Prompt"));
            WorkflowStep::request_input(InputRequest::new(
                "ask_name",
                InputSpec::prompt("full_name", "Enter your name")
                    .with_constraints(BindingConstraints::new().with_min_length(1)),
            ))
        } else {
            if ctx.was_declined("ask_name") {
                return WorkflowStep::Failed {
                    code: Some("USER_DECLINED".to_owned()),
                    message: "user declined the prompt".to_owned(),
                };
            }
            let value = ctx
                .input("ask_name")
                .map_or(InputValue::Empty, |response| response.value.clone());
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
