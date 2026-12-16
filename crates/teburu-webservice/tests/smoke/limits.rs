use super::*;

#[test]
fn request_limits_and_error_envelopes() {
    let server = start_server(
        ServerConfig::default()
            .with_max_body_bytes(64)
            .with_max_sessions(1),
    );
    let too_large = request_with_declared_length(&server, "POST", "/v1/sessions", 128, b"");
    assert_eq!(too_large.status, 413);
    assert_eq!(too_large.json()["error"]["code"], "payload_too_large");

    let malformed = request(&server, "POST", "/v1/sessions", b"{");
    assert_eq!(malformed.status, 400);
    assert_eq!(malformed.json()["error"]["code"], "invalid_request");

    let unknown = request(&server, "GET", "/v1/nope", b"");
    assert_eq!(unknown.status, 404);
    let wrong_method = request(&server, "POST", "/health", b"");
    assert_eq!(wrong_method.status, 405);

    let small = start_server(ServerConfig::default().with_max_sessions(1));
    let (first_id, workbook, manifest) = create_quote_session(&small);
    let limited = post_json(
        &small,
        "/v1/sessions",
        &json!({
            "workbook_base64": base64_encode(&workbook),
            "manifest": manifest,
        }),
    );
    assert_eq!(limited.status, 503);
    assert_eq!(limited.json()["error"]["code"], "session_limit");

    let delete = request(&small, "DELETE", &format!("/v1/sessions/{first_id}"), b"");
    assert_eq!(delete.status, 200);
    let (second_id, _, _) = create_quote_session(&small);
    assert_ne!(first_id, second_id);
}

