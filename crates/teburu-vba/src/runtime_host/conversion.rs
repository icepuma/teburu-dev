use super::{CalcValue, CellValue, ExcelError, HostError};

/// Converts a calculation value into a core cell scalar value (arrays use the
/// top-left element; non-scalar runtime-only values become `#VALUE!`).
#[must_use]
pub fn calc_value_to_cell_value(value: &CalcValue) -> CellValue {
    match value {
        CalcValue::Empty | CalcValue::Missing => CellValue::Empty,
        CalcValue::Number(number) => {
            CellValue::number(*number).unwrap_or(CellValue::Error(ExcelError::Num))
        }
        CalcValue::Text(text) => CellValue::Text(text.clone()),
        CalcValue::Bool(flag) => CellValue::Bool(*flag),
        CalcValue::Error(error) => CellValue::Error(*error),
        CalcValue::Array(array) => array
            .get(0, 0)
            .map_or(CellValue::Empty, calc_value_to_cell_value),
        CalcValue::Reference(_) | CalcValue::Lambda(_) => CellValue::Error(ExcelError::Value),
    }
}

pub(super) fn formula_literal(value: &CellValue) -> Result<String, HostError> {
    match value {
        CellValue::Empty => Ok("".to_string()),
        CellValue::Number(number) => {
            if number.is_finite() {
                Ok(format!("{number}"))
            } else {
                Err(HostError::InvalidArgument(
                    "non-finite number in worksheet-function argument".to_string(),
                ))
            }
        }
        CellValue::Text(text) => Ok(format!("\"{}\"", text.replace('"', "\"\""))),
        CellValue::Bool(flag) => Ok(if *flag { "TRUE" } else { "FALSE" }.to_string()),
        CellValue::Error(error) => Err(HostError::Evaluation(format!(
            "cannot build a formula literal for error {error:?}"
        ))),
    }
}
