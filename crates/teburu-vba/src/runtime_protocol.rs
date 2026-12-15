//! Translation between VBA's host-interaction protocol and the
//! `teburu-runtime` typed request/session protocol.
//!
//! Prompts, `MsgBox` buttons, and UserForms become runtime
//! [`RuntimeInputRequest`]s (with prompt/message-button/form specs); VFS,
//! HTTP(S), environment, clipboard, host-object, external-data, file-picker,
//! and host-control interactions become runtime [`RuntimeCapabilityRequest`]s.
//! Responses convert back into VBA `InteractionReply`/`CapabilityResult`
//! values. Messages become runtime [`RuntimeMessageEvent`]s and VBA errors
//! become structured [`Diagnostic`]s.
//!
//! # Extensions mapped through custom capabilities
//!
//! The runtime-v1 protocol covers the common VFS/HTTP/environment/clipboard/
//! host-object/external-data operations plus structured forms. VBA-only
//! operations that have no direct runtime variant use documented
//! `CapabilityKind::Custom` names:
//!
//! - `vba.vfs.append` (`path`, `data_hex`) -> `Integer` bytes written
//! - `vba.vfs.stat` (`path`) -> `Form { is_dir, len, modified }`
//! - `vba.vfs.chdir` (`path`) / `vba.vfs.rmdir` (`path`) -> `Empty` or `Bool(true)`
//! - `vba.vfs.curdir` -> `Text` current directory
//! - `vba.file_picker` (`mode`, `title`, `multi_select`, `max_bytes`) ->
//!   `Text` selected path(s) separated by `\n` (empty = cancelled)
//! - `vba.host_control` (`operation`, `milliseconds`) -> `Empty`/`Bool(true)`
//!
//! Unknown custom results fail closed with a typed capability failure.

use std::collections::BTreeMap;
use std::fmt;

use teburu_core::date::{CivilDate, CivilTime, DateSystem};
use teburu_core::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticLocation};
use teburu_core::limits::Limits;
use teburu_core::value::ExcelError;
use teburu_runtime::binding::{BindingConstraints, BindingShape, BindingType};
use teburu_runtime::request::{
    CapabilityKind as RuntimeCapabilityKind, CapabilityPolicy as RuntimeCapabilityPolicy,
    CapabilityRequest as RuntimeCapabilityRequest, CapabilityResult as RuntimeCapabilityResult,
    ClipboardOperation as RuntimeClipboardOperation, FormFieldSpec as RuntimeFormFieldSpec,
    FormSpec as RuntimeFormSpec, HttpMethod as RuntimeHttpMethod,
    HttpRequestSpec as RuntimeHttpRequestSpec, InputKind as RuntimeInputKind,
    InputRequest as RuntimeInputRequest, InputResponse as RuntimeInputResponse,
    InputSpec as RuntimeInputSpec, MessageButton as RuntimeMessageButton,
    MessageEvent as RuntimeMessageEvent, MessageIcon as RuntimeMessageIcon,
    VfsOperation as RuntimeVfsOperation, VfsResult as RuntimeVfsResult,
};
use teburu_runtime::value::{InputValue, OutputValue};

use crate::capability::{
    CapabilityKind, CapabilityPolicy, CapabilityRequest, CapabilityResult, ClipboardData,
    ClipboardOperation, FilePickerMode, FormFieldSpec, FormFieldType, FormResponse, FormSpec,
    HostObjectRequest, HttpResponse, InteractionReply, PendingInteraction, PendingInteractionKind,
    VfsOperation, VfsResult,
};
use crate::host::{
    HostReply, HostServices, PendingRequest, RequestKind, VbaInputRequest, VbaMessage,
};
use crate::interpreter::RuntimeError;
use crate::resume::ExecutionReport;
use crate::value::Value;

/// Stable custom capability name for VFS append.
pub const CUSTOM_VFS_APPEND: &str = "vba.vfs.append";
/// Stable custom capability name for VFS metadata/stat.
pub const CUSTOM_VFS_STAT: &str = "vba.vfs.stat";
/// Stable custom capability name for VFS chdir.
pub const CUSTOM_VFS_CHDIR: &str = "vba.vfs.chdir";
/// Stable custom capability name for VFS `CurDir`.
pub const CUSTOM_VFS_CURDIR: &str = "vba.vfs.curdir";
/// Stable custom capability name for VFS rmdir.
pub const CUSTOM_VFS_RMDIR: &str = "vba.vfs.rmdir";
/// Stable custom capability name for file picker requests.
pub const CUSTOM_FILE_PICKER: &str = "vba.file_picker";
/// Stable custom capability name for deterministic host-control requests.
pub const CUSTOM_HOST_CONTROL: &str = "vba.host_control";

/// Protocol translation error.
#[derive(Debug, Clone, PartialEq)]
pub struct VbaProtocolError {
    /// Stable error code.
    pub code: &'static str,
    /// Human-readable explanation.
    pub message: String,
}

impl VbaProtocolError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for VbaProtocolError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for VbaProtocolError {}

/// Runtime protocol representation of one pending VBA interaction.
#[derive(Debug, Clone, PartialEq)]
#[expect(
    clippy::large_enum_variant,
    reason = "variant shapes mirror host/protocol objects; boxing would obscure them"
)]
pub enum RuntimePendingRequest {
    /// Runtime input request (prompt, message button, or form).
    Input(RuntimeInputRequest),
    /// Runtime capability request (VFS/HTTP/env/clipboard/etc.).
    Capability(RuntimeCapabilityRequest),
}

impl RuntimePendingRequest {
    /// Returns the stable request id.
    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Self::Input(request) => request.id.as_str(),
            Self::Capability(request) => request.id.as_str(),
        }
    }
}

/// Deterministic host services adapter that defers every input, message, and
/// capability request so the runtime workflow layer can suspend/resume them
/// through the typed protocol. Clock/RNG/locale/code-page values remain
/// deterministic and injected.
#[derive(Debug, Clone, PartialEq)]
pub struct DeferAllHost {
    /// Fixed VBA date serial for `Now`/`Date`/`Time` (`None` = unavailable).
    pub now_serial: Option<f64>,
    /// Fixed seconds since midnight for `Timer` (`None` = unavailable).
    pub timer_seconds: Option<f64>,
    /// Deterministic locale tag.
    pub locale: String,
    /// Deterministic byte-string code page.
    pub code_page: u16,
    /// Deterministic RNG seed.
    pub rng_seed: u64,
}

