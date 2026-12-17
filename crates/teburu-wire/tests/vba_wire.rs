//! VBA wire schema tests (`teburu.vba.*.v1`): canonical JSON, fail-closed
//! decoding, version refusal, limits, protocol/state conversions, and
//! deterministic round-trips.

use std::collections::BTreeMap;

use teburu_vba::{
    CapabilityKind, CapabilityPolicy, CapabilityRequest, CapabilityResult, ClipboardData,
    ClipboardOperation, DeferAllHost, EventLimits, ExecutionEvent, ExecutionLimits,
    ExecutionReport, FixtureModule, FormFieldSpec, FormFieldType, FormFieldValidation,
    FormResponse, FormSpec, HostControlOperation, HostObjectRequest, HttpRequest, HttpResponse,
    InteractionReply, NetworkEffect, PendingInteraction, PendingInteractionKind, PendingRequest,
    Program, RequestKind, SessionState, VbaInputRequest, VbaInventory, VbaMessage, VbaProject,
    VbaProjectBuilder, VbaSession,
};
use teburu_wire::base64;
use teburu_wire::json::JsonLimits;
use teburu_wire::runtime::{RuntimeWireError, RuntimeWireLimits};
use teburu_wire::vba::*;

fn form_spec() -> FormSpec {
    FormSpec {
        name: "OrderForm".to_string(),
        title: "Order".to_string(),
        description: "Enter order".to_string(),
        fields: vec![FormFieldSpec {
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
            events: vec!["Change".to_string()],
            control_type: "TextBox".to_string(),
        }],
        submit_label: "OK".to_string(),
        cancel_label: "Cancel".to_string(),
        max_response_bytes: Some(1024),
    }
}

fn sample_pending() -> PendingInteraction {
    PendingInteraction {
        id: "req-1".to_string(),
        kind: PendingInteractionKind::Capability(CapabilityRequest {
            id: "req-1".to_string(),
            kind: CapabilityKind::Vfs(teburu_vba::VfsOperation::Write {
                path: "sandbox/out.txt".to_string(),
                data: b"hello".to_vec(),
            }),
            policy: CapabilityPolicy::allow(["sandbox"]).requiring_consent(),
            description: "write file".to_string(),
            origin: Some("Module1.Main".to_string()),
        }),
        summary: PendingRequest::new("req-1", RequestKind::Capability, "write file", "vfs:req-1"),
    }
}

#[test]
fn pending_interaction_protocol_roundtrip_and_canonical_json() {
    for pending in [
        sample_pending(),
        PendingInteraction {
            id: "req-1".to_string(),
            kind: PendingInteractionKind::Input(VbaInputRequest {
                prompt: "Name?".to_string(),
                title: "Greeting".to_string(),
                default_value: "Ada".to_string(),
                kind: 0,
            }),
            summary: PendingRequest::new("req-1", RequestKind::Input, "Name?", "inputbox"),
        },
        PendingInteraction {
            id: "req-1".to_string(),
            kind: PendingInteractionKind::Message(VbaMessage {
                prompt: "Continue?".to_string(),
                buttons: 4,
                title: "Confirm".to_string(),
                kind: 64,
            }),
            summary: PendingRequest::new("req-1", RequestKind::Message, "Continue?", "msgbox"),
        },
    ] {
        let dto = pending_interaction_to_dto(&pending).expect("dto");
        let json = encode_vba_pending_interaction_json(&dto).expect("encode");
        let limits = RuntimeWireLimits::DEFAULT;
        let decoded = decode_vba_pending_interaction_json(&json, &limits).expect("decode");
        assert_eq!(decoded, dto);
        let domain = pending_interaction_from_dto(&decoded).expect("domain");
        assert_eq!(domain, pending);
        // Encoding again produces identical canonical bytes.
        let json2 = encode_vba_pending_interaction_json(&decoded).expect("encode2");
        assert_eq!(json, json2);
        let parsed = teburu_wire::json::parse_str(&json, &JsonLimits::DEFAULT).expect("parse");
        assert_eq!(
            teburu_wire::json::to_canonical_string_exact(&parsed).expect("canonical"),
            json
        );
        assert!(json.contains("\"schema\":\"teburu.vba.protocol.v1\""));
    }
}

