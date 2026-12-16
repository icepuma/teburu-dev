use super::*;

#[test]
fn attach_macro_updates_cells_triggers_recalc_and_roundtrips_emission() {
    let project_bytes = basic_macro_project();
    let workbook_bytes = macro_xlsx(&project_bytes, |builder| {
        builder
            .sheet_mut(0)
            .expect("sheet")
            .set_value("C1", CellValue::Number(0.0))
            .expect("cell");
    });
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let manifest = manifest_with_output("Sheet1", "A2");
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        manifest,
        RuntimeOptions::default(),
    )
    .expect("runtime");
    let options = VbaAttachOptions::default().with_default_factories(true);
    runtime
        .attach_vba(&project_bytes, options)
        .expect("attach vba");
    assert!(runtime.has_vba());
    assert_eq!(
        runtime.vba_session_state(),
        Some(teburu::teburu_vba::SessionState::Ready)
    );
    assert!(runtime.vba_inventory().is_some());
    let inventory_json = runtime
        .vba_inventory_json()
        .expect("inventory")
        .expect("some");
    assert!(inventory_json.contains("teburu.vba.inventory.v1"));
    // Attaching never runs macros.
    assert!(runtime.vba_report().is_none());

    let outcome = runtime.run_macro("Module1.Main", &[]).expect("run macro");
    assert_eq!(
        outcome.state,
        SessionState::Completed,
        "report={:?}",
        runtime.vba_report()
    );
    assert_eq!(
        runtime.vba_result(),
        Some(VbaValue::String("30|15|40".to_string()))
    );
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Text("30|15|40".to_string()))
    );
    // Runtime manifest output is refreshed after explicit recalculation.
    runtime.recalculate().expect("recalc");
    assert_eq!(
        runtime.read_output("result").expect("output"),
        OutputValue::Number(30.0)
    );

    // Committed document has cells/formula; emit preserves vbaProject.bin
    // and re-imports equivalently.
    let document = runtime.base_document().clone();
    let emitted = emit_document_default(&document).expect("emit");
    assert_ne!(emitted.bytes, workbook_bytes);
    let reimported = ImportedWorkbook::from_bytes(&emitted.bytes).expect("reimport");
    assert_eq!(
        reimported.vba_project_bytes(),
        Some(project_bytes.as_slice()),
        "vbaProject.bin bytes preserved"
    );
    let sheet = reimported
        .workbook()
        .sheet_by_name("Sheet1")
        .expect("sheet");
    assert_eq!(
        sheet
            .cell(teburu::teburu_core::CellAddr::parse_a1("A1").unwrap())
            .and_then(|c| c.value().cloned()),
        Some(CellValue::Number(10.0))
    );
    assert_eq!(
        sheet
            .cell(teburu::teburu_core::CellAddr::parse_a1("A2").unwrap())
            .and_then(|c| c.formula().map(|f| f.raw_text().to_string())),
        Some("A1*3".to_string())
    );
}

