use super::*;

#[test]
fn defer_host_defers_interactions_but_keeps_deterministic_environment() {
    let mut host = DeferAllHost {
        now_serial: Some(45000.5),
        timer_seconds: Some(3661.0),
        locale: "en-US".to_string(),
        code_page: 1252,
        rng_seed: 42,
    };
    assert_eq!(host.now_serial(), Some(45000.5));
    assert_eq!(host.timer_seconds(), Some(3661.0));
    assert_eq!(host.locale(), "en-US");
    assert_eq!(host.code_page(), 1252);
    assert_eq!(host.random_seed(), Some(42));
    assert!(matches!(
        host.request_input(&VbaInputRequest {
            prompt: "Q".to_string(),
            title: "T".to_string(),
            default_value: "d".to_string(),
            kind: 0,
        }),
        teburu_vba::HostReply::Pending(_)
    ));
    assert!(matches!(
        host.respond_message(&VbaMessage {
            prompt: "M".to_string(),
            buttons: 1,
            title: "T".to_string(),
            kind: 64,
        }),
        teburu_vba::HostReply::Pending(_)
    ));
    let request = CapabilityRequest::new(
        "req-1",
        CapabilityKind::EnvironmentLookup {
            name: "MODE".to_string(),
        },
    );
    assert!(matches!(
        host.resolve_capability(&request),
        teburu_vba::HostReply::Pending(_)
    ));
}

