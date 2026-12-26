//! Host provider hooks and deterministic mock capabilities.
//!
//! A host can implement [`HostProvider`] to synchronously supply inputs and
//! resolve capabilities while a workflow is running (for example from an
//! in-memory transport or a native UI bridge). Providers never receive ambient
//! filesystem/network access from Teburu; they only answer explicit requests.
//!
//! [`MockHost`] is a deterministic in-memory provider used by tests, offline
//! runs, and conformance checks. It covers VFS mounts, HTTP(S) routes with
//! allowlist/consent checks, error/timeout/redirect/size simulation,
//! environment maps, clipboard text/bytes, host-object factories, external
//! data, custom capabilities, and scripted input responses.

use std::collections::{BTreeMap, BTreeSet};

use teburu_core::date::DateSystem;

use crate::request::{
    CapabilityKind, CapabilityRequest, CapabilityResult, ClipboardOperation, HttpMethod,
    HttpRequestSpec, HttpResponse, InputRequest, InputResponse, VfsOperation, VfsResult,
};
use crate::value::InputValue;

/// Declarative descriptor for a host provider's synchronous coverage,
/// suspend/resume support, limits, and allowlisted capability families.
///
/// Providers are always safe to combine with the runtime's suspend/resume
/// protocol: returning `None` from [`HostProvider::provide_input`] or
/// [`HostProvider::resolve_capability`] suspends the workflow with typed
/// pending requests instead of blocking. Providers never receive ambient
/// filesystem/network access; each explicit request is answered or deferred.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HostProviderDescriptor {
    /// Human-readable provider name.
    pub name: String,
    /// Whether the provider can resolve inputs synchronously.
    pub sync_inputs: bool,
    /// Whether the provider can resolve capabilities synchronously.
    pub sync_capabilities: bool,
    /// Whether unresolved requests suspend and resume through the runtime API.
    pub suspend_resume: bool,
    /// Optional maximum input payload bytes accepted by the provider.
    pub max_input_bytes: Option<u64>,
    /// Optional maximum capability response payload bytes accepted.
    pub max_capability_bytes: Option<u64>,
    /// Capability names/families the provider can resolve (empty = none/unknown).
    pub allowed_capabilities: Vec<String>,
    /// Declared input names the provider recognizes (empty = request-driven).
    pub declared_inputs: Vec<String>,
}

/// Host provider callback interface for inputs and capabilities.
///
/// Methods return `Option`: `None` means the provider cannot resolve the
/// request synchronously, so the runtime suspends with a pending
/// [`crate::InputRequest`]/[`crate::CapabilityRequest`]. Default
/// implementations return `None`.
pub trait HostProvider {
    /// Returns the provider's static capabilities, sync/suspend constraints,
    /// and limits. Defaults to an all-false descriptor.
    fn descriptor(&self) -> HostProviderDescriptor {
        HostProviderDescriptor::default()
    }

    /// Attempts to synchronously provide a response for `request`.
    ///
    /// Returning `None` is the explicit asynchronous/suspend constraint: the
    /// runtime returns `InputRequired` with the request pending and resumes
    /// when the host supplies a validated response.
    fn provide_input(&mut self, request: &InputRequest) -> Option<InputResponse> {
        let _ = request;
        None
    }

    /// Attempts to synchronously resolve `request`.
    ///
    /// Returning `None` suspends with `CapabilityRequired`; policy denials,
    /// transport failures, and deterministic timeouts should be returned as
    /// typed `CapabilityResult::Denied`/`Failed`/`Timeout` values.
    fn resolve_capability(&mut self, request: &CapabilityRequest) -> Option<CapabilityResult> {
        let _ = request;
        None
    }
}

impl HostProvider for () {
    fn provide_input(&mut self, _request: &InputRequest) -> Option<InputResponse> {
        None
    }

    fn resolve_capability(&mut self, _request: &CapabilityRequest) -> Option<CapabilityResult> {
        None
    }
}

