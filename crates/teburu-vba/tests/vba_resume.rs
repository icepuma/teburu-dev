//! Resumable session tests: suspension state preservation, parity with
//! pre-filled execution, snapshot/restore, cancellation/decline/timeout,
//! atomic response validation, limits, and fuel accounting.

use teburu_vba::{
    CapabilityResult, ExecutionLimits, HostReply, HostServices, InteractionReply, Interpreter,
    PendingInteractionKind, Program, SandboxHost, SessionError, SessionOutcome, SessionState,
    Value, VbaSession,
};

fn session(source: &str, host: SandboxHost) -> VbaSession {
    let mut interpreter = Interpreter::with_host(
        Program::from_source(source).expect("program"),
        ExecutionLimits::default(),
        Box::new(host),
    );
    interpreter.enable_object_model();
    interpreter.enable_default_object_factories();
    VbaSession::new(interpreter)
}

fn completed(outcome: SessionOutcome) -> teburu_vba::ExecutionReport {
    match outcome {
        SessionOutcome::Completed(report) => report,
        other => panic!("expected completion, got {other:?}"),
    }
}

fn failed(outcome: SessionOutcome) -> teburu_vba::ExecutionReport {
    match outcome {
        SessionOutcome::Failed(report) => report,
        other => panic!("expected failure, got {other:?}"),
    }
}

fn pending_id(outcome: &SessionOutcome) -> String {
    match outcome {
        SessionOutcome::InputRequired { pending, .. } => pending.id.clone(),
        other => panic!("expected pending, got {other:?}"),
    }
}

#[test]
fn pause_resume_preserves_recursive_locals_call_stack_and_module_state() {
    let source = concat!(
        "Public Counter As Long\n",
        "Function Fact(ByVal n As Long) As Long\n",
        "    Dim local As Long\n",
        "    local = n * 10\n",
        "    If n <= 1 Then\n",
        "        Fact = 1\n",
        "        Exit Function\n",
        "    End If\n",
        "    Dim prompt As String\n",
        "    prompt = InputBox(\"n=\" & CStr(n))\n",
        "    Counter = Counter + 1\n",
        "    Fact = n * Fact(n - 1) + Len(prompt) * 0\n",
        "    Fact = Fact + (local - local)\n",
        "End Function\n",
        "Function Main() As String\n",
        "    Main = CStr(Fact(4)) & \"|\" & CStr(Counter)\n",
        "End Function\n",
    );
    // Pre-filled reference.
    let host = SandboxHost::new()
        .with_input("a")
        .with_input("b")
        .with_input("c");
    let mut prefilled = session(source, host);
    let expected = completed(prefilled.start("Main", &[])).result.unwrap();
    assert_eq!(expected, Value::String("24|3".to_string()));

    // Resumed.
    let mut host = SandboxHost::new();
    host.defer_inputs = true;
    let mut session = session(source, host);
    let mut outcome = session.start("Main", &[]);
    let mut prompts = Vec::new();
    while let SessionOutcome::InputRequired { pending, .. } = &outcome {
        let PendingInteractionKind::Input(request) = &pending.kind else {
            panic!("expected prompt");
        };
        prompts.push(request.prompt.clone());
        let id = pending.id.clone();
        outcome = session.provide_input(&id, "x").expect("resume");
    }
    assert_eq!(prompts, vec!["n=4", "n=3", "n=2"]);
    let report = completed(outcome);
    assert_eq!(report.result, Some(expected));
    assert_eq!(
        report.steps,
        prefilled.report().steps,
        "fuel parity across 3 suspensions"
    );
    assert_eq!(session.journal_len(), 3);
}

