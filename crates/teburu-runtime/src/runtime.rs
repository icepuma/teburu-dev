//! `WorkbookRuntime` session: overlay inputs, recalculation, typed outputs,
//! introspection, what-if reset/snapshot, and suspend/resume workflows.
//!
//! # Session model
//!
//! A runtime owns an immutable base [`WorkbookDocument`] snapshot (never
//! mutated by runtime inputs), a validated [`BindingManifest`], resolved binding
//! targets, a deterministic property graph, bound formulas, a function registry,
//! and an injected [`CalcEnvironment`]. Inputs are stored as named
//! [`InputValue`]s plus a deterministic cell overlay map; the calculation
//! engine consumes those overlays without mutating the committed document.
//!
//! # States
//!
//! - [`SessionState::Ready`]: no active workflow run; inputs/outputs readable
//!   after recalculation.
//! - [`SessionState::InputRequired`]: a workflow is suspended with one or more
//!   pending [`InputRequest`]s (and possibly capabilities too).
//! - [`SessionState::CapabilityRequired`]: a workflow is suspended with only
//!   pending [`CapabilityRequest`]s.
//! - [`SessionState::Completed`]: the last workflow completed; its named outputs
//!   and messages are available.
//! - [`SessionState::Failed`]: the last workflow failed or was rejected; failure
//!   diagnostics are in [`WorkbookRuntime::session_diagnostics`].
//!
//! # Recalculation and freshness
//!
//! In [`RecalcMode::Manual`] (default) mutating inputs marks the session dirty
//! and `read_output` refuses to return stale results ([`RuntimeError::OutputStale`])
//! until [`WorkbookRuntime::recalculate`] or
//! [`WorkbookRuntime::recalculate_with_limits`] runs. In
//! [`RecalcMode::Auto`] each atomic input mutation passes through at most one
//! recalculation and rolls back on failure. Each recalculation creates a fresh
//! evaluator/fuel budget; input changes and results advance a session working
//! revision while [`WorkbookRuntime::base_revision`] stays at the committed
//! document revision. `reset()` discards inputs, overlays, cached results,
//! pending requests, messages, and active workflows and returns to `Ready`.
//!
//! # Workflow suspend/resume
//!
//! Register a workflow factory with [`WorkbookRuntime::register_workflow`],
//! then [`WorkbookRuntime::run_workflow`]. A workflow [`Workflow::step`]
//! receives a [`WorkflowContext`] containing resolved responses and may emit
//! bounded [`MessageEvent`] outputs and set named workflow outputs, and returns
//! a [`WorkflowStep`]: `Suspend` with input/capability requests, `Completed`, or
//! `Failed`. Requests resolved by prefilled maps or a [`HostProvider`] resume
//! immediately (bounded by `max_workflow_iterations`); unresolved requests
//! suspend with a typed state and pending lists. Hosts answer via
//! [`WorkbookRuntime::provide_inputs`],
//! [`WorkbookRuntime::provide_capability_results`], or `decline_*` atomically;
//! responses are validated before any state changes and repeated identical
//! responses are idempotent.

mod calculation;
mod dependencies;
mod inputs;
mod outputs;
mod responses;
mod snapshot;
mod workflows;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use teburu_calc::{
    BindOptions, BoundWorkbook, CalcEnvironment, Dependency, FunctionRegistry, MockEnvironment,
    WorkbookEvaluation, bind_workbook, extract_dependencies, workbook_session_builder,
};
use teburu_core::address::{CellAddr, RangeRef};
use teburu_core::date::{CivilDate, DateSystem};
use teburu_core::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticLocation};
use teburu_core::document::WorkbookDocument;
use teburu_core::ids::{Revision, SheetId};
use teburu_core::limits::Limits;
use teburu_core::package::Package;
use teburu_core::sheet::SheetKind;
use teburu_core::workbook::Workbook;
use teburu_graph::overlay::{GraphComputationOverlay, ScalarComputationValue};
use teburu_graph::{NodeKind, WorkbookGraph};

use crate::binding::{
    BindingConstraints, BindingManifest, BindingShape, BindingType, InputBinding, ResolvedTarget,
    resolve_manifest_targets, validate_manifest_with_limits,
};
use crate::errors::{RuntimeError, codes};
use crate::host::HostProvider;
use crate::lint::LintConfig;
use crate::request::{
    CapabilityKind, CapabilityRequest, CapabilityResult, InputRequest, InputResponse, InputSpec,
    MessageEvent, RequestId,
};
use crate::validation::{
    CellLocation, ErrorAnalysis, ErrorCell, ErrorExplanation, ValidationMode, ValidationOptions,
    ValidationPolicy, ValidationReport, analyze_errors, collect_static_diagnostics,
};
use crate::value::{
    InputValue, OutputValue, convert_input_to_cells, convert_output_value, input_value_size_bytes,
};

