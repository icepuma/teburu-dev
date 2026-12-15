//! Runtime/facade VBA integration tests: synthetic `.xlsm` macro workbooks,
//! runtime-host object bridge, typed prompt/message/form/capability
//! suspend/resume, events, protection, transactional edits, emission and wire
//! snapshot round-trips.

use std::collections::BTreeMap;

use teburu::bundle::emit_document_default;
use teburu::runtime::Runtime;
use teburu::teburu_core::value::CellValue;
use teburu::teburu_ooxml::fixtures::WorkbookFixtureBuilder;
use teburu::teburu_ooxml::{NamespaceFlavor, OoxmlWorkbookKind};
use teburu::teburu_runtime::{
    BindingManifest, BindingTarget, BindingType, CapabilityKind, CapabilityRequest,
    CapabilityResult, InputBinding, InputKind, InputValue, OutputBinding, OutputValue,
    RuntimeOptions, SessionState, VfsResult,
};
use teburu::teburu_vba::{
    DeferAllHost, ExecutionLimits, FixtureModule, FixtureProtection, Value as VbaValue,
    VbaAttachOptions, VbaProjectBuilder,
};
use teburu::workbook::ImportedWorkbook;

fn manifest_with_output(output_sheet: &str, output_cell: &str) -> BindingManifest {
    BindingManifest::new().with_output(OutputBinding::new(
        "result",
        BindingTarget::cell(output_sheet, output_cell).expect("target"),
        BindingType::Any,
    ))
}

fn macro_xlsx(
    project_bytes: &[u8],
    configure: impl FnOnce(&mut WorkbookFixtureBuilder),
) -> Vec<u8> {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsm, NamespaceFlavor::Transitional);
    builder.set_vba_project(project_bytes.to_vec());
    configure(&mut builder);
    builder.build().expect("fixture xlsm")
}

fn basic_macro_project() -> Vec<u8> {
    VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Attribute VB_Name = \"Module1\"\r\n",
                "Option Explicit\r\n",
                "Public Function Main() As String\r\n",
                "    Sheet1.Range(\"A1\").Value = 10\r\n",
                "    Sheet1.Range(\"A2\").Formula = \"=A1*3\"\r\n",
                "    Sheet1.Range(\"B1\").Value = Application.WorksheetFunction.Sum(Sheet1.Range(\"A1:A2\").Value)\r\n",
                "    Main = CStr(Sheet1.Range(\"A2\").Value) & \"|\" & CStr(Application.Evaluate(\"A1+5\")) & \"|\" & CStr(Sheet1.Range(\"B1\").Value)\r\n",
                "End Function\r\n",
            ),
        ))
        .build()
        .expect("fixture project")
}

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

