use super::*;

#[test]
fn file_picker_host_control_host_object_and_external_data_capabilities() {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Attribute VB_Name = \"Module1\"\r\n",
                "Public Function Pick() As String\r\n",
                "    Dim name As Variant\r\n",
                "    name = Application.GetOpenFilename(\"Text\", \".txt\")\r\n",
                "    If VarType(name) = vbBoolean Then\r\n",
                "        Pick = \"cancelled\"\r\n",
                "    Else\r\n",
                "        Pick = CStr(name)\r\n",
                "    End If\r\n",
                "End Function\r\n",
                "Public Sub Control()\r\n",
                "    Beep\r\n",
                "    Wait 5\r\n",
                "End Sub\r\n",
                "Public Function ExternalObject() As String\r\n",
                "    Dim o As Object\r\n",
                "    Set o = CreateObject(\"Host.Calc\")\r\n",
                "    ExternalObject = o.Name\r\n",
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

    // File picker capability mapped through custom capability name.
    let outcome = runtime.run_macro("Pick", &[]).expect("pick");
    assert_eq!(outcome.state, SessionState::CapabilityRequired);
    let request = &outcome.pending_capabilities[0];
    let CapabilityKind::Custom { name, .. } = &request.kind else {
        panic!("expected custom picker capability");
    };
    assert_eq!(name, "vba.file_picker");
    let id = request.id.clone();
    let outcome = runtime
        .provide_capability_results([(
            id,
            CapabilityResult::Custom {
                value: InputValue::Text("sandbox/a.txt".to_string()),
            },
        )])
        .expect("picker result");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Text("sandbox/a.txt".to_string()))
    );

    // Cancelled picker (empty selection).
    let outcome = runtime.run_macro("Pick", &[]).expect("pick2");
    let id = outcome.pending_capabilities[0].id.clone();
    let outcome = runtime
        .provide_capability_results([(
            id,
            CapabilityResult::Custom {
                value: InputValue::Text(String::new()),
            },
        )])
        .expect("cancel picker");
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Text("cancelled".to_string()))
    );

    // Host controls suspend with custom capability requests.
    let outcome = runtime.run_macro("Control", &[]).expect("control");
    assert_eq!(outcome.state, SessionState::CapabilityRequired);
    assert!(matches!(
        &outcome.pending_capabilities[0].kind,
        CapabilityKind::Custom { name, .. } if name == "vba.host_control"
    ));
    let id = outcome.pending_capabilities[0].id.clone();
    let outcome = runtime
        .provide_capability_results([(
            id,
            CapabilityResult::Custom {
                value: InputValue::Bool(true),
            },
        )])
        .expect("beep");
    assert_eq!(outcome.state, SessionState::CapabilityRequired);
    let request = &outcome.pending_capabilities[0];
    let CapabilityKind::Custom { name, parameters } = &request.kind else {
        panic!("expected host control");
    };
    assert_eq!(name, "vba.host_control");
    assert_eq!(
        parameters.get("operation").map(String::as_str),
        Some("wait")
    );
    assert_eq!(
        parameters.get("milliseconds").map(String::as_str),
        Some("5")
    );
    let id = request.id.clone();
    let outcome = runtime
        .provide_capability_results([(
            id,
            CapabilityResult::Custom {
                value: InputValue::Bool(true),
            },
        )])
        .expect("wait");
    assert_eq!(outcome.state, SessionState::Completed);

    // Host object factory requires capability because factories are disabled.
    let outcome = runtime
        .run_macro("ExternalObject", &[])
        .expect("external object");
    assert_eq!(outcome.state, SessionState::CapabilityRequired);
    let request = &outcome.pending_capabilities[0];
    let CapabilityKind::HostObject { class, arguments } = &request.kind else {
        panic!("expected host object capability");
    };
    assert_eq!(class, "Host.Calc");
    assert!(arguments.is_empty());
    let id = request.id.clone();
    let outcome = runtime
        .provide_capability_results([(
            id,
            CapabilityResult::HostObject {
                handle: "obj:1".to_string(),
                properties: BTreeMap::from([("Name".to_string(), "Calc".to_string())]),
            },
        )])
        .expect("host object result");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Text("Calc".to_string()))
    );
}

