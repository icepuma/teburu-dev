//! Deterministic calculation dependency graph and scheduler.
//!
//! The graph is built over bound workbook formulas and records:
//!
//! - one node per formula cell (deterministic sheet-tab/row-major order);
//! - static cell/range/3D/structured dependency rectangles plus volatile and
//!   dynamic-function markers extracted from [`crate::deps`];
//! - reverse dependency indexes per sheet (blocked row/rectangle index plus a
//!   large-range bucket) for efficient edit invalidation and spill propagation;
//! - dynamic dependency ranges resolved from `INDIRECT`/`OFFSET` traces after
//!   evaluation;
//! - spill output rectangles so formulas depending on spill children receive
//!   provider edges from the spill anchor;
//! - deterministic strongly connected components and a topological schedule
//!   with stable node-id tie breaking.
//!
//! Hash-map iteration is never used in outputs; all collections are ordered
//! maps/sets and all returned node/cell lists are deterministic.

mod taco;
use taco::{Routing, Runs};

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use teburu_core::address::{CellAddr, MAX_COLS, MAX_ROWS, RangeRef};
use teburu_core::ids::SheetId;
use teburu_core::workbook::Workbook;

use crate::binder::BoundWorkbook;
use crate::deps::{Dependency, DependencyMode, extract_for_graph};
use crate::eval::CellKey;
use crate::spill::{SpillInfo, SpillStatus};
use crate::trace::{DynamicEdge, DynamicReferenceTrace};

/// Dense deterministic identifier of a formula node in a [`CalcGraph`].
pub type CalcNodeId = usize;

const ROW_BLOCK_SIZE: u32 = 64;
const LARGE_ROW_SPAN: u32 = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Rect {
    top_row: u32,
    bottom_row: u32,
    left_col: u32,
    right_col: u32,
}

impl Rect {
    fn from_bounds(bounds: RangeRef) -> Self {
        let top = bounds.top_left();
        let bottom = bounds.bottom_right();
        Self {
            top_row: top.row(),
            bottom_row: bottom.row(),
            left_col: top.col(),
            right_col: bottom.col(),
        }
    }

    fn single(addr: CellAddr) -> Self {
        Self {
            top_row: addr.row(),
            bottom_row: addr.row(),
            left_col: addr.col(),
            right_col: addr.col(),
        }
    }

    fn intersects(self, other: Self) -> bool {
        self.top_row <= other.bottom_row
            && other.top_row <= self.bottom_row
            && self.left_col <= other.right_col
            && other.left_col <= self.right_col
    }
}

/// Blocked row/rectangle index for reverse dependency lookups.
///
/// Small rectangles are indexed in row blocks of 64 rows (bounded to at most 17
/// blocks per rectangle); tall rectangles (for example whole-column
/// dependencies) are stored in a separate large-range bucket and checked on
/// query. Memory is proportional to inserted dependency rectangles rather than
/// worksheet area.
#[derive(Debug, Clone, Default)]
struct RectangleIndex {
    entries: Vec<(CalcNodeId, Rect)>,
    blocks: BTreeMap<u32, Vec<usize>>,
    large: Vec<usize>,
}

impl RectangleIndex {
    fn insert(&mut self, node: CalcNodeId, rect: Rect) {
        let index = self.entries.len();
        self.entries.push((node, rect));
        if rect.bottom_row.saturating_sub(rect.top_row) > LARGE_ROW_SPAN {
            self.large.push(index);
            return;
        }
        let start_block = (rect.top_row.saturating_sub(1)) / ROW_BLOCK_SIZE;
        let end_block = (rect.bottom_row.saturating_sub(1)) / ROW_BLOCK_SIZE;
        for block in start_block..=end_block {
            self.blocks.entry(block).or_default().push(index);
        }
    }

