//! Runtime-feature-gated JSON/JS helpers for manifests, typed runtime values,
//! workflows, capabilities, and validation options.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value as JsonValue, json};
use teburu::teburu_core::diagnostic::Diagnostic;
use teburu::teburu_runtime::{
    BindingManifest, CapabilityResult, InputRequest, InputValue, OutputValue, RecalcMode,
    RuntimeOptions, ValidationMode, ValidationOptions, ValidationPolicy,
};
use teburu::teburu_wire::runtime::{
    BindingManifestDto, CapabilityResultDto, InputValueDto, OutputValueDto,
};
use wasm_bindgen::JsValue;

use crate::error::{WasmError, map_runtime_wire};
use crate::util::{
    LimitsOptions, diagnostics_to_dtos, js_to_json, js_value_to_string, mock_environment_from_json,
    parse_options,
};

/// Converts a domain output value to its versioned wire JSON object.
pub(crate) fn output_value_json(value: &OutputValue) -> Result<JsonValue, WasmError> {
    let dto = OutputValueDto::from_output_value(value)
        .map_err(|error| WasmError::serialization(format!("encode output value: {error}")))?;
    serde_json::to_value(dto)
        .map_err(|error| WasmError::serialization(format!("serialize output value: {error}")))
}

/// Converts a domain input value to its versioned wire JSON object.
pub(crate) fn input_value_json(value: &InputValue) -> Result<JsonValue, WasmError> {
    let dto = InputValueDto::from_input_value(value)
        .map_err(|error| WasmError::invalid_argument(format!("encode input value: {error}")))?;
    serde_json::to_value(dto)
        .map_err(|error| WasmError::serialization(format!("serialize input value: {error}")))
}

/// Converts a JSON-compatible host value into an [`InputValue`].
///
/// Accepts canonical typed envelopes (`{"kind":"number","value":1.0}`),
/// JavaScript primitives (`number`, `boolean`, `string`, `null`), and 2D
/// arrays of the above (converted to a matrix).
pub(crate) fn input_value_from_json(value: &JsonValue) -> Result<InputValue, WasmError> {
    match value {
        JsonValue::Null => Ok(InputValue::Empty),
        JsonValue::Bool(flag) => Ok(InputValue::Bool(*flag)),
        JsonValue::Number(number) => {
            let Some(float) = number.as_f64() else {
                return Err(WasmError::invalid_argument(
                    "number is not representable as f64",
                ));
            };
            InputValue::number(float)
                .map_err(|error| WasmError::invalid_argument(error.to_string()))
        }
        JsonValue::String(text) => Ok(InputValue::Text(text.clone())),
        JsonValue::Array(rows) => {
            let mut converted_rows: Vec<Vec<InputValue>> = Vec::with_capacity(rows.len());
            for row in rows {
                let JsonValue::Array(cells) = row else {
                    return Err(WasmError::invalid_argument(
                        "matrix input must be a two-dimensional array of host values",
                    ));
                };
                let mut converted_row = Vec::with_capacity(cells.len());
                for cell in cells {
                    converted_row.push(input_value_from_json(cell)?);
                }
                converted_rows.push(converted_row);
            }
            InputValue::matrix_from_rows(converted_rows)
                .map_err(|error| WasmError::invalid_argument(error.to_string()))
        }
        JsonValue::Object(object) => {
            if !object.contains_key("kind") {
                if let Some(value) = date_object_to_input(object)? {
                    return Ok(value);
                }
                return Err(WasmError::invalid_argument(
                    "object input value must be a typed envelope with a `kind` field (or {year,month,day})",
                ));
            }
            let dto: InputValueDto = serde_json::from_value(value.clone()).map_err(|error| {
                WasmError::invalid_argument(format!("invalid typed input value: {error}"))
            })?;
            dto.to_input_value().map_err(|error| {
                WasmError::invalid_argument(format!("invalid typed input value: {error}"))
            })
        }
    }
}

