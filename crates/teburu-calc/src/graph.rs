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

mod index;
mod taco;
use index::{AnchorIndex, CompactDep, DepsStorage, Rect, RectangleIndex, schedule_from_routing};
use taco::Runs;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::{Arc, OnceLock};

use teburu_core::address::{CellAddr, MAX_COLS, MAX_ROWS, RangeRef};
use teburu_core::ids::SheetId;
use teburu_core::workbook::Workbook;

use crate::binder::{BoundCellFormula, BoundWorkbook};
use crate::deps::{Dependency, DependencyMode, extract_for_graph};
use crate::eval::CellKey;
use crate::spill::{SpillInfo, SpillStatus};
use crate::trace::{DynamicEdge, DynamicReferenceTrace};

/// Dense deterministic identifier of a formula node in a [`CalcGraph`].
pub type CalcNodeId = usize;

/// Incremental builder for constructing a compact [`CalcGraph`] while streaming
/// bound formulas without retaining a full [`BoundWorkbook`].
pub(crate) struct CalcGraphBuilder {
    dependency_count: usize,
    name_nodes: Vec<CalcNodeId>,
    fixed_edit_seeds: Vec<CalcNodeId>,
    nodes: Vec<CalcNode>,
    node_by_cell: BTreeMap<CellKey, CalcNodeId>,
    dep_sheets: Vec<(SheetId, Box<str>)>,
    dep_sheet_map: HashMap<SheetId, u32>,
    dep_offsets: Vec<u32>,
    compact_deps: Vec<CompactDep>,
    unsafe_seed_flags: Vec<bool>,
    dynamic_refs: Vec<BTreeSet<DynamicReferenceTrace>>,
    anchor_index: AnchorIndex,
    volatile_nodes: BTreeSet<CalcNodeId>,
    dynamic_nodes: BTreeSet<CalcNodeId>,
}

impl CalcGraphBuilder {
    pub(crate) fn new() -> Self {
        Self {
            dependency_count: 0,
            name_nodes: Vec::new(),
            fixed_edit_seeds: Vec::new(),
            nodes: Vec::new(),
            node_by_cell: BTreeMap::new(),
            dep_sheets: Vec::new(),
            dep_sheet_map: HashMap::new(),
            dep_offsets: vec![0],
            compact_deps: Vec::new(),
            unsafe_seed_flags: Vec::new(),
            dynamic_refs: Vec::new(),
            anchor_index: AnchorIndex::default(),
            volatile_nodes: BTreeSet::new(),
            dynamic_nodes: BTreeSet::new(),
        }
    }

    pub(crate) fn push_cell(&mut self, entry: &BoundCellFormula) {
        let node_id = self.nodes.len();
        let key = (entry.sheet_id.clone(), entry.address);
        self.node_by_cell.insert(key, node_id);
        self.anchor_index
            .insert(entry.sheet_id.clone(), entry.address, node_id);
        let (opaque, mut volatile, mut dynamic, dependencies, mut force_edit) =
            if let Some(formula) = entry.result.bound.as_ref() {
                let (deps, computed_name) = extract_for_graph(formula, DependencyMode::All);
                (false, false, false, deps.dependencies, computed_name)
            } else {
                (true, false, false, Vec::new(), false)
            };
        self.dependency_count += dependencies.len();
        let mut named = false;
        let mut unsafe_seed = opaque;
        for dependency in &dependencies {
            if !dependency.is_static()
                || matches!(
                    dependency,
                    Dependency::Name { .. } | Dependency::External { .. }
                )
            {
                unsafe_seed = true;
            }
            match dependency {
                Dependency::Volatile { function } => {
                    volatile = true;
                    force_edit |= !matches!(function.as_str(), "OFFSET" | "TODAY" | "NOW");
                }
                Dependency::Dynamic { function, .. } => {
                    dynamic = true;
                    force_edit |= function != "OFFSET";
                }
                Dependency::Name { .. } => named = true,
                _ => {}
            }
        }
        unsafe_seed |= volatile;
        if named {
            self.name_nodes.push(node_id);
        }
        if force_edit {
            self.fixed_edit_seeds.push(node_id);
        }
        for dep in dependencies {
            self.compact_deps.push(CompactDep::from_dependency(
                dep,
                &mut self.dep_sheets,
                &mut self.dep_sheet_map,
            ));
        }
        self.dep_offsets
            .push(u32::try_from(self.compact_deps.len()).expect("dependency count fits u32"));
        self.unsafe_seed_flags.push(unsafe_seed);
        self.nodes.push(CalcNode {
            sheet_id: entry.sheet_id.clone(),
            sheet_name: entry.sheet_name.clone(),
            address: entry.address,
            opaque,
            volatile,
            dynamic,
        });
        if volatile {
            self.volatile_nodes.insert(node_id);
        }
        if dynamic {
            self.dynamic_nodes.insert(node_id);
        }
        self.dynamic_refs.push(BTreeSet::new());
    }

