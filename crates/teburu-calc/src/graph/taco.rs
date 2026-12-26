//! TACO-style runs of adjacent consumers. Store both moving endpoints independently.
//! The forward index maps a formula to its runs. The reverse index stores one
//! envelope per run and solves the intersection inequalities for the exact offsets.

use std::collections::HashMap;

use super::{BTreeMap, BTreeSet, CalcGraph, CalcNode, Rect, RectangleIndex, SheetId};

#[derive(Debug, Clone)]
pub(super) struct Run {
    pub(super) sheet: SheetId,
    base: Rect,
    first: usize,
    stride: usize,
    end: u32,
    horizontal: bool,
    head: bool,
    tail: bool,
    /// An earlier run reads the same fixed rectangle and lists this one.
    repeated: bool,
}

impl Run {
    // Every consumer reads the same rectangle.
    pub(super) fn is_fixed(&self) -> bool {
        !self.head && !self.tail
    }

    pub(super) fn node(&self, offset: u32) -> usize {
        self.first + self.stride * offset as usize
    }

    fn extend(&mut self, previous: usize, node: usize, horizontal: bool, rect: Rect) -> bool {
        if self.node(self.end) != previous {
            return false;
        }
        let offset = self.end + 1;
        if self.end == 0 {
            self.horizontal = horizontal;
            self.stride = node - previous;
            let (low, high) = self.axis(rect);
            let (start, stop) = self.axis(self.base);
            self.head = low > start;
            self.tail = high > stop;
        }
        if self.horizontal != horizontal
            || node - previous != self.stride
            || self.at(offset) != rect
        {
            return false;
        }
        self.end = offset;
        true
    }

    fn axis(&self, rect: Rect) -> (u32, u32) {
        if self.horizontal {
            (rect.left_col, rect.right_col)
        } else {
            (rect.top_row, rect.bottom_row)
        }
    }

    fn at(&self, offset: u32) -> Rect {
        let mut rect = self.base;
        let head = if self.head { offset } else { 0 };
        let tail = if self.tail { offset } else { 0 };
        if self.horizontal {
            rect.left_col += head;
            rect.right_col += tail;
        } else {
            rect.top_row += head;
            rect.bottom_row += tail;
        }
        rect
    }

    pub(super) fn envelope(&self) -> Rect {
        let last = self.at(self.end);
        Rect {
            bottom_row: last.bottom_row,
            right_col: last.right_col,
            ..self.base
        }
    }

    // RR chain: each consumer is a source of the next. The translation
    // between adjacent formulas is constant, so one test proves the whole run.
    pub(super) fn chain_end(&self, nodes: &[CalcNode], high: u32) -> u32 {
        if high < self.end
            && self.head
            && self.tail
            && nodes[self.first].sheet_id == self.sheet
            && self
                .at(1)
                .intersects(Rect::single(nodes[self.first].address))
        {
            self.end
        } else {
            high
        }
    }

