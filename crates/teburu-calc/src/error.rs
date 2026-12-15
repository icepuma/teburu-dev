//! Typed evaluation errors and diagnostics.
//!
//! Excel error values (`#DIV/0!`, `#N/A`, ...) are represented as
//! [`crate::value::Value::Error`] data and never as API failures. The errors in
//! this module are *engine* failures:
//!
//! - [`EvalError`] reports exhausted resource budgets (fuel, array size,
//!   recursion depth) as typed API errors and can be converted to a stable
//!   [`Diagnostic`];
//! - [`FunctionError`] is the internal/public function-ABI return error that
//!   distinguishes an Excel error value (`Err(FunctionError::Excel(..))` is
//!   converted to `Value::Error` by the evaluator) from a hard engine limit
//!   (`Err(FunctionError::Eval(..))` propagates to the caller).
//!
//! Stable diagnostic codes are documented on the constants below.

use std::fmt;

use teburu_core::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticLocation};
use teburu_core::value::ExcelError;

/// Stable diagnostic code for exhausted evaluation fuel/steps.
pub const DIAG_FUEL_EXHAUSTED: &str = "TB-CALC-FUEL-EXHAUSTED";
/// Stable diagnostic code for an exceeded array cell budget.
pub const DIAG_ARRAY_LIMIT: &str = "TB-CALC-ARRAY-LIMIT";
/// Stable diagnostic code for an exceeded recursion/depth budget.
pub const DIAG_RECURSION_LIMIT: &str = "TB-CALC-RECURSION-LIMIT";
/// Stable diagnostic code for a circular cell/name dependency.
pub const DIAG_CYCLE: &str = "TB-CALC-CYCLE";
/// Stable diagnostic code for a function invoked with a wrong argument count.
pub const DIAG_FUNCTION_ARITY: &str = "TB-CALC-FUNCTION-ARITY";
/// Stable diagnostic code for an unsupported/opaque runtime construct.
pub const DIAG_UNSUPPORTED: &str = "TB-CALC-UNSUPPORTED";
/// Stable diagnostic code for a dynamic-array spill blocked by an obstruction.
pub const DIAG_SPILL_OBSTRUCTED: &str = "TB-CALC-SPILL-OBSTRUCTED";
/// Stable diagnostic code for a spill blocked by the configured spill-cell budget.
pub const DIAG_SPILL_LIMIT: &str = "TB-CALC-SPILL-LIMIT";
/// Stable diagnostic code for a `#` spill reference whose anchor does not spill.
pub const DIAG_SPILL_NOT_SPILLED: &str = "TB-CALC-SPILL-NOT-SPILLED";
/// Stable diagnostic code for exhausting the bounded dynamic-reference passes.
pub const DIAG_DYNAMIC_PASS_LIMIT: &str = "TB-CALC-DYNAMIC-PASS-LIMIT";
/// Stable diagnostic code for exhausting the bounded spill/dependency
/// stabilization passes.
pub const DIAG_STABILIZATION_LIMIT: &str = "TB-CALC-STABILIZATION-LIMIT";
/// Stable diagnostic code for an iterative-calculation SCC that did not
/// converge within `iterateCount`.
pub const DIAG_ITERATIVE_MAX_ITERATIONS: &str = "TB-CALC-ITERATIVE-MAX-ITERATIONS";
/// Stable diagnostic code for an oscillating iterative-calculation SCC.
pub const DIAG_ITERATIVE_OSCILLATION: &str = "TB-CALC-ITERATIVE-OSCILLATION";
/// Stable diagnostic code for a host capability that is absent or denied.
pub const DIAG_CAPABILITY_UNAVAILABLE: &str = "TB-CALC-CAPABILITY-UNAVAILABLE";
/// Stable diagnostic code for a bounded engine resource limit (regex, XML,
/// transport payloads, and similar deterministic caps).
pub const DIAG_RESOURCE_LIMIT: &str = "TB-CALC-RESOURCE-LIMIT";

