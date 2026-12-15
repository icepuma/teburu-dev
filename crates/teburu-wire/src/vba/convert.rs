//! Explicit validated conversions between VBA domain types and wire DTOs.

use std::collections::BTreeMap;

use teburu_core::address::RangeRef;
use teburu_core::diagnostic::Diagnostic;
use teburu_vba::{
    ArrayDim, CapabilityKind as VbaCapabilityKind, CapabilityPolicy as VbaCapabilityPolicy,
    CapabilityRequest as VbaCapabilityRequest, CapabilityResult as VbaCapabilityResult,
    ClipboardData, ClipboardOperation as VbaClipboardOperation, DeferAllHost,
    EventLimits as VbaEventLimits, ExecutionEvent as VbaExecutionEvent,
    ExecutionLimits as VbaExecutionLimits, ExecutionReport as VbaExecutionReport,
    FileEffect as VbaFileEffect, FileEffectKind as VbaFileEffectKind,
    FilePickerMode as VbaFilePickerMode, FilePickerRequest as VbaFilePickerRequest,
    FormFieldSpec as VbaFormFieldSpec, FormFieldType as VbaFormFieldType,
    FormResponse as VbaFormResponse, FormSpec as VbaFormSpec,
    HostControlOperation as VbaHostControlOperation, HostObjectRequest as VbaHostObjectRequest,
    HttpRequest as VbaHttpRequest, HttpResponse as VbaHttpResponse,
    InteractionReply as VbaInteractionReply, ProcedureKind,
};

use crate::base64::{decode_with_limits, encode};
use crate::bundle::convert::{diagnostic_from_dto, diagnostic_to_dto};
use crate::runtime::RuntimeWireError;

use super::RuntimeWireLimits;
use super::dto::*;

fn invalid(context: &'static str, reason: impl Into<String>) -> RuntimeWireError {
    RuntimeWireError::InvalidValue {
        context,
        reason: reason.into(),
    }
}

fn encode_b64(bytes: &[u8]) -> String {
    encode(bytes)
}

fn decode_b64(
    context: &'static str,
    text: &str,
    limits: &RuntimeWireLimits,
) -> Result<Vec<u8>, RuntimeWireError> {
    decode_with_limits(text, &limits.base64)
        .map_err(|source| RuntimeWireError::Base64 { context, source })
}

fn finite(context: &'static str, value: f64) -> Result<f64, RuntimeWireError> {
    if value.is_finite() {
        Ok(if value == 0.0 { 0.0 } else { value })
    } else {
        Err(RuntimeWireError::NonFiniteNumber { context })
    }
}

fn usizefrom(context: &'static str, value: u64) -> Result<usize, RuntimeWireError> {
    usize::try_from(value).map_err(|_| invalid(context, "value exceeds platform usize"))
}

fn u64from(value: usize) -> Result<u64, RuntimeWireError> {
    u64::try_from(value).map_err(|_| invalid("length", "length does not fit u64"))
}

fn diagnostic_dto(diagnostic: &Diagnostic) -> Result<DiagnosticDto, RuntimeWireError> {
    diagnostic_to_dto(diagnostic).map_err(|error| {
        invalid(
            "vba diagnostic",
            format!("failed to encode diagnostic: {error}"),
        )
    })
}

fn diagnostic_domain(dto: &DiagnosticDto) -> Result<Diagnostic, RuntimeWireError> {
    diagnostic_from_dto(dto)
        .map_err(|error| invalid("vba diagnostic", format!("invalid diagnostic: {error}")))
}

// ---------------------------------------------------------------------------
// Values and limits
// ---------------------------------------------------------------------------

fn vba_type_name(value: &teburu_vba::VbaType) -> String {
    match value {
        teburu_vba::VbaType::Empty => "empty".to_string(),
        teburu_vba::VbaType::Null => "null".to_string(),
        teburu_vba::VbaType::Boolean => "boolean".to_string(),
        teburu_vba::VbaType::Byte => "byte".to_string(),
        teburu_vba::VbaType::Integer => "integer".to_string(),
        teburu_vba::VbaType::Long => "long".to_string(),
        teburu_vba::VbaType::LongLong => "longlong".to_string(),
        teburu_vba::VbaType::LongPtr => "longptr".to_string(),
        teburu_vba::VbaType::Single => "single".to_string(),
        teburu_vba::VbaType::Double => "double".to_string(),
        teburu_vba::VbaType::Currency => "currency".to_string(),
        teburu_vba::VbaType::Decimal => "decimal".to_string(),
        teburu_vba::VbaType::Date => "date".to_string(),
        teburu_vba::VbaType::String => "string".to_string(),
        teburu_vba::VbaType::Variant => "variant".to_string(),
        teburu_vba::VbaType::Object => "object".to_string(),
        teburu_vba::VbaType::UserDefined(name) => name.clone(),
        teburu_vba::VbaType::Array(inner) => vba_type_name(inner),
    }
}

fn parse_vba_type(name: &str) -> Result<teburu_vba::VbaType, RuntimeWireError> {
    Ok(match name.to_ascii_lowercase().as_str() {
        "empty" => teburu_vba::VbaType::Empty,
        "null" => teburu_vba::VbaType::Null,
        "boolean" => teburu_vba::VbaType::Boolean,
        "byte" => teburu_vba::VbaType::Byte,
        "integer" => teburu_vba::VbaType::Integer,
        "long" => teburu_vba::VbaType::Long,
        "longlong" => teburu_vba::VbaType::LongLong,
        "longptr" => teburu_vba::VbaType::LongPtr,
        "single" => teburu_vba::VbaType::Single,
        "double" => teburu_vba::VbaType::Double,
        "currency" => teburu_vba::VbaType::Currency,
        "decimal" => teburu_vba::VbaType::Decimal,
        "date" => teburu_vba::VbaType::Date,
        "string" => teburu_vba::VbaType::String,
        "variant" => teburu_vba::VbaType::Variant,
        "object" => teburu_vba::VbaType::Object,
        "" => {
            return Err(invalid(
                "vba value.array.base_type",
                "base type cannot be empty",
            ));
        }
        _ => teburu_vba::VbaType::UserDefined(name.to_string()),
    })
}

/// Converts a VBA value to its wire DTO.
///
/// # Errors
///
/// Returns a wire error for non-finite numerics, invalid decimals, borrowed
/// arrays/UDTs, or malformed values.
pub fn vba_value_to_dto(value: &teburu_vba::Value) -> Result<VbaValueDto, RuntimeWireError> {
    Ok(match value {
        teburu_vba::Value::Empty => VbaValueDto::Empty,
        teburu_vba::Value::Null => VbaValueDto::Null,
        teburu_vba::Value::Missing => VbaValueDto::Missing,
        teburu_vba::Value::Bool(value) => VbaValueDto::Bool { value: *value },
        teburu_vba::Value::Byte(value) => VbaValueDto::Byte { value: *value },
        teburu_vba::Value::Integer(value) => VbaValueDto::Integer { value: *value },
        teburu_vba::Value::Long(value) => VbaValueDto::Long { value: *value },
        teburu_vba::Value::LongLong(value) => VbaValueDto::LongLong { value: *value },
        teburu_vba::Value::LongPtr(value) => VbaValueDto::LongPtr { value: *value },
        teburu_vba::Value::Single(value) => VbaValueDto::Single { value: *value },
        teburu_vba::Value::Double(value) => VbaValueDto::Double {
            value: finite("vba value.double", *value)?,
        },
        teburu_vba::Value::Currency(value) => VbaValueDto::Currency { value: *value },
        teburu_vba::Value::Decimal(value) => VbaValueDto::Decimal {
            value: value.to_plain_string(),
        },
        teburu_vba::Value::Date(value) => VbaValueDto::Date {
            value: finite("vba value.date", *value)?,
        },
        teburu_vba::Value::String(value) => VbaValueDto::String {
            value: value.clone(),
        },
        teburu_vba::Value::Error(value) => VbaValueDto::Error { value: *value },
        teburu_vba::Value::Object(value) => VbaValueDto::Object {
            description: value
                .as_ref()
                .map_or_else(|| "Nothing".to_string(), |object| object.describe()),
        },
        teburu_vba::Value::Array(array) => {
            let array = array
                .try_borrow()
                .map_err(|_| invalid("vba value.array", "array is already borrowed"))?;
            let dims = array
                .dims
                .iter()
                .map(|dim| VbaArrayDimDto {
                    lower: dim.lower,
                    upper: dim.upper,
                })
                .collect();
            let values = array
                .elements
                .iter()
                .map(vba_value_to_dto)
                .collect::<Result<Vec<_>, _>>()?;
            VbaValueDto::Array {
                dims,
                base_type: vba_type_name(&array.base_type),
                values,
            }
        }
        teburu_vba::Value::Udt(udt) => {
            let udt = udt
                .try_borrow()
                .map_err(|_| invalid("vba value.udt", "UDT is already borrowed"))?;
            let mut fields = BTreeMap::new();
            for field in udt.fields.values() {
                fields.insert(field.name.clone(), vba_value_to_dto(&field.value)?);
            }
            VbaValueDto::Udt {
                type_name: udt.type_name.clone(),
                fields,
            }
        }
    })
}

/// Converts a VBA value wire DTO back to the domain value.
///
/// # Errors
///
/// Returns a wire error for non-finite numbers, invalid decimals/array bounds,
/// or opaque object references other than `Nothing`.
pub fn vba_value_from_dto(dto: &VbaValueDto) -> Result<teburu_vba::Value, RuntimeWireError> {
    Ok(match dto {
        VbaValueDto::Empty => teburu_vba::Value::Empty,
        VbaValueDto::Null => teburu_vba::Value::Null,
        VbaValueDto::Missing => teburu_vba::Value::Missing,
        VbaValueDto::Bool { value } => teburu_vba::Value::Bool(*value),
        VbaValueDto::Byte { value } => teburu_vba::Value::Byte(*value),
        VbaValueDto::Integer { value } => teburu_vba::Value::Integer(*value),
        VbaValueDto::Long { value } => teburu_vba::Value::Long(*value),
        VbaValueDto::LongLong { value } => teburu_vba::Value::LongLong(*value),
        VbaValueDto::LongPtr { value } => teburu_vba::Value::LongPtr(*value),
        VbaValueDto::Single { value } => {
            if !value.is_finite() {
                return Err(RuntimeWireError::NonFiniteNumber {
                    context: "vba value.single",
                });
            }
            teburu_vba::Value::Single(*value)
        }
        VbaValueDto::Double { value } => {
            teburu_vba::Value::Double(finite("vba value.double", *value)?)
        }
        VbaValueDto::Currency { value } => teburu_vba::Value::Currency(*value),
        VbaValueDto::Decimal { value } => teburu_vba::Value::Decimal(
            teburu_vba::Decimal::parse(value)
                .map_err(|error| invalid("vba value.decimal", error.to_string()))?,
        ),
        VbaValueDto::Date { value } => teburu_vba::Value::Date(finite("vba value.date", *value)?),
        VbaValueDto::String { value } => teburu_vba::Value::String(value.clone()),
        VbaValueDto::Error { value } => teburu_vba::Value::Error(*value),
        VbaValueDto::Object { description } => {
            if description == "Nothing" {
                teburu_vba::Value::Object(None)
            } else {
                return Err(invalid(
                    "vba value.object",
                    "opaque VBA object references cannot be restored from wire data",
                ));
            }
        }
        VbaValueDto::Array {
            dims,
            base_type,
            values,
        } => {
            let mut bounds = Vec::with_capacity(dims.len());
            let mut total: usize = 1;
            for (index, dim) in dims.iter().enumerate() {
                if dim.upper < dim.lower {
                    return Err(invalid(
                        "vba value.array",
                        format!("array dimension {index} has inverted bounds"),
                    ));
                }
                let length = usize::try_from(i64::from(dim.upper) - i64::from(dim.lower) + 1)
                    .map_err(|_| invalid("vba value.array", "array dimension overflow"))?;
                total = total
                    .checked_mul(length)
                    .ok_or_else(|| invalid("vba value.array", "array size overflow"))?;
                bounds.push(ArrayDim {
                    lower: dim.lower,
                    upper: dim.upper,
                });
            }
            if values.len() != total {
                return Err(invalid(
                    "vba value.array",
                    format!(
                        "array has {} elements but dimensions require {total}",
                        values.len()
                    ),
                ));
            }
            let elements = values
                .iter()
                .map(vba_value_from_dto)
                .collect::<Result<Vec<_>, _>>()?;
            teburu_vba::Value::Array(std::rc::Rc::new(std::cell::RefCell::new(
                teburu_vba::VbaArray {
                    dims: bounds,
                    elements,
                    base_type: parse_vba_type(base_type)?,
                },
            )))
        }
        VbaValueDto::Udt { type_name, fields } => {
            let mut value_fields = BTreeMap::new();
            for (name, field) in fields {
                value_fields.insert(
                    name.to_ascii_lowercase(),
                    teburu_vba::UdtFieldValue {
                        name: name.clone(),
                        field_type: teburu_vba::VbaType::Variant,
                        value: vba_value_from_dto(field)?,
                    },
                );
            }
            teburu_vba::Value::Udt(std::rc::Rc::new(std::cell::RefCell::new(
                teburu_vba::UdtValue {
                    type_name: type_name.clone(),
                    fields: value_fields,
                },
            )))
        }
    })
}