#[test]
fn capability_kinds_and_results_roundtrip_all_variants() {
    let sample_requests = vec![
        CapabilityRequest {
            id: "attrs".into(),
            kind: CapabilityKind::Vfs(teburu_vba::VfsOperation::SetAttributes {
                path: "sandbox/a".into(),
                attributes: 35,
            }),
            policy: CapabilityPolicy::default(),
            description: "attributes".into(),
            origin: None,
        },
        CapabilityRequest {
            id: "c1".to_string(),
            kind: CapabilityKind::Vfs(teburu_vba::VfsOperation::Append {
                path: "sandbox/a".to_string(),
                data: vec![1, 2, 3],
            }),
            policy: CapabilityPolicy::default(),
            description: "append".to_string(),
            origin: None,
        },
        CapabilityRequest {
            id: "c2".to_string(),
            kind: CapabilityKind::Http(HttpRequest {
                method: "POST".to_string(),
                url: "https://example.com/x".to_string(),
                headers: BTreeMap::from([("X-Test".to_string(), "1".to_string())]),
                body: Some(b"payload".to_vec()),
                timeout_ms: Some(500),
                follow_redirects: true,
            }),
            policy: CapabilityPolicy::allow(["example.com"]),
            description: "http".to_string(),
            origin: Some("Module1".to_string()),
        },
        CapabilityRequest {
            id: "c3".to_string(),
            kind: CapabilityKind::EnvironmentLookup {
                name: "MODE".to_string(),
            },
            policy: CapabilityPolicy::default(),
            description: "env".to_string(),
            origin: None,
        },
        CapabilityRequest {
            id: "c4".to_string(),
            kind: CapabilityKind::Clipboard(ClipboardOperation::WriteBytes(vec![4, 5])),
            policy: CapabilityPolicy::default(),
            description: "clip".to_string(),
            origin: None,
        },
        CapabilityRequest {
            id: "c5".to_string(),
            kind: CapabilityKind::FilePicker(teburu_vba::FilePickerRequest {
                mode: teburu_vba::FilePickerMode::Open,
                title: "Pick".to_string(),
                initial_dir: None,
                media_types: vec![".txt".to_string()],
                multi_select: true,
                max_bytes: Some(100),
            }),
            policy: CapabilityPolicy::default(),
            description: "picker".to_string(),
            origin: None,
        },
        CapabilityRequest {
            id: "c6".to_string(),
            kind: CapabilityKind::FormShow {
                name: "OrderForm".to_string(),
                spec: form_spec(),
            },
            policy: CapabilityPolicy::default(),
            description: "form".to_string(),
            origin: None,
        },
        CapabilityRequest {
            id: "c7".to_string(),
            kind: CapabilityKind::HostObject(HostObjectRequest {
                prog_id: "Scripting.Dictionary".to_string(),
                arguments: vec!["x".to_string()],
            }),
            policy: CapabilityPolicy::default(),
            description: "host".to_string(),
            origin: None,
        },
        CapabilityRequest {
            id: "c8".to_string(),
            kind: CapabilityKind::ExternalData {
                source: "prices".to_string(),
                query: Some("A1".to_string()),
            },
            policy: CapabilityPolicy::default(),
            description: "ext".to_string(),
            origin: None,
        },
        CapabilityRequest {
            id: "c9".to_string(),
            kind: CapabilityKind::HostControl(HostControlOperation::Wait { milliseconds: 25 }),
            policy: CapabilityPolicy::default(),
            description: "wait".to_string(),
            origin: None,
        },
    ];
    for request in sample_requests {
        let dto = capability_request_to_dto(&request).expect("dto");
        let json = encode_vba_capability_request_json(&dto).expect("encode");
        let decoded =
            decode_vba_capability_request_json(&json, &RuntimeWireLimits::DEFAULT).expect("decode");
        let domain = capability_request_from_dto(&decoded).expect("domain");
        assert_eq!(domain, request, "request roundtrip for {}", request.id);
    }

    let sample_results = vec![
        CapabilityResult::Vfs(teburu_vba::VfsResult::Data(vec![1, 2, 3])),
        CapabilityResult::Vfs(teburu_vba::VfsResult::Exists(true)),
        CapabilityResult::Vfs(teburu_vba::VfsResult::Listing(vec!["a".to_string()])),
        CapabilityResult::Vfs(teburu_vba::VfsResult::Written(5)),
        CapabilityResult::Vfs(teburu_vba::VfsResult::Ok),
        CapabilityResult::Vfs(teburu_vba::VfsResult::Metadata {
            attributes: 35,
            is_dir: false,
            len: 42,
            modified: 45000.5,
        }),
        CapabilityResult::Vfs(teburu_vba::VfsResult::Path("sandbox".to_string())),
        CapabilityResult::Http(HttpResponse {
            status: 200,
            headers: BTreeMap::from([("Content-Type".to_string(), "text/plain".to_string())]),
            body: b"ok".to_vec(),
            final_url: Some("https://example.com/final".to_string()),
        }),
        CapabilityResult::Environment(Some("prod".to_string())),
        CapabilityResult::Environment(None),
        CapabilityResult::Clipboard(ClipboardData {
            text: Some("clip".to_string()),
            bytes: Some(vec![9]),
        }),
        CapabilityResult::FilePicker(vec!["sandbox/a.txt".to_string()]),
        CapabilityResult::Form(FormResponse {
            values: BTreeMap::from([("Quantity".to_string(), "5".to_string())]),
            cancelled: false,
        }),
        CapabilityResult::HostObject {
            handle: "obj:1".to_string(),
            properties: BTreeMap::from([("x".to_string(), "y".to_string())]),
        },
        CapabilityResult::ExternalData(vec![7, 8]),
        CapabilityResult::HostControl,
        CapabilityResult::Denied {
            code: "vba.capability.denied".to_string(),
            detail: "no".to_string(),
        },
        CapabilityResult::Failed {
            detail: "failed".to_string(),
        },
        CapabilityResult::Timeout {
            detail: "timed out".to_string(),
        },
        CapabilityResult::Cancelled,
    ];
    for result in sample_results {
        let dto = capability_result_to_dto(&result).expect("dto");
        let json = encode_vba_capability_result_json(&dto).expect("encode");
        let decoded =
            decode_vba_capability_result_json(&json, &RuntimeWireLimits::DEFAULT).expect("decode");
        let domain = capability_result_from_dto(&decoded).expect("domain");
        assert_eq!(domain, result);
    }
}