/// Typed evaluation budget error.
///
/// These are API-level failures (as opposed to Excel error values stored in
/// [`crate::value::Value::Error`]) and carry the configured limit that was
/// exceeded so callers can report deterministic diagnostics.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum EvalError {
    /// Evaluation fuel/steps were exhausted.
    FuelExhausted {
        /// Configured maximum number of steps.
        limit: u64,
    },
    /// A runtime array would exceed `Limits::max_array_cells`.
    ArrayLimitExceeded {
        /// Requested number of array cells.
        cells: u64,
        /// Configured maximum number of array cells.
        limit: u64,
    },
    /// Expression, lambda-call, or dependency recursion exceeded the limit.
    RecursionLimitExceeded {
        /// Configured maximum depth.
        limit: u32,
    },
    /// A bounded engine resource (regex steps/input, XML nodes/depth,
    /// transport payload size, solver iterations) exceeded its deterministic
    /// cap.
    ResourceLimitExceeded {
        /// Stable identifier of the limited resource (for example
        /// `"regex_steps"` or `"xml_depth"`).
        resource: &'static str,
        /// Configured cap.
        limit: u64,
    },
}

impl EvalError {
    /// Returns the stable machine-readable diagnostic code for this error.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::FuelExhausted { .. } => DIAG_FUEL_EXHAUSTED,
            Self::ArrayLimitExceeded { .. } => DIAG_ARRAY_LIMIT,
            Self::RecursionLimitExceeded { .. } => DIAG_RECURSION_LIMIT,
            Self::ResourceLimitExceeded { .. } => DIAG_RESOURCE_LIMIT,
        }
    }

    /// Returns the diagnostic category for this error.
    #[must_use]
    pub const fn category(&self) -> DiagnosticCategory {
        DiagnosticCategory::Limit
    }

    /// Creates a diagnostic describing this error at `location`.
    #[must_use]
    pub fn to_diagnostic(&self, location: DiagnosticLocation) -> Diagnostic {
        Diagnostic::error(self.code(), self.category(), self.to_string(), location)
    }
}

impl fmt::Display for EvalError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FuelExhausted { limit } => {
                write!(formatter, "evaluation fuel exhausted (limit {limit} steps)")
            }
            Self::ArrayLimitExceeded { cells, limit } => {
                write!(
                    formatter,
                    "array size {cells} cells exceeds configured limit {limit}"
                )
            }
            Self::RecursionLimitExceeded { limit } => {
                write!(
                    formatter,
                    "evaluation recursion depth exceeds limit {limit}"
                )
            }
            Self::ResourceLimitExceeded { resource, limit } => {
                write!(
                    formatter,
                    "resource limit exceeded for {resource} (limit {limit})"
                )
            }
        }
    }
}

impl std::error::Error for EvalError {}

/// Error returned by a worksheet function implementation.
///
/// A function can fail with an Excel error value (returned as
/// [`FunctionError::Excel`], which the evaluator converts into
/// [`crate::value::Value::Error`]) or with a hard engine limit
/// ([`FunctionError::Eval`], which aborts evaluation with an [`EvalError`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FunctionError {
    /// Excel error value produced by the function.
    Excel(ExcelError),
    /// Engine/resource error that must propagate to the evaluator caller.
    Eval(EvalError),
}

impl FunctionError {
    /// Creates an Excel error result.
    #[must_use]
    pub const fn excel(error: ExcelError) -> Self {
        Self::Excel(error)
    }

    /// Creates a hard evaluation error result.
    #[must_use]
    pub const fn eval(error: EvalError) -> Self {
        Self::Eval(error)
    }
}

impl From<ExcelError> for FunctionError {
    fn from(error: ExcelError) -> Self {
        Self::Excel(error)
    }
}

impl From<EvalError> for FunctionError {
    fn from(error: EvalError) -> Self {
        Self::Eval(error)
    }
}

impl fmt::Display for FunctionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Excel(error) => write!(formatter, "{error}"),
            Self::Eval(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for FunctionError {}

/// Convenience result alias for function implementations.
pub type FunctionResult<T> = Result<T, FunctionError>;
