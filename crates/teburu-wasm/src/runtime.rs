//! `WorkbookRuntime` facade: binding manifests, typed inputs/outputs,
//! suspend/resume workflows, host callbacks, validation, diagnostics, and
//! session introspection.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use serde_json::{Map, Value as JsonValue, json};
use teburu::bundle::{import_bundle_json, import_bundle_zip_bytes};
use teburu::runtime::Runtime;
use teburu::teburu_core::address::CellAddr;
use teburu::teburu_core::document::WorkbookDocument;
use teburu::teburu_runtime::{
    CapabilityRequest, CapabilityResult, CellInput, HostProvider, InputRequest, InputResponse,
    InputValue, MessageEvent, OutputValue, RequestId, RunOutcome, RuntimeError, SessionState,
    WorkbookRuntime, Workflow, WorkflowContext, WorkflowStep,
};
use teburu::teburu_wire::runtime::{
    CapabilityRequestDto, CapabilityResultDto, InputRequestDto, InputResponseDto, InputSpecDto,
    SessionExportDto, SessionSnapshotDto, SessionSummaryDto, ValidationReportDto,
};
use teburu::workbook::ImportedWorkbook;
use wasm_bindgen::prelude::*;
use wasm_bindgen::{JsCast, JsValue};

use crate::error::{WasmError, map_facade, map_runtime_error};
use crate::util::{
    capability_request_json, capability_result_from_json, diagnostics_json, input_request_json,
    input_value_from_json, input_value_json, js_to_json, js_value_to_string, json_to_js,
    manifest_dto_json, manifest_from_js, message_event_from_json, message_event_json,
    output_value_from_json, output_value_json, parse_capability_result_pair,
    parse_runtime_options_and_environment, parse_validation_options, strip_property,
};

#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as a map_err adapter over owned error values"
)]
fn map_runtime(error: RuntimeError) -> WasmError {
    map_runtime_error(&error, error.to_string())
}

struct HostState {
    input_callback: Option<js_sys::Function>,
    capability_callback: Option<js_sys::Function>,
    error: Option<WasmError>,
}

struct JsHostProvider {
    state: Rc<RefCell<HostState>>,
}

impl JsHostProvider {
    fn new(
        input_callback: Option<js_sys::Function>,
        capability_callback: Option<js_sys::Function>,
    ) -> Self {
        Self {
            state: Rc::new(RefCell::new(HostState {
                input_callback,
                capability_callback,
                error: None,
            })),
        }
    }

    fn record_error(state: &Rc<RefCell<HostState>>, error: WasmError) {
        let mut borrowed = state.borrow_mut();
        if borrowed.error.is_none() {
            borrowed.error = Some(error);
        }
    }
}

impl HostProvider for JsHostProvider {
    fn provide_input(&mut self, request: &InputRequest) -> Option<InputResponse> {
        let callback = self.state.borrow().input_callback.clone()?;
        let request_js = input_request_json(request).and_then(json_to_js).ok()?;
        match callback.call1(&JsValue::NULL, &request_js) {
            Ok(result) => {
                if result.is_null() || result.is_undefined() {
                    return None;
                }
                let parsed = (|| -> Result<InputValue, WasmError> {
                    let json = js_to_json(result)?;
                    match &json {
                        JsonValue::Object(object) if object.contains_key("value") => {
                            input_value_from_json(&object["value"])
                        }
                        other => input_value_from_json(other),
                    }
                })();
                match parsed {
                    Ok(value) => Some(InputResponse::new(request.id.clone(), value)),
                    Err(error) => {
                        Self::record_error(&self.state, error);
                        None
                    }
                }
            }
            Err(error) => {
                Self::record_error(
                    &self.state,
                    WasmError::new(
                        "teburu.host_callback_failed",
                        format!("onInput callback threw: {}", js_value_to_string(&error)),
                    ),
                );
                None
            }
        }
    }

    fn resolve_capability(&mut self, request: &CapabilityRequest) -> Option<CapabilityResult> {
        let callback = self.state.borrow().capability_callback.clone()?;
        let request_js = capability_request_json(request).and_then(json_to_js).ok()?;
        match callback.call1(&JsValue::NULL, &request_js) {
            Ok(result) => {
                if result.is_null() || result.is_undefined() {
                    return None;
                }
                let parsed = (|| -> Result<CapabilityResult, WasmError> {
                    let json = js_to_json(result)?;
                    match &json {
                        JsonValue::Object(object) if object.contains_key("result") => {
                            capability_result_from_json(&object["result"])
                        }
                        other => capability_result_from_json(other),
                    }
                })();
                match parsed {
                    Ok(result) => Some(result),
                    Err(error) => {
                        Self::record_error(&self.state, error);
                        None
                    }
                }
            }
            Err(error) => {
                Self::record_error(
                    &self.state,
                    WasmError::new(
                        "teburu.host_callback_failed",
                        format!(
                            "onCapability callback threw: {}",
                            js_value_to_string(&error)
                        ),
                    ),
                );
                None
            }
        }
    }
}

/// JS workflow callback adapter. The callback receives a plain context object
/// and returns a step descriptor; no `eval`/`new Function` is used.
struct JsWorkflow {
    step_fn: js_sys::Function,
    issued_inputs: BTreeMap<String, String>,
    issued_capabilities: BTreeMap<String, String>,
}

impl JsWorkflow {
    fn new(step_fn: js_sys::Function) -> Self {
        Self {
            step_fn,
            issued_inputs: BTreeMap::new(),
            issued_capabilities: BTreeMap::new(),
        }
    }
}

