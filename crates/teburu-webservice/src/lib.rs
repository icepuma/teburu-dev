//! Example-only reference HTTP/REST webservice wrapper around the native
//! Teburu runtime.
//!
//! This crate is intentionally thin: every workbook operation delegates to the
//! `teburu` facade (`Runtime`, `ImportedWorkbook`, bundle helpers, and OOXML
//! emission). The wrapper adds only an in-memory session map, bounded HTTP/1.1
//! parsing, JSON request/response envelopes, and the AGPL §13 source-offer page.
//! It has no calculation logic, no database, no filesystem access, no outbound
//! network access, and no ambient clock/RNG dependency. It is an example and is
//! not a production-hardened internet service.
//!
//! See `crates/teburu-webservice/README.md` and `docs/schema/webservice-v1.md`
//! for the endpoint contract, Docker/run instructions, request limits, and
//! smoke-test coverage.

#![forbid(unsafe_code)]
#![doc = include_str!("../README.md")]

mod http;
mod routes;
mod workflows;

use http::{read_request, route, write_response};
use routes::{
    delete_session, parse_json_value, recalc_session, run_workflow, session_snapshot,
    session_summary, set_inputs, validate_session,
};

use std::collections::BTreeMap;
use std::fmt;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use teburu::FacadeError;
use teburu::bundle::{
    emit_document_default, export_bundle_json, export_bundle_zip_bytes, export_graph_only_json,
    import_bundle_json_bytes, import_bundle_zip_bytes,
};
use teburu::runtime::{
    BindingManifest, Runtime, RuntimeOptions, ValidationMode, ValidationOptions, ValidationPolicy,
    manifest_from_json,
};
use teburu::teburu_runtime::RequestId;
use teburu::wire::base64::{Base64Limits, decode_with_limits};
use teburu::wire::json::to_canonical_string_exact;
use teburu::wire::runtime::{
    CapabilityResultDto, InputResponseDto, InputValuesDocumentDto, RuntimeWireError,
};

/// Canonical AGPL §13 source-offer URL for the Teburu repository.
pub const SOURCE_OFFER_URL: &str = "https://github.com/icepuma/teburu-dev";

/// Default maximum HTTP request body size (16 MiB).
pub const DEFAULT_MAX_BODY_BYTES: usize = 16 * 1024 * 1024;
/// Default maximum HTTP header block size (16 KiB).
pub const DEFAULT_MAX_HEADER_BYTES: usize = 16 * 1024;
/// Default maximum number of concurrent in-memory sessions.
pub const DEFAULT_MAX_SESSIONS: usize = 64;
/// Default per-connection read/write timeout in seconds.
pub const DEFAULT_REQUEST_TIMEOUT_SECONDS: u64 = 15;

/// Runtime configuration and request limits for the example webservice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServerConfig {
    /// Maximum accepted request body bytes (also bounds Base64 workbook/bundle payloads).
    pub max_body_bytes: usize,
    /// Maximum accepted HTTP request line + header bytes.
    pub max_header_bytes: usize,
    /// Maximum number of live in-memory sessions before new imports return `503`.
    pub max_sessions: usize,
    /// Socket read/write timeout per connection.
    pub request_timeout: Duration,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            max_body_bytes: DEFAULT_MAX_BODY_BYTES,
            max_header_bytes: DEFAULT_MAX_HEADER_BYTES,
            max_sessions: DEFAULT_MAX_SESSIONS,
            request_timeout: Duration::from_secs(DEFAULT_REQUEST_TIMEOUT_SECONDS),
        }
    }
}

impl ServerConfig {
    /// Creates a configuration with default limits.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the maximum request body size in bytes.
    #[must_use]
    pub const fn with_max_body_bytes(mut self, max_body_bytes: usize) -> Self {
        self.max_body_bytes = max_body_bytes;
        self
    }

    /// Sets the maximum request header size in bytes.
    #[must_use]
    pub const fn with_max_header_bytes(mut self, max_header_bytes: usize) -> Self {
        self.max_header_bytes = max_header_bytes;
        self
    }

