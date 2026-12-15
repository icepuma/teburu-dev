//! Interaction journal and resumable capability bridge for the interpreter.
//!
//! Every host-dependent interaction (`InputBox`, `MsgBox`, VFS/HTTP/env/
//! clipboard/form/host-object capabilities, injected clock/RNG) is resolved
//! through [`Interpreter`] bridge methods. Each resolved interaction is stored
//! in a deterministic journal. When a host request suspends execution, the
//! session snapshots the interpreter state and replays execution from the
//! pre-run baseline on resume; the journal answers already-resolved
//! interactions without re-invoking the host, so pre-filled and paused/resumed
//! execution execute identical operations and produce identical fuel/effects.

use std::fmt;

use crate::capability::NetworkEffect;
use crate::capability::{
    CapabilityKind, CapabilityPolicy, CapabilityRequest, CapabilityResult, ExecutionEvent,
    FilePickerRequest, FormResponse, InteractionReply, PendingInteraction, PendingInteractionKind,
    VfsOperation, VfsResult,
};
use crate::host::{HostReply, PendingRequest, RequestKind, VbaInputRequest, VbaMessage};
use crate::interpreter::{Interpreter, RuntimeError};
use crate::vfs::{FileEffect, FileEffectKind};

/// Interaction request categories tracked in the journal.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum InteractionRequest {
    Prompt(VbaInputRequest),
    Message(VbaMessage),
    Capability(CapabilityRequest),
    Clock,
    Timer,
    RandomSeed,
}

impl InteractionRequest {
    fn matches(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Prompt(a), Self::Prompt(b)) => a == b,
            (Self::Message(a), Self::Message(b)) => a == b,
            (Self::Capability(a), Self::Capability(b)) => a == b,
            (Self::Clock, Self::Clock)
            | (Self::Timer, Self::Timer)
            | (Self::RandomSeed, Self::RandomSeed) => true,
            _ => false,
        }
    }
}

/// Journaled outcome of a resolved interaction.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum JournalOutcome {
    Input(String),
    Message(u32),
    Capability(CapabilityResult),
    Clock(Option<f64>),
    Timer(Option<f64>),
    RandomSeed(Option<u64>),
    Cancelled,
    Denied { code: String, detail: String },
    Timeout { detail: String },
}

/// One journaled interaction.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct InteractionRecord {
    pub request: InteractionRequest,
    pub outcome: JournalOutcome,
    pub events: Vec<ExecutionEvent>,
}

/// Mutable interaction/replay state, reset for each run/resume attempt.
#[derive(Debug, Clone, Default)]
pub(crate) struct InteractionState {
    pub journal: Vec<InteractionRecord>,
    pub cursor: usize,
    pub replay: bool,
    pub boundary_steps: u64,
    pub events: Vec<ExecutionEvent>,
    pub pending: Option<PendingInteraction>,
}

impl InteractionState {
    pub(crate) fn for_replay(journal: Vec<InteractionRecord>, boundary_steps: u64) -> Self {
        let replay = !journal.is_empty();
        Self {
            journal,
            cursor: 0,
            replay,
            boundary_steps,
            events: Vec::new(),
            pending: None,
        }
    }
}

/// VBA open-file handle (buffered; flushed to VFS on close).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OpenVbaFile {
    pub path: String,
    pub mode: crate::ast::FileMode,
    pub number: u16,
    pub content: Vec<u8>,
    pub position: usize,
    pub record_len: usize,
    pub dirty: bool,
}

/// Deterministic `Dir()` iteration state.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DirIteration {
    pub pattern: String,
    pub entries: Vec<String>,
    pub index: usize,
}

impl Interpreter {
    /// Returns the pending interaction, if any.
    #[must_use]
    pub fn pending_interaction(&self) -> Option<&PendingInteraction> {
        self.interaction.pending.as_ref()
    }

    /// Returns events emitted so far in the current run/replay.
    #[must_use]
    pub fn execution_events(&self) -> &[ExecutionEvent] {
        &self.interaction.events
    }

    /// Returns the current interaction journal length.
    #[must_use]
    pub fn journal_len(&self) -> usize {
        self.interaction.journal.len()
    }

