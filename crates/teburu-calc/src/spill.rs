//! Dynamic-array spill metadata and layout types.
//!
//! A dynamic-array result at an anchor cell is materialized over a rectangular
//! range starting at the anchor. The anchor holds the top-left scalar value and
//! each remaining cell in the range is an owned spill child. If any target cell
//! holds a value/formula, an overlay, or is owned by another spill, the anchor
//! evaluates to `#SPILL!` and the intended spill range is recorded as
//! obstructed for diagnostics and tracing.
//!
//! # Excel-parity notes
//!
//! - `#SPILL!` is used for obstructions, off-sheet ranges, and exhausted spill
//!   budgets; Excel distinguishes some of these cases in UI messaging only.
//! - Deterministic calculation order decides which spill wins when two dynamic
//!   arrays would overlap without either anchor lying inside the other range.
//!   This corner is documented as an unverified parity area.

use teburu_core::address::RangeRef;
use teburu_core::ids::SheetId;

use crate::eval::CellKey;

/// Status of an attempted dynamic-array spill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SpillStatus {
    /// The array successfully spilled into its target range.
    Spilled,
    /// The spill was blocked by an occupied target cell, an overlay, another
    /// spill, or an off-sheet target.
    Obstructed,
    /// The spill exceeded the configured total spill-cell budget.
    LimitExceeded,
}

impl SpillStatus {
    /// Returns the stable lowercase identifier for this status.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Spilled => "spilled",
            Self::Obstructed => "obstructed",
            Self::LimitExceeded => "limit_exceeded",
        }
    }
}

/// Describes one dynamic-array anchor's intended/actual spill layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpillInfo {
    /// Owning sheet identifier.
    pub sheet_id: SheetId,
    /// Canonical sheet name.
    pub sheet_name: String,
    /// Anchor cell address (top-left of the array result).
    pub anchor: teburu_core::address::CellAddr,
    /// Intended spill rectangle including the anchor cell. For off-sheet
    /// attempts this is the single anchor cell while `rows`/`cols` retain the
    /// attempted dimensions.
    pub bounds: RangeRef,
    /// Number of rows in the array result.
    pub rows: u32,
    /// Number of columns in the array result.
    pub cols: u32,
    /// Spill status.
    pub status: SpillStatus,
    /// First obstructing cell in row-major order, when known.
    pub obstructed_by: Option<teburu_core::address::CellAddr>,
}

impl SpillInfo {
    /// Returns whether the array spilled successfully.
    #[must_use]
    pub const fn is_spilled(&self) -> bool {
        matches!(self.status, SpillStatus::Spilled)
    }

    /// Returns the number of owned child cells (excluding the anchor).
    #[must_use]
    pub const fn child_count(&self) -> u64 {
        (self.rows as u64)
            .saturating_mul(self.cols as u64)
            .saturating_sub(1)
    }
}

/// Internal spill layout accumulated by one evaluator pass or incremental
/// session state.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct SpillState {
    /// Spill information keyed by anchor cell.
    pub(crate) anchors: std::collections::BTreeMap<CellKey, SpillInfo>,
    /// Values of owned spill child cells keyed by cell.
    pub(crate) child_values: std::collections::BTreeMap<CellKey, crate::value::Value>,
    /// Owner anchor for each owned spill child cell.
    pub(crate) child_owner: std::collections::BTreeMap<CellKey, CellKey>,
}
