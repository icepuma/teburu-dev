//! Explicit validated conversions between runtime domain types and wire DTOs.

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

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Binding manifest
// ---------------------------------------------------------------------------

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

fn normalize_zero(value: f64) -> f64 {
    if value == 0.0 { 0.0 } else { value }
}

/// Converts a constraints DTO to the domain type.
pub(crate) fn constraints_from_dto(
    dto: &BindingConstraintsDto,
) -> Result<BindingConstraints, RuntimeWireError> {
    if let Some(min) = dto.min
        && !min.is_finite()
    {
        return Err(RuntimeWireError::NonFiniteNumber {
            context: "binding constraints.min",
        });
    }
    if let Some(max) = dto.max
        && !max.is_finite()
    {
        return Err(RuntimeWireError::NonFiniteNumber {
            context: "binding constraints.max",
        });
    }
    let constraints = BindingConstraints {
        min: dto.min.map(normalize_zero),
        max: dto.max.map(normalize_zero),
        min_length: dto
            .min_length
            .map(|value| length_from_u64("binding constraints.min_length", value))
            .transpose()?,
        max_length: dto
            .max_length
            .map(|value| length_from_u64("binding constraints.max_length", value))
            .transpose()?,
        allowed_values: dto.allowed_values.clone(),
    };
    constraints
        .validate()
        .map_err(|error| conversion_error("binding constraints", &error))?;
    Ok(constraints)
}

fn overwrite_to_dto(policy: OverwritePolicy) -> OverwritePolicyDto {
    match policy {
        OverwritePolicy::RejectFormulas => OverwritePolicyDto::RejectFormulas,
        OverwritePolicy::AllowFormulaOverwrite => OverwritePolicyDto::AllowFormulaOverwrite,
    }
}

fn overwrite_from_dto(dto: OverwritePolicyDto) -> OverwritePolicy {
    match dto {
        OverwritePolicyDto::RejectFormulas => OverwritePolicy::RejectFormulas,
        OverwritePolicyDto::AllowFormulaOverwrite => OverwritePolicy::AllowFormulaOverwrite,
    }
}

fn table_region_to_dto(region: TableRegionKind) -> TableRegionKindDto {
    match region {
        TableRegionKind::All => TableRegionKindDto::All,
        TableRegionKind::Data => TableRegionKindDto::Data,
        TableRegionKind::Headers => TableRegionKindDto::Headers,
        TableRegionKind::Totals => TableRegionKindDto::Totals,
    }
}

fn table_region_from_dto(region: TableRegionKindDto) -> TableRegionKind {
    match region {
        TableRegionKindDto::All => TableRegionKind::All,
        TableRegionKindDto::Data => TableRegionKind::Data,
        TableRegionKindDto::Headers => TableRegionKind::Headers,
        TableRegionKindDto::Totals => TableRegionKind::Totals,
    }
}

/// Converts a binding target to its wire DTO.
pub(crate) fn target_to_dto(target: &BindingTarget) -> BindingTargetDto {
    match target {
        BindingTarget::Cell { sheet, cell } => BindingTargetDto::Cell {
            sheet: sheet.clone(),
            cell: cell.to_a1(),
        },
        BindingTarget::Range { sheet, range } => BindingTargetDto::Range {
            sheet: sheet.clone(),
            range: range.to_string(),
        },
        BindingTarget::DefinedName { name, sheet } => BindingTargetDto::DefinedName {
            name: name.clone(),
            sheet: sheet.clone(),
        },
        BindingTarget::TableRegion { table, region } => BindingTargetDto::TableRegion {
            table: table.clone(),
            region: table_region_to_dto(*region),
        },
        BindingTarget::Spill { sheet, anchor } => BindingTargetDto::Spill {
            sheet: sheet.clone(),
            anchor: anchor.to_a1(),
        },
        BindingTarget::WorkflowArgument {
            workflow,
            parameter,
            position,
        } => BindingTargetDto::WorkflowArgument {
            workflow: workflow.clone(),
            parameter: parameter.clone(),
            position: *position,
        },
        BindingTarget::ProcedureArgument {
            procedure,
            parameter,
            position,
        } => BindingTargetDto::ProcedureArgument {
            procedure: procedure.clone(),
            parameter: parameter.clone(),
            position: *position,
        },
        BindingTarget::PromptField {
            name,
            title,
            message,
        } => BindingTargetDto::PromptField {
            name: name.clone(),
            title: title.clone(),
            message: message.clone(),
        },
        BindingTarget::FormField { form, field } => BindingTargetDto::FormField {
            form: form.clone(),
            field: field.clone(),
        },
        BindingTarget::MessageResponse { name, title } => BindingTargetDto::MessageResponse {
            name: name.clone(),
            title: title.clone(),
        },
        BindingTarget::HostInput { name, capability } => BindingTargetDto::HostInput {
            name: name.clone(),
            capability: capability.clone(),
        },
        BindingTarget::FileInput {
            name,
            media_types,
            max_bytes,
        } => BindingTargetDto::FileInput {
            name: name.clone(),
            media_types: media_types.clone(),
            max_bytes: *max_bytes,
        },
        BindingTarget::WorkflowReturn { workflow } => BindingTargetDto::WorkflowReturn {
            workflow: workflow.clone(),
        },
        BindingTarget::ProcedureReturn { procedure } => BindingTargetDto::ProcedureReturn {
            procedure: procedure.clone(),
        },
        BindingTarget::MessageEvent { name } => {
            BindingTargetDto::MessageEvent { name: name.clone() }
        }
    }
}

/// Converts a target DTO to the domain type.
pub(crate) fn target_from_dto(dto: &BindingTargetDto) -> Result<BindingTarget, RuntimeWireError> {
    match dto {
        BindingTargetDto::Cell { sheet, cell } => Ok(BindingTarget::Cell {
            sheet: sheet.clone(),
            cell: parse_canonical_cell("binding target.cell", cell)?,
        }),
        BindingTargetDto::Range { sheet, range } => Ok(BindingTarget::Range {
            sheet: sheet.clone(),
            range: parse_canonical_range("binding target.range", range)?,
        }),
        BindingTargetDto::DefinedName { name, sheet } => Ok(BindingTarget::DefinedName {
            name: name.clone(),
            sheet: sheet.clone(),
        }),
        BindingTargetDto::TableRegion { table, region } => Ok(BindingTarget::TableRegion {
            table: table.clone(),
            region: table_region_from_dto(*region),
        }),
        BindingTargetDto::Spill { sheet, anchor } => Ok(BindingTarget::Spill {
            sheet: sheet.clone(),
            anchor: parse_canonical_cell("binding target.anchor", anchor)?,
        }),
        BindingTargetDto::WorkflowArgument {
            workflow,
            parameter,
            position,
        } => Ok(BindingTarget::WorkflowArgument {
            workflow: workflow.clone(),
            parameter: parameter.clone(),
            position: *position,
        }),
        BindingTargetDto::ProcedureArgument {
            procedure,
            parameter,
            position,
        } => Ok(BindingTarget::ProcedureArgument {
            procedure: procedure.clone(),
            parameter: parameter.clone(),
            position: *position,
        }),
        BindingTargetDto::PromptField {
            name,
            title,
            message,
        } => Ok(BindingTarget::PromptField {
            name: name.clone(),
            title: title.clone(),
            message: message.clone(),
        }),
        BindingTargetDto::FormField { form, field } => Ok(BindingTarget::FormField {
            form: form.clone(),
            field: field.clone(),
        }),
        BindingTargetDto::MessageResponse { name, title } => Ok(BindingTarget::MessageResponse {
            name: name.clone(),
            title: title.clone(),
        }),
        BindingTargetDto::HostInput { name, capability } => Ok(BindingTarget::HostInput {
            name: name.clone(),
            capability: capability.clone(),
        }),
        BindingTargetDto::FileInput {
            name,
            media_types,
            max_bytes,
        } => Ok(BindingTarget::FileInput {
            name: name.clone(),
            media_types: media_types.clone(),
            max_bytes: *max_bytes,
        }),
        BindingTargetDto::WorkflowReturn { workflow } => Ok(BindingTarget::WorkflowReturn {
            workflow: workflow.clone(),
        }),
        BindingTargetDto::ProcedureReturn { procedure } => Ok(BindingTarget::ProcedureReturn {
            procedure: procedure.clone(),
        }),
        BindingTargetDto::MessageEvent { name } => {
            Ok(BindingTarget::MessageEvent { name: name.clone() })
        }
    }
}