    /// Installs replay state for a resumed run.
    pub(crate) fn install_replay(&mut self, journal: Vec<InteractionRecord>, boundary_steps: u64) {
        self.interaction = InteractionState::for_replay(journal, boundary_steps);
    }

    /// Starts a fresh non-replay interaction session.
    pub(crate) fn reset_interaction(&mut self) {
        self.interaction = InteractionState::default();
    }

    fn next_request_id(&self) -> String {
        format!("req-{}", self.interaction.cursor + 1)
    }

    fn resolve_interaction(
        &mut self,
        request: InteractionRequest,
    ) -> Result<JournalOutcome, RuntimeError> {
        // Replay path: consume the journaled record without calling the host.
        if self.interaction.cursor < self.interaction.journal.len() {
            let record = self.interaction.journal[self.interaction.cursor].clone();
            if !request.matches(&record.request) {
                return Err(RuntimeError::Unsupported {
                    code: "vba.runtime.replay_mismatch",
                    feature: "resume".to_string(),
                    detail: "replayed interaction did not match the journaled request".to_string(),
                });
            }
            self.interaction.cursor += 1;
            if self.interaction.replay && self.interaction.cursor == self.interaction.journal.len()
            {
                self.interaction.replay = false;
                self.steps = self.interaction.boundary_steps;
            }
            self.interaction.events.extend(record.events.clone());
            return Ok(record.outcome);
        }
        // New interaction path.
        if self.interaction.replay {
            self.interaction.replay = false;
            self.steps = self.interaction.boundary_steps;
        }
        let pending_id = self.next_request_id();
        let outcome = match &request {
            InteractionRequest::Prompt(input_request) => {
                match self.host.request_input(input_request) {
                    HostReply::Ready(text) => JournalOutcome::Input(text),
                    HostReply::Pending(_) => {
                        return self.suspend_prompt(&pending_id, input_request);
                    }
                    HostReply::Denied { code, detail } => JournalOutcome::Denied { code, detail },
                }
            }
            InteractionRequest::Message(message) => match self.host.respond_message(message) {
                HostReply::Ready(button) => JournalOutcome::Message(button),
                HostReply::Pending(_) => return self.suspend_message(&pending_id, message),
                HostReply::Denied { code, detail } => JournalOutcome::Denied { code, detail },
            },
            InteractionRequest::Capability(capability) => {
                match self.host.resolve_capability(capability) {
                    HostReply::Ready(result) => JournalOutcome::Capability(result),
                    HostReply::Pending(_) => return self.suspend_capability(capability),
                    HostReply::Denied { code, detail } => {
                        JournalOutcome::Capability(CapabilityResult::Denied { code, detail })
                    }
                }
            }
            InteractionRequest::Clock => JournalOutcome::Clock(self.host.now_serial()),
            InteractionRequest::Timer => JournalOutcome::Timer(self.host.timer_seconds()),
            InteractionRequest::RandomSeed => JournalOutcome::RandomSeed(self.host.random_seed()),
        };
        let events = events_for(&request, &outcome);
        self.interaction.events.extend(events.clone());
        self.interaction.journal.push(InteractionRecord {
            request,
            outcome: outcome.clone(),
            events,
        });
        self.interaction.cursor = self.interaction.journal.len();
        Ok(outcome)
    }

    fn suspend_prompt(
        &mut self,
        id: &str,
        request: &VbaInputRequest,
    ) -> Result<JournalOutcome, RuntimeError> {
        let summary = PendingRequest::new(
            id,
            RequestKind::Input,
            request.prompt.clone(),
            format!("inputbox title='{}'", request.title),
        );
        self.interaction.events.push(ExecutionEvent::Prompt {
            prompt: request.prompt.clone(),
            title: request.title.clone(),
            default_value: request.default_value.clone(),
        });
        self.interaction.pending = Some(PendingInteraction {
            id: id.to_string(),
            kind: PendingInteractionKind::Input(request.clone()),
            summary: summary.clone(),
        });
        Err(RuntimeError::Suspended(summary))
    }