#[test]
fn snapshot_json_roundtrip_paused_resume_parity() {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Attribute VB_Name = \"Module1\"\r\n",
                "Public Function AskTwice() As String\r\n",
                "    Dim a As String, b As String\r\n",
                "    a = InputBox(\"First?\")\r\n",
                "    b = InputBox(\"Second?\")\r\n",
                "    Sheet1.Range(\"A1\").Value = a & \":\" & b\r\n",
                "    AskTwice = a & \":\" & b\r\n",
                "End Function\r\n",
            ),
        ))
        .build()
        .expect("project");
    let workbook_bytes = macro_xlsx(&project_bytes, |_| {});
    let build_runtime = |prefills: bool| {
        let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
        let mut options = RuntimeOptions::default();
        if prefills {
            options = options
                .with_prefilled_input("req-1", InputValue::Text("one".to_string()))
                .with_prefilled_input("req-2", InputValue::Text("two".to_string()));
        }
        let mut runtime =
            Runtime::from_document(imported.document().clone(), BindingManifest::new(), options)
                .expect("runtime");
        let host = DeferAllHost::default();
        runtime
            .attach_vba(&project_bytes, VbaAttachOptions::default().with_host(host))
            .expect("attach");
        runtime
    };

    // Reference prefilled run.
    let mut reference = build_runtime(true);
    let outcome = reference.run_macro("AskTwice", &[]).expect("prefilled");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Text("one:two".to_string()))
    );
    let reference_steps = reference.vba_report().expect("report").steps;

    // Paused run -> snapshot JSON after first suspension.
    let mut paused = build_runtime(false);
    let outcome = paused.run_macro("AskTwice", &[]).expect("start");
    assert_eq!(outcome.state, SessionState::InputRequired);
    let first_id = outcome.pending_inputs[0].id.clone();
    let snapshot_json = paused.vba_snapshot_json().expect("snapshot json");
    assert!(snapshot_json.contains("teburu.vba.session-snapshot.v1"));
    assert!(snapshot_json.contains("\"journal\""));

    // Restore into a fresh runtime with the same base document/project/options.
    let mut restored = build_runtime(false);
    let outcome = restored
        .restore_vba_snapshot_json(&snapshot_json)
        .expect("restore snapshot");
    assert_eq!(outcome.state, SessionState::InputRequired);
    assert_eq!(outcome.pending_inputs.len(), 1);
    assert_eq!(outcome.pending_inputs[0].id.as_str(), first_id.as_str());
    assert_eq!(
        outcome.pending_inputs[0].spec.kind,
        paused.pending_inputs()[0].spec.kind
    );

    // Resume both identically; restored snapshot parity.
    let original_outcome = paused
        .provide_inputs([teburu::teburu_runtime::InputResponse::new(
            first_id.clone(),
            InputValue::Text("one".to_string()),
        )])
        .expect("resume original 1");
    let restored_outcome = restored
        .provide_inputs([teburu::teburu_runtime::InputResponse::new(
            first_id,
            InputValue::Text("one".to_string()),
        )])
        .expect("resume restored 1");
    assert_eq!(original_outcome.state, SessionState::InputRequired);
    assert_eq!(restored_outcome.state, SessionState::InputRequired);
    let second_original = original_outcome.pending_inputs[0].id.clone();
    let second_restored = restored_outcome.pending_inputs[0].id.clone();
    assert_eq!(second_original, second_restored);
    let original_outcome = paused
        .provide_inputs([teburu::teburu_runtime::InputResponse::new(
            second_original,
            InputValue::Text("two".to_string()),
        )])
        .expect("resume original 2");
    let restored_outcome = restored
        .provide_inputs([teburu::teburu_runtime::InputResponse::new(
            second_restored,
            InputValue::Text("two".to_string()),
        )])
        .expect("resume restored 2");
    assert_eq!(original_outcome.state, SessionState::Completed);
    assert_eq!(restored_outcome.state, SessionState::Completed);
    assert_eq!(
        original_outcome.outputs.get("result"),
        Some(&OutputValue::Text("one:two".to_string()))
    );
    assert_eq!(
        restored_outcome.outputs.get("result"),
        original_outcome.outputs.get("result")
    );
    assert_eq!(
        restored.vba_report().expect("restored report").steps,
        paused.vba_report().expect("paused report").steps
    );
    assert_eq!(
        paused.vba_report().expect("paused report").steps,
        reference_steps
    );
    assert_eq!(
        restored
            .base_document()
            .workbook()
            .sheet_by_name("Sheet1")
            .and_then(|s| s.cell(teburu::teburu_core::CellAddr::parse_a1("A1").unwrap()))
            .and_then(|c| c.value().cloned()),
        Some(CellValue::Text("one:two".to_string()))
    );
}

#[test]
fn object_bridge_reads_names_tables_sheets_and_fails_closed_unrepresentable() {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Attribute VB_Name = \"Module1\"\r\n",
                "Public Function Inspect() As String\r\n",
                "    Inspect = ThisWorkbook.Name & \"|\" & Sheet1.Name & \"|\" & Sheet1.Range(\"A1\").Value & \"|\" & ThisWorkbook.Names(\"Rate\").RefersTo & \"|\" & Sheet1.ListObjects(1).Name & \"|\" & CStr(ThisWorkbook.Worksheets.Count)\r\n",
                "End Function\r\n",
                "Public Sub FormatFail()\r\n",
                "    Sheet1.Range(\"A1\").Interior.Color = RGB(1, 2, 3)\r\n",
                "End Sub\r\n",
                "Public Sub StructuralFail()\r\n",
                "    ThisWorkbook.Worksheets.Add\r\n",
                "End Sub\r\n",
            ),
        ))
        .build()
        .expect("project");
    let workbook_bytes = macro_xlsx(&project_bytes, |builder| {
        builder
            .sheet_mut(0)
            .expect("sheet")
            .set_value("A1", CellValue::Number(5.0))
            .expect("cell");
        builder.sheet_mut(0).expect("sheet").add_table(
            teburu::teburu_ooxml::fixtures::TableFixture::new(1, "Sales", "A1:B2")
                .with_column(teburu::teburu_ooxml::fixtures::TableColumnFixture::new(
                    1, "Item",
                ))
                .with_column(teburu::teburu_ooxml::fixtures::TableColumnFixture::new(
                    2, "Amount",
                )),
        );
        builder.add_defined_name(
            teburu::teburu_ooxml::fixtures::DefinedNameFixture::workbook("Rate", "=Sheet1!$A$1"),
        );
    });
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
    let outcome = runtime.run_macro("Inspect", &[]).expect("inspect");
    assert_eq!(outcome.state, SessionState::Completed);
    let result = runtime.vba_result();
    let VbaValue::String(text) = result.expect("result") else {
        panic!("expected string result");
    };
    assert_eq!(text, "Book1|Sheet1|5|=Sheet1!$A$1|Sales|1");

    let outcome = runtime.run_macro("FormatFail", &[]).expect("format fail");
    assert_eq!(outcome.state, SessionState::Failed);
    let report = runtime.vba_report().expect("report");
    let error = report.error.expect("error");
    assert_eq!(error.code(), "vba.object.unrepresentable");

    let outcome = runtime
        .run_macro("StructuralFail", &[])
        .expect("structural fail");
    assert_eq!(outcome.state, SessionState::Failed);
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|d| d.code.starts_with("vba."))
    );
}

