use std::collections::BTreeMap;

use teburu_calc::{CellKey, Value, scalar_from_calc_value};
use teburu_graph::overlay::ComputationFlag;

use super::{
    BaseAnalysisCache, CellLocation, GraphComputationOverlay, Limits, RecalcSummary, Revision,
    RuntimeError, SessionState, WorkbookEvaluation, WorkbookGraph, WorkbookRuntime,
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
            let mut evaluation = WorkbookEvaluation::default();
            for ((sheet_id, addr), state) in &normalized.cells {
                if state.computed
                    && let Some(value) = &state.computed_value
                {
                    evaluation.values.insert(
                        (sheet_id.clone(), *addr),
                        calc_value_from_scalar_computation(value),
                    );
                }
            }
            for spill in &normalized.spills {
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
                let sheet_name = self.base.workbook().sheet(&spill.sheet_id).map_or_else(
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
            for ((sheet_id, addr), state) in &normalized.cells {
                if let Some(owner) = &state.spill_owner {
                    evaluation
                        .spill_owners
                        .entry((sheet_id.clone(), *addr))
                        .or_insert_with(|| owner.clone());
                }
            }
            evaluation.dynamic_edges = normalized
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
        } else {
            self.evaluation = None;
            self.analysis = None;
            self.eval_has_errors = false;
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
        // the computation overlay describes the workbook of this session.
        let warm = self
            .calc_session
            .as_ref()
            .is_some_and(|session| session.epoch() > 0);
        let overlays = self.overlays.clone();
        let recalc_result = {
            let session = self
                .calc_session
                .as_mut()
                .ok_or_else(|| RuntimeError::InvalidState {
                    reason: "calculation session is unavailable".to_owned(),
                })?;
            session.set_overlays(overlays);
            session.recalculate_with_limits(limits)
        };
        let result = match recalc_result {
            Ok(result) => result,
            Err(error) => {
                // A failed multi-pass incremental recalc can leave Pass-1 spill/
                // dynamic mutations inside the warm session; drop it so the next
                // recalc rebuilds cleanly from `self.base` and `self.overlays`.
                self.release_calc_session();
                return Err(RuntimeError::Eval(error));
            }
        };
        let stats = result.stats();
        let evaluation = result.evaluation;
        let first = self.evaluation.is_none();
        let previous = self.evaluation.as_ref().map(|previous| &previous.values);
        let changes = previous.and_then(|values| changed_values(values, &evaluation.values));
        let changed = match (&changes, previous) {
            (Some(changes), _) => changes.len(),
            (None, Some(previous)) => count_changes(previous, &evaluation.values),
            (None, None) => evaluation.values.len(),
        };
        let cycle_cells = self.base_cycle_cells();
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
                    &evaluation,
                    &self.overlays,
                    self.date_system(),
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
                &evaluation,
                &self.overlays,
                self.date_system(),
                &cache,
            )
        };
        let evaluated = evaluation.len();
        let error_cells = analysis.error_cells.len();
        let diagnostics = evaluation.diagnostics.clone();
        self.analysis = Some(analysis);
        self.eval_has_errors = eval_has_errors;
        self.dirty = false;
        self.recalc_generation = self.recalc_generation.saturating_add(1);
        let updated = self
            .computation_overlay
            .take()
            .filter(|_| warm)
            .and_then(|overlay| update_values(overlay, &evaluation, &changes?));
        let mut overlay = updated.unwrap_or_else(|| {
            teburu_calc::computation_overlay_from_evaluation(
                self.base.workbook(),
                &self.bound,
                &evaluation,
                self.working_revision.get(),
                self.recalc_generation,
                false,
                true,
            )
        });
        overlay.calculation_revision = self.working_revision.get();
        overlay.calculation_epoch = self.recalc_generation;
        self.computation_overlay = Some(overlay);
        self.evaluation = Some(evaluation);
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
