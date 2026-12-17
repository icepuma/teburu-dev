//! Borrowed records expose the stored fields without allocating property maps.
use super::{Cell, CellAddr, Edge, EdgeKind, Node, PackedGraph, Payload, Storage};
use teburu_core::SheetId;

/// A node in a packed graph. Cell and point labels use the sheet name and A1
/// address. All formula cells in the typed layout are parsed, nonvolatile
/// and static. Other forms use the full v1 record.
#[derive(Debug, Clone, Copy)]
pub enum PackedNodeRef<'a> {
    /// An existing v1 node, including all structural metadata.
    Record(&'a Node),
    /// A cell with its original style, metadata, value or formula and cache.
    Cell {
        /// SHA-256 payload of its canonical node ID.
        digest: &'a [u8; 32],
        /// Owning sheet ID.
        sheet: &'a SheetId,
        /// Original sheet name.
        name: &'a str,
        /// Cell coordinate.
        address: CellAddr,
        /// Complete semantic cell.
        cell: &'a Cell,
        /// Number of reference occurrences, including duplicates.
        references: usize,
    },
    /// A resolved single-cell range. The bounds coincide at the address.
    Point {
        /// SHA-256 payload of the range node ID.
        digest: &'a [u8; 32],
        /// Sheet ID for the range.
        sheet: &'a SheetId,
        /// Original sheet name.
        name: &'a str,
        /// Target coordinate, possibly blank.
        address: CellAddr,
    },
}

/// A borrowed directed edge. A local reference is static, resolved and
/// non-spilling. Containment has ordinal zero and no properties.
#[derive(Debug, Clone, Copy)]
pub enum PackedEdgeRef<'a> {
    /// A full v1 edge with its properties.
    Record(&'a Edge),
    /// A sheet-to-cell containment or a formula-to-point reference.
    Local {
        /// SHA-256 payload of the canonical edge ID.
        digest: &'a [u8; 32],
        /// Source node ID payload.
        source: &'a [u8; 32],
        /// Target node ID payload.
        target: &'a [u8; 32],
        /// Containment or reference.
        kind: EdgeKind,
        /// Zero-based occurrence within a formula.
        ordinal: u32,
    },
}

impl PackedGraph<'_> {
    /// Reads all typed node records in canonical ID order.
    pub fn node_records(&self) -> impl ExactSizeIterator<Item = PackedNodeRef<'_>> {
        (0..self.node_count()).map(|i| {
            let g = match &self.storage {
                Storage::General(graph) => return PackedNodeRef::Record(&graph.nodes()[i]),
                Storage::Typed(g) => g,
            };
            let v = &g.records.vertices[g.nodes[i]];
            match &v.data {
                Payload::Structural(node) => PackedNodeRef::Record(node),
                Payload::Cell {
                    address,
                    cell,
                    references,
                } => PackedNodeRef::Cell {
                    digest: &v.digest,
                    sheet: &g.sheet.id,
                    name: &g.sheet.name,
                    address: *address,
                    cell,
                    references: *references,
                },
                Payload::Point(address) => PackedNodeRef::Point {
                    digest: &v.digest,
                    sheet: &g.sheet.id,
                    name: &g.sheet.name,
                    address: *address,
                },
            }
        })
    }

    /// Reads all typed edge records in canonical ID order.
    pub fn edge_records(&self) -> impl ExactSizeIterator<Item = PackedEdgeRef<'_>> {
        (0..self.edge_count()).map(|i| {
            let g = match &self.storage {
                Storage::General(graph) => return PackedEdgeRef::Record(&graph.edges()[i]),
                Storage::Typed(g) => g,
            };
            let edge = &g.records.links[g.edges[i]];
            if let Some(record) = &edge.record {
                return PackedEdgeRef::Record(record);
            }
            PackedEdgeRef::Local {
                digest: &edge.digest,
                source: &g.records.vertices[edge.source].digest,
                target: &g.records.vertices[edge.target].digest,
                kind: edge.kind,
                ordinal: edge.ordinal,
            }
        })
    }
}
