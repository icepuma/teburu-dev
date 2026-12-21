//! Calc-aware computation overlay for the deterministic property graph.
//!
//! [`WorkbookGraph`](crate::WorkbookGraph) projection from a workbook document
//! is purely static (AST-derived references, names, tables, external links).
//! This module defines the additive, deterministic **computation overlay** that
//! calc/runtime layers can merge into a projected graph after evaluation:
//!
//! - resolved dynamic dependency edges (`INDIRECT`/`OFFSET`) as additional
//!   `references` edges with `marker = "dynamic"` and
//!   `resolution = "resolved"`, `resolved_by_evaluation = true`;
//! - spill anchor -> range and anchor -> synthetic computed child cell
//!   relationships via the additive `spill` edge kind;
//! - per-cell provenance (`authored` vs `computed`), dirty flags, calculation
//!   revision/epoch, computed values, and dependency markers (dynamic,
//!   volatile, capability, host, external, unresolved, spill, error);
//! - workbook-level `calc_*` state properties.
//!
//! All overlay identifiers derive from the existing deterministic graph IDs
//! and edge ordinals; no randomized ordering is used. All overlay-added node
//! properties use the `calc_` prefix and overlay-added nodes/edges carry
//! `calc_overlay = true`, so merging an overlay is idempotent and can be
//! incrementally updated by stripping prior overlay records before applying a
//! new overlay. Base graph records and IDs remain unchanged.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use teburu_core::address::{CellAddr, RangeRef};
use teburu_core::ids::SheetId;
use teburu_core::value::ExcelError;

/// Prefix used for all additive overlay properties on graph nodes/edges.
pub const CALC_PROPERTY_PREFIX: &str = "calc_";

/// Property name marking an overlay-added node or edge.
pub const CALC_OVERLAY_PROPERTY: &str = "calc_overlay";

/// Cell key used by graph overlays: `(sheet_id, address)`.
pub type OverlayCellKey = (SheetId, CellAddr);

/// Marker/flag describing a dependency or computation characteristic of a
/// cell. Flags serialize as sorted lowercase strings in `calc_flags`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ComputationFlag {
    /// Formula contains a dynamic reference (`INDIRECT`/`OFFSET`).
    Dynamic,
    /// Formula uses a volatile function.
    Volatile,
    /// Formula requires a host capability function.
    Capability,
    /// Formula calls a host/custom/VBA UDF function.
    Host,
    /// Formula references an external workbook (never followed implicitly).
    External,
    /// Formula has an unresolved dependency target or is opaque.
    Unresolved,
    /// Cell is a dynamic-array spill anchor.
    SpillAnchor,
    /// Cell is an owned spill child.
    SpillChild,
    /// Computed value is an Excel error value.
    Error,
    /// Cell is marked dirty in the persisted calculation state.
    Dirty,
}

impl ComputationFlag {
    /// Stable lowercase tag used in graph properties/wire DTOs.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dynamic => "dynamic",
            Self::Volatile => "volatile",
            Self::Capability => "capability",
            Self::Host => "host",
            Self::External => "external",
            Self::Unresolved => "unresolved",
            Self::SpillAnchor => "spill_anchor",
            Self::SpillChild => "spill_child",
            Self::Error => "error",
            Self::Dirty => "dirty",
        }
    }

    /// Parses a flag tag, returning `None` for unknown values.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "dynamic" => Some(Self::Dynamic),
            "volatile" => Some(Self::Volatile),
            "capability" => Some(Self::Capability),
            "host" => Some(Self::Host),
            "external" => Some(Self::External),
            "unresolved" => Some(Self::Unresolved),
            "spill_anchor" => Some(Self::SpillAnchor),
            "spill_child" => Some(Self::SpillChild),
            "error" => Some(Self::Error),
            "dirty" => Some(Self::Dirty),
            _ => None,
        }
    }
}

impl fmt::Display for ComputationFlag {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Scalar computation value persisted in graph properties/calculation state.
#[derive(Debug, Clone, PartialEq)]
pub enum ScalarComputationValue {
    /// Blank/empty value.
    Empty,
    /// Finite numeric value.
    Number(f64),
    /// UTF-8 text value.
    Text(String),
    /// Boolean value.
    Bool(bool),
    /// Excel error value.
    Error(ExcelError),
}

impl ScalarComputationValue {
    /// Stable lowercase value-kind tag matching cell `*_value_kind` properties.
    #[must_use]
    pub const fn kind_str(&self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Number(_) => "number",
            Self::Text(_) => "text",
            Self::Bool(_) => "bool",
            Self::Error(_) => "error",
        }
    }

