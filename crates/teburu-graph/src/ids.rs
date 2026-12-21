//! Deterministic graph ID derivation rules.
//!
//! A node or edge ID is 32 bytes. Most IDs are a digest from the core
//! [`NodeId`] / [`EdgeId`] SHA-256 derivation helpers. The node or edge kind
//! tag is the first hashed part and the graph schema tag
//! [`GRAPH_SCHEMA_ID`] is the second. A `cell` node and a `sheet` node with
//! identical semantic parts never collide.
//!
//! # Hashed IDs
//!
//! - `workbook`: workbook ID.
//! - `sheet`: workbook ID + sheet ID.
//! - `range`: workbook ID + [`RangeKey`] form, sheet scope, normalized bounds,
//!   and detail (all separate length-prefixed parts).
//! - `defined_name`: workbook ID + scope tag (`workbook`/`sheet`) + sheet ID
//!   (when sheet-scoped) + case-folded name.
//! - `table`: workbook ID + case-folded table name.
//! - `table_column`: workbook ID + case-folded table name + case-folded column
//!   name.
//! - `external_workbook`: workbook ID + `declared`/`undeclared` + link index
//!   and target (declared) or case-folded target (undeclared).
//! - edges other than `contains` and `references`: source node + target
//!   node + decimal ordinal.
//!
//! # Structural IDs
//!
//! The most numerous records need no digest per record. Their ID is a scope
//! prefix, two address fields, an ordinal and four zero bytes:
//!
//! ```text
//! scope[0..16] || u32_be(row) || u32_be(col) || u32_be(ordinal) || 0 0 0 0
//! ```
//!
//! The scope prefix is the first 16 bytes of one digest per scope. IDs of one
//! scope therefore sort by row, column and ordinal.
//!
//! - `cell`: scope digest over workbook ID + sheet ID. Fields are the cell
//!   address. The ordinal is zero.
//! - `range` for one cell on a named sheet, with no detail: scope digest over
//!   workbook ID + form `cell` + sheet scope. Fields are the cell address.
//! - `contains` edge: scope digest over the source ID and the first 16 bytes
//!   of the target ID. The two address fields are bytes 16 to 23 of the
//!   target ID.
//! - `references` edge: scope digest over the first 16 bytes of the source
//!   ID. The two address fields are bytes 16 to 23 of the source ID. The
//!   target is not part of the ID. Source and ordinal identify the edge.
//!
//! IDs remain stable across edits and revisions when the semantic identity is
//! unchanged (for example editing a cell's value keeps its cell node ID and
//! keeps unrelated range node IDs). Re-importing identical bytes derives
//! identical IDs; the document's user-supplied `WorkbookId` is part of every
//! derivation input.

use teburu_core::address::CellAddr;
use teburu_core::ids::{EdgeId, NodeId, SheetId, WorkbookId, derive_digest};
use teburu_core::workbook::DefinedNameScope;

use crate::model::{EdgeKind, NodeKind, RangeBounds, RangeForm, RangeKey, RangeSheetScope};

/// Version tag included in every graph node/edge derivation.
pub const GRAPH_SCHEMA_ID: &str = "teburu.graph.v2";

fn derive_node<const N: usize>(kind: NodeKind, parts: &[&str; N]) -> NodeId {
    NodeId::from_digest(node_digest(kind, parts))
}

pub(crate) fn node_digest<const N: usize>(kind: NodeKind, parts: &[&str; N]) -> [u8; 32] {
    // All hashed nodes have at most five parts. Keep the two framing tags
    // and borrowed bytes on the stack.
    const {
        assert!(N <= 5);
    }
    let mut all = [b"".as_slice(); 7];
    all[0] = kind.as_str().as_bytes();
    all[1] = GRAPH_SCHEMA_ID.as_bytes();
    for (out, part) in all[2..].iter_mut().zip(parts) {
        *out = part.as_bytes();
    }
    derive_digest(NodeId::DOMAIN, &all[..N + 2])
}

/// The records of one scope whose IDs are built from fields.
///
/// A structural ID is the first 16 bytes of one digest for the scope,
/// followed by three big-endian `u32` fields and four zero bytes. IDs of one
/// scope sort in field order. See the module documentation for the rules.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Structural([u8; 16]);

