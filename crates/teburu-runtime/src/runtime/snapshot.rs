use super::calculation::evaluation_has_non_scalar;
use super::{RuntimeError, RuntimeSnapshot, SessionExport, SessionState, WorkbookRuntime};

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
        self.eval_has_errors = false;
        self.eval_has_non_scalar = false;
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
            evaluation: self.current_evaluation().cloned(),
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
        self.validate_direct_inputs(
            self.base.workbook(),
            &snapshot.direct_inputs,
            "snapshot references unknown sheet",
        )?;
        if let Some(overlay) = &snapshot.computation_overlay {
            overlay
                .validate()
                .map_err(|reason| RuntimeError::InvalidState {
                    reason: format!("invalid snapshot computation overlay: {reason}"),
                })?;
        }
        let overlays = self.build_overlays(
            self.base.workbook(),
            &self.resolved_inputs,
            &snapshot.inputs,
            &snapshot.direct_inputs,
        )?;
        self.release_calc_session();
        self.inputs = snapshot.inputs;
        self.direct_inputs = snapshot.direct_inputs;
        self.overlays = overlays;
        self.computation_overlay = snapshot.computation_overlay;
        self.last_recalc_summary = None;
        self.working_revision = snapshot.working_revision;
        self.recalc_generation = snapshot.recalc_generation;
        self.dirty = snapshot.dirty;
        self.evaluation = snapshot.evaluation;
        self.analysis = snapshot.analysis;
        self.eval_has_errors = self.evaluation.as_ref().is_some_and(|evaluation| {
            evaluation
                .values
                .values()
                .any(|value| matches!(value, teburu_calc::Value::Error(_)))
        });
        self.eval_has_non_scalar = self
            .evaluation
            .as_ref()
            .is_some_and(evaluation_has_non_scalar);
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
        if self.dirty || self.current_evaluation().is_none() {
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
