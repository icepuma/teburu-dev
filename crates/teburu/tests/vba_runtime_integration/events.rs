use super::*;

#[test]
fn event_handler_suspends_for_input_and_resumes_with_committed_edits() {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::document(
            "ThisWorkbook",
            concat!(
                "Attribute VB_Name = \"ThisWorkbook\"\r\n",
                "Private Sub Workbook_SheetChange(ByVal Sh As Object, ByVal Target As Range)\r\n",
                "    Dim note As String\r\n",
                "    note = InputBox(\"Note?\")\r\n",
                "    Sh.Range(\"B1\").Value = note & \":\" & Target.Address\r\n",
                "End Sub\r\n",
            ),
        ))
        .build()
        .expect("project");
    let workbook_bytes = macro_xlsx(&project_bytes, |_| {});
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default(),
    )
    .expect("runtime");
    attach_default(&mut runtime, &project_bytes);
    let outcome = runtime
        .trigger_vba_sheet_change(
            "Sheet1",
            teburu::teburu_core::RangeRef::parse_a1("A1").expect("range"),
        )
        .expect("trigger");
    assert_eq!(outcome.state, SessionState::InputRequired);
    let id = outcome.pending_inputs[0].id.clone();
    let outcome = runtime
        .provide_inputs([teburu::teburu_runtime::InputResponse::new(
            id,
            InputValue::Text("hello".to_string()),
        )])
        .expect("resume event");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        runtime
            .base_document()
            .workbook()
            .sheet_by_name("Sheet1")
            .and_then(|s| s.cell(teburu::teburu_core::CellAddr::parse_a1("B1").unwrap()))
            .and_then(|c| c.value().cloned()),
        Some(CellValue::Text("hello:$A$1".to_string()))
    );
}

#[test]
fn event_handler_limit_and_recursion_guards_fail_typed() {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::document(
            "ThisWorkbook",
            concat!(
                "Attribute VB_Name = \"ThisWorkbook\"\r\n",
                "Private Sub Workbook_SheetChange(ByVal Sh As Object, ByVal Target As Range)\r\n",
                "End Sub\r\n",
            ),
        ))
        .with_module(FixtureModule::document(
            "Sheet1",
            "Attribute VB_Name = \"Sheet1\"\r\nPrivate Sub Worksheet_Change(ByVal Target As Range)\r\nEnd Sub\r\n",
        ))
        .build()
        .expect("project");
    let workbook_bytes = macro_xlsx(&project_bytes, |_| {});
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default(),
    )
    .expect("runtime");
    let mut options = VbaAttachOptions::default();
    options.event_limits.max_handlers = 0;
    runtime.attach_vba(&project_bytes, options).expect("attach");
    let outcome = runtime
        .trigger_vba_sheet_change(
            "Sheet1",
            teburu::teburu_core::RangeRef::parse_a1("A1").expect("range"),
        )
        .expect("trigger");
    assert_eq!(outcome.state, SessionState::Failed);
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|d| d.code == "vba.events.handler_limit")
    );
}

#[test]
fn snapshot_restore_with_capability_pending_clock_journal_and_settings() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Function Flow() As String\r\n",
        "    Dim stamp As String\r\n",
        "    stamp = CStr(CDbl(Now()))\r\n",
        "    Dim body As String\r\n",
        "    body = WebService(\"https://example.com/tick\")\r\n",
        "    Sheet1.Range(\"A1\").Value = stamp & \":\" & body\r\n",
        "    Flow = stamp & \":\" & body\r\n",
        "End Function\r\n",
    ));
    let workbook_bytes = macro_xlsx(&project_bytes, |_| {});
    let host = DeferAllHost {
        now_serial: Some(45000.5),
        timer_seconds: Some(10.0),
        locale: "en-US".to_string(),
        code_page: 65001,
        rng_seed: 123,
    };
    let build = || {
        let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
        let mut runtime = Runtime::from_document(
            imported.document().clone(),
            BindingManifest::new(),
            RuntimeOptions::default(),
        )
        .expect("runtime");
        runtime
            .attach_vba(
                &project_bytes,
                VbaAttachOptions::default().with_host(host.clone()),
            )
            .expect("attach");
        runtime
    };
    let mut original = build();
    let outcome = original.run_macro("Flow", &[]).expect("start");
    assert_eq!(outcome.state, SessionState::CapabilityRequired);
    let snapshot_json = original.vba_snapshot_json().expect("snapshot");
    let mut restored = build();
    let outcome = restored
        .restore_vba_snapshot_json(&snapshot_json)
        .expect("restore");
    assert_eq!(outcome.state, SessionState::CapabilityRequired);
    assert_eq!(outcome.pending_capabilities.len(), 1);
    let id_orig = original.pending_capabilities()[0].id.clone();
    let id_rest = restored.pending_capabilities()[0].id.clone();
    let response = CapabilityResult::Http(teburu::teburu_runtime::HttpResponse::new(
        200,
        b"tick".to_vec(),
    ));
    let outcome_orig = original
        .provide_capability_results([(id_orig, response.clone())])
        .expect("orig resume");
    let outcome_rest = restored
        .provide_capability_results([(id_rest, response)])
        .expect("rest resume");
    assert_eq!(outcome_orig.state, SessionState::Completed);
    assert_eq!(outcome_rest.state, SessionState::Completed);
    assert_eq!(
        outcome_orig.outputs.get("result"),
        outcome_rest.outputs.get("result")
    );
    assert_eq!(
        outcome_orig.outputs.get("result"),
        Some(&OutputValue::Text("45000.5:tick".to_string()))
    );
    assert_eq!(
        original.vba_report().expect("orig report").steps,
        restored.vba_report().expect("rest report").steps
    );
    let cell = |runtime: &Runtime| {
        runtime
            .base_document()
            .workbook()
            .sheet_by_name("Sheet1")
            .and_then(|s| s.cell(teburu::teburu_core::CellAddr::parse_a1("A1").unwrap()))
            .and_then(|c| c.value().cloned())
    };
    assert_eq!(
        cell(&original),
        Some(CellValue::Text("45000.5:tick".to_string()))
    );
    assert_eq!(cell(&restored), cell(&original));

    // Host config mismatch is rejected fail-closed.
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let mut different_host = Runtime::from_document(
        imported.document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default(),
    )
    .expect("runtime");
    different_host
        .attach_vba(&project_bytes, VbaAttachOptions::default())
        .expect("attach default host");
    let error = different_host
        .restore_vba_snapshot_json(&snapshot_json)
        .expect_err("host mismatch rejected");
    assert!(matches!(error, teburu::FacadeError::Runtime(_)));
}

