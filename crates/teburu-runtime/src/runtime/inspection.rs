//! Inspect the workbook, overlays and active workflow.

use super::{
    BTreeMap, BindingManifest, CapabilityRequest, CellAddr, DateSystem, Diagnostic, InputRequest,
    InputSpec, InputValue, Limits, MessageEvent, OutputValue, ResolvedTarget, Revision,
    RuntimeOptions, SessionState, SheetId, WorkbookDocument, WorkbookGraph, WorkbookRuntime,
};

impl WorkbookRuntime {
    /// Returns the immutable base document snapshot.
    #[must_use]
    pub const fn base_document(&self) -> &WorkbookDocument {
        &self.base
    }

    /// Returns the manifest.
    #[must_use]
    pub const fn manifest(&self) -> &BindingManifest {
        &self.manifest
    }

    /// Returns the manifest (introspection alias).
    #[must_use]
    pub const fn list_bindings(&self) -> &BindingManifest {
        &self.manifest
    }

    /// Returns the runtime options.
    #[must_use]
    pub const fn options(&self) -> &RuntimeOptions {
        &self.options
    }

    /// Returns the active resource limits.
    #[must_use]
    pub const fn limits(&self) -> &Limits {
        &self.options.limits
    }

    /// Returns the projected property graph of the base workbook.
    #[must_use]
    pub const fn graph(&self) -> &WorkbookGraph {
        &self.graph
    }

    /// Returns the base workbook date system.
    #[must_use]
    pub fn date_system(&self) -> DateSystem {
        self.base.workbook().calc_settings().date_system()
    }

    /// Returns manifest validation diagnostics (warnings and any errors).
    #[must_use]
    pub fn manifest_diagnostics(&self) -> &[Diagnostic] {
        &self.manifest_diagnostics
    }

    /// Returns the committed base document revision.
    #[must_use]
    pub const fn base_revision(&self) -> Revision {
        self.base_revision
    }

    /// Returns the session working revision (advances with input changes;
    /// reset returns to [`Self::base_revision`]).
    #[must_use]
    pub const fn revision(&self) -> Revision {
        self.working_revision
    }

    /// Returns the monotonic recalculation generation counter.
    #[must_use]
    pub const fn recalc_generation(&self) -> u64 {
        self.recalc_generation
    }

    /// Returns whether input changes have not been recalculated.
    #[must_use]
    pub const fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Returns the current session state.
    #[must_use]
    pub const fn session_state(&self) -> SessionState {
        self.state
    }

    /// Returns named input values currently set.
    #[must_use]
    pub const fn current_inputs(&self) -> &BTreeMap<String, InputValue> {
        &self.inputs
    }

    /// Returns the current overlaid cell values in deterministic order.
    pub fn overlay_cells(
        &self,
    ) -> impl Iterator<Item = (&(SheetId, CellAddr), &teburu_calc::Value)> {
        self.overlays.iter()
    }

    /// Returns a named input value.
    #[must_use]
    pub fn input_value(&self, name: &str) -> Option<&InputValue> {
        self.inputs.get(name)
    }

    /// Returns direct cell input overlays keyed by `(sheet id, cell)` in
    /// deterministic order.
    #[must_use]
    pub const fn direct_inputs(&self) -> &BTreeMap<(SheetId, CellAddr), InputValue> {
        &self.direct_inputs
    }

    /// Returns the last evaluated formula/spill cell values keyed by
    /// `(sheet id, cell)` in deterministic order, if recalculation produced an
    /// evaluation cache.
    pub fn evaluated_cells(
        &self,
    ) -> impl Iterator<Item = (&(SheetId, CellAddr), &teburu_calc::Value)> {
        self.current_evaluation()
            .into_iter()
            .flat_map(|evaluation| evaluation.values.iter())
    }

    /// Returns resolved input targets by binding name.
    #[must_use]
    pub const fn resolved_input_targets(&self) -> &BTreeMap<String, ResolvedTarget> {
        &self.resolved_inputs
    }

    /// Returns resolved output targets by binding name.
    #[must_use]
    pub const fn resolved_output_targets(&self) -> &BTreeMap<String, ResolvedTarget> {
        &self.resolved_outputs
    }

    /// Returns pending input requests.
    #[must_use]
    pub fn pending_inputs(&self) -> &[InputRequest] {
        &self.pending_inputs
    }

    /// Returns pending capability requests.
    #[must_use]
    pub fn pending_capabilities(&self) -> &[CapabilityRequest] {
        &self.pending_capabilities
    }

    /// Returns ordered bounded messages emitted during the current/last run.
    #[must_use]
    pub fn messages(&self) -> &[MessageEvent] {
        &self.messages
    }

    /// Returns named workflow outputs.
    #[must_use]
    pub fn workflow_outputs(&self) -> &BTreeMap<String, OutputValue> {
        &self.workflow_outputs
    }

    /// Returns one named workflow output.
    #[must_use]
    pub fn workflow_output(&self, name: &str) -> Option<&OutputValue> {
        self.workflow_outputs.get(name)
    }

    /// Returns session diagnostics (pending request warnings or failure
    /// diagnostics).
    #[must_use]
    pub fn session_diagnostics(&self) -> &[Diagnostic] {
        &self.session_diagnostics
    }

    /// Returns registered workflow names in deterministic order.
    #[must_use]
    pub fn workflows(&self) -> Vec<&str> {
        self.workflows.keys().map(String::as_str).collect()
    }

    /// Returns the declared input specs for a registered workflow.
    #[must_use]
    pub fn declared_inputs(&self, workflow: &str) -> Option<&[InputSpec]> {
        self.workflows
            .get(workflow)
            .map(|registered| registered.declared_inputs.as_slice())
    }
}
