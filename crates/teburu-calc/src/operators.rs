//! Excel operators: unary `+`/`-`, postfix `%`, arithmetic, concatenation,
//! comparisons, and basic array lifting/broadcasting.
//!
//! # Semantics implemented (best-effort from documentation; no Excel oracle)
//!
//! - Errors are values: for scalar binary operations the left error wins over
//!   the right error; errors propagate through unary/percent operators.
//! - Arithmetic coerces operands to numbers (`Empty`/`Missing` → `0`, booleans
//!   → `1`/`0`, numeric text via the injected locale). Division by zero yields
//!   `#DIV/0!`; non-finite overflow/domain results yield `#NUM!` (including
//!   `0^0`, `0^negative`, and negative base with fractional exponent).
//! - Concatenation `&` coerces operands to text and propagates errors.
//! - Comparisons order values by Excel type rank
//!   `number < text < boolean`, compare numbers numerically, booleans
//!   `FALSE < TRUE`, and text case-insensitively using Unicode lowercase
//!   mapping (full Excel collation is not emulated). Blank/`Empty` compares as
//!   `0` against numbers, `""` against text, and `FALSE` against booleans;
//!   `Empty = Empty` is true. `Empty` is distinct from `Text("")` in the value
//!   model even though comparisons against text may coerce blanks to `""`
//!   (tracked as best-effort parity).
//! - **Array lifting**: scalar/array operands lift elementwise. A dimension of
//!   size 1 broadcasts; mismatched dimensions fill out-of-range elements with
//!   `#N/A`. `max_array_cells` bounds every lifted result.
//! - Reference-only operators (`:`, space intersection, `,` union) are handled
//!   by the evaluator because they require workbook references; arithmetic
//!   operands are dereferenced before reaching this module.

use std::cmp::Ordering;

use teburu_core::value::ExcelError;
use teburu_formula::{BinaryOp, UnaryOp};

use crate::coerce::{Locale, coerce_to_number, coerce_to_text};
use crate::error::EvalError;
use crate::value::{Array, Value};

/// Maximum text length produced by Excel string operations (in Unicode scalar
/// values).
pub const MAX_TEXT_CHARS: usize = 32_767;

/// Applies unary `+`/`-` to a value with array lifting.
///
/// # Errors
///
/// Returns [`EvalError::ArrayLimitExceeded`] if a lifted result exceeds
/// `max_array_cells`.
pub fn apply_unary(
    op: UnaryOp,
    value: &Value,
    locale: &Locale,
    max_array_cells: u64,
) -> Result<Value, EvalError> {
    apply_unary_with_fuel(op, value, locale, max_array_cells, |_| Ok(()))
}

pub(crate) fn apply_unary_with_fuel(
    op: UnaryOp,
    value: &Value,
    locale: &Locale,
    max_array_cells: u64,
    mut charge_fuel: impl FnMut(u64) -> Result<(), EvalError>,
) -> Result<Value, EvalError> {
    match value {
        Value::Array(array) => {
            let cells = u64::try_from(array.len()).unwrap_or(u64::MAX);
            if cells > max_array_cells {
                return Err(EvalError::ArrayLimitExceeded {
                    cells,
                    limit: max_array_cells,
                });
            }
            charge_fuel(cells)?;
            let mut values = Vec::with_capacity(array.len());
            for item in array.values() {
                values.push(unary_scalar(op, item, locale));
            }
            build_array(array.rows(), array.cols(), values, max_array_cells)
        }
        other => Ok(unary_scalar(op, other, locale)),
    }
}

/// Applies postfix `%` (divide by 100) to a value with array lifting.
///
/// # Errors
///
/// Returns [`EvalError::ArrayLimitExceeded`] if a lifted result exceeds
/// `max_array_cells`.
pub fn apply_percent(
    value: &Value,
    locale: &Locale,
    max_array_cells: u64,
) -> Result<Value, EvalError> {
    apply_percent_with_fuel(value, locale, max_array_cells, |_| Ok(()))
}