/// Recalculation mode for input mutations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RecalcMode {
    /// Explicit recalculation required after input changes (default).
    #[default]
    Manual,
    /// Each input mutation triggers at most one recalculation, rolling back on
    /// failure.
    Auto,
}

impl RecalcMode {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Auto => "auto",
        }
    }
}

impl fmt::Display for RecalcMode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Runtime construction and session options.
#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeOptions {
    /// Shared resource limits (fuel, input sizes/counts, capability sizes,
    /// array cells). Validated at construction.
    pub limits: Limits,
    /// Manual or automatic recalculation on input mutation.
    pub recalc_mode: RecalcMode,
    /// Policy used by [`WorkbookRuntime::validate`].
    pub validation_policy: ValidationPolicy,
    /// Default lint configuration used by validation.
    pub lints: LintConfig,
    /// Maximum message outputs retained per workflow run.
    pub max_messages: usize,
    /// Maximum workflow step/auto-resolution iterations per host call.
    pub max_workflow_iterations: usize,
    /// Input responses supplied before requests appear (keyed by request id or
    /// spec name).
    pub prefilled_inputs: BTreeMap<String, InputValue>,
    /// Capability results supplied before requests appear (keyed by request
    /// id).
    pub prefilled_capabilities: BTreeMap<String, CapabilityResult>,
    /// Whether direct cell inputs may overlay formula cells.
    pub allow_direct_formula_overwrite: bool,
}

impl Default for RuntimeOptions {
    fn default() -> Self {
        Self {
            limits: Limits::default(),
            recalc_mode: RecalcMode::Manual,
            validation_policy: ValidationPolicy::Strict,
            lints: LintConfig::recommended(),
            max_messages: 256,
            max_workflow_iterations: 256,
            prefilled_inputs: BTreeMap::new(),
            prefilled_capabilities: BTreeMap::new(),
            allow_direct_formula_overwrite: false,
        }
    }
}

impl RuntimeOptions {
    /// Creates default options.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets limits.
    #[must_use]
    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Sets the recalculation mode.
    #[must_use]
    pub const fn with_recalc_mode(mut self, mode: RecalcMode) -> Self {
        self.recalc_mode = mode;
        self
    }

    /// Sets the validation policy.
    #[must_use]
    pub const fn with_validation_policy(mut self, policy: ValidationPolicy) -> Self {
        self.validation_policy = policy;
        self
    }

    /// Sets the lint configuration.
    #[must_use]
    pub fn with_lints(mut self, lints: LintConfig) -> Self {
        self.lints = lints;
        self
    }

    /// Sets the maximum retained messages per run.
    #[must_use]
    pub const fn with_max_messages(mut self, max_messages: usize) -> Self {
        self.max_messages = max_messages;
        self
    }

    /// Sets the maximum workflow iterations per host call.
    #[must_use]
    pub const fn with_max_workflow_iterations(mut self, max_iterations: usize) -> Self {
        self.max_workflow_iterations = max_iterations;
        self
    }

    /// Prefills an input response (keyed by request id or spec name).
    #[must_use]
    pub fn with_prefilled_input(mut self, key: impl Into<String>, value: InputValue) -> Self {
        self.prefilled_inputs.insert(key.into(), value);
        self
    }

    /// Prefills a capability result (keyed by request id).
    #[must_use]
    pub fn with_prefilled_capability(
        mut self,
        key: impl Into<String>,
        result: CapabilityResult,
    ) -> Self {
        self.prefilled_capabilities.insert(key.into(), result);
        self
    }

    /// Allows direct cell inputs to overlay formula cells.
    #[must_use]
    pub const fn with_allow_direct_formula_overwrite(mut self, allow: bool) -> Self {
        self.allow_direct_formula_overwrite = allow;
        self
    }
}

/// Runtime session state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionState {
    /// Idle; no active workflow run.
    Ready,
    /// Suspended waiting for host input responses (possibly alongside
    /// capability responses; see `pending_capabilities`).
    InputRequired,
    /// Suspended waiting only for host capability responses.
    CapabilityRequired,
    /// Last workflow completed.
    Completed,
    /// Last workflow failed.
    Failed,
}

