//! Resumable execution sessions over the interpreter.
//!
//! # Resume strategy
//!
//! The interpreter evaluates expressions with bounded native recursion and
//! keeps all persistent state (module globals, `Static` locals, class and
//! collection objects, `Err`, RNG, fuel counters, host objects, workbook
//! bridge state, open file buffers, `Dir` iteration) in explicit data. When a
//! host interaction suspends, [`VbaSession`] captures a deep [`RuntimeSnapshot`]
//! of the pre-run baseline and a deterministic journal of resolved
//! interactions. On resume it restores the baseline and replays the procedure
//! from its start; already-resolved interactions are answered from the journal
//! without re-invoking the host, and the logical fuel counter is restored to
//! its pre-suspension value at the journal boundary. This yields exact parity
//! with uninterrupted (pre-filled) execution for deterministic hosts while
//! preserving every observable piece of state listed above.
//!
//! # Determinism requirements
//!
//! Host clock, timer, RNG seed, prompts, messages, and capabilities are all
//! journaled, so replay does not consult the host for them. Hosts must,
//! however, be deterministic for the same request sequence when a request is
//! first resolved (for example fixed clocks, seeded RNG, queued responses, or
//! the mock transport in [`crate::network`]). Library calls that never touch a
//! host are deterministic by construction.

use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

use crate::bridge::{
    DirIteration, InteractionRecord, InteractionRequest, JournalOutcome, OpenVbaFile,
};
use crate::capability::{
    CapabilityKind, CapabilityResult, ExecutionEvent, InteractionReply, NetworkEffect,
    PendingInteraction, PendingInteractionKind,
};
use crate::host::{VbaInputRequest, VbaMessage};
use crate::interpreter::{
    ClassInstance, CollectionEntry, CollectionInstance, ErrState, EventSink, Interpreter,
    ModuleState, ObjectSlot, RuntimeError,
};
use crate::value::{UdtFieldValue, Value, VbaArray};
use crate::vfs::FileEffect;

/// Snapshot of the interpreter's persistent state (pre-run baseline).
#[derive(Debug)]
pub struct RuntimeSnapshot {
    inner: SnapshotInner,
}

#[derive(Debug)]
struct SnapshotInner {
    module_state: Vec<ModuleState>,
    static_locals: std::collections::BTreeMap<String, Rc<RefCell<Value>>>,
    objects: Vec<ObjectSlot>,
    err: ErrState,
    rng: crate::host::VbaRng,
    steps: u64,
    model: crate::object_model::ObjectModelState,
    open_files: std::collections::BTreeMap<u16, OpenVbaFile>,
    dir_iter: Option<DirIteration>,
    event_depth: usize,
    event_sequence: u64,
    event_sinks: Vec<EventSink>,
    event_limits: crate::events::EventLimits,
}

struct CloneContext {
    cells: std::collections::HashMap<usize, Rc<RefCell<Value>>>,
    arrays: std::collections::HashMap<usize, Rc<RefCell<VbaArray>>>,
    udts: std::collections::HashMap<usize, Rc<RefCell<crate::value::UdtValue>>>,
}

impl CloneContext {
    fn new() -> Self {
        Self {
            cells: std::collections::HashMap::new(),
            arrays: std::collections::HashMap::new(),
            udts: std::collections::HashMap::new(),
        }
    }

    fn clone_cell(&mut self, cell: &Rc<RefCell<Value>>) -> Rc<RefCell<Value>> {
        let key = Rc::as_ptr(cell) as usize;
        if let Some(existing) = self.cells.get(&key) {
            return Rc::clone(existing);
        }
        let value = self.clone_value(&cell.borrow());
        let new_cell = Rc::new(RefCell::new(value));
        self.cells.insert(key, Rc::clone(&new_cell));
        new_cell
    }

    fn clone_value(&mut self, value: &Value) -> Value {
        match value {
            Value::Array(array) => {
                let key = Rc::as_ptr(array) as usize;
                if let Some(existing) = self.arrays.get(&key) {
                    return Value::Array(Rc::clone(existing));
                }
                let borrowed = array.borrow();
                let elements = borrowed
                    .elements
                    .iter()
                    .map(|element| self.clone_value(element))
                    .collect();
                let new_array = VbaArray {
                    dims: borrowed.dims.clone(),
                    elements,
                    base_type: borrowed.base_type.clone(),
                };
                let rc = Rc::new(RefCell::new(new_array));
                self.arrays.insert(key, Rc::clone(&rc));
                Value::Array(rc)
            }
            Value::Udt(udt) => {
                let key = Rc::as_ptr(udt) as usize;
                if let Some(existing) = self.udts.get(&key) {
                    return Value::Udt(Rc::clone(existing));
                }
                let borrowed = udt.borrow();
                let mut fields = std::collections::BTreeMap::new();
                for (name, field) in &borrowed.fields {
                    fields.insert(
                        name.clone(),
                        UdtFieldValue {
                            name: field.name.clone(),
                            field_type: field.field_type.clone(),
                            value: self.clone_value(&field.value),
                        },
                    );
                }
                let new_udt = crate::value::UdtValue {
                    type_name: borrowed.type_name.clone(),
                    fields,
                };
                let rc = Rc::new(RefCell::new(new_udt));
                self.udts.insert(key, Rc::clone(&rc));
                Value::Udt(rc)
            }
            other => other.clone(),
        }
    }

