//! Choose the evaluation order while dynamic references are still unresolved.

use super::{BTreeMap, BTreeSet, CalcGraph, CalcNodeId, CellKey, SpillInfo};
use crate::graph::{CalcSchedule, ScheduleGroup};
use crate::trace::DynamicReferenceTrace;
use teburu_core::address::{CellAddr, RangeRef};
use teburu_core::ids::SheetId;

/// Splits off the groups that depend on `sources`. Both parts keep their
/// topological order, and running the second part last keeps it valid because
/// a dependent of a deferred group is deferred too.
///
/// A dynamic reference can point at any formula. Running unrelated formulas
/// first lets it read finished results instead of recursing into them.
pub(super) fn settled_first<'s>(
    graph: &CalcGraph,
    schedule: &'s CalcSchedule,
    sources: &BTreeSet<CalcNodeId>,
) -> (Vec<&'s ScheduleGroup>, Vec<&'s ScheduleGroup>) {
    if sources.is_empty() {
        return (schedule.groups.iter().collect(), Vec::new());
    }
    let deferred = graph.dependent_closure(sources);
    schedule
        .groups
        .iter()
        .partition(|group| !group.nodes.iter().any(|node| deferred.contains(node)))
}

/// Records the references that an interrupted pass resolved. Returns whether
/// they change the graph, so that a retry can use a better order.
pub(super) fn learn_references(
    graph: &mut CalcGraph,
    references: BTreeMap<CellKey, BTreeSet<DynamicReferenceTrace>>,
) -> bool {
    let resolved = references.keys().cloned().collect();
    graph.update_pass(references, Some(&resolved))
}

/// Adds the spills that an edit touches, with all their cells.
pub(super) fn expand_changed_with_spills(
    pending: &BTreeSet<CellKey>,
    spills: &BTreeMap<CellKey, SpillInfo>,
) -> BTreeSet<CellKey> {
    let mut expanded = pending.clone();
    let mut queue: Vec<(SheetId, RangeRef)> = pending
        .iter()
        .map(|(sheet, addr)| (sheet.clone(), RangeRef::single((*addr).into())))
        .collect();
    let mut remaining: Vec<(&CellKey, &SpillInfo)> = spills.iter().collect();
    while let Some((sheet, changed)) = queue.pop() {
        if remaining.is_empty() {
            break;
        }
        // Visit each anchor once, however many of its cells changed.
        remaining.retain(|(anchor, info)| {
            if anchor.0 != sheet || !overlaps(info.bounds, changed) {
                return true;
            }
            if info.is_spilled() {
                expanded.extend(cells(info.bounds).map(|addr| (sheet.clone(), addr)));
                queue.push((sheet.clone(), info.bounds));
            } else {
                expanded.insert((*anchor).clone());
                queue.push((sheet.clone(), RangeRef::single(anchor.1.into())));
            }
            false
        });
    }
    expanded
}

fn overlaps(a: RangeRef, b: RangeRef) -> bool {
    let (a0, a1) = (a.top_left(), a.bottom_right());
    let (b0, b1) = (b.top_left(), b.bottom_right());
    a0.row() <= b1.row() && b0.row() <= a1.row() && a0.col() <= b1.col() && b0.col() <= a1.col()
}

fn cells(bounds: RangeRef) -> impl Iterator<Item = CellAddr> {
    let (start, end) = (bounds.top_left(), bounds.bottom_right());
    (start.row()..=end.row()).flat_map(move |row| {
        (start.col()..=end.col()).filter_map(move |col| CellAddr::new(row, col).ok())
    })
}

/// Finds anchors that compete for spill cells which changed hands in a pass.
///
/// A blocked anchor can use released cells, or report a new first obstruction
/// when another spill claims one. An anchor that a clean spill newly
/// blocked must run together with that spill, because calculation order decides
/// which of them wins.
pub(super) fn competing_anchors(
    old: &BTreeMap<CellKey, SpillInfo>,
    new: &BTreeMap<CellKey, SpillInfo>,
    old_owners: &BTreeMap<CellKey, CellKey>,
    owners: &BTreeMap<CellKey, CellKey>,
    changed: &BTreeSet<CellKey>,
    evaluated: &BTreeSet<CellKey>,
) -> BTreeSet<CellKey> {
    let mut anchors = BTreeSet::new();
    for (anchor, info) in new.iter().filter(|(_, info)| !info.is_spilled()) {
        if !evaluated.contains(anchor)
            && changed
                .range(
                    (anchor.0.clone(), info.bounds.top_left())
                        ..=(anchor.0.clone(), info.bounds.bottom_right()),
                )
                .any(|key| info.bounds.contains(key.1) && old_owners.get(key) != owners.get(key))
        {
            anchors.insert(anchor.clone());
        }
        if old.get(anchor) != Some(info)
            && let Some(cell) = info.obstructed_by
            && let Some(owner) = owners.get(&(anchor.0.clone(), cell))
            && !evaluated.contains(owner)
        {
            anchors.insert(anchor.clone());
            anchors.insert(owner.clone());
        }
    }
    anchors
}
