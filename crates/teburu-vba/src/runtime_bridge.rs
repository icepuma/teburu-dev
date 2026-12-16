//! Runtime/facade VBA integration: attach a read-only VBA project to a
//! `teburu-runtime` session and invoke macros/events through the shared
//! workflow state machine, typed input/capability protocol, limits, messages,
//! diagnostics, and transactional document edits.
//!
//! # Behaviour
//!
//! - Macros and events are **explicit only**; attaching/restoring a project
//!   never runs `Workbook_Open` or any other procedure.
//! - Protected projects require the host-supplied password; wrong/missing
//!   passwords return a typed [`VbaAttachError::Project`] without modifying the
//!   in-memory project bytes (the source `vbaProject.bin` is never mutated).
//! - The VBA object model is backed by [`RuntimeWorkbookHost`], a lossless
//!   `WorkbookDocument` + `teburu-calc` host. Range/Cells/Areas reads/writes,
//!   formulas, clears, names/tables reads, `Evaluate`, `WorksheetFunction`, and
//!   recalculation work; unrepresentable V3 metadata/structural edits fail
//!   closed with `vba.object.unrepresentable`.
//! - Pending prompts, messages, UserForms, VFS/HTTP/environment/clipboard/
//!   host-object/external-data/file-picker/host-control requests suspend
//!   through `teburu-runtime`'s `InputRequired`/`CapabilityRequired` states
//!   and are resolved by `provide_inputs` / `provide_capability_results` /
//!   `decline_*` / `cancel`.
//! - Cell edits are transactional: they are committed to the runtime document
//!   only when the macro/event completes successfully; failures and
//!   cancellations discard working edits by reloading the committed document.

mod inventory;
mod snapshot;

pub use inventory::{
    VbaDiagnosticInfo, VbaDiagnosticSeverity, VbaEventProcedureInfo, VbaFormInfo, VbaInventory,
    VbaModuleInfo, VbaParameterInfo, VbaProcedureInfo, VbaWarningInfo,
};
use snapshot::{
    build_interpreter, evaluated_map, overlay_map, reload_host, set_host_cached_values,
    set_host_overlays,
};
pub use snapshot::{diagnostics_for_outcome, pending_capability_ids, pending_input_ids};

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;
use std::rc::Rc;

use teburu_core::diagnostic::Diagnostic;
use teburu_core::document::WorkbookDocument;
use teburu_core::limits::Limits;
use teburu_runtime::errors::RuntimeError as RtRuntimeError;
use teburu_runtime::runtime::{
    RecalcMode, RunOutcome, SessionState as RuntimeSessionState, WorkbookRuntime, Workflow,
    WorkflowContext, WorkflowStep,
};

use crate::capability::{CapabilityRequest, InteractionReply, PendingInteraction};
use crate::error::VbaError;
use crate::events::{EventLimits, WorkbookEvent};
use crate::forms::{FormDefinition, FormDesignerError, parse_project_forms};
use crate::interpreter::{ExecutionLimits, Interpreter, Program};
use crate::module::{ModuleKind, PassMode, ProcedureKind, Visibility};
use crate::parser::{ParseError, ParserLimits};
use crate::project::VbaProject;
use crate::resume::{
    ExecutionReport, SessionOutcome, SessionState as VbaSessionState, SessionStateSnapshot,
    VbaSession,
};
use crate::runtime_host::RuntimeWorkbookHost;
use crate::runtime_protocol::{
    DeferAllHost, RuntimePendingRequest, capability_result_from_runtime, execution_event_message,
    input_response_to_reply, pending_to_runtime_request, vba_value_to_output,
};
use crate::symbols::{SymbolDiagnostic, SymbolSeverity};
use crate::value::Value;

/// Reserved runtime workflow name used for VBA macro/event tasks.
pub const VBA_MACRO_WORKFLOW: &str = "teburu.vba.macro";

