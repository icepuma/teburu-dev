use super::{
    BTreeMap, BTreeSet, CalcNodeId, CellKey, DIAG_DYNAMIC_PASS_LIMIT, DIAG_STABILIZATION_LIMIT,
    Diagnostic, DiagnosticLocation, EvalError, Evaluator, Limits, PersistentIndexes, Profiler,
    RecalcStats, RoundOutput, Severity, SpillState, Value, WorkbookSession, attach_spill_trace,
    bind_state, build_trace, competing_anchors, engine_diagnostic, expand_changed_with_spills,
    filter_diagnostics_at, filter_iterative_reports, learn_references, run_iterative_scc,
    settled_first, stats_from_evaluation,
};

#[derive(Default)]
struct PassCounts {
    total: u32,
    dynamic: u32,
    stabilization: u32,
}

impl WorkbookSession<'_> {
    /// Performs an incremental recalculation in place and returns summary
    /// statistics without cloning the full [`crate::WorkbookEvaluation`].
    ///
    /// Read updated cell values, diagnostics, spills, and traces through
    /// [`Self::evaluation`], [`Self::value`], or [`Self::values`].
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when a resource limit (fuel, array cells,
    /// recursion depth) is exhausted.
    pub fn recalculate_in_place(&mut self) -> Result<RecalcStats, EvalError> {
        if !self.has_calculated {
            let changed_cells = self.pending_edits.len();
            self.run_full_internal(false, changed_cells, None)?;
            self.pending_edits.clear();
            self.pending_formula_change = false;
        } else {
            self.run_incremental(None)?;
        }
        Ok(self.last_stats.clone())
    }

    /// Performs an incremental recalculation in place with explicit per-call
    /// limits/fuel budget, returning summary statistics without cloning the
    /// full [`crate::WorkbookEvaluation`].
    ///
    /// The session's configured limits are restored after the call; on error
    /// the session keeps its dirty pending state for a later retry.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when evaluation exceeds the supplied limits.
    pub fn recalculate_in_place_with_limits(
        &mut self,
        limits: &Limits,
    ) -> Result<RecalcStats, EvalError> {
        let previous = std::mem::replace(&mut self.limits, limits.clone());
        let result = self.recalculate_in_place();
        self.limits = previous;
        result
    }

    pub(super) fn run_incremental(
        &mut self,
        mut profile: Option<&mut Profiler<'_>>,
    ) -> Result<(), EvalError> {
        let start = profile.as_ref().map_or(0., |p| (p.now)());
        if let Some(p) = profile.as_mut() {
            p.data.formulas = self.graph.node_count();
            p.data.dependencies = self.graph.dependency_count;
        }
        let expanded_changed =
            expand_changed_with_spills(&self.pending_edits, &self.evaluation.spills);
        let mut dirty_nodes = self.initial_dirty_nodes(&expanded_changed);
        let initial_dirty_count = dirty_nodes.len();

        let mut current_diagnostics = self.evaluation.diagnostics.clone();
        filter_diagnostics_at(&mut current_diagnostics, &expanded_changed, &self.workbook);
        current_diagnostics.retain(|diagnostic| !is_unplaced(diagnostic));
        let mut limit_diagnostics: Vec<Diagnostic> = Vec::new();
        let mut merged_trace_cells = self.evaluation.trace.cells.clone();
        let mut trace_truncated = self.evaluation.trace.truncated;
        for key in &expanded_changed {
            merged_trace_cells.remove(key);
        }
        let mut merged_iterative = self.evaluation.iterative.clone();
        filter_iterative_reports(&mut merged_iterative, &expanded_changed);

        let mut passes = PassCounts::default();
        let mut evaluated_formula_cells_total: BTreeSet<CellKey> = BTreeSet::new();
        let settings = self.workbook.calc_settings().clone();

        if self.pending_formula_change {
            // A failed calculation is retried without the dropped spill layout.
            self.pending_edits.clone_from(&expanded_changed);
            self.drop_removed_formulas();
            self.indexes.clear();
        } else if settings.iterate() {
            self.indexes.clear();
        } else {
            self.indexes.invalidate_cells(&expanded_changed);
        }
        if let Some(p) = profile.as_mut() {
            p.data.invalidation_ms = (p.now)() - start;
        }
        loop {
            if dirty_nodes.is_empty() {
                break;
            }
            let pass_start = profile.as_ref().map_or(0., |p| (p.now)());
            passes.total = passes.total.saturating_add(1);
            let dirty_keys: BTreeSet<CellKey> = dirty_nodes
                .iter()
                .filter_map(|id| self.graph.node_key(*id))
                .collect();
            let dirty_anchor_keys: BTreeSet<CellKey> = self
                .evaluation
                .spills
                .keys()
                .filter(|anchor| {
                    self.graph.node_id(&anchor.0, anchor.1).is_none()
                        || dirty_keys.contains(*anchor)
                })
                .cloned()
                .collect();
            let mut old_children_of_dirty: BTreeSet<CellKey> = BTreeSet::new();
            for (child, owner) in &self.evaluation.spill_owners {
                if dirty_anchor_keys.contains(owner) {
                    old_children_of_dirty.insert(child.clone());
                }
            }
            let dirty_clear_keys: BTreeSet<CellKey> = dirty_keys
                .union(&old_children_of_dirty)
                .chain(dirty_anchor_keys.iter())
                .cloned()
                .collect();

            let mut seeded_spill = SpillState::default();
            for (anchor, info) in &self.evaluation.spills {
                if !dirty_anchor_keys.contains(anchor) {
                    seeded_spill.anchors.insert(anchor.clone(), info.clone());
                }
            }
            for (child, owner) in &self.evaluation.spill_owners {
                if !dirty_anchor_keys.contains(owner)
                    && let Some(value) = self.evaluation.values.get(child)
                {
                    seeded_spill
                        .child_values
                        .insert(child.clone(), value.clone());
                    seeded_spill
                        .child_owner
                        .insert(child.clone(), owner.clone());
                }
            }
            let reuse_clean = !self.pending_formula_change && !settings.iterate();
            if reuse_clean {
                self.indexes.invalidate_cells(&dirty_clear_keys);
            } else {
                self.indexes.clear();
            }
            let pass_indexes = self
                .indexes
                .take_for_pass(self.limits.max_eval_steps, self.environment.locale());
            let known_owners = self.evaluation.spill_owners.clone();
            let schedule_info = self.graph.shared_schedule_info();
            let schedule = &schedule_info.schedule;
            let graph_snapshot = &self.graph;
            // A dynamic reference can move to a formula that is still pending.
            let moving: BTreeSet<CalcNodeId> = graph_snapshot
                .dynamic_nodes()
                .into_iter()
                .chain(graph_snapshot.fixed_edit_seeds.iter().copied())
                .filter(|id| dirty_nodes.contains(id))
                .collect();
            let sparse_acyclic = moving.is_empty()
                && schedule.cycles.is_empty()
                && dirty_nodes.len().saturating_mul(8) < schedule.groups.len();
            let evaluation_start = profile.as_ref().map_or(0., |p| (p.now)());

            let RoundOutput {
                values: round_values,
                iterative_reports: round_iterative_reports,
                spills: new_spills,
                child_values: new_child_values,
                child_owner: new_child_owner,
                dynamic_refs,
                dynamic_truncated,
                diagnostics: round_diagnostics,
                trace_cells: round_trace_cells,
                trace_truncated: round_trace_truncated,
                evaluated_cells: round_evaluated,
                indexes: next_indexes,
            } = {
                let mut evaluator = Evaluator::new(
                    &self.workbook,
                    &self.registry,
                    self.environment.as_mut(),
                    &self.limits,
                )
                .with_compiled(&self.compiled, self.graph.node_by_cell_map())
                .with_indexes(pass_indexes);
                evaluator.profile = profile.as_mut().map(|p| (p.now, &mut p.data));
                evaluator.set_overlays(self.overlays.clone());
                evaluator.set_spill_enabled(true);
                evaluator.set_spill_budget(self.options.max_spill_cells);
                evaluator.set_tracing(self.options.tracing, self.options.max_trace_entries);
                evaluator.set_max_dynamic_edges(
                    self.options
                        .max_dynamic_edges
                        .saturating_sub(graph_snapshot.clean_edge_count_set(&dirty_nodes)),
                );
                if reuse_clean {
                    evaluator.reuse_clean(&self.evaluation.values, &dirty_clear_keys);
                } else {
                    let mut seed_cache = BTreeMap::new();
                    for (key, value) in &self.evaluation.values {
                        if !dirty_clear_keys.contains(key)
                            && (graph_snapshot.node_id(&key.0, key.1).is_some()
                                || seeded_spill.child_owner.contains_key(key))
                        {
                            seed_cache.insert(key.clone(), value.clone());
                        }
                    }
                    evaluator.seed_cache(seed_cache);
                }
                evaluator.seed_spill_state(seeded_spill);
                evaluator.set_known_spill_owners(known_owners);
                let mut round_values: BTreeMap<CellKey, Value> = BTreeMap::new();
                let mut round_iterative_reports = Vec::new();
                let mut evaluate = || -> Result<(), EvalError> {
                    if sparse_acyclic {
                        let mut eval_node = |node_id: CalcNodeId| -> Result<(), EvalError> {
                            let Some(node) = graph_snapshot.node(node_id) else {
                                return Ok(());
                            };
                            let value =
                                evaluator.evaluate_cell_value(&node.sheet_id, node.address)?;
                            if reuse_clean {
                                evaluator.scheduled_values.insert(node.cell_key(), value);
                            } else {
                                round_values.insert(node.cell_key(), value);
                            }
                            Ok(())
                        };
                        if schedule_info.in_order {
                            for &node_id in &dirty_nodes {
                                eval_node(node_id)?;
                            }
                        } else {
                            let rank = schedule_info.rank();
                            let mut ordered: Vec<CalcNodeId> =
                                dirty_nodes.iter().copied().collect();
                            ordered.sort_unstable_by_key(|&id| rank[id]);
                            for node_id in ordered {
                                eval_node(node_id)?;
                            }
                        }
                        return Ok(());
                    }
                    let mut dirty = vec![false; graph_snapshot.node_count()];
                    for &id in &dirty_nodes {
                        dirty[id] = true;
                    }
                    let mut eval_group =
                        |group: &crate::graph::ScheduleGroup| -> Result<(), EvalError> {
                            let group_dirty = group.nodes.iter().any(|&node| dirty[node]);
                            if !group_dirty {
                                return Ok(());
                            }
                            if group.cyclic && settings.iterate() {
                                let report = run_iterative_scc(
                                    &mut evaluator,
                                    graph_snapshot,
                                    &group.nodes,
                                    &settings,
                                    &mut round_values,
                                )?;
                                round_iterative_reports.push(report);
                            } else {
                                for &node_id in &group.nodes {
                                    if !dirty[node_id] {
                                        continue;
                                    }
                                    let Some(node) = graph_snapshot.node(node_id) else {
                                        continue;
                                    };
                                    let value = evaluator
                                        .evaluate_cell_value(&node.sheet_id, node.address)?;
                                    // Only publish completed acyclic producers to lookup
                                    // and array caches. Recursive reads are not settled.
                                    if reuse_clean && !group.cyclic {
                                        evaluator.scheduled_values.insert(node.cell_key(), value);
                                    } else {
                                        round_values.insert(node.cell_key(), value);
                                    }
                                }
                            }
                            Ok(())
                        };
                    if moving.is_empty() {
                        for group in &schedule.groups {
                            eval_group(group)?;
                        }
                    } else {
                        let (settled, deferred) = settled_first(graph_snapshot, schedule, &moving);
                        for group in settled.into_iter().chain(deferred) {
                            eval_group(group)?;
                        }
                    }
                    Ok(())
                };
                if let Err(error) = evaluate() {
                    let references = evaluator.dynamic_references().clone();
                    drop(evaluator);
                    if matches!(error, EvalError::RecursionLimitExceeded { .. })
                        && passes.dynamic < self.options.max_dynamic_passes
                        && learn_references(&mut self.graph, references)
                    {
                        passes.dynamic += 1;
                        if let Some(p) = profile.as_mut() {
                            p.data
                                .pass_stats
                                .push(((p.now)() - pass_start, 0, true, false));
                        }
                        continue;
                    }
                    return Err(error);
                }
                round_values.append(&mut evaluator.scheduled_values);
                let evaluated_cells = evaluator.evaluated_formula_cells().clone();
                let diagnostics = evaluator.take_all_diagnostics();
                let trace_cells = evaluator.take_trace_cells();
                let trace_truncated = evaluator.trace_truncated();
                let indexes = if reuse_clean {
                    PersistentIndexes::from_indexes(evaluator.take_indexes())
                } else {
                    PersistentIndexes::default()
                };
                RoundOutput {
                    values: round_values,
                    iterative_reports: round_iterative_reports,
                    spills: evaluator.spill_anchors().clone(),
                    child_values: evaluator.spill_child_values().clone(),
                    child_owner: evaluator.spill_child_owner().clone(),
                    dynamic_refs: evaluator.dynamic_references().clone(),
                    dynamic_truncated: evaluator.dynamic_truncated(),
                    diagnostics,
                    trace_cells,
                    trace_truncated,
                    evaluated_cells,
                    indexes,
                }
            };
            self.indexes = next_indexes;

            if let Some(p) = profile.as_mut() {
                p.data.scheduling_ms += evaluation_start - pass_start;
                p.data.evaluation_ms += (p.now)() - evaluation_start;
            }
            evaluated_formula_cells_total.extend(round_evaluated.iter().cloned());

            // Merge values and spills into the session evaluation.
            let old_spills = self.evaluation.spills.clone();
            let old_spill_owners = self.evaluation.spill_owners.clone();
            let old_spill_child_values: BTreeMap<CellKey, Value> = old_spill_owners
                .keys()
                .filter_map(|key| {
                    self.evaluation
                        .values
                        .get(key)
                        .map(|v| (key.clone(), v.clone()))
                })
                .collect();
            for key in &dirty_keys {
                self.evaluation.values.remove(key);
            }
            for key in &old_children_of_dirty {
                self.evaluation.values.remove(key);
            }
            for key in old_spill_owners.keys() {
                self.evaluation.values.remove(key);
            }
            self.evaluation.values.extend(round_values);
            for (key, value) in &new_child_values {
                self.evaluation.values.insert(key.clone(), value.clone());
            }
            if self.pending_formula_change {
                self.evaluation.values.retain(|key, _| {
                    self.graph.node_id(&key.0, key.1).is_some() || new_child_owner.contains_key(key)
                });
            }
            self.evaluation.spills = new_spills.clone();
            self.evaluation.spill_owners = new_child_owner.clone();

            // Diagnostics merge.
            filter_diagnostics_at(&mut current_diagnostics, &dirty_clear_keys, &self.workbook);
            current_diagnostics.extend(round_diagnostics);
            if dynamic_truncated {
                limit_diagnostics.push(engine_diagnostic(
                    DIAG_DYNAMIC_PASS_LIMIT,
                    Severity::Warning,
                    &self.workbook,
                    self.graph
                        .node(0)
                        .map(|node| (node.sheet_id.clone(), node.sheet_name.clone(), node.address)),
                    "dynamic dependency edge cap was reached; some dynamic edges were not tracked",
                ));
            }

            // Update graph with resolved dynamic references and spill layout.
            let dyn_changed = self.graph.update_pass(dynamic_refs, Some(&dirty_keys));
            let _graph_spill_changed = self.graph.update_spill_layout(&new_spills);

            // Trace/iterative merging for this round.
            for key in &dirty_clear_keys {
                merged_trace_cells.remove(key);
            }
            for (key, trace) in round_trace_cells {
                if self.options.max_trace_entries == 0 || !self.options.tracing {
                    break;
                }
                if !self.options.tracing
                    || (merged_trace_cells.len() >= self.options.max_trace_entries
                        && !merged_trace_cells.contains_key(&key))
                {
                    trace_truncated = true;
                    continue;
                }
                merged_trace_cells.insert(key, trace);
            }
            trace_truncated |= round_trace_truncated;
            filter_iterative_reports(&mut merged_iterative, &dirty_clear_keys);
            for report in round_iterative_reports {
                merged_iterative.retain(|existing| existing.members != report.members);
                merged_iterative.push(report);
            }

            // Determine spill cells whose ownership/value changed and therefore
            // require newly invalidated dependents.
            let mut changed_spill_cells: BTreeSet<CellKey> = BTreeSet::new();
            for (anchor, old_info) in &old_spills {
                if new_spills.get(anchor) != Some(old_info) {
                    changed_spill_cells.insert(anchor.clone());
                }
            }
            for anchor in new_spills.keys() {
                if !old_spills.contains_key(anchor) {
                    changed_spill_cells.insert(anchor.clone());
                }
            }
            for (child, owner) in &old_spill_owners {
                if new_child_owner.get(child) != Some(owner)
                    || new_child_values.get(child) != old_spill_child_values.get(child)
                {
                    changed_spill_cells.insert(child.clone());
                }
            }
            for (child, owner) in &new_child_owner {
                if old_spill_owners.get(child) != Some(owner)
                    || new_child_values.get(child) != old_spill_child_values.get(child)
                {
                    changed_spill_cells.insert(child.clone());
                }
            }
            for (child, new_value) in &new_child_values {
                if old_spill_child_values.get(child) != Some(new_value) {
                    changed_spill_cells.insert(child.clone());
                }
            }

            if !changed_spill_cells.is_empty() {
                self.indexes.invalidate_cells(&changed_spill_cells);
            }
            for (anchor, info) in &new_spills {
                if info.is_spilled() {
                    self.indexes.invalidate_bounds(&anchor.0, info.bounds);
                }
            }

            let mut next_dirty_seeds: BTreeSet<CalcNodeId> = BTreeSet::new();
            for cell_key in &changed_spill_cells {
                for dep_key in self.graph.dependents_of_cell(&cell_key.0, cell_key.1) {
                    if let Some(id) = self.graph.node_id(&dep_key.0, dep_key.1) {
                        next_dirty_seeds.insert(id);
                    }
                }
            }
            for key in competing_anchors(
                &old_spills,
                &new_spills,
                &old_spill_owners,
                &new_child_owner,
                &changed_spill_cells,
                &dirty_keys,
            ) {
                next_dirty_seeds.extend(self.graph.node_id(&key.0, key.1));
            }
            // The old order can enter a changed cycle at a different member.
            if dyn_changed {
                let new_schedule = self.graph.shared_schedule();
                for group in &new_schedule.groups {
                    if group.cyclic && group.nodes.iter().any(|node| dirty_nodes.contains(node)) {
                        next_dirty_seeds.extend(group.nodes.iter().copied());
                    }
                }
            }
            let next_dirty = self.graph.dependent_closure(&next_dirty_seeds);

            if dyn_changed {
                passes.dynamic = passes.dynamic.saturating_add(1);
            }
            if !changed_spill_cells.is_empty() {
                passes.stabilization = passes.stabilization.saturating_add(1);
            }

            if let Some(p) = profile.as_mut() {
                p.data.pass_stats.push((
                    (p.now)() - pass_start,
                    p.data.formulas.saturating_sub(round_evaluated.len()),
                    dyn_changed,
                    !changed_spill_cells.is_empty(),
                ));
            }
            if !self.should_continue(
                !next_dirty.is_empty(),
                dyn_changed,
                !changed_spill_cells.is_empty(),
                &passes,
                &mut limit_diagnostics,
            ) {
                break;
            }
            dirty_nodes = next_dirty;
        }

        // Rebuild final trace and iterative state from merged data.
        let mut trace = build_trace(
            merged_trace_cells,
            trace_truncated,
            &self.options,
            &mut self.graph,
            &merged_iterative,
            passes.total.max(1),
            passes.dynamic,
            passes.stabilization,
        );
        attach_spill_trace(&mut trace, &self.evaluation.spills);
        merged_iterative.sort_by(|left, right| left.members.cmp(&right.members));
        self.evaluation.trace = trace;
        self.evaluation.iterative = merged_iterative;
        self.evaluation.dynamic_edges = self.graph.dynamic_edges();
        current_diagnostics.extend(self.compiled.diagnostics.iter().cloned());
        current_diagnostics.extend(limit_diagnostics);
        current_diagnostics.sort();
        current_diagnostics.dedup();
        self.evaluation.diagnostics = current_diagnostics;

        self.pending_edits.clear();
        self.pending_formula_change = false;
        self.has_calculated = true;
        self.epoch = self.epoch.saturating_add(1);

        let stats = stats_from_evaluation(
            false,
            self.revision,
            self.epoch,
            expanded_changed.len(),
            &self.evaluation,
            initial_dirty_count,
            evaluated_formula_cells_total.len(),
        );
        self.last_stats = stats;
        if let Some(p) = profile {
            p.data.passes = passes.total;
            p.data.total_ms = (p.now)() - start;
            p.data.merge_ms = (p.data.total_ms
                - p.data.invalidation_ms
                - p.data.scheduling_ms
                - p.data.evaluation_ms)
                .max(0.);
        }
        Ok(())
    }

    /// Drops results of formulas that an edit replaced or cleared. Their
    /// dependents are already marked, and the passes only visit formulas.
    fn drop_removed_formulas(&mut self) {
        let graph = &self.graph;
        let is_formula = |key: &CellKey| graph.node_id(&key.0, key.1).is_some();
        let evaluation = &mut self.evaluation;
        evaluation.spills.retain(|anchor, _| is_formula(anchor));
        evaluation.spill_owners.retain(|_, owner| is_formula(owner));
        let owners = &evaluation.spill_owners;
        evaluation
            .values
            .retain(|key, _| is_formula(key) || owners.contains_key(key));
    }

    fn initial_dirty_nodes(
        &mut self,
        expanded_changed: &BTreeSet<CellKey>,
    ) -> BTreeSet<CalcNodeId> {
        let formula_changed = self.pending_formula_change;

        // Dirty keys from the old graph before any rebind.
        let mut old_dirty_keys: BTreeSet<CellKey> = BTreeSet::new();
        if formula_changed {
            for key in expanded_changed {
                if self.graph.node_id(&key.0, key.1).is_some() {
                    old_dirty_keys.insert(key.clone());
                }
                old_dirty_keys.extend(self.graph.dependents_of_cell(&key.0, key.1));
            }
            let (compiled, graph) = bind_state(&self.workbook, &self.registry, &self.limits);
            self.compiled = compiled;
            self.bound = super::LazyBound::default();
            self.graph = graph;
            // Preserve clean spill provider edges in the new graph.
            let _ = self.graph.update_spill_layout(&self.evaluation.spills);
        }

        let mut seed_nodes: BTreeSet<CalcNodeId> = BTreeSet::new();
        for key in expanded_changed {
            if let Some(id) = self.graph.node_id(&key.0, key.1) {
                seed_nodes.insert(id);
            }
            for dep_key in self.graph.dependents_of_cell(&key.0, key.1) {
                if let Some(id) = self.graph.node_id(&dep_key.0, dep_key.1) {
                    seed_nodes.insert(id);
                }
            }
        }
        for key in &old_dirty_keys {
            if let Some(id) = self.graph.node_id(&key.0, key.1) {
                seed_nodes.insert(id);
            }
        }
        // Expressions inside names report errors without a cell. Evaluate all
        // users of names again, because the owner of such an error is unknown.
        if self
            .evaluation
            .diagnostics
            .iter()
            .any(|d| is_unplaced(d) && !self.compiled.diagnostics.contains(d))
        {
            seed_nodes.extend(&self.graph.name_nodes);
        }
        let fixed_edit = self.options.fixed_inputs
            && self.registry.builtin_only
            && !formula_changed
            && !expanded_changed.is_empty()
            && self.evaluation.spills.is_empty()
            && !self
                .evaluation
                .diagnostics
                .iter()
                .any(|d| d.code == DIAG_DYNAMIC_PASS_LIMIT);
        if fixed_edit {
            seed_nodes.extend(&self.graph.fixed_edit_seeds);
        } else {
            seed_nodes.extend(self.graph.volatile_nodes());
            if !expanded_changed.is_empty() {
                seed_nodes.extend(self.graph.dynamic_nodes());
                seed_nodes.extend(&self.graph.name_nodes);
            }
        }
        self.graph.dependent_closure(&seed_nodes)
    }
    fn should_continue(
        &self,
        has_dirty_nodes: bool,
        dyn_changed: bool,
        spill_changed: bool,
        passes: &PassCounts,
        limit_diagnostics: &mut Vec<Diagnostic>,
    ) -> bool {
        let mut continue_loop = has_dirty_nodes;
        if continue_loop && dyn_changed && passes.dynamic > self.options.max_dynamic_passes {
            limit_diagnostics.push(engine_diagnostic(
                DIAG_DYNAMIC_PASS_LIMIT,
                Severity::Warning,
                &self.workbook,
                self.graph
                    .node(0)
                    .map(|node| (node.sheet_id.clone(), node.sheet_name.clone(), node.address)),
                format!(
                    "dynamic reference resolution exceeded {} passes",
                    self.options.max_dynamic_passes
                ),
            ));
            continue_loop = false;
        }
        if continue_loop
            && spill_changed
            && passes.stabilization > self.options.max_stabilization_passes
        {
            limit_diagnostics.push(engine_diagnostic(
                DIAG_STABILIZATION_LIMIT,
                Severity::Warning,
                &self.workbook,
                self.graph
                    .node(0)
                    .map(|node| (node.sheet_id.clone(), node.sheet_name.clone(), node.address)),
                format!(
                    "spill/dependency stabilization exceeded {} passes",
                    self.options.max_stabilization_passes
                ),
            ));
            continue_loop = false;
        }
        if passes.total > 64 {
            limit_diagnostics.push(engine_diagnostic(
                DIAG_STABILIZATION_LIMIT,
                Severity::Warning,
                &self.workbook,
                self.graph
                    .node(0)
                    .map(|node| (node.sheet_id.clone(), node.sheet_name.clone(), node.address)),
                "incremental stabilization exceeded hard pass safety cap",
            ));
            continue_loop = false;
        }
        continue_loop
    }
}

fn is_unplaced(diagnostic: &Diagnostic) -> bool {
    matches!(diagnostic.primary, DiagnosticLocation::Sheet { .. })
}