#[test]
fn static_locals_class_collections_and_dictionary_state_survive_suspension() {
    let source = concat!(
        "Class Box\n",
        "Public Value As Long\n",
        "Public Sub Bump(ByVal n As Long)\n",
        "    Value = Value + n\n",
        "End Sub\n",
        "End Class\n",
        "Function Main() As String\n",
        "    Static calls As Long\n",
        "    calls = calls + 1\n",
        "    Dim b As New Box\n",
        "    b.Bump 5\n",
        "    Dim c As Collection\n",
        "    Set c = New Collection\n",
        "    c.Add \"first\"\n",
        "    Dim d As Object\n",
        "    Set d = CreateObject(\"Scripting.Dictionary\")\n",
        "    d.Add \"k\", 1\n",
        "    Dim ignored As String\n",
        "    ignored = InputBox(\"pause\")\n",
        "    b.Bump 7\n",
        "    c.Add \"second\"\n",
        "    d(\"k\") = d(\"k\") + 2\n",
        "    Main = CStr(calls) & \"|\" & CStr(b.Value) & \"|\" & CStr(c.Count) & \"|\" & CStr(d(\"k\")) & \"|\" & CStr(IsEmpty(Ignored))\n",
        "End Function\n",
    );
    // Class syntax `Class Box ... End Class` isn't standard source module syntax;
    // use a class module instead via helper below.
    let _ = source;
    let class_module = teburu_vba::parse_module(
        "Public Value As Long\nPublic Sub Bump(ByVal n As Long)\n    Value = Value + n\nEnd Sub\n",
    )
    .unwrap();
    let module = teburu_vba::parse_module(concat!(
        "Function Main() As String\n",
        "    Static calls As Long\n",
        "    calls = calls + 1\n",
        "    Dim b As Box\n",
        "    Set b = New Box\n",
        "    b.Bump 5\n",
        "    Dim c As Collection\n",
        "    Set c = New Collection\n",
        "    c.Add \"first\"\n",
        "    Dim d As Object\n",
        "    Set d = CreateObject(\"Scripting.Dictionary\")\n",
        "    d.Add \"k\", 1\n",
        "    Dim ignored As String\n",
        "    ignored = InputBox(\"pause\")\n",
        "    b.Bump 7\n",
        "    c.Add \"second\"\n",
        "    d(\"k\") = d(\"k\") + 2\n",
        "    Main = CStr(calls) & \"|\" & CStr(b.Value) & \"|\" & CStr(c.Count) & \"|\" & CStr(d(\"k\"))\n",
        "End Function\n",
    ))
    .unwrap();
    let program = Program::from_parsed(vec![
        teburu_vba::ParsedModule {
            name: "Box".to_string(),
            kind: teburu_vba::ModuleKind::Class,
            module: class_module,
        },
        teburu_vba::ParsedModule {
            name: "Module1".to_string(),
            kind: teburu_vba::ModuleKind::Standard,
            module,
        },
    ]);
    let mut interpreter = Interpreter::with_host(
        program,
        ExecutionLimits::default(),
        Box::new(SandboxHost::new().with_input("ok")),
    );
    interpreter.enable_object_model();
    interpreter.enable_default_object_factories();
    let mut prefilled = VbaSession::new(interpreter);
    let expected = completed(prefilled.start("Main", &[])).result.unwrap();
    assert_eq!(expected, Value::String("1|12|2|3".to_string()));

    // Rebuild for resumed run.
    let class_module = teburu_vba::parse_module(
        "Public Value As Long\nPublic Sub Bump(ByVal n As Long)\n    Value = Value + n\nEnd Sub\n",
    )
    .unwrap();
    let module = teburu_vba::parse_module(concat!(
        "Function Main() As String\n",
        "    Static calls As Long\n",
        "    calls = calls + 1\n",
        "    Dim b As Box\n",
        "    Set b = New Box\n",
        "    b.Bump 5\n",
        "    Dim c As Collection\n",
        "    Set c = New Collection\n",
        "    c.Add \"first\"\n",
        "    Dim d As Object\n",
        "    Set d = CreateObject(\"Scripting.Dictionary\")\n",
        "    d.Add \"k\", 1\n",
        "    Dim ignored As String\n",
        "    ignored = InputBox(\"pause\")\n",
        "    b.Bump 7\n",
        "    c.Add \"second\"\n",
        "    d(\"k\") = d(\"k\") + 2\n",
        "    Main = CStr(calls) & \"|\" & CStr(b.Value) & \"|\" & CStr(c.Count) & \"|\" & CStr(d(\"k\"))\n",
        "End Function\n",
    ))
    .unwrap();
    let program = Program::from_parsed(vec![
        teburu_vba::ParsedModule {
            name: "Box".to_string(),
            kind: teburu_vba::ModuleKind::Class,
            module: class_module,
        },
        teburu_vba::ParsedModule {
            name: "Module1".to_string(),
            kind: teburu_vba::ModuleKind::Standard,
            module,
        },
    ]);
    let mut host = SandboxHost::new();
    host.defer_inputs = true;
    let mut interpreter =
        Interpreter::with_host(program, ExecutionLimits::default(), Box::new(host));
    interpreter.enable_object_model();
    interpreter.enable_default_object_factories();
    let mut resumed = VbaSession::new(interpreter);
    let outcome = resumed.start("Main", &[]);
    let id = pending_id(&outcome);
    let report = completed(resumed.provide_input(&id, "ok").expect("resume"));
    assert_eq!(report.result, Some(expected));
}