    // Caller has already tested envelope overlap on both axes.
    pub(super) fn offsets(&self, query: Rect) -> (u32, u32) {
        let (low, high) = self.axis(query);
        let (start, stop) = self.axis(self.base);
        let first = if self.tail {
            low.saturating_sub(stop)
        } else {
            0
        };
        let last = if self.head {
            self.end.min(high - start)
        } else {
            self.end
        };
        (first, last)
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct Runs {
    pub(super) runs: Vec<Run>,
    ends: Vec<usize>,
    ids: Vec<usize>,
    // Holds only the first run of each fixed rectangle.
    reverse: BTreeMap<SheetId, RectangleIndex>,
    /// Next run with the same fixed rectangle, or `usize::MAX`.
    next: Vec<usize>,
}

impl Runs {
    fn ids_for(&self, node: usize) -> &[usize] {
        let Some(&end) = self.ends.get(node) else {
            return &[];
        };
        let start = if node == 0 { 0 } else { self.ends[node - 1] };
        &self.ids[start..end]
    }

    pub(super) fn sources(&self, node: usize) -> impl Iterator<Item = (&SheetId, Rect)> {
        self.ids_for(node).iter().map(move |&id| {
            let run = &self.runs[id];
            (&run.sheet, run.at(((node - run.first) / run.stride) as u32))
        })
    }

    /// Returns the first run of each distinct fixed rectangle and every other run.
    pub(super) fn distinct(&self) -> impl Iterator<Item = (usize, &Run)> {
        self.runs
            .iter()
            .enumerate()
            .filter(|(_, run)| !run.repeated)
    }

    /// Returns `first` and the later runs that read the same fixed rectangle.
    pub(super) fn repeats(&self, first: usize) -> impl Iterator<Item = &Run> {
        self.repeat_ids(first).map(|id| &self.runs[id])
    }

    /// Returns whether several consumers read the fixed rectangle of `first`.
    pub(super) fn is_shared(&self, first: usize) -> bool {
        let run = &self.runs[first];
        run.is_fixed() && (run.end > 0 || self.next[first] != usize::MAX)
    }

    fn repeat_ids(&self, first: usize) -> impl Iterator<Item = usize> {
        std::iter::successors(Some(first), |&id| {
            Some(self.next[id]).filter(|&next| next != usize::MAX)
        })
    }

    // `enter` decides for each distinct rectangle whether to visit its runs.
    pub(super) fn visit(
        &self,
        sheet: &SheetId,
        query: Rect,
        enter: &mut impl FnMut(usize, &Run) -> bool,
        visit: &mut impl FnMut(usize, &Run, u32, u32),
    ) {
        if let Some(index) = self.reverse.get(sheet) {
            index.query(query, &mut |first| {
                if !enter(first, &self.runs[first]) {
                    return;
                }
                for id in self.repeat_ids(first) {
                    let run = &self.runs[id];
                    let (lo, hi) = run.offsets(query);
                    visit(id, run, lo, hi);
                }
            });
        }
    }

    pub(super) fn build(
        nodes: &[CalcNode],
        rectangles: impl Iterator<Item = BTreeSet<(SheetId, Rect)>>,
    ) -> Self {
        let mut result = Self::default();
        let all_refs: Vec<BTreeSet<(SheetId, Rect)>> = rectangles.collect();
        // Count how many distinct nodes read each rectangle. Repeated rectangles
        // must stay in fixed runs so `connect_all` routes them through one node
        // instead of merging them into moving runs that blow up edge counts.
        let mut freq: HashMap<(SheetId, Rect), u32> = HashMap::new();
        for refs in &all_refs {
            for entry in refs {
                *freq.entry(entry.clone()).or_default() += 1;
            }
        }
        let mut above = BTreeMap::<u32, usize>::new();
        for (id, (node, refs)) in nodes.iter().zip(all_refs).enumerate() {
            let addr = node.address;
            let left = id.checked_sub(1).filter(|&p| {
                let prev = &nodes[p];
                prev.sheet_id == node.sheet_id
                    && prev.address.row() == addr.row()
                    && prev.address.col() + 1 == addr.col()
            });
            let up = above.insert(addr.col(), id).filter(|&p| {
                nodes[p].sheet_id == node.sheet_id && nodes[p].address.row() + 1 == addr.row()
            });
            for (sheet, rect) in refs {
                let is_repeated = freq.get(&(sheet.clone(), rect)).copied().unwrap_or(0) >= 2;
                let mut matched = None;
                'neighbors: for (neighbor, horizontal) in [(up, false), (left, true)] {
                    let Some(prev) = neighbor else { continue };
                    // Bound greedy matching work for formulas with many arguments.
                    for k in 0..result.ids_for(prev).len().min(32) {
                        let index = result.ids_for(prev)[k];
                        let run = &mut result.runs[index];
                        if run.sheet != sheet {
                            continue;
                        }
                        let base_repeated = run.end == 0
                            && freq
                                .get(&(run.sheet.clone(), run.base))
                                .copied()
                                .unwrap_or(0)
                                >= 2;
                        if (is_repeated || base_repeated) && rect != run.base {
                            continue;
                        }
                        if run.extend(prev, id, horizontal, rect) {
                            matched = Some(index);
                            break 'neighbors;
                        }
                    }
                }
                result.ids.push(matched.unwrap_or_else(|| {
                    result.runs.push(Run {
                        sheet,
                        base: rect,
                        first: id,
                        stride: 1,
                        end: 0,
                        horizontal: false,
                        head: false,
                        tail: false,
                        repeated: false,
                    });
                    result.runs.len() - 1
                }));
            }
            result.ends.push(result.ids.len());
        }
        drop(freq);
        result.next = vec![usize::MAX; result.runs.len()];
        let mut last = HashMap::new();
        for (id, run) in result.runs.iter_mut().enumerate() {
            if run.is_fixed()
                && let Some(previous) = last.insert((run.sheet.clone(), run.base), id)
            {
                result.next[previous] = id;
                run.repeated = true;
                continue;
            }
            result
                .reverse
                .entry(run.sheet.clone())
                .or_default()
                .insert(id, run.envelope());
        }
        result
    }

    pub(super) fn build_compact(
        nodes: &[CalcNode],
        sheets: &[(SheetId, Box<str>)],
        offsets: &[u32],
        flat_rects: &[(u32, Rect)],
    ) -> Self {
        let mut result = Self::default();
        let mut freq: HashMap<(u32, Rect), u32> = HashMap::new();
        for &entry in flat_rects {
            *freq.entry(entry).or_default() += 1;
        }
        let mut run_sheet: Vec<u32> = Vec::new();
        let mut above = BTreeMap::<u32, usize>::new();
        for (id, node) in nodes.iter().enumerate() {
            let start = offsets[id] as usize;
            let end = offsets[id + 1] as usize;
            let addr = node.address;
            let left = id.checked_sub(1).filter(|&p| {
                let prev = &nodes[p];
                prev.sheet_id == node.sheet_id
                    && prev.address.row() == addr.row()
                    && prev.address.col() + 1 == addr.col()
            });
            let up = above.insert(addr.col(), id).filter(|&p| {
                nodes[p].sheet_id == node.sheet_id && nodes[p].address.row() + 1 == addr.row()
            });
            for &(sheet_idx, rect) in &flat_rects[start..end] {
                let is_repeated = freq.get(&(sheet_idx, rect)).copied().unwrap_or(0) >= 2;
                let mut matched = None;
                'neighbors: for (neighbor, horizontal) in [(up, false), (left, true)] {
                    let Some(prev) = neighbor else { continue };
                    for k in 0..result.ids_for(prev).len().min(32) {
                        let index = result.ids_for(prev)[k];
                        if run_sheet[index] != sheet_idx {
                            continue;
                        }
                        let run = &mut result.runs[index];
                        let base_repeated = run.end == 0
                            && freq.get(&(sheet_idx, run.base)).copied().unwrap_or(0) >= 2;
                        if (is_repeated || base_repeated) && rect != run.base {
                            continue;
                        }
                        if run.extend(prev, id, horizontal, rect) {
                            matched = Some(index);
                            break 'neighbors;
                        }
                    }
                }
                result.ids.push(matched.unwrap_or_else(|| {
                    run_sheet.push(sheet_idx);
                    result.runs.push(Run {
                        sheet: sheets[sheet_idx as usize].0.clone(),
                        base: rect,
                        first: id,
                        stride: 1,
                        end: 0,
                        horizontal: false,
                        head: false,
                        tail: false,
                        repeated: false,
                    });
                    result.runs.len() - 1
                }));
            }
            result.ends.push(result.ids.len());
        }
        drop(freq);
        result.next = vec![usize::MAX; result.runs.len()];
        let mut last: HashMap<(u32, Rect), usize> = HashMap::new();
        for (id, run) in result.runs.iter_mut().enumerate() {
            if run.is_fixed()
                && let Some(previous) = last.insert((run_sheet[id], run.base), id)
            {
                result.next[previous] = id;
                run.repeated = true;
                continue;
            }
            result
                .reverse
                .entry(run.sheet.clone())
                .or_default()
                .insert(id, run.envelope());
        }
        result
    }
}

