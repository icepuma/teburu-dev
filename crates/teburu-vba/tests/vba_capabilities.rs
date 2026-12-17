//! Environment, clipboard, picker, host-object factory, and UserForm
//! capability tests.

use std::collections::BTreeMap;

use teburu_vba::{
    CapabilityKind, CapabilityResult, ClipboardLimits, ClipboardOperation, ClipboardStore,
    EnvironmentMap, EnvironmentPolicy, ExecutionLimits, FilePickerMode, FilePickerRequest,
    FixtureModule, FormDesignerError, FormFieldType, FormResponse, HostObject, HostReply,
    HostServices, InteractionReply, Interpreter, ModuleKind, ParsedModule, PendingInteractionKind,
    Program, SandboxHost, Value, VbaProject, VbaProjectBuilder, VbaSession, parse_form_designer,
    parse_module, parse_project_forms, validate_form_response,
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

fn completed(outcome: teburu_vba::SessionOutcome) -> teburu_vba::ExecutionReport {
    match outcome {
        teburu_vba::SessionOutcome::Completed(report) => report,
        other => panic!("expected completion, got {other:?}"),
    }
}

fn failed(outcome: teburu_vba::SessionOutcome) -> teburu_vba::ExecutionReport {
    match outcome {
        teburu_vba::SessionOutcome::Failed(report) => report,
        other => panic!("expected failure, got {other:?}"),
    }
}

#[test]
fn environment_map_bounds_allowlist_and_disabled() {
    let mut map = EnvironmentMap::new();
    map.insert("HOME", "/sandbox").unwrap();
    assert_eq!(map.get("home"), Some("/sandbox"));
    assert_eq!(map.get("MISSING"), None);
    assert!(map.insert("", "x").is_err());
    assert!(map.insert("A=B", "x").is_err());
    assert!(map.insert("BIG", "x".repeat(70_000)).is_err());
    assert_eq!(map.entries().len(), 1);

    let mut allow = EnvironmentMap::with_policy(EnvironmentPolicy {
        allowlist: vec!["ALLOWED".to_string()],
        ..EnvironmentPolicy::default()
    });
    allow.insert("ALLOWED", "yes").unwrap();
    allow.insert("SECRET", "hidden").unwrap();
    assert_eq!(allow.get("ALLOWED"), Some("yes"));
    assert_eq!(allow.get("SECRET"), None);
    assert_eq!(allow.entries().len(), 1);

    let disabled = EnvironmentMap::disabled();
    assert!(!disabled.is_enabled());
    assert_eq!(disabled.get("ANY"), None);
    let mut disabled_mut = disabled;
    assert!(disabled_mut.insert("A", "B").is_err());
}

#[test]
fn environ_builtin_uses_host_map_only() {
    let source = "Function Main() As String\n    Main = Environ(\"HOME\") & \"|\" & Environ(\"MISSING\")\nEnd Function\n";
    let mut env = EnvironmentMap::new();
    env.insert("HOME", "/sandbox").unwrap();
    let host = SandboxHost::new().with_environment(env);
    let mut s = session(source, host);
    let report = completed(s.start("Main", &[]));
    assert_eq!(report.result, Some(Value::String("/sandbox|".to_string())));
    assert!(report.events.iter().any(|event| matches!(
        event,
        teburu_vba::ExecutionEvent::EnvironmentLookup { name, found: true } if name == "HOME"
    )));
    assert!(report.events.iter().any(|event| matches!(
        event,
        teburu_vba::ExecutionEvent::EnvironmentLookup { name, found: false } if name == "MISSING"
    )));

    // Disabled environment capability produces a typed diagnostic.
    let mut s = session(source, SandboxHost::new());
    let interpreter = s.interpreter_mut();
    let error = interpreter
        .run("Main", &[])
        .expect_err("disabled environment");
    assert_eq!(error.code(), "vba.capability.environment_unavailable");
}

#[test]
fn clipboard_store_bounds_and_operations() {
    let mut clipboard = ClipboardStore::with_limits(ClipboardLimits {
        max_text_bytes: 5,
        max_bytes: 4,
    });
    clipboard.set_text("hello").unwrap();
    assert_eq!(clipboard.text(), Some("hello"));
    assert!(clipboard.set_text("toolong").is_err());
    assert_eq!(clipboard.text(), Some("hello"));
    clipboard.set_bytes(vec![1, 2, 3]).unwrap();
    assert_eq!(clipboard.bytes(), Some(&[1u8, 2, 3][..]));
    assert_eq!(clipboard.text(), None);
    assert!(clipboard.set_bytes(vec![1, 2, 3, 4, 5]).is_err());
    clipboard.clear();
    assert_eq!(clipboard.text(), None);
    assert_eq!(clipboard.bytes(), None);
    assert_eq!(clipboard.operations(), 2);
}

#[test]
fn clipboard_host_object_roundtrip_and_bounds() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim c As Object\n",
        "    Set c = CreateObject(\"Teburu.Clipboard\")\n",
        "    c.SetText \"copied text\"\n",
        "    Dim first As String\n",
        "    first = c.GetText()\n",
        "    Dim bytes(0 To 2) As Byte\n",
        "    bytes(0) = 65: bytes(1) = 66: bytes(2) = 67\n",
        "    c.SetData bytes\n",
        "    Dim back As Variant\n",
        "    back = c.GetData()\n",
        "    Main = first & \"|\" & CStr(back(0)) & \",\" & CStr(back(2))\n",
        "End Function\n",
    );
    let host = SandboxHost::new().with_clipboard_limits(ClipboardLimits {
        max_text_bytes: 64,
        max_bytes: 64,
    });
    let mut s = session(source, host);
    let report = completed(s.start("Main", &[]));
    assert_eq!(
        report.result,
        Some(Value::String("copied text|65,67".to_string()))
    );
    assert!(report.events.iter().any(|event| matches!(
        event,
        teburu_vba::ExecutionEvent::Clipboard {
            operation: "write_text",
            ..
        }
    )));
    assert!(report.events.iter().any(|event| matches!(
        event,
        teburu_vba::ExecutionEvent::Clipboard {
            operation: "read_bytes",
            ..
        }
    )));

    // Exceeding clipboard text limit yields typed policy denial.
    let source_big = concat!(
        "Sub Main()\n",
        "    Dim c As Object\n",
        "    Set c = CreateObject(\"Teburu.Clipboard\")\n",
        "    c.SetText \"0123456789\"\n",
        "End Sub\n",
    );
    let host = SandboxHost::new().with_clipboard_limits(ClipboardLimits {
        max_text_bytes: 4,
        max_bytes: 4,
    });
    let mut s = session(source_big, host);
    let report = failed(s.start("Main", &[]));
    assert_eq!(
        report.diagnostic_code(),
        Some("vba.capability.clipboard_denied")
    );
}

