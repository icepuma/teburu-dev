use super::*;

#[test]
fn input_spec_validation_kinds_and_defaults() {
    let system = teburu_core::date::DateSystem::Date1900;
    let prompt = InputSpec::prompt("name", "Name?")
        .with_constraints(BindingConstraints::new().with_min_length(2))
        .with_default(InputValue::text("Ada"));
    assert_eq!(prompt.validate_definition(system), Ok(()));
    assert!(
        prompt
            .validate_response(&InputValue::text("A"), system)
            .is_err()
    );
    assert!(
        prompt
            .validate_response(&InputValue::integer(3), system)
            .is_err()
    );

    let button = InputSpec::message_button(
        "choice",
        "Proceed?",
        vec![
            MessageButton::new("yes", "Yes"),
            MessageButton::new("no", "No"),
        ],
    );
    assert!(button.validate_definition(system).is_ok());
    assert!(
        button
            .validate_response(&InputValue::text("yes"), system)
            .is_ok()
    );
    assert!(
        button
            .validate_response(&InputValue::integer(2), system)
            .is_ok()
    );
    assert!(
        button
            .validate_response(&InputValue::integer(0), system)
            .is_err()
    );
    assert!(
        button
            .validate_response(&InputValue::text("maybe"), system)
            .is_err()
    );

    let blob = InputSpec::file_blob("file", ["text/plain"]).with_max_bytes(3);
    assert!(blob.validate_definition(system).is_ok());
    assert!(
        blob.validate_response(
            &InputValue::Blob(
                BlobValue::new("a.txt", b"abc".to_vec()).with_media_type("text/plain")
            ),
            system,
        )
        .is_ok()
    );
    assert!(
        blob.validate_response(
            &InputValue::Blob(
                BlobValue::new("a.txt", b"abcd".to_vec()).with_media_type("text/plain")
            ),
            system,
        )
        .is_err()
    );
    assert!(
        blob.validate_response(
            &InputValue::Blob(
                BlobValue::new("a.bin", b"abc".to_vec()).with_media_type("application/pdf")
            ),
            system,
        )
        .is_err()
    );

    let bad_form = InputSpec::form(
        "f",
        FormSpec::new("F")
            .with_field(FormFieldSpec::new("a", "A", BindingType::Text))
            .with_field(FormFieldSpec::new("a", "A2", BindingType::Text)),
    );
    assert!(bad_form.validate_definition(system).is_err());

    // Message event -> button input spec conversion.
    let event = MessageEvent::warning("Careful").with_buttons([MessageButton::new("ok", "OK")]);
    let converted = event.to_button_input_spec("ack");
    assert!(matches!(converted.kind, InputKind::MessageButton { .. }));
    assert!(converted.validate_definition(system).is_ok());
}

#[test]
fn workflow_suspends_on_input_request_with_observable_messages() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.register_workflow_simple("prompt", || Box::new(PromptWorkflow { stage: 0 }))
        .expect("register");
    let outcome = rt.run_workflow("prompt").expect("run");
    assert_eq!(outcome.state, SessionState::InputRequired);
    assert_eq!(rt.session_state(), SessionState::InputRequired);
    assert_eq!(outcome.pending_inputs.len(), 1);
    assert_eq!(outcome.pending_inputs[0].id, RequestId::new("ask_name"));
    assert_eq!(outcome.pending_inputs[0].name(), "full_name");
    assert_eq!(outcome.messages.len(), 1);
    assert_eq!(outcome.messages[0].text, "starting prompt");
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|d| d.code == codes::REQ_INPUT_REQUIRED)
    );
    assert!(rt.pending_capabilities().is_empty());
    assert!(rt.declared_inputs("prompt").is_some());

    let outcome = rt
        .provide_input(InputResponse::new("ask_name", InputValue::text("Ada")))
        .expect("provide");
    assert_eq!(outcome.state, SessionState::Completed);
    assert!(outcome.is_completed());
    assert!(outcome.pending_inputs.is_empty());
    assert_eq!(outcome.messages.len(), 2);
    assert_eq!(
        outcome.outputs.get("greeting"),
        Some(&OutputValue::Text("Hello, Ada".to_owned()))
    );
    assert_eq!(
        rt.workflow_output("greeting"),
        Some(&OutputValue::Text("Hello, Ada".to_owned()))
    );
    assert!(rt.session_diagnostics().is_empty());
}

