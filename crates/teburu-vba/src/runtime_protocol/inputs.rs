use super::{
    BTreeMap, BindingConstraints, BindingShape, BindingType, CapabilityKind, CapabilityResult,
    FormFieldSpec, FormFieldType, FormResponse, FormSpec, InputValue, InteractionReply,
    PendingInteraction, PendingInteractionKind, RuntimeFormFieldSpec, RuntimeFormSpec,
    RuntimeInputKind, RuntimeInputRequest, RuntimeInputResponse, RuntimeInputSpec,
    RuntimeMessageButton, RuntimeMessageEvent, RuntimeMessageIcon, VbaInputRequest, VbaMessage,
    VbaProtocolError,
};

pub(super) fn input_box_request(
    id: &str,
    request: &VbaInputRequest,
    origin: Option<String>,
) -> RuntimeInputRequest {
    let mut spec = if request.title.is_empty() {
        RuntimeInputSpec::prompt("inputbox", request.prompt.clone())
    } else {
        RuntimeInputSpec::prompt_titled("inputbox", request.title.clone(), request.prompt.clone())
    }
    .with_description("VBA InputBox prompt");
    if !request.default_value.is_empty() {
        spec = spec.with_default(InputValue::Text(request.default_value.clone()));
    }
    let mut runtime = RuntimeInputRequest::new(id, spec);
    runtime.origin = origin;
    runtime
}

fn msg_box_buttons(buttons: u32) -> Vec<(u32, RuntimeMessageButton)> {
    let layout = buttons & 0x0F;
    let entries: &[(u32, &str, &str)] = match layout {
        1 => &[(1, "ok", "OK"), (2, "cancel", "Cancel")],
        2 => &[
            (3, "abort", "Abort"),
            (4, "retry", "Retry"),
            (5, "ignore", "Ignore"),
        ],
        3 => &[(6, "yes", "Yes"), (7, "no", "No"), (2, "cancel", "Cancel")],
        4 => &[(6, "yes", "Yes"), (7, "no", "No")],
        5 => &[(4, "retry", "Retry"), (2, "cancel", "Cancel")],
        _ => &[(1, "ok", "OK")],
    };
    entries
        .iter()
        .map(|(number, id, label)| (*number, RuntimeMessageButton::new(*id, *label)))
        .collect()
}

fn msg_box_icon(kind: u32) -> (RuntimeMessageIcon, teburu_core::Severity) {
    match kind & 0xF0 {
        16 => (RuntimeMessageIcon::Error, teburu_core::Severity::Error),
        32 => (RuntimeMessageIcon::Question, teburu_core::Severity::Info),
        48 => (RuntimeMessageIcon::Warning, teburu_core::Severity::Warning),
        64 => (RuntimeMessageIcon::Information, teburu_core::Severity::Info),
        _ => (RuntimeMessageIcon::None, teburu_core::Severity::Info),
    }
}

fn msg_box_default_button(buttons: u32, mapped: &[(u32, RuntimeMessageButton)]) -> Option<String> {
    if mapped.is_empty() {
        return None;
    }
    let desired_index = match (buttons >> 8) & 0x0F {
        1 => 1,
        2 => 2,
        _ => 0,
    };
    Some(mapped.get(desired_index).unwrap_or(&mapped[0]).1.id.clone())
}

pub(super) fn msg_box_request(
    id: &str,
    message: &VbaMessage,
    origin: Option<String>,
) -> RuntimeInputRequest {
    let mapped = msg_box_buttons(message.buttons);
    let (icon, _severity) = msg_box_icon(message.kind);
    let buttons: Vec<RuntimeMessageButton> = mapped.iter().map(|(_, b)| b.clone()).collect();
    let default_button = msg_box_default_button(message.buttons, &mapped);
    let mut spec = RuntimeInputSpec::message_button("msgbox", message.prompt.clone(), buttons)
        .with_description("VBA MsgBox button choice");
    if let RuntimeInputKind::MessageButton {
        title,
        icon: icon_slot,
        default_button: default_slot,
        ..
    } = &mut spec.kind
    {
        if !message.title.is_empty() {
            *title = Some(message.title.clone());
        }
        *icon_slot = icon;
        *default_slot = default_button;
    }
    let mut runtime = RuntimeInputRequest::new(id, spec);
    runtime.origin = origin;
    runtime
}

fn msg_box_buttons_for_message(message: &VbaMessage) -> Vec<(u32, RuntimeMessageButton)> {
    msg_box_buttons(message.buttons)
}

/// Converts a VBA `MsgBox` message into a runtime [`RuntimeMessageEvent`] output.
#[must_use]
pub fn vba_message_to_event(message: &VbaMessage) -> RuntimeMessageEvent {
    let mapped = msg_box_buttons(message.buttons);
    let (icon, severity) = msg_box_icon(message.kind);
    let mut event = RuntimeMessageEvent::info(message.prompt.clone())
        .with_icon(icon)
        .with_buttons(mapped.into_iter().map(|(_, button)| button))
        .with_title(if message.title.is_empty() {
            String::new()
        } else {
            message.title.clone()
        })
        .with_render_hint("vba.msgbox");
    event.severity = severity;
    event
}

