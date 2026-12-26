use std::collections::{BTreeMap, BTreeSet};

use teburu_calc::{CalcNodeId, CellKey, Value, scalar_from_calc_value};
use teburu_graph::overlay::{ComputationFlag, ScalarComputationValue};

use super::{
    BaseAnalysisCache, CellLocation, GraphComputationOverlay, Limits, RecalcSummary, Revision,
    RuntimeError, SessionState, Workbook, WorkbookEvaluation, WorkbookGraph, WorkbookRuntime,
    analyze_errors_cached, analyze_errors_without_cell_errors, calc_value_from_scalar_computation,
    collect_cycle_cells, workbook_session_builder,
};

impl WorkbookRuntime {
    fn ensure_calc_session(&mut self) -> Result<(), RuntimeError> {
        if self.calc_session.is_some() {
            return Ok(());
        }
        let environment = self
            .environment
            .take()
            .ok_or_else(|| RuntimeError::InvalidState {
                reason: "runtime calculation environment is unavailable".to_owned(),
            })?;
        let registry = self.registry.clone();
        let limits = self.options.limits.clone();
        let session = workbook_session_builder(self.base.workbook().clone(), registry)
            .with_boxed_environment(environment)
            .with_limits(&limits)
            .build();
        self.calc_session = Some(session);
        Ok(())
    }

    pub(super) fn release_calc_session(&mut self) {
        if let Some(session) = self.calc_session.take() {
            self.environment = Some(session.into_environment());
        }
        self.session_overlays.clear();
    }

    pub(super) fn current_evaluation(&self) -> Option<&WorkbookEvaluation> {
        if let Some(session) = self.calc_session.as_ref()
            && session.epoch() > 0
        {
            return Some(session.evaluation());
        }
        self.evaluation.as_ref()
    }

    fn base_cycle_cells(&self) -> &[CellLocation] {
        self.base_cycle_cells
            .get_or_init(|| collect_cycle_cells(&self.graph, &self.tab_indices))
    }

    /// Returns the latest calculation/provenance overlay, if any recalculation
    /// or restored computation state is available.
    #[must_use]
    pub const fn calculation_overlay(&self) -> Option<&GraphComputationOverlay> {
        self.computation_overlay.as_ref()
    }

    /// Returns the summary of the most recent recalculation call, if any.
    #[must_use]
    pub const fn last_recalc_summary(&self) -> Option<&RecalcSummary> {
        self.last_recalc_summary.as_ref()
    }

    /// Returns the calc-aware property graph (base projection merged with the
    /// latest computation overlay) when available, otherwise the base graph.
    #[must_use]
    pub fn calculation_graph(&self) -> WorkbookGraph {
        match &self.computation_overlay {
            Some(overlay) => self
                .graph
                .apply_computation_overlay(self.base.workbook(), overlay),
            None => self.graph.clone(),
        }
    }

