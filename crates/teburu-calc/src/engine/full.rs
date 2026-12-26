use super::{
    BTreeMap, BTreeSet, CalcEnvironment, CalcNodeId, CellKey, DIAG_DYNAMIC_PASS_LIMIT,
    DIAG_STABILIZATION_LIMIT, Diagnostic, EngineOptions, EvalError, Evaluator,
    FullEvaluationOutput, FunctionRegistry, Limits, PersistentIndexes, Severity, SpillState, Value,
    Workbook, WorkbookEvaluation, attach_spill_trace, build_trace, engine_diagnostic,
    learn_references, prepare, run_iterative_scc, settled_first,
};

/// Runs a complete workbook evaluation from scratch.
pub(crate) fn run_full_evaluation(
    workbook: &Workbook,
    registry: &FunctionRegistry,
    environment: &mut dyn CalcEnvironment,
    limits: &Limits,
    overlays: &BTreeMap<CellKey, Value>,
    options: &EngineOptions,
    mut profile: Option<&mut crate::workbook_eval::Profiler<'_>>,
) -> Result<FullEvaluationOutput, EvalError> {
    let start = profile.as_ref().map_or(0., |p| (p.now)());
    let (compiled, mut graph) = prepare(workbook, registry, limits, profile.as_deref_mut());
    if let Some(p) = profile.as_mut() {
        p.data.prepare_ms = (p.now)() - start;
        p.data.formulas = graph.node_count();
        p.data.dependencies = graph.dependency_count;
    }
    // Keep at most one previous pass, only within a single full calculation.
    let mut previous = BTreeMap::<CellKey, Value>::new();
    let mut costs = if registry.builtin_only
        && graph.has_dynamic_references()
        && overlays.is_empty()
        && graph
            .nodes()
            .iter()
            .any(|node| !node.dynamic && !node.volatile && !node.opaque)
    {
        vec![0u64; graph.node_count()]
    } else {
        Vec::new()
    };
    let base_diagnostics = compiled.diagnostics.clone();
    let mut previous_state = SpillState::default();
    let mut dynamic_change_count = 0u32;
    let mut stabilization_change_count = 0u32;
    let mut pass_count = 0u32;
    // Until one pass finishes, the graph lacks the targets of dynamic references.
    let mut resolved = false;
    let unresolved: BTreeSet<CalcNodeId> = graph
        .dynamic_nodes()
        .into_iter()
        .chain(graph.fixed_edit_seeds.iter().copied())
        .collect();
    let mut limit_diagnostics: Vec<Diagnostic> = Vec::new();
    loop {
        pass_count = pass_count.saturating_add(1);
        let pass_start = profile.as_ref().map_or(0., |p| (p.now)());
        let mut reused = 0;
        let schedule = graph.shared_schedule();
        let settings = workbook.calc_settings();
        let use_direct_order = resolved || unresolved.is_empty();
        let (settled, deferred) = if use_direct_order {
            (Vec::new(), Vec::new())
        } else {
            settled_first(&graph, &schedule, &unresolved)
        };
        // An unresolved reference cannot enter a circular group before its first member.
        let stable_cycles = !deferred.iter().any(|group| group.cyclic);
        let (
            pass_values,
            anchors,
            child_owner,
            dynamic_refs,
            dynamic_truncated,
            diagnostics,
            trace_cells,
            trace_truncated,
            iterative_reports,
            pass_indexes,
        ) = {
            let mut evaluator = Evaluator::new(workbook, registry, environment, limits)
                .with_compiled(&compiled, graph.node_by_cell_map());
            evaluator.profile = profile.as_mut().map(|p| (p.now, &mut p.data));
            evaluator.set_track_evaluated(false);
            evaluator.set_overlays(overlays.clone());
            evaluator.set_spill_enabled(true);
            evaluator.set_spill_budget(options.max_spill_cells);
            evaluator.set_tracing(options.tracing, options.max_trace_entries);
            evaluator.set_max_dynamic_edges(options.max_dynamic_edges);
            evaluator.set_known_spill_owners(previous_state.child_owner.clone());
            let mut iterative_values = BTreeMap::new();
            let mut iterative_reports = Vec::new();
            let evaluate = || -> Result<(), EvalError> {
                let mut eval_group =
                    |group: &crate::graph::ScheduleGroup| -> Result<(), EvalError> {
                        if group.cyclic && settings.iterate() {
                            let report = run_iterative_scc(
                                &mut evaluator,
                                &graph,
                                &group.nodes,
                                settings,
                                &mut iterative_values,
                            )?;
                            iterative_reports.push(report);
                        } else {
                            for &node_id in &group.nodes {
                                let Some(node) = graph.node(node_id) else {
                                    continue;
                                };
                                let key = node.cell_key();
                                let before = evaluator.remaining_fuel();
                                let diagnostic_count = evaluator.diagnostic_count();
                                let value = if !previous.is_empty()
                                    && costs[node_id] != 0
                                    && let Some(value) = previous.remove(&key)
                                    && evaluator.replay(&key, costs[node_id])?
                                {
                                    reused += 1;
                                    value
                                } else {
                                    evaluator.evaluate_compiled_formula(
                                        node_id,
                                        &node.sheet_id,
                                        node.address,
                                    )?
                                };
                                if !resolved
                            && !costs.is_empty()
                            // Binding diagnostics are copied every pass. Re-run any
                            // formula that produced a runtime diagnostic, even inside IFERROR.
                            && evaluator.diagnostic_count() == diagnostic_count
                            && matches!(value, Value::Number(_) | Value::Bool(_) | Value::Empty | Value::Text(_))
                                {
                                    costs[node_id] = before - evaluator.remaining_fuel();
                                }
                                evaluator.scheduled_values.insert(key, value);
                            }
                        }
                        Ok(())
                    };
                if use_direct_order {
                    for group in &schedule.groups {
                        eval_group(group)?;
                    }
                } else {
                    for group in settled.into_iter().chain(deferred) {
                        eval_group(group)?;
                    }
                }
                Ok(())
            };
            if let Err(error) = evaluate() {
                // An unresolved reference can recurse into a long chain. Retry
                // with the references found so far, which order the chain first.
                let references = evaluator.dynamic_references().clone();
                drop(evaluator);
                if matches!(error, EvalError::RecursionLimitExceeded { .. })
                    && dynamic_change_count < options.max_dynamic_passes
                    && learn_references(&mut graph, references)
                {
                    dynamic_change_count += 1;
                    previous.clear();
                    costs.fill(0);
                    if let Some(p) = profile.as_mut() {
                        p.data
                            .pass_stats
                            .push(((p.now)() - pass_start, reused, true, false));
                    }
                    continue;
                }
                return Err(error);
            }
            let mut node_values = std::mem::take(&mut evaluator.scheduled_values);
            node_values.append(&mut iterative_values);
            let anchors = evaluator.spill_anchors().clone();
            let child_values = evaluator.spill_child_values().clone();
            let child_owner = evaluator.spill_child_owner().clone();
            for (key, value) in &child_values {
                node_values.insert(key.clone(), value.clone());
            }
            let dynamic_refs = evaluator.dynamic_references().clone();
            let dynamic_truncated = evaluator.dynamic_truncated();
            let diagnostics = evaluator.take_all_diagnostics();
            let trace_cells = evaluator.take_trace_cells();
            let trace_truncated = evaluator.trace_truncated();
            let pass_indexes = evaluator.take_indexes();
            (
                node_values,
                anchors,
                child_owner,
                dynamic_refs,
                dynamic_truncated,
                diagnostics,
                trace_cells,
                trace_truncated,
                iterative_reports,
                pass_indexes,
            )
        };

        let new_state = SpillState {
            anchors: anchors.clone(),
            child_values: BTreeMap::new(),
            child_owner: child_owner.clone(),
        };
        let spill_layout_changed = new_state.anchors != previous_state.anchors
            || new_state.child_owner != previous_state.child_owner;
        let dyn_changed = graph.update_pass(dynamic_refs, None);
        let graph_spill_changed = if anchors.is_empty() && !graph.has_spill_layout() {
            false
        } else {
            graph.update_spill_layout(&anchors)
        };
        // Formulas read unfinished providers on demand. The results are final unless
        // the resolved references add a cycle or an unresolved one could have entered
        // a cycle early. Spills and host functions always use another pass.
        let settled_values = dyn_changed
            && !resolved
            && registry.builtin_only
            && stable_cycles
            && !dynamic_truncated
            && !spill_layout_changed
            && !graph_spill_changed
            && anchors.is_empty()
            && graph.shared_schedule().cycles == schedule.cycles;
        let first_result = !resolved;
        resolved = true;
        let mut continue_loop =
            (dyn_changed && !settled_values) || spill_layout_changed || graph_spill_changed;
        if dyn_changed && !settled_values {
            dynamic_change_count = dynamic_change_count.saturating_add(1);
            if dynamic_change_count > options.max_dynamic_passes {
                limit_diagnostics.push(engine_diagnostic(
                    DIAG_DYNAMIC_PASS_LIMIT,
                    Severity::Warning,
                    workbook,
                    graph
                        .node(0)
                        .map(|node| (node.sheet_id.clone(), node.sheet_name.clone(), node.address)),
                    format!(
                        "dynamic reference resolution exceeded {} passes",
                        options.max_dynamic_passes
                    ),
                ));
                continue_loop = false;
            }
        }
        let spill_activity = spill_layout_changed || graph_spill_changed;
        if spill_activity {
            stabilization_change_count = stabilization_change_count.saturating_add(1);
            if stabilization_change_count > options.max_stabilization_passes {
                limit_diagnostics.push(engine_diagnostic(
                    DIAG_STABILIZATION_LIMIT,
                    Severity::Warning,
                    workbook,
                    graph
                        .node(0)
                        .map(|node| (node.sheet_id.clone(), node.sheet_name.clone(), node.address)),
                    format!(
                        "spill/dependency stabilization exceeded {} passes",
                        options.max_stabilization_passes
                    ),
                ));
                continue_loop = false;
            }
        }
        if dynamic_truncated {
            limit_diagnostics.push(engine_diagnostic(
                DIAG_DYNAMIC_PASS_LIMIT,
                Severity::Warning,
                workbook,
                graph
                    .node(0)
                    .map(|node| (node.sheet_id.clone(), node.sheet_name.clone(), node.address)),
                "dynamic dependency edge cap was reached; some dynamic edges were not tracked",
            ));
        }
        if pass_count > 64 {
            limit_diagnostics.push(engine_diagnostic(
                DIAG_STABILIZATION_LIMIT,
                Severity::Warning,
                workbook,
                graph
                    .node(0)
                    .map(|node| (node.sheet_id.clone(), node.sheet_name.clone(), node.address)),
                "evaluation exceeded hard stabilization safety cap",
            ));
            continue_loop = false;
        }

        let mut pass_trace = build_trace(
            trace_cells,
            trace_truncated,
            options,
            &mut graph,
            &iterative_reports,
            pass_count,
            dynamic_change_count,
            stabilization_change_count,
        );
        attach_spill_trace(&mut pass_trace, &anchors);
        let mut pass_diagnostics = base_diagnostics.clone();
        pass_diagnostics.extend(diagnostics);
        pass_diagnostics.extend(limit_diagnostics.iter().cloned());
        pass_diagnostics.sort();
        pass_diagnostics.dedup();
        let current_evaluation = WorkbookEvaluation {
            values: pass_values,
            diagnostics: pass_diagnostics,
            spills: anchors,
            spill_owners: child_owner,
            trace: pass_trace,
            dynamic_edges: graph.dynamic_edges(),
            iterative: iterative_reports,
        };
        if let Some(p) = profile.as_mut() {
            p.data
                .pass_stats
                .push(((p.now)() - pass_start, reused, dyn_changed, spill_activity));
        }
        if !continue_loop {
            if let Some(p) = profile {
                p.data.passes = pass_count;
                p.data.total_ms = (p.now)() - start;
            }
            let indexes = if workbook.calc_settings().iterate() {
                PersistentIndexes::default()
            } else {
                let mut persistent = PersistentIndexes::from_indexes(pass_indexes);
                for (anchor, info) in &current_evaluation.spills {
                    if info.is_spilled() {
                        persistent.invalidate_bounds(&anchor.0, info.bounds);
                    }
                }
                persistent
            };
            return Ok(FullEvaluationOutput {
                evaluation: current_evaluation,
                graph,
                compiled,
                indexes,
            });
        }
        previous.clear();
        // Re-evaluate the dynamic and volatile roots and their complete dependent
        // closure. Unresolved names, host calls and spill changes use normal evaluation.
        if first_result
            && !costs.is_empty()
            && dyn_changed
            && !dynamic_truncated
            && current_evaluation.spills.is_empty()
        {
            let seeds = (0..graph.node_count())
                .filter(|&id| graph.has_unsafe_seed(id))
                // Keep circular groups and their consumers on the normal path.
                // New cycles require a changed dynamic edge. Its source is already a seed.
                .chain(graph.dynamic_nodes())
                .chain(schedule.cycles.iter().flat_map(|cycle| cycle.members.iter().copied()))
                .collect();
            for id in graph.dependent_closure(&seeds) {
                costs[id] = 0;
            }
            if costs.iter().any(|&c| c != 0) {
                previous = current_evaluation.values;
            }
        }
        previous_state = SpillState {
            anchors: current_evaluation.spills.clone(),
            child_values: BTreeMap::new(),
            child_owner: current_evaluation.spill_owners.clone(),
        };
    }
}