    /// Sets the maximum number of live sessions.
    #[must_use]
    pub const fn with_max_sessions(mut self, max_sessions: usize) -> Self {
        self.max_sessions = max_sessions;
        self
    }

    /// Sets the per-connection read/write timeout.
    #[must_use]
    pub const fn with_request_timeout(mut self, request_timeout: Duration) -> Self {
        self.request_timeout = request_timeout;
        self
    }
}

/// Serves the example webservice on `listener` until the listener fails.
///
/// Connections are handled sequentially in this example because the native
/// runtime holds non-`Send` host/VBA handles; production hosts can keep one
/// runtime per worker process/isolate. HTTP parsing is bounded by header, body,
/// session, and timeout limits. All session state is in memory; nothing is
/// persisted.
///
/// # Errors
///
/// Returns the underlying [`std::io::Error`] if accepting a connection fails.
pub fn serve(listener: &TcpListener, config: ServerConfig) -> std::io::Result<()> {
    validate_server_config(config)?;
    let mut state = State::new(config);
    for stream in listener.incoming() {
        let stream = stream?;
        if let Err(error) = handle_connection(stream, &mut state, config) {
            eprintln!("teburu-webservice: connection error: {error}");
        }
    }
    Ok(())
}

fn validate_server_config(config: ServerConfig) -> std::io::Result<()> {
    let invalid = |field: &str| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("ServerConfig.{field} must be greater than zero"),
        )
    };
    if config.max_body_bytes == 0 {
        return Err(invalid("max_body_bytes"));
    }
    if config.max_header_bytes == 0 {
        return Err(invalid("max_header_bytes"));
    }
    if config.max_sessions == 0 {
        return Err(invalid("max_sessions"));
    }
    if config.request_timeout.is_zero() {
        return Err(invalid("request_timeout"));
    }
    Ok(())
}

#[derive(Debug)]
struct State {
    sessions: BTreeMap<String, Runtime>,
    next_id: u64,
    config: ServerConfig,
}

impl State {
    const fn new(config: ServerConfig) -> Self {
        Self {
            sessions: BTreeMap::new(),
            next_id: 1,
            config,
        }
    }
}

#[derive(Debug)]
struct Request {
    method: String,
    segments: Vec<String>,
    query: BTreeMap<String, String>,
    body: Vec<u8>,
}

#[derive(Debug)]
struct Response {
    status: u16,
    content_type: &'static str,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Response {
    fn json(status: u16, value: &Value) -> Result<Self, AppError> {
        let text = to_canonical_string_exact(value).map_err(|error| {
            AppError::internal(format!("failed to encode canonical JSON response: {error}"))
        })?;
        Ok(Self {
            status,
            content_type: "application/json",
            headers: Vec::new(),
            body: text.into_bytes(),
        })
    }

    fn json_text(status: u16, text: String) -> Self {
        Self {
            status,
            content_type: "application/json",
            headers: Vec::new(),
            body: text.into_bytes(),
        }
    }

    fn bytes(
        status: u16,
        content_type: &'static str,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    ) -> Self {
        Self {
            status,
            content_type,
            headers,
            body,
        }
    }

    fn html(status: u16, html: &'static str) -> Self {
        Self {
            status,
            content_type: "text/html; charset=utf-8",
            headers: Vec::new(),
            body: html.as_bytes().to_vec(),
        }
    }
}

#[derive(Debug)]
struct AppError {
    status: u16,
    code: &'static str,
    message: String,
}