    /// Restores a persisted calculation/provenance state (for example from a
    /// restored bundle without recomputation). When computed values were
    /// persisted and the state is not dirty, output reads are fresh immediately.
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::InvalidState`] when the overlay is structurally
    /// invalid.
    pub fn restore_computation_state(
        &mut self,
        overlay: &GraphComputationOverlay,
    ) -> Result<(), RuntimeError> {
        overlay
            .validate()
            .map_err(|reason| RuntimeError::InvalidState {
                reason: format!("invalid persisted computation state: {reason}"),
            })?;
        let mut normalized = overlay.clone();
        normalized.normalize();
        for (sheet_id, _) in normalized.cells.keys() {
            if self.base.workbook().sheet(sheet_id).is_none() {
                return Err(RuntimeError::InvalidState {
                    reason: format!(
                        "persisted computation cell references unknown sheet {sheet_id}"
                    ),
                });
            }
        }
        for spill in &normalized.spills {
            if self.base.workbook().sheet(&spill.sheet_id).is_none() {
                return Err(RuntimeError::InvalidState {
                    reason: format!(
                        "persisted computation spill references unknown sheet {}",
                        spill.sheet_id
                    ),
                });
            }
        }
        for edge in &normalized.dynamic_edges {
            if self
                .base
                .workbook()
                .sheet(&edge.dependent_sheet_id)
                .is_none()
                || self.base.workbook().sheet(&edge.target_sheet_id).is_none()
            {
                return Err(RuntimeError::InvalidState {
                    reason: "persisted computation dynamic edge references unknown sheet"
                        .to_owned(),
                });
            }
        }
        let persisted = if normalized.computed_values_persisted {
            let evaluation = evaluation_from_overlay(self.base.workbook(), &normalized)?;
            let cycle_cells = self.base_cycle_cells();
            let cache = BaseAnalysisCache {
                base_error_cells: &self.base_error_cells,
                sheet_names: &self.sheet_names,
                tab_indices: &self.tab_indices,
                cycle_cells,
            };
            let (analysis, eval_has_errors) = analyze_errors_cached(
                self.base.workbook(),
                &self.bound,
                &self.graph,
                &self.manifest,
                &self.resolved_outputs,
                &evaluation,
                &self.overlays,
                self.date_system(),
                &cache,
            );
            Some((evaluation, analysis, eval_has_errors))
        } else {
            None
        };

        // All validation succeeded; commit atomically.
        self.release_calc_session();
        let next_revision = Revision::new(
            normalized
                .calculation_revision
                .max(self.base_revision.get()),
        );
        let next_generation = normalized.calculation_epoch;
        let next_dirty = if persisted.is_some() {
            normalized.dirty
        } else {
            true
        };
        self.computation_overlay = Some(normalized);
        self.last_recalc_summary = None;
        if let Some((evaluation, analysis, eval_has_errors)) = persisted {
            self.evaluation = Some(evaluation);
            self.analysis = Some(analysis);
            self.eval_has_errors = eval_has_errors;
            self.eval_has_non_scalar = false;
        } else {
            self.evaluation = None;
            self.analysis = None;
            self.eval_has_errors = false;
            self.eval_has_non_scalar = false;
        }
        self.dirty = next_dirty;
        self.working_revision = next_revision;
        self.recalc_generation = next_generation;
        self.active_run = None;
        self.pending_inputs.clear();
        self.pending_capabilities.clear();
        self.response_history.clear();
        self.session_diagnostics.clear();
        self.state = SessionState::Ready;
        Ok(())
    }

    /// Recalculates with explicit per-call limits/fuel budget.
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::Limit`] for invalid limits or
    /// [`RuntimeError::Eval`] for exhausted evaluation budgets.
    pub fn recalculate_with_limits(
        &mut self,
        limits: &Limits,
    ) -> Result<RecalcSummary, RuntimeError> {
        limits.validate()?;
        self.ensure_calc_session()?;
        // Resets and restores drop the session. After its first calculation,
        // the computation overlay describes the workbook of this session and
        // the warm session owns the live `WorkbookEvaluation` without cloning.
        let warm = self
            .calc_session
            .as_ref()
            .is_some_and(|session| session.epoch() > 0);
        let first = self.current_evaluation().is_none();
        let pre_state = self.prepare_in_place_diff(warm);
        let overlays = self.overlays.clone();
        let recalc_result = {
            let session = self
                .calc_session
                .as_mut()
                .ok_or_else(|| RuntimeError::InvalidState {
                    reason: "calculation session is unavailable".to_owned(),
                })?;
            session.set_overlays(overlays);
            session.recalculate_in_place_with_limits(limits)
        };
        let stats = match recalc_result {
            Ok(stats) => stats,
            Err(error) => {
                // A failed multi-pass incremental recalc can leave Pass-1 spill/
                // dynamic mutations inside the warm session; drop it so the next
                // recalc rebuilds cleanly from `self.base` and `self.overlays`,
                // while preserving the previous evaluation (including untouched
                // trace, iterative reports, and diagnostics) for rollback/reads.
                let untouched_meta = (warm && self.evaluation.is_none())
                    .then(|| {
                        self.calc_session.as_ref().map(|session| {
                            let eval = session.evaluation();
                            (
                                eval.trace.clone(),
                                eval.iterative.clone(),
                                eval.diagnostics.clone(),
                            )
                        })
                    })
                    .flatten();
                self.release_calc_session();
                if warm && self.evaluation.is_none() {
                    self.restore_previous_evaluation_after_error(pre_state, untouched_meta);
                }
                return Err(RuntimeError::Eval(error));
            }
        };

        let previous_eval = self.evaluation.take();
        let previous_overlay = self.computation_overlay.take();
        let next_generation = self.recalc_generation.saturating_add(1);
        let working_revision = self.working_revision.get();
        let date_system = self.date_system();
        let _ = self.base_cycle_cells();

        let (
            analysis,
            eval_has_errors,
            eval_has_non_scalar,
            evaluated,
            error_cells,
            diagnostics,
            mut overlay,
            changed,
        ) = {
            let session = self
                .calc_session
                .as_ref()
                .ok_or_else(|| RuntimeError::InvalidState {
                    reason: "calculation session is unavailable".to_owned(),
                })?;
            let evaluation = session.evaluation();
            let (changes, changed) = compute_recalc_diff(
                &pre_state,
                previous_eval.as_ref(),
                previous_overlay.as_ref(),
                &stats,
                evaluation,
            );
            let eval_has_non_scalar = if !warm || self.eval_has_non_scalar || changes.is_none() {
                evaluation_has_non_scalar(evaluation)
            } else {
                changes
                    .as_deref()
                    .is_some_and(|delta| delta.iter().any(|(_, v)| !is_scalar_calc_value(v)))
            };
            let cycle_cells = self.base_cycle_cells.get().map_or(&[][..], Vec::as_slice);
            let (analysis, eval_has_errors) = if warm
                && !self.eval_has_errors
                && self.base_error_cells.is_empty()
                && let Some(delta) = changes.as_deref()
                && !delta
                    .iter()
                    .any(|(_, value)| matches!(value, Value::Error(_)))
                && !self
                    .overlays
                    .values()
                    .any(|value| matches!(value, Value::Error(_)))
            {
                (
                    analyze_errors_without_cell_errors(
                        self.base.workbook(),
                        &self.manifest,
                        &self.resolved_outputs,
                        evaluation,
                        &self.overlays,
                        date_system,
                        &self.sheet_names,
                        cycle_cells,
                    ),
                    false,
                )
            } else {
                let cache = BaseAnalysisCache {
                    base_error_cells: &self.base_error_cells,
                    sheet_names: &self.sheet_names,
                    tab_indices: &self.tab_indices,
                    cycle_cells,
                };
                analyze_errors_cached(
                    self.base.workbook(),
                    &self.bound,
                    &self.graph,
                    &self.manifest,
                    &self.resolved_outputs,
                    evaluation,
                    &self.overlays,
                    date_system,
                    &cache,
                )
            };
            let evaluated = evaluation.len();
            let error_cells = analysis.error_cells.len();
            let diagnostics = evaluation.diagnostics.clone();
            let updated = previous_overlay
                .filter(|_| warm)
                .and_then(|overlay| update_values(overlay, evaluation, &changes?));
            let overlay = updated.unwrap_or_else(|| {
                teburu_calc::computation_overlay_from_evaluation(
                    self.base.workbook(),
                    &self.bound,
                    evaluation,
                    working_revision,
                    next_generation,
                    false,
                    true,
                )
            });
            (
                analysis,
                eval_has_errors,
                eval_has_non_scalar,
                evaluated,
                error_cells,
                diagnostics,
                overlay,
                changed,
            )
        };

        overlay.calculation_revision = working_revision;
        overlay.calculation_epoch = next_generation;
        self.analysis = Some(analysis);
        self.eval_has_errors = eval_has_errors;
        self.eval_has_non_scalar = eval_has_non_scalar;
        self.dirty = false;
        self.recalc_generation = next_generation;
        self.computation_overlay = Some(overlay);
        self.session_overlays.clone_from(&self.overlays);
        let summary = RecalcSummary {
            evaluated,
            evaluated_this_pass: stats.evaluated_cells,
            dirty_cells: stats.dirty_cells,
            changed,
            spill_count: stats.spill_count,
            error_cells,
            diagnostics,
            generation: self.recalc_generation,
            epoch: stats.epoch.max(self.recalc_generation),
            full: stats.full || first,
            fresh: true,
            working_revision: self.working_revision,
        };
        self.last_recalc_summary = Some(summary.clone());
        Ok(summary)
    }

    fn prepare_in_place_diff(&self, warm: bool) -> PreRecalcDiff {
        if !warm {
            return PreRecalcDiff::Cold;
        }
        let Some(session) = self.calc_session.as_ref() else {
            return PreRecalcDiff::Cold;
        };
        let overlay_usable = self
            .computation_overlay
            .as_ref()
            .is_some_and(|overlay| overlay.computed_values_persisted);
        if self.eval_has_non_scalar || !overlay_usable {
            return PreRecalcDiff::FullFallback(session.evaluation().clone());
        }
        let workbook = self.base.workbook();
        let can_sparse = session.spills().is_empty()
            && session.dynamic_edges().is_empty()
            && session.graph().dynamic_nodes().is_empty()
            && workbook.defined_names().is_empty()
            && !workbook.calc_settings().iterate();
        if !can_sparse {
            return PreRecalcDiff::Overlay;
        }
        let graph = session.graph();
        let mut seeds: BTreeSet<CalcNodeId> = BTreeSet::new();
        for key in self.session_overlays.keys().chain(self.overlays.keys()) {
            if self.session_overlays.get(key) != self.overlays.get(key) {
                if let Some(id) = graph.node_id(&key.0, key.1) {
                    seeds.insert(id);
                }
                for dep_key in graph.dependents_of_cell(&key.0, key.1) {
                    if let Some(id) = graph.node_id(&dep_key.0, dep_key.1) {
                        seeds.insert(id);
                    }
                }
            }
        }
        seeds.extend(graph.volatile_nodes());
        let candidate_nodes = graph.dependent_closure(&seeds);
        let prev_value_count = session.evaluation().values.len();
        if candidate_nodes.len().saturating_mul(4) >= prev_value_count {
            return PreRecalcDiff::Overlay;
        }
        let mut prev_candidates = Vec::with_capacity(candidate_nodes.len());
        for &node_id in &candidate_nodes {
            if let Some(key) = graph.node_key(node_id) {
                let prev_val = session.evaluation().values.get(&key).cloned();
                prev_candidates.push((key, prev_val));
            }
        }
        PreRecalcDiff::Sparse {
            prev_value_count,
            candidate_count: candidate_nodes.len(),
            prev_candidates,
        }
    }

    fn restore_previous_evaluation_after_error(
        &mut self,
        pre_state: PreRecalcDiff,
        untouched_meta: Option<(
            teburu_calc::EvaluationTrace,
            Vec<teburu_calc::IterativeReport>,
            Vec<teburu_core::diagnostic::Diagnostic>,
        )>,
    ) {
        if let PreRecalcDiff::FullFallback(previous) = pre_state {
            self.evaluation = Some(previous);
            return;
        }
        if let Some(overlay) = self.computation_overlay.as_ref()
            && overlay.computed_values_persisted
            && let Ok(mut restored) = evaluation_from_overlay(self.base.workbook(), overlay)
        {
            if let Some((trace, iterative, diagnostics)) = untouched_meta {
                restored.trace = trace;
                restored.iterative = iterative;
                restored.diagnostics = diagnostics;
            } else if let Some(summary) = self.last_recalc_summary.as_ref() {
                restored.diagnostics.clone_from(&summary.diagnostics);
            }
            self.evaluation = Some(restored);
        }
    }
}

