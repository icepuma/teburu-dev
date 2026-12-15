//! Deterministic built-in demo workflows for the example webservice exercising
//! prompt/form/message and capability request automation
//! (`InputRequired`/`CapabilityRequired` → `provide_*` → resume) without
//! ambient I/O or UI. These are copied from the CLI's example workflows so the
//! HTTP wrapper can exercise the same runtime protocol without calculation
//! logic in the wrapper.

use std::collections::BTreeMap;

use teburu::teburu_runtime::{
    BindingConstraints, BindingType, CapabilityKind, CapabilityPolicy, CapabilityRequest,
    CapabilityResult, ClipboardOperation, FormFieldSpec, FormSpec, HttpRequestSpec, InputRequest,
    InputSpec, InputValue, MessageButton, MessageEvent, MessageIcon, OutputValue, RuntimeError,
    VfsOperation, WorkbookRuntime, Workflow, WorkflowContext, WorkflowStep,
};

/// Workflow names registered on every example webservice session.
pub(crate) const WORKFLOW_NAMES: &[&str] = &[
    "prompt",
    "form",
    "message",
    "vfs",
    "http",
    "environment",
    "clipboard",
    "host_object",
    "external_data",
    "custom",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WorkflowKind {
    Prompt,
    Form,
    Message,
    Vfs,
    Http,
    Environment,
    Clipboard,
    HostObject,
    ExternalData,
    Custom,
}

struct DemoWorkflow {
    kind: WorkflowKind,
    stage: u8,
}

impl DemoWorkflow {
    const fn new(kind: WorkflowKind) -> Self {
        Self { kind, stage: 0 }
    }
}

/// Registers one deterministic demo workflow by name on `runtime`.
///
/// # Errors
///
/// Returns [`RuntimeError::UnknownWorkflow`] for an unknown name or a runtime
/// registration error.
pub(crate) fn register_by_name(
    runtime: &mut WorkbookRuntime,
    name: &str,
) -> Result<(), RuntimeError> {
    match name {
        "prompt" => runtime.register_workflow(
            "prompt",
            vec![InputSpec::prompt("value", "Enter a value")],
            || Box::new(DemoWorkflow::new(WorkflowKind::Prompt)),
        ),
        "form" => runtime.register_workflow(
            "form",
            vec![InputSpec::form("details", form_spec())],
            || Box::new(DemoWorkflow::new(WorkflowKind::Form)),
        ),
        "message" => runtime.register_workflow("message", vec![message_input_spec()], || {
            Box::new(DemoWorkflow::new(WorkflowKind::Message))
        }),
        "vfs" => runtime.register_workflow("vfs", Vec::new(), || {
            Box::new(DemoWorkflow::new(WorkflowKind::Vfs))
        }),
        "http" => runtime.register_workflow("http", Vec::new(), || {
            Box::new(DemoWorkflow::new(WorkflowKind::Http))
        }),
        "environment" => runtime.register_workflow("environment", Vec::new(), || {
            Box::new(DemoWorkflow::new(WorkflowKind::Environment))
        }),
        "clipboard" => runtime.register_workflow("clipboard", Vec::new(), || {
            Box::new(DemoWorkflow::new(WorkflowKind::Clipboard))
        }),
        "host_object" => runtime.register_workflow("host_object", Vec::new(), || {
            Box::new(DemoWorkflow::new(WorkflowKind::HostObject))
        }),
        "external_data" => runtime.register_workflow("external_data", Vec::new(), || {
            Box::new(DemoWorkflow::new(WorkflowKind::ExternalData))
        }),
        "custom" => runtime.register_workflow("custom", Vec::new(), || {
            Box::new(DemoWorkflow::new(WorkflowKind::Custom))
        }),
        other => Err(RuntimeError::UnknownWorkflow {
            name: other.to_owned(),
        }),
    }
}

fn form_spec() -> FormSpec {
    FormSpec::new("Details")
        .with_description("webservice form automation example")
        .with_field(
            FormFieldSpec::new("name", "Name", BindingType::Text)
                .with_constraints(BindingConstraints::new().with_min_length(1)),
        )
        .with_field(
            FormFieldSpec::new("quantity", "Quantity", BindingType::Integer)
                .with_constraints(BindingConstraints::new().with_min(1.0))
                .with_default(InputValue::Integer(1)),
        )
        .with_field(
            FormFieldSpec::new("priority", "Priority", BindingType::Text)
                .with_options(["low", "normal", "high"])
                .optional()
                .with_default(InputValue::Text("normal".to_owned())),
        )
}

fn message_input_spec() -> InputSpec {
    InputSpec::message_button(
        "choice",
        "Proceed?",
        vec![
            MessageButton::new("ok", "OK"),
            MessageButton::new("cancel", "Cancel"),
        ],
    )
    .with_icon(MessageIcon::Question)
    .with_default_button("ok")
}

fn capability_request(kind: WorkflowKind) -> CapabilityRequest {
    match kind {
        WorkflowKind::Vfs => CapabilityRequest::new(
            "vfs",
            CapabilityKind::Vfs(VfsOperation::Read {
                path: "/workspace/input.txt".to_owned(),
            }),
        )
        .with_policy(
            CapabilityPolicy::new()
                .with_allowlist(["/workspace"])
                .with_require_consent(false),
        )
        .with_description("read a sandboxed virtual file"),
        WorkflowKind::Http => CapabilityRequest::new(
            "http",
            CapabilityKind::Http(
                HttpRequestSpec::get("https://example.com/data").with_timeout_ms(1000),
            ),
        )
        .with_policy(
            CapabilityPolicy::new()
                .with_allowlist(["example.com"])
                .with_require_consent(false)
                .with_allow_redirects(true),
        )
        .with_description("host-mediated HTTP GET"),
        WorkflowKind::Environment => CapabilityRequest::new(
            "environment",
            CapabilityKind::EnvironmentLookup {
                name: "TEBURU_MODE".to_owned(),
            },
        )
        .with_policy(
            CapabilityPolicy::new()
                .with_allowlist(["TEBURU_MODE"])
                .with_require_consent(false),
        )
        .with_description("environment variable lookup"),
        WorkflowKind::Clipboard => CapabilityRequest::new(
            "clipboard",
            CapabilityKind::Clipboard(ClipboardOperation::ReadText),
        )
        .with_policy(
            CapabilityPolicy::new()
                .with_allowlist(["clipboard"])
                .with_require_consent(false),
        )
        .with_description("clipboard text read"),
        WorkflowKind::HostObject => CapabilityRequest::new(
            "host_object",
            CapabilityKind::HostObject {
                class: "Scripting.Dictionary".to_owned(),
                arguments: Vec::new(),
            },
        )
        .with_policy(
            CapabilityPolicy::new()
                .with_allowlist(["Scripting.Dictionary"])
                .with_require_consent(false),
        )
        .with_description("host object factory resolution"),
        WorkflowKind::ExternalData => CapabilityRequest::new(
            "external_data",
            CapabilityKind::ExternalData {
                source: "example".to_owned(),
                query: None,
            },
        )
        .with_policy(
            CapabilityPolicy::new()
                .with_allowlist(["example"])
                .with_require_consent(false),
        )
        .with_description("external data request"),
        WorkflowKind::Custom => CapabilityRequest::new(
            "custom",
            CapabilityKind::Custom {
                name: "demo".to_owned(),
                parameters: BTreeMap::new(),
            },
        )
        .with_policy(
            CapabilityPolicy::new()
                .with_allowlist(["demo"])
                .with_require_consent(false),
        )
        .with_description("custom host capability"),
        WorkflowKind::Prompt | WorkflowKind::Form | WorkflowKind::Message => {
            CapabilityRequest::new(
                "unused",
                CapabilityKind::EnvironmentLookup {
                    name: "unused".to_owned(),
                },
            )
        }
    }
}

fn input_to_output(value: &InputValue) -> OutputValue {
    match value {
        InputValue::Empty => OutputValue::Empty,
        InputValue::Number(number) => OutputValue::Number(*number),
        InputValue::Integer(integer) => OutputValue::Integer(*integer),
        InputValue::Bool(flag) => OutputValue::Bool(*flag),
        InputValue::Text(text) => OutputValue::Text(text.clone()),
        InputValue::Date(date) => OutputValue::Date(*date),
        InputValue::DateTime(date, time) => OutputValue::DateTime(*date, *time),
        InputValue::Error(error) => OutputValue::Error(*error),
        InputValue::Matrix(_) | InputValue::Form(_) | InputValue::Blob(_) => {
            OutputValue::Text(format!("<{}>", value.kind_name()))
        }
    }
}

impl Workflow for DemoWorkflow {
    fn step(&mut self, ctx: &mut WorkflowContext<'_>) -> WorkflowStep {
        match self.kind {
            WorkflowKind::Prompt => {
                if self.stage == 0 {
                    self.stage = 1;
                    ctx.emit_message(
                        MessageEvent::info("prompt workflow started").with_title("prompt"),
                    );
                    WorkflowStep::request_input(InputRequest::new(
                        "prompt",
                        InputSpec::prompt("value", "Enter a value")
                            .with_description("webservice prompt automation"),
                    ))
                } else {
                    if ctx.was_declined("prompt") {
                        return WorkflowStep::Failed {
                            code: Some("USER_DECLINED".to_owned()),
                            message: "prompt was declined".to_owned(),
                        };
                    }
                    let value = ctx
                        .input("prompt")
                        .map_or(InputValue::Empty, |response| response.value.clone());
                    ctx.set_output("value", input_to_output(&value));
                    ctx.emit_message(
                        MessageEvent::info("prompt workflow completed").with_title("prompt"),
                    );
                    WorkflowStep::completed()
                }
            }
            WorkflowKind::Form => {
                if self.stage == 0 {
                    self.stage = 1;
                    ctx.emit_message(
                        MessageEvent::info("form workflow started").with_title("form"),
                    );
                    WorkflowStep::request_input(InputRequest::new(
                        "form",
                        InputSpec::form("details", form_spec()),
                    ))
                } else {
                    if ctx.was_declined("form") {
                        return WorkflowStep::Failed {
                            code: Some("USER_DECLINED".to_owned()),
                            message: "form was declined".to_owned(),
                        };
                    }
                    let Some(response) = ctx.input("form") else {
                        return WorkflowStep::failed("missing form response");
                    };
                    let InputValue::Form(fields) = &response.value else {
                        return WorkflowStep::failed("form response is not a structured form");
                    };
                    let name = fields
                        .get("name")
                        .cloned()
                        .unwrap_or_else(|| InputValue::Text(String::new()));
                    let quantity = fields
                        .get("quantity")
                        .cloned()
                        .unwrap_or(InputValue::Integer(1));
                    let priority = fields
                        .get("priority")
                        .cloned()
                        .unwrap_or_else(|| InputValue::Text("normal".to_owned()));
                    ctx.set_output("name", input_to_output(&name));
                    ctx.set_output("quantity", input_to_output(&quantity));
                    ctx.set_output("priority", input_to_output(&priority));
                    ctx.emit_message(
                        MessageEvent::info("form workflow completed").with_title("form"),
                    );
                    WorkflowStep::completed()
                }
            }
            WorkflowKind::Message => {
                if self.stage == 0 {
                    self.stage = 1;
                    ctx.emit_message(
                        MessageEvent::info("message workflow started").with_title("message"),
                    );
                    WorkflowStep::request_input(InputRequest::new("message", message_input_spec()))
                } else {
                    if ctx.was_declined("message") {
                        return WorkflowStep::Failed {
                            code: Some("USER_DECLINED".to_owned()),
                            message: "message choice was declined".to_owned(),
                        };
                    }
                    let choice = match ctx.input("message").map(|response| &response.value) {
                        Some(InputValue::Text(id)) => id.clone(),
                        Some(InputValue::Integer(index)) => {
                            let label = match index {
                                1 => "ok",
                                2 => "cancel",
                                _ => "unknown",
                            };
                            label.to_owned()
                        }
                        _ => "unknown".to_owned(),
                    };
                    ctx.set_output("choice", OutputValue::Text(choice));
                    ctx.emit_message(
                        MessageEvent::info("message workflow completed").with_title("message"),
                    );
                    WorkflowStep::completed()
                }
            }
            other => self.capability_step(ctx, other),
        }
    }
}

impl DemoWorkflow {
    fn capability_step(
        &mut self,
        ctx: &mut WorkflowContext<'_>,
        kind: WorkflowKind,
    ) -> WorkflowStep {
        if self.stage == 0 {
            self.stage = 1;
            return WorkflowStep::request_capability(capability_request(kind));
        }
        let request = capability_request(kind);
        let id = request.id.as_str();
        if ctx.was_declined(id) {
            return WorkflowStep::Failed {
                code: Some("CAP_DECLINED".to_owned()),
                message: "capability request was declined".to_owned(),
            };
        }
        let Some(result) = ctx.capability(id).cloned() else {
            return WorkflowStep::failed("missing capability result");
        };
        match result {
            CapabilityResult::Denied { reason } => WorkflowStep::Failed {
                code: Some("CAP_DENIED".to_owned()),
                message: format!("capability denied: {reason}"),
            },
            CapabilityResult::Failed { message } => WorkflowStep::Failed {
                code: Some("CAP_FAILED".to_owned()),
                message: format!("capability failed: {message}"),
            },
            CapabilityResult::Timeout { message } => WorkflowStep::Failed {
                code: Some("CAP_TIMEOUT".to_owned()),
                message: format!("capability timed out: {message}"),
            },
            result => {
                if !apply_capability_result(kind, &result, ctx) {
                    return WorkflowStep::failed(format!(
                        "capability result kind does not match requested capability {}",
                        kind_label(kind)
                    ));
                }
                ctx.emit_message(
                    MessageEvent::info(format!(
                        "{} capability workflow completed",
                        kind_label(kind)
                    ))
                    .with_title("capability"),
                );
                WorkflowStep::completed()
            }
        }
    }
}

fn kind_label(kind: WorkflowKind) -> &'static str {
    match kind {
        WorkflowKind::Prompt => "prompt",
        WorkflowKind::Form => "form",
        WorkflowKind::Message => "message",
        WorkflowKind::Vfs => "vfs",
        WorkflowKind::Http => "http",
        WorkflowKind::Environment => "environment",
        WorkflowKind::Clipboard => "clipboard",
        WorkflowKind::HostObject => "host_object",
        WorkflowKind::ExternalData => "external_data",
        WorkflowKind::Custom => "custom",
    }
}