#[test]
fn clipboard_operation_kinds_and_capability_helpers() {
    let request = teburu_vba::CapabilityRequest::new(
        "req-1",
        CapabilityKind::Clipboard(ClipboardOperation::WriteText("hi".to_string())),
    );
    assert_eq!(request.kind_name(), "clipboard");
    assert!(
        CapabilityResult::Clipboard(teburu_vba::ClipboardData {
            text: Some("hi".to_string()),
            bytes: None,
        })
        .matches_kind(&request.kind)
    );
    assert!(
        !CapabilityResult::Http(teburu_vba::HttpResponse {
            status: 200,
            headers: BTreeMap::new(),
            body: Vec::new(),
            final_url: None,
        })
        .matches_kind(&request.kind)
    );
}

#[test]
fn file_picker_open_save_cancel_and_async_resume() {
    let source = concat!(
        "Function Main() As String\n",
        "    Main = CStr(Application.GetOpenFilename(\"*.*\", 1, \"Pick\"))\n",
        "End Function\n",
    );
    let host = SandboxHost::new().with_picker_selection(vec!["sandbox/a.txt".to_string()]);
    let mut s = session(source, host);
    let report = completed(s.start("Main", &[]));
    assert_eq!(
        report.result,
        Some(Value::String("sandbox/a.txt".to_string()))
    );
    assert!(report.events.iter().any(|event| matches!(
        event,
        teburu_vba::ExecutionEvent::FilePicker { selected } if selected == &vec!["sandbox/a.txt".to_string()]
    )));

    // Cancelled selection returns Boolean False for GetOpenFilename.
    let host = SandboxHost::new().with_picker_selection(vec![]);
    let mut s = session(source, host);
    let report = completed(s.start("Main", &[]));
    assert_eq!(report.result, Some(Value::String("False".to_string())));

    // Disabled pickers yield a typed denial.
    let mut s = session(source, SandboxHost::new());
    let report = failed(s.start("Main", &[]));
    assert_eq!(
        report.diagnostic_code(),
        Some("vba.capability.picker_denied")
    );

    // Save picker directly through the provider and through suspension.
    let host = SandboxHost::new().with_picker_selection(vec!["sandbox/out.txt".to_string()]);
    let mut host = host;
    assert!(host.pickers_enabled);
    let picker = FilePickerRequest {
        mode: FilePickerMode::Save,
        title: "Save".to_string(),
        initial_dir: None,
        media_types: Vec::new(),
        multi_select: false,
        max_bytes: None,
    };
    let request =
        teburu_vba::CapabilityRequest::new("req-pick", CapabilityKind::FilePicker(picker.clone()));
    match host.resolve_capability(&request) {
        HostReply::Ready(CapabilityResult::FilePicker(selected)) => {
            assert_eq!(selected, vec!["sandbox/out.txt".to_string()]);
        }
        other => panic!("unexpected picker response: {other:?}"),
    }

    let save_source = "Function Main() As String\n    Main = CStr(Application.GetSaveAsFilename(\"x\", \"x\", 1, \"Save\"))\nEnd Function\n";
    let host = SandboxHost::new().with_picker_selection(vec!["sandbox/saved.txt".to_string()]);
    let mut host = host;
    host.defer_pickers = true;
    let mut s = session(save_source, host);
    let outcome = s.start("Main", &[]);
    let pending = match &outcome {
        teburu_vba::SessionOutcome::InputRequired { pending, .. } => pending.clone(),
        other => panic!("expected picker suspension, got {other:?}"),
    };
    let outcome = s
        .provide_capability(
            &pending.id,
            CapabilityResult::FilePicker(vec!["sandbox/resumed.txt".to_string()]),
        )
        .expect("resume picker");
    let report = completed(outcome);
    assert_eq!(
        report.result,
        Some(Value::String("sandbox/resumed.txt".to_string()))
    );
}

