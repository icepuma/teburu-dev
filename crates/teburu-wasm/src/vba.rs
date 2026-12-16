//! `VbaProject` and `VbaSession` facade: read-only project inspection, explicit
//! macro/event invocation, resumable prompts/messages/forms/capabilities, and
//! effect reporting.
//!
//! Macros are never auto-run, `vbaProject.bin` is never mutated, and every
//! host-dependent interaction is either supplied by deterministic sandbox
//! configuration, answered by a synchronous JS callback, or suspended as a
//! typed pending request.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use serde::Deserialize;
use serde_json::{Map, Value as JsonValue, json};
use teburu::teburu_core::address::RangeRef;
use teburu::teburu_vba::{
    ArrayDim, CapabilityKind, CapabilityRequest, CapabilityResult, ClipboardData,
    ClipboardOperation, EnvironmentMap, ExecutionEvent, ExecutionLimits, ExecutionReport,
    FormResponse, FormSpec, HostReply, HostServices, InteractionReply, Interpreter, MockResponse,
    MockTransport, NetworkPolicy, PendingInteraction, PendingInteractionKind, Program,
    RuntimeError as VbaRuntimeError, SandboxHost, SessionError, SessionOutcome, SessionState,
    Value, VbaArray, VbaInputRequest, VbaMessage, VbaProject, VbaSession, VbaType,
    VirtualFileSystem, WorkbookEvent, parse_project_forms,
};
use teburu::teburu_wire::base64 as wire_base64;
use teburu::workbook::ImportedWorkbook;
use wasm_bindgen::prelude::*;
use wasm_bindgen::{JsCast, JsValue};

use crate::error::{WasmError, map_facade};
use crate::util::{js_to_json, js_value_to_string, json_to_js};

// ---------------------------------------------------------------------------
// Value conversion
// ---------------------------------------------------------------------------

fn vba_value_from_json(value: &JsonValue) -> Result<Value, WasmError> {
    match value {
        JsonValue::Null => Ok(Value::Null),
        JsonValue::Bool(flag) => Ok(Value::Bool(*flag)),
        JsonValue::String(text) => Ok(Value::String(text.clone())),
        JsonValue::Number(number) => {
            if let Some(integer) = number.as_i64() {
                if let Ok(long) = i32::try_from(integer) {
                    Ok(Value::Long(long))
                } else {
                    Ok(Value::LongLong(integer))
                }
            } else if let Some(float) = number.as_f64() {
                if float.is_finite() {
                    Ok(Value::Double(float))
                } else {
                    Err(WasmError::invalid_argument(
                        "VBA numeric argument must be finite",
                    ))
                }
            } else {
                Err(WasmError::invalid_argument(
                    "VBA numeric argument is not representable",
                ))
            }
        }
        JsonValue::Array(items) => {
            let mut rows: Vec<Vec<Value>> = Vec::new();
            let mut all_rows = !items.is_empty();
            for item in items {
                if let JsonValue::Array(row) = item {
                    let mut converted = Vec::with_capacity(row.len());
                    for cell in row {
                        converted.push(vba_value_from_json(cell)?);
                    }
                    rows.push(converted);
                } else {
                    all_rows = false;
                    break;
                }
            }
            if all_rows && !rows.is_empty() {
                let cols = rows.first().map_or(0, Vec::len);
                let mut elements = Vec::new();
                for row in &rows {
                    if row.len() != cols {
                        return Err(WasmError::invalid_argument("ragged VBA array argument"));
                    }
                    elements.extend(row.iter().cloned());
                }
                let row_count = i32::try_from(rows.len())
                    .map_err(|_| WasmError::invalid_argument("VBA array is too large"))?;
                let col_count = i32::try_from(cols)
                    .map_err(|_| WasmError::invalid_argument("VBA array is too large"))?;
                Ok(Value::Array(Rc::new(RefCell::new(VbaArray {
                    dims: vec![
                        ArrayDim {
                            lower: 0,
                            upper: row_count - 1,
                        },
                        ArrayDim {
                            lower: 0,
                            upper: col_count - 1,
                        },
                    ],
                    elements,
                    base_type: VbaType::Variant,
                }))))
            } else if items.is_empty() {
                Ok(Value::Array(Rc::new(RefCell::new(VbaArray::unallocated(
                    VbaType::Variant,
                )))))
            } else {
                let mut elements = Vec::with_capacity(items.len());
                for item in items {
                    elements.push(vba_value_from_json(item)?);
                }
                let upper = i32::try_from(elements.len())
                    .map_err(|_| WasmError::invalid_argument("VBA array is too large"))?
                    - 1;
                Ok(Value::Array(Rc::new(RefCell::new(VbaArray {
                    dims: vec![ArrayDim { lower: 0, upper }],
                    elements,
                    base_type: VbaType::Variant,
                }))))
            }
        }
        JsonValue::Object(object) => {
            if let Some(kind) = object
                .get("type")
                .or_else(|| object.get("vbType"))
                .and_then(JsonValue::as_str)
            {
                let inner = object.get("value").unwrap_or(&JsonValue::Null);
                return typed_vba_value(kind, inner);
            }
            Err(WasmError::invalid_argument(
                "object VBA argument must use {type, value} typed Variant envelope",
            ))
        }
    }
}

fn typed_vba_value(kind: &str, value: &JsonValue) -> Result<Value, WasmError> {
    let as_number = || -> Result<f64, WasmError> {
        value
            .as_f64()
            .filter(|number| number.is_finite())
            .ok_or_else(|| WasmError::invalid_argument("VBA numeric argument must be finite"))
    };
    let as_int = || -> Result<i64, WasmError> {
        value
            .as_i64()
            .ok_or_else(|| WasmError::invalid_argument("VBA integer argument must be an integer"))
    };
    let as_text = || -> Result<String, WasmError> {
        value
            .as_str()
            .map(ToOwned::to_owned)
            .ok_or_else(|| WasmError::invalid_argument("VBA argument must be a string"))
    };
    match kind.to_ascii_lowercase().as_str() {
        "empty" => Ok(Value::Empty),
        "null" => Ok(Value::Null),
        "bool" | "boolean" => Ok(Value::Bool(value.as_bool().ok_or_else(|| {
            WasmError::invalid_argument("VBA boolean argument must be a bool")
        })?)),
        "byte" => {
            let integer = as_int()?;
            let byte = u8::try_from(integer)
                .map_err(|_| WasmError::invalid_argument("VBA Byte out of range"))?;
            Ok(Value::Byte(byte))
        }
        "integer" => {
            let integer = as_int()?;
            let value = i16::try_from(integer)
                .map_err(|_| WasmError::invalid_argument("VBA Integer out of range"))?;
            Ok(Value::Integer(value))
        }
        "long" => {
            let integer = as_int()?;
            let value = i32::try_from(integer)
                .map_err(|_| WasmError::invalid_argument("VBA Long out of range"))?;
            Ok(Value::Long(value))
        }
        "longlong" => Ok(Value::LongLong(as_int()?)),
        "longptr" => Ok(Value::LongPtr(as_int()?)),
        "single" => Ok(Value::Single(as_number()? as f32)),
        "double" => Ok(Value::Double(as_number()?)),
        "currency" => {
            let number = as_number()?;
            Ok(Value::Currency((number * 10_000.0).round() as i64))
        }
        "decimal" => {
            let text = as_text()?;
            let decimal = teburu::teburu_vba::Decimal::parse(&text)
                .map_err(|error| WasmError::invalid_argument(error.to_string()))?;
            Ok(Value::Decimal(decimal))
        }
        "date" => Ok(Value::Date(as_number()?)),
        "string" => Ok(Value::String(as_text()?)),
        "error" => {
            let integer = as_int()?;
            let number = i32::try_from(integer)
                .map_err(|_| WasmError::invalid_argument("VBA error number out of range"))?;
            Ok(Value::Error(number))
        }
        other => Err(WasmError::invalid_argument(format!(
            "unknown typed VBA argument type {other:?}"
        ))),
    }
}

fn vba_value_to_json(value: &Value) -> JsonValue {
    json!({
        "type": value.type_name(),
        "value": vba_raw_value_to_json(value),
    })
}

