//! Present-cell coverage of point ranges. Vertex positions of cells are
//! row-major even when ranges occur between them.
use super::{CellAddr, NodeId, NodeKind, PackedGraph, Payload, Records, Storage};
use teburu_core::SheetId;

#[derive(Debug)]
pub(super) struct Cells {
    ordered: Vec<usize>,
    targets: Vec<(usize, usize)>,
    ranges: Vec<(usize, usize)>,
}

impl Cells {
    pub(super) fn build(records: &Records<'_>) -> Self {
        let mut cells = Self {
            ordered: Vec::new(),
            targets: Vec::new(),
            ranges: Vec::new(),
        };
        for (i, v) in records.vertices.iter().enumerate() {
            if matches!(v.data, Payload::Cell { .. }) {
                cells.ordered.push(i);
            }
        }
        for (i, v) in records.vertices.iter().enumerate() {
            if let Payload::Point(addr) = v.data
                && let Some(cell) = cells.find(records, addr)
            {
                cells.targets.push((i, cell));
                cells.ranges.push((cell, i));
            }
        }
        cells.ranges.sort_unstable();
        cells
    }

    fn find(&self, records: &Records<'_>, addr: CellAddr) -> Option<usize> {
        let i = self
            .ordered
            .binary_search_by_key(&Some(addr), |&i| match records.vertices[i].data {
                Payload::Cell { address, .. } => Some(address),
                _ => None,
            })
            .ok()?;
        self.ordered.get(i).copied()
    }
}

fn lookup(list: &[(usize, usize)], key: usize) -> Option<usize> {
    list.binary_search_by_key(&key, |pair| pair.0)
        .ok()
        .map(|i| list[i].1)
}

impl PackedGraph<'_> {
    /// Returns the canonical ID of a present cell.
    #[must_use]
    pub fn cell_id(&self, sheet: &SheetId, address: CellAddr) -> Option<NodeId> {
        match &self.storage {
            Storage::General(g) => g.cell_node_id(sheet, address).cloned(),
            Storage::Typed(g) if &g.sheet.id == sheet => {
                let i = g.cells.find(&g.records, address)?;
                Some(NodeId::from_digest(g.records.vertices[i].digest))
            }
            Storage::Typed(_) => None,
        }
    }

    /// Returns distinct present cells directly referenced by a cell, in ID order.
    /// Returns an empty list for unknown IDs and non-cell nodes.
    #[must_use]
    pub fn cell_precedents(&self, id: &NodeId) -> Vec<NodeId> {
        self.dependencies(id, false)
    }

    /// Returns distinct formula cells that directly reference this cell, in ID order.
    /// Returns an empty list for unknown IDs and non-cell nodes.
    #[must_use]
    pub fn cell_dependents(&self, id: &NodeId) -> Vec<NodeId> {
        self.dependencies(id, true)
    }

    fn dependencies(&self, id: &NodeId, reverse: bool) -> Vec<NodeId> {
        let g = match &self.storage {
            Storage::General(g) => {
                if !g.node(id).is_some_and(|node| node.kind == NodeKind::Cell) {
                    return Vec::new();
                }
                return if reverse {
                    g.direct_dependents(id)
                } else {
                    g.direct_precedents(id)
                };
            }
            Storage::Typed(g) => g,
        };
        let Some(i) = g.position(id) else {
            return Vec::new();
        };
        if !matches!(g.records.vertices[i].data, Payload::Cell { .. }) {
            return Vec::new();
        }
        let edges = if reverse {
            let Some(point) = lookup(&g.cells.ranges, i) else {
                return Vec::new();
            };
            &g.incoming[point]
        } else {
            &g.outgoing[i]
        };
        let mut result: Vec<_> = edges
            .iter()
            .filter_map(|&e| {
                let link = &g.records.links[e];
                let j = if reverse {
                    link.source
                } else {
                    lookup(&g.cells.targets, link.target)?
                };
                Some(NodeId::from_digest(g.records.vertices[j].digest))
            })
            .collect();
        result.sort_unstable();
        result.dedup();
        result
    }
}
