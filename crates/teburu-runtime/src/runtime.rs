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
        let registry = FunctionRegistry::with_builtins();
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

    fn release_calc_session(&mut self) {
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

    fn validate_named_input(
        &self,
        binding: &InputBinding,
        target: &ResolvedTarget,
        value: &InputValue,
    ) -> Result<(), RuntimeError> {
        let size = input_value_size_bytes(value);
        if size > self.options.limits.max_input_bytes {
            return Err(RuntimeError::LimitExceeded {
                limit: "max_input_bytes",
                actual: size,
                maximum: self.options.limits.max_input_bytes,
            });
        }
        if !binding.overwrite.allows_formula_overwrite()
            && let Some(sheet) = self.base.workbook().sheet(&target.sheet_id)
        {
            for (addr, cell) in sheet.data().iter_range_compact(target.range) {
                if cell.formula().is_some() {
                    return Err(RuntimeError::FormulaProtected {
                        input: binding.name.clone(),
                        sheet: target.sheet_name.clone(),
                        cell: addr,
                    });
                }
            }
        }
        convert_input_to_cells(
            value,
            &binding.value_type,
            &binding.shape,
            &binding.constraints,
            target.rows,
            target.cols,
            self.date_system(),
            self.options.limits.max_array_cells,
        )
        .map_err(|error| RuntimeError::InputConversion {
            input: binding.name.clone(),
            error,
        })?;
        Ok(())
    }

    fn validate_non_workbook_input(
        &self,
        binding: &InputBinding,
        value: &InputValue,
    ) -> Result<(), RuntimeError> {
        let size = input_value_size_bytes(value);
        if size > self.options.limits.max_input_bytes {
            return Err(RuntimeError::LimitExceeded {
                limit: "max_input_bytes",
                actual: size,
                maximum: self.options.limits.max_input_bytes,
            });
        }
        if let crate::binding::BindingTarget::FileInput {
            media_types,
            max_bytes,
            ..
        } = &binding.target
        {
            let InputValue::Blob(blob) = value else {
                return Err(RuntimeError::InputConversion {
                    input: binding.name.clone(),
                    error: crate::errors::ConversionError::TypeMismatch {
                        expected: "blob".to_owned(),
                        actual: value.kind_name(),
                    },
                });
            };
            let blob_size = u64::try_from(blob.data.len()).unwrap_or(u64::MAX);
            if let Some(limit) = max_bytes
                && blob_size > *limit
            {
                return Err(RuntimeError::InputConversion {
                    input: binding.name.clone(),
                    error: crate::errors::ConversionError::BlobTooLarge {
                        size: blob_size,
                        limit: *limit,
                    },
                });
            }
            if !media_types.is_empty() {
                let accepted = blob.media_type.as_ref().is_some_and(|media| {
                    media_types
                        .iter()
                        .any(|allowed| allowed.eq_ignore_ascii_case(media))
                });
                if !accepted {
                    return Err(RuntimeError::InputConversion {
                        input: binding.name.clone(),
                        error: crate::errors::ConversionError::constraint(
                            "media_type",
                            format!(
                                "blob media type {:?} is not one of {media_types:?}",
                                blob.media_type
                            ),
                        ),
                    });
                }
            }
            return Ok(());
        }
        crate::value::validate_input_value(
            value,
            &binding.value_type,
            &binding.shape,
            &binding.constraints,
            self.date_system(),
        )
        .map_err(|error| RuntimeError::InputConversion {
            input: binding.name.clone(),
            error,
        })
    }

    fn rebuild_overlays(&mut self) -> Result<(), RuntimeError> {
        let mut overlays: BTreeMap<(SheetId, CellAddr), teburu_calc::Value> = BTreeMap::new();
        let system = self.date_system();
        let max_array_cells = self.options.limits.max_array_cells;
        for binding in &self.manifest.inputs {
            let Some(value) = self.inputs.get(&binding.name) else {
                continue;
            };
            let Some(target) = self.resolved_inputs.get(&binding.name) else {
                continue;
            };
            let cells = convert_input_to_cells(
                value,
                &binding.value_type,
                &binding.shape,
                &binding.constraints,
                target.rows,
                target.cols,
                system,
                max_array_cells,
            )
            .map_err(|error| RuntimeError::InputConversion {
                input: binding.name.clone(),
                error,
            })?;
            let top = target.top_left();
            let cols = target.cols;
            for (index, cell_value) in cells.into_iter().enumerate() {
                let index_u32 = u32::try_from(index).map_err(|_| RuntimeError::InvalidState {
                    reason: "input cell index overflow".to_owned(),
                })?;
                let row_offset = index_u32 / cols;
                let col_offset = index_u32 % cols;
                let row = top.row().checked_add(row_offset).ok_or_else(|| {
                    RuntimeError::InvalidState {
                        reason: "input row coordinate overflow".to_owned(),
                    }
                })?;
                let col = top.col().checked_add(col_offset).ok_or_else(|| {
                    RuntimeError::InvalidState {
                        reason: "input column coordinate overflow".to_owned(),
                    }
                })?;
                let addr = CellAddr::new(row, col).map_err(|_| RuntimeError::InvalidState {
                    reason: "input coordinate outside worksheet bounds".to_owned(),
                })?;
                overlays.insert(
                    (target.sheet_id.clone(), addr),
                    teburu_calc::Value::from(cell_value),
                );
            }
        }
        for ((sheet_id, addr), value) in &self.direct_inputs {
            let sheet_name = self
                .base
                .workbook()
                .sheet(sheet_id)
                .map(|sheet| sheet.name().as_str().to_owned())
                .unwrap_or_default();
            let cells = convert_input_to_cells(
                value,
                &BindingType::Any,
                &BindingShape::Scalar,
                &BindingConstraints::default(),
                1,
                1,
                system,
                max_array_cells,
            )
            .map_err(|error| RuntimeError::InvalidCellInput {
                sheet: sheet_name.clone(),
                cell: *addr,
                error,
            })?;
            if let Some(cell_value) = cells.into_iter().next() {
                overlays.insert(
                    (sheet_id.clone(), *addr),
                    teburu_calc::Value::from(cell_value),
                );
            }
        }
        self.overlays = overlays;
        Ok(())
    }

    fn capture_calc_state(&self) -> SavedCalcState {
        SavedCalcState {
            inputs: self.inputs.clone(),
            direct_inputs: self.direct_inputs.clone(),
            overlays: self.overlays.clone(),
            dirty: self.dirty,
            working_revision: self.working_revision,
            evaluation: self.evaluation.clone(),
            analysis: self.analysis.clone(),
            recalc_generation: self.recalc_generation,
        }
    }

    fn restore_calc_state(&mut self, saved: SavedCalcState) {
        self.release_calc_session();
        self.inputs = saved.inputs;
        self.direct_inputs = saved.direct_inputs;
        self.overlays = saved.overlays;
        self.dirty = saved.dirty;
        self.working_revision = saved.working_revision;
        self.evaluation = saved.evaluation;
        self.analysis = saved.analysis;
        self.recalc_generation = saved.recalc_generation;
    }

    fn next_working_revision(&mut self) -> Result<Revision, RuntimeError> {
        self.working_revision
            .checked_next()
            .ok_or_else(|| RuntimeError::InvalidState {
                reason: "session working revision overflowed".to_owned(),
            })
    }

    /// Sets one named input value through the binding's typed schema.
    ///
    /// # Errors
    ///
    /// Returns validation, shape/constraint, formula-protection, or limit
    /// errors. The previous state is left unchanged on error.
    pub fn set_input(
        &mut self,
        name: impl Into<String>,
        value: InputValue,
    ) -> Result<InputBatchOutcome, RuntimeError> {
        self.set_inputs(std::iter::once((name.into(), value)))
    }

    /// Sets a batch of named inputs atomically.
    ///
    /// All names and values are validated before any state changes. Duplicate
    /// names in one batch are rejected. Setting an unchanged value counts as
    /// unchanged and does not bump the working revision. In
    /// [`RecalcMode::Auto`] the batch triggers at most one recalculation and
    /// rolls back completely if recalculation fails.
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::UnknownInput`], [`RuntimeError::DuplicateInput`],
    /// conversion/protection errors, or limit errors; state is unchanged on
    /// error.
    pub fn set_inputs<I, N>(&mut self, inputs: I) -> Result<InputBatchOutcome, RuntimeError>
    where
        I: IntoIterator<Item = (N, InputValue)>,
        N: Into<String>,
    {
        let entries: Vec<(String, InputValue)> = inputs
            .into_iter()
            .map(|(name, value)| (name.into(), value))
            .collect();
        if entries.is_empty() {
            return Ok(InputBatchOutcome {
                applied: 0,
                unchanged: 0,
                working_revision: self.working_revision,
            });
        }
        let batch_len = entries.len() as u64;
        if batch_len > u64::from(self.options.limits.max_inputs) {
            return Err(RuntimeError::LimitExceeded {
                limit: "max_inputs",
                actual: batch_len,
                maximum: u64::from(self.options.limits.max_inputs),
            });
        }
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for (name, _) in &entries {
            if !seen.insert(name.clone()) {
                return Err(RuntimeError::DuplicateInput { name: name.clone() });
            }
        }
        for (name, value) in &entries {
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
        let mut new_inputs = self.inputs.clone();
        let mut applied = 0usize;
        let mut unchanged = 0usize;
        for (name, value) in entries {
            match new_inputs.get(&name) {
                Some(existing) if existing == &value => unchanged += 1,
                _ => {
                    applied += 1;
                    new_inputs.insert(name, value);
                }
            }
        }
        if applied == 0 {
            return Ok(InputBatchOutcome {
                applied,
                unchanged,
                working_revision: self.working_revision,
            });
        }
        let saved = self.capture_calc_state();
        self.inputs = new_inputs;
        if let Err(error) = self.rebuild_overlays() {
            self.restore_calc_state(saved);
            return Err(error);
        }
        match self.next_working_revision() {
            Ok(revision) => self.working_revision = revision,
            Err(error) => {
                self.restore_calc_state(saved);
                return Err(error);
            }
        }
        self.dirty = true;
        if self.options.recalc_mode == RecalcMode::Auto
            && let Err(error) = self.recalculate()
        {
            self.restore_calc_state(saved);
            return Err(error);
        }
        Ok(InputBatchOutcome {
            applied,
            unchanged,
            working_revision: self.working_revision,
        })
    }

    /// Reverts one named input to its base workbook value (removes its
    /// overlay). Returns `Ok(false)` if the input was not set.
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::UnknownInput`] for unknown binding names or an
    /// error if automatic recalculation fails (state is rolled back).
    pub fn revert_input(&mut self, name: &str) -> Result<bool, RuntimeError> {
        if self.manifest.input(name).is_none() {
            return Err(RuntimeError::UnknownInput {
                name: name.to_owned(),
            });
        }
        if !self.inputs.contains_key(name) {
            return Ok(false);
        }
        let saved = self.capture_calc_state();
        self.inputs.remove(name);
        if let Err(error) = self.rebuild_overlays() {
            self.restore_calc_state(saved);
            return Err(error);
        }
        match self.next_working_revision() {
            Ok(revision) => self.working_revision = revision,
            Err(error) => {
                self.restore_calc_state(saved);
                return Err(error);
            }
        }
        self.dirty = true;
        if self.options.recalc_mode == RecalcMode::Auto
            && let Err(error) = self.recalculate()
        {
            self.restore_calc_state(saved);
            return Err(error);
        }
        Ok(true)
    }

    /// Applies direct cell overlay inputs atomically (not associated with named
    /// bindings).
    ///
    /// Formula cells are rejected unless
    /// [`RuntimeOptions::allow_direct_formula_overwrite`] is enabled.
    ///
    /// # Errors
    ///
    /// Returns unknown-sheet, formula-protection, conversion, or limit errors;
    /// state is unchanged on error.
    pub fn set_cell_inputs<I>(&mut self, inputs: I) -> Result<InputBatchOutcome, RuntimeError>
    where
        I: IntoIterator<Item = CellInput>,
    {
        let entries: Vec<CellInput> = inputs.into_iter().collect();
        if entries.is_empty() {
            return Ok(InputBatchOutcome {
                applied: 0,
                unchanged: 0,
                working_revision: self.working_revision,
            });
        }
        let batch_len = entries.len() as u64;
        if batch_len > u64::from(self.options.limits.max_inputs) {
            return Err(RuntimeError::LimitExceeded {
                limit: "max_inputs",
                actual: batch_len,
                maximum: u64::from(self.options.limits.max_inputs),
            });
        }
        let system = self.date_system();
        let max_array_cells = self.options.limits.max_array_cells;
        let mut planned: Vec<((SheetId, CellAddr), InputValue)> = Vec::new();
        let mut seen_cells: BTreeSet<(SheetId, CellAddr)> = BTreeSet::new();
        for input in entries {
            let sheet_obj = self
                .base
                .workbook()
                .sheet_by_name(&input.sheet)
                .ok_or_else(|| RuntimeError::InvalidState {
                    reason: format!("unknown sheet {:?} for direct cell input", input.sheet),
                })?;
            if sheet_obj.kind() != SheetKind::Worksheet {
                return Err(RuntimeError::InvalidState {
                    reason: format!(
                        "sheet {:?} is not a worksheet for direct cell input",
                        input.sheet
                    ),
                });
            }
            let sheet_id = sheet_obj.id().clone();
            let sheet_name = sheet_obj.name().as_str().to_owned();
            let key = (sheet_id, input.cell);
            if !seen_cells.insert(key.clone()) {
                return Err(RuntimeError::DuplicateInput {
                    name: format!("{sheet_name}!{}", input.cell),
                });
            }
            if let Some(cell) = sheet_obj.data().get_compact(input.cell)
                && cell.formula().is_some()
                && !self.options.allow_direct_formula_overwrite
            {
                return Err(RuntimeError::FormulaProtected {
                    input: String::new(),
                    sheet: sheet_name,
                    cell: input.cell,
                });
            }
            let size = input_value_size_bytes(&input.value);
            if size > self.options.limits.max_input_bytes {
                return Err(RuntimeError::LimitExceeded {
                    limit: "max_input_bytes",
                    actual: size,
                    maximum: self.options.limits.max_input_bytes,
                });
            }
            convert_input_to_cells(
                &input.value,
                &BindingType::Any,
                &BindingShape::Scalar,
                &BindingConstraints::default(),
                1,
                1,
                system,
                max_array_cells,
            )
            .map_err(|error| RuntimeError::InvalidCellInput {
                sheet: sheet_name,
                cell: input.cell,
                error,
            })?;
            planned.push((key, input.value));
        }
        let mut new_direct = self.direct_inputs.clone();
        let mut applied = 0usize;
        let mut unchanged = 0usize;
        for (key, value) in planned {
            match new_direct.get(&key) {
                Some(existing) if existing == &value => unchanged += 1,
                _ => {
                    applied += 1;
                    new_direct.insert(key, value);
                }
            }
        }
        if applied == 0 {
            return Ok(InputBatchOutcome {
                applied,
                unchanged,
                working_revision: self.working_revision,
            });
        }
        let saved = self.capture_calc_state();
        self.direct_inputs = new_direct;
        if let Err(error) = self.rebuild_overlays() {
            self.restore_calc_state(saved);
            return Err(error);
        }
        match self.next_working_revision() {
            Ok(revision) => self.working_revision = revision,
            Err(error) => {
                self.restore_calc_state(saved);
                return Err(error);
            }
        }
        self.dirty = true;
        if self.options.recalc_mode == RecalcMode::Auto
            && let Err(error) = self.recalculate()
        {
            self.restore_calc_state(saved);
            return Err(error);
        }
        Ok(InputBatchOutcome {
            applied,
            unchanged,
            working_revision: self.working_revision,
        })
    }

    /// Applies one direct cell overlay input.
    ///
    /// # Errors
    ///
    /// See [`Self::set_cell_inputs`].
    pub fn set_cell_input(
        &mut self,
        sheet: impl Into<String>,
        cell: CellAddr,
        value: InputValue,
    ) -> Result<InputBatchOutcome, RuntimeError> {
        self.set_cell_inputs(std::iter::once(CellInput::new(sheet, cell, value)))
    }

    /// Applies manifest input defaults for all inputs with a default value.
    ///
    /// # Errors
    ///
    /// See [`Self::set_inputs`].
    pub fn apply_input_defaults(&mut self) -> Result<InputBatchOutcome, RuntimeError> {
        let defaults: Vec<(String, InputValue)> = self
            .manifest
            .inputs
            .iter()
            .filter_map(|input| {
                input
                    .default
                    .as_ref()
                    .map(|default| (input.name.clone(), default.clone()))
            })
            .collect();
        self.set_inputs(defaults)
    }

    // ------------------------------------------------------------------
    // Recalculation and outputs
    // ------------------------------------------------------------------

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

    /// Returns freshness metadata for an output binding.
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::UnknownOutput`] for unknown names.
    pub fn output_metadata(&self, name: &str) -> Result<OutputMetadata, RuntimeError> {
        if self.manifest.output(name).is_none() {
            return Err(RuntimeError::UnknownOutput {
                name: name.to_owned(),
            });
        }
        let is_workbook = self
            .manifest
            .output(name)
            .is_some_and(|binding| binding.target.is_workbook_target());
        Ok(OutputMetadata {
            fresh: if is_workbook {
                !self.dirty && self.evaluation.is_some()
            } else {
                self.workflow_outputs.contains_key(name)
                    || matches!(self.state, SessionState::Completed)
            },
            recalc_generation: self.recalc_generation,
            working_revision: self.working_revision,
        })
    }

    /// Reads one output binding with typed/shape/constraint conversion and
    /// freshness enforcement.
    ///
    /// In manual mode a dirty session returns [`RuntimeError::OutputStale`];
    /// call [`Self::recalculate`] first. Excel error values are returned as
    /// [`OutputValue::Error`], not errors.
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::UnknownOutput`], [`RuntimeError::OutputStale`],
    /// or [`RuntimeError::OutputConversion`].
    pub fn read_output(&self, name: &str) -> Result<OutputValue, RuntimeError> {
        let binding = self
            .manifest
            .output(name)
            .ok_or_else(|| RuntimeError::UnknownOutput {
                name: name.to_owned(),
            })?;
        if !binding.target.is_workbook_target() {
            if let Some(value) = self.workflow_outputs.get(name) {
                return Ok(value.clone());
            }
            if let crate::binding::BindingTarget::WorkflowReturn { workflow }
            | crate::binding::BindingTarget::ProcedureReturn {
                procedure: workflow,
            } = &binding.target
                && let Some(value) = self.workflow_outputs.get(workflow)
            {
                return Ok(value.clone());
            }
            if let crate::binding::BindingTarget::MessageEvent { name: event_name } =
                &binding.target
            {
                if let Some(message) = self
                    .messages
                    .iter()
                    .rev()
                    .find(|message| {
                        message
                            .title
                            .as_deref()
                            .is_some_and(|title| title.eq_ignore_ascii_case(event_name))
                    })
                    .or_else(|| {
                        (event_name.eq_ignore_ascii_case("message")
                            || event_name.eq_ignore_ascii_case("last"))
                        .then(|| self.messages.last())
                        .flatten()
                    })
                {
                    return Ok(OutputValue::Text(message.text.clone()));
                }
                if let Some(value) = self
                    .messages
                    .last()
                    .map(|message| OutputValue::Text(message.text.clone()))
                {
                    return Ok(value);
                }
            }
            return Ok(OutputValue::Empty);
        }
        if self.dirty || self.evaluation.is_none() {
            return Err(RuntimeError::OutputStale {
                output: name.to_owned(),
            });
        }
        let Some(evaluation) = self.evaluation.as_ref() else {
            return Err(RuntimeError::OutputStale {
                output: name.to_owned(),
            });
        };
        let Some(target) = self.resolved_outputs.get(name) else {
            return Err(RuntimeError::UnknownOutput {
                name: name.to_owned(),
            });
        };
        let raw = crate::validation::read_raw_output(
            self.base.workbook(),
            target,
            binding.shape,
            evaluation,
            &self.overlays,
        )
        .map_err(|error| RuntimeError::OutputConversion {
            output: name.to_owned(),
            error,
        })?;
        convert_output_value(
            raw,
            &binding.value_type,
            &binding.shape,
            &binding.constraints,
            target.rows,
            target.cols,
            self.date_system(),
        )
        .map_err(|error| RuntimeError::OutputConversion {
            output: name.to_owned(),
            error,
        })
    }

    /// Convenience alias for [`Self::read_output`].
    ///
    /// # Errors
    ///
    /// See [`Self::read_output`].
    pub fn output(&self, name: &str) -> Result<OutputValue, RuntimeError> {
        self.read_output(name)
    }

    /// Reads one output with freshness metadata.
    ///
    /// # Errors
    ///
    /// See [`Self::read_output`].
    pub fn read_output_with_metadata(&self, name: &str) -> Result<OutputRead, RuntimeError> {
        let value = self.read_output(name)?;
        let metadata = self.output_metadata(name)?;
        Ok(OutputRead {
            name: name.to_owned(),
            value,
            metadata,
        })
    }

    /// Reads every output binding in manifest order.
    ///
    /// # Errors
    ///
    /// Propagates the first output error.
    pub fn read_outputs(&self) -> Result<BTreeMap<String, OutputValue>, RuntimeError> {
        let mut outputs = BTreeMap::new();
        for output in &self.manifest.outputs {
            outputs.insert(output.name.clone(), self.read_output(&output.name)?);
        }
        Ok(outputs)
    }

    /// Returns the cached error analysis from the last recalculation.
    #[must_use]
    pub const fn error_analysis(&self) -> Option<&ErrorAnalysis> {
        self.analysis.as_ref()
    }

    /// Returns error-valued cells from the last recalculation.
    #[must_use]
    pub fn error_cells(&self) -> &[ErrorCell] {
        self.analysis
            .as_ref()
            .map_or(&[], |analysis| analysis.error_cells.as_slice())
    }

    /// Returns output error states from the last recalculation.
    #[must_use]
    pub fn output_errors(&self) -> &[crate::validation::OutputErrorState] {
        self.analysis
            .as_ref()
            .map_or(&[], |analysis| analysis.output_errors.as_slice())
    }

    /// Explains an error cell from the last recalculation.
    #[must_use]
    pub fn explain_error(&self, sheet_name: &str, cell: CellAddr) -> Option<ErrorExplanation> {
        self.analysis
            .as_ref()
            .and_then(|analysis| analysis.explain_error(sheet_name, cell))
    }

    /// Explains an output's error state from the last recalculation.
    #[must_use]
    pub fn explain_output(&self, output: &str) -> Option<ErrorExplanation> {
        self.analysis
            .as_ref()
            .and_then(|analysis| analysis.explain_output(output))
    }

    // ------------------------------------------------------------------
    // Reset, snapshots, session export
    // ------------------------------------------------------------------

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

    // ------------------------------------------------------------------
    // Introspection: dependency maps
    // ------------------------------------------------------------------

    fn bound_dependencies_by_location(&self) -> BTreeMap<CellLocation, Vec<Dependency>> {
        let mut sheet_names = BTreeMap::new();
        for sheet in self.base.workbook().sheets() {
            sheet_names.insert(sheet.id().clone(), sheet.name().as_str().to_owned());
        }
        let mut result = BTreeMap::new();
        for entry in &self.bound.formulas {
            let Some(bound_formula) = entry.result.bound.as_ref() else {
                continue;
            };
            let Some(sheet_name) = sheet_names.get(&entry.sheet_id) else {
                continue;
            };
            let location =
                CellLocation::new(entry.sheet_id.clone(), sheet_name.clone(), entry.address);
            result.insert(location, extract_dependencies(bound_formula).dependencies);
        }
        result
    }

    /// Maps each input binding name to output binding names whose values depend
    /// on it (directly or transitively), using static dependencies and the
    /// property graph.
    #[must_use]
    pub fn input_to_output_dependencies(&self) -> BTreeMap<String, Vec<String>> {
        let formula_deps = self.bound_dependencies_by_location();
        let mut map = BTreeMap::new();
        for input in &self.manifest.inputs {
            let Some(target) = self.resolved_inputs.get(&input.name) else {
                continue;
            };
            let mut impacted: BTreeSet<CellLocation> = BTreeSet::new();
            for (formula_location, deps) in &formula_deps {
                if deps
                    .iter()
                    .any(|dependency| runtime_dependency_touches_target(dependency, target))
                {
                    impacted.insert(formula_location.clone());
                }
            }
            // Also use graph impact analysis for present cells covered by the
            // input target.
            for node in self.graph.nodes_of_kind(NodeKind::Cell) {
                let Some(location) = graph_location(node) else {
                    continue;
                };
                if location.sheet_id != target.sheet_id || !target.contains(location.cell) {
                    continue;
                }
                for dependent in self.graph.transitive_dependents(&node.id) {
                    if let Some(node) = self.graph.node(&dependent)
                        && let Some(location) = graph_location(node)
                    {
                        impacted.insert(location);
                    }
                }
            }
            // Propagate from static formula dependents through the graph too.
            let direct_formulas: Vec<CellLocation> = impacted.iter().cloned().collect();
            for location in direct_formulas {
                if let Some(node_id) = self.graph.cell_node_id(&location.sheet_id, location.cell) {
                    for dependent in self.graph.transitive_dependents(node_id) {
                        if let Some(node) = self.graph.node(&dependent)
                            && let Some(dependent_location) = graph_location(node)
                        {
                            impacted.insert(dependent_location);
                        }
                    }
                }
            }
            let mut outputs = Vec::new();
            for output in &self.manifest.outputs {
                let Some(output_target) = self.resolved_outputs.get(&output.name) else {
                    continue;
                };
                let overlaps_input = output_target.overlaps(target);
                let downstream = impacted.iter().any(|location| {
                    location.sheet_id == output_target.sheet_id
                        && output_target.contains(location.cell)
                });
                if overlaps_input || downstream {
                    outputs.push(output.name.clone());
                }
            }
            map.insert(input.name.clone(), outputs);
        }
        map
    }

    /// Returns output bindings that depend on a specific input binding.
    #[must_use]
    pub fn outputs_affected_by_input(&self, input: &str) -> Vec<String> {
        self.input_to_output_dependencies()
            .remove(input)
            .unwrap_or_default()
    }

    /// Maps error cell location strings (`"Sheet1!A1"`) to affected output
    /// binding names from the last recalculation.
    #[must_use]
    pub fn error_to_affected_outputs(&self) -> BTreeMap<String, Vec<String>> {
        let mut map = BTreeMap::new();
        for cell in self.error_cells() {
            map.insert(cell.location.to_string(), cell.affected_outputs.clone());
        }
        map
    }

    // ------------------------------------------------------------------
    // Validation
    // ------------------------------------------------------------------

    /// Runs full validation using the runtime's configured validation policy
    /// and lints.
    ///
    /// # Errors
    ///
    /// Propagates recalculation/api errors (for example exhausted limits).
    pub fn validate(&mut self) -> Result<ValidationReport, RuntimeError> {
        let options = ValidationOptions {
            mode: ValidationMode::Full,
            policy: self.options.validation_policy,
            lints: self.options.lints.clone(),
        };
        self.validate_with(options)
    }

    /// Runs validation with explicit mode/policy/lints.
    ///
    /// Static-only mode never recalculates. Full mode recalculates if the
    /// session is dirty or has no current results, then includes post-calc
    /// error analysis and diagnostics.
    ///
    /// # Errors
    ///
    /// Propagates recalculation/api errors when full mode recalculates.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "public API accepts owned ValidationOptions for ergonomic callers"
    )]
    pub fn validate_with(
        &mut self,
        options: ValidationOptions,
    ) -> Result<ValidationReport, RuntimeError> {
        let mut diagnostics = collect_static_diagnostics(
            self.base.workbook(),
            &self.bound,
            &self.graph,
            &self.graph_diagnostics,
            &self.manifest,
            &self.manifest_diagnostics,
            &self.resolved_inputs,
            &self.resolved_outputs,
            &options.lints,
            &self.options.limits,
            &self.session_diagnostics,
        );
        let mut analysis = None;
        if options.mode == ValidationMode::Full {
            if self.dirty || self.evaluation.is_none() || self.analysis.is_none() {
                self.recalculate()?;
            }
            if let Some(current) = &self.analysis {
                diagnostics.extend(current.diagnostics.iter().cloned());
                analysis = Some(current.clone());
            }
        }
        Ok(ValidationReport::build(
            options.mode,
            options.policy,
            diagnostics,
            analysis,
            self.pending_inputs.clone(),
            self.pending_capabilities.clone(),
        ))
    }

    // ------------------------------------------------------------------
    // Prefilled inputs and capabilities
    // ------------------------------------------------------------------

    /// Prefills an input response keyed by request id or spec name.
    pub fn prefill_input(&mut self, key: impl Into<String>, value: InputValue) {
        self.prefilled_inputs.insert(key.into(), value);
    }

    /// Prefills a capability result keyed by request id.
    pub fn prefill_capability(&mut self, key: impl Into<String>, result: CapabilityResult) {
        self.prefilled_capabilities.insert(key.into(), result);
    }

    /// Clears all prefilled input/capability responses.
    pub fn clear_prefills(&mut self) {
        self.prefilled_inputs.clear();
        self.prefilled_capabilities.clear();
    }

    // ------------------------------------------------------------------
    // Workflows and suspend/resume
    // ------------------------------------------------------------------

    /// Registers a workflow factory under `name` with declared input specs.
    ///
    /// The factory is invoked on each `run_workflow` call to create a fresh
    /// task instance. Declared input specs are validated (unique names,
    /// definitions, defaults) and exposed via [`Self::declared_inputs`].
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::DuplicateWorkflow`] or
    /// [`RuntimeError::InvalidWorkflowSpec`].
    pub fn register_workflow<F>(
        &mut self,
        name: impl Into<String>,
        declared_inputs: Vec<InputSpec>,
        factory: F,
    ) -> Result<(), RuntimeError>
    where
        F: Fn() -> Box<dyn Workflow> + 'static,
    {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(RuntimeError::InvalidWorkflowSpec {
                reason: "workflow name cannot be empty".to_owned(),
            });
        }
        if self.workflows.contains_key(&name) {
            return Err(RuntimeError::DuplicateWorkflow { name });
        }
        let system = self.date_system();
        let mut seen = BTreeSet::new();
        for spec in &declared_inputs {
            if !seen.insert(spec.name.clone()) {
                return Err(RuntimeError::InvalidWorkflowSpec {
                    reason: format!("duplicate declared input name {:?}", spec.name),
                });
            }
            spec.validate_definition(system).map_err(|error| {
                RuntimeError::InvalidWorkflowSpec {
                    reason: format!("declared input {:?} is invalid: {error}", spec.name),
                }
            })?;
        }
        self.workflows.insert(
            name,
            RegisteredWorkflow {
                declared_inputs,
                factory: Box::new(factory),
            },
        );
        Ok(())
    }

    /// Registers a workflow without declared input metadata.
    ///
    /// # Errors
    ///
    /// See [`Self::register_workflow`].
    pub fn register_workflow_simple<F>(
        &mut self,
        name: impl Into<String>,
        factory: F,
    ) -> Result<(), RuntimeError>
    where
        F: Fn() -> Box<dyn Workflow> + 'static,
    {
        self.register_workflow(name, Vec::new(), factory)
    }

    fn outcome(&self) -> RunOutcome {
        RunOutcome {
            state: self.state,
            pending_inputs: self.pending_inputs.clone(),
            pending_capabilities: self.pending_capabilities.clone(),
            messages: self.messages.clone(),
            outputs: self.workflow_outputs.clone(),
            diagnostics: self.session_diagnostics.clone(),
        }
    }

    fn pending_diagnostics(&self) -> Vec<Diagnostic> {
        let mut diagnostics = Vec::new();
        for request in &self.pending_inputs {
            diagnostics.push(
                Diagnostic::warning(
                    codes::REQ_INPUT_REQUIRED,
                    DiagnosticCategory::Runtime,
                    format!(
                        "input required: {} (request {})",
                        request.spec.name, request.id
                    ),
                    DiagnosticLocation::input(request.spec.name.clone()),
                )
                .with_note(format!("request_id: {}", request.id)),
            );
        }
        for request in &self.pending_capabilities {
            diagnostics.push(
                Diagnostic::warning(
                    codes::CAP_REQUIRED,
                    DiagnosticCategory::Runtime,
                    format!(
                        "capability required: {} (request {})",
                        request.capability_name(),
                        request.id
                    ),
                    DiagnosticLocation::capability(request.capability_name()),
                )
                .with_note(format!("request_id: {}", request.id)),
            );
        }
        diagnostics.sort();
        diagnostics.dedup();
        diagnostics
    }

    fn refresh_pending_state(&mut self) {
        self.session_diagnostics = self.pending_diagnostics();
        self.state = if !self.pending_inputs.is_empty() {
            SessionState::InputRequired
        } else if !self.pending_capabilities.is_empty() {
            SessionState::CapabilityRequired
        } else {
            SessionState::Ready
        };
    }

    fn fail_run(&mut self, diagnostic: Diagnostic) {
        self.active_run = None;
        self.pending_inputs.clear();
        self.pending_capabilities.clear();
        self.session_diagnostics = vec![diagnostic];
        self.state = SessionState::Failed;
    }

    /// Starts a registered workflow run.
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::UnknownWorkflow`], [`RuntimeError::RunActive`]
    /// when a run is already suspended, or workflow/limit errors.
    pub fn run_workflow(&mut self, name: &str) -> Result<RunOutcome, RuntimeError> {
        if self.active_run.is_some() || self.state.is_waiting() {
            return Err(RuntimeError::RunActive {
                state: self.state.as_str(),
            });
        }
        let task = {
            let registered =
                self.workflows
                    .get(name)
                    .ok_or_else(|| RuntimeError::UnknownWorkflow {
                        name: name.to_owned(),
                    })?;
            (registered.factory)()
        };
        self.messages.clear();
        self.workflow_outputs.clear();
        self.session_diagnostics.clear();
        self.pending_inputs.clear();
        self.pending_capabilities.clear();
        self.response_history.clear();
        self.state = SessionState::Ready;
        self.active_run = Some(ActiveRun {
            workflow_name: name.to_owned(),
            task,
            responses: ResponseBatch::default(),
            http_requests: 0,
            iterations: 0,
        });
        self.drive_workflow()
    }

    fn validate_request_batch(
        &self,
        inputs: &[InputRequest],
        capabilities: &[CapabilityRequest],
        seen_history: &BTreeSet<RequestId>,
    ) -> Result<(), RuntimeError> {
        let system = self.date_system();
        let mut ids: BTreeSet<RequestId> = BTreeSet::new();
        for request in inputs {
            if request.id.as_str().trim().is_empty() {
                return Err(RuntimeError::InvalidWorkflowRequest {
                    id: request.id.to_string(),
                    reason: "request id cannot be empty".to_owned(),
                });
            }
            if !ids.insert(request.id.clone()) || seen_history.contains(&request.id) {
                return Err(RuntimeError::InvalidWorkflowRequest {
                    id: request.id.to_string(),
                    reason: "duplicate request id within run".to_owned(),
                });
            }
            request.spec.validate_definition(system).map_err(|error| {
                RuntimeError::InvalidWorkflowRequest {
                    id: request.id.to_string(),
                    reason: format!("invalid input spec: {error}"),
                }
            })?;
        }
        for request in capabilities {
            if request.id.as_str().trim().is_empty() {
                return Err(RuntimeError::InvalidWorkflowRequest {
                    id: request.id.to_string(),
                    reason: "request id cannot be empty".to_owned(),
                });
            }
            if !ids.insert(request.id.clone()) || seen_history.contains(&request.id) {
                return Err(RuntimeError::InvalidWorkflowRequest {
                    id: request.id.to_string(),
                    reason: "duplicate request id within run".to_owned(),
                });
            }
            request
                .validate_definition(&self.options.limits)
                .map_err(|reason| RuntimeError::InvalidWorkflowRequest {
                    id: request.id.to_string(),
                    reason,
                })?;
        }
        Ok(())
    }

    fn record_input_resolution(
        &mut self,
        run: &mut ActiveRun,
        request: &InputRequest,
        response: InputResponse,
    ) {
        self.response_history
            .insert(request.id.clone(), ResponseRecord::Input(response.clone()));
        run.responses.inputs.insert(request.id.clone(), response);
    }

    fn record_capability_resolution(
        &mut self,
        run: &mut ActiveRun,
        request: &CapabilityRequest,
        result: CapabilityResult,
    ) {
        self.response_history.insert(
            request.id.clone(),
            ResponseRecord::Capability(result.clone()),
        );
        run.responses
            .capabilities
            .insert(request.id.clone(), result);
    }

    fn drive_workflow(&mut self) -> Result<RunOutcome, RuntimeError> {
        let max_iterations = self.options.max_workflow_iterations.max(1);
        for _ in 0..max_iterations {
            let Some(mut run) = self.active_run.take() else {
                return Err(RuntimeError::NoActiveRun);
            };
            let mut context = WorkflowContext {
                responses: &run.responses,
                emitted_messages: Vec::new(),
                emitted_outputs: BTreeMap::new(),
            };
            let step = run.task.step(&mut context);
            let WorkflowContext {
                responses: _,
                emitted_messages,
                emitted_outputs,
            } = context;
            run.responses = ResponseBatch::default();
            run.iterations = run.iterations.saturating_add(1);

            if self.messages.len().saturating_add(emitted_messages.len())
                > self.options.max_messages
            {
                self.fail_run(Diagnostic::error(
                    codes::LIMIT_EXCEEDED,
                    DiagnosticCategory::Limit,
                    format!("message limit {} exceeded", self.options.max_messages),
                    DiagnosticLocation::input(format!("workflow:{}", run.workflow_name)),
                ));
                return Err(RuntimeError::MessageLimitExceeded {
                    maximum: self.options.max_messages,
                });
            }
            self.messages.extend(emitted_messages);
            self.workflow_outputs.extend(emitted_outputs);

            match step {
                WorkflowStep::Completed => {
                    self.active_run = None;
                    self.pending_inputs.clear();
                    self.pending_capabilities.clear();
                    self.session_diagnostics.clear();
                    self.state = SessionState::Completed;
                    return Ok(self.outcome());
                }
                WorkflowStep::Failed { code, message } => {
                    let code = code.unwrap_or_else(|| codes::REQ_WORKFLOW_FAILED.to_owned());
                    self.fail_run(
                        Diagnostic::error(
                            code,
                            DiagnosticCategory::Runtime,
                            message,
                            DiagnosticLocation::input(format!("workflow:{}", run.workflow_name)),
                        )
                        .with_note("workflow failed"),
                    );
                    return Ok(self.outcome());
                }
                WorkflowStep::Suspend {
                    inputs,
                    capabilities,
                } => {
                    if inputs.is_empty() && capabilities.is_empty() {
                        self.fail_run(Diagnostic::error(
                            codes::REQ_INVALID_REQUEST,
                            DiagnosticCategory::Runtime,
                            "workflow suspended without any requests",
                            DiagnosticLocation::input(format!("workflow:{}", run.workflow_name)),
                        ));
                        return Err(RuntimeError::InvalidWorkflowSpec {
                            reason: "workflow suspended without any requests".to_owned(),
                        });
                    }
                    let history_ids: BTreeSet<RequestId> =
                        self.response_history.keys().cloned().collect();
                    if let Err(error) =
                        self.validate_request_batch(&inputs, &capabilities, &history_ids)
                    {
                        self.fail_run(Diagnostic::error(
                            codes::REQ_INVALID_REQUEST,
                            DiagnosticCategory::Runtime,
                            error.to_string(),
                            DiagnosticLocation::input(format!("workflow:{}", run.workflow_name)),
                        ));
                        return Err(error);
                    }
                    let http_new = capabilities
                        .iter()
                        .filter(|request| matches!(request.kind, CapabilityKind::Http(_)))
                        .count() as u32;
                    run.http_requests = run.http_requests.saturating_add(http_new);
                    if run.http_requests > self.options.limits.max_network_requests {
                        let actual = u64::from(run.http_requests);
                        let maximum = u64::from(self.options.limits.max_network_requests);
                        self.fail_run(Diagnostic::error(
                            codes::LIMIT_EXCEEDED,
                            DiagnosticCategory::Limit,
                            format!(
                                "network capability request limit exceeded: {actual} > {maximum}"
                            ),
                            DiagnosticLocation::capability("http"),
                        ));
                        return Err(RuntimeError::LimitExceeded {
                            limit: "max_network_requests",
                            actual,
                            maximum,
                        });
                    }

                    let mut unresolved_inputs = Vec::new();
                    let mut unresolved_capabilities = Vec::new();
                    let system = self.date_system();
                    let max_input_bytes = self.options.limits.max_input_bytes;

                    for request in inputs {
                        let prefilled = self
                            .prefilled_inputs
                            .get(request.id.as_str())
                            .or_else(|| self.prefilled_inputs.get(&request.spec.name))
                            .cloned();
                        let resolved_value = if let Some(value) = prefilled {
                            Some(value)
                        } else if let Some(provider) = self.host_provider.as_mut() {
                            provider
                                .provide_input(&request)
                                .map(|response| response.value)
                        } else {
                            None
                        };
                        if let Some(value) = resolved_value {
                            let size = input_value_size_bytes(&value);
                            if size > max_input_bytes {
                                let diagnostic = Diagnostic::error(
                                    codes::LIMIT_EXCEEDED,
                                    DiagnosticCategory::Limit,
                                    format!(
                                        "input response for {} exceeds max_input_bytes: {size} > {max_input_bytes}",
                                        request.id
                                    ),
                                    DiagnosticLocation::input(request.spec.name.clone()),
                                );
                                self.fail_run(diagnostic);
                                return Err(RuntimeError::LimitExceeded {
                                    limit: "max_input_bytes",
                                    actual: size,
                                    maximum: max_input_bytes,
                                });
                            }
                            let response = match request.validate_response(value, system) {
                                Ok(response) => response,
                                Err(error) => {
                                    self.fail_run(Diagnostic::error(
                                        codes::REQ_INVALID_RESPONSE,
                                        DiagnosticCategory::Runtime,
                                        format!(
                                            "invalid prefilled/host response for {}: {error}",
                                            request.id
                                        ),
                                        DiagnosticLocation::input(request.spec.name.clone()),
                                    ));
                                    return Err(RuntimeError::InvalidResponse {
                                        id: request.id.to_string(),
                                        error,
                                    });
                                }
                            };
                            self.record_input_resolution(&mut run, &request, response);
                        } else {
                            unresolved_inputs.push(request);
                        }
                    }

                    for request in capabilities {
                        let prefilled = self
                            .prefilled_capabilities
                            .get(request.id.as_str())
                            .cloned();
                        let resolved_result = if let Some(result) = prefilled {
                            Some(result)
                        } else if let Some(provider) = self.host_provider.as_mut() {
                            provider.resolve_capability(&request)
                        } else {
                            None
                        };
                        if let Some(result) = resolved_result {
                            if let Err(reason) = result.validate_for(&request, &self.options.limits)
                            {
                                self.fail_run(Diagnostic::error(
                                    codes::CAP_INVALID_RESPONSE,
                                    DiagnosticCategory::Capability,
                                    format!(
                                        "invalid prefilled/host capability result for {}: {reason}",
                                        request.id
                                    ),
                                    DiagnosticLocation::capability(request.capability_name()),
                                ));
                                return Err(RuntimeError::InvalidCapabilityResponse {
                                    id: request.id.to_string(),
                                    reason,
                                });
                            }
                            self.record_capability_resolution(&mut run, &request, result);
                        } else {
                            unresolved_capabilities.push(request);
                        }
                    }

                    if unresolved_inputs.is_empty() && unresolved_capabilities.is_empty() {
                        self.active_run = Some(run);
                        continue;
                    }
                    self.pending_inputs = unresolved_inputs;
                    self.pending_capabilities = unresolved_capabilities;
                    self.active_run = Some(run);
                    self.refresh_pending_state();
                    return Ok(self.outcome());
                }
            }
        }
        let workflow_label = self
            .active_run
            .as_ref()
            .map_or_else(|| "workflow".to_owned(), |run| run.workflow_name.clone());
        self.fail_run(Diagnostic::error(
            codes::LIMIT_EXCEEDED,
            DiagnosticCategory::Limit,
            format!(
                "workflow iteration limit {} exceeded",
                self.options.max_workflow_iterations
            ),
            DiagnosticLocation::input(format!("workflow:{workflow_label}")),
        ));
        Err(RuntimeError::WorkflowIterationLimitExceeded {
            limit: self.options.max_workflow_iterations,
        })
    }

    fn find_pending_input(&self, id: &RequestId) -> Option<&InputRequest> {
        self.pending_inputs.iter().find(|request| &request.id == id)
    }

    fn find_pending_capability(&self, id: &RequestId) -> Option<&CapabilityRequest> {
        self.pending_capabilities
            .iter()
            .find(|request| &request.id == id)
    }

    /// Supplies one input response for a pending input request.
    ///
    /// # Errors
    ///
    /// See [`Self::provide_inputs`].
    pub fn provide_input(&mut self, response: InputResponse) -> Result<RunOutcome, RuntimeError> {
        self.provide_inputs(std::iter::once(response))
    }

    /// Supplies a batch of input responses atomically.
    ///
    /// Every response is validated against the matching pending request before
    /// any state changes. Unknown, wrong-kind, duplicate, already-resolved
    /// conflicting, or invalid responses fail without mutating state. Repeating
    /// an identical response that was already resolved in the current run is
    /// idempotent. When all pending requests (inputs and capabilities) are
    /// resolved, the workflow resumes; otherwise the session stays suspended.
    ///
    /// # Errors
    ///
    /// Returns request-protocol errors ([`RuntimeError::UnknownRequest`],
    /// [`RuntimeError::RequestKindMismatch`],
    /// [`RuntimeError::RequestAlreadyResolved`], [`RuntimeError::DuplicateResponse`],
    /// [`RuntimeError::InvalidResponse`]) or limit errors; state is unchanged
    /// on validation errors.
    pub fn provide_inputs<I>(&mut self, responses: I) -> Result<RunOutcome, RuntimeError>
    where
        I: IntoIterator<Item = InputResponse>,
    {
        let responses: Vec<InputResponse> = responses.into_iter().collect();
        if responses.is_empty() {
            if self.active_run.is_some() {
                return Ok(self.outcome());
            }
            return Err(RuntimeError::NoActiveRun);
        }
        let system = self.date_system();
        let mut seen: BTreeSet<RequestId> = BTreeSet::new();
        let mut planned: Vec<(RequestId, InputResponse)> = Vec::new();
        let mut idempotent_only = true;
        for response in &responses {
            if !seen.insert(response.id.clone()) {
                return Err(RuntimeError::DuplicateResponse {
                    id: response.id.to_string(),
                });
            }
            if let Some(request) = self.find_pending_input(&response.id) {
                let size = input_value_size_bytes(&response.value);
                if size > self.options.limits.max_input_bytes {
                    return Err(RuntimeError::LimitExceeded {
                        limit: "max_input_bytes",
                        actual: size,
                        maximum: self.options.limits.max_input_bytes,
                    });
                }
                let validated = request
                    .validate_response(response.value.clone(), system)
                    .map_err(|error| RuntimeError::InvalidResponse {
                        id: response.id.to_string(),
                        error,
                    })?;
                planned.push((response.id.clone(), validated));
                idempotent_only = false;
                continue;
            }
            if self.find_pending_capability(&response.id).is_some() {
                return Err(RuntimeError::RequestKindMismatch {
                    id: response.id.to_string(),
                    expected: "capability",
                });
            }
            match self.response_history.get(&response.id) {
                Some(ResponseRecord::Input(existing)) => {
                    if existing.value == response.value {
                        continue;
                    }
                    return Err(RuntimeError::RequestAlreadyResolved {
                        id: response.id.to_string(),
                    });
                }
                Some(ResponseRecord::Capability(_)) => {
                    return Err(RuntimeError::RequestKindMismatch {
                        id: response.id.to_string(),
                        expected: "capability",
                    });
                }
                Some(ResponseRecord::DeclinedInput | ResponseRecord::DeclinedCapability) => {
                    return Err(RuntimeError::RequestAlreadyResolved {
                        id: response.id.to_string(),
                    });
                }
                None => {
                    return Err(RuntimeError::UnknownRequest {
                        id: response.id.to_string(),
                    });
                }
            }
        }
        if planned.is_empty() {
            if idempotent_only && self.active_run.is_some() {
                return Ok(self.outcome());
            }
            return Ok(self.outcome());
        }
        let Some(run) = self.active_run.as_mut() else {
            return Err(RuntimeError::NoActiveRun);
        };
        for (id, response) in planned {
            self.pending_inputs.retain(|request| request.id != id);
            self.response_history
                .insert(id.clone(), ResponseRecord::Input(response.clone()));
            run.responses.inputs.insert(id, response);
        }
        if self.pending_inputs.is_empty() && self.pending_capabilities.is_empty() {
            self.drive_workflow()
        } else {
            self.refresh_pending_state();
            Ok(self.outcome())
        }
    }

    /// Supplies one capability response for a pending capability request.
    ///
    /// # Errors
    ///
    /// See [`Self::provide_capability_results`].
    pub fn provide_capability_result(
        &mut self,
        id: impl Into<RequestId>,
        result: CapabilityResult,
    ) -> Result<RunOutcome, RuntimeError> {
        let id = id.into();
        self.provide_capability_results(std::iter::once((id, result)))
    }

    /// Supplies capability results atomically.
    ///
    /// Results are validated for kind compatibility and configured limits
    /// before any state changes. Repeated identical results are idempotent.
    ///
    /// # Errors
    ///
    /// Returns request-protocol or capability validation errors; state is
    /// unchanged on validation failure.
    pub fn provide_capability_results<I>(&mut self, results: I) -> Result<RunOutcome, RuntimeError>
    where
        I: IntoIterator<Item = (RequestId, CapabilityResult)>,
    {
        let results: Vec<(RequestId, CapabilityResult)> = results.into_iter().collect();
        if results.is_empty() {
            if self.active_run.is_some() {
                return Ok(self.outcome());
            }
            return Err(RuntimeError::NoActiveRun);
        }
        let mut seen: BTreeSet<RequestId> = BTreeSet::new();
        let mut planned: Vec<(RequestId, CapabilityResult)> = Vec::new();
        for (id, result) in &results {
            if !seen.insert(id.clone()) {
                return Err(RuntimeError::DuplicateResponse { id: id.to_string() });
            }
            if let Some(request) = self.find_pending_capability(id) {
                result
                    .validate_for(request, &self.options.limits)
                    .map_err(|reason| RuntimeError::InvalidCapabilityResponse {
                        id: id.to_string(),
                        reason,
                    })?;
                planned.push((id.clone(), result.clone()));
                continue;
            }
            if self.find_pending_input(id).is_some() {
                return Err(RuntimeError::RequestKindMismatch {
                    id: id.to_string(),
                    expected: "input",
                });
            }
            match self.response_history.get(id) {
                Some(ResponseRecord::Capability(existing)) => {
                    if existing == result {
                        continue;
                    }
                    return Err(RuntimeError::RequestAlreadyResolved { id: id.to_string() });
                }
                Some(ResponseRecord::Input(_)) => {
                    return Err(RuntimeError::RequestKindMismatch {
                        id: id.to_string(),
                        expected: "input",
                    });
                }
                Some(ResponseRecord::DeclinedInput | ResponseRecord::DeclinedCapability) => {
                    return Err(RuntimeError::RequestAlreadyResolved { id: id.to_string() });
                }
                None => {
                    return Err(RuntimeError::UnknownRequest { id: id.to_string() });
                }
            }
        }
        if planned.is_empty() {
            return Ok(self.outcome());
        }
        let Some(run) = self.active_run.as_mut() else {
            return Err(RuntimeError::NoActiveRun);
        };
        for (id, result) in planned {
            self.pending_capabilities.retain(|request| request.id != id);
            self.response_history
                .insert(id.clone(), ResponseRecord::Capability(result.clone()));
            run.responses.capabilities.insert(id, result);
        }
        if self.pending_inputs.is_empty() && self.pending_capabilities.is_empty() {
            self.drive_workflow()
        } else {
            self.refresh_pending_state();
            Ok(self.outcome())
        }
    }

    /// Declines a pending input request, resuming the workflow with a declined
    /// marker for the request (observed via
    /// [`WorkflowContext::was_declined`]).
    ///
    /// Repeating the same decline is idempotent.
    ///
    /// # Errors
    ///
    /// Returns unknown/kind/conflict errors without mutating state on error.
    pub fn decline_input(&mut self, id: impl Into<RequestId>) -> Result<RunOutcome, RuntimeError> {
        let id = id.into();
        if self.find_pending_input(&id).is_none() {
            if self.find_pending_capability(&id).is_some() {
                return Err(RuntimeError::RequestKindMismatch {
                    id: id.to_string(),
                    expected: "capability",
                });
            }
            return match self.response_history.get(&id) {
                Some(ResponseRecord::DeclinedInput) => Ok(self.outcome()),
                Some(ResponseRecord::DeclinedCapability) => {
                    Err(RuntimeError::RequestKindMismatch {
                        id: id.to_string(),
                        expected: "capability",
                    })
                }
                Some(_) => Err(RuntimeError::RequestAlreadyResolved { id: id.to_string() }),
                None => Err(RuntimeError::UnknownRequest { id: id.to_string() }),
            };
        }
        let Some(run) = self.active_run.as_mut() else {
            return Err(RuntimeError::NoActiveRun);
        };
        self.pending_inputs.retain(|request| request.id != id);
        self.response_history
            .insert(id.clone(), ResponseRecord::DeclinedInput);
        run.responses.declined.insert(id);
        if self.pending_inputs.is_empty() && self.pending_capabilities.is_empty() {
            self.drive_workflow()
        } else {
            self.refresh_pending_state();
            Ok(self.outcome())
        }
    }

    /// Declines a pending capability request (observed via
    /// [`WorkflowContext::was_declined`]).
    ///
    /// # Errors
    ///
    /// Returns unknown/kind/conflict errors without mutating state on error.
    pub fn decline_capability(
        &mut self,
        id: impl Into<RequestId>,
    ) -> Result<RunOutcome, RuntimeError> {
        let id = id.into();
        if self.find_pending_capability(&id).is_none() {
            if self.find_pending_input(&id).is_some() {
                return Err(RuntimeError::RequestKindMismatch {
                    id: id.to_string(),
                    expected: "input",
                });
            }
            return match self.response_history.get(&id) {
                Some(ResponseRecord::DeclinedCapability) => Ok(self.outcome()),
                Some(ResponseRecord::DeclinedInput) => Err(RuntimeError::RequestKindMismatch {
                    id: id.to_string(),
                    expected: "input",
                }),
                Some(_) => Err(RuntimeError::RequestAlreadyResolved { id: id.to_string() }),
                None => Err(RuntimeError::UnknownRequest { id: id.to_string() }),
            };
        }
        let Some(run) = self.active_run.as_mut() else {
            return Err(RuntimeError::NoActiveRun);
        };
        self.pending_capabilities.retain(|request| request.id != id);
        self.response_history
            .insert(id.clone(), ResponseRecord::DeclinedCapability);
        run.responses.declined.insert(id);
        if self.pending_inputs.is_empty() && self.pending_capabilities.is_empty() {
            self.drive_workflow()
        } else {
            self.refresh_pending_state();
            Ok(self.outcome())
        }
    }

    /// Cancels an active workflow run, clears pending requests/responses, and
    /// returns the session to `Ready`. Emitted messages and outputs remain
    /// observable until the next run/reset.
    ///
    /// # Errors
    ///
    /// Returns an error only for invalid state.
    pub fn cancel(&mut self) -> Result<RunOutcome, RuntimeError> {
        self.active_run = None;
        self.pending_inputs.clear();
        self.pending_capabilities.clear();
        self.response_history.clear();
        self.session_diagnostics.clear();
        self.state = SessionState::Ready;
        Ok(self.outcome())
    }

    /// Convenience alias for [`Self::cancel`].
    ///
    /// # Errors
    ///
    /// See [`Self::cancel`].
    pub fn cancel_run(&mut self) -> Result<RunOutcome, RuntimeError> {
        self.cancel()
    }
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