fn date_object_to_input(object: &Map<String, JsonValue>) -> Result<Option<InputValue>, WasmError> {
    let has_date =
        object.contains_key("year") && object.contains_key("month") && object.contains_key("day");
    if !has_date {
        return Ok(None);
    }
    let dto: InputValueDto = serde_json::from_value(if object.contains_key("hour") {
        let mut copy = object.clone();
        copy.entry("kind".to_owned())
            .or_insert_with(|| JsonValue::String("date_time".to_owned()));
        copy.entry("nanosecond".to_owned())
            .or_insert_with(|| JsonValue::from(0_u32));
        JsonValue::Object(copy)
    } else {
        let mut copy = object.clone();
        copy.entry("kind".to_owned())
            .or_insert_with(|| JsonValue::String("date".to_owned()));
        JsonValue::Object(copy)
    })
    .map_err(|error| WasmError::invalid_argument(format!("invalid date value: {error}")))?;
    dto.to_input_value()
        .map(Some)
        .map_err(|error| WasmError::invalid_argument(format!("invalid date value: {error}")))
}

/// Converts a JSON-compatible host value into an [`OutputValue`].
pub(crate) fn output_value_from_json(value: &JsonValue) -> Result<OutputValue, WasmError> {
    match value {
        JsonValue::Null => Ok(OutputValue::Empty),
        JsonValue::Bool(flag) => Ok(OutputValue::Bool(*flag)),
        JsonValue::Number(number) => {
            if let Some(integer) = number.as_i64() {
                Ok(OutputValue::Integer(integer))
            } else if let Some(float) = number.as_f64() {
                if float.is_finite() {
                    Ok(OutputValue::Number(float))
                } else {
                    Err(WasmError::invalid_argument("output number must be finite"))
                }
            } else {
                Err(WasmError::invalid_argument(
                    "output number is not representable",
                ))
            }
        }
        JsonValue::String(text) => Ok(OutputValue::Text(text.clone())),
        JsonValue::Array(rows) => {
            let mut converted_rows: Vec<Vec<OutputValue>> = Vec::with_capacity(rows.len());
            for row in rows {
                let JsonValue::Array(cells) = row else {
                    return Err(WasmError::invalid_argument(
                        "matrix output must be a two-dimensional array of host values",
                    ));
                };
                let mut converted = Vec::with_capacity(cells.len());
                for cell in cells {
                    converted.push(output_value_from_json(cell)?);
                }
                converted_rows.push(converted);
            }
            let rows_count = converted_rows.len();
            let cols_count = converted_rows.first().map_or(0, Vec::len);
            let mut flat = Vec::with_capacity(rows_count * cols_count);
            for row in converted_rows {
                if row.len() != cols_count {
                    return Err(WasmError::invalid_argument("ragged output matrix"));
                }
                flat.extend(row);
            }
            teburu::teburu_runtime::Matrix::new(rows_count, cols_count, flat)
                .map(OutputValue::Matrix)
                .map_err(|error| WasmError::invalid_argument(error.to_string()))
        }
        JsonValue::Object(object) => {
            if !object.contains_key("kind") {
                return Err(WasmError::invalid_argument(
                    "object output value must be a typed envelope with a `kind` field",
                ));
            }
            let dto: OutputValueDto = serde_json::from_value(value.clone()).map_err(|error| {
                WasmError::invalid_argument(format!("invalid typed output value: {error}"))
            })?;
            dto.to_output_value().map_err(|error| {
                WasmError::invalid_argument(format!("invalid typed output value: {error}"))
            })
        }
    }
}

/// Converts a JS host value into an [`InputValue`].
pub(crate) fn input_value_from_js(value: JsValue) -> Result<InputValue, WasmError> {
    let json = js_to_json(value)?;
    input_value_from_json(&json)
}

/// Parses a capability result from JS (canonical `CapabilityResultDto`).
pub(crate) fn capability_result_from_js(value: JsValue) -> Result<CapabilityResult, WasmError> {
    let json = js_to_json(value)?;
    capability_result_from_json(&json)
}