impl SessionState {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::InputRequired => "input_required",
            Self::CapabilityRequired => "capability_required",
            Self::Completed => "completed",
            Self::Failed => "failed",
        }
    }

    /// Returns whether the state is waiting for host responses.
    #[must_use]
    pub const fn is_waiting(self) -> bool {
        matches!(self, Self::InputRequired | Self::CapabilityRequired)
    }

    /// Returns whether the state is terminal for a run.
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed)
    }
}

impl fmt::Display for SessionState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Outcome of a workflow run / resume / response call.
#[derive(Debug, Clone, PartialEq)]
pub struct RunOutcome {
    /// Current session state.
    pub state: SessionState,
    /// Pending input requests (empty unless suspended).
    pub pending_inputs: Vec<InputRequest>,
    /// Pending capability requests (empty unless suspended).
    pub pending_capabilities: Vec<CapabilityRequest>,
    /// Ordered bounded messages emitted during the current run.
    pub messages: Vec<MessageEvent>,
    /// Named workflow outputs produced so far.
    pub outputs: BTreeMap<String, OutputValue>,
    /// Session diagnostics (pending request warnings or failure diagnostics).
    pub diagnostics: Vec<Diagnostic>,
}

impl RunOutcome {
    /// Returns whether the run is waiting for host input/capability responses.
    #[must_use]
    pub fn is_waiting(&self) -> bool {
        self.state.is_waiting()
    }

    /// Returns whether the run completed.
    #[must_use]
    pub fn is_completed(&self) -> bool {
        matches!(self.state, SessionState::Completed)
    }

    /// Returns whether the run failed.
    #[must_use]
    pub fn is_failed(&self) -> bool {
        matches!(self.state, SessionState::Failed)
    }
}

/// Host value input for direct cell overlays (bypassing named bindings).
#[derive(Debug, Clone, PartialEq)]
pub struct CellInput {
    /// Sheet name (case-insensitive lookup).
    pub sheet: String,
    /// Cell address.
    pub cell: CellAddr,
    /// Host value to overlay.
    pub value: InputValue,
}

impl CellInput {
    /// Creates a direct cell input.
    #[must_use]
    pub fn new(sheet: impl Into<String>, cell: CellAddr, value: InputValue) -> Self {
        Self {
            sheet: sheet.into(),
            cell,
            value,
        }
    }
}

/// Outcome summary of an atomic named input batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputBatchOutcome {
    /// Number of input bindings whose value changed.
    pub applied: usize,
    /// Number of inputs already holding the same value.
    pub unchanged: usize,
    /// Session working revision after the batch.
    pub working_revision: Revision,
}

/// Summary of one recalculation pass.
#[derive(Debug, Clone, PartialEq)]
pub struct RecalcSummary {
    /// Number of cached formula/spill values in the resulting evaluation
    /// snapshot (preserves the historical summary field semantics).
    pub evaluated: usize,
    /// Number of formula cells evaluated in this pass (incremental dirty
    /// subgraph only when supported).
    pub evaluated_this_pass: usize,
    /// Number of formula nodes initially marked dirty for this pass.
    pub dirty_cells: usize,
    /// Number of formula/spill values changed compared with the previous
    /// evaluation.
    pub changed: usize,
    /// Number of spill anchors recorded in the resulting evaluation.
    pub spill_count: usize,
    /// Number of error-valued cells found by analysis.
    pub error_cells: usize,
    /// Deterministic diagnostics emitted by the evaluation pass.
    pub diagnostics: Vec<Diagnostic>,
    /// Monotonic recalculation generation counter.
    pub generation: u64,
    /// Calculation epoch reported by the calc session (equal to generation
    /// for runtime recalculations).
    pub epoch: u64,
    /// Whether this pass was a full evaluation rather than an incremental
    /// dirty-subgraph pass.
    pub full: bool,
    /// Whether results are fresh after this call.
    pub fresh: bool,
    /// Session working revision at recalculation time.
    pub working_revision: Revision,
}

/// Freshness metadata for an output binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputMetadata {
    /// Whether the cached calculation reflects current inputs.
    pub fresh: bool,
    /// Recalculation generation counter.
    pub recalc_generation: u64,
    /// Session working revision at read time.
    pub working_revision: Revision,
}

