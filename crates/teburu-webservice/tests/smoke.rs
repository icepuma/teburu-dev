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
