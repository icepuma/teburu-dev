use super::*;

#[test]
fn protocol_input_values_roundtrip_all_variants() {
    let mut form = BTreeMap::new();
    form.insert("name".to_owned(), InputValue::Text("Ada".to_owned()));
    form.insert("count".to_owned(), InputValue::Integer(3));
    let matrix = Matrix::new(
        2,
        2,
        vec![
            InputValue::Number(1.5),
            InputValue::Bool(true),
            InputValue::Empty,
            InputValue::Error(ExcelError::Div0),
        ],
    )
    .expect("matrix");
    let values = vec![
        InputValue::Empty,
        InputValue::Number(-0.0),
        InputValue::Number(1.25),
        InputValue::Integer(-42),
        InputValue::Bool(true),
        InputValue::Text("héllo".to_owned()),
        InputValue::Date(date(2026, 12, 15)),
        InputValue::DateTime(date(2026, 12, 15), time(13, 45, 30)),
        InputValue::Error(ExcelError::Spill),
        InputValue::Matrix(matrix),
        InputValue::Form(form),
        InputValue::Blob(
            BlobValue::new("data.bin", vec![0, 1, 2, 255])
                .with_media_type("application/octet-stream"),
        ),
    ];
    for value in values {
        let json = encode_input_value_json(&value).expect("encode input value");
        let parsed = parse_str(&json, &Default::default()).expect("parse");
        assert_eq!(
            parsed
                .as_object()
                .and_then(|object| object.get("schema"))
                .and_then(JsonValue::as_str),
            Some(INPUT_VALUE_SCHEMA_ID)
        );
        if matches!(value, InputValue::Number(number) if number == 0.0) {
            assert!(
                json.contains("\"value\":0.0"),
                "float zero must be exact: {json}"
            );
        }
        let decoded = decode_input_value_json(&json).expect("decode input value");
        if let InputValue::Number(number) = value {
            assert!(
                matches!(decoded, InputValue::Number(other) if other == number || number == 0.0 && other == 0.0)
            );
        } else {
            assert_eq!(decoded, value);
        }
        assert_eq!(encode_input_value_json(&decoded).expect("re-encode"), json);
    }
}

#[test]
fn protocol_output_values_roundtrip_all_variants() {
    let values = vec![
        OutputValue::Empty,
        OutputValue::Number(0.0),
        OutputValue::Integer(7),
        OutputValue::Bool(false),
        OutputValue::Text("text".to_owned()),
        OutputValue::Date(date(2024, 2, 29)),
        OutputValue::DateTime(date(2024, 2, 29), time(0, 0, 1)),
        OutputValue::Error(ExcelError::Ref),
        OutputValue::Matrix(
            Matrix::new(
                1,
                2,
                vec![OutputValue::Number(2.0), OutputValue::Error(ExcelError::Na)],
            )
            .expect("matrix"),
        ),
    ];
    for value in values {
        let json = encode_output_value_json(&value).expect("encode output");
        let parsed = parse_str(&json, &Default::default()).expect("parse");
        assert_eq!(
            parsed
                .as_object()
                .and_then(|object| object.get("schema"))
                .and_then(JsonValue::as_str),
            Some(OUTPUT_VALUE_SCHEMA_ID)
        );
        let decoded = decode_output_value_json(&json).expect("decode output");
        assert_eq!(decoded, value);
        assert_eq!(encode_output_value_json(&decoded).expect("re-encode"), json);
    }
}

