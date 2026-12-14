//! Immutable indexed property graph storage and lookup APIs.
//!
//! [`WorkbookGraph`] stores nodes and edges in deterministic ID-sorted vectors
//! plus compact lookup structures:
//!
//! - `BTreeMap` ID → vector-index maps for O(log N) node/edge lookup;
//! - sorted per-kind node index lists;
//! - sheet ID/name, sheet+cell address, and range-key lookup maps;
//! - per-node outgoing/incoming adjacency vectors (edge indices sorted by
//!   counterpart node ID, edge kind, ordinal, and edge ID);
//! - derived sparse cell-dependency adjacency vectors used by traversal and
//!   cycle/topological APIs.
//!
//! Range nodes are never expanded into blank cells. The derived cell-dependency
//! index only records links between present cells that are actually covered by
//! a referenced range, queried through per-sheet `BTreeMap` address indexes.

use std::collections::{BTreeMap, BTreeSet};

use teburu_core::address::CellAddr;
use teburu_core::ids::{EdgeId, NodeId, SheetId};

use crate::ids::range_node_id;
use crate::model::{Edge, EdgeKind, Node, NodeKind, RangeBounds, RangeKey};
use crate::validate::{GraphInvariantError, validate_graph};
use crate::value::GraphValue;

/// Resolved cell coverage information for a range node, kept alongside the
/// compact graph so traversal can map ranges to present cells on demand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedRange {
    pub(crate) sheet_ids: Vec<SheetId>,
    pub(crate) bounds: RangeBounds,
}

/// Immutable deterministic property graph with indexes and traversal views.
#[derive(Debug, Clone)]
pub struct WorkbookGraph {
    pub(crate) nodes: Vec<Node>,
    pub(crate) edges: Vec<Edge>,
    pub(crate) node_index: BTreeMap<NodeId, usize>,
    pub(crate) edge_index: BTreeMap<EdgeId, usize>,
    pub(crate) nodes_by_kind: BTreeMap<NodeKind, Vec<usize>>,
    pub(crate) sheet_by_id: BTreeMap<SheetId, NodeId>,
    pub(crate) sheet_by_folded_name: BTreeMap<String, NodeId>,
    pub(crate) cells_by_sheet_addr: BTreeMap<SheetId, BTreeMap<CellAddr, NodeId>>,
    pub(crate) range_keys: BTreeMap<RangeKey, NodeId>,
    pub(crate) range_node_keys: BTreeMap<NodeId, RangeKey>,
    pub(crate) range_membership: BTreeMap<NodeId, ResolvedRange>,
    pub(crate) outgoing: Vec<Vec<usize>>,
    pub(crate) incoming: Vec<Vec<usize>>,
    pub(crate) cell_dependency_precedents: Vec<Vec<usize>>,
    pub(crate) cell_dependency_dependents: Vec<Vec<usize>>,
}

impl PartialEq for WorkbookGraph {
    fn eq(&self, other: &Self) -> bool {
        self.nodes == other.nodes && self.edges == other.edges
    }
}