#[test]
fn all_demo_workflows_forms_messages_capabilities_and_declines() {
    let server = start_server(ServerConfig::default());
    let (session_id, _, _) = create_quote_session(&server);
    let session_path = format!("/v1/sessions/{session_id}");

    let form = run_workflow(&server, &session_path, "form");
    assert_eq!(form["state"], "input_required");
    assert_eq!(form["pending_inputs"][0]["id"], "form");
    let form_done = respond_inputs(
        &server,
        &session_path,
        &json!({
            "responses": [{
                "id": "form",
                "value": {
                    "kind": "form",
                    "fields": {
                        "name": { "kind": "text", "value": "Ada" },
                        "quantity": { "kind": "integer", "value": 2 },
                        "priority": { "kind": "text", "value": "high" }
                    }
                }
            }]
        }),
    );
    assert_eq!(form_done["state"], "completed");
    assert_eq!(form_done["workflow_outputs"]["name"]["value"], "Ada");
    assert_eq!(form_done["workflow_outputs"]["quantity"]["value"], 2);
    assert_eq!(form_done["workflow_outputs"]["priority"]["value"], "high");

    let message = run_workflow(&server, &session_path, "message");
    assert_eq!(message["state"], "input_required");
    let message_done = respond_inputs(
        &server,
        &session_path,
        &json!({
            "responses": [{
                "id": "message",
                "value": { "kind": "text", "value": "ok" }
            }]
        }),
    );
    assert_eq!(message_done["state"], "completed");
    assert_eq!(message_done["workflow_outputs"]["choice"]["value"], "ok");

    let message = run_workflow(&server, &session_path, "message");
    assert_eq!(message["state"], "input_required");
    let message_done = respond_inputs(
        &server,
        &session_path,
        &json!({
            "responses": [{
                "id": "message",
                "value": { "kind": "integer", "value": 2 }
            }]
        }),
    );
    assert_eq!(message_done["state"], "completed");
    assert_eq!(
        message_done["workflow_outputs"]["choice"]["value"],
        "cancel"
    );

    for workflow in ["prompt", "form", "message"] {
        let pending = run_workflow(&server, &session_path, workflow);
        assert_eq!(pending["state"], "input_required");
        let declined = respond_inputs(
            &server,
            &session_path,
            &json!({ "declines": [pending["pending_inputs"][0]["id"]] }),
        );
        assert_eq!(declined["state"], "failed", "declined {workflow}");
        let reset = request(&server, "POST", &format!("{session_path}/reset"), b"");
        assert_eq!(reset.status, 200);
    }

    let capability_cases = [
        (
            "http",
            json!({
                "kind": "http",
                "response": {
                    "status": 200,
                    "headers": {},
                    "body_base64": base64_encode(b"ok"),
                    "final_url": "https://example.com/data"
                }
            }),
            "http_status",
            json!(200),
        ),
        (
            "environment",
            json!({ "kind": "environment_lookup", "value": "prod" }),
            "env_value",
            json!("prod"),
        ),
        (
            "clipboard",
            json!({
                "kind": "clipboard",
                "text": "clip",
                "bytes_base64": base64_encode(b"abc")
            }),
            "clipboard_text",
            json!("clip"),
        ),
        (
            "host_object",
            json!({
                "kind": "host_object",
                "handle": "h1",
                "properties": { "k": "v" }
            }),
            "host_properties",
            json!("k=v"),
        ),
        (
            "external_data",
            json!({
                "kind": "external_data",
                "payload_base64": base64_encode(b"payload")
            }),
            "external_payload",
            json!("payload"),
        ),
    ];
    for (workflow, result, output, expected) in capability_cases {
        let pending = run_workflow(&server, &session_path, workflow);
        assert_eq!(pending["state"], "capability_required", "{workflow}");
        assert_eq!(pending["pending_capabilities"][0]["id"], workflow);
        let done = respond_capability(&server, &session_path, workflow, &result);
        assert_eq!(done["state"], "completed", "{workflow}: {done:?}");
        assert_eq!(done["workflow_outputs"][output]["value"], expected);
    }

    let custom_values = [
        json!({ "kind": "empty" }),
        json!({ "kind": "number", "value": 1.5 }),
        json!({ "kind": "integer", "value": 3 }),
        json!({ "kind": "bool", "value": true }),
        json!({ "kind": "text", "value": "x" }),
        json!({ "kind": "date", "year": 2026, "month": 12, "day": 15 }),
        json!({
            "kind": "date_time",
            "year": 2026,
            "month": 12,
            "day": 15,
            "hour": 1,
            "minute": 2,
            "second": 3,
            "nanosecond": 0
        }),
        json!({ "kind": "error", "value": "#DIV/0!" }),
        json!({
            "kind": "matrix",
            "rows": 1,
            "cols": 1,
            "values": [{ "kind": "number", "value": 2.0 }]
        }),
        json!({ "kind": "form", "fields": {} }),
        json!({
            "kind": "blob",
            "name": "a.txt",
            "media_type": "text/plain",
            "data_base64": base64_encode(b"x")
        }),
    ];
    for value in custom_values {
        let pending = run_workflow(&server, &session_path, "custom");
        assert_eq!(pending["state"], "capability_required");
        let done = respond_capability(
            &server,
            &session_path,
            "custom",
            &json!({ "kind": "custom", "value": value }),
        );
        assert_eq!(done["state"], "completed", "{done:?}");
    }

    for (workflow, result) in [
        ("vfs", json!({ "kind": "denied", "reason": "not allowed" })),
        ("http", json!({ "kind": "failed", "message": "boom" })),
        (
            "environment",
            json!({ "kind": "timeout", "message": "slow" }),
        ),
    ] {
        let pending = run_workflow(&server, &session_path, workflow);
        assert_eq!(pending["state"], "capability_required");
        let failed = respond_capability(&server, &session_path, workflow, &result);
        assert_eq!(failed["state"], "failed", "{workflow}: {failed:?}");
        let reset = request(&server, "POST", &format!("{session_path}/reset"), b"");
        assert_eq!(reset.status, 200);
    }

    let pending = run_workflow(&server, &session_path, "vfs");
    assert_eq!(pending["state"], "capability_required");
    let declined = post_json(
        &server,
        &format!("{session_path}/responses/capabilities"),
        &json!({ "declines": ["vfs"] }),
    );
    assert_eq!(declined.status, 200, "{:?}", declined.json());
    assert_eq!(declined.json()["state"], "failed");
}