/// Converts execution limits to wire DTO form.
pub fn execution_limits_to_dto(
    limits: &VbaExecutionLimits,
) -> Result<VbaExecutionLimitsDto, RuntimeWireError> {
    Ok(VbaExecutionLimitsDto {
        max_steps: limits.max_steps,
        max_call_depth: u64from(limits.max_call_depth)?,
        max_array_cells: u64from(limits.max_array_cells)?,
        max_string_bytes: u64from(limits.max_string_bytes)?,
        max_collection_items: u64from(limits.max_collection_items)?,
        max_objects: u64from(limits.max_objects)?,
    })
}

/// Converts execution limit DTO to domain limits.
pub fn execution_limits_from_dto(
    dto: &VbaExecutionLimitsDto,
) -> Result<VbaExecutionLimits, RuntimeWireError> {
    let limits = VbaExecutionLimits {
        max_steps: dto.max_steps,
        max_call_depth: usizefrom("vba execution limits.max_call_depth", dto.max_call_depth)?,
        max_array_cells: usizefrom("vba execution limits.max_array_cells", dto.max_array_cells)?,
        max_string_bytes: usizefrom(
            "vba execution limits.max_string_bytes",
            dto.max_string_bytes,
        )?,
        max_collection_items: usizefrom(
            "vba execution limits.max_collection_items",
            dto.max_collection_items,
        )?,
        max_objects: usizefrom("vba execution limits.max_objects", dto.max_objects)?,
    };
    limits.validate().map_err(|error| {
        invalid(
            "vba execution limits",
            format!("invalid execution limits: {error}"),
        )
    })?;
    Ok(limits)
}

/// Converts event limits to wire DTO form.
pub fn event_limits_to_dto(limits: &VbaEventLimits) -> Result<VbaEventLimitsDto, RuntimeWireError> {
    Ok(VbaEventLimitsDto {
        max_depth: u64from(limits.max_depth)?,
        max_handlers: u64from(limits.max_handlers)?,
    })
}

/// Converts event limit DTO to domain limits.
pub fn event_limits_from_dto(dto: &VbaEventLimitsDto) -> Result<VbaEventLimits, RuntimeWireError> {
    let limits = VbaEventLimits {
        max_depth: usizefrom("vba event limits.max_depth", dto.max_depth)?,
        max_handlers: usizefrom("vba event limits.max_handlers", dto.max_handlers)?,
    };
    if limits.max_depth == 0 || limits.max_handlers == 0 {
        return Err(invalid(
            "vba event limits",
            "event limits must be greater than zero",
        ));
    }
    Ok(limits)
}

/// Converts deterministic host config to DTO.
pub fn host_config_to_dto(host: &DeferAllHost) -> Result<VbaHostConfigDto, RuntimeWireError> {
    Ok(VbaHostConfigDto {
        now_serial: host
            .now_serial
            .map(|v| finite("vba host.now_serial", v))
            .transpose()?,
        timer_seconds: host
            .timer_seconds
            .map(|v| finite("vba host.timer_seconds", v))
            .transpose()?,
        locale: host.locale.clone(),
        code_page: host.code_page,
        rng_seed: host.rng_seed,
    })
}

/// Converts host config DTO to [`DeferAllHost`].
pub fn host_config_from_dto(dto: &VbaHostConfigDto) -> Result<DeferAllHost, RuntimeWireError> {
    Ok(DeferAllHost {
        now_serial: dto
            .now_serial
            .map(|v| finite("vba host.now_serial", v))
            .transpose()?,
        timer_seconds: dto
            .timer_seconds
            .map(|v| finite("vba host.timer_seconds", v))
            .transpose()?,
        locale: dto.locale.clone(),
        code_page: dto.code_page,
        rng_seed: dto.rng_seed,
    })
}

// ---------------------------------------------------------------------------
// Forms and protocol
// ---------------------------------------------------------------------------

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

fn form_response_to_dto(response: &VbaFormResponse) -> VbaFormResponseDto {
    VbaFormResponseDto {
        values: response.values.clone(),
        cancelled: response.cancelled,
    }
}