/// Error returned while attaching a VBA project to a runtime.
#[derive(Debug, Clone, PartialEq)]
pub enum VbaAttachError {
    /// Project container/metadata/protection parsing or password check failed.
    Project(VbaError),
    /// VBA source compilation failed.
    Parse(ParseError),
    /// Synthetic UserForm designer parsing failed.
    Forms(FormDesignerError),
}

impl fmt::Display for VbaAttachError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Project(error) => write!(formatter, "VBA project error: {error}"),
            Self::Parse(error) => write!(formatter, "VBA parse error: {error}"),
            Self::Forms(error) => write!(formatter, "VBA form designer error: {error}"),
        }
    }
}

impl std::error::Error for VbaAttachError {}

impl From<VbaError> for VbaAttachError {
    fn from(error: VbaError) -> Self {
        Self::Project(error)
    }
}

impl From<ParseError> for VbaAttachError {
    fn from(error: ParseError) -> Self {
        Self::Parse(error)
    }
}

impl From<FormDesignerError> for VbaAttachError {
    fn from(error: FormDesignerError) -> Self {
        Self::Forms(error)
    }
}

/// Options for attaching a VBA project to a runtime session.
#[derive(Debug, Clone)]
pub struct VbaAttachOptions {
    /// Host-supplied project password for protected projects (no cracking).
    pub password: Option<String>,
    /// Limits used when parsing the CFB/MS-OVBA container.
    pub parse_limits: Limits,
    /// Parser limits for compiling module sources.
    pub parser_limits: ParserLimits,
    /// Execution fuel/limits for macro runs.
    pub execution_limits: ExecutionLimits,
    /// Event nesting/handler limits.
    pub event_limits: EventLimits,
    /// Maximum resume transitions per macro run.
    pub max_resumes: usize,
    /// Deterministic host time/locale/RNG/code-page configuration. All host
    /// interactions are deferred through the runtime protocol.
    pub host: DeferAllHost,
    /// Enables the built-in sandbox-safe `CreateObject` factories.
    pub enable_default_factories: bool,
    /// Initial `Application.EnableEvents` value.
    pub enable_events: bool,
}

impl Default for VbaAttachOptions {
    fn default() -> Self {
        Self {
            password: None,
            parse_limits: Limits::default(),
            parser_limits: ParserLimits::default(),
            execution_limits: ExecutionLimits::from(&Limits::default()),
            event_limits: EventLimits::default(),
            max_resumes: 1024,
            host: DeferAllHost::default(),
            enable_default_factories: false,
            enable_events: true,
        }
    }
}

impl VbaAttachOptions {
    /// Sets the project password.
    #[must_use]
    pub fn with_password(mut self, password: impl Into<String>) -> Self {
        self.password = Some(password.into());
        self
    }

    /// Sets execution limits.
    #[must_use]
    pub fn with_execution_limits(mut self, limits: ExecutionLimits) -> Self {
        self.execution_limits = limits;
        self
    }

    /// Sets event limits.
    #[must_use]
    pub fn with_event_limits(mut self, limits: EventLimits) -> Self {
        self.event_limits = limits;
        self
    }

    /// Enables/disables built-in sandbox-safe object factories.
    #[must_use]
    pub const fn with_default_factories(mut self, enabled: bool) -> Self {
        self.enable_default_factories = enabled;
        self
    }

    /// Sets initial `Application.EnableEvents`.
    #[must_use]
    pub const fn with_events_enabled(mut self, enabled: bool) -> Self {
        self.enable_events = enabled;
        self
    }

    /// Sets the deterministic host clock/locale/RNG/code-page config.
    #[must_use]
    pub fn with_host(mut self, host: DeferAllHost) -> Self {
        self.host = host;
        self
    }
}

/// Per-run macro options.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct VbaRunOptions {
    /// Optional execution limit override for this run.
    pub execution_limits: Option<ExecutionLimits>,
    /// Optional resume-count override for this run.
    pub max_resumes: Option<usize>,
}

impl VbaRunOptions {
    /// Creates default run options.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets execution limits for the run.
    #[must_use]
    pub fn with_execution_limits(mut self, limits: ExecutionLimits) -> Self {
        self.execution_limits = Some(limits);
        self
    }

