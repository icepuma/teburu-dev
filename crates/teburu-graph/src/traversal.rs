//! Deterministic traversal, dependency analysis, cycle detection, topological
//! ordering, and subgraph extraction.
//!
//! # Dependency semantics
//!
//! The semantic dependency graph used by [`WorkbookGraph::direct_precedents`],
//! [`WorkbookGraph::direct_dependents`], transitive variants, impact analysis,
//! SCC/cycle detection, and topological ordering follows `references` and
//! `defines` edges and resolves range/name targets to **present [`NodeKind::Cell`]
//! nodes** using the graph's compact range-membership metadata:
//!
//! - A formula cell's `references` edge to a resolved range (single-sheet,
//!   bounds, whole row/column, 3D, or resolved structured range) expands to the
//!   present cells covered by that range; blank cells are never materialized.
//! - A `references` edge to a defined name follows the name's `defines` edges
//!   (cycle-safe) to its target ranges/cells.
//! - External, dynamic (`INDIRECT`/`OFFSET`), unresolved, and blank targets
//!   contribute no present cells to cell-level dependency results.
//! - `direct_dependents` on a cell returns the formula cells whose resolved
//!   direct precedents include it; on a range/table/column it aggregates the
//!   affected formulas and contained cells; on a defined name it returns cells
//!   referencing that name.
//!
//! Structural `contains`, `table_region`, `column_region`, `structured_table`,
//! and `external` edges are part of the property graph and are traversed by
//! [`WorkbookGraph::neighborhood`] and [`WorkbookGraph::subgraph`], but are not
//! cell-dependency edges.
//!
//! Every traversal returns results in deterministic order (ascending
//! [`NodeId`] unless documented otherwise) independent of insertion order.

use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap, VecDeque};
use std::fmt;

use teburu_core::ids::NodeId;

use crate::graph::WorkbookGraph;
use crate::model::{Edge, Node, NodeKind};
use crate::validate::{GraphInvariantError, validate_graph};

/// Direction used when extracting a graph neighborhood.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    /// Follow outgoing edges (`from → to`).
    Outgoing,
    /// Follow incoming edges (`to ← from`).
    Incoming,
    /// Follow edges in both directions.
    Both,
}

impl Direction {
    /// Returns the stable lowercase direction name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Outgoing => "outgoing",
            Self::Incoming => "incoming",
            Self::Both => "both",
        }
    }
}

impl fmt::Display for Direction {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Extracted induced subgraph with deterministic sorted nodes and edges.
#[derive(Debug, Clone, PartialEq)]
pub struct Subgraph {
    /// Nodes in ascending [`NodeId`] order.
    pub nodes: Vec<Node>,
    /// Edges whose endpoints are both in `nodes`, in ascending edge-ID order.
    pub edges: Vec<Edge>,
}

impl Subgraph {
    /// Returns node IDs in deterministic order.
    #[must_use]
    pub fn node_ids(&self) -> Vec<NodeId> {
        self.nodes.iter().map(|node| node.id.clone()).collect()
    }

    /// Returns edge IDs in deterministic order.
    #[must_use]
    pub fn edge_ids(&self) -> Vec<teburu_core::ids::EdgeId> {
        self.edges.iter().map(|edge| edge.id.clone()).collect()
    }

    /// Validates the extracted subgraph with [`validate_graph`].
    ///
    /// # Errors
    ///
    /// Returns invariant violations if the subgraph table is inconsistent.
    pub fn validate(&self) -> Result<(), Vec<GraphInvariantError>> {
        validate_graph(&self.nodes, &self.edges)
    }
}

/// Error returned when no deterministic topological order exists because the
/// cell dependency graph contains cycles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopologicalOrderError {
    /// Cyclic strongly connected components (each sorted by [`NodeId`]).
    pub cycles: Vec<Vec<NodeId>>,
}

impl fmt::Display for TopologicalOrderError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "dependency graph contains {} cyclic component(s)",
            self.cycles.len()
        )?;
        for component in &self.cycles {
            write!(formatter, " [")?;
            for (index, node) in component.iter().enumerate() {
                if index > 0 {
                    formatter.write_str(", ")?;
                }
                write!(formatter, "{node}")?;
            }
            formatter.write_str("]")?;
        }
        Ok(())
    }
}

impl std::error::Error for TopologicalOrderError {}