impl Default for DeferAllHost {
    fn default() -> Self {
        Self {
            now_serial: None,
            timer_seconds: None,
            locale: "en-US".to_string(),
            code_page: 65001,
            rng_seed: 0x9E37_79B9_7F4A_7C15,
        }
    }
}

impl HostServices for DeferAllHost {
    fn now_serial(&mut self) -> Option<f64> {
        self.now_serial
    }

    fn timer_seconds(&mut self) -> Option<f64> {
        self.timer_seconds
    }

    fn locale(&self) -> &str {
        &self.locale
    }

    fn code_page(&self) -> u16 {
        self.code_page
    }

    fn random_seed(&mut self) -> Option<u64> {
        Some(self.rng_seed)
    }

    fn emit_message(&mut self, _message: &VbaMessage) -> bool {
        false
    }

    fn request_input(&mut self, request: &VbaInputRequest) -> HostReply<String> {
        HostReply::Pending(PendingRequest::new(
            "vba-prompt",
            RequestKind::Input,
            request.prompt.clone(),
            "vba inputbox",
        ))
    }

    fn respond_message(&mut self, message: &VbaMessage) -> HostReply<u32> {
        HostReply::Pending(PendingRequest::new(
            "vba-message",
            RequestKind::Message,
            message.prompt.clone(),
            "vba msgbox",
        ))
    }

    fn resolve_capability(&mut self, request: &CapabilityRequest) -> HostReply<CapabilityResult> {
        HostReply::Pending(PendingRequest::new(
            request.id.clone(),
            RequestKind::Capability,
            request.description.clone(),
            format!("{}:{}", request.kind_name(), request.id),
        ))
    }
}

/// Converts a VBA pending interaction to the runtime input/capability protocol.
///
/// # Errors
///
/// Returns [`VbaProtocolError`] for malformed request data (such as an HTTP
/// method outside the runtime protocol's supported set).
pub fn pending_to_runtime_request(
    pending: &PendingInteraction,
    origin: Option<&str>,
) -> Result<RuntimePendingRequest, VbaProtocolError> {
    let origin = origin.map(ToOwned::to_owned);
    match &pending.kind {
        PendingInteractionKind::Input(request) => Ok(RuntimePendingRequest::Input(
            input_box_request(&pending.id, request, origin),
        )),
        PendingInteractionKind::Message(message) => Ok(RuntimePendingRequest::Input(
            msg_box_request(&pending.id, message, origin),
        )),
        PendingInteractionKind::Capability(request) => {
            if let CapabilityKind::FormShow { name, spec } = &request.kind {
                let runtime_spec = form_spec_to_runtime(spec);
                let mut spec_value = RuntimeInputSpec::form(name.clone(), runtime_spec)
                    .with_description(&request.description);
                if let Some(default) = form_default_value(&spec.fields) {
                    spec_value = spec_value.with_default(default);
                }
                let mut req = RuntimeInputRequest::new(pending.id.clone(), spec_value);
                req.origin = origin.or_else(|| request.origin.clone());
                Ok(RuntimePendingRequest::Input(req))
            } else {
                Ok(RuntimePendingRequest::Capability(
                    capability_request_to_runtime(&pending.id, request, origin)?,
                ))
            }
        }
    }
}

fn input_box_request(
    id: &str,
    request: &VbaInputRequest,
    origin: Option<String>,
) -> RuntimeInputRequest {
    let mut spec = if request.title.is_empty() {
        RuntimeInputSpec::prompt("inputbox", request.prompt.clone())
    } else {
        RuntimeInputSpec::prompt_titled("inputbox", request.title.clone(), request.prompt.clone())
    }
    .with_description("VBA InputBox prompt");
    if !request.default_value.is_empty() {
        spec = spec.with_default(InputValue::Text(request.default_value.clone()));
    }
    let mut runtime = RuntimeInputRequest::new(id, spec);
    runtime.origin = origin;
    runtime
}

fn msg_box_buttons(buttons: u32) -> Vec<(u32, RuntimeMessageButton)> {
    let layout = buttons & 0x0F;
    let entries: &[(u32, &str, &str)] = match layout {
        1 => &[(1, "ok", "OK"), (2, "cancel", "Cancel")],
        2 => &[
            (3, "abort", "Abort"),
            (4, "retry", "Retry"),
            (5, "ignore", "Ignore"),
        ],
        3 => &[(6, "yes", "Yes"), (7, "no", "No"), (2, "cancel", "Cancel")],
        4 => &[(6, "yes", "Yes"), (7, "no", "No")],
        5 => &[(4, "retry", "Retry"), (2, "cancel", "Cancel")],
        _ => &[(1, "ok", "OK")],
    };
    entries
        .iter()
        .map(|(number, id, label)| (*number, RuntimeMessageButton::new(*id, *label)))
        .collect()
}

fn msg_box_icon(kind: u32) -> (RuntimeMessageIcon, teburu_core::Severity) {
    match kind & 0xF0 {
        16 => (RuntimeMessageIcon::Error, teburu_core::Severity::Error),
        32 => (RuntimeMessageIcon::Question, teburu_core::Severity::Info),
        48 => (RuntimeMessageIcon::Warning, teburu_core::Severity::Warning),
        64 => (RuntimeMessageIcon::Information, teburu_core::Severity::Info),
        _ => (RuntimeMessageIcon::None, teburu_core::Severity::Info),
    }
}

fn msg_box_default_button(buttons: u32, mapped: &[(u32, RuntimeMessageButton)]) -> Option<String> {
    if mapped.is_empty() {
        return None;
    }
    let desired_index = match (buttons >> 8) & 0x0F {
        1 => 1,
        2 => 2,
        _ => 0,
    };
    Some(mapped.get(desired_index).unwrap_or(&mapped[0]).1.id.clone())
}