    fn query(&self, rect: Rect, visit: &mut dyn FnMut(usize)) {
        let mut consider = |index: usize| {
            if let Some((node, entry)) = self.entries.get(index)
                && entry.intersects(rect)
            {
                visit(*node);
            }
        };
        for index in &self.large {
            consider(*index);
        }
        let start_block = (rect.top_row.saturating_sub(1)) / ROW_BLOCK_SIZE;
        let end_block = (rect.bottom_row.saturating_sub(1)) / ROW_BLOCK_SIZE;
        for (&block, entries) in self.blocks.range(start_block..=end_block) {
            for &index in entries {
                // A query can span many blocks. Report each entry only on its first overlap.
                if block == start_block
                    || self.entries[index].1.top_row.saturating_sub(1) / ROW_BLOCK_SIZE == block
                {
                    consider(index);
                }
            }
        }
    }
}

/// Anchor coordinate index for finding provider formula nodes in a rectangle.
#[derive(Debug, Clone, Default)]
struct AnchorIndex {
    by_sheet: BTreeMap<SheetId, BTreeMap<u32, BTreeMap<u32, CalcNodeId>>>,
    columns: BTreeMap<SheetId, BTreeSet<u32>>,
}

impl AnchorIndex {
    fn insert(&mut self, sheet_id: SheetId, addr: CellAddr, node: CalcNodeId) {
        self.columns
            .entry(sheet_id.clone())
            .or_default()
            .insert(addr.col());
        self.by_sheet
            .entry(sheet_id)
            .or_default()
            .entry(addr.row())
            .or_default()
            .insert(addr.col(), node);
    }

    fn query(&self, sheet_id: &SheetId, rect: Rect, visit: &mut dyn FnMut(usize)) {
        let Some(rows) = self.by_sheet.get(sheet_id) else {
            return;
        };
        // Tall input ranges often contain no formula columns at all.
        if rect.bottom_row > rect.top_row
            && self
                .columns
                .get(sheet_id)
                .is_none_or(|cols| cols.range(rect.left_col..=rect.right_col).next().is_none())
        {
            return;
        }
        for (_, columns) in rows.range(rect.top_row..=rect.bottom_row) {
            for (_, node) in columns.range(rect.left_col..=rect.right_col) {
                visit(*node);
            }
        }
    }
}

/// Metadata for one formula node in the calculation graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalcNode {
    /// Owning sheet identifier.
    pub sheet_id: SheetId,
    /// Canonical owning sheet name.
    pub sheet_name: String,
    /// Formula cell address.
    pub address: CellAddr,
    /// Whether the binding classified this formula as opaque.
    pub opaque: bool,
    /// Whether the formula uses a volatile function.
    pub volatile: bool,
    /// Whether the formula uses `INDIRECT`/`OFFSET`.
    pub dynamic: bool,
}

impl CalcNode {
    /// Returns the node's `(sheet, address)` key.
    #[must_use]
    pub fn cell_key(&self) -> CellKey {
        (self.sheet_id.clone(), self.address)
    }
}

/// One deterministic scheduling group (single acyclic node or cyclic SCC).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleGroup {
    /// Member node ids in deterministic ascending node-id order.
    pub nodes: Vec<CalcNodeId>,
    /// Whether the group is a cyclic strongly connected component.
    pub cyclic: bool,
}

/// One cyclic strongly connected component discovered in the graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleScc {
    /// Sorted member node ids.
    pub members: Vec<CalcNodeId>,
    /// Whether the component is a single self-referencing node.
    pub self_loop: bool,
}

impl CycleScc {
    /// Returns whether the component contains more than one node.
    #[must_use]
    pub fn is_multi_node(&self) -> bool {
        self.members.len() > 1
    }
}

/// Deterministic topological schedule with SCC/cycle information.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CalcSchedule {
    /// Scheduling groups in deterministic dependency order.
    pub groups: Vec<ScheduleGroup>,
    /// Flattened node order (members of each group in ascending order).
    pub order: Vec<CalcNodeId>,
    /// Cyclic SCCs in deterministic group order.
    pub cycles: Vec<CycleScc>,
}