fn form_response_from_dto(dto: &VbaFormResponseDto) -> VbaFormResponse {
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

/// Converts a VBA capability request to wire DTO.
pub fn capability_request_to_dto(
    request: &VbaCapabilityRequest,
) -> Result<VbaCapabilityRequestDto, RuntimeWireError> {
    if request.id.is_empty() {
        return Err(invalid("vba capability request", "id cannot be empty"));
    }
    Ok(VbaCapabilityRequestDto {
        id: request.id.clone(),
        kind: capability_kind_to_dto(&request.kind)?,
        policy: capability_policy_to_dto(&request.policy)?,
        description: request.description.clone(),
        origin: request.origin.clone(),
    })
}

/// Converts a wire VBA capability request to the domain type.
pub fn capability_request_from_dto(
    dto: &VbaCapabilityRequestDto,
) -> Result<VbaCapabilityRequest, RuntimeWireError> {
    capability_request_from_dto_with_limits(dto, &RuntimeWireLimits::DEFAULT)
}

/// Converts a wire VBA capability request using explicit decode limits.
///
/// # Errors
///
/// Returns a wire error for invalid request data or exceeded limits.
pub fn capability_request_from_dto_with_limits(
    dto: &VbaCapabilityRequestDto,
    limits: &RuntimeWireLimits,
) -> Result<VbaCapabilityRequest, RuntimeWireError> {
    if dto.id.is_empty() {
        return Err(invalid("vba capability request", "id cannot be empty"));
    }
    Ok(VbaCapabilityRequest {
        id: dto.id.clone(),
        kind: capability_kind_from_dto(&dto.kind, limits)?,
        policy: capability_policy_from_dto(&dto.policy)?,
        description: dto.description.clone(),
        origin: dto.origin.clone(),
    })
}

fn capability_policy_to_dto(
    policy: &VbaCapabilityPolicy,
) -> Result<VbaCapabilityPolicyDto, RuntimeWireError> {
    Ok(VbaCapabilityPolicyDto {
        allowlist: policy.allowlist.clone(),
        require_consent: policy.require_consent,
        max_bytes: policy.max_bytes,
        timeout_ms: policy.timeout_ms,
        allow_redirects: policy.allow_redirects,
        max_redirects: policy.max_redirects,
    })
}

fn capability_policy_from_dto(
    dto: &VbaCapabilityPolicyDto,
) -> Result<VbaCapabilityPolicy, RuntimeWireError> {
    if dto.max_bytes == Some(0) || dto.timeout_ms == Some(0) {
        return Err(invalid(
            "vba capability policy",
            "max_bytes/timeout_ms must be greater than zero",
        ));
    }
    if dto.allowlist.iter().any(|entry| entry.trim().is_empty()) {
        return Err(invalid(
            "vba capability policy",
            "allowlist entries cannot be empty",
        ));
    }
    Ok(VbaCapabilityPolicy {
        allowlist: dto.allowlist.clone(),
        require_consent: dto.require_consent,
        max_bytes: dto.max_bytes,
        timeout_ms: dto.timeout_ms,
        allow_redirects: dto.allow_redirects,
        max_redirects: dto.max_redirects,
    })
}

fn capability_kind_to_dto(
    kind: &VbaCapabilityKind,
) -> Result<VbaCapabilityKindDto, RuntimeWireError> {
    Ok(match kind {
        VbaCapabilityKind::Vfs(operation) => VbaCapabilityKindDto::Vfs {
            operation: vfs_operation_to_dto(operation),
        },
        VbaCapabilityKind::Http(request) => VbaCapabilityKindDto::Http {
            request: http_request_to_dto(request),
        },
        VbaCapabilityKind::EnvironmentLookup { name } => {
            VbaCapabilityKindDto::EnvironmentLookup { name: name.clone() }
        }
        VbaCapabilityKind::Clipboard(operation) => VbaCapabilityKindDto::Clipboard {
            operation: clipboard_operation_to_dto(operation),
        },
        VbaCapabilityKind::FilePicker(request) => VbaCapabilityKindDto::FilePicker {
            request: file_picker_to_dto(request),
        },
        VbaCapabilityKind::FormShow { name, spec } => VbaCapabilityKindDto::FormShow {
            name: name.clone(),
            spec: form_spec_to_dto(spec)?,
        },
        VbaCapabilityKind::HostObject(request) => VbaCapabilityKindDto::HostObject {
            request: VbaHostObjectRequestDto {
                prog_id: request.prog_id.clone(),
                arguments: request.arguments.clone(),
            },
        },
        VbaCapabilityKind::ExternalData { source, query } => VbaCapabilityKindDto::ExternalData {
            source: source.clone(),
            query: query.clone(),
        },
        VbaCapabilityKind::HostControl(operation) => VbaCapabilityKindDto::HostControl {
            operation: host_control_to_dto(operation),
        },
    })
}

fn capability_kind_from_dto(
    dto: &VbaCapabilityKindDto,
    limits: &RuntimeWireLimits,
) -> Result<VbaCapabilityKind, RuntimeWireError> {
    Ok(match dto {
        VbaCapabilityKindDto::Vfs { operation } => {
            VbaCapabilityKind::Vfs(vfs_operation_from_dto(operation, limits)?)
        }
        VbaCapabilityKindDto::Http { request } => {
            VbaCapabilityKind::Http(http_request_from_dto(request, limits)?)
        }
        VbaCapabilityKindDto::EnvironmentLookup { name } => {
            if name.is_empty() {
                return Err(invalid(
                    "vba capability",
                    "environment name cannot be empty",
                ));
            }
            VbaCapabilityKind::EnvironmentLookup { name: name.clone() }
        }
        VbaCapabilityKindDto::Clipboard { operation } => {
            VbaCapabilityKind::Clipboard(clipboard_operation_from_dto(operation, limits)?)
        }
        VbaCapabilityKindDto::FilePicker { request } => {
            VbaCapabilityKind::FilePicker(file_picker_from_dto(request)?)
        }
        VbaCapabilityKindDto::FormShow { name, spec } => {
            if name.is_empty() {
                return Err(invalid("vba capability", "form name cannot be empty"));
            }
            VbaCapabilityKind::FormShow {
                name: name.clone(),
                spec: form_spec_from_dto(spec)?,
            }
        }
        VbaCapabilityKindDto::HostObject { request } => {
            if request.prog_id.is_empty() {
                return Err(invalid(
                    "vba capability",
                    "host object ProgID cannot be empty",
                ));
            }
            VbaCapabilityKind::HostObject(VbaHostObjectRequest {
                prog_id: request.prog_id.clone(),
                arguments: request.arguments.clone(),
            })
        }
        VbaCapabilityKindDto::ExternalData { source, query } => {
            if source.is_empty() {
                return Err(invalid(
                    "vba capability",
                    "external data source cannot be empty",
                ));
            }
            VbaCapabilityKind::ExternalData {
                source: source.clone(),
                query: query.clone(),
            }
        }
        VbaCapabilityKindDto::HostControl { operation } => {
            VbaCapabilityKind::HostControl(host_control_from_dto(operation))
        }
    })
}

fn vfs_operation_to_dto(operation: &teburu_vba::VfsOperation) -> VbaVfsOperationDto {
    match operation {
        teburu_vba::VfsOperation::Read { path } => VbaVfsOperationDto::Read { path: path.clone() },
        teburu_vba::VfsOperation::Write { path, data } => VbaVfsOperationDto::Write {
            path: path.clone(),
            data_base64: encode_b64(data),
        },
        teburu_vba::VfsOperation::Append { path, data } => VbaVfsOperationDto::Append {
            path: path.clone(),
            data_base64: encode_b64(data),
        },
        teburu_vba::VfsOperation::Exists { path } => {
            VbaVfsOperationDto::Exists { path: path.clone() }
        }
        teburu_vba::VfsOperation::List { path } => VbaVfsOperationDto::List { path: path.clone() },
        teburu_vba::VfsOperation::CreateDir { path } => {
            VbaVfsOperationDto::CreateDir { path: path.clone() }
        }
        teburu_vba::VfsOperation::Remove { path } => {
            VbaVfsOperationDto::Remove { path: path.clone() }
        }
        teburu_vba::VfsOperation::Stat { path } => VbaVfsOperationDto::Stat { path: path.clone() },
        teburu_vba::VfsOperation::ChDir { path } => {
            VbaVfsOperationDto::ChDir { path: path.clone() }
        }
        teburu_vba::VfsOperation::CurrentDir => VbaVfsOperationDto::CurrentDir,
        teburu_vba::VfsOperation::RemoveDir { path } => {
            VbaVfsOperationDto::RemoveDir { path: path.clone() }
        }
    }
}

fn vfs_operation_from_dto(
    dto: &VbaVfsOperationDto,
    limits: &RuntimeWireLimits,
) -> Result<teburu_vba::VfsOperation, RuntimeWireError> {
    Ok(match dto {
        VbaVfsOperationDto::Read { path } => {
            validate_vfs_path(path)?;
            teburu_vba::VfsOperation::Read { path: path.clone() }
        }
        VbaVfsOperationDto::Write { path, data_base64 } => {
            validate_vfs_path(path)?;
            teburu_vba::VfsOperation::Write {
                path: path.clone(),
                data: decode_b64("vba vfs.write", data_base64, limits)?,
            }
        }
        VbaVfsOperationDto::Append { path, data_base64 } => {
            validate_vfs_path(path)?;
            teburu_vba::VfsOperation::Append {
                path: path.clone(),
                data: decode_b64("vba vfs.append", data_base64, limits)?,
            }
        }
        VbaVfsOperationDto::Exists { path } => {
            validate_vfs_path(path)?;
            teburu_vba::VfsOperation::Exists { path: path.clone() }
        }
        VbaVfsOperationDto::List { path } => {
            validate_vfs_path(path)?;
            teburu_vba::VfsOperation::List { path: path.clone() }
        }
        VbaVfsOperationDto::CreateDir { path } => {
            validate_vfs_path(path)?;
            teburu_vba::VfsOperation::CreateDir { path: path.clone() }
        }
        VbaVfsOperationDto::Remove { path } => {
            validate_vfs_path(path)?;
            teburu_vba::VfsOperation::Remove { path: path.clone() }
        }
        VbaVfsOperationDto::Stat { path } => {
            validate_vfs_path(path)?;
            teburu_vba::VfsOperation::Stat { path: path.clone() }
        }
        VbaVfsOperationDto::ChDir { path } => {
            validate_vfs_path(path)?;
            teburu_vba::VfsOperation::ChDir { path: path.clone() }
        }
        VbaVfsOperationDto::CurrentDir => teburu_vba::VfsOperation::CurrentDir,
        VbaVfsOperationDto::RemoveDir { path } => {
            validate_vfs_path(path)?;
            teburu_vba::VfsOperation::RemoveDir { path: path.clone() }
        }
    })
}

fn validate_vfs_path(path: &str) -> Result<(), RuntimeWireError> {
    if path.trim().is_empty() || path.contains('\0') {
        return Err(invalid(
            "vba vfs path",
            "path cannot be empty or contain NUL",
        ));
    }
    Ok(())
}

fn http_request_to_dto(request: &VbaHttpRequest) -> VbaHttpRequestDto {
    VbaHttpRequestDto {
        method: request.method.clone(),
        url: request.url.clone(),
        headers: request.headers.clone(),
        body_base64: request.body.as_ref().map(|body| encode_b64(body)),
        timeout_ms: request.timeout_ms,
        follow_redirects: request.follow_redirects,
    }
}

fn http_request_from_dto(
    dto: &VbaHttpRequestDto,
    limits: &RuntimeWireLimits,
) -> Result<VbaHttpRequest, RuntimeWireError> {
    let method = dto.method.to_ascii_uppercase();
    if !matches!(
        method.as_str(),
        "GET" | "POST" | "PUT" | "DELETE" | "PATCH" | "HEAD"
    ) {
        return Err(invalid(
            "vba http request",
            format!("unsupported HTTP method {:?}", dto.method),
        ));
    }
    if !(dto.url.starts_with("http://") || dto.url.starts_with("https://")) {
        return Err(invalid(
            "vba http request",
            "URL must use http:// or https://",
        ));
    }
    if dto.timeout_ms == Some(0) {
        return Err(invalid(
            "vba http request",
            "timeout_ms must be greater than zero",
        ));
    }
    Ok(VbaHttpRequest {
        method,
        url: dto.url.clone(),
        headers: dto.headers.clone(),
        body: dto
            .body_base64
            .as_deref()
            .map(|data| decode_b64("vba http request.body", data, limits))
            .transpose()?,
        timeout_ms: dto.timeout_ms,
        follow_redirects: dto.follow_redirects,
    })
}

fn http_response_to_dto(response: &VbaHttpResponse) -> VbaHttpResponseDto {
    VbaHttpResponseDto {
        status: response.status,
        headers: response.headers.clone(),
        body_base64: encode_b64(&response.body),
        final_url: response.final_url.clone(),
    }
}

fn http_response_from_dto(
    dto: &VbaHttpResponseDto,
    limits: &RuntimeWireLimits,
) -> Result<VbaHttpResponse, RuntimeWireError> {
    if !(100..=599).contains(&dto.status) {
        return Err(invalid(
            "vba http response",
            format!("status {} is outside 100..=599", dto.status),
        ));
    }
    Ok(VbaHttpResponse {
        status: dto.status,
        headers: dto.headers.clone(),
        body: decode_b64("vba http response.body", &dto.body_base64, limits)?,
        final_url: dto.final_url.clone(),
    })
}

fn clipboard_operation_to_dto(operation: &VbaClipboardOperation) -> VbaClipboardOperationDto {
    match operation {
        VbaClipboardOperation::ReadText => VbaClipboardOperationDto::ReadText,
        VbaClipboardOperation::WriteText(text) => {
            VbaClipboardOperationDto::WriteText { text: text.clone() }
        }
        VbaClipboardOperation::ReadBytes => VbaClipboardOperationDto::ReadBytes,
        VbaClipboardOperation::WriteBytes(data) => VbaClipboardOperationDto::WriteBytes {
            data_base64: encode_b64(data),
        },
    }
}

fn clipboard_operation_from_dto(
    dto: &VbaClipboardOperationDto,
    limits: &RuntimeWireLimits,
) -> Result<VbaClipboardOperation, RuntimeWireError> {
    Ok(match dto {
        VbaClipboardOperationDto::ReadText => VbaClipboardOperation::ReadText,
        VbaClipboardOperationDto::WriteText { text } => {
            VbaClipboardOperation::WriteText(text.clone())
        }
        VbaClipboardOperationDto::ReadBytes => VbaClipboardOperation::ReadBytes,
        VbaClipboardOperationDto::WriteBytes { data_base64 } => VbaClipboardOperation::WriteBytes(
            decode_b64("vba clipboard.write_bytes", data_base64, limits)?,
        ),
    })
}

fn file_picker_to_dto(request: &VbaFilePickerRequest) -> VbaFilePickerRequestDto {
    VbaFilePickerRequestDto {
        mode: match request.mode {
            VbaFilePickerMode::Open => VbaFilePickerModeDto::Open,
            VbaFilePickerMode::Save => VbaFilePickerModeDto::Save,
            VbaFilePickerMode::Folder => VbaFilePickerModeDto::Folder,
        },
        title: request.title.clone(),
        initial_dir: request.initial_dir.clone(),
        media_types: request.media_types.clone(),
        multi_select: request.multi_select,
        max_bytes: request.max_bytes,
    }
}

fn file_picker_from_dto(
    dto: &VbaFilePickerRequestDto,
) -> Result<VbaFilePickerRequest, RuntimeWireError> {
    if dto.max_bytes == Some(0) {
        return Err(invalid(
            "vba file picker",
            "max_bytes must be greater than zero",
        ));
    }
    Ok(VbaFilePickerRequest {
        mode: match dto.mode {
            VbaFilePickerModeDto::Open => VbaFilePickerMode::Open,
            VbaFilePickerModeDto::Save => VbaFilePickerMode::Save,
            VbaFilePickerModeDto::Folder => VbaFilePickerMode::Folder,
        },
        title: dto.title.clone(),
        initial_dir: dto.initial_dir.clone(),
        media_types: dto.media_types.clone(),
        multi_select: dto.multi_select,
        max_bytes: dto.max_bytes,
    })
}

fn host_control_to_dto(operation: &VbaHostControlOperation) -> VbaHostControlOperationDto {
    match operation {
        VbaHostControlOperation::DoEvents => VbaHostControlOperationDto::DoEvents,
        VbaHostControlOperation::Beep => VbaHostControlOperationDto::Beep,
        VbaHostControlOperation::Wait { milliseconds } => VbaHostControlOperationDto::Wait {
            milliseconds: *milliseconds,
        },
    }
}

fn host_control_from_dto(dto: &VbaHostControlOperationDto) -> VbaHostControlOperation {
    match dto {
        VbaHostControlOperationDto::DoEvents => VbaHostControlOperation::DoEvents,
        VbaHostControlOperationDto::Beep => VbaHostControlOperation::Beep,
        VbaHostControlOperationDto::Wait { milliseconds } => VbaHostControlOperation::Wait {
            milliseconds: *milliseconds,
        },
    }
}

/// Converts a VBA capability result to wire DTO.
pub fn capability_result_to_dto(
    result: &VbaCapabilityResult,
) -> Result<VbaCapabilityResultDto, RuntimeWireError> {
    Ok(match result {
        VbaCapabilityResult::Vfs(result) => VbaCapabilityResultDto::Vfs {
            result: vfs_result_to_dto(result)?,
        },
        VbaCapabilityResult::Http(response) => VbaCapabilityResultDto::Http {
            response: http_response_to_dto(response),
        },
        VbaCapabilityResult::Environment(value) => VbaCapabilityResultDto::Environment {
            value: value.clone(),
        },
        VbaCapabilityResult::Clipboard(data) => VbaCapabilityResultDto::Clipboard {
            data: VbaClipboardDataDto {
                text: data.text.clone(),
                bytes_base64: data.bytes.as_ref().map(|bytes| encode_b64(bytes)),
            },
        },
        VbaCapabilityResult::FilePicker(selected) => VbaCapabilityResultDto::FilePicker {
            selected: selected.clone(),
        },
        VbaCapabilityResult::Form(response) => VbaCapabilityResultDto::Form {
            response: form_response_to_dto(response),
        },
        VbaCapabilityResult::HostObject { handle, properties } => {
            VbaCapabilityResultDto::HostObject {
                handle: handle.clone(),
                properties: properties.clone(),
            }
        }
        VbaCapabilityResult::ExternalData(payload) => VbaCapabilityResultDto::ExternalData {
            payload_base64: encode_b64(payload),
        },
        VbaCapabilityResult::HostControl => VbaCapabilityResultDto::HostControl,
        VbaCapabilityResult::Denied { code, detail } => VbaCapabilityResultDto::Denied {
            code: code.clone(),
            detail: detail.clone(),
        },
        VbaCapabilityResult::Failed { detail } => VbaCapabilityResultDto::Failed {
            detail: detail.clone(),
        },
        VbaCapabilityResult::Timeout { detail } => VbaCapabilityResultDto::Timeout {
            detail: detail.clone(),
        },
        VbaCapabilityResult::Cancelled => VbaCapabilityResultDto::Cancelled,
    })
}

/// Converts a wire VBA capability result to the domain type.
pub fn capability_result_from_dto(
    dto: &VbaCapabilityResultDto,
) -> Result<VbaCapabilityResult, RuntimeWireError> {
    capability_result_from_dto_with_limits(dto, &RuntimeWireLimits::DEFAULT)
}

/// Converts a wire VBA capability result using explicit decode limits.
///
/// # Errors
///
/// Returns a wire error for invalid Base64/values.
pub fn capability_result_from_dto_with_limits(
    dto: &VbaCapabilityResultDto,
    limits: &RuntimeWireLimits,
) -> Result<VbaCapabilityResult, RuntimeWireError> {
    Ok(match dto {
        VbaCapabilityResultDto::Vfs { result } => {
            VbaCapabilityResult::Vfs(vfs_result_from_dto(result, limits)?)
        }
        VbaCapabilityResultDto::Http { response } => {
            VbaCapabilityResult::Http(http_response_from_dto(response, limits)?)
        }
        VbaCapabilityResultDto::Environment { value } => {
            VbaCapabilityResult::Environment(value.clone())
        }
        VbaCapabilityResultDto::Clipboard { data } => {
            VbaCapabilityResult::Clipboard(ClipboardData {
                text: data.text.clone(),
                bytes: data
                    .bytes_base64
                    .as_deref()
                    .map(|bytes| decode_b64("vba clipboard.bytes", bytes, limits))
                    .transpose()?,
            })
        }
        VbaCapabilityResultDto::FilePicker { selected } => {
            VbaCapabilityResult::FilePicker(selected.clone())
        }
        VbaCapabilityResultDto::Form { response } => {
            VbaCapabilityResult::Form(form_response_from_dto(response))
        }
        VbaCapabilityResultDto::HostObject { handle, properties } => {
            VbaCapabilityResult::HostObject {
                handle: handle.clone(),
                properties: properties.clone(),
            }
        }
        VbaCapabilityResultDto::ExternalData { payload_base64 } => {
            VbaCapabilityResult::ExternalData(decode_b64(
                "vba external data.payload",
                payload_base64,
                limits,
            )?)
        }
        VbaCapabilityResultDto::HostControl => VbaCapabilityResult::HostControl,
        VbaCapabilityResultDto::Denied { code, detail } => VbaCapabilityResult::Denied {
            code: code.clone(),
            detail: detail.clone(),
        },
        VbaCapabilityResultDto::Failed { detail } => VbaCapabilityResult::Failed {
            detail: detail.clone(),
        },
        VbaCapabilityResultDto::Timeout { detail } => VbaCapabilityResult::Timeout {
            detail: detail.clone(),
        },
        VbaCapabilityResultDto::Cancelled => VbaCapabilityResult::Cancelled,
    })
}

fn vfs_result_to_dto(result: &teburu_vba::VfsResult) -> Result<VbaVfsResultDto, RuntimeWireError> {
    Ok(match result {
        teburu_vba::VfsResult::Data(data) => VbaVfsResultDto::Data {
            data_base64: encode_b64(data),
        },
        teburu_vba::VfsResult::Exists(exists) => VbaVfsResultDto::Exists { exists: *exists },
        teburu_vba::VfsResult::Listing(entries) => VbaVfsResultDto::Listing {
            entries: entries.clone(),
        },
        teburu_vba::VfsResult::Written(bytes) => VbaVfsResultDto::Written { bytes: *bytes },
        teburu_vba::VfsResult::Ok => VbaVfsResultDto::Ok,
        teburu_vba::VfsResult::Metadata {
            is_dir,
            len,
            modified,
        } => VbaVfsResultDto::Metadata {
            is_dir: *is_dir,
            len: *len,
            modified: finite("vba vfs result.modified", *modified)?,
        },
        teburu_vba::VfsResult::Path(path) => VbaVfsResultDto::Path { path: path.clone() },
    })
}

fn vfs_result_from_dto(
    dto: &VbaVfsResultDto,
    limits: &RuntimeWireLimits,
) -> Result<teburu_vba::VfsResult, RuntimeWireError> {
    Ok(match dto {
        VbaVfsResultDto::Data { data_base64 } => {
            teburu_vba::VfsResult::Data(decode_b64("vba vfs result.data", data_base64, limits)?)
        }
        VbaVfsResultDto::Exists { exists } => teburu_vba::VfsResult::Exists(*exists),
        VbaVfsResultDto::Listing { entries } => teburu_vba::VfsResult::Listing(entries.clone()),
        VbaVfsResultDto::Written { bytes } => teburu_vba::VfsResult::Written(*bytes),
        VbaVfsResultDto::Ok => teburu_vba::VfsResult::Ok,
        VbaVfsResultDto::Metadata {
            is_dir,
            len,
            modified,
        } => teburu_vba::VfsResult::Metadata {
            is_dir: *is_dir,
            len: *len,
            modified: finite("vba vfs result.modified", *modified)?,
        },
        VbaVfsResultDto::Path { path } => teburu_vba::VfsResult::Path(path.clone()),
    })
}

/// Converts a VBA message to wire DTO.
#[must_use]
pub fn message_to_dto(message: &teburu_vba::VbaMessage) -> VbaMessageDto {
    VbaMessageDto {
        prompt: message.prompt.clone(),
        buttons: message.buttons,
        kind: message.kind,
        title: message.title.clone(),
    }
}

/// Converts a wire message DTO to the domain type.
///
/// # Errors
///
/// Returns a wire error for an empty prompt.
pub fn message_from_dto(dto: &VbaMessageDto) -> Result<teburu_vba::VbaMessage, RuntimeWireError> {
    if dto.prompt.is_empty() {
        return Err(invalid("vba message", "prompt cannot be empty"));
    }
    Ok(teburu_vba::VbaMessage {
        prompt: dto.prompt.clone(),
        buttons: dto.buttons,
        kind: dto.kind,
        title: dto.title.clone(),
    })
}

fn file_effect_to_dto(effect: &VbaFileEffect) -> VbaFileEffectDto {
    VbaFileEffectDto {
        kind: match effect.kind {
            VbaFileEffectKind::Write => VbaFileEffectKindDto::Write,
            VbaFileEffectKind::CreateDir => VbaFileEffectKindDto::CreateDir,
            VbaFileEffectKind::Remove => VbaFileEffectKindDto::Remove,
            VbaFileEffectKind::Copy => VbaFileEffectKindDto::Copy,
            VbaFileEffectKind::Rename => VbaFileEffectKindDto::Rename,
        },
        path: effect.path.clone(),
        source: effect.source.clone(),
        bytes: effect.bytes,
    }
}

fn file_effect_from_dto(dto: &VbaFileEffectDto) -> VbaFileEffect {
    VbaFileEffect {
        kind: match dto.kind {
            VbaFileEffectKindDto::Write => VbaFileEffectKind::Write,
            VbaFileEffectKindDto::CreateDir => VbaFileEffectKind::CreateDir,
            VbaFileEffectKindDto::Remove => VbaFileEffectKind::Remove,
            VbaFileEffectKindDto::Copy => VbaFileEffectKind::Copy,
            VbaFileEffectKindDto::Rename => VbaFileEffectKind::Rename,
        },
        path: dto.path.clone(),
        source: dto.source.clone(),
        bytes: dto.bytes,
    }
}

/// Converts a VBA execution event to wire DTO.
pub fn execution_event_to_dto(
    event: &VbaExecutionEvent,
) -> Result<VbaExecutionEventDto, RuntimeWireError> {
    Ok(match event {
        VbaExecutionEvent::Message {
            prompt,
            buttons,
            kind,
            title,
            response,
        } => VbaExecutionEventDto::Message {
            prompt: prompt.clone(),
            buttons: *buttons,
            message_kind: *kind,
            title: title.clone(),
            response: *response,
        },
        VbaExecutionEvent::Prompt {
            prompt,
            title,
            default_value,
        } => VbaExecutionEventDto::Prompt {
            prompt: prompt.clone(),
            title: title.clone(),
            default_value: default_value.clone(),
        },
        VbaExecutionEvent::FormShown { form, spec } => VbaExecutionEventDto::FormShown {
            form: form.clone(),
            spec: form_spec_to_dto(spec)?,
        },
        VbaExecutionEvent::FormResult { form, cancelled } => VbaExecutionEventDto::FormResult {
            form: form.clone(),
            cancelled: *cancelled,
        },
        VbaExecutionEvent::File(effect) => VbaExecutionEventDto::File {
            effect: file_effect_to_dto(effect),
        },
        VbaExecutionEvent::Network(effect) => VbaExecutionEventDto::Network {
            effect: VbaNetworkEffectDto {
                method: effect.method.clone(),
                url: effect.url.clone(),
                final_url: effect.final_url.clone(),
                status: effect.status,
                request_bytes: effect.request_bytes,
                response_bytes: effect.response_bytes,
                redirects: effect.redirects,
            },
        },
        VbaExecutionEvent::EnvironmentLookup { name, found } => {
            VbaExecutionEventDto::EnvironmentLookup {
                name: name.clone(),
                found: *found,
            }
        }
        VbaExecutionEvent::Clipboard { operation, bytes } => VbaExecutionEventDto::Clipboard {
            operation: (*operation).to_string(),
            bytes: u64from(*bytes)?,
        },
        VbaExecutionEvent::FilePicker { selected } => VbaExecutionEventDto::FilePicker {
            selected: selected.clone(),
        },
        VbaExecutionEvent::HostObjectCreated { prog_id } => {
            VbaExecutionEventDto::HostObjectCreated {
                prog_id: prog_id.clone(),
            }
        }
        VbaExecutionEvent::HostControl {
            operation,
            milliseconds,
        } => VbaExecutionEventDto::HostControl {
            operation: (*operation).to_string(),
            milliseconds: *milliseconds,
        },
        VbaExecutionEvent::PolicyDenied { code, detail } => VbaExecutionEventDto::PolicyDenied {
            code: code.clone(),
            detail: detail.clone(),
        },
    })
}

/// Converts a wire execution event to the domain type.
///
/// # Errors
///
/// Returns a wire error for malformed form specs or unknown static operation
/// names from a newer schema.
pub fn execution_event_from_dto(
    dto: &VbaExecutionEventDto,
) -> Result<VbaExecutionEvent, RuntimeWireError> {
    Ok(match dto {
        VbaExecutionEventDto::Message {
            prompt,
            buttons,
            message_kind,
            title,
            response,
        } => VbaExecutionEvent::Message {
            prompt: prompt.clone(),
            buttons: *buttons,
            kind: *message_kind,
            title: title.clone(),
            response: *response,
        },
        VbaExecutionEventDto::Prompt {
            prompt,
            title,
            default_value,
        } => VbaExecutionEvent::Prompt {
            prompt: prompt.clone(),
            title: title.clone(),
            default_value: default_value.clone(),
        },
        VbaExecutionEventDto::FormShown { form, spec } => VbaExecutionEvent::FormShown {
            form: form.clone(),
            spec: Box::new(form_spec_from_dto(spec)?),
        },
        VbaExecutionEventDto::FormResult { form, cancelled } => VbaExecutionEvent::FormResult {
            form: form.clone(),
            cancelled: *cancelled,
        },
        VbaExecutionEventDto::File { effect } => {
            VbaExecutionEvent::File(file_effect_from_dto(effect))
        }
        VbaExecutionEventDto::Network { effect } => {
            VbaExecutionEvent::Network(teburu_vba::NetworkEffect {
                method: effect.method.clone(),
                url: effect.url.clone(),
                final_url: effect.final_url.clone(),
                status: effect.status,
                request_bytes: effect.request_bytes,
                response_bytes: effect.response_bytes,
                redirects: effect.redirects,
            })
        }
        VbaExecutionEventDto::EnvironmentLookup { name, found } => {
            VbaExecutionEvent::EnvironmentLookup {
                name: name.clone(),
                found: *found,
            }
        }
        VbaExecutionEventDto::Clipboard { operation, bytes } => {
            let op = match operation.as_str() {
                "read_text" => "read_text",
                "write_text" => "write_text",
                "read_bytes" => "read_bytes",
                "write_bytes" => "write_bytes",
                other => {
                    return Err(invalid(
                        "vba execution event.clipboard",
                        format!("unknown clipboard operation {other:?}"),
                    ));
                }
            };
            VbaExecutionEvent::Clipboard {
                operation: op,
                bytes: usizefrom("vba execution event.clipboard.bytes", *bytes)?,
            }
        }
        VbaExecutionEventDto::FilePicker { selected } => VbaExecutionEvent::FilePicker {
            selected: selected.clone(),
        },
        VbaExecutionEventDto::HostObjectCreated { prog_id } => {
            VbaExecutionEvent::HostObjectCreated {
                prog_id: prog_id.clone(),
            }
        }
        VbaExecutionEventDto::HostControl {
            operation,
            milliseconds,
        } => {
            let op = match operation.as_str() {
                "doevents" => "doevents",
                "beep" => "beep",
                "wait" => "wait",
                other => {
                    return Err(invalid(
                        "vba execution event.host_control",
                        format!("unknown host-control operation {other:?}"),
                    ));
                }
            };
            VbaExecutionEvent::HostControl {
                operation: op,
                milliseconds: *milliseconds,
            }
        }
        VbaExecutionEventDto::PolicyDenied { code, detail } => VbaExecutionEvent::PolicyDenied {
            code: code.clone(),
            detail: detail.clone(),
        },
    })
}

// ---------------------------------------------------------------------------
// Session snapshot / report
// ---------------------------------------------------------------------------

/// Converts a VBA session state to wire enum.
#[must_use]
pub const fn session_state_to_dto(state: teburu_vba::SessionState) -> VbaSessionStateDto {
    match state {
        teburu_vba::SessionState::Ready => VbaSessionStateDto::Ready,
        teburu_vba::SessionState::InputRequired => VbaSessionStateDto::InputRequired,
        teburu_vba::SessionState::Completed => VbaSessionStateDto::Completed,
        teburu_vba::SessionState::Failed => VbaSessionStateDto::Failed,
        teburu_vba::SessionState::Cancelled => VbaSessionStateDto::Cancelled,
    }
}

/// Converts a wire session state to domain enum.
#[must_use]
pub const fn session_state_from_dto(state: VbaSessionStateDto) -> teburu_vba::SessionState {
    match state {
        VbaSessionStateDto::Ready => teburu_vba::SessionState::Ready,
        VbaSessionStateDto::InputRequired => teburu_vba::SessionState::InputRequired,
        VbaSessionStateDto::Completed => teburu_vba::SessionState::Completed,
        VbaSessionStateDto::Failed => teburu_vba::SessionState::Failed,
        VbaSessionStateDto::Cancelled => teburu_vba::SessionState::Cancelled,
    }
}

/// Converts a workbook event to wire DTO.
#[must_use]
pub fn workbook_event_to_dto(event: &teburu_vba::WorkbookEvent) -> VbaWorkbookEventDto {
    match event {
        teburu_vba::WorkbookEvent::WorkbookOpen => VbaWorkbookEventDto::WorkbookOpen,
        teburu_vba::WorkbookEvent::WorkbookBeforeClose => VbaWorkbookEventDto::WorkbookBeforeClose,
        teburu_vba::WorkbookEvent::WorkbookBeforeSave { save_as_ui } => {
            VbaWorkbookEventDto::WorkbookBeforeSave {
                save_as_ui: *save_as_ui,
            }
        }
        teburu_vba::WorkbookEvent::SheetChange { sheet, range } => {
            VbaWorkbookEventDto::SheetChange {
                sheet: sheet.clone(),
                range: range.to_string(),
            }
        }
        teburu_vba::WorkbookEvent::SheetCalculate { sheet } => {
            VbaWorkbookEventDto::SheetCalculate {
                sheet: sheet.clone(),
            }
        }
        teburu_vba::WorkbookEvent::Application { name } => {
            VbaWorkbookEventDto::Application { name: name.clone() }
        }
        teburu_vba::WorkbookEvent::Custom { name } => {
            VbaWorkbookEventDto::Custom { name: name.clone() }
        }
    }
}

/// Converts a wire workbook event to the domain type.
///
/// # Errors
///
/// Returns a wire error for a non-canonical/invalid range reference.
pub fn workbook_event_from_dto(
    dto: &VbaWorkbookEventDto,
) -> Result<teburu_vba::WorkbookEvent, RuntimeWireError> {
    Ok(match dto {
        VbaWorkbookEventDto::WorkbookOpen => teburu_vba::WorkbookEvent::WorkbookOpen,
        VbaWorkbookEventDto::WorkbookBeforeClose => teburu_vba::WorkbookEvent::WorkbookBeforeClose,
        VbaWorkbookEventDto::WorkbookBeforeSave { save_as_ui } => {
            teburu_vba::WorkbookEvent::WorkbookBeforeSave {
                save_as_ui: *save_as_ui,
            }
        }
        VbaWorkbookEventDto::SheetChange { sheet, range } => {
            let parsed = RangeRef::parse_a1(range).map_err(|error| {
                invalid(
                    "vba workbook event.sheet_change.range",
                    format!("invalid range {range:?}: {error}"),
                )
            })?;
            if parsed.to_string() != *range {
                return Err(invalid(
                    "vba workbook event.sheet_change.range",
                    format!(
                        "range {range:?} is not canonical (expected {:?})",
                        parsed.to_string()
                    ),
                ));
            }
            teburu_vba::WorkbookEvent::SheetChange {
                sheet: sheet.clone(),
                range: parsed,
            }
        }
        VbaWorkbookEventDto::SheetCalculate { sheet } => {
            teburu_vba::WorkbookEvent::SheetCalculate {
                sheet: sheet.clone(),
            }
        }
        VbaWorkbookEventDto::Application { name } => {
            teburu_vba::WorkbookEvent::Application { name: name.clone() }
        }
        VbaWorkbookEventDto::Custom { name } => {
            teburu_vba::WorkbookEvent::Custom { name: name.clone() }
        }
    })
}

/// Converts a snapshot task to wire DTO.
pub fn task_to_dto(
    task: &teburu_vba::SessionTaskSnapshot,
) -> Result<VbaSessionTaskDto, RuntimeWireError> {
    Ok(match task {
        teburu_vba::SessionTaskSnapshot::Procedure { name, args } => VbaSessionTaskDto::Procedure {
            name: name.clone(),
            args: args
                .iter()
                .map(vba_value_to_dto)
                .collect::<Result<Vec<_>, _>>()?,
        },
        teburu_vba::SessionTaskSnapshot::Event { event, args } => VbaSessionTaskDto::Event {
            event: workbook_event_to_dto(event),
            args: args
                .iter()
                .map(vba_value_to_dto)
                .collect::<Result<Vec<_>, _>>()?,
        },
    })
}

/// Converts wire task DTO to domain snapshot task.
///
/// # Errors
///
/// Returns a wire error for invalid values/events.
pub fn task_from_dto(
    dto: &VbaSessionTaskDto,
) -> Result<teburu_vba::SessionTaskSnapshot, RuntimeWireError> {
    Ok(match dto {
        VbaSessionTaskDto::Procedure { name, args } => {
            if name.trim().is_empty() {
                return Err(invalid(
                    "vba session task",
                    "procedure name cannot be empty",
                ));
            }
            teburu_vba::SessionTaskSnapshot::Procedure {
                name: name.clone(),
                args: args
                    .iter()
                    .map(vba_value_from_dto)
                    .collect::<Result<Vec<_>, _>>()?,
            }
        }
        VbaSessionTaskDto::Event { event, args } => teburu_vba::SessionTaskSnapshot::Event {
            event: workbook_event_from_dto(event)?,
            args: args
                .iter()
                .map(vba_value_from_dto)
                .collect::<Result<Vec<_>, _>>()?,
        },
    })
}

/// Converts a journal interaction request to wire DTO.
pub fn interaction_request_to_dto(
    request: &teburu_vba::InteractionRequestSnapshot,
) -> Result<VbaInteractionRequestDto, RuntimeWireError> {
    Ok(match request {
        teburu_vba::InteractionRequestSnapshot::Prompt(request) => {
            VbaInteractionRequestDto::Prompt {
                request: VbaInputRequestDto {
                    prompt: request.prompt.clone(),
                    title: request.title.clone(),
                    default_value: request.default_value.clone(),
                    kind: request.kind,
                },
            }
        }
        teburu_vba::InteractionRequestSnapshot::Message(message) => {
            VbaInteractionRequestDto::Message {
                message: message_to_dto(message),
            }
        }
        teburu_vba::InteractionRequestSnapshot::Capability(request) => {
            VbaInteractionRequestDto::Capability {
                request: capability_request_to_dto(request)?,
            }
        }
        teburu_vba::InteractionRequestSnapshot::Clock => VbaInteractionRequestDto::Clock,
        teburu_vba::InteractionRequestSnapshot::Timer => VbaInteractionRequestDto::Timer,
        teburu_vba::InteractionRequestSnapshot::RandomSeed => VbaInteractionRequestDto::RandomSeed,
    })
}

/// Converts a wire journal request to domain snapshot request.
pub fn interaction_request_from_dto(
    dto: &VbaInteractionRequestDto,
) -> Result<teburu_vba::InteractionRequestSnapshot, RuntimeWireError> {
    interaction_request_from_dto_with_limits(dto, &RuntimeWireLimits::DEFAULT)
}

/// Converts a wire journal interaction request with explicit decode limits.
///
/// # Errors
///
/// Returns a wire error for invalid request data or exceeded limits.
pub fn interaction_request_from_dto_with_limits(
    dto: &VbaInteractionRequestDto,
    limits: &RuntimeWireLimits,
) -> Result<teburu_vba::InteractionRequestSnapshot, RuntimeWireError> {
    Ok(match dto {
        VbaInteractionRequestDto::Prompt { request } => {
            if request.prompt.is_empty() {
                return Err(invalid("vba interaction request", "prompt cannot be empty"));
            }
            teburu_vba::InteractionRequestSnapshot::Prompt(teburu_vba::VbaInputRequest {
                prompt: request.prompt.clone(),
                title: request.title.clone(),
                default_value: request.default_value.clone(),
                kind: request.kind,
            })
        }
        VbaInteractionRequestDto::Message { message } => {
            teburu_vba::InteractionRequestSnapshot::Message(message_from_dto(message)?)
        }
        VbaInteractionRequestDto::Capability { request } => {
            teburu_vba::InteractionRequestSnapshot::Capability(
                capability_request_from_dto_with_limits(request, limits)?,
            )
        }
        VbaInteractionRequestDto::Clock => teburu_vba::InteractionRequestSnapshot::Clock,
        VbaInteractionRequestDto::Timer => teburu_vba::InteractionRequestSnapshot::Timer,
        VbaInteractionRequestDto::RandomSeed => teburu_vba::InteractionRequestSnapshot::RandomSeed,
    })
}

/// Converts a journal outcome to wire DTO.
pub fn journal_outcome_to_dto(
    outcome: &teburu_vba::JournalOutcomeSnapshot,
) -> Result<VbaJournalOutcomeDto, RuntimeWireError> {
    Ok(match outcome {
        teburu_vba::JournalOutcomeSnapshot::Input(value) => VbaJournalOutcomeDto::Input {
            value: value.clone(),
        },
        teburu_vba::JournalOutcomeSnapshot::Message(button) => {
            VbaJournalOutcomeDto::Message { button: *button }
        }
        teburu_vba::JournalOutcomeSnapshot::Capability(result) => {
            VbaJournalOutcomeDto::Capability {
                result: capability_result_to_dto(result)?,
            }
        }
        teburu_vba::JournalOutcomeSnapshot::Clock(value) => VbaJournalOutcomeDto::Clock {
            value: value.map(|v| finite("vba journal.clock", v)).transpose()?,
        },
        teburu_vba::JournalOutcomeSnapshot::Timer(value) => VbaJournalOutcomeDto::Timer {
            value: value.map(|v| finite("vba journal.timer", v)).transpose()?,
        },
        teburu_vba::JournalOutcomeSnapshot::RandomSeed(value) => {
            VbaJournalOutcomeDto::RandomSeed { value: *value }
        }
        teburu_vba::JournalOutcomeSnapshot::Cancelled => VbaJournalOutcomeDto::Cancelled,
        teburu_vba::JournalOutcomeSnapshot::Denied { code, detail } => {
            VbaJournalOutcomeDto::Denied {
                code: code.clone(),
                detail: detail.clone(),
            }
        }
        teburu_vba::JournalOutcomeSnapshot::Timeout { detail } => VbaJournalOutcomeDto::Timeout {
            detail: detail.clone(),
        },
    })
}

/// Converts a wire journal outcome to domain snapshot outcome.
///
/// # Errors
///
/// Returns a wire error for invalid result payloads or non-finite numbers.
pub fn journal_outcome_from_dto(
    dto: &VbaJournalOutcomeDto,
    limits: &RuntimeWireLimits,
) -> Result<teburu_vba::JournalOutcomeSnapshot, RuntimeWireError> {
    Ok(match dto {
        VbaJournalOutcomeDto::Input { value } => {
            teburu_vba::JournalOutcomeSnapshot::Input(value.clone())
        }
        VbaJournalOutcomeDto::Message { button } => {
            teburu_vba::JournalOutcomeSnapshot::Message(*button)
        }
        VbaJournalOutcomeDto::Capability { result } => {
            teburu_vba::JournalOutcomeSnapshot::Capability(capability_result_from_dto_with_limits(
                result, limits,
            )?)
        }
        VbaJournalOutcomeDto::Clock { value } => teburu_vba::JournalOutcomeSnapshot::Clock(
            value.map(|v| finite("vba journal.clock", v)).transpose()?,
        ),
        VbaJournalOutcomeDto::Timer { value } => teburu_vba::JournalOutcomeSnapshot::Timer(
            value.map(|v| finite("vba journal.timer", v)).transpose()?,
        ),
        VbaJournalOutcomeDto::RandomSeed { value } => {
            teburu_vba::JournalOutcomeSnapshot::RandomSeed(*value)
        }
        VbaJournalOutcomeDto::Cancelled => teburu_vba::JournalOutcomeSnapshot::Cancelled,
        VbaJournalOutcomeDto::Denied { code, detail } => {
            teburu_vba::JournalOutcomeSnapshot::Denied {
                code: code.clone(),
                detail: detail.clone(),
            }
        }
        VbaJournalOutcomeDto::Timeout { detail } => teburu_vba::JournalOutcomeSnapshot::Timeout {
            detail: detail.clone(),
        },
    })
}

fn journal_request_matches_outcome(
    request: &VbaInteractionRequestDto,
    outcome: &VbaJournalOutcomeDto,
) -> bool {
    matches!(
        (request, outcome),
        (
            VbaInteractionRequestDto::Prompt { .. },
            VbaJournalOutcomeDto::Input { .. }
        ) | (
            VbaInteractionRequestDto::Prompt { .. },
            VbaJournalOutcomeDto::Denied { .. }
        ) | (
            VbaInteractionRequestDto::Prompt { .. },
            VbaJournalOutcomeDto::Cancelled
        ) | (
            VbaInteractionRequestDto::Prompt { .. },
            VbaJournalOutcomeDto::Timeout { .. }
        ) | (
            VbaInteractionRequestDto::Message { .. },
            VbaJournalOutcomeDto::Message { .. }
        ) | (
            VbaInteractionRequestDto::Message { .. },
            VbaJournalOutcomeDto::Denied { .. }
        ) | (
            VbaInteractionRequestDto::Message { .. },
            VbaJournalOutcomeDto::Cancelled
        ) | (
            VbaInteractionRequestDto::Message { .. },
            VbaJournalOutcomeDto::Timeout { .. }
        ) | (
            VbaInteractionRequestDto::Capability { .. },
            VbaJournalOutcomeDto::Capability { .. }
        ) | (
            VbaInteractionRequestDto::Capability { .. },
            VbaJournalOutcomeDto::Denied { .. }
        ) | (
            VbaInteractionRequestDto::Capability { .. },
            VbaJournalOutcomeDto::Cancelled
        ) | (
            VbaInteractionRequestDto::Capability { .. },
            VbaJournalOutcomeDto::Timeout { .. }
        ) | (
            VbaInteractionRequestDto::Clock,
            VbaJournalOutcomeDto::Clock { .. }
        ) | (
            VbaInteractionRequestDto::Timer,
            VbaJournalOutcomeDto::Timer { .. }
        ) | (
            VbaInteractionRequestDto::RandomSeed,
            VbaJournalOutcomeDto::RandomSeed { .. }
        )
    )
}

/// Converts a journal record to wire DTO.
pub fn journal_record_to_dto(
    record: &teburu_vba::JournalRecordSnapshot,
) -> Result<VbaJournalRecordDto, RuntimeWireError> {
    Ok(VbaJournalRecordDto {
        request: interaction_request_to_dto(&record.request)?,
        outcome: journal_outcome_to_dto(&record.outcome)?,
        events: record
            .events
            .iter()
            .map(execution_event_to_dto)
            .collect::<Result<Vec<_>, _>>()?,
    })
}

/// Converts a wire journal record to domain snapshot record.
pub fn journal_record_from_dto(
    dto: &VbaJournalRecordDto,
    limits: &RuntimeWireLimits,
) -> Result<teburu_vba::JournalRecordSnapshot, RuntimeWireError> {
    if !journal_request_matches_outcome(&dto.request, &dto.outcome) {
        return Err(invalid(
            "vba journal record",
            "journal outcome kind does not match request kind",
        ));
    }
    Ok(teburu_vba::JournalRecordSnapshot {
        request: interaction_request_from_dto_with_limits(&dto.request, limits)?,
        outcome: journal_outcome_from_dto(&dto.outcome, limits)?,
        events: dto
            .events
            .iter()
            .map(execution_event_from_dto)
            .collect::<Result<Vec<_>, _>>()?,
    })
}

fn known_vba_error_code(code: &str) -> Option<&'static str> {
    Some(match code {
        "vba.capability.cancelled" => "vba.capability.cancelled",
        "vba.capability.clipboard_denied" => "vba.capability.clipboard_denied",
        "vba.capability.clock_unavailable" => "vba.capability.clock_unavailable",
        "vba.capability.declined" => "vba.capability.declined",
        "vba.capability.denied" => "vba.capability.denied",
        "vba.capability.environment_unavailable" => "vba.capability.environment_unavailable",
        "vba.capability.external_data_unavailable" => "vba.capability.external_data_unavailable",
        "vba.capability.factory_failed" => "vba.capability.factory_failed",
        "vba.capability.file_attributes_unsupported" => {
            "vba.capability.file_attributes_unsupported"
        }
        "vba.capability.file_handle_unavailable" => "vba.capability.file_handle_unavailable",
        "vba.capability.file_unavailable" => "vba.capability.file_unavailable",
        "vba.capability.form_denied" => "vba.capability.form_denied",
        "vba.capability.form_failed" => "vba.capability.form_failed",
        "vba.capability.form_unavailable" => "vba.capability.form_unavailable",
        "vba.capability.host_control_unavailable" => "vba.capability.host_control_unavailable",
        "vba.capability.http_denied" => "vba.capability.http_denied",
        "vba.capability.input_unavailable" => "vba.capability.input_unavailable",
        "vba.capability.message_unavailable" => "vba.capability.message_unavailable",
        "vba.capability.picker_denied" => "vba.capability.picker_denied",
        "vba.capability.picker_failed" => "vba.capability.picker_failed",
        "vba.capability.reply_mismatch" => "vba.capability.reply_mismatch",
        "vba.capability.timeout" => "vba.capability.timeout",
        "vba.capability.unavailable" => "vba.capability.unavailable",
        "vba.capability.vfs_denied" => "vba.capability.vfs_denied",
        "vba.capability.vfs_unavailable" => "vba.capability.vfs_unavailable",
        "vba.events.depth_limit" => "vba.events.depth_limit",
        "vba.events.handler_limit" => "vba.events.handler_limit",
        "vba.runtime.unsupported_format" => "vba.runtime.unsupported_format",
        "vba.runtime.unsupported_feature" => "vba.runtime.unsupported_feature",
        "vba.runtime.unsupported_host_object" => "vba.runtime.unsupported_host_object",
        "vba.runtime.unsupported_object_member" => "vba.runtime.unsupported_object_member",
        "vba.runtime.failed" => "vba.runtime.failed",
        "vba.runtime.invalid_limits" => "vba.runtime.invalid_limits",
        "vba.object.advanced_filter_unsupported" => "vba.object.advanced_filter_unsupported",
        "vba.object.edit_blocked" => "vba.object.edit_blocked",
        "vba.object.export_unsupported" => "vba.object.export_unsupported",
        "vba.object.evaluation_failed" => "vba.object.evaluation_failed",
        "vba.object.format_condition_type_unsupported" => {
            "vba.object.format_condition_type_unsupported"
        }
        "vba.object.fso_member_unsupported" => "vba.object.fso_member_unsupported",
        "vba.object.invalid_argument" => "vba.object.invalid_argument",
        "vba.object.invalid_reference" => "vba.object.invalid_reference",
        "vba.object.print_unsupported" => "vba.object.print_unsupported",
        "vba.object.r1c1_unsupported" => "vba.object.r1c1_unsupported",
        "vba.object.range_too_large" => "vba.object.range_too_large",
        "vba.object.search_unsupported" => "vba.object.search_unsupported",
        "vba.object.special_cells_unsupported" => "vba.object.special_cells_unsupported",
        "vba.object.unknown_sheet" => "vba.object.unknown_sheet",
        "vba.object.unrepresentable" => "vba.object.unrepresentable",
        "vba.object.unsupported_member" => "vba.object.unsupported_member",
        "vba.object.unsupported_operation" => "vba.object.unsupported_operation",
        "vba.object.worksheet_function_unavailable" => "vba.object.worksheet_function_unavailable",
        "vba.forms.binary_designer_unsupported" => "vba.forms.binary_designer_unsupported",
        "vba.forms.invalid_choice" => "vba.forms.invalid_choice",
        "vba.forms.invalid_field_value" => "vba.forms.invalid_field_value",
        "vba.forms.required_field_missing" => "vba.forms.required_field_missing",
        "vba.forms.response_too_large" => "vba.forms.response_too_large",
        "vba.forms.unknown_field" => "vba.forms.unknown_field",
        "vba.forms.unknown_form" => "vba.forms.unknown_form",
        "vba.network.timeout" => "vba.network.timeout",
        "vba.network.transport_failed" => "vba.network.transport_failed",
        "vba.network.consent_required" => "vba.network.consent_required",
        "vba.network.host_not_allowed" => "vba.network.host_not_allowed",
        "vba.network.invalid_header" => "vba.network.invalid_header",
        "vba.network.invalid_url" => "vba.network.invalid_url",
        "vba.network.method_not_allowed" => "vba.network.method_not_allowed",
        "vba.network.port_not_allowed" => "vba.network.port_not_allowed",
        "vba.network.private_address_blocked" => "vba.network.private_address_blocked",
        "vba.network.rate_limited" => "vba.network.rate_limited",
        "vba.network.request_too_large" => "vba.network.request_too_large",
        "vba.network.response_too_large" => "vba.network.response_too_large",
        "vba.network.scheme_not_allowed" => "vba.network.scheme_not_allowed",
        "vba.network.too_many_headers" => "vba.network.too_many_headers",
        "vba.network.too_many_redirects" => "vba.network.too_many_redirects",
        "vba.network.url_too_long" => "vba.network.url_too_long",
        "vba.vfs.failed" => "vba.vfs.failed",
        "vba.sandbox.com_blocked" => "vba.sandbox.com_blocked",
        "vba.sandbox.createobject_blocked" => "vba.sandbox.createobject_blocked",
        "vba.sandbox.credentials_blocked" => "vba.sandbox.credentials_blocked",
        "vba.sandbox.declare_blocked" => "vba.sandbox.declare_blocked",
        "vba.sandbox.getobject_blocked" => "vba.sandbox.getobject_blocked",
        "vba.sandbox.os_platform_blocked" => "vba.sandbox.os_platform_blocked",
        "vba.sandbox.quit_blocked" => "vba.sandbox.quit_blocked",
        "vba.sandbox.registry_blocked" => "vba.sandbox.registry_blocked",
        "vba.sandbox.shell_blocked" => "vba.sandbox.shell_blocked",
        "vba.sandbox.ui_automation_blocked" => "vba.sandbox.ui_automation_blocked",
        "vba.protocol.capability_mismatch" => "vba.protocol.capability_mismatch",
        "vba.protocol.input_type_mismatch" => "vba.protocol.input_type_mismatch",
        "vba.protocol.invalid_button" => "vba.protocol.invalid_button",
        "vba.protocol.invalid_custom_result" => "vba.protocol.invalid_custom_result",
        "vba.protocol.invalid_form_response" => "vba.protocol.invalid_form_response",
        "vba.protocol.invalid_state" => "vba.protocol.invalid_state",
        "vba.protocol.missing_response" => "vba.protocol.missing_response",
        "vba.protocol.no_task" => "vba.protocol.no_task",
        "vba.protocol.not_attached" => "vba.protocol.not_attached",
        "vba.protocol.unsupported_http_method" => "vba.protocol.unsupported_http_method",
        _ => return None,
    })
}

