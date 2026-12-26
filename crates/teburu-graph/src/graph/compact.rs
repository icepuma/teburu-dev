//! Store sheet containment in the immutable workbook snapshot. For arithmetic
//! sheets all other edges are local point references. Resolve both directions
//! here and defer allocating labels, properties and sorted wire records.
use super::Records;
use crate::ids::Structural;
use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};
use teburu_core::address::CellAddr;
use teburu_core::ids::{NodeId, Revision, SheetId};
use teburu_core::workbook::Workbook;
use teburu_formula::{BinaryOp, Expr, ExprKind, parse_formula};

pub(super) enum CompactCellLookup<'a> {
    Found(&'a NodeId),
    Absent,
    Unlinked,
}

#[derive(Debug)]
struct CompactLinks {
    by_id: Vec<(NodeId, CellAddr)>,
    forward: Vec<(CellAddr, CellAddr)>,
    reverse: Vec<(CellAddr, CellAddr)>,
}

#[derive(Debug)]
pub(super) struct Compact {
    sheet_id: SheetId,
    workbook: Mutex<Option<Workbook>>,
    raw_refs: Mutex<Option<Vec<(CellAddr, CellAddr)>>>,
    links: Mutex<Option<CompactLinks>>,
    revision: Revision,
    pub(super) nodes: usize,
    pub(super) edges: usize,
    ids: Vec<(CellAddr, NodeId)>,
}

impl Compact {
    pub(super) fn build(workbook: &Workbook, revision: Revision) -> Option<Self> {
        let [sheet] = workbook.sheets() else {
            return None;
        };
        if sheet.cell_count() < 128
            || !workbook.external_links().is_empty()
            || !workbook.tables().is_empty()
        {
            return None;
        }
        let mut raw_refs = Vec::new();
        for (addr, cell) in sheet.data().iter_formulas() {
            let Some(formula) = cell.formula() else {
                continue;
            };
            let parsed = parse_formula(formula.raw_text()).ok()?;
            collect(parsed.expr(), addr, &mut raw_refs)?;
        }
        let (names, definitions) = crate::projection::name_counts(workbook)?;
        let edges = definitions + 1 + sheet.cell_count() + raw_refs.len();
        let mut forward = raw_refs.clone();
        let mut reverse: Vec<_> = forward.iter().map(|&(from, to)| (to, from)).collect();
        reverse.sort_unstable();
        let ranges = reverse.chunk_by(|a, b| a.0 == b.0).count();
        // Keep blank targets as range nodes only. Duplicate occurrences
        // count as distinct edges but contribute just one dependency.
        forward.retain(|&(_, to)| sheet.data().get_compact(to).is_some());
        forward.sort_unstable();
        forward.dedup();
        reverse.retain(|&(to, _)| sheet.data().get_compact(to).is_some());
        reverse.dedup();
        let mut endpoints: Vec<_> = forward.iter().flat_map(|&(a, b)| [a, b]).collect();
        endpoints.sort_unstable();
        endpoints.dedup();
        let cell_ids = Structural::cells(workbook.id(), sheet.id());
        let ids: Vec<_> = endpoints
            .into_iter()
            .map(|a| (a, NodeId::from_digest(cell_ids.at(a))))
            .collect();
        let mut by_id: Vec<_> = ids.iter().map(|(a, id)| (id.clone(), *a)).collect();
        by_id.sort_unstable();
        Some(Self {
            sheet_id: sheet.id().clone(),
            workbook: Mutex::new(Some(workbook.clone())),
            raw_refs: Mutex::new(Some(raw_refs)),
            links: Mutex::new(Some(CompactLinks {
                by_id,
                forward,
                reverse,
            })),
            revision,
            nodes: names + 2 + sheet.cell_count() + ranges,
            edges,
            ids,
        })
    }

    fn find_id(&self, addr: CellAddr) -> Option<&NodeId> {
        let i = self.ids.binary_search_by_key(&addr, |&(a, _)| a).ok()?;
        Some(&self.ids[i].1)
    }

