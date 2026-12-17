//! Deterministic sandbox host implementing VFS, network, environment,
//! clipboard, picker, form, and host-object capability providers.
//!
//! [`SandboxHost`] is a ready-made [`HostServices`] implementation for tests,
//! offline runs, and embedders that want built-in in-memory capabilities.
//! Native adapters can implement [`HostServices::resolve_capability`] directly
//! for host-backed routing (for example to a workspace-scoped filesystem or a
//! browser fetch API) while using the same typed request/response contract.

use std::collections::{BTreeMap, VecDeque};

use crate::capability::{
    CapabilityKind, CapabilityRequest, CapabilityResult, ClipboardData, ClipboardOperation,
    FilePickerMode, FormResponse, HttpResponse, VfsOperation, VfsResult,
};
use crate::environment::{ClipboardLimits, ClipboardStore, EnvironmentMap};
use crate::host::{
    HostReply, HostServices, PendingRequest, RequestKind, VbaInputRequest, VbaMessage,
};
use crate::network::{MockTransport, NetworkError, NetworkPolicy, NetworkRuntime};
use crate::vfs::{VfsError, VirtualFileSystem};

fn vfs_result_from_result(
    result: Result<VfsResult, VfsError>,
    request_id: &str,
) -> HostReply<CapabilityResult> {
    match result {
        Ok(value) => HostReply::Ready(CapabilityResult::Vfs(value)),
        Err(error) => HostReply::Denied {
            code: error.code().to_string(),
            detail: format!("{error} (request {request_id})"),
        },
    }
}

/// Deterministic host with sandboxed capability providers.
#[derive(Debug)]
pub struct SandboxHost {
    /// Virtual filesystem provider.
    pub vfs: VirtualFileSystem,
    /// Optional policy-enforcing network runtime with a deterministic mock
    /// transport.
    pub network: Option<NetworkRuntime<MockTransport>>,
    /// Host-supplied environment map.
    pub environment: EnvironmentMap,
    /// Bounded clipboard provider.
    pub clipboard: ClipboardStore,
    /// Whether file pickers are enabled.
    pub pickers_enabled: bool,
    /// Queued file picker selections (`None` = cancelled).
    pub picker_selections: VecDeque<Vec<String>>,
    /// Whether picker requests suspend until resumed.
    pub defer_pickers: bool,
    /// Queued UserForm submissions.
    pub form_responses: VecDeque<FormResponse>,
    /// Whether form requests without a queued response suspend.
    pub defer_forms: bool,
    /// Whether network capability requests suspend (return `Pending`).
    pub defer_http: bool,
    /// Whether prompt requests with no queued input suspend.
    pub defer_inputs: bool,
    /// Queued `InputBox` responses.
    pub inputs: VecDeque<String>,
    /// Queued `MsgBox` responses.
    pub message_responses: VecDeque<u32>,
    /// Whether messages are accepted with `vbOK` when no response is queued.
    pub accept_messages: bool,
    /// Whether message responses without a queued reply suspend.
    pub defer_messages: bool,
    /// Recorded messages.
    pub messages: Vec<VbaMessage>,
    /// Fixed clock serial (VBA date serial).
    pub now_serial: Option<f64>,
    /// Fixed seconds since midnight.
    pub timer_seconds: Option<f64>,
    /// Deterministic locale tag.
    pub locale: String,
    /// Deterministic text code page for `*B` byte functions (default UTF-8).
    pub code_page: u16,
    /// Deterministic RNG seed.
    pub rng_seed: u64,
    /// Host-registered external object capabilities (ProgID -> properties).
    pub external_objects: BTreeMap<String, BTreeMap<String, String>>,
    /// External data sources (source -> payload).
    pub external_data: BTreeMap<String, Vec<u8>>,
    /// Recorded capability requests (including suspended ones).
    pub recorded_requests: Vec<CapabilityRequest>,
}

impl Default for SandboxHost {
    fn default() -> Self {
        Self::new()
    }
}