pub(crate) fn apply_percent_with_fuel(
    value: &Value,
    locale: &Locale,
    max_array_cells: u64,
    mut charge_fuel: impl FnMut(u64) -> Result<(), EvalError>,
) -> Result<Value, EvalError> {
    match value {
        Value::Array(array) => {
            let cells = u64::try_from(array.len()).unwrap_or(u64::MAX);
            if cells > max_array_cells {
                return Err(EvalError::ArrayLimitExceeded {
                    cells,
                    limit: max_array_cells,
                });
            }
            charge_fuel(cells)?;
            let mut values = Vec::with_capacity(array.len());
            for item in array.values() {
                values.push(percent_scalar(item, locale));
            }
            build_array(array.rows(), array.cols(), values, max_array_cells)
        }
        other => Ok(percent_scalar(other, locale)),
    }
}

/// Applies a scalar binary operator (`+ - * / ^ & = <> < > <= >=`) with array
/// lifting/broadcasting.
///
/// Reference operators (`:`, intersection, union) are rejected with `#VALUE!`
/// here; the evaluator handles them before dereferencing operands.
///
/// # Errors
///
/// Returns [`EvalError::ArrayLimitExceeded`] if a lifted result exceeds
/// `max_array_cells`.
pub fn apply_binary(
    op: BinaryOp,
    left: &Value,
    right: &Value,
    locale: &Locale,
    max_array_cells: u64,
) -> Result<Value, EvalError> {
    apply_binary_with_fuel(op, left, right, locale, max_array_cells, |_| Ok(()))
}

pub(crate) fn apply_binary_with_fuel(
    op: BinaryOp,
    left: &Value,
    right: &Value,
    locale: &Locale,
    max_array_cells: u64,
    mut charge_fuel: impl FnMut(u64) -> Result<(), EvalError>,
) -> Result<Value, EvalError> {
    let left_array = left.as_array();
    let right_array = right.as_array();
    if left_array.is_none() && right_array.is_none() {
        return binary_scalar(op, left, right, locale, &mut charge_fuel);
    }
    let rows = match (left_array, right_array) {
        (Some(left), Some(right)) => left.rows().max(right.rows()),
        (Some(left), None) => left.rows(),
        (None, Some(right)) => right.rows(),
        (None, None) => 1,
    };
    let cols = match (left_array, right_array) {
        (Some(left), Some(right)) => left.cols().max(right.cols()),
        (Some(left), None) => left.cols(),
        (None, Some(right)) => right.cols(),
        (None, None) => 1,
    };
    let cells = (rows as u64).saturating_mul(cols as u64);
    if cells > max_array_cells {
        return Err(EvalError::ArrayLimitExceeded {
            cells,
            limit: max_array_cells,
        });
    }
    charge_fuel(cells)?;
    let mut values = Vec::with_capacity(rows.saturating_mul(cols));
    for row in 0..rows {
        for col in 0..cols {
            let left_item = broadcast_get(left, left_array, row, col);
            let right_item = broadcast_get(right, right_array, row, col);
            let result = match (left_item, right_item) {
                (Some(left_item), Some(right_item)) => {
                    binary_scalar(op, left_item, right_item, locale, &mut charge_fuel)?
                }
                _ => Value::Error(ExcelError::Na),
            };
            values.push(result);
        }
    }
    build_array(rows, cols, values, max_array_cells)
}

fn broadcast_get<'a>(
    scalar: &'a Value,
    array: Option<&'a Array>,
    row: usize,
    col: usize,
) -> Option<&'a Value> {
    match array {
        None => Some(scalar),
        Some(array) => {
            let resolved_row = if array.rows() == 1 { 0 } else { row };
            let resolved_col = if array.cols() == 1 { 0 } else { col };
            if resolved_row >= array.rows() || resolved_col >= array.cols() {
                None
            } else {
                array.get(resolved_row, resolved_col)
            }
        }
    }
}

fn build_array(
    rows: usize,
    cols: usize,
    values: Vec<Value>,
    max_array_cells: u64,
) -> Result<Value, EvalError> {
    match Array::new_bounded(rows, cols, values, max_array_cells) {
        Ok(array) => Ok(Value::Array(array)),
        Err(crate::value::ArrayError::LimitExceeded { cells, limit }) => {
            Err(EvalError::ArrayLimitExceeded { cells, limit })
        }
        Err(_) => Ok(Value::Error(ExcelError::Value)),
    }
}

