use super::{
    BindingConstraints, BindingShape, BindingType, RuntimeError, RuntimeSnapshot, SessionExport,
    SessionState, WorkbookRuntime, convert_input_to_cells,
};

impl WorkbookRuntime {
    /// Resets the session to the base workbook: discards inputs, direct cell
    /// overlays, cached results/analysis, active workflow, pending requests,
    /// messages, workflow outputs, and session diagnostics. Returns to
    /// [`SessionState::Ready`] and resets the working revision to
    /// [`Self::base_revision`].
    pub fn reset(&mut self) {
        self.release_calc_session();
        self.inputs.clear();
        self.direct_inputs.clear();
        self.overlays.clear();
        self.evaluation = None;
        self.analysis = None;
        self.computation_overlay = None;
        self.last_recalc_summary = None;
        self.dirty = true;
        self.working_revision = self.base_revision;
        self.recalc_generation = 0;
        self.state = SessionState::Ready;
        self.active_run = None;
        self.pending_inputs.clear();
        self.pending_capabilities.clear();
        self.response_history.clear();
        self.messages.clear();
        self.workflow_outputs.clear();
        self.session_diagnostics.clear();
    }

    /// Captures a what-if checkpoint (inputs, overlays, cached results,
    /// messages, workflow outputs). Does not capture an in-flight workflow
    /// instance; restoring a snapshot cancels any active run.
    #[must_use]
    pub fn snapshot(&self) -> RuntimeSnapshot {
        RuntimeSnapshot {
            inputs: self.inputs.clone(),
            direct_inputs: self.direct_inputs.clone(),
            working_revision: self.working_revision,
            recalc_generation: self.recalc_generation,
            dirty: self.dirty,
            evaluation: self.evaluation.clone(),
            analysis: self.analysis.clone(),
            messages: self.messages.clone(),
            workflow_outputs: self.workflow_outputs.clone(),
            computation_overlay: self.computation_overlay.clone(),
        }
    }

    /// Restores a what-if checkpoint atomically. Any active workflow and
    /// pending requests are cancelled/cleared and the session returns to
    /// `Ready` (or stays waiting-free).
    ///
    /// # Errors
    ///
    /// Validates snapshot inputs before mutating; returns conversion errors for
    /// invalid snapshot data.
    pub fn restore(&mut self, snapshot: RuntimeSnapshot) -> Result<(), RuntimeError> {
        for (name, value) in &snapshot.inputs {
            let binding = self
                .manifest
                .input(name)
                .ok_or_else(|| RuntimeError::UnknownInput { name: name.clone() })?;
            if binding.target.is_workbook_target() {
                let target = self
                    .resolved_inputs
                    .get(name)
                    .ok_or_else(|| RuntimeError::UnknownInput { name: name.clone() })?;
                self.validate_named_input(binding, target, value)?;
            } else {
                self.validate_non_workbook_input(binding, value)?;
            }
        }
        for ((sheet_id, addr), value) in &snapshot.direct_inputs {
            let sheet =
                self.base
                    .workbook()
                    .sheet(sheet_id)
                    .ok_or_else(|| RuntimeError::InvalidState {
                        reason: format!("snapshot references unknown sheet {sheet_id}"),
                    })?;
            if let Some(cell) = sheet.data().get_compact(*addr)
                && cell.formula().is_some()
                && !self.options.allow_direct_formula_overwrite
            {
                return Err(RuntimeError::FormulaProtected {
                    input: String::new(),
                    sheet: sheet.name().as_str().to_owned(),
                    cell: *addr,
                });
            }
            convert_input_to_cells(
                value,
                &BindingType::Any,
                &BindingShape::Scalar,
                &BindingConstraints::default(),
                1,
                1,
                self.date_system(),
                self.options.limits.max_array_cells,
            )
            .map_err(|error| RuntimeError::InvalidCellInput {
                sheet: sheet.name().as_str().to_owned(),
                cell: *addr,
                error,
            })?;
        }
        self.release_calc_session();
        self.inputs = snapshot.inputs;
        self.direct_inputs = snapshot.direct_inputs;
        self.rebuild_overlays()?;
        self.computation_overlay = snapshot.computation_overlay;
        self.working_revision = snapshot.working_revision;
        self.recalc_generation = snapshot.recalc_generation;
        self.dirty = snapshot.dirty;
        self.evaluation = snapshot.evaluation;
        self.analysis = snapshot.analysis;
        self.messages = snapshot.messages;
        self.workflow_outputs = snapshot.workflow_outputs;
        self.active_run = None;
        self.pending_inputs.clear();
        self.pending_capabilities.clear();
        self.response_history.clear();
        self.session_diagnostics.clear();
        self.state = SessionState::Ready;
        Ok(())
    }

    /// Exports a plain session snapshot for reproducibility/wire conversion.
    ///
    /// Requires fresh calculation results for output values.
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::EvaluationStale`] when dirty, or output
    /// conversion/unknown-output errors.
    pub fn export_session(&self) -> Result<SessionExport, RuntimeError> {
        if self.dirty || self.evaluation.is_none() {
            return Err(RuntimeError::EvaluationStale);
        }
        let outputs = self.read_outputs()?;
        Ok(SessionExport {
            state: self.state,
            inputs: self.inputs.clone(),
            outputs,
            pending_inputs: self
                .pending_inputs
                .iter()
                .map(|request| request.id.clone())
                .collect(),
            pending_capabilities: self
                .pending_capabilities
                .iter()
                .map(|request| request.id.clone())
                .collect(),
            messages: self.messages.clone(),
            workflow_outputs: self.workflow_outputs.clone(),
            diagnostics: self.session_diagnostics.clone(),
            base_revision: self.base_revision,
            working_revision: self.working_revision,
            dirty: self.dirty,
        })
    }
}