// Temporary routing nodes share overlapping ranges when node order is not
// topological. Edges point from providers to consumers. A router is ready as
// soon as all its incoming providers are ready and never evaluates a formula.
pub(super) struct Routing {
    pub(super) providers: Vec<Vec<usize>>,
    pub(super) dependents: Vec<Vec<usize>>,
}

impl Routing {
    pub(super) fn new(count: usize) -> Self {
        Self {
            providers: vec![Vec::new(); count],
            dependents: vec![Vec::new(); count],
        }
    }

    fn link(&mut self, source: usize, target: usize) {
        self.providers[target].push(source);
        self.dependents[source].push(target);
    }

    /// Links providers of one rectangle to all its consumers through one router.
    pub(super) fn connect_all(
        &mut self,
        providers: &[usize],
        runs: &mut dyn Iterator<Item = &Run>,
    ) {
        let router = self.providers.len();
        self.providers.push(Vec::new());
        self.dependents.push(Vec::new());
        for &provider in providers {
            self.link(provider, router);
        }
        for run in runs {
            for offset in 0..=run.end {
                self.link(router, run.node(offset));
            }
        }
    }

    pub(super) fn connect(
        &mut self,
        run: &Run,
        tree: &mut Vec<usize>,
        provider: usize,
        low: u32,
        high: u32,
    ) {
        if low == high {
            self.link(provider, run.node(low));
            return;
        }
        // Fixed heads produce suffixes and fixed tails produce prefixes. A
        // linear chain needs just one incoming edge per provider in either case.
        if !run.head || !run.tail {
            if tree.is_empty() {
                tree.resize(run.end as usize + 1, 0);
                let mut next = None;
                for i in 0..=run.end {
                    let k = if run.head { i } else { run.end - i };
                    let router = self.providers.len();
                    self.providers.push(Vec::new());
                    self.dependents.push(Vec::new());
                    self.link(router, run.node(k));
                    if let Some(target) = next {
                        self.link(router, target);
                    }
                    next = Some(router);
                    tree[k as usize] = router;
                }
            }
            let k = if run.head { high } else { low };
            self.link(provider, tree[k as usize]);
            return;
        }
        let size = (run.end as usize + 1).next_power_of_two();
        if tree.is_empty() {
            tree.resize(size * 2, usize::MAX);
            for offset in 0..=run.end {
                tree[size + offset as usize] = run.node(offset);
            }
            for i in (1..size).rev() {
                let a = tree[2 * i];
                let b = tree[2 * i + 1];
                if b == usize::MAX {
                    tree[i] = a;
                } else {
                    let router = self.providers.len();
                    self.providers.push(Vec::new());
                    self.dependents.push(vec![a, b]);
                    self.providers[a].push(router);
                    self.providers[b].push(router);
                    tree[i] = router;
                }
            }
        }
        let mut left = size + low as usize;
        let mut right = size + high as usize + 1;
        while left < right {
            if left % 2 == 1 {
                self.link(provider, tree[left]);
                left += 1;
            }
            if right % 2 == 1 {
                right -= 1;
                self.link(provider, tree[right]);
            }
            left /= 2;
            right /= 2;
        }
    }
}