/// Converts a VBA runtime error to wire DTO.
pub fn runtime_error_to_dto(
    error: &teburu_vba::RuntimeError,
) -> Result<VbaRuntimeErrorDto, RuntimeWireError> {
    Ok(match error {
        teburu_vba::RuntimeError::Vba {
            number,
            description,
            source,
        } => VbaRuntimeErrorDto::Vba {
            number: *number,
            description: description.clone(),
            source: source.clone(),
        },
        teburu_vba::RuntimeError::Denied {
            code,
            construct,
            detail,
        } => VbaRuntimeErrorDto::Denied {
            code: (*code).to_string(),
            construct: construct.clone(),
            detail: detail.clone(),
        },
        teburu_vba::RuntimeError::Unsupported {
            code,
            feature,
            detail,
        } => VbaRuntimeErrorDto::Unsupported {
            code: (*code).to_string(),
            feature: feature.clone(),
            detail: detail.clone(),
        },
        teburu_vba::RuntimeError::UndefinedName { name } => {
            VbaRuntimeErrorDto::UndefinedName { name: name.clone() }
        }
        teburu_vba::RuntimeError::FuelExhausted { limit } => {
            VbaRuntimeErrorDto::FuelExhausted { limit: *limit }
        }
        teburu_vba::RuntimeError::CallDepthExceeded { limit } => {
            VbaRuntimeErrorDto::CallDepthExceeded {
                limit: u64from(*limit)?,
            }
        }
        teburu_vba::RuntimeError::ArrayLimitExceeded { cells, limit } => {
            VbaRuntimeErrorDto::ArrayLimitExceeded {
                cells: u64from(*cells)?,
                limit: u64from(*limit)?,
            }
        }
        teburu_vba::RuntimeError::StringLimitExceeded { bytes, limit } => {
            VbaRuntimeErrorDto::StringLimitExceeded {
                bytes: u64from(*bytes)?,
                limit: u64from(*limit)?,
            }
        }
        teburu_vba::RuntimeError::ObjectLimitExceeded { limit } => {
            VbaRuntimeErrorDto::ObjectLimitExceeded {
                limit: u64from(*limit)?,
            }
        }
        teburu_vba::RuntimeError::Suspended(request) => VbaRuntimeErrorDto::Suspended {
            request: VbaPendingRequestDto {
                id: request.id.clone(),
                kind: match request.kind {
                    teburu_vba::RequestKind::Input => VbaRequestKindDto::Input,
                    teburu_vba::RequestKind::Message => VbaRequestKindDto::Message,
                    teburu_vba::RequestKind::Capability => VbaRequestKindDto::Capability,
                },
                prompt: request.prompt.clone(),
                details: request.details.clone(),
            },
        },
    })
}