impl WorkbookGraph {
    pub(crate) fn from_assembled(
        mut nodes: Vec<Node>,
        mut edges: Vec<Edge>,
        range_keys: BTreeMap<RangeKey, NodeId>,
        range_membership: BTreeMap<NodeId, ResolvedRange>,
        cells_by_sheet_addr: BTreeMap<SheetId, BTreeMap<CellAddr, NodeId>>,
    ) -> Self {
        nodes.sort_by(|left, right| left.id.cmp(&right.id));
        edges.sort_by(|left, right| left.id.cmp(&right.id));

        let mut node_index = BTreeMap::new();
        let mut nodes_by_kind: BTreeMap<NodeKind, Vec<usize>> = BTreeMap::new();
        let mut sheet_by_id = BTreeMap::new();
        let mut sheet_by_folded_name = BTreeMap::new();
        for (index, node) in nodes.iter().enumerate() {
            node_index.insert(node.id.clone(), index);
            nodes_by_kind.entry(node.kind).or_default().push(index);
            if node.kind == NodeKind::Sheet {
                if let Some(GraphValue::String(sheet_id_text)) = node.properties.get("sheet_id")
                    && let Ok(sheet_id) = SheetId::parse(sheet_id_text)
                {
                    sheet_by_id.insert(sheet_id, node.id.clone());
                }
                if let Some(GraphValue::String(name)) = node.properties.get("name") {
                    sheet_by_folded_name.insert(name.to_lowercase(), node.id.clone());
                }
            }
        }

        let mut edge_index = BTreeMap::new();
        for (index, edge) in edges.iter().enumerate() {
            edge_index.insert(edge.id.clone(), index);
        }

        let mut outgoing: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
        let mut incoming: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
        for (edge_position, edge) in edges.iter().enumerate() {
            let Some(&from_index) = node_index.get(&edge.from) else {
                continue;
            };
            let Some(&to_index) = node_index.get(&edge.to) else {
                continue;
            };
            outgoing[from_index].push(edge_position);
            incoming[to_index].push(edge_position);
        }
        sort_adjacency(&mut outgoing, &edges, true);
        sort_adjacency(&mut incoming, &edges, false);

        let range_node_keys = range_keys
            .iter()
            .map(|(key, node_id)| (node_id.clone(), key.clone()))
            .collect();
        let mut graph = Self {
            nodes,
            edges,
            node_index,
            edge_index,
            nodes_by_kind,
            sheet_by_id,
            sheet_by_folded_name,
            cells_by_sheet_addr,
            range_keys,
            range_node_keys,
            range_membership,
            outgoing,
            incoming,
            cell_dependency_precedents: Vec::new(),
            cell_dependency_dependents: Vec::new(),
        };
        graph.build_cell_dependencies();
        graph
    }

    fn build_cell_dependencies(&mut self) {
        let count = self.nodes.len();
        let mut precedents = vec![Vec::new(); count];
        let mut dependents = vec![Vec::new(); count];

        for index in 0..count {
            if self.nodes[index].kind != NodeKind::Cell {
                continue;
            }
            let mut cells = BTreeSet::new();
            for &edge_position in &self.outgoing[index] {
                let edge = &self.edges[edge_position];
                if edge.kind != EdgeKind::References {
                    continue;
                }
                if let Some(&target_index) = self.node_index.get(&edge.to) {
                    let mut visited = BTreeSet::new();
                    for cell_index in self.resolve_node_cells_inner(target_index, &mut visited) {
                        cells.insert(cell_index);
                    }
                }
            }
            precedents[index] = cells.into_iter().collect();
            for &precedent in &precedents[index] {
                dependents[precedent].push(index);
            }
        }
        for list in &mut dependents {
            list.sort_unstable();
            list.dedup();
        }
        self.cell_dependency_precedents = precedents;
        self.cell_dependency_dependents = dependents;
    }

    /// Resolves a node to the sorted node indices of present cells it covers or
    /// depends on.
    ///
    /// - `Cell`: itself;
    /// - `Range`: present cells inside resolved sheet/bounds coverage;
    /// - `DefinedName`: cells reached through `defines` edges (cycle-safe);
    /// - `Table`/`TableColumn`: cells reached through `table_region`/`column_region`;
    /// - everything else (external/dynamic/unresolved): no present cells.
    pub(crate) fn resolve_node_cells(&self, node_index: usize) -> Vec<usize> {
        let mut visited = BTreeSet::new();
        self.resolve_node_cells_inner(node_index, &mut visited)
    }

