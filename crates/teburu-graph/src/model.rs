//! Core property-graph data types: node/edge kinds, typed properties, range
//! keys, and the `Node`/`Edge` records.
//!
//! The normative schema (node kinds, edge kinds, required/optional properties,
//! ID derivation, and ordering rules) is documented in
//! `docs/schema/graph-v1.md`. Every identifier is derived from stable semantic
//! identity with [`teburu_core::ids::NodeId`] / [`teburu_core::ids::EdgeId`]
//! SHA-256 helpers; no randomized hash-map iteration influences output.

use std::fmt;

use teburu_core::address::{CellAddr, MAX_COLS, MAX_ROWS, RangeRef, column_to_letters};
use teburu_core::ids::{EdgeId, NodeId};

use crate::text::Text;
use crate::value::{GraphValue, Properties};

/// Kind of a graph node in schema `teburu.graph.v2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NodeKind {
    /// Root workbook node (one per document).
    Workbook,
    /// Sheet node (worksheet, chart, dialog, or macro sheet).
    Sheet,
    /// Present cell node (value or formula); blank cells are never materialized.
    Cell,
    /// Interned referenced region / bounds / structured / dynamic reference node.
    Range,
    /// Workbook- or sheet-scoped defined name.
    DefinedName,
    /// Table (`ListObject`) node.
    Table,
    /// Table column node.
    TableColumn,
    /// External workbook / link target node (never followed implicitly).
    ExternalWorkbook,
}

impl NodeKind {
    /// Stable lowercase type tag used in IDs, schema properties, and indexes.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Workbook => "workbook",
            Self::Sheet => "sheet",
            Self::Cell => "cell",
            Self::Range => "range",
            Self::DefinedName => "defined_name",
            Self::Table => "table",
            Self::TableColumn => "table_column",
            Self::ExternalWorkbook => "external_workbook",
        }
    }
}