#[test]
fn protocol_input_requests_and_responses_roundtrip() {
    let request = InputRequest::new(
        "ask_name",
        InputSpec::prompt_titled("full_name", "Welcome", "Enter your name")
            .with_constraints(BindingConstraints::new().with_min_length(1)),
    )
    .with_origin("workflow:greeting");
    let json = encode_input_request_json(&request).expect("encode request");
    let decoded = decode_input_request_json(&json).expect("decode request");
    assert_eq!(decoded, request);
    assert_eq!(
        encode_input_request_json(&decoded).expect("re-encode"),
        json
    );
    assert_eq!(
        decode_input_request_json_bytes(json.as_bytes()).expect("bytes"),
        request
    );

    let mut fields = BTreeMap::new();
    fields.insert("name".to_owned(), InputValue::Text("Ada".to_owned()));
    let response = InputResponse::new("ask_name", InputValue::Form(fields));
    let json = encode_input_response_json(&response).expect("encode response");
    let decoded = decode_input_response_json(&json).expect("decode response");
    assert_eq!(decoded, response);
    assert_eq!(
        encode_input_response_json(&decoded).expect("re-encode"),
        json
    );
}

#[test]
fn protocol_capability_requests_roundtrip_all_kinds() {
    let policy = CapabilityPolicy::new()
        .with_allowlist(["example.com", "/workspace"])
        .with_require_consent(false)
        .with_max_bytes(1024)
        .with_timeout_ms(5000)
        .with_allow_redirects(true);
    let requests = vec![
        CapabilityRequest::new(
            "vfs_read",
            CapabilityKind::Vfs(VfsOperation::Read {
                path: "/workspace/input.txt".to_owned(),
            }),
        ),
        CapabilityRequest::new(
            "vfs_write",
            CapabilityKind::Vfs(VfsOperation::Write {
                path: "/workspace/out.bin".to_owned(),
                data: vec![1, 2, 3],
            }),
        ),
        CapabilityRequest::new(
            "vfs_exists",
            CapabilityKind::Vfs(VfsOperation::Exists {
                path: "/workspace/a".to_owned(),
            }),
        ),
        CapabilityRequest::new(
            "vfs_list",
            CapabilityKind::Vfs(VfsOperation::List {
                path: "/workspace".to_owned(),
            }),
        ),
        CapabilityRequest::new(
            "vfs_dir",
            CapabilityKind::Vfs(VfsOperation::CreateDir {
                path: "/workspace/new".to_owned(),
            }),
        ),
        CapabilityRequest::new(
            "vfs_remove",
            CapabilityKind::Vfs(VfsOperation::Remove {
                path: "/workspace/a".to_owned(),
            }),
        ),
        CapabilityRequest::new(
            "http",
            CapabilityKind::Http(
                HttpRequestSpec::new(HttpMethod::Post, "https://example.com/api")
                    .with_header("X-Test", "1")
                    .with_body(b"body".to_vec())
                    .with_timeout_ms(1000)
                    .with_follow_redirects(true),
            ),
        ),
        CapabilityRequest::new(
            "env",
            CapabilityKind::EnvironmentLookup {
                name: "MODE".to_owned(),
            },
        ),
        CapabilityRequest::new(
            "clip_read_text",
            CapabilityKind::Clipboard(ClipboardOperation::ReadText),
        ),
        CapabilityRequest::new(
            "clip_write_text",
            CapabilityKind::Clipboard(ClipboardOperation::WriteText {
                text: "hello".to_owned(),
            }),
        ),
        CapabilityRequest::new(
            "clip_read_bytes",
            CapabilityKind::Clipboard(ClipboardOperation::ReadBytes),
        ),
        CapabilityRequest::new(
            "clip_write_bytes",
            CapabilityKind::Clipboard(ClipboardOperation::WriteBytes {
                data: vec![9, 8, 7],
            }),
        ),
        CapabilityRequest::new(
            "host_obj",
            CapabilityKind::HostObject {
                class: "Scripting.Dictionary".to_owned(),
                arguments: vec![InputValue::Text("key".to_owned()), InputValue::Integer(1)],
            },
        ),
        CapabilityRequest::new(
            "external",
            CapabilityKind::ExternalData {
                source: "linked-data".to_owned(),
                query: Some("SELECT 1".to_owned()),
            },
        ),
        CapabilityRequest::new(
            "custom",
            CapabilityKind::Custom {
                name: "demo".to_owned(),
                parameters: BTreeMap::from([("k".to_owned(), "v".to_owned())]),
            },
        ),
    ];
    for mut request in requests {
        request.policy = policy.clone();
        request.description = "capability description".to_owned();
        request.origin = Some("workflow:demo".to_owned());
        let json = encode_capability_request_json(&request).expect("encode cap request");
        let decoded = decode_capability_request_json(&json).expect("decode cap request");
        assert_eq!(decoded, request);
        assert_eq!(
            encode_capability_request_json(&decoded).expect("re-encode"),
            json
        );
        assert_eq!(
            decode_capability_request_json_bytes(json.as_bytes()).expect("bytes"),
            request
        );
    }
}

