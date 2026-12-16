use super::{
    BTreeMap, CalcGraph, CellKey, CellTrace, CycleTrace, EngineOptions, EvaluationTrace,
    IterativeReport, SpillInfo,
};

#[expect(
    clippy::too_many_arguments,
    reason = "signature mirrors the underlying API/protocol shape"
)]
pub(super) fn build_trace(
    mut cells: BTreeMap<CellKey, CellTrace>,
    mut truncated: bool,
    options: &EngineOptions,
    graph: &mut CalcGraph,
    iterative_reports: &[IterativeReport],
    passes: u32,
    dynamic_passes: u32,
    stabilization_passes: u32,
) -> EvaluationTrace {
    let max_entries = if options.tracing {
        options.max_trace_entries
    } else {
        0
    };
    if max_entries == 0 {
        return EvaluationTrace {
            cells: BTreeMap::new(),
            cycles: Vec::new(),
            passes,
            dynamic_passes,
            stabilization_passes,
            max_entries: 0,
            truncated: false,
        };
    }
    // Cap retained trace cells deterministically.
    while cells.len() > max_entries {
        if let Some(last_key) = cells.keys().next_back().cloned() {
            cells.remove(&last_key);
        }
        truncated = true;
    }
    let schedule = graph.shared_schedule();
    let mut cycles = Vec::new();
    let mut cycle_entries = 0usize;
    for cycle in &schedule.cycles {
        let member_keys: Vec<CellKey> = cycle
            .members
            .iter()
            .filter_map(|node| graph.node_key(*node))
            .collect();
        let budget_left = max_entries.saturating_sub(cycle_entries);
        if budget_left == 0 {
            truncated = true;
            break;
        }
        let mut kept = member_keys.clone();
        if kept.len() > budget_left {
            kept.truncate(budget_left);
            truncated = true;
        }
        cycle_entries += kept.len();
        let report = iterative_reports
            .iter()
            .find(|report| report.members == member_keys);
        cycles.push(CycleTrace {
            members: kept,
            iterative: report.is_some(),
            converged: report.map(|report| report.converged),
        });
    }
    // Mark cell traces with cycle and spill metadata within the cap.
    for cycle in &cycles {
        for key in &cycle.members {
            if let Some(trace) = cells.get_mut(key) {
                trace.cycle = true;
            } else if cells.len() < max_entries {
                let trace = CellTrace {
                    cycle: true,
                    ..CellTrace::default()
                };
                cells.insert(key.clone(), trace);
            } else {
                truncated = true;
            }
        }
    }
    // Spill metadata is attached in `attach_spill_trace` by callers that have
    // the spill map; traces remain bounded here.
    EvaluationTrace {
        cells,
        cycles,
        passes,
        dynamic_passes,
        stabilization_passes,
        max_entries,
        truncated,
    }
}

pub(super) fn attach_spill_trace(
    trace: &mut EvaluationTrace,
    spills: &BTreeMap<CellKey, SpillInfo>,
) {
    if trace.max_entries == 0 {
        return;
    }
    for (anchor, info) in spills {
        if let Some(cell) = trace.cells.get_mut(anchor) {
            cell.spill_range = Some(info.bounds);
        } else if trace.cells.len() < trace.max_entries {
            let cell = CellTrace {
                spill_range: Some(info.bounds),
                ..CellTrace::default()
            };
            trace.cells.insert(anchor.clone(), cell);
        } else {
            trace.truncated = true;
        }
    }
}
