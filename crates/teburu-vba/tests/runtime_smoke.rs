//! Integration tests for the resumable runtime slice.

use std::collections::BTreeMap;

use teburu_vba::{
    CapabilityResult, ExecutionEvent, FixtureModule, FixtureProtection, FormResponse,
    InteractionReply, Interpreter, MockResponse, MockTransport, NetworkPolicy, PendingInteraction,
    PendingInteractionKind, Program, SandboxHost, Value, VbaProjectBuilder, VbaSession,
    WorkbookEvent,
};

fn program(source: &str) -> Program {
    Program::from_source(source).expect("program parses")
}

fn sandbox_session(source: &str, host: SandboxHost) -> VbaSession {
    let mut interpreter = Interpreter::with_host(
        program(source),
        teburu_vba::ExecutionLimits::default(),
        Box::new(host),
    );
    interpreter.enable_object_model();
    interpreter.enable_default_object_factories();
    VbaSession::new(interpreter)
}

fn completed_value(outcome: teburu_vba::SessionOutcome) -> Value {
    match outcome {
        teburu_vba::SessionOutcome::Completed(report) => report.result.expect("result"),
        other => panic!("expected completion, got {other:?}"),
    }
}

#[test]
fn inputbox_suspends_and_resumes_with_parity() {
    let source = concat!(
        "Function Ask() As String\n",
        "    Dim a As String\n",
        "    a = InputBox(\"First?\")\n",
        "    Ask = a & \":\" & InputBox(\"Second?\")\n",
        "End Function\n",
    );
    // Pre-filled execution: host answers immediately.
    let host = SandboxHost::new()
        .with_default_vfs()
        .with_input("one")
        .with_input("two");
    let mut prefilled = sandbox_session(source, host);
    let value = completed_value(prefilled.start("Ask", &[]));
    assert_eq!(value, Value::String("one:two".to_string()));
    assert_eq!(prefilled.report().steps, prefilled.report().steps);

    // Paused/resumed execution with defer_inputs.
    let mut host = SandboxHost::new();
    host.defer_inputs = true;
    let mut session = sandbox_session(source, host);
    let outcome = session.start("Ask", &[]);
    let (id1, prompt1) = match &outcome {
        teburu_vba::SessionOutcome::InputRequired { pending, .. } => {
            assert_eq!(pending.kind_name(), "input");
            let PendingInteractionKind::Input(request) = &pending.kind else {
                panic!("expected input pending");
            };
            (pending.id.clone(), request.prompt.clone())
        }
        other => panic!("expected suspension, got {other:?}"),
    };
    assert_eq!(prompt1, "First?");
    let report_suspended = session.report().clone();
    assert_eq!(
        report_suspended.state,
        teburu_vba::SessionState::InputRequired
    );
    assert!(report_suspended.steps > 0);

    let outcome = session.provide_input(&id1, "one").expect("resume 1");
    let id2 = match &outcome {
        teburu_vba::SessionOutcome::InputRequired { pending, .. } => {
            let PendingInteractionKind::Input(request) = &pending.kind else {
                panic!("expected input pending");
            };
            assert_eq!(request.prompt, "Second?");
            pending.id.clone()
        }
        other => panic!("expected second suspension, got {other:?}"),
    };
    // Stale/mismatched replies are rejected atomically.
    let stale = session.provide_input("req-999", "x");
    assert_eq!(
        stale.expect_err("stale id").code(),
        "vba.session.mismatched_id"
    );
    let wrong_kind = session.provide_message(&id2, 1);
    assert_eq!(
        wrong_kind.expect_err("wrong kind").code(),
        "vba.session.mismatched_reply"
    );
    assert_eq!(session.state(), teburu_vba::SessionState::InputRequired);
    assert!(session.pending().is_some());

    let outcome = session.provide_input(&id2, "two").expect("resume 2");
    let report = match outcome {
        teburu_vba::SessionOutcome::Completed(report) => report,
        other => panic!("expected completion, got {other:?}"),
    };
    assert_eq!(report.result, Some(Value::String("one:two".to_string())));
    assert_eq!(prefilled.report().steps, report.steps, "fuel parity");
    assert_eq!(session.journal_len(), 2);
    assert_eq!(report.resumes, 2);

    // Prompt events are recorded in order.
    let prompts: Vec<&ExecutionEvent> = report
        .events
        .iter()
        .filter(|event| matches!(event, ExecutionEvent::Prompt { .. }))
        .collect();
    assert_eq!(prompts.len(), 2);
}

