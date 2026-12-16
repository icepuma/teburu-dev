use super::{
    GraphComputationOverlay, Limits, RecalcSummary, Revision, RuntimeError, SessionState,
    WorkbookEvaluation, WorkbookGraph, WorkbookRuntime, analyze_errors,
    calc_value_from_scalar_computation, workbook_session_builder,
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
        let session = workbook_session_builder(self.base.workbook().clone())
            .with_registry(&registry)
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
        self.release_calc_session();
        self.computation_overlay = Some(normalized.clone());
        if !normalized.computed_values_persisted {
            self.evaluation = None;
            self.analysis = None;
            self.dirty = true;
            self.working_revision = Revision::new(
                normalized
                    .calculation_revision
                    .max(self.base_revision.get()),
            );
            self.recalc_generation = normalized.calculation_epoch;
            return Ok(());
        }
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
        let analysis = analyze_errors(
            self.base.workbook(),
            &self.bound,
            &self.graph,
            &self.manifest,
            &self.resolved_outputs,
            &evaluation,
            &self.overlays,
            self.date_system(),
        );
        self.evaluation = Some(evaluation);
        self.analysis = Some(analysis);
        self.dirty = normalized.dirty;
        self.working_revision = Revision::new(
            normalized
                .calculation_revision
                .max(self.base_revision.get()),
        );
        self.recalc_generation = normalized.calculation_epoch;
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
        let previous_values = self
            .evaluation
            .as_ref()
            .map(|evaluation| evaluation.values.clone());
        self.ensure_calc_session()?;
        let overlays = self.overlays.clone();
        let result = {
            let session = self
                .calc_session
                .as_mut()
                .ok_or_else(|| RuntimeError::InvalidState {
                    reason: "calculation session is unavailable".to_owned(),
                })?;
            session.set_overlays(overlays);
            session.recalculate_with_limits(limits)
        }
        .map_err(RuntimeError::Eval)?;
        let evaluation = result.evaluation.clone();
        let stats = result.stats();
        let changed = match &previous_values {
            Some(previous) => {
                let changed_keys = evaluation
                    .values
                    .iter()
                    .filter(|(key, value)| previous.get(*key) != Some(*value))
                    .count();
                let removed = previous
                    .keys()
                    .filter(|key| !evaluation.values.contains_key(*key))
                    .count();
                changed_keys.saturating_add(removed)
            }
            None => evaluation.values.len(),
        };
        let analysis = analyze_errors(
            self.base.workbook(),
            &self.bound,
            &self.graph,
            &self.manifest,
            &self.resolved_outputs,
            &evaluation,
            &self.overlays,
            self.date_system(),
        );
        let evaluated = evaluation.len();
        let error_cells = analysis.error_cells.len();
        let diagnostics = evaluation.diagnostics.clone();
        self.evaluation = Some(evaluation.clone());
        self.analysis = Some(analysis);
        self.dirty = false;
        self.recalc_generation = self.recalc_generation.saturating_add(1);
        let overlay = teburu_calc::computation_overlay_from_evaluation(
            self.base.workbook(),
            &self.bound,
            &evaluation,
            self.working_revision.get(),
            self.recalc_generation,
            false,
            true,
        );
        self.computation_overlay = Some(overlay);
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
            full: stats.full || previous_values.is_none(),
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
