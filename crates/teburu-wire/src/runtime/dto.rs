//! Versioned wire DTOs for runtime manifests, input/capability protocols,
//! session snapshots, and validation/error-analysis reports.
//!
//! These types are separate from the domain types in `teburu-runtime` and
//! `teburu-core`. Every structural DTO denies unknown fields and rejects
//! unknown enum variants so decoding fails closed on newer or malformed data.
//! Conversions in `convert.rs` are explicit and validated.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use crate::bundle::dto::{DiagnosticDto, DiagnosticLocationDto};

// ---------------------------------------------------------------------------
// Binding manifest
// ---------------------------------------------------------------------------

/// Wire form of [`teburu_runtime::BindingType`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum BindingTypeDto {
    /// Finite number.
    Number,
    /// Integral number.
    Integer,
    /// Boolean.
    Bool,
    /// UTF-8 text.
    Text,
    /// Civil date/date-time value.
    Date,
    /// Any scalar value.
    Any,
    /// Matrix of an inner scalar element type.
    Matrix {
        /// Element type (must be scalar).
        element: Box<Self>,
    },
}

/// Wire form of [`teburu_runtime::BindingShape`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum BindingShapeDto {
    /// Single scalar value.
    Scalar,
    /// Rectangular matrix, optionally fixed in one or both dimensions.
    Matrix {
        /// Required row count, if fixed.
        rows: Option<u32>,
        /// Required column count, if fixed.
        cols: Option<u32>,
    },
}

/// Wire form of [`teburu_runtime::BindingConstraints`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingConstraintsDto {
    /// Minimum numeric/date-serial value.
    pub min: Option<f64>,
    /// Maximum numeric/date-serial value.
    pub max: Option<f64>,
    /// Minimum text length in Unicode scalar values.
    pub min_length: Option<u64>,
    /// Maximum text length in Unicode scalar values.
    pub max_length: Option<u64>,
    /// Allowed exact text values (empty means unconstrained).
    pub allowed_values: Vec<String>,
}

/// Wire form of [`teburu_runtime::OverwritePolicy`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverwritePolicyDto {
    /// Reject inputs targeting formula cells.
    RejectFormulas,
    /// Allow explicit what-if overlays over formula cells.
    AllowFormulaOverwrite,
}

/// Wire form of [`teburu_runtime::TableRegionKind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TableRegionKindDto {
    /// Entire table range.
    All,
    /// Data rows only.
    Data,
    /// Header row only.
    Headers,
    /// Totals row only.
    Totals,
}

/// Wire form of [`teburu_runtime::BindingTarget`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum BindingTargetDto {
    /// Single worksheet cell.
    Cell {
        /// Sheet name.
        sheet: String,
        /// Canonical uppercase A1 address.
        cell: String,
    },
    /// Worksheet range.
    Range {
        /// Sheet name.
        sheet: String,
        /// Canonical `RangeRef` display string.
        range: String,
    },
    /// Workbook- or sheet-scoped defined name.
    DefinedName {
        /// Defined name text.
        name: String,
        /// Optional sheet context for sheet-scoped names.
        sheet: Option<String>,
    },
    /// Table region.
    TableRegion {
        /// Table name.
        table: String,
        /// Region selector.
        region: TableRegionKindDto,
    },
    /// Dynamic-array spill anchor target.
    Spill {
        /// Sheet name.
        sheet: String,
        /// Canonical uppercase A1 anchor address.
        anchor: String,
    },
    /// Workflow argument input target.
    WorkflowArgument {
        /// Workflow name.
        workflow: String,
        /// Parameter name.
        parameter: String,
        /// Optional zero-based position.
        position: Option<u32>,
    },
    /// VBA procedure/macro argument input target.
    ProcedureArgument {
        /// Procedure name.
        procedure: String,
        /// Parameter name.
        parameter: String,
        /// Optional zero-based position.
        position: Option<u32>,
    },
    /// Declared prompt response field target.
    PromptField {
        /// Prompt/input name.
        name: String,
        /// Optional prompt title.
        title: Option<String>,
        /// Optional prompt message.
        message: Option<String>,
    },
    /// Declared structured form field target.
    FormField {
        /// Form name.
        form: String,
        /// Field name.
        field: String,
    },
    /// Declared message-button response target.
    MessageResponse {
        /// Message/input name.
        name: String,
        /// Optional title.
        title: Option<String>,
    },
    /// Declared host-capability/host-provided input target.
    HostInput {
        /// Input name.
        name: String,
        /// Optional capability identifier.
        capability: Option<String>,
    },
    /// Declared file/blob picker input target.
    FileInput {
        /// Input name.
        name: String,
        /// Accepted media types (empty means any).
        media_types: Vec<String>,
        /// Optional maximum blob size.
        max_bytes: Option<u64>,
    },
    /// Workflow return-value output target.
    WorkflowReturn {
        /// Workflow name.
        workflow: String,
    },
    /// VBA procedure/macro return-value output target.
    ProcedureReturn {
        /// Procedure name.
        procedure: String,
    },
    /// Message-event output target.
    MessageEvent {
        /// Message event name/title.
        name: String,
    },
}