    pub(super) fn cell_id(&self, sheet: &SheetId, addr: CellAddr) -> CompactCellLookup<'_> {
        if sheet != &self.sheet_id {
            return CompactCellLookup::Absent;
        }
        if let Some(id) = self.find_id(addr) {
            return CompactCellLookup::Found(id);
        }
        let guard = self.workbook.lock().unwrap_or_else(PoisonError::into_inner);
        match guard.as_ref() {
            Some(workbook) => {
                if workbook
                    .sheet(sheet)
                    .and_then(|s| s.data().get_compact(addr))
                    .is_some()
                {
                    CompactCellLookup::Unlinked
                } else {
                    CompactCellLookup::Absent
                }
            }
            None => CompactCellLookup::Unlinked,
        }
    }

    pub(super) fn links(&self, id: &NodeId, reverse: bool) -> Option<Vec<NodeId>> {
        let guard = self.links.lock().unwrap_or_else(PoisonError::into_inner);
        let links_data = guard.as_ref()?;
        let i = links_data
            .by_id
            .binary_search_by(|(key, _)| key.cmp(id))
            .ok()?;
        let addr = links_data.by_id.get(i)?.1;
        let links = if reverse {
            &links_data.reverse
        } else {
            &links_data.forward
        };
        let start = links.partition_point(|&(from, _)| from < addr);
        let mut result: Vec<_> = links[start..]
            .iter()
            .take_while(|(from, _)| *from == addr)
            .map(|(_, to)| self.find_id(*to).cloned())
            .collect::<Option<_>>()?;
        result.sort_unstable();
        Some(result)
    }

    pub(super) fn memory_estimate_bytes(&self) -> usize {
        let workbook_bytes = self
            .workbook
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map_or(0, |workbook| {
                workbook
                    .sheets()
                    .iter()
                    .map(|s| s.data().memory_estimate_bytes())
                    .sum::<usize>()
            });
        let raw_ref_bytes = self
            .raw_refs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map_or(0, |refs| {
                refs.capacity() * size_of::<(CellAddr, CellAddr)>()
            });
        let link_bytes = self
            .links
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map_or(0, |links| {
                (links.forward.capacity() + links.reverse.capacity())
                    * size_of::<(CellAddr, CellAddr)>()
                    + links.by_id.capacity() * size_of::<(NodeId, CellAddr)>()
            });
        size_of::<Self>()
            + workbook_bytes
            + raw_ref_bytes
            + link_bytes
            + self.ids.capacity() * size_of::<(CellAddr, NodeId)>()
            + self
                .ids
                .iter()
                .map(|(_, id)| id.to_text().len())
                .sum::<usize>()
    }

    // The compact graph has already resolved missing targets and duplicate
    // references. Convert addresses to sorted record positions once and free
    // the compact link vectors once transferred to the expanded indexes.
    pub(super) fn index_links(&self, graph: &mut super::Indexes) {
        let Some(links) = self
            .links
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        else {
            graph.build_cell_dependencies();
            return;
        };
        let n = graph.nodes.len();
        let mut precedents = vec![Vec::new(); n];
        let mut dependents = vec![Vec::new(); n];
        let position = |addr| self.find_id(addr).and_then(|id| graph.position(id));
        for &(from, to) in &links.forward {
            let (Some(source), Some(target)) = (position(from), position(to)) else {
                graph.build_cell_dependencies();
                return;
            };
            precedents[source].push(target);
            dependents[target].push(source);
        }
        for list in precedents.iter_mut().chain(&mut dependents) {
            list.sort_unstable();
        }
        graph.cell_dependency_precedents = precedents;
        graph.cell_dependency_dependents = dependents;
    }

    pub(super) fn expand(&self) -> Records {
        // Release the cloned workbook and raw reference list once materialized
        // so the expanded graph does not retain duplicate state permanently.
        let workbook = self
            .workbook
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let raw_refs = self
            .raw_refs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        debug_assert!(workbook.is_some() && raw_refs.is_some());
        let (Some(workbook), Some(raw_refs)) = (workbook, raw_refs) else {
            return Records::from_assembled(
                Vec::new(),
                Vec::new(),
                BTreeMap::new(),
                BTreeMap::new(),
                BTreeMap::new(),
            );
        };
        crate::projection::expand_with_refs(&workbook, self.revision, Some(&raw_refs)).0
    }
}