impl Structural {
    fn new(digest: [u8; 32]) -> Self {
        let mut scope = [0; 16];
        scope.copy_from_slice(&digest[..16]);
        Self(scope)
    }

    /// All cells of one sheet.
    pub(crate) fn cells(workbook_id: &WorkbookId, sheet_id: &SheetId) -> Self {
        Self::new(node_digest(
            NodeKind::Cell,
            &[workbook_id.to_text().as_str(), sheet_id.to_text().as_str()],
        ))
    }

    /// All single-cell ranges of one sheet scope.
    pub(crate) fn points(workbook_id: &WorkbookId, scope: &str) -> Self {
        Self::new(node_digest(
            NodeKind::Range,
            &[
                workbook_id.to_text().as_str(),
                RangeForm::Cell.as_str(),
                scope,
            ],
        ))
    }

    /// All `contains` edges from one node to the targets that share the
    /// first 16 bytes of `to`.
    pub(crate) fn contains(from: &NodeId, to: &[u8; 32]) -> Self {
        Self::edges(EdgeKind::Contains, &[from.digest(), &to[..16]])
    }

    /// All `references` edges whose sources share the first 16 bytes of `from`.
    pub(crate) fn references(from: &[u8; 32]) -> Self {
        Self::edges(EdgeKind::References, &[&from[..16]])
    }

    fn edges(kind: EdgeKind, parts: &[&[u8]]) -> Self {
        let mut all = [b"".as_slice(); 4];
        all[0] = kind.as_str().as_bytes();
        all[1] = GRAPH_SCHEMA_ID.as_bytes();
        all[2..2 + parts.len()].copy_from_slice(parts);
        Self::new(derive_digest(EdgeId::DOMAIN, &all[..2 + parts.len()]))
    }

    /// The ID of a cell or a single-cell range at `address`.
    pub(crate) fn at(self, address: CellAddr) -> [u8; 32] {
        self.id(&address_fields(address), 0)
    }

    /// The ID of an edge. `endpoint` is the target of a `contains` edge and
    /// the source of a `references` edge.
    pub(crate) fn edge(self, endpoint: &[u8; 32], ordinal: u32) -> [u8; 32] {
        let mut fields = [0; 8];
        fields.copy_from_slice(&endpoint[16..24]);
        self.id(&fields, ordinal)
    }

    fn id(self, fields: &[u8; 8], ordinal: u32) -> [u8; 32] {
        let mut id = [0; 32];
        id[..16].copy_from_slice(&self.0);
        id[16..24].copy_from_slice(fields);
        id[24..28].copy_from_slice(&ordinal.to_be_bytes());
        id
    }
}

fn address_fields(address: CellAddr) -> [u8; 8] {
    let mut fields = [0; 8];
    fields[..4].copy_from_slice(&address.row().to_be_bytes());
    fields[4..].copy_from_slice(&address.col().to_be_bytes());
    fields
}

/// Derives the ID of a [`NodeKind::Workbook`] node.
#[must_use]
pub fn workbook_node_id(workbook_id: &WorkbookId) -> NodeId {
    derive_node(NodeKind::Workbook, &[workbook_id.to_text().as_str()])
}

/// Derives the ID of a [`NodeKind::Sheet`] node.
#[must_use]
pub fn sheet_node_id(workbook_id: &WorkbookId, sheet_id: &SheetId) -> NodeId {
    derive_node(
        NodeKind::Sheet,
        &[workbook_id.to_text().as_str(), sheet_id.to_text().as_str()],
    )
}

/// Derives the ID of a [`NodeKind::Cell`] node from sheet and address.
#[must_use]
pub fn cell_node_id(workbook_id: &WorkbookId, sheet_id: &SheetId, addr: CellAddr) -> NodeId {
    NodeId::from_digest(Structural::cells(workbook_id, sheet_id).at(addr))
}

/// Derives the ID of an interned [`NodeKind::Range`] node.
#[must_use]
pub fn range_node_id(workbook_id: &WorkbookId, key: &RangeKey) -> NodeId {
    let scope = key.sheet_scope.canonical_string();
    if let Some(address) = point(key) {
        return NodeId::from_digest(Structural::points(workbook_id, &scope).at(address));
    }
    let form = key.form.as_str();
    let bounds = key
        .bounds
        .map_or_else(String::new, super::model::RangeBounds::to_a1);
    let detail = key.detail.clone().unwrap_or_default();
    derive_node(
        NodeKind::Range,
        &[
            workbook_id.to_text().as_str(),
            form,
            &scope,
            &bounds,
            &detail,
        ],
    )
}