/// Wire form of [`teburu_runtime::InputValue`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum InputValueDto {
    /// Blank/empty value.
    Empty,
    /// Finite numeric value.
    Number {
        /// Numeric payload (must be finite).
        value: f64,
    },
    /// Signed integer value.
    Integer {
        /// Integer payload.
        value: i64,
    },
    /// Boolean value.
    Bool {
        /// Boolean payload.
        value: bool,
    },
    /// UTF-8 text value.
    Text {
        /// Text payload.
        value: String,
    },
    /// Civil date.
    Date {
        /// Year (`1..=9999`).
        year: i32,
        /// Month (`1..=12`).
        month: u8,
        /// Day (`1..=31`).
        day: u8,
    },
    /// Civil date and time of day.
    DateTime {
        /// Year (`1..=9999`).
        year: i32,
        /// Month (`1..=12`).
        month: u8,
        /// Day (`1..=31`).
        day: u8,
        /// Hour (`0..=23`).
        hour: u8,
        /// Minute (`0..=59`).
        minute: u8,
        /// Second (`0..=59`).
        second: u8,
        /// Nanosecond within the second (`0..=999_999_999`).
        nanosecond: u32,
    },
    /// Excel error literal (canonical spelling).
    Error {
        /// Canonical Excel error literal, for example `#DIV/0!`.
        value: String,
    },
    /// Rectangular matrix of values in row-major order.
    Matrix {
        /// Row count (must be greater than zero).
        rows: u32,
        /// Column count (must be greater than zero).
        cols: u32,
        /// Row-major values (`rows * cols` entries).
        values: Vec<Self>,
    },
    /// Structured form response keyed by field name.
    Form {
        /// Field name to value map.
        fields: BTreeMap<String, Self>,
    },
    /// File/blob handle.
    Blob {
        /// File name or handle label.
        name: String,
        /// Optional media type.
        media_type: Option<String>,
        /// Raw bytes encoded as strict standard padded Base64.
        data_base64: String,
    },
}

/// Wire form of [`teburu_runtime::OutputValue`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum OutputValueDto {
    /// Blank/empty value.
    Empty,
    /// Finite numeric value.
    Number {
        /// Numeric payload (must be finite).
        value: f64,
    },
    /// Signed integer value.
    Integer {
        /// Integer payload.
        value: i64,
    },
    /// Boolean value.
    Bool {
        /// Boolean payload.
        value: bool,
    },
    /// UTF-8 text value.
    Text {
        /// Text payload.
        value: String,
    },
    /// Civil date.
    Date {
        /// Year (`1..=9999`).
        year: i32,
        /// Month (`1..=12`).
        month: u8,
        /// Day (`1..=31`).
        day: u8,
    },
    /// Civil date and time of day.
    DateTime {
        /// Year (`1..=9999`).
        year: i32,
        /// Month (`1..=12`).
        month: u8,
        /// Day (`1..=31`).
        day: u8,
        /// Hour (`0..=23`).
        hour: u8,
        /// Minute (`0..=59`).
        minute: u8,
        /// Second (`0..=59`).
        second: u8,
        /// Nanosecond within the second (`0..=999_999_999`).
        nanosecond: u32,
    },
    /// Excel error literal (canonical spelling).
    Error {
        /// Canonical Excel error literal.
        value: String,
    },
    /// Rectangular matrix of values in row-major order.
    Matrix {
        /// Row count (must be greater than zero).
        rows: u32,
        /// Column count (must be greater than zero).
        cols: u32,
        /// Row-major values (`rows * cols` entries).
        values: Vec<Self>,
    },
}