    /// Sets the maximum resume count for the run.
    #[must_use]
    pub const fn with_max_resumes(mut self, max_resumes: usize) -> Self {
        self.max_resumes = Some(max_resumes);
        self
    }
}

enum VbaTaskState {
    Procedure { name: String, args: Vec<Value> },
    Event { event: WorkbookEvent },
}

enum WorkflowPending {
    Input {
        id: String,
        pending: PendingInteraction,
    },
    Capability {
        id: String,
        request: CapabilityRequest,
    },
}

struct VbaShared {
    session: Option<VbaSession>,
    program: Program,
    forms: Vec<FormDefinition>,
    options: VbaAttachOptions,
    task: Option<VbaTaskState>,
    pre_run_document: Option<WorkbookDocument>,
    pending_commit_document: Option<WorkbookDocument>,
    pending_rollback: bool,
    restored_start: bool,
    last_report: Option<ExecutionReport>,
    next_run_options: VbaRunOptions,
}

struct VbaWorkflow {
    shared: Rc<RefCell<VbaShared>>,
    emitted_events: usize,
    pending: Option<WorkflowPending>,
    started: bool,
}

impl VbaWorkflow {
    fn new(shared: Rc<RefCell<VbaShared>>) -> Self {
        Self {
            shared,
            emitted_events: 0,
            pending: None,
            started: false,
        }
    }

    fn fail(&self, code: &'static str, message: impl Into<String>) -> WorkflowStep {
        WorkflowStep::Failed {
            code: Some(code.to_string()),
            message: message.into(),
        }
    }

    fn process_outcome(
        &mut self,
        outcome: SessionOutcome,
        context: &mut WorkflowContext<'_>,
    ) -> WorkflowStep {
        let report = outcome.report().clone();
        let _ = &self.shared;
        emit_new_messages(&report, &mut self.emitted_events, context);
        {
            let mut shared = self.shared.borrow_mut();
            shared.last_report = Some(report.clone());
        }
        match outcome {
            SessionOutcome::Completed(_) => {
                let mut shared = self.shared.borrow_mut();
                if let Some(session) = shared.session.as_ref() {
                    shared.pending_commit_document = session
                        .interpreter()
                        .object_model()
                        .host()
                        .document_snapshot();
                }
                let result = report.result.as_ref().map(vba_value_to_output);
                if let Some(result) = result {
                    context.set_output("result", result);
                }
                WorkflowStep::Completed
            }
            SessionOutcome::Failed(report) => {
                let mut shared = self.shared.borrow_mut();
                shared.pending_rollback = true;
                let (code, message) = match &report.error {
                    Some(error) => (error.code().to_string(), error.to_string()),
                    None => (
                        "vba.runtime.failed".to_string(),
                        "VBA execution failed without an error detail".to_string(),
                    ),
                };
                WorkflowStep::Failed {
                    code: Some(code),
                    message,
                }
            }
            SessionOutcome::InputRequired { pending, report } => {
                let _ = report;
                let origin = shared_origin(&self.shared);
                match pending_to_runtime_request(&pending, origin.as_deref()) {
                    Ok(RuntimePendingRequest::Input(request)) => {
                        self.pending = Some(WorkflowPending::Input {
                            id: pending.id.clone(),
                            pending,
                        });
                        WorkflowStep::request_input(request)
                    }
                    Ok(RuntimePendingRequest::Capability(request)) => {
                        let Some(vba_request) = pending_capability_request(&pending) else {
                            return self.fail(
                                "vba.protocol.invalid_state",
                                "capability pending interaction has no capability request",
                            );
                        };
                        self.pending = Some(WorkflowPending::Capability {
                            id: pending.id.clone(),
                            request: vba_request,
                        });
                        WorkflowStep::request_capability(request)
                    }
                    Err(error) => self.fail(error.code, error.message),
                }
            }
        }
    }