impl WorkbookGraph {
    fn indices_to_ids(&self, mut indices: Vec<usize>) -> Vec<NodeId> {
        indices.sort_unstable();
        indices.dedup();
        indices
            .into_iter()
            .filter_map(|index| self.indexes().nodes.get(index).map(|node| node.id.clone()))
            .collect()
    }

    fn is_cell(&self, index: usize) -> bool {
        self.indexes()
            .nodes
            .get(index)
            .is_some_and(|node| node.kind == NodeKind::Cell)
    }

    // The cells behind entries of a dependency list. An entry that is not a
    // cell stands for the cells in its own list.
    fn linked_cells(
        &self,
        entries: impl IntoIterator<Item = usize>,
        lists: &[Vec<usize>],
    ) -> Vec<usize> {
        let mut cells = Vec::new();
        for entry in entries.into_iter().collect::<BTreeSet<_>>() {
            if self.is_cell(entry) {
                cells.push(entry);
            } else if let Some(list) = lists.get(entry) {
                cells.extend(list);
            }
        }
        cells
    }

    // The cells that `start` reaches through the dependency lists, without
    // the `excluded` nodes.
    fn reachable_cells(
        &self,
        excluded: &[NodeId],
        start: &[NodeId],
        lists: &[Vec<usize>],
    ) -> Vec<NodeId> {
        let position = |id: &NodeId| self.indexes().position(id);
        let mut visited: BTreeSet<usize> = excluded.iter().filter_map(position).collect();
        let mut queue: VecDeque<usize> = start
            .iter()
            .filter_map(position)
            .filter(|&index| visited.insert(index))
            .collect();
        let mut cells = Vec::new();
        while let Some(index) = queue.pop_front() {
            if self.is_cell(index) {
                cells.push(index);
            }
            for &next in lists.get(index).into_iter().flatten() {
                if visited.insert(next) {
                    queue.push_back(next);
                }
            }
        }
        self.indices_to_ids(cells)
    }

    // Strongly connected components of the dependency lists, as node
    // positions. Iterative Kosaraju search.
    fn linked_components(&self) -> Vec<Vec<usize>> {
        fn list(lists: &[Vec<usize>], node: usize) -> &[usize] {
            lists.get(node).map_or(&[], Vec::as_slice)
        }
        let indexes = self.indexes();
        let mut visited = BTreeSet::new();
        let mut finish_order: Vec<usize> = Vec::new();
        for &start in self.cell_indices_in_order() {
            if !visited.insert(start) {
                continue;
            }
            let mut stack: Vec<(usize, usize)> = vec![(start, 0)];
            while let Some((node, cursor)) = stack.last_mut() {
                let adjacency = list(&indexes.cell_dependency_precedents, *node);
                if let Some(&next) = adjacency.get(*cursor) {
                    *cursor += 1;
                    if visited.insert(next) {
                        stack.push((next, 0));
                    }
                } else {
                    finish_order.push(*node);
                    stack.pop();
                }
            }
        }
        let mut assigned = BTreeSet::new();
        let mut components = Vec::new();
        for &start in finish_order.iter().rev() {
            if !assigned.insert(start) {
                continue;
            }
            let mut component = Vec::new();
            let mut stack = vec![start];
            while let Some(node) = stack.pop() {
                component.push(node);
                for &next in list(&indexes.cell_dependency_dependents, node) {
                    if assigned.insert(next) {
                        stack.push(next);
                    }
                }
            }
            components.push(component);
        }
        components
    }

    // Keeps the cells of each component, in the documented order.
    fn cell_components(&self, components: impl Iterator<Item = Vec<usize>>) -> Vec<Vec<NodeId>> {
        let mut components: Vec<Vec<usize>> = components
            .map(|mut component| {
                component.retain(|&index| self.is_cell(index));
                component.sort_unstable();
                component
            })
            .filter(|component| !component.is_empty())
            .collect();
        components.sort_by_key(|component| component[0]);
        components
            .into_iter()
            .map(|component| self.indices_to_ids(component))
            .collect()
    }

    fn cell_indices_in_order(&self) -> &[usize] {
        self.indexes()
            .nodes_by_kind
            .get(&NodeKind::Cell)
            .map_or(&[], Vec::as_slice)
    }