impl AppError {
    fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }

    fn bad_request(message: impl Into<String>) -> Self {
        Self::new(400, "invalid_request", message)
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self::new(404, "not_found", message)
    }

    fn method_not_allowed(message: impl Into<String>) -> Self {
        Self::new(405, "method_not_allowed", message)
    }

    fn request_timeout(message: impl Into<String>) -> Self {
        Self::new(408, "request_timeout", message)
    }

    fn payload_too_large(message: impl Into<String>) -> Self {
        Self::new(413, "payload_too_large", message)
    }

    fn session_limit(message: impl Into<String>) -> Self {
        Self::new(503, "session_limit", message)
    }

    fn internal(message: impl Into<String>) -> Self {
        Self::new(500, "internal", message)
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "From trait signature consumes the source error"
    )]
    fn from_wire(error: RuntimeWireError) -> Self {
        Self::new(400, "schema", error.to_string())
    }

    fn to_response(&self) -> Response {
        let value = json!({
            "schema": "teburu.webservice.error.v1",
            "schema_version": 1,
            "error": {
                "code": self.code,
                "message": self.message,
            }
        });
        Response::json(self.status, &value).unwrap_or_else(|_| Response {
            status: 500,
            content_type: "application/json",
            headers: Vec::new(),
            body: b"{\"schema\":\"teburu.webservice.error.v1\",\"schema_version\":1,\"error\":{\"code\":\"internal\",\"message\":\"failed to encode error response\"}}".to_vec(),
        })
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} ({}): {}",
            self.code, self.status, self.message
        )
    }
}

impl std::error::Error for AppError {}

impl From<FacadeError> for AppError {
    fn from(error: FacadeError) -> Self {
        let code = match &error {
            FacadeError::Ooxml(_) => "ooxml",
            FacadeError::Bundle(_) => "bundle",
            FacadeError::RuntimeWire(_) => "runtime_wire",
            FacadeError::Runtime(_) => "runtime",
            FacadeError::Workbook(_) => "workbook",
            FacadeError::Document(_) => "document",
            FacadeError::Evaluation(_) => "evaluation",
            FacadeError::Vba(_) | FacadeError::VbaParse(_) | FacadeError::VbaRuntime(_) => "vba",
            _ => "unknown",
        };
        Self::new(422, code, error.to_string())
    }
}

impl From<teburu::teburu_runtime::RuntimeError> for AppError {
    fn from(error: teburu::teburu_runtime::RuntimeError) -> Self {
        Self::new(422, "runtime", error.to_string())
    }
}

impl From<RuntimeWireError> for AppError {
    fn from(error: RuntimeWireError) -> Self {
        Self::from_wire(error)
    }
}

fn handle_connection(
    mut stream: TcpStream,
    state: &mut State,
    config: ServerConfig,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(config.request_timeout))?;
    stream.set_write_timeout(Some(config.request_timeout))?;
    let response = match read_request(&mut stream, &config) {
        Ok(request) => match route(&request, state, &config) {
            Ok(response) => response,
            Err(error) => error.to_response(),
        },
        Err(error) => error.to_response(),
    };
    write_response(&mut stream, response)
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn known_path(segments: &[&str]) -> bool {
    matches!(
        segments,
        [] | ["source-offer" | "health"]
            | ["v1", "schema" | "sessions"]
            | ["v1", "sessions", _]
            | [
                "v1",
                "sessions",
                _,
                "snapshot" | "validate" | "inputs" | "recalc" | "run" | "reset" | "export" | "emit"
            ]
            | ["v1", "sessions", _, "responses", "inputs" | "capabilities"]
    )
}

