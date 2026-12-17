//! Typed VBA capability requests, responses, policies, and execution events.
//!
//! Every host-dependent VBA interaction (prompt, message response, VFS, HTTP(S),
//! environment lookup, clipboard, file picker, UserForm, host-object factory,
//! external data) is modelled as a typed request/response pair. The library
//! never performs ambient I/O or renders UI; providers are injected through
//! [`crate::host::HostServices::resolve_capability`] (default deny).
//!
//! The wire schema in `docs/schema/runtime-v1.md` is the cross-crate contract;
//! these domain types mirror its shape in plain Rust (no serde dependency in
//! `teburu-vba`). Conversion to wire DTOs belongs to `teburu-wire`/the facade.

use std::collections::BTreeMap;
use std::fmt;

use crate::host::{PendingRequest, VbaInputRequest, VbaMessage};
use crate::vfs::FileEffect;

/// Maximum URL length accepted for an HTTP capability request.
pub const MAX_HTTP_URL_BYTES: usize = 8192;
/// Maximum number of headers accepted on an HTTP request or response.
pub const MAX_HTTP_HEADERS: usize = 64;
/// Maximum size of a single header line.
pub const MAX_HTTP_HEADER_BYTES: usize = 4096;

/// Policy metadata attached to a capability request.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CapabilityPolicy {
    /// Allowed targets (hostnames/patterns for HTTP, paths for VFS, names for
    /// environment lookups, ProgIDs for host objects). Empty denies all.
    pub allowlist: Vec<String>,
    /// Whether the host must obtain explicit user consent.
    pub require_consent: bool,
    /// Maximum allowed payload size in bytes.
    pub max_bytes: Option<u64>,
    /// Maximum allowed operation time in milliseconds.
    pub timeout_ms: Option<u64>,
    /// Whether redirects are permitted (HTTP).
    pub allow_redirects: bool,
    /// Maximum redirect hops permitted.
    pub max_redirects: u32,
}

impl CapabilityPolicy {
    /// Creates a deny-by-default policy with the given allowlist.
    #[must_use]
    pub fn allow(entries: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            allowlist: entries.into_iter().map(Into::into).collect(),
            ..Self::default()
        }
    }

    /// Sets the byte limit.
    #[must_use]
    pub const fn with_max_bytes(mut self, max_bytes: u64) -> Self {
        self.max_bytes = Some(max_bytes);
        self
    }

    /// Sets the timeout in milliseconds.
    #[must_use]
    pub const fn with_timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.timeout_ms = Some(timeout_ms);
        self
    }

    /// Enables redirects up to `max_redirects`.
    #[must_use]
    pub const fn with_redirects(mut self, max_redirects: u32) -> Self {
        self.allow_redirects = max_redirects > 0;
        self.max_redirects = max_redirects;
        self
    }

    /// Requires host/user consent before execution.
    #[must_use]
    pub const fn requiring_consent(mut self) -> Self {
        self.require_consent = true;
        self
    }
}

/// VFS operation payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VfsOperation {
    /// Read an entire file.
    Read {
        /// Virtual path.
        path: String,
    },
    /// Write/replace a file.
    Write {
        /// Virtual path.
        path: String,
        /// Replacement bytes.
        data: Vec<u8>,
    },
    /// Append to a file.
    Append {
        /// Virtual path.
        path: String,
        /// Appended bytes.
        data: Vec<u8>,
    },
    /// Check existence.
    Exists {
        /// Virtual path.
        path: String,
    },
    /// List a directory.
    List {
        /// Virtual path.
        path: String,
    },
    /// Create a directory.
    CreateDir {
        /// Virtual path.
        path: String,
    },
    /// Remove a file.
    Remove {
        /// Virtual path.
        path: String,
    },
    /// Read metadata.
    Stat {
        /// Virtual path.
        path: String,
    },
    /// Change the current working directory.
    ChDir {
        /// Virtual path.
        path: String,
    },
    /// Query the current working directory.
    CurrentDir,
    /// Update file attributes.
    SetAttributes {
        /// Virtual path.
        path: String,
        /// Read-only, hidden, system and archive bits.
        attributes: u8,
    },
    /// Remove an empty directory.
    RemoveDir {
        /// Virtual path.
        path: String,
    },
}