/// Converts a wire runtime error DTO to the domain type.
///
/// Unknown future non-catchable diagnostic codes fail closed.
///
/// # Errors
///
/// Returns a wire error for unknown/unsupported static code literals or
/// non-representable integer widths.
pub fn runtime_error_from_dto(
    dto: &VbaRuntimeErrorDto,
) -> Result<teburu_vba::RuntimeError, RuntimeWireError> {
    Ok(match dto {
        VbaRuntimeErrorDto::Vba {
            number,
            description,
            source,
        } => teburu_vba::RuntimeError::Vba {
            number: *number,
            description: description.clone(),
            source: source.clone(),
        },
        VbaRuntimeErrorDto::Denied {
            code,
            construct,
            detail,
        } => teburu_vba::RuntimeError::Denied {
            code: known_vba_error_code(code).ok_or_else(|| {
                invalid(
                    "vba runtime error.denied.code",
                    format!("unknown/unsupported VBA diagnostic code {code:?}"),
                )
            })?,
            construct: construct.clone(),
            detail: detail.clone(),
        },
        VbaRuntimeErrorDto::Unsupported {
            code,
            feature,
            detail,
        } => teburu_vba::RuntimeError::Unsupported {
            code: known_vba_error_code(code).ok_or_else(|| {
                invalid(
                    "vba runtime error.unsupported.code",
                    format!("unknown/unsupported VBA diagnostic code {code:?}"),
                )
            })?,
            feature: feature.clone(),
            detail: detail.clone(),
        },
        VbaRuntimeErrorDto::UndefinedName { name } => {
            teburu_vba::RuntimeError::UndefinedName { name: name.clone() }
        }
        VbaRuntimeErrorDto::FuelExhausted { limit } => {
            teburu_vba::RuntimeError::FuelExhausted { limit: *limit }
        }
        VbaRuntimeErrorDto::CallDepthExceeded { limit } => {
            teburu_vba::RuntimeError::CallDepthExceeded {
                limit: usizefrom("vba runtime error.call_depth", *limit)?,
            }
        }
        VbaRuntimeErrorDto::ArrayLimitExceeded { cells, limit } => {
            teburu_vba::RuntimeError::ArrayLimitExceeded {
                cells: usizefrom("vba runtime error.array.cells", *cells)?,
                limit: usizefrom("vba runtime error.array.limit", *limit)?,
            }
        }
        VbaRuntimeErrorDto::StringLimitExceeded { bytes, limit } => {
            teburu_vba::RuntimeError::StringLimitExceeded {
                bytes: usizefrom("vba runtime error.string.bytes", *bytes)?,
                limit: usizefrom("vba runtime error.string.limit", *limit)?,
            }
        }
        VbaRuntimeErrorDto::ObjectLimitExceeded { limit } => {
            teburu_vba::RuntimeError::ObjectLimitExceeded {
                limit: usizefrom("vba runtime error.object.limit", *limit)?,
            }
        }
        VbaRuntimeErrorDto::Suspended { request } => {
            if request.id.is_empty() {
                return Err(invalid(
                    "vba runtime error.suspended",
                    "request id cannot be empty",
                ));
            }
            teburu_vba::RuntimeError::Suspended(teburu_vba::PendingRequest::new(
                request.id.clone(),
                match request.kind {
                    VbaRequestKindDto::Input => teburu_vba::RequestKind::Input,
                    VbaRequestKindDto::Message => teburu_vba::RequestKind::Message,
                    VbaRequestKindDto::Capability => teburu_vba::RequestKind::Capability,
                },
                request.prompt.clone(),
                request.details.clone(),
            ))
        }
    })
}