// A single cell on one named sheet with no detail has a structural ID.
pub(crate) fn point(key: &RangeKey) -> Option<CellAddr> {
    let Some(RangeBounds::Cells {
        top_left,
        bottom_right,
    }) = key.bounds
    else {
        return None;
    };
    (key.form == RangeForm::Cell
        && matches!(key.sheet_scope, RangeSheetScope::Single(_))
        && key.detail.is_none()
        && top_left == bottom_right)
        .then_some(top_left)
}

/// Derives the ID of a [`NodeKind::DefinedName`] node.
#[must_use]
pub fn defined_name_node_id(
    workbook_id: &WorkbookId,
    scope: &DefinedNameScope,
    name: &str,
) -> NodeId {
    let folded = name.to_lowercase();
    match scope {
        DefinedNameScope::Workbook => derive_node(
            NodeKind::DefinedName,
            &[workbook_id.to_text().as_str(), "workbook", &folded],
        ),
        DefinedNameScope::Sheet(sheet_id) => derive_node(
            NodeKind::DefinedName,
            &[
                workbook_id.to_text().as_str(),
                "sheet",
                sheet_id.to_text().as_str(),
                &folded,
            ],
        ),
    }
}

/// Derives the ID of a [`NodeKind::Table`] node.
#[must_use]
pub fn table_node_id(workbook_id: &WorkbookId, table_name: &str) -> NodeId {
    let folded = table_name.to_lowercase();
    derive_node(NodeKind::Table, &[workbook_id.to_text().as_str(), &folded])
}

/// Derives the ID of a [`NodeKind::TableColumn`] node.
#[must_use]
pub fn table_column_node_id(
    workbook_id: &WorkbookId,
    table_name: &str,
    column_name: &str,
) -> NodeId {
    let table_folded = table_name.to_lowercase();
    let column_folded = column_name.to_lowercase();
    derive_node(
        NodeKind::TableColumn,
        &[
            workbook_id.to_text().as_str(),
            &table_folded,
            &column_folded,
        ],
    )
}

/// Derives the ID of a declared [`NodeKind::ExternalWorkbook`] node.
#[must_use]
pub fn declared_external_workbook_node_id(
    workbook_id: &WorkbookId,
    link_index: u32,
    target: &str,
) -> NodeId {
    let index = link_index.to_string();
    derive_node(
        NodeKind::ExternalWorkbook,
        &[workbook_id.to_text().as_str(), "declared", &index, target],
    )
}

/// Derives the ID of an undeclared (formula-only) [`NodeKind::ExternalWorkbook`] node.
#[must_use]
pub fn undeclared_external_workbook_node_id(workbook_id: &WorkbookId, target: &str) -> NodeId {
    let folded = target.to_lowercase();
    derive_node(
        NodeKind::ExternalWorkbook,
        &[workbook_id.to_text().as_str(), "undeclared", &folded],
    )
}

/// Derives the ID of a directed edge from source, target, kind, and ordinal.
#[must_use]
pub fn edge_id(from: &NodeId, to: &NodeId, kind: EdgeKind, ordinal: u32) -> EdgeId {
    EdgeId::from_digest(edge_digest(from, to, kind, ordinal))
}

