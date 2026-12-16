use super::{
    BTreeMap, DeferAllHost, Diagnostic, EventLimits, ExecutionLimits, FormDefinition, Interpreter,
    Program, RtRuntimeError, RunOutcome, RuntimeSessionState, RuntimeWorkbookHost,
    SessionStateSnapshot, VbaAttachOptions, VbaRuntimeBridge, VbaSession, VbaSessionState,
    WorkbookDocument, WorkbookRuntime,
};

impl VbaRuntimeBridge {
    /// Returns the current VBA session lifecycle state.
    #[must_use]
    pub fn session_state(&self) -> Option<VbaSessionState> {
        self.shared.borrow().session.as_ref().map(VbaSession::state)
    }

    /// Exports the serializable observable VBA session state snapshot.
    #[must_use]
    pub fn session_state_snapshot(&self) -> Option<SessionStateSnapshot> {
        self.shared
            .borrow()
            .session
            .as_ref()
            .map(VbaSession::export_state)
    }

    /// Restores a serialized VBA session snapshot into a freshly attached
    /// bridge and activates the runtime session at the restored state.
    ///
    /// The `runtime` must be a fresh session with the same committed base
    /// document/manifest/inputs as the session when the snapshot was taken.
    /// Waiting snapshots resume through the normal runtime response APIs with
    /// identical final results/fuel/effects; completed/failed snapshots are
    /// surfaced without re-executing the task.
    ///
    /// # Errors
    ///
    /// Returns runtime state errors or [`RtRuntimeError::InvalidState`] for
    /// invalid snapshots.
    pub fn restore_session_snapshot(
        &mut self,
        runtime: &mut WorkbookRuntime,
        snapshot: SessionStateSnapshot,
    ) -> Result<RunOutcome, RtRuntimeError> {
        if runtime.session_state().is_waiting() {
            return Err(RtRuntimeError::RunActive {
                state: runtime.session_state().as_str(),
            });
        }
        let document = runtime.base_document().clone();
        let overlays = overlay_map(runtime);
        let cached_values = evaluated_map(runtime);
        let state = snapshot.state;
        {
            let mut shared = self.shared.borrow_mut();
            let Some(old_session) = shared.session.take() else {
                return Err(RtRuntimeError::InvalidState {
                    reason: "VBA session is not initialized".to_string(),
                });
            };
            let mut interpreter = old_session.into_interpreter();
            interpreter
                .object_model_mut()
                .host_mut()
                .reload_document(document.clone())
                .map_err(|error| RtRuntimeError::InvalidState {
                    reason: format!("failed to reload VBA host document: {error}"),
                })?;
            set_host_overlays(&mut interpreter, &overlays)?;
            set_host_cached_values(&mut interpreter, &cached_values);
            let restored = VbaSession::from_state(interpreter, snapshot).map_err(|error| {
                RtRuntimeError::InvalidState {
                    reason: error.to_string(),
                }
            })?;
            shared.last_report = Some(restored.report().clone());
            shared.session = Some(restored);
            shared.task = None;
            shared.pre_run_document = None;
            shared.pending_commit_document = None;
            shared.pending_rollback = false;
            shared.restored_start = false;
        }
        if state == VbaSessionState::Ready {
            return Ok(RunOutcome {
                state: RuntimeSessionState::Ready,
                pending_inputs: Vec::new(),
                pending_capabilities: Vec::new(),
                messages: Vec::new(),
                outputs: BTreeMap::new(),
                diagnostics: Vec::new(),
            });
        }
        {
            let mut shared = self.shared.borrow_mut();
            shared.restored_start = true;
        }
        let outcome = runtime
            .run_workflow(&self.workflow_name)
            .inspect_err(|_error| {
                self.abort_host(runtime);
            })?;
        self.sync_after_runtime_call(runtime, &outcome)?;
        Ok(outcome)
    }

    /// Applies execution/event limits and max-resume settings decoded from a
    /// snapshot before restoring its state.
    pub fn configure_from_snapshot(
        &mut self,
        limits: ExecutionLimits,
        event_limits: EventLimits,
        max_resumes: usize,
    ) {
        let mut shared = self.shared.borrow_mut();
        shared.options.execution_limits = limits.clone();
        shared.options.event_limits = event_limits.clone();
        if let Some(session) = shared.session.as_mut() {
            session.interpreter_mut().set_limits(limits);
            session.interpreter_mut().set_event_limits(event_limits);
            session.set_max_resumes(max_resumes);
        }
    }

    /// Returns the transaction pre-run document snapshot, if a run is active.
    #[must_use]
    pub fn pre_run_document(&self) -> Option<WorkbookDocument> {
        self.shared.borrow().pre_run_document.clone()
    }

    /// Returns the execution limits currently configured on the interpreter.
    #[must_use]
    pub fn execution_limits(&self) -> Option<ExecutionLimits> {
        let shared = self.shared.borrow();
        shared
            .session
            .as_ref()
            .map(|session| session.interpreter().limits().clone())
    }