    fn clone_module_state(&mut self, state: &[ModuleState]) -> Vec<ModuleState> {
        state
            .iter()
            .map(|module| ModuleState {
                vars: module
                    .vars
                    .iter()
                    .map(|(name, cell)| (name.clone(), self.clone_cell(cell)))
                    .collect(),
            })
            .collect()
    }

    fn clone_objects(&mut self, objects: &[ObjectSlot]) -> Vec<ObjectSlot> {
        objects
            .iter()
            .map(|slot| match slot {
                ObjectSlot::Class(instance) => ObjectSlot::Class(ClassInstance {
                    module_idx: instance.module_idx,
                    class_name: instance.class_name.clone(),
                    fields: instance
                        .fields
                        .iter()
                        .map(|(name, cell)| (name.clone(), self.clone_cell(cell)))
                        .collect(),
                    field_types: instance.field_types.clone(),
                    field_visibility: instance.field_visibility.clone(),
                    terminated: instance.terminated,
                }),
                ObjectSlot::Collection(collection) => ObjectSlot::Collection(CollectionInstance {
                    entries: collection
                        .entries
                        .iter()
                        .map(|entry| CollectionEntry {
                            key: entry.key.clone(),
                            item: self.clone_value(&entry.item),
                        })
                        .collect(),
                }),
            })
            .collect()
    }
}

impl RuntimeSnapshot {
    fn capture(interpreter: &Interpreter) -> Self {
        let mut context = CloneContext::new();
        let inner = SnapshotInner {
            module_state: context.clone_module_state(&interpreter.module_state),
            static_locals: interpreter
                .static_locals
                .iter()
                .map(|(name, cell)| (name.clone(), context.clone_cell(cell)))
                .collect(),
            objects: context.clone_objects(&interpreter.objects),
            err: interpreter.err.clone(),
            rng: interpreter.rng.clone(),
            steps: interpreter.steps,
            model: interpreter.model.clone(),
            open_files: interpreter.open_files.clone(),
            dir_iter: interpreter.dir_iter.clone(),
            event_depth: interpreter.event_depth,
            event_sequence: interpreter.event_sequence,
            event_sinks: interpreter.event_sinks.clone(),
            event_limits: interpreter.event_limits.clone(),
        };
        Self { inner }
    }

    fn restore(&self, interpreter: &mut Interpreter) {
        let mut context = CloneContext::new();
        interpreter.module_state = context.clone_module_state(&self.inner.module_state);
        interpreter.static_locals = self
            .inner
            .static_locals
            .iter()
            .map(|(name, cell)| (name.clone(), context.clone_cell(cell)))
            .collect();
        interpreter.objects = context.clone_objects(&self.inner.objects);
        interpreter.err = self.inner.err.clone();
        interpreter.rng = self.inner.rng.clone();
        interpreter.steps = self.inner.steps;
        interpreter.model = self.inner.model.clone();
        interpreter.open_files = self.inner.open_files.clone();
        interpreter.dir_iter = self.inner.dir_iter.clone();
        interpreter.event_depth = self.inner.event_depth;
        interpreter.event_sequence = self.inner.event_sequence;
        interpreter.event_sinks = self.inner.event_sinks.clone();
        interpreter.event_limits = self.inner.event_limits.clone();
        interpreter.call_depth = 0;
        interpreter.stopped = false;
    }
}

/// Session lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionState {
    /// No macro/event is running.
    Ready,
    /// Execution is suspended awaiting a host interaction.
    InputRequired,
    /// Execution completed successfully.
    Completed,
    /// Execution failed with a typed diagnostic/VBA error.
    Failed,
    /// Execution was explicitly cancelled/discarded.
    Cancelled,
}

impl SessionState {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::InputRequired => "input_required",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    /// Returns whether the session is waiting for input.
    #[must_use]
    pub const fn is_waiting(self) -> bool {
        matches!(self, Self::InputRequired)
    }
}

impl fmt::Display for SessionState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Serializable mirror of a session task.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionTaskSnapshot {
    /// Macro procedure invocation.
    Procedure {
        /// Procedure name (optionally module-qualified).
        name: String,
        /// VBA argument values.
        args: Vec<Value>,
    },
    /// Explicit event dispatch.
    Event {
        /// Workbook/application event.
        event: crate::events::WorkbookEvent,
        /// Extra positional event arguments.
        args: Vec<Value>,
    },
}

/// Serializable mirror of a journaled interaction request.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum InteractionRequestSnapshot {
    /// `InputBox` prompt request.
    Prompt(VbaInputRequest),
    /// `MsgBox` message request.
    Message(VbaMessage),
    /// Capability request.
    Capability(crate::capability::CapabilityRequest),
    /// Injected clock lookup.
    Clock,
    /// Injected timer lookup.
    Timer,
    /// Injected RNG seed lookup.
    RandomSeed,
}

/// Serializable mirror of a journaled interaction outcome.
#[derive(Debug, Clone, PartialEq)]
pub enum JournalOutcomeSnapshot {
    /// Prompt text response.
    Input(String),
    /// Message button response.
    Message(u32),
    /// Capability result.
    Capability(crate::capability::CapabilityResult),
    /// Clock response.
    Clock(Option<f64>),
    /// Timer response.
    Timer(Option<f64>),
    /// RNG seed response.
    RandomSeed(Option<u64>),
    /// Cancelled interaction.
    Cancelled,
    /// Denied interaction with code/detail.
    Denied {
        /// Stable denial code.
        code: String,
        /// Human-readable detail.
        detail: String,
    },
    /// Timeout with detail.
    Timeout {
        /// Timeout detail.
        detail: String,
    },
}