#[test]
fn workspace_range_cells_areas_and_worksheet_function_evaluate_bridge() {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Attribute VB_Name = \"Module1\"\r\n",
                "Public Function Matrix() As String\r\n",
                "    Dim data(1 To 2, 1 To 2) As Variant\r\n",
                "    data(1, 1) = 1: data(1, 2) = 2\r\n",
                "    data(2, 1) = 3: data(2, 2) = 4\r\n",
                "    Sheet1.Range(\"C1:D2\").Value = data\r\n",
                "    Dim out As Variant\r\n",
                "    out = Sheet1.Range(\"C1:D2\").Value\r\n",
                "    Matrix = CStr(out(1, 1)) & \",\" & CStr(out(2, 2)) & \"|\" & CStr(Sheet1.Range(\"C1\").Offset(1, 1).Value) & \"|\" & CStr(Sheet1.Range(\"C1\").Resize(2, 2).Count) & \"|\" & CStr(Sheet1.Range(\"C1\").End(-4121).Value)\r\n",
                "End Function\r\n",
                "Public Function CalcBridge() As String\r\n",
                "    CalcBridge = CStr(Application.WorksheetFunction.Sum(1, 2, 3)) & \"|\" & CStr(Application.Evaluate(\"2*4\"))\r\n",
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
    let outcome = runtime.run_macro("Matrix", &[]).expect("matrix");
    assert_eq!(
        outcome.state,
        SessionState::Completed,
        "report={:?}",
        runtime.vba_report()
    );
    assert_eq!(
        runtime.vba_result(),
        Some(VbaValue::String("1,4|4|4|3".to_string()))
    );
    let outcome = runtime.run_macro("CalcBridge", &[]).expect("calc bridge");
    assert_eq!(
        outcome.state,
        SessionState::Completed,
        "report={:?}",
        runtime.vba_report()
    );
    assert_eq!(
        runtime.vba_result(),
        Some(VbaValue::String("6|8".to_string()))
    );
}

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

// ---------------------------------------------------------------------------
// Extended runtime/facade integration matrix
// ---------------------------------------------------------------------------

fn attach_default(runtime: &mut Runtime, project_bytes: &[u8]) {
    runtime
        .attach_vba(project_bytes, VbaAttachOptions::default())
        .expect("attach vba");
}