#[test]
fn clock_rng_and_environment_are_journaled_for_parity() {
    let source = concat!(
        "Function Main() As String\n",
        "    Randomize 99\n",
        "    Dim a As Double, b As String\n",
        "    a = Rnd()\n",
        "    b = InputBox(\"pause\")\n",
        "    Main = CStr(CDbl(Now())) & \"|\" & CStr(CDbl(Timer())) & \"|\" & CStr(a) & \"|\" & CStr(Rnd()) & \"|\" & Environ(\"MODE\")\n",
        "End Function\n",
    );
    let mut env = teburu_vba::EnvironmentMap::new();
    env.insert("MODE", "prod").unwrap();
    let host = SandboxHost::new()
        .with_clock(45000.5, 3661.25)
        .with_environment(env);
    let mut host_prefill = host;
    host_prefill.inputs.push_back("x".to_string());
    let mut prefilled = session(source, host_prefill);
    let expected = completed(prefilled.start("Main", &[])).result.unwrap();

    // Build a fresh session with same fixed host, deferring inputs.
    let mut env = teburu_vba::EnvironmentMap::new();
    env.insert("MODE", "prod").unwrap();
    let mut host = SandboxHost::new()
        .with_clock(45000.5, 3661.25)
        .with_environment(env);
    host.defer_inputs = true;
    let mut resumed = session(source, host);
    let outcome = resumed.start("Main", &[]);
    let id = pending_id(&outcome);
    let report = completed(resumed.provide_input(&id, "x").expect("resume"));
    assert_eq!(report.result, Some(expected));
    assert_eq!(report.steps, prefilled.report().steps);
    let Value::String(text) = report.result.unwrap() else {
        panic!("expected string");
    };
    let parts: Vec<&str> = text.split('|').collect();
    assert_eq!(parts[0], "45000.5");
    assert_eq!(parts[1], "3661.25");
    assert_eq!(parts[4], "prod");
}

#[test]
fn fuel_accounting_and_exhaustion_match_prefilled_execution() {
    let source = concat!(
        "Function Main() As Long\n",
        "    Dim i As Long, total As Long\n",
        "    total = 1\n",
        "    Dim x As String\n",
        "    x = InputBox(\"first\")\n",
        "    For i = 1 To 50\n",
        "        total = total + i\n",
        "    Next\n",
        "    x = InputBox(\"second\")\n",
        "    For i = 1 To 50\n",
        "        total = total + i\n",
        "    Next\n",
        "    Main = total\n",
        "End Function\n",
    );
    let prefilled_host = SandboxHost::new().with_input("a").with_input("b");
    let mut prefilled = session(source, prefilled_host);
    let prefilled_report = completed(prefilled.start("Main", &[]));
    assert_eq!(prefilled_report.result, Some(Value::Long(2551)));

    let mut host = SandboxHost::new();
    host.defer_inputs = true;
    let mut resumed = session(source, host);
    let outcome = resumed.start("Main", &[]);
    let id1 = pending_id(&outcome);
    let outcome = resumed.provide_input(&id1, "a").expect("first");
    let id2 = pending_id(&outcome);
    let report = completed(resumed.provide_input(&id2, "b").expect("second"));
    assert_eq!(report.result, prefilled_report.result);
    assert_eq!(report.steps, prefilled_report.steps);

    // Fuel exhaustion after resume: same diagnostic code.
    let mut host = SandboxHost::new();
    host.defer_inputs = true;
    let program = Program::from_source(source).unwrap();
    let mut interpreter = Interpreter::with_host(
        program,
        ExecutionLimits {
            max_steps: 400,
            ..ExecutionLimits::default()
        },
        Box::new(host),
    );
    interpreter.enable_object_model();
    let mut limited = VbaSession::new(interpreter);
    let outcome = limited.start("Main", &[]);
    let id = pending_id(&outcome);
    let outcome = limited.provide_input(&id, "a").expect("resume fuel 1");
    let outcome = match outcome {
        SessionOutcome::InputRequired { pending, .. } => limited
            .provide_input(&pending.id, "b")
            .expect("resume fuel 2"),
        other => other,
    };
    match outcome {
        SessionOutcome::Failed(report) => {
            assert_eq!(report.diagnostic_code(), Some("vba.runtime.fuel_exhausted"));
        }
        other => panic!("expected fuel exhaustion, got {other:?}"),
    }
}