/// Parses a capability result from JSON.
pub(crate) fn capability_result_from_json(
    value: &JsonValue,
) -> Result<CapabilityResult, WasmError> {
    let dto: CapabilityResultDto = serde_json::from_value(value.clone()).map_err(|error| {
        WasmError::invalid_argument(format!("invalid capability result: {error}"))
    })?;
    dto.to_result()
        .map_err(|error| WasmError::invalid_argument(format!("invalid capability result: {error}")))
}

/// Parses a binding manifest from a JSON string or JS object.
///
/// JS object manifests may omit top-level schema headers and binding defaults
/// (shape, constraints, default, overwrite, description); canonical JSON
/// strings are always decoded strictly through `teburu-wire`.
pub(crate) fn manifest_from_js(value: JsValue) -> Result<BindingManifest, WasmError> {
    if let Some(text) = value.as_string() {
        let dto = BindingManifestDto::from_json_str(&text).map_err(map_manifest_wire_error)?;
        return dto.to_manifest().map_err(map_manifest_wire_error);
    }
    let json = js_to_json(value)?;
    let mut object = match json {
        JsonValue::Object(object) => object,
        other => match other.as_str() {
            Some(text) => {
                let dto =
                    BindingManifestDto::from_json_str(text).map_err(map_manifest_wire_error)?;
                return dto.to_manifest().map_err(map_manifest_wire_error);
            }
            None => {
                return Err(WasmError::invalid_argument(
                    "binding manifest must be a JSON string or object",
                ));
            }
        },
    };
    object
        .entry("schema".to_owned())
        .or_insert_with(|| json!("teburu.runtime.manifest.v1"));
    object
        .entry("schema_version".to_owned())
        .or_insert_with(|| json!(1));
    object
        .entry("version".to_owned())
        .or_insert_with(|| json!(1));
    if let Some(inputs) = object.get_mut("inputs").and_then(JsonValue::as_array_mut) {
        for input in inputs {
            normalize_binding(input, true);
        }
    }
    if let Some(outputs) = object.get_mut("outputs").and_then(JsonValue::as_array_mut) {
        for output in outputs {
            normalize_binding(output, false);
        }
    }
    let dto: BindingManifestDto =
        serde_json::from_value(JsonValue::Object(object)).map_err(|error| {
            WasmError::invalid_argument(format!("invalid binding manifest: {error}"))
        })?;
    dto.to_manifest().map_err(map_manifest_wire_error)
}

fn map_manifest_wire_error(error: teburu::teburu_wire::runtime::RuntimeWireError) -> WasmError {
    use teburu::teburu_wire::runtime::RuntimeWireError as E;
    match &error {
        E::Validation { diagnostics, .. } => {
            let encoded = serde_json::to_value(diagnostics_to_dtos(diagnostics))
                .unwrap_or_else(|_| json!([]));
            WasmError::new("teburu.runtime.invalid_manifest", error.to_string()).with_details(
                json!({
                    "kind": "runtime",
                    "variant": "invalid_manifest",
                    "diagnostics": encoded,
                }),
            )
        }
        _ => map_runtime_wire(error),
    }
}