#[test]
fn protocol_capability_results_roundtrip_all_kinds() {
    let results = vec![
        CapabilityResult::Vfs(VfsResult::Data(vec![1, 2, 3])),
        CapabilityResult::Vfs(VfsResult::Exists(true)),
        CapabilityResult::Vfs(VfsResult::Listing(vec!["a".to_owned(), "b".to_owned()])),
        CapabilityResult::Vfs(VfsResult::Written { bytes: 3 }),
        CapabilityResult::Vfs(VfsResult::Created),
        CapabilityResult::Vfs(VfsResult::Removed),
        CapabilityResult::Vfs(VfsResult::Ok),
        CapabilityResult::Http(
            HttpResponse::new(200, b"ok".to_vec())
                .with_header("Content-Type", "text/plain")
                .with_final_url("https://example.com/final"),
        ),
        CapabilityResult::EnvironmentLookup {
            value: Some("production".to_owned()),
        },
        CapabilityResult::EnvironmentLookup { value: None },
        CapabilityResult::Clipboard {
            text: Some("clip".to_owned()),
            bytes: Some(vec![1, 2]),
        },
        CapabilityResult::HostObject {
            handle: "obj:dict".to_owned(),
            properties: BTreeMap::from([("k".to_owned(), "v".to_owned())]),
        },
        CapabilityResult::ExternalData {
            payload: b"payload".to_vec(),
        },
        CapabilityResult::Custom {
            value: InputValue::Form(BTreeMap::from([("k".to_owned(), InputValue::Integer(1))])),
        },
        CapabilityResult::Denied {
            reason: "policy".to_owned(),
        },
        CapabilityResult::Failed {
            message: "failure".to_owned(),
        },
        CapabilityResult::Timeout {
            message: "timeout".to_owned(),
        },
    ];
    for result in results {
        let json = encode_capability_result_json(&result).expect("encode cap result");
        let decoded = decode_capability_result_json(&json).expect("decode cap result");
        assert_eq!(decoded, result);
        assert_eq!(
            encode_capability_result_json(&decoded).expect("re-encode"),
            json
        );
        assert_eq!(
            decode_capability_result_json_bytes(json.as_bytes()).expect("bytes"),
            result
        );
    }
}