fn msg_box_request(id: &str, message: &VbaMessage, origin: Option<String>) -> RuntimeInputRequest {
    let mapped = msg_box_buttons(message.buttons);
    let (icon, _severity) = msg_box_icon(message.kind);
    let buttons: Vec<RuntimeMessageButton> = mapped.iter().map(|(_, b)| b.clone()).collect();
    let default_button = msg_box_default_button(message.buttons, &mapped);
    let mut spec = RuntimeInputSpec::message_button("msgbox", message.prompt.clone(), buttons)
        .with_description("VBA MsgBox button choice");
    if let RuntimeInputKind::MessageButton {
        title,
        icon: icon_slot,
        default_button: default_slot,
        ..
    } = &mut spec.kind
    {
        if !message.title.is_empty() {
            *title = Some(message.title.clone());
        }
        *icon_slot = icon;
        *default_slot = default_button;
    }
    let mut runtime = RuntimeInputRequest::new(id, spec);
    runtime.origin = origin;
    runtime
}

fn msg_box_buttons_for_message(message: &VbaMessage) -> Vec<(u32, RuntimeMessageButton)> {
    msg_box_buttons(message.buttons)
}

/// Converts a VBA `MsgBox` message into a runtime [`RuntimeMessageEvent`] output.
#[must_use]
pub fn vba_message_to_event(message: &VbaMessage) -> RuntimeMessageEvent {
    let mapped = msg_box_buttons(message.buttons);
    let (icon, severity) = msg_box_icon(message.kind);
    let mut event = RuntimeMessageEvent::info(message.prompt.clone())
        .with_icon(icon)
        .with_buttons(mapped.into_iter().map(|(_, button)| button))
        .with_title(if message.title.is_empty() {
            String::new()
        } else {
            message.title.clone()
        })
        .with_render_hint("vba.msgbox");
    event.severity = severity;
    event
}

/// Converts a VBA execution event into a runtime message output when it is a
/// `MsgBox` event.
#[must_use]
pub fn execution_event_message(
    event: &crate::capability::ExecutionEvent,
) -> Option<RuntimeMessageEvent> {
    match event {
        crate::capability::ExecutionEvent::Message {
            prompt,
            buttons,
            kind,
            title,
            ..
        } => Some(vba_message_to_event(&VbaMessage {
            prompt: prompt.clone(),
            buttons: *buttons,
            title: title.clone(),
            kind: *kind,
        })),
        _ => None,
    }
}

fn convert_form_field_type(field: &FormFieldSpec) -> BindingType {
    match field.value_type {
        FormFieldType::Integer => BindingType::Integer,
        FormFieldType::Number => BindingType::Number,
        FormFieldType::Bool => BindingType::Bool,
        FormFieldType::Text
        | FormFieldType::Date
        | FormFieldType::Choice
        | FormFieldType::MultilineText => BindingType::Text,
    }
}

fn field_default_input(field: &FormFieldSpec) -> Option<InputValue> {
    let text = field.default_value.as_deref()?;
    if text.is_empty() {
        return None;
    }
    match field.value_type {
        FormFieldType::Integer => text
            .trim()
            .parse::<i64>()
            .ok()
            .map(InputValue::Integer)
            .or_else(|| Some(InputValue::Text(text.to_string()))),
        FormFieldType::Number => text
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .map(InputValue::Number)
            .or_else(|| Some(InputValue::Text(text.to_string()))),
        FormFieldType::Bool => match text.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => Some(InputValue::Bool(true)),
            "false" | "0" | "no" => Some(InputValue::Bool(false)),
            _ => Some(InputValue::Text(text.to_string())),
        },
        FormFieldType::Text
        | FormFieldType::Date
        | FormFieldType::Choice
        | FormFieldType::MultilineText => Some(InputValue::Text(text.to_string())),
    }
}

/// Converts a VBA form specification into a runtime structured form spec.
#[must_use]
pub fn form_spec_to_runtime(spec: &FormSpec) -> RuntimeFormSpec {
    let fields = spec
        .fields
        .iter()
        .map(|field| {
            let mut constraints = BindingConstraints::default();
            if matches!(
                field.value_type,
                FormFieldType::Integer | FormFieldType::Number
            ) {
                constraints.min = field.validation.min;
                constraints.max = field.validation.max;
            } else {
                constraints.min_length = field.validation.min_length;
                constraints.max_length = field.validation.max_length;
            }
            constraints.allowed_values = field.validation.allowed_values.clone();
            let mut runtime_field = RuntimeFormFieldSpec::new(
                field.name.clone(),
                field.label.clone(),
                convert_form_field_type(field),
            )
            .with_shape(BindingShape::Scalar)
            .with_constraints(constraints)
            .with_description(field_description(field));
            if !field.required {
                runtime_field = runtime_field.optional();
            }
            if let Some(default) = field_default_input(field) {
                runtime_field = runtime_field.with_default(default);
            }
            if !field.options.is_empty() {
                runtime_field = runtime_field.with_options(field.options.clone());
            }
            if field.value_type == FormFieldType::MultilineText {
                runtime_field = runtime_field.multiline();
            }
            runtime_field
        })
        .collect();
    let mut runtime = RuntimeFormSpec::new(spec.title.clone())
        .with_description(spec.description.clone())
        .with_labels(spec.submit_label.clone(), spec.cancel_label.clone());
    runtime.fields = fields;
    runtime
}

fn field_description(field: &FormFieldSpec) -> String {
    let mut parts = Vec::new();
    if !field.control_type.is_empty() {
        parts.push(format!("control={}", field.control_type));
    }
    if let Some(prefix) = &field.validation.required_prefix {
        parts.push(format!("required_prefix={prefix:?}"));
    }
    if !field.events.is_empty() {
        parts.push(format!("events={}", field.events.join(",")));
    }
    parts.join("; ")
}

fn form_default_value(fields: &[FormFieldSpec]) -> Option<InputValue> {
    let mut map = BTreeMap::new();
    for field in fields {
        if let Some(value) = field_default_input(field) {
            map.insert(field.name.clone(), value);
        } else if field.required && field.default_value.as_deref().unwrap_or("").is_empty() {
            // A required field without a default cannot be represented as a
            // valid complete default form value.
            return None;
        }
    }
    Some(InputValue::Form(map))
}

