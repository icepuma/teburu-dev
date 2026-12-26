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

#[test]
fn session_limit_precedes_decode_and_batch_routes_are_atomic() {
    let server = start_server(
        ServerConfig::default()
            .with_max_sessions(1)
            .with_max_header_bytes(256),
    );
    let (session_id, _, _) = create_quote_session(&server);
    let session_path = format!("/v1/sessions/{session_id}");

    // Full server returns 503 even on malformed JSON because max_sessions is checked first.
    let limited = request(&server, "POST", "/v1/sessions", b"{not json");
    assert_eq!(limited.status, 503);
    assert_eq!(limited.json()["error"]["code"], "session_limit");

    // Combined named + protected formula cell input must fail atomically.
    let before = request(&server, "GET", &format!("{session_path}/snapshot"), b"").json();
    let bad_batch = post_json(
        &server,
        &format!("{session_path}/inputs"),
        &json!({
            "schema": "teburu.runtime.inputs.v1",
            "schema_version": 1,
            "inputs": {
                "quantity": { "kind": "number", "value": 99.0 }
            },
            "cells": [
                {
                    "sheet": "Sheet1",
                    "cell": "A3",
                    "value": { "kind": "number", "value": 1.0 }
                }
            ]
        }),
    );
    assert!(bad_batch.status >= 400, "{:?}", bad_batch.json());
    let after = request(&server, "GET", &format!("{session_path}/snapshot"), b"").json();
    assert_eq!(before["inputs"], after["inputs"]);

    // Multi-decline with one valid and one unknown request id must fail atomically.
    let pending = run_workflow(&server, &session_path, "prompt");
    assert_eq!(pending["state"], "input_required");
    let bad_decline = post_json(
        &server,
        &format!("{session_path}/responses/inputs"),
        &json!({ "declines": ["prompt", "does-not-exist"] }),
    );
    assert!(bad_decline.status >= 400, "{:?}", bad_decline.json());
    let still_pending = request(&server, "GET", &format!("{session_path}/snapshot"), b"").json();
    assert_eq!(still_pending["state"], "input_required");
    assert_eq!(still_pending["pending_inputs"][0]["id"], "prompt");

    // Header cap enforced strictly at max_header_bytes.
    let oversized_header = format!(
        "GET /health HTTP/1.1\r\nHost: localhost\r\nX-Pad: {}\r\n\r\n",
        "a".repeat(250)
    );
    let too_big = raw_request(&server, oversized_header.as_bytes());
    assert_eq!(too_big.status, 413);

    // Non-RFC-9110 signed Content-Length ("+5") must be rejected.
    let signed_len =
        b"POST /v1/sessions HTTP/1.1\r\nHost: localhost\r\nContent-Length: +5\r\n\r\nhello";
    let bad_len = raw_request(&server, signed_len);
    assert_eq!(bad_len.status, 400);
}

#[test]
fn encoded_slash_route_smuggling_slow_drip_timeout_and_zero_config_rejected() {
    let server =
        start_server(ServerConfig::default().with_request_timeout(Duration::from_millis(150)));
    let (session_id, _, _) = create_quote_session(&server);
    let session_path = format!("/v1/sessions/{session_id}");

    // Mutate an input so we can verify an encoded-slash request does not trigger /reset.
    let set_resp = post_json(
        &server,
        &format!("{session_path}/inputs"),
        &json!({
            "schema": "teburu.runtime.inputs.v1",
            "schema_version": 1,
            "inputs": {
                "quantity": { "kind": "number", "value": 7.0 }
            }
        }),
    );
    assert_eq!(set_resp.status, 200);

    // Percent-encoded slash in the session id must NOT route to `/v1/sessions/{id}/reset`.
    let smuggled = request(
        &server,
        "POST",
        &format!("/v1/sessions/{session_id}%2Freset"),
        b"",
    );
    assert_eq!(smuggled.status, 405, "{:?}", smuggled.json());
    let snap = request(&server, "GET", &format!("{session_path}/snapshot"), b"").json();
    assert_eq!(snap["inputs"]["quantity"]["value"], 7.0);

    // Slow-drip client trickling bytes faster than socket read timeout must hit the
    // total request deadline and receive 408 Request Timeout. Read concurrently so
    // the client drains the 408 + FIN before later writes can trigger TCP RST on macOS.
    let stream = TcpStream::connect(server.addr).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .expect("read timeout");
    let mut writer = stream.try_clone().expect("clone stream");
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let done_writer = std::sync::Arc::clone(&done);
    let start = std::time::Instant::now();
    let writer_handle = std::thread::spawn(move || {
        let trickle =
            b"POST /v1/sessions HTTP/1.1\r\nHost: localhost\r\nContent-Length: 100\r\n\r\n";
        let mut chunk_idx = 0usize;
        while !done_writer.load(std::sync::atomic::Ordering::Acquire)
            && chunk_idx < trickle.len()
            && start.elapsed() < Duration::from_secs(2)
        {
            if writer
                .write_all(&trickle[chunk_idx..chunk_idx + 1])
                .is_err()
            {
                break;
            }
            let _ = writer.flush();
            chunk_idx += 1;
            std::thread::sleep(Duration::from_millis(25));
        }
        chunk_idx
    });
    let response = read_http_response(stream);
    done.store(true, std::sync::atomic::Ordering::Release);
    let sent = writer_handle.join().expect("join trickle writer");
    assert_eq!(response.status, 408, "{:?}", response.json());
    assert_eq!(response.json()["error"]["code"], "request_timeout");
    assert!(start.elapsed() < Duration::from_secs(2));
    assert!(sent >= 2, "expected multiple slow-drip writes, got {sent}");

    // Zero limits must be rejected fail-closed by serve().
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    for bad in [
        ServerConfig::default().with_max_body_bytes(0),
        ServerConfig::default().with_max_header_bytes(0),
        ServerConfig::default().with_max_sessions(0),
        ServerConfig::default().with_request_timeout(Duration::ZERO),
    ] {
        let err = serve(&listener, bad).expect_err("zero config rejected");
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    }

    // Binary rejects zero timeout via env var before binding.
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_teburu-webservice"))
        .env("TEBURU_WS_REQUEST_TIMEOUT_SECONDS", "0")
        .output()
        .expect("spawn teburu-webservice");
    assert_eq!(output.status.code(), Some(2));
}