impl VfsOperation {
    /// Returns the operation name used in diagnostics.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Read { .. } => "read",
            Self::Write { .. } => "write",
            Self::Append { .. } => "append",
            Self::Exists { .. } => "exists",
            Self::List { .. } => "list",
            Self::CreateDir { .. } => "create_dir",
            Self::Remove { .. } => "remove",
            Self::Stat { .. } => "stat",
            Self::ChDir { .. } => "chdir",
            Self::CurrentDir => "curdir",
            Self::SetAttributes { .. } => "set_attributes",
            Self::RemoveDir { .. } => "rmdir",
        }
    }

    /// Returns the target virtual path.
    #[must_use]
    pub fn path(&self) -> &str {
        match self {
            Self::Read { path }
            | Self::Write { path, .. }
            | Self::Append { path, .. }
            | Self::Exists { path }
            | Self::List { path }
            | Self::CreateDir { path }
            | Self::Remove { path }
            | Self::Stat { path }
            | Self::ChDir { path }
            | Self::SetAttributes { path, .. }
            | Self::RemoveDir { path } => path,
            Self::CurrentDir => ".",
        }
    }
}

/// VFS operation result.
#[derive(Debug, Clone, PartialEq)]
pub enum VfsResult {
    /// File contents.
    Data(Vec<u8>),
    /// Existence check result.
    Exists(bool),
    /// Directory listing.
    Listing(Vec<String>),
    /// Bytes written.
    Written(u64),
    /// Operation succeeded.
    Ok,
    /// File metadata.
    Metadata {
        /// File attribute bits.
        attributes: u8,
        /// Whether the path is a directory.
        is_dir: bool,
        /// Size in bytes.
        len: u64,
        /// Deterministic modification time (VBA date serial).
        modified: f64,
    },
    /// Directory path result (`CurDir`).
    Path(String),
}

/// Clipboard operation payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardOperation {
    /// Read text.
    ReadText,
    /// Write text.
    WriteText(String),
    /// Read raw bytes.
    ReadBytes,
    /// Write raw bytes.
    WriteBytes(Vec<u8>),
}

/// Clipboard result.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClipboardData {
    /// Text content, if any.
    pub text: Option<String>,
    /// Binary content, if any.
    pub bytes: Option<Vec<u8>>,
}

/// Deterministic host-control operation (`DoEvents`, `Beep`, `Wait`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HostControlOperation {
    /// Yield control to the host event loop (`DoEvents`).
    DoEvents,
    /// Request a host-acknowledged beep (`Beep`); no audio is produced by the library.
    Beep,
    /// Request a bounded wait for `milliseconds` (`Wait`); hosts decide how the
    /// deterministic wait is resolved (immediate, suspended, or denied).
    Wait {
        /// Requested wait in milliseconds.
        milliseconds: u64,
    },
}

impl HostControlOperation {
    /// Returns the stable operation name used in diagnostics/events.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::DoEvents => "doevents",
            Self::Beep => "beep",
            Self::Wait { .. } => "wait",
        }
    }

    /// Returns the requested wait in milliseconds (0 for non-wait controls).
    #[must_use]
    pub const fn milliseconds(&self) -> u64 {
        match self {
            Self::Wait { milliseconds } => *milliseconds,
            _ => 0,
        }
    }
}

/// File picker mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilePickerMode {
    /// Open existing file(s).
    Open,
    /// Save destination.
    Save,
    /// Choose a folder.
    Folder,
}

/// File picker request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePickerRequest {
    /// Picker mode.
    pub mode: FilePickerMode,
    /// Dialog title.
    pub title: String,
    /// Optional initial directory.
    pub initial_dir: Option<String>,
    /// Allowed media types/extensions (empty = any).
    pub media_types: Vec<String>,
    /// Whether multiple selection is allowed.
    pub multi_select: bool,
    /// Maximum selected bytes.
    pub max_bytes: Option<u64>,
}