/// Wire form of [`teburu_runtime::InputBinding`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputBindingDto {
    /// Binding name.
    pub name: String,
    /// Target cell/range/defined name/table region.
    pub target: BindingTargetDto,
    /// Element or matrix value type.
    pub value_type: BindingTypeDto,
    /// Scalar/matrix shape expectation.
    pub shape: BindingShapeDto,
    /// Value constraints.
    pub constraints: BindingConstraintsDto,
    /// Optional default input value.
    pub default: Option<InputValueDto>,
    /// Formula overwrite policy.
    pub overwrite: OverwritePolicyDto,
    /// Human-readable description.
    pub description: String,
}

/// Wire form of [`teburu_runtime::OutputBinding`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputBindingDto {
    /// Binding name.
    pub name: String,
    /// Target cell/range/defined name/table region.
    pub target: BindingTargetDto,
    /// Element or matrix value type.
    pub value_type: BindingTypeDto,
    /// Scalar/matrix shape expectation.
    pub shape: BindingShapeDto,
    /// Value constraints.
    pub constraints: BindingConstraintsDto,
    /// Human-readable description.
    pub description: String,
}

/// Versioned binding-manifest wire document (`teburu.runtime.manifest.v1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingManifestDto {
    /// Must equal `"teburu.runtime.manifest.v1"`.
    pub schema: String,
    /// Must equal `1` (`MANIFEST_SCHEMA_VERSION`).
    pub schema_version: u32,
    /// Must equal `1` (`BINDING_MANIFEST_VERSION`).
    pub version: u32,
    /// Input bindings in manifest order.
    pub inputs: Vec<InputBindingDto>,
    /// Output bindings in manifest order.
    pub outputs: Vec<OutputBindingDto>,
}

// ---------------------------------------------------------------------------
// Input / capability request protocol
// ---------------------------------------------------------------------------

/// Wire form of a message button.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessageButtonDto {
    /// Stable button id.
    pub id: String,
    /// Host-rendered label.
    pub label: String,
}

/// Wire form of [`teburu_runtime::MessageIcon`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageIconDto {
    /// No icon.
    None,
    /// Informational icon.
    Information,
    /// Warning icon.
    Warning,
    /// Error icon.
    Error,
    /// Question icon.
    Question,
}

/// Wire form of [`teburu_core::Severity`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeverityDto {
    /// Error severity.
    Error,
    /// Warning severity.
    Warning,
    /// Informational severity.
    Info,
}

/// Wire form of a message/notification output event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessageEventDto {
    /// Optional short title.
    pub title: Option<String>,
    /// Message body text.
    pub text: String,
    /// Offered buttons.
    pub buttons: Vec<MessageButtonDto>,
    /// Icon hint.
    pub icon: MessageIconDto,
    /// Severity hint.
    pub severity: SeverityDto,
    /// Optional host-rendering guidance.
    pub render_hint: Option<String>,
}