#[test]
fn prompt_and_message_suspend_resume_messages_observable_when_suspended() {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Attribute VB_Name = \"Module1\"\r\n",
                "Public Function Ask() As String\r\n",
                "    Dim name As String\r\n",
                "    name = InputBox(\"Name?\", \"Greeting\", \"Ada\")\r\n",
                "    Dim answer As Long\r\n",
                "    answer = MsgBox(\"Hello \" & name & \"?\", vbYesNo, \"Confirm\")\r\n",
                "    Ask = name & \":\" & CStr(answer)\r\n",
                "End Function\r\n",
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
    runtime
        .attach_vba(&project_bytes, VbaAttachOptions::default())
        .expect("attach");

    let outcome = runtime.run_macro("Ask", &[]).expect("start");
    assert_eq!(outcome.state, SessionState::InputRequired);
    assert_eq!(outcome.pending_inputs.len(), 1);
    let request = &outcome.pending_inputs[0];
    assert!(matches!(request.spec.kind, InputKind::Prompt { .. }));
    assert_eq!(request.spec.name, "inputbox");
    assert_eq!(
        request.spec.default,
        Some(InputValue::Text("Ada".to_string()))
    );
    let id = request.id.clone();
    assert_eq!(runtime.session_state(), SessionState::InputRequired);

    let outcome = runtime
        .provide_inputs([teburu::teburu_runtime::InputResponse::new(
            id,
            InputValue::Text("Grace".to_string()),
        )])
        .expect("resume prompt");
    assert_eq!(outcome.state, SessionState::InputRequired);
    assert_eq!(outcome.pending_inputs.len(), 1);
    let message_request = &outcome.pending_inputs[0];
    assert!(matches!(
        message_request.spec.kind,
        InputKind::MessageButton { .. }
    ));
    // Message output event is observable while suspended.
    assert!(
        outcome
            .messages
            .iter()
            .any(|m| m.text == "Hello Grace?" && m.title.as_deref() == Some("Confirm"))
    );
    assert_eq!(runtime.messages().len(), 1);
    let mid = message_request.id.clone();
    let outcome = runtime
        .provide_inputs([teburu::teburu_runtime::InputResponse::new(
            mid,
            InputValue::Text("yes".to_string()),
        )])
        .expect("resume message");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Text("Grace:6".to_string()))
    );
    // No duplicated message after resume.
    assert_eq!(outcome.messages.len(), 1);
    let report_json = runtime
        .vba_report_json()
        .expect("report json")
        .expect("report");
    assert!(report_json.contains("teburu.vba.execution-report.v1"));
    assert!(report_json.contains("\"steps\""));
}

#[test]
fn prefilled_inputs_match_paused_resume_and_form_spec_mapping() {
    let designer = concat!(
        "VERSION 5.00\r\n",
        "Begin {GUID} OrderForm\r\n",
        "   Caption = \"Order\"\r\n",
        "   Begin {GUID} TextBox\r\n",
        "      Name = \"Quantity\"\r\n",
        "      Caption = \"Quantity\"\r\n",
        "      Text = \"1\"\r\n",
        "      Required = True\r\n",
        "      ValueType = Integer\r\n",
        "      MinValue = 1\r\n",
        "      MaxValue = 10\r\n",
        "   End\r\n",
        "   Begin {GUID} ComboBox\r\n",
        "      Name = \"Region\"\r\n",
        "      Options = North, South\r\n",
        "      DefaultValue = \"North\"\r\n",
        "   End\r\n",
        "End\r\n",
    );
    let project_bytes = VbaProjectBuilder::new()
        .with_module(
            FixtureModule::form(
                "OrderForm",
                "Attribute VB_Name = \"OrderForm\"\r\nPrivate Sub UserForm_Initialize()\r\nEnd Sub\r\n",
            )
            .with_designer(designer),
        )
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Attribute VB_Name = \"Module1\"\r\n",
                "Public Function RunOrder() As String\r\n",
                "    OrderForm.Show\r\n",
                "    RunOrder = OrderForm.Quantity & \":\" & OrderForm.Region\r\n",
                "End Function\r\n",
            ),
        ))
        .build()
        .expect("project");
    let workbook_bytes = macro_xlsx(&project_bytes, |_| {});

    // Paused/resumed run.
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let mut paused = Runtime::from_document(
        imported.document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default(),
    )
    .expect("runtime");
    paused
        .attach_vba(&project_bytes, VbaAttachOptions::default())
        .expect("attach");
    let outcome = paused.run_macro("RunOrder", &[]).expect("start");
    assert_eq!(outcome.state, SessionState::InputRequired);
    let form_request = &outcome.pending_inputs[0];
    let InputKind::Form { form } = &form_request.spec.kind else {
        panic!("expected form input request");
    };
    assert_eq!(form.title, "Order");
    assert_eq!(form.fields.len(), 2);
    assert_eq!(form.fields[0].name, "Quantity");
    assert_eq!(form.fields[0].value_type, BindingType::Integer);
    assert_eq!(paused.pending_forms().len(), 1);
    let mut fields = BTreeMap::new();
    fields.insert("Quantity".to_string(), InputValue::Integer(5));
    fields.insert("Region".to_string(), InputValue::Text("South".to_string()));
    let pending_id = form_request.id.clone();
    let outcome = paused
        .provide_inputs([teburu::teburu_runtime::InputResponse::new(
            pending_id,
            InputValue::Form(fields.clone()),
        )])
        .expect("resume form");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Text("5:South".to_string()))
    );

    // Prefilled parity by request id and form name.
    for key in ["req-1", "OrderForm"] {
        let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
        let mut prefilled = Runtime::from_document(
            imported.document().clone(),
            BindingManifest::new(),
            RuntimeOptions::default().with_prefilled_input(key, InputValue::Form(fields.clone())),
        )
        .expect("runtime");
        prefilled
            .attach_vba(&project_bytes, VbaAttachOptions::default())
            .expect("attach");
        let outcome = prefilled.run_macro("RunOrder", &[]).expect("prefilled");
        assert_eq!(outcome.state, SessionState::Completed);
        assert_eq!(
            outcome.outputs.get("result"),
            Some(&OutputValue::Text("5:South".to_string()))
        );
        if let Some(report) = prefilled.vba_report()
            && let Some(paused_report) = paused.vba_report()
        {
            assert_eq!(report.steps, paused_report.steps, "fuel parity for {key}");
        }
    }
}