// ---------------------------------------------------------------------------
// Boundary values
// ---------------------------------------------------------------------------

/// Converts an input value to its wire DTO.
pub(crate) fn input_value_to_dto(value: &InputValue) -> Result<InputValueDto, RuntimeWireError> {
    match value {
        InputValue::Empty => Ok(InputValueDto::Empty),
        InputValue::Number(number) => {
            if !number.is_finite() {
                return Err(RuntimeWireError::NonFiniteNumber {
                    context: "input value.number",
                });
            }
            Ok(InputValueDto::Number {
                value: normalize_zero(*number),
            })
        }
        InputValue::Integer(integer) => Ok(InputValueDto::Integer { value: *integer }),
        InputValue::Bool(flag) => Ok(InputValueDto::Bool { value: *flag }),
        InputValue::Text(text) => Ok(InputValueDto::Text {
            value: text.clone(),
        }),
        InputValue::Date(date) => Ok(InputValueDto::Date {
            year: date.year(),
            month: date.month(),
            day: date.day(),
        }),
        InputValue::DateTime(date, time) => Ok(InputValueDto::DateTime {
            year: date.year(),
            month: date.month(),
            day: date.day(),
            hour: time.hour(),
            minute: time.minute(),
            second: time.second(),
            nanosecond: time.nanosecond(),
        }),
        InputValue::Error(error) => Ok(InputValueDto::Error {
            value: error.as_str().to_owned(),
        }),
        InputValue::Matrix(matrix) => {
            let rows = u32::try_from(matrix.rows()).map_err(|_| {
                RuntimeWireError::invalid("input value.matrix", "matrix rows exceed u32")
            })?;
            let cols = u32::try_from(matrix.cols()).map_err(|_| {
                RuntimeWireError::invalid("input value.matrix", "matrix columns exceed u32")
            })?;
            let values = matrix
                .values()
                .iter()
                .map(input_value_to_dto)
                .collect::<Result<Vec<_>, _>>()?;
            Ok(InputValueDto::Matrix { rows, cols, values })
        }
        InputValue::Form(fields) => Ok(InputValueDto::Form {
            fields: fields
                .iter()
                .map(|(name, value)| Ok((name.clone(), input_value_to_dto(value)?)))
                .collect::<Result<BTreeMap<_, _>, RuntimeWireError>>()?,
        }),
        InputValue::Blob(blob) => Ok(InputValueDto::Blob {
            name: blob.name.clone(),
            media_type: blob.media_type.clone(),
            data_base64: encode_bytes_base64("input value.blob", &blob.data),
        }),
    }
}

/// Converts an input value DTO to the domain type.
pub(crate) fn input_value_from_dto(
    dto: &InputValueDto,
    limits: &RuntimeWireLimits,
) -> Result<InputValue, RuntimeWireError> {
    match dto {
        InputValueDto::Empty => Ok(InputValue::Empty),
        InputValueDto::Number { value } => {
            if !value.is_finite() {
                return Err(RuntimeWireError::NonFiniteNumber {
                    context: "input value.number",
                });
            }
            Ok(InputValue::Number(normalize_zero(*value)))
        }
        InputValueDto::Integer { value } => Ok(InputValue::Integer(*value)),
        InputValueDto::Bool { value } => Ok(InputValue::Bool(*value)),
        InputValueDto::Text { value } => Ok(InputValue::Text(value.clone())),
        InputValueDto::Date { year, month, day } => CivilDate::new(*year, *month, *day)
            .map(InputValue::Date)
            .map_err(|error| RuntimeWireError::invalid("input value.date", error.to_string())),
        InputValueDto::DateTime {
            year,
            month,
            day,
            hour,
            minute,
            second,
            nanosecond,
        } => {
            let date = CivilDate::new(*year, *month, *day).map_err(|error| {
                RuntimeWireError::invalid("input value.date_time", error.to_string())
            })?;
            let time = CivilTime::new(*hour, *minute, *second, *nanosecond).map_err(|error| {
                RuntimeWireError::invalid("input value.date_time", error.to_string())
            })?;
            Ok(InputValue::DateTime(date, time))
        }
        InputValueDto::Error { value } => ExcelError::parse(value)
            .map(InputValue::Error)
            .map_err(|error| RuntimeWireError::invalid("input value.error", error.to_string())),
        InputValueDto::Matrix { rows, cols, values } => {
            let rows = usize::try_from(*rows).map_err(|_| {
                RuntimeWireError::invalid("input value.matrix", "invalid row count")
            })?;
            let cols = usize::try_from(*cols).map_err(|_| {
                RuntimeWireError::invalid("input value.matrix", "invalid column count")
            })?;
            let values = values
                .iter()
                .map(|value| input_value_from_dto(value, limits))
                .collect::<Result<Vec<_>, _>>()?;
            Matrix::new(rows, cols, values)
                .map(InputValue::Matrix)
                .map_err(|error| conversion_error("input value.matrix", &error))
        }
        InputValueDto::Form { fields } => Ok(InputValue::Form(
            fields
                .iter()
                .map(|(name, value)| Ok((name.clone(), input_value_from_dto(value, limits)?)))
                .collect::<Result<BTreeMap<_, _>, RuntimeWireError>>()?,
        )),
        InputValueDto::Blob {
            name,
            media_type,
            data_base64,
        } => Ok(InputValue::Blob(BlobValue {
            name: name.clone(),
            media_type: media_type.clone(),
            data: decode_bytes_base64("input value.blob", data_base64, limits)?,
        })),
    }
}

/// Converts an output value to its wire DTO.
pub(crate) fn output_value_to_dto(value: &OutputValue) -> Result<OutputValueDto, RuntimeWireError> {
    match value {
        OutputValue::Empty => Ok(OutputValueDto::Empty),
        OutputValue::Number(number) => {
            if !number.is_finite() {
                return Err(RuntimeWireError::NonFiniteNumber {
                    context: "output value.number",
                });
            }
            Ok(OutputValueDto::Number {
                value: normalize_zero(*number),
            })
        }
        OutputValue::Integer(integer) => Ok(OutputValueDto::Integer { value: *integer }),
        OutputValue::Bool(flag) => Ok(OutputValueDto::Bool { value: *flag }),
        OutputValue::Text(text) => Ok(OutputValueDto::Text {
            value: text.clone(),
        }),
        OutputValue::Date(date) => Ok(OutputValueDto::Date {
            year: date.year(),
            month: date.month(),
            day: date.day(),
        }),
        OutputValue::DateTime(date, time) => Ok(OutputValueDto::DateTime {
            year: date.year(),
            month: date.month(),
            day: date.day(),
            hour: time.hour(),
            minute: time.minute(),
            second: time.second(),
            nanosecond: time.nanosecond(),
        }),
        OutputValue::Error(error) => Ok(OutputValueDto::Error {
            value: error.as_str().to_owned(),
        }),
        OutputValue::Matrix(matrix) => {
            let rows = u32::try_from(matrix.rows()).map_err(|_| {
                RuntimeWireError::invalid("output value.matrix", "matrix rows exceed u32")
            })?;
            let cols = u32::try_from(matrix.cols()).map_err(|_| {
                RuntimeWireError::invalid("output value.matrix", "matrix columns exceed u32")
            })?;
            let values = matrix
                .values()
                .iter()
                .map(output_value_to_dto)
                .collect::<Result<Vec<_>, _>>()?;
            Ok(OutputValueDto::Matrix { rows, cols, values })
        }
    }
}