#[test]
fn dictionary_factory_and_methods() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim d As Object\n",
        "    Set d = CreateObject(\"Scripting.Dictionary\")\n",
        "    d.Add \"a\", 1\n",
        "    d(\"b\") = 2\n",
        "    d(\"c\") = 3\n",
        "    d.CompareMode = 1\n",
        "    Dim added As Long, removed As Long\n",
        "    Dim out As String\n",
        "    out = CStr(d.Count) & \"|\" & CStr(d(\"A\")) & \"|\" & CStr(d.Exists(\"B\")) & \"|\" & CStr(d.Exists(\"z\"))\n",
        "    d.Remove \"b\"\n",
        "    out = out & \"|\" & CStr(d.Count) & \"|\" & CStr(d(\"c\"))\n",
        "    Dim keys As Variant, items As Variant\n",
        "    keys = d.Keys\n",
        "    items = d.Items\n",
        "    out = out & \"|\" & CStr(keys(0)) & \"|\" & CStr(keys(1)) & \"|\" & CStr(items(0)) & \"|\" & CStr(items(1))\n",
        "    d.RemoveAll\n",
        "    out = out & \"|\" & CStr(d.Count)\n",
        "    Dim e As Long\n",
        "    On Error Resume Next\n",
        "    d.Add \"dup\", 1\n",
        "    d.Add \"dup\", 2\n",
        "    e = Err.Number\n",
        "    Main = out & \"|\" & CStr(e)\n",
        "End Function\n",
    );
    let mut s = session(source, SandboxHost::new());
    let report = completed(s.start("Main", &[]));
    assert_eq!(
        report.result,
        Some(Value::String(
            "3|1|True|False|2|3|a|c|1|3|0|457".to_string()
        ))
    );
}

#[test]
fn dictionary_missing_key_and_compare_mode_errors() {
    let source = "Function Main() As Long\n    Dim d As Object\n    Set d = CreateObject(\"Scripting.Dictionary\")\n    On Error Resume Next\n    Dim v As Variant\n    v = d(\"missing\")\n    Main = Err.Number\nEnd Function\n";
    let mut s = session(source, SandboxHost::new());
    assert_eq!(completed(s.start("Main", &[])).result, Some(Value::Long(5)));

    let bad_compare = "Sub Main()\n    Dim d As Object\n    Set d = CreateObject(\"Scripting.Dictionary\")\n    d.CompareMode = 7\nEnd Sub\n";
    let mut s = session(bad_compare, SandboxHost::new());
    let report = failed(s.start("Main", &[]));
    assert_eq!(
        report
            .error
            .as_ref()
            .and_then(teburu_vba::RuntimeError::vba_number),
        Some(5)
    );
}

