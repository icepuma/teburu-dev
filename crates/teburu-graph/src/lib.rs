//! Deterministic property graph projection, indexing, and traversal for Teburu
//! workbooks.
//!
//! The graph is a deterministic, immutable projection of a
//! [`teburu_core::WorkbookDocument`] plus parsed formula ASTs from
//! `teburu-formula`. The normative schema (node/edge kinds, typed properties,
//! ID derivation, range interning, ordering, diagnostics, traversal semantics)
//! lives in `docs/schema/graph-v1.md`.
//!
//! # What it models
//!
//! - **Nodes**: `Workbook`, `Sheet`, `Cell` (present cells only), `Range`
//!   (interned referenced region/bounds/whole-column/whole-row/structured/3D/
//!   external/dynamic/unresolved-name marker), `DefinedName`, `Table`,
//!   `TableColumn`, and `ExternalWorkbook`.
//! - **Edges**: `Contains`, `References` (with occurrence ordinal, reference
//!   kind, static/dynamic marker, resolution status), `Defines`, `TableRegion`,
//!   `ColumnRegion`, `StructuredTable`, and `External`.
//! - **Values**: typed [`GraphValue`] properties in sorted maps, keeping
//!   numeric values finite and wire/JSON-convertible.
//!
//! Range nodes never expand blank cells: a reference such as
//! `SUM(A1:A1000000)` creates one compact range node. Formula static references
//! are extracted from the `teburu-formula` AST (cell/range, whole row/column,
//! 3D, external, structured, defined names, spill); `INDIRECT`/`OFFSET`
//! produce dynamic marker references and volatile function metadata; opaque or
//! unparseable formula text produces deterministic opaque properties and
//! diagnostics without panicking.
//!
//! # Determinism and stability
//!
//! All IDs are derived from stable semantic identity with domain-separated
//! SHA-256 helpers in [`teburu_core::ids`] (see [`ids`]). Nodes and edges are
//! stored in ascending ID order; indexes, adjacency lists, diagnostics, and
//! traversal outputs are deterministic and independent of insertion order. No
//! randomized hash maps are iterated in outputs.
//!
//! # Example
//!
//! ```
//! use teburu_core::{
//!     CellAddr, CellValue, Limits, Package, Sheet, SheetId, SheetKind, SheetName,
//!     Workbook, WorkbookDocument, WorkbookId,
//! };
//! use teburu_graph::WorkbookGraph;
//!
//! let workbook_id = WorkbookId::derive(&[b"graph-doc-example"]);
//! let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
//! let mut sheet = Sheet::new(
//!     sheet_id.clone(),
//!     SheetName::new("Sheet1").expect("sheet name"),
//!     SheetKind::Worksheet,
//! );
//! let a1 = CellAddr::parse_a1("A1").expect("A1");
//! sheet
//!     .data_mut()
//!     .set_value(a1, CellValue::number(2.0).expect("finite"));
//! let mut workbook = Workbook::new(workbook_id);
//! workbook.add_sheet(sheet).expect("sheet");
//! let package = Package::from_parts(Vec::new(), None).expect("package");
//! let document =
//!     WorkbookDocument::new(package, workbook, Limits::default()).expect("document");
//! let result = WorkbookGraph::from_document(&document);
//! assert_eq!(result.graph.node_count(), 3); // workbook, sheet, cell
//! assert_eq!(result.graph.node_ids_of_kind(teburu_graph::NodeKind::Cell).count(), 1);
//! ```

#![forbid(unsafe_code)]

pub mod graph;
pub mod ids;
pub mod model;
pub mod overlay;
pub mod projection;
pub mod text;
pub mod traversal;
pub mod validate;
pub mod value;

pub use graph::{WorkbookGraph, derive_range_id};
pub use ids::{
    GRAPH_SCHEMA_ID, cell_node_id, declared_external_workbook_node_id, defined_name_node_id,
    edge_id, range_node_id, sheet_node_id, table_column_node_id, table_node_id,
    undeclared_external_workbook_node_id, workbook_node_id,
};
pub use model::{
    Edge, EdgeKind, Node, NodeKind, RangeBounds, RangeForm, RangeKey, RangeSheetScope,
    ReferenceKind, ReferenceMarker, ResolutionStatus,
};
pub use overlay::{
    CALC_OVERLAY_PROPERTY, CALC_PROPERTY_PREFIX, CellComputationState, ComputationFlag,
    DynamicDependencyOverlay, GraphComputationOverlay, OverlayCellKey, ScalarComputationValue,
    SpillAnchorState, SpillChildState, SpillOverlay,
};
pub use projection::{
    GraphBuildResult, PackedEdgeRef, PackedGraph, PackedNodeRef, build_workbook_graph,
    build_workbook_graph_from_workbook, build_workbook_graph_from_workbook_with_overlay,
    build_workbook_graph_with_overlay,
};
pub use text::Text;
pub use traversal::{Direction, Subgraph, TopologicalOrderError};
pub use validate::{GraphInvariantError, validate_graph};
pub use value::{GraphValue, GraphValueError, Properties};
