//! Workbook document errors and conversions.

use super::{
    AddressError, CellAddr, EditProtection, LimitError, RangeRef, SheetId, WorkbookError, fmt,
};

/// Errors produced by workbook document construction or mutations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentError {
    /// The supplied limits failed [`super::Limits::validate`].
    Limit(LimitError),
    /// The semantic workbook failed validation.
    Workbook(WorkbookError),
    /// A document edit referenced a sheet id that is not in the workbook.
    UnknownSheet {
        /// Missing sheet id.
        sheet: SheetId,
    },
    /// An A1 address string could not be parsed or was out of bounds.
    InvalidCellAddress {
        /// Rejected address text.
        address: String,
        /// Address parse error.
        error: AddressError,
    },
    /// A document or package resource budget was exceeded.
    ResourceLimitExceeded {
        /// Stable limit name.
        limit: &'static str,
        /// Observed/requested value.
        actual: u64,
        /// Configured maximum.
        maximum: u64,
    },
    /// The edit is unsupported or cannot be applied losslessly.
    UnsupportedEdit {
        /// Human-readable reason.
        reason: String,
    },
    /// A formula edit supplied empty or otherwise invalid formula text.
    InvalidFormula {
        /// Human-readable reason.
        reason: &'static str,
    },
    /// Structural workbook changes (row/column/sheet edits) are not supported.
    UnsupportedStructuralChange {
        /// Stable operation name.
        operation: &'static str,
    },
    /// The document revision counter would overflow `u64`.
    RevisionOverflow,
    /// Formula text exceeds [`super::MAX_FORMULA_TEXT_BYTES`].
    FormulaTooLong {
        /// Observed UTF-8 byte length.
        length: usize,
        /// Maximum allowed byte length.
        maximum: usize,
    },
    /// The workbook carries an edit-protection marker (signature/IRM/encryption)
    /// and edits are refused by default.
    WorkbookProtected {
        /// Detected protection state.
        protection: EditProtection,
    },
    /// A cell is owned by a dynamic-array spill range; only the spill anchor
    /// (via the spill-aware mutation API) may be edited.
    SpillOwnedCell {
        /// Owning sheet.
        sheet: SheetId,
        /// Attempted target cell.
        addr: CellAddr,
        /// Spill anchor cell.
        anchor: CellAddr,
        /// Declared spill range.
        range: RangeRef,
    },
    /// A shared-formula member could not be safely converted/edited because
    /// the shared group metadata is missing or inconsistent.
    SharedFormulaConflict {
        /// Owning sheet.
        sheet: SheetId,
        /// Target cell.
        addr: CellAddr,
        /// Stable reason description.
        reason: &'static str,
    },
}

impl fmt::Display for DocumentError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Limit(error) => write!(formatter, "{error}"),
            Self::Workbook(error) => write!(formatter, "{error}"),
            Self::UnknownSheet { sheet } => write!(formatter, "unknown sheet {sheet}"),
            Self::InvalidCellAddress { address, error } => {
                write!(formatter, "invalid cell address {address:?}: {error}")
            }
            Self::ResourceLimitExceeded {
                limit,
                actual,
                maximum,
            } => write!(
                formatter,
                "resource limit '{limit}' exceeded: {actual} > {maximum}"
            ),
            Self::UnsupportedEdit { reason } => write!(formatter, "unsupported edit: {reason}"),
            Self::InvalidFormula { reason } => write!(formatter, "invalid formula: {reason}"),
            Self::UnsupportedStructuralChange { operation } => write!(
                formatter,
                "unsupported structural change {operation:?} (structural edits are post-1.0)"
            ),
            Self::RevisionOverflow => formatter.write_str("document revision overflowed u64"),
            Self::FormulaTooLong { length, maximum } => write!(
                formatter,
                "formula text is {length} bytes, exceeding limit {maximum}"
            ),
            Self::WorkbookProtected { protection } => {
                write!(
                    formatter,
                    "workbook edits are blocked by protection state '{protection}'"
                )
            }
            Self::SpillOwnedCell {
                sheet,
                addr,
                anchor,
                range,
            } => write!(
                formatter,
                "cell {addr} on sheet {sheet} is owned by dynamic-array spill anchor {anchor} (range {range})"
            ),
            Self::SharedFormulaConflict {
                sheet,
                addr,
                reason,
            } => write!(
                formatter,
                "shared-formula edit conflict at {sheet}!{addr}: {reason}"
            ),
        }
    }
}

impl std::error::Error for DocumentError {}

impl DocumentError {
    /// Returns a stable machine-readable error code.
    #[must_use]
    pub const fn stable_code(&self) -> &'static str {
        match self {
            Self::Limit(_) => "document.limit",
            Self::Workbook(_) => "document.workbook_invalid",
            Self::UnknownSheet { .. } => "document.unknown_sheet",
            Self::InvalidCellAddress { .. } => "document.invalid_cell_address",
            Self::ResourceLimitExceeded { .. } => "document.resource_limit",
            Self::UnsupportedEdit { .. } => "document.unsupported_edit",
            Self::InvalidFormula { .. } => "document.invalid_formula",
            Self::UnsupportedStructuralChange { .. } => "document.unsupported_structural_change",
            Self::RevisionOverflow => "document.revision_overflow",
            Self::FormulaTooLong { .. } => "document.formula_too_long",
            Self::WorkbookProtected { .. } => "document.workbook_protected",
            Self::SpillOwnedCell { .. } => "document.spill_owned_cell",
            Self::SharedFormulaConflict { .. } => "document.shared_formula_conflict",
        }
    }
}

impl From<LimitError> for DocumentError {
    fn from(error: LimitError) -> Self {
        Self::Limit(error)
    }
}

impl From<WorkbookError> for DocumentError {
    fn from(error: WorkbookError) -> Self {
        Self::Workbook(error)
    }
}