/// HTTP request specification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    /// Uppercase HTTP method (`GET`, `POST`, `PUT`, `DELETE`, `PATCH`, `HEAD`).
    pub method: String,
    /// Absolute `http://` or `https://` URL.
    pub url: String,
    /// Request headers (header names are case-insensitive; stored as given).
    pub headers: BTreeMap<String, String>,
    /// Optional request body.
    pub body: Option<Vec<u8>>,
    /// Optional per-request timeout in milliseconds.
    pub timeout_ms: Option<u64>,
    /// Whether redirects may be followed for this request.
    pub follow_redirects: bool,
}

impl HttpRequest {
    /// Creates a `GET` request.
    #[must_use]
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            method: "GET".to_string(),
            url: url.into(),
            headers: BTreeMap::new(),
            body: None,
            timeout_ms: None,
            follow_redirects: false,
        }
    }

    /// Creates a `POST` request with a body.
    #[must_use]
    pub fn post(url: impl Into<String>, body: impl Into<Vec<u8>>) -> Self {
        Self {
            method: "POST".to_string(),
            url: url.into(),
            headers: BTreeMap::new(),
            body: Some(body.into()),
            timeout_ms: None,
            follow_redirects: false,
        }
    }
}

/// HTTP response specification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    /// HTTP status code.
    pub status: u16,
    /// Response headers.
    pub headers: BTreeMap<String, String>,
    /// Response body bytes.
    pub body: Vec<u8>,
    /// Final URL after redirects, if any.
    pub final_url: Option<String>,
}

/// Host-object factory request.
#[derive(Debug, Clone, PartialEq)]
pub struct HostObjectRequest {
    /// Registered ProgID (for example `Scripting.Dictionary`).
    pub prog_id: String,
    /// Constructor arguments (for example `New` variant).
    pub arguments: Vec<String>,
}

/// Capability request payload.
#[derive(Debug, Clone, PartialEq)]
pub enum CapabilityKind {
    /// Virtual filesystem operation.
    Vfs(VfsOperation),
    /// HTTP(S) request.
    Http(HttpRequest),
    /// Environment variable lookup.
    EnvironmentLookup {
        /// Variable name.
        name: String,
    },
    /// Clipboard operation.
    Clipboard(ClipboardOperation),
    /// Host file picker.
    FilePicker(FilePickerRequest),
    /// UserForm show request (host renders; library never renders).
    FormShow {
        /// Form name.
        name: String,
        /// Structured form specification (JSON-like plain value).
        spec: FormSpec,
    },
    /// Host-object factory request.
    HostObject(HostObjectRequest),
    /// External data source lookup.
    ExternalData {
        /// Source identifier.
        source: String,
        /// Optional query.
        query: Option<String>,
    },
    /// Deterministic host-control request (`DoEvents`, `Beep`, `Wait`).
    HostControl(HostControlOperation),
}

/// Structured form field type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormFieldType {
    /// Free text.
    Text,
    /// Integer number.
    Integer,
    /// Floating-point number.
    Number,
    /// Boolean/checkbox.
    Bool,
    /// Date text.
    Date,
    /// Selection from options.
    Choice,
    /// Multi-line text.
    MultilineText,
}

impl FormFieldType {
    /// Returns the stable identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Integer => "integer",
            Self::Number => "number",
            Self::Bool => "bool",
            Self::Date => "date",
            Self::Choice => "choice",
            Self::MultilineText => "multiline_text",
        }
    }
}

/// Validation constraints for a form field.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FormFieldValidation {
    /// Minimum numeric value.
    pub min: Option<f64>,
    /// Maximum numeric value.
    pub max: Option<f64>,
    /// Minimum text length.
    pub min_length: Option<usize>,
    /// Maximum text length.
    pub max_length: Option<usize>,
    /// Allowed values (case-sensitive) for text/choice fields.
    pub allowed_values: Vec<String>,
    /// Optional regular-expression-free prefix requirement.
    pub required_prefix: Option<String>,
}

/// One field in a structured form spec.
#[derive(Debug, Clone, PartialEq)]
pub struct FormFieldSpec {
    /// Field/control name.
    pub name: String,
    /// Display label/caption.
    pub label: String,
    /// Value type.
    pub value_type: FormFieldType,
    /// Default text value.
    pub default_value: Option<String>,
    /// Whether a value is required.
    pub required: bool,
    /// Validation constraints.
    pub validation: FormFieldValidation,
    /// Choice options.
    pub options: Vec<String>,
    /// Control events subscribed on the form.
    pub events: Vec<String>,
    /// Original control type from the designer.
    pub control_type: String,
}