pub(crate) fn collect(
    expr: &Expr,
    from: CellAddr,
    edges: &mut Vec<(CellAddr, CellAddr)>,
) -> Option<()> {
    let mut pending = vec![expr];
    while let Some(expr) = pending.pop() {
        match &expr.kind {
            ExprKind::Number(_) | ExprKind::Boolean(_) | ExprKind::Text(_) => {}
            ExprKind::CellRef(r) if r.qualifier.is_none() => {
                edges.push((from, CellAddr::new(r.row, r.col).ok()?));
            }
            ExprKind::Unary { operand, .. } | ExprKind::Percent(operand) => pending.push(operand),
            ExprKind::Binary {
                op: BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Pow,
                left,
                right,
            } => {
                pending.push(right);
                pending.push(left);
            }
            _ => return None,
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use teburu_core::{Cell, CellValue, Formula, Sheet, SheetKind, SheetName, WorkbookId};

    #[test]
    fn compact_lookup_avoids_expand_on_miss_and_expand_releases_duplicate_state() {
        let id = WorkbookId::derive(&[b"compact-release"]);
        let sid = SheetId::derive_for_workbook(&id, "Data");
        let missing_sid = SheetId::derive_for_workbook(&id, "Other");
        let mut sheet = Sheet::new(
            sid.clone(),
            SheetName::new("Data").expect("name"),
            SheetKind::Worksheet,
        );
        for row in 1..=140u32 {
            sheet.data_mut().insert(
                CellAddr::new(row, 1).expect("a"),
                Cell::from_value(CellValue::Number(f64::from(row))),
            );
            sheet.data_mut().insert(
                CellAddr::new(row, 2).expect("b"),
                Cell::from_formula(Formula::normal(format!("=A{row}+C{row}"))),
            );
        }
        let mut wb = Workbook::new(id);
        wb.add_sheet(sheet).expect("sheet");
        let compact = Compact::build(&wb, Revision::ZERO).expect("compact");
        assert!(matches!(
            compact.cell_id(&missing_sid, CellAddr::new(1, 1).expect("a1")),
            CompactCellLookup::Absent
        ));
        assert!(matches!(
            compact.cell_id(&sid, CellAddr::new(999, 9).expect("miss")),
            CompactCellLookup::Absent
        ));
        assert!(matches!(
            compact.cell_id(&sid, CellAddr::new(1, 2).expect("b1")),
            CompactCellLookup::Found(_)
        ));
        let (serial, diagnostics) = crate::projection::expand_with_refs(&wb, Revision::ZERO, None);
        assert!(diagnostics.is_empty());
        let expanded = compact.expand();
        assert!(
            compact
                .workbook
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_none()
        );
        assert!(
            compact
                .raw_refs
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_none()
        );
        assert_eq!(expanded.nodes, serial.nodes);
        assert_eq!(expanded.edges, serial.edges);
        assert_eq!(expanded.range_membership, serial.range_membership);
        assert_eq!(expanded.cells_by_sheet_addr, serial.cells_by_sheet_addr);

        let graph = super::super::WorkbookGraph::try_compact(&wb, Revision::ZERO).expect("compact");
        let b1 = graph
            .cell_node_id(&sid, CellAddr::new(1, 2).expect("b1"))
            .expect("b1")
            .clone();
        let a1 = graph
            .cell_node_id(&sid, CellAddr::new(1, 1).expect("a1"))
            .expect("a1")
            .clone();
        let mem_before_indexes = graph.memory_estimate_bytes();
        // Building full indexes consumes and drops compact forward/reverse/by_id tables.
        let _ = graph.outgoing_edges(&b1).count();
        assert_eq!(graph.direct_precedents(&b1), vec![a1]);
        assert!(mem_before_indexes > 0);
    }
}