#[test]
fn decline_cancel_and_timeout_are_deterministic() {
    let input_source = "Function Main() As String\n    Main = InputBox(\"Q\")\nEnd Function\n";
    let msg_source = "Function Main() As Long\n    Main = MsgBox(\"Q\")\nEnd Function\n";

    // InputBox cancel → empty string.
    let mut host = SandboxHost::new();
    host.defer_inputs = true;
    let mut s = session(input_source, host);
    let outcome = s.start("Main", &[]);
    assert!(outcome.report().pending.is_some());
    assert_eq!(
        completed(s.cancel_pending().expect("cancel 1")).result,
        Some(Value::String(String::new()))
    );
    // MsgBox cancel → vbCancel (2).
    let mut host = SandboxHost::new();
    host.defer_messages = true;
    let mut s = session(msg_source, host);
    let _ = s.start("Main", &[]);
    assert_eq!(
        completed(s.cancel_pending().expect("cancel 2")).result,
        Some(Value::Long(2))
    );
    // decline → typed input_unavailable.
    let mut host = SandboxHost::new();
    host.defer_inputs = true;
    let mut s = session(input_source, host);
    let _ = s.start("Main", &[]);
    let report = failed(s.decline().expect("decline"));
    assert_eq!(
        report.diagnostic_code(),
        Some("vba.capability.input_unavailable")
    );
    // timeout → typed timeout.
    let mut host = SandboxHost::new();
    host.defer_inputs = true;
    let mut s = session(input_source, host);
    let _ = s.start("Main", &[]);
    let report = failed(s.timeout().expect("timeout"));
    assert_eq!(report.diagnostic_code(), Some("vba.capability.timeout"));
    // capability decline on HTTP → typed denial.
    let http_source = concat!(
        "Function Main() As String\n",
        "    Dim http As Object\n",
        "    Set http = CreateObject(\"MSXML2.XMLHTTP\")\n",
        "    http.Open \"GET\", \"https://example.com/\"\n",
        "    http.Send\n",
        "    Main = http.ResponseText\n",
        "End Function\n",
    );
    let mut host = SandboxHost::new();
    host.defer_http = true;
    let mut s = session(http_source, host);
    let _ = s.start("Main", &[]);
    let report = failed(s.decline().expect("decline http"));
    assert_eq!(report.diagnostic_code(), Some("vba.capability.http_denied"));
    // capability timeout on HTTP.
    let mut host = SandboxHost::new();
    host.defer_http = true;
    let mut s = session(http_source, host);
    let _ = s.start("Main", &[]);
    let report = failed(s.timeout().expect("timeout http"));
    assert_eq!(report.diagnostic_code(), Some("vba.network.timeout"));
}

#[test]
fn session_state_machine_rejections_and_reset_cancel() {
    let source = "Function Main() As String\n    Main = InputBox(\"Q\")\nEnd Function\n";
    let mut host = SandboxHost::new();
    host.defer_inputs = true;
    let mut s = session(source, host);
    // Not waiting yet.
    assert_eq!(s.state(), SessionState::Ready);
    let error = s
        .resume(InteractionReply::Input("x".to_string()))
        .unwrap_err();
    assert_eq!(
        error,
        SessionError::NotWaiting {
            state: SessionState::Ready
        }
    );
    assert_eq!(error.code(), "vba.session.not_waiting");
    let outcome = s.start("Main", &[]);
    assert_eq!(s.state(), SessionState::InputRequired);
    let waiting_id = pending_id(&outcome);
    // Mismatched id and reply kind keep state unchanged.
    let error = s.provide_input("req-2", "x").unwrap_err();
    assert!(matches!(error, SessionError::MismatchedId { .. }));
    let error = s
        .resume(InteractionReply::Capability(CapabilityResult::Cancelled))
        .unwrap_err();
    assert_eq!(
        error,
        SessionError::MismatchedReply {
            expected: "input",
            got: "capability"
        }
    );
    assert_eq!(s.state(), SessionState::InputRequired);
    assert_eq!(s.pending().unwrap().id, waiting_id);
    assert_eq!(s.journal_len(), 0);
    // Cancel clears pending state.
    s.cancel();
    assert_eq!(s.state(), SessionState::Cancelled);
    assert!(s.pending().is_none());
    assert_eq!(s.journal_len(), 0);
    // Reset returns to Ready and allows a new run.
    s.reset();
    assert_eq!(s.state(), SessionState::Ready);
    let outcome = s.start("Main", &[]);
    assert_eq!(s.state(), SessionState::InputRequired);
    let id = pending_id(&outcome);
    let outcome = s.provide_input(&id, "hello").expect("resume");
    assert_eq!(
        completed(outcome).result,
        Some(Value::String("hello".to_string()))
    );
    // Starting another run recaptures baseline and clears journal.
    let outcome = s.start("Main", &[]);
    assert_eq!(s.journal_len(), 0);
    assert_eq!(s.state(), SessionState::InputRequired);
    let id = pending_id(&outcome);
    let outcome = s.provide_input(&id, "again").expect("resume again");
    assert_eq!(
        completed(outcome).result,
        Some(Value::String("again".to_string()))
    );
}