impl CalcSchedule {
    /// Returns whether `node` belongs to a cyclic component.
    #[must_use]
    pub fn is_cyclic(&self, node: CalcNodeId) -> bool {
        self.cycles
            .iter()
            .any(|cycle| cycle.members.contains(&node))
    }

    /// Returns the cyclic component containing `node`, if any.
    #[must_use]
    pub fn cycle_for(&self, node: CalcNodeId) -> Option<&CycleScc> {
        self.cycles
            .iter()
            .find(|cycle| cycle.members.contains(&node))
    }
}

/// Deterministic calculation dependency graph over bound workbook formulas.
#[derive(Debug, Clone)]
pub struct CalcGraph {
    schedule_cache: Option<Arc<CalcSchedule>>,
    pub(crate) dependency_count: usize,
    pub(crate) name_nodes: Vec<CalcNodeId>,
    pub(crate) fixed_edit_seeds: Vec<CalcNodeId>,
    nodes: Vec<CalcNode>,
    node_by_cell: BTreeMap<CellKey, CalcNodeId>,
    dependency_lists: Vec<Vec<Dependency>>,
    dynamic_refs: Vec<BTreeSet<DynamicReferenceTrace>>,
    spill_bounds: BTreeMap<CalcNodeId, RangeRef>,
    anchor_index: AnchorIndex,
    static_index: Runs,
    dynamic_index: Runs,
    spill_index: BTreeMap<SheetId, RectangleIndex>,
    volatile_nodes: BTreeSet<CalcNodeId>,
    dynamic_nodes: BTreeSet<CalcNodeId>,
}

impl CalcGraph {
    /// Builds a dependency graph from a bound workbook.
    #[must_use]
    pub fn from_bound_workbook(workbook: &Workbook, bound: &BoundWorkbook) -> Self {
        let _ = workbook;
        let mut name_nodes = Vec::new();
        let mut fixed_edit_seeds = Vec::new();
        let mut dependency_count = 0;
        let mut nodes = Vec::with_capacity(bound.formulas.len());
        let mut node_by_cell = BTreeMap::new();
        let mut dependency_lists = Vec::with_capacity(bound.formulas.len());
        let mut dynamic_refs = Vec::with_capacity(bound.formulas.len());
        let mut anchor_index = AnchorIndex::default();
        let mut volatile_nodes = BTreeSet::new();
        let mut dynamic_nodes = BTreeSet::new();

        for (node_id, entry) in bound.formulas.iter().enumerate() {
            let key = (entry.sheet_id.clone(), entry.address);
            node_by_cell.insert(key.clone(), node_id);
            anchor_index.insert(entry.sheet_id.clone(), entry.address, node_id);
            let (opaque, mut volatile, mut dynamic, dependencies, mut force_edit) =
                if let Some(formula) = entry.result.bound.as_ref() {
                    let (deps, computed_name) = extract_for_graph(formula, DependencyMode::All);
                    (false, false, false, deps.dependencies, computed_name)
                } else {
                    (true, false, false, Vec::new(), false)
                };
            dependency_count += dependencies.len();
            let mut named = false;
            for dependency in &dependencies {
                match dependency {
                    Dependency::Volatile { function } => {
                        volatile = true;
                        force_edit |= !matches!(function.as_str(), "OFFSET" | "TODAY" | "NOW");
                    }
                    Dependency::Dynamic { function, .. } => {
                        dynamic = true;
                        // OFFSET records its rectangle and static arguments. INDIRECT
                        // can evaluate text containing additional unindexed inputs.
                        force_edit |= function != "OFFSET";
                    }
                    Dependency::Name { .. } => named = true,
                    _ => {}
                }
            }
            if named {
                name_nodes.push(node_id);
            }
            if force_edit {
                fixed_edit_seeds.push(node_id);
            }
            nodes.push(CalcNode {
                sheet_id: entry.sheet_id.clone(),
                sheet_name: entry.sheet_name.clone(),
                address: entry.address,
                opaque,
                volatile,
                dynamic,
            });
            if volatile {
                volatile_nodes.insert(node_id);
            }
            if dynamic {
                dynamic_nodes.insert(node_id);
            }
            dependency_lists.push(dependencies);
            dynamic_refs.push(BTreeSet::new());
        }

        let static_index =
            Runs::build(&nodes, dependency_lists.iter().map(|deps| rectangles(deps)));
        Self {
            nodes,
            node_by_cell,
            dependency_lists,
            dynamic_refs,
            spill_bounds: BTreeMap::new(),
            anchor_index,
            static_index,
            dynamic_index: Runs::default(),
            spill_index: BTreeMap::new(),
            schedule_cache: None,
            dependency_count,
            name_nodes,
            fixed_edit_seeds,
            volatile_nodes,
            dynamic_nodes,
        }
    }