    fn suspend_message(
        &mut self,
        id: &str,
        message: &VbaMessage,
    ) -> Result<JournalOutcome, RuntimeError> {
        let summary = PendingRequest::new(
            id,
            RequestKind::Message,
            message.prompt.clone(),
            format!("msgbox buttons={}", message.buttons),
        );
        self.interaction.events.push(ExecutionEvent::Message {
            prompt: message.prompt.clone(),
            buttons: message.buttons,
            kind: message.kind,
            title: message.title.clone(),
            response: None,
        });
        self.interaction.pending = Some(PendingInteraction {
            id: id.to_string(),
            kind: PendingInteractionKind::Message(message.clone()),
            summary: summary.clone(),
        });
        Err(RuntimeError::Suspended(summary))
    }

    fn suspend_capability(
        &mut self,
        request: &CapabilityRequest,
    ) -> Result<JournalOutcome, RuntimeError> {
        if let CapabilityKind::FormShow { name, spec } = &request.kind {
            self.interaction.events.push(ExecutionEvent::FormShown {
                form: name.clone(),
                spec: Box::new(spec.clone()),
            });
        }
        let summary = PendingRequest::new(
            request.id.clone(),
            RequestKind::Capability,
            request.description.clone(),
            format!("{}:{}", request.kind_name(), request.id),
        );
        self.interaction.pending = Some(PendingInteraction {
            id: request.id.clone(),
            kind: PendingInteractionKind::Capability(request.clone()),
            summary: summary.clone(),
        });
        Err(RuntimeError::Suspended(summary))
    }

    /// Applies a validated host reply to a pending interaction (used by
    /// session resume logic to build the journal outcome).
    pub(crate) fn outcome_from_reply(
        pending: &PendingInteraction,
        reply: &InteractionReply,
    ) -> JournalOutcome {
        match reply {
            InteractionReply::Input(text) => match &pending.kind {
                PendingInteractionKind::Input(_) => JournalOutcome::Input(text.clone()),
                _ => JournalOutcome::Denied {
                    code: "vba.capability.reply_mismatch".to_string(),
                    detail: "input reply did not match pending request".to_string(),
                },
            },
            InteractionReply::Message(button) => JournalOutcome::Message(*button),
            InteractionReply::Capability(result) => JournalOutcome::Capability(result.clone()),
            InteractionReply::Cancelled => JournalOutcome::Cancelled,
            InteractionReply::Denied { code, detail } => JournalOutcome::Denied {
                code: code.clone(),
                detail: detail.clone(),
            },
            InteractionReply::Timeout { detail } => JournalOutcome::Timeout {
                detail: detail.clone(),
            },
        }
    }

    /// Computes events that a journaled reply would emit so the session can
    /// append the resumed record consistently.
    pub(crate) fn events_for_reply(
        pending: &PendingInteraction,
        reply: &InteractionReply,
    ) -> Vec<ExecutionEvent> {
        let request = match &pending.kind {
            PendingInteractionKind::Input(input) => InteractionRequest::Prompt(input.clone()),
            PendingInteractionKind::Message(message) => {
                InteractionRequest::Message(message.clone())
            }
            PendingInteractionKind::Capability(capability) => {
                InteractionRequest::Capability(capability.clone())
            }
        };
        let outcome = Self::outcome_from_reply(pending, reply);
        events_for(&request, &outcome)
    }

    // ---- public host-boundary helpers used by stdlib/interpreter ----------

    /// Requests an `InputBox` value.
    pub(crate) fn bridge_input_box(
        &mut self,
        request: VbaInputRequest,
    ) -> Result<String, RuntimeError> {
        match self.resolve_interaction(InteractionRequest::Prompt(request))? {
            JournalOutcome::Input(text) => Ok(text),
            JournalOutcome::Cancelled => Ok(String::new()),
            JournalOutcome::Denied { code, detail } => Err(RuntimeError::Unsupported {
                code: "vba.capability.input_unavailable",
                feature: "InputBox".to_string(),
                detail: format!("{code}: {detail}"),
            }),
            JournalOutcome::Timeout { detail } => Err(RuntimeError::Unsupported {
                code: "vba.capability.timeout",
                feature: "InputBox".to_string(),
                detail,
            }),
            other => Err(RuntimeError::Unsupported {
                code: "vba.capability.reply_mismatch",
                feature: "InputBox".to_string(),
                detail: format!("unexpected journal outcome {other:?}"),
            }),
        }
    }