fn macro_project(module_source: &str) -> Vec<u8> {
    VbaProjectBuilder::new()
        .with_module(FixtureModule::standard("Module1", module_source))
        .build()
        .expect("project")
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

#[test]
fn macro_formula_error_recalc_validation_error_analysis_and_explain() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Function WriteErrors() As String\r\n",
        "    Sheet1.Range(\"A1\").Value = 0\r\n",
        "    Sheet1.Range(\"A2\").Formula = \"=1/A1\"\r\n",
        "    Sheet1.Range(\"A3\").Formula = \"=A2+1\"\r\n",
        "    Sheet1.Range(\"B1\").Value = CVErr(2007)\r\n",
        "    WriteErrors = \"done\"\r\n",
        "End Function\r\n",
    ));
    let workbook_bytes = macro_xlsx(&project_bytes, |_| {});
    let manifest = BindingManifest::new()
        .with_output(OutputBinding::new(
            "ratio",
            BindingTarget::cell("Sheet1", "A2").expect("target"),
            BindingType::Any,
        ))
        .with_output(OutputBinding::new(
            "error_cell",
            BindingTarget::cell("Sheet1", "B1").expect("target"),
            BindingType::Any,
        ));
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        manifest,
        RuntimeOptions::default(),
    )
    .expect("runtime");
    attach_default(&mut runtime, &project_bytes);
    let outcome = runtime.run_macro("WriteErrors", &[]).expect("write errors");
    assert_eq!(outcome.state, SessionState::Completed);
    runtime.recalculate().expect("recalc");
    assert_eq!(
        runtime.read_output("ratio").expect("ratio"),
        OutputValue::Error(teburu::teburu_core::ExcelError::Div0)
    );
    assert_eq!(
        runtime.read_output("error_cell").expect("error cell"),
        OutputValue::Error(teburu::teburu_core::ExcelError::Div0)
    );
    let report = runtime.validate().expect("validate");
    assert!(!report.ok);
    assert!(report.error_analysis.is_some());
    let analysis = runtime.error_analysis().expect("analysis");
    assert!(
        analysis
            .error_cells
            .iter()
            .any(|c| c.error == teburu::teburu_core::ExcelError::Div0)
    );
    assert!(
        analysis
            .output_errors
            .iter()
            .any(|o| o.output == "ratio" && o.excel_error.is_some())
    );
    let explanation = runtime.explain_output("ratio").expect("explain output");
    assert!(explanation.root_causes.iter().any(
        |root| root.location.cell == teburu::teburu_core::CellAddr::parse_a1("A2").expect("A2")
    ));
    let explanation_json = runtime
        .explain_output_json("ratio")
        .expect("explain json")
        .expect("some");
    assert!(explanation_json.contains("teburu.runtime.error-explanation.v1"));
    let validation_json = runtime.validate_json().expect("validation json");
    assert!(validation_json.contains("teburu.runtime.validation.v1"));
    assert!(
        runtime
            .error_analysis_json()
            .expect("analysis json")
            .is_some()
    );
    let session_json = runtime.export_session_json().expect("session json");
    assert!(session_json.contains("teburu.runtime.session-export.v1"));
    let snap_json = runtime.snapshot_json().expect("snapshot json");
    assert!(snap_json.contains("teburu.runtime.session-snapshot.v1"));
    let summary_json = runtime.summary_json().expect("summary json");
    assert!(summary_json.contains("teburu.runtime.session-summary.v1"));
    assert!(
        runtime
            .manifest_json()
            .expect("manifest")
            .contains("teburu.runtime.manifest.v1")
    );
}

#[test]
fn macro_matrix_writes_clears_emit_and_reimport_equivalence() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Function FillAndClear() As String\r\n",
        "    Dim data(1 To 2, 1 To 2) As Variant\r\n",
        "    data(1, 1) = 10: data(1, 2) = 20\r\n",
        "    data(2, 1) = 30: data(2, 2) = 40\r\n",
        "    Sheet1.Range(\"A1:B2\").Value = data\r\n",
        "    Sheet1.Range(\"C1\").Formula = \"=SUM(A1:B2)\"\r\n",
        "    Sheet1.Range(\"D1\").Value = \"gone\"\r\n",
        "    Sheet1.Range(\"D1\").ClearContents\r\n",
        "    FillAndClear = CStr(Sheet1.Range(\"C1\").Value) & \"|\" & CStr(Sheet1.Range(\"B2\").Value)\r\n",
        "End Function\r\n",
    ));
    let workbook_bytes = macro_xlsx(&project_bytes, |builder| {
        builder
            .sheet_mut(0)
            .expect("sheet")
            .set_value("D1", CellValue::Text("initial".to_string()))
            .expect("cell");
    });
    let manifest = BindingManifest::new().with_output(OutputBinding::new(
        "grid",
        BindingTarget::range("Sheet1", "A1:B2").expect("target"),
        BindingType::matrix(BindingType::Any),
    ));
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        manifest,
        RuntimeOptions::default(),
    )
    .expect("runtime");
    attach_default(&mut runtime, &project_bytes);
    let outcome = runtime.run_macro("FillAndClear", &[]).expect("run");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Text("100|40".to_string()))
    );
    runtime.recalculate().expect("recalc");
    let grid = runtime.read_output("grid").expect("grid");
    let OutputValue::Matrix(matrix) = grid else {
        panic!("expected matrix");
    };
    assert_eq!(matrix.rows(), 2);
    assert_eq!(matrix.cols(), 2);
    assert_eq!(matrix.get(0, 0), Some(&OutputValue::Number(10.0)));
    assert_eq!(matrix.get(1, 1), Some(&OutputValue::Number(40.0)));
    let document = runtime.base_document().clone();
    let sheet = document.workbook().sheet_by_name("Sheet1").expect("sheet");
    assert!(
        sheet
            .cell(teburu::teburu_core::CellAddr::parse_a1("D1").unwrap())
            .is_none()
    );
    let emitted = emit_document_default(&document).expect("emit");
    let reimported = ImportedWorkbook::from_bytes(&emitted.bytes).expect("reimport");
    assert_eq!(
        reimported.vba_project_bytes(),
        Some(project_bytes.as_slice())
    );
    let sheet = reimported
        .workbook()
        .sheet_by_name("Sheet1")
        .expect("sheet");
    assert_eq!(
        sheet
            .cell(teburu::teburu_core::CellAddr::parse_a1("C1").unwrap())
            .and_then(|c| c.formula().map(|f| f.raw_text().to_string())),
        Some("SUM(A1:B2)".to_string())
    );
    assert_eq!(
        sheet
            .cell(teburu::teburu_core::CellAddr::parse_a1("B2").unwrap())
            .and_then(|c| c.value().cloned()),
        Some(CellValue::Number(40.0))
    );
}