    pub(crate) fn finish(mut self) -> CalcGraph {
        let node_count = self.nodes.len();
        let mut rect_offsets = Vec::with_capacity(node_count + 1);
        rect_offsets.push(0u32);
        let mut flat_rects: Vec<(u32, Rect)> = Vec::with_capacity(self.compact_deps.len());
        for i in 0..node_count {
            let start = self.dep_offsets[i] as usize;
            let end = self.dep_offsets[i + 1] as usize;
            let rect_start = flat_rects.len();
            for dep in &self.compact_deps[start..end] {
                dep.push_rects(
                    &mut self.dep_sheets,
                    &mut self.dep_sheet_map,
                    &mut flat_rects,
                );
            }
            if flat_rects.len() > rect_start + 1 {
                flat_rects[rect_start..].sort_unstable();
                let mut write = rect_start + 1;
                for read in (rect_start + 1)..flat_rects.len() {
                    if flat_rects[read] != flat_rects[write - 1] {
                        flat_rects[write] = flat_rects[read];
                        write += 1;
                    }
                }
                flat_rects.truncate(write);
            }
            rect_offsets.push(u32::try_from(flat_rects.len()).expect("rect count fits u32"));
        }
        let static_index =
            Runs::build_compact(&self.nodes, &self.dep_sheets, &rect_offsets, &flat_rects);
        drop(flat_rects);
        drop(rect_offsets);
        self.anchor_index.shrink();
        self.nodes.shrink_to_fit();
        self.dep_sheets.shrink_to_fit();
        self.dep_offsets.shrink_to_fit();
        self.compact_deps.shrink_to_fit();
        self.unsafe_seed_flags.shrink_to_fit();
        self.dynamic_refs.shrink_to_fit();
        self.name_nodes.shrink_to_fit();
        self.fixed_edit_seeds.shrink_to_fit();
        CalcGraph {
            schedule_cache: None,
            dependency_count: self.dependency_count,
            name_nodes: self.name_nodes,
            fixed_edit_seeds: self.fixed_edit_seeds,
            nodes: self.nodes,
            node_by_cell: self.node_by_cell,
            deps: DepsStorage::Compact {
                sheets: self.dep_sheets,
                offsets: self.dep_offsets,
                deps: self.compact_deps,
                cache: OnceLock::new(),
            },
            unsafe_seed_flags: self.unsafe_seed_flags,
            dynamic_refs: self.dynamic_refs,
            spill_bounds: BTreeMap::new(),
            anchor_index: self.anchor_index,
            static_index,
            dynamic_index: Runs::default(),
            spill_index: BTreeMap::new(),
            volatile_nodes: self.volatile_nodes,
            dynamic_nodes: self.dynamic_nodes,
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

/// Cached schedule along with topological-order fast-path metadata.
#[derive(Debug)]
pub(crate) struct CachedSchedule {
    pub(crate) schedule: Arc<CalcSchedule>,
    pub(crate) in_order: bool,
    rank: OnceLock<Vec<usize>>,
}

impl CachedSchedule {
    pub(crate) fn rank(&self) -> &[usize] {
        self.rank.get_or_init(|| {
            let mut rank = vec![0usize; self.schedule.order.len()];
            for (pos, &node_id) in self.schedule.order.iter().enumerate() {
                if let Some(slot) = rank.get_mut(node_id) {
                    *slot = pos;
                }
            }
            rank
        })
    }
}

/// Deterministic calculation dependency graph over bound workbook formulas.
#[derive(Debug, Clone)]
pub struct CalcGraph {
    schedule_cache: Option<Arc<CachedSchedule>>,
    pub(crate) dependency_count: usize,
    pub(crate) name_nodes: Vec<CalcNodeId>,
    pub(crate) fixed_edit_seeds: Vec<CalcNodeId>,
    nodes: Vec<CalcNode>,
    node_by_cell: BTreeMap<CellKey, CalcNodeId>,
    deps: DepsStorage,
    unsafe_seed_flags: Vec<bool>,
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
        let mut unsafe_seed_flags = Vec::with_capacity(bound.formulas.len());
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
            let mut unsafe_seed = opaque;
            for dependency in &dependencies {
                if !dependency.is_static()
                    || matches!(
                        dependency,
                        Dependency::Name { .. } | Dependency::External { .. }
                    )
                {
                    unsafe_seed = true;
                }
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
            unsafe_seed |= volatile;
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
            unsafe_seed_flags.push(unsafe_seed);
            dependency_lists.push(dependencies);
            dynamic_refs.push(BTreeSet::new());
        }

        let static_index =
            Runs::build(&nodes, dependency_lists.iter().map(|deps| rectangles(deps)));
        anchor_index.shrink();
        Self {
            nodes,
            node_by_cell,
            deps: DepsStorage::Eager(dependency_lists),
            unsafe_seed_flags,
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
        self.deps.get(node_id)
    }

    pub(crate) fn node_by_cell_map(&self) -> &BTreeMap<CellKey, CalcNodeId> {
        &self.node_by_cell
    }

    pub(crate) fn has_unsafe_seed(&self, node_id: CalcNodeId) -> bool {
        self.unsafe_seed_flags.get(node_id).copied().unwrap_or(true)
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
        mut enter: impl FnMut(usize, &taco::Run) -> bool,
        mut visit: impl FnMut(usize, &taco::Run, u32, u32),
    ) {
        self.static_index.visit(sheet, rect, &mut enter, &mut visit);
        let offset = self.static_index.runs.len();
        self.dynamic_index.visit(
            sheet,
            rect,
            &mut |i, r| enter(offset + i, r),
            &mut |i, r, a, b| visit(offset + i, r, a, b),
        );
    }

    fn consumers(&self, sheet: &SheetId, rect: Rect) -> Vec<usize> {
        let mut ids = Vec::new();
        self.visit_consumers(
            sheet,
            rect,
            |_, _| true,
            |_, run, a, b| {
                ids.extend((a..=b).map(|k| run.node(k)));
            },
        );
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
        // All consumers of a fixed rectangle enter the queue together.
        let mut finished = HashSet::new();
        while let Some((id, output)) = queue.pop_front() {
            self.visit_consumers(
                &self.nodes[id].sheet_id,
                output,
                |first, run| !run.is_fixed() || finished.insert(first),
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
    pub(crate) fn clean_edge_count_set(&self, dirty: &BTreeSet<CalcNodeId>) -> usize {
        self.dynamic_nodes
            .iter()
            .filter(|id| !dirty.contains(id))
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
    pub(crate) fn shared_schedule_info(&mut self) -> Arc<CachedSchedule> {
        if let Some(cached) = &self.schedule_cache {
            return Arc::clone(cached);
        }
        let (schedule, in_order) = self.compute_schedule_with_order();
        let cached = Arc::new(CachedSchedule {
            schedule: Arc::new(schedule),
            in_order,
            rank: OnceLock::new(),
        });
        self.schedule_cache = Some(Arc::clone(&cached));
        cached
    }

    pub(crate) fn shared_schedule(&mut self) -> Arc<CalcSchedule> {
        Arc::clone(&self.shared_schedule_info().schedule)
    }

    /// Computes a deterministic topological schedule with SCC/cycle detection.
    #[must_use]
    pub fn schedule(&self) -> CalcSchedule {
        self.compute_schedule_with_order().0
    }

    fn compute_schedule_with_order(&self) -> (CalcSchedule, bool) {
        let count = self.nodes.len();
        if count == 0 {
            return (CalcSchedule::default(), true);
        }
        // When each provider precedes its consumer, stable Kahn order is node order.
        if self.in_order() {
            return (
                CalcSchedule {
                    order: (0..count).collect(),
                    groups: (0..count)
                        .map(|id| ScheduleGroup {
                            nodes: vec![id],
                            cyclic: false,
                        })
                        .collect(),
                    cycles: Vec::new(),
                },
                true,
            );
        }
        let routing = self.route(count);
        let schedule = schedule_from_routing(count, &routing.providers, &routing.dependents);
        let in_order = schedule.cycles.is_empty()
            && schedule
                .order
                .iter()
                .enumerate()
                .all(|(pos, &id)| pos == id);
        (schedule, in_order)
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