/// Converts an output value DTO to the domain type.
pub(crate) fn output_value_from_dto(dto: &OutputValueDto) -> Result<OutputValue, RuntimeWireError> {
    match dto {
        OutputValueDto::Empty => Ok(OutputValue::Empty),
        OutputValueDto::Number { value } => {
            if !value.is_finite() {
                return Err(RuntimeWireError::NonFiniteNumber {
                    context: "output value.number",
                });
            }
            Ok(OutputValue::Number(normalize_zero(*value)))
        }
        OutputValueDto::Integer { value } => Ok(OutputValue::Integer(*value)),
        OutputValueDto::Bool { value } => Ok(OutputValue::Bool(*value)),
        OutputValueDto::Text { value } => Ok(OutputValue::Text(value.clone())),
        OutputValueDto::Date { year, month, day } => CivilDate::new(*year, *month, *day)
            .map(OutputValue::Date)
            .map_err(|error| RuntimeWireError::invalid("output value.date", error.to_string())),
        OutputValueDto::DateTime {
            year,
            month,
            day,
            hour,
            minute,
            second,
            nanosecond,
        } => {
            let date = CivilDate::new(*year, *month, *day).map_err(|error| {
                RuntimeWireError::invalid("output value.date_time", error.to_string())
            })?;
            let time = CivilTime::new(*hour, *minute, *second, *nanosecond).map_err(|error| {
                RuntimeWireError::invalid("output value.date_time", error.to_string())
            })?;
            Ok(OutputValue::DateTime(date, time))
        }
        OutputValueDto::Error { value } => ExcelError::parse(value)
            .map(OutputValue::Error)
            .map_err(|error| RuntimeWireError::invalid("output value.error", error.to_string())),
        OutputValueDto::Matrix { rows, cols, values } => {
            let rows = usize::try_from(*rows).map_err(|_| {
                RuntimeWireError::invalid("output value.matrix", "invalid row count")
            })?;
            let cols = usize::try_from(*cols).map_err(|_| {
                RuntimeWireError::invalid("output value.matrix", "invalid column count")
            })?;
            let values = values
                .iter()
                .map(output_value_from_dto)
                .collect::<Result<Vec<_>, _>>()?;
            Matrix::new(rows, cols, values)
                .map(OutputValue::Matrix)
                .map_err(|error| conversion_error("output value.matrix", &error))
        }
    }
}

// ---------------------------------------------------------------------------
// Manifest DTO conversions
// ---------------------------------------------------------------------------

fn input_binding_to_dto(binding: &InputBinding) -> Result<InputBindingDto, RuntimeWireError> {
    Ok(InputBindingDto {
        name: binding.name.clone(),
        target: target_to_dto(&binding.target),
        value_type: binding_type_to_dto(&binding.value_type),
        shape: binding_shape_to_dto(binding.shape),
        constraints: constraints_to_dto(&binding.constraints)?,
        default: binding
            .default
            .as_ref()
            .map(input_value_to_dto)
            .transpose()?,
        overwrite: overwrite_to_dto(binding.overwrite),
        description: binding.description.clone(),
    })
}

fn input_binding_from_dto(
    dto: &InputBindingDto,
    limits: &RuntimeWireLimits,
) -> Result<InputBinding, RuntimeWireError> {
    Ok(InputBinding {
        name: dto.name.clone(),
        target: target_from_dto(&dto.target)?,
        value_type: binding_type_from_dto(&dto.value_type),
        shape: binding_shape_from_dto(&dto.shape),
        constraints: constraints_from_dto(&dto.constraints)?,
        default: dto
            .default
            .as_ref()
            .map(|value| input_value_from_dto(value, limits))
            .transpose()?,
        overwrite: overwrite_from_dto(dto.overwrite),
        description: dto.description.clone(),
    })
}

fn output_binding_to_dto(binding: &OutputBinding) -> Result<OutputBindingDto, RuntimeWireError> {
    Ok(OutputBindingDto {
        name: binding.name.clone(),
        target: target_to_dto(&binding.target),
        value_type: binding_type_to_dto(&binding.value_type),
        shape: binding_shape_to_dto(binding.shape),
        constraints: constraints_to_dto(&binding.constraints)?,
        description: binding.description.clone(),
    })
}

fn output_binding_from_dto(dto: &OutputBindingDto) -> Result<OutputBinding, RuntimeWireError> {
    Ok(OutputBinding {
        name: dto.name.clone(),
        target: target_from_dto(&dto.target)?,
        value_type: binding_type_from_dto(&dto.value_type),
        shape: binding_shape_from_dto(&dto.shape),
        constraints: constraints_from_dto(&dto.constraints)?,
        description: dto.description.clone(),
    })
}

fn validate_manifest_domain(manifest: &BindingManifest) -> Result<(), RuntimeWireError> {
    let diagnostics = validate_manifest_structure(manifest);
    if diagnostics.iter().any(Diagnostic::is_error) {
        return Err(RuntimeWireError::Validation {
            context: "binding manifest",
            diagnostics,
        });
    }
    Ok(())
}

/// Converts a domain binding manifest to its versioned wire DTO.
pub(crate) fn manifest_to_dto(
    manifest: &BindingManifest,
) -> Result<BindingManifestDto, RuntimeWireError> {
    if manifest.version != BINDING_MANIFEST_VERSION {
        return Err(RuntimeWireError::UnsupportedSchemaVersion {
            schema: super::MANIFEST_SCHEMA_ID,
            found: u64::from(manifest.version),
            supported: BINDING_MANIFEST_VERSION,
        });
    }
    validate_manifest_domain(manifest)?;
    Ok(BindingManifestDto {
        schema: super::MANIFEST_SCHEMA_ID.to_owned(),
        schema_version: super::MANIFEST_SCHEMA_VERSION,
        version: manifest.version,
        inputs: manifest
            .inputs
            .iter()
            .map(input_binding_to_dto)
            .collect::<Result<Vec<_>, _>>()?,
        outputs: manifest
            .outputs
            .iter()
            .map(output_binding_to_dto)
            .collect::<Result<Vec<_>, _>>()?,
    })
}

/// Converts a manifest DTO to the domain type with fail-closed validation.
pub(crate) fn manifest_from_dto(
    dto: &BindingManifestDto,
    limits: &RuntimeWireLimits,
) -> Result<BindingManifest, RuntimeWireError> {
    if dto.version != BINDING_MANIFEST_VERSION {
        return Err(RuntimeWireError::UnsupportedSchemaVersion {
            schema: super::MANIFEST_SCHEMA_ID,
            found: u64::from(dto.version),
            supported: BINDING_MANIFEST_VERSION,
        });
    }
    let manifest = BindingManifest {
        version: dto.version,
        inputs: dto
            .inputs
            .iter()
            .map(|binding| input_binding_from_dto(binding, limits))
            .collect::<Result<Vec<_>, _>>()?,
        outputs: dto
            .outputs
            .iter()
            .map(output_binding_from_dto)
            .collect::<Result<Vec<_>, _>>()?,
    };
    validate_manifest_domain(&manifest)?;
    Ok(manifest)
}

// ---------------------------------------------------------------------------
// Protocol DTO conversions
// ---------------------------------------------------------------------------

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

fn http_method_to_dto(method: HttpMethod) -> HttpMethodDto {
    match method {
        HttpMethod::Get => HttpMethodDto::Get,
        HttpMethod::Post => HttpMethodDto::Post,
        HttpMethod::Put => HttpMethodDto::Put,
        HttpMethod::Delete => HttpMethodDto::Delete,
        HttpMethod::Patch => HttpMethodDto::Patch,
        HttpMethod::Head => HttpMethodDto::Head,
    }
}

fn http_method_from_dto(method: HttpMethodDto) -> HttpMethod {
    match method {
        HttpMethodDto::Get => HttpMethod::Get,
        HttpMethodDto::Post => HttpMethod::Post,
        HttpMethodDto::Put => HttpMethod::Put,
        HttpMethodDto::Delete => HttpMethod::Delete,
        HttpMethodDto::Patch => HttpMethod::Patch,
        HttpMethodDto::Head => HttpMethod::Head,
    }
}

fn http_request_to_dto(spec: &HttpRequestSpec) -> HttpRequestSpecDto {
    HttpRequestSpecDto {
        method: http_method_to_dto(spec.method),
        url: spec.url.clone(),
        headers: spec.headers.clone(),
        body_base64: spec
            .body
            .as_ref()
            .map(|body| encode_bytes_base64("http request.body", body)),
        timeout_ms: spec.timeout_ms,
        follow_redirects: spec.follow_redirects,
    }
}

fn http_request_from_dto(
    dto: &HttpRequestSpecDto,
    limits: &RuntimeWireLimits,
) -> Result<HttpRequestSpec, RuntimeWireError> {
    Ok(HttpRequestSpec {
        method: http_method_from_dto(dto.method),
        url: dto.url.clone(),
        headers: dto.headers.clone(),
        body: dto
            .body_base64
            .as_deref()
            .map(|body| decode_bytes_base64("http request.body", body, limits))
            .transpose()?,
        timeout_ms: dto.timeout_ms,
        follow_redirects: dto.follow_redirects,
    })
}