#[test]
fn macro_reads_runtime_input_overlays_and_writes_updates_manifest_outputs() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Function Mirror() As String\r\n",
        "    Mirror = CStr(Sheet1.Range(\"A1\").Value) & \"|\" & CStr(Sheet1.Range(\"A2\").Value)\r\n",
        "    Sheet1.Range(\"B1\").Value = Sheet1.Range(\"A1\").Value * 10\r\n",
        "End Function\r\n",
    ));
    let workbook_bytes = macro_xlsx(&project_bytes, |builder| {
        builder
            .sheet_mut(0)
            .expect("sheet")
            .set_value("A1", CellValue::Number(1.0))
            .expect("cell");
        builder
            .sheet_mut(0)
            .expect("sheet")
            .set_formula("A2", "=A1*2")
            .expect("formula");
    });
    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "seed",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "doubled",
            BindingTarget::cell("Sheet1", "A2").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "mirrored",
            BindingTarget::cell("Sheet1", "B1").expect("target"),
            BindingType::Number,
        ));
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        manifest,
        RuntimeOptions::default(),
    )
    .expect("runtime");
    attach_default(&mut runtime, &project_bytes);
    runtime
        .set_input("seed", InputValue::Number(7.0))
        .expect("seed");
    runtime.recalculate().expect("recalc before macro");
    assert_eq!(
        runtime.read_output("doubled").expect("doubled"),
        OutputValue::Number(14.0)
    );
    let outcome = runtime.run_macro("Mirror", &[]).expect("mirror");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Text("7|14".to_string()))
    );
    runtime.recalculate().expect("recalc after macro");
    assert_eq!(
        runtime.read_output("mirrored").expect("mirrored"),
        OutputValue::Number(70.0)
    );
    assert_eq!(
        runtime.read_output("doubled").expect("doubled"),
        OutputValue::Number(14.0)
    );
}

#[test]
fn capability_prefill_parity_for_environment_and_http() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Function Net() As String\r\n",
        "    Net = Environ(\"MODE\") & \":\" & WebService(\"https://example.com/data\")\r\n",
        "End Function\r\n",
    ));
    let workbook_bytes = macro_xlsx(&project_bytes, |_| {});
    let imports = || ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let options = RuntimeOptions::default()
        .with_prefilled_capability(
            "req-1",
            CapabilityResult::EnvironmentLookup {
                value: Some("prod".to_string()),
            },
        )
        .with_prefilled_capability(
            "req-2",
            CapabilityResult::Http(teburu::teburu_runtime::HttpResponse::new(
                200,
                b"pong".to_vec(),
            )),
        );
    let mut prefilled = Runtime::from_document(
        imports().document().clone(),
        BindingManifest::new(),
        options,
    )
    .expect("runtime");
    attach_default(&mut prefilled, &project_bytes);
    let pre_outcome = prefilled.run_macro("Net", &[]).expect("prefilled");
    assert_eq!(pre_outcome.state, SessionState::Completed);
    assert_eq!(
        pre_outcome.outputs.get("result"),
        Some(&OutputValue::Text("prod:pong".to_string()))
    );

    let mut paused = Runtime::from_document(
        imports().document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default(),
    )
    .expect("runtime");
    attach_default(&mut paused, &project_bytes);
    let outcome = paused.run_macro("Net", &[]).expect("start");
    let env_id = outcome.pending_capabilities[0].id.clone();
    let outcome = paused
        .provide_capability_results([(
            env_id,
            CapabilityResult::EnvironmentLookup {
                value: Some("prod".to_string()),
            },
        )])
        .expect("env");
    let http_id = outcome.pending_capabilities[0].id.clone();
    let outcome = paused
        .provide_capability_results([(
            http_id,
            CapabilityResult::Http(teburu::teburu_runtime::HttpResponse::new(
                200,
                b"pong".to_vec(),
            )),
        )])
        .expect("http");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("result"),
        pre_outcome.outputs.get("result")
    );
    assert_eq!(
        paused.vba_report().expect("paused report").steps,
        prefilled.vba_report().expect("prefilled report").steps
    );
    // Prefill by spec/origin? Capability requests use request ids; unknown
    // response ids are rejected atomically.
    let mut runtime = Runtime::from_document(
        imports().document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default(),
    )
    .expect("runtime");
    attach_default(&mut runtime, &project_bytes);
    let outcome = runtime.run_macro("Net", &[]).expect("start2");
    let id = outcome.pending_capabilities[0].id.clone();
    let error = runtime
        .provide_capability_results([(
            teburu::teburu_runtime::RequestId::new("bad-id"),
            CapabilityResult::EnvironmentLookup { value: None },
        )])
        .expect_err("unknown request rejected");
    assert!(matches!(
        error,
        teburu::teburu_runtime::RuntimeError::UnknownRequest { .. }
    ));
    assert_eq!(runtime.session_state(), SessionState::CapabilityRequired);
    assert_eq!(runtime.pending_capabilities()[0].id, id);
}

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

