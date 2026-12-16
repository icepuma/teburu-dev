use super::{
    RuntimeWireError, RuntimeWireLimits, VbaFormFieldSpec, VbaFormFieldSpecDto, VbaFormFieldType,
    VbaFormFieldTypeDto, VbaFormFieldValidationDto, VbaFormResponse, VbaFormResponseDto,
    VbaFormSpec, VbaFormSpecDto, VbaInputRequestDto, VbaInteractionReply, VbaInteractionReplyDto,
    VbaMessageDto, VbaPendingInteractionDto, VbaPendingInteractionKindDto, VbaPendingRequestDto,
    VbaRequestKindDto, capability_request_from_dto_with_limits, capability_request_to_dto,
    capability_result_from_dto_with_limits, capability_result_to_dto, finite, invalid, u64from,
    usizefrom,
};

fn form_field_type_to_dto(kind: VbaFormFieldType) -> VbaFormFieldTypeDto {
    match kind {
        VbaFormFieldType::Text => VbaFormFieldTypeDto::Text,
        VbaFormFieldType::Integer => VbaFormFieldTypeDto::Integer,
        VbaFormFieldType::Number => VbaFormFieldTypeDto::Number,
        VbaFormFieldType::Bool => VbaFormFieldTypeDto::Bool,
        VbaFormFieldType::Date => VbaFormFieldTypeDto::Date,
        VbaFormFieldType::Choice => VbaFormFieldTypeDto::Choice,
        VbaFormFieldType::MultilineText => VbaFormFieldTypeDto::MultilineText,
    }
}

fn form_field_type_from_dto(kind: VbaFormFieldTypeDto) -> VbaFormFieldType {
    match kind {
        VbaFormFieldTypeDto::Text => VbaFormFieldType::Text,
        VbaFormFieldTypeDto::Integer => VbaFormFieldType::Integer,
        VbaFormFieldTypeDto::Number => VbaFormFieldType::Number,
        VbaFormFieldTypeDto::Bool => VbaFormFieldType::Bool,
        VbaFormFieldTypeDto::Date => VbaFormFieldType::Date,
        VbaFormFieldTypeDto::Choice => VbaFormFieldType::Choice,
        VbaFormFieldTypeDto::MultilineText => VbaFormFieldType::MultilineText,
    }
}

fn form_field_to_dto(field: &VbaFormFieldSpec) -> Result<VbaFormFieldSpecDto, RuntimeWireError> {
    Ok(VbaFormFieldSpecDto {
        name: field.name.clone(),
        label: field.label.clone(),
        value_type: form_field_type_to_dto(field.value_type),
        default_value: field.default_value.clone(),
        required: field.required,
        validation: VbaFormFieldValidationDto {
            min: field
                .validation
                .min
                .map(|v| finite("vba form field.min", v))
                .transpose()?,
            max: field
                .validation
                .max
                .map(|v| finite("vba form field.max", v))
                .transpose()?,
            min_length: field.validation.min_length.map(u64from).transpose()?,
            max_length: field.validation.max_length.map(u64from).transpose()?,
            allowed_values: field.validation.allowed_values.clone(),
            required_prefix: field.validation.required_prefix.clone(),
        },
        options: field.options.clone(),
        events: field.events.clone(),
        control_type: field.control_type.clone(),
    })
}

fn form_field_from_dto(dto: &VbaFormFieldSpecDto) -> Result<VbaFormFieldSpec, RuntimeWireError> {
    if dto.name.is_empty() {
        return Err(invalid("vba form field", "field name cannot be empty"));
    }
    Ok(VbaFormFieldSpec {
        name: dto.name.clone(),
        label: dto.label.clone(),
        value_type: form_field_type_from_dto(dto.value_type),
        default_value: dto.default_value.clone(),
        required: dto.required,
        validation: teburu_vba::FormFieldValidation {
            min: dto
                .validation
                .min
                .map(|v| finite("vba form field.min", v))
                .transpose()?,
            max: dto
                .validation
                .max
                .map(|v| finite("vba form field.max", v))
                .transpose()?,
            min_length: dto
                .validation
                .min_length
                .map(|v| usizefrom("vba form field.min_length", v))
                .transpose()?,
            max_length: dto
                .validation
                .max_length
                .map(|v| usizefrom("vba form field.max_length", v))
                .transpose()?,
            allowed_values: dto.validation.allowed_values.clone(),
            required_prefix: dto.validation.required_prefix.clone(),
        },
        options: dto.options.clone(),
        events: dto.events.clone(),
        control_type: dto.control_type.clone(),
    })
}

