use super::*;

#[test]
fn value_conversions_cover_scalars_dates_arrays_errors_and_objects() {
    let date = teburu_core::CivilDate::new(2024, 1, 2).expect("date");
    let serial =
        input_value_to_vba_value(&InputValue::Date(date), teburu_core::DateSystem::Date1900);
    let Value::Date(serial) = serial else {
        panic!("expected date");
    };
    assert!((serial - 45_293.0).abs() < 1e-9);
    assert_eq!(
        input_value_to_vba_value(&InputValue::Integer(7), teburu_core::DateSystem::Date1900),
        Value::LongLong(7)
    );
    assert_eq!(
        input_value_to_vba_value(
            &InputValue::Error(ExcelError::Div0),
            teburu_core::DateSystem::Date1900
        ),
        Value::Error(2007)
    );
    let matrix = InputValue::matrix_from_rows(vec![
        vec![InputValue::Integer(1), InputValue::Integer(2)],
        vec![InputValue::Integer(3), InputValue::Integer(4)],
    ])
    .expect("matrix");
    let Value::Array(array) = input_value_to_vba_value(&matrix, teburu_core::DateSystem::Date1900)
    else {
        panic!("expected array");
    };
    assert_eq!(array.borrow().elements.len(), 4);
    assert_eq!(
        vba_value_to_output(&Value::Long(5)),
        OutputValue::Integer(5)
    );
    assert_eq!(
        vba_value_to_output(&Value::String("x".to_string())),
        OutputValue::Text("x".to_string())
    );
    assert_eq!(
        vba_value_to_output(&Value::Error(2007)),
        OutputValue::Error(ExcelError::Div0)
    );
    assert_eq!(
        vba_value_to_output(&Value::Object(None)),
        OutputValue::Text("Nothing".to_string())
    );
    assert!(matches!(
        vba_value_to_output(&Value::Array(array)),
        OutputValue::Matrix(_)
    ));
    assert_eq!(
        calc_value_to_cell_value(&teburu_calc::Value::Number(2.0)),
        CellValue::Number(2.0)
    );
    assert_eq!(
        calc_value_to_cell_value(&teburu_calc::Value::Error(ExcelError::Na)),
        CellValue::Error(ExcelError::Na)
    );
}

#[test]
fn vba_session_state_snapshot_restore_resumes_from_journal() {
    let program = Program::from_source(concat!(
        "Function Ask() As String\n",
        "    Dim a As String, b As String\n",
        "    a = InputBox(\"first\")\n",
        "    b = InputBox(\"second\")\n",
        "    Ask = a & \":\" & b\n",
        "End Function\n",
    ))
    .expect("program");
    let build = || {
        let mut interpreter = Interpreter::with_host(
            program.clone(),
            ExecutionLimits::default(),
            Box::new(DeferAllHost::default()),
        );
        interpreter.enable_object_model();
        VbaSession::new(interpreter)
    };
    let mut original = build();
    let outcome = original.start("Ask", &[]);
    let first_id = match outcome {
        SessionOutcome::InputRequired { ref pending, .. } => pending.id.clone(),
        other => panic!("expected pending, got {other:?}"),
    };
    let outcome = original.provide_input(&first_id, "one").expect("resume 1");
    assert!(matches!(outcome, SessionOutcome::InputRequired { .. }));
    let snapshot: SessionStateSnapshot = original.export_state();
    assert_eq!(snapshot.journal.len(), 1);
    assert_eq!(snapshot.state, SessionState::InputRequired);
    assert_eq!(
        snapshot.task,
        Some(SessionTaskSnapshot::Procedure {
            name: "Ask".to_string(),
            args: Vec::new()
        })
    );
    // Restore into a fresh interpreter/session.
    let mut restored_interpreter = Interpreter::with_host(
        program.clone(),
        ExecutionLimits::default(),
        Box::new(DeferAllHost::default()),
    );
    restored_interpreter.enable_object_model();
    let mut restored = VbaSession::from_state(restored_interpreter, snapshot).expect("restore");
    assert_eq!(restored.state(), SessionState::InputRequired);
    let pending = restored.pending().expect("pending").clone();
    assert_eq!(pending.id, "req-2");
    let outcome = restored
        .provide_input(&pending.id, "two")
        .expect("resume 2");
    let report = match outcome {
        SessionOutcome::Completed(report) => report,
        other => panic!("expected completion, got {other:?}"),
    };
    assert_eq!(report.result, Some(Value::String("one:two".to_string())));
    // Original resumes identically.
    let id = original.pending().expect("original pending").id.clone();
    let original_report = match original.provide_input(&id, "two").expect("orig resume 2") {
        SessionOutcome::Completed(report) => report,
        other => panic!("expected original completion, got {other:?}"),
    };
    assert_eq!(original_report.result, report.result);
    assert_eq!(original_report.steps, report.steps);
    // Invalid snapshot shapes fail closed.
    assert!(
        VbaSession::from_state(
            restored_interpreter_for_invalid(&program),
            SessionStateSnapshot {
                state: SessionState::InputRequired,
                task: None,
                journal: Vec::new(),
                pending: None,
                recorded_steps: 0,
                resumes: 0,
                report: ExecutionReport {
                    state: SessionState::InputRequired,
                    result: None,
                    error: None,
                    steps: 0,
                    events: Vec::new(),
                    pending: None,
                    resumes: 0,
                },
            }
        )
        .is_err()
    );
}