fn vba_raw_value_to_json(value: &Value) -> JsonValue {
    match value {
        Value::Empty | Value::Null | Value::Missing => JsonValue::Null,
        Value::Bool(flag) => JsonValue::Bool(*flag),
        Value::Byte(number) => json!(number),
        Value::Integer(number) => json!(number),
        Value::Long(number) => json!(number),
        Value::LongLong(number) | Value::LongPtr(number) => json!(number),
        Value::Single(number) => serde_json::Number::from_f64(f64::from(*number))
            .map_or(JsonValue::Null, JsonValue::Number),
        Value::Double(number) => {
            serde_json::Number::from_f64(*number).map_or(JsonValue::Null, JsonValue::Number)
        }
        Value::Currency(number) => json!(*number as f64 / 10_000.0),
        Value::Decimal(decimal) => JsonValue::String(decimal.to_plain_string()),
        Value::Date(serial) => {
            serde_json::Number::from_f64(*serial).map_or(JsonValue::Null, JsonValue::Number)
        }
        Value::String(text) => JsonValue::String(text.clone()),
        Value::Error(number) => json!({
            "number": number,
            "description": teburu::teburu_vba::vba_error_description(*number),
        }),
        Value::Object(object) => json!({
            "object": object.as_ref().map_or_else(|| "Nothing".to_owned(), teburu::teburu_vba::ObjectRef::describe),
        }),
        Value::Array(array) => match array.try_borrow() {
            Ok(array) => {
                let dims = &array.dims;
                if dims.len() == 2 {
                    let cols = dims[1].len();
                    let mut rows = Vec::new();
                    let mut index = 0usize;
                    while index < array.elements.len() {
                        let end = (index + cols).min(array.elements.len());
                        rows.push(JsonValue::Array(
                            array.elements[index..end]
                                .iter()
                                .map(vba_raw_value_to_json)
                                .collect(),
                        ));
                        index = end;
                        if cols == 0 {
                            break;
                        }
                    }
                    JsonValue::Array(rows)
                } else {
                    JsonValue::Array(array.elements.iter().map(vba_raw_value_to_json).collect())
                }
            }
            Err(_) => JsonValue::Null,
        },
        Value::Udt(udt) => match udt.try_borrow() {
            Ok(udt) => {
                let mut map = Map::new();
                map.insert(
                    "typeName".to_owned(),
                    JsonValue::String(udt.type_name.clone()),
                );
                let mut fields = Map::new();
                for (name, field) in &udt.fields {
                    fields.insert(name.clone(), vba_raw_value_to_json(&field.value));
                }
                map.insert("fields".to_owned(), JsonValue::Object(fields));
                JsonValue::Object(map)
            }
            Err(_) => JsonValue::Null,
        },
    }
}

fn vba_args_from_js(args: Option<JsValue>) -> Result<Vec<Value>, WasmError> {
    let Some(args) = args else {
        return Ok(Vec::new());
    };
    if args.is_undefined() || args.is_null() {
        return Ok(Vec::new());
    }
    let json = js_to_json(args)?;
    match json {
        JsonValue::Array(items) => items.iter().map(vba_value_from_json).collect(),
        other => Ok(vec![vba_value_from_json(&other)?]),
    }
}

// ---------------------------------------------------------------------------
// Host configuration and callbacks
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct VbaLimitsOptions {
    max_steps: Option<u64>,
    max_call_depth: Option<usize>,
    max_array_cells: Option<usize>,
    max_string_bytes: Option<usize>,
    max_collection_items: Option<usize>,
    max_objects: Option<usize>,
}