/// Wire form of a structured form field spec.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormFieldSpecDto {
    /// Field key.
    pub name: String,
    /// Host-rendered label.
    pub label: String,
    /// Expected value type.
    pub value_type: BindingTypeDto,
    /// Expected shape.
    pub shape: BindingShapeDto,
    /// Constraints.
    pub constraints: BindingConstraintsDto,
    /// Whether the field is required.
    pub required: bool,
    /// Optional default value.
    pub default: Option<InputValueDto>,
    /// Choice options.
    pub options: Vec<String>,
    /// Whether a text field is multiline.
    pub multiline: bool,
    /// Help/description text.
    pub description: String,
}

/// Wire form of a structured form specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormSpecDto {
    /// Form title.
    pub title: String,
    /// Description/instructions.
    pub description: String,
    /// Ordered fields.
    pub fields: Vec<FormFieldSpecDto>,
    /// Submit button label.
    pub submit_label: String,
    /// Cancel button label.
    pub cancel_label: String,
}

/// Wire form of [`teburu_runtime::InputKind`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum InputKindDto {
    /// Arbitrary typed value.
    TypedValue,
    /// Prompt resembling `InputBox`.
    Prompt {
        /// Optional prompt title.
        title: Option<String>,
        /// Prompt message.
        message: String,
    },
    /// Message-button response.
    MessageButton {
        /// Message text.
        message: String,
        /// Optional title.
        title: Option<String>,
        /// Offered buttons.
        buttons: Vec<MessageButtonDto>,
        /// Icon hint.
        icon: MessageIconDto,
        /// Optional default button id.
        default_button: Option<String>,
    },
    /// Structured form.
    Form {
        /// Form definition.
        form: FormSpecDto,
    },
    /// Single form field.
    FormField {
        /// Field definition.
        field: FormFieldSpecDto,
    },
    /// File/blob handle.
    FileBlob {
        /// Accepted media types.
        media_types: Vec<String>,
        /// Optional maximum blob size.
        max_bytes: Option<u64>,
    },
}

/// Wire form of [`teburu_runtime::InputSpec`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputSpecDto {
    /// Logical input name.
    pub name: String,
    /// Request kind/payload.
    pub kind: InputKindDto,
    /// Expected value type.
    pub value_type: BindingTypeDto,
    /// Expected shape.
    pub shape: BindingShapeDto,
    /// Value constraints.
    pub constraints: BindingConstraintsDto,
    /// Optional default.
    pub default: Option<InputValueDto>,
    /// Whether the response is required.
    pub required: bool,
    /// Human-readable description.
    pub description: String,
}

/// Wire form of [`teburu_runtime::InputRequest`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputRequestDto {
    /// Unique request id.
    pub id: String,
    /// Input schema and kind.
    pub spec: InputSpecDto,
    /// Optional origin label.
    pub origin: Option<String>,
}

/// Wire form of [`teburu_runtime::InputResponse`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputResponseDto {
    /// Matching request id.
    pub id: String,
    /// Response value.
    pub value: InputValueDto,
}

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

// ---------------------------------------------------------------------------
// Session export / snapshot / summary
// ---------------------------------------------------------------------------

/// Wire form of [`teburu_runtime::SessionState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionStateDto {
    /// Idle.
    Ready,
    /// Waiting for input responses.
    InputRequired,
    /// Waiting for capability responses.
    CapabilityRequired,
    /// Last workflow completed.
    Completed,
    /// Last workflow failed.
    Failed,
}

impl SessionStateDto {
    /// Returns whether the state is waiting for host input/capability responses.
    #[must_use]
    pub const fn is_waiting(self) -> bool {
        matches!(self, Self::InputRequired | Self::CapabilityRequired)
    }
}

