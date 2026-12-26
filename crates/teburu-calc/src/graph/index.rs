//! Compact spatial indexes and CSR condensation scheduler for [`super::CalcGraph`].

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::OnceLock;

use teburu_core::address::{CellAddr, MAX_COLS, MAX_ROWS, RangeRef};
use teburu_core::ids::SheetId;

use crate::deps::Dependency;

use super::{CalcNodeId, CalcSchedule, CycleScc, ScheduleGroup};

#[derive(Debug, Clone)]
pub(super) enum CompactDep {
    Cell {
        sheet: u32,
        address: CellAddr,
    },
    Range {
        sheet: u32,
        bounds: RangeRef,
    },
    WholeColumns {
        sheet: u32,
        first_col: u32,
        last_col: u32,
    },
    WholeRows {
        sheet: u32,
        first_row: u32,
        last_row: u32,
    },
    Other(Box<Dependency>),
}

impl CompactDep {
    pub(super) fn from_dependency(
        dep: Dependency,
        sheets: &mut Vec<(SheetId, Box<str>)>,
        sheet_map: &mut HashMap<SheetId, u32>,
    ) -> Self {
        let mut intern = |id: &SheetId, name: &str| -> u32 {
            if let Some(&idx) = sheet_map.get(id) {
                return idx;
            }
            let idx = u32::try_from(sheets.len()).expect("sheet index fits u32");
            sheets.push((id.clone(), name.into()));
            sheet_map.insert(id.clone(), idx);
            idx
        };
        match dep {
            Dependency::Cell {
                sheet_id,
                sheet_name,
                address,
            } => Self::Cell {
                sheet: intern(&sheet_id, &sheet_name),
                address,
            },
            Dependency::Range {
                sheet_id,
                sheet_name,
                bounds,
            } => Self::Range {
                sheet: intern(&sheet_id, &sheet_name),
                bounds,
            },
            Dependency::WholeColumns {
                sheet_id,
                sheet_name,
                first_col,
                last_col,
            } => Self::WholeColumns {
                sheet: intern(&sheet_id, &sheet_name),
                first_col,
                last_col,
            },
            Dependency::WholeRows {
                sheet_id,
                sheet_name,
                first_row,
                last_row,
            } => Self::WholeRows {
                sheet: intern(&sheet_id, &sheet_name),
                first_row,
                last_row,
            },
            other => Self::Other(Box::new(other)),
        }
    }

    fn to_dependency(&self, sheets: &[(SheetId, Box<str>)]) -> Dependency {
        match self {
            Self::Cell { sheet, address } => {
                let (sheet_id, sheet_name) = &sheets[*sheet as usize];
                Dependency::Cell {
                    sheet_id: sheet_id.clone(),
                    sheet_name: sheet_name.as_ref().to_owned(),
                    address: *address,
                }
            }
            Self::Range { sheet, bounds } => {
                let (sheet_id, sheet_name) = &sheets[*sheet as usize];
                Dependency::Range {
                    sheet_id: sheet_id.clone(),
                    sheet_name: sheet_name.as_ref().to_owned(),
                    bounds: *bounds,
                }
            }
            Self::WholeColumns {
                sheet,
                first_col,
                last_col,
            } => {
                let (sheet_id, sheet_name) = &sheets[*sheet as usize];
                Dependency::WholeColumns {
                    sheet_id: sheet_id.clone(),
                    sheet_name: sheet_name.as_ref().to_owned(),
                    first_col: *first_col,
                    last_col: *last_col,
                }
            }
            Self::WholeRows {
                sheet,
                first_row,
                last_row,
            } => {
                let (sheet_id, sheet_name) = &sheets[*sheet as usize];
                Dependency::WholeRows {
                    sheet_id: sheet_id.clone(),
                    sheet_name: sheet_name.as_ref().to_owned(),
                    first_row: *first_row,
                    last_row: *last_row,
                }
            }
            Self::Other(dep) => (**dep).clone(),
        }
    }