/// One serializable journal record.
#[derive(Debug, Clone, PartialEq)]
pub struct JournalRecordSnapshot {
    /// The resolved request.
    pub request: InteractionRequestSnapshot,
    /// The resolution outcome.
    pub outcome: JournalOutcomeSnapshot,
    /// Deterministic events emitted by the interaction.
    pub events: Vec<ExecutionEvent>,
}

/// Public, serializable observable state of a [`VbaSession`].
///
/// Restoring this state into a fresh interpreter whose persistent state equals
/// the original pre-run baseline (same project and workbook document) recreates
/// a session that resumes identically from its journal.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionStateSnapshot {
    /// Session lifecycle state.
    pub state: SessionState,
    /// Task being executed, if any.
    pub task: Option<SessionTaskSnapshot>,
    /// Resolved interaction journal in order.
    pub journal: Vec<JournalRecordSnapshot>,
    /// Pending interaction, if suspended.
    pub pending: Option<PendingInteraction>,
    /// Logical steps recorded at the last suspension boundary.
    pub recorded_steps: u64,
    /// Resume count applied so far.
    pub resumes: usize,
    /// Current execution report.
    pub report: ExecutionReport,
}

/// Structured execution report exposed after every session transition.
#[derive(Debug, Clone, PartialEq)]
pub struct ExecutionReport {
    /// Current session state.
    pub state: SessionState,
    /// Macro/event result when completed.
    pub result: Option<Value>,
    /// Error when failed.
    pub error: Option<RuntimeError>,
    /// Logical fuel/steps consumed across the whole execution (including
    /// before suspensions, without double-counting replay).
    pub steps: u64,
    /// Ordered execution events (messages, prompts, forms, effects, denials).
    pub events: Vec<ExecutionEvent>,
    /// Pending interaction when in [`SessionState::InputRequired`].
    pub pending: Option<PendingInteraction>,
    /// Number of resume transitions applied in this execution.
    pub resumes: usize,
}

impl ExecutionReport {
    /// Returns message and prompt events.
    #[must_use]
    pub fn messages(&self) -> Vec<&ExecutionEvent> {
        self.events
            .iter()
            .filter(|event| {
                matches!(
                    event,
                    ExecutionEvent::Message { .. } | ExecutionEvent::Prompt { .. }
                )
            })
            .collect()
    }

    /// Returns recorded file effects.
    #[must_use]
    pub fn file_effects(&self) -> Vec<FileEffect> {
        self.events
            .iter()
            .filter_map(|event| match event {
                ExecutionEvent::File(effect) => Some(effect.clone()),
                _ => None,
            })
            .collect()
    }

    /// Returns recorded network effects.
    #[must_use]
    pub fn network_effects(&self) -> Vec<NetworkEffect> {
        self.events
            .iter()
            .filter_map(|event| match event {
                ExecutionEvent::Network(effect) => Some(effect.clone()),
                _ => None,
            })
            .collect()
    }

    /// Returns the typed diagnostic code when failed.
    #[must_use]
    pub fn diagnostic_code(&self) -> Option<&'static str> {
        self.error.as_ref().map(RuntimeError::code)
    }
}

/// Outcome returned by starting/resuming a session.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum SessionOutcome {
    /// Execution suspended awaiting a host response.
    InputRequired {
        /// Typed pending request.
        pending: PendingInteraction,
        /// Accumulated report/events so far.
        report: ExecutionReport,
    },
    /// Execution completed successfully.
    Completed(ExecutionReport),
    /// Execution failed.
    Failed(ExecutionReport),
}

impl SessionOutcome {
    /// Returns the report for any outcome.
    #[must_use]
    pub const fn report(&self) -> &ExecutionReport {
        match self {
            Self::InputRequired { report, .. } | Self::Completed(report) | Self::Failed(report) => {
                report
            }
        }
    }

    /// Returns the session state for this outcome.
    #[must_use]
    pub const fn state(&self) -> SessionState {
        match self {
            Self::InputRequired { .. } => SessionState::InputRequired,
            Self::Completed(_) => SessionState::Completed,
            Self::Failed(_) => SessionState::Failed,
        }
    }

    /// Returns true when execution completed.
    #[must_use]
    pub const fn is_completed(&self) -> bool {
        matches!(self, Self::Completed(_))
    }
}

/// Session API error (invalid/mismatched responses, replay divergence, limits).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionError {
    /// No pending interaction exists or the session is not running.
    NotWaiting {
        /// Current session state.
        state: SessionState,
    },
    /// Reply kind does not match the pending interaction kind.
    MismatchedReply {
        /// Expected pending kind name.
        expected: &'static str,
        /// Supplied reply kind name.
        got: &'static str,
    },
    /// Reply request id does not match the pending request id.
    MismatchedId {
        /// Expected id.
        expected: String,
        /// Supplied id.
        got: String,
    },
    /// Maximum resume count exceeded.
    ResumeLimitExceeded {
        /// Configured limit.
        limit: usize,
    },
    /// The replayed execution diverged from the deterministic journal.
    ReplayDiverged {
        /// Detail.
        detail: String,
    },
    /// A snapshot does not fit the current session (pending/task mismatch).
    InvalidSnapshot(String),
}