/// Wire form of [`teburu_runtime::SessionExport`]
/// (`teburu.runtime.session-export.v1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionExportDto {
    /// Must equal `"teburu.runtime.session-export.v1"`.
    pub schema: String,
    /// Must equal `1`.
    pub schema_version: u32,
    /// Session state.
    pub state: SessionStateDto,
    /// Named input values.
    pub inputs: BTreeMap<String, InputValueDto>,
    /// Fresh typed outputs.
    pub outputs: BTreeMap<String, OutputValueDto>,
    /// Pending input request ids.
    pub pending_inputs: Vec<String>,
    /// Pending capability request ids.
    pub pending_capabilities: Vec<String>,
    /// Ordered bounded messages.
    pub messages: Vec<MessageEventDto>,
    /// Named workflow outputs.
    pub workflow_outputs: BTreeMap<String, OutputValueDto>,
    /// Session diagnostics.
    pub diagnostics: Vec<DiagnosticDto>,
    /// Committed base document revision.
    pub base_revision: u64,
    /// Session working revision.
    pub working_revision: u64,
    /// Whether cached results are stale.
    pub dirty: bool,
}

/// Direct cell input overlay record used in session snapshots.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirectCellInputDto {
    /// Stable sheet id.
    pub sheet_id: String,
    /// Canonical A1 cell address.
    pub cell: String,
    /// Overlay value.
    pub value: InputValueDto,
}

/// Reproducible session snapshot wire document
/// (`teburu.runtime.session-snapshot.v1`).
///
/// Captures observable session state (inputs, direct cell overlays, fresh
/// outputs when available, pending requests, results, messages, diagnostics,
/// revisions, and error analysis) without derived evaluator caches.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionSnapshotDto {
    /// Must equal `"teburu.runtime.session-snapshot.v1"`.
    pub schema: String,
    /// Must equal `1`.
    pub schema_version: u32,
    /// Session state.
    pub state: SessionStateDto,
    /// Committed base document revision.
    pub base_revision: u64,
    /// Session working revision.
    pub working_revision: u64,
    /// Monotonic recalculation generation counter.
    pub recalc_generation: u64,
    /// Whether cached results are stale.
    pub dirty: bool,
    /// Named inputs.
    pub inputs: BTreeMap<String, InputValueDto>,
    /// Direct cell input overlays in deterministic `(sheet_id, cell)` order.
    pub direct_inputs: Vec<DirectCellInputDto>,
    /// Fresh output bindings when available (`null` when stale).
    pub outputs: Option<BTreeMap<String, OutputValueDto>>,
    /// Pending input requests.
    pub pending_inputs: Vec<InputRequestDto>,
    /// Pending capability requests.
    pub pending_capabilities: Vec<CapabilityRequestDto>,
    /// Ordered bounded messages.
    pub messages: Vec<MessageEventDto>,
    /// Named workflow outputs.
    pub workflow_outputs: BTreeMap<String, OutputValueDto>,
    /// Session diagnostics.
    pub diagnostics: Vec<DiagnosticDto>,
    /// Post-calc error analysis, if calculated.
    pub error_analysis: Option<ErrorAnalysisDto>,
}

/// Compact session summary wire document
/// (`teburu.runtime.session-summary.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionSummaryDto {
    /// Must equal `"teburu.runtime.session-summary.v1"`.
    pub schema: String,
    /// Must equal `1`.
    pub schema_version: u32,
    /// Session state.
    pub state: SessionStateDto,
    /// Committed base document revision.
    pub base_revision: u64,
    /// Session working revision.
    pub working_revision: u64,
    /// Monotonic recalculation generation counter.
    pub recalc_generation: u64,
    /// Whether cached results are stale.
    pub dirty: bool,
    /// Number of named inputs.
    pub input_count: u64,
    /// Number of readable outputs.
    pub output_count: u64,
    /// Number of pending input requests.
    pub pending_input_count: u64,
    /// Number of pending capability requests.
    pub pending_capability_count: u64,
    /// Number of messages.
    pub message_count: u64,
    /// Number of workflow outputs.
    pub workflow_output_count: u64,
    /// Number of diagnostics.
    pub diagnostic_count: u64,
    /// Number of error-severity diagnostics.
    pub error_count: u64,
    /// Number of warning-severity diagnostics.
    pub warning_count: u64,
}