/// Scripted HTTP outcome for [`MockHost`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MockHttpOutcome {
    /// Successful HTTP response.
    Response(HttpResponse),
    /// Transport error.
    Error(String),
    /// Deterministic timeout.
    Timeout(String),
    /// Policy/allowlist denial.
    Denied(String),
}

impl From<HttpResponse> for MockHttpOutcome {
    fn from(response: HttpResponse) -> Self {
        Self::Response(response)
    }
}

/// Deterministic in-memory host provider for tests and offline runs.
#[derive(Debug, Clone)]
pub struct MockHost {
    vfs_files: BTreeMap<String, Vec<u8>>,
    vfs_dirs: BTreeSet<String>,
    vfs_roots: Vec<String>,
    vfs_read_only: bool,
    max_vfs_total_bytes: Option<u64>,

    http_routes: BTreeMap<(HttpMethod, String), MockHttpOutcome>,
    http_denied_hosts: BTreeSet<String>,
    enforce_request_allowlist: bool,

    environment: BTreeMap<String, String>,
    clipboard_text: Option<String>,
    clipboard_bytes: Option<Vec<u8>>,
    host_objects: BTreeMap<String, BTreeMap<String, String>>,
    external_data: BTreeMap<String, Vec<u8>>,
    custom_capabilities: BTreeMap<String, InputValue>,
    file_picker_selection: Vec<String>,

    input_responses: BTreeMap<String, InputValue>,

    denied_capabilities: BTreeSet<String>,
    failed_capabilities: BTreeMap<String, String>,
    timed_out_capabilities: BTreeSet<String>,

    capability_log: Vec<String>,
    input_log: Vec<String>,
    http_requests: Vec<HttpRequestSpec>,
}

impl Default for MockHost {
    fn default() -> Self {
        Self::new()
    }
}

impl MockHost {
    /// Creates an empty mock host with secure defaults (request allowlists are
    /// enforced, VFS has no mount roots specified meaning `/` is available).
    #[must_use]
    pub fn new() -> Self {
        Self {
            vfs_files: BTreeMap::new(),
            vfs_dirs: BTreeSet::new(),
            vfs_roots: Vec::new(),
            vfs_read_only: false,
            max_vfs_total_bytes: None,
            http_routes: BTreeMap::new(),
            http_denied_hosts: BTreeSet::new(),
            enforce_request_allowlist: true,
            environment: BTreeMap::new(),
            clipboard_text: None,
            clipboard_bytes: None,
            host_objects: BTreeMap::new(),
            external_data: BTreeMap::new(),
            custom_capabilities: BTreeMap::new(),
            file_picker_selection: Vec::new(),
            input_responses: BTreeMap::new(),
            denied_capabilities: BTreeSet::new(),
            failed_capabilities: BTreeMap::new(),
            timed_out_capabilities: BTreeSet::new(),
            capability_log: Vec::new(),
            input_log: Vec::new(),
            http_requests: Vec::new(),
        }
    }

    /// Adds/overwrites a VFS file (path is normalized and validated).
    #[must_use]
    pub fn with_vfs_file(mut self, path: &str, data: impl Into<Vec<u8>>) -> Self {
        if let Ok(path) = normalize_vfs_path(path) {
            self.vfs_dirs.insert(parent_dir(&path));
            for ancestor in ancestors(&path) {
                self.vfs_dirs.insert(ancestor);
            }
            self.vfs_files.insert(path, data.into());
        }
        self
    }

    /// Adds a VFS directory.
    #[must_use]
    pub fn with_vfs_dir(mut self, path: &str) -> Self {
        if let Ok(path) = normalize_vfs_path(path) {
            for ancestor in ancestors(&path) {
                self.vfs_dirs.insert(ancestor);
            }
            self.vfs_dirs.insert(path);
        }
        self
    }

    /// Restricts VFS access to the given root prefixes (must start with `/`).
    #[must_use]
    pub fn with_vfs_root(mut self, root: &str) -> Self {
        if let Ok(root) = normalize_vfs_path(root) {
            self.vfs_roots.push(root);
        }
        self
    }

