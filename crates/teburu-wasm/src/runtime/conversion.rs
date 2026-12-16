use super::{
    BTreeMap, CapabilityResult, InputResponseDto, InputValue, JsCast, JsValue, JsonValue, Map,
    MessageEvent, OutputValue, RunOutcome, SessionState, WasmError, capability_request_json,
    capability_result_from_json, diagnostics_json, input_request_json, input_value_from_json,
    js_value_to_string, json, map_facade, message_event_json, output_value_json,
    parse_capability_result_pair,
};

pub(super) fn host_callback(
    host_js: &JsValue,
    key: &str,
) -> Result<Option<js_sys::Function>, WasmError> {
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

pub(super) fn parse_named_inputs(json: &JsonValue) -> Result<Vec<(String, InputValue)>, WasmError> {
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

pub(super) fn parse_capability_results(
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

pub(super) fn outputs_to_json(
    outputs: &BTreeMap<String, OutputValue>,
) -> Result<JsonValue, WasmError> {
    let mut map = Map::new();
    for (name, value) in outputs {
        map.insert(name.clone(), output_value_json(value)?);
    }
    Ok(JsonValue::Object(map))
}

pub(super) fn messages_to_json(messages: &[MessageEvent]) -> Result<JsonValue, WasmError> {
    let mut list = Vec::with_capacity(messages.len());
    for message in messages {
        list.push(message_event_json(message)?);
    }
    Ok(JsonValue::Array(list))
}

pub(super) fn outcome_to_json(outcome: &RunOutcome) -> Result<JsonValue, WasmError> {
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

pub(super) fn explanation_payload_json(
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
