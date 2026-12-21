//! Store sheet containment in the immutable workbook snapshot. For arithmetic
//! sheets all other edges are local point references. Resolve both directions
//! here and defer allocating labels, properties and sorted wire records.
use super::Records;
use crate::ids::Structural;
use std::collections::BTreeMap;
use teburu_core::address::CellAddr;
use teburu_core::ids::{NodeId, Revision, SheetId};
use teburu_core::workbook::Workbook;
use teburu_formula::{BinaryOp, Expr, ExprKind, parse_formula};

#[derive(Debug)]
pub(super) struct Compact {
    workbook: Workbook,
    revision: Revision,
    pub(super) nodes: usize,
    pub(super) edges: usize,
    ids: BTreeMap<CellAddr, NodeId>,
    by_id: Vec<(NodeId, CellAddr)>,
    forward: Vec<(CellAddr, CellAddr)>,
    reverse: Vec<(CellAddr, CellAddr)>,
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
        let mut forward = Vec::new();
        for (addr, cell) in sheet.data().iter_compact() {
            let Some(formula) = cell.formula() else {
                continue;
            };
            let parsed = parse_formula(formula.raw_text()).ok()?;
            collect(parsed.expr(), addr, &mut forward)?;
        }
        let (names, definitions) = crate::projection::name_counts(workbook)?;
        let edges = definitions + 1 + sheet.cell_count() + forward.len();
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
        let ids: BTreeMap<_, _> = endpoints
            .into_iter()
            .map(|a| (a, NodeId::from_digest(cell_ids.at(a))))
            .collect();
        let mut by_id: Vec<_> = ids.iter().map(|(&a, id)| (id.clone(), a)).collect();
        by_id.sort_unstable();
        Some(Self {
            workbook: workbook.clone(),
            revision,
            nodes: names + 2 + sheet.cell_count() + ranges,
            edges,
            ids,
            by_id,
            forward,
            reverse,
        })
    }

    pub(super) fn cell_id(&self, sheet: &SheetId, addr: CellAddr) -> Option<&NodeId> {
        if self.workbook.sheet(sheet).is_some() {
            self.ids.get(&addr)
        } else {
            None
        }
    }

    pub(super) fn links(&self, id: &NodeId, reverse: bool) -> Option<Vec<NodeId>> {
        let i = self.by_id.binary_search_by(|(key, _)| key.cmp(id)).ok()?;
        let addr = self.by_id.get(i)?.1;
        let links = if reverse {
            &self.reverse
        } else {
            &self.forward
        };
        let start = links.partition_point(|&(from, _)| from < addr);
        let mut result: Vec<_> = links[start..]
            .iter()
            .take_while(|(from, _)| *from == addr)
            .map(|(_, to)| self.ids.get(to).cloned())
            .collect::<Option<_>>()?;
        result.sort_unstable();
        Some(result)
    }

    pub(super) fn memory_estimate_bytes(&self) -> usize {
        size_of::<Self>()
            + self
                .workbook
                .sheets()
                .iter()
                .map(|s| s.data().memory_estimate_bytes())
                .sum::<usize>()
            + (self.forward.capacity() + self.reverse.capacity())
                * size_of::<(CellAddr, CellAddr)>()
            + (self.ids.len() + self.by_id.capacity()) * size_of::<(NodeId, CellAddr)>()
            + self
                .ids
                .values()
                .map(|id| id.to_text().len())
                .sum::<usize>()
    }

    // The compact graph has already resolved missing targets and duplicate
    // references. Convert addresses to sorted record positions once.
    pub(super) fn index_links(&self, graph: &mut super::Indexes) {
        let n = graph.nodes.len();
        let mut precedents = vec![Vec::new(); n];
        let mut dependents = vec![Vec::new(); n];
        let position = |addr| self.ids.get(addr).and_then(|id| graph.position(id));
        for (from, to) in &self.forward {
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
        crate::projection::expand(&self.workbook, self.revision).0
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