    /// Returns whether this is an Excel error value.
    #[must_use]
    pub const fn is_error(&self) -> bool {
        matches!(self, Self::Error(_))
    }

    /// Validates that numeric values are finite.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        match self {
            Self::Number(number) => number.is_finite(),
            _ => true,
        }
    }
}

/// Spill-anchor metadata mirrored on an anchor cell node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpillAnchorState {
    /// Intended/actual spill rectangle (including the anchor).
    pub bounds: RangeRef,
    /// Array row count.
    pub rows: u32,
    /// Array column count.
    pub cols: u32,
    /// Spill status (`spilled`, `obstructed`, `limit_exceeded`).
    pub status: String,
    /// First obstructing cell, if known.
    pub obstructed_by: Option<CellAddr>,
    /// Number of owned child cells (rows*cols-1).
    pub child_count: u64,
}

/// Persisted/overlay state for one cell.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CellComputationState {
    /// Whether the cell has authored workbook content (stored value/formula).
    pub authored: bool,
    /// Whether a computed result is associated with the cell.
    pub computed: bool,
    /// Whether the cell is dirty in the persisted state.
    pub dirty: bool,
    /// Computed scalar value when persisted (or `None` when omitted).
    pub computed_value: Option<ScalarComputationValue>,
    /// Sorted dependency/computation flags.
    pub flags: BTreeSet<ComputationFlag>,
    /// Dynamic function names (`INDIRECT`, `OFFSET`).
    pub dynamic_functions: Vec<String>,
    /// Volatile function names.
    pub volatile_functions: Vec<String>,
    /// Capability-gated function names.
    pub capability_functions: Vec<String>,
    /// Host/custom/VBA UDF function names.
    pub host_functions: Vec<String>,
    /// Number of unresolved dependency targets (bounded count).
    pub unresolved_references: usize,
    /// Owning spill anchor `(sheet_id, address)` when this cell is a spill child.
    pub spill_owner: Option<OverlayCellKey>,
    /// Spill anchor metadata when this cell is a spill anchor.
    pub spill_anchor: Option<SpillAnchorState>,
}

impl CellComputationState {
    /// Normalizes function-name lists (sorted/deduplicated) for deterministic
    /// persistence.
    pub fn normalize(&mut self) {
        for list in [
            &mut self.dynamic_functions,
            &mut self.volatile_functions,
            &mut self.capability_functions,
            &mut self.host_functions,
        ] {
            list.sort();
            list.dedup();
        }
        if self
            .computed_value
            .as_ref()
            .is_some_and(ScalarComputationValue::is_error)
        {
            self.flags.insert(ComputationFlag::Error);
        }
        if self.dirty {
            self.flags.insert(ComputationFlag::Dirty);
        }
        if self.spill_owner.is_some() {
            self.flags.insert(ComputationFlag::SpillChild);
        }
        if self.spill_anchor.is_some() {
            self.flags.insert(ComputationFlag::SpillAnchor);
        }
    }

    /// Returns whether this cell state carries valid finite numeric values.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.computed_value
            .as_ref()
            .is_none_or(ScalarComputationValue::is_valid)
    }
}

/// One owned spill child cell in an overlay.
#[derive(Debug, Clone, PartialEq)]
pub struct SpillChildState {
    /// Child cell address (excluding the anchor).
    pub address: CellAddr,
    /// Persisted computed value when values are persisted.
    pub value: Option<ScalarComputationValue>,
}

/// Spill layout record for one anchor cell.
#[derive(Debug, Clone, PartialEq)]
pub struct SpillOverlay {
    /// Owning sheet id.
    pub sheet_id: SheetId,
    /// Canonical sheet name.
    pub sheet_name: String,
    /// Anchor cell address.
    pub anchor: CellAddr,
    /// Intended/actual spill rectangle including anchor.
    pub bounds: RangeRef,
    /// Array rows.
    pub rows: u32,
    /// Array columns.
    pub cols: u32,
    /// Spill status (`spilled`, `obstructed`, `limit_exceeded`).
    pub status: String,
    /// First obstructing cell, if known.
    pub obstructed_by: Option<CellAddr>,
    /// Owned child cells in deterministic row-major order.
    pub children: Vec<SpillChildState>,
}

