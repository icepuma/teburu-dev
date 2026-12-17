//! VBA capability policies, requests and replies.

use super::{BTreeMap, Deserialize, Serialize, VbaFormResponseDto, VbaFormSpecDto};

/// VBA capability policy metadata.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaCapabilityPolicyDto {
    /// Allowed targets (empty denies all).
    pub allowlist: Vec<String>,
    /// Whether explicit consent is required.
    pub require_consent: bool,
    /// Optional maximum payload size.
    pub max_bytes: Option<u64>,
    /// Optional timeout bound.
    pub timeout_ms: Option<u64>,
    /// Whether redirects are allowed.
    pub allow_redirects: bool,
    /// Maximum redirect hops.
    pub max_redirects: u32,
}

/// VBA HTTP request payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaHttpRequestDto {
    /// HTTP method (uppercase).
    pub method: String,
    /// Absolute URL.
    pub url: String,
    /// Request headers.
    pub headers: BTreeMap<String, String>,
    /// Optional request body in canonical Base64.
    pub body_base64: Option<String>,
    /// Optional timeout in milliseconds.
    pub timeout_ms: Option<u64>,
    /// Whether redirects are allowed.
    pub follow_redirects: bool,
}

/// VBA HTTP response payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaHttpResponseDto {
    /// HTTP status code.
    pub status: u16,
    /// Response headers.
    pub headers: BTreeMap<String, String>,
    /// Response body in canonical Base64.
    pub body_base64: String,
    /// Final URL after redirects, if any.
    pub final_url: Option<String>,
}

/// VBA virtual filesystem operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum VbaVfsOperationDto {
    /// Read file bytes.
    Read {
        /// Virtual path.
        path: String,
    },
    /// Write/replace file bytes.
    Write {
        /// Virtual path.
        path: String,
        /// Replacement bytes in canonical Base64.
        data_base64: String,
    },
    /// Append file bytes.
    Append {
        /// Virtual path.
        path: String,
        /// Appended bytes in canonical Base64.
        data_base64: String,
    },
    /// Check existence.
    Exists {
        /// Virtual path.
        path: String,
    },
    /// List directory entries.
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
    /// Read file metadata.
    Stat {
        /// Virtual path.
        path: String,
    },
    /// Change the current directory.
    ChDir {
        /// Virtual path.
        path: String,
    },
    /// Query the current directory.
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

/// VBA virtual filesystem result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum VbaVfsResultDto {
    /// File bytes in canonical Base64.
    Data {
        /// Raw bytes in canonical Base64.
        data_base64: String,
    },
    /// Existence flag.
    Exists {
        /// Whether the entry exists.
        exists: bool,
    },
    /// Directory listing.
    Listing {
        /// Entry names.
        entries: Vec<String>,
    },
    /// Bytes written.
    Written {
        /// Number of bytes written.
        bytes: u64,
    },
    /// Operation succeeded.
    Ok,
    /// File metadata.
    Metadata {
        /// File attribute bits.
        #[serde(default)]
        attributes: u8,
        /// Whether the path is a directory.
        is_dir: bool,
        /// Size in bytes.
        len: u64,
        /// Deterministic modification time as VBA date serial.
        modified: f64,
    },
    /// Directory path result.
    Path {
        /// Current directory path.
        path: String,
    },
}

/// VBA clipboard operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum VbaClipboardOperationDto {
    /// Read text.
    ReadText,
    /// Write text.
    WriteText {
        /// Text to write.
        text: String,
    },
    /// Read bytes.
    ReadBytes,
    /// Write bytes.
    WriteBytes {
        /// Bytes in canonical Base64.
        data_base64: String,
    },
}

/// VBA clipboard payload.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaClipboardDataDto {
    /// Optional text payload.
    pub text: Option<String>,
    /// Optional binary payload in canonical Base64.
    pub bytes_base64: Option<String>,
}

/// VBA host-control operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum VbaHostControlOperationDto {
    /// Yield control to the host loop.
    DoEvents,
    /// Request a host-acknowledged beep.
    Beep,
    /// Request a bounded deterministic wait.
    Wait {
        /// Requested wait in milliseconds.
        milliseconds: u64,
    },
}

