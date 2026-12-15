//! Versioned wire DTOs for VBA project/session/protocol/report state.
//!
//! Every structural DTO denies unknown fields and rejects unknown enum
//! variants. Conversions and validation live in the parent module.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use crate::bundle::dto::{DiagnosticDto, DiagnosticLocationDto};

/// Wire form of a VBA runtime value (`teburu_vba::Value`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum VbaValueDto {
    /// `Empty`.
    Empty,
    /// `Null`.
    Null,
    /// Missing optional argument marker.
    Missing,
    /// `Boolean`.
    Bool {
        /// Boolean payload.
        value: bool,
    },
    /// `Byte`.
    Byte {
        /// Unsigned 8-bit payload.
        value: u8,
    },
    /// 16-bit `Integer`.
    Integer {
        /// Signed 16-bit payload.
        value: i16,
    },
    /// 32-bit `Long`.
    Long {
        /// Signed 32-bit payload.
        value: i32,
    },
    /// 64-bit `LongLong`.
    LongLong {
        /// Signed 64-bit payload.
        value: i64,
    },
    /// 64-bit `LongPtr`.
    LongPtr {
        /// Signed 64-bit payload.
        value: i64,
    },
    /// `Single`.
    Single {
        /// Finite f32 payload.
        value: f32,
    },
    /// `Double`.
    Double {
        /// Finite f64 payload.
        value: f64,
    },
    /// `Currency` scaled by 10,000.
    Currency {
        /// Scaled currency payload.
        value: i64,
    },
    /// `Decimal` in plain base-10 text form.
    Decimal {
        /// Plain decimal string.
        value: String,
    },
    /// `Date` OLE Automation serial.
    Date {
        /// Finite date serial (`1899-12-30` epoch).
        value: f64,
    },
    /// `String`.
    String {
        /// UTF-8 text.
        value: String,
    },
    /// `CVErr` error value carrying a VBA error number.
    Error {
        /// VBA error number.
        value: i32,
    },
    /// Opaque object reference description (not reconstructible).
    Object {
        /// Deterministic description (`Nothing` for `Nothing`).
        description: String,
    },
    /// VBA array with bounds and row-major elements.
    Array {
        /// Array bounds in dimension order.
        dims: Vec<VbaArrayDimDto>,
        /// Declared base type name (for example `variant`, `long`).
        base_type: String,
        /// Row-major elements (`product(dims) == values.len()`).
        values: Vec<Self>,
    },
    /// User-defined type value.
    Udt {
        /// UDT type name.
        type_name: String,
        /// Field name to value map (deterministic key order).
        fields: BTreeMap<String, Self>,
    },
}

/// Inclusive array dimension bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaArrayDimDto {
    /// Lower bound.
    pub lower: i32,
    /// Upper bound.
    pub upper: i32,
}

/// VBA execution limit configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaExecutionLimitsDto {
    /// Maximum fuel/step ticks.
    pub max_steps: u64,
    /// Maximum call depth.
    pub max_call_depth: u64,
    /// Maximum array cells.
    pub max_array_cells: u64,
    /// Maximum string bytes.
    pub max_string_bytes: u64,
    /// Maximum collection entries.
    pub max_collection_items: u64,
    /// Maximum interpreter heap objects.
    pub max_objects: u64,
}

/// VBA event limit configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaEventLimitsDto {
    /// Maximum nested event dispatch depth.
    pub max_depth: u64,
    /// Maximum handlers invoked per event.
    pub max_handlers: u64,
}

/// Deterministic host clock/RNG/locale/code-page configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaHostConfigDto {
    /// Fixed VBA date serial for `Now`/`Date`/`Time`, if available.
    pub now_serial: Option<f64>,
    /// Fixed seconds since midnight for `Timer`, if available.
    pub timer_seconds: Option<f64>,
    /// Deterministic locale tag.
    pub locale: String,
    /// Deterministic byte-string code page.
    pub code_page: u16,
    /// Deterministic RNG seed.
    pub rng_seed: u64,
}

