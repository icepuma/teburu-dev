//! VBA interactions, execution reports and resumable session state.

use super::{
    Deserialize, DiagnosticDto, Serialize, VbaCapabilityRequestDto, VbaCapabilityResultDto,
    VbaEventLimitsDto, VbaExecutionLimitsDto, VbaFormSpecDto, VbaHostConfigDto, VbaInputRequestDto,
    VbaMessageDto, VbaValueDto,
};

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
    /// File attributes changed.
    SetAttributes,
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