fn normalize_binding(binding: &mut JsonValue, input: bool) {
    let Some(object) = binding.as_object_mut() else {
        return;
    };
    object
        .entry("shape".to_owned())
        .or_insert_with(|| json!({"kind": "scalar"}));
    object
        .entry("constraints".to_owned())
        .or_insert_with(|| json!({"min": null, "max": null, "min_length": null, "max_length": null, "allowed_values": []}));
    object
        .entry("description".to_owned())
        .or_insert_with(|| json!(""));
    if input {
        object
            .entry("default".to_owned())
            .or_insert(JsonValue::Null);
        object
            .entry("overwrite".to_owned())
            .or_insert_with(|| json!("reject_formulas"));
    }
    if let Some(target) = object.get_mut("target").and_then(JsonValue::as_object_mut) {
        if target.get("kind").and_then(JsonValue::as_str) == Some("defined_name") {
            target.entry("sheet".to_owned()).or_insert(JsonValue::Null);
        }
        if target.get("kind").and_then(JsonValue::as_str) == Some("table_region") {
            target
                .entry("region".to_owned())
                .or_insert_with(|| json!("data"));
        }
        match target.get("kind").and_then(JsonValue::as_str) {
            Some("workflow_argument" | "procedure_argument") => {
                target
                    .entry("position".to_owned())
                    .or_insert(JsonValue::Null);
            }
            Some("prompt_field") => {
                target.entry("title".to_owned()).or_insert(JsonValue::Null);
                target
                    .entry("message".to_owned())
                    .or_insert(JsonValue::Null);
            }
            Some("message_response") => {
                target.entry("title".to_owned()).or_insert(JsonValue::Null);
            }
            Some("host_input") => {
                target
                    .entry("capability".to_owned())
                    .or_insert(JsonValue::Null);
            }
            Some("file_input") => {
                target
                    .entry("media_types".to_owned())
                    .or_insert_with(|| json!([]));
                target
                    .entry("max_bytes".to_owned())
                    .or_insert(JsonValue::Null);
            }
            _ => {}
        }
    }
    if let Some(value_type) = object
        .get_mut("value_type")
        .and_then(JsonValue::as_object_mut)
        && value_type.get("kind").and_then(JsonValue::as_str) == Some("matrix")
    {
        value_type
            .entry("element".to_owned())
            .or_insert_with(|| json!({"kind": "any"}));
    }
}

/// Parses a message event from canonical `MessageEventDto` JSON or the
/// concise `{text, title?, severity?}` shape.
pub(crate) fn message_event_from_json(
    value: &JsonValue,
) -> Result<teburu::teburu_runtime::MessageEvent, WasmError> {
    let dto_value = match value {
        JsonValue::Object(object)
            if object.contains_key("text") && !object.contains_key("buttons") =>
        {
            let title = object.get("title").cloned().unwrap_or(JsonValue::Null);
            let severity = object
                .get("severity")
                .cloned()
                .unwrap_or_else(|| JsonValue::String("info".to_owned()));
            json!({
                "title": title,
                "text": object.get("text").cloned().unwrap_or(JsonValue::Null),
                "buttons": [],
                "icon": "none",
                "severity": severity,
                "render_hint": null,
            })
        }
        other => other.clone(),
    };
    let dto: teburu::teburu_wire::runtime::MessageEventDto = serde_json::from_value(dto_value)
        .map_err(|error| WasmError::invalid_argument(format!("invalid message event: {error}")))?;
    Ok(dto.to_event())
}

/// Converts a domain manifest to its canonical DTO.
pub(crate) fn manifest_dto(manifest: &BindingManifest) -> Result<BindingManifestDto, WasmError> {
    BindingManifestDto::from_manifest(manifest)
        .map_err(|error| WasmError::serialization(format!("encode manifest: {error}")))
}

/// Runtime constructor options.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct RuntimeOptionsInput {
    pub recalc_mode: Option<String>,
    pub validation_policy: Option<String>,
    pub max_messages: Option<usize>,
    pub max_workflow_iterations: Option<usize>,
    pub allow_direct_formula_overwrite: Option<bool>,
    pub lints: Option<String>,
    pub limits: Option<LimitsOptions>,
    pub prefilled_inputs: Option<BTreeMap<String, JsonValue>>,
    pub prefilled_capabilities: Option<BTreeMap<String, JsonValue>>,
}

/// Strips one property from a JS object options bag before JSON conversion
/// (used to separate sync callback functions from serializable options).
pub(crate) fn strip_property(
    value: Option<JsValue>,
    key: &str,
) -> Result<(Option<JsonValue>, Option<JsValue>), WasmError> {
    let Some(value) = value else {
        return Ok((None, None));
    };
    if value.is_undefined() || value.is_null() {
        return Ok((None, None));
    }
    if value.is_object() && !js_sys::Array::is_array(&value) {
        let extracted = js_sys::Reflect::get(&value, &JsValue::from_str(key))
            .map_err(|error| WasmError::invalid_argument(js_value_to_string(&error)))?;
        let copy = js_sys::Object::new();
        let keys = js_sys::Object::keys(&js_sys::Object::from(value.clone()));
        for index in 0..keys.length() {
            let key_value = keys.get(index);
            if key_value.as_string().as_deref() == Some(key) {
                continue;
            }
            let property = js_sys::Reflect::get(&value, &key_value)
                .map_err(|error| WasmError::invalid_argument(js_value_to_string(&error)))?;
            js_sys::Reflect::set(&copy, &key_value, &property)
                .map_err(|error| WasmError::invalid_argument(js_value_to_string(&error)))?;
        }
        let json = if js_sys::Object::keys(&copy).length() == 0 {
            None
        } else {
            Some(js_to_json(copy.into())?)
        };
        let extracted = if extracted.is_undefined() || extracted.is_null() {
            None
        } else {
            Some(extracted)
        };
        return Ok((json, extracted));
    }
    Ok((Some(js_to_json(value)?), None))
}