    fn referencing_cell_indices(&self, target_index: usize) -> Vec<usize> {
        let mut cells = Vec::new();
        let Some(edges) = self.indexes().incoming.get(target_index) else {
            return cells;
        };
        for &edge_position in edges {
            let Some(edge) = self.indexes().edges.get(edge_position) else {
                continue;
            };
            if edge.kind != crate::model::EdgeKind::References {
                continue;
            }
            let Some(from_index) = self.indexes().position(&edge.from) else {
                continue;
            };
            if self
                .indexes()
                .nodes
                .get(from_index)
                .is_some_and(|node| node.kind == NodeKind::Cell)
            {
                cells.push(from_index);
            }
        }
        cells.sort_unstable();
        cells.dedup();
        cells
    }

    /// Returns direct precedent cells of `node`.
    ///
    /// - For a [`NodeKind::Cell`]: present cells whose resolved references are
    ///   depended on by the cell formula (directly or through defined names).
    /// - For a [`NodeKind::Range`], [`NodeKind::Table`], or
    ///   [`NodeKind::TableColumn`]: present cells covered by the range/region.
    /// - For a [`NodeKind::DefinedName`]: present cells reached through its
    ///   `defines` edges (cycle-safe).
    /// - For other kinds or unknown IDs: empty.
    ///
    /// Results are sorted by ascending [`NodeId`]. Complexity: O(deg) for cells
    /// (precomputed index) and O(cells covered) for range/name inputs.
    #[must_use]
    pub fn direct_precedents(&self, node: &NodeId) -> Vec<NodeId> {
        if let Some(links) = self.compact_links(node, false) {
            return links;
        }
        let Some(index) = self.indexes().position(node) else {
            return Vec::new();
        };
        match self.indexes().nodes[index].kind {
            NodeKind::Cell => {
                let lists = &self.indexes().cell_dependency_precedents;
                let entries = lists.get(index).into_iter().flatten().copied();
                self.indices_to_ids(self.linked_cells(entries, lists))
            }
            NodeKind::Range | NodeKind::DefinedName | NodeKind::Table | NodeKind::TableColumn => {
                self.indices_to_ids(self.indexes().resolve_node_cells(index))
            }
            NodeKind::Workbook | NodeKind::Sheet | NodeKind::ExternalWorkbook => Vec::new(),
        }
    }

    /// Returns direct dependent cells of `node`.
    ///
    /// - For a [`NodeKind::Cell`]: formula cells whose direct precedents include
    ///   the cell.
    /// - For a [`NodeKind::Range`], [`NodeKind::Table`], or
    ///   [`NodeKind::TableColumn`]: formula cells referencing the node plus
    ///   formula cells depending on present cells covered by it.
    /// - For a [`NodeKind::DefinedName`]: formula cells with a `references` edge
    ///   to the name.
    /// - For other kinds or unknown IDs: empty.
    ///
    /// Results are sorted by ascending [`NodeId`]. Complexity: O(deg + affected
    /// present cells).
    #[must_use]
    pub fn direct_dependents(&self, node: &NodeId) -> Vec<NodeId> {
        if let Some(links) = self.compact_links(node, true) {
            return links;
        }
        let Some(index) = self.indexes().position(node) else {
            return Vec::new();
        };
        let lists = &self.indexes().cell_dependency_dependents;
        let dependents = |cells: &[usize]| {
            let entries = cells.iter().filter_map(|&cell| lists.get(cell)).flatten();
            self.linked_cells(entries.copied(), lists)
        };
        let cells = match self.indexes().nodes[index].kind {
            NodeKind::Cell => dependents(&[index]),
            NodeKind::Range | NodeKind::Table | NodeKind::TableColumn => {
                let mut cells = dependents(&self.indexes().resolve_node_cells(index));
                cells.extend(self.referencing_cell_indices(index));
                cells
            }
            NodeKind::DefinedName => self.referencing_cell_indices(index),
            NodeKind::Workbook | NodeKind::Sheet | NodeKind::ExternalWorkbook => Vec::new(),
        };
        self.indices_to_ids(cells)
    }

    /// Returns all transitive precedent cells of `node` (excluding `node`
    /// itself, even in cycles), sorted by ascending [`NodeId`].
    ///
    /// Complexity: O(V + E) over the cell dependency graph reachable from
    /// `node`; iterative BFS keeps cycles safe and stack-free.
    #[must_use]
    pub fn transitive_precedents(&self, node: &NodeId) -> Vec<NodeId> {
        self.reachable_cells(
            std::slice::from_ref(node),
            &self.direct_precedents(node),
            &self.indexes().cell_dependency_precedents,
        )
    }

