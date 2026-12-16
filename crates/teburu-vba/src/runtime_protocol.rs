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

mod capabilities;
mod inputs;
mod responses;

pub use capabilities::{capability_request_to_runtime, capability_result_from_runtime};
use inputs::{
    convert_form_field_type, field_description, form_default_value, input_box_request,
    msg_box_request,
};
pub use inputs::{
    execution_event_message, form_spec_to_runtime, input_response_to_reply, vba_message_to_event,
};
pub use responses::{
    execution_limits_from_limits, form_field_to_runtime, input_value_to_vba_value,
    report_diagnostics, runtime_error_to_diagnostic, vba_value_to_output,
};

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
