//! Stable diagnostic codes, typed API errors, and value conversion errors for
//! the Teburu application runtime.
//!
//! # Error-handling policy
//!
//! The runtime keeps four distinct failure channels (see `docs/plan/README.md`
//! §2.5 and ADR-0009):
//!
//! 1. **Excel error values** (`#DIV/0!`, `#NAME?`, `#SPILL!`, ...) are data.
//!    They are preserved as [`teburu_core::ExcelError`] inside
//!    [`crate::OutputValue::Error`], generated diagnostics, and error analysis
//!    records. Reading an output whose cells contain Excel errors succeeds and
//!    returns the error value; it is not an API failure.
//! 2. **API errors** ([`RuntimeError`]) cover invalid manifests, unknown
//!    binding names, impossible host-to-Excel conversions, shape/constraint
//!    violations, exhausted limits/fuel, invalid request responses, and invalid
//!    session state transitions. These are returned as `Err(...)`.
//! 3. **Diagnostics** ([`teburu_core::Diagnostic`]) are structured findings
//!    with stable codes, severity, category, message, and locations. They are
//!    produced by manifest validation, static validation, lints, post-calc
//!    error analysis, and pending input/capability requests.
//! 4. **Suspension states** ([`crate::SessionState::InputRequired`] /
//!    [`crate::SessionState::CapabilityRequired`]) mean a workflow needs host
//!    input or a capability response. They are ordinary `Ok` outcomes with
//!    pending requests, never hangs or exceptions.
//!
//! This module is deliberately free of serialization plumbing; wire DTOs live
//! in `teburu-wire` in a later slice.

use std::fmt;

use teburu_core::address::CellAddr;
use teburu_core::date::DateError;
use teburu_core::diagnostic::Diagnostic;
use teburu_core::document::DocumentError;
use teburu_core::limits::LimitError;

use teburu_calc::EvalError;

/// Stable diagnostic code catalog for the runtime slice.
///
/// Codes are permanent once emitted: tests and downstream consumers match on
/// them, so meanings must never be reused for different findings.
pub mod codes {
    /// Binding manifest: duplicate binding name across inputs/outputs.
    pub const BIND_DUPLICATE_NAME: &str = "TB-BIND-001";
    /// Binding manifest: invalid or reserved binding name.
    pub const BIND_INVALID_NAME: &str = "TB-BIND-002";
    /// Binding manifest: target sheet, defined name, or table/region unresolved.
    pub const BIND_UNRESOLVED_TARGET: &str = "TB-BIND-003";
    /// Binding manifest: unbounded/invalid target geometry or shape mismatch.
    pub const BIND_INVALID_SHAPE: &str = "TB-BIND-004";
    /// Binding manifest: protected input targets a formula cell.
    pub const BIND_FORMULA_PROTECTED: &str = "TB-BIND-005";
    /// Binding manifest: output target is blank/unusual.
    pub const BIND_OUTPUT_SANITY: &str = "TB-BIND-006";
    /// Binding manifest: overlapping binding targets (warning).
    pub const BIND_OVERLAP: &str = "TB-BIND-007";
    /// Binding manifest: invalid default value or constraints.
    pub const BIND_INVALID_DEFAULT: &str = "TB-BIND-008";
    /// Binding manifest: unused input binding (warning).
    pub const BIND_UNUSED: &str = "TB-BIND-009";
    /// Binding manifest: ambiguous defined-name target.
    pub const BIND_AMBIGUOUS: &str = "TB-BIND-010";
    /// Binding manifest: invalid constraint definition.
    pub const BIND_INVALID_CONSTRAINTS: &str = "TB-BIND-011";
    /// Binding manifest: unsupported manifest schema version.
    pub const BIND_VERSION: &str = "TB-BIND-012";
    /// Binding manifest: invalid non-workbook or malformed target definition.
    pub const BIND_INVALID_TARGET: &str = "TB-BIND-013";
    /// Binding manifest: target kind is not valid for the input/output role.
    pub const BIND_TARGET_ROLE: &str = "TB-BIND-014";
    /// Binding manifest: required field-level validation failed for a target.
    pub const BIND_TARGET_FIELD: &str = "TB-BIND-015";