#[test]
fn snapshot_restore_rejects_malformed_and_newer_schema_versions_atomically() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Function Ask() As String\r\nAsk = InputBox(\"Q\")\r\nEnd Function\r\n",
    ));
    let workbook_bytes = macro_xlsx(&project_bytes, |_| {});
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default(),
    )
    .expect("runtime");
    attach_default(&mut runtime, &project_bytes);
    let outcome = runtime.run_macro("Ask", &[]).expect("start");
    assert_eq!(outcome.state, SessionState::InputRequired);
    let snapshot_json = runtime.vba_snapshot_json().expect("snapshot");
    let newer = snapshot_json.replacen("\"schema_version\":1", "\"schema_version\":2", 1);
    let error = runtime
        .restore_vba_snapshot_json(&newer)
        .expect_err("newer refused");
    assert!(matches!(error, teburu::FacadeError::RuntimeWire(_)));
    let wrong_schema = snapshot_json.replacen(
        "teburu.vba.session-snapshot.v1",
        "teburu.vba.session-snapshot.v2",
        1,
    );
    assert!(matches!(
        runtime.restore_vba_snapshot_json(&wrong_schema),
        Err(teburu::FacadeError::RuntimeWire(_))
    ));
    let unknown_field = snapshot_json.replacen(
        "\"schema_version\":1,",
        "\"schema_version\":1,\"unknown\":true,",
        1,
    );
    assert!(matches!(
        runtime.restore_vba_snapshot_json(&unknown_field),
        Err(teburu::FacadeError::RuntimeWire(_))
    ));
    for malformed in ["", "{", "[]", "null"] {
        assert!(matches!(
            runtime.restore_vba_snapshot_json(malformed),
            Err(teburu::FacadeError::RuntimeWire(_))
        ));
    }
    // Original session remains suspended and answerable.
    assert_eq!(runtime.session_state(), SessionState::InputRequired);
    let id = runtime.pending_inputs()[0].id.clone();
    let outcome = runtime
        .provide_inputs([teburu::teburu_runtime::InputResponse::new(
            id,
            InputValue::Text("ok".to_string()),
        )])
        .expect("still answerable");
    assert_eq!(outcome.state, SessionState::Completed);
}

#[test]
fn runtime_restore_snapshot_and_cancel_invalidate_vba_pending_requests() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Function Ask() As String\r\nAsk = InputBox(\"Q\")\r\nEnd Function\r\n",
    ));
    let workbook_bytes = macro_xlsx(&project_bytes, |_| {});
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default(),
    )
    .expect("runtime");
    attach_default(&mut runtime, &project_bytes);
    runtime.set_input("unused", InputValue::Number(1.0)).ok();
    let snapshot = runtime.snapshot();
    let outcome = runtime.run_macro("Ask", &[]).expect("start");
    assert_eq!(outcome.state, SessionState::InputRequired);
    // Restoring the runtime snapshot cancels the active VBA run and pending request.
    runtime.restore(snapshot).expect("restore");
    assert_eq!(runtime.session_state(), SessionState::Ready);
    assert!(runtime.pending_inputs().is_empty());
    assert_eq!(
        runtime.vba_session_state(),
        Some(teburu::teburu_vba::SessionState::Cancelled)
    );
    // New macro run works after restore.
    let outcome = runtime.run_macro("Ask", &[]).expect("start after restore");
    assert_eq!(outcome.state, SessionState::InputRequired);
    let id = outcome.pending_inputs[0].id.clone();
    let outcome = runtime
        .provide_inputs([teburu::teburu_runtime::InputResponse::new(
            id,
            InputValue::Text("fresh".to_string()),
        )])
        .expect("complete");
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Text("fresh".to_string()))
    );
}