    pub(super) fn push_rects(
        &self,
        sheets: &mut Vec<(SheetId, Box<str>)>,
        sheet_map: &mut HashMap<SheetId, u32>,
        out: &mut Vec<(u32, Rect)>,
    ) {
        let mut intern = |id: &SheetId, name: &str| -> u32 {
            if let Some(&idx) = sheet_map.get(id) {
                return idx;
            }
            let idx = u32::try_from(sheets.len()).expect("sheet index fits u32");
            sheets.push((id.clone(), name.into()));
            sheet_map.insert(id.clone(), idx);
            idx
        };
        match self {
            Self::Cell { sheet, address } => out.push((*sheet, Rect::single(*address))),
            Self::Range { sheet, bounds } => out.push((*sheet, Rect::from_bounds(*bounds))),
            Self::WholeColumns {
                sheet,
                first_col,
                last_col,
            } => out.push((
                *sheet,
                Rect {
                    top_row: 1,
                    bottom_row: MAX_ROWS,
                    left_col: *first_col,
                    right_col: *last_col,
                },
            )),
            Self::WholeRows {
                sheet,
                first_row,
                last_row,
            } => out.push((
                *sheet,
                Rect {
                    top_row: *first_row,
                    bottom_row: *last_row,
                    left_col: 1,
                    right_col: MAX_COLS,
                },
            )),
            Self::Other(dep) => match dep.as_ref() {
                Dependency::Structured {
                    sheet_id,
                    sheet_name,
                    bounds,
                    ..
                } => out.push((intern(sheet_id, sheet_name), Rect::from_bounds(*bounds))),
                Dependency::ThreeD {
                    start_sheet_id,
                    start_sheet_name,
                    end_sheet_id,
                    end_sheet_name,
                    sheet_ids,
                    bounds,
                } => {
                    let rect = Rect::from_bounds(*bounds);
                    for sheet_id in sheet_ids {
                        let name = if sheet_id == start_sheet_id {
                            start_sheet_name.as_str()
                        } else if sheet_id == end_sheet_id {
                            end_sheet_name.as_str()
                        } else {
                            ""
                        };
                        out.push((intern(sheet_id, name), rect));
                    }
                }
                _ => {}
            },
        }
    }
}

pub(super) enum DepsStorage {
    Eager(Vec<Vec<Dependency>>),
    Compact {
        sheets: Vec<(SheetId, Box<str>)>,
        offsets: Vec<u32>,
        deps: Vec<CompactDep>,
        cache: OnceLock<Vec<Vec<Dependency>>>,
    },
}

impl Clone for DepsStorage {
    fn clone(&self) -> Self {
        match self {
            Self::Eager(lists) => Self::Eager(lists.clone()),
            Self::Compact {
                sheets,
                offsets,
                deps,
                ..
            } => Self::Compact {
                sheets: sheets.clone(),
                offsets: offsets.clone(),
                deps: deps.clone(),
                cache: OnceLock::new(),
            },
        }
    }
}

impl std::fmt::Debug for DepsStorage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Eager(lists) => formatter
                .debug_struct("Eager")
                .field("len", &lists.len())
                .finish(),
            Self::Compact {
                deps,
                offsets,
                cache,
                ..
            } => formatter
                .debug_struct("Compact")
                .field("nodes", &offsets.len().saturating_sub(1))
                .field("deps", &deps.len())
                .field("materialized", &cache.get().is_some())
                .finish(),
        }
    }
}

impl DepsStorage {
    pub(super) fn get(&self, node_id: CalcNodeId) -> &[Dependency] {
        match self {
            Self::Eager(lists) => lists.get(node_id).map_or(&[][..], Vec::as_slice),
            Self::Compact {
                sheets,
                offsets,
                deps,
                cache,
            } => {
                let lists = cache.get_or_init(|| {
                    let count = offsets.len().saturating_sub(1);
                    let mut out = Vec::with_capacity(count);
                    for i in 0..count {
                        let start = offsets[i] as usize;
                        let end = offsets[i + 1] as usize;
                        out.push(
                            deps[start..end]
                                .iter()
                                .map(|d| d.to_dependency(sheets))
                                .collect(),
                        );
                    }
                    out
                });
                lists.get(node_id).map_or(&[][..], Vec::as_slice)
            }
        }
    }
}

const ROW_BLOCK_SIZE: u32 = 64;
const LARGE_ROW_SPAN: u32 = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct Rect {
    pub(super) top_row: u32,
    pub(super) bottom_row: u32,
    pub(super) left_col: u32,
    pub(super) right_col: u32,
}

impl Rect {
    pub(super) fn from_bounds(bounds: RangeRef) -> Self {
        let top = bounds.top_left();
        let bottom = bounds.bottom_right();
        Self {
            top_row: top.row(),
            bottom_row: bottom.row(),
            left_col: top.col(),
            right_col: bottom.col(),
        }
    }

    pub(super) fn single(addr: CellAddr) -> Self {
        Self {
            top_row: addr.row(),
            bottom_row: addr.row(),
            left_col: addr.col(),
            right_col: addr.col(),
        }
    }

    pub(super) fn intersects(self, other: Self) -> bool {
        self.top_row <= other.bottom_row
            && other.top_row <= self.bottom_row
            && self.left_col <= other.right_col
            && other.left_col <= self.right_col
    }
}