/// Builds runtime options plus a deterministic mock environment directly from
/// parsed JSON options (no redundant JSON->JS->JSON round-trip).
pub(crate) fn parse_runtime_options_and_environment(
    json: Option<JsonValue>,
) -> Result<(RuntimeOptions, teburu::teburu_calc::MockEnvironment), WasmError> {
    let environment = json
        .as_ref()
        .and_then(|value| value.as_object())
        .and_then(|object| object.get("environment"));
    let environment = mock_environment_from_json(environment)?;
    let input: RuntimeOptionsInput = match json {
        Some(value) => serde_json::from_value(value)
            .map_err(|error| WasmError::invalid_argument(format!("invalid options: {error}")))?,
        None => RuntimeOptionsInput::default(),
    };
    let mut options = RuntimeOptions::default();
    if let Some(mode) = input.recalc_mode.as_deref() {
        options.recalc_mode = match mode {
            "manual" => RecalcMode::Manual,
            "auto" => RecalcMode::Auto,
            other => {
                return Err(WasmError::invalid_argument(format!(
                    "unknown recalcMode {other:?}; expected \"manual\" or \"auto\""
                )));
            }
        };
    }
    if let Some(policy) = input.validation_policy.as_deref() {
        options.validation_policy = match policy {
            "strict" => ValidationPolicy::Strict,
            "lenient" => ValidationPolicy::Lenient,
            other => {
                return Err(WasmError::invalid_argument(format!(
                    "unknown validationPolicy {other:?}; expected \"strict\" or \"lenient\""
                )));
            }
        };
    }
    if let Some(max) = input.max_messages {
        options.max_messages = max;
    }
    if let Some(max) = input.max_workflow_iterations {
        options.max_workflow_iterations = max;
    }
    if let Some(allow) = input.allow_direct_formula_overwrite {
        options.allow_direct_formula_overwrite = allow;
    }
    if let Some(lints) = input.lints.as_deref() {
        options.lints = match lints {
            "recommended" | "default" => teburu::teburu_runtime::LintConfig::recommended(),
            "none" | "off" => teburu::teburu_runtime::LintConfig::none(),
            other => {
                return Err(WasmError::invalid_argument(format!(
                    "unknown lints preset {other:?}; expected \"recommended\" or \"none\""
                )));
            }
        };
    }
    if let Some(limits) = &input.limits {
        limits.apply(&mut options.limits);
    }
    options
        .limits
        .validate()
        .map_err(|error| WasmError::invalid_argument(format!("invalid limits: {error}")))?;
    if let Some(prefills) = input.prefilled_inputs {
        for (key, value) in prefills {
            options
                .prefilled_inputs
                .insert(key, input_value_from_json(&value)?);
        }
    }
    if let Some(prefills) = input.prefilled_capabilities {
        for (key, value) in prefills {
            options
                .prefilled_capabilities
                .insert(key, capability_result_from_json(&value)?);
        }
    }
    Ok((options, environment))
}

