use super::{
    CallArg, ObjectError, ObjectModelState, Value, arg_string, error_number, method_unsupported,
    value_to_string, value_truthy,
};

pub(super) fn get_form_member(
    state: &mut ObjectModelState,
    form: &str,
    name: &str,
    lower: &str,
) -> Result<Value, ObjectError> {
    let definition = state.form(form).cloned().ok_or_else(|| ObjectError::Vba {
        number: 9,
        description: format!("form '{form}' not found"),
    })?;
    match lower {
        "name" => Ok(Value::String(definition.name.clone())),
        "caption" => Ok(Value::String(definition.spec.title.clone())),
        "visible" => Ok(Value::Bool(
            state.form_state(form).is_some_and(|state| state.visible),
        )),
        _ => {
            // Control value access: `Form.ControlName` or `Form.ControlName.Value`.
            if let Some(field) = definition.spec.field(name) {
                let value = state
                    .form_state(form)
                    .and_then(|state| state.values.get(&field.name).cloned())
                    .or_else(|| field.default_value.clone())
                    .unwrap_or_default();
                return Ok(Value::String(value));
            }
            if let Some(control) = definition
                .controls
                .iter()
                .find(|candidate| candidate.name.eq_ignore_ascii_case(name))
            {
                let value = control
                    .properties
                    .get("text")
                    .or_else(|| control.properties.get("caption"))
                    .cloned()
                    .unwrap_or_default();
                return Ok(Value::String(value));
            }
            Err(ObjectError::Vba {
                number: 9,
                description: format!("form '{form}' has no member '{name}'"),
            })
        }
    }
}

pub(super) fn set_form_member(
    state: &mut ObjectModelState,
    form: &str,
    name: &str,
    value: &Value,
) -> Result<(), ObjectError> {
    let definition = state.form(form).cloned().ok_or_else(|| ObjectError::Vba {
        number: 9,
        description: format!("form '{form}' not found"),
    })?;
    let lower = name.to_ascii_lowercase();
    if lower == "visible" {
        let flag = value_truthy(value)?;
        state.form_state_mut(form).visible = flag;
        return Ok(());
    }
    if lower == "caption" {
        let _ = value;
        return Err(ObjectError::unsupported(
            "Form.caption",
            "form caption is read-only after the designer is parsed",
        ));
    }
    if let Some(field) = definition.spec.field(name) {
        let text = value_to_string(value)?;
        state
            .form_state_mut(form)
            .values
            .insert(field.name.clone(), text);
        return Ok(());
    }
    if definition
        .controls
        .iter()
        .any(|control| control.name.eq_ignore_ascii_case(name))
    {
        let text = value_to_string(value)?;
        state
            .form_state_mut(form)
            .values
            .insert(name.to_string(), text);
        return Ok(());
    }
    Err(ObjectError::Vba {
        number: 9,
        description: format!("form '{form}' has no control '{name}'"),
    })
}

pub(super) fn call_form_method(
    state: &mut ObjectModelState,
    form: &str,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let method = name.unwrap_or("show");
    match method.to_ascii_lowercase().as_str() {
        "show" => Err(ObjectError::Unsupported {
            code: "vba.object.form_show_requires_interpreter",
            feature: format!("{form}.Show"),
            detail: "form Show must be dispatched through the capability bridge".to_string(),
        }),
        "hide" => {
            state.form_state_mut(form).visible = false;
            Ok(Value::Empty)
        }
        "controls" => {
            let definition = state.form(form).cloned().ok_or_else(|| ObjectError::Vba {
                number: 9,
                description: format!("form '{form}' not found"),
            })?;
            if args.is_empty() {
                return Err(ObjectError::Vba {
                    number: error_number::WRONG_ARGUMENT_COUNT,
                    description: "Controls requires a control name".to_string(),
                });
            }
            let name = arg_string(args, "Controls", &["Name"], 0)?;
            let _ = definition;
            let value = state
                .form_state(form)
                .and_then(|state| {
                    state
                        .values
                        .iter()
                        .find(|(key, _)| key.eq_ignore_ascii_case(&name))
                        .map(|(_, value)| value.clone())
                })
                .unwrap_or_default();
            Ok(Value::String(value))
        }
        other => Err(method_unsupported("Form", other)),
    }
}