enum PreRecalcDiff {
    Cold,
    Sparse {
        prev_value_count: usize,
        candidate_count: usize,
        prev_candidates: Vec<(CellKey, Option<Value>)>,
    },
    Overlay,
    FullFallback(WorkbookEvaluation),
}

pub(super) fn is_scalar_calc_value(value: &Value) -> bool {
    matches!(
        value,
        Value::Empty | Value::Number(_) | Value::Text(_) | Value::Bool(_) | Value::Error(_)
    )
}

pub(super) fn evaluation_has_non_scalar(evaluation: &WorkbookEvaluation) -> bool {
    evaluation
        .values
        .values()
        .any(|value| !is_scalar_calc_value(value))
}

fn scalar_matches_calc_value(old: &ScalarComputationValue, new: &Value) -> bool {
    match (old, new) {
        (ScalarComputationValue::Empty, Value::Empty) => true,
        (ScalarComputationValue::Number(a), Value::Number(b)) => a == b,
        (ScalarComputationValue::Text(a), Value::Text(b)) => a == b,
        (ScalarComputationValue::Bool(a), Value::Bool(b)) => a == b,
        (ScalarComputationValue::Error(a), Value::Error(b)) => a == b,
        _ => false,
    }
}

fn compute_recalc_diff<'a>(
    pre_state: &PreRecalcDiff,
    previous_eval: Option<&WorkbookEvaluation>,
    previous_overlay: Option<&GraphComputationOverlay>,
    stats: &teburu_calc::RecalcStats,
    evaluation: &'a WorkbookEvaluation,
) -> (Option<Vec<(&'a CellKey, &'a Value)>>, usize) {
    match pre_state {
        PreRecalcDiff::Cold => {
            let previous = previous_eval.map(|prev| &prev.values);
            let changes = previous.and_then(|values| changed_values(values, &evaluation.values));
            let changed = match (&changes, previous) {
                (Some(changes), _) => changes.len(),
                (None, Some(previous)) => count_changes(previous, &evaluation.values),
                (None, None) => evaluation.values.len(),
            };
            (changes, changed)
        }
        PreRecalcDiff::FullFallback(previous) => {
            let changes = changed_values(&previous.values, &evaluation.values);
            let changed = match &changes {
                Some(changes) => changes.len(),
                None => count_changes(&previous.values, &evaluation.values),
            };
            (changes, changed)
        }
        PreRecalcDiff::Sparse {
            prev_value_count,
            candidate_count,
            prev_candidates,
        } => {
            let mut sparse_valid = !stats.full
                && stats.stabilization_passes == 0
                && stats.dynamic_passes == 0
                && stats.dirty_cells <= *candidate_count
                && stats.evaluated_cells <= *candidate_count
                && evaluation.spills.is_empty()
                && evaluation.dynamic_edges.is_empty()
                && evaluation.values.len() == *prev_value_count;
            if sparse_valid {
                let mut changes = Vec::new();
                for (key, old_val) in prev_candidates {
                    if let Some((eval_key, new_val)) = evaluation.values.get_key_value(key) {
                        if old_val.as_ref() != Some(new_val) {
                            changes.push((eval_key, new_val));
                        }
                    } else if old_val.is_some() {
                        sparse_valid = false;
                        break;
                    }
                }
                if sparse_valid {
                    let count = changes.len();
                    return (Some(changes), count);
                }
            }
            diff_against_overlay(previous_overlay, evaluation)
        }
        PreRecalcDiff::Overlay => diff_against_overlay(previous_overlay, evaluation),
    }
}