#[test]
fn prefilled_and_host_provided_runs_equal_paused_resumed_run() {
    let mut paused = runtime(quote_workbook().build_document(), quote_manifest());
    paused
        .register_workflow_simple("prompt", || Box::new(PromptWorkflow { stage: 0 }))
        .expect("register");
    let suspended = paused.run_workflow("prompt").expect("run");
    assert!(suspended.is_waiting());
    let resumed = paused
        .provide_input(InputResponse::new("ask_name", InputValue::text("Ada")))
        .expect("resume");

    let mut prefilled_id = runtime(quote_workbook().build_document(), quote_manifest());
    prefilled_id
        .register_workflow_simple("prompt", || Box::new(PromptWorkflow { stage: 0 }))
        .expect("register");
    prefilled_id.prefill_input("ask_name", InputValue::text("Ada"));
    let by_id = prefilled_id.run_workflow("prompt").expect("run");
    assert_eq!(by_id.state, SessionState::Completed);
    assert_eq!(by_id.outputs, resumed.outputs);
    assert_eq!(by_id.messages, resumed.messages);

    let mut prefilled_name = runtime(quote_workbook().build_document(), quote_manifest());
    prefilled_name
        .register_workflow_simple("prompt", || Box::new(PromptWorkflow { stage: 0 }))
        .expect("register");
    prefilled_name.prefill_input("full_name", InputValue::text("Ada"));
    let by_name = prefilled_name.run_workflow("prompt").expect("run");
    assert_eq!(by_name.state, SessionState::Completed);
    assert_eq!(by_name.outputs, resumed.outputs);

    let mut host_rt = runtime(quote_workbook().build_document(), quote_manifest());
    host_rt
        .register_workflow_simple("prompt", || Box::new(PromptWorkflow { stage: 0 }))
        .expect("register");
    host_rt.set_host_provider(Box::new(
        MockHost::new().with_input_response("full_name", InputValue::text("Ada")),
    ));
    let hosted = host_rt.run_workflow("prompt").expect("run");
    assert_eq!(hosted.state, SessionState::Completed);
    assert_eq!(hosted.outputs, resumed.outputs);
}

#[test]
fn multiple_sequential_requests_and_capabilities() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.register_workflow_simple("seq", || Box::new(SequentialWorkflow::new()))
        .expect("register");
    let outcome = rt.run_workflow("seq").expect("run");
    assert_eq!(outcome.state, SessionState::InputRequired);
    assert_eq!(outcome.pending_inputs[0].id, RequestId::new("first"));

    let outcome = rt
        .provide_input(InputResponse::new("first", InputValue::integer(2)))
        .expect("first");
    assert_eq!(outcome.state, SessionState::InputRequired);
    assert_eq!(outcome.pending_inputs[0].id, RequestId::new("second"));

    let outcome = rt
        .provide_input(InputResponse::new("second", InputValue::integer(3)))
        .expect("second");
    assert_eq!(outcome.state, SessionState::CapabilityRequired);
    assert_eq!(outcome.pending_capabilities.len(), 1);
    assert_eq!(outcome.pending_capabilities[0].id, RequestId::new("fetch"));
    assert_eq!(outcome.pending_capabilities[0].capability_name(), "http");
    assert!(outcome.pending_inputs.is_empty());

    let outcome = rt
        .provide_capability_result(
            "fetch",
            CapabilityResult::Http(HttpResponse::new(200, b"abcde".to_vec())),
        )
        .expect("capability");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("total"),
        Some(&OutputValue::Integer(10))
    );
}