    /// Runtime request protocol: unknown or already-invalidated request id.
    pub const REQ_UNKNOWN: &str = "TB-REQ-001";
    /// Runtime request protocol: invalid response payload/type/constraint.
    pub const REQ_INVALID_RESPONSE: &str = "TB-REQ-002";
    /// Runtime request protocol: required input pending (suspend diagnostic).
    pub const REQ_INPUT_REQUIRED: &str = "TB-REQ-003";
    /// Runtime request protocol: response declined.
    pub const REQ_DECLINED: &str = "TB-REQ-004";
    /// Runtime request protocol: conflicting or duplicate response.
    pub const REQ_CONFLICTING_RESPONSE: &str = "TB-REQ-005";
    /// Runtime request protocol: workflow/run failed.
    pub const REQ_WORKFLOW_FAILED: &str = "TB-REQ-006";
    /// Runtime request protocol: invalid or duplicate request id.
    pub const REQ_INVALID_REQUEST: &str = "TB-REQ-007";
    /// Runtime request protocol: stale response for a request from an earlier run/reset.
    pub const REQ_STALE_RESPONSE: &str = "TB-REQ-008";
    /// Runtime request protocol: run cancelled by host.
    pub const REQ_CANCELLED: &str = "TB-REQ-009";
    /// Runtime request protocol: response kind does not match pending request kind.
    pub const REQ_KIND_MISMATCH: &str = "TB-REQ-010";

    /// Runtime capability protocol: capability pending (suspend diagnostic).
    pub const CAP_REQUIRED: &str = "TB-CAP-001";
    /// Runtime capability protocol: invalid or denied capability response.
    pub const CAP_INVALID_RESPONSE: &str = "TB-CAP-002";
    /// Runtime capability protocol: capability denied by policy/host.
    pub const CAP_DENIED: &str = "TB-CAP-003";

    /// Runtime limit/fuel event.
    pub const LIMIT_EXCEEDED: &str = "TB-LIMIT-001";

    /// Static validation: circular dependency (cycle) detected.
    pub const VAL_CYCLE: &str = "TB-VAL-001";
    /// Static validation: huge or unbounded range reference (warning).
    pub const VAL_HUGE_RANGE: &str = "TB-VAL-002";
    /// Static validation: volatile or dynamic reference (warning).
    pub const VAL_VOLATILE_DYNAMIC: &str = "TB-VAL-003";
    /// Static validation: capability-gated function reference (warning).
    pub const VAL_CAPABILITY_FUNCTION: &str = "TB-VAL-004";
    /// Static validation: external workbook reference is never followed (warning).
    pub const VAL_EXTERNAL_LINK: &str = "TB-VAL-005";
    /// Static validation: array/data-table/spill limitation (warning/error).
    pub const VAL_ARRAY_LIMITATION: &str = "TB-VAL-006";
    /// Static validation: duplicate defined name/table in the semantic model.
    pub const VAL_DUPLICATE_NAME: &str = "TB-VAL-007";
    /// Static validation: potential dynamic-array spill obstruction.
    pub const VAL_SPILL_CONFLICT: &str = "TB-VAL-008";

    /// Reference-consistency lint: formula references an empty cell.
    pub const LINT_EMPTY_CELL_REFERENCE: &str = "TB-LINT-001";
    /// Reference-consistency lint: reference lies outside the sheet's used range.
    pub const LINT_OUTSIDE_USED_RANGE: &str = "TB-LINT-002";
    /// Reference-consistency lint: adjacent formula pattern differs from neighbors.
    pub const LINT_INCONSISTENT_PATTERN: &str = "TB-LINT-003";
    /// Reference-consistency lint: formula references its own cell.
    pub const LINT_SELF_REFERENCE: &str = "TB-LINT-004";
    /// Reference-consistency lint: suspicious hard-coded constants beside formulas.
    pub const LINT_HARD_CODED_CONSTANT: &str = "TB-LINT-005";