    /// Marks the VFS read-only.
    #[must_use]
    pub const fn read_only_vfs(mut self, read_only: bool) -> Self {
        self.vfs_read_only = read_only;
        self
    }

    /// Sets a total VFS byte quota.
    #[must_use]
    pub const fn with_max_vfs_total_bytes(mut self, maximum: u64) -> Self {
        self.max_vfs_total_bytes = Some(maximum);
        self
    }

    /// Registers a deterministic HTTP response for `(method, url)`.
    #[must_use]
    pub fn with_http_response(
        mut self,
        method: HttpMethod,
        url: impl Into<String>,
        response: HttpResponse,
    ) -> Self {
        self.http_routes
            .insert((method, url.into()), MockHttpOutcome::Response(response));
        self
    }

    /// Registers a deterministic HTTP transport error for `(method, url)`.
    #[must_use]
    pub fn with_http_error(
        mut self,
        method: HttpMethod,
        url: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        self.http_routes
            .insert((method, url.into()), MockHttpOutcome::Error(message.into()));
        self
    }

    /// Registers a deterministic HTTP timeout for `(method, url)`.
    #[must_use]
    pub fn with_http_timeout(
        mut self,
        method: HttpMethod,
        url: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        self.http_routes.insert(
            (method, url.into()),
            MockHttpOutcome::Timeout(message.into()),
        );
        self
    }

    /// Registers a policy denial for `(method, url)`.
    #[must_use]
    pub fn with_http_denied(
        mut self,
        method: HttpMethod,
        url: impl Into<String>,
        reason: impl Into<String>,
    ) -> Self {
        self.http_routes
            .insert((method, url.into()), MockHttpOutcome::Denied(reason.into()));
        self
    }

    /// Marks an HTTP host as denied.
    #[must_use]
    pub fn denying_http_host(mut self, host: &str) -> Self {
        self.http_denied_hosts.insert(host.to_lowercase());
        self
    }

    /// Enables/disables enforcement of `CapabilityPolicy::allowlist` for HTTP
    /// requests (enabled by default).
    #[must_use]
    pub const fn enforce_allowlist(mut self, enforce: bool) -> Self {
        self.enforce_request_allowlist = enforce;
        self
    }

    /// Adds an environment variable.
    #[must_use]
    pub fn with_environment(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.environment.insert(name.into(), value.into());
        self
    }

    /// Sets clipboard text.
    #[must_use]
    pub fn with_clipboard_text(mut self, text: impl Into<String>) -> Self {
        self.clipboard_text = Some(text.into());
        self
    }

    /// Sets clipboard binary contents.
    #[must_use]
    pub fn with_clipboard_bytes(mut self, bytes: impl Into<Vec<u8>>) -> Self {
        self.clipboard_bytes = Some(bytes.into());
        self
    }

    /// Registers a host-object factory class and its string properties.
    #[must_use]
    pub fn with_host_object<I, K, V>(mut self, class: impl Into<String>, properties: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        self.host_objects.insert(
            class.into(),
            properties
                .into_iter()
                .map(|(key, value)| (key.into(), value.into()))
                .collect(),
        );
        self
    }

    /// Registers deterministic external data for `source`.
    #[must_use]
    pub fn with_external_data(
        mut self,
        source: impl Into<String>,
        payload: impl Into<Vec<u8>>,
    ) -> Self {
        self.external_data.insert(source.into(), payload.into());
        self
    }

    /// Registers a custom capability result.
    #[must_use]
    pub fn with_custom_capability(mut self, name: impl Into<String>, value: InputValue) -> Self {
        self.custom_capabilities.insert(name.into(), value);
        self
    }

    /// Registers a scripted input response keyed by request id or spec name.
    #[must_use]
    pub fn with_input_response(mut self, key: impl Into<String>, value: InputValue) -> Self {
        self.input_responses.insert(key.into(), value);
        self
    }

    /// Configures deterministic file-picker selections returned for custom
    /// `vba.file_picker` capability requests (paths joined by newlines; empty
    /// means cancelled).
    #[must_use]
    pub fn with_file_picker_selection<I, S>(mut self, selected: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.file_picker_selection = selected.into_iter().map(Into::into).collect();
        self
    }