/// Converts a VBA execution event into a runtime message output when it is a
/// `MsgBox` event.
#[must_use]
pub fn execution_event_message(
    event: &crate::capability::ExecutionEvent,
) -> Option<RuntimeMessageEvent> {
    match event {
        crate::capability::ExecutionEvent::Message {
            prompt,
            buttons,
            kind,
            title,
            ..
        } => Some(vba_message_to_event(&VbaMessage {
            prompt: prompt.clone(),
            buttons: *buttons,
            title: title.clone(),
            kind: *kind,
        })),
        _ => None,
    }
}

pub(super) fn convert_form_field_type(field: &FormFieldSpec) -> BindingType {
    match field.value_type {
        FormFieldType::Integer => BindingType::Integer,
        FormFieldType::Number => BindingType::Number,
        FormFieldType::Bool => BindingType::Bool,
        FormFieldType::Text
        | FormFieldType::Date
        | FormFieldType::Choice
        | FormFieldType::MultilineText => BindingType::Text,
    }
}

fn field_default_input(field: &FormFieldSpec) -> Option<InputValue> {
    let text = field.default_value.as_deref()?;
    if text.is_empty() {
        return None;
    }
    match field.value_type {
        FormFieldType::Integer => text
            .trim()
            .parse::<i64>()
            .ok()
            .map(InputValue::Integer)
            .or_else(|| Some(InputValue::Text(text.to_string()))),
        FormFieldType::Number => text
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .map(InputValue::Number)
            .or_else(|| Some(InputValue::Text(text.to_string()))),
        FormFieldType::Bool => match text.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => Some(InputValue::Bool(true)),
            "false" | "0" | "no" => Some(InputValue::Bool(false)),
            _ => Some(InputValue::Text(text.to_string())),
        },
        FormFieldType::Text
        | FormFieldType::Date
        | FormFieldType::Choice
        | FormFieldType::MultilineText => Some(InputValue::Text(text.to_string())),
    }
}

/// Converts a VBA form specification into a runtime structured form spec.
#[must_use]
pub fn form_spec_to_runtime(spec: &FormSpec) -> RuntimeFormSpec {
    let fields = spec
        .fields
        .iter()
        .map(|field| {
            let mut constraints = BindingConstraints::default();
            if matches!(
                field.value_type,
                FormFieldType::Integer | FormFieldType::Number
            ) {
                constraints.min = field.validation.min;
                constraints.max = field.validation.max;
            } else {
                constraints.min_length = field.validation.min_length;
                constraints.max_length = field.validation.max_length;
            }
            constraints.allowed_values = field.validation.allowed_values.clone();
            let mut runtime_field = RuntimeFormFieldSpec::new(
                field.name.clone(),
                field.label.clone(),
                convert_form_field_type(field),
            )
            .with_shape(BindingShape::Scalar)
            .with_constraints(constraints)
            .with_description(field_description(field));
            if !field.required {
                runtime_field = runtime_field.optional();
            }
            if let Some(default) = field_default_input(field) {
                runtime_field = runtime_field.with_default(default);
            }
            if !field.options.is_empty() {
                runtime_field = runtime_field.with_options(field.options.clone());
            }
            if field.value_type == FormFieldType::MultilineText {
                runtime_field = runtime_field.multiline();
            }
            runtime_field
        })
        .collect();
    let mut runtime = RuntimeFormSpec::new(spec.title.clone())
        .with_description(spec.description.clone())
        .with_labels(spec.submit_label.clone(), spec.cancel_label.clone());
    runtime.fields = fields;
    runtime
}

pub(super) fn field_description(field: &FormFieldSpec) -> String {
    let mut parts = Vec::new();
    if !field.control_type.is_empty() {
        parts.push(format!("control={}", field.control_type));
    }
    if let Some(prefix) = &field.validation.required_prefix {
        parts.push(format!("required_prefix={prefix:?}"));
    }
    if !field.events.is_empty() {
        parts.push(format!("events={}", field.events.join(",")));
    }
    parts.join("; ")
}

pub(super) fn form_default_value(fields: &[FormFieldSpec]) -> Option<InputValue> {
    let mut map = BTreeMap::new();
    for field in fields {
        if let Some(value) = field_default_input(field) {
            map.insert(field.name.clone(), value);
        } else if field.required && field.default_value.as_deref().unwrap_or("").is_empty() {
            // A required field without a default cannot be represented as a
            // valid complete default form value.
            return None;
        }
    }
    Some(InputValue::Form(map))
}