/// Converts a VBA execution report to wire DTO.
pub fn execution_report_to_dto(
    report: &VbaExecutionReport,
) -> Result<VbaExecutionReportDto, RuntimeWireError> {
    let diagnostics = teburu_vba::report_diagnostics(report);
    Ok(VbaExecutionReportDto {
        state: session_state_to_dto(report.state),
        result: report.result.as_ref().map(vba_value_to_dto).transpose()?,
        error: report
            .error
            .as_ref()
            .map(runtime_error_to_dto)
            .transpose()?,
        steps: report.steps,
        events: report
            .events
            .iter()
            .map(execution_event_to_dto)
            .collect::<Result<Vec<_>, _>>()?,
        pending: report
            .pending
            .as_ref()
            .map(pending_interaction_to_dto)
            .transpose()?,
        resumes: u64from(report.resumes)?,
        diagnostics: diagnostics
            .iter()
            .map(diagnostic_dto)
            .collect::<Result<Vec<_>, _>>()?,
    })
}

/// Converts a wire execution report DTO to the domain type.
///
/// # Errors
///
/// Returns a wire error for invalid/unsupported embedded values.
pub fn execution_report_from_dto(
    dto: &VbaExecutionReportDto,
    limits: &RuntimeWireLimits,
) -> Result<VbaExecutionReport, RuntimeWireError> {
    let state = session_state_from_dto(dto.state);
    if state == teburu_vba::SessionState::InputRequired && dto.pending.is_none() {
        return Err(invalid(
            "vba execution report",
            "waiting report has no pending interaction",
        ));
    }
    if state != teburu_vba::SessionState::InputRequired && dto.pending.is_some() {
        return Err(invalid(
            "vba execution report",
            "non-waiting report carries a pending interaction",
        ));
    }
    // Validate diagnostics decode even though they are derived data.
    for diagnostic in &dto.diagnostics {
        let _ = diagnostic_domain(diagnostic)?;
    }
    let _ = limits;
    Ok(VbaExecutionReport {
        state,
        result: dto.result.as_ref().map(vba_value_from_dto).transpose()?,
        error: dto.error.as_ref().map(runtime_error_from_dto).transpose()?,
        steps: dto.steps,
        events: dto
            .events
            .iter()
            .map(execution_event_from_dto)
            .collect::<Result<Vec<_>, _>>()?,
        pending: dto
            .pending
            .as_ref()
            .map(|pending| pending_interaction_from_dto_with_limits(pending, limits))
            .transpose()?,
        resumes: usizefrom("vba execution report.resumes", dto.resumes)?,
    })
}

