//! Session exports, snapshots and submitted values.

use super::{
    BTreeMap, CapabilityRequestDto, Deserialize, DiagnosticDto, ErrorAnalysisDto, InputRequestDto,
    InputValueDto, MessageEventDto, OutputValueDto, Serialize,
};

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