/// `InputBox` request payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaInputRequestDto {
    /// Prompt text.
    pub prompt: String,
    /// Optional title text.
    pub title: String,
    /// Default value text.
    pub default_value: String,
    /// VBA input kind/type constant.
    pub kind: u32,
}

/// `MsgBox` message payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaMessageDto {
    /// Prompt text.
    pub prompt: String,
    /// VBA button flags.
    pub buttons: u32,
    /// VBA icon/type flags.
    pub kind: u32,
    /// Optional title text.
    pub title: String,
}

/// VBA form field value type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VbaFormFieldTypeDto {
    /// Free text.
    Text,
    /// Integer number.
    Integer,
    /// Floating-point number.
    Number,
    /// Boolean.
    Bool,
    /// Date/time text.
    Date,
    /// Choice from options.
    Choice,
    /// Multiline text.
    MultilineText,
}

/// VBA form field validation constraints.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaFormFieldValidationDto {
    /// Minimum numeric value.
    pub min: Option<f64>,
    /// Maximum numeric value.
    pub max: Option<f64>,
    /// Minimum text length.
    pub min_length: Option<u64>,
    /// Maximum text length.
    pub max_length: Option<u64>,
    /// Allowed exact values.
    pub allowed_values: Vec<String>,
    /// Required text prefix.
    pub required_prefix: Option<String>,
}

/// One field in a VBA form spec.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaFormFieldSpecDto {
    /// Field name.
    pub name: String,
    /// Display label/caption.
    pub label: String,
    /// Field value type.
    pub value_type: VbaFormFieldTypeDto,
    /// Optional default text value.
    pub default_value: Option<String>,
    /// Whether the field is required.
    pub required: bool,
    /// Validation constraints.
    pub validation: VbaFormFieldValidationDto,
    /// Choice options.
    pub options: Vec<String>,
    /// Control events subscribed on the form.
    pub events: Vec<String>,
    /// Original designer control type.
    pub control_type: String,
}

/// Structured VBA UserForm specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaFormSpecDto {
    /// Form/module name.
    pub name: String,
    /// Window title/caption.
    pub title: String,
    /// Form description.
    pub description: String,
    /// Ordered fields.
    pub fields: Vec<VbaFormFieldSpecDto>,
    /// Submit button label.
    pub submit_label: String,
    /// Cancel button label.
    pub cancel_label: String,
    /// Optional response byte limit.
    pub max_response_bytes: Option<u64>,
}

/// Structured VBA form submission.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaFormResponseDto {
    /// Submitted field values keyed by field name.
    pub values: BTreeMap<String, String>,
    /// Whether the user cancelled the form.
    pub cancelled: bool,
}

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

/// Pending request category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VbaRequestKindDto {
    /// Prompt/input request.
    Input,
    /// Message response request.
    Message,
    /// Capability request.
    Capability,
}

/// Compact pending request descriptor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaPendingRequestDto {
    /// Stable request id.
    pub id: String,
    /// Request category.
    pub kind: VbaRequestKindDto,
    /// Human-readable prompt/summary.
    pub prompt: String,
    /// Deterministic detail payload.
    pub details: String,
}

/// Pending interaction kind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[expect(
    clippy::large_enum_variant,
    reason = "variant shapes mirror host/protocol objects; boxing would obscure them"
)]
pub enum VbaPendingInteractionKindDto {
    /// Pending `InputBox` prompt.
    Input {
        /// Prompt payload.
        request: VbaInputRequestDto,
    },
    /// Pending `MsgBox` response.
    Message {
        /// Message payload.
        message: VbaMessageDto,
    },
    /// Pending capability request.
    Capability {
        /// Capability request payload.
        request: VbaCapabilityRequestDto,
    },
}

/// Typed pending host interaction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaPendingInteractionDto {
    /// Stable request id.
    pub id: String,
    /// Typed pending payload.
    pub kind: VbaPendingInteractionKindDto,
    /// Compact summary descriptor.
    pub summary: VbaPendingRequestDto,
}

