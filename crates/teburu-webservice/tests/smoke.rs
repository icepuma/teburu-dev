//! End-to-end HTTP smoke tests for the example webservice wrapper.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

use serde_json::{Value, json};
use teburu::teburu_core::CellValue;
use teburu::teburu_ooxml::fixtures::WorkbookFixtureBuilder;
use teburu::teburu_ooxml::{NamespaceFlavor, OoxmlWorkbookKind};
use teburu::teburu_wire::base64::encode as base64_encode;
use teburu_testkit::scenarios::{self, ScenarioCellContent, ScenarioSpec};
use teburu_webservice::{ServerConfig, serve};

struct TestServer {
    addr: SocketAddr,
}

fn start_server(config: ServerConfig) -> TestServer {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    let addr = listener.local_addr().expect("listener address");
    std::thread::spawn(move || {
        let _ = serve(&listener, config);
    });
    TestServer { addr }
}

struct HttpResponse {
    status: u16,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

impl HttpResponse {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|error| {
            panic!(
                "response is not JSON: {error}\nbody: {}",
                String::from_utf8_lossy(&self.body)
            )
        })
    }
}

fn request(server: &TestServer, method: &str, path: &str, body: &[u8]) -> HttpResponse {
    request_with_declared_length(server, method, path, body.len(), body)
}

fn request_with_declared_length(
    server: &TestServer,
    method: &str,
    path: &str,
    declared_length: usize,
    body: &[u8],
) -> HttpResponse {
    let mut stream = TcpStream::connect(server.addr).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("read timeout");
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {declared_length}\r\n\r\n"
    );
    let mut request_bytes = head.into_bytes();
    request_bytes.extend_from_slice(body);
    stream.write_all(&request_bytes).expect("write request");
    stream.flush().expect("flush");
    read_http_response(stream)
}

fn read_http_response(mut stream: TcpStream) -> HttpResponse {
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("read response");
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("header terminator");
    let head = String::from_utf8(raw[..split].to_vec()).expect("utf8 headers");
    let mut lines = head.split("\r\n");
    let status_line = lines.next().expect("status line");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .expect("status code")
        .parse::<u16>()
        .expect("numeric status");
    let mut headers = BTreeMap::new();
    for line in lines {
        let (name, value) = line.split_once(':').expect("header line");
        headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
    }
    HttpResponse {
        status,
        headers,
        body: raw[split + 4..].to_vec(),
    }
}

fn raw_request(server: &TestServer, raw: &[u8]) -> HttpResponse {
    let mut stream = TcpStream::connect(server.addr).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("read timeout");
    stream.write_all(raw).expect("write raw request");
    stream.flush().expect("flush");
    read_http_response(stream)
}

fn post_json(server: &TestServer, path: &str, value: &Value) -> HttpResponse {
    let body = serde_json::to_vec(value).expect("serialize request");
    request(server, "POST", path, &body)
}

fn scenario_xlsx(scenario: &ScenarioSpec) -> Vec<u8> {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    for cell in scenario.cells {
        if builder.sheet_by_name_mut(cell.sheet).is_none() {
            builder.add_worksheet(cell.sheet);
        }
        let sheet = builder
            .sheet_by_name_mut(cell.sheet)
            .unwrap_or_else(|| panic!("sheet {} exists", cell.sheet));
        match cell.content {
            ScenarioCellContent::Number(value) => sheet
                .set_value(
                    cell.address,
                    CellValue::number(value).expect("finite fixture number"),
                )
                .expect("set number"),
            ScenarioCellContent::Text(text) => sheet
                .set_value(cell.address, CellValue::text(text))
                .expect("set text"),
            ScenarioCellContent::Bool(flag) => sheet
                .set_value(cell.address, CellValue::boolean(flag))
                .expect("set bool"),
            ScenarioCellContent::Formula(formula) => sheet
                .set_formula(cell.address, formula)
                .expect("set formula"),
        }
    }
    builder.build().expect("scenario workbook builds")
}

fn create_quote_session(server: &TestServer) -> (String, Vec<u8>, Value) {
    let scenario = scenarios::scenario("quote-calculator").expect("quote scenario");
    let workbook = scenario_xlsx(scenario);
    let manifest: Value = serde_json::from_str(scenario.manifest_json).expect("manifest JSON");
    let response = post_json(
        server,
        "/v1/sessions",
        &json!({
            "workbook_base64": base64_encode(&workbook),
            "manifest": manifest,
        }),
    );
    assert_eq!(
        response.status,
        201,
        "create session: {:?}",
        response.json()
    );
    let body = response.json();
    let id = body["session_id"].as_str().expect("session id").to_owned();
    (id, workbook, manifest)
}