impl VbaLimitsOptions {
    fn apply(&self, limits: &mut ExecutionLimits) {
        if let Some(value) = self.max_steps {
            limits.max_steps = value;
        }
        if let Some(value) = self.max_call_depth {
            limits.max_call_depth = value;
        }
        if let Some(value) = self.max_array_cells {
            limits.max_array_cells = value;
        }
        if let Some(value) = self.max_string_bytes {
            limits.max_string_bytes = value;
        }
        if let Some(value) = self.max_collection_items {
            limits.max_collection_items = value;
        }
        if let Some(value) = self.max_objects {
            limits.max_objects = value;
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct VfsOptions {
    default_mount: Option<bool>,
    read_only: Option<bool>,
    files: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ClipboardOptions {
    text: Option<String>,
    bytes_base64: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct HttpRouteOptions {
    method: String,
    url: String,
    status: Option<u16>,
    headers: Option<BTreeMap<String, String>>,
    body: Option<String>,
    timeout_ms: Option<u64>,
    fail: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct HttpOptions {
    allowed_domains: Option<Vec<String>>,
    require_consent: Option<bool>,
    default_response: Option<HttpRouteOptions>,
    routes: Option<Vec<HttpRouteOptions>>,
    allow_private_network: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct VbaHostOptions {
    now_serial: Option<f64>,
    timer_seconds: Option<f64>,
    locale: Option<String>,
    code_page: Option<u16>,
    rng_seed: Option<u64>,
    environment: Option<BTreeMap<String, String>>,
    inputs: Option<Vec<String>>,
    message_responses: Option<Vec<u32>>,
    accept_messages: Option<bool>,
    defer_inputs: Option<bool>,
    defer_messages: Option<bool>,
    defer_forms: Option<bool>,
    defer_http: Option<bool>,
    defer_pickers: Option<bool>,
    vfs: Option<VfsOptions>,
    clipboard: Option<ClipboardOptions>,
    pickers: Option<Vec<Vec<String>>>,
    forms: Option<Vec<FormResponseOptions>>,
    http: Option<HttpOptions>,
    external_objects: Option<BTreeMap<String, BTreeMap<String, String>>>,
    external_data: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct FormResponseOptions {
    values: BTreeMap<String, String>,
    cancelled: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct VbaSessionOptions {
    password: Option<String>,
    limits: Option<VbaLimitsOptions>,
    host: Option<VbaHostOptions>,
    enable_object_model: Option<bool>,
    enable_default_factories: Option<bool>,
    init_events_enabled: Option<bool>,
    event_max_depth: Option<usize>,
    event_max_handlers: Option<usize>,
    max_resumes: Option<usize>,
}

fn build_sandbox_host(options: Option<&VbaHostOptions>) -> Result<SandboxHost, WasmError> {
    let mut host = SandboxHost::new();
    let Some(options) = options else {
        return Ok(host);
    };
    if let Some(now_serial) = options.now_serial {
        host.now_serial = Some(now_serial);
    }
    if let Some(timer_seconds) = options.timer_seconds {
        host.timer_seconds = Some(timer_seconds);
    }
    if let Some(locale) = &options.locale {
        host.locale = locale.clone();
    }
    if let Some(code_page) = options.code_page {
        host.code_page = code_page;
    }
    if let Some(seed) = options.rng_seed {
        host.rng_seed = seed;
    }
    if let Some(defer) = options.defer_inputs {
        host.defer_inputs = defer;
    }
    if let Some(defer) = options.defer_messages {
        host.defer_messages = defer;
    }
    if let Some(defer) = options.defer_forms {
        host.defer_forms = defer;
    }
    if let Some(defer) = options.defer_http {
        host.defer_http = defer;
    }
    if let Some(defer) = options.defer_pickers {
        host.defer_pickers = defer;
    }
    if let Some(accept) = options.accept_messages {
        host.accept_messages = accept;
    }
    if let Some(inputs) = &options.inputs {
        for input in inputs {
            host.inputs.push_back(input.clone());
        }
    }
    if let Some(responses) = &options.message_responses {
        for response in responses {
            host.message_responses.push_back(*response);
        }
    }
    if let Some(environment) = &options.environment {
        let mut map = EnvironmentMap::new();
        for (name, value) in environment {
            map.insert(name.clone(), value.clone()).map_err(|error| {
                WasmError::invalid_argument(format!("invalid environment entry {name:?}: {error}"))
            })?;
        }
        host.environment = map;
    }
    if let Some(vfs) = &options.vfs {
        let default_mount = vfs.default_mount.unwrap_or(true);
        if default_mount {
            let mut filesystem = VirtualFileSystem::sandbox();
            if let Some(files) = &vfs.files {
                for (path, content) in files {
                    filesystem
                        .write(path, content.as_bytes(), false)
                        .map_err(|error| {
                            WasmError::invalid_argument(format!(
                                "invalid VFS fixture {path:?}: {error}"
                            ))
                        })?;
                }
            }
            host.vfs = filesystem;
        }
    }
    if let Some(clipboard) = &options.clipboard {
        if let Some(text) = &clipboard.text {
            host.clipboard
                .set_text(text.clone())
                .map_err(WasmError::invalid_argument)?;
        }
        if let Some(encoded) = &clipboard.bytes_base64 {
            let bytes = wire_base64::decode(encoded).map_err(|error| {
                WasmError::invalid_argument(format!("invalid clipboard base64: {error}"))
            })?;
            host.clipboard
                .set_bytes(bytes)
                .map_err(WasmError::invalid_argument)?;
        }
    }
    if let Some(pickers) = &options.pickers {
        host.pickers_enabled = true;
        for selection in pickers {
            host.picker_selections.push_back(selection.clone());
        }
    }
    if let Some(forms) = &options.forms {
        for form in forms {
            host.form_responses.push_back(FormResponse {
                values: form.values.clone(),
                cancelled: form.cancelled,
            });
        }
    }
    if let Some(http) = &options.http {
        let mut policy = NetworkPolicy::allow(http.allowed_domains.clone().unwrap_or_default());
        if let Some(consent) = http.require_consent {
            policy.require_consent = consent;
        }
        if http.allow_private_network.unwrap_or(false) {
            policy.allow_private_network = true;
        }
        let mut transport = MockTransport::new();
        let to_response = |route: &HttpRouteOptions| -> Result<MockResponse, WasmError> {
            if let Some(fail) = &route.fail {
                return Ok(MockResponse::Fail(fail.clone()));
            }
            if let Some(delay) = route.timeout_ms {
                return Ok(MockResponse::Timeout { delay_ms: delay });
            }
            Ok(MockResponse::Respond {
                status: route.status.unwrap_or(200),
                headers: route.headers.clone().unwrap_or_default(),
                body: route.body.clone().unwrap_or_default().into_bytes(),
            })
        };
        if let Some(routes) = &http.routes {
            for route in routes {
                transport = transport.with_route(
                    route.method.clone(),
                    route.url.clone(),
                    to_response(route)?,
                );
            }
        }
        if let Some(default) = &http.default_response {
            transport = transport.with_default(to_response(default)?);
        }
        host = host.with_network(policy, transport);
    }
    if let Some(objects) = &options.external_objects {
        host.external_objects = objects.clone();
    }
    if let Some(data) = &options.external_data {
        for (source, body) in data {
            host.external_data
                .insert(source.clone(), body.clone().into_bytes());
        }
    }
    Ok(host)
}

#[derive(Default)]
struct VbaCallbackState {
    on_input: Option<js_sys::Function>,
    on_message: Option<js_sys::Function>,
    on_capability: Option<js_sys::Function>,
    error: Option<WasmError>,
}

struct VbaBridgeHost {
    base: SandboxHost,
    callbacks: Rc<RefCell<VbaCallbackState>>,
}

impl VbaBridgeHost {
    fn record_error(&self, error: WasmError) {
        let mut state = self.callbacks.borrow_mut();
        if state.error.is_none() {
            state.error = Some(error);
        }
    }
}

impl HostServices for VbaBridgeHost {
    fn now_serial(&mut self) -> Option<f64> {
        self.base.now_serial()
    }
    fn timer_seconds(&mut self) -> Option<f64> {
        self.base.timer_seconds()
    }
    fn locale(&self) -> &str {
        self.base.locale()
    }
    fn code_page(&self) -> u16 {
        self.base.code_page()
    }
    fn random_seed(&mut self) -> Option<u64> {
        self.base.random_seed()
    }
    fn emit_message(&mut self, message: &VbaMessage) -> bool {
        self.base.emit_message(message)
    }
    fn environ(&mut self, name: &str) -> Option<String> {
        self.base.environ(name)
    }
    fn request_input(&mut self, request: &VbaInputRequest) -> HostReply<String> {
        let callback = self.callbacks.borrow().on_input.clone();
        if let Some(callback) = callback {
            let payload = json!({
                "prompt": request.prompt,
                "title": request.title,
                "defaultValue": request.default_value,
                "kind": request.kind,
            });
            if let Ok(payload_js) = json_to_js(payload) {
                match callback.call1(&JsValue::NULL, &payload_js) {
                    Ok(result) => {
                        if result.is_null() || result.is_undefined() {
                            // Fall through to the configured sandbox behavior.
                        } else if let Some(text) = result.as_string() {
                            return HostReply::Ready(text);
                        } else {
                            self.record_error(WasmError::invalid_argument(
                                "onInput callback must return a string, null, or undefined",
                            ));
                            return HostReply::Denied {
                                code: "vba.host.callback_error".to_owned(),
                                detail: "onInput callback returned an unsupported value".to_owned(),
                            };
                        }
                    }
                    Err(error) => {
                        self.record_error(WasmError::new(
                            "teburu.host_callback_failed",
                            format!("onInput callback threw: {}", js_value_to_string(&error)),
                        ));
                        return HostReply::Denied {
                            code: "vba.host.callback_error".to_owned(),
                            detail: "onInput callback threw".to_owned(),
                        };
                    }
                }
            }
        }
        self.base.request_input(request)
    }
    fn respond_message(&mut self, message: &VbaMessage) -> HostReply<u32> {
        let callback = self.callbacks.borrow().on_message.clone();
        if let Some(callback) = callback {
            let payload = json!({
                "prompt": message.prompt,
                "title": message.title,
                "buttons": message.buttons,
                "kind": message.kind,
            });
            if let Ok(payload_js) = json_to_js(payload) {
                match callback.call1(&JsValue::NULL, &payload_js) {
                    Ok(result) => {
                        if result.is_null() || result.is_undefined() {
                            // Fall through.
                        } else if let Some(button) = result.as_f64() {
                            if button.is_finite() && button >= 0.0 {
                                return HostReply::Ready(button as u32);
                            }
                        } else {
                            self.record_error(WasmError::invalid_argument(
                                "onMessage callback must return a button number, null, or undefined",
                            ));
                            return HostReply::Denied {
                                code: "vba.host.callback_error".to_owned(),
                                detail: "onMessage callback returned an unsupported value"
                                    .to_owned(),
                            };
                        }
                    }
                    Err(error) => {
                        self.record_error(WasmError::new(
                            "teburu.host_callback_failed",
                            format!("onMessage callback threw: {}", js_value_to_string(&error)),
                        ));
                        return HostReply::Denied {
                            code: "vba.host.callback_error".to_owned(),
                            detail: "onMessage callback threw".to_owned(),
                        };
                    }
                }
            }
        }
        self.base.respond_message(message)
    }
    fn resolve_capability(&mut self, request: &CapabilityRequest) -> HostReply<CapabilityResult> {
        let callback = self.callbacks.borrow().on_capability.clone();
        if let Some(callback) = callback {
            let payload = vba_capability_request_json(request);
            if let Ok(payload_js) = json_to_js(payload) {
                match callback.call1(&JsValue::NULL, &payload_js) {
                    Ok(result) => {
                        if result.is_null() || result.is_undefined() {
                            // Fall through.
                        } else {
                            match js_to_json(result)
                                .and_then(|json| vba_capability_result_from_json(&json))
                            {
                                Ok(result) => return HostReply::Ready(result),
                                Err(error) => {
                                    self.record_error(error);
                                    return HostReply::Denied {
                                        code: "vba.host.callback_error".to_owned(),
                                        detail: "onCapability callback returned an invalid result"
                                            .to_owned(),
                                    };
                                }
                            }
                        }
                    }
                    Err(error) => {
                        self.record_error(WasmError::new(
                            "teburu.host_callback_failed",
                            format!(
                                "onCapability callback threw: {}",
                                js_value_to_string(&error)
                            ),
                        ));
                        return HostReply::Denied {
                            code: "vba.host.callback_error".to_owned(),
                            detail: "onCapability callback threw".to_owned(),
                        };
                    }
                }
            }
        }
        self.base.resolve_capability(request)
    }
}

// ---------------------------------------------------------------------------
// Project handle
// ---------------------------------------------------------------------------

/// JS `VbaProject` handle (read-only `vbaProject.bin` inspection).
#[wasm_bindgen(js_name = "VbaProject")]
pub struct VbaProjectHandle {
    project: VbaProject,
    program: Option<Program>,
    program_error: Option<String>,
}

impl std::fmt::Debug for VbaProjectHandle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("VbaProjectHandle")
            .field("modules", &self.project.modules().len())
            .finish()
    }
}

#[wasm_bindgen(js_class = "VbaProject")]
impl VbaProjectHandle {
    /// Parses a `vbaProject.bin` payload read-only.
    pub fn parse(bytes: &[u8]) -> Result<VbaProjectHandle, JsValue> {
        Self::parse_internal(bytes).map_err(|error| error.to_js())
    }

    /// Extracts and parses the `vbaProject.bin` part from workbook bytes.
    #[wasm_bindgen(js_name = "fromWorkbookBytes")]
    pub fn from_workbook_bytes(bytes: &[u8]) -> Result<VbaProjectHandle, JsValue> {
        let result = (|| -> Result<VbaProjectHandle, WasmError> {
            let imported = ImportedWorkbook::from_bytes(bytes).map_err(map_facade)?;
            let project_bytes = imported.vba_project_bytes().ok_or_else(|| {
                WasmError::not_found("workbook does not contain a vbaProject.bin part")
            })?;
            Self::parse_internal(project_bytes)
        })();
        result.map_err(|error| error.to_js())
    }

    /// Returns a compact project summary.
    pub fn summary(&self) -> Result<JsValue, JsValue> {
        let metadata = self.project.metadata();
        let value = json!({
            "name": metadata.name,
            "protected": self.project.is_protected(),
            "executable": self.project.ensure_executable().is_ok(),
            "modules": self.project.modules().iter().map(|module| json!({
                "name": module.name,
                "kind": module.kind.as_str(),
                "streamName": module.stream_name,
                "readOnly": module.read_only,
                "private": module.private,
                "procedureCount": module.procedures.len(),
            })).collect::<Vec<_>>(),
            "warningCount": self.project.warnings().len(),
            "referenceCount": metadata.references.len(),
            "codepage": metadata.codepage,
            "programParsed": self.program.is_some(),
            "programError": self.program_error,
        });
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Returns project metadata.
    pub fn metadata(&self) -> Result<JsValue, JsValue> {
        let metadata = self.project.metadata();
        let value = json!({
            "name": metadata.name,
            "codepage": metadata.codepage,
            "sysKind": metadata.sys_kind,
            "lcid": metadata.lcid,
            "lcidInvoke": metadata.lcid_invoke,
            "id": metadata.id,
            "description": metadata.description,
            "helpFilePath": metadata.help_file_path,
            "helpContext": metadata.help_context,
            "constants": metadata.constants,
            "version": metadata.version.as_ref().map(|version| json!({
                "major": version.major,
                "minor": version.minor,
            })),
            "references": metadata.references.iter().map(|reference| json!({
                "name": reference.name,
                "kind": format!("{:?}", reference.kind),
                "libid": reference.libid.as_ref().map(|libid| format!("{libid:?}")),
            })).collect::<Vec<_>>(),
        });
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Lists modules with kind, stream name, and procedure count.
    pub fn modules(&self) -> Result<JsValue, JsValue> {
        let value = json!(
            self.project
                .modules()
                .iter()
                .map(|module| json!({
                    "name": module.name,
                    "kind": module.kind.as_str(),
                    "streamName": module.stream_name,
                    "docString": module.doc_string,
                    "readOnly": module.read_only,
                    "private": module.private,
                    "procedures": module.procedures.iter().map(|procedure| json!({
                        "name": procedure.name,
                        "kind": format!("{:?}", procedure.kind),
                    })).collect::<Vec<_>>(),
                }))
                .collect::<Vec<_>>()
        );
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Lists all parsed procedures with parameters and macro/UDF flags.
    pub fn procedures(&self) -> Result<JsValue, JsValue> {
        let program = self.program_ref().map_err(|error| error.to_js())?;
        let index = program.index();
        let value = json!(
            index
                .procedures
                .iter()
                .map(procedure_symbol_json)
                .collect::<Vec<_>>()
        );
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Lists callable macro candidates (public `Sub`/`Function`).
    pub fn macros(&self) -> Result<JsValue, JsValue> {
        let program = self.program_ref().map_err(|error| error.to_js())?;
        let index = program.index();
        let value = json!(
            index
                .macros
                .iter()
                .map(|candidate| json!({
                    "module": candidate.module,
                    "name": candidate.name,
                    "kind": format!("{:?}", candidate.kind),
                    "visibility": format!("{:?}", candidate.visibility),
                }))
                .collect::<Vec<_>>()
        );
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Lists public UDF candidates.
    pub fn udfs(&self) -> Result<JsValue, JsValue> {
        let program = self.program_ref().map_err(|error| error.to_js())?;
        let index = program.index();
        let value = json!(
            index
                .udfs
                .iter()
                .map(|candidate| json!({
                    "module": candidate.module,
                    "name": candidate.name,
                    "kind": format!("{:?}", candidate.kind),
                    "visibility": format!("{:?}", candidate.visibility),
                }))
                .collect::<Vec<_>>()
        );
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Lists event procedures.
    #[wasm_bindgen(js_name = "eventProcedures")]
    pub fn event_procedures(&self) -> Result<JsValue, JsValue> {
        let program = self.program_ref().map_err(|error| error.to_js())?;
        let index = program.index();
        let value = json!(
            index
                .event_procedures
                .iter()
                .map(|event| json!({
                    "module": event.module,
                    "moduleKind": event.module_kind.as_str(),
                    "name": event.name,
                    "objectName": event.object_name,
                    "eventName": event.event_name,
                }))
                .collect::<Vec<_>>()
        );
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Parses and lists project forms with structured form input specs.
    pub fn forms(&self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let forms = parse_project_forms(&self.project).map_err(|error| {
                WasmError::new("teburu.vba_forms", error.to_string()).with_details(json!({
                    "kind": "vba_forms",
                    "code": error.code,
                    "line": error.line,
                }))
            })?;
            Ok(JsonValue::Array(
                forms
                    .iter()
                    .map(|form| {
                        json!({
                            "name": form.name,
                            "spec": vba_form_spec_json(&form.spec),
                            "controls": form.controls.iter().map(|control| json!({
                                "controlType": control.control_type,
                                "name": control.name,
                                "properties": control.properties,
                            })).collect::<Vec<_>>(),
                        })
                    })
                    .collect(),
            ))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Returns non-fatal parse warnings.
    pub fn warnings(&self) -> Result<JsValue, JsValue> {
        let value = json!(
            self.project
                .warnings()
                .iter()
                .map(|warning| json!({
                    "code": warning.code,
                    "message": warning.message,
                    "offset": warning.offset,
                }))
                .collect::<Vec<_>>()
        );
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Returns whether the project is protected/locked.
    #[wasm_bindgen(js_name = "isProtected")]
    pub fn is_protected(&self) -> bool {
        self.project.is_protected()
    }

    /// Returns whether the project can execute without a password.
    #[wasm_bindgen(js_name = "isExecutable")]
    pub fn is_executable(&self) -> bool {
        self.project.ensure_executable().is_ok()
    }

    /// Verifies a project password without mutating project bytes.
    #[wasm_bindgen(js_name = "verifyPassword")]
    pub fn verify_password(&self, password: &str) -> Result<bool, JsValue> {
        self.project
            .verify_password(password)
            .map_err(|error| map_facade(teburu::FacadeError::Vba(error)).to_js())
    }

    /// Reads decoded VBA text after checking project access.
    ///
    /// # Errors
    ///
    /// Returns an error for a locked project or unknown module.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen receives optional JS strings as owned values"
    )]
    #[wasm_bindgen(js_name = "moduleSource")]
    pub fn module_source(&self, name: &str, password: Option<String>) -> Result<String, JsValue> {
        self.project
            .ensure_executable_with_password(password.as_deref())
            .map_err(|error| map_facade(teburu::FacadeError::Vba(error)).to_js())?;
        self.project
            .module(name)
            .map(|module| module.source.clone())
            .ok_or_else(|| WasmError::not_found(format!("Unknown VBA module: {name}")).to_js())
    }

    /// Compiles a separate in-memory project. Never runs code or rewrites workbook bytes.
    ///
    /// # Errors
    ///
    /// Returns an error if access, module lookup, limits or compilation fail.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen receives optional JS strings as owned values"
    )]
    #[wasm_bindgen(js_name = "withModuleSource")]
    pub fn with_module_source(
        &self,
        name: &str,
        source: String,
        password: Option<String>,
    ) -> Result<VbaProjectHandle, JsValue> {
        let project = self
            .project
            .with_module_source(name, source, password.as_deref())
            .map_err(|error| map_facade(teburu::FacadeError::Vba(error)).to_js())?;
        let program = Program::from_project(&project, &teburu::teburu_vba::ParserLimits::default())
            .map_err(|error| map_facade(teburu::FacadeError::VbaParse(error)).to_js())?;
        // Use the same sandbox as imported projects. A diagnostic in one
        // procedure does not prevent inspecting or invoking other procedures.
        Ok(Self {
            project,
            program: Some(program),
            program_error: None,
        })
    }

    /// Creates a resumable macro session for this project.
    #[wasm_bindgen(js_name = "createSession")]
    pub fn create_session(&self, options: Option<JsValue>) -> Result<VbaSessionHandle, JsValue> {
        VbaSessionHandle::from_project_handle(self, options).map_err(|error| error.to_js())
    }

    /// Convenience: creates a session and starts one macro invocation.
    #[wasm_bindgen(js_name = "runMacro")]
    pub fn run_macro(
        &self,
        procedure: &str,
        args: Option<JsValue>,
        options: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let mut session = VbaSessionHandle::from_project_handle(self, options)?;
            let parsed_args = vba_args_from_js(args)?;
            session.start_with_args(procedure, &parsed_args)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Convenience: creates a session and triggers one event.
    #[wasm_bindgen(js_name = "runEvent")]
    pub fn run_event(
        &self,
        event: JsValue,
        args: Option<JsValue>,
        options: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let mut session = VbaSessionHandle::from_project_handle(self, options)?;
            let parsed_event = workbook_event_from_js(event)?;
            let parsed_args = vba_args_from_js(args)?;
            session.start_event_with_args(&parsed_event, &parsed_args)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }
}

impl VbaProjectHandle {
    pub(crate) fn parse_internal(bytes: &[u8]) -> Result<Self, WasmError> {
        let project = VbaProject::parse(bytes)
            .map_err(|error| map_facade(teburu::FacadeError::Vba(error)))?;
        let (program, program_error) =
            match Program::from_project(&project, &teburu::teburu_vba::ParserLimits::default()) {
                Ok(program) => (Some(program), None),
                Err(error) => (None, Some(error.to_string())),
            };
        Ok(Self {
            project,
            program,
            program_error,
        })
    }

    fn program_ref(&self) -> Result<&Program, WasmError> {
        match &self.program {
            Some(program) => Ok(program),
            None => Err(WasmError::new(
                "teburu.vba_parse",
                self.program_error
                    .clone()
                    .unwrap_or_else(|| "VBA project could not be compiled".to_owned()),
            )),
        }
    }
}

fn procedure_symbol_json(procedure: &teburu::teburu_vba::ProcedureSymbol) -> JsonValue {
    json!({
        "module": procedure.module,
        "moduleKind": procedure.module_kind.as_str(),
        "startLine": procedure.span.start_line,
        "name": procedure.name,
        "kind": format!("{:?}", procedure.kind),
        "visibility": format!("{:?}", procedure.visibility),
        "isDefault": procedure.is_default,
        "isStatic": procedure.is_static,
        "isEvent": procedure.is_event_procedure,
        "isUdf": procedure.is_udf_candidate,
        "isMacro": procedure.is_macro_candidate,
        "returnType": procedure.return_type,
        "parameters": procedure.parameters.iter().map(|parameter| json!({
            "name": parameter.name,
            "passMode": parameter.pass_mode.map(|mode| format!("{mode:?}")),
            "optional": parameter.optional,
            "paramArray": parameter.param_array,
            "isArray": parameter.is_array,
            "typeName": parameter.type_name,
        })).collect::<Vec<_>>(),
    })
}

fn vba_form_spec_json(spec: &FormSpec) -> JsonValue {
    json!({
        "name": spec.name,
        "title": spec.title,
        "description": spec.description,
        "submitLabel": spec.submit_label,
        "cancelLabel": spec.cancel_label,
        "maxResponseBytes": spec.max_response_bytes,
        "fields": spec.fields.iter().map(|field| json!({
            "name": field.name,
            "label": field.label,
            "valueType": field.value_type.as_str(),
            "defaultValue": field.default_value,
            "required": field.required,
            "validation": {
                "min": field.validation.min,
                "max": field.validation.max,
                "minLength": field.validation.min_length,
                "maxLength": field.validation.max_length,
                "allowedValues": field.validation.allowed_values,
                "requiredPrefix": field.validation.required_prefix,
            },
            "options": field.options,
            "events": field.events,
            "controlType": field.control_type,
        })).collect::<Vec<_>>(),
    })
}

// ---------------------------------------------------------------------------
// Session handle
// ---------------------------------------------------------------------------

/// JS `VbaSession` handle for resumable macro/event execution.
#[wasm_bindgen(js_name = "VbaSession")]
pub struct VbaSessionHandle {
    session: VbaSession,
    callbacks: Rc<RefCell<VbaCallbackState>>,
}

impl std::fmt::Debug for VbaSessionHandle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("VbaSessionHandle")
            .field("state", &vba_state_name(self.session.state()))
            .finish()
    }
}

#[wasm_bindgen(js_class = "VbaSession")]
impl VbaSessionHandle {
    /// Starts a macro procedure (`runMacro`/`invoke`).
    #[wasm_bindgen(js_name = "runMacro")]
    pub fn run_macro(
        &mut self,
        procedure: &str,
        args: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let parsed_args = vba_args_from_js(args)?;
            self.start_with_args(procedure, &parsed_args)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Alias of `runMacro`.
    pub fn invoke(&mut self, procedure: &str, args: Option<JsValue>) -> Result<JsValue, JsValue> {
        self.run_macro(procedure, args)
    }

    /// Alias of `runMacro`.
    pub fn start(&mut self, procedure: &str, args: Option<JsValue>) -> Result<JsValue, JsValue> {
        self.run_macro(procedure, args)
    }

    /// Triggers an explicit workbook/sheet/application/custom event.
    #[wasm_bindgen(js_name = "triggerEvent")]
    pub fn trigger_event(
        &mut self,
        event: JsValue,
        args: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let parsed = workbook_event_from_js(event)?;
            let parsed_args = vba_args_from_js(args)?;
            self.start_event_with_args(&parsed, &parsed_args)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Resumes the session with a generic typed reply:
    /// `{kind:"input", value}` | `{kind:"message", button}` |
    /// `{kind:"capability", result}` | `{kind:"cancelled"}` |
    /// `{kind:"denied", code?, detail?}` | `{kind:"timeout", detail?}`.
    pub fn resume(&mut self, reply: JsValue) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let json = js_to_json(reply)?;
            let object = json.as_object().ok_or_else(|| {
                WasmError::invalid_argument("resume expects a reply object with `kind`")
            })?;
            let kind = object
                .get("kind")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| WasmError::invalid_argument("reply object missing string `kind`"))?;
            let reply = match kind {
                "input" => InteractionReply::Input(
                    object
                        .get("value")
                        .and_then(JsonValue::as_str)
                        .ok_or_else(|| {
                            WasmError::invalid_argument("input reply needs string `value`")
                        })?
                        .to_owned(),
                ),
                "message" => {
                    let button = object
                        .get("button")
                        .and_then(JsonValue::as_u64)
                        .and_then(|value| u32::try_from(value).ok())
                        .ok_or_else(|| {
                            WasmError::invalid_argument("message reply needs integer `button`")
                        })?;
                    InteractionReply::Message(button)
                }
                "capability" => {
                    let result = object.get("result").ok_or_else(|| {
                        WasmError::invalid_argument("capability reply needs `result`")
                    })?;
                    InteractionReply::Capability(vba_capability_result_from_json(result)?)
                }
                "cancelled" | "cancel" => InteractionReply::Cancelled,
                "denied" => InteractionReply::Denied {
                    code: object
                        .get("code")
                        .and_then(JsonValue::as_str)
                        .unwrap_or("vba.capability.declined")
                        .to_owned(),
                    detail: object
                        .get("detail")
                        .and_then(JsonValue::as_str)
                        .unwrap_or("request declined by host")
                        .to_owned(),
                },
                "timeout" => InteractionReply::Timeout {
                    detail: object
                        .get("detail")
                        .and_then(JsonValue::as_str)
                        .unwrap_or("host interaction timed out")
                        .to_owned(),
                },
                other => {
                    return Err(WasmError::invalid_argument(format!(
                        "unknown reply kind {other:?}"
                    )));
                }
            };
            let outcome = self
                .session
                .resume(reply)
                .map_err(|error| map_session_error(&error))?;
            self.check_callback_error()?;
            outcome_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Supplies an `InputBox` response for the pending input request id.
    #[wasm_bindgen(js_name = "provideInput")]
    pub fn provide_input(&mut self, request_id: &str, value: &str) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let outcome = self
                .session
                .provide_input(request_id, value)
                .map_err(|error| map_session_error(&error))?;
            self.check_callback_error()?;
            outcome_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Supplies a `MsgBox` button response for the pending message request id.
    #[wasm_bindgen(js_name = "provideMessage")]
    pub fn provide_message(&mut self, request_id: &str, button: u32) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let outcome = self
                .session
                .provide_message(request_id, button)
                .map_err(|error| map_session_error(&error))?;
            self.check_callback_error()?;
            outcome_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Supplies a typed capability result for the pending request id.
    #[wasm_bindgen(js_name = "provideCapability")]
    pub fn provide_capability(
        &mut self,
        request_id: &str,
        result: JsValue,
    ) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let json = js_to_json(result)?;
            let capability = vba_capability_result_from_json(&json)?;
            let outcome = self
                .session
                .provide_capability(request_id, capability)
                .map_err(|error| map_session_error(&error))?;
            self.check_callback_error()?;
            outcome_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Declines the pending interaction with a typed denial.
    pub fn decline(&mut self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let outcome = self
                .session
                .decline()
                .map_err(|error| map_session_error(&error))?;
            self.check_callback_error()?;
            outcome_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Cancels the pending interaction deterministically.
    #[wasm_bindgen(js_name = "cancelPending")]
    pub fn cancel_pending(&mut self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let outcome = self
                .session
                .cancel_pending()
                .map_err(|error| map_session_error(&error))?;
            self.check_callback_error()?;
            outcome_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Resolves the pending interaction with a typed timeout.
    pub fn timeout(&mut self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let outcome = self
                .session
                .timeout()
                .map_err(|error| map_session_error(&error))?;
            self.check_callback_error()?;
            outcome_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Cancels the active execution and discards pending state.
    pub fn cancel(&mut self) {
        self.session.cancel();
    }

    /// Resets the session to the interpreter baseline.
    pub fn reset(&mut self) {
        self.session.reset();
    }

    /// Returns the session state name.
    pub fn state(&self) -> String {
        vba_state_name(self.session.state()).to_owned()
    }

    /// Returns the pending interaction object, or `null`.
    pub fn pending(&self) -> Result<JsValue, JsValue> {
        let value = self
            .session
            .pending()
            .map_or(JsonValue::Null, pending_interaction_json);
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Returns the current execution report (state, result, error, fuel,
    /// events, messages, effects, pending).
    pub fn report(&self) -> Result<JsValue, JsValue> {
        let value = execution_report_json(self.session.report());
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Returns execution events.
    pub fn events(&self) -> Result<JsValue, JsValue> {
        let value = JsonValue::Array(
            self.session
                .report()
                .events
                .iter()
                .map(execution_event_json)
                .collect(),
        );
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Returns message/prompt/form events from the current report.
    pub fn messages(&self) -> Result<JsValue, JsValue> {
        let value = JsonValue::Array(
            self.session
                .report()
                .events
                .iter()
                .filter(|event| {
                    matches!(
                        event,
                        ExecutionEvent::Message { .. }
                            | ExecutionEvent::Prompt { .. }
                            | ExecutionEvent::FormShown { .. }
                            | ExecutionEvent::FormResult { .. }
                    )
                })
                .map(execution_event_json)
                .collect(),
        );
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Returns VFS file effects from the current report.
    #[wasm_bindgen(js_name = "fileEffects")]
    pub fn file_effects(&self) -> Result<JsValue, JsValue> {
        let value = JsonValue::Array(
            self.session
                .report()
                .file_effects()
                .into_iter()
                .map(|effect| {
                    json!({
                        "kind": file_effect_kind(effect.kind),
                        "path": effect.path,
                        "source": effect.source,
                        "bytes": effect.bytes,
                    })
                })
                .collect(),
        );
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Returns network effects from the current report.
    #[wasm_bindgen(js_name = "networkEffects")]
    pub fn network_effects(&self) -> Result<JsValue, JsValue> {
        let value = JsonValue::Array(
            self.session
                .report()
                .network_effects()
                .into_iter()
                .map(|effect| {
                    json!({
                        "method": effect.method,
                        "url": effect.url,
                        "finalUrl": effect.final_url,
                        "status": effect.status,
                        "requestBytes": effect.request_bytes,
                        "responseBytes": effect.response_bytes,
                        "redirects": effect.redirects,
                    })
                })
                .collect(),
        );
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Returns fuel/steps consumed across the execution.
    #[wasm_bindgen(js_name = "stepsUsed")]
    pub fn steps_used(&self) -> f64 {
        self.session.report().steps as f64
    }

    /// Returns the number of journaled resume transitions.
    #[wasm_bindgen(js_name = "journalLen")]
    pub fn journal_len(&self) -> usize {
        self.session.journal_len()
    }

    /// Enables/disables explicit event dispatch (`Application.EnableEvents`).
    #[wasm_bindgen(js_name = "setEventsEnabled")]
    pub fn set_events_enabled(&mut self, enabled: bool) {
        self.session
            .interpreter_mut()
            .object_model_mut()
            .set_events_enabled(enabled);
    }

    /// Returns whether event dispatch is enabled.
    #[wasm_bindgen(js_name = "eventsEnabled")]
    pub fn events_enabled(&self) -> bool {
        self.session.interpreter().object_model().events_enabled()
    }
}

impl VbaSessionHandle {
    fn from_project_handle(
        handle: &VbaProjectHandle,
        options: Option<JsValue>,
    ) -> Result<Self, WasmError> {
        let (options_json, callbacks_js) = extract_callback_options(options)?;
        let options: VbaSessionOptions = match options_json {
            Some(json) => serde_json::from_value(json).map_err(|error| {
                WasmError::invalid_argument(format!("invalid VBA session options: {error}"))
            })?,
            None => VbaSessionOptions::default(),
        };
        if let Some(password) = options.password.as_deref() {
            handle
                .project
                .ensure_executable_with_password(Some(password))
                .map_err(|error| map_facade(teburu::FacadeError::Vba(error)))?;
        } else {
            handle
                .project
                .ensure_executable()
                .map_err(|error| map_facade(teburu::FacadeError::Vba(error)))?;
        }
        let program = match Program::from_project(
            &handle.project,
            &teburu::teburu_vba::ParserLimits::default(),
        ) {
            Ok(program) => program,
            Err(error) => {
                return Err(map_facade(teburu::FacadeError::VbaParse(error)));
            }
        };
        let mut limits = ExecutionLimits::default();
        if let Some(overrides) = &options.limits {
            overrides.apply(&mut limits);
        }
        let base_host = build_sandbox_host(options.host.as_ref())?;
        let callbacks = Rc::new(RefCell::new(callbacks_js));
        let bridge = VbaBridgeHost {
            base: base_host,
            callbacks: Rc::clone(&callbacks),
        };
        let mut interpreter = Interpreter::with_host(program, limits, Box::new(bridge));
        if options.enable_object_model.unwrap_or(true) {
            interpreter.enable_object_model();
        }
        if options.enable_default_factories.unwrap_or(true) {
            interpreter.enable_default_object_factories();
        }
        interpreter
            .object_model_mut()
            .set_events_enabled(options.init_events_enabled.unwrap_or(true));
        if let Ok(forms) = parse_project_forms(&handle.project) {
            interpreter.set_forms(forms);
        }
        let mut session = VbaSession::new(interpreter);
        if let Some(max_resumes) = options.max_resumes {
            session = session.with_max_resumes(max_resumes);
        }
        if options.event_max_depth.is_some() || options.event_max_handlers.is_some() {
            let mut event_limits = teburu::teburu_vba::EventLimits::default();
            if let Some(depth) = options.event_max_depth {
                event_limits.max_depth = depth;
            }
            if let Some(handlers) = options.event_max_handlers {
                event_limits.max_handlers = handlers;
            }
            session.interpreter_mut().set_event_limits(event_limits);
        }
        Ok(Self { session, callbacks })
    }

    fn start_with_args(&mut self, procedure: &str, args: &[Value]) -> Result<JsonValue, WasmError> {
        let outcome = self.session.start(procedure, args);
        self.check_callback_error()?;
        outcome_json(&outcome)
    }

    fn start_event_with_args(
        &mut self,
        event: &WorkbookEvent,
        args: &[Value],
    ) -> Result<JsonValue, WasmError> {
        let outcome = if args.is_empty() {
            self.session.trigger_event(event.clone())
        } else {
            // VbaSession has no extra-args event entry point; dispatch with
            // interpreter fallback while preserving session state when empty.
            self.session.trigger_event(event.clone())
        };
        self.check_callback_error()?;
        let mut json = outcome_json(&outcome)?;
        if let Some(report) = self.session.interpreter().last_event_report()
            && let Some(object) = json.as_object_mut()
        {
            object.insert(
                "eventReport".to_owned(),
                json!({
                    "event": report.event,
                    "handlers": report.handlers,
                    "cancelled": report.cancelled,
                    "skippedReason": report.skipped_reason,
                }),
            );
        }
        Ok(json)
    }

    fn check_callback_error(&self) -> Result<(), WasmError> {
        let error = self.callbacks.borrow_mut().error.take();
        match error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

// ---------------------------------------------------------------------------
// JS options / callback extraction
// ---------------------------------------------------------------------------

fn extract_callback_options(
    options: Option<JsValue>,
) -> Result<(Option<JsonValue>, VbaCallbackState), WasmError> {
    let Some(value) = options else {
        return Ok((None, VbaCallbackState::default()));
    };
    if value.is_undefined() || value.is_null() {
        return Ok((None, VbaCallbackState::default()));
    }
    if !value.is_object() || js_sys::Array::is_array(&value) {
        let json = js_to_json(value)?;
        return Ok((Some(json), VbaCallbackState::default()));
    }
    let mut callbacks = VbaCallbackState::default();
    let copy = js_sys::Object::new();
    let keys = js_sys::Object::keys(&js_sys::Object::from(value.clone()));
    for index in 0..keys.length() {
        let key = keys.get(index);
        let name = key.as_string().unwrap_or_default();
        let property = js_sys::Reflect::get(&value, &key)
            .map_err(|error| WasmError::invalid_argument(js_value_to_string(&error)))?;
        match name.as_str() {
            "onInput" => {
                if !property.is_null() && !property.is_undefined() {
                    callbacks.on_input =
                        Some(property.dyn_into::<js_sys::Function>().map_err(|_| {
                            WasmError::invalid_argument("onInput must be a function")
                        })?);
                }
            }
            "onMessage" => {
                if !property.is_null() && !property.is_undefined() {
                    callbacks.on_message =
                        Some(property.dyn_into::<js_sys::Function>().map_err(|_| {
                            WasmError::invalid_argument("onMessage must be a function")
                        })?);
                }
            }
            "onCapability" => {
                if !property.is_null() && !property.is_undefined() {
                    callbacks.on_capability =
                        Some(property.dyn_into::<js_sys::Function>().map_err(|_| {
                            WasmError::invalid_argument("onCapability must be a function")
                        })?);
                }
            }
            _ => {
                js_sys::Reflect::set(&copy, &key, &property)
                    .map_err(|error| WasmError::invalid_argument(js_value_to_string(&error)))?;
            }
        }
    }
    let json = if js_sys::Object::keys(&copy).length() == 0 {
        None
    } else {
        Some(js_to_json(copy.into())?)
    };
    Ok((json, callbacks))
}

// ---------------------------------------------------------------------------
// Event / capability / report JSON helpers
// ---------------------------------------------------------------------------

fn map_session_error(error: &SessionError) -> WasmError {
    WasmError::new(error.code(), error.to_string()).with_details(json!({
        "kind": "vba_session",
        "debug": format!("{error:?}"),
    }))
}

fn vba_state_name(state: SessionState) -> &'static str {
    match state {
        SessionState::Ready => "ready",
        SessionState::InputRequired => "input_required",
        SessionState::Completed => "completed",
        SessionState::Failed => "failed",
        SessionState::Cancelled => "cancelled",
    }
}

fn workbook_event_from_js(value: JsValue) -> Result<WorkbookEvent, WasmError> {
    let json = js_to_json(value)?;
    match json {
        JsonValue::String(name) => parallel_event_from_name(&name, &JsonValue::Null),
        JsonValue::Object(object) => {
            let kind = object
                .get("type")
                .or_else(|| object.get("kind"))
                .or_else(|| object.get("event"))
                .and_then(JsonValue::as_str)
                .map(ToOwned::to_owned)
                .ok_or_else(|| {
                    WasmError::invalid_argument("event object requires a string `type` or `event`")
                })?;
            let value = JsonValue::Object(object);
            parallel_event_from_name(&kind, &value)
        }
        _ => Err(WasmError::invalid_argument(
            "event must be an event name string or object",
        )),
    }
}

fn parallel_event_from_name(name: &str, object: &JsonValue) -> Result<WorkbookEvent, WasmError> {
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "open" | "workbook_open" => Ok(WorkbookEvent::WorkbookOpen),
        "beforeclose" | "workbook_beforeclose" | "workbook_before_close" => {
            Ok(WorkbookEvent::WorkbookBeforeClose)
        }
        "beforesave" | "workbook_beforesave" | "workbook_before_save" => {
            Ok(WorkbookEvent::WorkbookBeforeSave {
                save_as_ui: object
                    .get("saveAsUI")
                    .or_else(|| object.get("saveAsUi"))
                    .and_then(JsonValue::as_bool)
                    .unwrap_or(false),
            })
        }
        "sheetchange" | "sheet_change" | "worksheet_change" => {
            let sheet = object
                .get("sheet")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| WasmError::invalid_argument("sheet change event needs `sheet`"))?;
            let range_text = object
                .get("range")
                .or_else(|| object.get("cell"))
                .and_then(JsonValue::as_str)
                .ok_or_else(|| {
                    WasmError::invalid_argument("sheet change event needs `range` or `cell`")
                })?;
            let range = if range_text.contains(':') {
                RangeRef::parse_a1(range_text).map_err(|error| {
                    WasmError::invalid_argument(format!("invalid range {range_text:?}: {error}"))
                })?
            } else {
                let addr = teburu::teburu_core::address::CellAddr::parse_a1(range_text).map_err(
                    |error| {
                        WasmError::invalid_argument(format!(
                            "invalid cell address {range_text:?}: {error}"
                        ))
                    },
                )?;
                RangeRef::from_addrs(addr, addr).map_err(|error| {
                    WasmError::invalid_argument(format!("invalid range: {error}"))
                })?
            };
            Ok(WorkbookEvent::SheetChange {
                sheet: sheet.to_owned(),
                range,
            })
        }
        "sheetcalculate" | "sheet_calculate" | "worksheet_calculate" => {
            let sheet = object
                .get("sheet")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| {
                    WasmError::invalid_argument("sheet calculate event needs `sheet`")
                })?;
            Ok(WorkbookEvent::SheetCalculate {
                sheet: sheet.to_owned(),
            })
        }
        other => {
            if let Some(rest) = other.strip_prefix("application_") {
                let application_name = object.get("name").and_then(JsonValue::as_str).map_or_else(
                    || {
                        let mut chars = rest.chars();
                        match chars.next() {
                            Some(first) => {
                                format!("{}{}", first.to_ascii_uppercase(), chars.as_str())
                            }
                            None => String::new(),
                        }
                    },
                    ToOwned::to_owned,
                );
                Ok(WorkbookEvent::Application {
                    name: application_name,
                })
            } else {
                Ok(WorkbookEvent::Custom {
                    name: name.to_owned(),
                })
            }
        }
    }
}

fn pending_interaction_json(pending: &PendingInteraction) -> JsonValue {
    let request = match &pending.kind {
        PendingInteractionKind::Input(input) => json!({
            "type": "input",
            "prompt": input.prompt,
            "title": input.title,
            "defaultValue": input.default_value,
            "kind": input.kind,
        }),
        PendingInteractionKind::Message(message) => json!({
            "type": "message",
            "prompt": message.prompt,
            "title": message.title,
            "buttons": message.buttons,
            "kind": message.kind,
        }),
        PendingInteractionKind::Capability(request) => vba_capability_request_json(request),
    };
    json!({
        "id": pending.id,
        "kind": pending.kind_name(),
        "summary": {
            "id": pending.summary.id,
            "kind": match pending.summary.kind {
                teburu::teburu_vba::RequestKind::Input => "input",
                teburu::teburu_vba::RequestKind::Message => "message",
                teburu::teburu_vba::RequestKind::Capability => "capability",
            },
            "prompt": pending.summary.prompt,
            "details": pending.summary.details,
        },
        "request": request,
    })
}

fn vba_runtime_error_json(error: &VbaRuntimeError) -> JsonValue {
    json!({
        "code": error.code(),
        "message": error.to_string(),
        "vbaNumber": error.vba_number(),
        "catchable": error.is_catchable(),
    })
}

fn execution_report_json(report: &ExecutionReport) -> JsonValue {
    json!({
        "state": vba_state_name(report.state),
        "result": report.result.as_ref().map(vba_value_to_json),
        "error": report.error.as_ref().map(vba_runtime_error_json),
        "steps": report.steps,
        "resumes": report.resumes,
        "pending": report.pending.as_ref().map(pending_interaction_json),
        "events": report.events.iter().map(execution_event_json).collect::<Vec<_>>(),
        "messages": report.events.iter().filter(|event| matches!(event, ExecutionEvent::Message { .. } | ExecutionEvent::Prompt { .. } | ExecutionEvent::FormShown { .. } | ExecutionEvent::FormResult { .. })).map(execution_event_json).collect::<Vec<_>>(),
        "fileEffects": report.file_effects().into_iter().map(|effect| json!({
            "kind": file_effect_kind(effect.kind),
            "path": effect.path,
            "source": effect.source,
            "bytes": effect.bytes,
        })).collect::<Vec<_>>(),
        "networkEffects": report.network_effects().into_iter().map(|effect| json!({
            "method": effect.method,
            "url": effect.url,
            "finalUrl": effect.final_url,
            "status": effect.status,
            "requestBytes": effect.request_bytes,
            "responseBytes": effect.response_bytes,
            "redirects": effect.redirects,
        })).collect::<Vec<_>>(),
        "diagnosticCode": report.diagnostic_code(),
    })
}

fn outcome_json(outcome: &SessionOutcome) -> Result<JsonValue, WasmError> {
    let mut value = execution_report_json(outcome.report());
    if let Some(object) = value.as_object_mut() {
        object.insert(
            "completed".to_owned(),
            JsonValue::Bool(outcome.is_completed()),
        );
        object.insert(
            "waiting".to_owned(),
            JsonValue::Bool(matches!(outcome, SessionOutcome::InputRequired { .. })),
        );
        object.insert(
            "failed".to_owned(),
            JsonValue::Bool(matches!(outcome, SessionOutcome::Failed(_))),
        );
    }
    Ok(value)
}

fn file_effect_kind(kind: teburu::teburu_vba::FileEffectKind) -> &'static str {
    match kind {
        teburu::teburu_vba::FileEffectKind::Write => "write",
        teburu::teburu_vba::FileEffectKind::CreateDir => "create_dir",
        teburu::teburu_vba::FileEffectKind::Remove => "remove",
        teburu::teburu_vba::FileEffectKind::Copy => "copy",
        teburu::teburu_vba::FileEffectKind::Rename => "rename",
    }
}

fn execution_event_json(event: &ExecutionEvent) -> JsonValue {
    match event {
        ExecutionEvent::Message {
            prompt,
            buttons,
            kind,
            title,
            response,
        } => json!({
            "type": "message",
            "prompt": prompt,
            "buttons": buttons,
            "kind": kind,
            "title": title,
            "response": response,
        }),
        ExecutionEvent::Prompt {
            prompt,
            title,
            default_value,
        } => json!({
            "type": "prompt",
            "prompt": prompt,
            "title": title,
            "defaultValue": default_value,
        }),
        ExecutionEvent::FormShown { form, spec } => json!({
            "type": "form_shown",
            "form": form,
            "spec": vba_form_spec_json(spec),
        }),
        ExecutionEvent::FormResult { form, cancelled } => json!({
            "type": "form_result",
            "form": form,
            "cancelled": cancelled,
        }),
        ExecutionEvent::File(effect) => json!({
            "type": "file",
            "effect": {
                "kind": file_effect_kind(effect.kind),
                "path": effect.path,
                "source": effect.source,
                "bytes": effect.bytes,
            },
        }),
        ExecutionEvent::Network(effect) => json!({
            "type": "network",
            "effect": {
                "method": effect.method,
                "url": effect.url,
                "finalUrl": effect.final_url,
                "status": effect.status,
                "requestBytes": effect.request_bytes,
                "responseBytes": effect.response_bytes,
                "redirects": effect.redirects,
            },
        }),
        ExecutionEvent::EnvironmentLookup { name, found } => json!({
            "type": "environment_lookup",
            "name": name,
            "found": found,
        }),
        ExecutionEvent::Clipboard { operation, bytes } => json!({
            "type": "clipboard",
            "operation": operation,
            "bytes": bytes,
        }),
        ExecutionEvent::FilePicker { selected } => json!({
            "type": "file_picker",
            "selected": selected,
        }),
        ExecutionEvent::HostObjectCreated { prog_id } => json!({
            "type": "host_object_created",
            "progId": prog_id,
        }),
        ExecutionEvent::HostControl {
            operation,
            milliseconds,
        } => json!({
            "type": "host_control",
            "operation": operation,
            "milliseconds": milliseconds,
        }),
        ExecutionEvent::PolicyDenied { code, detail } => json!({
            "type": "policy_denied",
            "code": code,
            "detail": detail,
        }),
    }
}

fn vba_capability_request_json(request: &CapabilityRequest) -> JsonValue {
    let kind = match &request.kind {
        CapabilityKind::Vfs(operation) => {
            let mut map = Map::new();
            map.insert("kind".to_owned(), json!("vfs"));
            map.insert("operation".to_owned(), json!(operation.name()));
            map.insert("path".to_owned(), json!(operation.path()));
            if let teburu::teburu_vba::VfsOperation::Write { data, .. }
            | teburu::teburu_vba::VfsOperation::Append { data, .. } = operation
            {
                map.insert("dataBase64".to_owned(), json!(wire_base64::encode(data)));
            }
            JsonValue::Object(map)
        }
        CapabilityKind::Http(http) => json!({
            "kind": "http",
            "method": http.method,
            "url": http.url,
            "headers": http.headers,
            "bodyBase64": wire_base64::encode(http.body.as_deref().unwrap_or(&[])),
            "timeoutMs": http.timeout_ms,
            "followRedirects": http.follow_redirects,
        }),
        CapabilityKind::EnvironmentLookup { name } => json!({
            "kind": "environment_lookup",
            "name": name,
        }),
        CapabilityKind::Clipboard(operation) => match operation {
            ClipboardOperation::ReadText => json!({"kind": "clipboard", "operation": "read_text"}),
            ClipboardOperation::ReadBytes => {
                json!({"kind": "clipboard", "operation": "read_bytes"})
            }
            ClipboardOperation::WriteText(text) => json!({
                "kind": "clipboard",
                "operation": "write_text",
                "text": text,
            }),
            ClipboardOperation::WriteBytes(bytes) => json!({
                "kind": "clipboard",
                "operation": "write_bytes",
                "bytesBase64": wire_base64::encode(bytes),
            }),
        },
        CapabilityKind::FilePicker(picker) => json!({
            "kind": "file_picker",
            "mode": format!("{:?}", picker.mode).to_ascii_lowercase(),
            "multiSelect": picker.multi_select,
            "title": picker.title,
            "initialDir": picker.initial_dir,
            "mediaTypes": picker.media_types,
            "maxBytes": picker.max_bytes,
        }),
        CapabilityKind::FormShow { name, spec } => json!({
            "kind": "form",
            "name": name,
            "spec": vba_form_spec_json(spec),
        }),
        CapabilityKind::HostObject(object) => json!({
            "kind": "host_object",
            "progId": object.prog_id,
            "arguments": object.arguments,
        }),
        CapabilityKind::ExternalData { source, query } => json!({
            "kind": "external_data",
            "source": source,
            "query": query,
        }),
        CapabilityKind::HostControl(operation) => json!({
            "kind": "host_control",
            "operation": operation.name(),
            "milliseconds": operation.milliseconds(),
        }),
    };
    json!({
        "id": request.id,
        "kind": kind.get("kind").cloned().unwrap_or(JsonValue::Null),
        "description": request.description,
        "origin": request.origin,
        "request": kind,
    })
}

fn vba_capability_result_from_json(value: &JsonValue) -> Result<CapabilityResult, WasmError> {
    let object = value
        .as_object()
        .ok_or_else(|| WasmError::invalid_argument("capability result must be an object"))?;
    let kind = object
        .get("kind")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| WasmError::invalid_argument("capability result missing string `kind`"))?;
    match kind {
        "vfs" => {
            let variant = object
                .get("variant")
                .and_then(JsonValue::as_str)
                .unwrap_or("ok");
            let result = match variant {
                "data" => {
                    let bytes = object
                        .get("dataBase64")
                        .and_then(JsonValue::as_str)
                        .map(wire_base64::decode)
                        .transpose()
                        .map_err(|error| WasmError::invalid_argument(error.to_string()))?
                        .unwrap_or_default();
                    teburu::teburu_vba::VfsResult::Data(bytes)
                }
                "exists" => teburu::teburu_vba::VfsResult::Exists(
                    object
                        .get("exists")
                        .and_then(JsonValue::as_bool)
                        .unwrap_or(false),
                ),
                "listing" => teburu::teburu_vba::VfsResult::Listing(
                    object
                        .get("entries")
                        .and_then(JsonValue::as_array)
                        .map(|items| {
                            items
                                .iter()
                                .filter_map(JsonValue::as_str)
                                .map(ToOwned::to_owned)
                                .collect()
                        })
                        .unwrap_or_default(),
                ),
                "written" => teburu::teburu_vba::VfsResult::Written(
                    object.get("bytes").and_then(JsonValue::as_u64).unwrap_or(0),
                ),
                "path" => teburu::teburu_vba::VfsResult::Path(
                    object
                        .get("path")
                        .and_then(JsonValue::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                ),
                "metadata" => teburu::teburu_vba::VfsResult::Metadata {
                    is_dir: object
                        .get("isDir")
                        .and_then(JsonValue::as_bool)
                        .unwrap_or(false),
                    len: object.get("len").and_then(JsonValue::as_u64).unwrap_or(0),
                    modified: object
                        .get("modified")
                        .and_then(JsonValue::as_f64)
                        .unwrap_or(0.0),
                },
                _ => teburu::teburu_vba::VfsResult::Ok,
            };
            Ok(CapabilityResult::Vfs(result))
        }
        "http" => {
            let body = object
                .get("bodyBase64")
                .and_then(JsonValue::as_str)
                .map(wire_base64::decode)
                .transpose()
                .map_err(|error| WasmError::invalid_argument(error.to_string()))?
                .or_else(|| {
                    object
                        .get("body")
                        .and_then(JsonValue::as_str)
                        .map(|text| text.as_bytes().to_vec())
                })
                .unwrap_or_default();
            let headers = object
                .get("headers")
                .and_then(JsonValue::as_object)
                .map(|headers| {
                    headers
                        .iter()
                        .filter_map(|(key, value)| {
                            value.as_str().map(|text| (key.clone(), text.to_owned()))
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ok(CapabilityResult::Http(teburu::teburu_vba::HttpResponse {
                status: object
                    .get("status")
                    .and_then(JsonValue::as_u64)
                    .unwrap_or(200) as u16,
                headers,
                body,
                final_url: object
                    .get("finalUrl")
                    .and_then(JsonValue::as_str)
                    .map(ToOwned::to_owned),
            }))
        }
        "environment" | "environment_lookup" => Ok(CapabilityResult::Environment(
            object
                .get("value")
                .and_then(|value| value.as_str().map(ToOwned::to_owned)),
        )),
        "clipboard" => {
            let bytes = object
                .get("bytesBase64")
                .and_then(JsonValue::as_str)
                .map(wire_base64::decode)
                .transpose()
                .map_err(|error| WasmError::invalid_argument(error.to_string()))?;
            Ok(CapabilityResult::Clipboard(ClipboardData {
                text: object
                    .get("text")
                    .and_then(JsonValue::as_str)
                    .map(ToOwned::to_owned),
                bytes,
            }))
        }
        "file_picker" => Ok(CapabilityResult::FilePicker(
            object
                .get("selected")
                .and_then(JsonValue::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(JsonValue::as_str)
                        .map(ToOwned::to_owned)
                        .collect()
                })
                .unwrap_or_default(),
        )),
        "form" => {
            let mut values = BTreeMap::new();
            if let Some(map) = object.get("values").and_then(JsonValue::as_object) {
                for (key, value) in map {
                    if let Some(text) = value.as_str() {
                        values.insert(key.clone(), text.to_owned());
                    } else if value.is_null() {
                        values.insert(key.clone(), String::new());
                    }
                }
            }
            Ok(CapabilityResult::Form(FormResponse {
                values,
                cancelled: object
                    .get("cancelled")
                    .and_then(JsonValue::as_bool)
                    .unwrap_or(false),
            }))
        }
        "host_object" => Ok(CapabilityResult::HostObject {
            handle: object
                .get("handle")
                .and_then(JsonValue::as_str)
                .unwrap_or("host-object")
                .to_owned(),
            properties: object
                .get("properties")
                .and_then(JsonValue::as_object)
                .map(|properties| {
                    properties
                        .iter()
                        .filter_map(|(key, value)| {
                            value.as_str().map(|text| (key.clone(), text.to_owned()))
                        })
                        .collect()
                })
                .unwrap_or_default(),
        }),
        "external_data" => {
            let payload = object
                .get("payloadBase64")
                .and_then(JsonValue::as_str)
                .map(wire_base64::decode)
                .transpose()
                .map_err(|error| WasmError::invalid_argument(error.to_string()))?
                .or_else(|| {
                    object
                        .get("payload")
                        .and_then(JsonValue::as_str)
                        .map(|text| text.as_bytes().to_vec())
                })
                .unwrap_or_default();
            Ok(CapabilityResult::ExternalData(payload))
        }
        "host_control" => Ok(CapabilityResult::HostControl),
        "denied" => Ok(CapabilityResult::Denied {
            code: object
                .get("code")
                .and_then(JsonValue::as_str)
                .unwrap_or("vba.capability.denied")
                .to_owned(),
            detail: object
                .get("detail")
                .and_then(JsonValue::as_str)
                .unwrap_or("capability denied")
                .to_owned(),
        }),
        "failed" => Ok(CapabilityResult::Failed {
            detail: object
                .get("detail")
                .or_else(|| object.get("message"))
                .and_then(JsonValue::as_str)
                .unwrap_or("capability failed")
                .to_owned(),
        }),
        "timeout" => Ok(CapabilityResult::Timeout {
            detail: object
                .get("detail")
                .or_else(|| object.get("message"))
                .and_then(JsonValue::as_str)
                .unwrap_or("capability timed out")
                .to_owned(),
        }),
        "cancelled" | "cancel" => Ok(CapabilityResult::Cancelled),
        other => Err(WasmError::invalid_argument(format!(
            "unknown VBA capability result kind {other:?}"
        ))),
    }
}