impl SandboxHost {
    /// Creates a deny-by-default sandbox host (empty VFS with no mounts,
    /// disabled environment, empty clipboard, no network runtime, no external
    /// objects).
    #[must_use]
    pub fn new() -> Self {
        Self {
            vfs: VirtualFileSystem::new(),
            network: None,
            environment: EnvironmentMap::disabled(),
            clipboard: ClipboardStore::new(),
            pickers_enabled: false,
            picker_selections: VecDeque::new(),
            defer_pickers: false,
            form_responses: VecDeque::new(),
            defer_forms: false,
            defer_http: false,
            defer_inputs: false,
            inputs: VecDeque::new(),
            message_responses: VecDeque::new(),
            accept_messages: false,
            defer_messages: false,
            messages: Vec::new(),
            now_serial: None,
            timer_seconds: None,
            locale: "en-US".to_string(),
            code_page: 65001,
            rng_seed: 0x9E37_79B9_7F4A_7C15,
            external_objects: BTreeMap::new(),
            external_data: BTreeMap::new(),
            recorded_requests: Vec::new(),
        }
    }

    /// Creates a host with a writable in-memory VFS mount named `sandbox`.
    #[must_use]
    pub fn with_default_vfs(mut self) -> Self {
        self.vfs = VirtualFileSystem::sandbox();
        self
    }

    /// Installs a custom VFS.
    #[must_use]
    pub fn with_vfs(mut self, vfs: VirtualFileSystem) -> Self {
        self.vfs = vfs;
        self
    }

    /// Installs a network runtime with the given policy and mock transport.
    #[must_use]
    pub fn with_network(mut self, policy: NetworkPolicy, transport: MockTransport) -> Self {
        self.network = Some(NetworkRuntime::new(policy, transport));
        self
    }

    /// Installs an environment map.
    #[must_use]
    pub fn with_environment(mut self, environment: EnvironmentMap) -> Self {
        self.environment = environment;
        self
    }

    /// Installs clipboard limits.
    #[must_use]
    pub fn with_clipboard_limits(mut self, limits: ClipboardLimits) -> Self {
        self.clipboard = ClipboardStore::with_limits(limits);
        self
    }

    /// Enables pickers and queues a selection.
    #[must_use]
    pub fn with_picker_selection(mut self, selected: Vec<String>) -> Self {
        self.pickers_enabled = true;
        self.picker_selections.push_back(selected);
        self
    }

    /// Enables forms and queues a submission.
    #[must_use]
    pub fn with_form_response(mut self, response: FormResponse) -> Self {
        self.form_responses.push_back(response);
        self
    }

    /// Sets the deterministic locale tag.
    #[must_use]
    pub fn with_locale(mut self, locale: impl Into<String>) -> Self {
        self.locale = locale.into();
        self
    }

    /// Sets the deterministic byte-string code page.
    #[must_use]
    pub const fn with_code_page(mut self, code_page: u16) -> Self {
        self.code_page = code_page;
        self
    }

    /// Sets the fixed clock.
    #[must_use]
    pub const fn with_clock(mut self, now_serial: f64, timer_seconds: f64) -> Self {
        self.now_serial = Some(now_serial);
        self.timer_seconds = Some(timer_seconds);
        self
    }

    /// Queues an `InputBox` response.
    #[must_use]
    pub fn with_input(mut self, value: impl Into<String>) -> Self {
        self.inputs.push_back(value.into());
        self
    }

    /// Queues a `MsgBox` response.
    #[must_use]
    pub fn with_message_response(mut self, button: u32) -> Self {
        self.message_responses.push_back(button);
        self
    }

    /// Registers an external host object factory capability (allowlist entry).
    #[must_use]
    pub fn with_external_object(
        mut self,
        prog_id: impl Into<String>,
        properties: BTreeMap<String, String>,
    ) -> Self {
        self.external_objects.insert(prog_id.into(), properties);
        self
    }