#[test]
fn import_validate_inputs_recalc_export_import_emit_and_source_offer() {
    let server = start_server(ServerConfig::default());

    let health = request(&server, "GET", "/health", b"");
    assert_eq!(health.status, 200, "{:?}", health.json());
    assert_eq!(health.json()["status"], "ok");
    assert_eq!(
        health.json()["source_offer"],
        "https://github.com/icepuma/teburu-dev"
    );

    let source_offer = request(&server, "GET", "/source-offer", b"");
    assert_eq!(source_offer.status, 200);
    let source_html = String::from_utf8(source_offer.body).expect("utf8 html");
    assert!(source_html.contains("https://github.com/icepuma/teburu-dev"));
    assert!(source_html.contains("AGPL-3.0-or-later"));

    let schema = request(&server, "GET", "/v1/schema", b"");
    assert_eq!(schema.status, 200);
    assert_eq!(schema.json()["schema"], "teburu.webservice.schema.v1");
    assert!(
        schema.json()["endpoints"]
            .as_array()
            .expect("endpoints array")
            .iter()
            .any(|endpoint| endpoint["path"] == "/v1/sessions/{id}/emit")
    );

    let (session_id, workbook, manifest) = create_quote_session(&server);
    let session_path = format!("/v1/sessions/{session_id}");

    let summary = request(&server, "GET", &session_path, b"");
    assert_eq!(summary.status, 200);
    assert_eq!(
        summary.json()["schema"],
        "teburu.runtime.session-summary.v1"
    );

    let validation = post_json(&server, &format!("{session_path}/validate"), &json!({}));
    assert_eq!(validation.status, 200, "{:?}", validation.json());
    assert_eq!(validation.json()["schema"], "teburu.runtime.validation.v1");
    assert_eq!(validation.json()["ok"], true);

    let scenario = scenarios::scenario("quote-calculator").expect("quote scenario");
    let inputs: Value = serde_json::from_str(scenario.inputs_json).expect("inputs JSON");
    let set_inputs = post_json(&server, &format!("{session_path}/inputs"), &inputs);
    assert_eq!(set_inputs.status, 200, "{:?}", set_inputs.json());
    assert_eq!(set_inputs.json()["dirty"], true);

    let recalc = post_json(&server, &format!("{session_path}/recalc"), &json!({}));
    assert_eq!(recalc.status, 200, "{:?}", recalc.json());
    let recalc_body = recalc.json();
    assert_eq!(recalc_body["schema"], "teburu.webservice.recalc.v1");
    assert_eq!(recalc_body["recalc"]["fresh"], true);
    assert_eq!(recalc_body["session"]["dirty"], false);
    let outputs = recalc_body["session"]["outputs"]
        .as_object()
        .expect("outputs object");
    assert!((outputs["subtotal"]["value"].as_f64().expect("subtotal") - 500.0).abs() < 1e-9);
    assert!((outputs["total"]["value"].as_f64().expect("total") - 600.0).abs() < 1e-9);
    assert_eq!(outputs["tier"]["value"], "standard");

    let emitted = request(&server, "POST", &format!("{session_path}/emit"), b"");
    assert_eq!(emitted.status, 200);
    assert_eq!(emitted.body, workbook);
    assert_eq!(
        emitted
            .headers
            .get("x-teburu-f0-byte-identical")
            .map(String::as_str),
        Some("true")
    );

    let export_json = request(
        &server,
        "GET",
        &format!("{session_path}/export?format=json"),
        b"",
    );
    assert_eq!(export_json.status, 200);
    let bundle_json = export_json.json();
    assert_eq!(bundle_json["manifest"]["schema"], "teburu.bundle.v1");
    assert_eq!(bundle_json["manifest"]["kind"], "full");

    let import_json = post_json(
        &server,
        "/v1/sessions",
        &json!({
            "bundle_base64": base64_encode(&export_json.body),
            "bundle_format": "json",
            "manifest": manifest,
        }),
    );
    assert_eq!(import_json.status, 201, "{:?}", import_json.json());
    let imported_id = import_json.json()["session_id"]
        .as_str()
        .expect("imported session id")
        .to_owned();
    assert_eq!(import_json.json()["source"], "bundle");
    let imported_emit = request(
        &server,
        "POST",
        &format!("/v1/sessions/{imported_id}/emit"),
        b"",
    );
    assert_eq!(imported_emit.status, 200);
    assert_eq!(imported_emit.body, workbook);

    let export_zip = request(
        &server,
        "GET",
        &format!("{session_path}/export?format=zip"),
        b"",
    );
    assert_eq!(export_zip.status, 200);
    assert_eq!(
        export_zip.headers.get("content-type").map(String::as_str),
        Some("application/zip")
    );
    let import_zip = post_json(
        &server,
        "/v1/sessions",
        &json!({
            "bundle_base64": base64_encode(&export_zip.body),
            "bundle_format": "zip",
            "manifest": manifest,
        }),
    );
    assert_eq!(import_zip.status, 201, "{:?}", import_zip.json());

    let graph_json = request(
        &server,
        "GET",
        &format!("{session_path}/export?format=graph-json"),
        b"",
    );
    assert_eq!(graph_json.status, 200);
    assert_eq!(graph_json.json()["manifest"]["schema"], "teburu.bundle.v1");
    assert_eq!(graph_json.json()["manifest"]["kind"], "graph_only");

    let delete = request(
        &server,
        "DELETE",
        &format!("/v1/sessions/{imported_id}"),
        b"",
    );
    assert_eq!(delete.status, 200);
    let missing = request(&server, "GET", &format!("/v1/sessions/{imported_id}"), b"");
    assert_eq!(missing.status, 404);
}