/// Converts a runtime input response back into the VBA interaction reply for
/// `pending`.
///
/// # Errors
///
/// Returns [`VbaProtocolError`] when the value type does not match the pending
/// interaction kind.
pub fn input_response_to_reply(
    pending: &PendingInteraction,
    response: &RuntimeInputResponse,
) -> Result<InteractionReply, VbaProtocolError> {
    match &pending.kind {
        PendingInteractionKind::Input(request) => match &response.value {
            InputValue::Text(text) => Ok(InteractionReply::Input(text.clone())),
            InputValue::Integer(value) => Ok(InteractionReply::Input(value.to_string())),
            InputValue::Number(value) => Ok(InteractionReply::Input(format_number(*value))),
            other => Err(VbaProtocolError::new(
                "vba.protocol.input_type_mismatch",
                format!(
                    "InputBox '{}' requires a text response, found {}",
                    request.prompt,
                    other.kind_name()
                ),
            )),
        },
        PendingInteractionKind::Message(message) => {
            let mapped = msg_box_buttons_for_message(message);
            let button = match &response.value {
                InputValue::Text(id) => mapped
                    .iter()
                    .find(|(_, button)| button.id.eq_ignore_ascii_case(id))
                    .map(|(number, _)| *number)
                    .ok_or_else(|| {
                        VbaProtocolError::new(
                            "vba.protocol.invalid_button",
                            format!("unknown MsgBox button id {id:?}"),
                        )
                    })?,
                InputValue::Integer(index) => {
                    let index = usize::try_from(*index).map_err(|_| {
                        VbaProtocolError::new(
                            "vba.protocol.invalid_button",
                            "button index must be positive",
                        )
                    })?;
                    if index == 0 || index > mapped.len() {
                        return Err(VbaProtocolError::new(
                            "vba.protocol.invalid_button",
                            format!("button index {index} is outside 1..={}", mapped.len()),
                        ));
                    }
                    mapped[index - 1].0
                }
                other => {
                    return Err(VbaProtocolError::new(
                        "vba.protocol.input_type_mismatch",
                        format!(
                            "MsgBox requires a button id or index response, found {}",
                            other.kind_name()
                        ),
                    ));
                }
            };
            Ok(InteractionReply::Message(button))
        }
        PendingInteractionKind::Capability(request) => {
            if let CapabilityKind::FormShow { spec, .. } = &request.kind {
                let form = match &response.value {
                    InputValue::Form(fields) => form_response_from_input(fields, spec)?,
                    other => {
                        return Err(VbaProtocolError::new(
                            "vba.protocol.input_type_mismatch",
                            format!(
                                "UserForm requires a structured form response, found {}",
                                other.kind_name()
                            ),
                        ));
                    }
                };
                return Ok(InteractionReply::Capability(CapabilityResult::Form(form)));
            }
            Ok(InteractionReply::Capability(
                crate::capability::CapabilityResult::Denied {
                    code: "vba.protocol.input_mismatch".to_string(),
                    detail: "input response supplied for capability request".to_string(),
                },
            ))
        }
    }
}

fn format_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

fn input_value_to_form_string(value: &InputValue) -> Result<String, VbaProtocolError> {
    match value {
        InputValue::Empty => Ok(String::new()),
        InputValue::Text(text) => Ok(text.clone()),
        InputValue::Integer(number) => Ok(number.to_string()),
        InputValue::Number(number) if number.is_finite() => Ok(format_number(*number)),
        InputValue::Bool(flag) => Ok(if *flag { "True" } else { "False" }.to_string()),
        InputValue::Date(date) => Ok(format!(
            "{:04}-{:02}-{:02}",
            date.year(),
            date.month(),
            date.day()
        )),
        InputValue::DateTime(date, time) => Ok(format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            date.year(),
            date.month(),
            date.day(),
            time.hour(),
            time.minute(),
            time.second()
        )),
        InputValue::Error(error) => Ok(error.as_str().to_string()),
        other => Err(VbaProtocolError::new(
            "vba.protocol.input_type_mismatch",
            format!("form field cannot be encoded from {}", other.kind_name()),
        )),
    }
}

fn form_response_from_input(
    fields: &BTreeMap<String, InputValue>,
    spec: &FormSpec,
) -> Result<FormResponse, VbaProtocolError> {
    let mut values = BTreeMap::new();
    for field in &spec.fields {
        if let Some(value) = fields.get(&field.name) {
            values.insert(field.name.clone(), input_value_to_form_string(value)?);
        } else if let Some(found) = fields
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(&field.name))
        {
            values.insert(field.name.clone(), input_value_to_form_string(found.1)?);
        }
    }
    for name in fields.keys() {
        if !spec
            .fields
            .iter()
            .any(|field| field.name.eq_ignore_ascii_case(name))
        {
            return Err(VbaProtocolError::new(
                "vba.protocol.invalid_form_response",
                format!("unknown form field {name:?}"),
            ));
        }
    }
    Ok(FormResponse {
        values,
        cancelled: false,
    })
}

fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn custom_request(
    id: &str,
    request: &CapabilityRequest,
    name: &str,
    parameters: BTreeMap<String, String>,
    origin: Option<String>,
) -> RuntimeCapabilityRequest {
    let policy = runtime_policy(&request.policy);
    let mut runtime = RuntimeCapabilityRequest::new(
        id.to_string(),
        RuntimeCapabilityKind::Custom {
            name: name.to_string(),
            parameters,
        },
    )
    .with_policy(policy)
    .with_description(request.description.clone());
    runtime.origin = origin.or_else(|| request.origin.clone());
    runtime
}

fn runtime_vfs_path(path: &str) -> String {
    let replaced = path.replace('\\', "/");
    let leading_slash = replaced.starts_with('/');
    let joined = replaced
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect::<Vec<_>>()
        .join("/");
    if leading_slash && !joined.is_empty() {
        format!("/{joined}")
    } else {
        joined
    }
}

fn runtime_policy(policy: &CapabilityPolicy) -> RuntimeCapabilityPolicy {
    RuntimeCapabilityPolicy {
        allowlist: policy.allowlist.clone(),
        require_consent: policy.require_consent,
        max_bytes: policy.max_bytes,
        timeout_ms: policy.timeout_ms,
        allow_redirects: policy.allow_redirects,
    }
}

fn http_method_to_runtime(method: &str) -> Result<RuntimeHttpMethod, VbaProtocolError> {
    match method.trim().to_ascii_uppercase().as_str() {
        "GET" => Ok(RuntimeHttpMethod::Get),
        "POST" => Ok(RuntimeHttpMethod::Post),
        "PUT" => Ok(RuntimeHttpMethod::Put),
        "DELETE" => Ok(RuntimeHttpMethod::Delete),
        "PATCH" => Ok(RuntimeHttpMethod::Patch),
        "HEAD" => Ok(RuntimeHttpMethod::Head),
        other => Err(VbaProtocolError::new(
            "vba.protocol.unsupported_http_method",
            format!("HTTP method {other:?} is not supported by the runtime protocol"),
        )),
    }
}