/// Resolved dynamic dependency edge (`INDIRECT`/`OFFSET`) from a formula cell
/// to a resolved workbook rectangle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicDependencyOverlay {
    /// Dependent formula cell.
    pub dependent_sheet_id: SheetId,
    /// Dependent formula address.
    pub dependent_address: CellAddr,
    /// Canonical dynamic function name (`INDIRECT` or `OFFSET`).
    pub function: String,
    /// Resolved target sheet id.
    pub target_sheet_id: SheetId,
    /// Canonical resolved target sheet name.
    pub target_sheet_name: String,
    /// Resolved target geometry.
    pub bounds: RangeRef,
}

/// Deterministic calculation overlay merged into a projected workbook graph.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GraphComputationOverlay {
    /// Document/session revision associated with the state.
    pub calculation_revision: u64,
    /// Monotonic calculation epoch/generation associated with the state.
    pub calculation_epoch: u64,
    /// Whether the state is marked dirty/stale.
    pub dirty: bool,
    /// Whether computed values are included in this overlay/state.
    pub computed_values_persisted: bool,
    /// Per-cell computation state in deterministic `(sheet_id, address)` order.
    pub cells: BTreeMap<OverlayCellKey, CellComputationState>,
    /// Resolved dynamic dependency edges in deterministic order.
    pub dynamic_edges: Vec<DynamicDependencyOverlay>,
    /// Spill layout records in deterministic order.
    pub spills: Vec<SpillOverlay>,
}

impl GraphComputationOverlay {
    /// Returns a copy without computed values (markers/provenance retained).
    #[must_use]
    pub fn without_computed_values(&self) -> Self {
        let mut copy = self.clone();
        copy.computed_values_persisted = false;
        for cell in copy.cells.values_mut() {
            cell.computed_value = None;
            cell.flags.remove(&ComputationFlag::Error);
        }
        for spill in &mut copy.spills {
            for child in &mut spill.children {
                child.value = None;
            }
        }
        copy
    }

    /// Normalizes ordering and derived flags for deterministic output.
    pub fn normalize(&mut self) {
        for cell in self.cells.values_mut() {
            cell.normalize();
        }
        self.dynamic_edges.sort_by(|left, right| {
            (
                &left.dependent_sheet_id,
                left.dependent_address,
                &left.function,
                &left.target_sheet_id,
                left.target_sheet_name.as_str(),
                left.bounds.to_string(),
            )
                .cmp(&(
                    &right.dependent_sheet_id,
                    right.dependent_address,
                    &right.function,
                    &right.target_sheet_id,
                    right.target_sheet_name.as_str(),
                    right.bounds.to_string(),
                ))
        });
        self.dynamic_edges.dedup();
        self.spills.sort_by(|left, right| {
            (&left.sheet_id, left.anchor).cmp(&(&right.sheet_id, right.anchor))
        });
        for spill in &mut self.spills {
            spill.children.sort_by_key(|child| child.address);
            spill.children.dedup_by_key(|child| child.address);
        }
        self.spills
            .dedup_by(|left, right| left.sheet_id == right.sheet_id && left.anchor == right.anchor);
    }

    /// Returns whether the overlay has no cell, dynamic-edge, or spill records.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty() && self.dynamic_edges.is_empty() && self.spills.is_empty()
    }

    /// Validates all finite values and canonical range geometry.
    ///
    /// # Errors
    ///
    /// Returns a deterministic reason string when an overlay record is invalid.
    pub fn validate(&self) -> Result<(), String> {
        for ((sheet_id, addr), cell) in &self.cells {
            if sheet_id.to_text().is_empty() {
                return Err("overlay cell has empty sheet id".to_owned());
            }
            if !cell.is_valid() {
                return Err(format!(
                    "overlay cell {sheet_id}!{addr} has a non-finite computed value"
                ));
            }
        }
        for edge in &self.dynamic_edges {
            if edge.function.trim().is_empty() {
                return Err("dynamic dependency function name cannot be empty".to_owned());
            }
            if edge.target_sheet_name.trim().is_empty() {
                return Err("dynamic dependency target sheet name cannot be empty".to_owned());
            }
        }
        for spill in &self.spills {
            if spill.rows == 0 || spill.cols == 0 {
                return Err("spill overlay dimensions must be greater than zero".to_owned());
            }
            if spill.status.trim().is_empty() {
                return Err("spill overlay status cannot be empty".to_owned());
            }
            if spill
                .children
                .iter()
                .any(|child| child.value.as_ref().is_some_and(|value| !value.is_valid()))
            {
                return Err("spill child has a non-finite computed value".to_owned());
            }
        }
        Ok(())
    }
}