    fn resolve_vfs(
        &mut self,
        request_id: &str,
        operation: &VfsOperation,
    ) -> HostReply<CapabilityResult> {
        let result = match operation {
            VfsOperation::Read { path } => self.vfs.read(path).map(VfsResult::Data),
            VfsOperation::Write { path, data } => {
                self.vfs.write(path, data, false).map(VfsResult::Written)
            }
            VfsOperation::Append { path, data } => {
                self.vfs.write(path, data, true).map(VfsResult::Written)
            }
            VfsOperation::Exists { path } => self.vfs.exists(path).map(VfsResult::Exists),
            VfsOperation::List { path } => self.vfs.list(path).map(VfsResult::Listing),
            VfsOperation::CreateDir { path } => self.vfs.create_dir(path).map(|()| VfsResult::Ok),
            VfsOperation::Remove { path } => self.vfs.remove_file(path).map(|()| VfsResult::Ok),
            VfsOperation::SetAttributes { path, attributes } => self
                .vfs
                .set_attributes(path, *attributes)
                .map(|()| VfsResult::Ok),
            VfsOperation::Stat { path } => {
                self.vfs.stat(path).map(|metadata| VfsResult::Metadata {
                    attributes: metadata.attributes,
                    is_dir: metadata.is_dir,
                    len: metadata.len,
                    modified: metadata.modified,
                })
            }
            VfsOperation::ChDir { path } => self.vfs.chdir(path).map(|()| VfsResult::Ok),
            VfsOperation::CurrentDir => Ok(VfsResult::Path(self.vfs.current_dir().to_string())),
            VfsOperation::RemoveDir { path } => self.vfs.remove_dir(path).map(|()| VfsResult::Ok),
        };
        vfs_result_from_result(result, request_id)
    }

    fn resolve_http(&mut self, request: &CapabilityRequest) -> HostReply<CapabilityResult> {
        let CapabilityKind::Http(http_request) = &request.kind else {
            return HostReply::Denied {
                code: "vba.capability.reply_mismatch".to_string(),
                detail: "not an HTTP request".to_string(),
            };
        };
        if self.defer_http {
            return HostReply::Pending(PendingRequest::new(
                request.id.clone(),
                RequestKind::Capability,
                format!("HTTP {} {}", http_request.method, http_request.url),
                format!("http:{}", request.id),
            ));
        }
        let Some(runtime) = self.network.as_mut() else {
            return HostReply::Denied {
                code: "vba.network.transport_unavailable".to_string(),
                detail: "no host network transport configured".to_string(),
            };
        };
        match runtime.execute(http_request) {
            Ok(response) => HostReply::Ready(CapabilityResult::Http(HttpResponse {
                status: response.status,
                headers: response.headers,
                body: response.body,
                final_url: response.final_url,
            })),
            Err(NetworkError::Timeout(detail)) => {
                HostReply::Ready(CapabilityResult::Timeout { detail })
            }
            Err(NetworkError::Transport(detail)) => {
                HostReply::Ready(CapabilityResult::Failed { detail })
            }
            Err(error) => HostReply::Denied {
                code: error.code().to_string(),
                detail: error.to_string(),
            },
        }
    }
}

impl HostServices for SandboxHost {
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

    fn emit_message(&mut self, message: &VbaMessage) -> bool {
        self.messages.push(message.clone());
        self.accept_messages
    }

    fn request_input(&mut self, request: &VbaInputRequest) -> HostReply<String> {
        if let Some(value) = self.inputs.pop_front() {
            return HostReply::Ready(value);
        }
        if self.defer_inputs {
            return HostReply::Pending(PendingRequest::new(
                "sandbox-input",
                RequestKind::Input,
                request.prompt.clone(),
                "inputbox",
            ));
        }
        HostReply::Denied {
            code: "vba.capability.input_unavailable".to_string(),
            detail: format!("no queued input for prompt '{}'", request.prompt),
        }
    }

    fn respond_message(&mut self, message: &VbaMessage) -> HostReply<u32> {
        self.messages.push(message.clone());
        if let Some(button) = self.message_responses.pop_front() {
            return HostReply::Ready(button);
        }
        if self.accept_messages {
            return HostReply::Ready(1);
        }
        if self.defer_messages {
            return HostReply::Pending(PendingRequest::new(
                "sandbox-message",
                RequestKind::Message,
                message.prompt.clone(),
                "msgbox",
            ));
        }
        HostReply::Denied {
            code: "vba.capability.message_unavailable".to_string(),
            detail: format!("no message response sink for prompt '{}'", message.prompt),
        }
    }