/// Parses validation options from an optional JS object.
pub(crate) fn parse_validation_options(
    options: Option<JsValue>,
) -> Result<ValidationOptions, WasmError> {
    #[derive(Debug, Default, Deserialize)]
    #[serde(rename_all = "camelCase", default)]
    struct ValidationOptionsInput {
        mode: Option<String>,
        policy: Option<String>,
        lints: Option<String>,
    }
    let input: ValidationOptionsInput = parse_options(options)?;
    let mut options = ValidationOptions::default();
    if let Some(mode) = input.mode.as_deref() {
        options.mode = match mode {
            "full" => ValidationMode::Full,
            "static" | "static_only" => ValidationMode::StaticOnly,
            other => {
                return Err(WasmError::invalid_argument(format!(
                    "unknown validation mode {other:?}; expected \"full\" or \"static\""
                )));
            }
        };
    }
    if let Some(policy) = input.policy.as_deref() {
        options.policy = match policy {
            "strict" => ValidationPolicy::Strict,
            "lenient" => ValidationPolicy::Lenient,
            other => {
                return Err(WasmError::invalid_argument(format!(
                    "unknown validation policy {other:?}; expected \"strict\" or \"lenient\""
                )));
            }
        };
    }
    if let Some(lints) = input.lints.as_deref() {
        options.lints = match lints {
            "recommended" | "default" => teburu::teburu_runtime::LintConfig::recommended(),
            "none" | "off" => teburu::teburu_runtime::LintConfig::none(),
            other => {
                return Err(WasmError::invalid_argument(format!(
                    "unknown lints preset {other:?}; expected \"recommended\" or \"none\""
                )));
            }
        };
    }
    Ok(options)
}

/// Converts an input request to JS JSON.
pub(crate) fn input_request_json(request: &InputRequest) -> Result<JsonValue, WasmError> {
    let dto = teburu::teburu_wire::runtime::InputRequestDto::from_request(request)
        .map_err(|error| WasmError::serialization(format!("encode input request: {error}")))?;
    serde_json::to_value(dto)
        .map_err(|error| WasmError::serialization(format!("serialize input request: {error}")))
}

/// Converts a message event to JS JSON.
pub(crate) fn message_event_json(
    event: &teburu::teburu_runtime::MessageEvent,
) -> Result<JsonValue, WasmError> {
    let dto = teburu::teburu_wire::runtime::MessageEventDto::from_event(event);
    serde_json::to_value(dto)
        .map_err(|error| WasmError::serialization(format!("serialize message event: {error}")))
}

/// Converts a capability request to JS JSON.
pub(crate) fn capability_request_json(
    request: &teburu::teburu_runtime::CapabilityRequest,
) -> Result<JsonValue, WasmError> {
    let dto = teburu::teburu_wire::runtime::CapabilityRequestDto::from_request(request)
        .map_err(|error| WasmError::serialization(format!("encode capability request: {error}")))?;
    serde_json::to_value(dto)
        .map_err(|error| WasmError::serialization(format!("serialize capability request: {error}")))
}

/// Converts a diagnostic slice to JS JSON values for runtime JSON envelopes.
pub(crate) fn diagnostics_json(diagnostics: &[Diagnostic]) -> Result<JsonValue, WasmError> {
    serde_json::to_value(diagnostics_to_dtos(diagnostics))
        .map_err(|error| WasmError::serialization(format!("serialize diagnostics: {error}")))
}

/// Parses a capability result pair (`{id, result}` or `[id, result]`).
pub(crate) fn parse_capability_result_pair(
    value: &JsonValue,
) -> Result<(String, CapabilityResult), WasmError> {
    let (id, result_value) = match value {
        JsonValue::Object(object) => {
            let id = object
                .get("id")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| {
                    WasmError::invalid_argument("capability result entry is missing string `id`")
                })?
                .to_owned();
            let result = object.get("result").ok_or_else(|| {
                WasmError::invalid_argument("capability result entry is missing `result`")
            })?;
            (id, result.clone())
        }
        JsonValue::Array(items) if items.len() == 2 => {
            let id = items[0]
                .as_str()
                .ok_or_else(|| WasmError::invalid_argument("capability result id must be string"))?
                .to_owned();
            (id, items[1].clone())
        }
        _ => {
            return Err(WasmError::invalid_argument(
                "capability result entry must be {id, result} or [id, result]",
            ));
        }
    };
    Ok((id, capability_result_from_json(&result_value)?))
}