    fn handle_response(&mut self, context: &mut WorkflowContext<'_>) -> WorkflowStep {
        let Some(pending) = self.pending.take() else {
            return self.fail(
                "vba.protocol.invalid_state",
                "VBA workflow resumed without a pending interaction",
            );
        };
        let (id, declined, input_response, capability_result) = match &pending {
            WorkflowPending::Input { id, .. } => (
                id.clone(),
                context.was_declined(id),
                context.input(id).cloned(),
                None,
            ),
            WorkflowPending::Capability { id, .. } => (
                id.clone(),
                context.was_declined(id),
                None,
                context.capability(id).cloned(),
            ),
        };
        let mut shared = self.shared.borrow_mut();
        let Some(session) = shared.session.as_mut() else {
            return self.fail("vba.protocol.not_attached", "VBA project is not attached");
        };
        let resumed = if declined {
            session.decline()
        } else {
            match pending {
                WorkflowPending::Input { pending, .. } => {
                    let Some(response) = input_response else {
                        return self.fail(
                            "vba.protocol.missing_response",
                            format!("missing input response for request {id}"),
                        );
                    };
                    match input_response_to_reply(&pending, &response) {
                        Ok(reply) => session.resume(reply),
                        Err(error) => {
                            return self.fail(error.code, error.message);
                        }
                    }
                }
                WorkflowPending::Capability { request, .. } => {
                    let Some(result) = capability_result else {
                        return self.fail(
                            "vba.protocol.missing_response",
                            format!("missing capability result for request {id}"),
                        );
                    };
                    match capability_result_from_runtime(&request, &result) {
                        Ok(vba_result) => session.resume(InteractionReply::Capability(vba_result)),
                        Err(error) => {
                            return self.fail(error.code, error.message);
                        }
                    }
                }
            }
        };
        drop(shared);
        match resumed {
            Ok(outcome) => self.process_outcome(outcome, context),
            Err(error) => self.fail(error.code(), error.to_string()),
        }
    }
}

fn pending_capability_request(pending: &PendingInteraction) -> Option<CapabilityRequest> {
    match &pending.kind {
        crate::capability::PendingInteractionKind::Capability(request) => Some(request.clone()),
        _ => None,
    }
}

fn shared_origin(shared: &Rc<RefCell<VbaShared>>) -> Option<String> {
    let _ = shared.borrow();
    Some("vba.macro".to_string())
}

fn emit_new_messages(
    report: &ExecutionReport,
    emitted_events: &mut usize,
    context: &mut WorkflowContext<'_>,
) {
    let total = report.events.len();
    if total < *emitted_events {
        *emitted_events = total;
        return;
    }
    for event in &report.events[*emitted_events..] {
        if let Some(message) = execution_event_message(event) {
            context.emit_message(message);
        }
    }
    *emitted_events = total;
}

