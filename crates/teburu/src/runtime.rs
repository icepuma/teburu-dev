//! High-level runtime facade wrapper and JSON helpers.
//!
//! [`Runtime`] delegates every operation to [`teburu_runtime::WorkbookRuntime`]
//! and adds only convenience constructors from workbook bytes/documents/restored
//! bundles and canonical JSON encoders for manifests, validation reports,
//! explanations, and session exports/snapshots/summaries. The library never
//! renders UI, blocks on prompts, or performs ambient I/O; suspension is always
//! an ordinary [`SessionState::InputRequired`] /
//! [`SessionState::CapabilityRequired`] outcome whose pending requests are
//! serializable through the wire codecs.
//!
//! # Example
//!
//! ```
//! use teburu_core::{
//!     CellAddr, CellValue, Formula, Limits, Package, Sheet, SheetId, SheetKind,
//!     SheetName, Workbook, WorkbookDocument, WorkbookId,
//! };
//! use teburu::runtime::{manifest_to_json, Runtime};
//! use teburu_runtime::{
//!     BindingManifest, BindingTarget, BindingType, InputBinding, InputValue,
//!     OutputBinding, OutputValue, RuntimeOptions,
//! };
//!
//! let workbook_id = WorkbookId::derive(&[b"facade-runtime-example"]);
//! let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
//! let mut sheet = Sheet::new(
//!     sheet_id,
//!     SheetName::new("Sheet1").expect("sheet name"),
//!     SheetKind::Worksheet,
//! );
//! sheet.data_mut().set_value(
//!     CellAddr::parse_a1("A1").expect("A1"),
//!     CellValue::number(2.0).expect("finite"),
//! );
//! sheet.data_mut().insert(
//!     CellAddr::parse_a1("A2").expect("A2"),
//!     teburu_core::Cell::from_formula(Formula::normal("=A1*3")),
//! );
//! let mut workbook = Workbook::new(workbook_id);
//! workbook.add_sheet(sheet).expect("sheet");
//! let package = Package::from_parts(Vec::new(), None).expect("package");
//! let document = WorkbookDocument::new(package, workbook, Limits::default()).expect("doc");
//! let manifest = BindingManifest::new()
//!     .with_input(InputBinding::new(
//!         "quantity",
//!         BindingTarget::cell("Sheet1", "A1").expect("target"),
//!         BindingType::Number,
//!     ))
//!     .with_output(OutputBinding::new(
//!         "total",
//!         BindingTarget::cell("Sheet1", "A2").expect("target"),
//!         BindingType::Number,
//!     ));
//! let manifest_json = manifest_to_json(&manifest).expect("manifest json");
//! assert!(manifest_json.contains("teburu.runtime.manifest.v1"));
//! let mut runtime = Runtime::from_manifest_json(
//!     document,
//!     &manifest_json,
//!     RuntimeOptions::default(),
//! ).expect("runtime");
//! runtime.set_input("quantity", InputValue::Number(5.0)).expect("input");
//! runtime.recalculate().expect("recalc");
//! assert_eq!(runtime.read_output("total").expect("total"), OutputValue::Number(15.0));
//! let report_json = runtime.validate_json().expect("validation json");
//! assert!(report_json.contains("teburu.runtime.validation.v1"));
//! let session_json = runtime.export_session_json().expect("session json");
//! assert!(session_json.contains("teburu.runtime.session-export.v1"));
//! ```

mod vba;

pub use teburu_runtime::*;

use teburu_core::address::CellAddr;
use teburu_core::document::WorkbookDocument;
use teburu_vba::{
    DeferAllHost, ExecutionLimits as VbaExecutionLimits, ExecutionReport as VbaExecutionReport,
    RuntimeError as VbaRuntimeError, VbaAttachError, VbaAttachOptions, VbaInventory,
    VbaRuntimeBridge, WorkbookEvent,
};
use teburu_wire::bundle::RestoredBundle;
use teburu_wire::runtime::RuntimeWireLimits;
use teburu_wire::runtime::{
    decode_manifest_json, encode_error_analysis_json, encode_error_explanation_json,
    encode_manifest_json, encode_session_export_json, encode_session_snapshot_json,
    encode_session_summary_json, encode_validation_report_json,
};
use teburu_wire::vba::{
    VbaSessionSnapshotDto, decode_vba_session_snapshot_json_with_limits,
    encode_vba_execution_report_json, encode_vba_inventory_json,
    encode_vba_session_snapshot_dto_json, session_snapshot_from_dto, session_snapshot_to_dto,
};

