//! End-to-end HTTP smoke tests for the example webservice wrapper.

#[path = "smoke/limits.rs"]
mod limits;
#[path = "smoke/protocol.rs"]
mod protocol;
#[path = "smoke/sessions.rs"]
mod sessions;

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