impl SessionError {
    /// Returns a stable diagnostic code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::NotWaiting { .. } => "vba.session.not_waiting",
            Self::MismatchedReply { .. } => "vba.session.mismatched_reply",
            Self::MismatchedId { .. } => "vba.session.mismatched_id",
            Self::ResumeLimitExceeded { .. } => "vba.session.resume_limit_exceeded",
            Self::ReplayDiverged { .. } => "vba.session.replay_diverged",
            Self::InvalidSnapshot(_) => "vba.session.invalid_snapshot",
        }
    }
}

impl fmt::Display for SessionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotWaiting { state } => {
                write!(
                    formatter,
                    "session is not waiting for input (state {state:?})"
                )
            }
            Self::MismatchedReply { expected, got } => {
                write!(
                    formatter,
                    "reply '{got}' does not match pending {expected} request"
                )
            }
            Self::MismatchedId { expected, got } => {
                write!(
                    formatter,
                    "reply id '{got}' does not match pending id '{expected}'"
                )
            }
            Self::ResumeLimitExceeded { limit } => {
                write!(formatter, "resume limit {limit} exceeded")
            }
            Self::ReplayDiverged { detail } => write!(formatter, "replay diverged: {detail}"),
            Self::InvalidSnapshot(detail) => write!(formatter, "invalid snapshot: {detail}"),
        }
    }
}

impl std::error::Error for SessionError {}

/// Task executed by a session.
#[derive(Debug, Clone, PartialEq)]
enum SessionTask {
    Procedure {
        name: String,
        args: Vec<Value>,
    },
    Event {
        event: crate::events::WorkbookEvent,
        args: Vec<Value>,
    },
}

/// Public in-memory snapshot of a session (baseline state, journal, pending
/// request, task, and counters). Snapshot/restore supports pausing a host-side
/// session object and continuing later in the same process.
#[derive(Debug)]
pub struct ExecutionSnapshot {
    baseline: RuntimeSnapshot,
    journal: Vec<InteractionRecord>,
    pending: Option<PendingInteraction>,
    task: Option<SessionTask>,
    recorded_steps: u64,
    state: SessionState,
    resumes: usize,
    report: ExecutionReport,
}

/// Resumable VBA execution session (macro procedure or event dispatch).
pub struct VbaSession {
    interpreter: Interpreter,
    baseline: RuntimeSnapshot,
    task: Option<SessionTask>,
    journal: Vec<InteractionRecord>,
    pending: Option<PendingInteraction>,
    recorded_steps: u64,
    state: SessionState,
    resumes: usize,
    max_resumes: usize,
    report: ExecutionReport,
}

impl fmt::Debug for VbaSession {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("VbaSession")
            .field("state", &self.state)
            .field("pending", &self.pending)
            .field("journal_len", &self.journal.len())
            .field("resumes", &self.resumes)
            .finish_non_exhaustive()
    }
}

const DEFAULT_MAX_RESUMES: usize = 1024;

impl VbaSession {
    /// Creates a session wrapping a configured interpreter. The interpreter's
    /// current persistent state is captured as the session baseline.
    #[must_use]
    pub fn new(interpreter: Interpreter) -> Self {
        let baseline = RuntimeSnapshot::capture(&interpreter);
        Self {
            interpreter,
            baseline,
            task: None,
            journal: Vec::new(),
            pending: None,
            recorded_steps: 0,
            state: SessionState::Ready,
            resumes: 0,
            max_resumes: DEFAULT_MAX_RESUMES,
            report: ExecutionReport {
                state: SessionState::Ready,
                result: None,
                error: None,
                steps: 0,
                events: Vec::new(),
                pending: None,
                resumes: 0,
            },
        }
    }

    /// Sets the maximum number of resume transitions for one execution.
    #[must_use]
    pub const fn with_max_resumes(mut self, max_resumes: usize) -> Self {
        self.max_resumes = max_resumes;
        self
    }

    /// Updates the maximum number of resume transitions for subsequent runs.
    pub fn set_max_resumes(&mut self, max_resumes: usize) {
        self.max_resumes = max_resumes;
    }

    /// Returns the configured maximum resume count.
    #[must_use]
    pub const fn max_resumes(&self) -> usize {
        self.max_resumes
    }

    /// Returns the wrapped interpreter.
    #[must_use]
    pub const fn interpreter(&self) -> &Interpreter {
        &self.interpreter
    }

    /// Returns mutable access to the wrapped interpreter (configuration only
    /// while no execution is in progress).
    pub fn interpreter_mut(&mut self) -> &mut Interpreter {
        &mut self.interpreter
    }

    /// Returns the session state.
    #[must_use]
    pub const fn state(&self) -> SessionState {
        self.state
    }

    /// Returns the pending interaction, if suspended.
    #[must_use]
    pub const fn pending(&self) -> Option<&PendingInteraction> {
        self.pending.as_ref()
    }

    /// Returns the current execution report.
    #[must_use]
    pub const fn report(&self) -> &ExecutionReport {
        &self.report
    }

    /// Returns the number of journaled interactions.
    #[must_use]
    pub fn journal_len(&self) -> usize {
        self.journal.len()
    }

    /// Captures an in-memory execution snapshot.
    #[must_use]
    pub fn snapshot(&self) -> ExecutionSnapshot {
        ExecutionSnapshot {
            baseline: RuntimeSnapshot::capture_from_parts(&self.baseline.inner),
            journal: self.journal.clone(),
            pending: self.pending.clone(),
            task: self.task.clone(),
            recorded_steps: self.recorded_steps,
            state: self.state,
            resumes: self.resumes,
            report: self.report.clone(),
        }
    }

