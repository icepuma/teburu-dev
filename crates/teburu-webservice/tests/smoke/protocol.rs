use super::*;

#[test]
fn endpoint_options_edge_cases_and_error_envelopes() {
    let server = start_server(ServerConfig::default());
    let (session_id, workbook, manifest) = create_quote_session(&server);
    let session_path = format!("/v1/sessions/{session_id}");

    let root = request(&server, "GET", "/", b"");
    assert_eq!(root.status, 200);
    assert!(String::from_utf8_lossy(&root.body).contains("AGPL-3.0-or-later"));
    let root_wrong_method = request(&server, "POST", "/", b"");
    assert_eq!(root_wrong_method.status, 405);

    let snapshot = request(&server, "GET", &format!("{session_path}/snapshot"), b"");
    assert_eq!(snapshot.status, 200);
    assert_eq!(
        snapshot.json()["schema"],
        "teburu.runtime.session-snapshot.v1"
    );

    let validate_empty = request(&server, "POST", &format!("{session_path}/validate"), b"");
    assert_eq!(validate_empty.status, 200, "{:?}", validate_empty.json());
    let validate = post_json(
        &server,
        &format!("{session_path}/validate"),
        &json!({ "mode": "static_only", "policy": "lenient" }),
    );
    assert_eq!(validate.status, 200, "{:?}", validate.json());
    let validate_alias = post_json(
        &server,
        &format!("{session_path}/validate"),
        &json!({ "mode": "static", "policy": "strict" }),
    );
    assert_eq!(validate_alias.status, 200);
    let invalid_mode = post_json(
        &server,
        &format!("{session_path}/validate"),
        &json!({ "mode": "bogus" }),
    );
    assert_eq!(invalid_mode.status, 400);
    let invalid_policy = post_json(
        &server,
        &format!("{session_path}/validate"),
        &json!({ "policy": "bogus" }),
    );
    assert_eq!(invalid_policy.status, 400);
    let invalid_validate_json = request(&server, "POST", &format!("{session_path}/validate"), b"{");
    assert_eq!(invalid_validate_json.status, 400);
    let unknown_validate_field = post_json(
        &server,
        &format!("{session_path}/validate"),
        &json!({ "extra": true }),
    );
    assert_eq!(unknown_validate_field.status, 400);

    let cell_inputs = post_json(
        &server,
        &format!("{session_path}/inputs"),
        &json!({
            "schema": "teburu.runtime.inputs.v1",
            "schema_version": 1,
            "inputs": {},
            "cells": [{
                "sheet": "Sheet1",
                "cell": "A1",
                "value": { "kind": "number", "value": 5.0 }
            }]
        }),
    );
    assert_eq!(cell_inputs.status, 200, "{:?}", cell_inputs.json());
    assert_eq!(cell_inputs.json()["direct_inputs"][0]["cell"], "A1");
    let bad_inputs = request(&server, "POST", &format!("{session_path}/inputs"), b"{}");
    assert_eq!(bad_inputs.status, 400);

    let recalc_defaults = post_json(
        &server,
        &format!("{session_path}/recalc"),
        &json!({ "apply_defaults": true }),
    );
    assert_eq!(recalc_defaults.status, 200, "{:?}", recalc_defaults.json());
    let bad_recalc = request(&server, "POST", &format!("{session_path}/recalc"), b"{");
    assert_eq!(bad_recalc.status, 400);

    let empty_input_responses = post_json(
        &server,
        &format!("{session_path}/responses/inputs"),
        &json!({}),
    );
    assert_eq!(empty_input_responses.status, 400);
    let both_input_responses = post_json(
        &server,
        &format!("{session_path}/responses/inputs"),
        &json!({
            "responses": [{ "id": "x", "value": { "kind": "text", "value": "a" } }],
            "declines": ["x"]
        }),
    );
    assert_eq!(both_input_responses.status, 400);
    let invalid_input_response = post_json(
        &server,
        &format!("{session_path}/responses/inputs"),
        &json!({
            "responses": [{ "id": "x", "value": { "kind": "bogus" } }]
        }),
    );
    assert_eq!(invalid_input_response.status, 400);

    let empty_capability_responses = post_json(
        &server,
        &format!("{session_path}/responses/capabilities"),
        &json!({}),
    );
    assert_eq!(empty_capability_responses.status, 400);
    let invalid_capability_response = post_json(
        &server,
        &format!("{session_path}/responses/capabilities"),
        &json!({
            "results": [{
                "id": "x",
                "result": { "kind": "vfs", "result": { "kind": "bogus" } }
            }]
        }),
    );
    assert_eq!(invalid_capability_response.status, 400);

    let bad_export = request(
        &server,
        "GET",
        &format!("{session_path}/export?format=xml"),
        b"",
    );
    assert_eq!(bad_export.status, 400);
    let empty_export = request(
        &server,
        "GET",
        &format!("{session_path}/export?format"),
        b"",
    );
    assert_eq!(empty_export.status, 400);
    let percent_schema = request(&server, "GET", "/v1/%73chema", b"");
    assert_eq!(percent_schema.status, 200);
    let unknown_session_snapshot = request(&server, "GET", "/v1/sessions/nope/snapshot", b"");
    assert_eq!(unknown_session_snapshot.status, 404);
    let unknown_session_validate = post_json(&server, "/v1/sessions/nope/validate", &json!({}));
    assert_eq!(unknown_session_validate.status, 404);
    let unknown_session_inputs = post_json(
        &server,
        "/v1/sessions/nope/inputs",
        &json!({
            "schema": "teburu.runtime.inputs.v1",
            "schema_version": 1,
            "inputs": {},
            "cells": []
        }),
    );
    assert_eq!(unknown_session_inputs.status, 404);
    let unknown_session_recalc = post_json(&server, "/v1/sessions/nope/recalc", &json!({}));
    assert_eq!(unknown_session_recalc.status, 404);
    let unknown_session_run = post_json(
        &server,
        "/v1/sessions/nope/run",
        &json!({ "workflow": "prompt" }),
    );
    assert_eq!(unknown_session_run.status, 404);
    let unknown_session_input_responses = post_json(
        &server,
        "/v1/sessions/nope/responses/inputs",
        &json!({ "declines": ["x"] }),
    );
    assert_eq!(unknown_session_input_responses.status, 404);
    let unknown_session_capability_responses = post_json(
        &server,
        "/v1/sessions/nope/responses/capabilities",
        &json!({ "declines": ["x"] }),
    );
    assert_eq!(unknown_session_capability_responses.status, 404);
    let unknown_session_reset = request(&server, "POST", "/v1/sessions/nope/reset", b"");
    assert_eq!(unknown_session_reset.status, 404);
    let unknown_session_export = request(&server, "GET", "/v1/sessions/nope/export", b"");
    assert_eq!(unknown_session_export.status, 404);
    let unknown_session_emit = request(&server, "POST", "/v1/sessions/nope/emit", b"");
    assert_eq!(unknown_session_emit.status, 404);
    let unknown_session_delete = request(&server, "DELETE", "/v1/sessions/nope", b"");
    assert_eq!(unknown_session_delete.status, 404);

    let both_payloads = post_json(
        &server,
        "/v1/sessions",
        &json!({
            "workbook_base64": base64_encode(&workbook),
            "bundle_base64": base64_encode(b"{}")
        }),
    );
    assert_eq!(both_payloads.status, 400);
    let neither_payload = post_json(&server, "/v1/sessions", &json!({}));
    assert_eq!(neither_payload.status, 400);
    let format_with_workbook = post_json(
        &server,
        "/v1/sessions",
        &json!({
            "workbook_base64": base64_encode(&workbook),
            "bundle_format": "json"
        }),
    );
    assert_eq!(format_with_workbook.status, 400);
    let bad_base64 = post_json(
        &server,
        "/v1/sessions",
        &json!({ "workbook_base64": "***" }),
    );
    assert_eq!(bad_base64.status, 400);
    let bad_bundle_format = post_json(
        &server,
        "/v1/sessions",
        &json!({
            "bundle_base64": base64_encode(b"{}"),
            "bundle_format": "ndjson"
        }),
    );
    assert_eq!(bad_bundle_format.status, 400);
    let bad_bundle = post_json(
        &server,
        "/v1/sessions",
        &json!({
            "bundle_base64": base64_encode(b"not a bundle"),
            "bundle_format": "json"
        }),
    );
    assert_eq!(bad_bundle.status, 422);
    let bad_workbook = post_json(
        &server,
        "/v1/sessions",
        &json!({ "workbook_base64": base64_encode(b"not a workbook") }),
    );
    assert_eq!(bad_workbook.status, 422);
    let bad_manifest = post_json(
        &server,
        "/v1/sessions",
        &json!({
            "workbook_base64": base64_encode(&workbook),
            "manifest": { "schema": "wrong" }
        }),
    );
    assert!(
        matches!(bad_manifest.status, 400 | 422),
        "{}",
        bad_manifest.status
    );
    let null_manifest = post_json(
        &server,
        "/v1/sessions",
        &json!({
            "workbook_base64": base64_encode(&workbook),
            "manifest": null
        }),
    );
    assert_eq!(null_manifest.status, 201, "{:?}", null_manifest.json());

    let _ = manifest;
    let bad_run = post_json(
        &server,
        &format!("{session_path}/run"),
        &json!({ "workflow": "missing" }),
    );
    assert_eq!(bad_run.status, 422);
    let bad_run_json = request(&server, "POST", &format!("{session_path}/run"), b"{");
    assert_eq!(bad_run_json.status, 400);
}

