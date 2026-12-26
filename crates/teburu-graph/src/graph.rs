//! Immutable indexed property graph storage and lookup APIs.
//!
//! Arithmetic sheets can keep point dependencies in a compact index. Counts
//! and direct queries on linked cells use this index. The first request for
//! full property records or general traversal builds a shared immutable view.
//! The expanded view stores nodes and edges in deterministic ID-sorted vectors
//! and builds traversal indexes on first use. Both are shared by clones.
//!
//! - binary search for individual IDs and a prefix directory for traversal;
//! - sorted per-kind node index lists;
//! - sheet ID/name, sheet+cell address, and range-key lookup maps;
//! - packed outgoing/incoming adjacency lists (edge indices sorted by
//!   counterpart node ID, edge kind, ordinal, and edge ID);
//! - derived sparse cell-dependency adjacency vectors used by traversal and
//!   cycle/topological APIs.
//!
//! Range nodes are never expanded into blank cells. The derived cell-dependency
//! index only records links between present cells that are actually covered by
//! a referenced range, queried through per-sheet `BTreeMap` address indexes.

mod adjacency;
mod compact;
mod positions;
pub(crate) use adjacency::Adjacency;
pub(crate) use compact::collect as collect_arithmetic;
use compact::{Compact, CompactCellLookup};
use positions::Positions;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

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
    storage: Arc<Storage>,
    lookup: Arc<OnceLock<Indexes>>,
}

#[derive(Debug)]
enum Storage {
    Expanded(Arc<Records>),
    Compact(Box<Compact>, OnceLock<Arc<Records>>),
}

#[derive(Debug)]
pub(crate) struct Records {
    pub(crate) nodes: Vec<Node>,
    pub(crate) edges: Vec<Edge>,
    pub(crate) cells_by_sheet_addr: BTreeMap<SheetId, Vec<(CellAddr, NodeId)>>,
    pub(crate) range_keys: BTreeMap<RangeKey, NodeId>,
    pub(crate) range_membership: BTreeMap<NodeId, ResolvedRange>,
}

impl std::ops::Deref for Indexes {
    type Target = Records;
    fn deref(&self) -> &Records {
        &self.records
    }
}

#[derive(Debug)]
pub(crate) struct Indexes {
    records: Arc<Records>,
    node_index: Positions,
    pub(crate) nodes_by_kind: BTreeMap<NodeKind, Vec<usize>>,
    pub(crate) sheet_by_id: BTreeMap<SheetId, NodeId>,
    pub(crate) sheet_by_folded_name: BTreeMap<String, NodeId>,
    pub(crate) range_node_keys: BTreeMap<NodeId, RangeKey>,
    pub(crate) outgoing: Adjacency,
    pub(crate) incoming: Adjacency,
    // Dependency lists by node position. An entry is a cell, or a node that
    // stands for the cells in its own list.
    pub(crate) cell_dependency_precedents: Vec<Vec<usize>>,
    pub(crate) cell_dependency_dependents: Vec<Vec<usize>>,
    pub(crate) cycles: OnceLock<Vec<Vec<NodeId>>>,
}

impl PartialEq for WorkbookGraph {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.storage, &other.storage)
            || (self.nodes() == other.nodes() && self.edges() == other.edges())
    }
}

impl Records {
    pub(crate) fn from_assembled(
        nodes: Vec<Node>,
        edges: Vec<Edge>,
        range_keys: BTreeMap<RangeKey, NodeId>,
        range_membership: BTreeMap<NodeId, ResolvedRange>,
        cells_by_sheet_addr: BTreeMap<SheetId, Vec<(CellAddr, NodeId)>>,
    ) -> Self {
        Self {
            nodes,
            edges,
            range_keys,
            range_membership,
            cells_by_sheet_addr,
        }
    }
}

impl Indexes {
    pub(crate) fn position(&self, id: &NodeId) -> Option<usize> {
        self.node_index.find(&self.nodes, id)
    }