#[test]
fn msgbox_message_output_and_button_request() {
    let source = concat!(
        "Function Ask() As Long\n",
        "    Ask = MsgBox(\"Continue?\", 4, \"Confirm\")\n",
        "End Function\n",
    );
    let mut host = SandboxHost::new();
    host.defer_messages = true;
    let mut session = sandbox_session(source, host);
    let outcome = session.start("Ask", &[]);
    let pending = match &outcome {
        teburu_vba::SessionOutcome::InputRequired { pending, report } => {
            assert_eq!(pending.kind_name(), "message");
            // Message output event is visible while suspended.
            assert!(report.events.iter().any(|event| matches!(
                event,
                ExecutionEvent::Message { prompt, .. } if prompt == "Continue?"
            )));
            pending.clone()
        }
        other => panic!("expected message suspension, got {other:?}"),
    };
    let outcome = session
        .provide_message(&pending.id, 6)
        .expect("message reply");
    let report = match outcome {
        teburu_vba::SessionOutcome::Completed(report) => report,
        other => panic!("expected completion, got {other:?}"),
    };
    assert_eq!(report.result, Some(Value::Long(6)));
    assert!(report.events.iter().any(|event| matches!(
        event,
        ExecutionEvent::Message { prompt, title, response: Some(6), .. }
            if prompt == "Continue?" && title == "Confirm"
    )));
    // Cancel path maps to vbCancel (2).
    let mut host = SandboxHost::new();
    host.defer_messages = true;
    let mut session = sandbox_session(source, host);
    let outcome = session.start("Ask", &[]);
    let pending = outcome.report().pending.clone().expect("pending");
    let outcome = session.cancel_pending().expect("cancel");
    assert_eq!(completed_value(outcome), Value::Long(2));
    let _ = pending;
}

#[test]
fn vfs_file_statements_and_effects() {
    let source = concat!(
        "Function Files() As String\n",
        "    Dim f As Integer\n",
        "    f = FreeFile\n",
        "    Open \"sandbox\\out.txt\" For Output As #f\n",
        "    Print #f, \"hello\"\n",
        "    Write #f, \"world\", 42\n",
        "    Close #f\n",
        "    Open \"sandbox\\out.txt\" For Input As #f\n",
        "    Dim a As String, b As String, n As Long\n",
        "    Line Input #f, a\n",
        "    Input #f, b, n\n",
        "    Close #f\n",
        "    Files = a & \"|\" & b & \"|\" & CStr(n) & \"|\" & CStr(FileLen(\"sandbox\\out.txt\"))\n",
        "End Function\n",
    );
    let mut host = SandboxHost::new().with_default_vfs();
    host.vfs.set_clock(1234.5);
    let mut session = sandbox_session(source, host);
    let outcome = session.start("Files", &[]);
    let report = match outcome {
        teburu_vba::SessionOutcome::Completed(report) => report,
        other => panic!("expected completion, got {other:?}"),
    };
    assert_eq!(
        report.result,
        Some(Value::String("hello|world|42|19".to_string()))
    );
    let effects = report.file_effects();
    assert_eq!(effects.len(), 1);
    assert_eq!(effects[0].path, "sandbox/out.txt");
    assert_eq!(effects[0].bytes, 19);
}

