//! TACO-style runs of adjacent consumers. Store both moving endpoints independently.
//! The forward index maps a formula to its runs. The reverse index stores one
//! envelope per run and solves the intersection inequalities for the exact offsets.

use super::{BTreeMap, BTreeSet, CalcNode, Rect, RectangleIndex, SheetId};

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
}

impl Run {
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
    reverse: BTreeMap<SheetId, RectangleIndex>,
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

    pub(super) fn visit(
        &self,
        sheet: &SheetId,
        query: Rect,
        visit: &mut impl FnMut(usize, &Run, u32, u32),
    ) {
        if let Some(index) = self.reverse.get(sheet) {
            index.query(query, &mut |id| {
                let run = &self.runs[id];
                let (lo, hi) = run.offsets(query);
                visit(id, run, lo, hi);
            });
        }
    }

    pub(super) fn build(
        nodes: &[CalcNode],
        rectangles: impl Iterator<Item = BTreeSet<(SheetId, Rect)>>,
    ) -> Self {
        let mut result = Self::default();
        let mut above = BTreeMap::<u32, usize>::new();
        for (id, (node, refs)) in nodes.iter().zip(rectangles).enumerate() {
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
                let mut matched = None;
                'neighbors: for (neighbor, horizontal) in [(up, false), (left, true)] {
                    let Some(prev) = neighbor else { continue };
                    // Bound greedy matching work for formulas with many arguments.
                    for k in 0..result.ids_for(prev).len().min(32) {
                        let index = result.ids_for(prev)[k];
                        let run = &mut result.runs[index];
                        if run.sheet == sheet && run.extend(prev, id, horizontal, rect) {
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
                    });
                    result.runs.len() - 1
                }));
            }
            result.ends.push(result.ids.len());
        }
        for (id, run) in result.runs.iter().enumerate() {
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

#[cfg(test)]
mod tests {
    use super::*;
    use teburu_core::address::CellAddr;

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
}