    /// Returns the configured event limits.
    #[must_use]
    pub fn event_limits(&self) -> EventLimits {
        self.shared.borrow().options.event_limits.clone()
    }

    /// Returns the deterministic host configuration.
    #[must_use]
    pub fn host_config(&self) -> DeferAllHost {
        self.shared.borrow().options.host.clone()
    }

    /// Returns the active maximum resume count.
    #[must_use]
    pub fn max_resumes(&self) -> usize {
        self.shared
            .borrow()
            .session
            .as_ref()
            .map_or(0, VbaSession::max_resumes)
    }

    pub(super) fn reload_host_from_runtime(&self, runtime: &WorkbookRuntime) {
        let document = runtime.base_document().clone();
        let overlays = overlay_map(runtime);
        let cached_values = evaluated_map(runtime);
        if let Some(session) = self.shared.borrow_mut().session.as_mut() {
            let _ = reload_host(session, &document, &overlays, &cached_values);
        }
    }

    pub(super) fn abort_host(&mut self, runtime: &WorkbookRuntime) {
        self.reload_host_from_runtime(runtime);
        let mut shared = self.shared.borrow_mut();
        shared.task = None;
        shared.pending_commit_document = None;
        shared.pending_rollback = false;
        shared.restored_start = false;
        shared.pre_run_document = None;
    }
}

pub(super) fn build_interpreter(
    program: &Program,
    forms: &[FormDefinition],
    document: &WorkbookDocument,
    options: &VbaAttachOptions,
) -> Interpreter {
    let mut interpreter = Interpreter::with_host(
        program.clone(),
        options.execution_limits.clone(),
        Box::new(options.host.clone()),
    );
    interpreter.set_workbook_host(Box::new(RuntimeWorkbookHost::new(document.clone())));
    if options.enable_default_factories {
        interpreter.enable_default_object_factories();
    }
    if !forms.is_empty() {
        interpreter.set_forms(forms.to_vec());
    }
    interpreter.set_event_limits(options.event_limits.clone());
    interpreter
        .object_model_mut()
        .set_events_enabled(options.enable_events);
    interpreter
}

pub(super) fn overlay_map(
    runtime: &WorkbookRuntime,
) -> BTreeMap<(teburu_core::SheetId, teburu_core::CellAddr), teburu_calc::Value> {
    runtime
        .overlay_cells()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

pub(super) fn evaluated_map(
    runtime: &WorkbookRuntime,
) -> BTreeMap<(teburu_core::SheetId, teburu_core::CellAddr), teburu_core::CellValue> {
    runtime
        .evaluated_cells()
        .map(|(key, value)| {
            (
                key.clone(),
                crate::runtime_host::calc_value_to_cell_value(value),
            )
        })
        .collect()
}

pub(super) fn set_host_overlays(
    interpreter: &mut Interpreter,
    overlays: &BTreeMap<(teburu_core::SheetId, teburu_core::CellAddr), teburu_calc::Value>,
) -> Result<(), RtRuntimeError> {
    interpreter
        .object_model_mut()
        .host_mut()
        .set_overlays(overlays.clone());
    Ok(())
}

pub(super) fn set_host_cached_values(
    interpreter: &mut Interpreter,
    values: &BTreeMap<(teburu_core::SheetId, teburu_core::CellAddr), teburu_core::CellValue>,
) {
    interpreter
        .object_model_mut()
        .host_mut()
        .set_cached_values(values.clone());
}

pub(super) fn reload_host(
    session: &mut VbaSession,
    document: &WorkbookDocument,
    overlays: &BTreeMap<(teburu_core::SheetId, teburu_core::CellAddr), teburu_calc::Value>,
    cached_values: &BTreeMap<(teburu_core::SheetId, teburu_core::CellAddr), teburu_core::CellValue>,
) -> Result<(), RtRuntimeError> {
    let host = session.interpreter_mut().object_model_mut().host_mut();
    host.reload_document(document.clone())
        .map_err(|error| RtRuntimeError::InvalidState {
            reason: format!("failed to reload VBA host document: {error}"),
        })?;
    host.set_overlays(overlays.clone());
    host.set_cached_values(cached_values.clone());
    Ok(())
}

/// Returns typed diagnostics for a macro failure outcome's session
/// diagnostics list (helper for hosts/tests).
#[must_use]
pub fn diagnostics_for_outcome(outcome: &RunOutcome) -> &[Diagnostic] {
    &outcome.diagnostics
}

/// Returns the pending input request id list from an outcome (helper).
#[must_use]
pub fn pending_input_ids(outcome: &RunOutcome) -> Vec<&str> {
    outcome
        .pending_inputs
        .iter()
        .map(|request| request.id.as_str())
        .collect()
}

/// Returns the pending capability request id list from an outcome (helper).
#[must_use]
pub fn pending_capability_ids(outcome: &RunOutcome) -> Vec<&str> {
    outcome
        .pending_capabilities
        .iter()
        .map(|request| request.id.as_str())
        .collect()
}
