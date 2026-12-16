use super::{
    JsCast, JsValue, JsonValue, SessionError, SessionState, VbaCallbackState, WasmError,
    js_to_json, js_value_to_string, json,
};

pub(super) fn extract_callback_options(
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

pub(super) fn map_session_error(error: &SessionError) -> WasmError {
    WasmError::new(error.code(), error.to_string()).with_details(json!({
        "kind": "vba_session",
        "debug": format!("{error:?}"),
    }))
}

pub(super) fn vba_state_name(state: SessionState) -> &'static str {
    match state {
        SessionState::Ready => "ready",
        SessionState::InputRequired => "input_required",
        SessionState::Completed => "completed",
        SessionState::Failed => "failed",
        SessionState::Cancelled => "cancelled",
    }
}
