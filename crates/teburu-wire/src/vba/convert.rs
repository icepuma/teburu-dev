//! Explicit validated conversions between VBA domain types and wire DTOs.

mod capabilities;
mod execution;
mod interaction;
mod inventory;
mod journal;
mod limits;
mod reports;
mod transport;

pub use capabilities::{
    capability_request_from_dto, capability_request_from_dto_with_limits, capability_request_to_dto,
};
pub use execution::{
    execution_event_from_dto, execution_event_to_dto, session_state_from_dto, session_state_to_dto,
    workbook_event_from_dto, workbook_event_to_dto,
};
use interaction::{form_response_from_dto, form_response_to_dto};
pub use interaction::{
    form_spec_from_dto, form_spec_to_dto, interaction_reply_from_dto,
    interaction_reply_from_dto_with_limits, interaction_reply_to_dto, pending_interaction_from_dto,
    pending_interaction_from_dto_with_limits, pending_interaction_to_dto,
};
pub use inventory::{inventory_from_dto, inventory_to_dto};
pub use journal::{
    interaction_request_from_dto, interaction_request_from_dto_with_limits,
    interaction_request_to_dto, journal_outcome_from_dto, journal_outcome_to_dto,
    journal_record_from_dto, journal_record_to_dto, runtime_error_from_dto, runtime_error_to_dto,
    task_from_dto, task_to_dto,
};
pub use limits::{
    event_limits_from_dto, event_limits_to_dto, execution_limits_from_dto, execution_limits_to_dto,
    host_config_from_dto, host_config_to_dto,
};
pub use reports::{
    execution_report_from_dto, execution_report_to_dto, session_snapshot_from_dto,
    session_snapshot_to_dto,
};
pub use transport::{
    capability_result_from_dto, capability_result_from_dto_with_limits, capability_result_to_dto,
    message_from_dto, message_to_dto,
};
use transport::{
    clipboard_operation_from_dto, clipboard_operation_to_dto, file_effect_from_dto,
    file_effect_to_dto, file_picker_from_dto, file_picker_to_dto, host_control_from_dto,
    host_control_to_dto, http_request_from_dto, http_request_to_dto, validate_vfs_path,
};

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
                .map_or_else(|| "Nothing".to_string(), teburu_vba::ObjectRef::describe),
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
