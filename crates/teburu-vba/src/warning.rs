//! Non-fatal diagnostics collected while tolerantly parsing a VBA project.

/// Maximum number of warnings retained in a project parse result.
pub(crate) const MAX_WARNINGS: usize = 128;

/// A non-fatal diagnostic discovered while parsing project metadata.
///
/// Warnings describe tolerated oddities such as unknown directory records,
/// malformed optional protection fields, or replacement characters introduced
/// while decoding legacy code pages. Structural failures are reported as
/// [`crate::VbaError`] instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VbaWarning {
    /// Stable machine-oriented warning code.
    pub code: &'static str,
    /// Human-readable explanation.
    pub message: String,
    /// Optional byte offset in the affected stream.
    pub offset: Option<u32>,
}

impl VbaWarning {
    /// Creates a warning.
    #[must_use]
    pub(crate) fn new(
        code: &'static str,
        message: impl Into<String>,
        offset: Option<usize>,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            offset: offset.map(|value| u32::try_from(value).unwrap_or(u32::MAX)),
        }
    }
}

pub(crate) fn push_warning(warnings: &mut Vec<VbaWarning>, warning: VbaWarning) {
    if warnings.len() < MAX_WARNINGS {
        warnings.push(warning);
    }
}