/// Converts a VBA capability request to a runtime capability request.
///
/// # Errors
///
/// Returns [`VbaProtocolError`] for HTTP methods outside GET/POST/PUT/DELETE/
/// PATCH/HEAD.
pub fn capability_request_to_runtime(
    id: &str,
    request: &CapabilityRequest,
    origin: Option<String>,
) -> Result<RuntimeCapabilityRequest, VbaProtocolError> {
    let policy = runtime_policy(&request.policy);
    let kind = match &request.kind {
        CapabilityKind::Vfs(operation) => match operation {
            VfsOperation::Read { path } => RuntimeCapabilityKind::Vfs(RuntimeVfsOperation::Read {
                path: runtime_vfs_path(path),
            }),
            VfsOperation::Write { path, data } => {
                RuntimeCapabilityKind::Vfs(RuntimeVfsOperation::Write {
                    path: runtime_vfs_path(path),
                    data: data.clone(),
                })
            }
            VfsOperation::Append { path, data } => {
                let mut params = BTreeMap::new();
                params.insert("path".to_string(), runtime_vfs_path(path));
                params.insert("data_hex".to_string(), encode_hex(data));
                return Ok(custom_request(
                    id,
                    request,
                    CUSTOM_VFS_APPEND,
                    params,
                    origin,
                ));
            }
            VfsOperation::Exists { path } => {
                RuntimeCapabilityKind::Vfs(RuntimeVfsOperation::Exists {
                    path: runtime_vfs_path(path),
                })
            }
            VfsOperation::List { path } => RuntimeCapabilityKind::Vfs(RuntimeVfsOperation::List {
                path: runtime_vfs_path(path),
            }),
            VfsOperation::CreateDir { path } => {
                RuntimeCapabilityKind::Vfs(RuntimeVfsOperation::CreateDir {
                    path: runtime_vfs_path(path),
                })
            }
            VfsOperation::Remove { path } => {
                RuntimeCapabilityKind::Vfs(RuntimeVfsOperation::Remove {
                    path: runtime_vfs_path(path),
                })
            }
            VfsOperation::Stat { path } => {
                let mut params = BTreeMap::new();
                params.insert("path".to_string(), runtime_vfs_path(path));
                return Ok(custom_request(id, request, CUSTOM_VFS_STAT, params, origin));
            }
            VfsOperation::ChDir { path } => {
                let mut params = BTreeMap::new();
                params.insert("path".to_string(), runtime_vfs_path(path));
                return Ok(custom_request(
                    id,
                    request,
                    CUSTOM_VFS_CHDIR,
                    params,
                    origin,
                ));
            }
            VfsOperation::CurrentDir => {
                return Ok(custom_request(
                    id,
                    request,
                    CUSTOM_VFS_CURDIR,
                    BTreeMap::new(),
                    origin,
                ));
            }
            VfsOperation::RemoveDir { path } => {
                let mut params = BTreeMap::new();
                params.insert("path".to_string(), runtime_vfs_path(path));
                return Ok(custom_request(
                    id,
                    request,
                    CUSTOM_VFS_RMDIR,
                    params,
                    origin,
                ));
            }
        },
        CapabilityKind::Http(http) => {
            let method = http_method_to_runtime(&http.method)?;
            let mut spec = RuntimeHttpRequestSpec::new(method, http.url.clone())
                .with_timeout_ms_opt(http.timeout_ms)
                .with_follow_redirects(http.follow_redirects);
            spec.headers = http.headers.clone();
            spec.body = http.body.clone();
            RuntimeCapabilityKind::Http(spec)
        }
        CapabilityKind::EnvironmentLookup { name } => {
            RuntimeCapabilityKind::EnvironmentLookup { name: name.clone() }
        }
        CapabilityKind::Clipboard(operation) => RuntimeCapabilityKind::Clipboard(match operation {
            ClipboardOperation::ReadText => RuntimeClipboardOperation::ReadText,
            ClipboardOperation::WriteText(text) => {
                RuntimeClipboardOperation::WriteText { text: text.clone() }
            }
            ClipboardOperation::ReadBytes => RuntimeClipboardOperation::ReadBytes,
            ClipboardOperation::WriteBytes(data) => {
                RuntimeClipboardOperation::WriteBytes { data: data.clone() }
            }
        }),
        CapabilityKind::FilePicker(picker) => {
            let mut params = BTreeMap::new();
            params.insert(
                "mode".to_string(),
                match picker.mode {
                    FilePickerMode::Open => "open",
                    FilePickerMode::Save => "save",
                    FilePickerMode::Folder => "folder",
                }
                .to_string(),
            );
            params.insert("title".to_string(), picker.title.clone());
            params.insert(
                "initial_dir".to_string(),
                picker.initial_dir.clone().unwrap_or_default(),
            );
            params.insert("media_types".to_string(), picker.media_types.join(","));
            params.insert("multi_select".to_string(), picker.multi_select.to_string());
            params.insert(
                "max_bytes".to_string(),
                picker
                    .max_bytes
                    .map_or_else(String::new, |value| value.to_string()),
            );
            return Ok(custom_request(
                id,
                request,
                CUSTOM_FILE_PICKER,
                params,
                origin,
            ));
        }
        CapabilityKind::FormShow { .. } => {
            return Err(VbaProtocolError::new(
                "vba.protocol.form_requires_input",
                "UserForm capability requests map to runtime input form requests",
            ));
        }
        CapabilityKind::HostObject(HostObjectRequest { prog_id, arguments }) => {
            RuntimeCapabilityKind::HostObject {
                class: prog_id.clone(),
                arguments: arguments
                    .iter()
                    .map(|argument| InputValue::Text(argument.clone()))
                    .collect(),
            }
        }
        CapabilityKind::ExternalData { source, query } => RuntimeCapabilityKind::ExternalData {
            source: source.clone(),
            query: query.clone(),
        },
        CapabilityKind::HostControl(operation) => {
            let mut params = BTreeMap::new();
            params.insert("operation".to_string(), operation.name().to_string());
            params.insert(
                "milliseconds".to_string(),
                operation.milliseconds().to_string(),
            );
            return Ok(custom_request(
                id,
                request,
                CUSTOM_HOST_CONTROL,
                params,
                origin,
            ));
        }
    };
    let mut runtime = RuntimeCapabilityRequest::new(id.to_string(), kind)
        .with_policy(policy)
        .with_description(request.description.clone());
    runtime.origin = origin.or_else(|| request.origin.clone());
    Ok(runtime)
}