impl CalcGraph {
    fn indexes(&self) -> [&Runs; 2] {
        [&self.static_index, &self.dynamic_index]
    }

    pub(super) fn in_order(&self) -> bool {
        let mut runs = self.indexes().into_iter().flat_map(Runs::distinct);
        runs.all(|(_, run)| {
            let mut ordered = true;
            self.visit_providers(&run.sheet, run.envelope(), &mut |id| {
                let (first, _) = run.offsets(self.output(id));
                ordered &= id < run.node(first);
            });
            ordered
        })
    }

    // ponytail: only identical rectangles share a router. Many different fixed
    // rectangles over the same providers still need an edge per pair; an
    // interval tree over the providers would remove that.
    pub(super) fn route(&self, count: usize) -> Routing {
        let mut routing = Routing::new(count);
        for index in self.indexes() {
            for (first, run) in index.distinct() {
                if index.is_shared(first) {
                    let mut providers = Vec::new();
                    self.visit_providers(&run.sheet, run.envelope(), &mut |id| providers.push(id));
                    if !providers.is_empty() {
                        routing.connect_all(&providers, &mut index.repeats(first));
                    }
                    continue;
                }
                let mut tree = Vec::new();
                self.visit_providers(&run.sheet, run.envelope(), &mut |id| {
                    let (lo, hi) = run.offsets(self.output(id));
                    routing.connect(run, &mut tree, id, lo, hi);
                });
            }
        }
        routing
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use teburu_core::address::CellAddr;
    use teburu_core::ids::WorkbookId;
    use teburu_core::workbook::Workbook;

    #[test]
    fn growing_ranges_need_one_run_and_linear_routing_space() {
        let n = 4096u32;
        let sheet = SheetId::derive_str(&["S"]);
        let nodes: Vec<_> = (1..=n)
            .map(|row| CalcNode {
                sheet_id: sheet.clone(),
                sheet_name: "S".into(),
                address: CellAddr::new(row, 1).expect("address"),
                opaque: false,
                volatile: false,
                dynamic: false,
            })
            .collect();
        let refs = (1..=n).map(|row| {
            BTreeSet::from([(
                sheet.clone(),
                Rect {
                    top_row: 1,
                    bottom_row: row,
                    left_col: 2,
                    right_col: 2,
                },
            )])
        });
        let index = Runs::build(&nodes, refs);
        assert_eq!(index.runs.len(), 1);
        let run = &index.runs[0];
        let count = n as usize;
        let mut routing = Routing::new(count * 2);
        let mut tree = Vec::new();
        for row in 1..=n {
            let (lo, hi) = run.offsets(Rect::single(CellAddr::new(row, 2).expect("address")));
            assert_eq!((lo, hi), (row - 1, n - 1));
            routing.connect(run, &mut tree, count + row as usize - 1, lo, hi);
        }
        // 8,390,656 logical links. No quadratic allocation, even in reverse order.
        assert!(routing.providers.iter().map(Vec::len).sum::<usize>() <= 3 * count);
    }

    #[test]
    fn separate_runs_of_one_rectangle_share_a_router() {
        let sheet = SheetId::derive_str(&["S"]);
        // Providers in column B and consumers in column H, on alternate rows.
        let nodes: Vec<_> = (1..=2_000u32)
            .map(|row| CalcNode {
                sheet_id: sheet.clone(),
                sheet_name: "S".into(),
                address: CellAddr::new(row, if row % 2 == 0 { 2 } else { 8 }).expect("address"),
                opaque: false,
                volatile: false,
                dynamic: false,
            })
            .collect();
        let rect = Rect {
            top_row: 1,
            bottom_row: 2_000,
            left_col: 2,
            right_col: 3,
        };
        let refs = nodes.iter().map(|node| {
            let reads = node.address.col() == 8;
            reads.then(|| (sheet.clone(), rect)).into_iter().collect()
        });
        let index = Runs::build(&nodes, refs);
        assert_eq!(index.runs.len(), 1_000);
        assert_eq!(index.distinct().count(), 1);
        let workbook = Workbook::new(WorkbookId::derive(&[b"router"]));
        let bound = crate::bind_workbook(&workbook, &crate::BindOptions::default());
        let mut graph = CalcGraph::from_bound_workbook(&workbook, &bound);
        for (id, node) in nodes.iter().enumerate() {
            graph
                .anchor_index
                .insert(node.sheet_id.clone(), node.address, id);
        }
        graph.nodes = nodes;
        graph.static_index = index;
        // Direct links would need 1,000,000 edges.
        let routing = graph.route(2_000);
        assert_eq!(routing.providers.iter().map(Vec::len).sum::<usize>(), 2_000);
        let schedule = graph.schedule();
        assert!(schedule.cycles.is_empty());
        assert_eq!(
            schedule.order[..1_000],
            (0..1_000).map(|i| i * 2 + 1).collect::<Vec<_>>()
        );
        assert_eq!(graph.consumers(&sheet, rect).len(), 1_000);
        let closure = graph.dependent_closure(&BTreeSet::from([1, 3]));
        assert_eq!(closure.len(), 1_002);
    }

    #[test]
    fn repeated_fixed_rectangles_stay_linear_on_grid() {
        let sheet = SheetId::derive_str(&["S"]);
        let rows = 500u32;
        let cols = 20u32;
        let mut nodes = Vec::with_capacity((rows * cols) as usize);
        let mut refs = Vec::with_capacity((rows * cols) as usize);
        for row in 1..=rows {
            for col in 1..=cols {
                nodes.push(CalcNode {
                    sheet_id: sheet.clone(),
                    sheet_name: "S".into(),
                    address: CellAddr::new(row, col).expect("address"),
                    opaque: false,
                    volatile: false,
                    dynamic: false,
                });
                // Every column shares a fixed column rectangle, plus a growing prefix in col 1.
                let fixed = Rect {
                    top_row: 11,
                    bottom_row: 867,
                    left_col: col,
                    right_col: col,
                };
                let mut node_refs = BTreeSet::new();
                node_refs.insert((sheet.clone(), fixed));
                if col == 1 {
                    node_refs.insert((
                        sheet.clone(),
                        Rect {
                            top_row: 1,
                            bottom_row: row,
                            left_col: 1,
                            right_col: 1,
                        },
                    ));
                }
                refs.push(node_refs);
            }
        }
        let total = nodes.len();
        let index = Runs::build(&nodes, refs.into_iter());
        assert!(index.distinct().count() <= cols as usize + 5);
        let workbook = Workbook::new(WorkbookId::derive(&[b"grid"]));
        let bound = crate::bind_workbook(&workbook, &crate::BindOptions::default());
        let mut graph = CalcGraph::from_bound_workbook(&workbook, &bound);
        for (id, node) in nodes.iter().enumerate() {
            graph
                .anchor_index
                .insert(node.sheet_id.clone(), node.address, id);
        }
        graph.nodes = nodes;
        graph.static_index = index;
        let routing = graph.route(total);
        let edge_count: usize = routing.providers.iter().map(Vec::len).sum();
        assert!(
            edge_count <= 4 * total,
            "expected linear edges, got {edge_count} for {total} nodes"
        );
    }
}