#[test]
fn replies_forms_messages_and_execution_events_roundtrip() {
    let replies = vec![
        InteractionReply::Input("Ada".to_string()),
        InteractionReply::Message(6),
        InteractionReply::Capability(CapabilityResult::Environment(Some("x".to_string()))),
        InteractionReply::Cancelled,
        InteractionReply::Denied {
            code: "vba.capability.declined".to_string(),
            detail: "declined".to_string(),
        },
        InteractionReply::Timeout {
            detail: "timeout".to_string(),
        },
    ];
    for reply in replies {
        let dto = interaction_reply_to_dto(&reply).expect("dto");
        let json = encode_vba_interaction_reply_json(&dto).expect("encode");
        let decoded =
            decode_vba_interaction_reply_json(&json, &RuntimeWireLimits::DEFAULT).expect("decode");
        assert_eq!(interaction_reply_from_dto(&decoded).expect("domain"), reply);
    }

    let spec = form_spec();
    let dto = form_spec_to_dto(&spec).expect("form dto");
    let json = encode_vba_form_spec_json(&dto).expect("encode");
    let decoded = decode_vba_form_spec_json(&json, &RuntimeWireLimits::DEFAULT).expect("decode");
    assert_eq!(form_spec_from_dto(&decoded).expect("form domain"), spec);
    let domain_json = encode_vba_form_spec_domain_json(&spec).expect("domain encode");
    assert_eq!(
        decode_vba_form_spec_domain_json(&domain_json, &RuntimeWireLimits::DEFAULT)
            .expect("domain dec"),
        spec
    );

    let message = VbaMessage {
        prompt: "Hi?".to_string(),
        buttons: 4,
        title: "T".to_string(),
        kind: 48,
    };
    let dto = message_to_dto(&message);
    let json = encode_vba_message_json(&dto).expect("encode");
    let decoded = decode_vba_message_json(&json, &RuntimeWireLimits::DEFAULT).expect("decode");
    assert_eq!(message_from_dto(&decoded).expect("message"), message);

    let events = vec![
        ExecutionEvent::Message {
            prompt: "Hi".to_string(),
            buttons: 1,
            kind: 64,
            title: "T".to_string(),
            response: Some(1),
        },
        ExecutionEvent::Prompt {
            prompt: "Name?".to_string(),
            title: "Title".to_string(),
            default_value: "Ada".to_string(),
        },
        ExecutionEvent::FormShown {
            form: "OrderForm".to_string(),
            spec: Box::new(spec.clone()),
        },
        ExecutionEvent::FormResult {
            form: "OrderForm".to_string(),
            cancelled: false,
        },
        ExecutionEvent::File(teburu_vba::FileEffect {
            kind: teburu_vba::FileEffectKind::Copy,
            path: "sandbox/b".to_string(),
            source: Some("sandbox/a".to_string()),
            bytes: 3,
        }),
        ExecutionEvent::Network(NetworkEffect {
            method: "GET".to_string(),
            url: "https://example.com".to_string(),
            final_url: None,
            status: 200,
            request_bytes: 0,
            response_bytes: 2,
            redirects: 0,
        }),
        ExecutionEvent::EnvironmentLookup {
            name: "MODE".to_string(),
            found: true,
        },
        ExecutionEvent::Clipboard {
            operation: "write_text",
            bytes: 5,
        },
        ExecutionEvent::FilePicker {
            selected: vec!["sandbox/a".to_string()],
        },
        ExecutionEvent::HostObjectCreated {
            prog_id: "Scripting.Dictionary".to_string(),
        },
        ExecutionEvent::HostControl {
            operation: "wait",
            milliseconds: 10,
        },
        ExecutionEvent::PolicyDenied {
            code: "vba.sandbox.shell_blocked".to_string(),
            detail: "denied".to_string(),
        },
    ];
    for event in &events {
        let dto = execution_event_to_dto(event).expect("event dto");
        let json = encode_vba_execution_event_json(&dto).expect("encode");
        let decoded =
            decode_vba_execution_event_json(&json, &RuntimeWireLimits::DEFAULT).expect("decode");
        assert_eq!(&execution_event_from_dto(&decoded).expect("event"), event);
    }
    let report = ExecutionReport {
        state: SessionState::Failed,
        result: None,
        error: Some(teburu_vba::RuntimeError::Unsupported {
            code: "vba.object.unrepresentable",
            feature: "Range.Interior".to_string(),
            detail: "not persisted".to_string(),
        }),
        steps: 42,
        events,
        pending: None,
        resumes: 1,
    };
    let json = encode_vba_execution_report_json(&report).expect("report json");
    let decoded = decode_vba_execution_report_json(&json).expect("decode report");
    let domain = execution_report_from_dto(&decoded.report, &RuntimeWireLimits::DEFAULT)
        .expect("report domain");
    assert_eq!(domain, report);
    assert_eq!(decoded.report.steps, 42);
    assert_eq!(decoded.report.diagnostics.len(), 1);
}