fn schema_document(config: &ServerConfig) -> Value {
    json!({
        "schema": "teburu.webservice.schema.v1",
        "schema_version": 1,
        "description": "Example-only reference HTTP wrapper around the native Teburu runtime (non-gating for 1.0).",
        "source_offer": SOURCE_OFFER_URL,
        "license": "AGPL-3.0-or-later",
        "limits": {
            "max_body_bytes": config.max_body_bytes,
            "max_header_bytes": config.max_header_bytes,
            "max_sessions": config.max_sessions,
            "request_timeout_seconds": config.request_timeout.as_secs(),
        },
        "schemas": {
            "create_session": "teburu.webservice.session.v1",
            "recalc": "teburu.webservice.recalc.v1",
            "error": "teburu.webservice.error.v1",
            "session_summary": "teburu.runtime.session-summary.v1",
            "session_snapshot": "teburu.runtime.session-snapshot.v1",
            "validation": "teburu.runtime.validation.v1",
            "manifest": "teburu.runtime.manifest.v1",
            "inputs": "teburu.runtime.inputs.v1",
            "protocol": "teburu.runtime.protocol.v1",
            "bundle": "teburu.bundle.v2",
        },
        "endpoints": [
            {"method": "GET", "path": "/", "description": "AGPL source-offer page"},
            {"method": "GET", "path": "/source-offer", "description": "AGPL source-offer page"},
            {"method": "GET", "path": "/health", "response": "teburu.webservice.health.v1"},
            {"method": "GET", "path": "/v1/schema", "response": "teburu.webservice.schema.v1"},
            {"method": "POST", "path": "/v1/sessions", "request": "teburu.webservice.create-session.v1", "response": "teburu.webservice.session.v1"},
            {"method": "GET", "path": "/v1/sessions/{id}", "response": "teburu.runtime.session-summary.v1"},
            {"method": "DELETE", "path": "/v1/sessions/{id}", "response": "teburu.webservice.session-deleted.v1"},
            {"method": "GET", "path": "/v1/sessions/{id}/snapshot", "response": "teburu.runtime.session-snapshot.v1"},
            {"method": "POST", "path": "/v1/sessions/{id}/validate", "request": "teburu.webservice.validate-request.v1", "response": "teburu.runtime.validation.v1"},
            {"method": "POST", "path": "/v1/sessions/{id}/inputs", "request": "teburu.runtime.inputs.v1", "response": "teburu.runtime.session-snapshot.v1"},
            {"method": "POST", "path": "/v1/sessions/{id}/recalc", "request": "teburu.webservice.recalc-request.v1", "response": "teburu.webservice.recalc.v1"},
            {"method": "POST", "path": "/v1/sessions/{id}/run", "request": "teburu.webservice.run-request.v1", "response": "teburu.runtime.session-snapshot.v1"},
            {"method": "POST", "path": "/v1/sessions/{id}/responses/inputs", "request": "teburu.webservice.input-responses.v1", "response": "teburu.runtime.session-snapshot.v1"},
            {"method": "POST", "path": "/v1/sessions/{id}/responses/capabilities", "request": "teburu.webservice.capability-responses.v1", "response": "teburu.runtime.session-snapshot.v1"},
            {"method": "POST", "path": "/v1/sessions/{id}/reset", "response": "teburu.runtime.session-snapshot.v1"},
            {"method": "GET", "path": "/v1/sessions/{id}/export?format=json|zip|graph-json", "response": "teburu.bundle.v2"},
            {"method": "POST", "path": "/v1/sessions/{id}/emit", "response": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"},
        ],
    })
}

fn parse_json<T: serde::de::DeserializeOwned>(body: &[u8], context: &str) -> Result<T, AppError> {
    serde_json::from_slice(body)
        .map_err(|error| AppError::bad_request(format!("{context}: {error}")))
}

fn parse_optional_json<T: serde::de::DeserializeOwned + Default>(
    body: &[u8],
    context: &str,
) -> Result<T, AppError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        Ok(T::default())
    } else {
        parse_json(body, context)
    }
}

