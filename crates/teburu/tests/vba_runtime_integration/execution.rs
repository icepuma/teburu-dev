use super::*;

#[test]
fn unknown_procedure_and_sandbox_calls_fail_typed() {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Attribute VB_Name = \"Module1\"\r\n",
                "Public Sub ShellFail()\r\n",
                "    Shell \"echo hi\"\r\n",
                "End Sub\r\n",
                "Public Sub DeclareFail()\r\n",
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
    runtime
        .attach_vba(&project_bytes, VbaAttachOptions::default())
        .expect("attach");
    let outcome = runtime.run_macro("NoSuchMacro", &[]).expect("unknown");
    assert_eq!(outcome.state, SessionState::Failed);
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|d| d.code == "vba.runtime.vba_error")
    );
    let outcome = runtime.run_macro("ShellFail", &[]).expect("shell fail");
    assert_eq!(outcome.state, SessionState::Failed);
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|d| d.code == "vba.sandbox.shell_blocked")
    );

    // Runtime state machine rejects responses when no active run exists.
    assert!(runtime.provide_inputs([]).is_err());
}

#[test]
fn fuel_limit_and_cancel_reset_paths() {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Attribute VB_Name = \"Module1\"\r\n",
                "Public Sub LoopForever()\r\n",
                "    Do\r\n",
                "        DoEvents\r\n",
                "    Loop\r\n",
                "End Sub\r\n",
                "Public Function Ask() As String\r\n",
                "    Dim x As String\r\n",
                "    x = InputBox(\"Q\")\r\n",
                "    Ask = x\r\n",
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
    let limits = ExecutionLimits {
        max_steps: 10,
        ..ExecutionLimits::default()
    };
    let mut options = VbaAttachOptions::default().with_execution_limits(limits);
    options.event_limits.max_depth = 8;
    runtime.attach_vba(&project_bytes, options).expect("attach");
    // DoEvents now goes through custom host_control capability, so it suspends
    // before fuel; resolve then fuel exhausts deterministically.
    let mut outcome = runtime.run_macro("LoopForever", &[]).expect("loop start");
    let mut iterations = 0;
    while outcome.state == SessionState::CapabilityRequired {
        iterations += 1;
        assert!(iterations < 20, "should hit fuel or stop");
        let request: &CapabilityRequest = &outcome.pending_capabilities[0];
        if let CapabilityKind::Custom { name, .. } = &request.kind {
            assert_eq!(name, "vba.host_control");
        }
        let id = request.id.clone();
        outcome = runtime
            .provide_capability_results([(
                id,
                CapabilityResult::Custom {
                    value: InputValue::Bool(true),
                },
            )])
            .expect("control result");
    }
    assert_eq!(outcome.state, SessionState::Failed);
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|d| d.code == "vba.runtime.fuel_exhausted")
    );

    // Cancel pending prompt and reset session.
    let outcome = runtime.run_macro("Ask", &[]).expect("ask");
    assert_eq!(outcome.state, SessionState::InputRequired);
    let cancelled = runtime.cancel_run().expect("cancel");
    assert_eq!(cancelled.state, SessionState::Ready);
    runtime.reset();
    assert_eq!(runtime.session_state(), SessionState::Ready);
    assert_eq!(
        runtime.vba_session_state(),
        Some(teburu::teburu_vba::SessionState::Ready)
    );
}

#[test]
fn capability_denial_and_decline_are_typed_actionable() {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Attribute VB_Name = \"Module1\"\r\n",
                "Public Function Ask() As String\r\n",
                "    Ask = InputBox(\"Q\")\r\n",
                "End Function\r\n",
                "Public Function Env() As String\r\n",
                "    Env = Environ(\"SECRET\")\r\n",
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
    let outcome = runtime.run_macro("Ask", &[]).expect("ask");
    let id = outcome.pending_inputs[0].id.clone();
    let outcome = runtime.decline_input(id).expect("decline");
    assert_eq!(outcome.state, SessionState::Failed);

    let outcome = runtime.run_macro("Env", &[]).expect("env");
    let id = outcome.pending_capabilities[0].id.clone();
    let outcome = runtime.decline_capability(id).expect("decline env");
    assert_eq!(outcome.state, SessionState::Failed);
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|d| d.code.starts_with("vba."))
    );
}