#[test]
fn protocol_message_events_forms_and_validation_rejections() {
    let message = MessageEvent::warning("careful")
        .with_title("Title")
        .with_buttons([
            MessageButton::new("ok", "OK"),
            MessageButton::new("cancel", "Cancel"),
        ])
        .with_icon(MessageIcon::Warning)
        .with_render_hint("toast");
    let json = encode_message_event_json(&message).expect("encode message");
    let decoded = decode_message_event_json(&json).expect("decode message");
    assert_eq!(decoded, message);
    assert_eq!(
        encode_message_event_json(&decoded).expect("re-encode"),
        json
    );

    let form = FormSpec::new("Details")
        .with_field(FormFieldSpec::new("name", "Name", BindingType::Text))
        .with_labels("OK", "Cancel");
    let json = encode_form_spec_json(&form).expect("encode form");
    assert_eq!(decode_form_spec_json(&json).expect("decode form"), form);

    let mut value = parse_str(&json, &Default::default()).expect("parse");
    value
        .as_object_mut()
        .expect("object")
        .insert("extra".to_owned(), JsonValue::Null);
    let error = decode_form_spec_json(&serde_json::to_string(&value).expect("json"))
        .expect_err("unknown field");
    assert!(matches!(error, RuntimeWireError::Json { .. }));

    let unknown_kind = r#"{"schema":"teburu.runtime.protocol.v1","schema_version":1,"payload":{"kind":"telepathy"}}"#;
    assert!(decode_input_spec_json(unknown_kind).is_err());

    let newer = json.replacen("\"schema_version\":1", "\"schema_version\":2", 1);
    assert!(matches!(
        decode_form_spec_json(&newer).expect_err("newer protocol"),
        RuntimeWireError::UnsupportedSchemaVersion { found: 2, .. }
    ));

    let wrong_schema = json.replacen(PROTOCOL_SCHEMA_ID, "teburu.runtime.protocol.v2", 1);
    assert!(matches!(
        decode_form_spec_json(&wrong_schema).expect_err("wrong schema"),
        RuntimeWireError::UnsupportedSchema { .. }
    ));
}

#[test]
fn protocol_invalid_values_blobs_and_definitions_rejected() {
    let bad_blob = r#"{"schema":"teburu.runtime.input-value.v1","schema_version":1,"payload":{"kind":"blob","name":"x","media_type":null,"data_base64":"not-base64!"}}"#;
    assert!(matches!(
        decode_input_value_json(bad_blob).expect_err("bad base64"),
        RuntimeWireError::Base64 { .. }
    ));

    assert!(matches!(
        encode_input_value_json(&InputValue::Number(f64::NAN)).expect_err("nan"),
        RuntimeWireError::NonFiniteNumber { .. }
    ));
    assert!(matches!(
        encode_output_value_json(&OutputValue::Number(f64::INFINITY)).expect_err("inf"),
        RuntimeWireError::NonFiniteNumber { .. }
    ));

    let bad_errors = r##"{"schema":"teburu.runtime.input-value.v1","schema_version":1,"payload":{"kind":"error","value":"#NOTREAL!"}}"##;
    assert!(matches!(
        decode_input_value_json(bad_errors).expect_err("bad error"),
        RuntimeWireError::InvalidValue { .. }
    ));

    let bad_spec = r#"{"schema":"teburu.runtime.protocol.v1","schema_version":1,"payload":{"name":"x","kind":{"kind":"typed_value"},"value_type":{"kind":"matrix","element":{"kind":"number"}},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"required":true,"description":""}}"#;
    assert!(matches!(
        decode_input_spec_json(bad_spec).expect_err("matrix scalar"),
        RuntimeWireError::InvalidValue { .. }
    ));

    let invalid_matrix = r#"{"schema":"teburu.runtime.input-value.v1","schema_version":1,"payload":{"kind":"matrix","rows":2,"cols":2,"values":[{"kind":"empty"}]}}"#;
    assert!(decode_input_value_json(invalid_matrix).is_err());
}

