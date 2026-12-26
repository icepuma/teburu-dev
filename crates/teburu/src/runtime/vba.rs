use super::{
    DeferAllHost, FacadeError, InputValue, RunOutcome, Runtime, RuntimeError, RuntimeWireLimits,
    VbaAttachOptions, VbaExecutionLimits, VbaExecutionReport, VbaInventory, VbaRuntimeBridge,
    VbaSessionSnapshotDto, WorkbookEvent, decode_vba_session_snapshot_json_with_limits,
    encode_vba_execution_report_json, encode_vba_inventory_json,
    encode_vba_session_snapshot_dto_json, session_snapshot_from_dto, session_snapshot_to_dto,
};

impl Runtime {
    pub(super) fn sync_vba_after_runtime_call(
        &mut self,
        outcome: &RunOutcome,
    ) -> Result<(), RuntimeError> {
        if let Some(bridge) = self.vba.as_mut() {
            bridge.sync_after_runtime_call(&mut self.inner, outcome)?;
        }
        Ok(())
    }

    /// Attaches a read-only VBA project (`vbaProject.bin` bytes) to this
    /// runtime. Macros are never auto-run; protected projects require a
    /// host-supplied password in `options`.
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::Vba`] for malformed/protected/wrong-password
    /// projects, [`FacadeError::VbaParse`] for compile errors,
    /// [`FacadeError::VbaRuntime`] for malformed designer streams, or
    /// [`FacadeError::Runtime`] when a VBA project is already attached.
    pub fn attach_vba(
        &mut self,
        project_bytes: &[u8],
        options: VbaAttachOptions,
    ) -> Result<(), FacadeError> {
        if self.vba.is_some() {
            return Err(FacadeError::Runtime(RuntimeError::InvalidState {
                reason: "a VBA project is already attached to this runtime".to_string(),
            }));
        }
        let bridge = VbaRuntimeBridge::new(project_bytes, self.inner.base_document(), options)
            .map_err(Self::map_vba_attach_error)?;
        bridge.attach_to_runtime(&mut self.inner)?;
        self.vba = Some(bridge);
        Ok(())
    }

    /// Returns whether a VBA project is attached.
    #[must_use]
    pub const fn has_vba(&self) -> bool {
        self.vba.is_some()
    }

    /// Returns the read-only VBA inventory, if attached.
    #[must_use]
    pub fn vba_inventory(&self) -> Option<&VbaInventory> {
        self.vba.as_ref().map(VbaRuntimeBridge::inventory)
    }

    /// Encodes the VBA inventory as canonical `teburu.vba.inventory.v1` JSON.
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::RuntimeWire`] on encoding failure; returns
    /// `Ok(None)` when no project is attached.
    pub fn vba_inventory_json(&self) -> Result<Option<String>, FacadeError> {
        match &self.vba {
            Some(bridge) => Ok(Some(encode_vba_inventory_json(bridge.inventory())?)),
            None => Ok(None),
        }
    }

    /// Returns the last VBA execution report, if a macro/event ran.
    #[must_use]
    pub fn vba_report(&self) -> Option<VbaExecutionReport> {
        self.vba.as_ref().and_then(VbaRuntimeBridge::last_report)
    }

    /// Returns the last completed VBA macro result value.
    #[must_use]
    pub fn vba_result(&self) -> Option<teburu_vba::Value> {
        self.vba.as_ref().and_then(VbaRuntimeBridge::last_result)
    }

    /// Returns the current VBA session lifecycle state.
    #[must_use]
    pub fn vba_session_state(&self) -> Option<teburu_vba::SessionState> {
        self.vba.as_ref().and_then(VbaRuntimeBridge::session_state)
    }

    /// Returns the last VBA event dispatch report (handlers/cancel/skipped
    /// reason), if an event has been triggered.
    #[must_use]
    pub fn vba_event_report(&self) -> Option<teburu_vba::EventDispatchReport> {
        self.vba
            .as_ref()
            .and_then(VbaRuntimeBridge::last_event_report)
    }

    /// Encodes the last VBA execution report as canonical
    /// `teburu.vba.execution-report.v1` JSON.
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::RuntimeWire`] on encoding failure; returns
    /// `Ok(None)` when no report exists.
    pub fn vba_report_json(&self) -> Result<Option<String>, FacadeError> {
        match self.vba_report() {
            Some(report) => Ok(Some(encode_vba_execution_report_json(&report)?)),
            None => Ok(None),
        }
    }

    /// Runs an explicitly named VBA macro (`Proc` or `Module.Proc`) through the
    /// runtime session state machine. No macro is ever auto-run.
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::InvalidState`] when no VBA project is attached,
    /// active-run errors, or document synchronization/recalculation errors.
    pub fn run_macro(
        &mut self,
        procedure: &str,
        args: &[teburu_vba::Value],
    ) -> Result<RunOutcome, RuntimeError> {
        let Self { inner, vba } = self;
        let bridge = vba.as_mut().ok_or_else(|| RuntimeError::InvalidState {
            reason: "no VBA project is attached to this runtime".to_string(),
        })?;
        bridge.run_procedure(inner, procedure, args)
    }

    /// Runs an explicitly named VBA macro with per-run options.
    ///
    /// # Errors
    ///
    /// See [`Self::run_macro`].
    pub fn run_macro_with_options(
        &mut self,
        procedure: &str,
        args: &[teburu_vba::Value],
        options: teburu_vba::VbaRunOptions,
    ) -> Result<RunOutcome, RuntimeError> {
        let Self { inner, vba } = self;
        let bridge = vba.as_mut().ok_or_else(|| RuntimeError::InvalidState {
            reason: "no VBA project is attached to this runtime".to_string(),
        })?;
        bridge.run_procedure_with_options(inner, procedure, args, options)
    }

    /// Runs a macro procedure with typed runtime `InputValue` arguments.
    ///
    /// # Errors
    ///
    /// See [`Self::run_macro`].
    pub fn run_macro_with_input_values(
        &mut self,
        procedure: &str,
        args: &[InputValue],
    ) -> Result<RunOutcome, RuntimeError> {
        let converted: Vec<teburu_vba::Value> = args
            .iter()
            .map(|value| teburu_vba::input_value_to_vba_value(value, self.inner.date_system()))
            .collect();
        self.run_macro(procedure, &converted)
    }

    /// Explicitly triggers a workbook/sheet/application/custom VBA event.
    ///
    /// # Errors
    ///
    /// See [`Self::run_macro`].
    pub fn trigger_vba_event(&mut self, event: WorkbookEvent) -> Result<RunOutcome, RuntimeError> {
        let Self { inner, vba } = self;
        let bridge = vba.as_mut().ok_or_else(|| RuntimeError::InvalidState {
            reason: "no VBA project is attached to this runtime".to_string(),
        })?;
        bridge.trigger_event(inner, event)
    }

    /// Explicitly triggers `Workbook_Open` (never triggered automatically).
    ///
    /// # Errors
    ///
    /// See [`Self::run_macro`].
    pub fn trigger_vba_workbook_open(&mut self) -> Result<RunOutcome, RuntimeError> {
        self.trigger_vba_event(WorkbookEvent::WorkbookOpen)
    }

    /// Explicitly triggers `Workbook_BeforeClose`.
    ///
    /// # Errors
    ///
    /// See [`Self::run_macro`].
    pub fn trigger_vba_before_close(&mut self) -> Result<RunOutcome, RuntimeError> {
        self.trigger_vba_event(WorkbookEvent::WorkbookBeforeClose)
    }

    /// Explicitly triggers `Workbook_BeforeSave`.
    ///
    /// # Errors
    ///
    /// See [`Self::run_macro`].
    pub fn trigger_vba_before_save(
        &mut self,
        save_as_ui: bool,
    ) -> Result<RunOutcome, RuntimeError> {
        self.trigger_vba_event(WorkbookEvent::WorkbookBeforeSave { save_as_ui })
    }

    /// Explicitly triggers `Workbook_SheetChange` / `Worksheet_Change`.
    ///
    /// # Errors
    ///
    /// See [`Self::run_macro`].
    pub fn trigger_vba_sheet_change(
        &mut self,
        sheet: impl Into<String>,
        range: teburu_core::RangeRef,
    ) -> Result<RunOutcome, RuntimeError> {
        self.trigger_vba_event(WorkbookEvent::SheetChange {
            sheet: sheet.into(),
            range,
        })
    }

    /// Explicitly triggers `Workbook_SheetCalculate` / `Worksheet_Calculate`.
    ///
    /// # Errors
    ///
    /// See [`Self::run_macro`].
    pub fn trigger_vba_sheet_calculate(
        &mut self,
        sheet: impl Into<String>,
    ) -> Result<RunOutcome, RuntimeError> {
        self.trigger_vba_event(WorkbookEvent::SheetCalculate {
            sheet: sheet.into(),
        })
    }

    /// Explicitly triggers `Application_<name>`.
    ///
    /// # Errors
    ///
    /// See [`Self::run_macro`].
    pub fn trigger_vba_application_event(
        &mut self,
        name: impl Into<String>,
    ) -> Result<RunOutcome, RuntimeError> {
        self.trigger_vba_event(WorkbookEvent::Application { name: name.into() })
    }

    /// Explicitly triggers a custom document/form event procedure.
    ///
    /// # Errors
    ///
    /// See [`Self::run_macro`].
    pub fn trigger_vba_custom_event(
        &mut self,
        name: impl Into<String>,
    ) -> Result<RunOutcome, RuntimeError> {
        self.trigger_vba_event(WorkbookEvent::Custom { name: name.into() })
    }

    /// Returns structured form specs from currently pending input requests.
    #[must_use]
    pub fn pending_forms(&self) -> Vec<teburu_runtime::FormSpec> {
        self.inner
            .pending_inputs()
            .iter()
            .filter_map(|request| match &request.spec.kind {
                teburu_runtime::InputKind::Form { form } => Some(form.clone()),
                _ => None,
            })
            .collect()
    }

    /// Captures a serializable `teburu.vba.session-snapshot.v1` DTO of the
    /// attached VBA session state.
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::InvalidState`] when no VBA project is attached
    /// or [`FacadeError::RuntimeWire`] on encoding-invalid state.
    pub fn vba_snapshot_dto(&self) -> Result<VbaSessionSnapshotDto, FacadeError> {
        let bridge = self.vba_bridge()?;
        let state = bridge
            .session_state_snapshot()
            .ok_or_else(|| RuntimeError::InvalidState {
                reason: "VBA session is not initialized".to_string(),
            })?;
        let limits = bridge
            .execution_limits()
            .unwrap_or_else(VbaExecutionLimits::default);
        let event_limits = bridge.event_limits();
        let host: DeferAllHost = bridge.host_config();
        Ok(session_snapshot_to_dto(
            &state,
            &limits,
            &event_limits,
            &host,
            bridge.max_resumes(),
        )?)
    }

    /// Captures the attached VBA session snapshot as canonical
    /// `teburu.vba.session-snapshot.v1` JSON.
    ///
    /// # Errors
    ///
    /// See [`Self::vba_snapshot_dto`].
    pub fn vba_snapshot_json(&self) -> Result<String, FacadeError> {
        let dto = self.vba_snapshot_dto()?;
        Ok(encode_vba_session_snapshot_dto_json(&dto)?)
    }

    /// Restores a VBA session snapshot into an already attached bridge that
    /// has the same project and committed base workbook document as when the
    /// snapshot was captured. Waiting snapshots resume through the normal
    /// runtime response methods with identical behavior/fuel/effects.
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::InvalidState`] for invalid snapshots/state or
    /// [`FacadeError::RuntimeWire`] for malformed snapshot JSON.
    pub fn restore_vba_snapshot_json(
        &mut self,
        snapshot_json: &str,
    ) -> Result<RunOutcome, FacadeError> {
        let dto = decode_vba_session_snapshot_json_with_limits(
            snapshot_json,
            &RuntimeWireLimits::DEFAULT,
        )?;
        self.restore_vba_snapshot_dto(&dto)
    }

    /// Restores a decoded VBA session snapshot DTO.
    ///
    /// # Errors
    ///
    /// See [`Self::restore_vba_snapshot_json`].
    pub fn restore_vba_snapshot_dto(
        &mut self,
        snapshot: &VbaSessionSnapshotDto,
    ) -> Result<RunOutcome, FacadeError> {
        let state = session_snapshot_from_dto(snapshot, &RuntimeWireLimits::DEFAULT)?;
        let limits = teburu_wire::vba::execution_limits_from_dto(&snapshot.execution_limits)?;
        let event_limits = teburu_wire::vba::event_limits_from_dto(&snapshot.event_limits)?;
        let host = teburu_wire::vba::host_config_from_dto(&snapshot.host)?;
        let max_resumes =
            usize::try_from(snapshot.max_resumes).map_err(|_| RuntimeError::InvalidState {
                reason: "snapshot max_resumes exceeds platform usize".to_string(),
            })?;
        let Self { inner, vba } = self;
        let bridge = vba.as_mut().ok_or_else(|| RuntimeError::InvalidState {
            reason: "no VBA project is attached to this runtime".to_string(),
        })?;
        if inner.session_state().is_waiting() {
            return Err(FacadeError::Runtime(RuntimeError::RunActive {
                state: inner.session_state().as_str(),
            }));
        }
        if bridge.host_config() != host {
            return Err(FacadeError::Runtime(RuntimeError::InvalidState {
                reason: "snapshot host configuration does not match the attached VBA host"
                    .to_string(),
            }));
        }
        let previous_limits = bridge.execution_limits().unwrap_or_default();
        let previous_event_limits = bridge.event_limits();
        let previous_max_resumes = bridge.max_resumes();
        bridge.configure_from_snapshot(limits, event_limits, max_resumes);
        match bridge.restore_session_snapshot(inner, state) {
            Ok(outcome) => Ok(outcome),
            Err(error) => {
                bridge.configure_from_snapshot(
                    previous_limits,
                    previous_event_limits,
                    previous_max_resumes,
                );
                Err(error.into())
            }
        }
    }
}