#[test]
fn snapshot_restore_preserves_pending_and_continues() {
    let source = "Function Main() As String\n    Main = InputBox(\"one\") & \"-\" & InputBox(\"two\")\nEnd Function\n";
    let mut host = SandboxHost::new();
    host.defer_inputs = true;
    // Build a session for a snapshot.
    let mut original = session(source, host);
    let outcome = original.start("Main", &[]);
    let id1 = pending_id(&outcome);
    let snapshot = original.snapshot();
    assert_eq!(original.journal_len(), 0);

    // Restore into a different fresh session.
    let mut host = SandboxHost::new();
    host.defer_inputs = true;
    let mut restored = session(source, host);
    restored.restore_snapshot(snapshot).expect("restore");
    assert_eq!(restored.state(), SessionState::InputRequired);
    assert_eq!(restored.pending().unwrap().id, id1);
    let outcome = restored.provide_input(&id1, "A").expect("resume 1");
    let id2 = pending_id(&outcome);
    // Snapshot mid-way through second suspension and restore again.
    let mid = restored.snapshot();
    let mut host = SandboxHost::new();
    host.defer_inputs = true;
    let mut third = session(source, host);
    third.restore_snapshot(mid).expect("restore mid");
    let outcome = third.provide_input(&id2, "B").expect("resume 2");
    let report = completed(outcome);
    assert_eq!(report.result, Some(Value::String("A-B".to_string())));
    assert_eq!(third.journal_len(), 2);
    // Original session remains waiting and can finish independently.
    let outcome = original.provide_input(&id1, "A").expect("original resume");
    let id2_orig = pending_id(&outcome);
    let outcome = original
        .provide_input(&id2_orig, "B")
        .expect("original resume 2");
    assert_eq!(
        completed(outcome).result,
        Some(Value::String("A-B".to_string()))
    );
}

#[test]
fn resume_limit_is_enforced_without_consuming_pending() {
    let source = "Function Main() As String\n    Main = InputBox(\"one\") & InputBox(\"two\")\nEnd Function\n";
    let mut host = SandboxHost::new();
    host.defer_inputs = true;
    let program = Program::from_source(source).unwrap();
    let interpreter = Interpreter::with_host(program, ExecutionLimits::default(), Box::new(host));
    let mut s = VbaSession::new(interpreter).with_max_resumes(1);
    let outcome = s.start("Main", &[]);
    let id1 = pending_id(&outcome);
    let outcome = s.provide_input(&id1, "x").expect("first resume");
    let id2 = pending_id(&outcome);
    let error = s.provide_input(&id2, "y").expect_err("resume limit");
    assert_eq!(error.code(), "vba.session.resume_limit_exceeded");
    assert_eq!(s.state(), SessionState::InputRequired);
    assert_eq!(s.pending().unwrap().id, id2);
}