/// Structured form specification.
#[derive(Debug, Clone, PartialEq)]
pub struct FormSpec {
    /// Form name.
    pub name: String,
    /// Window title/caption.
    pub title: String,
    /// Optional description.
    pub description: String,
    /// Fields in deterministic order.
    pub fields: Vec<FormFieldSpec>,
    /// Submit button label.
    pub submit_label: String,
    /// Cancel button label.
    pub cancel_label: String,
    /// Maximum accepted payload bytes for the submitted response.
    pub max_response_bytes: Option<u64>,
}

impl FormSpec {
    /// Returns a field by name (ASCII case-insensitive).
    #[must_use]
    pub fn field(&self, name: &str) -> Option<&FormFieldSpec> {
        self.fields
            .iter()
            .find(|field| field.name.eq_ignore_ascii_case(name))
    }
}

/// Structured form submission.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FormResponse {
    /// Submitted values keyed by field name.
    pub values: BTreeMap<String, String>,
    /// Whether the user cancelled/closed the form.
    pub cancelled: bool,
}

/// Capability response payload.
#[derive(Debug, Clone, PartialEq)]
pub enum CapabilityResult {
    /// VFS operation result.
    Vfs(VfsResult),
    /// HTTP response.
    Http(HttpResponse),
    /// Environment value (`None` = not found).
    Environment(Option<String>),
    /// Clipboard data.
    Clipboard(ClipboardData),
    /// File picker selection (virtual paths; empty = cancelled).
    FilePicker(Vec<String>),
    /// Form submission.
    Form(FormResponse),
    /// Host object handle/properties.
    HostObject {
        /// Opaque handle identifier.
        handle: String,
        /// Initial properties.
        properties: BTreeMap<String, String>,
    },
    /// External data payload.
    ExternalData(Vec<u8>),
    /// Host acknowledged a deterministic control operation.
    HostControl,
    /// Host denied the capability.
    Denied {
        /// Stable diagnostic code.
        code: String,
        /// Explanation.
        detail: String,
    },
    /// Host failed to resolve the request.
    Failed {
        /// Explanation.
        detail: String,
    },
    /// Host timed out.
    Timeout {
        /// Explanation.
        detail: String,
    },
    /// Request cancelled by the host/user.
    Cancelled,
}

impl CapabilityResult {
    /// Returns whether this result satisfies the request kind.
    #[must_use]
    pub fn matches_kind(&self, kind: &CapabilityKind) -> bool {
        matches!(
            (self, kind),
            (Self::Vfs(_), CapabilityKind::Vfs(_))
                | (Self::Http(_), CapabilityKind::Http(_))
                | (
                    Self::Environment(_),
                    CapabilityKind::EnvironmentLookup { .. }
                )
                | (Self::Clipboard(_), CapabilityKind::Clipboard(_))
                | (Self::FilePicker(_), CapabilityKind::FilePicker(_))
                | (Self::Form(_), CapabilityKind::FormShow { .. })
                | (Self::HostObject { .. }, CapabilityKind::HostObject(_))
                | (Self::ExternalData(_), CapabilityKind::ExternalData { .. })
                | (Self::HostControl, CapabilityKind::HostControl(_))
                | (
                    Self::Denied { .. }
                        | Self::Failed { .. }
                        | Self::Timeout { .. }
                        | Self::Cancelled,
                    _
                )
        )
    }

    /// Returns whether the result is a terminal/error outcome.
    #[must_use]
    pub const fn is_failure(&self) -> bool {
        matches!(
            self,
            Self::Denied { .. } | Self::Failed { .. } | Self::Timeout { .. } | Self::Cancelled
        )
    }
}