/// Host reply to a pending interaction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum VbaInteractionReplyDto {
    /// Text response to a prompt.
    Input {
        /// Response text.
        value: String,
    },
    /// Button response to a message.
    Message {
        /// VBA button value.
        button: u32,
    },
    /// Capability result.
    Capability {
        /// Capability result payload.
        result: VbaCapabilityResultDto,
    },
    /// Cancelled interaction.
    Cancelled,
    /// Denied interaction.
    Denied {
        /// Stable denial code.
        code: String,
        /// Explanation.
        detail: String,
    },
    /// Timed-out interaction.
    Timeout {
        /// Explanation.
        detail: String,
    },
}

/// File effect kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VbaFileEffectKindDto {
    /// File created/overwritten.
    Write,
    /// Directory created.
    CreateDir,
    /// File/directory removed.
    Remove,
    /// File copied.
    Copy,
    /// File/directory renamed.
    Rename,
}

/// Observable file effect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaFileEffectDto {
    /// Effect kind.
    pub kind: VbaFileEffectKindDto,
    /// Target virtual path.
    pub path: String,
    /// Secondary source path, if any.
    pub source: Option<String>,
    /// Bytes written/removed.
    pub bytes: u64,
}

/// Observable network effect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaNetworkEffectDto {
    /// HTTP method.
    pub method: String,
    /// Request URL.
    pub url: String,
    /// Final URL after redirects.
    pub final_url: Option<String>,
    /// Response status (0 for failures).
    pub status: u16,
    /// Request body size in bytes.
    pub request_bytes: u64,
    /// Response body size in bytes.
    pub response_bytes: u64,
    /// Redirect count.
    pub redirects: u32,
}

/// Execution event emitted by VBA/host bridge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum VbaExecutionEventDto {
    /// `MsgBox` message event.
    Message {
        /// Prompt text.
        prompt: String,
        /// Button flags.
        buttons: u32,
        /// Icon/type flags.
        message_kind: u32,
        /// Title text.
        title: String,
        /// Chosen button once resolved.
        response: Option<u32>,
    },
    /// `InputBox` prompt event.
    Prompt {
        /// Prompt text.
        prompt: String,
        /// Title text.
        title: String,
        /// Default value.
        default_value: String,
    },
    /// UserForm shown.
    FormShown {
        /// Form name.
        form: String,
        /// Structured spec.
        spec: VbaFormSpecDto,
    },
    /// UserForm result.
    FormResult {
        /// Form name.
        form: String,
        /// Whether cancelled.
        cancelled: bool,
    },
    /// File effect.
    File {
        /// File effect payload.
        effect: VbaFileEffectDto,
    },
    /// Network effect.
    Network {
        /// Network effect payload.
        effect: VbaNetworkEffectDto,
    },
    /// Environment lookup event.
    EnvironmentLookup {
        /// Variable name.
        name: String,
        /// Whether found.
        found: bool,
    },
    /// Clipboard operation event.
    Clipboard {
        /// Operation name.
        operation: String,
        /// Bytes transferred.
        bytes: u64,
    },
    /// File picker result.
    FilePicker {
        /// Selected paths.
        selected: Vec<String>,
    },
    /// Host object created.
    HostObjectCreated {
        /// Registered ProgID.
        prog_id: String,
    },
    /// Host control acknowledged.
    HostControl {
        /// Operation name.
        operation: String,
        /// Requested wait milliseconds.
        milliseconds: u64,
    },
    /// Policy denial.
    PolicyDenied {
        /// Stable code.
        code: String,
        /// Explanation.
        detail: String,
    },
}

/// VBA session lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VbaSessionStateDto {
    /// Idle.
    Ready,
    /// Suspended awaiting host interaction.
    InputRequired,
    /// Completed successfully.
    Completed,
    /// Failed.
    Failed,
    /// Cancelled.
    Cancelled,
}