    /// Restores a previously captured snapshot into this session.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::InvalidSnapshot`] when the snapshot is
    /// internally inconsistent (for example waiting with no pending request).
    pub fn restore_snapshot(&mut self, snapshot: ExecutionSnapshot) -> Result<(), SessionError> {
        if snapshot.state == SessionState::InputRequired && snapshot.pending.is_none() {
            return Err(SessionError::InvalidSnapshot(
                "waiting snapshot has no pending request".to_string(),
            ));
        }
        self.baseline = snapshot.baseline;
        self.baseline.restore(&mut self.interpreter);
        self.journal = snapshot.journal;
        self.pending = snapshot.pending;
        self.task = snapshot.task;
        self.recorded_steps = snapshot.recorded_steps;
        self.state = snapshot.state;
        self.resumes = snapshot.resumes;
        self.report = snapshot.report;
        Ok(())
    }

    /// Exports the serializable observable session state (task, journal,
    /// pending interaction, counters, report) for wire snapshots/restore.
    #[must_use]
    pub fn export_state(&self) -> SessionStateSnapshot {
        SessionStateSnapshot {
            state: self.state,
            task: self.task.as_ref().map(snapshot_task),
            journal: self.journal.iter().map(snapshot_journal_record).collect(),
            pending: self.pending.clone(),
            recorded_steps: self.recorded_steps,
            resumes: self.resumes,
            report: self.report.clone(),
        }
    }

    /// Reconstructs a session from a fresh interpreter and an exported state
    /// snapshot. The interpreter's current persistent state is captured as the
    /// pre-run baseline, so the supplied interpreter must be constructed from
    /// the same project/document baseline as the original session.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::InvalidSnapshot`] when the snapshot is
    /// internally inconsistent.
    pub fn from_state(
        mut interpreter: Interpreter,
        snapshot: SessionStateSnapshot,
    ) -> Result<Self, SessionError> {
        if snapshot.state == SessionState::InputRequired && snapshot.pending.is_none() {
            return Err(SessionError::InvalidSnapshot(
                "waiting snapshot has no pending request".to_string(),
            ));
        }
        if snapshot.state != SessionState::InputRequired && snapshot.pending.is_some() {
            return Err(SessionError::InvalidSnapshot(
                "non-waiting snapshot carries a pending request".to_string(),
            ));
        }
        if snapshot.report.state != snapshot.state {
            return Err(SessionError::InvalidSnapshot(
                "snapshot report state does not match session state".to_string(),
            ));
        }
        if let Some(pending) = &snapshot.pending
            && pending.id != pending.summary.id
        {
            return Err(SessionError::InvalidSnapshot(
                "pending interaction id does not match its summary id".to_string(),
            ));
        }
        let task = snapshot.task.map(task_from_snapshot);
        let journal = snapshot
            .journal
            .into_iter()
            .map(journal_record_from_snapshot)
            .collect::<Result<Vec<_>, _>>()?;
        interpreter.reset_interaction();
        interpreter.reset_run_state();
        let baseline = RuntimeSnapshot::capture(&interpreter);
        Ok(Self {
            interpreter,
            baseline,
            task,
            journal,
            pending: snapshot.pending,
            recorded_steps: snapshot.recorded_steps,
            state: snapshot.state,
            resumes: snapshot.resumes,
            max_resumes: DEFAULT_MAX_RESUMES,
            report: snapshot.report,
        })
    }

    /// Consumes the session and returns the wrapped interpreter.
    #[must_use]
    pub fn into_interpreter(self) -> Interpreter {
        self.interpreter
    }

    /// Resets the session to its baseline state, clearing pending requests,
    /// journal entries, and errors.
    pub fn reset(&mut self) {
        self.baseline.restore(&mut self.interpreter);
        self.interpreter.reset_interaction();
        self.interpreter.reset_run_state();
        self.task = None;
        self.journal.clear();
        self.pending = None;
        self.recorded_steps = 0;
        self.state = SessionState::Ready;
        self.resumes = 0;
        self.report = ExecutionReport {
            state: SessionState::Ready,
            result: None,
            error: None,
            steps: 0,
            events: Vec::new(),
            pending: None,
            resumes: 0,
        };
    }

    /// Cancels any pending/active execution and clears pending state.
    pub fn cancel(&mut self) {
        self.pending = None;
        self.journal.clear();
        self.task = None;
        self.baseline.restore(&mut self.interpreter);
        self.interpreter.reset_interaction();
        self.interpreter.reset_run_state();
        self.state = SessionState::Cancelled;
        self.report.state = SessionState::Cancelled;
        self.report.pending = None;
        self.report.result = None;
        self.report.error = None;
    }

    /// Starts a macro procedure execution. Clears any previous execution and
    /// recaptures the baseline from the interpreter's current state.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NotWaiting`] never; errors from the run are
    /// reported in [`SessionOutcome::Failed`]. (Signature returns the outcome
    /// directly; the `Result` is reserved for future session-level failures.)
    pub fn start(&mut self, procedure: &str, args: &[Value]) -> SessionOutcome {
        self.interpreter.reset_interaction();
        self.interpreter.reset_run_state();
        self.baseline = RuntimeSnapshot::capture(&self.interpreter);
        self.journal.clear();
        self.pending = None;
        self.recorded_steps = 0;
        self.resumes = 0;
        self.task = Some(SessionTask::Procedure {
            name: procedure.to_string(),
            args: args.to_vec(),
        });
        self.run_attempt()
    }