    pub(crate) fn resolve_node_cells_inner(
        &self,
        start_index: usize,
        visited: &mut BTreeSet<usize>,
    ) -> Vec<usize> {
        let mut cells = BTreeSet::new();
        let mut stack = vec![start_index];
        while let Some(index) = stack.pop() {
            if !visited.insert(index) {
                continue;
            }
            let Some(node) = self.nodes.get(index) else {
                continue;
            };
            match node.kind {
                NodeKind::Cell => {
                    cells.insert(index);
                }
                NodeKind::Range => {
                    if let Some(resolved) = self.range_membership.get(&node.id) {
                        for sheet_id in &resolved.sheet_ids {
                            if let Some(sheet_cells) = self.cells_by_sheet_addr.get(sheet_id) {
                                for cell_id in self.cells_in_bounds(sheet_cells, resolved.bounds) {
                                    if let Some(&cell_index) = self.node_index.get(cell_id) {
                                        cells.insert(cell_index);
                                    }
                                }
                            }
                        }
                    }
                }
                NodeKind::DefinedName => {
                    for &edge_position in &self.outgoing[index] {
                        let edge = &self.edges[edge_position];
                        if edge.kind == EdgeKind::Defines
                            && let Some(&target_index) = self.node_index.get(&edge.to)
                        {
                            stack.push(target_index);
                        }
                    }
                }
                NodeKind::Table => {
                    for &edge_position in &self.outgoing[index] {
                        let edge = &self.edges[edge_position];
                        if edge.kind == EdgeKind::TableRegion
                            && let Some(&target_index) = self.node_index.get(&edge.to)
                        {
                            stack.push(target_index);
                        }
                    }
                }
                NodeKind::TableColumn => {
                    for &edge_position in &self.outgoing[index] {
                        let edge = &self.edges[edge_position];
                        if edge.kind == EdgeKind::ColumnRegion
                            && let Some(&target_index) = self.node_index.get(&edge.to)
                        {
                            stack.push(target_index);
                        }
                    }
                }
                NodeKind::Workbook | NodeKind::Sheet | NodeKind::ExternalWorkbook => {}
            }
        }
        cells.into_iter().collect()
    }