    /// Returns all transitive dependent cells of `node` (excluding `node`
    /// itself, even in cycles), sorted by ascending [`NodeId`].
    ///
    /// Complexity: O(V + E) over the reachable cell dependency graph.
    #[must_use]
    pub fn transitive_dependents(&self, node: &NodeId) -> Vec<NodeId> {
        self.reachable_cells(
            std::slice::from_ref(node),
            &self.direct_dependents(node),
            &self.indexes().cell_dependency_dependents,
        )
    }

    /// Returns the impact set of `inputs`: all cells that depend directly or
    /// transitively on any input node, excluding the input nodes themselves.
    ///
    /// Deduplicated and sorted by ascending [`NodeId`]. Complexity: O(V + E)
    /// worst case over the affected cell dependency subgraph.
    #[must_use]
    pub fn impact_set(&self, inputs: &[NodeId]) -> Vec<NodeId> {
        let start: Vec<NodeId> = inputs
            .iter()
            .flat_map(|input| self.direct_dependents(input))
            .collect();
        self.reachable_cells(inputs, &start, &self.indexes().cell_dependency_dependents)
    }

    /// Computes strongly connected components of the cell dependency graph.
    ///
    /// Components are sorted by their smallest [`NodeId`] and members within
    /// each component are sorted by [`NodeId`]. Isolated cells form singleton
    /// components. Uses iterative Kosaraju DFS so large graphs never overflow
    /// the call stack. Complexity: O(V + E) over present cells.
    #[must_use]
    pub fn strongly_connected_components(&self) -> Vec<Vec<NodeId>> {
        self.cell_components(self.linked_components().into_iter())
    }

    /// Returns cyclic strongly connected components of the cell dependency graph.
    ///
    /// A component is cyclic if it has more than one cell or contains a
    /// self-reference. Components and members are deterministically sorted by
    /// [`NodeId`]. Complexity: O(V + E) for the first call. The graph keeps the
    /// result.
    #[must_use]
    pub fn cycles(&self) -> Vec<Vec<NodeId>> {
        let indexes = self.indexes();
        let find = || {
            let precedents = &indexes.cell_dependency_precedents;
            // A cycle has several nodes, or one cell that reads itself.
            let cyclic = |component: &Vec<usize>| {
                component.len() > 1
                    || precedents
                        .get(component[0])
                        .is_some_and(|list| list.contains(&component[0]))
            };
            self.cell_components(self.linked_components().into_iter().filter(cyclic))
        };
        indexes.cycles.get_or_init(find).clone()
    }

    /// Returns whether the cell dependency graph contains any cycle.
    #[must_use]
    pub fn has_cycle(&self) -> bool {
        !self.cycles().is_empty()
    }

    /// Returns a deterministic topological order of all present cells with
    /// dependencies before dependents.
    ///
    /// Ready cells are chosen in ascending [`NodeId`] order (independent of
    /// insertion order). Returns [`TopologicalOrderError`] with cyclic
    /// components if the dependency graph is cyclic; never panics or loops on
    /// cycles. Complexity: O((V + E) log V).
    ///
    /// # Errors
    ///
    /// Returns [`TopologicalOrderError`] when one or more cell cycles exist.
    pub fn topological_order(&self) -> Result<Vec<NodeId>, TopologicalOrderError> {
        let cells = self.cell_indices_in_order();
        let indexes = self.indexes();
        // How many entries of its list each node still waits for.
        let mut waiting: Vec<usize> = (0..indexes.nodes.len())
            .map(|index| {
                indexes
                    .cell_dependency_precedents
                    .get(index)
                    .map_or(0, Vec::len)
            })
            .collect();
        let mut ready: BinaryHeap<Reverse<usize>> = cells
            .iter()
            .filter(|&&index| waiting[index] == 0)
            .map(|&index| Reverse(index))
            .collect();
        let mut order = Vec::with_capacity(cells.len());
        while let Some(Reverse(cell)) = ready.pop() {
            order.push(indexes.nodes[cell].id.clone());
            // A node that stands for several cells is done with its last cell.
            let mut done = vec![cell];
            while let Some(index) = done.pop() {
                for &dependent in indexes
                    .cell_dependency_dependents
                    .get(index)
                    .into_iter()
                    .flatten()
                {
                    let Some(count) = waiting.get_mut(dependent) else {
                        continue;
                    };
                    *count = count.saturating_sub(1);
                    if *count > 0 {
                        continue;
                    }
                    if self.is_cell(dependent) {
                        ready.push(Reverse(dependent));
                    } else {
                        done.push(dependent);
                    }
                }
            }
        }
        if order.len() == cells.len() {
            Ok(order)
        } else {
            Err(TopologicalOrderError {
                cycles: self.cycles(),
            })
        }
    }