#[test]
fn simultaneous_input_and_capability_requests_resolve_atomically() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.register_workflow_simple("both", || Box::new(BothRequestsWorkflow { stage: 0 }))
        .expect("register");
    let outcome = rt.run_workflow("both").expect("run");
    assert_eq!(outcome.state, SessionState::InputRequired);
    assert_eq!(outcome.pending_inputs.len(), 1);
    assert_eq!(outcome.pending_capabilities.len(), 1);

    let outcome = rt
        .provide_input(InputResponse::new("a", InputValue::integer(5)))
        .expect("input only");
    assert_eq!(outcome.state, SessionState::CapabilityRequired);
    assert!(outcome.pending_inputs.is_empty());
    assert_eq!(outcome.pending_capabilities.len(), 1);

    let outcome = rt
        .provide_capability_result(
            "env_mode",
            CapabilityResult::EnvironmentLookup {
                value: Some("prod".to_owned()),
            },
        )
        .expect("capability");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("summary"),
        Some(&OutputValue::Text("5:prod".to_owned()))
    );
}

#[test]
fn invalid_extra_missing_and_conflicting_responses_are_atomic() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.register_workflow("prompt", Vec::new(), || Box::new(SequentialWorkflow::new()))
        .expect("register");
    rt.run_workflow("prompt").expect("run");
    // Request is `first` with Integer and min >= 1.
    let pending_before = rt.pending_inputs().to_vec();
    assert!(matches!(
        rt.provide_input(InputResponse::new("first", InputValue::text("bad"))),
        Err(RuntimeError::InvalidResponse { .. })
    ));
    assert_eq!(rt.pending_inputs(), pending_before.as_slice());
    assert!(matches!(
        rt.provide_input(InputResponse::new("first", InputValue::integer(0))),
        Err(RuntimeError::InvalidResponse { .. })
    ));
    assert_eq!(rt.pending_inputs(), pending_before.as_slice());
    assert!(matches!(
        rt.provide_input(InputResponse::new("unknown", InputValue::integer(1))),
        Err(RuntimeError::UnknownRequest { .. })
    ));
    assert!(matches!(
        rt.provide_inputs([
            InputResponse::new("first", InputValue::integer(2)),
            InputResponse::new("unknown", InputValue::integer(2)),
        ]),
        Err(RuntimeError::UnknownRequest { .. })
    ));
    assert_eq!(rt.pending_inputs(), pending_before.as_slice());
    assert!(matches!(
        rt.provide_inputs([
            InputResponse::new("first", InputValue::integer(2)),
            InputResponse::new("first", InputValue::integer(3)),
        ]),
        Err(RuntimeError::DuplicateResponse { .. })
    ));
    assert_eq!(rt.pending_inputs(), pending_before.as_slice());
    assert!(matches!(
        rt.provide_capability_result("first", CapabilityResult::EnvironmentLookup { value: None }),
        Err(RuntimeError::RequestKindMismatch { .. })
    ));
    assert_eq!(rt.pending_inputs(), pending_before.as_slice());

    // Valid response transitions to the next request.
    let outcome = rt
        .provide_input(InputResponse::new("first", InputValue::integer(2)))
        .expect("valid");
    assert_eq!(outcome.pending_inputs[0].id, RequestId::new("second"));

    // Idempotent repeat of the already-consumed response.
    let idempotent = rt
        .provide_input(InputResponse::new("first", InputValue::integer(2)))
        .expect("idempotent");
    assert_eq!(idempotent.state, SessionState::InputRequired);
    assert_eq!(idempotent.pending_inputs[0].id, RequestId::new("second"));
    // Conflicting repeat is rejected.
    assert!(matches!(
        rt.provide_input(InputResponse::new("first", InputValue::integer(9))),
        Err(RuntimeError::RequestAlreadyResolved { .. })
    ));

    let completed = rt
        .provide_input(InputResponse::new("second", InputValue::integer(3)))
        .expect("second");
    assert_eq!(completed.state, SessionState::CapabilityRequired);
    // Repeating an input response after completion is idempotent.
    let again = rt
        .provide_input(InputResponse::new("second", InputValue::integer(3)))
        .expect("idempotent after completion");
    assert_eq!(again.state, SessionState::CapabilityRequired);
    assert!(matches!(
        rt.provide_capability_result("fetch", CapabilityResult::EnvironmentLookup { value: None }),
        Err(RuntimeError::InvalidCapabilityResponse { .. })
    ));
    let done = rt
        .provide_capability_result(
            "fetch",
            CapabilityResult::Http(HttpResponse::new(200, b"xyz".to_vec())),
        )
        .expect("capability");
    assert_eq!(done.state, SessionState::Completed);
    let repeat = rt
        .provide_capability_result(
            "fetch",
            CapabilityResult::Http(HttpResponse::new(200, b"xyz".to_vec())),
        )
        .expect("idempotent capability");
    assert_eq!(repeat.state, SessionState::Completed);
    assert!(matches!(
        rt.provide_capability_result(
            "fetch",
            CapabilityResult::Http(HttpResponse::new(500, Vec::new()))
        ),
        Err(RuntimeError::RequestAlreadyResolved { .. })
    ));
}