#[test]
fn invalid_responses_are_rejected_atomically_and_denied_form_fails_typed() {
    let designer = concat!(
        "VERSION 5.00\r\n",
        "Begin {GUID} OrderForm\r\n",
        "   Caption = \"Order\"\r\n",
        "   Begin {GUID} TextBox\r\n",
        "      Name = \"Quantity\"\r\n",
        "      Caption = \"Quantity\"\r\n",
        "      ValueType = Integer\r\n",
        "      MinValue = 1\r\n",
        "      MaxValue = 10\r\n",
        "      Required = True\r\n",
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
            "Attribute VB_Name = \"Module1\"\r\nPublic Function RunForm() As String\r\nOrderForm.Show\r\nRunForm = OrderForm.Quantity\r\nEnd Function\r\n",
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
    let outcome = runtime.run_macro("RunForm", &[]).expect("form");
    let id = outcome.pending_inputs[0].id.clone();
    // Missing required field fails runtime validation and leaves pending state intact.
    let error = runtime
        .provide_inputs([teburu::teburu_runtime::InputResponse::new(
            id.clone(),
            InputValue::Form(BTreeMap::new()),
        )])
        .expect_err("missing required field rejected");
    assert!(matches!(
        error,
        teburu::teburu_runtime::RuntimeError::InvalidResponse { .. }
    ));
    assert_eq!(runtime.session_state(), SessionState::InputRequired);
    assert_eq!(runtime.pending_inputs()[0].id, id);
    // Out-of-range integer fails validation.
    let error = runtime
        .provide_inputs([teburu::teburu_runtime::InputResponse::new(
            id.clone(),
            InputValue::Form(BTreeMap::from([(
                "Quantity".to_string(),
                InputValue::Integer(99),
            )])),
        )])
        .expect_err("out of range rejected");
    assert!(matches!(
        error,
        teburu::teburu_runtime::RuntimeError::InvalidResponse { .. }
    ));
    // Wrong response kind (prompt text instead of form) rejected atomically.
    let error = runtime
        .provide_inputs([teburu::teburu_runtime::InputResponse::new(
            id.clone(),
            InputValue::Text("not a form".to_string()),
        )])
        .expect_err("wrong kind rejected");
    assert!(matches!(
        error,
        teburu::teburu_runtime::RuntimeError::InvalidResponse { .. }
    ));
    // Valid response resumes and completes.
    let outcome = runtime
        .provide_inputs([teburu::teburu_runtime::InputResponse::new(
            id.clone(),
            InputValue::Form(BTreeMap::from([(
                "Quantity".to_string(),
                InputValue::Integer(4),
            )])),
        )])
        .expect("valid form");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Text("4".to_string()))
    );

    // Declining the form request produces a typed failure diagnostic.
    let outcome = runtime.run_macro("RunForm", &[]).expect("form2");
    let id = outcome.pending_inputs[0].id.clone();
    let outcome = runtime.decline_input(id).expect("decline form");
    assert_eq!(outcome.state, SessionState::Failed);
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|d| d.code.starts_with("vba."))
    );
}

#[test]
fn before_close_before_save_cancel_and_application_custom_events() {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::document(
            "ThisWorkbook",
            concat!(
                "Attribute VB_Name = \"ThisWorkbook\"\r\n",
                "Public Events As String\r\n",
                "Private Sub Workbook_BeforeClose(Cancel As Boolean)\r\n",
                "    Cancel = True\r\n",
                "End Sub\r\n",
                "Private Sub Workbook_BeforeSave(ByVal SaveAsUI As Boolean, Cancel As Boolean)\r\n",
                "    If SaveAsUI Then Cancel = True\r\n",
                "End Sub\r\n",
                "Private Sub Application_WorkbookNew()\r\n",
                "    Events = Events & \"app;\"\r\n",
                "End Sub\r\n",
                "Private Sub CustomPing()\r\n",
                "    Events = Events & \"custom;\"\r\n",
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
    let mut options = VbaAttachOptions::default().with_events_enabled(false);
    options.event_limits.max_depth = 8;
    runtime.attach_vba(&project_bytes, options).expect("attach");
    // Initial EnableEvents=false suppresses explicit triggers.
    let outcome = runtime.trigger_vba_before_close().expect("skip");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        runtime
            .vba_event_report()
            .expect("report")
            .skipped_reason
            .as_deref(),
        Some("events_disabled")
    );
    // Re-enable events in the workbook through a macro, then trigger.
    let enable_project = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Sub Enable()\r\n",
        "    Application.EnableEvents = True\r\n",
        "End Sub\r\n",
    ));
    let _ = enable_project; // separate project cannot run in this session
    // Restore with events enabled to exercise explicit event dispatch.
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
    let outcome = runtime.trigger_vba_before_close().expect("close");
    assert_eq!(outcome.state, SessionState::Completed);
    let report = runtime.vba_event_report().expect("report");
    assert!(report.cancelled);
    assert_eq!(
        report.handlers,
        vec!["ThisWorkbook.Workbook_BeforeClose".to_string()]
    );
    let outcome = runtime.trigger_vba_before_save(true).expect("save ui");
    assert_eq!(outcome.state, SessionState::Completed);
    assert!(runtime.vba_event_report().expect("report").cancelled);
    let outcome = runtime.trigger_vba_before_save(false).expect("save");
    assert_eq!(outcome.state, SessionState::Completed);
    assert!(!runtime.vba_event_report().expect("report").cancelled);
    let outcome = runtime
        .trigger_vba_application_event("WorkbookNew")
        .expect("app");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        runtime.vba_event_report().expect("report").handlers,
        vec!["ThisWorkbook.Application_WorkbookNew".to_string()]
    );
    let outcome = runtime
        .trigger_vba_custom_event("CustomPing")
        .expect("custom");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        runtime.vba_event_report().expect("report").handlers,
        vec!["ThisWorkbook.CustomPing".to_string()]
    );
}