fn unary_scalar(op: UnaryOp, value: &Value, locale: &Locale) -> Value {
    match value {
        Value::Error(error) => Value::Error(*error),
        _ => match coerce_to_number(value, locale) {
            Ok(number) => match op {
                UnaryOp::Plus => number_value(number),
                UnaryOp::Minus => number_value(-number),
            },
            Err(error) => Value::Error(error),
        },
    }
}

fn percent_scalar(value: &Value, locale: &Locale) -> Value {
    match value {
        Value::Error(error) => Value::Error(*error),
        _ => match coerce_to_number(value, locale) {
            Ok(number) => number_value(number / 100.0),
            Err(error) => Value::Error(error),
        },
    }
}

fn number_value(number: f64) -> Value {
    if number.is_finite() {
        Value::Number(number)
    } else {
        Value::Error(ExcelError::Num)
    }
}

fn binary_scalar(
    op: BinaryOp,
    left: &Value,
    right: &Value,
    locale: &Locale,
    charge_fuel: &mut impl FnMut(u64) -> Result<(), EvalError>,
) -> Result<Value, EvalError> {
    if let Value::Error(error) = left {
        return Ok(Value::Error(*error));
    }
    if let Value::Error(error) = right {
        return Ok(Value::Error(*error));
    }
    let value = match op {
        BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Pow => {
            let left_number = match coerce_to_number(left, locale) {
                Ok(number) => number,
                Err(error) => return Ok(Value::Error(error)),
            };
            let right_number = match coerce_to_number(right, locale) {
                Ok(number) => number,
                Err(error) => return Ok(Value::Error(error)),
            };
            match op {
                BinaryOp::Add => number_value(left_number + right_number),
                BinaryOp::Sub => number_value(left_number - right_number),
                BinaryOp::Mul => number_value(left_number * right_number),
                BinaryOp::Div => {
                    if right_number == 0.0 {
                        Value::Error(ExcelError::Div0)
                    } else {
                        number_value(left_number / right_number)
                    }
                }
                BinaryOp::Pow => power_value(left_number, right_number),
                _ => Value::Error(ExcelError::Value),
            }
        }
        BinaryOp::Concat => {
            let left_text = match coerce_to_text(left, locale) {
                Ok(text) => text,
                Err(error) => return Ok(Value::Error(error)),
            };
            let right_text = match coerce_to_text(right, locale) {
                Ok(text) => text,
                Err(error) => return Ok(Value::Error(error)),
            };
            let scan_bytes = left_text.len().saturating_add(right_text.len());
            charge_fuel(u64::try_from(scan_bytes).unwrap_or(u64::MAX))?;
            let Some(_total_chars) = left_text
                .chars()
                .count()
                .checked_add(right_text.chars().count())
                .filter(|&len| len <= MAX_TEXT_CHARS)
            else {
                return Ok(Value::Error(ExcelError::Value));
            };
            let Some(total_bytes) = left_text.len().checked_add(right_text.len()) else {
                return Ok(Value::Error(ExcelError::Value));
            };
            let mut result = String::with_capacity(total_bytes);
            result.push_str(&left_text);
            result.push_str(&right_text);
            Value::Text(result)
        }
        BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Gt | BinaryOp::Le | BinaryOp::Ge => {
            match compare_values(left, right) {
                Ok(ordering) => {
                    let result = match op {
                        BinaryOp::Eq => ordering == Ordering::Equal,
                        BinaryOp::Ne => ordering != Ordering::Equal,
                        BinaryOp::Lt => ordering == Ordering::Less,
                        BinaryOp::Gt => ordering == Ordering::Greater,
                        BinaryOp::Le => ordering != Ordering::Greater,
                        BinaryOp::Ge => ordering != Ordering::Less,
                        _ => false,
                    };
                    Value::Bool(result)
                }
                Err(error) => Value::Error(error),
            }
        }
        BinaryOp::Range | BinaryOp::Intersect | BinaryOp::Union => Value::Error(ExcelError::Value),
    };
    Ok(value)
}