#[test]
fn decline_input_and_cancel_semantics() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.register_workflow_simple("prompt", || Box::new(PromptWorkflow { stage: 0 }))
        .expect("register");
    rt.run_workflow("prompt").expect("run");
    let outcome = rt.decline_input("ask_name").expect("decline");
    assert_eq!(outcome.state, SessionState::Failed);
    assert_eq!(outcome.diagnostics[0].code, "USER_DECLINED");
    // Idempotent decline returns the same failed outcome.
    let repeat = rt.decline_input("ask_name").expect("idempotent decline");
    assert_eq!(repeat.state, SessionState::Failed);
    assert!(matches!(
        rt.provide_input(InputResponse::new("ask_name", InputValue::text("Ada"))),
        Err(RuntimeError::RequestAlreadyResolved { .. })
    ));

    let mut cancel_rt = runtime(quote_workbook().build_document(), quote_manifest());
    cancel_rt
        .register_workflow_simple("prompt", || Box::new(PromptWorkflow { stage: 0 }))
        .expect("register");
    cancel_rt.run_workflow("prompt").expect("run");
    assert_eq!(cancel_rt.session_state(), SessionState::InputRequired);
    let cancelled = cancel_rt.cancel().expect("cancel");
    assert_eq!(cancelled.state, SessionState::Ready);
    assert!(cancelled.pending_inputs.is_empty());
    assert!(cancel_rt.pending_inputs().is_empty());
    assert!(matches!(
        cancel_rt.provide_input(InputResponse::new("ask_name", InputValue::text("Ada"))),
        Err(RuntimeError::UnknownRequest { .. })
    ));
    // A new run starts cleanly.
    let restarted = cancel_rt.run_workflow("prompt").expect("restart");
    assert_eq!(restarted.state, SessionState::InputRequired);
}

#[test]
fn reset_invalidates_pending_requests() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.register_workflow_simple("prompt", || Box::new(PromptWorkflow { stage: 0 }))
        .expect("register");
    rt.run_workflow("prompt").expect("run");
    assert_eq!(rt.session_state(), SessionState::InputRequired);
    assert!(!rt.pending_inputs().is_empty());
    rt.reset();
    assert_eq!(rt.session_state(), SessionState::Ready);
    assert!(rt.pending_inputs().is_empty());
    assert!(rt.messages().is_empty());
    assert!(matches!(
        rt.provide_input(InputResponse::new("ask_name", InputValue::text("Ada"))),
        Err(RuntimeError::UnknownRequest { .. })
    ));
    assert!(matches!(
        rt.decline_input("ask_name"),
        Err(RuntimeError::UnknownRequest { .. })
    ));
}