fn diff_against_overlay<'a>(
    previous_overlay: Option<&GraphComputationOverlay>,
    evaluation: &'a WorkbookEvaluation,
) -> (Option<Vec<(&'a CellKey, &'a Value)>>, usize) {
    let Some(overlay) = previous_overlay.filter(|overlay| overlay.computed_values_persisted) else {
        return (None, evaluation.values.len());
    };
    if overlay.spills.is_empty()
        && overlay.dynamic_edges.is_empty()
        && evaluation.spills.is_empty()
        && evaluation.dynamic_edges.is_empty()
        && let Some(changes) = changed_values_from_overlay(overlay, &evaluation.values)
    {
        let count = changes.len();
        return (Some(changes), count);
    }
    (
        None,
        count_changes_from_overlay(overlay, &evaluation.values),
    )
}

fn evaluation_from_overlay(
    workbook: &Workbook,
    overlay: &GraphComputationOverlay,
) -> Result<WorkbookEvaluation, RuntimeError> {
    let mut evaluation = WorkbookEvaluation::default();
    for ((sheet_id, addr), state) in &overlay.cells {
        if state.computed
            && let Some(value) = &state.computed_value
        {
            evaluation.values.insert(
                (sheet_id.clone(), *addr),
                calc_value_from_scalar_computation(value),
            );
        }
    }
    for spill in &overlay.spills {
        let status = match spill.status.as_str() {
            "spilled" => teburu_calc::SpillStatus::Spilled,
            "obstructed" => teburu_calc::SpillStatus::Obstructed,
            "limit_exceeded" => teburu_calc::SpillStatus::LimitExceeded,
            other => {
                return Err(RuntimeError::InvalidState {
                    reason: format!("unknown spill status {other:?} in computation state"),
                });
            }
        };
        let sheet_name = workbook.sheet(&spill.sheet_id).map_or_else(
            || spill.sheet_name.clone(),
            |sheet| sheet.name().as_str().to_owned(),
        );
        let anchor = (spill.sheet_id.clone(), spill.anchor);
        evaluation.spills.insert(
            anchor.clone(),
            teburu_calc::SpillInfo {
                sheet_id: spill.sheet_id.clone(),
                sheet_name,
                anchor: spill.anchor,
                bounds: spill.bounds,
                rows: spill.rows,
                cols: spill.cols,
                status,
                obstructed_by: spill.obstructed_by,
            },
        );
        for child in &spill.children {
            let child_key = (spill.sheet_id.clone(), child.address);
            evaluation
                .spill_owners
                .insert(child_key.clone(), anchor.clone());
            if let Some(value) = &child.value {
                evaluation
                    .values
                    .entry(child_key)
                    .or_insert_with(|| calc_value_from_scalar_computation(value));
            }
        }
    }
    for ((sheet_id, addr), state) in &overlay.cells {
        if let Some(owner) = &state.spill_owner {
            evaluation
                .spill_owners
                .entry((sheet_id.clone(), *addr))
                .or_insert_with(|| owner.clone());
        }
    }
    evaluation.dynamic_edges = overlay
        .dynamic_edges
        .iter()
        .map(|edge| teburu_calc::DynamicEdge {
            dependent: (edge.dependent_sheet_id.clone(), edge.dependent_address),
            function: edge.function.clone(),
            sheet_id: edge.target_sheet_id.clone(),
            sheet_name: edge.target_sheet_name.clone(),
            bounds: edge.bounds,
        })
        .collect();
    evaluation.dynamic_edges.sort();
    evaluation.dynamic_edges.dedup();
    Ok(evaluation)
}

