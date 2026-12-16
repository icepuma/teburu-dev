use super::{PendingRequest, ValueError, error_number, fmt, vba_error_description};

/// Typed interpreter error/diagnostic.
#[derive(Debug, Clone, PartialEq)]
pub enum RuntimeError {
    /// Catchable VBA runtime error (assignable to the `Err` object).
    Vba {
        /// VBA error number.
        number: i32,
        /// Description text.
        description: String,
        /// Optional `Err.Source` value.
        source: Option<String>,
    },
    /// OS/sandbox-denied construct (never catchable).
    Denied {
        /// Stable diagnostic code.
        code: &'static str,
        /// Blocked construct name.
        construct: String,
        /// Explanation.
        detail: String,
    },
    /// Unsupported or unavailable feature/capability (never catchable).
    Unsupported {
        /// Stable diagnostic code.
        code: &'static str,
        /// Feature/capability name.
        feature: String,
        /// Explanation.
        detail: String,
    },
    /// Undefined identifier under `Option Explicit` or unresolved lookup.
    UndefinedName {
        /// Identifier text.
        name: String,
    },
    /// Fuel/step limit exhausted.
    FuelExhausted {
        /// Configured step limit.
        limit: u64,
    },
    /// Procedure call depth limit exhausted.
    CallDepthExceeded {
        /// Configured depth limit.
        limit: usize,
    },
    /// Array allocation limit exceeded.
    ArrayLimitExceeded {
        /// Requested cells.
        cells: usize,
        /// Configured limit.
        limit: usize,
    },
    /// String size limit exceeded.
    StringLimitExceeded {
        /// Requested/observed byte length.
        bytes: usize,
        /// Configured limit.
        limit: usize,
    },
    /// Object heap limit exceeded.
    ObjectLimitExceeded {
        /// Configured limit.
        limit: usize,
    },
    /// Execution suspended pending a host request (future resume bridge).
    Suspended(PendingRequest),
}

impl RuntimeError {
    /// Returns the stable diagnostic code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Vba { .. } => "vba.runtime.vba_error",
            Self::Denied { code, .. } | Self::Unsupported { code, .. } => code,
            Self::UndefinedName { .. } => "vba.runtime.undefined_name",
            Self::FuelExhausted { .. } => "vba.runtime.fuel_exhausted",
            Self::CallDepthExceeded { .. } => "vba.runtime.call_depth_exceeded",
            Self::ArrayLimitExceeded { .. } => "vba.runtime.array_limit_exceeded",
            Self::StringLimitExceeded { .. } => "vba.runtime.string_limit_exceeded",
            Self::ObjectLimitExceeded { .. } => "vba.runtime.object_limit_exceeded",
            Self::Suspended(_) => "vba.runtime.suspended",
        }
    }

    /// Returns the VBA error number for catchable errors.
    #[must_use]
    pub const fn vba_number(&self) -> Option<i32> {
        match self {
            Self::Vba { number, .. } => Some(*number),
            _ => None,
        }
    }

    /// Constructs a catchable VBA error.
    #[must_use]
    pub fn vba(number: i32, description: impl Into<String>) -> Self {
        Self::Vba {
            number,
            description: description.into(),
            source: None,
        }
    }

    /// Constructs a catchable VBA error with explicit description.
    #[must_use]
    pub fn vba_error(number: i32) -> Self {
        Self::Vba {
            number,
            description: vba_error_description(number),
            source: None,
        }
    }

    /// Whether this error can be caught by `On Error`.
    #[must_use]
    pub const fn is_catchable(&self) -> bool {
        matches!(self, Self::Vba { .. })
    }
}

impl fmt::Display for RuntimeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Vba {
                number,
                description,
                source,
            } => {
                if let Some(source) = source {
                    write!(formatter, "error {number} ({source}): {description}")
                } else {
                    write!(formatter, "error {number}: {description}")
                }
            }
            Self::Denied {
                code,
                construct,
                detail,
            } => write!(formatter, "{code}: {construct}: {detail}"),
            Self::Unsupported {
                code,
                feature,
                detail,
            } => write!(formatter, "{code}: {feature}: {detail}"),
            Self::UndefinedName { name } => {
                write!(
                    formatter,
                    "vba.runtime.undefined_name: '{name}' is not defined"
                )
            }
            Self::FuelExhausted { limit } => {
                write!(formatter, "vba.runtime.fuel_exhausted: limit {limit}")
            }
            Self::CallDepthExceeded { limit } => {
                write!(formatter, "vba.runtime.call_depth_exceeded: limit {limit}")
            }
            Self::ArrayLimitExceeded { cells, limit } => {
                write!(
                    formatter,
                    "vba.runtime.array_limit_exceeded: {cells} > {limit}"
                )
            }
            Self::StringLimitExceeded { bytes, limit } => {
                write!(
                    formatter,
                    "vba.runtime.string_limit_exceeded: {bytes} > {limit}"
                )
            }
            Self::ObjectLimitExceeded { limit } => {
                write!(
                    formatter,
                    "vba.runtime.object_limit_exceeded: limit {limit}"
                )
            }
            Self::Suspended(request) => {
                write!(
                    formatter,
                    "vba.runtime.suspended: {} ({:?})",
                    request.prompt, request.kind
                )
            }
        }
    }
}

impl std::error::Error for RuntimeError {}

impl From<ValueError> for RuntimeError {
    fn from(error: ValueError) -> Self {
        Self::Vba {
            number: error.number,
            description: error.message,
            source: None,
        }
    }
}

impl From<std::cell::BorrowMutError> for RuntimeError {
    fn from(_: std::cell::BorrowMutError) -> Self {
        Self::Vba {
            number: error_number::INVALID_CALL,
            description: "recursive array/object mutation".to_string(),
            source: None,
        }
    }
}
