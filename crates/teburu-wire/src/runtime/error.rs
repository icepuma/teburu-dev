//! Typed errors for runtime wire schemas and codecs.

use std::fmt;

use teburu_core::diagnostic::Diagnostic;

use crate::base64::Base64Error;
use crate::json::JsonError;

/// Error returned by runtime manifest, protocol, session, and validation wire
/// codecs.
///
/// All decoding is fail-closed and atomic: malformed JSON, invalid Base64,
/// schema/version mismatches, unknown fields or variants, non-finite numbers,
/// invalid domain values, and inconsistent validation reports return a typed
/// error without partial results.
#[derive(Debug)]
pub enum RuntimeWireError {
    /// JSON parsing or canonical serialization failed.
    Json {
        /// Operation/context in which the failure occurred.
        context: &'static str,
        /// Underlying JSON error.
        source: JsonError,
    },
    /// Strict Base64 decoding failed.
    Base64 {
        /// Field or operation context.
        context: &'static str,
        /// Underlying Base64 error.
        source: Base64Error,
    },
    /// The schema identifier is not the expected runtime schema identifier.
    UnsupportedSchema {
        /// Runtime schema family that was being decoded.
        schema: &'static str,
        /// Schema identifier found in the input.
        found: String,
        /// Schema identifier expected by this implementation.
        expected: &'static str,
    },
    /// The schema version is newer than supported or has no migration path.
    UnsupportedSchemaVersion {
        /// Runtime schema family that was being decoded.
        schema: &'static str,
        /// Version found in the input.
        found: u64,
        /// Highest supported schema version.
        supported: u32,
    },
    /// The top-level document envelope is malformed (missing or mistyped
    /// header fields).
    MalformedDocument {
        /// Runtime schema family that was being decoded.
        schema: &'static str,
        /// Human-readable reason.
        reason: String,
    },
    /// A field or value is structurally valid JSON but violates the runtime
    /// wire/domain contract.
    InvalidValue {
        /// Record/field context.
        context: &'static str,
        /// Human-readable reason.
        reason: String,
    },
    /// Domain validation produced error diagnostics (for example a binding
    /// manifest with a reserved/duplicate name or invalid default).
    Validation {
        /// Record/field context.
        context: &'static str,
        /// Deterministic validation diagnostics.
        diagnostics: Vec<Diagnostic>,
    },
    /// A configured resource limit was exceeded.
    LimitExceeded {
        /// Stable limit name.
        limit: &'static str,
        /// Observed/requested value.
        actual: u64,
        /// Configured maximum.
        maximum: u64,
    },
    /// A floating-point value was `NaN` or infinite.
    NonFiniteNumber {
        /// Field/context that contained the non-finite value.
        context: &'static str,
    },
}

impl RuntimeWireError {
    /// Creates an [`Self::InvalidValue`] error.
    pub(crate) fn invalid(context: &'static str, reason: impl Into<String>) -> Self {
        Self::InvalidValue {
            context,
            reason: reason.into(),
        }
    }

    /// Creates a [`Self::MalformedDocument`] error.
    pub(crate) fn malformed(schema: &'static str, reason: impl Into<String>) -> Self {
        Self::MalformedDocument {
            schema,
            reason: reason.into(),
        }
    }
}

impl fmt::Display for RuntimeWireError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json { context, source } => write!(formatter, "{context}: {source}"),
            Self::Base64 { context, source } => write!(formatter, "{context}: {source}"),
            Self::UnsupportedSchema {
                schema,
                found,
                expected,
            } => write!(
                formatter,
                "unsupported {schema} schema identifier {found:?} (expected {expected:?})"
            ),
            Self::UnsupportedSchemaVersion {
                schema,
                found,
                supported,
            } => write!(
                formatter,
                "unsupported {schema} schema version {found} (highest supported is {supported})"
            ),
            Self::MalformedDocument { schema, reason } => {
                write!(formatter, "malformed {schema} document: {reason}")
            }
            Self::InvalidValue { context, reason } => {
                write!(formatter, "invalid {context}: {reason}")
            }
            Self::Validation {
                context,
                diagnostics,
            } => write!(
                formatter,
                "{context} failed validation with {} error(s)",
                diagnostics.iter().filter(|d| d.is_error()).count()
            ),
            Self::LimitExceeded {
                limit,
                actual,
                maximum,
            } => write!(
                formatter,
                "resource limit '{limit}' exceeded: {actual} > {maximum}"
            ),
            Self::NonFiniteNumber { context } => {
                write!(formatter, "{context} must be a finite number")
            }
        }
    }
}

impl std::error::Error for RuntimeWireError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Json { source, .. } => Some(source),
            Self::Base64 { source, .. } => Some(source),
            Self::UnsupportedSchema { .. }
            | Self::UnsupportedSchemaVersion { .. }
            | Self::MalformedDocument { .. }
            | Self::InvalidValue { .. }
            | Self::Validation { .. }
            | Self::LimitExceeded { .. }
            | Self::NonFiniteNumber { .. } => None,
        }
    }
}

impl From<JsonError> for RuntimeWireError {
    fn from(source: JsonError) -> Self {
        Self::Json {
            context: "runtime wire JSON",
            source,
        }
    }
}