    fn cells_in_bounds<'a>(
        &self,
        sheet_cells: &'a BTreeMap<CellAddr, NodeId>,
        bounds: RangeBounds,
    ) -> Vec<&'a NodeId> {
        let top_left = bounds.top_left();
        let bottom_right = bounds.bottom_right();
        sheet_cells
            .range(top_left..=bottom_right)
            .filter(|(addr, _)| bounds.contains(**addr))
            .map(|(_, node_id)| node_id)
            .collect()
    }

    /// Returns all nodes in deterministic ascending [`NodeId`] order.
    #[must_use]
    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    /// Returns all edges in deterministic ascending [`EdgeId`] order.
    #[must_use]
    pub fn edges(&self) -> &[Edge] {
        &self.edges
    }

    /// Returns the number of nodes.
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Returns the number of edges.
    #[must_use]
    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }

    /// Iterates edges of `kind` in ascending edge-ID order.
    pub fn edges_of_kind(&self, kind: EdgeKind) -> impl Iterator<Item = &Edge> + '_ {
        self.edges.iter().filter(move |edge| edge.kind == kind)
    }

    /// Looks up a node by ID.
    #[must_use]
    pub fn node(&self, id: &NodeId) -> Option<&Node> {
        self.node_index
            .get(id)
            .and_then(|&index| self.nodes.get(index))
    }

    /// Looks up an edge by ID.
    #[must_use]
    pub fn edge(&self, id: &EdgeId) -> Option<&Edge> {
        self.edge_index
            .get(id)
            .and_then(|&index| self.edges.get(index))
    }

    /// Iterates nodes of `kind` in ascending ID order.
    pub fn nodes_of_kind(&self, kind: NodeKind) -> impl Iterator<Item = &Node> + '_ {
        self.nodes_by_kind
            .get(&kind)
            .into_iter()
            .flat_map(|indices| indices.iter())
            .filter_map(move |&index| self.nodes.get(index))
    }

    /// Iterates node IDs of `kind` in ascending ID order.
    pub fn node_ids_of_kind(&self, kind: NodeKind) -> impl Iterator<Item = &NodeId> + '_ {
        self.nodes_by_kind
            .get(&kind)
            .into_iter()
            .flat_map(|indices| indices.iter())
            .filter_map(move |&index| self.nodes.get(index).map(|node| &node.id))
    }

    /// Returns the root workbook node, if present.
    #[must_use]
    pub fn workbook_node(&self) -> Option<&Node> {
        self.nodes_of_kind(NodeKind::Workbook).next()
    }

    /// Looks up a sheet node by stable [`SheetId`].
    #[must_use]
    pub fn sheet_node(&self, sheet_id: &SheetId) -> Option<&Node> {
        self.sheet_by_id.get(sheet_id).and_then(|id| self.node(id))
    }

    /// Looks up a sheet node by name (case-insensitive).
    #[must_use]
    pub fn sheet_node_by_name(&self, name: &str) -> Option<&Node> {
        self.sheet_by_folded_name
            .get(&name.to_lowercase())
            .and_then(|id| self.node(id))
    }

    /// Looks up a present cell node by sheet ID and address.
    #[must_use]
    pub fn cell_node(&self, sheet_id: &SheetId, addr: CellAddr) -> Option<&Node> {
        self.cell_node_id(sheet_id, addr)
            .and_then(|id| self.node(id))
    }

    /// Looks up a present cell node ID by sheet ID and address.
    #[must_use]
    pub fn cell_node_id(&self, sheet_id: &SheetId, addr: CellAddr) -> Option<&NodeId> {
        self.cells_by_sheet_addr
            .get(sheet_id)
            .and_then(|cells| cells.get(&addr))
    }

    /// Looks up a present cell node by sheet name (case-insensitive) and address.
    #[must_use]
    pub fn cell_node_by_name(&self, sheet_name: &str, addr: CellAddr) -> Option<&Node> {
        let sheet_id = self
            .sheet_node_by_name(sheet_name)?
            .property("sheet_id")
            .and_then(GraphValue::as_str)
            .and_then(|text| SheetId::parse(text).ok())?;
        self.cell_node(&sheet_id, addr)
    }

    /// Parses an A1 address and looks up the present cell node by sheet name.
    ///
    /// Returns `None` for invalid/out-of-bounds addresses or missing cells; never
    /// panics on arbitrary input.
    #[must_use]
    pub fn cell_node_by_a1(&self, sheet_name: &str, a1: &str) -> Option<&Node> {
        let addr = CellAddr::parse_a1(a1).ok()?;
        self.cell_node_by_name(sheet_name, addr)
    }

    /// Looks up an interned range node by its canonical [`RangeKey`].
    #[must_use]
    pub fn range_node(&self, key: &RangeKey) -> Option<&Node> {
        self.range_keys.get(key).and_then(|id| self.node(id))
    }

    /// Looks up an interned range node ID by its canonical [`RangeKey`].
    #[must_use]
    pub fn range_node_id(&self, key: &RangeKey) -> Option<&NodeId> {
        self.range_keys.get(key)
    }

    /// Iterates `(key, node id)` range interning entries in deterministic key order.
    pub fn range_keys(&self) -> impl Iterator<Item = (&RangeKey, &NodeId)> + '_ {
        self.range_keys.iter()
    }

    /// Returns the interned [`RangeKey`] for a range node, in O(log R) time.
    #[must_use]
    pub fn range_key_for_node(&self, node_id: &NodeId) -> Option<&RangeKey> {
        self.range_node_keys.get(node_id)
    }

    /// Returns outgoing edges of `node` in deterministic adjacency order.
    ///
    /// Returns an empty iterator for unknown node IDs.
    pub fn outgoing_edges(&self, node: &NodeId) -> impl Iterator<Item = &Edge> + '_ {
        self.edge_positions_for(node, true)
            .iter()
            .filter_map(move |position| self.edges.get(*position))
    }

    /// Returns incoming edges of `node` in deterministic adjacency order.
    ///
    /// Returns an empty iterator for unknown node IDs.
    pub fn incoming_edges(&self, node: &NodeId) -> impl Iterator<Item = &Edge> + '_ {
        self.edge_positions_for(node, false)
            .iter()
            .filter_map(move |position| self.edges.get(*position))
    }

    fn edge_positions_for(&self, node: &NodeId, outgoing: bool) -> &[usize] {
        let Some(&index) = self.node_index.get(node) else {
            return &[];
        };
        if outgoing {
            self.outgoing.get(index).map_or(&[], Vec::as_slice)
        } else {
            self.incoming.get(index).map_or(&[], Vec::as_slice)
        }
    }

    /// Returns the incoming/outgoing neighbor node IDs of `node` for all edge
    /// kinds, sorted by node ID and deduplicated.
    #[must_use]
    pub fn neighbors(&self, node: &NodeId) -> Vec<NodeId> {
        let mut neighbors = BTreeSet::new();
        for edge in self.outgoing_edges(node) {
            neighbors.insert(edge.to.clone());
        }
        for edge in self.incoming_edges(node) {
            neighbors.insert(edge.from.clone());
        }
        neighbors.into_iter().collect()
    }

    /// Validates graph invariants and index consistency.
    ///
    /// # Errors
    ///
    /// Returns invariant violations from [`validate_graph`] plus any internal
    /// index inconsistency detected.
    pub fn validate(&self) -> Result<(), Vec<GraphInvariantError>> {
        validate_graph(&self.nodes, &self.edges)
    }

    /// Returns an estimate of heap/vector memory used by the graph and indexes.
    ///
    /// The estimate is deterministic and intended for diagnostics and memory
    /// accounting; it is not a byte-exact allocator measurement.
    #[must_use]
    pub fn memory_estimate_bytes(&self) -> usize {
        let mut total = size_of::<Self>();
        for node in &self.nodes {
            total = total
                .saturating_add(size_of::<Node>())
                .saturating_add(node.label.len());
            for (key, value) in &node.properties {
                total = total
                    .saturating_add(key.len())
                    .saturating_add(estimate_value(value));
            }
        }
        for edge in &self.edges {
            total = total.saturating_add(size_of::<Edge>());
            for (key, value) in &edge.properties {
                total = total
                    .saturating_add(key.len())
                    .saturating_add(estimate_value(value));
            }
        }
        total = total
            .saturating_add(self.node_index.len() * (size_of::<NodeId>() + size_of::<usize>()))
            .saturating_add(self.edge_index.len() * (size_of::<EdgeId>() + size_of::<usize>()))
            .saturating_add(self.range_keys.len() * size_of::<RangeKey>());
        let adjacency_edges: usize = self.outgoing.iter().map(Vec::len).sum::<usize>()
            + self.incoming.iter().map(Vec::len).sum::<usize>()
            + self
                .cell_dependency_precedents
                .iter()
                .map(Vec::len)
                .sum::<usize>()
            + self
                .cell_dependency_dependents
                .iter()
                .map(Vec::len)
                .sum::<usize>();
        total.saturating_add(adjacency_edges.saturating_mul(size_of::<usize>()))
    }
}

