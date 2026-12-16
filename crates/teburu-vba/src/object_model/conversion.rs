use super::{ArrayDim, CellValue, ExcelError, ObjectError, Value, VbaArray, VbaType, error_number};

/// Maps an Excel error to the VBA `CVErr` number used by `Value::Error`.
#[must_use]
pub const fn excel_error_to_vba(error: ExcelError) -> i32 {
    match error {
        ExcelError::Div0 => 2007,
        ExcelError::Ref => 2023,
        ExcelError::Name => 2029,
        ExcelError::Num => 2036,
        ExcelError::Na => 2042,
        ExcelError::GettingData => 2045,
        ExcelError::Value
        | ExcelError::Null
        | ExcelError::Spill
        | ExcelError::Calc
        | ExcelError::Connect
        | ExcelError::Blocked
        | ExcelError::Field
        | ExcelError::Unknown
        | ExcelError::Busy
        | ExcelError::Python => 2015,
    }
}

/// Maps a VBA `CVErr` number to an Excel error literal.
#[must_use]
pub const fn vba_error_to_excel(number: i32) -> Option<ExcelError> {
    match number {
        2007 => Some(ExcelError::Div0),
        2015 => Some(ExcelError::Value),
        2023 => Some(ExcelError::Ref),
        2029 => Some(ExcelError::Name),
        2036 => Some(ExcelError::Num),
        2042 => Some(ExcelError::Na),
        2045 => Some(ExcelError::GettingData),
        _ => None,
    }
}

/// Converts a VBA value into a core cell value for writes.
///
/// # Errors
///
/// Returns a catchable VBA type-mismatch error for values that cannot be
/// represented in a cell (arrays, UDTs, non-Nothing objects, Null).
pub fn value_to_cell(value: &Value) -> Result<CellValue, ObjectError> {
    match value {
        Value::Empty | Value::Missing | Value::Object(None) => Ok(CellValue::Empty),
        Value::Null => Err(ObjectError::Vba {
            number: error_number::INVALID_USE_OF_NULL,
            description: "Null cannot be written to a cell".to_string(),
        }),
        Value::Bool(flag) => Ok(CellValue::Bool(*flag)),
        Value::Byte(number) => Ok(CellValue::Number(f64::from(*number))),
        Value::Integer(number) => Ok(CellValue::Number(f64::from(*number))),
        Value::Long(number) => Ok(CellValue::Number(f64::from(*number))),
        Value::LongLong(number) | Value::LongPtr(number) => number_to_cell(*number as f64),
        Value::Single(number) => number_to_cell(f64::from(*number)),
        Value::Double(number) => number_to_cell(*number),
        Value::Currency(scaled) => number_to_cell(*scaled as f64 / 10_000.0),
        Value::Decimal(decimal) => number_to_cell(decimal.to_f64()),
        Value::Date(serial) => number_to_cell(*serial),
        Value::String(text) => Ok(CellValue::Text(text.clone())),
        Value::Error(number) => Ok(CellValue::Error(
            vba_error_to_excel(*number).unwrap_or(ExcelError::Value),
        )),
        Value::Object(Some(_)) | Value::Array(_) | Value::Udt(_) => Err(ObjectError::Vba {
            number: error_number::TYPE_MISMATCH,
            description: "value cannot be converted to a cell value".to_string(),
        }),
    }
}

fn number_to_cell(number: f64) -> Result<CellValue, ObjectError> {
    if number.is_finite() {
        Ok(CellValue::Number(number))
    } else {
        Ok(CellValue::Error(ExcelError::Num))
    }
}

/// Converts a core cell value into a VBA value.
#[must_use]
pub fn cell_to_value(value: &CellValue) -> Value {
    match value {
        CellValue::Empty => Value::Empty,
        CellValue::Number(number) => Value::Double(*number),
        CellValue::Text(text) => Value::String(text.clone()),
        CellValue::Bool(flag) => Value::Bool(*flag),
        CellValue::Error(error) => Value::Error(excel_error_to_vba(*error)),
    }
}

/// Converts a core cell value into a string formula/display representation.
#[must_use]
pub fn cell_to_display_text(value: &CellValue) -> String {
    match value {
        CellValue::Empty => String::new(),
        CellValue::Number(number) => {
            if number.fract() == 0.0 && number.abs() < 1e15 {
                format!("{number:.0}")
            } else {
                format!("{number}")
            }
        }
        CellValue::Text(text) => text.clone(),
        CellValue::Bool(true) => "TRUE".to_string(),
        CellValue::Bool(false) => "FALSE".to_string(),
        CellValue::Error(error) => error.as_str().to_string(),
    }
}