    /// Starts an event dispatch execution (resumable across handler
    /// suspensions). Hosts trigger `Workbook_Open` and other events
    /// explicitly; nothing is auto-run.
    pub fn trigger_event(&mut self, event: crate::events::WorkbookEvent) -> SessionOutcome {
        self.interpreter.reset_interaction();
        self.interpreter.reset_run_state();
        self.baseline = RuntimeSnapshot::capture(&self.interpreter);
        self.journal.clear();
        self.pending = None;
        self.recorded_steps = 0;
        self.resumes = 0;
        self.task = Some(SessionTask::Event {
            event,
            args: Vec::new(),
        });
        self.run_attempt()
    }

    fn run_attempt(&mut self) -> SessionOutcome {
        let Some(task) = self.task.clone() else {
            self.state = SessionState::Failed;
            return SessionOutcome::Failed(self.report.clone());
        };
        let outcome = match task {
            SessionTask::Procedure { name, args } => self.interpreter.run(&name, &args),
            SessionTask::Event { event, args } => {
                crate::events::dispatch_event_interpreter(&mut self.interpreter, &event, &args)
            }
        };
        match outcome {
            Ok(value) => {
                if self.interpreter.interaction.cursor < self.journal.len() {
                    let detail = format!(
                        "execution completed after {} of {} journaled interactions",
                        self.interpreter.interaction.cursor,
                        self.journal.len()
                    );
                    self.pending = None;
                    self.state = SessionState::Failed;
                    self.report = ExecutionReport {
                        state: SessionState::Failed,
                        result: None,
                        error: Some(RuntimeError::Unsupported {
                            code: "vba.session.replay_diverged",
                            feature: "resume".to_string(),
                            detail: detail.clone(),
                        }),
                        steps: self.interpreter.steps_used(),
                        events: self.interpreter.execution_events().to_vec(),
                        pending: None,
                        resumes: self.resumes,
                    };
                    return SessionOutcome::Failed(self.report.clone());
                }
                let steps = self.interpreter.steps_used();
                self.journal = self.interpreter.interaction.journal.clone();
                self.pending = None;
                self.state = SessionState::Completed;
                self.report = ExecutionReport {
                    state: SessionState::Completed,
                    result: Some(value),
                    error: None,
                    steps,
                    events: self.interpreter.execution_events().to_vec(),
                    pending: None,
                    resumes: self.resumes,
                };
                SessionOutcome::Completed(self.report.clone())
            }
            Err(RuntimeError::Suspended(summary)) => {
                let pending = self
                    .interpreter
                    .pending_interaction()
                    .cloned()
                    .unwrap_or_else(|| PendingInteraction {
                        id: summary.id.clone(),
                        kind: PendingInteractionKind::Capability(
                            crate::capability::CapabilityRequest::new(
                                summary.id.clone(),
                                CapabilityKind::ExternalData {
                                    source: "unknown".to_string(),
                                    query: None,
                                },
                            ),
                        ),
                        summary,
                    });
                self.recorded_steps = self.interpreter.steps_used();
                self.journal = self.interpreter.interaction.journal.clone();
                self.pending = Some(pending.clone());
                self.state = SessionState::InputRequired;
                self.report = ExecutionReport {
                    state: SessionState::InputRequired,
                    result: None,
                    error: None,
                    steps: self.interpreter.steps_used(),
                    events: self.interpreter.execution_events().to_vec(),
                    pending: Some(pending.clone()),
                    resumes: self.resumes,
                };
                SessionOutcome::InputRequired {
                    pending,
                    report: self.report.clone(),
                }
            }
            Err(error) => {
                self.journal = self.interpreter.interaction.journal.clone();
                self.pending = None;
                self.state = SessionState::Failed;
                self.report = ExecutionReport {
                    state: SessionState::Failed,
                    result: None,
                    error: Some(error),
                    steps: self.interpreter.steps_used(),
                    events: self.interpreter.execution_events().to_vec(),
                    pending: None,
                    resumes: self.resumes,
                };
                SessionOutcome::Failed(self.report.clone())
            }
        }
    }

    /// Resumes the pending interaction with a typed reply.
    ///
    /// Invalid or mismatched replies are rejected atomically: the session
    /// remains in [`SessionState::InputRequired`] with the same pending request
    /// and journal.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] for invalid state, mismatched reply/id, or
    /// resume limit exhaustion.
    pub fn resume(&mut self, reply: InteractionReply) -> Result<SessionOutcome, SessionError> {
        if self.state != SessionState::InputRequired {
            return Err(SessionError::NotWaiting { state: self.state });
        }
        let Some(pending) = self.pending.clone() else {
            return Err(SessionError::NotWaiting { state: self.state });
        };
        if !reply.matches_pending(&pending) {
            return Err(SessionError::MismatchedReply {
                expected: pending.kind_name(),
                got: reply_kind_name(&reply),
            });
        }
        if self.resumes >= self.max_resumes {
            return Err(SessionError::ResumeLimitExceeded {
                limit: self.max_resumes,
            });
        }
        let request = match &pending.kind {
            PendingInteractionKind::Input(input) => InteractionRequest::Prompt(input.clone()),
            PendingInteractionKind::Message(message) => {
                InteractionRequest::Message(message.clone())
            }
            PendingInteractionKind::Capability(capability) => {
                InteractionRequest::Capability(capability.clone())
            }
        };
        let outcome = Interpreter::outcome_from_reply(&pending, &reply);
        let events = Interpreter::events_for_reply(&pending, &reply);
        self.journal.push(InteractionRecord {
            request,
            outcome,
            events,
        });
        self.pending = None;
        self.resumes += 1;
        // Restore baseline and replay with the extended journal.
        self.baseline.restore(&mut self.interpreter);
        self.interpreter.reset_run_state();
        self.interpreter
            .install_replay(self.journal.clone(), self.recorded_steps);
        Ok(self.run_attempt())
    }

