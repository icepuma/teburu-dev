use super::{
    BindingConstraints, BindingShape, BindingType, CalcValue, CellValue, ConversionError,
    DateSystem, Matrix, OutputValue, check_fixed_shape_bounds, check_numeric_constraints,
    check_text_constraints, checked_safe_integer, safe_integer_from_f64, shape_description,
};

fn scalar_output_from_cell(
    value: &CellValue,
    ty: &BindingType,
    constraints: &BindingConstraints,
    system: DateSystem,
) -> Result<OutputValue, ConversionError> {
    if let CellValue::Error(error) = value {
        return Ok(OutputValue::Error(*error));
    }
    if value.is_empty() {
        return Ok(OutputValue::Empty);
    }
    match ty {
        BindingType::Any => match value {
            CellValue::Empty => Ok(OutputValue::Empty),
            CellValue::Number(number) => {
                if !number.is_finite() {
                    return Err(ConversionError::NonFiniteNumber);
                }
                check_numeric_constraints(constraints, *number)?;
                Ok(OutputValue::Number(*number))
            }
            CellValue::Text(text) => {
                check_text_constraints(constraints, text)?;
                Ok(OutputValue::Text(text.clone()))
            }
            CellValue::Bool(boolean) => Ok(OutputValue::Bool(*boolean)),
            CellValue::Error(error) => Ok(OutputValue::Error(*error)),
        },
        BindingType::Number => match value {
            CellValue::Number(number) => {
                if !number.is_finite() {
                    return Err(ConversionError::NonFiniteNumber);
                }
                check_numeric_constraints(constraints, *number)?;
                Ok(OutputValue::Number(*number))
            }
            other => Err(ConversionError::TypeMismatch {
                expected: "number".to_owned(),
                actual: cell_kind(other),
            }),
        },
        BindingType::Integer => match value {
            CellValue::Number(number) => {
                let integer = safe_integer_from_f64(*number)?;
                check_numeric_constraints(constraints, integer as f64)?;
                Ok(OutputValue::Integer(integer))
            }
            other => Err(ConversionError::TypeMismatch {
                expected: "integer".to_owned(),
                actual: cell_kind(other),
            }),
        },
        BindingType::Bool => match value {
            CellValue::Bool(boolean) => Ok(OutputValue::Bool(*boolean)),
            other => Err(ConversionError::TypeMismatch {
                expected: "bool".to_owned(),
                actual: cell_kind(other),
            }),
        },
        BindingType::Text => match value {
            CellValue::Text(text) => {
                check_text_constraints(constraints, text)?;
                Ok(OutputValue::Text(text.clone()))
            }
            other => Err(ConversionError::TypeMismatch {
                expected: "text".to_owned(),
                actual: cell_kind(other),
            }),
        },
        BindingType::Date => match value {
            CellValue::Number(number) => {
                if !number.is_finite() {
                    return Err(ConversionError::NonFiniteNumber);
                }
                check_numeric_constraints(constraints, *number)?;
                if number.fract() == 0.0 {
                    let date = system.serial_to_date(*number)?;
                    Ok(OutputValue::Date(date))
                } else {
                    let (date, time) = system.serial_to_date_time(*number)?;
                    Ok(OutputValue::DateTime(date, time))
                }
            }
            other => Err(ConversionError::TypeMismatch {
                expected: "date".to_owned(),
                actual: cell_kind(other),
            }),
        },
        BindingType::Matrix(_) => Err(ConversionError::TypeMismatch {
            expected: ty.describe(),
            actual: cell_kind(value),
        }),
    }
}

fn cell_kind(value: &CellValue) -> &'static str {
    match value {
        CellValue::Empty => "empty",
        CellValue::Number(_) => "number",
        CellValue::Text(_) => "text",
        CellValue::Bool(_) => "bool",
        CellValue::Error(_) => "error",
    }
}

