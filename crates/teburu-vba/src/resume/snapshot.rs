//! Serializable session tasks, interaction history and session state.

use super::{
    ExecutionEvent, ExecutionReport, PendingInteraction, SessionState, Value, VbaInputRequest,
    VbaMessage,
};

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
#[expect(
    clippy::large_enum_variant,
    reason = "variant shapes mirror host/protocol objects; boxing would obscure them"
)]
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

/// Public, serializable observable state of a [`super::VbaSession`].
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