#[test]
fn pending_prompt_message_form_map_to_runtime_input_protocol() {
    let input_pending = PendingInteraction {
        id: "req-1".to_string(),
        kind: PendingInteractionKind::Input(VbaInputRequest {
            prompt: "Name?".to_string(),
            title: "Greeting".to_string(),
            default_value: "Ada".to_string(),
            kind: 0,
        }),
        summary: PendingRequest::new("req-1", RequestKind::Input, "Name?", "inputbox"),
    };
    let RuntimePendingRequest::Input(request) =
        pending_to_runtime_request(&input_pending, Some("Module.Main")).expect("prompt request")
    else {
        panic!("expected input request");
    };
    assert_eq!(request.id.as_str(), "req-1");
    let RuntimeInputKind::Prompt { title, message } = &request.spec.kind else {
        panic!("expected prompt");
    };
    assert_eq!(title.as_deref(), Some("Greeting"));
    assert_eq!(message, "Name?");
    assert_eq!(
        request.spec.default,
        Some(InputValue::Text("Ada".to_string()))
    );
    let reply = input_response_to_reply(
        &input_pending,
        &RuntimeInputResponse::new("req-1", InputValue::Text("Grace".to_string())),
    )
    .expect("reply");
    assert_eq!(reply, InteractionReply::Input("Grace".to_string()));

    let message_pending = PendingInteraction {
        id: "req-2".to_string(),
        kind: PendingInteractionKind::Message(VbaMessage {
            prompt: "Continue?".to_string(),
            buttons: 4,
            title: "Confirm".to_string(),
            kind: 48,
        }),
        summary: PendingRequest::new("req-2", RequestKind::Message, "Continue?", "msgbox"),
    };
    let RuntimePendingRequest::Input(message_request) =
        pending_to_runtime_request(&message_pending, None).expect("message request")
    else {
        panic!("expected message input request");
    };
    let RuntimeInputKind::MessageButton {
        buttons,
        title,
        icon,
        default_button,
        ..
    } = &message_request.spec.kind
    else {
        panic!("expected message button kind");
    };
    assert_eq!(buttons.len(), 2);
    assert_eq!(buttons[0].id, "yes");
    assert_eq!(buttons[1].id, "no");
    assert_eq!(title.as_deref(), Some("Confirm"));
    assert_eq!(*icon, teburu_runtime::request::MessageIcon::Warning);
    assert_eq!(default_button.as_deref(), Some("yes"));
    assert_eq!(
        input_response_to_reply(
            &message_pending,
            &RuntimeInputResponse::new("req-2", InputValue::Text("no".to_string()))
        )
        .expect("message reply"),
        InteractionReply::Message(7)
    );
    assert_eq!(
        input_response_to_reply(
            &message_pending,
            &RuntimeInputResponse::new("req-2", InputValue::Integer(1))
        )
        .expect("message index reply"),
        InteractionReply::Message(6)
    );
    assert!(
        input_response_to_reply(
            &message_pending,
            &RuntimeInputResponse::new("req-2", InputValue::Text("bogus".to_string()))
        )
        .is_err()
    );

    let spec = FormSpec {
        name: "OrderForm".to_string(),
        title: "Order".to_string(),
        description: "Enter".to_string(),
        fields: vec![
            FormFieldSpec {
                name: "Quantity".to_string(),
                label: "Quantity".to_string(),
                value_type: FormFieldType::Integer,
                default_value: Some("1".to_string()),
                required: true,
                validation: FormFieldValidation {
                    min: Some(1.0),
                    max: Some(10.0),
                    min_length: None,
                    max_length: None,
                    allowed_values: Vec::new(),
                    required_prefix: None,
                },
                options: Vec::new(),
                events: Vec::new(),
                control_type: "TextBox".to_string(),
            },
            FormFieldSpec {
                name: "Region".to_string(),
                label: "Region".to_string(),
                value_type: FormFieldType::Choice,
                default_value: Some("North".to_string()),
                required: true,
                validation: FormFieldValidation::default(),
                options: vec!["North".to_string(), "South".to_string()],
                events: Vec::new(),
                control_type: "ComboBox".to_string(),
            },
        ],
        submit_label: "OK".to_string(),
        cancel_label: "Cancel".to_string(),
        max_response_bytes: Some(1024),
    };
    let runtime_form: RuntimeFormSpec = form_spec_to_runtime(&spec);
    assert_eq!(runtime_form.title, "Order");
    assert_eq!(runtime_form.fields.len(), 2);
    assert_eq!(
        runtime_form.fields[0].value_type,
        teburu_runtime::BindingType::Integer
    );
    assert_eq!(runtime_form.fields[0].constraints.max, Some(10.0));
    assert_eq!(runtime_form.fields[1].options, vec!["North", "South"]);
    let form_pending = PendingInteraction {
        id: "req-3".to_string(),
        kind: PendingInteractionKind::Capability(CapabilityRequest::new(
            "req-3",
            CapabilityKind::FormShow {
                name: "OrderForm".to_string(),
                spec: spec.clone(),
            },
        )),
        summary: PendingRequest::new("req-3", RequestKind::Capability, "form", "form"),
    };
    let RuntimePendingRequest::Input(form_request) =
        pending_to_runtime_request(&form_pending, None).expect("form input request")
    else {
        panic!("expected form input request");
    };
    assert!(matches!(
        form_request.spec.kind,
        RuntimeInputKind::Form { .. }
    ));
    assert!(form_request.spec.default.is_some());
    let fields = BTreeMap::from([
        (
            "Quantity".to_string(),
            teburu_runtime::value::InputValue::Integer(5),
        ),
        (
            "Region".to_string(),
            teburu_runtime::value::InputValue::Text("South".to_string()),
        ),
    ]);
    let reply = input_response_to_reply(
        &form_pending,
        &RuntimeInputResponse::new("req-3", InputValue::Form(fields)),
    )
    .expect("form reply");
    let InteractionReply::Capability(CapabilityResult::Form(response)) = reply else {
        panic!("expected form capability reply");
    };
    assert_eq!(
        response.values.get("Quantity").map(String::as_str),
        Some("5")
    );
    assert_eq!(
        response.values.get("Region").map(String::as_str),
        Some("South")
    );
}