    /// Returns all nodes within `depth` hops of `seeds` over all edge kinds.
    ///
    /// Seeds are at depth 0 and included when they exist. Unknown seed IDs are
    /// ignored. Results are deduplicated and sorted by ascending [`NodeId`].
    /// Complexity: O(V_depth + E_depth + k log k).
    #[must_use]
    pub fn neighborhood(
        &self,
        seeds: &[NodeId],
        depth: usize,
        direction: Direction,
    ) -> Vec<NodeId> {
        let mut visited = BTreeSet::new();
        let mut queue: VecDeque<(usize, usize)> = VecDeque::new();
        for seed in seeds {
            if let Some(index) = self.indexes().position(seed)
                && visited.insert(seed.clone())
            {
                queue.push_back((index, 0));
            }
        }
        while let Some((index, distance)) = queue.pop_front() {
            if distance >= depth {
                continue;
            }
            let mut visit_edge = |edge_position: usize, next_index: Option<usize>| {
                if let Some(next_index) = next_index
                    && let Some(node) = self.indexes().nodes.get(next_index)
                    && visited.insert(node.id.clone())
                {
                    queue.push_back((next_index, distance + 1));
                }
                let _ = edge_position;
            };
            if matches!(direction, Direction::Outgoing | Direction::Both)
                && let Some(edges) = self.indexes().outgoing.get(index)
            {
                for &edge_position in edges {
                    let next_index = self
                        .indexes()
                        .edges
                        .get(edge_position)
                        .and_then(|edge| self.indexes().position(&edge.to));
                    visit_edge(edge_position, next_index);
                }
            }
            if matches!(direction, Direction::Incoming | Direction::Both)
                && let Some(edges) = self.indexes().incoming.get(index)
            {
                for &edge_position in edges {
                    let next_index = self
                        .indexes()
                        .edges
                        .get(edge_position)
                        .and_then(|edge| self.indexes().position(&edge.from));
                    visit_edge(edge_position, next_index);
                }
            }
        }
        visited.into_iter().collect()
    }

    /// Extracts the subgraph induced by `nodes` (unknown IDs are ignored).
    ///
    /// Returned nodes and edges are sorted deterministically; only edges whose
    /// both endpoints are selected are included. Complexity: O(N + E) scanning
    /// the edge table with O(log V) membership checks.
    #[must_use]
    pub fn induced_subgraph(&self, nodes: &[NodeId]) -> Subgraph {
        let selected: BTreeSet<NodeId> = nodes
            .iter()
            .filter(|id| self.indexes().position(id).is_some())
            .cloned()
            .collect();
        let selected_nodes: Vec<Node> = selected
            .iter()
            .filter_map(|id| self.node(id).cloned())
            .collect();
        let selected_edges: Vec<Edge> = self
            .indexes()
            .edges
            .iter()
            .filter(|edge| selected.contains(&edge.from) && selected.contains(&edge.to))
            .cloned()
            .collect();
        Subgraph {
            nodes: selected_nodes,
            edges: selected_edges,
        }
    }

    /// Extracts an induced subgraph from `seeds` plus an optional undirected
    /// neighborhood depth.
    ///
    /// With `depth = None`, the subgraph induced by `seeds` alone is returned.
    /// With `depth = Some(d)`, all nodes within `d` hops (both directions over
    /// all edge kinds) are selected first, then the induced subgraph is
    /// extracted.
    #[must_use]
    pub fn subgraph(&self, seeds: &[NodeId], depth: Option<usize>) -> Subgraph {
        match depth {
            Some(depth) => {
                let selected = self.neighborhood(seeds, depth, Direction::Both);
                self.induced_subgraph(&selected)
            }
            None => self.induced_subgraph(seeds),
        }
    }
}