fn changed_values_from_overlay<'a>(
    overlay: &GraphComputationOverlay,
    current: &'a BTreeMap<CellKey, Value>,
) -> Option<Vec<(&'a CellKey, &'a Value)>> {
    let mut changes = Vec::new();
    let mut overlay_iter = overlay.cells.iter().filter(|(_, state)| state.computed);
    let mut current_iter = current.iter();
    loop {
        match (overlay_iter.next(), current_iter.next()) {
            (None, None) => return Some(changes),
            (Some((old_key, state)), Some((key, value))) => {
                if old_key != key {
                    return None;
                }
                let old_scalar = state.computed_value.as_ref()?;
                if !scalar_matches_calc_value(old_scalar, value) {
                    changes.push((key, value));
                }
            }
            _ => return None,
        }
    }
}

fn count_changes_from_overlay(
    overlay: &GraphComputationOverlay,
    current: &BTreeMap<CellKey, Value>,
) -> usize {
    let mut spill_children: BTreeMap<CellKey, &ScalarComputationValue> = BTreeMap::new();
    for spill in &overlay.spills {
        for child in &spill.children {
            if let Some(value) = &child.value {
                spill_children.insert((spill.sheet_id.clone(), child.address), value);
            }
        }
    }
    let old_value_for = |key: &CellKey| -> Option<&ScalarComputationValue> {
        overlay
            .cells
            .get(key)
            .filter(|state| state.computed)
            .and_then(|state| state.computed_value.as_ref())
            .or_else(|| spill_children.get(key).copied())
    };
    let changed = current
        .iter()
        .filter(|(key, value)| {
            old_value_for(key).is_none_or(|old| !scalar_matches_calc_value(old, value))
        })
        .count();
    let mut removed = overlay
        .cells
        .iter()
        .filter(|(key, state)| state.computed && !current.contains_key(*key))
        .count();
    for key in spill_children.keys() {
        let already_counted = overlay.cells.get(key).is_some_and(|state| state.computed);
        if !already_counted && !current.contains_key(key) {
            removed = removed.saturating_add(1);
        }
    }
    changed.saturating_add(removed)
}