    fn build(records: Arc<Records>, compact: Option<&Compact>) -> Self {
        let Records {
            nodes,
            edges,
            range_keys,
            ..
        } = records.as_ref();
        let node_index = Positions::build(nodes);
        let mut nodes_by_kind: BTreeMap<NodeKind, Vec<usize>> = BTreeMap::new();
        let mut sheet_by_id = BTreeMap::new();
        let mut sheet_by_folded_name = BTreeMap::new();
        for (index, node) in nodes.iter().enumerate() {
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

        let (outgoing, incoming) = Adjacency::build(&node_index, nodes, edges);
        let range_node_keys = range_keys
            .iter()
            .map(|(key, node_id)| (node_id.clone(), key.clone()))
            .collect();
        let mut graph = Self {
            records,
            node_index,
            nodes_by_kind,
            sheet_by_id,
            sheet_by_folded_name,
            range_node_keys,
            outgoing,
            incoming,
            cell_dependency_precedents: Vec::new(),
            cell_dependency_dependents: Vec::new(),
            cycles: OnceLock::new(),
        };
        if let Some(compact) = compact {
            compact.index_links(&mut graph);
        } else {
            graph.build_cell_dependencies();
        }
        graph
    }

    // Builds the dependency lists. The list of a cell holds the cells that
    // its formula reads. A reference target that covers several cells is
    // listed as its own node, and that node lists the cells once. A column
    // that every row reads is then stored once, not once for each row.
    fn build_cell_dependencies(&mut self) {
        let count = self.nodes.len();
        let mut precedents = vec![Vec::new(); count];
        // What each reference target adds to the list of a cell that reads it.
        let mut links: BTreeMap<usize, Option<usize>> = BTreeMap::new();

        for index in 0..count {
            if self.nodes[index].kind != NodeKind::Cell {
                continue;
            }
            let mut entries = BTreeSet::new();
            for &edge_position in &self.outgoing[index] {
                let edge = &self.edges[edge_position];
                if edge.kind != EdgeKind::References {
                    continue;
                }
                let Some(target) = self.position(&edge.to) else {
                    continue;
                };
                let link = *links.entry(target).or_insert_with(|| {
                    let cells = self.resolve_node_cells(target);
                    match cells[..] {
                        [] => None,
                        [cell] => Some(cell),
                        _ => {
                            precedents[target] = cells;
                            Some(target)
                        }
                    }
                });
                entries.extend(link);
            }
            precedents[index] = entries.into_iter().collect();
        }
        let mut dependents = vec![Vec::new(); count];
        for (index, list) in precedents.iter().enumerate() {
            for &precedent in list {
                dependents[precedent].push(index);
            }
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
                                    if let Some(cell_index) = self.position(cell_id) {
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
                            && let Some(target_index) = self.position(&edge.to)
                        {
                            stack.push(target_index);
                        }
                    }
                }
                NodeKind::Table => {
                    for &edge_position in &self.outgoing[index] {
                        let edge = &self.edges[edge_position];
                        if edge.kind == EdgeKind::TableRegion
                            && let Some(target_index) = self.position(&edge.to)
                        {
                            stack.push(target_index);
                        }
                    }
                }
                NodeKind::TableColumn => {
                    for &edge_position in &self.outgoing[index] {
                        let edge = &self.edges[edge_position];
                        if edge.kind == EdgeKind::ColumnRegion
                            && let Some(target_index) = self.position(&edge.to)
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
        sheet_cells: &'a [(CellAddr, NodeId)],
        bounds: RangeBounds,
    ) -> impl Iterator<Item = &'a NodeId> {
        let top_left = bounds.top_left();
        let bottom_right = bounds.bottom_right();
        let start = sheet_cells.partition_point(|&(addr, _)| addr < top_left);
        let end = start + sheet_cells[start..].partition_point(|&(addr, _)| addr <= bottom_right);
        sheet_cells[start..end]
            .iter()
            .filter(move |&&(addr, _)| bounds.contains(addr))
            .map(|(_, node_id)| node_id)
    }
}

impl WorkbookGraph {
    pub(crate) fn expanded(records: Records) -> Self {
        Self {
            storage: Arc::new(Storage::Expanded(Arc::new(records))),
            lookup: Arc::default(),
        }
    }

    pub(crate) fn try_compact(
        workbook: &teburu_core::workbook::Workbook,
        revision: teburu_core::ids::Revision,
    ) -> Option<Self> {
        Compact::build(workbook, revision).map(|view| Self {
            lookup: Arc::default(),
            storage: Arc::new(Storage::Compact(Box::new(view), OnceLock::new())),
        })
    }

    pub(crate) fn indexes(&self) -> &Indexes {
        self.lookup.get_or_init(|| {
            Indexes::build(
                Arc::clone(self.records()),
                match self.storage.as_ref() {
                    Storage::Compact(view, _) => Some(view),
                    Storage::Expanded(_) => None,
                },
            )
        })
    }

    pub(crate) fn records(&self) -> &Arc<Records> {
        match self.storage.as_ref() {
            Storage::Expanded(records) => records,
            Storage::Compact(view, cache) => cache.get_or_init(|| Arc::new(view.expand())),
        }
    }

    pub(crate) fn compact_links(&self, id: &NodeId, reverse: bool) -> Option<Vec<NodeId>> {
        match self.storage.as_ref() {
            Storage::Compact(view, _) if self.lookup.get().is_none() => view.links(id, reverse),
            _ => None,
        }
    }

    /// Returns all nodes in deterministic ascending [`NodeId`] order.
    #[must_use]
    pub fn nodes(&self) -> &[Node] {
        &self.records().nodes
    }

    /// Returns all edges in deterministic ascending [`EdgeId`] order.
    #[must_use]
    pub fn edges(&self) -> &[Edge] {
        &self.records().edges
    }

    /// Returns the number of nodes.
    #[must_use]
    pub fn node_count(&self) -> usize {
        match self.storage.as_ref() {
            Storage::Compact(view, _) => view.nodes,
            Storage::Expanded(i) => i.nodes.len(),
        }
    }

    /// Returns the number of edges.
    #[must_use]
    pub fn edge_count(&self) -> usize {
        match self.storage.as_ref() {
            Storage::Compact(view, _) => view.edges,
            Storage::Expanded(i) => i.edges.len(),
        }
    }

    /// Iterates edges of `kind` in ascending edge-ID order.
    pub fn edges_of_kind(&self, kind: EdgeKind) -> impl Iterator<Item = &Edge> + '_ {
        self.edges().iter().filter(move |edge| edge.kind == kind)
    }

    /// Looks up a node by ID.
    #[must_use]
    pub fn node(&self, id: &NodeId) -> Option<&Node> {
        let records = self.nodes();
        let position = records.binary_search_by(|record| record.id.cmp(id)).ok()?;
        records.get(position)
    }

    /// Looks up an edge by ID.
    #[must_use]
    pub fn edge(&self, id: &EdgeId) -> Option<&Edge> {
        let records = self.edges();
        let position = records.binary_search_by(|record| record.id.cmp(id)).ok()?;
        records.get(position)
    }

    /// Iterates nodes of `kind` in ascending ID order.
    pub fn nodes_of_kind(&self, kind: NodeKind) -> impl Iterator<Item = &Node> + '_ {
        self.indexes()
            .nodes_by_kind
            .get(&kind)
            .into_iter()
            .flat_map(|indices| indices.iter())
            .filter_map(move |&index| self.indexes().nodes.get(index))
    }