fn vfs_operation_to_dto(operation: &VfsOperation) -> VfsOperationDto {
    match operation {
        VfsOperation::Read { path } => VfsOperationDto::Read { path: path.clone() },
        VfsOperation::Write { path, data } => VfsOperationDto::Write {
            path: path.clone(),
            data_base64: encode_bytes_base64("vfs write.data", data),
        },
        VfsOperation::Exists { path } => VfsOperationDto::Exists { path: path.clone() },
        VfsOperation::List { path } => VfsOperationDto::List { path: path.clone() },
        VfsOperation::CreateDir { path } => VfsOperationDto::CreateDir { path: path.clone() },
        VfsOperation::Remove { path } => VfsOperationDto::Remove { path: path.clone() },
    }
}

fn vfs_operation_from_dto(
    dto: &VfsOperationDto,
    limits: &RuntimeWireLimits,
) -> Result<VfsOperation, RuntimeWireError> {
    match dto {
        VfsOperationDto::Read { path } => Ok(VfsOperation::Read { path: path.clone() }),
        VfsOperationDto::Write { path, data_base64 } => Ok(VfsOperation::Write {
            path: path.clone(),
            data: decode_bytes_base64("vfs write.data", data_base64, limits)?,
        }),
        VfsOperationDto::Exists { path } => Ok(VfsOperation::Exists { path: path.clone() }),
        VfsOperationDto::List { path } => Ok(VfsOperation::List { path: path.clone() }),
        VfsOperationDto::CreateDir { path } => Ok(VfsOperation::CreateDir { path: path.clone() }),
        VfsOperationDto::Remove { path } => Ok(VfsOperation::Remove { path: path.clone() }),
    }
}

fn clipboard_operation_to_dto(operation: &ClipboardOperation) -> ClipboardOperationDto {
    match operation {
        ClipboardOperation::ReadText => ClipboardOperationDto::ReadText,
        ClipboardOperation::WriteText { text } => {
            ClipboardOperationDto::WriteText { text: text.clone() }
        }
        ClipboardOperation::ReadBytes => ClipboardOperationDto::ReadBytes,
        ClipboardOperation::WriteBytes { data } => ClipboardOperationDto::WriteBytes {
            data_base64: encode_bytes_base64("clipboard write.data", data),
        },
    }
}

fn clipboard_operation_from_dto(
    dto: &ClipboardOperationDto,
    limits: &RuntimeWireLimits,
) -> Result<ClipboardOperation, RuntimeWireError> {
    match dto {
        ClipboardOperationDto::ReadText => Ok(ClipboardOperation::ReadText),
        ClipboardOperationDto::WriteText { text } => {
            Ok(ClipboardOperation::WriteText { text: text.clone() })
        }
        ClipboardOperationDto::ReadBytes => Ok(ClipboardOperation::ReadBytes),
        ClipboardOperationDto::WriteBytes { data_base64 } => Ok(ClipboardOperation::WriteBytes {
            data: decode_bytes_base64("clipboard write.data", data_base64, limits)?,
        }),
    }
}

fn capability_kind_to_dto(kind: &CapabilityKind) -> Result<CapabilityKindDto, RuntimeWireError> {
    Ok(match kind {
        CapabilityKind::Vfs(operation) => CapabilityKindDto::Vfs {
            operation: vfs_operation_to_dto(operation),
        },
        CapabilityKind::Http(request) => CapabilityKindDto::Http {
            request: http_request_to_dto(request),
        },
        CapabilityKind::EnvironmentLookup { name } => {
            CapabilityKindDto::EnvironmentLookup { name: name.clone() }
        }
        CapabilityKind::Clipboard(operation) => CapabilityKindDto::Clipboard {
            operation: clipboard_operation_to_dto(operation),
        },
        CapabilityKind::HostObject { class, arguments } => CapabilityKindDto::HostObject {
            class: class.clone(),
            arguments: arguments
                .iter()
                .map(input_value_to_dto)
                .collect::<Result<Vec<_>, _>>()?,
        },
        CapabilityKind::ExternalData { source, query } => CapabilityKindDto::ExternalData {
            source: source.clone(),
            query: query.clone(),
        },
        CapabilityKind::Custom { name, parameters } => CapabilityKindDto::Custom {
            name: name.clone(),
            parameters: parameters.clone(),
        },
    })
}

fn capability_kind_from_dto(
    dto: &CapabilityKindDto,
    limits: &RuntimeWireLimits,
) -> Result<CapabilityKind, RuntimeWireError> {
    Ok(match dto {
        CapabilityKindDto::Vfs { operation } => {
            CapabilityKind::Vfs(vfs_operation_from_dto(operation, limits)?)
        }
        CapabilityKindDto::Http { request } => {
            CapabilityKind::Http(http_request_from_dto(request, limits)?)
        }
        CapabilityKindDto::EnvironmentLookup { name } => {
            CapabilityKind::EnvironmentLookup { name: name.clone() }
        }
        CapabilityKindDto::Clipboard { operation } => {
            CapabilityKind::Clipboard(clipboard_operation_from_dto(operation, limits)?)
        }
        CapabilityKindDto::HostObject { class, arguments } => CapabilityKind::HostObject {
            class: class.clone(),
            arguments: arguments
                .iter()
                .map(|value| input_value_from_dto(value, limits))
                .collect::<Result<Vec<_>, _>>()?,
        },
        CapabilityKindDto::ExternalData { source, query } => CapabilityKind::ExternalData {
            source: source.clone(),
            query: query.clone(),
        },
        CapabilityKindDto::Custom { name, parameters } => CapabilityKind::Custom {
            name: name.clone(),
            parameters: parameters.clone(),
        },
    })
}

fn capability_policy_to_dto(policy: &CapabilityPolicy) -> CapabilityPolicyDto {
    CapabilityPolicyDto {
        allowlist: policy.allowlist.clone(),
        require_consent: policy.require_consent,
        max_bytes: policy.max_bytes,
        timeout_ms: policy.timeout_ms,
        allow_redirects: policy.allow_redirects,
    }
}

fn capability_policy_from_dto(
    dto: &CapabilityPolicyDto,
) -> Result<CapabilityPolicy, RuntimeWireError> {
    let policy = CapabilityPolicy {
        allowlist: dto.allowlist.clone(),
        require_consent: dto.require_consent,
        max_bytes: dto.max_bytes,
        timeout_ms: dto.timeout_ms,
        allow_redirects: dto.allow_redirects,
    };
    policy
        .validate()
        .map_err(|reason| RuntimeWireError::invalid("capability policy", reason))?;
    Ok(policy)
}

/// Converts a capability request to its wire DTO.
pub(crate) fn capability_request_to_dto(
    request: &CapabilityRequest,
) -> Result<CapabilityRequestDto, RuntimeWireError> {
    if request.id.as_str().trim().is_empty() {
        return Err(RuntimeWireError::invalid(
            "capability request",
            "request id cannot be empty",
        ));
    }
    request
        .validate_definition(&Limits::default())
        .map_err(|reason| RuntimeWireError::invalid("capability request", reason))?;
    Ok(CapabilityRequestDto {
        id: request.id.as_str().to_owned(),
        kind: capability_kind_to_dto(&request.kind)?,
        policy: capability_policy_to_dto(&request.policy),
        description: request.description.clone(),
        origin: request.origin.clone(),
    })
}

/// Converts a capability request DTO to the domain type.
pub(crate) fn capability_request_from_dto(
    dto: &CapabilityRequestDto,
    limits: &RuntimeWireLimits,
) -> Result<CapabilityRequest, RuntimeWireError> {
    if dto.id.trim().is_empty() {
        return Err(RuntimeWireError::invalid(
            "capability request",
            "request id cannot be empty",
        ));
    }
    let request = CapabilityRequest {
        id: RequestId::new(dto.id.clone()),
        kind: capability_kind_from_dto(&dto.kind, limits)?,
        policy: capability_policy_from_dto(&dto.policy)?,
        description: dto.description.clone(),
        origin: dto.origin.clone(),
    };
    request
        .validate_definition(&Limits::default())
        .map_err(|reason| RuntimeWireError::invalid("capability request", reason))?;
    Ok(request)
}