/// Converts a VBA form spec to wire form.
pub fn form_spec_to_dto(spec: &VbaFormSpec) -> Result<VbaFormSpecDto, RuntimeWireError> {
    let mut names = std::collections::BTreeSet::new();
    for field in &spec.fields {
        if !names.insert(field.name.to_ascii_lowercase()) {
            return Err(invalid(
                "vba form spec",
                format!("duplicate form field name {:?}", field.name),
            ));
        }
    }
    Ok(VbaFormSpecDto {
        name: spec.name.clone(),
        title: spec.title.clone(),
        description: spec.description.clone(),
        fields: spec
            .fields
            .iter()
            .map(form_field_to_dto)
            .collect::<Result<Vec<_>, _>>()?,
        submit_label: spec.submit_label.clone(),
        cancel_label: spec.cancel_label.clone(),
        max_response_bytes: spec.max_response_bytes,
    })
}

/// Converts a wire VBA form spec to the domain type.
pub fn form_spec_from_dto(dto: &VbaFormSpecDto) -> Result<VbaFormSpec, RuntimeWireError> {
    let mut names = std::collections::BTreeSet::new();
    let mut fields = Vec::with_capacity(dto.fields.len());
    for field in &dto.fields {
        if !names.insert(field.name.to_ascii_lowercase()) {
            return Err(invalid(
                "vba form spec",
                format!("duplicate form field name {:?}", field.name),
            ));
        }
        fields.push(form_field_from_dto(field)?);
    }
    Ok(VbaFormSpec {
        name: dto.name.clone(),
        title: dto.title.clone(),
        description: dto.description.clone(),
        fields,
        submit_label: dto.submit_label.clone(),
        cancel_label: dto.cancel_label.clone(),
        max_response_bytes: dto.max_response_bytes,
    })
}

pub(super) fn form_response_to_dto(response: &VbaFormResponse) -> VbaFormResponseDto {
    VbaFormResponseDto {
        values: response.values.clone(),
        cancelled: response.cancelled,
    }
}

pub(super) fn form_response_from_dto(dto: &VbaFormResponseDto) -> VbaFormResponse {
    VbaFormResponse {
        values: dto.values.clone(),
        cancelled: dto.cancelled,
    }
}

/// Converts a pending interaction to wire DTO.
pub fn pending_interaction_to_dto(
    pending: &teburu_vba::PendingInteraction,
) -> Result<VbaPendingInteractionDto, RuntimeWireError> {
    let kind = match &pending.kind {
        teburu_vba::PendingInteractionKind::Input(request) => VbaPendingInteractionKindDto::Input {
            request: VbaInputRequestDto {
                prompt: request.prompt.clone(),
                title: request.title.clone(),
                default_value: request.default_value.clone(),
                kind: request.kind,
            },
        },
        teburu_vba::PendingInteractionKind::Message(message) => {
            VbaPendingInteractionKindDto::Message {
                message: VbaMessageDto {
                    prompt: message.prompt.clone(),
                    buttons: message.buttons,
                    kind: message.kind,
                    title: message.title.clone(),
                },
            }
        }
        teburu_vba::PendingInteractionKind::Capability(request) => {
            VbaPendingInteractionKindDto::Capability {
                request: capability_request_to_dto(request)?,
            }
        }
    };
    Ok(VbaPendingInteractionDto {
        id: pending.id.clone(),
        kind,
        summary: VbaPendingRequestDto {
            id: pending.summary.id.clone(),
            kind: match pending.summary.kind {
                teburu_vba::RequestKind::Input => VbaRequestKindDto::Input,
                teburu_vba::RequestKind::Message => VbaRequestKindDto::Message,
                teburu_vba::RequestKind::Capability => VbaRequestKindDto::Capability,
            },
            prompt: pending.summary.prompt.clone(),
            details: pending.summary.details.clone(),
        },
    })
}

/// Converts a wire pending interaction to the domain type.
pub fn pending_interaction_from_dto(
    dto: &VbaPendingInteractionDto,
) -> Result<teburu_vba::PendingInteraction, RuntimeWireError> {
    pending_interaction_from_dto_with_limits(dto, &RuntimeWireLimits::DEFAULT)
}