#[test]
fn open_file_buffers_survive_suspension_replay() {
    let source = concat!(
        "Function Main() As String\n",
        "    Open \"sandbox\\\\partial.txt\" For Output As #1\n",
        "    Print #1, \"line1\"\n",
        "    Dim x As String\n",
        "    x = InputBox(\"pause\")\n",
        "    Print #1, \"line2\"\n",
        "    Close #1\n",
        "    Open \"sandbox\\\\partial.txt\" For Input As #1\n",
        "    Dim a As String, b As String\n",
        "    Line Input #1, a\n",
        "    Line Input #1, b\n",
        "    Close #1\n",
        "    Main = a & \"|\" & b\n",
        "End Function\n",
    );
    let host = SandboxHost::new().with_default_vfs().with_input("go");
    let mut prefilled = session(source, host);
    let expected = completed(prefilled.start("Main", &[]));
    assert_eq!(
        expected.result,
        Some(Value::String("line1|line2".to_string()))
    );
    assert_eq!(expected.file_effects().len(), 1);

    let mut host = SandboxHost::new().with_default_vfs();
    host.defer_inputs = true;
    let mut resumed = session(source, host);
    let outcome = resumed.start("Main", &[]);
    let id = pending_id(&outcome);
    let report = completed(resumed.provide_input(&id, "go").expect("resume"));
    assert_eq!(report.result, expected.result);
    assert_eq!(report.steps, expected.steps);
    assert_eq!(report.file_effects().len(), 1);
    assert_eq!(report.file_effects()[0].bytes, 14);
}

#[test]
fn suspended_capability_with_wrong_id_and_kind_is_atomic() {
    struct PendingHost;
    impl HostServices for PendingHost {
        fn resolve_capability(
            &mut self,
            request: &teburu_vba::CapabilityRequest,
        ) -> HostReply<CapabilityResult> {
            HostReply::Pending(teburu_vba::PendingRequest::new(
                request.id.clone(),
                teburu_vba::RequestKind::Capability,
                "pending".to_string(),
                "pending".to_string(),
            ))
        }
    }
    let source = "Function Main() As String\n    Main = Environ(\"A\")\nEnd Function\n";
    let program = Program::from_source(source).unwrap();
    let interpreter =
        Interpreter::with_host(program, ExecutionLimits::default(), Box::new(PendingHost));
    let mut s = VbaSession::new(interpreter);
    let outcome = s.start("Main", &[]);
    let id = pending_id(&outcome);
    let error = s
        .provide_capability(
            &id,
            CapabilityResult::Http(teburu_vba::HttpResponse {
                status: 200,
                headers: std::collections::BTreeMap::new(),
                body: Vec::new(),
                final_url: None,
            }),
        )
        .expect_err("wrong kind");
    assert_eq!(error.code(), "vba.session.mismatched_reply");
    let error = s
        .provide_capability(
            "other",
            CapabilityResult::Environment(Some("v".to_string())),
        )
        .expect_err("wrong id");
    assert_eq!(error.code(), "vba.session.mismatched_id");
    assert_eq!(s.state(), SessionState::InputRequired);
    let report = completed(
        s.provide_capability(&id, CapabilityResult::Environment(Some("ok".to_string())))
            .expect("resume"),
    );
    assert_eq!(report.result, Some(Value::String("ok".to_string())));
}

#[test]
fn capability_event_exposes_typed_request_metadata() {
    let source = "Function Main() As String\n    Main = InputBox(\"Prompt text\", \"Title\", \"default\")\nEnd Function\n";
    let mut host = SandboxHost::new();
    host.defer_inputs = true;
    let mut s = session(source, host);
    let outcome = s.start("Main", &[]);
    let pending = outcome.report().pending.clone().unwrap();
    let PendingInteractionKind::Input(request) = &pending.kind else {
        panic!("expected input");
    };
    assert_eq!(request.prompt, "Prompt text");
    assert_eq!(request.title, "Title");
    assert_eq!(request.default_value, "default");
    assert_eq!(pending.summary.kind, teburu_vba::RequestKind::Input);
    assert!(outcome.report().events.iter().any(|event| matches!(
        event,
        teburu_vba::ExecutionEvent::Prompt { prompt, title, default_value }
            if prompt == "Prompt text" && title == "Title" && default_value == "default"
    )));
    // Capability request metadata preserves ids/kinds.
    let host = SandboxHost::new().with_default_vfs();
    let program = Program::from_source(
        "Function Main() As String\n    Open \"sandbox\\\\x.txt\" For Output As #1\n    Print #1, \"a\"\n    Close #1\n    Main = \"ok\"\nEnd Function\n",
    )
    .unwrap();
    let interpreter = Interpreter::with_host(program, ExecutionLimits::default(), Box::new(host));
    let mut s = VbaSession::new(interpreter);
    let report = completed(s.start("Main", &[]));
    assert_eq!(report.result, Some(Value::String("ok".to_string())));
    // Journal includes capability exchanges; request ids are deterministic.
    assert!(s.journal_len() >= 2);
}