#[test]
fn malformed_http_requests_and_header_limits() {
    let server = start_server(ServerConfig::default());
    let cases: [(&[u8], u16); 8] = [
        (b"BAD\r\n\r\n", 400),
        (b"GET / HTTP/2.0\r\n\r\n", 400),
        (b"GET /health HTTP/1.1 extra\r\n\r\n", 400),
        (b"GET /health HTTP/1.1\r\nBadHeader\r\n\r\n", 400),
        (b"GET /health HTTP/1.1\r\n: value\r\n\r\n", 400),
        (b"GET /health HTTP/1.1\r\nX: a\r\nX: b\r\n\r\n", 400),
        (
            b"GET /health HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n",
            400,
        ),
        (b"GET /health HTTP/1.1\r\nContent-Length: nope\r\n\r\n", 400),
    ];
    for (raw, status) in cases {
        let response = raw_request(&server, raw);
        assert_eq!(
            response.status,
            status,
            "raw: {}",
            String::from_utf8_lossy(raw)
        );
        assert_eq!(response.json()["schema"], "teburu.webservice.error.v1");
    }

    let extra_cases: [(&[u8], u16); 4] = [
        (b"GET / HTTP/1.1\r\nX: \xff\r\n\r\n", 400),
        (b"GET /\r\n\r\n", 400),
        (b"GET\r\n\r\n", 400),
        (b"GET /health HTTP/1.1\r\n\r\n", 200),
    ];
    for (raw, status) in extra_cases {
        let response = raw_request(&server, raw);
        assert_eq!(
            response.status,
            status,
            "raw: {:?}",
            String::from_utf8_lossy(raw)
        );
    }
    let extra_body = raw_request(
        &server,
        b"POST /health HTTP/1.1\r\nContent-Length: 0\r\n\r\nEXTRA",
    );
    assert_eq!(extra_body.status, 405);

    for path in ["/v1/%", "/v1/%zz", "/v1/%ff"] {
        let response = request(&server, "GET", path, b"");
        assert_eq!(response.status, 400, "path {path}");
    }
    let unknown_v1 = request(&server, "GET", "/v1/?", b"");
    assert_eq!(unknown_v1.status, 404);

    // Empty connection and truncated body.
    let stream = TcpStream::connect(server.addr).expect("connect");
    stream
        .shutdown(std::net::Shutdown::Write)
        .expect("shutdown");
    let empty = read_http_response(stream);
    assert_eq!(empty.status, 400);

    let mut stream = TcpStream::connect(server.addr).expect("connect");
    stream
        .write_all(b"POST /v1/sessions HTTP/1.1\r\nContent-Length: 10\r\n\r\nabc")
        .expect("write");
    stream
        .shutdown(std::net::Shutdown::Write)
        .expect("shutdown");
    let truncated = read_http_response(stream);
    assert_eq!(truncated.status, 400);

    let small_headers = start_server(ServerConfig::default().with_max_header_bytes(32));
    let too_large_headers = raw_request(
        &small_headers,
        b"GET /health HTTP/1.1\r\nX-Long: 012345678901234567890123456789\r\n\r\n",
    );
    assert_eq!(too_large_headers.status, 413);
    assert_eq!(
        too_large_headers.json()["error"]["code"],
        "payload_too_large"
    );
    let incomplete_headers = raw_request(
        &small_headers,
        b"GET /health HTTP/1.1\r\nX-Long: 012345678901234567890123456789",
    );
    assert_eq!(incomplete_headers.status, 413);
}