#[test]
fn factory_allowlist_and_unknown_progids_are_denied() {
    let source = concat!(
        "Sub Main()\n",
        "    Dim o As Object\n",
        "    Set o = CreateObject(\"WScript.Shell\")\n",
        "End Sub\n",
    );
    let mut interpreter = Interpreter::with_host(
        Program::from_source(source).unwrap(),
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.enable_default_object_factories();
    let error = interpreter.run("Main", &[]).expect_err("unknown ProgID");
    assert_eq!(error.code(), "vba.sandbox.createobject_blocked");

    // Without enabling factories even allowlisted sandbox-safe ProgIDs deny.
    let mut interpreter = Interpreter::with_host(
        Program::from_source("Sub Main()\n    Dim d As Object\n    Set d = CreateObject(\"Scripting.Dictionary\")\nEnd Sub\n").unwrap(),
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    let error = interpreter
        .run("Main", &[])
        .expect_err("factories disabled");
    assert_eq!(error.code(), "vba.sandbox.createobject_blocked");

    // GetObject is always denied.
    let mut interpreter = Interpreter::with_host(
        Program::from_source(
            "Sub Main()\n    Dim d As Object\n    Set d = GetObject(\"x\")\nEnd Sub\n",
        )
        .unwrap(),
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    let error = interpreter.run("Main", &[]).expect_err("GetObject denied");
    assert_eq!(error.code(), "vba.sandbox.getobject_blocked");

    // Host-registered external object capability.
    let mut props = BTreeMap::new();
    props.insert("Status".to_string(), "ready".to_string());
    let host = SandboxHost::new().with_external_object("Custom.Service", props);
    let source = concat!(
        "Function Main() As String\n",
        "    Dim o As Object\n",
        "    Set o = CreateObject(\"Custom.Service\")\n",
        "    o.Status = \"busy\"\n",
        "    Main = o.Status & \"|\" & o.Handle\n",
        "End Function\n",
    );
    let mut s = session(source, host);
    let report = completed(s.start("Main", &[]));
    let Value::String(text) = report.result.unwrap() else {
        panic!("expected string");
    };
    assert!(text.starts_with("busy|external:Custom.Service"));
    assert!(report.events.iter().any(|event| matches!(
        event,
        teburu_vba::ExecutionEvent::HostObjectCreated { prog_id } if prog_id == "Custom.Service"
    )));
}

#[test]
fn host_object_creation_limit_and_state_api() {
    let mut state =
        teburu_vba::ObjectModelState::new(Box::new(teburu_vba::MemoryWorkbook::new("Book1")));
    for _ in 0..5 {
        state.count_creation();
    }
    assert_eq!(state.count_creation(), 6);
    assert!(state.object(0).is_none());
    let index = state.alloc(HostObject::Application);
    assert!(matches!(state.object(index), Some(HostObject::Application)));
    assert!(state.object_mut(index).is_some());
}

#[test]
fn forms_designer_parses_fields_defaults_validation_events_and_controls() {
    let designer = concat!(
        "VERSION 5.00\r\n",
        "Begin {GUID} OrderForm\r\n",
        "   Caption = \"Order Entry\"\r\n",
        "   Description = \"Fill in the order\"\r\n",
        "   SubmitLabel = \"Send\"\r\n",
        "   CancelLabel = \"Dismiss\"\r\n",
        "   MaxResponseBytes = 200\r\n",
        "   Begin {GUID} Label\r\n",
        "      Name = \"TitleLabel\"\r\n",
        "      Caption = \"Order\"\r\n",
        "   End\r\n",
        "   Begin {GUID} TextBox\r\n",
        "      Name = \"Customer\"\r\n",
        "      Caption = \"Customer name\"\r\n",
        "      Text = \"Acme\"\r\n",
        "      Required = True\r\n",
        "      MinLength = 2\r\n",
        "      MaxLength = 20\r\n",
        "      RequiredPrefix = \"A\"\r\n",
        "   End\r\n",
        "   Begin {GUID} TextBox\r\n",
        "      Name = \"Notes\"\r\n",
        "      Multiline = True\r\n",
        "   End\r\n",
        "   Begin {GUID} TextBox\r\n",
        "      Name = \"Quantity\"\r\n",
        "      ValueType = Integer\r\n",
        "      DefaultValue = \"1\"\r\n",
        "      MinValue = 1\r\n",
        "      MaxValue = 10\r\n",
        "      Events = Change, LostFocus\r\n",
        "   End\r\n",
        "   Begin {GUID} ComboBox\r\n",
        "      Name = \"Region\"\r\n",
        "      Options = North, South, East\r\n",
        "      DefaultValue = \"North\"\r\n",
        "   End\r\n",
        "   Begin {GUID} CheckBox\r\n",
        "      Name = \"Rush\"\r\n",
        "      Caption = \"Rush\"\r\n",
        "   End\r\n",
        "   Begin {GUID} CheckBox\r\n",
        "      Name = \"Priority\"\r\n",
        "      ValueType = Bool\r\n",
        "   End\r\n",
        "   Begin {GUID} TextBox\r\n",
        "      Name = \"Delivery\"\r\n",
        "      ValueType = Date\r\n",
        "   End\r\n",
        "   Begin {GUID} TextBox\r\n",
        "      Name = \"Price\"\r\n",
        "      ValueType = Number\r\n",
        "      MinValue = 0.5\r\n",
        "      MaxValue = 99.5\r\n",
        "   End\r\n",
        "   Begin {GUID} CommandButton\r\n",
        "      Name = \"RunButton\"\r\n",
        "      Caption = \"Go\"\r\n",
        "   End\r\n",
        "End\r\n",
    );
    let definition = parse_form_designer("OrderForm", designer.as_bytes()).expect("parse");
    assert_eq!(definition.name, "OrderForm");
    assert_eq!(definition.spec.title, "Order Entry");
    assert_eq!(definition.spec.description, "Fill in the order");
    assert_eq!(definition.spec.submit_label, "Send");
    assert_eq!(definition.spec.cancel_label, "Dismiss");
    assert_eq!(definition.spec.max_response_bytes, Some(200));
    // Label and CommandButton are controls but not fields.
    assert!(definition.control("TitleLabel").is_some());
    assert!(definition.control("RunButton").is_some());
    assert!(definition.spec.field("TitleLabel").is_none());
    assert!(definition.spec.field("RunButton").is_none());
    let customer = definition.spec.field("Customer").unwrap();
    assert_eq!(customer.value_type, FormFieldType::Text);
    assert_eq!(customer.label, "Customer name");
    assert_eq!(customer.default_value.as_deref(), Some("Acme"));
    assert!(customer.required);
    assert_eq!(customer.validation.min_length, Some(2));
    assert_eq!(customer.validation.max_length, Some(20));
    assert_eq!(customer.validation.required_prefix.as_deref(), Some("A"));
    assert_eq!(
        definition.spec.field("Notes").unwrap().value_type,
        FormFieldType::MultilineText
    );
    let quantity = definition.spec.field("Quantity").unwrap();
    assert_eq!(quantity.value_type, FormFieldType::Integer);
    assert_eq!(
        quantity.events,
        vec!["Change".to_string(), "LostFocus".to_string()]
    );
    let region = definition.spec.field("Region").unwrap();
    assert_eq!(region.value_type, FormFieldType::Choice);
    assert_eq!(region.options, vec!["North", "South", "East"]);
    assert_eq!(region.validation.allowed_values.len(), 3);
    assert_eq!(
        definition.spec.field("Rush").unwrap().value_type,
        FormFieldType::Bool
    );
    assert_eq!(
        definition.spec.field("Priority").unwrap().value_type,
        FormFieldType::Bool
    );
    assert_eq!(
        definition.spec.field("Delivery").unwrap().value_type,
        FormFieldType::Date
    );
    let price = definition.spec.field("Price").unwrap();
    assert_eq!(price.validation.min, Some(0.5));
    assert_eq!(price.validation.max, Some(99.5));
}

#[test]
fn forms_validation_accepts_valid_and_rejects_invalid_atomically() {
    let designer = concat!(
        "VERSION 5.00\r\n",
        "Begin {GUID} Form1\r\n",
        "   Caption = \"T\"\r\n",
        "   Begin {GUID} TextBox\r\n",
        "      Name = \"Name\"\r\n",
        "      Required = True\r\n",
        "      MinLength = 2\r\n",
        "      RequiredPrefix = \"A\"\r\n",
        "   End\r\n",
        "   Begin {GUID} TextBox\r\n",
        "      Name = \"Qty\"\r\n",
        "      ValueType = Integer\r\n",
        "      MinValue = 1\r\n",
        "      MaxValue = 5\r\n",
        "   End\r\n",
        "   Begin {GUID} ComboBox\r\n",
        "      Name = \"Choice\"\r\n",
        "      Options = A, B\r\n",
        "   End\r\n",
        "   Begin {GUID} TextBox\r\n",
        "      Name = \"Flag\"\r\n",
        "      ValueType = Bool\r\n",
        "   End\r\n",
        "   Begin {GUID} TextBox\r\n",
        "      Name = \"When\"\r\n",
        "      ValueType = Date\r\n",
        "   End\r\n",
        "   Begin {GUID} TextBox\r\n",
        "      Name = \"Amount\"\r\n",
        "      ValueType = Number\r\n",
        "   End\r\n",
        "End\r\n",
    );
    let definition = parse_form_designer("Form1", designer.as_bytes()).unwrap();
    let spec = &definition.spec;
    let valid = FormResponse {
        values: BTreeMap::from([
            ("Name".to_string(), "Ada".to_string()),
            ("Qty".to_string(), "3".to_string()),
            ("Choice".to_string(), "B".to_string()),
            ("Flag".to_string(), "yes".to_string()),
            ("When".to_string(), "2026-01-02".to_string()),
            ("Amount".to_string(), "1.5".to_string()),
        ]),
        cancelled: false,
    };
    let outcome = validate_form_response(spec, &valid).expect("valid");
    assert_eq!(outcome.values.get("Qty").map(String::as_str), Some("3"));
    assert_eq!(
        outcome.changed_fields,
        vec!["Name", "Qty", "Choice", "Flag", "When", "Amount"]
    );

    let cases: Vec<(BTreeMap<String, String>, &str)> = vec![
        (
            BTreeMap::from([("Unknown".to_string(), "x".to_string())]),
            "vba.forms.unknown_field",
        ),
        (BTreeMap::new(), "vba.forms.required_field_missing"),
        (
            BTreeMap::from([("Name".to_string(), "Bob".to_string())]),
            "vba.forms.invalid_field_value",
        ),
        (
            BTreeMap::from([("Name".to_string(), "A".to_string())]),
            "vba.forms.invalid_field_value",
        ),
        (
            BTreeMap::from([
                ("Name".to_string(), "Ada".to_string()),
                ("Qty".to_string(), "abc".to_string()),
            ]),
            "vba.forms.invalid_field_value",
        ),
        (
            BTreeMap::from([
                ("Name".to_string(), "Ada".to_string()),
                ("Qty".to_string(), "9".to_string()),
            ]),
            "vba.forms.invalid_field_value",
        ),
        (
            BTreeMap::from([
                ("Name".to_string(), "Ada".to_string()),
                ("Choice".to_string(), "C".to_string()),
            ]),
            "vba.forms.invalid_choice",
        ),
        (
            BTreeMap::from([
                ("Name".to_string(), "Ada".to_string()),
                ("Flag".to_string(), "maybe".to_string()),
            ]),
            "vba.forms.invalid_field_value",
        ),
        (
            BTreeMap::from([
                ("Name".to_string(), "Ada".to_string()),
                ("When".to_string(), "not a date".to_string()),
            ]),
            "vba.forms.invalid_field_value",
        ),
        (
            BTreeMap::from([
                ("Name".to_string(), "Ada".to_string()),
                ("Amount".to_string(), "NaN".to_string()),
            ]),
            "vba.forms.invalid_field_value",
        ),
    ];
    for (values, expected_code) in cases {
        let response = FormResponse {
            values,
            cancelled: false,
        };
        let (code, _) = validate_form_response(spec, &response).expect_err(expected_code);
        assert_eq!(code, expected_code);
    }
    let cancelled = FormResponse {
        values: BTreeMap::new(),
        cancelled: true,
    };
    assert!(validate_form_response(spec, &cancelled).is_ok());
}

#[test]
fn forms_designer_reports_deterministic_errors() {
    let cases: Vec<(&[u8], &str)> = vec![
        (b"", "vba.forms.malformed_designer"),
        (b"VERSION 5.00\r\nBegin {G} Form1\r\n", "vba.forms.malformed_designer"),
        (b"Begin {G} Form1\r\nEnd\r\n", "vba.forms.malformed_designer"),
        (b"VERSION 5.00\r\nBegin {G} Form1\r\n   BadLine\r\nEnd\r\n", "vba.forms.malformed_designer"),
        (b"VERSION 5.00\r\nBegin {G} Form1\r\n   Caption = \"unterminated\r\nEnd\r\n", "vba.forms.malformed_designer"),
        (b"VERSION 5.00\r\nBegin {G} Form1\r\n   Begin {G} TextBox\r\n      Name = \"A B\"\r\n   End\r\nEnd\r\n", "vba.forms.malformed_designer"),
        (b"VERSION 5.00\r\nBegin {G} Form1\r\n   Begin {G} TextBox\r\n      Name = \"X\"\r\n   End\r\n   Begin {G} TextBox\r\n      Name = \"x\"\r\n   End\r\nEnd\r\n", "vba.forms.malformed_designer"),
        (b"VERSION 5.00\r\nBegin {G} Form1\r\n   Begin {G} TextBox\r\n      Name = \"X\"\r\n      ValueType = Complex\r\n   End\r\nEnd\r\n", "vba.forms.invalid_field_type"),
        (b"VERSION 5.00\r\nBegin {G} Form1\r\n   Begin {G} TextBox\r\n      Name = \"X\"\r\n      MinValue = 5\r\n      MaxValue = 1\r\n   End\r\nEnd\r\n", "vba.forms.invalid_validation"),
        (b"VERSION 5.00\x00binary", "vba.forms.binary_designer_unsupported"),
        (b"\xff\xfe\xfd", "vba.forms.binary_designer_unsupported"),
    ];
    for (bytes, expected_code) in cases {
        let error: FormDesignerError = parse_form_designer("F", bytes).expect_err("should fail");
        assert_eq!(
            error.code,
            expected_code,
            "input: {:?}",
            String::from_utf8_lossy(bytes)
        );
        assert!(!error.to_string().is_empty());
    }
    // Deep nesting is rejected.
    let mut deep = String::from("VERSION 5.00\r\nBegin {G} Form1\r\n");
    for index in 0..20 {
        deep.push_str(&format!("Begin {{G}} Frame F{index}\r\n"));
    }
    for _ in 0..20 {
        deep.push_str("End\r\n");
    }
    deep.push_str("End\r\n");
    let error = parse_form_designer("F", deep.as_bytes()).expect_err("deep");
    assert_eq!(error.code, "vba.forms.designer_too_deep");
    // Oversized stream is rejected.
    let huge = vec![b'A'; teburu_vba::forms::MAX_DESIGNER_BYTES + 1];
    let error = parse_form_designer("F", &huge).expect_err("too large");
    assert_eq!(error.code, "vba.forms.designer_too_large");
}

#[test]
fn forms_project_fixture_extraction_and_missing_designer() {
    let designer = "VERSION 5.00\r\nBegin {G} MyForm\r\n   Caption = \"Hi\"\r\n   Begin {G} TextBox\r\n      Name = \"Field1\"\r\n   End\r\nEnd\r\n";
    let bytes = VbaProjectBuilder::new()
        .with_module(
            FixtureModule::form("MyForm", "Attribute VB_Name = \"MyForm\"\r\n")
                .with_designer(designer),
        )
        .build()
        .unwrap();
    let project = VbaProject::parse(&bytes).unwrap();
    let forms = parse_project_forms(&project).expect("parse forms");
    assert_eq!(forms.len(), 1);
    assert_eq!(forms[0].name, "MyForm");
    assert!(forms[0].spec.field("Field1").is_some());

    // Default fixture form placeholder is not the synthetic format → typed error.
    let bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::form(
            "LegacyForm",
            "Attribute VB_Name = \"LegacyForm\"\r\n",
        ))
        .build()
        .unwrap();
    let project = VbaProject::parse(&bytes).unwrap();
    let error = parse_project_forms(&project).expect_err("placeholder designer");
    assert_eq!(error.code, "vba.forms.malformed_designer");
}

fn form_program() -> (Program, Vec<teburu_vba::FormDefinition>) {
    let designer = concat!(
        "VERSION 5.00\r\n",
        "Begin {G} OrderForm\r\n",
        "   Caption = \"Order\"\r\n",
        "   Begin {G} TextBox\r\n",
        "      Name = \"Quantity\"\r\n",
        "      Text = \"1\"\r\n",
        "      Required = True\r\n",
        "      ValueType = Integer\r\n",
        "      MinValue = 1\r\n",
        "      MaxValue = 10\r\n",
        "   End\r\n",
        "   Begin {G} ComboBox\r\n",
        "      Name = \"Region\"\r\n",
        "      Options = North, South\r\n",
        "      DefaultValue = \"North\"\r\n",
        "   End\r\n",
        "End\r\n",
    );
    let bytes = VbaProjectBuilder::new()
        .with_module(
            FixtureModule::form(
                "OrderForm",
                "Attribute VB_Name = \"OrderForm\"\r\nPrivate Sub UserForm_Initialize()\r\n    OrderForm.Quantity = 2\r\nEnd Sub\r\nPrivate Sub Quantity_Change()\r\n    OrderForm.Region = \"South\"\r\nEnd Sub\r\nPrivate Sub UserForm_Terminate()\r\nEnd Sub\r\n",
            )
            .with_designer(designer),
        )
        .build()
        .unwrap();
    let project = VbaProject::parse(&bytes).unwrap();
    let forms = parse_project_forms(&project).unwrap();
    let form_module = parse_module(
        "Private Sub UserForm_Initialize()\n    OrderForm.Quantity = 2\nEnd Sub\nPrivate Sub Quantity_Change()\n    OrderForm.Region = \"South\"\nEnd Sub\nPrivate Sub UserForm_Terminate()\nEnd Sub\n",
    )
    .unwrap();
    let module = parse_module(
        "Function RunIt() As String\n    OrderForm.Show\n    RunIt = OrderForm.Quantity & \",\" & OrderForm.Region\nEnd Function\nFunction LoadUnload() As String\n    Load OrderForm\n    Unload OrderForm\n    LoadUnload = \"ok\"\nEnd Function\n",
    )
    .unwrap();
    let program = Program::from_parsed(vec![
        ParsedModule {
            name: "OrderForm".to_string(),
            kind: ModuleKind::Form,
            module: form_module,
        },
        ParsedModule {
            name: "Module1".to_string(),
            kind: ModuleKind::Standard,
            module,
        },
    ]);
    (program, forms)
}

fn form_session(host: SandboxHost) -> VbaSession {
    let (program, forms) = form_program();
    let mut interpreter =
        Interpreter::with_host(program, ExecutionLimits::default(), Box::new(host));
    interpreter.set_workbook_host(Box::new(teburu_vba::MemoryWorkbook::new("Book1")));
    interpreter.set_forms(forms);
    VbaSession::new(interpreter)
}

#[test]
fn forms_show_submit_runs_change_and_initialize_handlers() {
    let response = FormResponse {
        values: BTreeMap::from([
            ("Quantity".to_string(), "5".to_string()),
            ("Region".to_string(), "North".to_string()),
        ]),
        cancelled: false,
    };
    let mut s = form_session(SandboxHost::new().with_form_response(response));
    let report = completed(s.start("RunIt", &[]));
    // Initialize handler sets Quantity=2; submission sets 5; Change handler sets Region=South.
    assert_eq!(report.result, Some(Value::String("5,South".to_string())));
    assert!(report.events.iter().any(|event| matches!(
        event,
        teburu_vba::ExecutionEvent::FormShown { form, .. } if form == "OrderForm"
    )));
    assert!(report.events.iter().any(|event| matches!(
        event,
        teburu_vba::ExecutionEvent::FormResult { form, cancelled: false } if form == "OrderForm"
    )));
}

#[test]
fn forms_show_cancel_keeps_state_and_skips_change_handlers() {
    let response = FormResponse {
        values: BTreeMap::new(),
        cancelled: true,
    };
    let mut s = form_session(SandboxHost::new().with_form_response(response));
    let report = completed(s.start("RunIt", &[]));
    // Initialize set Quantity=2, cancellation keeps it and Region stays default North.
    assert_eq!(report.result, Some(Value::String("2,North".to_string())));
    assert!(report.events.iter().any(|event| matches!(
        event,
        teburu_vba::ExecutionEvent::FormResult { form, cancelled: true } if form == "OrderForm"
    )));
}

#[test]
fn forms_show_suspends_and_resumes_with_validation() {
    let mut host = SandboxHost::new();
    host.defer_forms = true;
    let mut s = form_session(host);
    let outcome = s.start("RunIt", &[]);
    let pending = match &outcome {
        teburu_vba::SessionOutcome::InputRequired { pending, report } => {
            let PendingInteractionKind::Capability(request) = &pending.kind else {
                panic!("expected capability pending");
            };
            assert!(matches!(request.kind, CapabilityKind::FormShow { .. }));
            // FormShown event is already reported while suspended.
            assert!(
                report
                    .events
                    .iter()
                    .any(|event| matches!(event, teburu_vba::ExecutionEvent::FormShown { .. }))
            );
            pending.clone()
        }
        other => panic!("expected form suspension, got {other:?}"),
    };
    // Resume with an invalid quantity → deterministic validation failure.
    let bad = FormResponse {
        values: BTreeMap::from([("Quantity".to_string(), "999".to_string())]),
        cancelled: false,
    };
    let outcome = s
        .provide_capability(&pending.id, CapabilityResult::Form(bad))
        .expect("resume form");
    let report = failed(outcome);
    assert_eq!(
        report.diagnostic_code(),
        Some("vba.forms.invalid_field_value")
    );

    // Retry fresh session with valid response.
    let mut host = SandboxHost::new();
    host.defer_forms = true;
    let mut s = form_session(host);
    let outcome = s.start("RunIt", &[]);
    let pending = outcome.report().pending.clone().unwrap();
    let good = FormResponse {
        values: BTreeMap::from([
            ("Quantity".to_string(), "7".to_string()),
            ("Region".to_string(), "North".to_string()),
        ]),
        cancelled: false,
    };
    let outcome = s
        .provide_capability(&pending.id, CapabilityResult::Form(good))
        .expect("resume form");
    assert_eq!(
        completed(outcome).result,
        Some(Value::String("7,South".to_string()))
    );

    // Decline and timeout are deterministic typed failures.
    let mut host = SandboxHost::new();
    host.defer_forms = true;
    let mut s = form_session(host);
    let outcome = s.start("RunIt", &[]);
    assert!(outcome.report().pending.is_some());
    let report = failed(s.decline().expect("decline"));
    assert_eq!(report.diagnostic_code(), Some("vba.capability.form_denied"));
}

#[test]
fn forms_load_and_unload_builtins_run_initialize_and_terminate() {
    let mut s = form_session(SandboxHost::new());
    let report = completed(s.start("LoadUnload", &[]));
    assert_eq!(report.result, Some(Value::String("ok".to_string())));
    // Session-level state was cleared by Unload.
    let state = s
        .interpreter()
        .object_model()
        .form_state("OrderForm")
        .expect("state");
    assert!(!state.initialized);
    assert!(!state.visible);
}

#[test]
fn forms_multiple_sequential_suspensions_and_snapshot_restore() {
    let mut host = SandboxHost::new();
    host.defer_forms = true;
    let mut s = form_session(host);
    let outcome = s.start("RunIt", &[]);
    let pending = outcome.report().pending.clone().unwrap();
    let snapshot = s.snapshot();
    // Restore into a fresh session (simulating host-side pausing) and resume.
    let mut s2 = form_session({
        let mut h = SandboxHost::new();
        h.defer_forms = true;
        h
    });
    s2.restore_snapshot(snapshot).expect("restore snapshot");
    assert_eq!(s2.state(), teburu_vba::SessionState::InputRequired);
    let good = FormResponse {
        values: BTreeMap::from([("Quantity".to_string(), "4".to_string())]),
        cancelled: false,
    };
    let outcome = s2
        .provide_capability(&pending.id, CapabilityResult::Form(good))
        .expect("resume restored");
    assert_eq!(
        completed(outcome).result,
        Some(Value::String("4,South".to_string()))
    );
    // Original session saw suspension events too.
    assert!(
        s.report()
            .events
            .iter()
            .any(|event| matches!(event, teburu_vba::ExecutionEvent::FormShown { .. }))
    );
}

#[test]
fn environment_and_clipboard_direct_capability_results_validate_kind() {
    let request = teburu_vba::CapabilityRequest::new(
        "req-env",
        CapabilityKind::EnvironmentLookup {
            name: "HOME".to_string(),
        },
    );
    assert!(CapabilityResult::Environment(Some("/".to_string())).matches_kind(&request.kind));
    assert!(
        CapabilityResult::Denied {
            code: "x".to_string(),
            detail: "y".to_string()
        }
        .matches_kind(&request.kind)
    );
    assert!(CapabilityResult::Cancelled.is_failure());
    assert!(
        InteractionReply::Cancelled.matches_pending(&teburu_vba::PendingInteraction {
            id: "req-1".to_string(),
            kind: PendingInteractionKind::Input(teburu_vba::VbaInputRequest {
                prompt: "p".to_string(),
                title: String::new(),
                default_value: String::new(),
                kind: 0,
            }),
            summary: teburu_vba::PendingRequest::new(
                "req-1",
                teburu_vba::RequestKind::Input,
                "p",
                "inputbox",
            ),
        })
    );
}

#[test]
fn host_services_default_environment_integration() {
    let host = SandboxHost::new();
    assert!(!host.environment.is_enabled());
    let mut fixed = teburu_vba::FixedHost::without_clock().with_env("MODE", "test");
    assert_eq!(fixed.environ("MODE").as_deref(), Some("test"));
    assert_eq!(fixed.environ("OTHER"), None);
}

#[path = "vba_capabilities/binary.rs"]
mod binary;
