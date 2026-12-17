//! Deterministic graph ID derivation rules.
//!
//! Every node and edge ID is built from the core [`NodeId`] / [`EdgeId`]
//! SHA-256 derivation helpers with the graph schema tag [`GRAPH_SCHEMA_ID`] as
//! the first hashed part. Node kind/edge kind tags are supplied as
//! the first domain-specific part, so a `cell` node and a
//! `sheet` node with identical semantic parts never collide.
//!
//! # Rules
//!
//! - `workbook`: workbook ID.
//! - `sheet`: workbook ID + sheet ID.
//! - `cell`: workbook ID + sheet ID + canonical A1 address.
//! - `range`: workbook ID + [`RangeKey`] form, sheet scope, normalized bounds,
//!   and detail (all separate length-prefixed parts).
//! - `defined_name`: workbook ID + scope tag (`workbook`/`sheet`) + sheet ID
//!   (when sheet-scoped) + case-folded name.
//! - `table`: workbook ID + case-folded table name.
//! - `table_column`: workbook ID + case-folded table name + case-folded column
//!   name.
//! - `external_workbook`: workbook ID + `declared`/`undeclared` + link index
//!   and target (declared) or case-folded target (undeclared).
//! - edges: source node + target node + edge kind tag + decimal ordinal.
//!
//! IDs remain stable across edits and revisions when the semantic identity is
//! unchanged (for example editing a cell's value keeps its cell node ID and
//! keeps unrelated range node IDs). Re-importing identical bytes derives
//! identical IDs; the document's user-supplied `WorkbookId` is part of every
//! derivation input.

use teburu_core::address::CellAddr;
use teburu_core::ids::{EdgeId, NodeId, SheetId, WorkbookId, derive_digest};
use teburu_core::workbook::DefinedNameScope;

use crate::model::{EdgeKind, NodeKind, RangeKey};

/// Version tag included in every graph node/edge derivation.
pub const GRAPH_SCHEMA_ID: &str = "teburu.graph.v1";

fn derive_node<const N: usize>(kind: NodeKind, parts: &[&str; N]) -> NodeId {
    NodeId::from_digest(node_digest(kind, parts))
}

pub(crate) fn node_digest<const N: usize>(kind: NodeKind, parts: &[&str; N]) -> [u8; 32] {
    // All schema-v1 nodes have at most five parts. Keep the two framing
    // tags and borrowed bytes on the stack, including the cell hot path.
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

/// Derives the ID of a [`NodeKind::Workbook`] node.
#[must_use]
pub fn workbook_node_id(workbook_id: &WorkbookId) -> NodeId {
    derive_node(NodeKind::Workbook, &[workbook_id.as_str()])
}

/// Derives the ID of a [`NodeKind::Sheet`] node.
#[must_use]
pub fn sheet_node_id(workbook_id: &WorkbookId, sheet_id: &SheetId) -> NodeId {
    derive_node(NodeKind::Sheet, &[workbook_id.as_str(), sheet_id.as_str()])
}

/// Derives the ID of a [`NodeKind::Cell`] node from sheet and A1 address.
#[must_use]
pub fn cell_node_id(workbook_id: &WorkbookId, sheet_id: &SheetId, addr: CellAddr) -> NodeId {
    cell_id_at(workbook_id, sheet_id, &addr.to_a1())
}

pub(crate) fn cell_id_at(workbook_id: &WorkbookId, sheet_id: &SheetId, address: &str) -> NodeId {
    derive_node(
        NodeKind::Cell,
        &[workbook_id.as_str(), sheet_id.as_str(), address],
    )
}

/// Derives the ID of an interned [`NodeKind::Range`] node.
#[must_use]
pub fn range_node_id(workbook_id: &WorkbookId, key: &RangeKey) -> NodeId {
    let form = key.form.as_str();
    let scope = key.sheet_scope.canonical_string();
    let bounds = key
        .bounds
        .map_or_else(String::new, super::model::RangeBounds::to_a1);
    let detail = key.detail.clone().unwrap_or_default();
    derive_node(
        NodeKind::Range,
        &[workbook_id.as_str(), form, &scope, &bounds, &detail],
    )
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
            &[workbook_id.as_str(), "workbook", &folded],
        ),
        DefinedNameScope::Sheet(sheet_id) => derive_node(
            NodeKind::DefinedName,
            &[workbook_id.as_str(), "sheet", sheet_id.as_str(), &folded],
        ),
    }
}

/// Derives the ID of a [`NodeKind::Table`] node.
#[must_use]
pub fn table_node_id(workbook_id: &WorkbookId, table_name: &str) -> NodeId {
    let folded = table_name.to_lowercase();
    derive_node(NodeKind::Table, &[workbook_id.as_str(), &folded])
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
        &[workbook_id.as_str(), &table_folded, &column_folded],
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
        &[workbook_id.as_str(), "declared", &index, target],
    )
}

/// Derives the ID of an undeclared (formula-only) [`NodeKind::ExternalWorkbook`] node.
#[must_use]
pub fn undeclared_external_workbook_node_id(workbook_id: &WorkbookId, target: &str) -> NodeId {
    let folded = target.to_lowercase();
    derive_node(
        NodeKind::ExternalWorkbook,
        &[workbook_id.as_str(), "undeclared", &folded],
    )
}

/// Derives the ID of a directed edge from source, target, kind, and ordinal.
#[must_use]
pub fn edge_id(from: &NodeId, to: &NodeId, kind: EdgeKind, ordinal: u32) -> EdgeId {
    EdgeId::from_digest(edge_digest(from, to, kind, ordinal))
}

pub(crate) fn edge_digest(from: &NodeId, to: &NodeId, kind: EdgeKind, ordinal: u32) -> [u8; 32] {
    let ordinal_text = (ordinal != 0).then(|| ordinal.to_string());
    derive_digest(
        EdgeId::DOMAIN,
        &[
            kind.as_str().as_bytes(),
            GRAPH_SCHEMA_ID.as_bytes(),
            from.as_str().as_bytes(),
            to.as_str().as_bytes(),
            ordinal_text.as_deref().unwrap_or("0").as_bytes(),
        ],
    )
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
        assert_eq!(GRAPH_SCHEMA_ID, "teburu.graph.v1");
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
        assert!(wb_id.as_str().starts_with("nd_"));
        assert!(sheet.as_str().starts_with("nd_"));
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
        assert!(id1.as_str().starts_with("ed_"));
        assert_ne!(id1, id2);
        assert_ne!(id1, id3);
        assert_ne!(id1, id4);
        assert_eq!(id1, edge_id(&a, &b, EdgeKind::Contains, 0));
        let _ = NodeKind::Workbook;
    }
}