    /// Post-calc analysis: root-cause error-valued cell.
    pub const ERR_ROOT_CAUSE: &str = "TB-ERR-001";
    /// Post-calc analysis: propagated error-valued cell.
    pub const ERR_PROPAGATED: &str = "TB-ERR-002";
    /// Post-calc analysis: circular-reference error cell.
    pub const ERR_CYCLE: &str = "TB-ERR-003";
    /// Post-calc analysis: output binding resolves to an Excel error.
    pub const ERR_OUTPUT: &str = "TB-ERR-004";
    /// Post-calc analysis: output binding failed typed conversion.
    pub const ERR_OUTPUT_CONVERSION: &str = "TB-ERR-005";
}

/// Validation errors for the runtime's typed boundary conversions.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ConversionError {
    /// A host numeric value was `NaN` or infinite.
    NonFiniteNumber,
    /// A host integer exceeded Excel's exact integer range (`±2^53`).
    IntegerOutOfRange {
        /// Rejected integer value.
        value: i64,
    },
    /// A numeric value expected to be an integer had a fractional part or was
    /// outside the integer range.
    NotAnInteger {
        /// Rejected number.
        value: f64,
    },
    /// A value had a different scalar type than declared by the binding/spec.
    TypeMismatch {
        /// Declared type description.
        expected: String,
        /// Actual value kind name.
        actual: &'static str,
    },
    /// A scalar/matrix shape did not match the expected shape or target grid.
    ShapeMismatch {
        /// Expected shape description.
        expected: String,
        /// Actual shape description.
        actual: String,
    },
    /// A matrix had invalid dimensions or element count.
    MatrixShape {
        /// Declared row count.
        rows: usize,
        /// Declared column count.
        cols: usize,
        /// Supplied value count.
        values: usize,
    },
    /// A matrix row had a different width than the first row.
    RaggedMatrix {
        /// One-based row index of the offending row.
        row: usize,
        /// Expected width.
        expected: usize,
        /// Actual width.
        actual: usize,
    },
    /// A matrix with zero rows or zero columns was requested.
    EmptyMatrix,
    /// A matrix exceeded the configured array-cell limit.
    MatrixLimitExceeded {
        /// Requested number of cells.
        cells: u64,
        /// Configured maximum.
        limit: u64,
    },
    /// A value violated a declared binding/spec constraint.
    ConstraintViolation {
        /// Stable rule name (`min`, `max`, `min_length`, `max_length`,
        /// `allowed_values`).
        rule: &'static str,
        /// Human-readable explanation.
        message: String,
    },
    /// A date conversion failed for the workbook's date system.
    Date(DateError),
    /// A constraint definition itself was invalid (for example `min > max`).
    InvalidConstraintDefinition {
        /// Human-readable explanation.
        reason: String,
    },
    /// A value kind cannot be converted to an Excel cell scalar (for example a
    /// form map or blob supplied for a cell target).
    UnsupportedValue {
        /// Value kind name.
        kind: &'static str,
    },
    /// A structured form response omitted a required field.
    FormFieldMissing {
        /// Missing field name.
        field: String,
    },
    /// A structured form response supplied an unknown field.
    FormFieldUnexpected {
        /// Unexpected field name.
        field: String,
    },
    /// A structured form field value failed validation.
    FormFieldInvalid {
        /// Field name.
        field: String,
        /// Underlying conversion error.
        error: Box<Self>,
    },
    /// A blob exceeded the configured size limit.
    BlobTooLarge {
        /// Observed size in bytes.
        size: u64,
        /// Configured maximum in bytes.
        limit: u64,
    },
    /// A message-button response was not a valid button id or index.
    InvalidMessageButton {
        /// Offending response description.
        value: String,
    },
}