/// VBA execution error payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum VbaRuntimeErrorDto {
    /// Catchable VBA error.
    Vba {
        /// VBA error number.
        number: i32,
        /// Description.
        description: String,
        /// Optional source.
        source: Option<String>,
    },
    /// Sandbox denial.
    Denied {
        /// Stable code.
        code: String,
        /// Construct.
        construct: String,
        /// Explanation.
        detail: String,
    },
    /// Unsupported feature/capability.
    Unsupported {
        /// Stable code.
        code: String,
        /// Feature name.
        feature: String,
        /// Explanation.
        detail: String,
    },
    /// Undefined name.
    UndefinedName {
        /// Name.
        name: String,
    },
    /// Fuel exhausted.
    FuelExhausted {
        /// Step limit.
        limit: u64,
    },
    /// Call-depth limit exceeded.
    CallDepthExceeded {
        /// Depth limit.
        limit: u64,
    },
    /// Array allocation limit exceeded.
    ArrayLimitExceeded {
        /// Requested cells.
        cells: u64,
        /// Configured limit.
        limit: u64,
    },
    /// String limit exceeded.
    StringLimitExceeded {
        /// Observed bytes.
        bytes: u64,
        /// Configured limit.
        limit: u64,
    },
    /// Object limit exceeded.
    ObjectLimitExceeded {
        /// Configured limit.
        limit: u64,
    },
    /// Suspended pending request.
    Suspended {
        /// Pending request descriptor.
        request: VbaPendingRequestDto,
    },
}

/// VBA execution report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaExecutionReportDto {
    /// Session state.
    pub state: VbaSessionStateDto,
    /// Result value when completed.
    pub result: Option<VbaValueDto>,
    /// Error when failed.
    pub error: Option<VbaRuntimeErrorDto>,
    /// Logical fuel/steps consumed.
    pub steps: u64,
    /// Ordered execution events.
    pub events: Vec<VbaExecutionEventDto>,
    /// Pending interaction when suspended.
    pub pending: Option<VbaPendingInteractionDto>,
    /// Resume count.
    pub resumes: u64,
    /// Derived diagnostics (error report diagnostic when failed).
    pub diagnostics: Vec<DiagnosticDto>,
}

/// Workbook/application event trigger payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum VbaWorkbookEventDto {
    /// `Workbook_Open` explicit trigger.
    WorkbookOpen,
    /// `Workbook_BeforeClose`.
    WorkbookBeforeClose,
    /// `Workbook_BeforeSave`.
    WorkbookBeforeSave {
        /// `SaveAsUI` argument.
        save_as_ui: bool,
    },
    /// `SheetChange`/`Worksheet_Change`.
    SheetChange {
        /// Sheet name.
        sheet: String,
        /// Canonical A1 range text.
        range: String,
    },
    /// `SheetCalculate`/`Worksheet_Calculate`.
    SheetCalculate {
        /// Sheet name.
        sheet: String,
    },
    /// Application event (`Application_<name>`).
    Application {
        /// Event name.
        name: String,
    },
    /// Custom event procedure name.
    Custom {
        /// Procedure name.
        name: String,
    },
}

/// Session task payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum VbaSessionTaskDto {
    /// Macro procedure call.
    Procedure {
        /// Procedure name.
        name: String,
        /// VBA arguments.
        args: Vec<VbaValueDto>,
    },
    /// Explicit event trigger.
    Event {
        /// Event payload.
        event: VbaWorkbookEventDto,
        /// Extra arguments.
        args: Vec<VbaValueDto>,
    },
}

/// Journaled interaction request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[expect(
    clippy::large_enum_variant,
    reason = "variant shapes mirror host/protocol objects; boxing would obscure them"
)]
pub enum VbaInteractionRequestDto {
    /// Prompt request.
    Prompt {
        /// Prompt payload.
        request: VbaInputRequestDto,
    },
    /// Message request.
    Message {
        /// Message payload.
        message: VbaMessageDto,
    },
    /// Capability request.
    Capability {
        /// Capability payload.
        request: VbaCapabilityRequestDto,
    },
    /// Clock lookup.
    Clock,
    /// Timer lookup.
    Timer,
    /// RNG seed lookup.
    RandomSeed,
}