impl Workflow for VbaWorkflow {
    fn step(&mut self, context: &mut WorkflowContext<'_>) -> WorkflowStep {
        if self.started {
            return self.handle_response(context);
        }
        self.started = true;
        let restored = {
            let shared = self.shared.borrow();
            shared.restored_start
        };
        if restored {
            let outcome = {
                let mut shared = self.shared.borrow_mut();
                shared.restored_start = false;
                let Some(session) = shared.session.as_ref() else {
                    return self.fail("vba.protocol.not_attached", "VBA project is not attached");
                };
                let state = session.state();
                let report = session.report().clone();
                match state {
                    VbaSessionState::InputRequired => match session.pending().cloned() {
                        Some(pending) => SessionOutcome::InputRequired { pending, report },
                        None => {
                            return self.fail(
                                "vba.session.invalid_snapshot",
                                "waiting snapshot has no pending interaction",
                            );
                        }
                    },
                    VbaSessionState::Completed => SessionOutcome::Completed(report),
                    VbaSessionState::Failed | VbaSessionState::Cancelled => {
                        SessionOutcome::Failed(report)
                    }
                    VbaSessionState::Ready => {
                        return self.fail(
                            "vba.protocol.invalid_state",
                            "restored ready snapshot has no active task",
                        );
                    }
                }
            };
            // Restored Completed reports must not overwrite the committed
            // runtime document with the pre-run host snapshot.
            if matches!(outcome, SessionOutcome::Completed(_)) {
                let mut shared = self.shared.borrow_mut();
                shared.last_report = Some(outcome.report().clone());
                emit_new_messages(outcome.report(), &mut self.emitted_events, context);
                if let Some(result) = outcome.report().result.as_ref() {
                    context.set_output("result", vba_value_to_output(result));
                }
                return WorkflowStep::Completed;
            }
            return self.process_outcome(outcome, context);
        }
        let (task, options) = {
            let mut shared = self.shared.borrow_mut();
            let Some(task) = shared.task.take() else {
                return self.fail(
                    "vba.protocol.no_task",
                    "VBA macro invocation did not provide a procedure or event task",
                );
            };
            let options = shared.next_run_options.clone();
            (task, options)
        };
        let mut shared = self.shared.borrow_mut();
        if let Some(limits) = options.execution_limits.clone() {
            shared.options.execution_limits = limits;
        }
        let Some(session) = shared.session.as_mut() else {
            return self.fail("vba.protocol.not_attached", "VBA project is not attached");
        };
        if let Some(limits) = options.execution_limits {
            session.interpreter_mut().set_limits(limits);
        }
        if let Some(max_resumes) = options.max_resumes {
            session.set_max_resumes(max_resumes);
        }
        let outcome = match task {
            VbaTaskState::Procedure { name, args } => session.start(&name, &args),
            VbaTaskState::Event { event } => session.trigger_event(event),
        };
        drop(shared);
        self.process_outcome(outcome, context)
    }
}

/// Runtime-integrated VBA bridge owning a parsed/compiled project, inventory,
/// interpreter session, and the internal runtime workflow registration.
pub struct VbaRuntimeBridge {
    shared: Rc<RefCell<VbaShared>>,
    inventory: VbaInventory,
    workflow_name: String,
}

impl fmt::Debug for VbaRuntimeBridge {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("VbaRuntimeBridge")
            .field("workflow_name", &self.workflow_name)
            .field("inventory", &self.inventory)
            .finish_non_exhaustive()
    }
}

impl VbaRuntimeBridge {
    /// Parses, verifies, compiles, and builds the runtime-integrated VBA bridge
    /// for `project_bytes` against the runtime base `document`.
    ///
    /// Macros are never executed during construction/attach.
    ///
    /// # Errors
    ///
    /// Returns [`VbaAttachError`] for malformed projects, wrong/missing
    /// passwords, parse/compile failures, or malformed designer streams.
    pub fn new(
        project_bytes: &[u8],
        document: &WorkbookDocument,
        options: VbaAttachOptions,
    ) -> Result<Self, VbaAttachError> {
        let project = VbaProject::parse_with_limits(project_bytes, &options.parse_limits)?;
        let password_ok = if project.is_protected() {
            project.ensure_executable_with_password(options.password.as_deref())?;
            true
        } else {
            project.ensure_executable()?;
            true
        };
        let program = Program::from_project(&project, &options.parser_limits)?;
        let forms = parse_project_forms(&project)?;
        let inventory = VbaInventory::build(&project, &program, &forms, password_ok);
        let interpreter = build_interpreter(&program, &forms, document, &options);
        let session = VbaSession::new(interpreter).with_max_resumes(options.max_resumes);
        let shared = Rc::new(RefCell::new(VbaShared {
            session: Some(session),
            program,
            forms,
            options,
            task: None,
            pre_run_document: None,
            pending_commit_document: None,
            pending_rollback: false,
            restored_start: false,
            last_report: None,
            next_run_options: VbaRunOptions::default(),
        }));
        Ok(Self {
            shared,
            inventory,
            workflow_name: VBA_MACRO_WORKFLOW.to_string(),
        })
    }