#[test]
fn snapshot_document_roundtrip_with_pending_prompt_and_journal() {
    let program = Program::from_source(
        "Function Ask() As String\n    Ask = InputBox(\"Name?\")\nEnd Function\n",
    )
    .expect("program");
    let host = DeferAllHost::default();
    let mut interpreter = teburu_vba::Interpreter::with_host(
        program,
        ExecutionLimits::default(),
        Box::new(host.clone()),
    );
    interpreter.enable_object_model();
    let mut session = VbaSession::new(interpreter);
    let outcome = session.start("Ask", &[]);
    match outcome {
        teburu_vba::SessionOutcome::InputRequired { .. } => {}
        other => panic!("expected pending prompt, got {other:?}"),
    }
    let state_snapshot = session.export_state();
    let limits = ExecutionLimits::default();
    let event_limits = EventLimits::default();
    let json =
        encode_vba_session_snapshot_json(&state_snapshot, &limits, &event_limits, &host, 1024)
            .expect("encode snapshot");
    assert!(json.contains("teburu.vba.session-snapshot.v1"));
    let dto = decode_vba_session_snapshot_json(&json).expect("decode dto");
    assert_eq!(dto.state, VbaSessionStateDto::InputRequired);
    assert_eq!(dto.journal.len(), 0);
    assert!(dto.pending.is_some());
    let restored_state =
        decode_vba_session_state_json(&json, &RuntimeWireLimits::DEFAULT).expect("decode state");
    assert_eq!(restored_state, state_snapshot);
    // Encode/decode/encode canonical stability.
    let json2 =
        encode_vba_session_snapshot_json(&restored_state, &limits, &event_limits, &host, 1024)
            .expect("re-encode");
    assert_eq!(json, json2);

    // Complete the original session and compare report state snapshot roundtrip.
    let id = session.pending().expect("pending").id.clone();
    let report = match session.provide_input(&id, "Ada").expect("resume") {
        teburu_vba::SessionOutcome::Completed(report) => report,
        other => panic!("expected completion, got {other:?}"),
    };
    assert_eq!(
        report.result,
        Some(teburu_vba::Value::String("Ada".to_string()))
    );
    let completed = session.export_state();
    let json = encode_vba_session_snapshot_json(&completed, &limits, &event_limits, &host, 1024)
        .expect("completed snapshot");
    let decoded = decode_vba_session_state_json(&json, &RuntimeWireLimits::DEFAULT)
        .expect("decode completed");
    assert_eq!(decoded, completed);
    assert_eq!(decoded.report.state, SessionState::Completed);
    assert_eq!(decoded.journal.len(), 1);
}