fn sort_adjacency(adjacency: &mut [Vec<usize>], edges: &[Edge], outgoing: bool) {
    for list in adjacency {
        list.sort_by(|&left, &right| {
            let left_edge = &edges[left];
            let right_edge = &edges[right];
            let (left_other, right_other) = if outgoing {
                (&left_edge.to, &right_edge.to)
            } else {
                (&left_edge.from, &right_edge.from)
            };
            left_other
                .cmp(right_other)
                .then_with(|| left_edge.kind.cmp(&right_edge.kind))
                .then_with(|| left_edge.ordinal.cmp(&right_edge.ordinal))
                .then_with(|| left_edge.id.cmp(&right_edge.id))
        });
    }
}

fn estimate_value(value: &GraphValue) -> usize {
    size_of::<GraphValue>()
        + match value {
            GraphValue::String(text) => text.len(),
            GraphValue::Array(values) => values.iter().map(estimate_value).sum(),
            GraphValue::Map(entries) => entries
                .iter()
                .map(|(key, value)| key.len() + estimate_value(value))
                .sum(),
            GraphValue::Null | GraphValue::Bool(_) | GraphValue::Int(_) | GraphValue::Number(_) => {
                0
            }
        }
}

/// Derives a range node ID for `key` under `workbook_id`.
///
/// Convenience wrapper around [`crate::ids::range_node_id`] used by tests and
/// consumers that want to pre-compute node IDs.
#[must_use]
pub fn derive_range_id(workbook_id: &teburu_core::ids::WorkbookId, key: &RangeKey) -> NodeId {
    range_node_id(workbook_id, key)
}