use crate::error::FacadeError;

pub use crate::workbook::{
    manifest_from_json, manifest_from_json_bytes, manifest_from_json_with_limits, manifest_to_json,
    manifest_to_json_bytes, runtime_from_bundle, runtime_from_bundle_json, runtime_from_bytes,
    runtime_from_document,
};

/// Facade wrapper around [`WorkbookRuntime`] adding convenience constructors
/// and canonical JSON helper methods.
///
/// The wrapper holds no extra state and performs no hidden recalculation or
/// input injection; every method delegates to [`WorkbookRuntime`].
#[derive(Debug)]
pub struct Runtime {
    inner: WorkbookRuntime,
    vba: Option<VbaRuntimeBridge>,
}

impl Runtime {
    /// Creates a runtime from workbook bytes and a binding manifest using
    /// default runtime options (`Manual` recalculation, strict validation,
    /// recommended lints, default limits, deterministic mock environment).
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::Ooxml`] for invalid archives or
    /// [`FacadeError::Runtime`] for invalid manifest/limits.
    pub fn from_xlsx(bytes: &[u8], manifest: BindingManifest) -> Result<Self, FacadeError> {
        Self::from_bytes(bytes, manifest, RuntimeOptions::default())
    }

    /// Creates a runtime from workbook bytes, manifest, and explicit options.
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::Ooxml`] or [`FacadeError::Runtime`].
    pub fn from_bytes(
        bytes: &[u8],
        manifest: BindingManifest,
        options: RuntimeOptions,
    ) -> Result<Self, FacadeError> {
        runtime_from_bytes(bytes, manifest, options).map(Self::from)
    }

    /// Creates a runtime from an owned document.
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::Runtime`] for invalid manifest/limits.
    pub fn from_document(
        document: WorkbookDocument,
        manifest: BindingManifest,
        options: RuntimeOptions,
    ) -> Result<Self, FacadeError> {
        runtime_from_document(document, manifest, options).map(Self::from)
    }

    /// Creates a runtime from a restored full bundle (graph-only and missing
    /// blobs fail closed).
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::Bundle`] or [`FacadeError::Runtime`].
    pub fn from_bundle(
        restored: &RestoredBundle,
        manifest: BindingManifest,
        options: RuntimeOptions,
    ) -> Result<Self, FacadeError> {
        runtime_from_bundle(restored, manifest, options).map(Self::from)
    }

    /// Creates a runtime from a canonical single-file JSON bundle (graph-only
    /// and missing blobs fail closed).
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::Bundle`] or [`FacadeError::Runtime`].
    pub fn from_bundle_json(
        bundle_json: &str,
        manifest: BindingManifest,
        options: RuntimeOptions,
    ) -> Result<Self, FacadeError> {
        runtime_from_bundle_json(bundle_json, manifest, options).map(Self::from)
    }

    /// Creates a runtime from a document and a versioned manifest JSON string.
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::RuntimeWire`] for invalid manifest JSON or
    /// [`FacadeError::Runtime`] for runtime construction errors.
    pub fn from_manifest_json(
        document: WorkbookDocument,
        manifest_json: &str,
        options: RuntimeOptions,
    ) -> Result<Self, FacadeError> {
        let manifest = manifest_from_json(manifest_json)?;
        Self::from_document(document, manifest, options)
    }

    /// Creates a runtime directly from workbook bytes and a manifest JSON
    /// string (no database or persistence required).
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::Ooxml`] for invalid archives,
    /// [`FacadeError::RuntimeWire`] for invalid manifest JSON, or
    /// [`FacadeError::Runtime`] for runtime construction errors.
    pub fn from_xlsx_manifest_json(
        bytes: &[u8],
        manifest_json: &str,
        options: RuntimeOptions,
    ) -> Result<Self, FacadeError> {
        let manifest = decode_manifest_json(manifest_json)?;
        Self::from_bytes(bytes, manifest, options)
    }

    /// Wraps an existing [`WorkbookRuntime`].
    #[must_use]
    pub const fn from_runtime(inner: WorkbookRuntime) -> Self {
        Self { inner, vba: None }
    }

    /// Returns the underlying runtime.
    #[must_use]
    pub const fn inner(&self) -> &WorkbookRuntime {
        &self.inner
    }

    /// Returns mutable access to the underlying runtime.
    #[must_use]
    pub const fn inner_mut(&mut self) -> &mut WorkbookRuntime {
        &mut self.inner
    }

    /// Consumes the facade wrapper and returns the underlying runtime.
    #[must_use]
    pub fn into_inner(self) -> WorkbookRuntime {
        self.inner
    }

    /// Returns the runtime manifest.
    #[must_use]
    pub const fn manifest(&self) -> &BindingManifest {
        self.inner.manifest()
    }

    /// Returns the projected base workbook graph.
    #[must_use]
    pub const fn graph(&self) -> &teburu_graph::WorkbookGraph {
        self.inner.graph()
    }

    /// Returns the calc-aware property graph including the latest computation
    /// overlay when available.
    #[must_use]
    pub fn calculation_graph(&self) -> teburu_graph::WorkbookGraph {
        self.inner.calculation_graph()
    }

    /// Returns the latest calculation/provenance overlay, if any.
    #[must_use]
    pub const fn calculation_overlay(
        &self,
    ) -> Option<&teburu_graph::overlay::GraphComputationOverlay> {
        self.inner.calculation_overlay()
    }

    /// Restores a persisted computation overlay without recomputation.
    ///
    /// # Errors
    ///
    /// See [`WorkbookRuntime::restore_computation_state`].
    pub fn restore_computation_state(
        &mut self,
        overlay: &teburu_graph::overlay::GraphComputationOverlay,
    ) -> Result<(), RuntimeError> {
        self.inner.restore_computation_state(overlay)
    }

    /// Returns the immutable base document snapshot.
    #[must_use]
    pub const fn base_document(&self) -> &WorkbookDocument {
        self.inner.base_document()
    }

    /// Returns the current session state.
    #[must_use]
    pub const fn session_state(&self) -> SessionState {
        self.inner.session_state()
    }

    /// Returns pending input requests.
    #[must_use]
    pub fn pending_inputs(&self) -> &[InputRequest] {
        self.inner.pending_inputs()
    }

    /// Returns pending capability requests.
    #[must_use]
    pub fn pending_capabilities(&self) -> &[CapabilityRequest] {
        self.inner.pending_capabilities()
    }

    /// Returns ordered bounded messages from the current/last run.
    #[must_use]
    pub fn messages(&self) -> &[MessageEvent] {
        self.inner.messages()
    }

    /// Returns named workflow outputs.
    #[must_use]
    pub fn workflow_outputs(
        &self,
    ) -> &std::collections::BTreeMap<String, teburu_runtime::OutputValue> {
        self.inner.workflow_outputs()
    }

    /// Returns session diagnostics.
    #[must_use]
    pub fn session_diagnostics(&self) -> &[teburu_core::diagnostic::Diagnostic] {
        self.inner.session_diagnostics()
    }

    /// Sets one named input.
    ///
    /// # Errors
    ///
    /// See [`WorkbookRuntime::set_input`].
    pub fn set_input(
        &mut self,
        name: impl Into<String>,
        value: InputValue,
    ) -> Result<InputBatchOutcome, RuntimeError> {
        self.inner.set_input(name, value)
    }

    /// Sets a batch of named inputs atomically.
    ///
    /// # Errors
    ///
    /// See [`WorkbookRuntime::set_inputs`].
    pub fn set_inputs<I, N>(&mut self, inputs: I) -> Result<InputBatchOutcome, RuntimeError>
    where
        I: IntoIterator<Item = (N, InputValue)>,
        N: Into<String>,
    {
        self.inner.set_inputs(inputs)
    }

    /// Sets direct cell inputs atomically.
    ///
    /// # Errors
    ///
    /// See [`WorkbookRuntime::set_cell_inputs`].
    pub fn set_cell_inputs<I>(&mut self, inputs: I) -> Result<InputBatchOutcome, RuntimeError>
    where
        I: IntoIterator<Item = CellInput>,
    {
        self.inner.set_cell_inputs(inputs)
    }

    /// Sets one direct cell input.
    ///
    /// # Errors
    ///
    /// See [`WorkbookRuntime::set_cell_input`].
    pub fn set_cell_input(
        &mut self,
        sheet: impl Into<String>,
        cell: CellAddr,
        value: InputValue,
    ) -> Result<InputBatchOutcome, RuntimeError> {
        self.inner.set_cell_input(sheet, cell, value)
    }

    /// Applies manifest defaults for all inputs with defaults.
    ///
    /// # Errors
    ///
    /// See [`WorkbookRuntime::apply_input_defaults`].
    pub fn apply_input_defaults(&mut self) -> Result<InputBatchOutcome, RuntimeError> {
        self.inner.apply_input_defaults()
    }

    /// Recalculates the workbook with the runtime's limits/fuel budget.
    ///
    /// # Errors
    ///
    /// See [`WorkbookRuntime::recalculate`].
    pub fn recalculate(&mut self) -> Result<RecalcSummary, RuntimeError> {
        self.inner.recalculate()
    }

    /// Reads one fresh typed output.
    ///
    /// # Errors
    ///
    /// See [`WorkbookRuntime::read_output`].
    pub fn read_output(&self, name: &str) -> Result<OutputValue, RuntimeError> {
        self.inner.read_output(name)
    }

    /// Reads all fresh typed outputs.
    ///
    /// # Errors
    ///
    /// See [`WorkbookRuntime::read_outputs`].
    pub fn read_outputs(
        &self,
    ) -> Result<std::collections::BTreeMap<String, OutputValue>, RuntimeError> {
        self.inner.read_outputs()
    }

    /// Returns freshness metadata for an output.
    ///
    /// # Errors
    ///
    /// See [`WorkbookRuntime::output_metadata`].
    pub fn output_metadata(&self, name: &str) -> Result<OutputMetadata, RuntimeError> {
        self.inner.output_metadata(name)
    }

    /// Runs full validation with the configured policy/lints.
    ///
    /// # Errors
    ///
    /// See [`WorkbookRuntime::validate`].
    pub fn validate(&mut self) -> Result<ValidationReport, RuntimeError> {
        self.inner.validate()
    }

    /// Runs validation with explicit options.
    ///
    /// # Errors
    ///
    /// See [`WorkbookRuntime::validate_with`].
    pub fn validate_with(
        &mut self,
        options: ValidationOptions,
    ) -> Result<ValidationReport, RuntimeError> {
        self.inner.validate_with(options)
    }

    /// Runs full validation and returns its canonical versioned JSON report.
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::Runtime`] for validation/recalculation API errors
    /// or [`FacadeError::RuntimeWire`] for encoding failure.
    pub fn validate_json(&mut self) -> Result<String, FacadeError> {
        let report = self.inner.validate()?;
        Ok(encode_validation_report_json(&report)?)
    }

    /// Runs validation with explicit options and returns its canonical JSON.
    ///
    /// # Errors
    ///
    /// See [`Self::validate_json`].
    pub fn validate_with_json(
        &mut self,
        options: ValidationOptions,
    ) -> Result<String, FacadeError> {
        let report = self.inner.validate_with(options)?;
        Ok(encode_validation_report_json(&report)?)
    }

    /// Starts a registered workflow run.
    ///
    /// # Errors
    ///
    /// See [`WorkbookRuntime::run_workflow`].
    pub fn run_workflow(&mut self, name: &str) -> Result<RunOutcome, RuntimeError> {
        self.inner.run_workflow(name)
    }

    /// Supplies one input response to a pending request.
    ///
    /// # Errors
    ///
    /// See [`WorkbookRuntime::provide_input`].
    pub fn provide_input(&mut self, response: InputResponse) -> Result<RunOutcome, RuntimeError> {
        let outcome = self.inner.provide_input(response)?;
        self.sync_vba_after_runtime_call(&outcome)?;
        Ok(outcome)
    }

    /// Supplies input responses atomically.
    ///
    /// # Errors
    ///
    /// See [`WorkbookRuntime::provide_inputs`].
    pub fn provide_inputs<I>(&mut self, responses: I) -> Result<RunOutcome, RuntimeError>
    where
        I: IntoIterator<Item = InputResponse>,
    {
        let outcome = self.inner.provide_inputs(responses)?;
        self.sync_vba_after_runtime_call(&outcome)?;
        Ok(outcome)
    }

    /// Supplies one capability result to a pending request.
    ///
    /// # Errors
    ///
    /// See [`WorkbookRuntime::provide_capability_result`].
    pub fn provide_capability_result(
        &mut self,
        id: impl Into<teburu_runtime::RequestId>,
        result: teburu_runtime::CapabilityResult,
    ) -> Result<RunOutcome, RuntimeError> {
        let outcome = self.inner.provide_capability_result(id, result)?;
        self.sync_vba_after_runtime_call(&outcome)?;
        Ok(outcome)
    }

    /// Supplies capability results atomically.
    ///
    /// # Errors
    ///
    /// See [`WorkbookRuntime::provide_capability_results`].
    pub fn provide_capability_results<I>(&mut self, results: I) -> Result<RunOutcome, RuntimeError>
    where
        I: IntoIterator<Item = (teburu_runtime::RequestId, teburu_runtime::CapabilityResult)>,
    {
        let outcome = self.inner.provide_capability_results(results)?;
        self.sync_vba_after_runtime_call(&outcome)?;
        Ok(outcome)
    }

    /// Declines a pending input request.
    ///
    /// # Errors
    ///
    /// See [`WorkbookRuntime::decline_input`].
    pub fn decline_input(
        &mut self,
        id: impl Into<teburu_runtime::RequestId>,
    ) -> Result<RunOutcome, RuntimeError> {
        let outcome = self.inner.decline_input(id)?;
        self.sync_vba_after_runtime_call(&outcome)?;
        Ok(outcome)
    }

    /// Declines a pending capability request.
    ///
    /// # Errors
    ///
    /// See [`WorkbookRuntime::decline_capability`].
    pub fn decline_capability(
        &mut self,
        id: impl Into<teburu_runtime::RequestId>,
    ) -> Result<RunOutcome, RuntimeError> {
        let outcome = self.inner.decline_capability(id)?;
        self.sync_vba_after_runtime_call(&outcome)?;
        Ok(outcome)
    }

    /// Cancels an active run.
    ///
    /// # Errors
    ///
    /// See [`WorkbookRuntime::cancel_run`].
    pub fn cancel_run(&mut self) -> Result<RunOutcome, RuntimeError> {
        let outcome = self.inner.cancel_run()?;
        if let Some(bridge) = self.vba.as_mut() {
            bridge.cancel(&self.inner);
        }
        Ok(outcome)
    }

    /// Resets all inputs/overlays/results back to the base workbook.
    pub fn reset(&mut self) {
        self.inner.reset();
        if let Some(bridge) = self.vba.as_mut() {
            bridge.reset(&self.inner);
        }
    }

    /// Captures a what-if snapshot.
    #[must_use]
    pub fn snapshot(&self) -> RuntimeSnapshot {
        self.inner.snapshot()
    }

    /// Restores a what-if snapshot.
    ///
    /// # Errors
    ///
    /// See [`WorkbookRuntime::restore`].
    pub fn restore(&mut self, snapshot: RuntimeSnapshot) -> Result<(), RuntimeError> {
        self.inner.restore(snapshot)?;
        if let Some(bridge) = self.vba.as_mut() {
            bridge.cancel(&self.inner);
        }
        Ok(())
    }

    /// Exports fresh session inputs/outputs/messages/diagnostics.
    ///
    /// # Errors
    ///
    /// See [`WorkbookRuntime::export_session`].
    pub fn export_session(&self) -> Result<SessionExport, RuntimeError> {
        self.inner.export_session()
    }

    /// Exports the session as canonical versioned JSON.
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::Runtime`] when results are stale or output
    /// conversion fails, or [`FacadeError::RuntimeWire`] on encoding failure.
    pub fn export_session_json(&self) -> Result<String, FacadeError> {
        let export = self.inner.export_session()?;
        Ok(encode_session_export_json(&export)?)
    }

    /// Captures a reproducible session snapshot as canonical JSON.
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::RuntimeWire`] on encoding/output conversion
    /// failure.
    pub fn snapshot_json(&self) -> Result<String, FacadeError> {
        Ok(encode_session_snapshot_json(&self.inner)?)
    }

    /// Captures a compact session summary as canonical JSON.
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::RuntimeWire`] on encoding failure.
    pub fn summary_json(&self) -> Result<String, FacadeError> {
        Ok(encode_session_summary_json(&self.inner)?)
    }

    // ------------------------------------------------------------------
    // VBA runtime integration
    // ------------------------------------------------------------------

    fn map_vba_attach_error(error: VbaAttachError) -> FacadeError {
        match error {
            VbaAttachError::Project(error) => FacadeError::Vba(error),
            VbaAttachError::Parse(error) => FacadeError::VbaParse(error),
            VbaAttachError::Forms(error) => FacadeError::VbaRuntime(VbaRuntimeError::Unsupported {
                code: error.code,
                feature: "UserForm designer".to_string(),
                detail: error.to_string(),
            }),
        }
    }

    fn vba_bridge(&self) -> Result<&VbaRuntimeBridge, RuntimeError> {
        self.vba.as_ref().ok_or_else(|| RuntimeError::InvalidState {
            reason: "no VBA project is attached to this runtime".to_string(),
        })
    }

    /// Explains an error-valued cell from the last recalculation.
    #[must_use]
    pub fn explain_error(&self, sheet_name: &str, cell: CellAddr) -> Option<ErrorExplanation> {
        self.inner.explain_error(sheet_name, cell)
    }

    /// Explains an error-valued output from the last recalculation.
    #[must_use]
    pub fn explain_output(&self, output: &str) -> Option<ErrorExplanation> {
        self.inner.explain_output(output)
    }

    /// Encodes an error-cell explanation as canonical JSON, if the cell is an
    /// error after recalculation.
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::RuntimeWire`] on encoding failure.
    pub fn explain_error_json(
        &self,
        sheet_name: &str,
        cell: CellAddr,
    ) -> Result<Option<String>, FacadeError> {
        self.inner
            .explain_error(sheet_name, cell)
            .map(|explanation| Ok(encode_error_explanation_json(&explanation)?))
            .transpose()
    }

    /// Encodes an output error explanation as canonical JSON, if the output has
    /// an error after recalculation.
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::RuntimeWire`] on encoding failure.
    pub fn explain_output_json(&self, output: &str) -> Result<Option<String>, FacadeError> {
        self.inner
            .explain_output(output)
            .map(|explanation| Ok(encode_error_explanation_json(&explanation)?))
            .transpose()
    }

    /// Returns cached post-calc error analysis, if available.
    #[must_use]
    pub const fn error_analysis(&self) -> Option<&ErrorAnalysis> {
        self.inner.error_analysis()
    }

    /// Encodes cached error analysis as canonical JSON, if available.
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::RuntimeWire`] on encoding failure.
    pub fn error_analysis_json(&self) -> Result<Option<String>, FacadeError> {
        self.inner
            .error_analysis()
            .map(|analysis| Ok(encode_error_analysis_json(analysis)?))
            .transpose()
    }

    /// Encodes the runtime's binding manifest as canonical JSON.
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::RuntimeWire`] on validation/encoding failure.
    pub fn manifest_json(&self) -> Result<String, FacadeError> {
        Ok(encode_manifest_json(self.inner.manifest())?)
    }
}

impl From<WorkbookRuntime> for Runtime {
    fn from(inner: WorkbookRuntime) -> Self {
        Self::from_runtime(inner)
    }
}