#[test]
fn vfs_http_environment_and_clipboard_capabilities_suspend_resume() {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Attribute VB_Name = \"Module1\"\r\n",
                "Public Function Probe() As String\r\n",
                "    Dim env As String\r\n",
                "    env = Environ(\"MODE\")\r\n",
                "    Dim body As String\r\n",
                "    body = WebService(\"https://example.com/data\")\r\n",
                "    Dim f As Integer\r\n",
                "    f = FreeFile\r\n",
                "    Open \"sandbox\\out.txt\" For Output As #f\r\n",
                "    Print #f, env & \":\" & body\r\n",
                "    Close #f\r\n",
                "    Probe = env & \"|\" & body\r\n",
                "End Function\r\n",
            ),
        ))
        .with_module(FixtureModule::standard(
            "Helper",
            "Attribute VB_Name = \"Helper\"\r\nPublic Function Unused() As Long\r\nUnused = 1\r\nEnd Function\r\n",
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
    let host = DeferAllHost {
        now_serial: Some(45000.5),
        timer_seconds: Some(123.0),
        locale: "en-US".to_string(),
        code_page: 65001,
        rng_seed: 7,
    };
    runtime
        .attach_vba(&project_bytes, VbaAttachOptions::default().with_host(host))
        .expect("attach");

    let outcome = runtime.run_macro("Probe", &[]).expect("start");
    assert_eq!(outcome.state, SessionState::CapabilityRequired);
    assert_eq!(outcome.pending_capabilities.len(), 1);
    let env_request = &outcome.pending_capabilities[0];
    assert!(matches!(
        env_request.kind,
        CapabilityKind::EnvironmentLookup { .. }
    ));
    let env_id = env_request.id.clone();
    let outcome = runtime
        .provide_capability_results([(
            env_id,
            CapabilityResult::EnvironmentLookup {
                value: Some("prod".to_string()),
            },
        )])
        .expect("env result");
    assert_eq!(outcome.state, SessionState::CapabilityRequired);
    let http_request = &outcome.pending_capabilities[0];
    let CapabilityKind::Http(spec) = &http_request.kind else {
        panic!("expected http request, got {:?}", http_request.kind);
    };
    assert_eq!(spec.url, "https://example.com/data");
    let http_id = http_request.id.clone();
    let outcome = runtime
        .provide_capability_results([(
            http_id,
            CapabilityResult::Http(teburu::teburu_runtime::HttpResponse::new(
                200,
                b"pong".to_vec(),
            )),
        )])
        .expect("http result");
    // File Open For Output sends Exists probe then Write on Close.
    assert_eq!(outcome.state, SessionState::CapabilityRequired);
    let first_vfs = &outcome.pending_capabilities[0];
    let CapabilityKind::Vfs(vfs) = &first_vfs.kind else {
        panic!("expected vfs request, got {:?}", first_vfs.kind);
    };
    assert!(matches!(
        vfs,
        teburu::teburu_runtime::VfsOperation::Exists { .. }
    ));
    let id = first_vfs.id.clone();
    let outcome = runtime
        .provide_capability_results([(id, CapabilityResult::Vfs(VfsResult::Exists(false)))])
        .expect("exists result");
    assert_eq!(outcome.state, SessionState::CapabilityRequired);
    let write_request = &outcome.pending_capabilities[0];
    let CapabilityKind::Vfs(teburu::teburu_runtime::VfsOperation::Write { path, data }) =
        &write_request.kind
    else {
        panic!("expected vfs write, got {:?}", write_request.kind);
    };
    assert_eq!(path, "sandbox/out.txt");
    assert_eq!(data, b"prod:pong\r\n");
    let id = write_request.id.clone();
    let outcome = runtime
        .provide_capability_results([(
            id,
            CapabilityResult::Vfs(VfsResult::Written {
                bytes: data.len() as u64,
            }),
        )])
        .expect("write result");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Text("prod|pong".to_string()))
    );
    let report = runtime.vba_report().expect("report");
    assert_eq!(report.file_effects().len(), 1);
    assert_eq!(report.network_effects().len(), 1);
}