#[test]
fn runtime_from_restored_bundle_attaches_vba_and_emits_equivalently() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Function Stamp() As String\r\n",
        "    Sheet1.Range(\"A1\").Value = \"stamped\"\r\n",
        "    Stamp = \"stamped\"\r\n",
        "End Function\r\n",
    ));
    let workbook_bytes = macro_xlsx(&project_bytes, |_| {});
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let bundle_json = teburu::bundle::export_bundle_json(imported.document()).expect("bundle json");
    let restored = teburu::bundle::import_bundle_json(&bundle_json).expect("restore bundle");
    let mut runtime =
        Runtime::from_bundle(&restored, BindingManifest::new(), RuntimeOptions::default())
            .expect("runtime from bundle");
    assert_eq!(
        runtime.base_document().package().vba_project_bytes(),
        Some(project_bytes.as_slice())
    );
    attach_default(&mut runtime, &project_bytes);
    let outcome = runtime.run_macro("Stamp", &[]).expect("stamp");
    assert_eq!(outcome.state, SessionState::Completed);
    let emitted = emit_document_default(runtime.base_document()).expect("emit");
    let reimported = ImportedWorkbook::from_bytes(&emitted.bytes).expect("reimport");
    assert_eq!(
        reimported.vba_project_bytes(),
        Some(project_bytes.as_slice())
    );
    assert_eq!(
        reimported
            .workbook()
            .sheet_by_name("Sheet1")
            .and_then(|s| s.cell(teburu::teburu_core::CellAddr::parse_a1("A1").unwrap()))
            .and_then(|c| c.value().cloned()),
        Some(CellValue::Text("stamped".to_string()))
    );
}

#[test]
fn message_bounds_and_multiple_sequential_messages_preserve_order() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Function ManyMessages() As String\r\n",
        "    Dim a As Long, b As Long\r\n",
        "    a = MsgBox(\"first\")\r\n",
        "    b = MsgBox(\"second\")\r\n",
        "    ManyMessages = CStr(a) & \":\" & CStr(b)\r\n",
        "End Function\r\n",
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
    let outcome = runtime.run_macro("ManyMessages", &[]).expect("start");
    assert_eq!(outcome.messages.len(), 1);
    assert_eq!(outcome.messages[0].text, "first");
    let id = outcome.pending_inputs[0].id.clone();
    let outcome = runtime
        .provide_inputs([teburu::teburu_runtime::InputResponse::new(
            id,
            InputValue::Integer(1),
        )])
        .expect("first msg");
    assert_eq!(outcome.state, SessionState::InputRequired);
    assert_eq!(outcome.messages.len(), 2);
    assert_eq!(outcome.messages[0].text, "first");
    assert_eq!(outcome.messages[1].text, "second");
    let id = outcome.pending_inputs[0].id.clone();
    let outcome = runtime
        .provide_inputs([teburu::teburu_runtime::InputResponse::new(
            id,
            InputValue::Text("ok".to_string()),
        )])
        .expect("second msg");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Text("1:1".to_string()))
    );
    assert_eq!(outcome.messages.len(), 2);

    // Message limit exceeded returns typed runtime error and fails session.
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let mut limited = Runtime::from_document(
        imported.document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default().with_max_messages(1),
    )
    .expect("runtime");
    attach_default(&mut limited, &project_bytes);
    let outcome = limited
        .run_macro("ManyMessages", &[])
        .expect("start limited");
    let id = outcome.pending_inputs[0].id.clone();
    let error = limited
        .provide_inputs([teburu::teburu_runtime::InputResponse::new(
            id,
            InputValue::Integer(1),
        )])
        .expect_err("message limit exceeded");
    assert!(matches!(
        error,
        teburu::teburu_runtime::RuntimeError::MessageLimitExceeded { maximum: 1 }
    ));
    assert_eq!(limited.session_state(), SessionState::Failed);
}