/// Output value plus freshness metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct OutputRead {
    /// Output binding name.
    pub name: String,
    /// Typed output value.
    pub value: OutputValue,
    /// Freshness metadata.
    pub metadata: OutputMetadata,
}

/// Checkpoint of what-if state and cached results.
#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeSnapshot {
    /// Named input values.
    pub inputs: BTreeMap<String, InputValue>,
    /// Direct cell overlay values.
    pub direct_inputs: BTreeMap<(SheetId, CellAddr), InputValue>,
    /// Session working revision at snapshot time.
    pub working_revision: Revision,
    /// Recalculation generation at snapshot time.
    pub recalc_generation: u64,
    /// Whether the snapshot was dirty (inputs not recalculated).
    pub dirty: bool,
    /// Cached evaluation, if any.
    pub evaluation: Option<WorkbookEvaluation>,
    /// Cached error analysis, if any.
    pub analysis: Option<ErrorAnalysis>,
    /// Messages from the last run at snapshot time.
    pub messages: Vec<MessageEvent>,
    /// Workflow outputs at snapshot time.
    pub workflow_outputs: BTreeMap<String, OutputValue>,
    /// Persisted calculation/provenance overlay at snapshot time.
    pub computation_overlay: Option<GraphComputationOverlay>,
}

/// Plain snapshot export for session inputs/results/requests.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionExport {
    /// Session state.
    pub state: SessionState,
    /// Named input values.
    pub inputs: BTreeMap<String, InputValue>,
    /// Typed outputs (requires fresh calculation).
    pub outputs: BTreeMap<String, OutputValue>,
    /// Pending input request ids.
    pub pending_inputs: Vec<RequestId>,
    /// Pending capability request ids.
    pub pending_capabilities: Vec<RequestId>,
    /// Ordered bounded messages from the current/last run.
    pub messages: Vec<MessageEvent>,
    /// Workflow outputs.
    pub workflow_outputs: BTreeMap<String, OutputValue>,
    /// Session diagnostics.
    pub diagnostics: Vec<Diagnostic>,
    /// Committed base document revision.
    pub base_revision: Revision,
    /// Session working revision.
    pub working_revision: Revision,
    /// Whether cached results are stale.
    pub dirty: bool,
}

/// Step returned by a [`Workflow`] on each resume.
#[derive(Debug, Clone, PartialEq)]
pub enum WorkflowStep {
    /// Suspend execution with pending input and/or capability requests.
    Suspend {
        /// Pending input requests.
        inputs: Vec<InputRequest>,
        /// Pending capability requests.
        capabilities: Vec<CapabilityRequest>,
    },
    /// Complete successfully.
    Completed,
    /// Fail with a diagnostic message/code.
    Failed {
        /// Optional stable diagnostic code (defaults to `TB-REQ-006`).
        code: Option<String>,
        /// Human-readable failure message.
        message: String,
    },
}

impl WorkflowStep {
    /// Returns a suspend step with `inputs` only.
    #[must_use]
    pub fn request_inputs(inputs: Vec<InputRequest>) -> Self {
        Self::Suspend {
            inputs,
            capabilities: Vec::new(),
        }
    }

    /// Returns a suspend step with one input request.
    #[must_use]
    pub fn request_input(input: InputRequest) -> Self {
        Self::request_inputs(vec![input])
    }

    /// Returns a suspend step with `capabilities` only.
    #[must_use]
    pub fn request_capabilities(capabilities: Vec<CapabilityRequest>) -> Self {
        Self::Suspend {
            inputs: Vec::new(),
            capabilities,
        }
    }

    /// Returns a suspend step with one capability request.
    #[must_use]
    pub fn request_capability(capability: CapabilityRequest) -> Self {
        Self::request_capabilities(vec![capability])
    }

    /// Returns a completed step.
    #[must_use]
    pub const fn completed() -> Self {
        Self::Completed
    }

    /// Returns a failed step with `message`.
    #[must_use]
    pub fn failed(message: impl Into<String>) -> Self {
        Self::Failed {
            code: None,
            message: message.into(),
        }
    }
}

/// Resolved responses passed to a workflow step.
#[derive(Debug, Clone, Default)]
struct ResponseBatch {
    inputs: BTreeMap<RequestId, InputResponse>,
    capabilities: BTreeMap<RequestId, CapabilityResult>,
    declined: BTreeSet<RequestId>,
}