#[test]
fn protected_project_requires_password_and_never_modifies_bytes() {
    let bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            "Attribute VB_Name = \"Module1\"\r\nPublic Function Ping() As Long\r\nPing = 7\r\nEnd Function\r\n",
        ))
        .with_protection(FixtureProtection::Locked)
        .with_password("correct horse")
        .build()
        .expect("project");
    let original = bytes.clone();
    let workbook_bytes = macro_xlsx(&bytes, |_| {});
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default(),
    )
    .expect("runtime");
    let error = runtime
        .attach_vba(&bytes, VbaAttachOptions::default())
        .expect_err("missing password");
    assert!(matches!(
        error,
        teburu::FacadeError::Vba(teburu::teburu_vba::VbaError::ProtectedProject { .. })
    ));
    assert!(!runtime.has_vba());
    assert_eq!(bytes, original);

    let error = runtime
        .attach_vba(&bytes, VbaAttachOptions::default().with_password("wrong"))
        .expect_err("wrong password");
    assert!(matches!(
        error,
        teburu::FacadeError::Vba(teburu::teburu_vba::VbaError::ProtectedProject { .. })
    ));
    assert!(!runtime.has_vba());

    runtime
        .attach_vba(
            &bytes,
            VbaAttachOptions::default().with_password("correct horse"),
        )
        .expect("password accepted");
    let outcome = runtime.run_macro("Ping", &[]).expect("run");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(runtime.vba_result(), Some(VbaValue::Long(7)));
}