/// Converts a wire pending interaction with explicit decode limits.
///
/// # Errors
///
/// Returns a wire error for invalid request data or exceeded limits.
pub fn pending_interaction_from_dto_with_limits(
    dto: &VbaPendingInteractionDto,
    limits: &RuntimeWireLimits,
) -> Result<teburu_vba::PendingInteraction, RuntimeWireError> {
    if dto.id.is_empty() {
        return Err(invalid("vba pending interaction", "id cannot be empty"));
    }
    if dto.summary.id != dto.id {
        return Err(invalid(
            "vba pending interaction",
            "summary id does not match interaction id",
        ));
    }
    let kind = match &dto.kind {
        VbaPendingInteractionKindDto::Input { request } => {
            if request.prompt.is_empty() {
                return Err(invalid("vba input request", "prompt cannot be empty"));
            }
            teburu_vba::PendingInteractionKind::Input(teburu_vba::VbaInputRequest {
                prompt: request.prompt.clone(),
                title: request.title.clone(),
                default_value: request.default_value.clone(),
                kind: request.kind,
            })
        }
        VbaPendingInteractionKindDto::Message { message } => {
            if message.prompt.is_empty() {
                return Err(invalid("vba message", "prompt cannot be empty"));
            }
            teburu_vba::PendingInteractionKind::Message(teburu_vba::VbaMessage {
                prompt: message.prompt.clone(),
                buttons: message.buttons,
                title: message.title.clone(),
                kind: message.kind,
            })
        }
        VbaPendingInteractionKindDto::Capability { request } => {
            teburu_vba::PendingInteractionKind::Capability(capability_request_from_dto_with_limits(
                request, limits,
            )?)
        }
    };
    let summary = teburu_vba::PendingRequest::new(
        dto.summary.id.clone(),
        match dto.summary.kind {
            VbaRequestKindDto::Input => teburu_vba::RequestKind::Input,
            VbaRequestKindDto::Message => teburu_vba::RequestKind::Message,
            VbaRequestKindDto::Capability => teburu_vba::RequestKind::Capability,
        },
        dto.summary.prompt.clone(),
        dto.summary.details.clone(),
    );
    Ok(teburu_vba::PendingInteraction {
        id: dto.id.clone(),
        kind,
        summary,
    })
}

/// Converts a VBA interaction reply to wire DTO.
pub fn interaction_reply_to_dto(
    reply: &VbaInteractionReply,
) -> Result<VbaInteractionReplyDto, RuntimeWireError> {
    Ok(match reply {
        VbaInteractionReply::Input(value) => VbaInteractionReplyDto::Input {
            value: value.clone(),
        },
        VbaInteractionReply::Message(button) => VbaInteractionReplyDto::Message { button: *button },
        VbaInteractionReply::Capability(result) => VbaInteractionReplyDto::Capability {
            result: capability_result_to_dto(result)?,
        },
        VbaInteractionReply::Cancelled => VbaInteractionReplyDto::Cancelled,
        VbaInteractionReply::Denied { code, detail } => VbaInteractionReplyDto::Denied {
            code: code.clone(),
            detail: detail.clone(),
        },
        VbaInteractionReply::Timeout { detail } => VbaInteractionReplyDto::Timeout {
            detail: detail.clone(),
        },
    })
}

/// Converts a wire interaction reply to the domain type.
pub fn interaction_reply_from_dto(
    dto: &VbaInteractionReplyDto,
) -> Result<VbaInteractionReply, RuntimeWireError> {
    interaction_reply_from_dto_with_limits(dto, &RuntimeWireLimits::DEFAULT)
}

/// Converts a wire interaction reply using explicit decode limits.
///
/// # Errors
///
/// Returns a wire error for invalid reply/capability data or exceeded limits.
pub fn interaction_reply_from_dto_with_limits(
    dto: &VbaInteractionReplyDto,
    limits: &RuntimeWireLimits,
) -> Result<VbaInteractionReply, RuntimeWireError> {
    Ok(match dto {
        VbaInteractionReplyDto::Input { value } => VbaInteractionReply::Input(value.clone()),
        VbaInteractionReplyDto::Message { button } => VbaInteractionReply::Message(*button),
        VbaInteractionReplyDto::Capability { result } => {
            VbaInteractionReply::Capability(capability_result_from_dto_with_limits(result, limits)?)
        }
        VbaInteractionReplyDto::Cancelled => VbaInteractionReply::Cancelled,
        VbaInteractionReplyDto::Denied { code, detail } => VbaInteractionReply::Denied {
            code: code.clone(),
            detail: detail.clone(),
        },
        VbaInteractionReplyDto::Timeout { detail } => VbaInteractionReply::Timeout {
            detail: detail.clone(),
        },
    })
}