pub(crate) fn edge_digest(from: &NodeId, to: &NodeId, kind: EdgeKind, ordinal: u32) -> [u8; 32] {
    match kind {
        EdgeKind::Contains => Structural::contains(from, to.digest()).edge(to.digest(), ordinal),
        EdgeKind::References => Structural::references(from.digest()).edge(from.digest(), ordinal),
        _ => {
            let ordinal_text = (ordinal != 0).then(|| ordinal.to_string());
            derive_digest(
                EdgeId::DOMAIN,
                &[
                    kind.as_str().as_bytes(),
                    GRAPH_SCHEMA_ID.as_bytes(),
                    from.to_text().as_bytes(),
                    to.to_text().as_bytes(),
                    ordinal_text.as_deref().unwrap_or("0").as_bytes(),
                ],
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        GRAPH_SCHEMA_ID, cell_node_id, declared_external_workbook_node_id, defined_name_node_id,
        edge_id, range_node_id, sheet_node_id, table_column_node_id, table_node_id,
        undeclared_external_workbook_node_id, workbook_node_id,
    };
    use crate::model::{EdgeKind, NodeKind, RangeBounds, RangeForm, RangeKey, RangeSheetScope};
    use teburu_core::address::CellAddr;
    use teburu_core::ids::WorkbookId;
    use teburu_core::workbook::DefinedNameScope;

    fn workbook() -> WorkbookId {
        WorkbookId::derive(&[b"ids-test"])
    }

    #[test]
    fn schema_tag_is_versioned() {
        assert_eq!(GRAPH_SCHEMA_ID, "teburu.graph.v2");
    }

    #[test]
    fn node_ids_are_stable_and_kind_separated() {
        let wb = workbook();
        let sheet = sheet_node_id(
            &wb,
            &teburu_core::ids::SheetId::derive_for_workbook(&wb, "S"),
        );
        assert_eq!(
            sheet,
            sheet_node_id(
                &wb,
                &teburu_core::ids::SheetId::derive_for_workbook(&wb, "S")
            )
        );
        let wb_id = workbook_node_id(&wb);
        assert_ne!(wb_id, sheet);
        assert!(wb_id.to_text().starts_with("nd_"));
        assert!(sheet.to_text().starts_with("nd_"));
    }

    #[test]
    fn cell_and_range_ids_ignore_absolute_flags_but_not_sheet() {
        let wb = workbook();
        let sh = teburu_core::ids::SheetId::derive_for_workbook(&wb, "S");
        let addr = CellAddr::parse_a1("A1").expect("A1");
        assert_eq!(cell_node_id(&wb, &sh, addr), cell_node_id(&wb, &sh, addr));
        let key = RangeKey::new(
            RangeForm::Cell,
            RangeSheetScope::Single("S".to_owned()),
            Some(RangeBounds::cells(addr, addr)),
            None,
        );
        let other = RangeKey::new(
            RangeForm::Cell,
            RangeSheetScope::Single("T".to_owned()),
            Some(RangeBounds::cells(addr, addr)),
            None,
        );
        assert_eq!(range_node_id(&wb, &key), range_node_id(&wb, &key));
        assert_ne!(range_node_id(&wb, &key), range_node_id(&wb, &other));
    }

    #[test]
    fn defined_name_table_and_external_ids_are_case_folded() {
        let wb = workbook();
        assert_eq!(
            defined_name_node_id(&wb, &DefinedNameScope::Workbook, "Rate"),
            defined_name_node_id(&wb, &DefinedNameScope::Workbook, "rate")
        );
        assert_eq!(table_node_id(&wb, "Sales"), table_node_id(&wb, "sales"));
        assert_eq!(
            table_column_node_id(&wb, "Sales", "Amount"),
            table_column_node_id(&wb, "SALES", "amount")
        );
        assert_eq!(
            declared_external_workbook_node_id(&wb, 1, "book.xlsx"),
            declared_external_workbook_node_id(&wb, 1, "book.xlsx")
        );
        assert_eq!(
            undeclared_external_workbook_node_id(&wb, "Book.xlsx"),
            undeclared_external_workbook_node_id(&wb, "book.xlsx")
        );
        assert_ne!(
            declared_external_workbook_node_id(&wb, 1, "book.xlsx"),
            undeclared_external_workbook_node_id(&wb, "book.xlsx")
        );
    }

    #[test]
    fn edge_ids_separate_kind_endpoints_and_ordinal() {
        let wb = workbook();
        let a = workbook_node_id(&wb);
        let b = sheet_node_id(
            &wb,
            &teburu_core::ids::SheetId::derive_for_workbook(&wb, "S"),
        );
        let id1 = edge_id(&a, &b, EdgeKind::Contains, 0);
        let id2 = edge_id(&a, &b, EdgeKind::Contains, 1);
        let id3 = edge_id(&a, &b, EdgeKind::References, 0);
        let id4 = edge_id(&b, &a, EdgeKind::Contains, 0);
        assert!(id1.to_text().starts_with("ed_"));
        assert_ne!(id1, id2);
        assert_ne!(id1, id3);
        assert_ne!(id1, id4);
        assert_eq!(id1, edge_id(&a, &b, EdgeKind::Contains, 0));
        let _ = NodeKind::Workbook;
    }
}