/// Typed capability request with policy metadata and correlation id.
#[derive(Debug, Clone, PartialEq)]
pub struct CapabilityRequest {
    /// Stable request id for correlating host responses.
    pub id: String,
    /// Request payload.
    pub kind: CapabilityKind,
    /// Policy metadata.
    pub policy: CapabilityPolicy,
    /// Human-readable description.
    pub description: String,
    /// Optional origin (module/procedure/form).
    pub origin: Option<String>,
}

impl CapabilityRequest {
    /// Creates a capability request.
    #[must_use]
    pub fn new(id: impl Into<String>, kind: CapabilityKind) -> Self {
        Self {
            id: id.into(),
            kind,
            policy: CapabilityPolicy::default(),
            description: String::new(),
            origin: None,
        }
    }

    /// Sets the policy metadata.
    #[must_use]
    pub fn with_policy(mut self, policy: CapabilityPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// Sets the description.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    /// Sets the origin.
    #[must_use]
    pub fn with_origin(mut self, origin: impl Into<String>) -> Self {
        self.origin = Some(origin.into());
        self
    }

    /// Returns a short kind name used in diagnostics.
    #[must_use]
    pub const fn kind_name(&self) -> &'static str {
        match self.kind {
            CapabilityKind::Vfs(_) => "vfs",
            CapabilityKind::Http(_) => "http",
            CapabilityKind::EnvironmentLookup { .. } => "environment_lookup",
            CapabilityKind::Clipboard(_) => "clipboard",
            CapabilityKind::FilePicker(_) => "file_picker",
            CapabilityKind::FormShow { .. } => "form",
            CapabilityKind::HostObject(_) => "host_object",
            CapabilityKind::ExternalData { .. } => "external_data",
            CapabilityKind::HostControl(_) => "host_control",
        }
    }
}

/// Structured execution event emitted by the interpreter/host bridge.
#[derive(Debug, Clone, PartialEq)]
pub enum ExecutionEvent {
    /// `MsgBox` message output (never rendered by the library).
    Message {
        /// Prompt text.
        prompt: String,
        /// Button flags.
        buttons: u32,
        /// Icon/type flags.
        kind: u32,
        /// Title text.
        title: String,
        /// Chosen button value once resolved.
        response: Option<u32>,
    },
    /// `InputBox` prompt request.
    Prompt {
        /// Prompt text.
        prompt: String,
        /// Title text.
        title: String,
        /// Default value.
        default_value: String,
    },
    /// UserForm shown to the host.
    FormShown {
        /// Form name.
        form: String,
        /// Structured spec.
        spec: Box<FormSpec>,
    },
    /// UserForm submitted/cancelled.
    FormResult {
        /// Form name.
        form: String,
        /// Whether cancelled.
        cancelled: bool,
    },
    /// File mutation effect.
    File(FileEffect),
    /// Network request effect.
    Network(NetworkEffect),
    /// Environment lookup effect.
    EnvironmentLookup {
        /// Variable name.
        name: String,
        /// Whether found.
        found: bool,
    },
    /// Clipboard operation effect.
    Clipboard {
        /// Operation name.
        operation: &'static str,
        /// Bytes transferred.
        bytes: usize,
    },
    /// File picker result.
    FilePicker {
        /// Selected virtual paths.
        selected: Vec<String>,
    },
    /// Host object factory instantiation.
    HostObjectCreated {
        /// Registered ProgID.
        prog_id: String,
    },
    /// Deterministic host-control acknowledgement (`DoEvents`, `Beep`, `Wait`).
    HostControl {
        /// Operation name (`doevents`, `beep`, `wait`).
        operation: &'static str,
        /// Requested wait in milliseconds (0 for non-wait controls).
        milliseconds: u64,
    },
    /// Capability policy denial.
    PolicyDenied {
        /// Stable diagnostic code.
        code: String,
        /// Explanation.
        detail: String,
    },
}

/// Network effect reported to the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkEffect {
    /// HTTP method.
    pub method: String,
    /// Request URL.
    pub url: String,
    /// Final URL after redirects.
    pub final_url: Option<String>,
    /// Response status (0 for failures/timeouts).
    pub status: u16,
    /// Request body size in bytes.
    pub request_bytes: u64,
    /// Response body size in bytes.
    pub response_bytes: u64,
    /// Number of redirects followed.
    pub redirects: u32,
}