#[test]
fn workflow_input_and_capability_suspend_resume() {
    let server = start_server(ServerConfig::default());
    let (session_id, _, _) = create_quote_session(&server);
    let session_path = format!("/v1/sessions/{session_id}");

    let prompt = post_json(
        &server,
        &format!("{session_path}/run"),
        &json!({ "workflow": "prompt" }),
    );
    assert_eq!(prompt.status, 200, "{:?}", prompt.json());
    assert_eq!(prompt.json()["state"], "input_required");
    assert_eq!(prompt.json()["pending_inputs"][0]["id"], "prompt");

    let resumed = post_json(
        &server,
        &format!("{session_path}/responses/inputs"),
        &json!({
            "responses": [{
                "id": "prompt",
                "value": { "kind": "text", "value": "hello" }
            }]
        }),
    );
    assert_eq!(resumed.status, 200, "{:?}", resumed.json());
    assert_eq!(resumed.json()["state"], "completed");
    assert_eq!(
        resumed.json()["workflow_outputs"]["value"]["value"],
        "hello"
    );
    assert!(
        !resumed.json()["messages"]
            .as_array()
            .expect("messages")
            .is_empty()
    );

    let vfs = post_json(
        &server,
        &format!("{session_path}/run"),
        &json!({ "workflow": "vfs" }),
    );
    assert_eq!(vfs.status, 200, "{:?}", vfs.json());
    assert_eq!(vfs.json()["state"], "capability_required");
    assert_eq!(vfs.json()["pending_capabilities"][0]["id"], "vfs");

    let capability_resumed = post_json(
        &server,
        &format!("{session_path}/responses/capabilities"),
        &json!({
            "results": [{
                "id": "vfs",
                "result": {
                    "kind": "vfs",
                    "result": { "kind": "data", "data_base64": base64_encode(b"hello vfs") }
                }
            }]
        }),
    );
    assert_eq!(
        capability_resumed.status,
        200,
        "{:?}",
        capability_resumed.json()
    );
    assert_eq!(capability_resumed.json()["state"], "completed");
    assert_eq!(
        capability_resumed.json()["workflow_outputs"]["vfs_data"]["value"],
        "hello vfs"
    );
    assert_eq!(
        capability_resumed.json()["workflow_outputs"]["vfs_ok"]["value"],
        true
    );

    let reset = request(&server, "POST", &format!("{session_path}/reset"), b"");
    assert_eq!(reset.status, 200);
    assert_eq!(reset.json()["state"], "ready");
}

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

fn run_workflow(server: &TestServer, session_path: &str, workflow: &str) -> Value {
    let response = post_json(
        server,
        &format!("{session_path}/run"),
        &json!({ "workflow": workflow }),
    );
    assert_eq!(
        response.status,
        200,
        "run {workflow}: {:?}",
        response.json()
    );
    response.json()
}

fn respond_inputs(server: &TestServer, session_path: &str, body: &Value) -> Value {
    let response = post_json(server, &format!("{session_path}/responses/inputs"), body);
    assert_eq!(response.status, 200, "{:?}", response.json());
    response.json()
}

fn respond_capability(server: &TestServer, session_path: &str, id: &str, result: &Value) -> Value {
    let response = post_json(
        server,
        &format!("{session_path}/responses/capabilities"),
        &json!({ "results": [{ "id": id, "result": result }] }),
    );
    assert_eq!(response.status, 200, "{:?}", response.json());
    response.json()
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
