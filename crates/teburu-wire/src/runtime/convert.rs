//! Explicit validated conversions between runtime domain types and wire DTOs.

mod bindings;
mod capabilities;
mod reports;
mod requests;
mod session;
mod values;

pub(crate) use bindings::{manifest_from_dto, manifest_to_dto};
pub(crate) use capabilities::{
    capability_request_from_dto, capability_request_to_dto, capability_result_from_dto,
    capability_result_to_dto,
};
pub(crate) use reports::{
    error_analysis_from_dto, error_analysis_to_dto, error_explanation_from_dto,
    error_explanation_to_dto, validation_report_from_dto, validation_report_to_dto,
};
pub(crate) use requests::{
    form_spec_from_dto, form_spec_to_dto, input_request_from_dto, input_request_to_dto,
    input_response_from_dto, input_response_to_dto, input_spec_from_dto, input_spec_to_dto,
    message_event_from_dto, message_event_to_dto,
};
pub(crate) use session::{
    input_values_document_to_cells, input_values_document_to_named, input_values_validate,
    session_export_from_dto, session_export_to_dto, session_snapshot_capture,
    session_snapshot_validate, session_summary_capture, session_summary_validate,
};
pub(crate) use values::{
    constraints_from_dto, input_value_from_dto, input_value_to_dto, output_value_from_dto,
    output_value_to_dto, target_from_dto, target_to_dto,
};
use values::{normalize_zero, overwrite_from_dto, overwrite_to_dto};

use std::collections::BTreeMap;

use teburu_core::address::{CellAddr, RangeRef};
use teburu_core::date::{CivilDate, CivilTime, DateSystem};
use teburu_core::diagnostic::{Diagnostic, Severity};
use teburu_core::ids::SheetId;
use teburu_core::limits::Limits;
use teburu_core::value::ExcelError;
use teburu_runtime::binding::{
    BINDING_MANIFEST_VERSION, BindingConstraints, BindingManifest, BindingShape, BindingTarget,
    BindingType, InputBinding, OutputBinding, OverwritePolicy, TableRegionKind,
    validate_manifest_structure,
};
use teburu_runtime::errors::ConversionError;
use teburu_runtime::request::{
    CapabilityKind, CapabilityPolicy, CapabilityRequest, CapabilityResult, ClipboardOperation,
    FormFieldSpec, FormSpec, HttpMethod, HttpRequestSpec, HttpResponse, InputKind, InputRequest,
    InputResponse, InputSpec, MessageButton, MessageEvent, MessageIcon, RequestId, VfsOperation,
    VfsResult,
};
use teburu_runtime::runtime::{SessionExport, SessionState, WorkbookRuntime};
use teburu_runtime::validation::{
    CellLocation, ErrorAnalysis, ErrorCell, ErrorExplanation, ErrorKind, ErrorRootCause,
    ErrorTarget, OutputErrorState, ValidationMode, ValidationPolicy, ValidationReport,
    ValidationSummary,
};
use teburu_runtime::value::{BlobValue, InputValue, Matrix, OutputValue};

use super::dto::{
    BindingConstraintsDto, BindingManifestDto, BindingShapeDto, BindingTargetDto, BindingTypeDto,
    CapabilityKindDto, CapabilityPolicyDto, CapabilityRequestDto, CapabilityResultDto,
    CellLocationDto, ClipboardOperationDto, DiagnosticDto, DirectCellInputDto, ErrorAnalysisDto,
    ErrorCellDto, ErrorExplanationDto, ErrorKindDto, ErrorRootCauseDto, ErrorTargetDto,
    FormFieldSpecDto, FormSpecDto, HttpMethodDto, HttpRequestSpecDto, HttpResponseDto,
    InputBindingDto, InputKindDto, InputRequestDto, InputResponseDto, InputSpecDto, InputValueDto,
    InputValuesDocumentDto, MessageButtonDto, MessageEventDto, MessageIconDto, OutputBindingDto,
    OutputErrorStateDto, OutputValueDto, OverwritePolicyDto, SessionExportDto, SessionSnapshotDto,
    SessionStateDto, SessionSummaryDto, SeverityDto, TableRegionKindDto, ValidationModeDto,
    ValidationPolicyDto, ValidationReportDto, ValidationSummaryDto, VfsOperationDto, VfsResultDto,
};
use super::error::RuntimeWireError;
use super::{
    RuntimeWireLimits, SESSION_EXPORT_SCHEMA_ID, SESSION_SNAPSHOT_SCHEMA_ID,
    SESSION_SUMMARY_SCHEMA_ID, VALIDATION_SCHEMA_ID,
};
use crate::base64::{decode_with_limits, encode};
use crate::bundle::convert::{
    diagnostic_from_dto as bundle_diagnostic_from_dto,
    diagnostic_to_dto as bundle_diagnostic_to_dto,
};

fn conversion_error(context: &'static str, error: &ConversionError) -> RuntimeWireError {
    RuntimeWireError::invalid(context, error.to_string())
}

fn encode_bytes_base64(context: &'static str, bytes: &[u8]) -> String {
    let _ = context;
    encode(bytes)
}

fn decode_bytes_base64(
    context: &'static str,
    encoded: &str,
    limits: &RuntimeWireLimits,
) -> Result<Vec<u8>, RuntimeWireError> {
    decode_with_limits(encoded, &limits.base64)
        .map_err(|source| RuntimeWireError::Base64 { context, source })
}

