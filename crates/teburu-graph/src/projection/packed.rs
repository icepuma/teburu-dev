//! Typed property records with shared sheet metadata and binary IDs.
//! The record order and adjacency indexes are complete at construction.
//! Converting a record to its owned v1 representation needs no formula
//! parsing, ID derivation or access to the original workbook model.
mod cells;
mod rows;
mod views;
pub use views::{PackedEdgeRef, PackedNodeRef};

use super::{
    BTreeMap, Cell, CellAddr, Diagnostic, Edge, EdgeKind, Node, NodeId, NodeKind, RangeBounds,
    ReferenceKind, ReferenceMarker, ResolutionStatus, Revision, SheetMeta, Workbook,
    WorkbookDocument, WorkbookGraph, cell_node_properties, put_bool, put_int, put_str,
    single_sheet_range_spec,
};
use crate::graph::Adjacency;
use std::borrow::Cow;
use teburu_core::ids::EdgeId;

type Digest = [u8; 32];

#[derive(Debug)]
struct Vertex<'a> {
    digest: Digest,
    data: Payload<'a>,
}

#[derive(Debug)]
enum Payload<'a> {
    Structural(Box<Node>),
    Cell {
        address: CellAddr,
        cell: Cow<'a, Cell>,
        references: usize,
    },
    Point(CellAddr),
}

#[derive(Debug)]
struct Link {
    digest: Digest,
    source: usize,
    target: usize,
    kind: EdgeKind,
    ordinal: u32,
    record: Option<Box<Edge>>,
}

#[derive(Debug, Default)]
struct Records<'a> {
    vertices: Vec<Vertex<'a>>,
    links: Vec<Link>,
}

#[derive(Debug)]
struct Packed<'a> {
    sheet: SheetMeta,
    cells: cells::Cells,
    records: Records<'a>,
    nodes: Vec<usize>,
    edges: Vec<usize>,
    outgoing: Adjacency,
    incoming: Adjacency,
}

#[derive(Debug)]
enum Storage<'a> {
    Typed(Box<Packed<'a>>),
    General(WorkbookGraph),
}

/// A property graph that can borrow cell contents from an immutable workbook.
/// All nodes and edges have stable IDs and both directions are indexed.
/// Workbooks outside the typed layout use the general projection.
#[derive(Debug)]
pub struct PackedGraph<'a> {
    storage: Storage<'a>,
    /// Deterministically ordered projection diagnostics.
    pub diagnostics: Vec<Diagnostic>,
}

impl<'a> PackedGraph<'a> {
    /// Builds the full graph for a workbook document.
    #[must_use]
    pub fn from_document(document: &'a WorkbookDocument) -> Self {
        Self::from_workbook(document.workbook(), document.revision())
    }

    /// Builds a fully indexed graph at the specified revision.
    #[must_use]
    pub fn from_workbook(workbook: &'a Workbook, revision: Revision) -> Self {
        if let Some(packed) = rows::build(workbook, revision) {
            return Self {
                storage: Storage::Typed(Box::new(packed)),
                diagnostics: Vec::new(),
            };
        }
        let result = WorkbookGraph::from_workbook_with_revision(workbook, revision);
        result.graph.indexes();
        Self {
            storage: Storage::General(result.graph),
            diagnostics: result.diagnostics,
        }
    }

    /// Returns the number of stored nodes.
    #[must_use]
    pub fn node_count(&self) -> usize {
        match &self.storage {
            Storage::General(g) => g.node_count(),
            Storage::Typed(g) => g.nodes.len(),
        }
    }

    /// Returns the number of stored edges, including repeated references.
    #[must_use]
    pub fn edge_count(&self) -> usize {
        match &self.storage {
            Storage::General(g) => g.edge_count(),
            Storage::Typed(g) => g.edges.len(),
        }
    }