/// Journaled interaction outcome.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum VbaJournalOutcomeDto {
    /// Prompt text.
    Input {
        /// Response text.
        value: String,
    },
    /// Message button.
    Message {
        /// VBA button value.
        button: u32,
    },
    /// Capability result.
    Capability {
        /// Result payload.
        result: VbaCapabilityResultDto,
    },
    /// Clock value.
    Clock {
        /// Optional serial.
        value: Option<f64>,
    },
    /// Timer value.
    Timer {
        /// Optional seconds.
        value: Option<f64>,
    },
    /// RNG seed value.
    RandomSeed {
        /// Optional seed.
        value: Option<u64>,
    },
    /// Cancelled interaction.
    Cancelled,
    /// Denied interaction.
    Denied {
        /// Stable code.
        code: String,
        /// Explanation.
        detail: String,
    },
    /// Timed-out interaction.
    Timeout {
        /// Explanation.
        detail: String,
    },
}

/// One journal record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaJournalRecordDto {
    /// Resolved request.
    pub request: VbaInteractionRequestDto,
    /// Resolution outcome.
    pub outcome: VbaJournalOutcomeDto,
    /// Events emitted by the interaction.
    pub events: Vec<VbaExecutionEventDto>,
}

/// Versioned VBA session snapshot document (`teburu.vba.session-snapshot.v1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaSessionSnapshotDto {
    /// Must equal `"teburu.vba.session-snapshot.v1"`.
    pub schema: String,
    /// Must equal `1`.
    pub schema_version: u32,
    /// Session lifecycle state.
    pub state: VbaSessionStateDto,
    /// Current task, if any.
    pub task: Option<VbaSessionTaskDto>,
    /// Resolved interaction journal.
    pub journal: Vec<VbaJournalRecordDto>,
    /// Pending interaction when suspended.
    pub pending: Option<VbaPendingInteractionDto>,
    /// Logical steps at last suspension boundary.
    pub recorded_steps: u64,
    /// Resume count.
    pub resumes: u64,
    /// Execution report.
    pub report: VbaExecutionReportDto,
    /// Execution limits in effect.
    pub execution_limits: VbaExecutionLimitsDto,
    /// Event limits in effect.
    pub event_limits: VbaEventLimitsDto,
    /// Deterministic host configuration.
    pub host: VbaHostConfigDto,
    /// Maximum resume count configured.
    pub max_resumes: u64,
}

/// Versioned VBA execution report document (`teburu.vba.execution-report.v1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaExecutionReportDocumentDto {
    /// Must equal `"teburu.vba.execution-report.v1"`.
    pub schema: String,
    /// Must equal `1`.
    pub schema_version: u32,
    /// Report payload.
    pub report: VbaExecutionReportDto,
}

/// Versioned VBA inventory document (`teburu.vba.inventory.v1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaInventoryDto {
    /// Must equal `"teburu.vba.inventory.v1"`.
    pub schema: String,
    /// Must equal `1`.
    pub schema_version: u32,
    /// Project name.
    pub project_name: Option<String>,
    /// Project code page.
    pub codepage: u16,
    /// Whether the project is protected.
    pub protected: bool,
    /// Whether execution is permitted.
    pub executable: bool,
    /// Counts summary.
    pub summary: VbaInventorySummaryDto,
    /// Module summaries.
    pub modules: Vec<VbaModuleInfoDto>,
    /// All procedures.
    pub procedures: Vec<VbaProcedureInfoDto>,
    /// Macro candidates.
    pub macros: Vec<VbaProcedureInfoDto>,
    /// UDF candidates.
    pub udfs: Vec<VbaProcedureInfoDto>,
    /// Event procedure entries.
    pub event_procedures: Vec<VbaEventProcedureInfoDto>,
    /// UserForm definitions.
    pub forms: Vec<VbaFormInfoDto>,
    /// Project parse warnings.
    pub warnings: Vec<VbaWarningInfoDto>,
    /// Compile/static diagnostics.
    pub diagnostics: Vec<VbaDiagnosticInfoDto>,
}