    /// Emits a `MsgBox` message and obtains the button response.
    pub(crate) fn bridge_msg_box(&mut self, message: VbaMessage) -> Result<u32, RuntimeError> {
        match self.resolve_interaction(InteractionRequest::Message(message))? {
            JournalOutcome::Message(button) => Ok(button),
            JournalOutcome::Cancelled => Ok(2),
            JournalOutcome::Denied { code, detail } => Err(RuntimeError::Unsupported {
                code: "vba.capability.message_unavailable",
                feature: "MsgBox".to_string(),
                detail: format!("{code}: {detail}"),
            }),
            JournalOutcome::Timeout { detail } => Err(RuntimeError::Unsupported {
                code: "vba.capability.timeout",
                feature: "MsgBox".to_string(),
                detail,
            }),
            other => Err(RuntimeError::Unsupported {
                code: "vba.capability.reply_mismatch",
                feature: "MsgBox".to_string(),
                detail: format!("unexpected journal outcome {other:?}"),
            }),
        }
    }

    /// Issues a capability request and returns the host result (including
    /// `Denied`/`Failed`/`Timeout`/`Cancelled` results as data).
    pub(crate) fn bridge_capability(
        &mut self,
        kind: CapabilityKind,
        policy: CapabilityPolicy,
        description: &str,
    ) -> Result<CapabilityResult, RuntimeError> {
        let id = self.next_request_id();
        self.interaction.pending = None;
        let request = CapabilityRequest {
            id,
            kind,
            policy,
            description: description.to_string(),
            origin: None,
        };
        match self.resolve_interaction(InteractionRequest::Capability(request))? {
            JournalOutcome::Capability(result) => Ok(result),
            JournalOutcome::Cancelled => Ok(CapabilityResult::Cancelled),
            JournalOutcome::Denied { code, detail } => {
                Ok(CapabilityResult::Denied { code, detail })
            }
            JournalOutcome::Timeout { detail } => Ok(CapabilityResult::Timeout { detail }),
            other => Err(RuntimeError::Unsupported {
                code: "vba.capability.reply_mismatch",
                feature: "capability".to_string(),
                detail: format!("unexpected journal outcome {other:?}"),
            }),
        }
    }

    /// Issues a VFS capability request.
    pub(crate) fn bridge_vfs(
        &mut self,
        operation: VfsOperation,
    ) -> Result<CapabilityResult, RuntimeError> {
        let description = format!("vfs {} '{}'", operation.name(), operation.path());
        self.bridge_capability(
            CapabilityKind::Vfs(operation),
            CapabilityPolicy::default(),
            &description,
        )
    }

    /// Issues an environment lookup.
    pub(crate) fn bridge_environment(
        &mut self,
        name: &str,
    ) -> Result<CapabilityResult, RuntimeError> {
        let description = format!("environment lookup '{name}'");
        self.bridge_capability(
            CapabilityKind::EnvironmentLookup {
                name: name.to_string(),
            },
            CapabilityPolicy::default(),
            &description,
        )
    }

    /// Issues a clipboard operation.
    pub(crate) fn bridge_clipboard(
        &mut self,
        operation: crate::capability::ClipboardOperation,
    ) -> Result<CapabilityResult, RuntimeError> {
        let description = "clipboard".to_string();
        self.bridge_capability(
            CapabilityKind::Clipboard(operation),
            CapabilityPolicy::default(),
            &description,
        )
    }

    /// Issues a file picker request.
    pub(crate) fn bridge_file_picker(
        &mut self,
        request: FilePickerRequest,
    ) -> Result<CapabilityResult, RuntimeError> {
        let description = format!("file picker {:?}", request.mode);
        self.bridge_capability(
            CapabilityKind::FilePicker(request),
            CapabilityPolicy::default(),
            &description,
        )
    }