impl fmt::Display for ConversionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFiniteNumber => {
                formatter.write_str("numeric value must be finite (no NaN or infinity)")
            }
            Self::IntegerOutOfRange { value } => {
                write!(
                    formatter,
                    "integer {value} exceeds Excel's exact integer range"
                )
            }
            Self::NotAnInteger { value } => {
                write!(formatter, "number {value} is not an integer")
            }
            Self::TypeMismatch { expected, actual } => {
                write!(formatter, "expected {expected}, got {actual}")
            }
            Self::ShapeMismatch { expected, actual } => {
                write!(formatter, "expected shape {expected}, got {actual}")
            }
            Self::MatrixShape { rows, cols, values } => write!(
                formatter,
                "matrix dimensions {rows}x{cols} require {} values, got {values}",
                rows.saturating_mul(*cols)
            ),
            Self::RaggedMatrix {
                row,
                expected,
                actual,
            } => write!(
                formatter,
                "matrix row {row} has {actual} columns; expected {expected}"
            ),
            Self::EmptyMatrix => {
                formatter.write_str("matrix must have at least one row and column")
            }
            Self::MatrixLimitExceeded { cells, limit } => {
                write!(formatter, "matrix of {cells} cells exceeds limit {limit}")
            }
            Self::ConstraintViolation { rule, message } => {
                write!(formatter, "constraint '{rule}' violated: {message}")
            }
            Self::Date(error) => write!(formatter, "date conversion failed: {error}"),
            Self::InvalidConstraintDefinition { reason } => {
                write!(formatter, "invalid constraint definition: {reason}")
            }
            Self::UnsupportedValue { kind } => {
                write!(
                    formatter,
                    "value of kind {kind} cannot be used as a cell value"
                )
            }
            Self::FormFieldMissing { field } => {
                write!(formatter, "required form field '{field}' is missing")
            }
            Self::FormFieldUnexpected { field } => {
                write!(formatter, "unexpected form field '{field}'")
            }
            Self::FormFieldInvalid { field, error } => {
                write!(formatter, "invalid form field '{field}': {error}")
            }
            Self::BlobTooLarge { size, limit } => {
                write!(formatter, "blob of {size} bytes exceeds limit {limit}")
            }
            Self::InvalidMessageButton { value } => {
                write!(formatter, "invalid message-button response {value}")
            }
        }
    }
}

impl std::error::Error for ConversionError {}

impl From<DateError> for ConversionError {
    fn from(error: DateError) -> Self {
        Self::Date(error)
    }
}

impl From<teburu_core::ValueError> for ConversionError {
    fn from(_: teburu_core::ValueError) -> Self {
        Self::NonFiniteNumber
    }
}

impl ConversionError {
    /// Creates a constraint violation with a formatted message.
    #[must_use]
    pub fn constraint(rule: &'static str, message: impl Into<String>) -> Self {
        Self::ConstraintViolation {
            rule,
            message: message.into(),
        }
    }
}