fn vfs_result_to_dto(result: &VfsResult) -> VfsResultDto {
    match result {
        VfsResult::Data(data) => VfsResultDto::Data {
            data_base64: encode_bytes_base64("vfs result.data", data),
        },
        VfsResult::Exists(exists) => VfsResultDto::Exists { exists: *exists },
        VfsResult::Listing(entries) => VfsResultDto::Listing {
            entries: entries.clone(),
        },
        VfsResult::Written { bytes } => VfsResultDto::Written { bytes: *bytes },
        VfsResult::Created => VfsResultDto::Created,
        VfsResult::Removed => VfsResultDto::Removed,
        VfsResult::Ok => VfsResultDto::Ok,
    }
}

fn vfs_result_from_dto(
    dto: &VfsResultDto,
    limits: &RuntimeWireLimits,
) -> Result<VfsResult, RuntimeWireError> {
    Ok(match dto {
        VfsResultDto::Data { data_base64 } => {
            VfsResult::Data(decode_bytes_base64("vfs result.data", data_base64, limits)?)
        }
        VfsResultDto::Exists { exists } => VfsResult::Exists(*exists),
        VfsResultDto::Listing { entries } => VfsResult::Listing(entries.clone()),
        VfsResultDto::Written { bytes } => VfsResult::Written { bytes: *bytes },
        VfsResultDto::Created => VfsResult::Created,
        VfsResultDto::Removed => VfsResult::Removed,
        VfsResultDto::Ok => VfsResult::Ok,
    })
}

fn http_response_to_dto(response: &HttpResponse) -> HttpResponseDto {
    HttpResponseDto {
        status: response.status,
        headers: response.headers.clone(),
        body_base64: encode_bytes_base64("http response.body", &response.body),
        final_url: response.final_url.clone(),
    }
}

fn http_response_from_dto(
    dto: &HttpResponseDto,
    limits: &RuntimeWireLimits,
) -> Result<HttpResponse, RuntimeWireError> {
    Ok(HttpResponse {
        status: dto.status,
        headers: dto.headers.clone(),
        body: decode_bytes_base64("http response.body", &dto.body_base64, limits)?,
        final_url: dto.final_url.clone(),
    })
}

/// Converts a capability result to its wire DTO.
pub(crate) fn capability_result_to_dto(
    result: &CapabilityResult,
) -> Result<CapabilityResultDto, RuntimeWireError> {
    Ok(match result {
        CapabilityResult::Vfs(vfs) => CapabilityResultDto::Vfs {
            result: vfs_result_to_dto(vfs),
        },
        CapabilityResult::Http(response) => CapabilityResultDto::Http {
            response: http_response_to_dto(response),
        },
        CapabilityResult::EnvironmentLookup { value } => CapabilityResultDto::EnvironmentLookup {
            value: value.clone(),
        },
        CapabilityResult::Clipboard { text, bytes } => CapabilityResultDto::Clipboard {
            text: text.clone(),
            bytes_base64: bytes
                .as_ref()
                .map(|bytes| encode_bytes_base64("clipboard result.bytes", bytes)),
        },
        CapabilityResult::HostObject { handle, properties } => CapabilityResultDto::HostObject {
            handle: handle.clone(),
            properties: properties.clone(),
        },
        CapabilityResult::ExternalData { payload } => CapabilityResultDto::ExternalData {
            payload_base64: encode_bytes_base64("external data.payload", payload),
        },
        CapabilityResult::Custom { value } => CapabilityResultDto::Custom {
            value: input_value_to_dto(value)?,
        },
        CapabilityResult::Denied { reason } => CapabilityResultDto::Denied {
            reason: reason.clone(),
        },
        CapabilityResult::Failed { message } => CapabilityResultDto::Failed {
            message: message.clone(),
        },
        CapabilityResult::Timeout { message } => CapabilityResultDto::Timeout {
            message: message.clone(),
        },
    })
}

/// Converts a capability result DTO to the domain type.
pub(crate) fn capability_result_from_dto(
    dto: &CapabilityResultDto,
    limits: &RuntimeWireLimits,
) -> Result<CapabilityResult, RuntimeWireError> {
    Ok(match dto {
        CapabilityResultDto::Vfs { result } => {
            CapabilityResult::Vfs(vfs_result_from_dto(result, limits)?)
        }
        CapabilityResultDto::Http { response } => {
            CapabilityResult::Http(http_response_from_dto(response, limits)?)
        }
        CapabilityResultDto::EnvironmentLookup { value } => CapabilityResult::EnvironmentLookup {
            value: value.clone(),
        },
        CapabilityResultDto::Clipboard { text, bytes_base64 } => CapabilityResult::Clipboard {
            text: text.clone(),
            bytes: bytes_base64
                .as_deref()
                .map(|bytes| decode_bytes_base64("clipboard result.bytes", bytes, limits))
                .transpose()?,
        },
        CapabilityResultDto::HostObject { handle, properties } => CapabilityResult::HostObject {
            handle: handle.clone(),
            properties: properties.clone(),
        },
        CapabilityResultDto::ExternalData { payload_base64 } => CapabilityResult::ExternalData {
            payload: decode_bytes_base64("external data.payload", payload_base64, limits)?,
        },
        CapabilityResultDto::Custom { value } => CapabilityResult::Custom {
            value: input_value_from_dto(value, limits)?,
        },
        CapabilityResultDto::Denied { reason } => CapabilityResult::Denied {
            reason: reason.clone(),
        },
        CapabilityResultDto::Failed { message } => CapabilityResult::Failed {
            message: message.clone(),
        },
        CapabilityResultDto::Timeout { message } => CapabilityResult::Timeout {
            message: message.clone(),
        },
    })
}

// ---------------------------------------------------------------------------
// Session export / snapshot / summary
// ---------------------------------------------------------------------------

fn state_to_dto(state: SessionState) -> SessionStateDto {
    match state {
        SessionState::Ready => SessionStateDto::Ready,
        SessionState::InputRequired => SessionStateDto::InputRequired,
        SessionState::CapabilityRequired => SessionStateDto::CapabilityRequired,
        SessionState::Completed => SessionStateDto::Completed,
        SessionState::Failed => SessionStateDto::Failed,
    }
}

fn state_from_dto(state: SessionStateDto) -> SessionState {
    match state {
        SessionStateDto::Ready => SessionState::Ready,
        SessionStateDto::InputRequired => SessionState::InputRequired,
        SessionStateDto::CapabilityRequired => SessionState::CapabilityRequired,
        SessionStateDto::Completed => SessionState::Completed,
        SessionStateDto::Failed => SessionState::Failed,
    }
}

fn input_map_to_dto(
    inputs: &BTreeMap<String, InputValue>,
) -> Result<BTreeMap<String, InputValueDto>, RuntimeWireError> {
    inputs
        .iter()
        .map(|(name, value)| Ok((name.clone(), input_value_to_dto(value)?)))
        .collect()
}

fn input_map_from_dto(
    inputs: &BTreeMap<String, InputValueDto>,
    limits: &RuntimeWireLimits,
) -> Result<BTreeMap<String, InputValue>, RuntimeWireError> {
    inputs
        .iter()
        .map(|(name, value)| Ok((name.clone(), input_value_from_dto(value, limits)?)))
        .collect()
}

fn output_map_to_dto(
    outputs: &BTreeMap<String, OutputValue>,
) -> Result<BTreeMap<String, OutputValueDto>, RuntimeWireError> {
    outputs
        .iter()
        .map(|(name, value)| Ok((name.clone(), output_value_to_dto(value)?)))
        .collect()
}

fn output_map_from_dto(
    outputs: &BTreeMap<String, OutputValueDto>,
) -> Result<BTreeMap<String, OutputValue>, RuntimeWireError> {
    outputs
        .iter()
        .map(|(name, value)| Ok((name.clone(), output_value_from_dto(value)?)))
        .collect()
}

/// Converts a session export to its wire DTO.
pub(crate) fn session_export_to_dto(
    export: &SessionExport,
) -> Result<SessionExportDto, RuntimeWireError> {
    Ok(SessionExportDto {
        schema: SESSION_EXPORT_SCHEMA_ID.to_owned(),
        schema_version: super::RUNTIME_SCHEMA_VERSION,
        state: state_to_dto(export.state),
        inputs: input_map_to_dto(&export.inputs)?,
        outputs: output_map_to_dto(&export.outputs)?,
        pending_inputs: export
            .pending_inputs
            .iter()
            .map(|id| id.as_str().to_owned())
            .collect(),
        pending_capabilities: export
            .pending_capabilities
            .iter()
            .map(|id| id.as_str().to_owned())
            .collect(),
        messages: export.messages.iter().map(message_event_to_dto).collect(),
        workflow_outputs: output_map_to_dto(&export.workflow_outputs)?,
        diagnostics: diagnostics_to_dto(&export.diagnostics)?,
        base_revision: export.base_revision.get(),
        working_revision: export.working_revision.get(),
        dirty: export.dirty,
    })
}