#[test]
fn inventory_document_roundtrip_lists_macros_udfs_forms_and_summary() {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Attribute VB_Name = \"Module1\"\r\n",
                "Public Sub RunMe(ByVal x As Long)\r\n",
                "End Sub\r\n",
                "Public Function Calc(ByVal a As Long, Optional ByVal b As Boolean) As Long\r\n",
                "    Calc = a\r\n",
                "End Function\r\n",
                "Private Sub Helper()\r\n",
                "End Sub\r\n",
            ),
        ))
        .with_module(FixtureModule::document(
            "ThisWorkbook",
            "Attribute VB_Name = \"ThisWorkbook\"\r\nPrivate Sub Workbook_Open()\r\nEnd Sub\r\n",
        ))
        .with_module(
            FixtureModule::form(
                "OrderForm",
                "Attribute VB_Name = \"OrderForm\"\r\nPrivate Sub UserForm_Initialize()\r\nEnd Sub\r\n",
            )
            .with_designer(concat!(
                "VERSION 5.00\r\n",
                "Begin {GUID} OrderForm\r\n",
                "   Caption = \"Order\"\r\n",
                "   Begin {GUID} TextBox\r\n",
                "      Name = \"Quantity\"\r\n",
                "      Caption = \"Quantity\"\r\n",
                "      ValueType = Integer\r\n",
                "   End\r\n",
                "End\r\n",
            )),
        )
        .build()
        .expect("project");
    let project = VbaProject::parse(&project_bytes).expect("parse");
    let program =
        Program::from_project(&project, &teburu_vba::ParserLimits::default()).expect("compile");
    let forms = teburu_vba::parse_project_forms(&project).expect("forms");
    let inventory = VbaInventory::from_project(&project, &program, &forms, true);
    assert_eq!(
        inventory
            .macro_names()
            .iter()
            .filter(|n| n.ends_with("RunMe"))
            .count(),
        1
    );
    assert!(inventory.udf_names().iter().any(|n| n == "Module1.Calc"));
    assert!(inventory.form_names().iter().any(|n| n == "OrderForm"));
    assert!(
        inventory
            .event_procedures
            .iter()
            .any(|e| e.name == "Workbook_Open")
    );
    let json = encode_vba_inventory_json(&inventory).expect("encode inventory");
    assert!(json.contains("teburu.vba.inventory.v1"));
    let dto = decode_vba_inventory_json(&json).expect("decode inventory");
    assert_eq!(dto.summary.macro_count, inventory.macros.len() as u64);
    assert_eq!(dto.summary.udf_count, inventory.udfs.len() as u64);
    assert_eq!(dto.summary.form_count, 1);
    assert_eq!(dto.summary.event_procedure_count, 2);
    let domain = dto.to_inventory().expect("domain inventory");
    assert_eq!(domain, inventory);
    assert_eq!(dto.to_canonical_json_string().expect("canonical"), json);
}

#[test]
fn fail_closed_unknown_fields_schema_versions_and_unknown_enum_variants() {
    let pending = pending_interaction_to_dto(&sample_pending()).expect("dto");
    let json = encode_vba_pending_interaction_json(&pending).expect("encode");
    let unknown_field = json.replacen("\"payload\":{", "\"payload\":{\"unexpected\":1,", 1);
    assert!(matches!(
        decode_vba_pending_interaction_json(&unknown_field, &RuntimeWireLimits::DEFAULT),
        Err(RuntimeWireError::Json { .. })
    ));
    let wrong_schema = json.replacen("teburu.vba.protocol.v1", "teburu.vba.protocol.v2", 1);
    assert!(matches!(
        decode_vba_pending_interaction_json(&wrong_schema, &RuntimeWireLimits::DEFAULT),
        Err(RuntimeWireError::UnsupportedSchema { .. })
    ));
    let future_version = json.replacen("\"schema_version\":1", "\"schema_version\":2", 1);
    assert!(matches!(
        decode_vba_pending_interaction_json(&future_version, &RuntimeWireLimits::DEFAULT),
        Err(RuntimeWireError::UnsupportedSchemaVersion { found: 2, .. })
    ));
    let zero_version = json.replacen("\"schema_version\":1", "\"schema_version\":0", 1);
    assert!(matches!(
        decode_vba_pending_interaction_json(&zero_version, &RuntimeWireLimits::DEFAULT),
        Err(RuntimeWireError::UnsupportedSchemaVersion { found: 0, .. })
    ));
    let bad_variant = json.replacen("\"kind\":\"capability\"", "\"kind\":\"magic\"", 1);
    assert!(
        decode_vba_pending_interaction_json(&bad_variant, &RuntimeWireLimits::DEFAULT).is_err()
    );

    let report = ExecutionReport {
        state: SessionState::Completed,
        result: Some(teburu_vba::Value::Long(5)),
        error: None,
        steps: 1,
        events: Vec::new(),
        pending: None,
        resumes: 0,
    };
    let report_json = encode_vba_execution_report_json(&report).expect("report json");
    let wrong_schema = report_json.replacen("teburu.vba.execution-report.v1", "other.v1", 1);
    assert!(matches!(
        decode_vba_execution_report_json(&wrong_schema),
        Err(RuntimeWireError::UnsupportedSchema { .. })
    ));
    let future = report_json.replacen("\"schema_version\":1", "\"schema_version\":9", 1);
    assert!(matches!(
        decode_vba_execution_report_json(&future),
        Err(RuntimeWireError::UnsupportedSchemaVersion { found: 9, .. })
    ));
    let unknown = report_json.replacen("\"report\":{", "\"report\":{\"extra\":true,", 1);
    assert!(matches!(
        decode_vba_execution_report_json(&unknown),
        Err(RuntimeWireError::Json { .. })
    ));
}