    /// Issues a UserForm show request.
    pub(crate) fn bridge_form_show(
        &mut self,
        name: &str,
        spec: crate::capability::FormSpec,
    ) -> Result<FormResponse, RuntimeError> {
        let description = format!("form '{name}'");
        let policy = CapabilityPolicy {
            allowlist: vec![name.to_string()],
            ..CapabilityPolicy::default()
        };
        let result = self.bridge_capability(
            CapabilityKind::FormShow {
                name: name.to_string(),
                spec,
            },
            policy,
            &description,
        )?;
        match result {
            CapabilityResult::Form(response) => Ok(response),
            CapabilityResult::Cancelled => Ok(FormResponse {
                values: Default::default(),
                cancelled: true,
            }),
            CapabilityResult::Denied { code, detail } => Err(RuntimeError::Denied {
                code: "vba.capability.form_denied",
                construct: format!("UserForm.show {name}"),
                detail: format!("{code}: {detail}"),
            }),
            CapabilityResult::Timeout { detail } => Err(RuntimeError::Unsupported {
                code: "vba.capability.timeout",
                feature: format!("UserForm.show {name}"),
                detail,
            }),
            CapabilityResult::Failed { detail } => Err(RuntimeError::Unsupported {
                code: "vba.capability.form_failed",
                feature: format!("UserForm.show {name}"),
                detail,
            }),
            _ => Err(RuntimeError::Unsupported {
                code: "vba.capability.reply_mismatch",
                feature: "form".to_string(),
                detail: "host returned a non-form capability result".to_string(),
            }),
        }
    }

    /// Issues a deterministic host-control request (`DoEvents`, `Beep`, `Wait`).
    pub(crate) fn bridge_host_control(
        &mut self,
        operation: crate::capability::HostControlOperation,
        feature: &str,
    ) -> Result<(), RuntimeError> {
        let description = format!(
            "host control {} ({} ms)",
            operation.name(),
            operation.milliseconds()
        );
        match self.bridge_capability(
            CapabilityKind::HostControl(operation),
            CapabilityPolicy::default(),
            &description,
        )? {
            CapabilityResult::HostControl => Ok(()),
            CapabilityResult::Denied { code, detail } => Err(RuntimeError::Unsupported {
                code: "vba.capability.host_control_unavailable",
                feature: feature.to_string(),
                detail: format!("{code}: {detail}"),
            }),
            CapabilityResult::Failed { detail } => Err(RuntimeError::Unsupported {
                code: "vba.capability.host_control_failed",
                feature: feature.to_string(),
                detail,
            }),
            CapabilityResult::Timeout { detail } => Err(RuntimeError::Unsupported {
                code: "vba.capability.timeout",
                feature: feature.to_string(),
                detail,
            }),
            CapabilityResult::Cancelled => Err(RuntimeError::Unsupported {
                code: "vba.capability.cancelled",
                feature: feature.to_string(),
                detail: "host control was cancelled".to_string(),
            }),
            _ => Err(RuntimeError::Unsupported {
                code: "vba.capability.reply_mismatch",
                feature: feature.to_string(),
                detail: "host returned a non-control capability result".to_string(),
            }),
        }
    }

    /// Reads the injected clock serial through the journal.
    pub(crate) fn bridge_now(&mut self) -> Result<Option<f64>, RuntimeError> {
        match self.resolve_interaction(InteractionRequest::Clock)? {
            JournalOutcome::Clock(value) => Ok(value),
            other => Err(replay_kind_error(other)),
        }
    }

    /// Reads the injected timer seconds through the journal.
    pub(crate) fn bridge_timer(&mut self) -> Result<Option<f64>, RuntimeError> {
        match self.resolve_interaction(InteractionRequest::Timer)? {
            JournalOutcome::Timer(value) => Ok(value),
            other => Err(replay_kind_error(other)),
        }
    }

    /// Reads the injected RNG seed through the journal.
    pub(crate) fn bridge_random_seed(&mut self) -> Result<Option<u64>, RuntimeError> {
        match self.resolve_interaction(InteractionRequest::RandomSeed)? {
            JournalOutcome::RandomSeed(value) => Ok(value),
            other => Err(replay_kind_error(other)),
        }
    }
}

fn replay_kind_error(outcome: JournalOutcome) -> RuntimeError {
    RuntimeError::Unsupported {
        code: "vba.capability.reply_mismatch",
        feature: "interaction".to_string(),
        detail: format!("unexpected journal outcome {outcome:?}"),
    }
}

