//! Shared argument collection helpers for statistical built-ins.
//!
//! Numerical aggregations iterate worksheet references directly through the
//! evaluator's populated-cell callback so sparse whole-column ranges do not
//! materialize large arrays. Non-numeric cells are skipped according to the
//! documented Excel argument rules for each mode.

use teburu_core::value::ExcelError;

use crate::coerce::{Locale, coerce_to_number, parse_number_text};
use crate::error::FunctionResult;
use crate::registry::{CallArg, FunctionContext};
use crate::value::{Array, Value};

/// How cell/scalar values are interpreted as numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NumberMode {
    /// Standard statistical aggregation: numbers in references/arrays only;
    /// direct scalar booleans and numeric text are coerced.
    Standard,
    /// `*A` variant: booleans become 1/0 and text becomes 0 in containers and
    /// direct arguments; blanks are ignored.
    IncludeA,
    /// `COUNT`: references/arrays count only numbers; direct booleans and
    /// numeric text count; errors and non-numeric text are ignored.
    CountOnly,
}

fn scalar_number(
    value: &Value,
    direct: bool,
    mode: NumberMode,
    locale: &Locale,
) -> Result<Option<f64>, ExcelError> {
    match value {
        Value::Error(error) => Err(*error),
        Value::Number(number) => {
            if number.is_finite() {
                Ok(Some(*number))
            } else {
                Err(ExcelError::Num)
            }
        }
        Value::Bool(boolean) => match mode {
            NumberMode::Standard => {
                if direct {
                    Ok(Some(if *boolean { 1.0 } else { 0.0 }))
                } else {
                    Ok(None)
                }
            }
            NumberMode::IncludeA => Ok(Some(if *boolean { 1.0 } else { 0.0 })),
            NumberMode::CountOnly => {
                if direct {
                    Ok(Some(if *boolean { 1.0 } else { 0.0 }))
                } else {
                    Ok(None)
                }
            }
        },
        Value::Text(text) => match mode {
            NumberMode::Standard => {
                if direct {
                    coerce_to_number(value, locale).map(Some)
                } else {
                    Ok(None)
                }
            }
            NumberMode::IncludeA => Ok(Some(0.0)),
            NumberMode::CountOnly => {
                if direct {
                    Ok(parse_number_text(text, locale).ok())
                } else {
                    Ok(None)
                }
            }
        },
        Value::Empty | Value::Missing => Ok(None),
        Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => {
            if direct {
                Err(ExcelError::Value)
            } else {
                Ok(None)
            }
        }
    }
}

fn process_value<F>(
    value: &Value,
    direct: bool,
    mode: NumberMode,
    ignore_errors: bool,
    locale: &Locale,
    visit: &mut F,
) -> FunctionResult<()>
where
    F: FnMut(f64) -> FunctionResult<()>,
{
    match scalar_number(value, direct, mode, locale) {
        Ok(Some(number)) => visit(number),
        Ok(None) => Ok(()),
        Err(error) => {
            if ignore_errors {
                Ok(())
            } else {
                Err(error.into())
            }
        }
    }
}

/// Streams numeric values from `args[start..end]` using the given argument
/// interpretation `mode`. Errors are propagated unless `ignore_errors` is set.
pub(crate) fn for_each_number<F>(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    start: usize,
    end: usize,
    mode: NumberMode,
    ignore_errors: bool,
    mut visit: F,
) -> FunctionResult<()>
where
    F: FnMut(f64) -> FunctionResult<()>,
{
    let locale = ctx.locale().clone();
    let end = end.min(args.len());
    for index in start..end {
        if crate::helpers::is_missing_slot(args, index) {
            continue;
        }
        let raw = crate::helpers::arg_raw(ctx, args, index)?;
        match raw {
            Value::Reference(reference) => {
                let targets = ctx.populated_cells_in_reference(&reference);
                for (sheet_id, addr) in targets {
                    ctx.consume_fuel(1)?;
                    let cell = ctx.cell_value(&sheet_id, addr)?;
                    process_value(&cell, false, mode, ignore_errors, &locale, &mut visit)?;
                }
            }
            Value::Array(array) => {
                for cell in array.values() {
                    ctx.consume_fuel(1)?;
                    process_value(cell, false, mode, ignore_errors, &locale, &mut visit)?;
                }
            }
            Value::Error(error) => {
                if !ignore_errors {
                    return Err(error.into());
                }
            }
            Value::Lambda(_) => return Err(ExcelError::Value.into()),
            scalar => process_value(&scalar, true, mode, ignore_errors, &locale, &mut visit)?,
        }
    }
    Ok(())
}

