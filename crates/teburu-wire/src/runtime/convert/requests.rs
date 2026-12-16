use super::{
    DateSystem, FormFieldSpec, FormFieldSpecDto, FormSpec, FormSpecDto, InputKind, InputKindDto,
    InputRequest, InputRequestDto, InputResponse, InputResponseDto, InputSpec, InputSpecDto,
    MessageButton, MessageButtonDto, MessageEvent, MessageEventDto, MessageIcon, MessageIconDto,
    RequestId, RuntimeWireError, RuntimeWireLimits, Severity, SeverityDto, binding_shape_from_dto,
    binding_shape_to_dto, binding_type_from_dto, binding_type_to_dto, constraints_from_dto,
    constraints_to_dto, conversion_error, input_value_from_dto, input_value_to_dto,
};

fn message_button_to_dto(button: &MessageButton) -> MessageButtonDto {
    MessageButtonDto {
        id: button.id.clone(),
        label: button.label.clone(),
    }
}

fn message_button_from_dto(dto: &MessageButtonDto) -> MessageButton {
    MessageButton::new(dto.id.clone(), dto.label.clone())
}

fn message_icon_to_dto(icon: MessageIcon) -> MessageIconDto {
    match icon {
        MessageIcon::None => MessageIconDto::None,
        MessageIcon::Information => MessageIconDto::Information,
        MessageIcon::Warning => MessageIconDto::Warning,
        MessageIcon::Error => MessageIconDto::Error,
        MessageIcon::Question => MessageIconDto::Question,
    }
}

fn message_icon_from_dto(icon: MessageIconDto) -> MessageIcon {
    match icon {
        MessageIconDto::None => MessageIcon::None,
        MessageIconDto::Information => MessageIcon::Information,
        MessageIconDto::Warning => MessageIcon::Warning,
        MessageIconDto::Error => MessageIcon::Error,
        MessageIconDto::Question => MessageIcon::Question,
    }
}

fn severity_to_dto(severity: Severity) -> SeverityDto {
    match severity {
        Severity::Error => SeverityDto::Error,
        Severity::Warning => SeverityDto::Warning,
        Severity::Info => SeverityDto::Info,
    }
}

fn severity_from_dto(severity: SeverityDto) -> Severity {
    match severity {
        SeverityDto::Error => Severity::Error,
        SeverityDto::Warning => Severity::Warning,
        SeverityDto::Info => Severity::Info,
    }
}

/// Converts a message event to its wire DTO.
pub(crate) fn message_event_to_dto(message: &MessageEvent) -> MessageEventDto {
    MessageEventDto {
        title: message.title.clone(),
        text: message.text.clone(),
        buttons: message.buttons.iter().map(message_button_to_dto).collect(),
        icon: message_icon_to_dto(message.icon),
        severity: severity_to_dto(message.severity),
        render_hint: message.render_hint.clone(),
    }
}

/// Converts a message event DTO to the domain type.
pub(crate) fn message_event_from_dto(dto: &MessageEventDto) -> MessageEvent {
    let mut message = match dto.severity {
        SeverityDto::Error => MessageEvent::error(dto.text.clone()),
        SeverityDto::Warning => MessageEvent::warning(dto.text.clone()),
        SeverityDto::Info => MessageEvent::info(dto.text.clone()),
    };
    message.title = dto.title.clone();
    message.buttons = dto.buttons.iter().map(message_button_from_dto).collect();
    message.icon = message_icon_from_dto(dto.icon);
    message.severity = severity_from_dto(dto.severity);
    message.render_hint = dto.render_hint.clone();
    message
}

fn form_field_spec_to_dto(field: &FormFieldSpec) -> Result<FormFieldSpecDto, RuntimeWireError> {
    Ok(FormFieldSpecDto {
        name: field.name.clone(),
        label: field.label.clone(),
        value_type: binding_type_to_dto(&field.value_type),
        shape: binding_shape_to_dto(field.shape),
        constraints: constraints_to_dto(&field.constraints)?,
        required: field.required,
        default: field.default.as_ref().map(input_value_to_dto).transpose()?,
        options: field.options.clone(),
        multiline: field.multiline,
        description: field.description.clone(),
    })
}