/// Converts an exported session state snapshot to wire DTO with its effective
/// limits/host configuration.
///
/// # Errors
///
/// Returns a wire error for non-finite values, invalid limits, or malformed
/// protocol payloads.
pub fn session_snapshot_to_dto(
    snapshot: &teburu_vba::SessionStateSnapshot,
    execution_limits: &VbaExecutionLimits,
    event_limits: &VbaEventLimits,
    host: &DeferAllHost,
    max_resumes: usize,
) -> Result<VbaSessionSnapshotDto, RuntimeWireError> {
    Ok(VbaSessionSnapshotDto {
        schema: super::SESSION_SNAPSHOT_SCHEMA_ID.to_string(),
        schema_version: super::VBA_SCHEMA_VERSION,
        state: session_state_to_dto(snapshot.state),
        task: snapshot.task.as_ref().map(task_to_dto).transpose()?,
        journal: snapshot
            .journal
            .iter()
            .map(journal_record_to_dto)
            .collect::<Result<Vec<_>, _>>()?,
        pending: snapshot
            .pending
            .as_ref()
            .map(pending_interaction_to_dto)
            .transpose()?,
        recorded_steps: snapshot.recorded_steps,
        resumes: u64from(snapshot.resumes)?,
        report: execution_report_to_dto(&snapshot.report)?,
        execution_limits: execution_limits_to_dto(execution_limits)?,
        event_limits: event_limits_to_dto(event_limits)?,
        host: host_config_to_dto(host)?,
        max_resumes: u64from(max_resumes)?,
    })
}

/// Converts a wire session snapshot DTO to the domain snapshot state.
///
/// # Errors
///
/// Returns a wire error for inconsistent state/pending/report couplings or
/// invalid protocol payloads.
pub fn session_snapshot_from_dto(
    dto: &VbaSessionSnapshotDto,
    limits: &RuntimeWireLimits,
) -> Result<teburu_vba::SessionStateSnapshot, RuntimeWireError> {
    let _ = execution_limits_from_dto(&dto.execution_limits)?;
    let _ = event_limits_from_dto(&dto.event_limits)?;
    let _ = host_config_from_dto(&dto.host)?;
    let state = session_state_from_dto(dto.state);
    if dto.state == VbaSessionStateDto::InputRequired && dto.pending.is_none() {
        return Err(invalid(
            "vba session snapshot",
            "waiting snapshot has no pending interaction",
        ));
    }
    if dto.state != VbaSessionStateDto::InputRequired && dto.pending.is_some() {
        return Err(invalid(
            "vba session snapshot",
            "non-waiting snapshot carries a pending interaction",
        ));
    }
    if dto.report.state != dto.state {
        return Err(invalid(
            "vba session snapshot",
            "report state does not match snapshot state",
        ));
    }
    if let Some(pending) = &dto.pending
        && pending.id != pending.summary.id
    {
        return Err(invalid(
            "vba session snapshot",
            "pending interaction id does not match summary id",
        ));
    }
    Ok(teburu_vba::SessionStateSnapshot {
        state,
        task: dto.task.as_ref().map(task_from_dto).transpose()?,
        journal: dto
            .journal
            .iter()
            .map(|record| journal_record_from_dto(record, limits))
            .collect::<Result<Vec<_>, _>>()?,
        pending: dto
            .pending
            .as_ref()
            .map(|pending| pending_interaction_from_dto_with_limits(pending, limits))
            .transpose()?,
        recorded_steps: dto.recorded_steps,
        resumes: usizefrom("vba session snapshot.resumes", dto.resumes)?,
        report: execution_report_from_dto(&dto.report, limits)?,
    })
}

// ---------------------------------------------------------------------------
// Inventory conversion
// ---------------------------------------------------------------------------

fn module_kind_to_dto(kind: teburu_vba::ModuleKind) -> VbaModuleKindDto {
    match kind {
        teburu_vba::ModuleKind::Standard => VbaModuleKindDto::Standard,
        teburu_vba::ModuleKind::Class => VbaModuleKindDto::Class,
        teburu_vba::ModuleKind::Document => VbaModuleKindDto::Document,
        teburu_vba::ModuleKind::Form => VbaModuleKindDto::Form,
    }
}

fn module_kind_from_dto(kind: VbaModuleKindDto) -> teburu_vba::ModuleKind {
    match kind {
        VbaModuleKindDto::Standard => teburu_vba::ModuleKind::Standard,
        VbaModuleKindDto::Class => teburu_vba::ModuleKind::Class,
        VbaModuleKindDto::Document => teburu_vba::ModuleKind::Document,
        VbaModuleKindDto::Form => teburu_vba::ModuleKind::Form,
    }
}

fn procedure_kind_to_dto(kind: ProcedureKind) -> VbaProcedureKindDto {
    match kind {
        ProcedureKind::Sub => VbaProcedureKindDto::Sub,
        ProcedureKind::Function => VbaProcedureKindDto::Function,
        ProcedureKind::PropertyGet => VbaProcedureKindDto::PropertyGet,
        ProcedureKind::PropertyLet => VbaProcedureKindDto::PropertyLet,
        ProcedureKind::PropertySet => VbaProcedureKindDto::PropertySet,
        ProcedureKind::Event => VbaProcedureKindDto::Event,
    }
}