trait HttpBuilderExt {
    fn with_timeout_ms_opt(self, timeout_ms: Option<u64>) -> Self;
}

impl HttpBuilderExt for RuntimeHttpRequestSpec {
    fn with_timeout_ms_opt(mut self, timeout_ms: Option<u64>) -> Self {
        if let Some(timeout_ms) = timeout_ms {
            self = self.with_timeout_ms(timeout_ms);
        }
        self
    }
}

/// Converts a runtime capability result back into the VBA result expected for
/// `request`.
///
/// # Errors
///
/// Returns [`VbaProtocolError`] when the result shape does not match the
/// request kind or custom payload is malformed.
pub fn capability_result_from_runtime(
    request: &CapabilityRequest,
    result: &RuntimeCapabilityResult,
) -> Result<CapabilityResult, VbaProtocolError> {
    match result {
        RuntimeCapabilityResult::Denied { reason } => Ok(CapabilityResult::Denied {
            code: "vba.capability.denied".to_string(),
            detail: reason.clone(),
        }),
        RuntimeCapabilityResult::Failed { message } => Ok(CapabilityResult::Failed {
            detail: message.clone(),
        }),
        RuntimeCapabilityResult::Timeout { message } => Ok(CapabilityResult::Timeout {
            detail: message.clone(),
        }),
        RuntimeCapabilityResult::Custom { value } => decode_custom_result(request, value),
        other => match &request.kind {
            CapabilityKind::Vfs(operation) => match (operation, other) {
                (_, RuntimeCapabilityResult::Vfs(runtime)) => {
                    Ok(CapabilityResult::Vfs(vfs_result_from_runtime(runtime)))
                }
                _ => Err(mismatch("vfs", other)),
            },
            CapabilityKind::Http(_) => match other {
                RuntimeCapabilityResult::Http(response) => {
                    Ok(CapabilityResult::Http(HttpResponse {
                        status: response.status,
                        headers: response.headers.clone(),
                        body: response.body.clone(),
                        final_url: response.final_url.clone(),
                    }))
                }
                _ => Err(mismatch("http", other)),
            },
            CapabilityKind::EnvironmentLookup { .. } => match other {
                RuntimeCapabilityResult::EnvironmentLookup { value } => {
                    Ok(CapabilityResult::Environment(value.clone()))
                }
                _ => Err(mismatch("environment", other)),
            },
            CapabilityKind::Clipboard(_) => match other {
                RuntimeCapabilityResult::Clipboard { text, bytes } => {
                    Ok(CapabilityResult::Clipboard(ClipboardData {
                        text: text.clone(),
                        bytes: bytes.clone(),
                    }))
                }
                _ => Err(mismatch("clipboard", other)),
            },
            CapabilityKind::HostObject(_) => match other {
                RuntimeCapabilityResult::HostObject { handle, properties } => {
                    Ok(CapabilityResult::HostObject {
                        handle: handle.clone(),
                        properties: properties.clone(),
                    })
                }
                _ => Err(mismatch("host_object", other)),
            },
            CapabilityKind::ExternalData { .. } => match other {
                RuntimeCapabilityResult::ExternalData { payload } => {
                    Ok(CapabilityResult::ExternalData(payload.clone()))
                }
                _ => Err(mismatch("external_data", other)),
            },
            CapabilityKind::FormShow { .. } => match other {
                RuntimeCapabilityResult::Denied { .. }
                | RuntimeCapabilityResult::Failed { .. }
                | RuntimeCapabilityResult::Timeout { .. } => unreachable!(),
                _ => Err(mismatch("form", other)),
            },
            CapabilityKind::FilePicker(_) | CapabilityKind::HostControl(_) => {
                Err(mismatch("custom", other))
            }
        },
    }
}

fn mismatch(expected: &str, result: &RuntimeCapabilityResult) -> VbaProtocolError {
    VbaProtocolError::new(
        "vba.protocol.capability_mismatch",
        format!("expected {expected} capability result, got {result:?}"),
    )
}

fn vfs_result_from_runtime(result: &RuntimeVfsResult) -> VfsResult {
    match result {
        RuntimeVfsResult::Data(data) => VfsResult::Data(data.clone()),
        RuntimeVfsResult::Exists(flag) => VfsResult::Exists(*flag),
        RuntimeVfsResult::Listing(entries) => VfsResult::Listing(entries.clone()),
        RuntimeVfsResult::Written { bytes } => VfsResult::Written(*bytes),
        RuntimeVfsResult::Created | RuntimeVfsResult::Removed | RuntimeVfsResult::Ok => {
            VfsResult::Ok
        }
    }
}

