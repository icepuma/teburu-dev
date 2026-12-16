use super::{
    BTreeMap, BindingConstraints, BindingConstraintsDto, BindingTarget, BindingTargetDto,
    BlobValue, CivilDate, CivilTime, ExcelError, InputValue, InputValueDto, Matrix, OutputValue,
    OutputValueDto, OverwritePolicy, OverwritePolicyDto, RuntimeWireError, RuntimeWireLimits,
    TableRegionKind, TableRegionKindDto, conversion_error, decode_bytes_base64,
    encode_bytes_base64, length_from_u64, parse_canonical_cell, parse_canonical_range,
};

pub(super) fn normalize_zero(value: f64) -> f64 {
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

pub(super) fn overwrite_to_dto(policy: OverwritePolicy) -> OverwritePolicyDto {
    match policy {
        OverwritePolicy::RejectFormulas => OverwritePolicyDto::RejectFormulas,
        OverwritePolicy::AllowFormulaOverwrite => OverwritePolicyDto::AllowFormulaOverwrite,
    }
}

pub(super) fn overwrite_from_dto(dto: OverwritePolicyDto) -> OverwritePolicy {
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