    /// Iterates node IDs of `kind` in ascending ID order.
    pub fn node_ids_of_kind(&self, kind: NodeKind) -> impl Iterator<Item = &NodeId> + '_ {
        self.indexes()
            .nodes_by_kind
            .get(&kind)
            .into_iter()
            .flat_map(|indices| indices.iter())
            .filter_map(move |&index| self.indexes().nodes.get(index).map(|node| &node.id))
    }

    /// Returns the root workbook node, if present.
    #[must_use]
    pub fn workbook_node(&self) -> Option<&Node> {
        self.nodes_of_kind(NodeKind::Workbook).next()
    }

    /// Looks up a sheet node by stable [`SheetId`].
    #[must_use]
    pub fn sheet_node(&self, sheet_id: &SheetId) -> Option<&Node> {
        self.indexes()
            .sheet_by_id
            .get(sheet_id)
            .and_then(|id| self.node(id))
    }

    /// Looks up a sheet node by name (case-insensitive).
    #[must_use]
    pub fn sheet_node_by_name(&self, name: &str) -> Option<&Node> {
        self.indexes()
            .sheet_by_folded_name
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
        if let Storage::Compact(view, cache) = self.storage.as_ref()
            && cache.get().is_none()
        {
            match view.cell_id(sheet_id, addr) {
                CompactCellLookup::Found(id) => return Some(id),
                CompactCellLookup::Absent => return None,
                CompactCellLookup::Unlinked => {}
            }
        }
        self.records()
            .cells_by_sheet_addr
            .get(sheet_id)
            .and_then(|cells| {
                cells
                    .binary_search_by_key(&addr, |&(a, _)| a)
                    .ok()
                    .map(|i| &cells[i].1)
            })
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
        self.records()
            .range_keys
            .get(key)
            .and_then(|id| self.node(id))
    }

    /// Looks up an interned range node ID by its canonical [`RangeKey`].
    #[must_use]
    pub fn range_node_id(&self, key: &RangeKey) -> Option<&NodeId> {
        self.records().range_keys.get(key)
    }

    /// Iterates `(key, node id)` range interning entries in deterministic key order.
    pub fn range_keys(&self) -> impl Iterator<Item = (&RangeKey, &NodeId)> + '_ {
        self.records().range_keys.iter()
    }

    /// Returns the interned [`RangeKey`] for a range node, in O(log R) time.
    #[must_use]
    pub fn range_key_for_node(&self, node_id: &NodeId) -> Option<&RangeKey> {
        self.indexes().range_node_keys.get(node_id)
    }

    /// Returns outgoing edges of `node` in deterministic adjacency order.
    ///
    /// Returns an empty iterator for unknown node IDs.
    pub fn outgoing_edges(&self, node: &NodeId) -> impl Iterator<Item = &Edge> + '_ {
        self.edge_positions_for(node, true)
            .iter()
            .filter_map(move |position| self.indexes().edges.get(*position))
    }

    /// Returns incoming edges of `node` in deterministic adjacency order.
    ///
    /// Returns an empty iterator for unknown node IDs.
    pub fn incoming_edges(&self, node: &NodeId) -> impl Iterator<Item = &Edge> + '_ {
        self.edge_positions_for(node, false)
            .iter()
            .filter_map(move |position| self.indexes().edges.get(*position))
    }

    pub(crate) fn edge_positions_for(&self, node: &NodeId, outgoing: bool) -> &[usize] {
        let Some(index) = self.indexes().position(node) else {
            return &[];
        };
        if outgoing {
            self.indexes().outgoing.get(index).unwrap_or_default()
        } else {
            self.indexes().incoming.get(index).unwrap_or_default()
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
        validate_graph(&self.records().nodes, &self.records().edges)
    }

    /// Returns an estimate of heap/vector memory used by the graph and indexes.
    ///
    /// The estimate is deterministic and intended for diagnostics and memory
    /// accounting; it is not a byte-exact allocator measurement.
    #[must_use]
    pub fn memory_estimate_bytes(&self) -> usize {
        let mut total = size_of::<Self>() + size_of::<Storage>() + size_of::<OnceLock<Indexes>>();
        if let Storage::Compact(view, cache) = self.storage.as_ref() {
            total = total.saturating_add(view.memory_estimate_bytes());
            if cache.get().is_none() {
                return total;
            }
        }
        total += size_of::<Records>() + self.records().range_keys.len() * size_of::<RangeKey>();
        for node in &self.records().nodes {
            total = total
                .saturating_add(size_of::<Node>())
                .saturating_add(node.label.heap_len());
            for (key, value) in &node.properties {
                total = total
                    .saturating_add(key.heap_len())
                    .saturating_add(estimate_value(value));
            }
        }
        for edge in &self.records().edges {
            total = total.saturating_add(size_of::<Edge>());
            for (key, value) in &edge.properties {
                total = total
                    .saturating_add(key.heap_len())
                    .saturating_add(estimate_value(value));
            }
        }
        let Some(indexes) = self.lookup.get() else {
            return total;
        };
        total = total.saturating_add(indexes.node_index.bytes());
        total = total.saturating_add(
            (indexes.outgoing.storage_len() + indexes.incoming.storage_len()) * size_of::<usize>(),
        );
        let adjacency_edges: usize = [
            &indexes.cell_dependency_precedents,
            &indexes.cell_dependency_dependents,
        ]
        .into_iter()
        .flatten()
        .map(Vec::len)
        .sum();
        total.saturating_add(adjacency_edges.saturating_mul(size_of::<usize>()))
    }
}

fn estimate_value(value: &GraphValue) -> usize {
    size_of::<GraphValue>()
        + match value {
            GraphValue::String(text) => text.heap_len(),
            GraphValue::Array(values) => values.iter().map(estimate_value).sum(),
            GraphValue::Map(entries) => entries
                .iter()
                .map(|(key, value)| key.heap_len() + estimate_value(value))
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