fn apply_capability_result(
    kind: WorkflowKind,
    result: &CapabilityResult,
    ctx: &mut WorkflowContext<'_>,
) -> bool {
    match (kind, result) {
        (WorkflowKind::Vfs, CapabilityResult::Vfs(vfs)) => {
            ctx.set_output("vfs_ok", OutputValue::Bool(true));
            match vfs {
                teburu::teburu_runtime::VfsResult::Data(data) => {
                    ctx.set_output(
                        "vfs_data",
                        OutputValue::Text(String::from_utf8_lossy(data).into_owned()),
                    );
                    ctx.set_output("vfs_bytes", OutputValue::Integer(data.len() as i64));
                }
                teburu::teburu_runtime::VfsResult::Exists(exists) => {
                    ctx.set_output("vfs_exists", OutputValue::Bool(*exists));
                }
                teburu::teburu_runtime::VfsResult::Listing(entries) => {
                    ctx.set_output("vfs_listing", OutputValue::Text(entries.join(",")));
                }
                teburu::teburu_runtime::VfsResult::Written { bytes } => {
                    ctx.set_output("vfs_written", OutputValue::Integer(*bytes as i64));
                }
                teburu::teburu_runtime::VfsResult::Created
                | teburu::teburu_runtime::VfsResult::Removed
                | teburu::teburu_runtime::VfsResult::Ok => {}
            }
            true
        }
        (WorkflowKind::Http, CapabilityResult::Http(response)) => {
            ctx.set_output(
                "http_status",
                OutputValue::Integer(i64::from(response.status)),
            );
            ctx.set_output(
                "http_body",
                OutputValue::Text(String::from_utf8_lossy(&response.body).into_owned()),
            );
            if let Some(final_url) = &response.final_url {
                ctx.set_output("http_final_url", OutputValue::Text(final_url.clone()));
            }
            true
        }
        (WorkflowKind::Environment, CapabilityResult::EnvironmentLookup { value }) => {
            ctx.set_output("env_present", OutputValue::Bool(value.is_some()));
            ctx.set_output(
                "env_value",
                OutputValue::Text(value.clone().unwrap_or_else(|| "<none>".to_owned())),
            );
            true
        }
        (WorkflowKind::Clipboard, CapabilityResult::Clipboard { text, bytes }) => {
            ctx.set_output(
                "clipboard_text",
                OutputValue::Text(text.clone().unwrap_or_default()),
            );
            ctx.set_output(
                "clipboard_bytes",
                OutputValue::Integer(bytes.as_ref().map_or(0, |bytes| bytes.len() as i64)),
            );
            true
        }
        (WorkflowKind::HostObject, CapabilityResult::HostObject { handle, properties }) => {
            ctx.set_output("host_handle", OutputValue::Text(handle.clone()));
            let joined = properties
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>()
                .join(";");
            ctx.set_output("host_properties", OutputValue::Text(joined));
            true
        }
        (WorkflowKind::ExternalData, CapabilityResult::ExternalData { payload }) => {
            ctx.set_output(
                "external_payload",
                OutputValue::Text(String::from_utf8_lossy(payload).into_owned()),
            );
            ctx.set_output("external_bytes", OutputValue::Integer(payload.len() as i64));
            true
        }
        (WorkflowKind::Custom, CapabilityResult::Custom { value }) => {
            ctx.set_output("custom_value", input_to_output(value));
            true
        }
        _ => false,
    }
}

/// Registers all demo workflows on a session runtime.
///
/// # Errors
///
/// Returns the first [`RuntimeError`] from workflow registration.
pub(crate) fn register_demo_workflows(runtime: &mut WorkbookRuntime) -> Result<(), RuntimeError> {
    for name in WORKFLOW_NAMES {
        register_by_name(runtime, name)?;
    }
    Ok(())
}