#[test]
fn multiple_sheets_active_sheet_and_sheet_metadata_bridge() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Function Sheets() As String\r\n",
        "    Dim ws As Worksheet\r\n",
        "    Set ws = ThisWorkbook.Worksheets(\"Sheet2\")\r\n",
        "    ws.Range(\"A1\").Value = 99\r\n",
        "    ws.Activate\r\n",
        "    Dim name As String\r\n",
        "    name = ActiveSheet.Name\r\n",
        "    Sheet1.Range(\"A1\").Value = name\r\n",
        "    Sheets = CStr(ThisWorkbook.Worksheets.Count) & \"|\" & name & \"|\" & CStr(ws.Range(\"A1\").Value)\r\n",
        "End Function\r\n",
    ));
    let workbook_bytes = macro_xlsx(&project_bytes, |builder| {
        builder.add_worksheet("Sheet2");
    });
    let manifest = BindingManifest::new()
        .with_output(OutputBinding::new(
            "sheet2_value",
            BindingTarget::cell("Sheet2", "A1").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "active_name",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Text,
        ));
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        manifest,
        RuntimeOptions::default(),
    )
    .expect("runtime");
    attach_default(&mut runtime, &project_bytes);
    let outcome = runtime.run_macro("Sheets", &[]).expect("run");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Text("2|Sheet2|99".to_string()))
    );
    runtime.recalculate().expect("recalc");
    assert_eq!(
        runtime.read_output("sheet2_value").expect("sheet2"),
        OutputValue::Number(99.0)
    );
    assert_eq!(
        runtime.read_output("active_name").expect("active"),
        OutputValue::Text("Sheet2".to_string())
    );
}

#[test]
fn unsupported_v3_metadata_and_worksheet_function_errors_are_typed() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Sub NumberFormatFail()\r\n",
        "    Sheet1.Range(\"A1\").NumberFormat = \"0.00\"\r\n",
        "End Sub\r\n",
        "Public Sub ValidationFail()\r\n",
        "    Sheet1.Range(\"A1\").Validation.Type = 1\r\n",
        "End Sub\r\n",
        "Public Sub CommentFail()\r\n",
        "    Sheet1.Range(\"A1\").AddComment \"note\"\r\n",
        "End Sub\r\n",
        "Public Sub SheetVisibilityFail()\r\n",
        "    Sheet1.Visible = 0\r\n",
        "End Sub\r\n",
        "Public Function BadFunction() As Variant\r\n",
        "    BadFunction = Application.WorksheetFunction.NoSuchFunction(1)\r\n",
        "End Function\r\n",
        "Public Function BadName() As Variant\r\n",
        "    BadName = Application.WorksheetFunction.Sum(1, 2)\r\n",
        "End Function\r\n",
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
    for macro_name in [
        "NumberFormatFail",
        "ValidationFail",
        "CommentFail",
        "SheetVisibilityFail",
    ] {
        let outcome = runtime.run_macro(macro_name, &[]).expect(macro_name);
        assert_eq!(
            outcome.state,
            SessionState::Failed,
            "{macro_name}: {:?}",
            runtime.vba_report()
        );
        let error = runtime.vba_report().expect("report").error.expect("error");
        assert_eq!(error.code(), "vba.object.unrepresentable", "{macro_name}");
    }
    let outcome = runtime.run_macro("BadFunction", &[]).expect("bad fn");
    assert_eq!(outcome.state, SessionState::Failed);
    let error = runtime.vba_report().expect("report").error.expect("error");
    assert_eq!(error.code(), "vba.object.worksheet_function_unavailable");
    let outcome = runtime.run_macro("BadName", &[]).expect("sum");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(runtime.vba_result(), Some(VbaValue::Double(3.0)));
}

#[test]
fn call_depth_fuel_and_capability_timeout_failures_are_deterministic() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Function Recurse(ByVal n As Long) As Long\r\n",
        "    Recurse = Recurse(n + 1) + 1\r\n",
        "End Function\r\n",
        "Public Function Fetch() As String\r\n",
        "    Fetch = WebService(\"https://example.com\")\r\n",
        "End Function\r\n",
        "Public Sub ClearFail()\r\n",
        "    Sheet1.Range(\"A1\").Clear\r\n",
        "End Sub\r\n",
    ));
    let workbook_bytes = macro_xlsx(&project_bytes, |_| {});
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default(),
    )
    .expect("runtime");
    let limits = ExecutionLimits {
        max_call_depth: 5,
        ..ExecutionLimits::default()
    };
    runtime
        .attach_vba(
            &project_bytes,
            VbaAttachOptions::default().with_execution_limits(limits),
        )
        .expect("attach");
    let outcome = runtime
        .run_macro("Recurse", &[VbaValue::Long(1)])
        .expect("recurse");
    assert_eq!(outcome.state, SessionState::Failed);
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|d| d.code == "vba.runtime.call_depth_exceeded")
    );
    let outcome = runtime.run_macro("Fetch", &[]).expect("fetch");
    let id = outcome.pending_capabilities[0].id.clone();
    let outcome = runtime
        .provide_capability_results([(
            id,
            CapabilityResult::Timeout {
                message: "slow".to_string(),
            },
        )])
        .expect("timeout result");
    assert_eq!(outcome.state, SessionState::Failed);
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|d| d.code == "vba.network.timeout" || d.code == "vba.capability.timeout")
    );
    let outcome = runtime.run_macro("ClearFail", &[]).expect("clear fail");
    assert_eq!(outcome.state, SessionState::Failed);
    let error = runtime.vba_report().expect("report").error.expect("error");
    assert_eq!(error.code(), "vba.object.unrepresentable");
}