    /// Returns all nodes in ID order, converting one record at a time.
    pub fn nodes(&self) -> impl ExactSizeIterator<Item = Node> + '_ {
        (0..self.node_count()).map(|i| match &self.storage {
            Storage::General(g) => g.nodes()[i].clone(),
            Storage::Typed(g) => g.node(g.nodes[i]),
        })
    }

    /// Returns all edges in ID order, converting one record at a time.
    pub fn edges(&self) -> impl ExactSizeIterator<Item = Edge> + '_ {
        (0..self.edge_count()).map(|i| match &self.storage {
            Storage::General(g) => g.edges()[i].clone(),
            Storage::Typed(g) => g.edge(g.edges[i]),
        })
    }

    /// Looks up a single owned node by ID.
    #[must_use]
    pub fn node(&self, id: &NodeId) -> Option<Node> {
        match &self.storage {
            Storage::General(g) => g.node(id).cloned(),
            Storage::Typed(g) => Some(g.node(g.position(id)?)),
        }
    }

    /// Returns outbound edges in graph adjacency order.
    pub fn outgoing_edges(&self, id: &NodeId) -> impl Iterator<Item = Edge> + '_ {
        self.adjacent(id, true)
    }

    /// Returns inbound edges in graph adjacency order.
    pub fn incoming_edges(&self, id: &NodeId) -> impl Iterator<Item = Edge> + '_ {
        self.adjacent(id, false)
    }

    fn adjacent(&self, id: &NodeId, outgoing: bool) -> impl Iterator<Item = Edge> + '_ {
        let positions = match &self.storage {
            Storage::General(g) => g.edge_positions_for(id, outgoing),
            Storage::Typed(g) => g
                .position(id)
                .and_then(|i| {
                    if outgoing {
                        g.outgoing.get(i)
                    } else {
                        g.incoming.get(i)
                    }
                })
                .unwrap_or_default(),
        };
        positions.iter().map(|&i| match &self.storage {
            Storage::General(g) => g.edges()[i].clone(),
            Storage::Typed(g) => g.edge(i),
        })
    }
}

impl Packed<'_> {
    fn position(&self, id: &NodeId) -> Option<usize> {
        let digest = decode_id(id.as_str())?;
        let i = self
            .nodes
            .binary_search_by_key(&digest, |&i| self.records.vertices[i].digest)
            .ok()?;
        Some(self.nodes[i])
    }

    fn node(&self, i: usize) -> Node {
        let record = &self.records.vertices[i];
        let id = NodeId::from_digest(record.digest);
        match &record.data {
            Payload::Structural(node) => node.as_ref().clone(),
            Payload::Cell {
                address,
                cell,
                references,
            } => {
                let text = address.to_a1();
                let label = format!("{}!{text}", self.sheet.name);
                let mut properties = cell_node_properties(&self.sheet, text, cell);
                if cell.formula().is_some() {
                    put_str(&mut properties, "formula_parse_status", "parsed");
                    put_bool(&mut properties, "formula_opaque", false);
                    put_bool(&mut properties, "formula_dynamic", false);
                    put_bool(&mut properties, "formula_volatile", false);
                    put_int(
                        &mut properties,
                        "formula_reference_count",
                        i64::try_from(*references).unwrap_or(i64::MAX),
                    );
                }
                Node::new(id, NodeKind::Cell, label, properties)
            }
            Payload::Point(addr) => {
                let spec = single_sheet_range_spec(
                    &self.sheet.name,
                    Some(self.sheet.id.clone()),
                    RangeBounds::cells(*addr, *addr),
                    ResolutionStatus::Resolved,
                );
                Node::new(id, NodeKind::Range, spec.label, spec.properties)
            }
        }
    }

    fn edge(&self, i: usize) -> Edge {
        let link = &self.records.links[i];
        if let Some(record) = &link.record {
            return record.as_ref().clone();
        }
        let mut properties = BTreeMap::new();
        if link.kind == EdgeKind::References {
            put_str(
                &mut properties,
                "reference_kind",
                ReferenceKind::Cell.as_str(),
            );
            put_str(&mut properties, "marker", ReferenceMarker::Static.as_str());
            put_str(
                &mut properties,
                "resolution",
                ResolutionStatus::Resolved.as_str(),
            );
        }
        Edge::new(
            EdgeId::from_digest(link.digest),
            NodeId::from_digest(self.records.vertices[link.source].digest),
            NodeId::from_digest(self.records.vertices[link.target].digest),
            link.kind,
            link.ordinal,
            properties,
        )
    }
}

// Both node and edge IDs have a canonical lowercase hexadecimal payload.
fn decode_id(id: &str) -> Option<Digest> {
    let (_, hex) = id.split_once('_')?;
    let mut digest = [0; 32];
    for (i, byte) in digest.iter_mut().enumerate() {
        *byte = u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(digest)
}