/// Inventory summary counts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaInventorySummaryDto {
    /// Number of modules.
    pub module_count: u64,
    /// Number of procedures.
    pub procedure_count: u64,
    /// Number of macros.
    pub macro_count: u64,
    /// Number of UDFs.
    pub udf_count: u64,
    /// Number of event procedures.
    pub event_procedure_count: u64,
    /// Number of forms.
    pub form_count: u64,
    /// Number of warnings.
    pub warning_count: u64,
    /// Number of error diagnostics.
    pub error_diagnostic_count: u64,
    /// Number of warning diagnostics.
    pub warning_diagnostic_count: u64,
}

/// Module kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VbaModuleKindDto {
    /// Standard module.
    Standard,
    /// Class module.
    Class,
    /// Document module.
    Document,
    /// Form module.
    Form,
}

/// Module inventory record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaModuleInfoDto {
    /// Module name.
    pub name: String,
    /// Module kind.
    pub kind: VbaModuleKindDto,
    /// Procedure/event count.
    pub procedure_count: u64,
    /// Variables.
    pub variables: Vec<String>,
    /// Constants.
    pub constants: Vec<String>,
    /// Types.
    pub types: Vec<String>,
    /// Enums.
    pub enums: Vec<String>,
}

/// Procedure kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VbaProcedureKindDto {
    /// Sub.
    Sub,
    /// Function.
    Function,
    /// Property Get.
    PropertyGet,
    /// Property Let.
    PropertyLet,
    /// Property Set.
    PropertySet,
    /// Event declaration.
    Event,
}

/// Procedure visibility.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VbaVisibilityDto {
    /// Public.
    Public,
    /// Private.
    Private,
    /// Friend.
    Friend,
}

/// Parameter passing mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VbaPassModeDto {
    /// ByVal.
    ByVal,
    /// ByRef.
    ByRef,
}

/// Parameter inventory record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaParameterInfoDto {
    /// Parameter name.
    pub name: String,
    /// Pass mode.
    pub pass_mode: Option<VbaPassModeDto>,
    /// Optional flag.
    pub optional: bool,
    /// ParamArray flag.
    pub param_array: bool,
    /// Array flag.
    pub is_array: bool,
    /// Type name.
    pub type_name: Option<String>,
}

/// Procedure inventory record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaProcedureInfoDto {
    /// Module name.
    pub module: String,
    /// Procedure name.
    pub name: String,
    /// Qualified name.
    pub qualified_name: String,
    /// Procedure kind.
    pub kind: VbaProcedureKindDto,
    /// Visibility.
    pub visibility: VbaVisibilityDto,
    /// Macro candidate flag.
    pub is_macro: bool,
    /// UDF candidate flag.
    pub is_udf: bool,
    /// Event procedure flag.
    pub is_event_procedure: bool,
    /// Parameters.
    pub parameters: Vec<VbaParameterInfoDto>,
    /// Return type.
    pub return_type: Option<String>,
    /// Start line.
    pub start_line: Option<u32>,
}

/// Event procedure inventory record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaEventProcedureInfoDto {
    /// Module name.
    pub module: String,
    /// Module kind.
    pub module_kind: VbaModuleKindDto,
    /// Procedure name.
    pub name: String,
    /// Object prefix.
    pub object_name: String,
    /// Event suffix.
    pub event_name: String,
    /// Parameters.
    pub parameters: Vec<VbaParameterInfoDto>,
}

/// Form inventory record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaFormInfoDto {
    /// Form name.
    pub name: String,
    /// Form spec.
    pub spec: VbaFormSpecDto,
}

/// Parse warning record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaWarningInfoDto {
    /// Warning code.
    pub code: String,
    /// Warning message.
    pub message: String,
    /// Optional stream offset.
    pub offset: Option<u32>,
}

/// Diagnostic severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VbaDiagnosticSeverityDto {
    /// Error.
    Error,
    /// Warning.
    Warning,
    /// Info.
    Info,
}

/// Compile/static diagnostic record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaDiagnosticInfoDto {
    /// Diagnostic code.
    pub code: String,
    /// Severity.
    pub severity: VbaDiagnosticSeverityDto,
    /// Message.
    pub message: String,
    /// Module name.
    pub module: String,
    /// Procedure name.
    pub procedure: Option<String>,
    /// Source line.
    pub line: Option<u32>,
    /// Source column.
    pub column: Option<u32>,
}