/// Typed API errors returned by runtime construction and operations.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum RuntimeError {
    /// The supplied [`teburu_core::Limits`] failed validation.
    Limit(LimitError),
    /// A configured runtime resource limit was exceeded.
    LimitExceeded {
        /// Stable limit name.
        limit: &'static str,
        /// Observed/requested value.
        actual: u64,
        /// Configured maximum.
        maximum: u64,
    },
    /// A document construction or edit failed.
    Document(DocumentError),
    /// The binding manifest failed validation at construction.
    InvalidManifest {
        /// Field-level diagnostics explaining the rejection.
        diagnostics: Vec<Diagnostic>,
    },
    /// A workflow registration had invalid declared input specs.
    InvalidWorkflowSpec {
        /// Human-readable reason.
        reason: String,
    },
    /// An input binding name is not present in the manifest.
    UnknownInput {
        /// Requested input name.
        name: String,
    },
    /// An input name appeared more than once in a single batch.
    DuplicateInput {
        /// Duplicated input name.
        name: String,
    },
    /// A host input value failed conversion/constraint validation.
    InputConversion {
        /// Binding name.
        input: String,
        /// Conversion failure.
        error: ConversionError,
    },
    /// A formula cell cannot be overwritten by an input under the active
    /// protection policy.
    FormulaProtected {
        /// Binding or direct input name (empty for direct cell inputs).
        input: String,
        /// Sheet name.
        sheet: String,
        /// Cell address.
        cell: CellAddr,
    },
    /// An output binding name is not present in the manifest.
    UnknownOutput {
        /// Requested output name.
        name: String,
    },
    /// Reading an output failed typed conversion or shape validation.
    OutputConversion {
        /// Output binding name.
        output: String,
        /// Conversion failure.
        error: ConversionError,
    },
    /// An output was read while input changes have not been recalculated.
    OutputStale {
        /// Output binding name.
        output: String,
    },
    /// The cached calculation state is stale or absent.
    EvaluationStale,
    /// The calculation engine exhausted a resource limit.
    Eval(EvalError),
    /// A workflow name is not registered.
    UnknownWorkflow {
        /// Requested workflow name.
        name: String,
    },
    /// A workflow with the same name is already registered.
    DuplicateWorkflow {
        /// Duplicated workflow name.
        name: String,
    },
    /// A workflow run is already waiting for host input/capabilities.
    RunActive {
        /// Current session state name.
        state: &'static str,
    },
    /// No workflow run is active.
    NoActiveRun,
    /// A session operation is invalid for the current state.
    InvalidState {
        /// Human-readable reason.
        reason: String,
    },
    /// A response referenced a request id that is not pending and not in the
    /// current run's resolved history.
    UnknownRequest {
        /// Request id.
        id: String,
    },
    /// A request id was resolved by the wrong protocol method.
    RequestKindMismatch {
        /// Request id.
        id: String,
        /// Expected request kind (`"input"` or `"capability"`).
        expected: &'static str,
    },
    /// A request id was already resolved with a different response.
    RequestAlreadyResolved {
        /// Request id.
        id: String,
    },
    /// A batch contained the same request id more than once.
    DuplicateResponse {
        /// Request id.
        id: String,
    },
    /// An input response failed validation against the pending request spec.
    InvalidResponse {
        /// Request id.
        id: String,
        /// Conversion/validation error.
        error: ConversionError,
    },
    /// A capability response did not match the pending request.
    InvalidCapabilityResponse {
        /// Request id.
        id: String,
        /// Human-readable reason.
        reason: String,
    },
    /// A workflow emitted duplicate or invalid request ids.
    InvalidWorkflowRequest {
        /// Request id.
        id: String,
        /// Human-readable reason.
        reason: String,
    },
    /// The bounded message output limit was exceeded.
    MessageLimitExceeded {
        /// Configured maximum messages per run.
        maximum: usize,
    },
    /// The bounded workflow step/auto-resolution loop limit was exceeded.
    WorkflowIterationLimitExceeded {
        /// Configured maximum iterations.
        limit: usize,
    },
    /// A direct cell input failed validation.
    InvalidCellInput {
        /// Sheet name.
        sheet: String,
        /// Cell address.
        cell: CellAddr,
        /// Conversion/validation failure.
        error: ConversionError,
    },
}