    /// Returns the number of formula nodes.
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Returns whether the graph has no formula nodes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Returns metadata for `node_id`.
    #[must_use]
    pub fn node(&self, node_id: CalcNodeId) -> Option<&CalcNode> {
        self.nodes.get(node_id)
    }

    /// Returns all formula nodes in deterministic node-id order.
    #[must_use]
    pub fn nodes(&self) -> &[CalcNode] {
        &self.nodes
    }

    /// Returns the node id for a formula cell, if present.
    #[must_use]
    pub fn node_id(&self, sheet_id: &SheetId, addr: CellAddr) -> Option<CalcNodeId> {
        self.node_by_cell.get(&(sheet_id.clone(), addr)).copied()
    }

    /// Returns the formula cell key for `node_id`.
    #[must_use]
    pub fn node_key(&self, node_id: CalcNodeId) -> Option<CellKey> {
        self.nodes.get(node_id).map(CalcNode::cell_key)
    }

    /// Returns the extracted dependencies for `node_id`.
    #[must_use]
    pub fn dependencies_of(&self, node_id: CalcNodeId) -> &[Dependency] {
        self.dependency_lists
            .get(node_id)
            .map_or(&[][..], Vec::as_slice)
    }

    /// Returns direct provider node ids that `node_id` depends on.
    #[must_use]
    pub fn providers_of(&self, node_id: CalcNodeId) -> Vec<CalcNodeId> {
        let mut ids = BTreeSet::new();
        for index in [&self.static_index, &self.dynamic_index] {
            for (sheet, rect) in index.sources(node_id) {
                self.visit_providers(sheet, rect, &mut |id| {
                    ids.insert(id);
                });
            }
        }
        ids.into_iter().collect()
    }

    fn visit_providers(&self, sheet: &SheetId, rect: Rect, visit: &mut dyn FnMut(usize)) {
        self.anchor_index.query(sheet, rect, visit);
        if let Some(spills) = self.spill_index.get(sheet) {
            spills.query(rect, visit);
        }
    }

    fn visit_consumers(
        &self,
        sheet: &SheetId,
        rect: Rect,
        mut visit: impl FnMut(usize, &taco::Run, u32, u32),
    ) {
        self.static_index.visit(sheet, rect, &mut visit);
        let offset = self.static_index.runs.len();
        self.dynamic_index
            .visit(sheet, rect, &mut |i, r, a, b| visit(offset + i, r, a, b));
    }