#[test]
fn explicit_events_no_autorun_enable_events_and_transactional_rollback() {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::document(
            "ThisWorkbook",
            concat!(
                "Attribute VB_Name = \"ThisWorkbook\"\r\n",
                "Public Log As String\r\n",
                "Private Sub Workbook_Open()\r\n",
                "    Log = Log & \"open;\"\r\n",
                "    Sheet1.Range(\"A1\").Value = 1\r\n",
                "End Sub\r\n",
                "Private Sub Workbook_SheetChange(ByVal Sh As Object, ByVal Target As Range)\r\n",
                "    Log = Log & \"change:\" & Target.Address & \";\"\r\n",
                "End Sub\r\n",
            ),
        ))
        .with_module(FixtureModule::document(
            "Sheet1",
            concat!(
                "Attribute VB_Name = \"Sheet1\"\r\n",
                "Private Sub Worksheet_Change(ByVal Target As Range)\r\n",
                "    ThisWorkbook.Log = ThisWorkbook.Log & \"sheet:\" & Target.Address & \";\"\r\n",
                "End Sub\r\n",
            ),
        ))
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Attribute VB_Name = \"Module1\"\r\n",
                "Public Function DoEdit() As String\r\n",
                "    Sheet1.Range(\"B2\").Value = 42\r\n",
                "    DoEdit = Sheet1.Range(\"B2\").Value\r\n",
                "End Function\r\n",
                "Public Function Failing() As String\r\n",
                "    Sheet1.Range(\"C3\").Value = 99\r\n",
                "    Error 5\r\n",
                "End Function\r\n",
                "Public Function DisableEvents() As String\r\n",
                "    Application.EnableEvents = False\r\n",
                "    Sheet1.Range(\"D4\").Value = 7\r\n",
                "    DisableEvents = \"ok\"\r\n",
                "End Function\r\n",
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
    runtime
        .attach_vba(&project_bytes, VbaAttachOptions::default())
        .expect("attach");
    // Never auto-run on attach.
    assert!(runtime.vba_event_report().is_none());
    assert!(runtime.vba_report().is_none());

    let outcome = runtime.trigger_vba_workbook_open().expect("open");
    assert_eq!(outcome.state, SessionState::Completed);
    let report = runtime.vba_event_report().expect("event report");
    assert_eq!(
        report.handlers,
        vec!["ThisWorkbook.Workbook_Open".to_string()]
    );
    assert_eq!(
        runtime
            .base_document()
            .workbook()
            .sheet_by_name("Sheet1")
            .and_then(|s| s.cell(teburu::teburu_core::CellAddr::parse_a1("A1").unwrap()))
            .and_then(|c| c.value().cloned()),
        Some(CellValue::Number(1.0))
    );

    // Macro edit triggers automatic SheetChange handlers (workbook then sheet).
    let outcome = runtime.run_macro("DoEdit", &[]).expect("edit");
    assert_eq!(outcome.state, SessionState::Completed);
    let report = runtime.vba_event_report().expect("event report");
    assert_eq!(
        report.handlers,
        vec![
            "ThisWorkbook.Workbook_SheetChange".to_string(),
            "Sheet1.Worksheet_Change".to_string()
        ]
    );
    assert_eq!(
        runtime
            .base_document()
            .workbook()
            .sheet_by_name("Sheet1")
            .and_then(|s| s.cell(teburu::teburu_core::CellAddr::parse_a1("B2").unwrap()))
            .and_then(|c| c.value().cloned()),
        Some(CellValue::Number(42.0))
    );

    // Failing macro rolls back working edits transactionally; runtime state
    // Failed and validation includes the VBA error diagnostic.
    let outcome = runtime
        .run_macro("Failing", &[])
        .expect("failing macro outcome");
    assert_eq!(outcome.state, SessionState::Failed);
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|d| d.code.starts_with("vba."))
    );
    assert!(
        runtime
            .base_document()
            .workbook()
            .sheet_by_name("Sheet1")
            .and_then(|s| s.cell(teburu::teburu_core::CellAddr::parse_a1("C3").unwrap()))
            .is_none(),
        "failed macro edits rolled back"
    );
    let validation = runtime.validate().expect("validate");
    assert!(!validation.ok);

    // EnableEvents=False suppresses automatic SheetChange while still editing.
    let outcome = runtime
        .run_macro("DisableEvents", &[])
        .expect("disable events");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        runtime
            .base_document()
            .workbook()
            .sheet_by_name("Sheet1")
            .and_then(|s| s.cell(teburu::teburu_core::CellAddr::parse_a1("D4").unwrap()))
            .and_then(|c| c.value().cloned()),
        Some(CellValue::Number(7.0))
    );
    let outcome = runtime
        .trigger_vba_sheet_change(
            "Sheet1",
            teburu::teburu_core::RangeRef::parse_a1("B2").expect("range"),
        )
        .expect("trigger with events disabled");
    assert_eq!(outcome.state, SessionState::Completed);
    let report = runtime.vba_event_report().expect("report");
    assert!(report.handlers.is_empty());
    assert_eq!(report.skipped_reason.as_deref(), Some("events_disabled"));
}