    /// Registers the internal VBA workflow with `runtime`. Call once per
    /// runtime before invoking macros/events.
    ///
    /// # Errors
    ///
    /// Returns [`RtRuntimeError::DuplicateWorkflow`] when the reserved workflow
    /// name is already registered.
    pub fn attach_to_runtime(&self, runtime: &mut WorkbookRuntime) -> Result<(), RtRuntimeError> {
        let shared = Rc::clone(&self.shared);
        runtime.register_workflow(self.workflow_name.clone(), Vec::new(), move || {
            Box::new(VbaWorkflow::new(Rc::clone(&shared)))
        })
    }

    /// Returns the read-only project/procedure/form/UDF inventory.
    #[must_use]
    pub const fn inventory(&self) -> &VbaInventory {
        &self.inventory
    }

    /// Returns the reserved internal workflow name.
    #[must_use]
    pub fn workflow_name(&self) -> &str {
        &self.workflow_name
    }

    /// Runs a macro procedure with default per-run options.
    ///
    /// # Errors
    ///
    /// Returns runtime state/protocol errors and document synchronization
    /// errors; VBA execution failures are reported as a `Failed` outcome with
    /// runtime diagnostics.
    pub fn run_procedure(
        &mut self,
        runtime: &mut WorkbookRuntime,
        procedure: &str,
        args: &[Value],
    ) -> Result<RunOutcome, RtRuntimeError> {
        self.run_procedure_with_options(runtime, procedure, args, VbaRunOptions::default())
    }

    /// Runs a macro procedure with explicit per-run options.
    ///
    /// # Errors
    ///
    /// See [`Self::run_procedure`].
    pub fn run_procedure_with_options(
        &mut self,
        runtime: &mut WorkbookRuntime,
        procedure: &str,
        args: &[Value],
        options: VbaRunOptions,
    ) -> Result<RunOutcome, RtRuntimeError> {
        self.run_task(
            runtime,
            VbaTaskState::Procedure {
                name: procedure.to_string(),
                args: args.to_vec(),
            },
            options,
        )
    }

    /// Explicitly triggers a workbook/sheet/application/custom VBA event.
    ///
    /// # Errors
    ///
    /// See [`Self::run_procedure`].
    pub fn trigger_event(
        &mut self,
        runtime: &mut WorkbookRuntime,
        event: WorkbookEvent,
    ) -> Result<RunOutcome, RtRuntimeError> {
        self.run_task(
            runtime,
            VbaTaskState::Event { event },
            VbaRunOptions::default(),
        )
    }

    /// Explicitly triggers an event with per-run options.
    ///
    /// # Errors
    ///
    /// See [`Self::run_procedure`].
    pub fn trigger_event_with_options(
        &mut self,
        runtime: &mut WorkbookRuntime,
        event: WorkbookEvent,
        options: VbaRunOptions,
    ) -> Result<RunOutcome, RtRuntimeError> {
        self.run_task(runtime, VbaTaskState::Event { event }, options)
    }

    fn run_task(
        &mut self,
        runtime: &mut WorkbookRuntime,
        task: VbaTaskState,
        options: VbaRunOptions,
    ) -> Result<RunOutcome, RtRuntimeError> {
        if runtime.session_state().is_waiting() {
            return Err(RtRuntimeError::RunActive {
                state: runtime.session_state().as_str(),
            });
        }
        let document = runtime.base_document().clone();
        let overlays = overlay_map(runtime);
        let cached_values = evaluated_map(runtime);
        {
            let mut shared = self.shared.borrow_mut();
            let default_max_resumes = shared.options.max_resumes;
            let Some(session) = shared.session.as_mut() else {
                return Err(RtRuntimeError::InvalidState {
                    reason: "VBA session is not initialized".to_string(),
                });
            };
            reload_host(session, &document, &overlays, &cached_values)?;
            session.set_max_resumes(options.max_resumes.unwrap_or(default_max_resumes));
            shared.task = Some(task);
            shared.next_run_options = options;
            shared.pre_run_document = Some(document);
            shared.pending_commit_document = None;
            shared.pending_rollback = false;
            shared.restored_start = false;
        }
        match runtime.run_workflow(&self.workflow_name) {
            Ok(outcome) => {
                self.sync_after_runtime_call(runtime, &outcome)?;
                Ok(outcome)
            }
            Err(error) => {
                self.abort_host(runtime);
                Err(error)
            }
        }
    }

