//! Validation reports, error analysis and diagnostics.

use super::{CapabilityRequestDto, Deserialize, DiagnosticDto, InputRequestDto, Serialize};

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