#[test]
fn signed_workbook_macro_edit_guardrail_fails_closed_without_mutation() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Function Edit() As String\r\n",
        "    Sheet1.Range(\"A1\").Value = 42\r\n",
        "    Edit = \"edited\"\r\n",
        "End Function\r\n",
    ));
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsm, NamespaceFlavor::Transitional);
    builder.set_vba_project(project_bytes.clone());
    builder.enable_signature_marker();
    builder
        .sheet_mut(0)
        .expect("sheet")
        .set_value("A1", CellValue::Number(1.0))
        .expect("cell");
    let workbook_bytes = builder.build().expect("signed xlsm");
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    assert!(imported.fidelity().blocks_edits());
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default(),
    )
    .expect("runtime");
    runtime
        .attach_vba(&project_bytes, VbaAttachOptions::default())
        .expect("attach");
    let outcome = runtime.run_macro("Edit", &[]).expect("run");
    assert_eq!(outcome.state, SessionState::Failed);
    assert_eq!(
        runtime
            .base_document()
            .workbook()
            .sheet_by_name("Sheet1")
            .and_then(|s| s.cell(teburu::teburu_core::CellAddr::parse_a1("A1").unwrap()))
            .and_then(|c| c.value().cloned()),
        Some(CellValue::Number(1.0))
    );
    assert_eq!(
        runtime
            .base_document()
            .workbook()
            .sheet_by_name("Sheet1")
            .and_then(|s| s.cell(teburu::teburu_core::CellAddr::parse_a1("A1").unwrap()))
            .and_then(|c| c.formula()),
        None
    );
    // Remove signature marker? not relevant; original validated package preserved.
    let bytes = emit_document_default(runtime.base_document()).expect("emit pristine");
    assert_eq!(bytes.bytes, workbook_bytes);
    // Attach error paths remain typed.
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let mut runtime2 = Runtime::from_document(
        imported.document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default(),
    )
    .expect("runtime");
    let error = runtime2.run_macro("Edit", &[]).expect_err("not attached");
    assert!(matches!(
        error,
        teburu::teburu_runtime::RuntimeError::InvalidState { .. }
    ));
    runtime2
        .attach_vba(&project_bytes, VbaAttachOptions::default())
        .expect("attach");
    let error = runtime2
        .attach_vba(&project_bytes, VbaAttachOptions::default())
        .expect_err("duplicate attach");
    assert!(matches!(error, teburu::FacadeError::Runtime(_)));
}

#[test]
fn malformed_designer_stream_attach_error_is_typed_facade_error() {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(
            FixtureModule::form(
                "BadForm",
                "Attribute VB_Name = \"BadForm\"\r\nPrivate Sub UserForm_Initialize()\r\nEnd Sub\r\n",
            )
            .with_designer("VERSION 5.00\r\nBegin {GUID} BadForm\r\n   Begin {GUID} TextBox\r\n"),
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
    let error = runtime
        .attach_vba(&project_bytes, VbaAttachOptions::default())
        .expect_err("malformed designer");
    assert!(matches!(error, teburu::FacadeError::VbaRuntime(_)));
    assert!(!runtime.has_vba());
    assert!(runtime.run_macro("X", &[]).is_err());
}

#[test]
fn runtime_snapshot_and_export_json_remain_consistent_with_vba_attached() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Function Ping() As Long\r\n",
        "    Ping = 1\r\n",
        "End Function\r\n",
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
    runtime.run_macro("Ping", &[]).expect("ping");
    assert!(runtime.vba_report_json().expect("report json").is_some());
    let snapshot = runtime.snapshot();
    let restored = runtime.snapshot_json().expect("snapshot json");
    assert!(restored.contains("teburu.runtime.session-snapshot.v1"));
    runtime.restore(snapshot).expect("restore");
    assert_eq!(
        runtime.vba_session_state(),
        Some(teburu::teburu_vba::SessionState::Cancelled)
    );
    runtime.run_macro("Ping", &[]).expect("ping after restore");
    assert!(runtime.pending_forms().is_empty());
    assert_eq!(runtime.vba_result(), Some(VbaValue::Long(1)));
}