#[test]
fn macro_arguments_variant_results_and_input_value_arguments() {
    let source = concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Function Concat(ByVal a As String, ByVal n As Long, ByVal flag As Boolean) As String\r\n",
        "    Concat = a & \":\" & CStr(n * 2) & \":\" & CStr(flag)\r\n",
        "End Function\r\n",
        "Public Function NumResult() As Long\r\n",
        "    NumResult = 9\r\n",
        "End Function\r\n",
        "Public Function BoolResult() As Boolean\r\n",
        "    BoolResult = True\r\n",
        "End Function\r\n",
        "Public Function ErrorResult() As Variant\r\n",
        "    ErrorResult = CVErr(2007)\r\n",
        "End Function\r\n",
        "Public Function ArrayResult() As Variant\r\n",
        "    ArrayResult = Array(1, 2)\r\n",
        "End Function\r\n",
        "Public Function EmptyResult() As Variant\r\n",
        "    EmptyResult = Empty\r\n",
        "End Function\r\n",
    );
    let project_bytes = macro_project(source);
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
        .run_macro_with_input_values(
            "Concat",
            &[
                InputValue::Text("x".to_string()),
                InputValue::Integer(4),
                InputValue::Bool(true),
            ],
        )
        .expect("args macro");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Text("x:8:True".to_string()))
    );

    assert_eq!(
        runtime
            .run_macro("NumResult", &[])
            .expect("num")
            .outputs
            .get("result"),
        Some(&OutputValue::Integer(9))
    );
    assert_eq!(
        runtime
            .run_macro("BoolResult", &[])
            .expect("bool")
            .outputs
            .get("result"),
        Some(&OutputValue::Bool(true))
    );
    assert_eq!(
        runtime
            .run_macro("ErrorResult", &[])
            .expect("error result")
            .outputs
            .get("result"),
        Some(&OutputValue::Error(teburu::teburu_core::ExcelError::Div0))
    );
    assert!(matches!(
        runtime
            .run_macro("ArrayResult", &[])
            .expect("array")
            .outputs
            .get("result"),
        Some(OutputValue::Matrix(matrix)) if matrix.rows() == 1 && matrix.cols() == 2
    ));
    assert_eq!(
        runtime
            .run_macro("EmptyResult", &[])
            .expect("empty")
            .outputs
            .get("result"),
        Some(&OutputValue::Empty)
    );
    // Raw VBA argument forms also work.
    let outcome = runtime
        .run_macro(
            "Concat",
            &[
                VbaValue::String("y".to_string()),
                VbaValue::Long(2),
                VbaValue::Bool(false),
            ],
        )
        .expect("raw args");
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Text("y:4:False".to_string()))
    );
}

#[test]
fn inventory_procedures_udfs_forms_and_application_run_class_state() {
    let designer = concat!(
        "VERSION 5.00\r\n",
        "Begin {GUID} OrderForm\r\n",
        "   Caption = \"Order\"\r\n",
        "   Begin {GUID} TextBox\r\n",
        "      Name = \"Quantity\"\r\n",
        "      Caption = \"Quantity\"\r\n",
        "      ValueType = Integer\r\n",
        "   End\r\n",
        "End\r\n",
    );
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::class(
            "Counter",
            concat!(
                "Attribute VB_Name = \"Counter\"\r\n",
                "Public Value As Long\r\n",
                "Public Sub Bump(ByVal n As Long)\r\n",
                "    Value = Value + n\r\n",
                "End Sub\r\n",
            ),
        ))
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Attribute VB_Name = \"Module1\"\r\n",
                "Public Total As Long\r\n",
                "Public Sub RunMe()\r\n",
                "End Sub\r\n",
                "Public Function AddOne(ByVal x As Long) As Long\r\n",
                "    Total = Total + x\r\n",
                "    AddOne = Total\r\n",
                "End Function\r\n",
                "Public Function UseClassAndRun() As Long\r\n",
                "    Dim c As Counter\r\n",
                "    Set c = New Counter\r\n",
                "    c.Bump 3\r\n",
                "    c.Bump 4\r\n",
                "    UseClassAndRun = c.Value + Application.Run(\"Module1.AddOne\", 5)\r\n",
                "End Function\r\n",
            ),
        ))
        .with_module(
            FixtureModule::form(
                "OrderForm",
                "Attribute VB_Name = \"OrderForm\"\r\nPrivate Sub UserForm_Initialize()\r\nEnd Sub\r\n",
            )
            .with_designer(designer),
        )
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
    let inventory = runtime.vba_inventory().expect("inventory");
    assert!(inventory.macro_names().iter().any(|n| n == "Module1.RunMe"));
    assert!(
        inventory
            .macro_names()
            .iter()
            .any(|n| n == "Module1.AddOne")
    );
    assert!(inventory.udf_names().iter().any(|n| n == "Module1.AddOne"));
    assert!(
        inventory
            .procedure_names()
            .iter()
            .any(|n| n == "Counter.Bump")
    );
    assert!(inventory.form_names().iter().any(|n| n == "OrderForm"));
    let json = runtime.vba_inventory_json().expect("json").expect("some");
    let dto = teburu::teburu_wire::vba::decode_vba_inventory_json(&json).expect("decode");
    assert!(dto.summary.macro_count >= 2);
    assert_eq!(dto.summary.form_count, 1);
    let _ =
        teburu::teburu_wire::vba::encode_vba_inventory_json(&dto.to_inventory().expect("domain"))
            .expect("re-encode");

    // Module global state persists across invocations; reset restores fresh state.
    let outcome = runtime
        .run_macro("AddOne", &[VbaValue::Long(2)])
        .expect("add");
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Integer(2))
    );
    let outcome = runtime
        .run_macro("AddOne", &[VbaValue::Long(3)])
        .expect("add2");
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Integer(5))
    );
    let outcome = runtime.run_macro("UseClassAndRun", &[]).expect("class/run");
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Integer(17)),
        "{:?} {:?}",
        outcome,
        runtime.vba_report()
    );
    runtime.reset();
    let outcome = runtime
        .run_macro("AddOne", &[VbaValue::Long(4)])
        .expect("after reset");
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Integer(4))
    );
}