#[test]
fn malformed_json_limits_and_invalid_base64_are_rejected() {
    for malformed in [
        "",
        "{",
        "[]",
        "null",
        "{\"schema\":\"teburu.vba.protocol.v1\"}",
        "{}",
    ] {
        let result = decode_vba_pending_interaction_json(malformed, &RuntimeWireLimits::DEFAULT);
        assert!(result.is_err(), "malformed input accepted: {malformed:?}");
    }
    let dto = pending_interaction_to_dto(&sample_pending()).expect("dto");
    let json = encode_vba_pending_interaction_json(&dto).expect("encode");
    let small_json = RuntimeWireLimits {
        json: JsonLimits {
            max_input_bytes: 10,
            max_depth: 8,
        },
        ..RuntimeWireLimits::DEFAULT
    };
    assert!(matches!(
        decode_vba_pending_interaction_json(&json, &small_json),
        Err(RuntimeWireError::Json { .. })
    ));
    let small_base64 = RuntimeWireLimits {
        json: JsonLimits::DEFAULT,
        base64: teburu_wire::Base64Limits {
            max_encoded_bytes: 4,
            max_decoded_bytes: 2,
        },
    };
    assert!(matches!(
        decode_vba_pending_interaction_json(&json, &small_base64),
        Err(RuntimeWireError::Base64 { .. })
    ));
    // Malformed Base64 in a capability result DTO.
    let result_dto =
        capability_result_to_dto(&CapabilityResult::Vfs(teburu_vba::VfsResult::Data(vec![
            1, 2, 3,
        ])))
        .expect("result dto");
    let mut json = encode_vba_capability_result_json(&result_dto).expect("encode");
    let encoded = base64::encode(&[1, 2, 3]);
    assert!(json.contains(&encoded));
    json = json.replace(&encoded, "!!!!");
    assert!(matches!(
        decode_vba_capability_result_json(&json, &RuntimeWireLimits::DEFAULT),
        Err(RuntimeWireError::Base64 { .. })
    ));
    // Non-finite numbers cannot be encoded.
    let mut bad_report = ExecutionReport {
        state: SessionState::Completed,
        result: Some(teburu_vba::Value::Double(f64::INFINITY)),
        error: None,
        steps: 0,
        events: Vec::new(),
        pending: None,
        resumes: 0,
    };
    assert!(encode_vba_execution_report_json(&bad_report).is_err());
    bad_report.result = Some(teburu_vba::Value::Double(f64::NAN));
    assert!(encode_vba_execution_report_json(&bad_report).is_err());
}