fn form_field_spec_from_dto(
    dto: &FormFieldSpecDto,
    limits: &RuntimeWireLimits,
) -> Result<FormFieldSpec, RuntimeWireError> {
    Ok(FormFieldSpec {
        name: dto.name.clone(),
        label: dto.label.clone(),
        value_type: binding_type_from_dto(&dto.value_type),
        shape: binding_shape_from_dto(&dto.shape),
        constraints: constraints_from_dto(&dto.constraints)?,
        required: dto.required,
        default: dto
            .default
            .as_ref()
            .map(|value| input_value_from_dto(value, limits))
            .transpose()?,
        options: dto.options.clone(),
        multiline: dto.multiline,
        description: dto.description.clone(),
    })
}

/// Converts a form spec to its wire DTO.
pub(crate) fn form_spec_to_dto(form: &FormSpec) -> Result<FormSpecDto, RuntimeWireError> {
    form.validate_definition(DateSystem::Date1900)
        .map_err(|error| conversion_error("form spec", &error))?;
    Ok(FormSpecDto {
        title: form.title.clone(),
        description: form.description.clone(),
        fields: form
            .fields
            .iter()
            .map(form_field_spec_to_dto)
            .collect::<Result<Vec<_>, _>>()?,
        submit_label: form.submit_label.clone(),
        cancel_label: form.cancel_label.clone(),
    })
}

/// Converts a form spec DTO to the domain type.
pub(crate) fn form_spec_from_dto(
    dto: &FormSpecDto,
    limits: &RuntimeWireLimits,
) -> Result<FormSpec, RuntimeWireError> {
    let form = FormSpec {
        title: dto.title.clone(),
        description: dto.description.clone(),
        fields: dto
            .fields
            .iter()
            .map(|field| form_field_spec_from_dto(field, limits))
            .collect::<Result<Vec<_>, _>>()?,
        submit_label: dto.submit_label.clone(),
        cancel_label: dto.cancel_label.clone(),
    };
    form.validate_definition(DateSystem::Date1900)
        .map_err(|error| conversion_error("form spec", &error))?;
    Ok(form)
}

fn input_kind_to_dto(kind: &InputKind) -> Result<InputKindDto, RuntimeWireError> {
    match kind {
        InputKind::TypedValue => Ok(InputKindDto::TypedValue),
        InputKind::Prompt { title, message } => Ok(InputKindDto::Prompt {
            title: title.clone(),
            message: message.clone(),
        }),
        InputKind::MessageButton {
            message,
            title,
            buttons,
            icon,
            default_button,
        } => Ok(InputKindDto::MessageButton {
            message: message.clone(),
            title: title.clone(),
            buttons: buttons.iter().map(message_button_to_dto).collect(),
            icon: message_icon_to_dto(*icon),
            default_button: default_button.clone(),
        }),
        InputKind::Form { form } => Ok(InputKindDto::Form {
            form: form_spec_to_dto(form)?,
        }),
        InputKind::FormField { field } => Ok(InputKindDto::FormField {
            field: form_field_spec_to_dto(field)?,
        }),
        InputKind::FileBlob {
            media_types,
            max_bytes,
        } => Ok(InputKindDto::FileBlob {
            media_types: media_types.clone(),
            max_bytes: *max_bytes,
        }),
    }
}

fn input_kind_from_dto(
    dto: &InputKindDto,
    limits: &RuntimeWireLimits,
) -> Result<InputKind, RuntimeWireError> {
    match dto {
        InputKindDto::TypedValue => Ok(InputKind::TypedValue),
        InputKindDto::Prompt { title, message } => Ok(InputKind::Prompt {
            title: title.clone(),
            message: message.clone(),
        }),
        InputKindDto::MessageButton {
            message,
            title,
            buttons,
            icon,
            default_button,
        } => Ok(InputKind::MessageButton {
            message: message.clone(),
            title: title.clone(),
            buttons: buttons.iter().map(message_button_from_dto).collect(),
            icon: message_icon_from_dto(*icon),
            default_button: default_button.clone(),
        }),
        InputKindDto::Form { form } => Ok(InputKind::Form {
            form: form_spec_from_dto(form, limits)?,
        }),
        InputKindDto::FormField { field } => Ok(InputKind::FormField {
            field: form_field_spec_from_dto(field, limits)?,
        }),
        InputKindDto::FileBlob {
            media_types,
            max_bytes,
        } => Ok(InputKind::FileBlob {
            media_types: media_types.clone(),
            max_bytes: *max_bytes,
        }),
    }
}