#[test]
fn capability_protocol_translation_handles_all_kinds_and_custom_extensions() {
    let cases = vec![
        CapabilityRequest::new(
            "vfs-write",
            CapabilityKind::Vfs(teburu_vba::VfsOperation::Write {
                path: "sandbox\\dir\\a.txt".to_string(),
                data: b"data".to_vec(),
            }),
        ),
        CapabilityRequest::new(
            "vfs-append",
            CapabilityKind::Vfs(teburu_vba::VfsOperation::Append {
                path: "sandbox\\a.txt".to_string(),
                data: vec![1, 255],
            }),
        ),
        CapabilityRequest::new(
            "vfs-stat",
            CapabilityKind::Vfs(teburu_vba::VfsOperation::Stat {
                path: "sandbox\\a.txt".to_string(),
            }),
        ),
        CapabilityRequest::new(
            "vfs-curdir",
            CapabilityKind::Vfs(teburu_vba::VfsOperation::CurrentDir),
        ),
        CapabilityRequest::new(
            "vfs-rmdir",
            CapabilityKind::Vfs(teburu_vba::VfsOperation::RemoveDir {
                path: "sandbox\\empty".to_string(),
            }),
        ),
        CapabilityRequest::new(
            "http",
            CapabilityKind::Http(HttpRequest::post("https://example.com/x", b"body".to_vec())),
        ),
        CapabilityRequest::new(
            "env",
            CapabilityKind::EnvironmentLookup {
                name: "MODE".to_string(),
            },
        ),
        CapabilityRequest::new(
            "clip",
            CapabilityKind::Clipboard(teburu_vba::ClipboardOperation::WriteText(
                "copy".to_string(),
            )),
        ),
        CapabilityRequest::new(
            "picker",
            CapabilityKind::FilePicker(teburu_vba::FilePickerRequest {
                mode: teburu_vba::FilePickerMode::Save,
                title: "Save".to_string(),
                initial_dir: None,
                media_types: vec![".txt".to_string()],
                multi_select: false,
                max_bytes: None,
            }),
        ),
        CapabilityRequest::new(
            "hostobj",
            CapabilityKind::HostObject(teburu_vba::HostObjectRequest {
                prog_id: "Scripting.Dictionary".to_string(),
                arguments: vec!["arg".to_string()],
            }),
        ),
        CapabilityRequest::new(
            "ext",
            CapabilityKind::ExternalData {
                source: "prices".to_string(),
                query: Some("Q1".to_string()),
            },
        ),
        CapabilityRequest::new(
            "control",
            CapabilityKind::HostControl(HostControlOperation::Wait { milliseconds: 10 }),
        ),
    ];
    for request in cases {
        let runtime = capability_request_to_runtime(&request.id, &request, None)
            .unwrap_or_else(|error| panic!("translate {}: {error}", request.id));
        assert_eq!(runtime.id.as_str(), request.id);
        match &request.kind {
            CapabilityKind::Vfs(teburu_vba::VfsOperation::Write { path, .. }) => {
                assert!(matches!(
                    &runtime.kind,
                    RuntimeCapabilityKind::Vfs(RuntimeVfsOperation::Write { path: p, .. })
                        if p == &path.replace('\\', "/")
                ));
            }
            CapabilityKind::Vfs(teburu_vba::VfsOperation::Append { .. }) => {
                assert!(matches!(
                    &runtime.kind,
                    RuntimeCapabilityKind::Custom { name, parameters }
                        if name == "vba.vfs.append" && parameters.get("data_hex").map(String::as_str) == Some("01ff")
                ));
            }
            CapabilityKind::Vfs(teburu_vba::VfsOperation::Stat { .. }) => {
                assert!(matches!(
                    &runtime.kind,
                    RuntimeCapabilityKind::Custom { name, .. } if name == "vba.vfs.stat"
                ));
            }
            CapabilityKind::Vfs(teburu_vba::VfsOperation::CurrentDir) => {
                assert!(matches!(
                    &runtime.kind,
                    RuntimeCapabilityKind::Custom { name, .. } if name == "vba.vfs.curdir"
                ));
            }
            CapabilityKind::Vfs(teburu_vba::VfsOperation::RemoveDir { .. }) => {
                assert!(matches!(
                    &runtime.kind,
                    RuntimeCapabilityKind::Custom { name, .. } if name == "vba.vfs.rmdir"
                ));
            }
            CapabilityKind::Http(_) => {
                assert!(matches!(&runtime.kind, RuntimeCapabilityKind::Http(_)));
            }
            CapabilityKind::EnvironmentLookup { .. } => {
                assert!(matches!(
                    &runtime.kind,
                    RuntimeCapabilityKind::EnvironmentLookup { name } if name == "MODE"
                ));
            }
            CapabilityKind::Clipboard(_) => {
                assert!(matches!(&runtime.kind, RuntimeCapabilityKind::Clipboard(_)));
            }
            CapabilityKind::FilePicker(_) => {
                assert!(matches!(
                    &runtime.kind,
                    RuntimeCapabilityKind::Custom { name, .. } if name == "vba.file_picker"
                ));
            }
            CapabilityKind::HostObject(_) => {
                assert!(matches!(
                    &runtime.kind,
                    RuntimeCapabilityKind::HostObject { class, arguments }
                        if class == "Scripting.Dictionary" && arguments.len() == 1
                ));
            }
            CapabilityKind::ExternalData { .. } => {
                assert!(matches!(
                    &runtime.kind,
                    RuntimeCapabilityKind::ExternalData { source, .. } if source == "prices"
                ));
            }
            CapabilityKind::HostControl(_) => {
                assert!(matches!(
                    &runtime.kind,
                    RuntimeCapabilityKind::Custom { name, .. } if name == "vba.host_control"
                ));
            }
            _ => {}
        }
    }
    // Round-trip results including custom extension results.
    let append_request = CapabilityRequest::new(
        "a",
        CapabilityKind::Vfs(teburu_vba::VfsOperation::Append {
            path: "sandbox/a".to_string(),
            data: vec![1],
        }),
    );
    let result = capability_result_from_runtime(
        &append_request,
        &RuntimeCapabilityResult::Custom {
            value: InputValue::Integer(5),
        },
    )
    .expect("append result");
    assert_eq!(
        result,
        CapabilityResult::Vfs(teburu_vba::VfsResult::Written(5))
    );
    let stat_request = CapabilityRequest::new(
        "s",
        CapabilityKind::Vfs(teburu_vba::VfsOperation::Stat {
            path: "sandbox/a".to_string(),
        }),
    );
    let meta = capability_result_from_runtime(
        &stat_request,
        &RuntimeCapabilityResult::Custom {
            value: InputValue::Form(BTreeMap::from([
                ("is_dir".to_string(), InputValue::Bool(false)),
                ("len".to_string(), InputValue::Integer(12)),
                ("modified".to_string(), InputValue::Number(45000.5)),
            ])),
        },
    )
    .expect("stat result");
    assert_eq!(
        meta,
        CapabilityResult::Vfs(teburu_vba::VfsResult::Metadata {
            attributes: 0,
            is_dir: false,
            len: 12,
            modified: 45000.5
        })
    );
    let picker_request = CapabilityRequest::new(
        "p",
        CapabilityKind::FilePicker(teburu_vba::FilePickerRequest {
            mode: teburu_vba::FilePickerMode::Open,
            title: "Open".to_string(),
            initial_dir: None,
            media_types: Vec::new(),
            multi_select: true,
            max_bytes: None,
        }),
    );
    assert_eq!(
        capability_result_from_runtime(
            &picker_request,
            &RuntimeCapabilityResult::Custom {
                value: InputValue::Text("sandbox/a\nsandbox/b".to_string())
            }
        )
        .expect("picker"),
        CapabilityResult::FilePicker(vec!["sandbox/a".to_string(), "sandbox/b".to_string()])
    );
    // Denied/failed/timeout mapping.
    let denied = capability_result_from_runtime(
        &picker_request,
        &RuntimeCapabilityResult::Denied {
            reason: "policy".to_string(),
        },
    )
    .expect("denied");
    assert!(matches!(denied, CapabilityResult::Denied { .. }));
    // Bad HTTP method fails translation.
    let bad_http = CapabilityRequest::new(
        "bad",
        CapabilityKind::Http(HttpRequest {
            method: "TRACE".to_string(),
            url: "https://example.com".to_string(),
            headers: BTreeMap::new(),
            body: None,
            timeout_ms: None,
            follow_redirects: false,
        }),
    );
    assert!(capability_request_to_runtime("bad", &bad_http, None).is_err());
}