fn decode_base64_payload(
    field: &str,
    encoded: &str,
    max_bytes: usize,
) -> Result<Vec<u8>, AppError> {
    let limits = Base64Limits {
        max_encoded_bytes: max_bytes,
        max_decoded_bytes: max_bytes,
    };
    decode_with_limits(encoded, &limits)
        .map_err(|error| AppError::bad_request(format!("{field}: {error}")))
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateSessionRequest {
    #[serde(default)]
    workbook_base64: Option<String>,
    #[serde(default)]
    bundle_base64: Option<String>,
    #[serde(default)]
    bundle_format: Option<String>,
    #[serde(default)]
    manifest: Option<Value>,
}

fn create_session(request: &Request, state: &mut State) -> Result<Response, AppError> {
    if state.sessions.len() >= state.config.max_sessions {
        return Err(AppError::session_limit(format!(
            "session limit {} reached; delete an existing session first",
            state.config.max_sessions
        )));
    }
    let payload: CreateSessionRequest = parse_json(&request.body, "create session request")?;
    if payload.workbook_base64.is_some() == payload.bundle_base64.is_some() {
        return Err(AppError::bad_request(
            "provide exactly one of workbook_base64 or bundle_base64",
        ));
    }
    if payload.workbook_base64.is_some() && payload.bundle_format.is_some() {
        return Err(AppError::bad_request(
            "bundle_format is only valid with bundle_base64",
        ));
    }
    let manifest = match payload.manifest.as_ref() {
        Some(Value::Null) | None => BindingManifest::new(),
        Some(value) => {
            let manifest_text = serde_json::to_string(value).map_err(|error| {
                AppError::bad_request(format!("invalid manifest JSON: {error}"))
            })?;
            manifest_from_json(&manifest_text)?
        }
    };
    let config = state.config;
    let (mut runtime, source) = if let Some(encoded) = payload.workbook_base64.as_deref() {
        let bytes = decode_base64_payload("workbook_base64", encoded, config.max_body_bytes)?;
        let runtime = Runtime::from_xlsx(&bytes, manifest)?;
        (runtime, "workbook")
    } else if let Some(encoded) = payload.bundle_base64.as_deref() {
        let bytes = decode_base64_payload("bundle_base64", encoded, config.max_body_bytes)?;
        let format = payload.bundle_format.as_deref().unwrap_or("json");
        let restored = match format {
            "json" => import_bundle_json_bytes(&bytes)?,
            "zip" => import_bundle_zip_bytes(&bytes)?,
            other => {
                return Err(AppError::bad_request(format!(
                    "unsupported bundle_format {other:?}; expected \"json\" or \"zip\""
                )));
            }
        };
        let runtime = Runtime::from_bundle(&restored, manifest, RuntimeOptions::default())?;
        (runtime, "bundle")
    } else {
        return Err(AppError::bad_request(
            "provide exactly one of workbook_base64 or bundle_base64",
        ));
    };
    workflows::register_demo_workflows(runtime.inner_mut())?;
    let summary = parse_json_value(&runtime.summary_json()?)?;
    let manifest_value = parse_json_value(&runtime.manifest_json()?)?;
    let f0_eligible = runtime.base_document().is_f0_eligible();
    let session_state = runtime.session_state().as_str();

    let session_id = format!("s{}", state.next_id);
    state.next_id = state.next_id.saturating_add(1);
    state.sessions.insert(session_id.clone(), runtime);
    Response::json(
        201,
        &json!({
            "schema": "teburu.webservice.session.v1",
            "schema_version": 1,
            "session_id": session_id,
            "source": source,
            "state": session_state,
            "f0_eligible": f0_eligible,
            "manifest": manifest_value,
            "workflows": workflows::WORKFLOW_NAMES,
            "summary": summary,
        }),
    )
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ValidateRequest {
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    policy: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecalcRequest {
    #[serde(default)]
    apply_defaults: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RunRequest {
    workflow: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct InputResponsesRequest {
    #[serde(default)]
    responses: Vec<InputResponseDto>,
    #[serde(default)]
    declines: Vec<String>,
}

fn provide_input_responses(
    request: &Request,
    state: &mut State,
    id: &str,
) -> Result<Response, AppError> {
    let payload: InputResponsesRequest = parse_json(&request.body, "input responses request")?;
    if payload.responses.is_empty() == payload.declines.is_empty() {
        return Err(AppError::bad_request(
            "provide either responses or declines",
        ));
    }
    let responses = payload
        .responses
        .iter()
        .map(InputResponseDto::to_response)
        .collect::<Result<Vec<_>, _>>()?;
    let runtime = state
        .sessions
        .get_mut(id)
        .ok_or_else(|| AppError::not_found(format!("unknown session {id:?}")))?;
    if !responses.is_empty() {
        runtime.provide_inputs(responses)?;
    } else {
        runtime
            .inner_mut()
            .decline_inputs(payload.declines.iter().cloned().map(RequestId::from))?;
    }
    Ok(Response::json_text(200, runtime.snapshot_json()?))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CapabilityResponse {
    id: String,
    result: CapabilityResultDto,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct CapabilityResponsesRequest {
    #[serde(default)]
    results: Vec<CapabilityResponse>,
    #[serde(default)]
    declines: Vec<String>,
}

fn provide_capability_responses(
    request: &Request,
    state: &mut State,
    id: &str,
) -> Result<Response, AppError> {
    let payload: CapabilityResponsesRequest =
        parse_json(&request.body, "capability responses request")?;
    if payload.results.is_empty() == payload.declines.is_empty() {
        return Err(AppError::bad_request("provide either results or declines"));
    }
    let results = payload
        .results
        .iter()
        .map(|response| {
            Ok((
                RequestId::from(response.id.clone()),
                response.result.to_result()?,
            ))
        })
        .collect::<Result<Vec<_>, RuntimeWireError>>()?;
    let runtime = state
        .sessions
        .get_mut(id)
        .ok_or_else(|| AppError::not_found(format!("unknown session {id:?}")))?;
    if !results.is_empty() {
        runtime.provide_capability_results(results)?;
    } else {
        runtime
            .inner_mut()
            .decline_capabilities(payload.declines.iter().cloned().map(RequestId::from))?;
    }
    Ok(Response::json_text(200, runtime.snapshot_json()?))
}

fn reset_session(state: &mut State, id: &str) -> Result<Response, AppError> {
    let runtime = state
        .sessions
        .get_mut(id)
        .ok_or_else(|| AppError::not_found(format!("unknown session {id:?}")))?;
    runtime.reset();
    Ok(Response::json_text(200, runtime.snapshot_json()?))
}

fn export_session(request: &Request, state: &State, id: &str) -> Result<Response, AppError> {
    let format = request.query.get("format").map_or("json", String::as_str);
    let runtime = state
        .sessions
        .get(id)
        .ok_or_else(|| AppError::not_found(format!("unknown session {id:?}")))?;
    match format {
        "json" => {
            let text = export_bundle_json(runtime.base_document())?;
            Ok(Response::json_text(200, text))
        }
        "zip" => {
            let bytes = export_bundle_zip_bytes(runtime.base_document())?;
            Ok(Response::bytes(
                200,
                "application/zip",
                vec![(
                    "Content-Disposition".to_owned(),
                    "attachment; filename=\"workbook-bundle.zip\"".to_owned(),
                )],
                bytes,
            ))
        }
        "graph-json" => {
            let text = export_graph_only_json(runtime.graph())?;
            Ok(Response::json_text(200, text))
        }
        other => Err(AppError::bad_request(format!(
            "unsupported export format {other:?}; expected json, zip, or graph-json"
        ))),
    }
}

fn emit_session(state: &State, id: &str) -> Result<Response, AppError> {
    let runtime = state
        .sessions
        .get(id)
        .ok_or_else(|| AppError::not_found(format!("unknown session {id:?}")))?;
    let emitted = emit_document_default(runtime.base_document())?;
    let report = emitted.report();
    let headers = vec![
        (
            "Content-Disposition".to_owned(),
            "attachment; filename=\"workbook.xlsx\"".to_owned(),
        ),
        (
            "X-Teburu-F0-Byte-Identical".to_owned(),
            report.f0_byte_identical.to_string(),
        ),
        (
            "X-Teburu-Output-Sha256".to_owned(),
            report.output_sha256.clone(),
        ),
    ];
    Ok(Response::bytes(
        200,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        headers,
        emitted.bytes,
    ))
}

const SOURCE_OFFER_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Teburu example webservice — AGPL source offer</title>
</head>
<body>
<h1>Teburu example webservice</h1>
<p>This is an example-only HTTP wrapper around the native Teburu runtime.
Teburu is free software licensed under the
<a href="https://www.gnu.org/licenses/agpl-3.0.html">GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later)</a>.</p>
<p>Corresponding source code for this webservice and the Teburu runtime is available at
<a href="https://github.com/icepuma/teburu-dev">https://github.com/icepuma/teburu-dev</a>
(the repository root also contains the full <code>LICENSE</code> and build instructions).</p>
<p>Under AGPL §13, users interacting with this service over a network may obtain the
corresponding source from the repository URL above.</p>
<p>Endpoints: <code>GET /health</code>, <code>GET /v1/schema</code>,
<code>POST /v1/sessions</code>, and session-scoped validate/inputs/recalc/run/responses/export/emit routes.
See <code>docs/schema/webservice-v1.md</code> in the source repository.</p>
</body>
</html>
"#;

#[cfg(test)]
mod tests;