/// Mutable context given to a [`Workflow`] step.
pub struct WorkflowContext<'a> {
    responses: &'a ResponseBatch,
    emitted_messages: Vec<MessageEvent>,
    emitted_outputs: BTreeMap<String, OutputValue>,
}

impl fmt::Debug for WorkflowContext<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WorkflowContext")
            .field("input_responses", &self.responses.inputs.len())
            .field("capability_results", &self.responses.capabilities.len())
            .field("declined", &self.responses.declined.len())
            .field("emitted_messages", &self.emitted_messages.len())
            .field("emitted_outputs", &self.emitted_outputs.len())
            .finish()
    }
}

impl WorkflowContext<'_> {
    /// Returns the resolved input response for `id`, if supplied in this batch.
    #[must_use]
    pub fn input(&self, id: &str) -> Option<&InputResponse> {
        self.responses
            .inputs
            .iter()
            .find(|(request_id, _)| request_id.as_str() == id)
            .map(|(_, response)| response)
    }

    /// Returns the resolved capability result for `id`, if supplied in this
    /// batch.
    #[must_use]
    pub fn capability(&self, id: &str) -> Option<&CapabilityResult> {
        self.responses
            .capabilities
            .iter()
            .find(|(request_id, _)| request_id.as_str() == id)
            .map(|(_, result)| result)
    }

    /// Returns whether `id` was declined by the host in this batch.
    #[must_use]
    pub fn was_declined(&self, id: &str) -> bool {
        self.responses
            .declined
            .iter()
            .any(|request_id| request_id.as_str() == id)
    }

    /// Returns whether `id` has any resolved response in this batch.
    #[must_use]
    pub fn is_resolved(&self, id: &str) -> bool {
        self.input(id).is_some() || self.capability(id).is_some() || self.was_declined(id)
    }

    /// Emits a message/notification output observable by the host.
    pub fn emit_message(&mut self, message: MessageEvent) {
        self.emitted_messages.push(message);
    }

    /// Sets a named workflow output value (also represented as an
    /// [`OutputValue`] in the final [`RunOutcome`]).
    pub fn set_output(&mut self, name: impl Into<String>, value: OutputValue) {
        self.emitted_outputs.insert(name.into(), value);
    }
}

/// Resumable task/workflow executed by the runtime.
///
/// Implementors are stateful: each call to [`Self::step`] advances the workflow
/// by returning a [`WorkflowStep`]. On the first call the response context is
/// empty; after a `Suspend`, the next call receives only the responses resolved
/// since that suspension.
pub trait Workflow {
    /// Advances the workflow and returns the next step.
    fn step(&mut self, context: &mut WorkflowContext<'_>) -> WorkflowStep;
}

/// Alias for [`Workflow`] emphasizing the runtime task concept.
pub use self::Workflow as RuntimeTask;

/// Registered workflow factory metadata.
struct RegisteredWorkflow {
    declared_inputs: Vec<InputSpec>,
    factory: Box<dyn Fn() -> Box<dyn Workflow>>,
}

struct ActiveRun {
    workflow_name: String,
    task: Box<dyn Workflow>,
    responses: ResponseBatch,
    http_requests: u32,
    iterations: usize,
}

#[derive(Debug, Clone, PartialEq)]
enum ResponseRecord {
    Input(InputResponse),
    Capability(CapabilityResult),
    DeclinedInput,
    DeclinedCapability,
}

#[derive(Clone)]
struct SavedCalcState {
    inputs: BTreeMap<String, InputValue>,
    direct_inputs: BTreeMap<(SheetId, CellAddr), InputValue>,
    overlays: BTreeMap<(SheetId, CellAddr), teburu_calc::Value>,
    dirty: bool,
    working_revision: Revision,
    evaluation: Option<WorkbookEvaluation>,
    analysis: Option<ErrorAnalysis>,
    recalc_generation: u64,
}

/// Workbook runtime session.
pub struct WorkbookRuntime {
    base: WorkbookDocument,
    manifest: BindingManifest,
    options: RuntimeOptions,
    resolved_inputs: BTreeMap<String, ResolvedTarget>,
    resolved_outputs: BTreeMap<String, ResolvedTarget>,
    manifest_diagnostics: Vec<Diagnostic>,
    graph: WorkbookGraph,
    graph_diagnostics: Vec<Diagnostic>,
    bound: BoundWorkbook,
    registry: FunctionRegistry,
    environment: Option<Box<dyn CalcEnvironment>>,
    calc_session: Option<teburu_calc::WorkbookSession<'static>>,
    host_provider: Option<Box<dyn HostProvider>>,
    inputs: BTreeMap<String, InputValue>,
    direct_inputs: BTreeMap<(SheetId, CellAddr), InputValue>,
    overlays: BTreeMap<(SheetId, CellAddr), teburu_calc::Value>,
    evaluation: Option<WorkbookEvaluation>,
    analysis: Option<ErrorAnalysis>,
    computation_overlay: Option<GraphComputationOverlay>,
    last_recalc_summary: Option<RecalcSummary>,
    dirty: bool,
    base_revision: Revision,
    working_revision: Revision,
    recalc_generation: u64,
    state: SessionState,
    active_run: Option<ActiveRun>,
    pending_inputs: Vec<InputRequest>,
    pending_capabilities: Vec<CapabilityRequest>,
    response_history: BTreeMap<RequestId, ResponseRecord>,
    messages: Vec<MessageEvent>,
    workflow_outputs: BTreeMap<String, OutputValue>,
    session_diagnostics: Vec<Diagnostic>,
    workflows: BTreeMap<String, RegisteredWorkflow>,
    prefilled_inputs: BTreeMap<String, InputValue>,
    prefilled_capabilities: BTreeMap<String, CapabilityResult>,
}

impl fmt::Debug for WorkbookRuntime {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WorkbookRuntime")
            .field("base_revision", &self.base_revision)
            .field("working_revision", &self.working_revision)
            .field("recalc_generation", &self.recalc_generation)
            .field("dirty", &self.dirty)
            .field("inputs", &self.inputs.len())
            .field("outputs", &self.manifest.outputs.len())
            .field("state", &self.state)
            .field("dirty_overlays", &self.overlays.len())
            .finish()
    }
}