impl fmt::Display for RuntimeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Limit(error) => write!(formatter, "{error}"),
            Self::LimitExceeded {
                limit,
                actual,
                maximum,
            } => write!(
                formatter,
                "resource limit '{limit}' exceeded: {actual} > {maximum}"
            ),
            Self::Document(error) => write!(formatter, "document error: {error}"),
            Self::InvalidManifest { diagnostics } => {
                write!(
                    formatter,
                    "binding manifest validation failed with {} error(s)",
                    diagnostics
                        .iter()
                        .filter(|diagnostic| diagnostic.is_error())
                        .count()
                )
            }
            Self::InvalidWorkflowSpec { reason } => {
                write!(formatter, "invalid workflow input specification: {reason}")
            }
            Self::UnknownInput { name } => write!(formatter, "unknown input binding {name:?}"),
            Self::DuplicateInput { name } => {
                write!(
                    formatter,
                    "input {name:?} supplied more than once in a batch"
                )
            }
            Self::InputConversion { input, error } => {
                write!(formatter, "input {input:?} conversion failed: {error}")
            }
            Self::FormulaProtected { input, sheet, cell } => {
                if input.is_empty() {
                    write!(
                        formatter,
                        "cell {sheet}!{cell} contains a formula and cannot be overwritten"
                    )
                } else {
                    write!(
                        formatter,
                        "input {input:?} targets formula cell {sheet}!{cell} and overwrite is not allowed"
                    )
                }
            }
            Self::UnknownOutput { name } => write!(formatter, "unknown output binding {name:?}"),
            Self::OutputConversion { output, error } => {
                write!(formatter, "output {output:?} conversion failed: {error}")
            }
            Self::OutputStale { output } => {
                write!(
                    formatter,
                    "output {output:?} is stale; recalculate before reading"
                )
            }
            Self::EvaluationStale => {
                formatter.write_str("calculation results are stale or not yet computed")
            }
            Self::Eval(error) => write!(formatter, "calculation error: {error}"),
            Self::UnknownWorkflow { name } => write!(formatter, "unknown workflow {name:?}"),
            Self::DuplicateWorkflow { name } => {
                write!(formatter, "workflow {name:?} is already registered")
            }
            Self::RunActive { state } => {
                write!(formatter, "cannot start run while session is {state}")
            }
            Self::NoActiveRun => formatter.write_str("no workflow run is active"),
            Self::InvalidState { reason } => write!(formatter, "invalid session state: {reason}"),
            Self::UnknownRequest { id } => write!(formatter, "unknown request id {id:?}"),
            Self::RequestKindMismatch { id, expected } => {
                write!(
                    formatter,
                    "request {id:?} is not a pending {expected} request"
                )
            }
            Self::RequestAlreadyResolved { id } => {
                write!(
                    formatter,
                    "request {id:?} was already resolved with a different response"
                )
            }
            Self::DuplicateResponse { id } => {
                write!(
                    formatter,
                    "response for request {id:?} supplied more than once"
                )
            }
            Self::InvalidResponse { id, error } => {
                write!(formatter, "invalid response for request {id:?}: {error}")
            }
            Self::InvalidCapabilityResponse { id, reason } => {
                write!(
                    formatter,
                    "invalid capability response for request {id:?}: {reason}"
                )
            }
            Self::InvalidWorkflowRequest { id, reason } => {
                write!(formatter, "invalid workflow request {id:?}: {reason}")
            }
            Self::MessageLimitExceeded { maximum } => {
                write!(formatter, "message output limit {maximum} exceeded")
            }
            Self::WorkflowIterationLimitExceeded { limit } => {
                write!(
                    formatter,
                    "workflow auto-resolution iteration limit {limit} exceeded"
                )
            }
            Self::InvalidCellInput { sheet, cell, error } => {
                write!(formatter, "invalid cell input at {sheet}!{cell}: {error}")
            }
        }
    }
}

impl std::error::Error for RuntimeError {}

impl From<LimitError> for RuntimeError {
    fn from(error: LimitError) -> Self {
        Self::Limit(error)
    }
}

impl From<DocumentError> for RuntimeError {
    fn from(error: DocumentError) -> Self {
        Self::Document(error)
    }
}

impl From<EvalError> for RuntimeError {
    fn from(error: EvalError) -> Self {
        Self::Eval(error)
    }
}