/// File picker mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VbaFilePickerModeDto {
    /// Open existing file(s).
    Open,
    /// Save destination.
    Save,
    /// Choose a folder.
    Folder,
}

/// File picker capability request payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaFilePickerRequestDto {
    /// Picker mode.
    pub mode: VbaFilePickerModeDto,
    /// Dialog title.
    pub title: String,
    /// Optional initial directory.
    pub initial_dir: Option<String>,
    /// Allowed media types/extensions.
    pub media_types: Vec<String>,
    /// Whether multiple selection is allowed.
    pub multi_select: bool,
    /// Optional maximum selected bytes.
    pub max_bytes: Option<u64>,
}

/// Host-object factory request payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaHostObjectRequestDto {
    /// Registered ProgID.
    pub prog_id: String,
    /// Constructor arguments as strings.
    pub arguments: Vec<String>,
}

/// VBA capability request kind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum VbaCapabilityKindDto {
    /// Virtual filesystem operation.
    Vfs {
        /// VFS operation payload.
        operation: VbaVfsOperationDto,
    },
    /// HTTP(S) request.
    Http {
        /// HTTP request payload.
        request: VbaHttpRequestDto,
    },
    /// Environment variable lookup.
    EnvironmentLookup {
        /// Variable name.
        name: String,
    },
    /// Clipboard operation.
    Clipboard {
        /// Clipboard operation payload.
        operation: VbaClipboardOperationDto,
    },
    /// File picker request.
    FilePicker {
        /// Picker request payload.
        request: VbaFilePickerRequestDto,
    },
    /// UserForm show request.
    FormShow {
        /// Form name.
        name: String,
        /// Structured form spec.
        spec: VbaFormSpecDto,
    },
    /// Host-object factory request.
    HostObject {
        /// Factory request payload.
        request: VbaHostObjectRequestDto,
    },
    /// External data lookup.
    ExternalData {
        /// Source identifier.
        source: String,
        /// Optional query.
        query: Option<String>,
    },
    /// Deterministic host-control request.
    HostControl {
        /// Host-control operation payload.
        operation: VbaHostControlOperationDto,
    },
}

/// VBA capability request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaCapabilityRequestDto {
    /// Request id.
    pub id: String,
    /// Capability kind/payload.
    pub kind: VbaCapabilityKindDto,
    /// Policy metadata.
    pub policy: VbaCapabilityPolicyDto,
    /// Description.
    pub description: String,
    /// Optional origin.
    pub origin: Option<String>,
}

/// VBA capability result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum VbaCapabilityResultDto {
    /// VFS result.
    Vfs {
        /// VFS result payload.
        result: VbaVfsResultDto,
    },
    /// HTTP response.
    Http {
        /// HTTP response payload.
        response: VbaHttpResponseDto,
    },
    /// Environment lookup result.
    Environment {
        /// Value if present.
        value: Option<String>,
    },
    /// Clipboard result.
    Clipboard {
        /// Clipboard payload.
        data: VbaClipboardDataDto,
    },
    /// File picker selection.
    FilePicker {
        /// Selected virtual paths (empty = cancelled).
        selected: Vec<String>,
    },
    /// Form submission.
    Form {
        /// Form response payload.
        response: VbaFormResponseDto,
    },
    /// Host-object handle.
    HostObject {
        /// Opaque handle id.
        handle: String,
        /// String properties.
        properties: BTreeMap<String, String>,
    },
    /// External data payload in canonical Base64.
    ExternalData {
        /// Raw payload in canonical Base64.
        payload_base64: String,
    },
    /// Host acknowledged a deterministic control.
    HostControl,
    /// Capability denied.
    Denied {
        /// Stable denial code.
        code: String,
        /// Explanation.
        detail: String,
    },
    /// Capability failed.
    Failed {
        /// Explanation.
        detail: String,
    },
    /// Capability timed out.
    Timeout {
        /// Explanation.
        detail: String,
    },
    /// Capability cancelled.
    Cancelled,
}
