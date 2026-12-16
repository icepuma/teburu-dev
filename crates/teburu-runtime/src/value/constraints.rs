use super::{
    BindingConstraints, BindingShape, BindingType, CellValue, ConversionError, DateSystem,
    InputValue, scalar_input_to_cell,
};

pub(super) fn shape_description(shape: &BindingShape) -> String {
    match shape {
        BindingShape::Scalar => "scalar".to_owned(),
        BindingShape::Matrix { rows, cols } => match (rows, cols) {
            (Some(rows), Some(cols)) => format!("matrix {rows}x{cols}"),
            (Some(rows), None) => format!("matrix {rows}x?"),
            (None, Some(cols)) => format!("matrix ?x{cols}"),
            (None, None) => "matrix".to_owned(),
        },
    }
}

pub(super) fn check_fixed_shape_bounds(
    shape: &BindingShape,
    rows: usize,
    cols: usize,
) -> Result<(), ConversionError> {
    let BindingShape::Matrix {
        rows: expected_rows,
        cols: expected_cols,
    } = shape
    else {
        return Err(ConversionError::ShapeMismatch {
            expected: "scalar".to_owned(),
            actual: format!("matrix {rows}x{cols}"),
        });
    };
    if let Some(expected_rows) = expected_rows
        && usize::try_from(*expected_rows).ok() != Some(rows)
    {
        return Err(ConversionError::ShapeMismatch {
            expected: shape_description(shape),
            actual: format!("matrix {rows}x{cols}"),
        });
    }
    if let Some(expected_cols) = expected_cols
        && usize::try_from(*expected_cols).ok() != Some(cols)
    {
        return Err(ConversionError::ShapeMismatch {
            expected: shape_description(shape),
            actual: format!("matrix {rows}x{cols}"),
        });
    }
    Ok(())
}

/// Converts a typed input value into row-major cell values for a resolved
/// target grid of `target_rows` x `target_cols` cells.
///
/// Shape is enforced against both the binding shape and the target geometry.
/// Constraints are validated for every scalar element. Dates are converted with
/// `system`.
///
/// # Errors
///
/// Returns a typed [`ConversionError`] for shape/type/constraint/date/limit
/// violations.
#[expect(
    clippy::too_many_arguments,
    reason = "signature mirrors the underlying API/protocol shape"
)]
pub fn convert_input_to_cells(
    value: &InputValue,
    ty: &BindingType,
    shape: &BindingShape,
    constraints: &BindingConstraints,
    target_rows: u32,
    target_cols: u32,
    system: DateSystem,
    max_cells: u64,
) -> Result<Vec<CellValue>, ConversionError> {
    constraints.validate()?;
    let target_rows_usize = usize::try_from(target_rows).unwrap_or(usize::MAX);
    let target_cols_usize = usize::try_from(target_cols).unwrap_or(usize::MAX);
    let target_cells = u64::from(target_rows).saturating_mul(u64::from(target_cols));
    match shape {
        BindingShape::Scalar => {
            if !value.is_scalar() {
                return Err(ConversionError::ShapeMismatch {
                    expected: "scalar".to_owned(),
                    actual: format!(
                        "matrix {}",
                        match value {
                            InputValue::Matrix(matrix) =>
                                format!("{}x{}", matrix.rows(), matrix.cols()),
                            other => other.kind_name().to_owned(),
                        }
                    ),
                });
            }
            if target_cells != 1 {
                return Err(ConversionError::ShapeMismatch {
                    expected: "scalar target with 1 cell".to_owned(),
                    actual: format!("{target_rows}x{target_cols} target"),
                });
            }
            let cell = scalar_input_to_cell(value, ty, constraints, system)?;
            Ok(vec![cell])
        }
        BindingShape::Matrix { .. } => {
            let InputValue::Matrix(matrix) = value else {
                return Err(ConversionError::ShapeMismatch {
                    expected: shape_description(shape),
                    actual: value.kind_name().to_owned(),
                });
            };
            let rows = matrix.rows();
            let cols = matrix.cols();
            check_fixed_shape_bounds(shape, rows, cols)?;
            if rows != target_rows_usize || cols != target_cols_usize {
                return Err(ConversionError::ShapeMismatch {
                    expected: format!("target {target_rows}x{target_cols}"),
                    actual: format!("matrix {rows}x{cols}"),
                });
            }
            let cells = target_cells;
            if cells > max_cells {
                return Err(ConversionError::MatrixLimitExceeded {
                    cells,
                    limit: max_cells,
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
            let mut result = Vec::with_capacity(matrix.len());
            for element in matrix.values() {
                if matches!(element, InputValue::Matrix(_)) {
                    return Err(ConversionError::ShapeMismatch {
                        expected: "scalar matrix element".to_owned(),
                        actual: "matrix".to_owned(),
                    });
                }
                result.push(scalar_input_to_cell(
                    element,
                    element_type,
                    constraints,
                    system,
                )?);
            }
            Ok(result)
        }
    }
}

/// Validates a typed input value against a type/shape/constraint schema
/// without converting it to a cell grid.
///
/// Used for input-request specs, defaults, and manifest validation.
///
/// # Errors
///
/// Returns a typed [`ConversionError`] when validation fails.
pub fn validate_input_value(
    value: &InputValue,
    ty: &BindingType,
    shape: &BindingShape,
    constraints: &BindingConstraints,
    system: DateSystem,
) -> Result<(), ConversionError> {
    constraints.validate()?;
    match shape {
        BindingShape::Scalar => {
            if matches!(value, InputValue::Matrix(_)) {
                return Err(ConversionError::ShapeMismatch {
                    expected: "scalar".to_owned(),
                    actual: "matrix".to_owned(),
                });
            }
            let _ = scalar_input_to_cell(value, ty, constraints, system)?;
            Ok(())
        }
        BindingShape::Matrix { .. } => {
            let InputValue::Matrix(matrix) = value else {
                return Err(ConversionError::ShapeMismatch {
                    expected: shape_description(shape),
                    actual: value.kind_name().to_owned(),
                });
            };
            let rows = matrix.rows();
            let cols = matrix.cols();
            check_fixed_shape_bounds(shape, rows, cols)?;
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
            for element in matrix.values() {
                if matches!(element, InputValue::Matrix(_)) {
                    return Err(ConversionError::ShapeMismatch {
                        expected: "scalar matrix element".to_owned(),
                        actual: "matrix".to_owned(),
                    });
                }
                let _ = scalar_input_to_cell(element, element_type, constraints, system)?;
            }
            Ok(())
        }
    }
}