    /// Denies capabilities with the given capability name (`vfs`, `http`, ...).
    #[must_use]
    pub fn deny_capability(mut self, capability: impl Into<String>) -> Self {
        self.denied_capabilities.insert(capability.into());
        self
    }

    /// Simulates a failure for a capability name.
    #[must_use]
    pub fn fail_capability(
        mut self,
        capability: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        self.failed_capabilities
            .insert(capability.into(), message.into());
        self
    }

    /// Simulates a deterministic timeout for a capability name.
    #[must_use]
    pub fn timeout_capability(mut self, capability: impl Into<String>) -> Self {
        self.timed_out_capabilities.insert(capability.into());
        self
    }

    /// Returns the capability resolution log in call order.
    #[must_use]
    pub fn capability_log(&self) -> &[String] {
        &self.capability_log
    }

    /// Returns the input provider log in call order.
    #[must_use]
    pub fn input_log(&self) -> &[String] {
        &self.input_log
    }

    /// Returns HTTP requests resolved through this host in call order.
    #[must_use]
    pub fn http_requests(&self) -> &[HttpRequestSpec] {
        &self.http_requests
    }

    /// Returns VFS contents (normalized path -> bytes) for assertions.
    #[must_use]
    pub fn vfs_file(&self, path: &str) -> Option<&[u8]> {
        let path = normalize_vfs_path(path).ok()?;
        self.vfs_files.get(&path).map(Vec::as_slice)
    }

    /// Returns clipboard text for assertions.
    #[must_use]
    pub fn clipboard_text(&self) -> Option<&str> {
        self.clipboard_text.as_deref()
    }

    fn capability_denied_reason(&self, name: &str) -> Option<CapabilityResult> {
        if self.denied_capabilities.contains(name) {
            return Some(CapabilityResult::Denied {
                reason: format!("capability '{name}' denied by mock host policy"),
            });
        }
        if let Some(message) = self.failed_capabilities.get(name) {
            return Some(CapabilityResult::Failed {
                message: message.clone(),
            });
        }
        if self.timed_out_capabilities.contains(name) {
            return Some(CapabilityResult::Timeout {
                message: format!("capability '{name}' timed out in mock host"),
            });
        }
        None
    }