impl fmt::Display for NodeKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Kind of a directed graph edge in schema `teburu.graph.v2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EdgeKind {
    /// Structural containment (`workbook → sheet`, `sheet → cell`, `table → column`, ...).
    Contains,
    /// Formula-cell / defined-name reference occurrence targeting a range, name,
    /// table, or external target.
    References,
    /// Defined-name definition edge (`defined_name → range/name/external target`).
    Defines,
    /// Table to its full-region [`NodeKind::Range`] node.
    TableRegion,
    /// Table column to its column-region [`NodeKind::Range`] node.
    ColumnRegion,
    /// Structured-reference range to the resolved [`NodeKind::Table`] node.
    StructuredTable,
    /// External-reference range to its [`NodeKind::ExternalWorkbook`] node.
    External,
    /// Dynamic-array spill relationship from an anchor cell to its spill range
    /// (`ordinal = 0`) and synthetic/owned child cells (`ordinal = 1 + child index`).
    ///
    /// Additive to `teburu.graph.v2`; emitted only by the calc-aware
    /// computation overlay merge.
    Spill,
}

impl EdgeKind {
    /// Stable lowercase type tag used in IDs and schema properties.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Contains => "contains",
            Self::References => "references",
            Self::Defines => "defines",
            Self::TableRegion => "table_region",
            Self::ColumnRegion => "column_region",
            Self::StructuredTable => "structured_table",
            Self::External => "external",
            Self::Spill => "spill",
        }
    }
}

impl fmt::Display for EdgeKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Shape of an interned [`NodeKind::Range`] node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RangeForm {
    /// Single-cell reference (`A1`, `Sheet1!$B$2`).
    Cell,
    /// Multi-cell rectangular reference (`A1:B2`).
    Bounds,
    /// Whole-column reference (`A:C`).
    WholeColumns,
    /// Whole-row reference (`1:3`).
    WholeRows,
    /// Structured table reference (`Table1[Col]`, `[@Col]`, ...).
    Structured,
    /// 3D sheet-span reference (`Sheet1:Sheet3!A1:B2`).
    ThreeD,
    /// External-workbook reference (`[Book.xlsx]Sheet1!A1`).
    External,
    /// Unresolved dynamic reference marker produced by `INDIRECT`/`OFFSET`.
    Dynamic,
    /// Unresolved defined-name reference (name not defined in lookup scope).
    UnresolvedName,
}

impl RangeForm {
    /// Stable lowercase form tag.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cell => "cell",
            Self::Bounds => "bounds",
            Self::WholeColumns => "whole_columns",
            Self::WholeRows => "whole_rows",
            Self::Structured => "structured",
            Self::ThreeD => "three_d",
            Self::External => "external",
            Self::Dynamic => "dynamic",
            Self::UnresolvedName => "unresolved_name",
        }
    }
}

impl fmt::Display for RangeForm {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Resolution state recorded on reference occurrences and range nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ResolutionStatus {
    /// Target was resolved against the workbook semantic model.
    Resolved,
    /// Target could not be resolved (missing sheet/name/table, bad 3D span, ...).
    Unresolved,
    /// Target is an external workbook reference (statically identified, never followed).
    External,
    /// Reference depends on runtime evaluation (`INDIRECT`/`OFFSET`).
    Dynamic,
    /// Formula or name text could not be parsed into static references.
    Opaque,
}

impl ResolutionStatus {
    /// Stable lowercase status tag.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Resolved => "resolved",
            Self::Unresolved => "unresolved",
            Self::External => "external",
            Self::Dynamic => "dynamic",
            Self::Opaque => "opaque",
        }
    }
}

impl fmt::Display for ResolutionStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Marker distinguishing statically resolvable reference occurrences from
/// runtime-dynamic references.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReferenceMarker {
    /// Statically extracted reference (may still be unresolved).
    Static,
    /// Runtime-dynamic reference (`INDIRECT`/`OFFSET`).
    Dynamic,
}

impl ReferenceMarker {
    /// Stable lowercase marker tag.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Static => "static",
            Self::Dynamic => "dynamic",
        }
    }
}

impl fmt::Display for ReferenceMarker {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Kind of a reference occurrence recorded on `references` / `defines` edges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReferenceKind {
    /// Single-cell reference.
    Cell,
    /// Rectangular multi-cell range reference.
    Range,
    /// Whole-column reference (`A:C`).
    WholeColumns,
    /// Whole-row reference (`1:3`).
    WholeRows,
    /// Structured table reference.
    Structured,
    /// 3D sheet-span reference.
    ThreeD,
    /// External-workbook reference.
    External,
    /// Defined-name reference.
    DefinedName,
    /// Runtime-dynamic reference marker (`INDIRECT`/`OFFSET`).
    Dynamic,
}

impl ReferenceKind {
    /// Stable lowercase reference-kind tag.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cell => "cell",
            Self::Range => "range",
            Self::WholeColumns => "whole_columns",
            Self::WholeRows => "whole_rows",
            Self::Structured => "structured",
            Self::ThreeD => "three_d",
            Self::External => "external",
            Self::DefinedName => "defined_name",
            Self::Dynamic => "dynamic",
        }
    }
}

impl fmt::Display for ReferenceKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Normalized, range-flag-independent bounds of a rectangular or whole-row/column
/// region.
///
/// Absolute (`$`) flags do not participate in range identity: `A1` and `$A$1`
/// intern to the same [`NodeKind::Range`] node. Bounds are stored in ascending
/// order and never expanded per cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RangeBounds {
    /// Cell rectangle with ascending top-left and bottom-right coordinates.
    Cells {
        /// Top-left cell coordinate.
        top_left: CellAddr,
        /// Bottom-right cell coordinate.
        bottom_right: CellAddr,
    },
    /// Inclusive whole-column span.
    WholeColumns {
        /// First one-based column.
        first_col: u32,
        /// Last one-based column.
        last_col: u32,
    },
    /// Inclusive whole-row span.
    WholeRows {
        /// First one-based row.
        first_row: u32,
        /// Last one-based row.
        last_row: u32,
    },
}

impl RangeBounds {
    /// Builds normalized ascending cell bounds from any two corners.
    #[must_use]
    pub fn cells(a: CellAddr, b: CellAddr) -> Self {
        let top = a.row().min(b.row());
        let bottom = a.row().max(b.row());
        let left = a.col().min(b.col());
        let right = a.col().max(b.col());
        let top_left = CellAddr::new(top, left).unwrap_or(a);
        let bottom_right = CellAddr::new(bottom, right).unwrap_or(b);
        Self::Cells {
            top_left,
            bottom_right,
        }
    }

    /// Builds normalized ascending whole-column bounds.
    #[must_use]
    pub const fn whole_columns(a: u32, b: u32) -> Self {
        if a <= b {
            Self::WholeColumns {
                first_col: a,
                last_col: b,
            }
        } else {
            Self::WholeColumns {
                first_col: b,
                last_col: a,
            }
        }
    }

    /// Builds normalized ascending whole-row bounds.
    #[must_use]
    pub const fn whole_rows(a: u32, b: u32) -> Self {
        if a <= b {
            Self::WholeRows {
                first_row: a,
                last_row: b,
            }
        } else {
            Self::WholeRows {
                first_row: b,
                last_row: a,
            }
        }
    }

    /// Converts a core [`RangeRef`] into normalized bounds, ignoring `$` flags.
    #[must_use]
    pub fn from_range_ref(range: RangeRef) -> Self {
        match range {
            RangeRef::Cells { start, end } => Self::cells(start.addr(), end.addr()),
            RangeRef::WholeColumns { start, end } => Self::whole_columns(start.col(), end.col()),
            RangeRef::WholeRows { start, end } => Self::whole_rows(start.row(), end.row()),
        }
    }

    /// Returns the top-left coordinate covered by these bounds.
    ///
    /// Directly constructed out-of-grid whole-column/row bounds are clamped to
    /// valid worksheet coordinates instead of panicking.
    #[must_use]
    pub fn top_left(self) -> CellAddr {
        match self {
            Self::Cells { top_left, .. } => top_left,
            Self::WholeColumns { first_col, .. } => valid_addr(1, first_col),
            Self::WholeRows { first_row, .. } => valid_addr(first_row, 1),
        }
    }

    /// Returns the bottom-right coordinate covered by these bounds.
    ///
    /// Directly constructed out-of-grid whole-column/row bounds are clamped to
    /// valid worksheet coordinates instead of panicking.
    #[must_use]
    pub fn bottom_right(self) -> CellAddr {
        match self {
            Self::Cells { bottom_right, .. } => bottom_right,
            Self::WholeColumns { last_col, .. } => valid_addr(MAX_ROWS, last_col),
            Self::WholeRows { last_row, .. } => valid_addr(last_row, MAX_COLS),
        }
    }

    /// Returns whether this is a single-cell bounds.
    #[must_use]
    pub fn is_single_cell(self) -> bool {
        matches!(self, Self::Cells { top_left, bottom_right } if top_left == bottom_right)
    }

    /// Returns whether this is a whole-column bounds.
    #[must_use]
    pub const fn is_whole_columns(self) -> bool {
        matches!(self, Self::WholeColumns { .. })
    }

    /// Returns whether this is a whole-row bounds.
    #[must_use]
    pub const fn is_whole_rows(self) -> bool {
        matches!(self, Self::WholeRows { .. })
    }

    /// Returns the number of rows spanned (saturating for malformed direct values).
    #[must_use]
    pub fn row_count(self) -> u32 {
        let top = self.top_left().row();
        let bottom = self.bottom_right().row();
        bottom.saturating_sub(top).saturating_add(1)
    }

    /// Returns the number of columns spanned (saturating for malformed direct values).
    #[must_use]
    pub fn col_count(self) -> u32 {
        let left = self.top_left().col();
        let right = self.bottom_right().col();
        right.saturating_sub(left).saturating_add(1)
    }

    /// Returns the number of cells covered without materializing them.
    #[must_use]
    pub fn cell_count(self) -> u64 {
        u64::from(self.row_count()) * u64::from(self.col_count())
    }

    /// Returns whether `addr` lies inside these bounds (inclusive).
    #[must_use]
    pub fn contains(self, addr: CellAddr) -> bool {
        let top = self.top_left();
        let bottom = self.bottom_right();
        addr.row() >= top.row()
            && addr.row() <= bottom.row()
            && addr.col() >= top.col()
            && addr.col() <= bottom.col()
    }

    /// Returns the canonical A1 display string without `$` flags.
    #[must_use]
    pub fn to_a1(self) -> String {
        match self {
            Self::Cells {
                top_left,
                bottom_right,
            } => {
                if top_left == bottom_right {
                    top_left.to_a1()
                } else {
                    format!("{}:{}", top_left.to_a1(), bottom_right.to_a1())
                }
            }
            Self::WholeColumns {
                first_col,
                last_col,
            } => {
                let left = column_to_letters(first_col).unwrap_or_else(|_| first_col.to_string());
                let right = column_to_letters(last_col).unwrap_or_else(|_| last_col.to_string());
                format!("{left}:{right}")
            }
            Self::WholeRows {
                first_row,
                last_row,
            } => format!("{first_row}:{last_row}"),
        }
    }

    /// Returns the canonical range form for these bounds (`Cell`, `Bounds`,
    /// `WholeColumns`, or `WholeRows`).
    #[must_use]
    pub fn canonical_form(self) -> RangeForm {
        match self {
            Self::Cells {
                top_left,
                bottom_right,
            } => {
                if top_left == bottom_right {
                    RangeForm::Cell
                } else {
                    RangeForm::Bounds
                }
            }
            Self::WholeColumns { .. } => RangeForm::WholeColumns,
            Self::WholeRows { .. } => RangeForm::WholeRows,
        }
    }
}

fn valid_addr(row: u32, col: u32) -> CellAddr {
    let row = row.clamp(1, MAX_ROWS);
    let col = col.clamp(1, MAX_COLS);
    match CellAddr::new(row, col) {
        Ok(addr) => addr,
        // `row` and `col` are clamped to the valid grid and `(1, 1)` is always
        // valid, so this fallback is unreachable for core's `CellAddr` contract.
        Err(_) => match CellAddr::new(1, 1) {
            Ok(addr) => addr,
            Err(_) => std::process::abort(),
        },
    }
}

impl fmt::Display for RangeBounds {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Cells {
                top_left,
                bottom_right,
            } if top_left == bottom_right => write!(formatter, "{top_left}"),
            Self::Cells {
                top_left,
                bottom_right,
            } => write!(formatter, "{top_left}:{bottom_right}"),
            _ => formatter.write_str(&self.to_a1()),
        }
    }
}

/// Sheet/workbook qualifier of an interned range key.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RangeSheetScope {
    /// A single sheet (canonical workbook sheet name when resolved, or
    /// case-folded name when unresolved).
    Single(String),
    /// An inclusive 3D sheet span.
    ThreeD {
        /// First sheet in the span (canonical or case-folded).
        start: String,
        /// Last sheet in the span (canonical or case-folded).
        end: String,
    },
    /// An external workbook with a sheet qualifier text (`Sheet1` or
    /// `Sheet1:Sheet3`).
    External {
        /// External workbook qualifier text as written (without brackets).
        workbook: String,
        /// Sheet qualifier text as written (`Sheet1` or `Sheet1:Sheet3`).
        sheets: String,
    },
    /// No sheet scope (for example an unresolved table-less structured
    /// reference or a dynamic marker).
    None,
}

impl RangeSheetScope {
    /// Returns a canonical unambiguous fingerprint string for ID derivation and
    /// schema properties.
    #[must_use]
    pub fn canonical_string(&self) -> String {
        match self {
            Self::Single(sheet) => format!("single:{sheet}"),
            Self::ThreeD { start, end } => format!("3d:{start}:{end}"),
            Self::External { workbook, sheets } => format!("external:{workbook}!{sheets}"),
            Self::None => "none".to_owned(),
        }
    }
}

/// Stable interning key for [`NodeKind::Range`] nodes.
///
/// Two references with the same key share one Range node. The key deliberately
/// omits `$` absolute flags and resolved cell expansion, and is derived only
/// from deterministic model data.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RangeKey {
    /// Reference form.
    pub form: RangeForm,
    /// Sheet/workbook scope.
    pub sheet_scope: RangeSheetScope,
    /// Normalized bounds when the form denotes a concrete region.
    pub bounds: Option<RangeBounds>,
    /// Form-specific canonical detail:
    ///
    /// - structured: canonical structured-reference text plus an optional
    ///   `@row=N` anchor suffix for this-row references;
    /// - external: `name:<folded>` for external defined names;
    /// - dynamic: canonical call text;
    /// - unresolved_name: case-folded name.
    pub detail: Option<String>,
}

impl RangeKey {
    /// Creates a range key from explicit parts.
    #[must_use]
    pub fn new(
        form: RangeForm,
        sheet_scope: RangeSheetScope,
        bounds: Option<RangeBounds>,
        detail: Option<String>,
    ) -> Self {
        Self {
            form,
            sheet_scope,
            bounds,
            detail,
        }
    }

    /// Returns a canonical, unambiguous string representation used in range
    /// schema properties.
    #[must_use]
    pub fn canonical_string(&self) -> String {
        let bounds = self
            .bounds
            .map_or_else(|| "-".to_owned(), RangeBounds::to_a1);
        let detail = self.detail.as_deref().unwrap_or("-");
        format!(
            "{}|{}|{}|{}",
            self.form.as_str(),
            self.sheet_scope.canonical_string(),
            bounds,
            detail
        )
    }
}

impl fmt::Display for RangeKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.canonical_string())
    }
}

/// A property-graph node.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// Deterministic node identifier.
    pub id: NodeId,
    /// Node kind.
    pub kind: NodeKind,
    /// Human-readable deterministic label (not required to be unique).
    pub label: Text,
    /// Typed properties keyed by stable property name in sorted order.
    pub properties: Properties,
}

impl Node {
    /// Creates a node record.
    #[must_use]
    pub fn new(id: NodeId, kind: NodeKind, label: impl Into<Text>, properties: Properties) -> Self {
        Self {
            id,
            kind,
            label: label.into(),
            properties,
        }
    }

    /// Returns a property value by key.
    #[must_use]
    pub fn property(&self, key: &str) -> Option<&GraphValue> {
        self.properties.get(key)
    }
}

/// A directed property-graph edge.
#[derive(Debug, Clone, PartialEq)]
pub struct Edge {
    /// Deterministic edge identifier.
    pub id: EdgeId,
    /// Source node identifier.
    pub from: NodeId,
    /// Target node identifier.
    pub to: NodeId,
    /// Edge kind.
    pub kind: EdgeKind,
    /// Multi-edge discriminator (occurrence ordinal for `references`/`defines`,
    /// tab index for workbook→sheet containment, column index for table→column
    /// containment, and `0` for single-instance links).
    pub ordinal: u32,
    /// Typed properties keyed by stable property name in sorted order.
    pub properties: Properties,
}

impl Edge {
    /// Creates an edge record.
    #[must_use]
    pub fn new(
        id: EdgeId,
        from: NodeId,
        to: NodeId,
        kind: EdgeKind,
        ordinal: u32,
        properties: Properties,
    ) -> Self {
        Self {
            id,
            from,
            to,
            kind,
            ordinal,
            properties,
        }
    }

    /// Returns a property value by key.
    #[must_use]
    pub fn property(&self, key: &str) -> Option<&GraphValue> {
        self.properties.get(key)
    }
}
