//! `VbaProject` and `VbaSession` facade: read-only project inspection, explicit
//! macro/event invocation, resumable prompts/messages/forms/capabilities, and
//! effect reporting.
//!
//! Macros are never auto-run, `vbaProject.bin` is never mutated, and every
//! host-dependent interaction is either supplied by deterministic sandbox
//! configuration, answered by a synchronous JS callback, or suspended as a
//! typed pending request.

mod callbacks;
mod capability;
mod events;
mod project;
mod report;
mod session;
mod values;

use callbacks::{extract_callback_options, map_session_error, vba_state_name};
use capability::{vba_capability_request_json, vba_capability_result_from_json};
use events::workbook_event_from_js;
use project::vba_form_spec_json;
use report::{
    execution_event_json, execution_report_json, file_effect_kind, outcome_json,
    pending_interaction_json,
};
use values::{vba_args_from_js, vba_value_to_json};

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
            if vfs.read_only.unwrap_or(false) && !filesystem.set_mount_read_only("sandbox", true) {
                return Err(WasmError::invalid_state("sandbox VFS mount is missing"));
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
                            match message_button_from_f64(button) {
                                Ok(code) => return HostReply::Ready(code),
                                Err(error) => {
                                    self.record_error(error);
                                    return HostReply::Denied {
                                        code: "vba.host.callback_error".to_owned(),
                                        detail:
                                            "onMessage callback returned an invalid button number"
                                                .to_owned(),
                                    };
                                }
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

fn message_button_from_f64(button: f64) -> Result<u32, WasmError> {
    if !button.is_finite() || button.fract() != 0.0 || button < 0.0 || button > f64::from(u32::MAX)
    {
        return Err(WasmError::invalid_argument(format!(
            "onMessage callback button {button} must be an integer in 0..={}",
            u32::MAX
        )));
    }
    u32::try_from(button as i64).map_err(|_| {
        WasmError::invalid_argument(format!(
            "onMessage callback button {button} must be an integer in 0..={}",
            u32::MAX
        ))
    })
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use teburu::teburu_vba::VfsError;

    #[test]
    fn sandbox_vfs_read_only_seeds_files_then_rejects_writes() {
        let options = VbaHostOptions {
            vfs: Some(VfsOptions {
                default_mount: Some(true),
                read_only: Some(true),
                files: Some(BTreeMap::from([("seed.txt".to_owned(), "ok".to_owned())])),
            }),
            ..VbaHostOptions::default()
        };
        let mut host = build_sandbox_host(Some(&options)).expect("build read-only sandbox host");
        assert_eq!(host.vfs.read("seed.txt").expect("read seeded file"), b"ok");
        assert!(matches!(
            host.vfs.write("new.txt", b"nope", false),
            Err(VfsError::ReadOnly(_))
        ));
        assert!(matches!(
            host.vfs.write("seed.txt", b"mutated", false),
            Err(VfsError::ReadOnly(_))
        ));
    }

    #[test]
    fn sandbox_vfs_remains_writable_when_read_only_is_false_or_unset() {
        for read_only in [None, Some(false)] {
            let options = VbaHostOptions {
                vfs: Some(VfsOptions {
                    default_mount: Some(true),
                    read_only,
                    files: None,
                }),
                ..VbaHostOptions::default()
            };
            let mut host = build_sandbox_host(Some(&options)).expect("build writable sandbox host");
            host.vfs
                .write("out.txt", b"ok", false)
                .expect("write should succeed when mount is writable");
        }
    }

    #[test]
    fn partial_project_compiles_valid_modules_and_reports_skipped_ones() {
        use teburu::teburu_vba::{FixtureModule, VbaProjectBuilder};

        let bytes = VbaProjectBuilder::new()
            .with_module(FixtureModule::standard(
                "GoodMod",
                "Attribute VB_Name = \"GoodMod\"\r\nPublic Function Hello() As Long\r\n    Hello = 42\r\nEnd Function\r\n",
            ))
            .with_module(FixtureModule::standard(
                "BadMod",
                "Attribute VB_Name = \"BadMod\"\r\nPublic Sub Broken(\r\nEnd Sub\r\n",
            ))
            .build()
            .expect("build fixture project");
        let handle = VbaProjectHandle::parse_internal(&bytes).expect("partial parse succeeds");
        let program = handle.program.as_ref().expect("valid module compiled");
        assert!(
            program
                .index()
                .procedures
                .iter()
                .any(|proc| proc.module == "GoodMod" && proc.name == "Hello")
        );
        let error = handle
            .program_error
            .as_deref()
            .expect("skipped module recorded");
        assert!(error.contains("BadMod"), "unexpected error: {error}");
        assert!(
            error.contains("vba.parse.unexpected_token"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn address_of_module_compiles_for_inspection() {
        use teburu::teburu_vba::{FixtureModule, VbaProjectBuilder};

        let bytes = VbaProjectBuilder::new()
            .with_module(FixtureModule::standard(
                "HookMod",
                "Attribute VB_Name = \"HookMod\"\r\nPublic Sub Hook()\r\n    Dim p As Long\r\n    p = AddressOf Hook\r\nEnd Sub\r\n",
            ))
            .build()
            .expect("build fixture project");
        let handle = VbaProjectHandle::parse_internal(&bytes).expect("project parses");
        let program = handle.program.as_ref().expect("program compiles");
        assert!(handle.program_error.is_none());
        assert!(
            program
                .index()
                .procedures
                .iter()
                .any(|proc| proc.module == "HookMod" && proc.name == "Hook")
        );
    }

    #[test]
    fn partial_project_runs_valid_macros_and_allows_editing_valid_modules() {
        use teburu::teburu_vba::{FixtureModule, VbaProjectBuilder};

        let bytes = VbaProjectBuilder::new()
            .with_module(FixtureModule::standard(
                "GoodMod",
                "Attribute VB_Name = \"GoodMod\"\r\nPublic Function Hello() As Long\r\n    Hello = 42\r\nEnd Function\r\n",
            ))
            .with_module(FixtureModule::standard(
                "BadMod",
                "Attribute VB_Name = \"BadMod\"\r\nPublic Sub Broken(\r\nEnd Sub\r\n",
            ))
            .build()
            .expect("build fixture project");
        let handle = VbaProjectHandle::parse_internal(&bytes).expect("partial parse");
        let mut session =
            VbaSessionHandle::from_project_handle(&handle, None).expect("session from partial");
        let report = session.start_with_args("GoodMod.Hello", &[]).expect("run");
        assert_eq!(report["state"], "completed");
        assert_eq!(report["result"]["value"], 42);

        // Editing a valid module in a partial project succeeds while keeping BadMod reported.
        let edited = handle
            .with_module_source_internal(
                "GoodMod",
                "Attribute VB_Name = \"GoodMod\"\r\nPublic Function Hello() As Long\r\n    Hello = 99\r\nEnd Function\r\n"
                    .to_owned(),
                None,
            )
            .expect("edit valid module");
        assert!(
            edited
                .program_error
                .as_deref()
                .is_some_and(|msg| msg.contains("BadMod"))
        );
        let mut edited_session =
            VbaSessionHandle::from_project_handle(&edited, None).expect("edited session");
        let edited_report = edited_session
            .start_with_args("GoodMod.Hello", &[])
            .expect("run edited");
        assert_eq!(edited_report["result"]["value"], 99);

        // Introducing a syntax error in the edited module itself must still fail.
        let broken = handle
            .with_module_source_internal("GoodMod", "Public Sub Bad(\r\n".to_owned(), None)
            .expect_err("syntax error in edited module must fail");
        assert_eq!(broken.code, "teburu.vba_parse");
    }

    #[test]
    fn message_button_validates_exact_u32_range() {
        assert_eq!(message_button_from_f64(0.0).expect("0"), 0);
        assert_eq!(message_button_from_f64(1.0).expect("1"), 1);
        assert_eq!(
            message_button_from_f64(f64::from(u32::MAX)).expect("u32::MAX"),
            u32::MAX
        );
        for invalid in [
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            -1.0,
            1.5,
            f64::from(u32::MAX) + 1.0,
        ] {
            let err = message_button_from_f64(invalid).expect_err("invalid button must fail");
            assert_eq!(err.code, "teburu.invalid_argument");
        }
    }
}