impl WorkbookRuntime {
    /// Creates a runtime from a committed document snapshot using the
    /// deterministic default [`MockEnvironment`].
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::InvalidManifest`] or limit errors when options,
    /// manifest validation, or target resolution fail.
    pub fn new(
        document: WorkbookDocument,
        manifest: BindingManifest,
        options: RuntimeOptions,
    ) -> Result<Self, RuntimeError> {
        Self::with_environment(
            document,
            manifest,
            options,
            Box::new(MockEnvironment::default()),
        )
    }

    /// Creates a runtime with an injected [`CalcEnvironment`].
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::InvalidManifest`] or limit errors when options,
    /// manifest validation, or target resolution fail.
    pub fn with_environment(
        document: WorkbookDocument,
        manifest: BindingManifest,
        options: RuntimeOptions,
        environment: Box<dyn CalcEnvironment>,
    ) -> Result<Self, RuntimeError> {
        options.limits.validate()?;
        let limits = &options.limits;
        let input_count = manifest.inputs.len() as u64;
        if input_count > u64::from(limits.max_inputs) {
            return Err(RuntimeError::LimitExceeded {
                limit: "max_inputs",
                actual: input_count,
                maximum: u64::from(limits.max_inputs),
            });
        }
        let manifest_diagnostics =
            validate_manifest_with_limits(&manifest, document.workbook(), limits);
        if manifest_diagnostics.iter().any(Diagnostic::is_error) {
            return Err(RuntimeError::InvalidManifest {
                diagnostics: manifest_diagnostics,
            });
        }
        let (resolved_inputs, resolved_outputs) =
            resolve_manifest_targets(&manifest, document.workbook()).map_err(|_| {
                RuntimeError::InvalidManifest {
                    diagnostics: manifest_diagnostics.clone(),
                }
            })?;
        let graph_result = WorkbookGraph::from_document(&document);
        let bound = bind_workbook(document.workbook(), &BindOptions::new());
        let registry = teburu_functions::builtin_registry();
        let base_revision = document.revision();
        let prefilled_inputs = options.prefilled_inputs.clone();
        let prefilled_capabilities = options.prefilled_capabilities.clone();
        Ok(Self {
            base: document,
            manifest,
            options,
            resolved_inputs,
            resolved_outputs,
            manifest_diagnostics,
            graph: graph_result.graph,
            graph_diagnostics: graph_result.diagnostics,
            bound,
            registry,
            environment: Some(environment),
            calc_session: None,
            host_provider: None,
            inputs: BTreeMap::new(),
            direct_inputs: BTreeMap::new(),
            overlays: BTreeMap::new(),
            evaluation: None,
            analysis: None,
            computation_overlay: None,
            last_recalc_summary: None,
            dirty: true,
            base_revision,
            working_revision: base_revision,
            recalc_generation: 0,
            state: SessionState::Ready,
            active_run: None,
            pending_inputs: Vec::new(),
            pending_capabilities: Vec::new(),
            response_history: BTreeMap::new(),
            messages: Vec::new(),
            workflow_outputs: BTreeMap::new(),
            session_diagnostics: Vec::new(),
            workflows: BTreeMap::new(),
            prefilled_inputs,
            prefilled_capabilities,
        })
    }

    /// Creates a runtime from a semantic [`Workbook`] and revision by wrapping
    /// it in a synthetic document with an empty package.
    ///
    /// # Errors
    ///
    /// Returns document, limit, or manifest validation errors.
    pub fn from_workbook(
        workbook: Workbook,
        revision: Revision,
        manifest: BindingManifest,
        options: RuntimeOptions,
    ) -> Result<Self, RuntimeError> {
        Self::from_workbook_with_environment(
            workbook,
            revision,
            manifest,
            options,
            Box::new(MockEnvironment::default()),
        )
    }

    /// Like [`Self::from_workbook`] with an injected calculation environment.
    ///
    /// # Errors
    ///
    /// Returns document, limit, or manifest validation errors.
    pub fn from_workbook_with_environment(
        workbook: Workbook,
        revision: Revision,
        manifest: BindingManifest,
        options: RuntimeOptions,
        environment: Box<dyn CalcEnvironment>,
    ) -> Result<Self, RuntimeError> {
        let package =
            Package::from_parts(Vec::new(), None).map_err(|error| RuntimeError::InvalidState {
                reason: format!("failed to construct synthetic empty package: {error}"),
            })?;
        let limits = options.limits.clone();
        let document = WorkbookDocument::new_with_revision(package, workbook, limits, revision)?;
        Self::with_environment(document, manifest, options, environment)
    }

    /// Replaces the committed base document with a new revision (for example
    /// after a VBA macro/event committed document edits), preserving session
    /// inputs, pending requests/messages, workflow outputs, and session state.
    ///
    /// The manifest is revalidated against the new workbook and the graph,
    /// bound formulas, and resolved targets are rebuilt. If validation fails
    /// the runtime is left unchanged. The session is marked dirty so callers
    /// recalculate/validate before reading fresh outputs.
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::InvalidManifest`] when the manifest/targets no
    /// longer resolve on the new document, or document/limit errors.
    pub fn replace_base_document(
        &mut self,
        document: WorkbookDocument,
    ) -> Result<(), RuntimeError> {
        if document == self.base {
            return Ok(());
        }
        let manifest_diagnostics = validate_manifest_with_limits(
            &self.manifest,
            document.workbook(),
            &self.options.limits,
        );
        if manifest_diagnostics.iter().any(Diagnostic::is_error) {
            return Err(RuntimeError::InvalidManifest {
                diagnostics: manifest_diagnostics,
            });
        }
        let (resolved_inputs, resolved_outputs) =
            resolve_manifest_targets(&self.manifest, document.workbook()).map_err(|_| {
                RuntimeError::InvalidManifest {
                    diagnostics: manifest_diagnostics.clone(),
                }
            })?;
        let graph_result = WorkbookGraph::from_document(&document);
        let bound = bind_workbook(document.workbook(), &BindOptions::new());
        let base_revision = document.revision();
        self.release_calc_session();
        self.base = document;
        self.resolved_inputs = resolved_inputs;
        self.resolved_outputs = resolved_outputs;
        self.manifest_diagnostics = manifest_diagnostics;
        self.graph = graph_result.graph;
        self.graph_diagnostics = graph_result.diagnostics;
        self.bound = bound;
        self.base_revision = base_revision;
        if self.working_revision.get() < base_revision.get() {
            self.working_revision = base_revision;
        }
        self.dirty = true;
        self.evaluation = None;
        self.analysis = None;
        self.computation_overlay = None;
        Ok(())
    }

    /// Installs a synchronous host provider for inputs and capabilities.
    #[must_use]
    pub fn with_host_provider(mut self, provider: Box<dyn HostProvider>) -> Self {
        self.host_provider = Some(provider);
        self
    }

    /// Replaces the synchronous host provider (builder style + mutable setter).
    pub fn set_host_provider(&mut self, provider: Box<dyn HostProvider>) {
        self.host_provider = Some(provider);
    }

    /// Removes the host provider.
    pub fn clear_host_provider(&mut self) {
        self.host_provider = None;
    }

    /// Returns the installed host provider's declarative descriptor, if any.
    #[must_use]
    pub fn host_provider_descriptor(&self) -> Option<crate::host::HostProviderDescriptor> {
        self.host_provider
            .as_ref()
            .map(|provider| provider.descriptor())
    }

    // ------------------------------------------------------------------
    // Accessors and introspection
    // ------------------------------------------------------------------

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
        self.evaluation
            .iter()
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

    // ------------------------------------------------------------------
    // Inputs and overlays
    // ------------------------------------------------------------------

    // ------------------------------------------------------------------
    // Recalculation and outputs
    // ------------------------------------------------------------------

    // ------------------------------------------------------------------
    // Reset, snapshots, session export
    // ------------------------------------------------------------------

    // ------------------------------------------------------------------
    // Introspection: dependency maps
    // ------------------------------------------------------------------

    // ------------------------------------------------------------------
    // Validation
    // ------------------------------------------------------------------

    // ------------------------------------------------------------------
    // Prefilled inputs and capabilities
    // ------------------------------------------------------------------

    // ------------------------------------------------------------------
    // Workflows and suspend/resume
    // ------------------------------------------------------------------
}

fn calc_value_from_scalar_computation(value: &ScalarComputationValue) -> teburu_calc::Value {
    match value {
        ScalarComputationValue::Empty => teburu_calc::Value::Empty,
        ScalarComputationValue::Number(number) => teburu_calc::Value::Number(*number),
        ScalarComputationValue::Text(text) => teburu_calc::Value::Text(text.clone()),
        ScalarComputationValue::Bool(flag) => teburu_calc::Value::Bool(*flag),
        ScalarComputationValue::Error(error) => teburu_calc::Value::Error(*error),
    }
}

fn runtime_dependency_touches_target(dependency: &Dependency, target: &ResolvedTarget) -> bool {
    let bounds_overlap = |bounds: RangeRef| -> bool {
        if bounds.is_whole_columns() || bounds.is_whole_rows() {
            return false;
        }
        let a_top = bounds.top_left();
        let a_bottom = bounds.bottom_right();
        let t_top = target.top_left();
        let t_bottom = target.bottom_right();
        a_top.row() <= t_bottom.row()
            && t_top.row() <= a_bottom.row()
            && a_top.col() <= t_bottom.col()
            && t_top.col() <= a_bottom.col()
    };
    match dependency {
        Dependency::Cell {
            sheet_id, address, ..
        } => sheet_id == &target.sheet_id && target.contains(*address),
        Dependency::Range {
            sheet_id, bounds, ..
        }
        | Dependency::Structured {
            sheet_id, bounds, ..
        } => sheet_id == &target.sheet_id && bounds_overlap(*bounds),
        Dependency::ThreeD {
            sheet_ids, bounds, ..
        } => sheet_ids.contains(&target.sheet_id) && bounds_overlap(*bounds),
        Dependency::WholeColumns {
            sheet_id,
            first_col,
            last_col,
            ..
        } => {
            sheet_id == &target.sheet_id
                && target.top_left().col() <= *last_col
                && target.bottom_right().col() >= *first_col
        }
        Dependency::WholeRows {
            sheet_id,
            first_row,
            last_row,
            ..
        } => {
            sheet_id == &target.sheet_id
                && target.top_left().row() <= *last_row
                && target.bottom_right().row() >= *first_row
        }
        _ => false,
    }
}

fn graph_location(node: &teburu_graph::Node) -> Option<CellLocation> {
    if node.kind != NodeKind::Cell {
        return None;
    }
    let sheet_id = match node.property("sheet_id") {
        Some(teburu_graph::GraphValue::String(value)) => SheetId::parse(value).ok()?,
        _ => return None,
    };
    let sheet_name = match node.property("sheet_name") {
        Some(teburu_graph::GraphValue::String(value)) => value.clone(),
        _ => return None,
    };
    let cell = match node.property("address") {
        Some(teburu_graph::GraphValue::String(value)) => CellAddr::parse_a1(value).ok()?,
        _ => return None,
    };
    Some(CellLocation::new(sheet_id, sheet_name, cell))
}

/// Helper used in documentation examples to build a typed date input value.
#[must_use]
pub fn date_input(year: i32, month: u8, day: u8) -> Option<InputValue> {
    CivilDate::new(year, month, day).ok().map(InputValue::Date)
}