#[test]
fn message_event_and_diagnostic_conversions_are_deterministic() {
    let message = VbaMessage {
        prompt: "Hi?".to_string(),
        buttons: 3, // Yes/No/Cancel
        title: "T".to_string(),
        kind: 16, // Critical
    };
    let event = vba_message_to_event(&message);
    assert_eq!(event.text, "Hi?");
    assert_eq!(event.title.as_deref(), Some("T"));
    assert_eq!(event.buttons.len(), 3);
    assert_eq!(event.buttons[2].id, "cancel");
    assert_eq!(event.severity, teburu_core::Severity::Error);
    assert_eq!(event.icon, teburu_runtime::request::MessageIcon::Error);

    let report = ExecutionReport {
        state: SessionState::Failed,
        result: None,
        error: Some(teburu_vba::RuntimeError::FuelExhausted { limit: 10 }),
        steps: 10,
        events: Vec::new(),
        pending: None,
        resumes: 0,
    };
    let diagnostics = report_diagnostics(&report);
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code, "vba.runtime.fuel_exhausted");
    assert_eq!(
        diagnostics[0].category,
        teburu_core::DiagnosticCategory::Limit
    );
    let diagnostic = runtime_error_to_diagnostic(&teburu_vba::RuntimeError::Unsupported {
        code: "vba.capability.timeout",
        feature: "http".to_string(),
        detail: "timeout".to_string(),
    });
    assert_eq!(
        diagnostic.category,
        teburu_core::DiagnosticCategory::Capability
    );
}