#[test]
fn object_model_reads_writes_and_application_run() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim ws As Worksheet\n",
        "    Set ws = ThisWorkbook.Worksheets(1)\n",
        "    ws.Range(\"A1\").Value = 10\n",
        "    ws.Range(\"A2\").Value = 20\n",
        "    ws.Range(\"A3\").Formula = \"=A1+A2\"\n",
        "    Main = CStr(ws.Range(\"A3\").Address) & \"|\" & CStr(Application.Version) & \"|\" & CStr(ws.Range(\"A1\").Row)\n",
        "End Function\n",
    );
    let mut interpreter = Interpreter::with_host(
        program(source),
        teburu_vba::ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.enable_object_model();
    let result = interpreter.run("Main", &[]).expect("runs");
    assert_eq!(result, Value::String("$A$3|16.0|1".to_string()));
    let host = interpreter.object_model().host().clone_box();
    let cell = host
        .cell("Sheet1", teburu_core::CellAddr::parse_a1("A1").unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(cell.value, teburu_core::CellValue::Number(10.0));
}

#[test]
fn network_xmlhttp_via_capability_and_policy() {
    let source = concat!(
        "Function Fetch() As String\n",
        "    Dim http As Object\n",
        "    Set http = CreateObject(\"MSXML2.XMLHTTP\")\n",
        "    http.Open \"GET\", \"https://api.example.com/data\"\n",
        "    http.Send\n",
        "    Fetch = CStr(http.Status) & \"|\" & http.ResponseText\n",
        "End Function\n",
    );
    let transport = MockTransport::new().with_route(
        "GET",
        "https://api.example.com/data",
        MockResponse::ok_text("payload"),
    );
    let host = SandboxHost::new().with_network(NetworkPolicy::allow(["*.example.com"]), transport);
    let mut session = sandbox_session(source, host);
    let report = match session.start("Fetch", &[]) {
        teburu_vba::SessionOutcome::Completed(report) => report,
        other => panic!("expected completion, got {other:?}"),
    };
    assert_eq!(
        report.result,
        Some(Value::String("200|payload".to_string()))
    );
    assert_eq!(report.network_effects().len(), 1);

    // Denied host.
    let mut blocked = SandboxHost::new().with_network(
        NetworkPolicy::allow(["other.example.com"]),
        MockTransport::new(),
    );
    blocked.defer_http = false;
    let mut session = sandbox_session(source, blocked);
    let report = match session.start("Fetch", &[]) {
        teburu_vba::SessionOutcome::Failed(report) => report,
        other => panic!("expected failure, got {other:?}"),
    };
    assert_eq!(report.diagnostic_code(), Some("vba.capability.http_denied"));
    assert!(report.events.iter().any(|event| matches!(
        event,
        ExecutionEvent::PolicyDenied { code, .. } if code == "vba.network.host_not_allowed"
    )));
}

#[test]
fn events_workbook_open_only_explicit_and_sheet_change() {
    let workbook = teburu_vba::parse_module(
        "Private Sub Workbook_Open()\nEnd Sub\nPrivate Sub Workbook_SheetChange(ByVal Sh As Object, ByVal Target As Range)\nEnd Sub\n",
    )
    .unwrap();
    let sheet =
        teburu_vba::parse_module("Private Sub Worksheet_Change(ByVal Target As Range)\nEnd Sub\n")
            .unwrap();
    let modules = vec![
        teburu_vba::ParsedModule {
            name: "ThisWorkbook".to_string(),
            kind: teburu_vba::ModuleKind::Document,
            module: workbook,
        },
        teburu_vba::ParsedModule {
            name: "Sheet1".to_string(),
            kind: teburu_vba::ModuleKind::Document,
            module: sheet,
        },
    ];
    let program = Program::from_parsed(modules);
    let mut interpreter = Interpreter::with_host(
        program,
        teburu_vba::ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.enable_object_model();
    let mut session = VbaSession::new(interpreter);
    // Nothing auto-runs on construction/session creation.
    assert!(session.report().events.is_empty());
    let outcome = session.trigger_event(WorkbookEvent::WorkbookOpen);
    assert!(outcome.is_completed());
    let outcome = session.trigger_event(WorkbookEvent::SheetChange {
        sheet: "Sheet1".to_string(),
        range: teburu_core::RangeRef::parse_a1("B2").unwrap(),
    });
    assert!(outcome.is_completed());
    let report = session.interpreter().last_event_report().expect("report");
    assert_eq!(report.handlers.len(), 2);
    assert_eq!(report.handlers[0], "ThisWorkbook.Workbook_SheetChange");
    assert_eq!(report.handlers[1], "Sheet1.Worksheet_Change");
}

#[test]
fn forms_show_submit_validation_and_events() {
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
    let project = VbaProjectBuilder::new()
        .with_module(
            FixtureModule::form(
                "OrderForm",
                "Attribute VB_Name = \"OrderForm\"\r\nPrivate Sub UserForm_Initialize()\r\nEnd Sub\r\nPrivate Sub Quantity_Change()\r\nEnd Sub\r\n",
            )
            .with_designer(designer),
        )
        .build()
        .unwrap();
    let project = teburu_vba::VbaProject::parse(&project).unwrap();
    let forms = teburu_vba::parse_project_forms(&project).expect("forms parse");
    let definition = &forms[0];
    assert_eq!(definition.spec.fields.len(), 2);
    let quantity = definition.spec.field("Quantity").unwrap();
    assert_eq!(quantity.default_value.as_deref(), Some("1"));
    assert!(quantity.required);
    assert_eq!(quantity.validation.min, Some(1.0));
    assert_eq!(quantity.validation.max, Some(10.0));

    // Validation rejects invalid/unknown fields.
    let bad = FormResponse {
        values: BTreeMap::from([("Quantity".to_string(), "99".to_string())]),
        cancelled: false,
    };
    let error = teburu_vba::validate_form_response(&definition.spec, &bad).expect_err("invalid");
    assert_eq!(error.0, "vba.forms.invalid_field_value");
    assert!(error.1.contains("exceeds maximum"));

    let good = FormResponse {
        values: BTreeMap::from([
            ("Quantity".to_string(), "5".to_string()),
            ("Region".to_string(), "South".to_string()),
        ]),
        cancelled: false,
    };
    // Show the form via host object member call from VBA: bind in a standard module function.
    let show_program = Program::from_parsed(vec![
        teburu_vba::ParsedModule {
            name: "OrderForm".to_string(),
            kind: teburu_vba::ModuleKind::Form,
            module: teburu_vba::parse_module(
                "Private Sub UserForm_Initialize()\nEnd Sub\nPrivate Sub Quantity_Change()\nEnd Sub\n",
            )
            .unwrap(),
        },
        teburu_vba::ParsedModule {
            name: "Module1".to_string(),
            kind: teburu_vba::ModuleKind::Standard,
            module: teburu_vba::parse_module(
                "Function RunIt() As String\n    OrderForm.Show\n    RunIt = OrderForm.Quantity\nEnd Function\n",
            )
            .unwrap(),
        },
    ]);
    let host = SandboxHost::new().with_form_response(good);
    let mut interpreter = Interpreter::with_host(
        show_program,
        teburu_vba::ExecutionLimits::default(),
        Box::new(host),
    );
    interpreter.set_workbook_host(Box::new(teburu_vba::MemoryWorkbook::new("Book1")));
    interpreter.set_forms(forms);
    let mut session = VbaSession::new(interpreter);
    let outcome = session.start("RunIt", &[]);
    let report = match outcome {
        teburu_vba::SessionOutcome::Completed(report) => report,
        other => panic!("expected completion, got {other:?}"),
    };
    assert_eq!(report.result, Some(Value::String("5".to_string())));
    assert!(report.events.iter().any(
        |event| matches!(event, ExecutionEvent::FormResult { form, .. } if form == "OrderForm")
    ));
}

#[test]
fn protected_project_password_verification() {
    let bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            "Attribute VB_Name = \"Module1\"\r\nPublic Sub Hello()\r\nEnd Sub\r\n",
        ))
        .with_protection(FixtureProtection::Locked)
        .with_password("s3cret")
        .build()
        .unwrap();
    let original = bytes.clone();
    let project = teburu_vba::VbaProject::parse(&bytes).unwrap();
    assert!(project.is_protected());
    assert!(matches!(
        project.ensure_executable().expect_err("locked"),
        teburu_vba::VbaError::ProtectedProject { .. }
    ));
    assert!(project.verify_password("s3cret").unwrap());
    assert!(!project.verify_password("wrong").unwrap());
    assert!(
        project
            .ensure_executable_with_password(Some("s3cret"))
            .is_ok()
    );
    assert!(
        project
            .ensure_executable_with_password(Some("wrong"))
            .is_err()
    );
    assert!(project.ensure_executable_with_password(None).is_err());
    let verifier = teburu_vba::MsOvbaPasswordVerifier;
    assert!(
        project
            .ensure_executable_with_verifier(Some("s3cret"), Some(&verifier))
            .is_ok()
    );
    assert!(
        project
            .ensure_executable_with_verifier(Some("nope"), Some(&verifier))
            .is_err()
    );
    assert_eq!(bytes, original, "project bytes preserved");
}