#[test]
fn session_export_roundtrips_with_pending_protocol_metadata() {
    let mut inputs = BTreeMap::new();
    inputs.insert("quantity".to_owned(), InputValue::Number(42.0));
    inputs.insert(
        "grid".to_owned(),
        InputValue::matrix_from_rows(vec![vec![InputValue::Integer(1), InputValue::Integer(2)]])
            .expect("matrix"),
    );
    let mut outputs = BTreeMap::new();
    outputs.insert("total".to_owned(), OutputValue::Number(84.0));
    let mut workflow_outputs = BTreeMap::new();
    workflow_outputs.insert("greeting".to_owned(), OutputValue::Text("hi".to_owned()));
    let export = SessionExport {
        state: SessionState::InputRequired,
        inputs,
        outputs,
        pending_inputs: vec![RequestId::new("ask_name")],
        pending_capabilities: vec![RequestId::new("fetch")],
        messages: vec![MessageEvent::info("waiting").with_title("Prompt")],
        workflow_outputs,
        diagnostics: vec![Diagnostic::warning(
            "TB-REQ-003",
            DiagnosticCategory::Runtime,
            "input required",
            DiagnosticLocation::input("full_name"),
        )],
        base_revision: Revision::new(7),
        working_revision: Revision::new(8),
        dirty: false,
    };
    let json = encode_session_export_json(&export).expect("encode session export");
    let parsed = parse_str(&json, &Default::default()).expect("parse");
    assert_eq!(
        parsed
            .as_object()
            .and_then(|object| object.get("schema"))
            .and_then(JsonValue::as_str),
        Some(SESSION_EXPORT_SCHEMA_ID)
    );
    let decoded = decode_session_export_json(&json).expect("decode session export");
    assert_eq!(decoded, export);
    assert_eq!(
        encode_session_export_json(&decoded).expect("re-encode"),
        json
    );
    let dto = SessionExportDto::from_json_str(&json).expect("dto");
    assert_eq!(dto.to_export().expect("domain"), export);
    assert_eq!(
        decode_session_export_json_bytes(json.as_bytes()).expect("bytes"),
        export
    );
}

#[test]
fn session_snapshot_capture_decode_and_summary_roundtrip() {
    let mut runtime = quote_runtime();
    runtime
        .set_input("quantity", InputValue::Number(5.0))
        .expect("input");
    runtime
        .set_cell_input("Sheet1", addr("A2"), InputValue::Number(3.0))
        .expect("cell input");
    runtime.recalculate().expect("recalc");

    let json = encode_session_snapshot_json(&runtime).expect("snapshot json");
    let parsed = parse_str(&json, &Default::default()).expect("parse");
    assert_eq!(
        parsed
            .as_object()
            .and_then(|object| object.get("schema"))
            .and_then(JsonValue::as_str),
        Some(SESSION_SNAPSHOT_SCHEMA_ID)
    );
    let dto = decode_session_snapshot_json(&json).expect("decode snapshot");
    assert_eq!(dto.state, teburu_wire::runtime::SessionStateDto::Ready);
    assert_eq!(dto.base_revision, runtime.base_revision().get());
    assert_eq!(dto.working_revision, runtime.revision().get());
    assert!(dto.outputs.is_some());
    assert_eq!(dto.inputs.len(), 1);
    assert_eq!(dto.direct_inputs.len(), 1);
    assert_eq!(
        dto.output_cell_value("total"),
        Some(OutputValue::Number(15.0))
    );
    assert_eq!(
        encode_session_snapshot_json_bytes(&runtime).expect("bytes"),
        json.as_bytes()
    );
    let reencoded = dto.to_canonical_json_string().expect("reencode snapshot");
    assert_eq!(reencoded, json);

    let summary = SessionSummaryDto::capture(&runtime).expect("summary");
    assert_eq!(summary.input_count, 1);
    assert_eq!(summary.output_count, 1);
    assert_eq!(summary.pending_input_count, 0);
    let summary_json = encode_session_summary_json(&runtime).expect("summary json");
    let parsed = parse_str(&summary_json, &Default::default()).expect("parse");
    assert_eq!(
        parsed
            .as_object()
            .and_then(|object| object.get("schema"))
            .and_then(JsonValue::as_str),
        Some(SESSION_SUMMARY_SCHEMA_ID)
    );
    assert_eq!(
        decode_session_summary_json(&summary_json).expect("decode summary"),
        summary
    );
    assert_eq!(
        decode_session_summary_json_bytes(summary_json.as_bytes()).expect("bytes"),
        summary
    );
    assert_eq!(
        summary
            .to_canonical_json_string()
            .expect("summary reencode"),
        summary_json
    );
}