fn decode_custom_result(
    request: &CapabilityRequest,
    value: &InputValue,
) -> Result<CapabilityResult, VbaProtocolError> {
    let CapabilityKind::Vfs(operation) = &request.kind else {
        return match &request.kind {
            CapabilityKind::FilePicker(_) => match value {
                InputValue::Text(text) => Ok(CapabilityResult::FilePicker(
                    text.lines()
                        .filter(|line| !line.is_empty())
                        .map(ToOwned::to_owned)
                        .collect(),
                )),
                InputValue::Form(fields) => {
                    let cancelled = match fields.get("cancelled") {
                        Some(InputValue::Bool(flag)) => *flag,
                        _ => false,
                    };
                    if cancelled {
                        return Ok(CapabilityResult::FilePicker(Vec::new()));
                    }
                    let mut selected = Vec::new();
                    if let Some(InputValue::Text(text)) = fields.get("path") {
                        selected.push(text.clone());
                    }
                    if let Some(InputValue::Matrix(matrix)) = fields.get("selected") {
                        for item in matrix.values() {
                            if let InputValue::Text(text) = item {
                                selected.push(text.clone());
                            }
                        }
                    }
                    Ok(CapabilityResult::FilePicker(selected))
                }
                other => Err(VbaProtocolError::new(
                    "vba.protocol.invalid_custom_result",
                    format!(
                        "file picker custom result must be text or form, got {}",
                        other.kind_name()
                    ),
                )),
            },
            CapabilityKind::HostControl(_) => match value {
                InputValue::Empty | InputValue::Bool(true) | InputValue::Text(_) => {
                    Ok(CapabilityResult::HostControl)
                }
                InputValue::Bool(false) => Ok(CapabilityResult::Denied {
                    code: "vba.capability.host_control_denied".to_string(),
                    detail: "host denied deterministic control".to_string(),
                }),
                other => Err(VbaProtocolError::new(
                    "vba.protocol.invalid_custom_result",
                    format!(
                        "host-control custom result has invalid type {}",
                        other.kind_name()
                    ),
                )),
            },
            _ => Err(VbaProtocolError::new(
                "vba.protocol.invalid_custom_result",
                format!(
                    "unexpected custom capability result for {}",
                    request.kind_name()
                ),
            )),
        };
    };
    match operation {
        VfsOperation::Append { .. } => {
            let bytes = match value {
                InputValue::Integer(bytes) => u64::try_from(*bytes).map_err(|_| {
                    VbaProtocolError::new(
                        "vba.protocol.invalid_custom_result",
                        "append byte count cannot be negative",
                    )
                })?,
                InputValue::Number(number) if number.is_finite() && *number >= 0.0 => {
                    *number as u64
                }
                InputValue::Text(text) => text.parse::<u64>().map_err(|_| {
                    VbaProtocolError::new(
                        "vba.protocol.invalid_custom_result",
                        "append byte count is not an unsigned integer",
                    )
                })?,
                other => {
                    return Err(VbaProtocolError::new(
                        "vba.protocol.invalid_custom_result",
                        format!(
                            "append custom result must be a byte count, got {}",
                            other.kind_name()
                        ),
                    ));
                }
            };
            Ok(CapabilityResult::Vfs(VfsResult::Written(bytes)))
        }
        VfsOperation::Stat { .. } => match value {
            InputValue::Form(fields) => {
                let is_dir = matches!(fields.get("is_dir"), Some(InputValue::Bool(true)));
                let len = match fields.get("len") {
                    Some(InputValue::Integer(value)) => u64::try_from(*value).unwrap_or(0),
                    Some(InputValue::Number(value)) if value.is_finite() && *value >= 0.0 => {
                        *value as u64
                    }
                    _ => 0,
                };
                let modified = match fields.get("modified") {
                    Some(InputValue::Number(value)) if value.is_finite() => *value,
                    Some(InputValue::Integer(value)) => *value as f64,
                    _ => 0.0,
                };
                Ok(CapabilityResult::Vfs(VfsResult::Metadata {
                    is_dir,
                    len,
                    modified,
                }))
            }
            other => Err(VbaProtocolError::new(
                "vba.protocol.invalid_custom_result",
                format!(
                    "stat custom result must be a form, got {}",
                    other.kind_name()
                ),
            )),
        },
        VfsOperation::ChDir { .. } | VfsOperation::RemoveDir { .. } => match value {
            InputValue::Empty | InputValue::Bool(true) => Ok(CapabilityResult::Vfs(VfsResult::Ok)),
            InputValue::Bool(false) => Ok(CapabilityResult::Denied {
                code: "vba.vfs.failed".to_string(),
                detail: "VFS operation failed".to_string(),
            }),
            other => Err(VbaProtocolError::new(
                "vba.protocol.invalid_custom_result",
                format!(
                    "VFS directory result must be empty/boolean, got {}",
                    other.kind_name()
                ),
            )),
        },
        VfsOperation::CurrentDir => match value {
            InputValue::Text(path) => Ok(CapabilityResult::Vfs(VfsResult::Path(path.clone()))),
            other => Err(VbaProtocolError::new(
                "vba.protocol.invalid_custom_result",
                format!("curdir result must be text, got {}", other.kind_name()),
            )),
        },
        _ => Err(VbaProtocolError::new(
            "vba.protocol.invalid_custom_result",
            "custom result is not valid for this VFS operation",
        )),
    }
}

/// Converts a runtime [`InputValue`] into a VBA macro argument value.
#[must_use]
pub fn input_value_to_vba_value(value: &InputValue, date_system: DateSystem) -> Value {
    match value {
        InputValue::Empty | InputValue::Form(_) => Value::Empty,
        InputValue::Number(number) => Value::Double(*number),
        InputValue::Integer(integer) => Value::LongLong(*integer),
        InputValue::Bool(flag) => Value::Bool(*flag),
        InputValue::Text(text) => Value::String(text.clone()),
        InputValue::Date(date) => Value::Date(civil_date_to_serial(*date, date_system)),
        InputValue::DateTime(date, time) => {
            Value::Date(civil_datetime_to_serial(*date, *time, date_system))
        }
        InputValue::Error(error) => Value::Error(excel_error_to_cv_err(*error)),
        InputValue::Matrix(matrix) => {
            let rows = i32::try_from(matrix.rows()).unwrap_or(i32::MAX);
            let cols = i32::try_from(matrix.cols()).unwrap_or(i32::MAX);
            let elements = matrix
                .values()
                .iter()
                .map(|value| input_value_to_vba_value(value, date_system))
                .collect();
            let dims = vec![
                crate::value::ArrayDim {
                    lower: 0,
                    upper: rows.saturating_sub(1),
                },
                crate::value::ArrayDim {
                    lower: 0,
                    upper: cols.saturating_sub(1),
                },
            ];
            Value::Array(std::rc::Rc::new(std::cell::RefCell::new(
                crate::value::VbaArray {
                    dims,
                    elements,
                    base_type: crate::value::VbaType::Variant,
                },
            )))
        }
        InputValue::Blob(blob) => Value::String(blob.name.clone()),
    }
}

fn excel_error_to_cv_err(error: ExcelError) -> i32 {
    match error {
        ExcelError::Div0 => 2007,
        ExcelError::Ref => 2023,
        ExcelError::Name => 2029,
        ExcelError::Num => 2036,
        ExcelError::Na => 2042,
        ExcelError::GettingData => 2045,
        _ => 2015,
    }
}