#[test]
fn sha1_verifies_known_vector() {
    let digest = teburu_vba::sha1(b"abc");
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(hex, "a9993e364706816aba3e25717850c26c9cd0d89d");
    let key = [0x68, 0xe9, 0xa7, 0x19];
    let hash = teburu_vba::PasswordHashData {
        key,
        hash: [
            0x7c, 0xb5, 0x95, 0x17, 0x5a, 0xf0, 0xbe, 0xc3, 0x73, 0xc5, 0xe5, 0x57, 0x5a, 0x62,
            0x73, 0x11, 0x40, 0xf1, 0xd6, 0x87,
        ],
    };
    let encoded = teburu_vba::encode_password_hash(b"12345", key);
    let parsed = teburu_vba::parse_password_hash(&encoded).unwrap();
    assert_eq!(parsed, hash);
    assert!(teburu_vba::verify_password_hash(&hash, b"12345"));
    assert!(!teburu_vba::verify_password_hash(&hash, b"12346"));
}

#[test]
fn capability_result_helpers_and_pending_accessors() {
    let pending = PendingInteraction {
        id: "req-1".to_string(),
        kind: PendingInteractionKind::Input(teburu_vba::VbaInputRequest {
            prompt: "Q".to_string(),
            title: String::new(),
            default_value: String::new(),
            kind: 0,
        }),
        summary: teburu_vba::PendingRequest::new(
            "req-1",
            teburu_vba::RequestKind::Input,
            "Q",
            "inputbox",
        ),
    };
    assert_eq!(pending.kind_name(), "input");
    assert!(InteractionReply::Input("x".to_string()).matches_pending(&pending));
    assert!(!InteractionReply::Message(1).matches_pending(&pending));
    assert!(
        CapabilityResult::Cancelled.matches_kind(&teburu_vba::CapabilityKind::ExternalData {
            source: "x".to_string(),
            query: None,
        })
    );
}