impl fmt::Display for ExecutionEvent {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Message { prompt, .. } => write!(formatter, "message: {prompt}"),
            Self::Prompt { prompt, .. } => write!(formatter, "prompt: {prompt}"),
            Self::FormShown { form, .. } => write!(formatter, "form shown: {form}"),
            Self::FormResult { form, cancelled } => {
                write!(formatter, "form result: {form} cancelled={cancelled}")
            }
            Self::File(effect) => {
                write!(formatter, "file effect: {:?} {}", effect.kind, effect.path)
            }
            Self::Network(effect) => write!(formatter, "network: {} {}", effect.method, effect.url),
            Self::EnvironmentLookup { name, found } => {
                write!(formatter, "env lookup: {name} found={found}")
            }
            Self::Clipboard { operation, bytes } => {
                write!(formatter, "clipboard: {operation} {bytes} bytes")
            }
            Self::FilePicker { selected } => write!(formatter, "file picker: {selected:?}"),
            Self::HostObjectCreated { prog_id } => write!(formatter, "host object: {prog_id}"),
            Self::HostControl {
                operation,
                milliseconds,
            } => write!(formatter, "host control: {operation} ({milliseconds} ms)"),
            Self::PolicyDenied { code, detail } => write!(formatter, "denied {code}: {detail}"),
        }
    }
}

/// Stable capability denial helper.
#[must_use]
pub fn denied(code: &str, detail: impl Into<String>) -> CapabilityResult {
    CapabilityResult::Denied {
        code: code.to_string(),
        detail: detail.into(),
    }
}

/// Typed pending interaction kind exposed to hosts on suspension.
#[expect(
    clippy::large_enum_variant,
    reason = "variant shapes mirror host/protocol objects; boxing would obscure them"
)]
#[derive(Debug, Clone, PartialEq)]
pub enum PendingInteractionKind {
    /// `InputBox` prompt awaiting a text response.
    Input(VbaInputRequest),
    /// `MsgBox` message awaiting a button response.
    Message(VbaMessage),
    /// A capability request awaiting a typed result.
    Capability(CapabilityRequest),
}

/// A pending interaction the host must resolve to resume execution.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingInteraction {
    /// Stable request id.
    pub id: String,
    /// Typed request payload.
    pub kind: PendingInteractionKind,
    /// Compact summary shared with [`crate::PendingRequest`].
    pub summary: PendingRequest,
}

impl PendingInteraction {
    /// Returns the request kind name.
    #[must_use]
    pub const fn kind_name(&self) -> &'static str {
        match self.kind {
            PendingInteractionKind::Input(_) => "input",
            PendingInteractionKind::Message(_) => "message",
            PendingInteractionKind::Capability(_) => "capability",
        }
    }
}

/// Host-supplied reply used to resume a suspended execution.
#[derive(Debug, Clone, PartialEq)]
pub enum InteractionReply {
    /// Text value for a pending prompt.
    Input(String),
    /// Button value for a pending message.
    Message(u32),
    /// Result for a pending capability request.
    Capability(CapabilityResult),
    /// The user cancelled the prompt/form/message (maps deterministically:
    /// `InputBox` returns `""`, `MsgBox` returns `vbCancel` (2), forms cancel).
    Cancelled,
    /// The capability/request was declined by host policy.
    Denied {
        /// Stable diagnostic code.
        code: String,
        /// Explanation.
        detail: String,
    },
    /// The request timed out (deterministic typed timeout diagnostic).
    Timeout {
        /// Explanation.
        detail: String,
    },
}

impl InteractionReply {
    /// Returns whether the reply is compatible with a pending interaction kind.
    #[must_use]
    pub fn matches_pending(&self, pending: &PendingInteraction) -> bool {
        match (&pending.kind, self) {
            (PendingInteractionKind::Input(_), Self::Input(_))
            | (PendingInteractionKind::Message(_), Self::Message(_))
            | (_, Self::Cancelled | Self::Denied { .. } | Self::Timeout { .. }) => true,
            (PendingInteractionKind::Capability(request), Self::Capability(result)) => {
                result.matches_kind(&request.kind)
            }
            _ => false,
        }
    }
}