fn parse_canonical_cell(context: &'static str, text: &str) -> Result<CellAddr, RuntimeWireError> {
    let addr = CellAddr::parse_a1(text).map_err(|error| {
        RuntimeWireError::invalid(context, format!("invalid cell {text:?}: {error}"))
    })?;
    if addr.to_a1() != text {
        return Err(RuntimeWireError::invalid(
            context,
            format!(
                "cell address {text:?} is not canonical (expected {:?})",
                addr.to_a1()
            ),
        ));
    }
    Ok(addr)
}

fn parse_canonical_range(context: &'static str, text: &str) -> Result<RangeRef, RuntimeWireError> {
    let range = RangeRef::parse_a1(text).map_err(|error| {
        RuntimeWireError::invalid(context, format!("invalid range {text:?}: {error}"))
    })?;
    let canonical = range.to_string();
    if canonical != text {
        return Err(RuntimeWireError::invalid(
            context,
            format!("range {text:?} is not canonical (expected {canonical:?})"),
        ));
    }
    Ok(range)
}

fn diagnostic_to_dto(diagnostic: &Diagnostic) -> Result<DiagnosticDto, RuntimeWireError> {
    bundle_diagnostic_to_dto(diagnostic).map_err(|error| {
        RuntimeWireError::invalid(
            "diagnostic",
            format!("failed to encode diagnostic: {error}"),
        )
    })
}

fn diagnostic_from_dto(dto: &DiagnosticDto) -> Result<Diagnostic, RuntimeWireError> {
    bundle_diagnostic_from_dto(dto).map_err(|error| {
        RuntimeWireError::invalid("diagnostic", format!("invalid diagnostic: {error}"))
    })
}

fn diagnostics_to_dto(diagnostics: &[Diagnostic]) -> Result<Vec<DiagnosticDto>, RuntimeWireError> {
    diagnostics.iter().map(diagnostic_to_dto).collect()
}

fn diagnostics_from_dto(
    diagnostics: &[DiagnosticDto],
) -> Result<Vec<Diagnostic>, RuntimeWireError> {
    diagnostics.iter().map(diagnostic_from_dto).collect()
}

/// Converts a binding type to its wire DTO.
pub(crate) fn binding_type_to_dto(value: &BindingType) -> BindingTypeDto {
    match value {
        BindingType::Number => BindingTypeDto::Number,
        BindingType::Integer => BindingTypeDto::Integer,
        BindingType::Bool => BindingTypeDto::Bool,
        BindingType::Text => BindingTypeDto::Text,
        BindingType::Date => BindingTypeDto::Date,
        BindingType::Any => BindingTypeDto::Any,
        BindingType::Matrix(inner) => BindingTypeDto::Matrix {
            element: Box::new(binding_type_to_dto(inner)),
        },
    }
}

/// Converts a wire binding type DTO to the domain type.
pub(crate) fn binding_type_from_dto(dto: &BindingTypeDto) -> BindingType {
    match dto {
        BindingTypeDto::Number => BindingType::Number,
        BindingTypeDto::Integer => BindingType::Integer,
        BindingTypeDto::Bool => BindingType::Bool,
        BindingTypeDto::Text => BindingType::Text,
        BindingTypeDto::Date => BindingType::Date,
        BindingTypeDto::Any => BindingType::Any,
        BindingTypeDto::Matrix { element } => {
            BindingType::Matrix(Box::new(binding_type_from_dto(element)))
        }
    }
}

/// Converts a binding shape to its wire DTO.
pub(crate) fn binding_shape_to_dto(shape: BindingShape) -> BindingShapeDto {
    match shape {
        BindingShape::Scalar => BindingShapeDto::Scalar,
        BindingShape::Matrix { rows, cols } => BindingShapeDto::Matrix { rows, cols },
    }
}

/// Converts a wire binding shape DTO to the domain type.
pub(crate) fn binding_shape_from_dto(dto: &BindingShapeDto) -> BindingShape {
    match dto {
        BindingShapeDto::Scalar => BindingShape::Scalar,
        BindingShapeDto::Matrix { rows, cols } => BindingShape::Matrix {
            rows: *rows,
            cols: *cols,
        },
    }
}

fn length_to_u64(context: &'static str, value: usize) -> Result<u64, RuntimeWireError> {
    u64::try_from(value)
        .map_err(|_| RuntimeWireError::invalid(context, "length does not fit in u64"))
}

fn length_from_u64(context: &'static str, value: u64) -> Result<usize, RuntimeWireError> {
    usize::try_from(value)
        .map_err(|_| RuntimeWireError::invalid(context, "length exceeds platform usize"))
}

/// Converts binding constraints to their wire DTO.
pub(crate) fn constraints_to_dto(
    constraints: &BindingConstraints,
) -> Result<BindingConstraintsDto, RuntimeWireError> {
    if let Some(min) = constraints.min
        && !min.is_finite()
    {
        return Err(RuntimeWireError::NonFiniteNumber {
            context: "binding constraints.min",
        });
    }
    if let Some(max) = constraints.max
        && !max.is_finite()
    {
        return Err(RuntimeWireError::NonFiniteNumber {
            context: "binding constraints.max",
        });
    }
    Ok(BindingConstraintsDto {
        min: constraints.min.map(normalize_zero),
        max: constraints.max.map(normalize_zero),
        min_length: constraints
            .min_length
            .map(|value| length_to_u64("binding constraints.min_length", value))
            .transpose()?,
        max_length: constraints
            .max_length
            .map(|value| length_to_u64("binding constraints.max_length", value))
            .transpose()?,
        allowed_values: constraints.allowed_values.clone(),
    })
}
