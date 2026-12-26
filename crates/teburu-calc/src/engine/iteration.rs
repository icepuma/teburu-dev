use super::{
    BTreeMap, CalcGraph, CalcNodeId, CalcSettings, CellAddr, CellKey,
    DIAG_ITERATIVE_MAX_ITERATIONS, DIAG_ITERATIVE_OSCILLATION, EvalError, Evaluator,
    IterativeReport, Severity, SheetId, Value,
};

fn value_delta(previous: &Value, next: &Value, tolerance: f64) -> f64 {
    if previous == next {
        return 0.0;
    }
    match (previous, next) {
        (Value::Number(a), Value::Number(b)) => (a - b).abs(),
        (Value::Empty, Value::Number(b)) if *b == 0.0 => 0.0,
        (Value::Number(a), Value::Empty) if *a == 0.0 => 0.0,
        _ => {
            let _ = tolerance;
            f64::INFINITY
        }
    }
}

fn states_close(left: &[Value], right: &[Value], tolerance: f64) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(a, b)| value_delta(a, b, tolerance) <= tolerance)
}

pub(super) fn run_iterative_scc(
    evaluator: &mut Evaluator<'_>,
    graph: &CalcGraph,
    group_nodes: &[CalcNodeId],
    settings: &CalcSettings,
    work_values: &mut BTreeMap<CellKey, Value>,
) -> Result<IterativeReport, EvalError> {
    let members: Vec<(CellKey, SheetId, String, CellAddr)> = group_nodes
        .iter()
        .filter_map(|node_id| {
            let node = graph.node(*node_id)?;
            Some((
                node.cell_key(),
                node.sheet_id.clone(),
                node.sheet_name.clone(),
                node.address,
            ))
        })
        .collect();
    let ordered_keys: Vec<CellKey> = members.iter().map(|member| member.0.clone()).collect();
    let mut current: BTreeMap<CellKey, Value> = ordered_keys
        .iter()
        .map(|key| (key.clone(), Value::Number(0.0)))
        .collect();
    evaluator.set_cycle_overrides(current.clone());
    let iterate_count = settings.iterate_count().max(1);
    let tolerance = settings.iterate_delta();
    let mut iterations = 0u32;
    let mut converged = false;
    let mut oscillating = false;
    let mut last_max_change = 0.0f64;
    let mut history: Vec<Vec<Value>> = Vec::new();
    for iteration in 1..=iterate_count {
        iterations = iteration;
        let mut max_delta = 0.0f64;
        let mut state = Vec::with_capacity(ordered_keys.len());
        for (index, key) in ordered_keys.iter().enumerate() {
            let Some((_, sheet_id, _, addr)) = members.get(index) else {
                continue;
            };
            let next = evaluator.evaluate_cycle_member(sheet_id, *addr)?;
            let previous = current.get(key).cloned().unwrap_or(Value::Empty);
            let delta = value_delta(&previous, &next, tolerance);
            if delta.is_finite() && delta > max_delta {
                max_delta = delta;
            } else if !delta.is_finite() {
                max_delta = f64::INFINITY;
            }
            current.insert(key.clone(), next.clone());
            evaluator.set_cycle_override_value(key.clone(), next.clone());
            state.push(next);
        }
        last_max_change = max_delta;
        if max_delta <= tolerance {
            converged = true;
            break;
        }
        history.push(state);
        if history.len() > 3 {
            history.remove(0);
        }
        if history.len() == 3 {
            let last = &history[2];
            let middle = &history[1];
            let earlier = &history[0];
            if states_close(last, earlier, tolerance) && !states_close(last, middle, tolerance) {
                oscillating = true;
                break;
            }
        }
    }
    if let Some((_, _, sheet_name, addr)) = members.first() {
        if oscillating {
            evaluator.add_diagnostic_at(
                DIAG_ITERATIVE_OSCILLATION,
                Severity::Warning,
                sheet_name.clone(),
                Some(*addr),
                format!(
                    "iterative calculation oscillates for SCC starting at {addr} after {iterations} iterations"
                ),
            );
        } else if !converged {
            let detail = if last_max_change.is_finite() {
                format!("max change {last_max_change:.6}")
            } else {
                "non-numeric value changed".to_owned()
            };
            evaluator.add_diagnostic_at(
                DIAG_ITERATIVE_MAX_ITERATIONS,
                Severity::Warning,
                sheet_name.clone(),
                Some(*addr),
                format!(
                    "iterative calculation reached iterateCount={iterate_count} without converging ({detail})"
                ),
            );
        }
    }
    for key in &ordered_keys {
        let value = current.get(key).cloned().unwrap_or(Value::Empty);
        evaluator.seed_cycle_value(key.clone(), value.clone());
        work_values.insert(key.clone(), value);
    }
    let self_reference = group_nodes.len() == 1
        && group_nodes
            .first()
            .is_some_and(|node| graph.providers_of(*node).contains(node));
    Ok(IterativeReport {
        members: ordered_keys,
        iterations,
        converged,
        oscillating,
        max_change: last_max_change,
        self_reference,
    })
}