    fn resolve_capability(&mut self, request: &CapabilityRequest) -> HostReply<CapabilityResult> {
        self.recorded_requests.push(request.clone());
        match &request.kind {
            CapabilityKind::Vfs(operation) => {
                let operation = operation.clone();
                self.resolve_vfs(&request.id, &operation)
            }
            CapabilityKind::Http(_) => self.resolve_http(request),
            CapabilityKind::EnvironmentLookup { name } => {
                if !self.environment.is_enabled() {
                    return HostReply::Denied {
                        code: "vba.capability.environment_unavailable".to_string(),
                        detail: "host environment capability is disabled".to_string(),
                    };
                }
                HostReply::Ready(CapabilityResult::Environment(
                    self.environment.get(name).map(str::to_string),
                ))
            }
            CapabilityKind::Clipboard(operation) => match operation {
                ClipboardOperation::ReadText => {
                    HostReply::Ready(CapabilityResult::Clipboard(ClipboardData {
                        text: self.clipboard.text().map(str::to_string),
                        bytes: None,
                    }))
                }
                ClipboardOperation::ReadBytes => {
                    HostReply::Ready(CapabilityResult::Clipboard(ClipboardData {
                        text: None,
                        bytes: self.clipboard.bytes().map(<[u8]>::to_vec),
                    }))
                }
                ClipboardOperation::WriteText(text) => {
                    match self.clipboard.set_text(text.clone()) {
                        Ok(()) => HostReply::Ready(CapabilityResult::Clipboard(ClipboardData {
                            text: Some(text.clone()),
                            bytes: None,
                        })),
                        Err(detail) => HostReply::Denied {
                            code: "vba.clipboard.limit_exceeded".to_string(),
                            detail,
                        },
                    }
                }
                ClipboardOperation::WriteBytes(bytes) => {
                    match self.clipboard.set_bytes(bytes.clone()) {
                        Ok(()) => HostReply::Ready(CapabilityResult::Clipboard(ClipboardData {
                            text: None,
                            bytes: Some(bytes.clone()),
                        })),
                        Err(detail) => HostReply::Denied {
                            code: "vba.clipboard.limit_exceeded".to_string(),
                            detail,
                        },
                    }
                }
            },
            CapabilityKind::FilePicker(picker) => {
                if !self.pickers_enabled {
                    return HostReply::Denied {
                        code: "vba.capability.picker_unavailable".to_string(),
                        detail: "file picker capability is disabled".to_string(),
                    };
                }
                if self.defer_pickers {
                    return HostReply::Pending(PendingRequest::new(
                        request.id.clone(),
                        RequestKind::Capability,
                        format!("file picker {:?}", picker.mode),
                        format!("file_picker:{}", request.id),
                    ));
                }
                let selection = self.picker_selections.pop_front().unwrap_or_default();
                let selection = if picker.mode == FilePickerMode::Save {
                    selection.into_iter().take(1).collect()
                } else if picker.multi_select {
                    selection.into_iter().take(16).collect()
                } else {
                    selection.into_iter().take(1).collect()
                };
                HostReply::Ready(CapabilityResult::FilePicker(selection))
            }
            CapabilityKind::FormShow { .. } => {
                if self.defer_forms {
                    return HostReply::Pending(PendingRequest::new(
                        request.id.clone(),
                        RequestKind::Capability,
                        request.description.clone(),
                        format!("form:{}", request.id),
                    ));
                }
                match self.form_responses.pop_front() {
                    Some(response) => HostReply::Ready(CapabilityResult::Form(response)),
                    None => HostReply::Denied {
                        code: "vba.capability.form_unavailable".to_string(),
                        detail: "no queued UserForm submission".to_string(),
                    },
                }
            }
            CapabilityKind::HostObject(object_request) => {
                let key = object_request.prog_id.to_ascii_lowercase();
                match self
                    .external_objects
                    .iter()
                    .find(|(prog_id, _)| prog_id.to_ascii_lowercase() == key)
                {
                    Some((_, properties)) => HostReply::Ready(CapabilityResult::HostObject {
                        handle: format!("external:{}", object_request.prog_id),
                        properties: properties.clone(),
                    }),
                    None => HostReply::Denied {
                        code: "vba.sandbox.createobject_blocked".to_string(),
                        detail: format!(
                            "ProgID '{}' is not registered in the host object allowlist",
                            object_request.prog_id
                        ),
                    },
                }
            }
            CapabilityKind::HostControl(_) => HostReply::Ready(CapabilityResult::HostControl),
            CapabilityKind::ExternalData { source, .. } => match self.external_data.get(source) {
                Some(payload) => HostReply::Ready(CapabilityResult::ExternalData(payload.clone())),
                None => HostReply::Denied {
                    code: "vba.capability.external_data_unavailable".to_string(),
                    detail: format!("external data source '{source}' is not registered"),
                },
            },
        }
    }
}