fn scalar_output_from_raw(
    value: &OutputValue,
    ty: &BindingType,
    constraints: &BindingConstraints,
    system: DateSystem,
) -> Result<OutputValue, ConversionError> {
    match value {
        OutputValue::Matrix(_) => {
            return Err(ConversionError::TypeMismatch {
                expected: ty.describe(),
                actual: "matrix",
            });
        }
        OutputValue::Error(error) => return Ok(OutputValue::Error(*error)),
        OutputValue::Empty => return Ok(OutputValue::Empty),
        _ => {}
    }
    match ty {
        BindingType::Any => match value {
            OutputValue::Number(number) => {
                if !number.is_finite() {
                    return Err(ConversionError::NonFiniteNumber);
                }
                check_numeric_constraints(constraints, *number)?;
                Ok(OutputValue::Number(*number))
            }
            OutputValue::Integer(integer) => {
                let integer = checked_safe_integer(*integer)?;
                check_numeric_constraints(constraints, integer as f64)?;
                Ok(OutputValue::Integer(integer))
            }
            OutputValue::Bool(boolean) => Ok(OutputValue::Bool(*boolean)),
            OutputValue::Text(text) => {
                check_text_constraints(constraints, text)?;
                Ok(OutputValue::Text(text.clone()))
            }
            OutputValue::Date(date) => {
                let serial = system.date_to_serial(*date)?;
                check_numeric_constraints(constraints, serial)?;
                Ok(OutputValue::Date(*date))
            }
            OutputValue::DateTime(date, time) => {
                let serial = system.date_time_to_serial(*date, *time)?;
                check_numeric_constraints(constraints, serial)?;
                Ok(OutputValue::DateTime(*date, *time))
            }
            OutputValue::Error(error) => Ok(OutputValue::Error(*error)),
            OutputValue::Empty => Ok(OutputValue::Empty),
            OutputValue::Matrix(_) => Err(ConversionError::TypeMismatch {
                expected: ty.describe(),
                actual: "matrix",
            }),
        },
        BindingType::Number => match value {
            OutputValue::Number(number) => {
                if !number.is_finite() {
                    return Err(ConversionError::NonFiniteNumber);
                }
                check_numeric_constraints(constraints, *number)?;
                Ok(OutputValue::Number(*number))
            }
            OutputValue::Integer(integer) => {
                let integer = checked_safe_integer(*integer)?;
                let number = integer as f64;
                check_numeric_constraints(constraints, number)?;
                Ok(OutputValue::Number(number))
            }
            other => Err(ConversionError::TypeMismatch {
                expected: "number".to_owned(),
                actual: other.kind_name(),
            }),
        },
        BindingType::Integer => match value {
            OutputValue::Integer(integer) => {
                let integer = checked_safe_integer(*integer)?;
                check_numeric_constraints(constraints, integer as f64)?;
                Ok(OutputValue::Integer(integer))
            }
            OutputValue::Number(number) => {
                let integer = safe_integer_from_f64(*number)?;
                let integer = checked_safe_integer(integer)?;
                check_numeric_constraints(constraints, integer as f64)?;
                Ok(OutputValue::Integer(integer))
            }
            other => Err(ConversionError::TypeMismatch {
                expected: "integer".to_owned(),
                actual: other.kind_name(),
            }),
        },
        BindingType::Bool => match value {
            OutputValue::Bool(boolean) => Ok(OutputValue::Bool(*boolean)),
            other => Err(ConversionError::TypeMismatch {
                expected: "bool".to_owned(),
                actual: other.kind_name(),
            }),
        },
        BindingType::Text => match value {
            OutputValue::Text(text) => {
                check_text_constraints(constraints, text)?;
                Ok(OutputValue::Text(text.clone()))
            }
            other => Err(ConversionError::TypeMismatch {
                expected: "text".to_owned(),
                actual: other.kind_name(),
            }),
        },
        BindingType::Date => match value {
            OutputValue::Date(date) => {
                let serial = system.date_to_serial(*date)?;
                check_numeric_constraints(constraints, serial)?;
                Ok(OutputValue::Date(*date))
            }
            OutputValue::DateTime(date, time) => {
                let serial = system.date_time_to_serial(*date, *time)?;
                check_numeric_constraints(constraints, serial)?;
                Ok(OutputValue::DateTime(*date, *time))
            }
            OutputValue::Number(number) => {
                if !number.is_finite() {
                    return Err(ConversionError::NonFiniteNumber);
                }
                check_numeric_constraints(constraints, *number)?;
                if number.fract() == 0.0 {
                    Ok(OutputValue::Date(system.serial_to_date(*number)?))
                } else {
                    let (date, time) = system.serial_to_date_time(*number)?;
                    Ok(OutputValue::DateTime(date, time))
                }
            }
            OutputValue::Integer(integer) => {
                let serial = *integer as f64;
                check_numeric_constraints(constraints, serial)?;
                Ok(OutputValue::Date(system.serial_to_date(serial)?))
            }
            other => Err(ConversionError::TypeMismatch {
                expected: "date".to_owned(),
                actual: other.kind_name(),
            }),
        },
        BindingType::Matrix(_) => Err(ConversionError::TypeMismatch {
            expected: ty.describe(),
            actual: value.kind_name(),
        }),
    }
}

/// Converts a calculation runtime value into an untyped [`OutputValue`].
///
/// Excel errors become [`OutputValue::Error`] and arrays become
/// [`OutputValue::Matrix`]. References and lambdas are not materializable cell
/// outputs and produce [`ConversionError::UnsupportedValue`].
///
/// # Errors
///
/// Returns [`ConversionError`] for non-finite numbers or unsupported runtime
/// value forms.
pub fn raw_output_from_calc(value: &CalcValue) -> Result<OutputValue, ConversionError> {
    match value {
        CalcValue::Empty | CalcValue::Missing => Ok(OutputValue::Empty),
        CalcValue::Number(number) => {
            if number.is_finite() {
                Ok(OutputValue::Number(*number))
            } else {
                Err(ConversionError::NonFiniteNumber)
            }
        }
        CalcValue::Text(text) => Ok(OutputValue::Text(text.clone())),
        CalcValue::Bool(boolean) => Ok(OutputValue::Bool(*boolean)),
        CalcValue::Error(error) => Ok(OutputValue::Error(*error)),
        CalcValue::Array(array) => {
            let mut values = Vec::with_capacity(array.len());
            for element in array.values() {
                values.push(raw_output_from_calc(element)?);
            }
            let matrix = Matrix::new(array.rows(), array.cols(), values)?;
            Ok(OutputValue::Matrix(matrix))
        }
        CalcValue::Reference(_) => Err(ConversionError::UnsupportedValue { kind: "reference" }),
        CalcValue::Lambda(_) => Err(ConversionError::UnsupportedValue { kind: "lambda" }),
    }
}