/// Blocked row/rectangle index for reverse dependency lookups.
#[derive(Debug, Clone, Default)]
pub(super) struct RectangleIndex {
    entries: Vec<(CalcNodeId, Rect)>,
    blocks: BTreeMap<u32, Vec<usize>>,
    large: Vec<usize>,
}

impl RectangleIndex {
    pub(super) fn insert(&mut self, node: CalcNodeId, rect: Rect) {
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

    pub(super) fn query(&self, rect: Rect, visit: &mut dyn FnMut(usize)) {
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
                // Report each entry only on its first overlap across blocks.
                if block == start_block
                    || self.entries[index].1.top_row.saturating_sub(1) / ROW_BLOCK_SIZE == block
                {
                    consider(index);
                }
            }
        }
    }
}

/// Compact flat sorted anchor index replacing triple-nested `BTreeMap`s.
#[derive(Debug, Clone, Default)]
pub(super) struct AnchorIndex {
    by_sheet: BTreeMap<SheetId, Vec<(u32, u32, CalcNodeId)>>,
    columns: BTreeMap<SheetId, BTreeSet<u32>>,
}

impl AnchorIndex {
    pub(super) fn insert(&mut self, sheet_id: SheetId, addr: CellAddr, node: CalcNodeId) {
        self.columns
            .entry(sheet_id.clone())
            .or_default()
            .insert(addr.col());
        let rows = self.by_sheet.entry(sheet_id).or_default();
        let entry = (addr.row(), addr.col(), node);
        if rows
            .last()
            .is_none_or(|&(r, c, _)| (r, c) <= (entry.0, entry.1))
        {
            rows.push(entry);
        } else {
            let pos = rows.partition_point(|&(r, c, _)| (r, c) < (entry.0, entry.1));
            rows.insert(pos, entry);
        }
    }

    pub(super) fn shrink(&mut self) {
        for rows in self.by_sheet.values_mut() {
            rows.shrink_to_fit();
        }
    }

    pub(super) fn query(&self, sheet_id: &SheetId, rect: Rect, visit: &mut dyn FnMut(usize)) {
        let Some(rows) = self.by_sheet.get(sheet_id) else {
            return;
        };
        if rect.bottom_row > rect.top_row
            && self
                .columns
                .get(sheet_id)
                .is_none_or(|cols| cols.range(rect.left_col..=rect.right_col).next().is_none())
        {
            return;
        }
        let start = rows.partition_point(|&(r, _, _)| r < rect.top_row);
        for &(r, c, node) in &rows[start..] {
            if r > rect.bottom_row {
                break;
            }
            if c >= rect.left_col && c <= rect.right_col {
                visit(node);
            }
        }
    }
}

/// Computes Kosaraju SCCs and deterministic Kahn schedule using flat CSR edges.
pub(super) fn schedule_from_routing(
    real_count: usize,
    providers: &[Vec<usize>],
    dependents: &[Vec<usize>],
) -> CalcSchedule {
    let count = providers.len();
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
            if let Some(deps) = providers.get(node) {
                for &next in deps.iter().rev() {
                    if !visited[next] {
                        stack.push((next, false));
                    }
                }
            }
        }
    }
    drop(visited);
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
            if let Some(deps) = dependents.get(node) {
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
    drop(finish);
    // Flat sorted CSR condensation DAG: provider component -> dependent component.
    let comp_count = components.len();
    let mut edges: Vec<(usize, usize)> = Vec::new();
    for (node, deps) in providers.iter().enumerate() {
        let to = component[node];
        for &provider in deps {
            let from = component[provider];
            if from != to {
                edges.push((from, to));
            }
        }
    }
    edges.sort_unstable();
    edges.dedup();
    let mut offsets = vec![0usize; comp_count + 1];
    let mut indegree = vec![0usize; comp_count];
    for &(from, to) in &edges {
        offsets[from + 1] += 1;
        indegree[to] += 1;
    }
    for i in 0..comp_count {
        offsets[i + 1] += offsets[i];
    }
    let targets: Vec<usize> = edges.into_iter().map(|(_, to)| to).collect();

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
        let range = offsets[comp]..offsets[comp + 1];
        for &next in &targets[range] {
            let degree = &mut indegree[next];
            *degree = degree.saturating_sub(1);
            if *degree == 0 {
                ready.insert((min_member(next), next));
            }
        }
    }
    let mut groups = Vec::with_capacity(comp_count);
    let mut order = Vec::with_capacity(real_count);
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
            providers[members[0]]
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
