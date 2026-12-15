//! Bounded evaluation traces and dynamic dependency edges.
//!
//! Traces are deterministic, serializable data values exposed through
//! [`crate::workbook_eval::WorkbookEvaluation`] and the incremental session API.
//! Collection is bounded by [`crate::engine::EngineOptions::max_trace_entries`];
//! once the budget is reached entries are dropped and `truncated` becomes true.
//! The default profile collects a small bounded trace at low overhead; callers
//! can disable tracing in [`crate::engine::EngineOptions`].

use std::collections::BTreeMap;

use teburu_core::address::RangeRef;
use teburu_core::ids::SheetId;

use crate::eval::CellKey;

/// A bounded precedent referenced by a formula evaluation.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PrecedentTrace {
    /// Referenced sheet identifier.
    pub sheet_id: SheetId,
    /// Canonical referenced sheet name.
    pub sheet_name: String,
    /// Referenced range; a single-cell range models a direct cell precedent.
    pub bounds: RangeRef,
}

/// A resolved dynamic reference (for example `INDIRECT`/`OFFSET`) used by a
/// formula cell.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DynamicReferenceTrace {
    /// Canonical dynamic function name (`INDIRECT` or `OFFSET`).
    pub function: String,
    /// Referenced sheet identifier.
    pub sheet_id: SheetId,
    /// Canonical referenced sheet name.
    pub sheet_name: String,
    /// Resolved reference geometry.
    pub bounds: RangeRef,
}

/// A dynamic dependency edge from a dependent formula cell to a resolved range.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DynamicEdge {
    /// Formula cell whose evaluation resolved the dynamic reference.
    pub dependent: CellKey,
    /// Canonical dynamic function name.
    pub function: String,
    /// Referenced sheet identifier.
    pub sheet_id: SheetId,
    /// Canonical referenced sheet name.
    pub sheet_name: String,
    /// Resolved reference geometry.
    pub bounds: RangeRef,
}

/// Bounded trace information collected for one evaluated cell.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CellTrace {
    /// Resolved precedent references/cells used during evaluation (bounded).
    pub precedents: Vec<PrecedentTrace>,
    /// Resolved dynamic references (bounded).
    pub dynamic_references: Vec<DynamicReferenceTrace>,
    /// Spill anchors referenced through `#` in this formula (bounded).
    pub spill_references: Vec<CellKey>,
    /// Spill anchor cell whose owned spill child was read, when applicable.
    pub spill_owner: Option<CellKey>,
    /// This cell's spill layout when it is a dynamic-array anchor.
    pub spill_range: Option<RangeRef>,
    /// Whether this cell belongs to a circular dependency component.
    pub cycle: bool,
    /// Whether trace information for this cell was truncated.
    pub truncated: bool,
}

/// A circular dependency component discovered in the calculation graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleTrace {
    /// Deterministic sorted SCC members.
    pub members: Vec<CellKey>,
    /// Whether the cycle was evaluated iteratively.
    pub iterative: bool,
    /// Whether iterative calculation converged, when iterative.
    pub converged: Option<bool>,
}

/// Bounded trace for one workbook evaluation.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EvaluationTrace {
    /// Per-cell trace records keyed deterministically.
    pub cells: BTreeMap<CellKey, CellTrace>,
    /// Circular dependency components (including non-iterative cycles).
    pub cycles: Vec<CycleTrace>,
    /// Number of outer passes run while resolving dynamic references/spills.
    pub passes: u32,
    /// Number of dynamic-edge/style passes that changed graph state.
    pub dynamic_passes: u32,
    /// Number of spill/stabilization passes that changed graph state.
    pub stabilization_passes: u32,
    /// Configured trace-entry cap.
    pub max_entries: usize,
    /// Whether any trace data was dropped due to caps.
    pub truncated: bool,
}

impl EvaluationTrace {
    /// Returns the trace for `key`, if retained.
    #[must_use]
    pub fn cell(&self, key: &CellKey) -> Option<&CellTrace> {
        self.cells.get(key)
    }

    /// Returns whether no trace cells or cycles were recorded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty() && self.cycles.is_empty()
    }
}
