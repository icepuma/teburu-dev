use super::*;

#[test]
fn message_button_request_response_validation() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.register_workflow_simple("button", || Box::new(ButtonWorkflow { stage: 0 }))
        .expect("register");
    rt.run_workflow("button").expect("run");
    assert!(matches!(
        rt.provide_input(InputResponse::new("choice", InputValue::text("maybe"))),
        Err(RuntimeError::InvalidResponse { .. })
    ));
    let done = rt
        .provide_input(InputResponse::new("choice", InputValue::integer(2)))
        .expect("button index");
    assert_eq!(done.state, SessionState::Completed);
    assert_eq!(
        done.outputs.get("selected"),
        Some(&OutputValue::Text("index:2".to_owned()))
    );

    let mut text_rt = runtime(quote_workbook().build_document(), quote_manifest());
    text_rt
        .register_workflow_simple("button", || Box::new(ButtonWorkflow { stage: 0 }))
        .expect("register");
    text_rt.run_workflow("button").expect("run");
    let done = text_rt
        .provide_input(InputResponse::new("choice", InputValue::text("yes")))
        .expect("button id");
    assert_eq!(
        done.outputs.get("selected"),
        Some(&OutputValue::Text("yes".to_owned()))
    );
}

#[test]
fn messages_are_bounded_and_failure_limits_are_typed() {
    let mut rt = runtime_with(
        quote_workbook().build_document(),
        quote_manifest(),
        RuntimeOptions::new().with_max_messages(2),
    );
    rt.register_workflow_simple("chatty", || Box::new(ChattyWorkflow))
        .expect("register");
    let error = rt.run_workflow("chatty").expect_err("message limit");
    assert_eq!(error, RuntimeError::MessageLimitExceeded { maximum: 2 });
    assert_eq!(rt.session_state(), SessionState::Failed);
    assert!(
        rt.session_diagnostics()
            .iter()
            .any(|d| d.code == codes::LIMIT_EXCEEDED)
    );

    let mut loop_rt = runtime_with(
        quote_workbook().build_document(),
        quote_manifest(),
        RuntimeOptions::new().with_max_workflow_iterations(5),
    )
    .with_host_provider(Box::new(AlwaysProvider));
    loop_rt
        .register_workflow_simple("loop", || Box::new(InfiniteWorkflow { counter: 0 }))
        .expect("register");
    let error = loop_rt.run_workflow("loop").expect_err("iteration limit");
    assert_eq!(
        error,
        RuntimeError::WorkflowIterationLimitExceeded { limit: 5 }
    );
    assert_eq!(loop_rt.session_state(), SessionState::Failed);
}

#[test]
fn workflow_registration_and_run_errors_are_typed() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    assert!(matches!(
        rt.run_workflow("missing"),
        Err(RuntimeError::UnknownWorkflow { .. })
    ));
    rt.register_workflow(
        "with_specs",
        vec![InputSpec::value("declared", BindingType::Integer)],
        || Box::new(PromptWorkflow { stage: 0 }),
    )
    .expect("register");
    assert_eq!(
        rt.declared_inputs("with_specs")
            .map(<[teburu_runtime::InputSpec]>::len),
        Some(1)
    );
    assert_eq!(rt.workflows(), vec!["with_specs"]);
    assert!(matches!(
        rt.register_workflow_simple("with_specs", || Box::new(PromptWorkflow { stage: 0 })),
        Err(RuntimeError::DuplicateWorkflow { .. })
    ));
    assert!(matches!(
        rt.register_workflow_simple("invalid", || Box::new(PromptWorkflow { stage: 0 })),
        Ok(())
    ));
    assert!(matches!(
        rt.register_workflow(
            "dup_specs",
            vec![
                InputSpec::value("x", BindingType::Integer),
                InputSpec::value("x", BindingType::Integer),
            ],
            || Box::new(PromptWorkflow { stage: 0 }),
        ),
        Err(RuntimeError::InvalidWorkflowSpec { .. })
    ));
    assert!(matches!(
        rt.register_workflow(
            "bad_default",
            vec![InputSpec::value("x", BindingType::Integer).with_default(InputValue::text("no"))],
            || Box::new(PromptWorkflow { stage: 0 }),
        ),
        Err(RuntimeError::InvalidWorkflowSpec { .. })
    ));
    rt.run_workflow("with_specs").expect("run");
    assert!(matches!(
        rt.run_workflow("with_specs"),
        Err(RuntimeError::RunActive { .. })
    ));
}

#[test]
fn invalid_prefilled_response_fails_run_with_diagnostic() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.register_workflow_simple("seq", || Box::new(SequentialWorkflow::new()))
        .expect("register");
    rt.prefill_input("first", InputValue::text("wrong type"));
    let error = rt.run_workflow("seq").expect_err("invalid prefill");
    assert!(matches!(error, RuntimeError::InvalidResponse { .. }));
    assert_eq!(rt.session_state(), SessionState::Failed);
    assert!(
        rt.session_diagnostics()
            .iter()
            .any(|d| d.code == codes::REQ_INVALID_RESPONSE)
    );
}