#[test]
fn runtime_bridge_works_directly_with_workbook_runtime() {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Attribute VB_Name = \"Module1\"\r\n",
                "Public Function Bump() As Long\r\n",
                "    Sheet1.Range(\"A1\").Value = Sheet1.Range(\"A1\").Value + 5\r\n",
                "    Bump = Sheet1.Range(\"A1\").Value\r\n",
                "End Function\r\n",
            ),
        ))
        .build()
        .expect("project");
    let document = sample_document();
    let manifest = BindingManifest::new().with_output(teburu_runtime::binding::OutputBinding::new(
        "out",
        teburu_runtime::binding::BindingTarget::cell("Sheet1", "A1").expect("target"),
        teburu_runtime::binding::BindingType::Number,
    ));
    let mut runtime =
        WorkbookRuntime::new(document, manifest, RuntimeOptions::default()).expect("runtime");
    let mut bridge = VbaRuntimeBridge::new(
        &project_bytes,
        runtime.base_document(),
        VbaAttachOptions::default(),
    )
    .expect("bridge");
    bridge
        .attach_to_runtime(&mut runtime)
        .expect("attach workflow");
    assert!(
        bridge
            .inventory()
            .macro_names()
            .contains(&"Module1.Bump".to_string())
    );
    assert_eq!(bridge.session_state(), Some(SessionState::Ready));
    assert!(bridge.session_state_snapshot().is_some());
    let outcome = bridge
        .run_procedure(&mut runtime, "Module1.Bump", &[])
        .expect("run macro");
    assert_eq!(outcome.state, RuntimeSessionState::Completed);
    assert_eq!(bridge.last_result(), Some(Value::Long(15)));
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Integer(15))
    );
    runtime.recalculate().expect("recalc");
    assert_eq!(
        runtime.read_output("out").expect("out"),
        OutputValue::Number(15.0)
    );
    // The bridge's document snapshot now matches the committed runtime base.
    assert_eq!(
        runtime
            .base_document()
            .workbook()
            .sheet_by_name("Sheet1")
            .and_then(|s| s.cell(addr("A1")))
            .and_then(|c| c.value().cloned()),
        Some(CellValue::Number(15.0))
    );
    assert!(bridge.last_report().is_some());
    // Invalid/unknown snapshot restore fails closed.
    let bad = SessionStateSnapshot {
        state: SessionState::InputRequired,
        task: None,
        journal: Vec::new(),
        pending: Some(PendingInteraction {
            id: "x".to_string(),
            kind: PendingInteractionKind::Input(VbaInputRequest {
                prompt: "Q".to_string(),
                title: String::new(),
                default_value: String::new(),
                kind: 0,
            }),
            summary: PendingRequest::new("y", RequestKind::Input, "Q", "d"),
        }),
        recorded_steps: 0,
        resumes: 0,
        report: ExecutionReport {
            state: SessionState::InputRequired,
            result: None,
            error: None,
            steps: 0,
            events: Vec::new(),
            pending: None,
            resumes: 0,
        },
    };
    assert!(bridge.restore_session_snapshot(&mut runtime, bad).is_err());
}

#[test]
fn attach_options_and_password_paths_are_typed_without_byte_mutation() {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            "Attribute VB_Name = \"Module1\"\r\nPublic Function F() As Long\r\nF = 1\r\nEnd Function\r\n",
        ))
        .with_protection(teburu_vba::FixtureProtection::Locked)
        .with_password("pw")
        .build()
        .expect("project");
    let original = project_bytes.clone();
    let document = sample_document();
    let error = VbaRuntimeBridge::new(&project_bytes, &document, VbaAttachOptions::default())
        .expect_err("missing password");
    assert!(matches!(
        error,
        teburu_vba::VbaAttachError::Project(teburu_vba::VbaError::ProtectedProject { .. })
    ));
    let error = VbaRuntimeBridge::new(
        &project_bytes,
        &document,
        VbaAttachOptions::default().with_password("wrong"),
    )
    .expect_err("wrong password");
    assert!(matches!(
        error,
        teburu_vba::VbaAttachError::Project(teburu_vba::VbaError::ProtectedProject { .. })
    ));
    assert_eq!(project_bytes, original);
    let bridge = VbaRuntimeBridge::new(
        &project_bytes,
        &document,
        VbaAttachOptions::default().with_password("pw"),
    )
    .expect("correct password");
    assert!(bridge.inventory().protected);
    assert!(bridge.inventory().executable);
    assert_eq!(project_bytes, original);
    let malformed = VbaRuntimeBridge::new(&[0u8; 8], &document, VbaAttachOptions::default())
        .expect_err("malformed");
    assert!(matches!(malformed, VbaAttachError::Project(_)));
    let _ = (
        HostControlOperation::Beep,
        CapabilityPolicy::default(),
        NetworkEffect {
            method: "GET".to_string(),
            url: String::new(),
            final_url: None,
            status: 0,
            request_bytes: 0,
            response_bytes: 0,
            redirects: 0,
        },
    );
}
