use super::{
    CloneContext, InteractionRecord, InteractionReply, InteractionRequest,
    InteractionRequestSnapshot, JournalOutcome, JournalOutcomeSnapshot, JournalRecordSnapshot,
    RuntimeSnapshot, SessionError, SessionOutcome, SessionTask, SessionTaskSnapshot, SnapshotInner,
    VbaSession,
};

impl VbaSession {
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

pub(super) fn reply_kind_name(reply: &InteractionReply) -> &'static str {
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
    pub(super) fn capture_from_parts(inner: &SnapshotInner) -> Self {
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
                model: inner
                    .model
                    .deep_clone_with(&mut |value| context.clone_value(value)),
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

pub(super) fn snapshot_task(task: &SessionTask) -> SessionTaskSnapshot {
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

pub(super) fn task_from_snapshot(task: SessionTaskSnapshot) -> SessionTask {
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

pub(super) fn snapshot_journal_record(record: &InteractionRecord) -> JournalRecordSnapshot {
    JournalRecordSnapshot {
        request: snapshot_request(&record.request),
        outcome: snapshot_outcome(&record.outcome),
        events: record.events.clone(),
    }
}

pub(super) fn journal_record_from_snapshot(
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
        (
            InteractionRequest::Prompt(_),
            JournalOutcome::Input(_)
                | JournalOutcome::Denied { .. }
                | JournalOutcome::Cancelled
                | JournalOutcome::Timeout { .. }
        ) | (
            InteractionRequest::Message(_),
            JournalOutcome::Message(_)
                | JournalOutcome::Denied { .. }
                | JournalOutcome::Cancelled
                | JournalOutcome::Timeout { .. }
        ) | (
            InteractionRequest::Capability(_),
            JournalOutcome::Capability(_)
                | JournalOutcome::Denied { .. }
                | JournalOutcome::Cancelled
                | JournalOutcome::Timeout { .. }
        ) | (InteractionRequest::Clock, JournalOutcome::Clock(_))
            | (InteractionRequest::Timer, JournalOutcome::Timer(_))
            | (
                InteractionRequest::RandomSeed,
                JournalOutcome::RandomSeed(_)
            )
    )
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use crate::interpreter::{Interpreter, Program};
    use crate::object_model::HostObject;
    use crate::resume::VbaSession;
    use crate::value::Value;

    #[test]
    fn runtime_snapshot_deep_clones_dictionary_arrays_and_udts() {
        let source = concat!(
            "Type Pair\n",
            "    X As Long\n",
            "End Type\n",
            "Public Store As Object\n",
            "Sub Seed()\n",
            "    Set Store = CreateObject(\"Scripting.Dictionary\")\n",
            "    Dim a(0 To 1) As Long\n",
            "    a(0) = 42\n",
            "    a(1) = 43\n",
            "    Store.Add \"arr\", a\n",
            "    Dim p As Pair\n",
            "    p.X = 7\n",
            "    Store.Add \"udt\", p\n",
            "End Sub\n",
            "Function ReadBoth() As String\n",
            "    Dim v As Variant\n",
            "    v = Store(\"arr\")\n",
            "    Dim p As Pair\n",
            "    p = Store(\"udt\")\n",
            "    ReadBoth = CStr(v(0)) & \":\" & CStr(p.X)\n",
            "End Function\n",
        );
        let program = Program::from_source(source).expect("parses");
        let mut interp = Interpreter::new(program);
        interp.enable_object_model();
        interp.enable_default_object_factories();
        interp.run("Seed", &[]).expect("seed");

        let mut session = VbaSession::new(interp);
        let snap = session.snapshot();

        let (mut arr_ptr, mut udt_ptr) = (0usize, 0usize);
        for object in session.interpreter().object_model().objects() {
            if let HostObject::Dictionary(dict) = object {
                for (key, value) in &dict.entries {
                    match (key.as_str(), value) {
                        ("arr", Value::Array(arr)) => {
                            arr_ptr = Rc::as_ptr(arr) as usize;
                            arr.borrow_mut().elements[0] = Value::Long(9999);
                        }
                        ("udt", Value::Udt(udt)) => {
                            udt_ptr = Rc::as_ptr(udt) as usize;
                            if let Some(field) = udt.borrow_mut().fields.get_mut("x") {
                                field.value = Value::Long(8888);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        assert_ne!(arr_ptr, 0);
        assert_ne!(udt_ptr, 0);
        assert_eq!(
            session
                .interpreter_mut()
                .run("ReadBoth", &[])
                .expect("mutated read"),
            Value::String("9999:8888".to_string())
        );

        session.restore_snapshot(snap).expect("restore snapshot");
        let (mut restored_arr_ptr, mut restored_udt_ptr) = (0usize, 0usize);
        for object in session.interpreter().object_model().objects() {
            if let HostObject::Dictionary(dict) = object {
                for (key, value) in &dict.entries {
                    match (key.as_str(), value) {
                        ("arr", Value::Array(arr)) => restored_arr_ptr = Rc::as_ptr(arr) as usize,
                        ("udt", Value::Udt(udt)) => restored_udt_ptr = Rc::as_ptr(udt) as usize,
                        _ => {}
                    }
                }
            }
        }
        assert_ne!(arr_ptr, restored_arr_ptr);
        assert_ne!(udt_ptr, restored_udt_ptr);
        assert_eq!(
            session
                .interpreter_mut()
                .run("ReadBoth", &[])
                .expect("restored read"),
            Value::String("42:7".to_string())
        );
    }
}