impl Workflow for JsWorkflow {
    fn step(&mut self, ctx: &mut WorkflowContext<'_>) -> WorkflowStep {
        let mut input_values = Map::new();
        let mut declined = Vec::new();
        for (id, name) in &self.issued_inputs {
            if ctx.was_declined(id) {
                declined.push(id.clone());
                continue;
            }
            if let Some(response) = ctx.input(id)
                && let Ok(value) = input_value_json(&response.value)
            {
                input_values.insert(id.clone(), value.clone());
                if name != id {
                    input_values.insert(name.clone(), value);
                }
            }
        }
        let mut capability_results = Map::new();
        for (id, name) in &self.issued_capabilities {
            if ctx.was_declined(id) {
                declined.push(id.clone());
                continue;
            }
            if let Some(result) = ctx.capability(id)
                && let Ok(dto) = CapabilityResultDto::from_result(result)
                && let Ok(value) = serde_json::to_value(dto)
            {
                capability_results.insert(id.clone(), value.clone());
                if name != id {
                    capability_results.insert(name.clone(), value);
                }
            }
        }
        let context = json!({
            "inputs": input_values,
            "capabilities": capability_results,
            "declined": declined,
        });
        let context_js = match json_to_js(context) {
            Ok(value) => value,
            Err(error) => return WorkflowStep::failed(error.to_string()),
        };
        let outcome = match self.step_fn.call1(&JsValue::NULL, &context_js) {
            Ok(value) => value,
            Err(error) => {
                return WorkflowStep::failed(format!(
                    "workflow step callback threw: {}",
                    js_value_to_string(&error)
                ));
            }
        };
        let json = match js_to_json(outcome) {
            Ok(value) => value,
            Err(error) => return WorkflowStep::failed(error.to_string()),
        };
        let Some(object) = json.as_object() else {
            return WorkflowStep::failed("workflow step must return an object");
        };
        // Apply side-effect outputs/messages common to every step kind.
        if let Some(JsonValue::Array(messages)) = object.get("messages") {
            for message in messages {
                match message_event_from_json(message) {
                    Ok(event) => ctx.emit_message(event),
                    Err(error) => return WorkflowStep::failed(error.to_string()),
                }
            }
        }
        if let Some(JsonValue::Object(outputs)) = object.get("outputs") {
            for (name, value) in outputs {
                match output_value_from_json(value) {
                    Ok(output) => ctx.set_output(name.clone(), output),
                    Err(error) => return WorkflowStep::failed(error.to_string()),
                }
            }
        }
        let kind = object
            .get("kind")
            .and_then(JsonValue::as_str)
            .unwrap_or("completed");
        match kind {
            "completed" => WorkflowStep::completed(),
            "failed" => {
                let code = object
                    .get("code")
                    .and_then(JsonValue::as_str)
                    .map(ToOwned::to_owned);
                let message = object
                    .get("message")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("workflow failed")
                    .to_owned();
                WorkflowStep::Failed { code, message }
            }
            "suspend" | "request" => {
                let mut inputs = Vec::new();
                if let Some(JsonValue::Array(items)) = object.get("inputs") {
                    for item in items {
                        let dto: InputRequestDto = match serde_json::from_value(item.clone()) {
                            Ok(dto) => dto,
                            Err(error) => {
                                return WorkflowStep::failed(format!(
                                    "invalid input request from workflow: {error}"
                                ));
                            }
                        };
                        match dto.to_request() {
                            Ok(request) => {
                                self.issued_inputs.insert(
                                    request.id.as_str().to_owned(),
                                    request.spec.name.clone(),
                                );
                                inputs.push(request);
                            }
                            Err(error) => {
                                return WorkflowStep::failed(format!(
                                    "invalid input request from workflow: {error}"
                                ));
                            }
                        }
                    }
                }
                let mut capabilities = Vec::new();
                if let Some(JsonValue::Array(items)) = object.get("capabilities") {
                    for item in items {
                        let dto: CapabilityRequestDto = match serde_json::from_value(item.clone()) {
                            Ok(dto) => dto,
                            Err(error) => {
                                return WorkflowStep::failed(format!(
                                    "invalid capability request from workflow: {error}"
                                ));
                            }
                        };
                        match dto.to_request() {
                            Ok(request) => {
                                self.issued_capabilities.insert(
                                    request.id.as_str().to_owned(),
                                    request.capability_name(),
                                );
                                capabilities.push(request);
                            }
                            Err(error) => {
                                return WorkflowStep::failed(format!(
                                    "invalid capability request from workflow: {error}"
                                ));
                            }
                        }
                    }
                }
                WorkflowStep::Suspend {
                    inputs,
                    capabilities,
                }
            }
            other => WorkflowStep::failed(format!("unknown workflow step kind {other:?}")),
        }
    }
}

/// JS `WorkbookRuntime` handle.
#[wasm_bindgen(js_name = "WorkbookRuntime")]
pub struct WorkbookRuntimeHandle {
    runtime: Runtime,
    host_state: Option<Rc<RefCell<HostState>>>,
}

impl std::fmt::Debug for WorkbookRuntimeHandle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WorkbookRuntimeHandle")
            .field("state", &self.runtime.session_state().as_str())
            .finish()
    }
}

#[wasm_bindgen(js_class = "WorkbookRuntime")]
impl WorkbookRuntimeHandle {
    /// Creates a runtime from workbook bytes, a binding manifest, and options.
    #[wasm_bindgen(js_name = "fromBytes")]
    pub fn from_bytes(
        bytes: &[u8],
        manifest: JsValue,
        options: Option<JsValue>,
    ) -> Result<WorkbookRuntimeHandle, JsValue> {
        Self::from_bytes_internal(bytes, manifest, options).map_err(|error| error.to_js())
    }

    /// Creates a runtime from a canonical single-file JSON bundle.
    #[wasm_bindgen(js_name = "fromBundleJson")]
    pub fn from_bundle_json(
        json: &str,
        manifest: JsValue,
        options: Option<JsValue>,
    ) -> Result<WorkbookRuntimeHandle, JsValue> {
        Self::from_bundle_json_internal(json, manifest, options).map_err(|error| error.to_js())
    }