fn civil_date_to_serial(date: CivilDate, _system: DateSystem) -> f64 {
    let days = days_from_civil(date.year(), i64::from(date.month()), i64::from(date.day()));
    // OLE Automation epoch is 1899-12-30.
    let epoch = days_from_civil(1899, 12, 30);
    (days - epoch) as f64
}

fn civil_datetime_to_serial(date: CivilDate, time: CivilTime, system: DateSystem) -> f64 {
    let fraction = (f64::from(time.hour()) * 3600.0
        + f64::from(time.minute()) * 60.0
        + f64::from(time.second())
        + f64::from(time.nanosecond()) / 1_000_000_000.0)
        / 86_400.0;
    civil_date_to_serial(date, system) + fraction
}

fn days_from_civil(year: i32, month: i64, day: i64) -> i64 {
    let year = i64::from(year) - i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let mp = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Converts a VBA result value into a runtime [`OutputValue`].
///
/// Scalar values map directly; arrays become matrices; UDTs/objects use their
/// deterministic `TypeName` text (the full VBA value is preserved by the VBA
/// execution report DTO).
#[must_use]
pub fn vba_value_to_output(value: &Value) -> OutputValue {
    match value {
        Value::Empty | Value::Null | Value::Missing => OutputValue::Empty,
        Value::Bool(flag) => OutputValue::Bool(*flag),
        Value::Byte(number) => OutputValue::Integer(i64::from(*number)),
        Value::Integer(number) => OutputValue::Integer(i64::from(*number)),
        Value::Long(number) => OutputValue::Integer(i64::from(*number)),
        Value::LongLong(number) | Value::LongPtr(number) => OutputValue::Integer(*number),
        Value::Single(number) => {
            if number.is_finite() {
                OutputValue::Number(f64::from(*number))
            } else {
                OutputValue::Error(ExcelError::Num)
            }
        }
        Value::Double(number) => {
            if number.is_finite() {
                OutputValue::Number(*number)
            } else {
                OutputValue::Error(ExcelError::Num)
            }
        }
        Value::Currency(scaled) => OutputValue::Number(*scaled as f64 / 10_000.0),
        Value::Decimal(decimal) => decimal
            .to_plain_string()
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .map_or(
                OutputValue::Text(decimal.to_plain_string()),
                OutputValue::Number,
            ),
        Value::Date(serial) => OutputValue::Number(*serial),
        Value::String(text) => OutputValue::Text(text.clone()),
        Value::Error(number) => OutputValue::Error(cv_err_to_excel_error(*number)),
        Value::Object(object) => OutputValue::Text(
            object
                .as_ref()
                .map_or_else(|| "Nothing".to_string(), super::value::ObjectRef::describe),
        ),
        Value::Udt(udt) => OutputValue::Text(udt.borrow().type_name.clone()),
        Value::Array(array) => {
            let Ok(array) = array.try_borrow() else {
                return OutputValue::Empty;
            };
            let dims = &array.dims;
            let (rows, cols) = match dims.len() {
                0 => return OutputValue::Empty,
                1 => (1usize, dims[0].len()),
                _ => (dims[0].len(), dims[1].len()),
            };
            if rows == 0 || cols == 0 {
                return OutputValue::Empty;
            }
            let mut values = Vec::with_capacity(rows.saturating_mul(cols));
            for index in 0..rows * cols {
                values.push(
                    array
                        .elements
                        .get(index)
                        .map_or(OutputValue::Empty, vba_value_to_output),
                );
            }
            teburu_runtime::value::Matrix::new(rows, cols, values)
                .map_or(OutputValue::Empty, OutputValue::Matrix)
        }
    }
}

fn cv_err_to_excel_error(number: i32) -> ExcelError {
    crate::object_model::vba_error_to_excel(number).unwrap_or(ExcelError::Value)
}

/// Converts a VBA runtime error to a structured core [`Diagnostic`].
#[must_use]
pub fn runtime_error_to_diagnostic(error: &RuntimeError) -> Diagnostic {
    let code = error.code();
    let category = match error {
        RuntimeError::Denied { code, .. } | RuntimeError::Unsupported { code, .. } => {
            if *code == "vba.capability.timeout"
                || code.starts_with("vba.capability")
                || code.starts_with("vba.network")
                || code.starts_with("vba.vfs")
            {
                DiagnosticCategory::Capability
            } else {
                DiagnosticCategory::Vba
            }
        }
        RuntimeError::FuelExhausted { .. }
        | RuntimeError::CallDepthExceeded { .. }
        | RuntimeError::ArrayLimitExceeded { .. }
        | RuntimeError::StringLimitExceeded { .. }
        | RuntimeError::ObjectLimitExceeded { .. } => DiagnosticCategory::Limit,
        RuntimeError::Vba { .. } | RuntimeError::UndefinedName { .. } => DiagnosticCategory::Vba,
        RuntimeError::Suspended(_) => DiagnosticCategory::Runtime,
    };
    let message = match error {
        RuntimeError::Vba {
            number,
            description,
            source,
        } => source.as_ref().map_or_else(
            || format!("VBA runtime error {number}: {description}"),
            |source| format!("VBA runtime error {number} ({source}): {description}"),
        ),
        other => other.to_string(),
    };
    Diagnostic::error(
        code,
        category,
        message,
        DiagnosticLocation::Vba {
            module: None,
            procedure: None,
            line: None,
        },
    )
}

/// Returns structured diagnostics for an execution report (one error for a
/// failed report, empty for completed/suspended reports).
#[must_use]
pub fn report_diagnostics(report: &ExecutionReport) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    if let Some(error) = &report.error {
        diagnostics.push(runtime_error_to_diagnostic(error));
    }
    diagnostics
}

/// Converts a VBA form field type/constraint into runtime form fields.
#[must_use]
pub fn form_field_to_runtime(field: &FormFieldSpec) -> RuntimeFormFieldSpec {
    RuntimeFormFieldSpec::new(
        field.name.clone(),
        field.label.clone(),
        convert_form_field_type(field),
    )
    .with_description(field_description(field))
}

/// Returns the runtime limits converted to VBA execution limits.
#[must_use]
pub fn execution_limits_from_limits(limits: &Limits) -> crate::interpreter::ExecutionLimits {
    crate::interpreter::ExecutionLimits::from(limits)
}
