//! Session transition and replay errors.

use super::{SessionState, fmt};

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
