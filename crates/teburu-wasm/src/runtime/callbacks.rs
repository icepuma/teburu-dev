//! Synchronous JS host callback and workflow step adapters for `WorkbookRuntime`.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use serde_json::{Map, Value as JsonValue, json};
use teburu::teburu_runtime::{
    CapabilityRequest, CapabilityResult, HostProvider, InputRequest, InputResponse, InputValue,
    Workflow, WorkflowContext, WorkflowStep,
};
use teburu::teburu_wire::runtime::{CapabilityRequestDto, CapabilityResultDto, InputRequestDto};
use wasm_bindgen::JsValue;

use crate::error::WasmError;
use crate::util::{
    capability_request_json, capability_result_from_json, input_request_json,
    input_value_from_json, input_value_json, js_to_json, js_value_to_string, json_to_js,
    message_event_from_json, output_value_from_json,
};

pub(super) struct HostState {
    pub(super) input_callback: Option<js_sys::Function>,
    pub(super) capability_callback: Option<js_sys::Function>,
    pub(super) error: Option<WasmError>,
}

pub(super) struct JsHostProvider {
    pub(super) state: Rc<RefCell<HostState>>,
}

impl JsHostProvider {
    pub(super) fn new(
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
pub(super) struct JsWorkflow {
    step_fn: js_sys::Function,
    issued_inputs: BTreeMap<String, String>,
    issued_capabilities: BTreeMap<String, String>,
}

impl JsWorkflow {
    pub(super) fn new(step_fn: js_sys::Function) -> Self {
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