    /// Synchronizes committed/rolled-back VBA document edits with `runtime`
    /// after any runtime call that may advance an active VBA workflow
    /// (`provide_inputs`, `provide_capability_results`, `decline_*`).
    ///
    /// # Errors
    ///
    /// Returns manifest/document validation or recalculation errors when
    /// committing completed macro edits.
    pub fn sync_after_runtime_call(
        &mut self,
        runtime: &mut WorkbookRuntime,
        outcome: &RunOutcome,
    ) -> Result<(), RtRuntimeError> {
        let (commit, rollback) = {
            let mut shared = self.shared.borrow_mut();
            (
                shared.pending_commit_document.take(),
                shared.pending_rollback,
            )
        };
        if let Some(document) = commit {
            runtime.replace_base_document(document)?;
            if runtime.options().recalc_mode == RecalcMode::Auto {
                runtime.recalculate()?;
            }
        }
        if rollback || outcome.state == RuntimeSessionState::Failed {
            self.reload_host_from_runtime(runtime);
            let mut shared = self.shared.borrow_mut();
            shared.pending_rollback = false;
            shared.pending_commit_document = None;
        }
        if outcome.state == RuntimeSessionState::Completed {
            let mut shared = self.shared.borrow_mut();
            shared.pre_run_document = None;
        }
        Ok(())
    }

    /// Cancels the active VBA session and rolls back working document edits,
    /// returning the host document to the committed runtime base.
    pub fn cancel(&mut self, runtime: &WorkbookRuntime) {
        let document = runtime.base_document().clone();
        let overlays = overlay_map(runtime);
        let cached_values = evaluated_map(runtime);
        let mut shared = self.shared.borrow_mut();
        if let Some(session) = shared.session.as_mut() {
            session.cancel();
            let _ = reload_host(session, &document, &overlays, &cached_values);
            shared.last_report = Some(session.report().clone());
        }
        shared.task = None;
        shared.pre_run_document = None;
        shared.pending_commit_document = None;
        shared.pending_rollback = false;
        shared.restored_start = false;
    }

    /// Resets the VBA interpreter/session to a clean `Ready` state with fresh
    /// module state while preserving the attached project/forms/options.
    pub fn reset(&mut self, runtime: &WorkbookRuntime) {
        let document = runtime.base_document().clone();
        let overlays = overlay_map(runtime);
        let cached_values = evaluated_map(runtime);
        let mut shared = self.shared.borrow_mut();
        let program = shared.program.clone();
        let forms = shared.forms.clone();
        let options = shared.options.clone();
        let mut interpreter = build_interpreter(&program, &forms, &document, &options);
        if let Err(error) = set_host_overlays(&mut interpreter, &overlays) {
            let _ = error;
        }
        set_host_cached_values(&mut interpreter, &cached_values);
        shared.session = Some(VbaSession::new(interpreter).with_max_resumes(options.max_resumes));
        shared.task = None;
        shared.pre_run_document = None;
        shared.pending_commit_document = None;
        shared.pending_rollback = false;
        shared.restored_start = false;
        shared.last_report = None;
    }

    /// Returns the current execution report, if any run/attempt happened.
    #[must_use]
    pub fn last_report(&self) -> Option<ExecutionReport> {
        self.shared.borrow().last_report.clone()
    }

    /// Returns the last completed macro result value, if any.
    #[must_use]
    pub fn last_result(&self) -> Option<Value> {
        self.last_report().and_then(|report| report.result)
    }

    /// Returns the last event dispatch report, if an event was triggered.
    #[must_use]
    pub fn last_event_report(&self) -> Option<crate::events::EventDispatchReport> {
        self.shared
            .borrow()
            .session
            .as_ref()
            .and_then(|session| session.interpreter().last_event_report().cloned())
    }
}