    fn consumers(&self, sheet: &SheetId, rect: Rect) -> Vec<usize> {
        let mut ids = Vec::new();
        self.visit_consumers(sheet, rect, |_, run, a, b| {
            ids.extend((a..=b).map(|k| run.node(k)));
        });
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// Returns direct dependent node ids of `node_id`.
    #[must_use]
    pub fn direct_dependents(&self, node_id: CalcNodeId) -> Vec<CalcNodeId> {
        let Some(node) = self.node(node_id) else {
            return Vec::new();
        };
        self.consumers(&node.sheet_id, self.output(node_id))
    }

    fn output(&self, id: usize) -> Rect {
        self.spill_bounds.get(&id).map_or_else(
            || Rect::single(self.nodes[id].address),
            |b| Rect::from_bounds(*b),
        )
    }

    /// Returns volatile node ids in deterministic order.
    #[must_use]
    pub fn volatile_nodes(&self) -> Vec<CalcNodeId> {
        self.volatile_nodes.iter().copied().collect()
    }

    /// Returns nodes that declare dynamic functions (`INDIRECT`/`OFFSET`).
    #[must_use]
    pub fn dynamic_nodes(&self) -> Vec<CalcNodeId> {
        self.dynamic_nodes.iter().copied().collect()
    }

    /// Returns dependent formula cell keys whose static or dynamic dependency
    /// rectangles contain `addr`.
    #[must_use]
    pub fn dependents_of_cell(&self, sheet_id: &SheetId, addr: CellAddr) -> Vec<CellKey> {
        self.consumers(sheet_id, Rect::single(addr))
            .into_iter()
            .filter_map(|node| self.node_key(node))
            .collect()
    }

    /// Returns dependent formula cell keys whose dependency rectangles intersect
    /// `bounds`.
    #[must_use]
    pub fn dependents_of_range(&self, sheet_id: &SheetId, bounds: RangeRef) -> Vec<CellKey> {
        self.consumers(sheet_id, Rect::from_bounds(bounds))
            .into_iter()
            .filter_map(|node| self.node_key(node))
            .collect()
    }

    /// Returns the transitive closure of `seeds` and their dependents (including
    /// spill provider edges) in deterministic node-id order.
    #[must_use]
    pub fn dependent_closure(&self, seeds: &BTreeSet<CalcNodeId>) -> BTreeSet<CalcNodeId> {
        let mut closure = seeds.clone();
        let mut queue: VecDeque<_> = seeds
            .iter()
            .filter(|&&id| id < self.nodes.len())
            .map(|&id| (id, self.output(id)))
            .collect();
        // Growing and shrinking ranges repeatedly touch the same suffix or prefix.
        // Skip the part of each run that has already entered the queue.
        let mut covered = Vec::new();
        while let Some((id, output)) = queue.pop_front() {
            self.visit_consumers(
                &self.nodes[id].sheet_id,
                output,
                |index, run, mut lo, mut hi| {
                    hi = run.chain_end(&self.nodes, hi);
                    if lo != hi {
                        if covered.is_empty() {
                            covered.resize(
                                self.static_index.runs.len() + self.dynamic_index.runs.len(),
                                (1, 0),
                            );
                        }
                        let previous = &mut covered[index];
                        let (a, b) = *previous;
                        if a <= b && lo <= b && hi >= a {
                            if lo >= a && hi <= b {
                                return;
                            }
                            *previous = (a.min(lo), b.max(hi));
                            if lo >= a {
                                lo = b + 1;
                            } else if hi <= b {
                                hi = a - 1;
                            }
                        } else {
                            *previous = (lo, hi);
                        }
                    }
                    let mut changed = false;
                    for offset in lo..=hi {
                        let dependent = run.node(offset);
                        if closure.insert(dependent) {
                            changed = true;
                            if self.has_spill_layout() {
                                queue.push_back((dependent, self.output(dependent)));
                            }
                        }
                    }
                    // Consumers are contiguous on one axis. Follow the entire
                    // interval in one index lookup when each output is scalar.
                    if changed && !self.has_spill_layout() {
                        let first = run.node(lo);
                        let last = self.nodes[run.node(hi)].address;
                        queue.push_back((
                            first,
                            Rect {
                                bottom_row: last.row(),
                                right_col: last.col(),
                                ..Rect::single(self.nodes[first].address)
                            },
                        ));
                    }
                },
            );
        }
        closure
    }

    /// Replaces the resolved dynamic references of `node_id`.
    ///
    /// Returns `true` when the node's dynamic dependency set changed.
    pub fn update_dynamic_references(
        &mut self,
        node_id: CalcNodeId,
        references: BTreeSet<DynamicReferenceTrace>,
    ) -> bool {
        let changed = self.set_references(node_id, references);
        if changed {
            self.rebuild_dynamic_index();
        }
        changed
    }

    // Rebuild dynamic runs only once after the pass. No formula reads a half-updated graph.
    pub(crate) fn update_pass(
        &mut self,
        mut references: BTreeMap<CellKey, BTreeSet<DynamicReferenceTrace>>,
        dirty: Option<&BTreeSet<CellKey>>,
    ) -> bool {
        if references.is_empty() && !self.has_dynamic_references() {
            return false;
        }
        let mut changed = false;
        if let Some(keys) = dirty {
            for key in keys {
                if let Some(&id) = self.node_by_cell.get(key) {
                    changed |= self.set_references(id, references.remove(key).unwrap_or_default());
                }
            }
        } else {
            for id in 0..self.nodes.len() {
                let key = self.nodes[id].cell_key();
                changed |= self.set_references(id, references.remove(&key).unwrap_or_default());
            }
        }
        if changed {
            self.rebuild_dynamic_index();
        }
        changed
    }

    fn set_references(
        &mut self,
        node_id: CalcNodeId,
        references: BTreeSet<DynamicReferenceTrace>,
    ) -> bool {
        let Some(existing) = self.dynamic_refs.get_mut(node_id) else {
            return false;
        };
        if *existing == references {
            return false;
        }
        self.schedule_cache = None;
        *existing = references;
        if !existing.is_empty() {
            self.dynamic_nodes.insert(node_id);
        }
        true
    }

    /// Replaces the known spill layout and updates provider edges.
    ///
    /// Returns `true` when any node's spilled rectangle changed.
    pub fn update_spill_layout(&mut self, spills: &BTreeMap<CellKey, SpillInfo>) -> bool {
        let mut next: BTreeMap<CalcNodeId, RangeRef> = BTreeMap::new();
        for (key, info) in spills {
            if !matches!(info.status, SpillStatus::Spilled) {
                continue;
            }
            if let Some(&node_id) = self.node_by_cell.get(key) {
                next.insert(node_id, info.bounds);
            }
        }
        if next == self.spill_bounds {
            return false;
        }
        self.schedule_cache = None;
        self.spill_bounds = next;
        self.spill_index.clear();
        for (&id, bounds) in &self.spill_bounds {
            self.spill_index
                .entry(self.nodes[id].sheet_id.clone())
                .or_default()
                .insert(id, Rect::from_bounds(*bounds));
        }
        true
    }

    // Retained edges still count against the session budget.
    pub(crate) fn clean_edge_count(&self, dirty: &[bool]) -> usize {
        self.dynamic_nodes
            .iter()
            .filter(|&&id| !dirty[id])
            .map(|&id| self.dynamic_refs[id].len())
            .sum()
    }

    pub(crate) fn has_dynamic_references(&self) -> bool {
        !self.dynamic_nodes.is_empty()
    }

    pub(crate) fn has_spill_layout(&self) -> bool {
        !self.spill_bounds.is_empty()
    }

    /// Returns the resolved dynamic dependency edges for all nodes.
    #[must_use]
    pub fn dynamic_edges(&self) -> Vec<DynamicEdge> {
        if self.dynamic_nodes.is_empty() {
            return Vec::new();
        }
        let mut edges = Vec::new();
        for &node_id in &self.dynamic_nodes {
            let refs = &self.dynamic_refs[node_id];
            let Some(key) = self.node_key(node_id) else {
                continue;
            };
            for reference in refs {
                edges.push(DynamicEdge {
                    dependent: key.clone(),
                    function: reference.function.clone(),
                    sheet_id: reference.sheet_id.clone(),
                    sheet_name: reference.sheet_name.clone(),
                    bounds: reference.bounds,
                });
            }
        }
        edges.sort();
        edges.dedup();
        edges
    }

    // A changed dynamic rectangle or spill layout invalidates this order.
    pub(crate) fn shared_schedule(&mut self) -> Arc<CalcSchedule> {
        if let Some(schedule) = &self.schedule_cache {
            return Arc::clone(schedule);
        }
        let schedule = Arc::new(self.schedule());
        self.schedule_cache = Some(Arc::clone(&schedule));
        schedule
    }

    /// Computes a deterministic topological schedule with SCC/cycle detection.
    #[must_use]
    pub fn schedule(&self) -> CalcSchedule {
        let count = self.nodes.len();
        if count == 0 {
            return CalcSchedule::default();
        }
        // When each provider precedes its consumer, stable Kahn order is node order.
        if self.in_order() {
            return CalcSchedule {
                order: (0..count).collect(),
                groups: (0..count)
                    .map(|id| ScheduleGroup {
                        nodes: vec![id],
                        cyclic: false,
                    })
                    .collect(),
                cycles: Vec::new(),
            };
        }
        let routing = self.route(count);
        let real_count = count;
        let count = routing.providers.len();
        // First Kosaraju pass: finish order over edges node -> provider.
        let mut visited = vec![false; count];
        let mut finish = Vec::with_capacity(count);
        for start in 0..count {
            if visited[start] {
                continue;
            }
            let mut stack: Vec<(CalcNodeId, bool)> = vec![(start, false)];
            while let Some((node, processed)) = stack.pop() {
                if processed {
                    finish.push(node);
                    continue;
                }
                if visited[node] {
                    continue;
                }
                visited[node] = true;
                stack.push((node, true));
                if let Some(deps) = routing.providers.get(node) {
                    for &next in deps.iter().rev() {
                        if !visited[next] {
                            stack.push((next, false));
                        }
                    }
                }
            }
        }
        // Second pass over transpose edges (dependents).
        let mut component = vec![usize::MAX; count];
        let mut components: Vec<Vec<CalcNodeId>> = Vec::new();
        for &start in finish.iter().rev() {
            if component[start] != usize::MAX {
                continue;
            }
            let id = components.len();
            let mut members = Vec::new();
            let mut stack = vec![start];
            component[start] = id;
            while let Some(node) = stack.pop() {
                members.push(node);
                if let Some(deps) = routing.dependents.get(node) {
                    for &next in deps.iter().rev() {
                        if component[next] == usize::MAX {
                            component[next] = id;
                            stack.push(next);
                        }
                    }
                }
            }
            members.retain(|&id| id < real_count);
            members.sort_unstable();
            components.push(members);
        }
        // Build condensation DAG provider component -> dependent component.
        let comp_count = components.len();
        let mut comp_edges: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); comp_count];
        let mut indegree = vec![0usize; comp_count];
        for (node, deps) in routing.providers.iter().enumerate() {
            let to = component[node];
            for provider in deps {
                let from = component[*provider];
                if from != to && comp_edges[from].insert(to) {
                    indegree[to] += 1;
                }
            }
        }
        let min_member = |comp: usize| -> CalcNodeId {
            components
                .get(comp)
                .and_then(|members| members.first())
                .copied()
                .map_or(0, |id| id + 1)
        };
        let mut ready: BTreeSet<(CalcNodeId, usize)> = BTreeSet::new();
        for (comp, degree) in indegree.iter().enumerate() {
            if *degree == 0 {
                ready.insert((min_member(comp), comp));
            }
        }
        let mut ordered_components = Vec::with_capacity(comp_count);
        while let Some((_, comp)) = ready.pop_first() {
            ordered_components.push(comp);
            if let Some(edges) = comp_edges.get(comp) {
                for &next in edges {
                    if let Some(degree) = indegree.get_mut(next) {
                        *degree = degree.saturating_sub(1);
                        if *degree == 0 {
                            ready.insert((min_member(next), next));
                        }
                    }
                }
            }
        }
        let mut groups = Vec::with_capacity(comp_count);
        let mut order = Vec::with_capacity(count);
        let mut cycles = Vec::new();
        for comp in ordered_components {
            let Some(members) = components.get(comp) else {
                continue;
            };
            if members.is_empty() {
                continue;
            }
            let cyclic = if members.len() > 1 {
                true
            } else {
                routing.providers[members[0]]
                    .iter()
                    .any(|&id| component[id] == comp)
            };
            if cyclic {
                cycles.push(CycleScc {
                    members: members.clone(),
                    self_loop: members.len() == 1,
                });
            }
            order.extend(members.iter().copied());
            groups.push(ScheduleGroup {
                nodes: members.clone(),
                cyclic,
            });
        }
        CalcSchedule {
            groups,
            order,
            cycles,
        }
    }

    fn rebuild_dynamic_index(&mut self) {
        self.dynamic_index = Runs::build(
            &self.nodes,
            self.dynamic_refs.iter().map(|refs| {
                refs.iter()
                    .map(|r| (r.sheet_id.clone(), Rect::from_bounds(r.bounds)))
                    .collect()
            }),
        );
    }

    fn runs(&self) -> impl Iterator<Item = &taco::Run> {
        self.static_index
            .runs
            .iter()
            .chain(&self.dynamic_index.runs)
    }

    fn in_order(&self) -> bool {
        self.runs().all(|run| {
            let mut ordered = true;
            self.visit_providers(&run.sheet, run.envelope(), &mut |id| {
                let (first, _) = run.offsets(self.output(id));
                ordered &= id < run.node(first);
            });
            ordered
        })
    }

    fn route(&self, count: usize) -> Routing {
        let mut routing = Routing::new(count);
        for run in self.runs() {
            let mut tree = Vec::new();
            self.visit_providers(&run.sheet, run.envelope(), &mut |id| {
                let (lo, hi) = run.offsets(self.output(id));
                routing.connect(run, &mut tree, id, lo, hi);
            });
        }
        routing
    }
}