/// Converts a session export DTO to the domain type.
pub(crate) fn session_export_from_dto(
    dto: &SessionExportDto,
    limits: &RuntimeWireLimits,
) -> Result<SessionExport, RuntimeWireError> {
    Ok(SessionExport {
        state: state_from_dto(dto.state),
        inputs: input_map_from_dto(&dto.inputs, limits)?,
        outputs: output_map_from_dto(&dto.outputs)?,
        pending_inputs: dto
            .pending_inputs
            .iter()
            .map(|id| req_id(id, "session export pending input id"))
            .collect::<Result<Vec<_>, _>>()?,
        pending_capabilities: dto
            .pending_capabilities
            .iter()
            .map(|id| req_id(id, "session export pending capability id"))
            .collect::<Result<Vec<_>, _>>()?,
        messages: dto.messages.iter().map(message_event_from_dto).collect(),
        workflow_outputs: output_map_from_dto(&dto.workflow_outputs)?,
        diagnostics: diagnostics_from_dto(&dto.diagnostics)?,
        base_revision: teburu_core::ids::Revision::new(dto.base_revision),
        working_revision: teburu_core::ids::Revision::new(dto.working_revision),
        dirty: dto.dirty,
    })
}

fn req_id(text: &str, context: &'static str) -> Result<RequestId, RuntimeWireError> {
    if text.trim().is_empty() {
        return Err(RuntimeWireError::invalid(
            context,
            "request id cannot be empty",
        ));
    }
    Ok(RequestId::new(text))
}

/// Captures a reproducible session snapshot DTO from a runtime.
pub(crate) fn session_snapshot_capture(
    runtime: &WorkbookRuntime,
) -> Result<SessionSnapshotDto, RuntimeWireError> {
    let outputs = if runtime.is_dirty() {
        None
    } else {
        let outputs = runtime.read_outputs().map_err(|error| {
            RuntimeWireError::invalid("session snapshot outputs", error.to_string())
        })?;
        Some(output_map_to_dto(&outputs)?)
    };
    let direct_inputs = runtime
        .direct_inputs()
        .iter()
        .map(|((sheet_id, cell), value)| {
            Ok(DirectCellInputDto {
                sheet_id: sheet_id.as_str().to_owned(),
                cell: cell.to_a1(),
                value: input_value_to_dto(value)?,
            })
        })
        .collect::<Result<Vec<_>, RuntimeWireError>>()?;
    let error_analysis = runtime
        .error_analysis()
        .map(error_analysis_to_dto)
        .transpose()?;
    Ok(SessionSnapshotDto {
        schema: SESSION_SNAPSHOT_SCHEMA_ID.to_owned(),
        schema_version: super::RUNTIME_SCHEMA_VERSION,
        state: state_to_dto(runtime.session_state()),
        base_revision: runtime.base_revision().get(),
        working_revision: runtime.revision().get(),
        recalc_generation: runtime.recalc_generation(),
        dirty: runtime.is_dirty(),
        inputs: input_map_to_dto(runtime.current_inputs())?,
        direct_inputs,
        outputs,
        pending_inputs: runtime
            .pending_inputs()
            .iter()
            .map(input_request_to_dto)
            .collect::<Result<Vec<_>, _>>()?,
        pending_capabilities: runtime
            .pending_capabilities()
            .iter()
            .map(capability_request_to_dto)
            .collect::<Result<Vec<_>, _>>()?,
        messages: runtime
            .messages()
            .iter()
            .map(message_event_to_dto)
            .collect(),
        workflow_outputs: output_map_to_dto(runtime.workflow_outputs())?,
        diagnostics: diagnostics_to_dto(runtime.session_diagnostics())?,
        error_analysis,
    })
}

/// Validates a decoded session snapshot DTO (field shapes and conversions).
pub(crate) fn session_snapshot_validate(
    dto: &SessionSnapshotDto,
    limits: &RuntimeWireLimits,
) -> Result<(), RuntimeWireError> {
    let _ = input_map_from_dto(&dto.inputs, limits)?;
    for direct in &dto.direct_inputs {
        let _ = SheetId::parse(&direct.sheet_id).map_err(|error| {
            RuntimeWireError::invalid("session snapshot direct input sheet_id", error.to_string())
        })?;
        let _ = parse_canonical_cell("session snapshot direct input cell", &direct.cell)?;
        let _ = input_value_from_dto(&direct.value, limits)?;
    }
    if let Some(outputs) = &dto.outputs {
        let _ = output_map_from_dto(outputs)?;
    }
    for request in &dto.pending_inputs {
        let _ = input_request_from_dto(request, limits)?;
    }
    for request in &dto.pending_capabilities {
        let _ = capability_request_from_dto(request, limits)?;
    }
    for message in &dto.messages {
        let _ = message_event_from_dto(message);
    }
    let _ = output_map_from_dto(&dto.workflow_outputs)?;
    let _ = diagnostics_from_dto(&dto.diagnostics)?;
    if let Some(analysis) = &dto.error_analysis {
        let _ = error_analysis_from_dto(analysis)?;
    }
    Ok(())
}

/// Captures a compact session summary DTO from a runtime.
pub(crate) fn session_summary_capture(
    runtime: &WorkbookRuntime,
) -> Result<SessionSummaryDto, RuntimeWireError> {
    let diagnostics = runtime.session_diagnostics();
    let errors = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .count();
    let warnings = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Warning)
        .count();
    let outputs = if runtime.is_dirty() {
        0
    } else {
        runtime
            .manifest()
            .outputs
            .iter()
            .filter(|output| runtime.read_output(&output.name).is_ok())
            .count()
    };
    Ok(SessionSummaryDto {
        schema: SESSION_SUMMARY_SCHEMA_ID.to_owned(),
        schema_version: super::RUNTIME_SCHEMA_VERSION,
        state: state_to_dto(runtime.session_state()),
        base_revision: runtime.base_revision().get(),
        working_revision: runtime.revision().get(),
        recalc_generation: runtime.recalc_generation(),
        dirty: runtime.is_dirty(),
        input_count: runtime.current_inputs().len() as u64,
        output_count: outputs as u64,
        pending_input_count: runtime.pending_inputs().len() as u64,
        pending_capability_count: runtime.pending_capabilities().len() as u64,
        message_count: runtime.messages().len() as u64,
        workflow_output_count: runtime.workflow_outputs().len() as u64,
        diagnostic_count: diagnostics.len() as u64,
        error_count: errors as u64,
        warning_count: warnings as u64,
    })
}