#[test]
fn binary_cli_help_and_configuration_errors() {
    let binary = env!("CARGO_BIN_EXE_teburu-webservice");
    let help = std::process::Command::new(binary)
        .arg("--help")
        .output()
        .expect("run help");
    assert!(help.status.success());
    let stdout = String::from_utf8_lossy(&help.stdout);
    assert!(stdout.contains("Usage: teburu-webservice"));
    assert!(stdout.contains("TEBURU_WS_BIND"));

    let unknown = std::process::Command::new(binary)
        .arg("--bogus")
        .output()
        .expect("run unknown arg");
    assert!(!unknown.status.success());
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("unknown argument"));

    let missing_bind = std::process::Command::new(binary)
        .arg("--bind")
        .output()
        .expect("run missing bind");
    assert!(!missing_bind.status.success());
    assert!(String::from_utf8_lossy(&missing_bind.stderr).contains("--bind requires"));

    let bad_env = std::process::Command::new(binary)
        .env("TEBURU_WS_MAX_BODY_BYTES", "abc")
        .output()
        .expect("run bad env");
    assert!(!bad_env.status.success());
    assert!(String::from_utf8_lossy(&bad_env.stderr).contains("invalid TEBURU_WS_MAX_BODY_BYTES"));

    let bad_timeout = std::process::Command::new(binary)
        .env("TEBURU_WS_REQUEST_TIMEOUT_SECONDS", "abc")
        .output()
        .expect("run bad timeout");
    assert!(!bad_timeout.status.success());
    assert!(
        String::from_utf8_lossy(&bad_timeout.stderr)
            .contains("invalid TEBURU_WS_REQUEST_TIMEOUT_SECONDS")
    );
}