/// Versioned input-values document used by CLI/facade JSON helpers
/// (`teburu.runtime.inputs.v1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputValuesDocumentDto {
    /// Must equal `"teburu.runtime.inputs.v1"`.
    pub schema: String,
    /// Must equal `1`.
    pub schema_version: u32,
    /// Named binding inputs in deterministic key order.
    pub inputs: BTreeMap<String, InputValueDto>,
    /// Optional direct cell inputs.
    #[serde(default)]
    pub cells: Vec<CellInputDto>,
}

/// Direct cell input record in an input-values document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CellInputDto {
    /// Sheet name.
    pub sheet: String,
    /// Canonical A1 cell address.
    pub cell: String,
    /// Value to overlay.
    pub value: InputValueDto,
}

// ---------------------------------------------------------------------------
// Validation reports, diagnostics, error analysis, and explanations
// ---------------------------------------------------------------------------

/// Wire form of a deterministic cell location.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CellLocationDto {
    /// Stable sheet id.
    pub sheet_id: String,
    /// Canonical sheet name.
    pub sheet_name: String,
    /// Canonical A1 cell address.
    pub cell: String,
}

/// Wire form of [`teburu_runtime::ValidationMode`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationModeDto {
    /// Static checks only.
    StaticOnly,
    /// Static checks plus recalculation and post-calc analysis.
    Full,
}

/// Wire form of [`teburu_runtime::ValidationPolicy`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationPolicyDto {
    /// Errors block outputs.
    Strict,
    /// Outputs remain allowed while errors are surfaced.
    Lenient,
}

/// Wire form of [`teburu_runtime::ErrorKind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKindDto {
    /// `#NULL!`.
    Null,
    /// `#DIV/0!`.
    Div0,
    /// `#VALUE!`.
    Value,
    /// `#REF!`.
    Ref,
    /// `#NAME?`.
    Name,
    /// `#NUM!`.
    Num,
    /// `#N/A`.
    Na,
    /// `#SPILL!`.
    Spill,
    /// `#CALC!`.
    Calc,
    /// `#CONNECT!`.
    Connect,
    /// `#BLOCKED!`.
    Blocked,
    /// `#FIELD!`.
    Field,
    /// `#UNKNOWN!`.
    Unknown,
    /// `#BUSY!`.
    Busy,
    /// `#GETTING_DATA`.
    GettingData,
    /// `#PYTHON!`.
    Python,
    /// Circular-reference resolution error.
    Cycle,
}

/// Wire form of a post-calc error-valued cell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErrorCellDto {
    /// Cell location.
    pub location: CellLocationDto,
    /// Excel error literal.
    pub error: String,
    /// Error kind classification.
    pub kind: ErrorKindDto,
    /// Whether this cell is a root cause.
    pub is_root_cause: bool,
    /// Whether this cell is part of a circular dependency.
    pub in_cycle: bool,
    /// Raw formula text, if any.
    pub formula: Option<String>,
    /// First direct error precedent for propagated errors.
    pub propagated_from: Option<CellLocationDto>,
    /// Minimal root-cause error cells (bounded).
    pub root_causes: Vec<CellLocationDto>,
    /// Output bindings affected by this error.
    pub affected_outputs: Vec<String>,
    /// Bounded dependent cells affected.
    pub affected_cells: Vec<CellLocationDto>,
}

/// Wire form of per-output error state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputErrorStateDto {
    /// Output binding name.
    pub output: String,
    /// Whether the output reflects fresh recalculation.
    pub fresh: bool,
    /// Excel error value read from the output, if any.
    pub excel_error: Option<String>,
    /// Error-valued cells inside the output target.
    pub error_cells: Vec<CellLocationDto>,
    /// Minimal root causes for this output's errors.
    pub root_causes: Vec<CellLocationDto>,
    /// Typed conversion failure, if any.
    pub conversion_error: Option<String>,
}

/// Wire form of post-calc error analysis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErrorAnalysisDto {
    /// All error-valued cells in deterministic order.
    pub error_cells: Vec<ErrorCellDto>,
    /// Outputs with errors or conversion failures.
    pub output_errors: Vec<OutputErrorStateDto>,
    /// Error state for every output binding.
    pub output_states: Vec<OutputErrorStateDto>,
    /// Cells participating in dependency cycles.
    pub cycle_cells: Vec<CellLocationDto>,
    /// Sorted post-calc diagnostics.
    pub diagnostics: Vec<DiagnosticDto>,
}