fn power_value(base: f64, exponent: f64) -> Value {
    if base == 0.0 {
        if exponent < 0.0 {
            return Value::Error(ExcelError::Div0);
        }
        if exponent == 0.0 {
            return Value::Error(ExcelError::Num);
        }
        return Value::Number(0.0);
    }
    if base < 0.0 && exponent.fract() != 0.0 {
        return Value::Error(ExcelError::Num);
    }
    number_value(base.powf(exponent))
}

/// Compares two values using Excel-like type ordering and case-insensitive
/// text comparison.
///
/// # Errors
///
/// Propagates the left error value first, then the right error value.
pub fn compare_values(left: &Value, right: &Value) -> Result<Ordering, ExcelError> {
    let left = match left {
        Value::Missing => &Value::Empty,
        Value::Error(error) => return Err(*error),
        other => other,
    };
    let right = match right {
        Value::Missing => &Value::Empty,
        Value::Error(error) => return Err(*error),
        other => other,
    };
    match (left, right) {
        (Value::Empty, Value::Empty) => Ok(Ordering::Equal),
        (Value::Empty, Value::Number(other)) => Ok(compare_numbers(0.0, *other)),
        (Value::Number(left), Value::Empty) => Ok(compare_numbers(*left, 0.0)),
        (Value::Empty, Value::Text(other)) => Ok(compare_text("", other)),
        (Value::Text(left), Value::Empty) => Ok(compare_text(left, "")),
        (Value::Empty, Value::Bool(other)) => Ok(false.cmp(other)),
        (Value::Bool(left), Value::Empty) => Ok(left.cmp(&false)),
        (Value::Number(left), Value::Number(right)) => Ok(compare_numbers(*left, *right)),
        (Value::Text(left), Value::Text(right)) => Ok(compare_text(left, right)),
        (Value::Bool(left), Value::Bool(right)) => Ok(left.cmp(right)),
        (left, right) => Ok(type_rank(left).cmp(&type_rank(right))),
    }
}

fn compare_numbers(left: f64, right: f64) -> Ordering {
    if left == right {
        Ordering::Equal
    } else {
        left.partial_cmp(&right)
            .unwrap_or_else(|| left.total_cmp(&right))
    }
}

fn type_rank(value: &Value) -> u8 {
    match value {
        Value::Empty | Value::Number(_) => 0,
        Value::Text(_) => 1,
        Value::Bool(_) => 2,
        Value::Error(_) => 3,
        Value::Array(_) | Value::Missing | Value::Reference(_) | Value::Lambda(_) => 4,
    }
}

/// Compares two text values case-insensitively (Unicode lowercase mapping).
///
/// Full Excel collation/locale-aware ordering is not emulated in this slice.
#[must_use]
pub fn compare_text(left: &str, right: &str) -> Ordering {
    left.to_lowercase().cmp(&right.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concat_enforces_excel_char_limit_and_charges_bytes() {
        let locale = Locale::en_us();
        let half = Value::Text("a".repeat(MAX_TEXT_CHARS));
        let one = Value::Text("b".to_owned());
        let value = apply_binary(BinaryOp::Concat, &half, &one, &locale, 10).expect("value");
        assert_eq!(value, Value::Error(ExcelError::Value));

        let mut charged = 0u64;
        let ok = apply_binary_with_fuel(
            BinaryOp::Concat,
            &Value::Text("hello".to_owned()),
            &Value::Text("world!".to_owned()),
            &locale,
            10,
            |steps| {
                charged += steps;
                Ok(())
            },
        )
        .expect("concat");
        assert_eq!(ok, Value::Text("helloworld!".to_owned()));
        assert_eq!(charged, 11);

        let exhausted = apply_binary_with_fuel(
            BinaryOp::Concat,
            &Value::Text("hello".to_owned()),
            &Value::Text("world".to_owned()),
            &locale,
            10,
            |_| Err(EvalError::FuelExhausted { limit: 5 }),
        );
        assert!(matches!(exhausted, Err(EvalError::FuelExhausted { .. })));
    }
}