    fn path_permitted(&self, path: &str) -> bool {
        if self.vfs_roots.is_empty() {
            return true;
        }
        self.vfs_roots.iter().any(|root| {
            root == "/"
                || path == root
                || path
                    .strip_prefix(root)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
    }

    fn total_vfs_bytes(&self) -> u64 {
        self.vfs_files
            .values()
            .fold(0u64, |total, data| total.saturating_add(data.len() as u64))
    }

    fn resolve_vfs(
        &mut self,
        operation: &VfsOperation,
        policy: &crate::request::CapabilityPolicy,
    ) -> CapabilityResult {
        let path = match normalize_vfs_path(operation.path()) {
            Ok(path) => path,
            Err(reason) => return CapabilityResult::Failed { message: reason },
        };
        let policy_ok = policy.allowlist.is_empty()
            || policy.allowlist.iter().any(|entry| {
                let entry = entry.trim_end_matches('/');
                entry.is_empty()
                    || path == entry
                    || path
                        .strip_prefix(entry)
                        .is_some_and(|rest| rest.starts_with('/'))
            });
        if !policy_ok || !self.path_permitted(&path) {
            return CapabilityResult::Denied {
                reason: format!("VFS path {path:?} is outside configured mount roots/allowlist"),
            };
        }
        match operation {
            VfsOperation::Read { .. } => match self.vfs_files.get(&path) {
                Some(data) => CapabilityResult::Vfs(VfsResult::Data(data.clone())),
                None => CapabilityResult::Failed {
                    message: format!("VFS file {path:?} does not exist"),
                },
            },
            VfsOperation::Write { data, .. } => {
                if self.vfs_read_only {
                    return CapabilityResult::Denied {
                        reason: "VFS is read-only".to_owned(),
                    };
                }
                if let Some(max_bytes) = policy.max_bytes
                    && data.len() as u64 > max_bytes
                {
                    return CapabilityResult::Failed {
                        message: format!(
                            "VFS write payload {} bytes exceeds policy max_bytes ({max_bytes})",
                            data.len()
                        ),
                    };
                }
                let new_total = self
                    .total_vfs_bytes()
                    .saturating_sub(self.vfs_files.get(&path).map_or(0, |old| old.len() as u64))
                    .saturating_add(data.len() as u64);
                if let Some(maximum) = self.max_vfs_total_bytes
                    && new_total > maximum
                {
                    return CapabilityResult::Failed {
                        message: format!("VFS total size {new_total} exceeds quota {maximum}"),
                    };
                }
                for ancestor in ancestors(&path) {
                    self.vfs_dirs.insert(ancestor);
                }
                self.vfs_dirs.insert(parent_dir(&path));
                let bytes = data.len() as u64;
                self.vfs_files.insert(path, data.clone());
                CapabilityResult::Vfs(VfsResult::Written { bytes })
            }
            VfsOperation::Exists { .. } => CapabilityResult::Vfs(VfsResult::Exists(
                self.vfs_files.contains_key(&path) || self.vfs_dirs.contains(&path),
            )),
            VfsOperation::List { .. } => {
                if path != "/" && !self.vfs_dirs.contains(&path) {
                    return CapabilityResult::Failed {
                        message: format!("VFS directory {path:?} does not exist"),
                    };
                }
                let prefix = if path == "/" {
                    "/".to_owned()
                } else {
                    format!("{path}/")
                };
                let mut entries: BTreeSet<String> = BTreeSet::new();
                for file in self.vfs_files.keys() {
                    if let Some(rest) = file.strip_prefix(&prefix) {
                        entries.insert(rest.split('/').next().unwrap_or(rest).to_owned());
                    }
                }
                for dir in &self.vfs_dirs {
                    if let Some(rest) = dir.strip_prefix(&prefix)
                        && !rest.is_empty()
                    {
                        entries.insert(rest.split('/').next().unwrap_or(rest).to_owned());
                    }
                }
                CapabilityResult::Vfs(VfsResult::Listing(entries.into_iter().collect()))
            }
            VfsOperation::CreateDir { .. } => {
                if self.vfs_read_only {
                    return CapabilityResult::Denied {
                        reason: "VFS is read-only".to_owned(),
                    };
                }
                for ancestor in ancestors(&path) {
                    self.vfs_dirs.insert(ancestor);
                }
                self.vfs_dirs.insert(path);
                CapabilityResult::Vfs(VfsResult::Created)
            }
            VfsOperation::Remove { .. } => {
                if self.vfs_read_only {
                    return CapabilityResult::Denied {
                        reason: "VFS is read-only".to_owned(),
                    };
                }
                if self.vfs_files.remove(&path).is_some() {
                    CapabilityResult::Vfs(VfsResult::Removed)
                } else {
                    CapabilityResult::Failed {
                        message: format!("VFS file {path:?} does not exist"),
                    }
                }
            }
        }
    }

    fn resolve_http(
        &mut self,
        request: &HttpRequestSpec,
        policy: &crate::request::CapabilityPolicy,
    ) -> CapabilityResult {
        self.http_requests.push(request.clone());
        let host = request.host().to_lowercase();
        if self.http_denied_hosts.contains(&host) {
            return CapabilityResult::Denied {
                reason: format!("HTTP host {host:?} denied by mock host policy"),
            };
        }
        if self.enforce_request_allowlist && !policy.permits(request.host()) {
            return CapabilityResult::Denied {
                reason: format!("HTTP host {host:?} is not permitted by the capability allowlist"),
            };
        }
        match self.http_routes.get(&(request.method, request.url.clone())) {
            Some(MockHttpOutcome::Response(response)) => {
                if let Some(final_url) = &response.final_url
                    && final_url != &request.url
                {
                    let final_host = match crate::request::validate_http_url(final_url) {
                        Ok(host) => host.to_lowercase(),
                        Err(reason) => {
                            return CapabilityResult::Denied {
                                reason: format!("invalid HTTP redirect final_url: {reason}"),
                            };
                        }
                    };
                    if self.http_denied_hosts.contains(&final_host) {
                        return CapabilityResult::Denied {
                            reason: format!(
                                "HTTP redirect host {final_host:?} denied by mock host policy"
                            ),
                        };
                    }
                    if self.enforce_request_allowlist && !policy.permits(&final_host) {
                        return CapabilityResult::Denied {
                            reason: format!(
                                "HTTP redirect host {final_host:?} is not permitted by the capability allowlist"
                            ),
                        };
                    }
                }
                CapabilityResult::Http(response.clone())
            }
            Some(MockHttpOutcome::Error(message)) => CapabilityResult::Failed {
                message: message.clone(),
            },
            Some(MockHttpOutcome::Timeout(message)) => CapabilityResult::Timeout {
                message: message.clone(),
            },
            Some(MockHttpOutcome::Denied(reason)) => CapabilityResult::Denied {
                reason: reason.clone(),
            },
            None => CapabilityResult::Failed {
                message: format!(
                    "mock HTTP transport has no route for {} {}",
                    request.method, request.url
                ),
            },
        }
    }
}

impl HostProvider for MockHost {
    fn descriptor(&self) -> HostProviderDescriptor {
        HostProviderDescriptor {
            name: "mock-host".to_owned(),
            sync_inputs: true,
            sync_capabilities: true,
            suspend_resume: true,
            max_input_bytes: None,
            max_capability_bytes: None,
            allowed_capabilities: vec![
                "vfs".to_owned(),
                "http".to_owned(),
                "environment".to_owned(),
                "clipboard".to_owned(),
                "host_object".to_owned(),
                "external_data".to_owned(),
                "custom".to_owned(),
            ],
            declared_inputs: self.input_responses.keys().cloned().collect(),
        }
    }

    fn provide_input(&mut self, request: &InputRequest) -> Option<InputResponse> {
        self.input_log.push(request.id.to_string());
        let value = self
            .input_responses
            .get(request.id.as_str())
            .or_else(|| self.input_responses.get(&request.spec.name))
            .cloned()?;
        Some(InputResponse {
            id: request.id.clone(),
            value,
        })
    }

    fn resolve_capability(&mut self, request: &CapabilityRequest) -> Option<CapabilityResult> {
        let capability = request.capability_name();
        self.capability_log.push(format!(
            "{}:{}:{}",
            request.id,
            capability,
            request.kind.request_size_bytes()
        ));
        if let Some(result) = self.capability_denied_reason(&request.capability_name()) {
            return Some(result);
        }
        if let CapabilityKind::Custom { name, .. } = &request.kind
            && let Some(result) = self.capability_denied_reason(name)
        {
            return Some(result);
        }
        let policy_permits =
            |subject: &str| request.policy.allowlist.is_empty() || request.policy.permits(subject);
        let result = match &request.kind {
            CapabilityKind::Vfs(operation) => self.resolve_vfs(operation, &request.policy),
            CapabilityKind::Http(spec) => self.resolve_http(spec, &request.policy),
            CapabilityKind::EnvironmentLookup { name } => {
                if !policy_permits(name) {
                    CapabilityResult::Denied {
                        reason: format!("environment variable {name:?} not in allowlist"),
                    }
                } else {
                    CapabilityResult::EnvironmentLookup {
                        value: self.environment.get(name).cloned(),
                    }
                }
            }
            CapabilityKind::Clipboard(_) if !policy_permits("clipboard") => {
                CapabilityResult::Denied {
                    reason: "clipboard capability not in allowlist".to_owned(),
                }
            }
            CapabilityKind::Clipboard(operation) => match operation {
                ClipboardOperation::ReadText => CapabilityResult::Clipboard {
                    text: self.clipboard_text.clone(),
                    bytes: None,
                },
                ClipboardOperation::WriteText { text } => {
                    self.clipboard_text = Some(text.clone());
                    CapabilityResult::Clipboard {
                        text: Some(text.clone()),
                        bytes: None,
                    }
                }
                ClipboardOperation::ReadBytes => CapabilityResult::Clipboard {
                    text: None,
                    bytes: self.clipboard_bytes.clone(),
                },
                ClipboardOperation::WriteBytes { data } => {
                    self.clipboard_bytes = Some(data.clone());
                    CapabilityResult::Clipboard {
                        text: None,
                        bytes: Some(data.clone()),
                    }
                }
            },
            CapabilityKind::HostObject { class, .. } => {
                if !policy_permits(class) {
                    CapabilityResult::Denied {
                        reason: format!("host object class {class:?} not in allowlist"),
                    }
                } else {
                    match self.host_objects.get(class) {
                        Some(properties) => CapabilityResult::HostObject {
                            handle: format!("obj:{class}"),
                            properties: properties.clone(),
                        },
                        None => CapabilityResult::Denied {
                            reason: format!("host object factory {class:?} is not registered"),
                        },
                    }
                }
            }
            CapabilityKind::ExternalData { source, .. } => {
                if !policy_permits(source) {
                    CapabilityResult::Denied {
                        reason: format!("external data source {source:?} not in allowlist"),
                    }
                } else {
                    match self.external_data.get(source) {
                        Some(payload) => CapabilityResult::ExternalData {
                            payload: payload.clone(),
                        },
                        None => CapabilityResult::Failed {
                            message: format!("no mock external data for source {source:?}"),
                        },
                    }
                }
            }
            CapabilityKind::Custom { name, .. } => {
                if !policy_permits(name) {
                    CapabilityResult::Denied {
                        reason: format!("custom capability {name:?} not in allowlist"),
                    }
                } else if name == "vba.file_picker" {
                    CapabilityResult::Custom {
                        value: InputValue::Text(self.file_picker_selection.join("\n")),
                    }
                } else {
                    match self.custom_capabilities.get(name) {
                        Some(value) => CapabilityResult::Custom {
                            value: value.clone(),
                        },
                        None => CapabilityResult::Failed {
                            message: format!("no mock custom capability result for {name:?}"),
                        },
                    }
                }
            }
        };
        Some(result)
    }
}

/// Deterministic VFS path normalization used by [`MockHost`].
///
/// Paths must be absolute, contain no NUL/control characters, and must not
/// traverse upward (`..`). Empty and `.` segments are collapsed. Returns the
/// normalized absolute path.
///
/// # Errors
///
/// Returns a reason string for invalid or escaping paths.
pub fn normalize_vfs_path(path: &str) -> Result<String, String> {
    if path.is_empty() {
        return Err("VFS path cannot be empty".to_owned());
    }
    if path.chars().any(char::is_control) {
        return Err("VFS path cannot contain control characters".to_owned());
    }
    if !path.starts_with('/') {
        return Err("VFS path must be absolute (start with '/')".to_owned());
    }
    let mut parts: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                return Err("VFS path cannot traverse upward with '..'".to_owned());
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        Ok("/".to_owned())
    } else {
        Ok(format!("/{}", parts.join("/")))
    }
}

fn parent_dir(path: &str) -> String {
    match path.rfind('/') {
        Some(0) | None => "/".to_owned(),
        Some(index) => path[..index].to_owned(),
    }
}

fn ancestors(path: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut current = path;
    while let Some(index) = current.rfind('/') {
        if index == 0 {
            result.push("/".to_owned());
            break;
        }
        current = &current[..index];
        result.push(current.to_owned());
    }
    result
}

/// Convenience helper to validate a scripted input response value against a
/// request spec before feeding it to the runtime (used by tests/tools).
///
/// # Errors
///
/// Returns a typed conversion error when invalid.
pub fn validate_mock_input(
    request: &InputRequest,
    value: &InputValue,
    system: DateSystem,
) -> Result<InputResponse, crate::errors::ConversionError> {
    request.validate_response(value.clone(), system)
}