#[test]
fn snapshot_validation_rejects_inconsistent_state_pending_and_reports() {
    let program =
        Program::from_source("Function Ask() As String\n    Ask = InputBox(\"Q\")\nEnd Function\n")
            .expect("program");
    let mut interpreter = teburu_vba::Interpreter::with_host(
        program,
        ExecutionLimits::default(),
        Box::new(DeferAllHost::default()),
    );
    interpreter.enable_object_model();
    let mut session = VbaSession::new(interpreter);
    let _ = session.start("Ask", &[]);
    let json = encode_vba_session_snapshot_json(
        &session.export_state(),
        &ExecutionLimits::default(),
        &EventLimits::default(),
        &DeferAllHost::default(),
        1024,
    )
    .expect("encode");
    // Waiting state without pending fails validation.
    let mut dto = decode_vba_session_snapshot_json(&json).expect("decode snapshot");
    let pending = dto.pending.clone();
    dto.pending = None;
    assert!(dto.validate().is_err());
    dto.pending = pending;
    // Report state mismatch fails validation.
    let mut bad_report_state = dto.clone();
    bad_report_state.report.state = VbaSessionStateDto::Failed;
    assert!(bad_report_state.validate().is_err());
    // Report pending absence mismatch fails validation.
    let mut bad_report_pending = dto.clone();
    bad_report_pending.report.pending = None;
    assert!(bad_report_pending.validate().is_err());
    // Unknown journal outcome/request mismatch fails validation.
    let mut bad_journal = dto.clone();
    bad_journal.journal.push(VbaJournalRecordDto {
        request: VbaInteractionRequestDto::Clock,
        outcome: VbaJournalOutcomeDto::Input {
            value: "x".to_string(),
        },
        events: Vec::new(),
    });
    assert!(bad_journal.validate().is_err());
    // Summary count mismatch in inventory DTO.
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard("Module1", "Sub S()\nEnd Sub\n"))
        .build()
        .expect("project");
    let project = VbaProject::parse(&project_bytes).expect("parse");
    let program =
        Program::from_project(&project, &teburu_vba::ParserLimits::default()).expect("compile");
    let inventory = VbaInventory::from_project(&project, &program, &[], true);
    let mut dto = VbaInventoryDto::from_inventory(&inventory).expect("inventory dto");
    dto.summary.macro_count = 99;
    assert!(dto.validate().is_err());
}

#[test]
fn domain_object_values_fail_closed_on_restore_and_roundtrip_scalars() {
    let values = vec![
        teburu_vba::Value::Empty,
        teburu_vba::Value::Null,
        teburu_vba::Value::Missing,
        teburu_vba::Value::Bool(true),
        teburu_vba::Value::Byte(7),
        teburu_vba::Value::Integer(-3),
        teburu_vba::Value::Long(1000),
        teburu_vba::Value::LongLong(10_000_000_000),
        teburu_vba::Value::LongPtr(-1),
        teburu_vba::Value::Single(1.5),
        teburu_vba::Value::Double(2.25),
        teburu_vba::Value::Currency(12345),
        teburu_vba::Value::Decimal(teburu_vba::Decimal::parse("12.34").unwrap()),
        teburu_vba::Value::Date(45000.5),
        teburu_vba::Value::String("hi".to_string()),
        teburu_vba::Value::Error(2007),
        teburu_vba::Value::Object(None),
    ];
    for value in values {
        let dto = vba_value_to_dto(&value).expect("dto");
        let restored = vba_value_from_dto(&dto).expect("restore");
        assert_eq!(restored, value);
    }
    let opaque = vba_value_to_dto(&teburu_vba::Value::Object(Some(
        teburu_vba::ObjectRef::HostObject(3),
    )))
    .expect("dto");
    assert!(vba_value_from_dto(&opaque).is_err());
    let array = teburu_vba::Value::Array(std::rc::Rc::new(std::cell::RefCell::new(
        teburu_vba::VbaArray {
            dims: vec![teburu_vba::ArrayDim { lower: 0, upper: 1 }],
            elements: vec![
                teburu_vba::Value::Long(1),
                teburu_vba::Value::String("x".to_string()),
            ],
            base_type: teburu_vba::VbaType::Variant,
        },
    )));
    let dto = vba_value_to_dto(&array).expect("array dto");
    assert_eq!(vba_value_from_dto(&dto).expect("array restore"), array);
}