#[test]
fn response_after_reset_reports_unknown_and_snapshot_restore_cancels_workflow() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.register_workflow_simple("prompt", || Box::new(PromptWorkflow { stage: 0 }))
        .expect("register");
    rt.run_workflow("prompt").expect("run");
    let snapshot = rt.snapshot();
    rt.provide_input(InputResponse::new("ask_name", InputValue::text("Ada")))
        .expect("resume");
    assert_eq!(rt.session_state(), SessionState::Completed);
    rt.restore(snapshot).expect("restore");
    assert_eq!(rt.session_state(), SessionState::Ready);
    assert!(rt.pending_inputs().is_empty());
    assert!(matches!(
        rt.provide_input(InputResponse::new("ask_name", InputValue::text("Ada"))),
        Err(RuntimeError::UnknownRequest { .. })
    ));
}

#[test]
fn form_and_blob_requests_validate_responses_atomically() {
    let mut form_rt = runtime(quote_workbook().build_document(), quote_manifest());
    form_rt
        .register_workflow_simple("form", || Box::new(FormWorkflow { stage: 0 }))
        .expect("register");
    let outcome = form_rt.run_workflow("form").expect("run");
    assert_eq!(outcome.state, SessionState::InputRequired);
    let pending = form_rt.pending_inputs().to_vec();
    // Missing required field.
    let missing = InputValue::Form(std::collections::BTreeMap::new());
    assert!(matches!(
        form_rt.provide_input(InputResponse::new("details", missing)),
        Err(RuntimeError::InvalidResponse { .. })
    ));
    assert_eq!(form_rt.pending_inputs(), pending.as_slice());
    // Unexpected field.
    let unexpected = InputValue::Form(std::collections::BTreeMap::from([
        ("name".to_owned(), InputValue::text("Ada")),
        ("extra".to_owned(), InputValue::boolean(true)),
    ]));
    assert!(matches!(
        form_rt.provide_input(InputResponse::new("details", unexpected)),
        Err(RuntimeError::InvalidResponse { .. })
    ));
    assert_eq!(form_rt.pending_inputs(), pending.as_slice());
    let valid = InputValue::Form(std::collections::BTreeMap::from([
        ("name".to_owned(), InputValue::text("Ada")),
        ("age".to_owned(), InputValue::integer(37)),
    ]));
    let done = form_rt
        .provide_input(InputResponse::new("details", valid))
        .expect("valid form");
    assert_eq!(done.state, SessionState::Completed);
    assert_eq!(
        done.outputs.get("form_name"),
        Some(&OutputValue::Text("Ada".to_owned()))
    );

    let mut blob_rt = runtime(quote_workbook().build_document(), quote_manifest());
    blob_rt
        .register_workflow_simple("blob", || Box::new(BlobWorkflow { stage: 0 }))
        .expect("register");
    blob_rt.run_workflow("blob").expect("run");
    let pending = blob_rt.pending_inputs().to_vec();
    assert!(matches!(
        blob_rt.provide_input(InputResponse::new(
            "upload",
            InputValue::Blob(
                BlobValue::new("a.txt", b"abcde".to_vec()).with_media_type("text/plain")
            )
        )),
        Err(RuntimeError::InvalidResponse { .. })
    ));
    assert_eq!(blob_rt.pending_inputs(), pending.as_slice());
    assert!(matches!(
        blob_rt.provide_input(InputResponse::new(
            "upload",
            InputValue::Blob(
                BlobValue::new("a.bin", b"abc".to_vec()).with_media_type("application/pdf")
            )
        )),
        Err(RuntimeError::InvalidResponse { .. })
    ));
    let done = blob_rt
        .provide_input(InputResponse::new(
            "upload",
            InputValue::Blob(
                BlobValue::new("a.txt", b"abc".to_vec()).with_media_type("text/plain"),
            ),
        ))
        .expect("valid blob");
    assert_eq!(done.state, SessionState::Completed);
    assert_eq!(done.outputs.get("blob_len"), Some(&OutputValue::Integer(3)));
    assert_eq!(
        done.outputs.get("blob_text"),
        Some(&OutputValue::Text("abc".to_owned()))
    );
}