/// Converts an input spec to its wire DTO.
pub(crate) fn input_spec_to_dto(spec: &InputSpec) -> Result<InputSpecDto, RuntimeWireError> {
    spec.validate_definition(DateSystem::Date1900)
        .map_err(|error| conversion_error("input spec", &error))?;
    Ok(InputSpecDto {
        name: spec.name.clone(),
        kind: input_kind_to_dto(&spec.kind)?,
        value_type: binding_type_to_dto(&spec.value_type),
        shape: binding_shape_to_dto(spec.shape),
        constraints: constraints_to_dto(&spec.constraints)?,
        default: spec.default.as_ref().map(input_value_to_dto).transpose()?,
        required: spec.required,
        description: spec.description.clone(),
    })
}

/// Converts an input spec DTO to the domain type.
pub(crate) fn input_spec_from_dto(
    dto: &InputSpecDto,
    limits: &RuntimeWireLimits,
) -> Result<InputSpec, RuntimeWireError> {
    let spec = InputSpec {
        name: dto.name.clone(),
        kind: input_kind_from_dto(&dto.kind, limits)?,
        value_type: binding_type_from_dto(&dto.value_type),
        shape: binding_shape_from_dto(&dto.shape),
        constraints: constraints_from_dto(&dto.constraints)?,
        default: dto
            .default
            .as_ref()
            .map(|value| input_value_from_dto(value, limits))
            .transpose()?,
        required: dto.required,
        description: dto.description.clone(),
    };
    spec.validate_definition(DateSystem::Date1900)
        .map_err(|error| conversion_error("input spec", &error))?;
    Ok(spec)
}

/// Converts an input request to its wire DTO.
pub(crate) fn input_request_to_dto(
    request: &InputRequest,
) -> Result<InputRequestDto, RuntimeWireError> {
    if request.id.as_str().trim().is_empty() {
        return Err(RuntimeWireError::invalid(
            "input request",
            "request id cannot be empty",
        ));
    }
    Ok(InputRequestDto {
        id: request.id.as_str().to_owned(),
        spec: input_spec_to_dto(&request.spec)?,
        origin: request.origin.clone(),
    })
}

/// Converts an input request DTO to the domain type.
pub(crate) fn input_request_from_dto(
    dto: &InputRequestDto,
    limits: &RuntimeWireLimits,
) -> Result<InputRequest, RuntimeWireError> {
    if dto.id.trim().is_empty() {
        return Err(RuntimeWireError::invalid(
            "input request",
            "request id cannot be empty",
        ));
    }
    Ok(InputRequest {
        id: RequestId::new(dto.id.clone()),
        spec: input_spec_from_dto(&dto.spec, limits)?,
        origin: dto.origin.clone(),
    })
}

/// Converts an input response to its wire DTO.
pub(crate) fn input_response_to_dto(
    response: &InputResponse,
) -> Result<InputResponseDto, RuntimeWireError> {
    if response.id.as_str().trim().is_empty() {
        return Err(RuntimeWireError::invalid(
            "input response",
            "request id cannot be empty",
        ));
    }
    Ok(InputResponseDto {
        id: response.id.as_str().to_owned(),
        value: input_value_to_dto(&response.value)?,
    })
}

/// Converts an input response DTO to the domain type.
pub(crate) fn input_response_from_dto(
    dto: &InputResponseDto,
    limits: &RuntimeWireLimits,
) -> Result<InputResponse, RuntimeWireError> {
    if dto.id.trim().is_empty() {
        return Err(RuntimeWireError::invalid(
            "input response",
            "request id cannot be empty",
        ));
    }
    Ok(InputResponse {
        id: RequestId::new(dto.id.clone()),
        value: input_value_from_dto(&dto.value, limits)?,
    })
}