/// Converts a core cell value into an untyped [`OutputValue`].
#[must_use]
pub fn raw_output_from_cell(value: &CellValue) -> OutputValue {
    match value {
        CellValue::Empty => OutputValue::Empty,
        CellValue::Number(number) => OutputValue::Number(*number),
        CellValue::Text(text) => OutputValue::Text(text.clone()),
        CellValue::Bool(boolean) => OutputValue::Bool(*boolean),
        CellValue::Error(error) => OutputValue::Error(*error),
    }
}

/// Applies a binding type, shape, and constraints to a raw output value.
///
/// Excel error values and empty values pass through unchanged (preserving
/// errors as data). Matrices are shape-checked against `shape` and the target
/// grid; a scalar raw value may be wrapped into a 1x1 matrix only for a
/// single-cell matrix target. For target grids with more than one cell the
/// matrix must match the target dimensions.
///
/// # Errors
///
/// Returns [`ConversionError`] for type/shape/constraint/date failures.
pub fn convert_output_value(
    raw: OutputValue,
    ty: &BindingType,
    shape: &BindingShape,
    constraints: &BindingConstraints,
    target_rows: u32,
    target_cols: u32,
    system: DateSystem,
) -> Result<OutputValue, ConversionError> {
    constraints.validate()?;
    let target_rows_usize = usize::try_from(target_rows).unwrap_or(usize::MAX);
    let target_cols_usize = usize::try_from(target_cols).unwrap_or(usize::MAX);
    let single_cell = target_rows == 1 && target_cols == 1;
    match shape {
        BindingShape::Scalar => {
            if matches!(raw, OutputValue::Matrix(_)) {
                return Err(ConversionError::ShapeMismatch {
                    expected: "scalar".to_owned(),
                    actual: "matrix".to_owned(),
                });
            }
            if !single_cell {
                return Err(ConversionError::ShapeMismatch {
                    expected: "scalar target with 1 cell".to_owned(),
                    actual: format!("{target_rows}x{target_cols} target"),
                });
            }
            scalar_output_from_raw(&raw, ty, constraints, system)
        }
        BindingShape::Matrix { .. } => {
            let matrix = match raw {
                OutputValue::Matrix(matrix) => matrix,
                scalar if single_cell => Matrix::single(scalar),
                other => {
                    return Err(ConversionError::ShapeMismatch {
                        expected: shape_description(shape),
                        actual: other.kind_name().to_owned(),
                    });
                }
            };
            let rows = matrix.rows();
            let cols = matrix.cols();
            check_fixed_shape_bounds(shape, rows, cols)?;
            if !single_cell && (rows != target_rows_usize || cols != target_cols_usize) {
                return Err(ConversionError::ShapeMismatch {
                    expected: format!("target {target_rows}x{target_cols}"),
                    actual: format!("matrix {rows}x{cols}"),
                });
            }
            let element_type = match ty {
                BindingType::Matrix(inner) => inner.as_ref(),
                other => other,
            };
            if matches!(element_type, BindingType::Matrix(_)) {
                return Err(ConversionError::TypeMismatch {
                    expected: "scalar matrix element".to_owned(),
                    actual: "matrix",
                });
            }
            let mut values = Vec::with_capacity(matrix.len());
            for element in matrix.into_values() {
                if matches!(element, OutputValue::Matrix(_)) {
                    return Err(ConversionError::ShapeMismatch {
                        expected: "scalar matrix element".to_owned(),
                        actual: "matrix".to_owned(),
                    });
                }
                values.push(scalar_output_from_raw(
                    &element,
                    element_type,
                    constraints,
                    system,
                )?);
            }
            let matrix = Matrix::new(rows, cols, values)?;
            Ok(OutputValue::Matrix(matrix))
        }
    }
}

/// Converts a single core cell value using a scalar binding type and
/// constraints.
///
/// # Errors
///
/// Returns [`ConversionError`] for type/constraint/date failures.
pub fn convert_cell_to_output_scalar(
    value: &CellValue,
    ty: &BindingType,
    constraints: &BindingConstraints,
    system: DateSystem,
) -> Result<OutputValue, ConversionError> {
    constraints.validate()?;
    scalar_output_from_cell(value, ty, constraints, system)
}