    /// Resumes with a typed capability result, validating the request id.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when no capability request with `request_id`
    /// is pending, the result kind mismatches, or resume fails.
    pub fn provide_capability(
        &mut self,
        request_id: &str,
        result: CapabilityResult,
    ) -> Result<SessionOutcome, SessionError> {
        if let Some(pending) = &self.pending
            && pending.id != request_id
        {
            return Err(SessionError::MismatchedId {
                expected: pending.id.clone(),
                got: request_id.to_string(),
            });
        }
        self.resume(InteractionReply::Capability(result))
    }

    /// Resumes with an `InputBox` text response, validating the request id.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] on id/kind mismatch or resume failure.
    pub fn provide_input(
        &mut self,
        request_id: &str,
        value: impl Into<String>,
    ) -> Result<SessionOutcome, SessionError> {
        if let Some(pending) = &self.pending
            && pending.id != request_id
        {
            return Err(SessionError::MismatchedId {
                expected: pending.id.clone(),
                got: request_id.to_string(),
            });
        }
        self.resume(InteractionReply::Input(value.into()))
    }

    /// Resumes with a `MsgBox` button response, validating the request id.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] on id/kind mismatch or resume failure.
    pub fn provide_message(
        &mut self,
        request_id: &str,
        button: u32,
    ) -> Result<SessionOutcome, SessionError> {
        if let Some(pending) = &self.pending
            && pending.id != request_id
        {
            return Err(SessionError::MismatchedId {
                expected: pending.id.clone(),
                got: request_id.to_string(),
            });
        }
        self.resume(InteractionReply::Message(button))
    }

    /// Declines the pending request with a deterministic typed denial.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when not waiting or resume fails.
    pub fn decline(&mut self) -> Result<SessionOutcome, SessionError> {
        self.resume(InteractionReply::Denied {
            code: "vba.capability.declined".to_string(),
            detail: "request was declined by the host".to_string(),
        })
    }

    /// Cancels the pending interaction (maps deterministically: `InputBox`
    /// returns `""`, `MsgBox` returns `vbCancel` (2), forms cancel).
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when not waiting or resume fails.
    pub fn cancel_pending(&mut self) -> Result<SessionOutcome, SessionError> {
        self.resume(InteractionReply::Cancelled)
    }

    /// Times out the pending interaction with a deterministic typed timeout.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when not waiting or resume fails.
    pub fn timeout(&mut self) -> Result<SessionOutcome, SessionError> {
        self.resume(InteractionReply::Timeout {
            detail: "host interaction timed out".to_string(),
        })
    }
}

fn reply_kind_name(reply: &InteractionReply) -> &'static str {
    match reply {
        InteractionReply::Input(_) => "input",
        InteractionReply::Message(_) => "message",
        InteractionReply::Capability(_) => "capability",
        InteractionReply::Cancelled => "cancelled",
        InteractionReply::Denied { .. } => "denied",
        InteractionReply::Timeout { .. } => "timeout",
    }
}

impl RuntimeSnapshot {
    fn capture_from_parts(inner: &SnapshotInner) -> Self {
        let mut context = CloneContext::new();
        Self {
            inner: SnapshotInner {
                module_state: context.clone_module_state(&inner.module_state),
                static_locals: inner
                    .static_locals
                    .iter()
                    .map(|(name, cell)| (name.clone(), context.clone_cell(cell)))
                    .collect(),
                objects: context.clone_objects(&inner.objects),
                err: inner.err.clone(),
                rng: inner.rng.clone(),
                steps: inner.steps,
                model: inner.model.clone(),
                open_files: inner.open_files.clone(),
                dir_iter: inner.dir_iter.clone(),
                event_depth: inner.event_depth,
                event_sequence: inner.event_sequence,
                event_sinks: inner.event_sinks.clone(),
                event_limits: inner.event_limits.clone(),
            },
        }
    }
}

fn snapshot_task(task: &SessionTask) -> SessionTaskSnapshot {
    match task {
        SessionTask::Procedure { name, args } => SessionTaskSnapshot::Procedure {
            name: name.clone(),
            args: args.clone(),
        },
        SessionTask::Event { event, args } => SessionTaskSnapshot::Event {
            event: event.clone(),
            args: args.clone(),
        },
    }
}

fn task_from_snapshot(task: SessionTaskSnapshot) -> SessionTask {
    match task {
        SessionTaskSnapshot::Procedure { name, args } => SessionTask::Procedure { name, args },
        SessionTaskSnapshot::Event { event, args } => SessionTask::Event { event, args },
    }
}