/// Validates a decoded session summary DTO.
pub(crate) fn session_summary_validate(dto: &SessionSummaryDto) -> Result<(), RuntimeWireError> {
    if dto.state.is_waiting() && dto.pending_input_count == 0 && dto.pending_capability_count == 0 {
        return Err(RuntimeWireError::invalid(
            "session summary",
            "waiting state requires at least one pending request",
        ));
    }
    if dto.error_count > dto.diagnostic_count {
        return Err(RuntimeWireError::invalid(
            "session summary",
            "error_count cannot exceed diagnostic_count",
        ));
    }
    if dto.warning_count > dto.diagnostic_count {
        return Err(RuntimeWireError::invalid(
            "session summary",
            "warning_count cannot exceed diagnostic_count",
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Input values document
// ---------------------------------------------------------------------------

/// Validates an input-values document DTO and converts its values.
pub(crate) fn input_values_validate(
    dto: &InputValuesDocumentDto,
    limits: &RuntimeWireLimits,
) -> Result<(), RuntimeWireError> {
    let _ = input_map_from_dto(&dto.inputs, limits)?;
    for cell in &dto.cells {
        let _ = parse_canonical_cell("input values.cell", &cell.cell)?;
        if cell.sheet.trim().is_empty() {
            return Err(RuntimeWireError::invalid(
                "input values.cell",
                "sheet name cannot be empty",
            ));
        }
        let _ = input_value_from_dto(&cell.value, limits)?;
    }
    Ok(())
}

/// Converts an input-values document's named inputs to domain values.
pub(crate) fn input_values_document_to_named(
    dto: &InputValuesDocumentDto,
    limits: &RuntimeWireLimits,
) -> Result<BTreeMap<String, InputValue>, RuntimeWireError> {
    input_map_from_dto(&dto.inputs, limits)
}

/// Converts an input-values document's direct cell inputs to
/// `(sheet, cell, value)` triples.
pub(crate) fn input_values_document_to_cells(
    dto: &InputValuesDocumentDto,
    limits: &RuntimeWireLimits,
) -> Result<Vec<(String, CellAddr, InputValue)>, RuntimeWireError> {
    dto.cells
        .iter()
        .map(|cell| {
            Ok((
                cell.sheet.clone(),
                parse_canonical_cell("input values.cell", &cell.cell)?,
                input_value_from_dto(&cell.value, limits)?,
            ))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Validation reports, error analysis, and explanations
// ---------------------------------------------------------------------------

fn error_kind_to_dto(kind: ErrorKind) -> ErrorKindDto {
    match kind {
        ErrorKind::Null => ErrorKindDto::Null,
        ErrorKind::DivisionByZero => ErrorKindDto::Div0,
        ErrorKind::Value => ErrorKindDto::Value,
        ErrorKind::Reference => ErrorKindDto::Ref,
        ErrorKind::Name => ErrorKindDto::Name,
        ErrorKind::Number => ErrorKindDto::Num,
        ErrorKind::NotAvailable => ErrorKindDto::Na,
        ErrorKind::Spill => ErrorKindDto::Spill,
        ErrorKind::Calculation => ErrorKindDto::Calc,
        ErrorKind::Connect => ErrorKindDto::Connect,
        ErrorKind::Blocked => ErrorKindDto::Blocked,
        ErrorKind::Field => ErrorKindDto::Field,
        ErrorKind::Unknown => ErrorKindDto::Unknown,
        ErrorKind::Busy => ErrorKindDto::Busy,
        ErrorKind::GettingData => ErrorKindDto::GettingData,
        ErrorKind::Python => ErrorKindDto::Python,
        ErrorKind::Cycle => ErrorKindDto::Cycle,
    }
}

fn error_kind_from_dto(kind: ErrorKindDto) -> ErrorKind {
    match kind {
        ErrorKindDto::Null => ErrorKind::Null,
        ErrorKindDto::Div0 => ErrorKind::DivisionByZero,
        ErrorKindDto::Value => ErrorKind::Value,
        ErrorKindDto::Ref => ErrorKind::Reference,
        ErrorKindDto::Name => ErrorKind::Name,
        ErrorKindDto::Num => ErrorKind::Number,
        ErrorKindDto::Na => ErrorKind::NotAvailable,
        ErrorKindDto::Spill => ErrorKind::Spill,
        ErrorKindDto::Calc => ErrorKind::Calculation,
        ErrorKindDto::Connect => ErrorKind::Connect,
        ErrorKindDto::Blocked => ErrorKind::Blocked,
        ErrorKindDto::Field => ErrorKind::Field,
        ErrorKindDto::Unknown => ErrorKind::Unknown,
        ErrorKindDto::Busy => ErrorKind::Busy,
        ErrorKindDto::GettingData => ErrorKind::GettingData,
        ErrorKindDto::Python => ErrorKind::Python,
        ErrorKindDto::Cycle => ErrorKind::Cycle,
    }
}

fn cell_location_to_dto(location: &CellLocation) -> CellLocationDto {
    CellLocationDto {
        sheet_id: location.sheet_id.as_str().to_owned(),
        sheet_name: location.sheet_name.clone(),
        cell: location.cell.to_a1(),
    }
}

fn cell_location_from_dto(dto: &CellLocationDto) -> Result<CellLocation, RuntimeWireError> {
    let sheet_id = SheetId::parse(&dto.sheet_id)
        .map_err(|error| RuntimeWireError::invalid("cell location.sheet_id", error.to_string()))?;
    Ok(CellLocation::new(
        sheet_id,
        dto.sheet_name.clone(),
        parse_canonical_cell("cell location.cell", &dto.cell)?,
    ))
}

fn cell_locations_to_dto(locations: &[CellLocation]) -> Vec<CellLocationDto> {
    locations.iter().map(cell_location_to_dto).collect()
}

fn cell_locations_from_dto(
    locations: &[CellLocationDto],
) -> Result<Vec<CellLocation>, RuntimeWireError> {
    locations.iter().map(cell_location_from_dto).collect()
}

fn excel_error_from_dto(context: &'static str, text: &str) -> Result<ExcelError, RuntimeWireError> {
    ExcelError::parse(text).map_err(|error| RuntimeWireError::invalid(context, error.to_string()))
}

/// Converts an error cell to its wire DTO.
pub(crate) fn error_cell_to_dto(cell: &ErrorCell) -> ErrorCellDto {
    ErrorCellDto {
        location: cell_location_to_dto(&cell.location),
        error: cell.error.as_str().to_owned(),
        kind: error_kind_to_dto(cell.kind),
        is_root_cause: cell.is_root_cause,
        in_cycle: cell.in_cycle,
        formula: cell.formula.clone(),
        propagated_from: cell.propagated_from.as_ref().map(cell_location_to_dto),
        root_causes: cell_locations_to_dto(&cell.root_causes),
        affected_outputs: cell.affected_outputs.clone(),
        affected_cells: cell_locations_to_dto(&cell.affected_cells),
    }
}

/// Converts an error cell DTO to the domain type.
pub(crate) fn error_cell_from_dto(dto: &ErrorCellDto) -> Result<ErrorCell, RuntimeWireError> {
    Ok(ErrorCell {
        location: cell_location_from_dto(&dto.location)?,
        error: excel_error_from_dto("error cell.error", &dto.error)?,
        kind: error_kind_from_dto(dto.kind),
        is_root_cause: dto.is_root_cause,
        in_cycle: dto.in_cycle,
        formula: dto.formula.clone(),
        propagated_from: dto
            .propagated_from
            .as_ref()
            .map(cell_location_from_dto)
            .transpose()?,
        root_causes: cell_locations_from_dto(&dto.root_causes)?,
        affected_outputs: dto.affected_outputs.clone(),
        affected_cells: cell_locations_from_dto(&dto.affected_cells)?,
    })
}

/// Converts an output error state to its wire DTO.
pub(crate) fn output_error_state_to_dto(state: &OutputErrorState) -> OutputErrorStateDto {
    OutputErrorStateDto {
        output: state.output.clone(),
        fresh: state.fresh,
        excel_error: state.excel_error.map(|error| error.as_str().to_owned()),
        error_cells: cell_locations_to_dto(&state.error_cells),
        root_causes: cell_locations_to_dto(&state.root_causes),
        conversion_error: state.conversion_error.clone(),
    }
}

/// Converts an output error state DTO to the domain type.
pub(crate) fn output_error_state_from_dto(
    dto: &OutputErrorStateDto,
) -> Result<OutputErrorState, RuntimeWireError> {
    Ok(OutputErrorState {
        output: dto.output.clone(),
        fresh: dto.fresh,
        excel_error: dto
            .excel_error
            .as_deref()
            .map(|text| excel_error_from_dto("output error state.excel_error", text))
            .transpose()?,
        error_cells: cell_locations_from_dto(&dto.error_cells)?,
        root_causes: cell_locations_from_dto(&dto.root_causes)?,
        conversion_error: dto.conversion_error.clone(),
    })
}

/// Converts post-calc error analysis to its wire DTO.
pub(crate) fn error_analysis_to_dto(
    analysis: &ErrorAnalysis,
) -> Result<ErrorAnalysisDto, RuntimeWireError> {
    Ok(ErrorAnalysisDto {
        error_cells: analysis.error_cells.iter().map(error_cell_to_dto).collect(),
        output_errors: analysis
            .output_errors
            .iter()
            .map(output_error_state_to_dto)
            .collect(),
        output_states: analysis
            .output_states
            .iter()
            .map(output_error_state_to_dto)
            .collect(),
        cycle_cells: cell_locations_to_dto(&analysis.cycle_cells),
        diagnostics: diagnostics_to_dto(&analysis.diagnostics)?,
    })
}

/// Converts an error analysis DTO to the domain type.
pub(crate) fn error_analysis_from_dto(
    dto: &ErrorAnalysisDto,
) -> Result<ErrorAnalysis, RuntimeWireError> {
    Ok(ErrorAnalysis {
        error_cells: dto
            .error_cells
            .iter()
            .map(error_cell_from_dto)
            .collect::<Result<Vec<_>, _>>()?,
        output_errors: dto
            .output_errors
            .iter()
            .map(output_error_state_from_dto)
            .collect::<Result<Vec<_>, _>>()?,
        output_states: dto
            .output_states
            .iter()
            .map(output_error_state_from_dto)
            .collect::<Result<Vec<_>, _>>()?,
        cycle_cells: cell_locations_from_dto(&dto.cycle_cells)?,
        diagnostics: diagnostics_from_dto(&dto.diagnostics)?,
    })
}

/// Converts an error explanation to its wire DTO.
pub(crate) fn error_explanation_to_dto(
    explanation: &ErrorExplanation,
) -> Result<ErrorExplanationDto, RuntimeWireError> {
    let target = match &explanation.target {
        ErrorTarget::Cell(location) => ErrorTargetDto::Cell {
            location: cell_location_to_dto(location),
        },
        ErrorTarget::Output(name) => ErrorTargetDto::Output { name: name.clone() },
    };
    Ok(ErrorExplanationDto {
        target,
        error: explanation.error.map(|error| error.as_str().to_owned()),
        kind: explanation.kind.map(error_kind_to_dto),
        is_root_cause: explanation.is_root_cause,
        in_cycle: explanation.in_cycle,
        root_causes: explanation
            .root_causes
            .iter()
            .map(|root| ErrorRootCauseDto {
                location: cell_location_to_dto(&root.location),
                error: root.error.as_str().to_owned(),
                kind: error_kind_to_dto(root.kind),
                formula: root.formula.clone(),
                in_cycle: root.in_cycle,
            })
            .collect(),
        precedent_path: cell_locations_to_dto(&explanation.precedent_path),
        affected_outputs: explanation.affected_outputs.clone(),
        affected_cells: cell_locations_to_dto(&explanation.affected_cells),
        notes: explanation.notes.clone(),
    })
}

/// Converts an error explanation DTO to the domain type.
pub(crate) fn error_explanation_from_dto(
    dto: &ErrorExplanationDto,
) -> Result<ErrorExplanation, RuntimeWireError> {
    let target = match &dto.target {
        ErrorTargetDto::Cell { location } => ErrorTarget::Cell(cell_location_from_dto(location)?),
        ErrorTargetDto::Output { name } => ErrorTarget::Output(name.clone()),
    };
    Ok(ErrorExplanation {
        target,
        error: dto
            .error
            .as_deref()
            .map(|text| excel_error_from_dto("error explanation.error", text))
            .transpose()?,
        kind: dto.kind.map(error_kind_from_dto),
        is_root_cause: dto.is_root_cause,
        in_cycle: dto.in_cycle,
        root_causes: dto
            .root_causes
            .iter()
            .map(|root| {
                Ok(ErrorRootCause {
                    location: cell_location_from_dto(&root.location)?,
                    error: excel_error_from_dto("error explanation.root_cause.error", &root.error)?,
                    kind: error_kind_from_dto(root.kind),
                    formula: root.formula.clone(),
                    in_cycle: root.in_cycle,
                })
            })
            .collect::<Result<Vec<_>, RuntimeWireError>>()?,
        precedent_path: cell_locations_from_dto(&dto.precedent_path)?,
        affected_outputs: dto.affected_outputs.clone(),
        affected_cells: cell_locations_from_dto(&dto.affected_cells)?,
        notes: dto.notes.clone(),
    })
}

fn validation_mode_to_dto(mode: ValidationMode) -> ValidationModeDto {
    match mode {
        ValidationMode::StaticOnly => ValidationModeDto::StaticOnly,
        ValidationMode::Full => ValidationModeDto::Full,
    }
}

fn validation_mode_from_dto(mode: ValidationModeDto) -> ValidationMode {
    match mode {
        ValidationModeDto::StaticOnly => ValidationMode::StaticOnly,
        ValidationModeDto::Full => ValidationMode::Full,
    }
}

fn validation_policy_to_dto(policy: ValidationPolicy) -> ValidationPolicyDto {
    match policy {
        ValidationPolicy::Strict => ValidationPolicyDto::Strict,
        ValidationPolicy::Lenient => ValidationPolicyDto::Lenient,
    }
}

fn validation_policy_from_dto(policy: ValidationPolicyDto) -> ValidationPolicy {
    match policy {
        ValidationPolicyDto::Strict => ValidationPolicy::Strict,
        ValidationPolicyDto::Lenient => ValidationPolicy::Lenient,
    }
}

fn summary_to_dto(summary: ValidationSummary) -> ValidationSummaryDto {
    ValidationSummaryDto {
        errors: summary.errors as u64,
        warnings: summary.warnings as u64,
        infos: summary.infos as u64,
        error_cells: summary.error_cells as u64,
        root_cause_cells: summary.root_cause_cells as u64,
        output_errors: summary.output_errors as u64,
    }
}

fn summary_from_dto(dto: &ValidationSummaryDto) -> ValidationSummary {
    ValidationSummary {
        errors: usize::try_from(dto.errors).unwrap_or(usize::MAX),
        warnings: usize::try_from(dto.warnings).unwrap_or(usize::MAX),
        infos: usize::try_from(dto.infos).unwrap_or(usize::MAX),
        error_cells: usize::try_from(dto.error_cells).unwrap_or(usize::MAX),
        root_cause_cells: usize::try_from(dto.root_cause_cells).unwrap_or(usize::MAX),
        output_errors: usize::try_from(dto.output_errors).unwrap_or(usize::MAX),
    }
}

/// Converts a validation report to its wire DTO.
pub(crate) fn validation_report_to_dto(
    report: &ValidationReport,
) -> Result<ValidationReportDto, RuntimeWireError> {
    Ok(ValidationReportDto {
        schema: VALIDATION_SCHEMA_ID.to_owned(),
        schema_version: super::RUNTIME_SCHEMA_VERSION,
        mode: validation_mode_to_dto(report.mode),
        policy: validation_policy_to_dto(report.policy),
        ok: report.ok,
        outputs_allowed: report.outputs_allowed,
        exit_code: report.exit_code,
        diagnostics: diagnostics_to_dto(&report.diagnostics)?,
        summary: summary_to_dto(report.summary),
        error_analysis: report
            .error_analysis
            .as_ref()
            .map(error_analysis_to_dto)
            .transpose()?,
        pending_inputs: report
            .pending_inputs
            .iter()
            .map(input_request_to_dto)
            .collect::<Result<Vec<_>, _>>()?,
        pending_capabilities: report
            .pending_capabilities
            .iter()
            .map(capability_request_to_dto)
            .collect::<Result<Vec<_>, _>>()?,
    })
}

/// Converts a validation report DTO to the domain type, rejecting
/// inconsistent derived fields (ok/outputs_allowed/exit_code/summary).
pub(crate) fn validation_report_from_dto(
    dto: &ValidationReportDto,
    limits: &RuntimeWireLimits,
) -> Result<ValidationReport, RuntimeWireError> {
    let diagnostics = diagnostics_from_dto(&dto.diagnostics)?;
    let analysis = dto
        .error_analysis
        .as_ref()
        .map(error_analysis_from_dto)
        .transpose()?;
    let pending_inputs = dto
        .pending_inputs
        .iter()
        .map(|request| input_request_from_dto(request, limits))
        .collect::<Result<Vec<_>, _>>()?;
    let pending_capabilities = dto
        .pending_capabilities
        .iter()
        .map(|request| capability_request_from_dto(request, limits))
        .collect::<Result<Vec<_>, _>>()?;
    let report = ValidationReport::build(
        validation_mode_from_dto(dto.mode),
        validation_policy_from_dto(dto.policy),
        diagnostics,
        analysis,
        pending_inputs,
        pending_capabilities,
    );
    if report.ok != dto.ok
        || report.outputs_allowed != dto.outputs_allowed
        || report.exit_code != dto.exit_code
        || report.summary != summary_from_dto(&dto.summary)
    {
        return Err(RuntimeWireError::invalid(
            "validation report",
            "declared ok/outputs_allowed/exit_code/summary do not match diagnostics and error analysis",
        ));
    }
    Ok(report)
}