fn events_for(request: &InteractionRequest, outcome: &JournalOutcome) -> Vec<ExecutionEvent> {
    match (request, outcome) {
        (InteractionRequest::Prompt(input), _) => vec![ExecutionEvent::Prompt {
            prompt: input.prompt.clone(),
            title: input.title.clone(),
            default_value: input.default_value.clone(),
        }],
        (InteractionRequest::Message(message), JournalOutcome::Message(button)) => {
            vec![ExecutionEvent::Message {
                prompt: message.prompt.clone(),
                buttons: message.buttons,
                kind: message.kind,
                title: message.title.clone(),
                response: Some(*button),
            }]
        }
        (InteractionRequest::Message(message), JournalOutcome::Cancelled) => {
            vec![ExecutionEvent::Message {
                prompt: message.prompt.clone(),
                buttons: message.buttons,
                kind: message.kind,
                title: message.title.clone(),
                response: Some(2),
            }]
        }
        (InteractionRequest::Message(message), _) => vec![ExecutionEvent::Message {
            prompt: message.prompt.clone(),
            buttons: message.buttons,
            kind: message.kind,
            title: message.title.clone(),
            response: None,
        }],
        (InteractionRequest::Capability(capability), JournalOutcome::Capability(result)) => {
            capability_events(&capability.kind, result)
        }
        (InteractionRequest::Capability(capability), JournalOutcome::Denied { code, detail }) => {
            vec![ExecutionEvent::PolicyDenied {
                code: code.clone(),
                detail: format!("{}: {detail}", capability.kind_name()),
            }]
        }
        (InteractionRequest::Capability(capability), JournalOutcome::Timeout { detail }) => {
            vec![ExecutionEvent::PolicyDenied {
                code: "vba.capability.timeout".to_string(),
                detail: format!("{}: {detail}", capability.kind_name()),
            }]
        }
        (InteractionRequest::Capability(capability), JournalOutcome::Cancelled) => {
            vec![ExecutionEvent::PolicyDenied {
                code: "vba.capability.cancelled".to_string(),
                detail: format!("{} cancelled", capability.kind_name()),
            }]
        }
        _ => Vec::new(),
    }
}

