//! Runtime capability policies, requests and results.

use super::{BTreeMap, Deserialize, InputValueDto, Serialize};

/// Wire form of [`teburu_runtime::HttpMethod`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpMethodDto {
    /// `GET`.
    Get,
    /// `POST`.
    Post,
    /// `PUT`.
    Put,
    /// `DELETE`.
    Delete,
    /// `PATCH`.
    Patch,
    /// `HEAD`.
    Head,
}

/// Wire form of a host-mediated HTTP request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpRequestSpecDto {
    /// HTTP method.
    pub method: HttpMethodDto,
    /// Absolute `http://` or `https://` URL.
    pub url: String,
    /// Request headers.
    pub headers: BTreeMap<String, String>,
    /// Optional request body bytes in canonical Base64.
    pub body_base64: Option<String>,
    /// Optional deterministic timeout bound in milliseconds.
    pub timeout_ms: Option<u64>,
    /// Whether redirects may be followed.
    pub follow_redirects: bool,
}

/// Wire form of a VFS operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum VfsOperationDto {
    /// Read file bytes.
    Read {
        /// Normalized sandbox path.
        path: String,
    },
    /// Write file bytes.
    Write {
        /// Normalized sandbox path.
        path: String,
        /// Bytes to write in canonical Base64.
        data_base64: String,
    },
    /// Check existence.
    Exists {
        /// Normalized sandbox path.
        path: String,
    },
    /// List directory.
    List {
        /// Normalized sandbox path.
        path: String,
    },
    /// Create directory.
    CreateDir {
        /// Normalized sandbox path.
        path: String,
    },
    /// Remove file.
    Remove {
        /// Normalized sandbox path.
        path: String,
    },
}

/// Wire form of a clipboard operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ClipboardOperationDto {
    /// Read clipboard text.
    ReadText,
    /// Write clipboard text.
    WriteText {
        /// Text to write.
        text: String,
    },
    /// Read clipboard bytes.
    ReadBytes,
    /// Write clipboard bytes.
    WriteBytes {
        /// Bytes to write in canonical Base64.
        data_base64: String,
    },
}

/// Wire form of [`teburu_runtime::CapabilityKind`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CapabilityKindDto {
    /// Virtual filesystem operation.
    Vfs {
        /// Operation payload.
        operation: VfsOperationDto,
    },
    /// HTTP(S) request.
    Http {
        /// Request payload.
        request: HttpRequestSpecDto,
    },
    /// Environment variable lookup.
    EnvironmentLookup {
        /// Variable name.
        name: String,
    },
    /// Clipboard access.
    Clipboard {
        /// Operation payload.
        operation: ClipboardOperationDto,
    },
    /// Host-object factory resolution.
    HostObject {
        /// Registered factory class/prog-id.
        class: String,
        /// Factory arguments.
        arguments: Vec<InputValueDto>,
    },
    /// External/linked-data request.
    ExternalData {
        /// Source identifier.
        source: String,
        /// Optional query expression.
        query: Option<String>,
    },
    /// Custom capability.
    Custom {
        /// Capability name.
        name: String,
        /// String parameters.
        parameters: BTreeMap<String, String>,
    },
}

/// Wire form of [`teburu_runtime::CapabilityPolicy`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityPolicyDto {
    /// Allowed targets; empty means deny by default.
    pub allowlist: Vec<String>,
    /// Whether consent is required.
    pub require_consent: bool,
    /// Optional response size bound.
    pub max_bytes: Option<u64>,
    /// Optional timeout bound in milliseconds.
    pub timeout_ms: Option<u64>,
    /// Whether HTTP redirects are allowed.
    pub allow_redirects: bool,
}

/// Wire form of [`teburu_runtime::CapabilityRequest`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityRequestDto {
    /// Unique request id.
    pub id: String,
    /// Capability operation/request.
    pub kind: CapabilityKindDto,
    /// Allowlist/consent/limit metadata.
    pub policy: CapabilityPolicyDto,
    /// Human-readable description.
    pub description: String,
    /// Optional origin label.
    pub origin: Option<String>,
}

/// Wire form of a successful VFS result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum VfsResultDto {
    /// File contents in canonical Base64.
    Data {
        /// Raw file bytes in canonical Base64.
        data_base64: String,
    },
    /// Existence check result.
    Exists {
        /// Whether the entry exists.
        exists: bool,
    },
    /// Directory listing entries.
    Listing {
        /// Entry names.
        entries: Vec<String>,
    },
    /// Bytes written.
    Written {
        /// Number of bytes written.
        bytes: u64,
    },
    /// Directory created.
    Created,
    /// File removed.
    Removed,
    /// Operation acknowledged without extra data.
    Ok,
}

/// Wire form of a host HTTP response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpResponseDto {
    /// HTTP status code.
    pub status: u16,
    /// Response headers.
    pub headers: BTreeMap<String, String>,
    /// Response body bytes in canonical Base64.
    pub body_base64: String,
    /// Final URL after redirects, if any.
    pub final_url: Option<String>,
}

/// Wire form of [`teburu_runtime::CapabilityResult`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CapabilityResultDto {
    /// VFS operation result.
    Vfs {
        /// Result payload.
        result: VfsResultDto,
    },
    /// HTTP response.
    Http {
        /// Response payload.
        response: HttpResponseDto,
    },
    /// Environment lookup result.
    EnvironmentLookup {
        /// Variable value, if present.
        value: Option<String>,
    },
    /// Clipboard result.
    Clipboard {
        /// Clipboard text payload, if any.
        text: Option<String>,
        /// Clipboard binary payload in canonical Base64, if any.
        bytes_base64: Option<String>,
    },
    /// Host-object resolution result.
    HostObject {
        /// Opaque handle id.
        handle: String,
        /// Facade properties.
        properties: BTreeMap<String, String>,
    },
    /// External data payload.
    ExternalData {
        /// Raw payload in canonical Base64.
        payload_base64: String,
    },
    /// Custom capability typed result.
    Custom {
        /// Typed result value.
        value: InputValueDto,
    },
    /// Capability denied.
    Denied {
        /// Denial reason.
        reason: String,
    },
    /// Capability failed.
    Failed {
        /// Failure message.
        message: String,
    },
    /// Capability timed out.
    Timeout {
        /// Timeout message.
        message: String,
    },
}