fn snapshot_request(request: &InteractionRequest) -> InteractionRequestSnapshot {
    match request {
        InteractionRequest::Prompt(request) => InteractionRequestSnapshot::Prompt(request.clone()),
        InteractionRequest::Message(message) => {
            InteractionRequestSnapshot::Message(message.clone())
        }
        InteractionRequest::Capability(request) => {
            InteractionRequestSnapshot::Capability(request.clone())
        }
        InteractionRequest::Clock => InteractionRequestSnapshot::Clock,
        InteractionRequest::Timer => InteractionRequestSnapshot::Timer,
        InteractionRequest::RandomSeed => InteractionRequestSnapshot::RandomSeed,
    }
}

fn request_from_snapshot(
    request: InteractionRequestSnapshot,
) -> Result<InteractionRequest, SessionError> {
    Ok(match request {
        InteractionRequestSnapshot::Prompt(request) => InteractionRequest::Prompt(request),
        InteractionRequestSnapshot::Message(message) => InteractionRequest::Message(message),
        InteractionRequestSnapshot::Capability(request) => InteractionRequest::Capability(request),
        InteractionRequestSnapshot::Clock => InteractionRequest::Clock,
        InteractionRequestSnapshot::Timer => InteractionRequest::Timer,
        InteractionRequestSnapshot::RandomSeed => InteractionRequest::RandomSeed,
    })
}

fn snapshot_outcome(outcome: &JournalOutcome) -> JournalOutcomeSnapshot {
    match outcome {
        JournalOutcome::Input(text) => JournalOutcomeSnapshot::Input(text.clone()),
        JournalOutcome::Message(button) => JournalOutcomeSnapshot::Message(*button),
        JournalOutcome::Capability(result) => JournalOutcomeSnapshot::Capability(result.clone()),
        JournalOutcome::Clock(value) => JournalOutcomeSnapshot::Clock(*value),
        JournalOutcome::Timer(value) => JournalOutcomeSnapshot::Timer(*value),
        JournalOutcome::RandomSeed(value) => JournalOutcomeSnapshot::RandomSeed(*value),
        JournalOutcome::Cancelled => JournalOutcomeSnapshot::Cancelled,
        JournalOutcome::Denied { code, detail } => JournalOutcomeSnapshot::Denied {
            code: code.clone(),
            detail: detail.clone(),
        },
        JournalOutcome::Timeout { detail } => JournalOutcomeSnapshot::Timeout {
            detail: detail.clone(),
        },
    }
}

fn outcome_from_snapshot(outcome: JournalOutcomeSnapshot) -> JournalOutcome {
    match outcome {
        JournalOutcomeSnapshot::Input(text) => JournalOutcome::Input(text),
        JournalOutcomeSnapshot::Message(button) => JournalOutcome::Message(button),
        JournalOutcomeSnapshot::Capability(result) => JournalOutcome::Capability(result),
        JournalOutcomeSnapshot::Clock(value) => JournalOutcome::Clock(value),
        JournalOutcomeSnapshot::Timer(value) => JournalOutcome::Timer(value),
        JournalOutcomeSnapshot::RandomSeed(value) => JournalOutcome::RandomSeed(value),
        JournalOutcomeSnapshot::Cancelled => JournalOutcome::Cancelled,
        JournalOutcomeSnapshot::Denied { code, detail } => JournalOutcome::Denied { code, detail },
        JournalOutcomeSnapshot::Timeout { detail } => JournalOutcome::Timeout { detail },
    }
}

fn snapshot_journal_record(record: &InteractionRecord) -> JournalRecordSnapshot {
    JournalRecordSnapshot {
        request: snapshot_request(&record.request),
        outcome: snapshot_outcome(&record.outcome),
        events: record.events.clone(),
    }
}

fn journal_record_from_snapshot(
    record: JournalRecordSnapshot,
) -> Result<InteractionRecord, SessionError> {
    let request = request_from_snapshot(record.request)?;
    let outcome = outcome_from_snapshot(record.outcome);
    if !request_matches_outcome(&request, &outcome) {
        return Err(SessionError::InvalidSnapshot(
            "journal record outcome does not match request kind".to_string(),
        ));
    }
    Ok(InteractionRecord {
        request,
        outcome,
        events: record.events,
    })
}

fn request_matches_outcome(request: &InteractionRequest, outcome: &JournalOutcome) -> bool {
    matches!(
        (request, outcome),
        (InteractionRequest::Prompt(_), JournalOutcome::Input(_))
            | (InteractionRequest::Prompt(_), JournalOutcome::Denied { .. })
            | (InteractionRequest::Prompt(_), JournalOutcome::Cancelled)
            | (
                InteractionRequest::Prompt(_),
                JournalOutcome::Timeout { .. }
            )
            | (InteractionRequest::Message(_), JournalOutcome::Message(_))
            | (
                InteractionRequest::Message(_),
                JournalOutcome::Denied { .. }
            )
            | (InteractionRequest::Message(_), JournalOutcome::Cancelled)
            | (
                InteractionRequest::Message(_),
                JournalOutcome::Timeout { .. }
            )
            | (
                InteractionRequest::Capability(_),
                JournalOutcome::Capability(_)
            )
            | (
                InteractionRequest::Capability(_),
                JournalOutcome::Denied { .. }
            )
            | (InteractionRequest::Capability(_), JournalOutcome::Cancelled)
            | (
                InteractionRequest::Capability(_),
                JournalOutcome::Timeout { .. }
            )
            | (InteractionRequest::Clock, JournalOutcome::Clock(_))
            | (InteractionRequest::Timer, JournalOutcome::Timer(_))
            | (
                InteractionRequest::RandomSeed,
                JournalOutcome::RandomSeed(_)
            )
    )
}