#[test]
fn unknown_static_error_code_fails_closed_but_known_codes_roundtrip() {
    let error = teburu_vba::RuntimeError::Unsupported {
        code: "vba.object.r1c1_unsupported",
        feature: "Range.FormulaR1C1".to_string(),
        detail: "unsupported".to_string(),
    };
    let dto = runtime_error_to_dto(&error).expect("error dto");
    let json = encode_vba_execution_report_json(&ExecutionReport {
        state: SessionState::Failed,
        result: None,
        error: Some(error.clone()),
        steps: 1,
        events: Vec::new(),
        pending: None,
        resumes: 0,
    })
    .expect("report json");
    let decoded = decode_vba_execution_report_json(&json).expect("decode");
    assert_eq!(
        execution_report_from_dto(&decoded.report, &RuntimeWireLimits::DEFAULT)
            .expect("domain")
            .error,
        Some(error)
    );
    let mut unknown = dto;
    if let VbaRuntimeErrorDto::Unsupported { code, .. } = &mut unknown {
        *code = "vba.future.unknown_code".to_string();
    }
    assert!(runtime_error_from_dto(&unknown).is_err());
    let report = VbaExecutionReportDto {
        state: VbaSessionStateDto::Failed,
        result: None,
        error: Some(unknown),
        steps: 0,
        events: Vec::new(),
        pending: None,
        resumes: 0,
        diagnostics: Vec::new(),
    };
    let document = VbaExecutionReportDocumentDto {
        schema: "teburu.vba.execution-report.v1".to_string(),
        schema_version: 1,
        report,
    };
    assert!(document.validate().is_err());
}

#[test]
fn deterministic_malformed_input_fuzz_never_panics_and_fails_closed() {
    let limits = RuntimeWireLimits::DEFAULT;
    let valid_pending = encode_vba_pending_interaction_json(
        &pending_interaction_to_dto(&sample_pending()).expect("dto"),
    )
    .expect("valid json");
    let valid_snapshot = {
        let program =
            Program::from_source("Function Ask() As String\nAsk = InputBox(\"Q\")\nEnd Function\n")
                .expect("program");
        let mut interpreter = teburu_vba::Interpreter::with_host(
            program,
            ExecutionLimits::default(),
            Box::new(DeferAllHost::default()),
        );
        interpreter.enable_object_model();
        let mut session = VbaSession::new(interpreter);
        let _ = session.start("Ask", &[]);
        encode_vba_session_snapshot_json(
            &session.export_state(),
            &ExecutionLimits::default(),
            &EventLimits::default(),
            &DeferAllHost::default(),
            1024,
        )
        .expect("snapshot json")
    };
    // Deterministic xorshift generator; no time/thread entropy.
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let alphabet = b"{}[]\",:abcXYZ0123456789_- \n\t\\nulltruefalse";
    for iteration in 0..300u32 {
        let len = (next() % 96) as usize;
        let mut bytes = Vec::with_capacity(len);
        for _ in 0..len {
            let index = (next() as usize) % alphabet.len();
            bytes.push(alphabet[index]);
        }
        let text = String::from_utf8(bytes).expect("ascii");
        // All decoders must return cleanly (and reject random non-schema input).
        let pending = decode_vba_pending_interaction_json(&text, &limits);
        let reply = decode_vba_interaction_reply_json(&text, &limits);
        let snapshot = decode_vba_session_snapshot_json(&text);
        let report = decode_vba_execution_report_json(&text);
        let inventory = decode_vba_inventory_json(&text);
        assert!(pending.is_err() || pending.unwrap().validate().is_ok());
        assert!(reply.is_err() || reply.unwrap().validate().is_ok());
        assert!(snapshot.is_err() || snapshot.unwrap().validate().is_ok());
        assert!(report.is_err() || report.unwrap().validate().is_ok());
        assert!(inventory.is_err() || inventory.unwrap().validate().is_ok());
        // Single-byte mutations of valid documents never panic and either
        // fail closed or still validate as a coherent DTO.
        if iteration < 64 {
            let mut mutated = valid_pending.as_bytes().to_vec();
            let index = (next() as usize) % mutated.len();
            mutated[index] = alphabet[(next() as usize) % alphabet.len()];
            if let Ok(text) = std::str::from_utf8(&mutated)
                && let Ok(dto) = decode_vba_pending_interaction_json(text, &limits)
            {
                dto.validate().expect("decoded pending validates");
            }
            let mut mutated = valid_snapshot.as_bytes().to_vec();
            let index = (next() as usize) % mutated.len();
            mutated[index] = alphabet[(next() as usize) % alphabet.len()];
            if let Ok(text) = std::str::from_utf8(&mutated)
                && let Ok(dto) = decode_vba_session_snapshot_json(text)
            {
                dto.validate().expect("decoded snapshot validates");
            }
        }
    }
    // Truncations of every prefix of valid documents must fail cleanly.
    for len in 0..valid_pending.len() {
        let prefix = &valid_pending[..len];
        assert!(decode_vba_pending_interaction_json(prefix, &limits).is_err());
    }
    for len in 0..valid_snapshot.len() {
        let prefix = &valid_snapshot[..len];
        assert!(decode_vba_session_snapshot_json(prefix).is_err());
    }
}