impl WorkbookRuntime {
    /// Recalculates all formulas with the runtime limits and a fresh fuel
    /// budget.
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::Eval`] when the engine exhausts fuel/array/
    /// recursion limits; previous dirty/evaluation state is preserved.
    pub fn recalculate(&mut self) -> Result<RecalcSummary, RuntimeError> {
        let limits = self.options.limits.clone();
        self.recalculate_with_limits(&limits)
    }
}

/// Returns the changed values, or `None` when the computed cells differ.
fn changed_values<'a>(
    previous: &BTreeMap<CellKey, Value>,
    current: &'a BTreeMap<CellKey, Value>,
) -> Option<Vec<(&'a CellKey, &'a Value)>> {
    if previous.len() != current.len() {
        return None;
    }
    let mut changes = Vec::new();
    for ((old_key, old), (key, value)) in previous.iter().zip(current) {
        if old_key != key {
            return None;
        }
        if old != value {
            changes.push((key, value));
        }
    }
    Some(changes)
}

/// Counts the cells whose value was added, changed or removed.
fn count_changes(previous: &BTreeMap<CellKey, Value>, current: &BTreeMap<CellKey, Value>) -> usize {
    let changed = current
        .iter()
        .filter(|(key, value)| previous.get(*key) != Some(*value))
        .count();
    let removed = previous
        .keys()
        .filter(|key| !current.contains_key(*key))
        .count();
    changed.saturating_add(removed)
}

/// Applies `changes` to the overlay of the previous recalculation.
///
/// Inputs change neither formulas nor their static dependencies. Returns
/// `None` when spills or dynamic references need a complete overlay.
fn update_values(
    mut overlay: GraphComputationOverlay,
    evaluation: &WorkbookEvaluation,
    changes: &[(&CellKey, &Value)],
) -> Option<GraphComputationOverlay> {
    if !overlay.spills.is_empty()
        || !overlay.dynamic_edges.is_empty()
        || !evaluation.spills.is_empty()
        || !evaluation.dynamic_edges.is_empty()
    {
        return None;
    }
    for &(key, value) in changes {
        let state = overlay.cells.get_mut(key)?;
        let scalar = scalar_from_calc_value(value);
        if scalar.is_error() {
            state.flags.insert(ComputationFlag::Error);
        } else {
            state.flags.remove(&ComputationFlag::Error);
        }
        state.computed_value = Some(scalar);
    }
    Some(overlay)
}