fn procedure_kind_from_dto(kind: VbaProcedureKindDto) -> ProcedureKind {
    match kind {
        VbaProcedureKindDto::Sub => ProcedureKind::Sub,
        VbaProcedureKindDto::Function => ProcedureKind::Function,
        VbaProcedureKindDto::PropertyGet => ProcedureKind::PropertyGet,
        VbaProcedureKindDto::PropertyLet => ProcedureKind::PropertyLet,
        VbaProcedureKindDto::PropertySet => ProcedureKind::PropertySet,
        VbaProcedureKindDto::Event => ProcedureKind::Event,
    }
}

fn visibility_to_dto(visibility: teburu_vba::Visibility) -> VbaVisibilityDto {
    match visibility {
        teburu_vba::Visibility::Public => VbaVisibilityDto::Public,
        teburu_vba::Visibility::Private => VbaVisibilityDto::Private,
        teburu_vba::Visibility::Friend => VbaVisibilityDto::Friend,
    }
}

fn visibility_from_dto(visibility: VbaVisibilityDto) -> teburu_vba::Visibility {
    match visibility {
        VbaVisibilityDto::Public => teburu_vba::Visibility::Public,
        VbaVisibilityDto::Private => teburu_vba::Visibility::Private,
        VbaVisibilityDto::Friend => teburu_vba::Visibility::Friend,
    }
}

fn pass_mode_to_dto(mode: Option<teburu_vba::PassMode>) -> Option<VbaPassModeDto> {
    mode.map(|mode| match mode {
        teburu_vba::PassMode::ByVal => VbaPassModeDto::ByVal,
        teburu_vba::PassMode::ByRef => VbaPassModeDto::ByRef,
    })
}

fn pass_mode_from_dto(mode: Option<VbaPassModeDto>) -> Option<teburu_vba::PassMode> {
    mode.map(|mode| match mode {
        VbaPassModeDto::ByVal => teburu_vba::PassMode::ByVal,
        VbaPassModeDto::ByRef => teburu_vba::PassMode::ByRef,
    })
}

fn parameter_to_dto(parameter: &teburu_vba::VbaParameterInfo) -> VbaParameterInfoDto {
    VbaParameterInfoDto {
        name: parameter.name.clone(),
        pass_mode: pass_mode_to_dto(parameter.pass_mode),
        optional: parameter.optional,
        param_array: parameter.param_array,
        is_array: parameter.is_array,
        type_name: parameter.type_name.clone(),
    }
}

fn parameter_from_dto(dto: &VbaParameterInfoDto) -> teburu_vba::VbaParameterInfo {
    teburu_vba::VbaParameterInfo {
        name: dto.name.clone(),
        pass_mode: pass_mode_from_dto(dto.pass_mode),
        optional: dto.optional,
        param_array: dto.param_array,
        is_array: dto.is_array,
        type_name: dto.type_name.clone(),
    }
}

fn procedure_to_dto(
    procedure: &teburu_vba::VbaProcedureInfo,
) -> Result<VbaProcedureInfoDto, RuntimeWireError> {
    Ok(VbaProcedureInfoDto {
        module: procedure.module.clone(),
        name: procedure.name.clone(),
        qualified_name: procedure.qualified_name.clone(),
        kind: procedure_kind_to_dto(procedure.kind),
        visibility: visibility_to_dto(procedure.visibility),
        is_macro: procedure.is_macro,
        is_udf: procedure.is_udf,
        is_event_procedure: procedure.is_event_procedure,
        parameters: procedure.parameters.iter().map(parameter_to_dto).collect(),
        return_type: procedure.return_type.clone(),
        start_line: procedure.start_line,
    })
}

fn procedure_from_dto(dto: &VbaProcedureInfoDto) -> teburu_vba::VbaProcedureInfo {
    teburu_vba::VbaProcedureInfo {
        module: dto.module.clone(),
        name: dto.name.clone(),
        qualified_name: dto.qualified_name.clone(),
        kind: procedure_kind_from_dto(dto.kind),
        visibility: visibility_from_dto(dto.visibility),
        is_macro: dto.is_macro,
        is_udf: dto.is_udf,
        is_event_procedure: dto.is_event_procedure,
        parameters: dto.parameters.iter().map(parameter_from_dto).collect(),
        return_type: dto.return_type.clone(),
        start_line: dto.start_line,
    }
}

/// Converts a VBA inventory to wire DTO.
pub fn inventory_to_dto(
    inventory: &teburu_vba::VbaInventory,
) -> Result<VbaInventoryDto, RuntimeWireError> {
    let procedures = inventory
        .procedures
        .iter()
        .map(procedure_to_dto)
        .collect::<Result<Vec<_>, _>>()?;
    let macros = inventory
        .macros
        .iter()
        .map(procedure_to_dto)
        .collect::<Result<Vec<_>, _>>()?;
    let udfs = inventory
        .udfs
        .iter()
        .map(procedure_to_dto)
        .collect::<Result<Vec<_>, _>>()?;
    let modules = inventory
        .modules
        .iter()
        .map(|module| {
            Ok(VbaModuleInfoDto {
                name: module.name.clone(),
                kind: module_kind_to_dto(module.kind),
                procedure_count: u64from(module.procedure_count)?,
                variables: module.variables.clone(),
                constants: module.constants.clone(),
                types: module.types.clone(),
                enums: module.enums.clone(),
            })
        })
        .collect::<Result<Vec<_>, RuntimeWireError>>()?;
    let event_procedures = inventory
        .event_procedures
        .iter()
        .map(|event| VbaEventProcedureInfoDto {
            module: event.module.clone(),
            module_kind: module_kind_to_dto(event.module_kind),
            name: event.name.clone(),
            object_name: event.object_name.clone(),
            event_name: event.event_name.clone(),
            parameters: event.parameters.iter().map(parameter_to_dto).collect(),
        })
        .collect::<Vec<_>>();
    let forms = inventory
        .forms
        .iter()
        .map(|form| {
            Ok(VbaFormInfoDto {
                name: form.name.clone(),
                spec: form_spec_to_dto(&form.spec)?,
            })
        })
        .collect::<Result<Vec<_>, RuntimeWireError>>()?;
    let warnings = inventory
        .warnings
        .iter()
        .map(|warning| VbaWarningInfoDto {
            code: warning.code.clone(),
            message: warning.message.clone(),
            offset: warning.offset,
        })
        .collect::<Vec<_>>();
    let diagnostics = inventory
        .diagnostics
        .iter()
        .map(|diagnostic| VbaDiagnosticInfoDto {
            code: diagnostic.code.clone(),
            severity: match diagnostic.severity {
                teburu_vba::VbaDiagnosticSeverity::Error => VbaDiagnosticSeverityDto::Error,
                teburu_vba::VbaDiagnosticSeverity::Warning => VbaDiagnosticSeverityDto::Warning,
                teburu_vba::VbaDiagnosticSeverity::Info => VbaDiagnosticSeverityDto::Info,
            },
            message: diagnostic.message.clone(),
            module: diagnostic.module.clone(),
            procedure: diagnostic.procedure.clone(),
            line: diagnostic.line,
            column: diagnostic.column,
        })
        .collect::<Vec<_>>();
    let summary = VbaInventorySummaryDto {
        module_count: u64from(modules.len())?,
        procedure_count: u64from(procedures.len())?,
        macro_count: u64from(macros.len())?,
        udf_count: u64from(udfs.len())?,
        event_procedure_count: u64from(event_procedures.len())?,
        form_count: u64from(forms.len())?,
        warning_count: u64from(warnings.len())?,
        error_diagnostic_count: u64from(
            diagnostics
                .iter()
                .filter(|d| matches!(d.severity, VbaDiagnosticSeverityDto::Error))
                .count(),
        )?,
        warning_diagnostic_count: u64from(
            diagnostics
                .iter()
                .filter(|d| matches!(d.severity, VbaDiagnosticSeverityDto::Warning))
                .count(),
        )?,
    };
    Ok(VbaInventoryDto {
        schema: super::INVENTORY_SCHEMA_ID.to_string(),
        schema_version: super::VBA_SCHEMA_VERSION,
        project_name: inventory.project_name.clone(),
        codepage: inventory.codepage,
        protected: inventory.protected,
        executable: inventory.executable,
        summary,
        modules,
        procedures,
        macros,
        udfs,
        event_procedures,
        forms,
        warnings,
        diagnostics,
    })
}

/// Converts a wire inventory DTO to the domain inventory.
///
/// # Errors
///
/// Returns a wire error when summary counts or form specs are inconsistent.
pub fn inventory_from_dto(
    dto: &VbaInventoryDto,
) -> Result<teburu_vba::VbaInventory, RuntimeWireError> {
    let procedures = dto
        .procedures
        .iter()
        .map(procedure_from_dto)
        .collect::<Vec<_>>();
    let macros = dto
        .macros
        .iter()
        .map(procedure_from_dto)
        .collect::<Vec<_>>();
    let udfs = dto.udfs.iter().map(procedure_from_dto).collect::<Vec<_>>();
    let summary = &dto.summary;
    let expected = [
        ("module_count", dto.modules.len(), summary.module_count),
        (
            "procedure_count",
            dto.procedures.len(),
            summary.procedure_count,
        ),
        ("macro_count", dto.macros.len(), summary.macro_count),
        ("udf_count", dto.udfs.len(), summary.udf_count),
        (
            "event_procedure_count",
            dto.event_procedures.len(),
            summary.event_procedure_count,
        ),
        ("form_count", dto.forms.len(), summary.form_count),
        ("warning_count", dto.warnings.len(), summary.warning_count),
        (
            "error_diagnostic_count",
            dto.diagnostics
                .iter()
                .filter(|d| matches!(d.severity, VbaDiagnosticSeverityDto::Error))
                .count(),
            summary.error_diagnostic_count,
        ),
        (
            "warning_diagnostic_count",
            dto.diagnostics
                .iter()
                .filter(|d| matches!(d.severity, VbaDiagnosticSeverityDto::Warning))
                .count(),
            summary.warning_diagnostic_count,
        ),
    ];
    for (name, actual, declared) in expected {
        if u64from(actual)? != declared {
            return Err(invalid(
                "vba inventory summary",
                format!("summary.{name}={declared} does not match actual count {actual}"),
            ));
        }
    }
    Ok(teburu_vba::VbaInventory {
        project_name: dto.project_name.clone(),
        codepage: dto.codepage,
        protected: dto.protected,
        executable: dto.executable,
        modules: dto
            .modules
            .iter()
            .map(|module| {
                Ok(teburu_vba::VbaModuleInfo {
                    name: module.name.clone(),
                    kind: module_kind_from_dto(module.kind),
                    procedure_count: usizefrom(
                        "vba inventory.module.procedure_count",
                        module.procedure_count,
                    )?,
                    variables: module.variables.clone(),
                    constants: module.constants.clone(),
                    types: module.types.clone(),
                    enums: module.enums.clone(),
                })
            })
            .collect::<Result<Vec<_>, RuntimeWireError>>()?,
        procedures,
        macros,
        udfs,
        event_procedures: dto
            .event_procedures
            .iter()
            .map(|event| teburu_vba::VbaEventProcedureInfo {
                module: event.module.clone(),
                module_kind: module_kind_from_dto(event.module_kind),
                name: event.name.clone(),
                object_name: event.object_name.clone(),
                event_name: event.event_name.clone(),
                parameters: event.parameters.iter().map(parameter_from_dto).collect(),
            })
            .collect(),
        forms: dto
            .forms
            .iter()
            .map(|form| {
                Ok(teburu_vba::VbaFormInfo {
                    name: form.name.clone(),
                    spec: form_spec_from_dto(&form.spec)?,
                })
            })
            .collect::<Result<Vec<_>, RuntimeWireError>>()?,
        warnings: dto
            .warnings
            .iter()
            .map(|warning| teburu_vba::VbaWarningInfo {
                code: warning.code.clone(),
                message: warning.message.clone(),
                offset: warning.offset,
            })
            .collect(),
        diagnostics: dto
            .diagnostics
            .iter()
            .map(|diagnostic| teburu_vba::VbaDiagnosticInfo {
                code: diagnostic.code.clone(),
                severity: match diagnostic.severity {
                    VbaDiagnosticSeverityDto::Error => teburu_vba::VbaDiagnosticSeverity::Error,
                    VbaDiagnosticSeverityDto::Warning => teburu_vba::VbaDiagnosticSeverity::Warning,
                    VbaDiagnosticSeverityDto::Info => teburu_vba::VbaDiagnosticSeverity::Info,
                },
                message: diagnostic.message.clone(),
                module: diagnostic.module.clone(),
                procedure: diagnostic.procedure.clone(),
                line: diagnostic.line,
                column: diagnostic.column,
            })
            .collect(),
    })
}