fn capability_events(kind: &CapabilityKind, result: &CapabilityResult) -> Vec<ExecutionEvent> {
    let mut events = Vec::new();
    match (kind, result) {
        (CapabilityKind::FormShow { name, spec }, CapabilityResult::Form(response)) => {
            events.push(ExecutionEvent::FormShown {
                form: name.clone(),
                spec: Box::new(spec.clone()),
            });
            events.push(ExecutionEvent::FormResult {
                form: name.clone(),
                cancelled: response.cancelled,
            });
        }
        (CapabilityKind::FormShow { name, .. }, CapabilityResult::Cancelled) => {
            events.push(ExecutionEvent::FormResult {
                form: name.clone(),
                cancelled: true,
            });
        }
        (CapabilityKind::Vfs(operation), CapabilityResult::Vfs(vfs_result)) => match operation {
            VfsOperation::Write { path, data } => {
                if matches!(vfs_result, VfsResult::Written(_)) {
                    events.push(ExecutionEvent::File(FileEffect {
                        kind: FileEffectKind::Write,
                        path: normalize_display_path(path),
                        source: None,
                        bytes: data.len() as u64,
                    }));
                }
            }
            VfsOperation::Append { path, data } => {
                if matches!(vfs_result, VfsResult::Written(_)) {
                    events.push(ExecutionEvent::File(FileEffect {
                        kind: FileEffectKind::Write,
                        path: normalize_display_path(path),
                        source: None,
                        bytes: data.len() as u64,
                    }));
                }
            }
            VfsOperation::CreateDir { path } => {
                if matches!(vfs_result, VfsResult::Ok) {
                    events.push(ExecutionEvent::File(FileEffect {
                        kind: FileEffectKind::CreateDir,
                        path: normalize_display_path(path),
                        source: None,
                        bytes: 0,
                    }));
                }
            }
            VfsOperation::Remove { path } => {
                if matches!(vfs_result, VfsResult::Ok) {
                    events.push(ExecutionEvent::File(FileEffect {
                        kind: FileEffectKind::Remove,
                        path: normalize_display_path(path),
                        source: None,
                        bytes: 0,
                    }));
                }
            }
            _ => {}
        },
        (CapabilityKind::Http(request), CapabilityResult::Http(response)) => {
            let request_bytes = request.body.as_ref().map_or(0, |body| body.len() as u64);
            events.push(ExecutionEvent::Network(NetworkEffect {
                method: request.method.to_ascii_uppercase(),
                url: request.url.clone(),
                final_url: response.final_url.clone(),
                status: response.status,
                request_bytes,
                response_bytes: response.body.len() as u64,
                redirects: if response.final_url.is_some() { 1 } else { 0 },
            }));
        }
        (CapabilityKind::Http(request), CapabilityResult::Denied { code, detail }) => {
            events.push(ExecutionEvent::PolicyDenied {
                code: code.clone(),
                detail: format!("{} {}: {detail}", request.method, request.url),
            });
        }
        (CapabilityKind::Http(request), CapabilityResult::Timeout { detail }) => {
            events.push(ExecutionEvent::PolicyDenied {
                code: "vba.network.timeout".to_string(),
                detail: format!("{} {}: {detail}", request.method, request.url),
            });
        }
        (CapabilityKind::Http(request), CapabilityResult::Failed { detail }) => {
            events.push(ExecutionEvent::PolicyDenied {
                code: "vba.network.transport_failed".to_string(),
                detail: format!("{} {}: {detail}", request.method, request.url),
            });
        }
        (CapabilityKind::EnvironmentLookup { name }, CapabilityResult::Environment(value)) => {
            events.push(ExecutionEvent::EnvironmentLookup {
                name: name.clone(),
                found: value.is_some(),
            });
        }
        (CapabilityKind::Clipboard(operation), CapabilityResult::Clipboard(data)) => {
            let (operation, bytes) = match operation {
                crate::capability::ClipboardOperation::ReadText => {
                    ("read_text", data.text.as_ref().map_or(0, String::len))
                }
                crate::capability::ClipboardOperation::WriteText(text) => {
                    ("write_text", text.len())
                }
                crate::capability::ClipboardOperation::ReadBytes => {
                    ("read_bytes", data.bytes.as_ref().map_or(0, Vec::len))
                }
                crate::capability::ClipboardOperation::WriteBytes(bytes) => {
                    ("write_bytes", bytes.len())
                }
            };
            events.push(ExecutionEvent::Clipboard { operation, bytes });
        }
        (CapabilityKind::FilePicker(_), CapabilityResult::FilePicker(selected)) => {
            events.push(ExecutionEvent::FilePicker {
                selected: selected.clone(),
            });
        }
        (CapabilityKind::HostObject(request), CapabilityResult::HostObject { .. }) => {
            events.push(ExecutionEvent::HostObjectCreated {
                prog_id: request.prog_id.clone(),
            });
        }
        (CapabilityKind::HostControl(operation), CapabilityResult::HostControl) => {
            events.push(ExecutionEvent::HostControl {
                operation: operation.name(),
                milliseconds: operation.milliseconds(),
            });
        }
        (_, CapabilityResult::Denied { code, detail }) => {
            events.push(ExecutionEvent::PolicyDenied {
                code: code.clone(),
                detail: detail.clone(),
            });
        }
        (_, CapabilityResult::Timeout { detail }) => {
            events.push(ExecutionEvent::PolicyDenied {
                code: "vba.capability.timeout".to_string(),
                detail: detail.clone(),
            });
        }
        _ => {}
    }
    events
}

impl fmt::Display for InteractionRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Prompt(request) => write!(formatter, "prompt '{}'", request.prompt),
            Self::Message(message) => write!(formatter, "message '{}'", message.prompt),
            Self::Capability(request) => {
                write!(
                    formatter,
                    "capability {} ({})",
                    request.kind_name(),
                    request.id
                )
            }
            Self::Clock => write!(formatter, "clock"),
            Self::Timer => write!(formatter, "timer"),
            Self::RandomSeed => write!(formatter, "random seed"),
        }
    }
}

fn normalize_display_path(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    normalized
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect::<Vec<_>>()
        .join("/")
}