    /// Creates a runtime from a deterministic ZIP bundle.
    #[wasm_bindgen(js_name = "fromBundleZip")]
    pub fn from_bundle_zip(
        bytes: &[u8],
        manifest: JsValue,
        options: Option<JsValue>,
    ) -> Result<WorkbookRuntimeHandle, JsValue> {
        Self::from_bundle_zip_internal(bytes, manifest, options).map_err(|error| error.to_js())
    }

    /// Creates a runtime from bundle bytes in `"json"` or `"zip"` format.
    #[wasm_bindgen(js_name = "fromBundleBytes")]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen export accepts Option<String> for a JS optional string"
    )]
    pub fn from_bundle_bytes(
        bytes: &[u8],
        format: Option<String>,
        manifest: JsValue,
        options: Option<JsValue>,
    ) -> Result<WorkbookRuntimeHandle, JsValue> {
        let result = match format.as_deref().unwrap_or("json") {
            "json" => std::str::from_utf8(bytes)
                .map_err(|error| {
                    WasmError::invalid_argument(format!("bundle JSON is not UTF-8: {error}"))
                })
                .and_then(|text| Self::from_bundle_json_internal(text, manifest, options)),
            "zip" | "zip_container" => Self::from_bundle_zip_internal(bytes, manifest, options),
            other => Err(WasmError::invalid_argument(format!(
                "unknown bundle format {other:?}; expected \"json\" or \"zip\""
            ))),
        };
        result.map_err(|error| error.to_js())
    }

    /// Registers a JS workflow callback under `name`.
    ///
    /// `declaredInputs` is an array of `InputSpecDto` objects (may be empty).
    /// `stepFn` receives `{inputs, capabilities, declined}` and returns
    /// `{kind: "suspend"|"completed"|"failed", inputs?, capabilities?,
    /// messages?, outputs?, code?, message?}`.
    #[wasm_bindgen(js_name = "registerWorkflow")]
    pub fn register_workflow(
        &mut self,
        name: &str,
        declared_inputs: JsValue,
        step_fn: JsValue,
    ) -> Result<(), JsValue> {
        let result = (|| -> Result<(), WasmError> {
            let step_function: js_sys::Function = step_fn.dyn_into().map_err(|_| {
                WasmError::invalid_argument("registerWorkflow expects a step callback function")
            })?;
            let declared_json = if declared_inputs.is_null() || declared_inputs.is_undefined() {
                JsonValue::Array(Vec::new())
            } else {
                js_to_json(declared_inputs)?
            };
            let declared_values = declared_json.as_array().ok_or_else(|| {
                WasmError::invalid_argument(
                    "declaredInputs must be an array of InputSpecDto objects",
                )
            })?;
            let mut specs = Vec::with_capacity(declared_values.len());
            for value in declared_values {
                let dto: InputSpecDto = serde_json::from_value(value.clone()).map_err(|error| {
                    WasmError::invalid_argument(format!("invalid workflow InputSpecDto: {error}"))
                })?;
                specs.push(dto.to_spec().map_err(|error| {
                    WasmError::invalid_argument(format!("invalid workflow InputSpecDto: {error}"))
                })?);
            }
            let callback = step_function.clone();
            self.runtime
                .inner_mut()
                .register_workflow(name, specs, move || {
                    Box::new(JsWorkflow::new(callback.clone()))
                })
                .map_err(map_runtime)?;
            Ok(())
        })();
        result.map_err(|error| error.to_js())
    }

    /// Lists registered workflow names.
    #[wasm_bindgen(js_name = "workflows")]
    pub fn workflows(&self) -> Result<JsValue, JsValue> {
        let names: Vec<String> = self
            .runtime
            .inner()
            .workflows()
            .into_iter()
            .map(ToOwned::to_owned)
            .collect();
        crate::util::to_js_serializable(&names).map_err(|error| error.to_js())
    }

    /// Returns the current session state string (`ready`, `input_required`,
    /// `capability_required`, `completed`, `failed`).
    #[wasm_bindgen(js_name = "sessionState")]
    pub fn session_state(&self) -> String {
        self.runtime.session_state().as_str().to_owned()
    }

    /// Returns the canonical binding manifest JSON string.
    #[wasm_bindgen(js_name = "manifestJson")]
    pub fn manifest_json(&self) -> Result<String, JsValue> {
        teburu::runtime::manifest_to_json(self.runtime.manifest())
            .map_err(|error| map_facade(error).to_js())
    }

    /// Returns the binding manifest as a `BindingManifestDto` JS object.
    #[wasm_bindgen(js_name = "manifest")]
    pub fn manifest_js(&self) -> Result<JsValue, JsValue> {
        manifest_dto_json(self.runtime.manifest())
            .and_then(json_to_js)
            .map_err(|error| error.to_js())
    }

    /// Returns manifest/target validation diagnostics.
    #[wasm_bindgen(js_name = "manifestDiagnostics")]
    pub fn manifest_diagnostics(&self) -> Result<JsValue, JsValue> {
        diagnostics_json(self.runtime.inner().manifest_diagnostics())
            .and_then(json_to_js)
            .map_err(|error| error.to_js())
    }

    /// Returns the workbook 1900/1904 date system string.
    #[wasm_bindgen(js_name = "dateSystem")]
    pub fn date_system(&self) -> String {
        match self.runtime.inner().date_system() {
            teburu::teburu_core::date::DateSystem::Date1900 => "1900".to_owned(),
            teburu::teburu_core::date::DateSystem::Date1904 => "1904".to_owned(),
        }
    }

    /// Sets one named input.
    #[wasm_bindgen(js_name = "setInput")]
    pub fn set_input(&mut self, name: &str, value: JsValue) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let input = crate::util::input_value_from_js(value)?;
            let outcome = self
                .runtime
                .inner_mut()
                .set_input(name, input)
                .map_err(map_runtime)?;
            Ok(json!({
                "applied": outcome.applied,
                "unchanged": outcome.unchanged,
                "workingRevision": outcome.working_revision.get(),
            }))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Sets a batch of named inputs atomically (`{name: value}`).
    #[wasm_bindgen(js_name = "setInputs")]
    pub fn set_inputs(&mut self, inputs: JsValue) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let json = js_to_json(inputs)?;
            let entries = parse_named_inputs(&json)?;
            let outcome = self
                .runtime
                .inner_mut()
                .set_inputs(entries)
                .map_err(map_runtime)?;
            Ok(json!({
                "applied": outcome.applied,
                "unchanged": outcome.unchanged,
                "workingRevision": outcome.working_revision.get(),
            }))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Sets a batch of direct cell inputs atomically (`[{sheet, cell, value}]`).
    #[wasm_bindgen(js_name = "setCellInputs")]
    pub fn set_cell_inputs(&mut self, inputs: JsValue) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let json = js_to_json(inputs)?;
            let items = json.as_array().ok_or_else(|| {
                WasmError::invalid_argument(
                    "setCellInputs expects an array of {sheet, cell, value}",
                )
            })?;
            let mut parsed = Vec::with_capacity(items.len());
            for item in items {
                let object = item.as_object().ok_or_else(|| {
                    WasmError::invalid_argument("cell input entry must be an object")
                })?;
                let sheet = object
                    .get("sheet")
                    .and_then(JsonValue::as_str)
                    .ok_or_else(|| WasmError::invalid_argument("cell input missing `sheet`"))?;
                let cell = object
                    .get("cell")
                    .and_then(JsonValue::as_str)
                    .ok_or_else(|| WasmError::invalid_argument("cell input missing `cell`"))?;
                let addr = CellAddr::parse_a1(cell).map_err(|error| {
                    WasmError::invalid_argument(format!("invalid cell address {cell:?}: {error}"))
                })?;
                let value = object
                    .get("value")
                    .ok_or_else(|| WasmError::invalid_argument("cell input missing `value`"))?;
                parsed.push(CellInput::new(sheet, addr, input_value_from_json(value)?));
            }
            let outcome = self
                .runtime
                .inner_mut()
                .set_cell_inputs(parsed)
                .map_err(map_runtime)?;
            Ok(json!({
                "applied": outcome.applied,
                "unchanged": outcome.unchanged,
                "workingRevision": outcome.working_revision.get(),
            }))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Sets one direct cell input.
    #[wasm_bindgen(js_name = "setCellInput")]
    pub fn set_cell_input(
        &mut self,
        sheet: &str,
        cell: &str,
        value: JsValue,
    ) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let addr = CellAddr::parse_a1(cell).map_err(|error| {
                WasmError::invalid_argument(format!("invalid cell address {cell:?}: {error}"))
            })?;
            let outcome = self
                .runtime
                .inner_mut()
                .set_cell_input(sheet, addr, crate::util::input_value_from_js(value)?)
                .map_err(map_runtime)?;
            Ok(json!({
                "applied": outcome.applied,
                "unchanged": outcome.unchanged,
                "workingRevision": outcome.working_revision.get(),
            }))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Applies manifest defaults for all inputs that declare one.
    #[wasm_bindgen(js_name = "applyInputDefaults")]
    pub fn apply_input_defaults(&mut self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let outcome = self
                .runtime
                .inner_mut()
                .apply_input_defaults()
                .map_err(map_runtime)?;
            Ok(json!({
                "applied": outcome.applied,
                "unchanged": outcome.unchanged,
                "workingRevision": outcome.working_revision.get(),
            }))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Reverts one named input to the base workbook value.
    #[wasm_bindgen(js_name = "revertInput")]
    pub fn revert_input(&mut self, name: &str) -> Result<bool, JsValue> {
        self.runtime
            .inner_mut()
            .revert_input(name)
            .map_err(|error| map_runtime(error).to_js())
    }

    /// Prefills an input response for workflows.
    #[wasm_bindgen(js_name = "prefillInput")]
    pub fn prefill_input(&mut self, key: &str, value: JsValue) -> Result<(), JsValue> {
        let result = (|| -> Result<(), WasmError> {
            self.runtime
                .inner_mut()
                .prefill_input(key, crate::util::input_value_from_js(value)?);
            Ok(())
        })();
        result.map_err(|error| error.to_js())
    }

    /// Prefills a capability result for workflows.
    #[wasm_bindgen(js_name = "prefillCapability")]
    pub fn prefill_capability(&mut self, key: &str, result: JsValue) -> Result<(), JsValue> {
        let parsed = (|| -> Result<(), WasmError> {
            let capability = crate::util::capability_result_from_js(result)?;
            self.runtime.inner_mut().prefill_capability(key, capability);
            Ok(())
        })();
        parsed.map_err(|error| error.to_js())
    }

    /// Runs one deterministic recalculation (`run()` alias of
    /// `recalculate()`).
    #[wasm_bindgen(js_name = "run")]
    pub fn run(&mut self) -> Result<JsValue, JsValue> {
        self.recalculate()
    }

    /// Recalculates and returns a compact summary.
    #[wasm_bindgen(js_name = "recalculate")]
    pub fn recalculate(&mut self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let summary = self.runtime.recalculate().map_err(map_runtime)?;
            self.check_host_error()?;
            let diagnostics = diagnostics_json(&summary.diagnostics)?;
            let outputs = self.runtime.read_outputs().map_err(map_runtime)?;
            let outputs = outputs_to_json(&outputs)?;
            Ok(json!({
                "evaluated": summary.evaluated,
                "changed": summary.changed,
                "errorCells": summary.error_cells,
                "state": self.runtime.session_state().as_str(),
                "generation": summary.generation,
                "workingRevision": summary.working_revision.get(),
                "outputs": outputs,
                "diagnostics": diagnostics,
            }))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Reads one fresh typed output as an `OutputValueDto` object.
    #[wasm_bindgen(js_name = "output")]
    pub fn output(&self, name: &str) -> Result<JsValue, JsValue> {
        self.read_output(name)
    }

    /// Reads one fresh typed output (`OutputValueDto`).
    #[wasm_bindgen(js_name = "readOutput")]
    pub fn read_output(&self, name: &str) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let value = self.runtime.read_output(name).map_err(map_runtime)?;
            output_value_json(&value)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Reads all fresh typed outputs (`Record<string, OutputValueDto>`).
    #[wasm_bindgen(js_name = "readOutputs")]
    pub fn read_outputs(&self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let outputs = self.runtime.read_outputs().map_err(map_runtime)?;
            outputs_to_json(&outputs)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Returns freshness metadata for an output.
    #[wasm_bindgen(js_name = "outputMetadata")]
    pub fn output_metadata(&self, name: &str) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let metadata = self.runtime.output_metadata(name).map_err(map_runtime)?;
            Ok(json!({
                "fresh": metadata.fresh,
                "recalcGeneration": metadata.recalc_generation,
                "workingRevision": metadata.working_revision.get(),
            }))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Returns named workflow outputs.
    #[wasm_bindgen(js_name = "workflowOutputs")]
    pub fn workflow_outputs(&self) -> Result<JsValue, JsValue> {
        let result = outputs_to_json(self.runtime.workflow_outputs()).and_then(json_to_js);
        result.map_err(|error| error.to_js())
    }

    /// Returns pending input requests (`InputRequestDto[]`).
    #[wasm_bindgen(js_name = "pendingInputs")]
    pub fn pending_inputs(&self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let mut list = Vec::new();
            for request in self.runtime.pending_inputs() {
                list.push(input_request_json(request)?);
            }
            Ok(JsonValue::Array(list))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Returns pending form requests (input requests whose kind is `form`).
    #[wasm_bindgen(js_name = "pendingForms")]
    pub fn pending_forms(&self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let mut list = Vec::new();
            for request in self.runtime.pending_inputs() {
                if matches!(
                    request.spec.kind,
                    teburu::teburu_runtime::InputKind::Form { .. }
                ) {
                    list.push(input_request_json(request)?);
                }
            }
            Ok(JsonValue::Array(list))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Returns pending capability requests (`CapabilityRequestDto[]`).
    #[wasm_bindgen(js_name = "pendingCapabilities")]
    pub fn pending_capabilities(&self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let mut list = Vec::new();
            for request in self.runtime.pending_capabilities() {
                list.push(capability_request_json(request)?);
            }
            Ok(JsonValue::Array(list))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Returns messages emitted during the current/last run
    /// (`MessageEventDto[]`).
    #[wasm_bindgen(js_name = "messages")]
    pub fn messages(&self) -> Result<JsValue, JsValue> {
        let result = messages_to_json(self.runtime.messages()).and_then(json_to_js);
        result.map_err(|error| error.to_js())
    }

    /// Returns session diagnostics (`DiagnosticDto[]`).
    #[wasm_bindgen(js_name = "sessionDiagnostics")]
    pub fn session_diagnostics(&self) -> Result<JsValue, JsValue> {
        diagnostics_json(self.runtime.session_diagnostics())
            .and_then(json_to_js)
            .map_err(|error| error.to_js())
    }

    /// Starts a registered workflow run.
    #[wasm_bindgen(js_name = "runWorkflow")]
    pub fn run_workflow(&mut self, name: &str) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let outcome = self
                .runtime
                .inner_mut()
                .run_workflow(name)
                .map_err(map_runtime)?;
            self.check_host_error()?;
            outcome_to_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Supplies input responses (`[{id, value}]` or `{idOrName: value}`).
    #[wasm_bindgen(js_name = "provideInputs")]
    pub fn provide_inputs(&mut self, responses: JsValue) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let json = js_to_json(responses)?;
            let parsed = self.parse_input_responses(&json)?;
            let outcome = self
                .runtime
                .inner_mut()
                .provide_inputs(parsed)
                .map_err(map_runtime)?;
            self.check_host_error()?;
            outcome_to_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Supplies one input response.
    #[wasm_bindgen(js_name = "provideInput")]
    pub fn provide_input(&mut self, id: &str, value: JsValue) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let parsed = crate::util::input_value_from_js(value)?;
            let outcome = self
                .runtime
                .inner_mut()
                .provide_input(InputResponse::new(id, parsed))
                .map_err(map_runtime)?;
            self.check_host_error()?;
            outcome_to_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Supplies capability results (`[{id, result}]` or `{id: result}`).
    #[wasm_bindgen(js_name = "provideCapabilityResults")]
    pub fn provide_capability_results(&mut self, results: JsValue) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let json = js_to_json(results)?;
            let pairs = parse_capability_results(&json)?;
            let outcome = self
                .runtime
                .inner_mut()
                .provide_capability_results(
                    pairs
                        .into_iter()
                        .map(|(id, result)| (RequestId::new(id), result)),
                )
                .map_err(map_runtime)?;
            self.check_host_error()?;
            outcome_to_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Supplies one capability result.
    #[wasm_bindgen(js_name = "provideCapabilityResult")]
    pub fn provide_capability_result(
        &mut self,
        id: &str,
        result: JsValue,
    ) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let parsed = crate::util::capability_result_from_js(result)?;
            let outcome = self
                .runtime
                .inner_mut()
                .provide_capability_result(RequestId::new(id), parsed)
                .map_err(map_runtime)?;
            self.check_host_error()?;
            outcome_to_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Declines a pending input request.
    #[wasm_bindgen(js_name = "declineInput")]
    pub fn decline_input(&mut self, id: &str) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let outcome = self
                .runtime
                .inner_mut()
                .decline_input(RequestId::new(id))
                .map_err(map_runtime)?;
            self.check_host_error()?;
            outcome_to_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Declines a pending capability request.
    #[wasm_bindgen(js_name = "declineCapability")]
    pub fn decline_capability(&mut self, id: &str) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let outcome = self
                .runtime
                .inner_mut()
                .decline_capability(RequestId::new(id))
                .map_err(map_runtime)?;
            self.check_host_error()?;
            outcome_to_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Cancels an active workflow run.
    #[wasm_bindgen(js_name = "cancel")]
    pub fn cancel(&mut self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let outcome = self.runtime.inner_mut().cancel_run().map_err(map_runtime)?;
            self.check_host_error()?;
            outcome_to_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Resets all inputs/overlays/results/pending requests to the base
    /// workbook.
    #[wasm_bindgen(js_name = "reset")]
    pub fn reset(&mut self) {
        self.runtime.reset();
    }

    /// Runs validation (`{mode?: "full"|"static", policy?: "strict"|"lenient",
    /// lints?: "recommended"|"none"}`) and returns a `ValidationReportDto`.
    #[wasm_bindgen(js_name = "validate")]
    pub fn validate(&mut self, options: Option<JsValue>) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let options = parse_validation_options(options)?;
            let report = self
                .runtime
                .inner_mut()
                .validate_with(options)
                .map_err(map_runtime)?;
            self.check_host_error()?;
            let dto = ValidationReportDto::from_report(&report)
                .map_err(|error| map_facade(teburu::FacadeError::RuntimeWire(error)))?;
            serde_json::to_value(dto).map_err(|error| WasmError::serialization(error.to_string()))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Explains an error-valued cell from the last recalculation, or returns
    /// `null`.
    #[wasm_bindgen(js_name = "explainError")]
    pub fn explain_error(&self, sheet: &str, cell: &str) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let addr = CellAddr::parse_a1(cell).map_err(|error| {
                WasmError::invalid_argument(format!("invalid cell address {cell:?}: {error}"))
            })?;
            match self.runtime.inner().explain_error(sheet, addr) {
                Some(explanation) => explanation_payload_json(&explanation),
                None => Ok(JsonValue::Null),
            }
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Explains an error-valued output from the last recalculation, or returns
    /// `null`.
    #[wasm_bindgen(js_name = "explainOutput")]
    pub fn explain_output(&self, output: &str) -> Result<JsValue, JsValue> {
        let result = match self.runtime.inner().explain_output(output) {
            Some(explanation) => explanation_payload_json(&explanation),
            None => Ok(JsonValue::Null),
        };
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Returns cached post-calc error analysis, or `null`.
    #[wasm_bindgen(js_name = "errorAnalysis")]
    pub fn error_analysis(&self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            match self.runtime.inner().error_analysis() {
                Some(analysis) => {
                    let json =
                        teburu::teburu_wire::runtime::encode_error_analysis_json(analysis)
                            .map_err(|error| map_facade(teburu::FacadeError::RuntimeWire(error)))?;
                    let value: JsonValue = serde_json::from_str(&json)
                        .map_err(|error| WasmError::serialization(error.to_string()))?;
                    Ok(value.get("payload").cloned().unwrap_or(value))
                }
                None => Ok(JsonValue::Null),
            }
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Maps each input binding name to the output bindings it can affect.
    #[wasm_bindgen(js_name = "inputToOutputDependencies")]
    pub fn input_to_output_dependencies(&self) -> Result<JsValue, JsValue> {
        json_to_js(json!(self.runtime.inner().input_to_output_dependencies()))
            .map_err(|error| error.to_js())
    }

    /// Output binding names affected by an input.
    #[wasm_bindgen(js_name = "outputsAffectedByInput")]
    pub fn outputs_affected_by_input(&self, input: &str) -> Result<JsValue, JsValue> {
        let outputs = self.runtime.inner().outputs_affected_by_input(input);
        crate::util::to_js_serializable(&outputs).map_err(|error| error.to_js())
    }

    /// Maps error cell keys to affected output binding names.
    #[wasm_bindgen(js_name = "errorToAffectedOutputs")]
    pub fn error_to_affected_outputs(&self) -> Result<JsValue, JsValue> {
        json_to_js(json!(self.runtime.inner().error_to_affected_outputs()))
            .map_err(|error| error.to_js())
    }

    /// Returns the runtime's projected property graph snapshot.
    #[wasm_bindgen(js_name = "graph")]
    pub fn graph(&self) -> Result<JsValue, JsValue> {
        let graph = self.runtime.inner().graph();
        let value = json!({
            "nodes": graph.nodes().iter().map(crate::workbook::node_json).collect::<Vec<_>>(),
            "edges": graph.edges().iter().map(crate::workbook::edge_json).collect::<Vec<_>>(),
            "nodeCount": graph.node_count(),
            "edgeCount": graph.edge_count(),
        });
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Captures a reproducible `SessionSnapshotDto` object.
    #[wasm_bindgen(js_name = "snapshot")]
    pub fn snapshot(&self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let dto = SessionSnapshotDto::capture(self.runtime.inner())
                .map_err(|error| map_facade(teburu::FacadeError::RuntimeWire(error)))?;
            serde_json::to_value(dto).map_err(|error| WasmError::serialization(error.to_string()))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Captures a reproducible snapshot as canonical JSON.
    #[wasm_bindgen(js_name = "snapshotJson")]
    pub fn snapshot_json(&self) -> Result<String, JsValue> {
        self.runtime
            .snapshot_json()
            .map_err(|error| map_facade(error).to_js())
    }

    /// Exports a `SessionExportDto` object.
    #[wasm_bindgen(js_name = "exportSession")]
    pub fn export_session(&self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let export = self.runtime.inner().export_session().map_err(map_runtime)?;
            let dto = SessionExportDto::from_export(&export)
                .map_err(|error| map_facade(teburu::FacadeError::RuntimeWire(error)))?;
            serde_json::to_value(dto).map_err(|error| WasmError::serialization(error.to_string()))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Exports the session as canonical JSON.
    #[wasm_bindgen(js_name = "exportSessionJson")]
    pub fn export_session_json(&self) -> Result<String, JsValue> {
        self.runtime
            .export_session_json()
            .map_err(|error| map_facade(error).to_js())
    }

    /// Returns a compact `SessionSummaryDto` object.
    #[wasm_bindgen(js_name = "summary")]
    pub fn summary(&self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let dto = SessionSummaryDto::capture(self.runtime.inner())
                .map_err(|error| map_facade(teburu::FacadeError::RuntimeWire(error)))?;
            serde_json::to_value(dto).map_err(|error| WasmError::serialization(error.to_string()))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Returns the summary as canonical JSON.
    #[wasm_bindgen(js_name = "summaryJson")]
    pub fn summary_json(&self) -> Result<String, JsValue> {
        self.runtime
            .summary_json()
            .map_err(|error| map_facade(error).to_js())
    }
}

impl WorkbookRuntimeHandle {
    fn from_bytes_internal(
        bytes: &[u8],
        manifest: JsValue,
        options: Option<JsValue>,
    ) -> Result<Self, WasmError> {
        let manifest = manifest_from_js(manifest)?;
        let (options_json, host_js) = strip_property(options, "hostProvider")?;
        let options_js = match options_json {
            Some(value) => Some(json_to_js(value)?),
            None => None,
        };
        let (runtime_options, environment) = parse_runtime_options_and_environment(options_js)?;
        let imported = ImportedWorkbook::from_bytes_with_limits(bytes, &runtime_options.limits)
            .map_err(map_facade)?;
        let document = imported.into_document();
        Self::build(document, manifest, runtime_options, environment, host_js)
    }

    fn from_bundle_json_internal(
        json: &str,
        manifest: JsValue,
        options: Option<JsValue>,
    ) -> Result<Self, WasmError> {
        let restored = import_bundle_json(json).map_err(map_facade)?;
        Self::from_restored(restored, manifest, options)
    }

    fn from_bundle_zip_internal(
        bytes: &[u8],
        manifest: JsValue,
        options: Option<JsValue>,
    ) -> Result<Self, WasmError> {
        let restored = import_bundle_zip_bytes(bytes).map_err(map_facade)?;
        Self::from_restored(restored, manifest, options)
    }

    fn from_restored(
        restored: teburu::RestoredBundle,
        manifest: JsValue,
        options: Option<JsValue>,
    ) -> Result<Self, WasmError> {
        teburu::bundle::verify_restored_bundle_blobs(&restored).map_err(map_facade)?;
        restored
            .require_emittable()
            .map_err(|error| map_facade(teburu::FacadeError::Bundle(error)))?;
        let document = restored
            .into_document()
            .map_err(|error| map_facade(teburu::FacadeError::Bundle(error)))?;
        Self::build_from_document(document, manifest, options)
    }

    pub(crate) fn from_document_clone(
        document: WorkbookDocument,
        manifest: JsValue,
        options: Option<JsValue>,
    ) -> Result<Self, JsValue> {
        Self::build_from_document(document, manifest, options).map_err(|error| error.to_js())
    }

    fn build_from_document(
        document: WorkbookDocument,
        manifest: JsValue,
        options: Option<JsValue>,
    ) -> Result<Self, WasmError> {
        let manifest = manifest_from_js(manifest)?;
        let (options_json, host_js) = strip_property(options, "hostProvider")?;
        let options_js = match options_json {
            Some(value) => Some(json_to_js(value)?),
            None => None,
        };
        let (runtime_options, environment) = parse_runtime_options_and_environment(options_js)?;
        Self::build(document, manifest, runtime_options, environment, host_js)
    }

    fn build(
        document: WorkbookDocument,
        manifest: teburu::teburu_runtime::BindingManifest,
        options: teburu::teburu_runtime::RuntimeOptions,
        environment: teburu::teburu_calc::MockEnvironment,
        host_js: Option<JsValue>,
    ) -> Result<Self, WasmError> {
        let mut runtime =
            WorkbookRuntime::with_environment(document, manifest, options, Box::new(environment))
                .map_err(map_runtime)?;
        let mut host_state = None;
        if let Some(host_js) = host_js {
            let input_callback = host_callback(&host_js, "onInput")?;
            let capability_callback = host_callback(&host_js, "onCapability")?;
            let provider = JsHostProvider::new(input_callback, capability_callback);
            host_state = Some(Rc::clone(&provider.state));
            runtime.set_host_provider(Box::new(provider));
        }
        Ok(Self {
            runtime: Runtime::from_runtime(runtime),
            host_state,
        })
    }

    fn check_host_error(&self) -> Result<(), WasmError> {
        let Some(state) = &self.host_state else {
            return Ok(());
        };
        let error = state.borrow_mut().error.take();
        match error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn parse_input_responses(&self, json: &JsonValue) -> Result<Vec<InputResponse>, WasmError> {
        let mut responses = Vec::new();
        match json {
            JsonValue::Array(items) => {
                for item in items {
                    let object = item.as_object().ok_or_else(|| {
                        WasmError::invalid_argument("input response entry must be an object")
                    })?;
                    let id = object
                        .get("id")
                        .and_then(JsonValue::as_str)
                        .ok_or_else(|| {
                            WasmError::invalid_argument("input response entry missing `id`")
                        })?
                        .to_owned();
                    let value = object.get("value").ok_or_else(|| {
                        WasmError::invalid_argument("input response entry missing `value`")
                    })?;
                    responses.push(InputResponse::new(id, input_value_from_json(value)?));
                }
            }
            JsonValue::Object(map) => {
                for (key, value) in map {
                    let id = self.resolve_pending_input_id(key);
                    responses.push(InputResponse::new(id, input_value_from_json(value)?));
                }
            }
            _ => {
                return Err(WasmError::invalid_argument(
                    "provideInputs expects an array or object of responses",
                ));
            }
        }
        Ok(responses)
    }

    fn resolve_pending_input_id(&self, key: &str) -> String {
        self.runtime
            .pending_inputs()
            .iter()
            .find(|request| request.id.as_str() == key || request.spec.name == key)
            .map_or_else(|| key.to_owned(), |request| request.id.as_str().to_owned())
    }
}

fn host_callback(host_js: &JsValue, key: &str) -> Result<Option<js_sys::Function>, WasmError> {
    if !host_js.is_object() {
        return Err(WasmError::invalid_argument(
            "hostProvider must be an object with optional onInput/onCapability callbacks",
        ));
    }
    let value = js_sys::Reflect::get(host_js, &JsValue::from_str(key))
        .map_err(|error| WasmError::invalid_argument(js_value_to_string(&error)))?;
    if value.is_null() || value.is_undefined() {
        return Ok(None);
    }
    let function = value.dyn_into::<js_sys::Function>().map_err(|_| {
        WasmError::invalid_argument(format!("hostProvider.{key} must be a function"))
    })?;
    Ok(Some(function))
}

fn parse_named_inputs(json: &JsonValue) -> Result<Vec<(String, InputValue)>, WasmError> {
    let mut entries = Vec::new();
    match json {
        JsonValue::Object(map) => {
            for (name, value) in map {
                entries.push((name.clone(), input_value_from_json(value)?));
            }
        }
        JsonValue::Array(items) => {
            for item in items {
                let pair = item.as_array().ok_or_else(|| {
                    WasmError::invalid_argument("input entries must be [name, value] pairs")
                })?;
                if pair.len() != 2 {
                    return Err(WasmError::invalid_argument(
                        "input entries must be [name, value] pairs",
                    ));
                }
                let name = pair[0]
                    .as_str()
                    .ok_or_else(|| WasmError::invalid_argument("input name must be a string"))?;
                entries.push((name.to_owned(), input_value_from_json(&pair[1])?));
            }
        }
        _ => {
            return Err(WasmError::invalid_argument(
                "setInputs expects an object mapping input names to values or [name, value] pairs",
            ));
        }
    }
    Ok(entries)
}

fn parse_capability_results(
    json: &JsonValue,
) -> Result<Vec<(String, CapabilityResult)>, WasmError> {
    let mut pairs = Vec::new();
    match json {
        JsonValue::Array(items) => {
            for item in items {
                pairs.push(parse_capability_result_pair(item)?);
            }
        }
        JsonValue::Object(map) => {
            for (id, result) in map {
                pairs.push((id.clone(), capability_result_from_json(result)?));
            }
        }
        _ => {
            return Err(WasmError::invalid_argument(
                "provideCapabilityResults expects an array or object of results",
            ));
        }
    }
    Ok(pairs)
}

fn outputs_to_json(outputs: &BTreeMap<String, OutputValue>) -> Result<JsonValue, WasmError> {
    let mut map = Map::new();
    for (name, value) in outputs {
        map.insert(name.clone(), output_value_json(value)?);
    }
    Ok(JsonValue::Object(map))
}

fn messages_to_json(messages: &[MessageEvent]) -> Result<JsonValue, WasmError> {
    let mut list = Vec::with_capacity(messages.len());
    for message in messages {
        list.push(message_event_json(message)?);
    }
    Ok(JsonValue::Array(list))
}

fn outcome_to_json(outcome: &RunOutcome) -> Result<JsonValue, WasmError> {
    let mut pending_inputs = Vec::new();
    for request in &outcome.pending_inputs {
        pending_inputs.push(input_request_json(request)?);
    }
    let mut pending_capabilities = Vec::new();
    for request in &outcome.pending_capabilities {
        pending_capabilities.push(capability_request_json(request)?);
    }
    let mut messages = Vec::new();
    for message in &outcome.messages {
        messages.push(message_event_json(message)?);
    }
    Ok(json!({
        "state": outcome.state.as_str(),
        "pendingInputs": pending_inputs,
        "pendingCapabilities": pending_capabilities,
        "messages": messages,
        "workflowOutputs": outputs_to_json(&outcome.outputs)?,
        "diagnostics": diagnostics_json(&outcome.diagnostics)?,
        "waiting": outcome.is_waiting(),
        "completed": outcome.is_completed(),
        "failed": outcome.is_failed(),
    }))
}

fn explanation_payload_json(
    explanation: &teburu::teburu_runtime::ErrorExplanation,
) -> Result<JsonValue, WasmError> {
    let json = teburu::teburu_wire::runtime::encode_error_explanation_json(explanation)
        .map_err(|error| map_facade(teburu::FacadeError::RuntimeWire(error)))?;
    let value: JsonValue =
        serde_json::from_str(&json).map_err(|error| WasmError::serialization(error.to_string()))?;
    Ok(value.get("payload").cloned().unwrap_or(value))
}

/// Empty helper to keep `InputValueDto`/`OutputValue` imports meaningful.
pub(crate) fn _input_response_name(response: &InputResponseDto) -> &str {
    &response.id
}

/// Empty helper to keep session state enum referenced in docs/tests.
pub(crate) const fn _session_state_name(state: SessionState) -> &'static str {
    state.as_str()
}