/// Converts a VBA byte/numeric array into bytes (for Clipboard/XMLHTTP bodies).
///
/// # Errors
///
/// Returns a catchable type-mismatch error for non-array values or non-numeric
/// elements.
pub(crate) fn array_to_bytes(value: &Value) -> Result<Vec<u8>, ObjectError> {
    let cells = array_to_cells(value)?;
    let mut bytes = Vec::new();
    for row in cells {
        for cell in row {
            match cell {
                Value::Byte(byte) => bytes.push(byte),
                Value::Integer(number) => bytes.push((number & 0xFF) as u8),
                Value::Long(number) => bytes.push((number & 0xFF) as u8),
                other => {
                    let number = other.to_rounded_i64(0, 255).map_err(|_| ObjectError::Vba {
                        number: error_number::TYPE_MISMATCH,
                        description: "byte array element must be in 0..=255".to_string(),
                    })?;
                    bytes.push(number as u8);
                }
            }
        }
    }
    if bytes.len() > 1_048_576 {
        return Err(ObjectError::Vba {
            number: 7,
            description: "byte array exceeds 1 MiB".to_string(),
        });
    }
    Ok(bytes)
}

/// Converts a `Value::Array` (1- or 2-D) into a row-major cell matrix.
pub(super) fn array_to_cells(value: &Value) -> Result<Vec<Vec<Value>>, ObjectError> {
    let Value::Array(array) = value else {
        return Err(ObjectError::Vba {
            number: error_number::TYPE_MISMATCH,
            description: "expected an array".to_string(),
        });
    };
    let borrowed = array.borrow();
    if !borrowed.is_allocated() || borrowed.rank() == 0 || borrowed.rank() > 2 {
        return Err(ObjectError::Vba {
            number: error_number::SUBSCRIPT_OUT_OF_RANGE,
            description: "array must be allocated with rank 1 or 2".to_string(),
        });
    }
    let rows = borrowed.upper_bound(1).unwrap_or(0) - borrowed.lower_bound(1).unwrap_or(0) + 1;
    let cols = if borrowed.rank() == 2 {
        borrowed.upper_bound(2).unwrap_or(0) - borrowed.lower_bound(2).unwrap_or(0) + 1
    } else {
        1
    };
    let row_lower = borrowed.lower_bound(1).unwrap_or(0);
    let col_lower = if borrowed.rank() == 2 {
        borrowed.lower_bound(2).unwrap_or(0)
    } else {
        0
    };
    let mut matrix = Vec::with_capacity(rows.max(0) as usize);
    for row in 0..rows {
        let mut cells = Vec::with_capacity(cols.max(0) as usize);
        for col in 0..cols {
            let indices = if borrowed.rank() == 2 {
                vec![row_lower + row, col_lower + col]
            } else {
                vec![row_lower + row]
            };
            cells.push(borrowed.get(&indices).map_err(|err| ObjectError::Vba {
                number: error_number::SUBSCRIPT_OUT_OF_RANGE,
                description: err.to_string(),
            })?);
        }
        matrix.push(cells);
    }
    Ok(matrix)
}

/// Builds a 1-based 2-D VBA array from a value matrix.
pub(super) fn cells_to_array(matrix: &[Vec<Value>]) -> Result<Value, ObjectError> {
    let rows = i32::try_from(matrix.len()).map_err(|_| ObjectError::Vba {
        number: error_number::OUT_OF_MEMORY,
        description: "array too large".to_string(),
    })?;
    let cols = matrix.first().map_or(0, Vec::len);
    let cols_i32 = i32::try_from(cols).map_err(|_| ObjectError::Vba {
        number: error_number::OUT_OF_MEMORY,
        description: "array too large".to_string(),
    })?;
    if rows == 0 || cols == 0 {
        return Err(ObjectError::Vba {
            number: error_number::SUBSCRIPT_OUT_OF_RANGE,
            description: "empty range result".to_string(),
        });
    }
    let mut array = VbaArray::new(
        vec![
            ArrayDim {
                lower: 1,
                upper: rows,
            },
            ArrayDim {
                lower: 1,
                upper: cols_i32,
            },
        ],
        VbaType::Variant,
    )
    .map_err(|err| ObjectError::Vba {
        number: error_number::OUT_OF_MEMORY,
        description: err.to_string(),
    })?;
    for (row_index, row) in matrix.iter().enumerate() {
        for (col_index, value) in row.iter().enumerate() {
            array
                .set_raw(&[row_index as i32 + 1, col_index as i32 + 1], value.clone())
                .map_err(|err| ObjectError::Vba {
                    number: error_number::SUBSCRIPT_OUT_OF_RANGE,
                    description: err.to_string(),
                })?;
        }
    }
    Ok(Value::Array(std::rc::Rc::new(std::cell::RefCell::new(
        array,
    ))))
}