/// Converts a runtime input response back into the VBA interaction reply for
/// `pending`.
///
/// # Errors
///
/// Returns [`VbaProtocolError`] when the value type does not match the pending
/// interaction kind.
pub fn input_response_to_reply(
    pending: &PendingInteraction,
    response: &RuntimeInputResponse,
) -> Result<InteractionReply, VbaProtocolError> {
    match &pending.kind {
        PendingInteractionKind::Input(request) => match &response.value {
            InputValue::Text(text) => Ok(InteractionReply::Input(text.clone())),
            InputValue::Integer(value) => Ok(InteractionReply::Input(value.to_string())),
            InputValue::Number(value) => Ok(InteractionReply::Input(format_number(*value))),
            other => Err(VbaProtocolError::new(
                "vba.protocol.input_type_mismatch",
                format!(
                    "InputBox '{}' requires a text response, found {}",
                    request.prompt,
                    other.kind_name()
                ),
            )),
        },
        PendingInteractionKind::Message(message) => {
            let mapped = msg_box_buttons_for_message(message);
            let button = match &response.value {
                InputValue::Text(id) => mapped
                    .iter()
                    .find(|(_, button)| button.id.eq_ignore_ascii_case(id))
                    .map(|(number, _)| *number)
                    .ok_or_else(|| {
                        VbaProtocolError::new(
                            "vba.protocol.invalid_button",
                            format!("unknown MsgBox button id {id:?}"),
                        )
                    })?,
                InputValue::Integer(index) => {
                    let index = usize::try_from(*index).map_err(|_| {
                        VbaProtocolError::new(
                            "vba.protocol.invalid_button",
                            "button index must be positive",
                        )
                    })?;
                    if index == 0 || index > mapped.len() {
                        return Err(VbaProtocolError::new(
                            "vba.protocol.invalid_button",
                            format!("button index {index} is outside 1..={}", mapped.len()),
                        ));
                    }
                    mapped[index - 1].0
                }
                other => {
                    return Err(VbaProtocolError::new(
                        "vba.protocol.input_type_mismatch",
                        format!(
                            "MsgBox requires a button id or index response, found {}",
                            other.kind_name()
                        ),
                    ));
                }
            };
            Ok(InteractionReply::Message(button))
        }
        PendingInteractionKind::Capability(request) => {
            if let CapabilityKind::FormShow { spec, .. } = &request.kind {
                let form = match &response.value {
                    InputValue::Form(fields) => form_response_from_input(fields, spec)?,
                    other => {
                        return Err(VbaProtocolError::new(
                            "vba.protocol.input_type_mismatch",
                            format!(
                                "UserForm requires a structured form response, found {}",
                                other.kind_name()
                            ),
                        ));
                    }
                };
                return Ok(InteractionReply::Capability(CapabilityResult::Form(form)));
            }
            Ok(InteractionReply::Capability(
                crate::capability::CapabilityResult::Denied {
                    code: "vba.protocol.input_mismatch".to_string(),
                    detail: "input response supplied for capability request".to_string(),
                },
            ))
        }
    }
}

fn format_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

fn input_value_to_form_string(value: &InputValue) -> Result<String, VbaProtocolError> {
    match value {
        InputValue::Empty => Ok(String::new()),
        InputValue::Text(text) => Ok(text.clone()),
        InputValue::Integer(number) => Ok(number.to_string()),
        InputValue::Number(number) if number.is_finite() => Ok(format_number(*number)),
        InputValue::Bool(flag) => Ok(if *flag { "True" } else { "False" }.to_string()),
        InputValue::Date(date) => Ok(format!(
            "{:04}-{:02}-{:02}",
            date.year(),
            date.month(),
            date.day()
        )),
        InputValue::DateTime(date, time) => Ok(format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            date.year(),
            date.month(),
            date.day(),
            time.hour(),
            time.minute(),
            time.second()
        )),
        InputValue::Error(error) => Ok(error.as_str().to_string()),
        other => Err(VbaProtocolError::new(
            "vba.protocol.input_type_mismatch",
            format!("form field cannot be encoded from {}", other.kind_name()),
        )),
    }
}

fn form_response_from_input(
    fields: &BTreeMap<String, InputValue>,
    spec: &FormSpec,
) -> Result<FormResponse, VbaProtocolError> {
    let mut values = BTreeMap::new();
    for field in &spec.fields {
        if let Some(value) = fields.get(&field.name) {
            values.insert(field.name.clone(), input_value_to_form_string(value)?);
        } else if let Some(found) = fields
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(&field.name))
        {
            values.insert(field.name.clone(), input_value_to_form_string(found.1)?);
        }
    }
    for name in fields.keys() {
        if !spec
            .fields
            .iter()
            .any(|field| field.name.eq_ignore_ascii_case(name))
        {
            return Err(VbaProtocolError::new(
                "vba.protocol.invalid_form_response",
                format!("unknown form field {name:?}"),
            ));
        }
    }
    Ok(FormResponse {
        values,
        cancelled: false,
    })
}