fn rectangles(dependencies: &[Dependency]) -> BTreeSet<(SheetId, Rect)> {
    let mut rects = BTreeSet::new();
    for dependency in dependencies {
        let mut add = |sheet_id: &SheetId, rect: Rect| {
            rects.insert((sheet_id.clone(), rect));
        };
        match dependency {
            Dependency::Cell {
                sheet_id, address, ..
            } => add(sheet_id, Rect::single(*address)),
            Dependency::Range {
                sheet_id, bounds, ..
            }
            | Dependency::Structured {
                sheet_id, bounds, ..
            } => add(sheet_id, Rect::from_bounds(*bounds)),
            Dependency::WholeColumns {
                sheet_id,
                first_col,
                last_col,
                ..
            } => add(
                sheet_id,
                Rect {
                    top_row: 1,
                    bottom_row: MAX_ROWS,
                    left_col: *first_col,
                    right_col: *last_col,
                },
            ),
            Dependency::WholeRows {
                sheet_id,
                first_row,
                last_row,
                ..
            } => add(
                sheet_id,
                Rect {
                    top_row: *first_row,
                    bottom_row: *last_row,
                    left_col: 1,
                    right_col: MAX_COLS,
                },
            ),
            Dependency::ThreeD {
                sheet_ids, bounds, ..
            } => {
                let rect = Rect::from_bounds(*bounds);
                for sheet_id in sheet_ids {
                    add(sheet_id, rect);
                }
            }
            Dependency::Name { .. }
            | Dependency::External { .. }
            | Dependency::Capability { .. }
            | Dependency::Host { .. }
            | Dependency::Dynamic { .. }
            | Dependency::Volatile { .. } => {}
        }
    }
    rects
}

/// Builds a dependency graph for all formula cells in a bound workbook.
#[must_use]
pub fn build_calc_graph(workbook: &Workbook, bound: &BoundWorkbook) -> CalcGraph {
    CalcGraph::from_bound_workbook(workbook, bound)
}