/// Collects numeric values with [`for_each_number`].
pub(crate) fn collect_numbers(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    start: usize,
    end: usize,
    mode: NumberMode,
    ignore_errors: bool,
) -> FunctionResult<Vec<f64>> {
    let mut values = Vec::new();
    for_each_number(ctx, args, start, end, mode, ignore_errors, |number| {
        values.push(number);
        Ok(())
    })?;
    Ok(values)
}

/// Materializes an argument as an array, propagating top-level errors.
pub(crate) fn array_arg(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<Array> {
    let raw = crate::helpers::arg_raw(ctx, args, index)?;
    if let Value::Error(error) = raw {
        return Err(error.into());
    }
    crate::helpers::value_to_array(ctx, &raw)
}

/// Materializes the two array arguments at `left`/`right` and verifies equal
/// shape, returning `#N/A` for shape mismatches (paired statistical functions
/// document `#N/A` for mismatched arrays).
pub(crate) fn paired_arrays(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    left: usize,
    right: usize,
) -> FunctionResult<(Array, Array)> {
    let left_array = array_arg(ctx, args, left)?;
    let right_array = array_arg(ctx, args, right)?;
    if left_array.rows() != right_array.rows() || left_array.cols() != right_array.cols() {
        return Err(ExcelError::Na.into());
    }
    Ok((left_array, right_array))
}

/// Extracts paired numeric observations from two equal-shaped arrays.
///
/// Non-numeric pairs (text/logical/empty on either side) are skipped; error
/// values propagate. Returns all `(x, y)` pairs in row-major order.
pub(crate) fn paired_numbers(left: &Array, right: &Array) -> Result<Vec<(f64, f64)>, ExcelError> {
    if left.rows() != right.rows() || left.cols() != right.cols() {
        return Err(ExcelError::Na);
    }
    let mut pairs = Vec::new();
    for (left_value, right_value) in left.values().iter().zip(right.values()) {
        if let Value::Error(error) = left_value {
            return Err(*error);
        }
        if let Value::Error(error) = right_value {
            return Err(*error);
        }
        if let (Value::Number(x), Value::Number(y)) = (left_value, right_value) {
            if !x.is_finite() || !y.is_finite() {
                return Err(ExcelError::Num);
            }
            pairs.push((*x, *y));
        }
    }
    Ok(pairs)
}

/// Extracts numeric values from a single array (ignoring text/logical/blanks,
/// propagating errors).
pub(crate) fn array_numbers(array: &Array) -> Result<Vec<f64>, ExcelError> {
    let mut values = Vec::new();
    for value in array.values() {
        match value {
            Value::Error(error) => return Err(*error),
            Value::Number(number) => {
                if number.is_finite() {
                    values.push(*number);
                } else {
                    return Err(ExcelError::Num);
                }
            }
            _ => {}
        }
    }
    Ok(values)
}

/// Converts a finite result to a worksheet value, mapping non-finite results
/// to `#NUM!`.
pub(crate) fn finite_or_num(value: f64) -> FunctionResult<Value> {
    if value.is_finite() {
        Ok(Value::Number(value))
    } else {
        Err(ExcelError::Num.into())
    }
}

/// Evaluates a required numeric argument, rejecting omitted placeholders.
pub(crate) fn required_number(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<f64> {
    if crate::helpers::is_missing_slot(args, index) {
        return Err(ExcelError::Value.into());
    }
    crate::helpers::arg_number(ctx, args, index)
}

/// Evaluates a required boolean argument, rejecting omitted placeholders.
pub(crate) fn required_bool(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<bool> {
    if crate::helpers::is_missing_slot(args, index) {
        return Err(ExcelError::Value.into());
    }
    crate::helpers::arg_bool(ctx, args, index)
}

/// Evaluates a required numeric argument truncating to a non-negative `i64`.
pub(crate) fn required_integer(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<i64> {
    let number = required_number(ctx, args, index)?;
    crate::helpers::trunc_i64(number).ok_or_else(|| ExcelError::Num.into())
}