/// Wire form of an error-explanation target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ErrorTargetDto {
    /// A specific error cell.
    Cell {
        /// Cell location.
        location: CellLocationDto,
    },
    /// An output binding.
    Output {
        /// Output binding name.
        name: String,
    },
}

/// Wire form of a root-cause summary inside an explanation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErrorRootCauseDto {
    /// Root-cause cell location.
    pub location: CellLocationDto,
    /// Excel error literal.
    pub error: String,
    /// Error kind classification.
    pub kind: ErrorKindDto,
    /// Raw formula text, if any.
    pub formula: Option<String>,
    /// Whether the root cause is a cycle member.
    pub in_cycle: bool,
}

/// Wire form of a bounded error explanation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErrorExplanationDto {
    /// Explained target.
    pub target: ErrorTargetDto,
    /// Excel error value at the target, if any.
    pub error: Option<String>,
    /// Error kind at the target, if any.
    pub kind: Option<ErrorKindDto>,
    /// Whether the target cell itself is a root cause.
    pub is_root_cause: bool,
    /// Whether the target is part of a cycle.
    pub in_cycle: bool,
    /// Root-cause cells (bounded).
    pub root_causes: Vec<ErrorRootCauseDto>,
    /// Precedent chain from target toward the first root cause (bounded).
    pub precedent_path: Vec<CellLocationDto>,
    /// Output bindings affected by the error.
    pub affected_outputs: Vec<String>,
    /// Bounded dependent/error cells affected.
    pub affected_cells: Vec<CellLocationDto>,
    /// Additional human-readable notes.
    pub notes: Vec<String>,
}

/// Wire form of [`teburu_runtime::ValidationSummary`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationSummaryDto {
    /// Error-severity diagnostic count.
    pub errors: u64,
    /// Warning-severity diagnostic count.
    pub warnings: u64,
    /// Info-severity diagnostic count.
    pub infos: u64,
    /// Post-calc error-valued cell count.
    pub error_cells: u64,
    /// Root-cause error cell count.
    pub root_cause_cells: u64,
    /// Outputs with Excel errors or conversion failures.
    pub output_errors: u64,
}

/// Wire form of [`teburu_runtime::ValidationReport`]
/// (`teburu.runtime.validation.v1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationReportDto {
    /// Must equal `"teburu.runtime.validation.v1"`.
    pub schema: String,
    /// Must equal `1`.
    pub schema_version: u32,
    /// Validation mode.
    pub mode: ValidationModeDto,
    /// Output policy.
    pub policy: ValidationPolicyDto,
    /// Whether no error-severity diagnostics were produced.
    pub ok: bool,
    /// Whether outputs may be read under the selected policy.
    pub outputs_allowed: bool,
    /// Process-style exit code (`0` when ok, otherwise `1`).
    pub exit_code: i32,
    /// Sorted, deduplicated diagnostics.
    pub diagnostics: Vec<DiagnosticDto>,
    /// Summary counts.
    pub summary: ValidationSummaryDto,
    /// Post-calc error analysis (present in full mode).
    pub error_analysis: Option<ErrorAnalysisDto>,
    /// Pending input requests at validation time.
    pub pending_inputs: Vec<InputRequestDto>,
    /// Pending capability requests at validation time.
    pub pending_capabilities: Vec<CapabilityRequestDto>,
}

/// Versioned diagnostics list document (`teburu.runtime.diagnostics.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticsDocumentDto {
    /// Must equal `"teburu.runtime.diagnostics.v1"`.
    pub schema: String,
    /// Must equal `1`.
    pub schema_version: u32,
    /// Diagnostics in deterministic order.
    pub diagnostics: Vec<DiagnosticDto>,
}
