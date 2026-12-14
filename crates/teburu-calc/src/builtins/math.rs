//! Mathematical pilot functions.

use teburu_core::value::ExcelError;

use crate::coerce::coerce_to_number;
use crate::error::FunctionResult;
use crate::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use crate::value::{Array, Value};

use super::{
    arg_number, arg_number_or, arg_raw, arg_value, is_missing_slot, lift_unary, meta, number_value,
    reference_aggregation_metadata, reference_populated_values, register_native, trunc_i64,
    value_to_array, volatile_metadata,
};
use crate::criteria::criteria_arg;

pub(crate) fn register(registry: &mut FunctionRegistry) -> Result<(), RegistryError> {
    let cat = FunctionCategory::Math;
    register_native(
        registry,
        reference_aggregation_metadata("SUM", 1, cat),
        "SUM",
        fn_sum,
    )?;
    register_native(
        registry,
        reference_aggregation_metadata("PRODUCT", 1, cat),
        "PRODUCT",
        fn_product,
    )?;
    register_native(
        registry,
        meta("ABS", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ABS",
        fn_abs,
    )?;
    register_native(
        registry,
        meta("SIGN", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "SIGN",
        fn_sign,
    )?;
    register_native(
        registry,
        meta("INT", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "INT",
        fn_int,
    )?;
    register_native(
        registry,
        meta("TRUNC", 1, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "TRUNC",
        fn_trunc,
    )?;
    register_native(
        registry,
        meta("MOD", 2, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "MOD",
        fn_mod,
    )?;
    register_native(
        registry,
        meta("ROUND", 2, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ROUND",
        fn_round,
    )?;
    register_native(
        registry,
        meta("ROUNDUP", 2, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ROUNDUP",
        fn_roundup,
    )?;
    register_native(
        registry,
        meta("ROUNDDOWN", 2, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ROUNDDOWN",
        fn_rounddown,
    )?;
    register_native(
        registry,
        reference_aggregation_metadata("MIN", 1, cat),
        "MIN",
        fn_min,
    )?;
    register_native(
        registry,
        reference_aggregation_metadata("MAX", 1, cat),
        "MAX",
        fn_max,
    )?;
    register_native(
        registry,
        reference_aggregation_metadata("SUMPRODUCT", 1, cat),
        "SUMPRODUCT",
        fn_sumproduct,
    )?;
    register_native(
        registry,
        meta("SUMIF", 2, Some(3), cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "SUMIF",
        fn_sumif,
    )?;
    register_native(
        registry,
        meta("SUMIFS", 3, None, cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "SUMIFS",
        fn_sumifs,
    )?;
    register_native(
        registry,
        meta("ROW", 0, Some(1), cat).with_arg_mode(ArgMode::Reference),
        "ROW",
        fn_row,
    )?;
    register_native(
        registry,
        meta("ROWS", 1, Some(1), cat).with_arg_mode(ArgMode::Reference),
        "ROWS",
        fn_rows,
    )?;
    register_native(
        registry,
        meta("COLUMN", 0, Some(1), cat).with_arg_mode(ArgMode::Reference),
        "COLUMN",
        fn_column,
    )?;
    register_native(
        registry,
        meta("COLUMNS", 1, Some(1), cat).with_arg_mode(ArgMode::Reference),
        "COLUMNS",
        fn_columns,
    )?;
    register_native(registry, meta("PI", 0, Some(0), cat), "PI", fn_pi)?;
    register_native(
        registry,
        volatile_metadata("RAND", 0, Some(0), cat),
        "RAND",
        fn_rand,
    )?;
    register_native(
        registry,
        volatile_metadata("RANDBETWEEN", 2, Some(2), cat),
        "RANDBETWEEN",
        fn_randbetween,
    )?;
    Ok(())
}

fn collect_aggregate_numbers(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Vec<f64>> {
    let mut numbers = Vec::new();
    for index in 0..args.len() {
        if is_missing_slot(args, index) {
            continue;
        }
        let raw = arg_raw(ctx, args, index)?;
        match raw {
            Value::Reference(reference) => {
                let values = reference_populated_values(ctx, &reference)?;
                for cell in values {
                    match cell {
                        Value::Error(error) => return Err(error.into()),
                        Value::Number(number) => numbers.push(number),
                        Value::Text(_) | Value::Bool(_) | Value::Empty | Value::Missing => {}
                        Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => {}
                    }
                }
            }
            Value::Array(array) => {
                let locale = ctx.locale().clone();
                for cell in array.values() {
                    match cell {
                        Value::Error(error) => return Err((*error).into()),
                        Value::Number(number) => numbers.push(*number),
                        Value::Bool(boolean) => numbers.push(if *boolean { 1.0 } else { 0.0 }),
                        Value::Text(_) => {
                            let coerced = coerce_to_number(cell, &locale)?;
                            numbers.push(coerced);
                        }
                        Value::Empty | Value::Missing => {}
                        Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => {
                            return Err(ExcelError::Value.into());
                        }
                    }
                }
            }
            Value::Number(number) => numbers.push(number),
            Value::Bool(boolean) => numbers.push(if boolean { 1.0 } else { 0.0 }),
            Value::Text(_) => {
                let locale = ctx.locale().clone();
                let coerced = coerce_to_number(&raw, &locale)?;
                numbers.push(coerced);
            }
            Value::Empty | Value::Missing => {}
            Value::Error(error) => return Err(error.into()),
            Value::Lambda(_) => return Err(ExcelError::Value.into()),
        }
    }
    Ok(numbers)
}

fn fn_sum(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let numbers = collect_aggregate_numbers(ctx, args)?;
    let sum = numbers.into_iter().sum::<f64>();
    Ok(number_value(sum))
}

fn fn_product(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let numbers = collect_aggregate_numbers(ctx, args)?;
    if numbers.is_empty() {
        return Ok(Value::Number(0.0));
    }
    let product = numbers.into_iter().product::<f64>();
    Ok(number_value(product))
}

fn fn_abs(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, ctx.locale()) {
            Ok(number) => number_value(number.abs()),
            Err(error) => Value::Error(error),
        },
    })
}

fn fn_sign(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, ctx.locale()) {
            Ok(number) => {
                let sign = if number > 0.0 {
                    1.0
                } else if number < 0.0 {
                    -1.0
                } else {
                    0.0
                };
                Value::Number(sign)
            }
            Err(error) => Value::Error(error),
        },
    })
}

fn fn_int(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, ctx.locale()) {
            Ok(number) => number_value(number.floor()),
            Err(error) => Value::Error(error),
        },
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RoundMode {
    Nearest,
    Up,
    Down,
}

fn round_scaled(scaled: f64, mode: RoundMode) -> f64 {
    if !scaled.is_finite() {
        return scaled;
    }
    match mode {
        RoundMode::Nearest => {
            if scaled >= 0.0 {
                (scaled + 0.5).floor()
            } else {
                -((-scaled + 0.5).floor())
            }
        }
        RoundMode::Up => {
            if scaled >= 0.0 {
                scaled.ceil()
            } else {
                -((-scaled).ceil())
            }
        }
        RoundMode::Down => scaled.trunc(),
    }
}

fn round_decimal(value: f64, digits: f64, mode: RoundMode) -> Result<f64, ExcelError> {
    if !value.is_finite() || !digits.is_finite() {
        return Err(ExcelError::Num);
    }
    let digits = if digits >= 308.0 {
        308
    } else if digits <= -308.0 {
        -308
    } else {
        digits.trunc() as i32
    };
    let factor = 10f64.powi(digits.abs());
    if factor == 0.0 || !factor.is_finite() {
        // Clamped to +/-308, so factor is finite on IEEE-754 targets; guard
        // defensively anyway.
        return Ok(if digits >= 0 { value } else { 0.0 });
    }
    if digits >= 0 {
        let scaled = value * factor;
        if !scaled.is_finite() {
            return Ok(value);
        }
        let rounded = round_scaled(scaled, mode) / factor;
        if rounded.is_finite() {
            Ok(rounded)
        } else {
            Err(ExcelError::Num)
        }
    } else {
        let scaled = value / factor;
        let rounded = round_scaled(scaled, mode) * factor;
        if rounded.is_finite() {
            Ok(rounded)
        } else {
            Err(ExcelError::Num)
        }
    }
}

fn truncate_digits(value: f64, digits: f64) -> Value {
    match round_decimal(value, digits, RoundMode::Down) {
        Ok(number) => number_value(number),
        Err(error) => Value::Error(error),
    }
}

fn fn_trunc(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let digits = arg_number_or(ctx, args, 1, 0.0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => truncate_digits(number, digits),
            Err(error) => Value::Error(error),
        },
    })
}

fn fn_mod(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let divisor = arg_number(ctx, args, 1)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => {
                if divisor == 0.0 {
                    return Value::Error(ExcelError::Div0);
                }
                let quotient = (number / divisor).floor();
                let result = number - divisor * quotient;
                if !result.is_finite() {
                    Value::Error(ExcelError::Num)
                } else if result == 0.0 {
                    Value::Number(0.0)
                } else {
                    Value::Number(result)
                }
            }
            Err(error) => Value::Error(error),
        },
    })
}

fn round_function(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    mode: RoundMode,
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let digits = arg_number(ctx, args, 1)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => match round_decimal(number, digits, mode) {
                Ok(rounded) => number_value(rounded),
                Err(error) => Value::Error(error),
            },
            Err(error) => Value::Error(error),
        },
    })
}

fn fn_round(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    round_function(ctx, args, RoundMode::Nearest)
}

fn fn_roundup(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    round_function(ctx, args, RoundMode::Up)
}

fn fn_rounddown(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    round_function(ctx, args, RoundMode::Down)
}

fn fn_min(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let numbers = collect_aggregate_numbers(ctx, args)?;
    let mut iter = numbers.into_iter();
    let Some(first) = iter.next() else {
        return Ok(Value::Number(0.0));
    };
    let minimum = iter.fold(first, f64::min);
    Ok(number_value(minimum))
}

fn fn_max(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let numbers = collect_aggregate_numbers(ctx, args)?;
    let mut iter = numbers.into_iter();
    let Some(first) = iter.next() else {
        return Ok(Value::Number(0.0));
    };
    let maximum = iter.fold(first, f64::max);
    Ok(number_value(maximum))
}

fn fn_sumproduct(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let mut arrays: Vec<Array> = Vec::with_capacity(args.len());
    for index in 0..args.len() {
        let raw = arg_raw(ctx, args, index)?;
        if let Value::Error(error) = raw {
            return Err(error.into());
        }
        let array = value_to_array(ctx, &raw)?;
        arrays.push(array);
    }
    let Some(first) = arrays.first() else {
        return Ok(Value::Number(0.0));
    };
    let rows = first.rows();
    let cols = first.cols();
    for array in &arrays {
        if array.rows() != rows || array.cols() != cols {
            return Err(ExcelError::Value.into());
        }
    }
    let mut total = 0.0;
    for row in 0..rows {
        for col in 0..cols {
            ctx.consume_fuel(1)?;
            let mut product = 1.0;
            for array in &arrays {
                let Some(cell) = array.get(row, col) else {
                    return Err(ExcelError::Value.into());
                };
                match cell {
                    Value::Error(error) => return Err((*error).into()),
                    Value::Number(number) => product *= number,
                    Value::Bool(_) | Value::Text(_) | Value::Empty | Value::Missing => {
                        product = 0.0;
                    }
                    Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => {
                        product = 0.0;
                    }
                }
            }
            total += product;
        }
    }
    Ok(number_value(total))
}

fn fn_sumif(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let criteria_raw = arg_raw(ctx, args, 0)?;
    if let Value::Error(error) = criteria_raw {
        return Err(error.into());
    }
    let criteria_array = value_to_array(ctx, &criteria_raw)?;
    let criteria = criteria_arg(ctx, args, 1)?;
    let sum_array = if is_missing_slot(args, 2) {
        criteria_array.clone()
    } else {
        let sum_raw = arg_raw(ctx, args, 2)?;
        if let Value::Error(error) = sum_raw {
            return Err(error.into());
        }
        value_to_array(ctx, &sum_raw)?
    };
    if criteria_array.rows() != sum_array.rows() || criteria_array.cols() != sum_array.cols() {
        return Err(ExcelError::Value.into());
    }
    let locale = ctx.locale().clone();
    let mut total = 0.0;
    for row in 0..criteria_array.rows() {
        for col in 0..criteria_array.cols() {
            ctx.consume_fuel(1)?;
            let Some(criteria_cell) = criteria_array.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            if !criteria.matches(criteria_cell, &locale) {
                continue;
            }
            let Some(sum_cell) = sum_array.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            match sum_cell {
                Value::Error(error) => return Err((*error).into()),
                Value::Number(number) => total += number,
                Value::Bool(_) | Value::Text(_) | Value::Empty | Value::Missing => {}
                Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => {}
            }
        }
    }
    Ok(number_value(total))
}

fn fn_sumifs(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    if args.len() < 3 || args.len().is_multiple_of(2) {
        return Err(ExcelError::Value.into());
    }
    let sum_raw = arg_raw(ctx, args, 0)?;
    if let Value::Error(error) = sum_raw {
        return Err(error.into());
    }
    let sum_array = value_to_array(ctx, &sum_raw)?;
    let rows = sum_array.rows();
    let cols = sum_array.cols();
    let mut pairs: Vec<(Array, crate::criteria::Criteria)> = Vec::new();
    let mut index = 1usize;
    while index + 1 < args.len() {
        let range_raw = arg_raw(ctx, args, index)?;
        if let Value::Error(error) = range_raw {
            return Err(error.into());
        }
        let range_array = value_to_array(ctx, &range_raw)?;
        if range_array.rows() != rows || range_array.cols() != cols {
            return Err(ExcelError::Value.into());
        }
        let criteria = criteria_arg(ctx, args, index + 1)?;
        pairs.push((range_array, criteria));
        index += 2;
    }
    let locale = ctx.locale().clone();
    let mut total = 0.0;
    for row in 0..rows {
        for col in 0..cols {
            ctx.consume_fuel(1)?;
            let mut matched = true;
            for (range, criteria) in &pairs {
                let Some(cell) = range.get(row, col) else {
                    return Err(ExcelError::Value.into());
                };
                if !criteria.matches(cell, &locale) {
                    matched = false;
                    break;
                }
            }
            if !matched {
                continue;
            }
            let Some(sum_cell) = sum_array.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            match sum_cell {
                Value::Error(error) => return Err((*error).into()),
                Value::Number(number) => total += number,
                _ => {}
            }
        }
    }
    Ok(number_value(total))
}

fn row_or_column(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    use_row: bool,
) -> FunctionResult<Value> {
    let argument = if args.is_empty() || is_missing_slot(args, 0) {
        Value::Missing
    } else {
        arg_raw(ctx, args, 0)?
    };
    match argument {
        Value::Missing => {
            let Some(addr) = ctx.current_address() else {
                return Err(ExcelError::Value.into());
            };
            let coordinate = if use_row { addr.row() } else { addr.col() };
            Ok(Value::Number(f64::from(coordinate)))
        }
        Value::Error(error) => Err(error.into()),
        Value::Reference(reference) => {
            let Some(area) = reference.first_area() else {
                return Err(ExcelError::Ref.into());
            };
            let addr = area.top_left();
            let coordinate = if use_row { addr.row() } else { addr.col() };
            Ok(Value::Number(f64::from(coordinate)))
        }
        _ => Err(ExcelError::Value.into()),
    }
}

fn fn_row(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    row_or_column(ctx, args, true)
}

fn fn_column(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    row_or_column(ctx, args, false)
}

fn rows_or_columns(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    use_rows: bool,
) -> FunctionResult<Value> {
    let raw = arg_raw(ctx, args, 0)?;
    match raw {
        Value::Reference(reference) => {
            let Some(area) = reference.single_area() else {
                return Err(ExcelError::Value.into());
            };
            let count = if use_rows {
                area.bounds.row_count()
            } else {
                area.bounds.col_count()
            };
            Ok(Value::Number(f64::from(count)))
        }
        Value::Array(array) => {
            let count = if use_rows { array.rows() } else { array.cols() };
            Ok(Value::Number(count as f64))
        }
        Value::Error(error) => Err(error.into()),
        Value::Missing => Ok(Value::Number(1.0)),
        other => {
            let locale = ctx.locale().clone();
            if let Value::Error(error) = &other {
                return Err((*error).into());
            }
            let _ = coerce_to_number(&other, &locale);
            Ok(Value::Number(1.0))
        }
    }
}

fn fn_rows(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    rows_or_columns(ctx, args, true)
}

fn fn_columns(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    rows_or_columns(ctx, args, false)
}

fn fn_pi(_ctx: &mut dyn FunctionContext, _args: &[CallArg<'_>]) -> FunctionResult<Value> {
    Ok(Value::Number(std::f64::consts::PI))
}

fn unit_random(ctx: &mut dyn FunctionContext) -> f64 {
    let value = ctx.environment_mut().next_random();
    if !value.is_finite() || value < 0.0 {
        0.0
    } else if value >= 1.0 {
        // Keep the result strictly inside [0, 1) for custom environments that
        // return the closed upper bound.
        value.min(1.0 - f64::EPSILON / 2.0)
    } else {
        value
    }
}

fn fn_rand(ctx: &mut dyn FunctionContext, _args: &[CallArg<'_>]) -> FunctionResult<Value> {
    Ok(Value::Number(unit_random(ctx)))
}

fn fn_randbetween(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let bottom_number = arg_number(ctx, args, 0)?;
    let top_number = arg_number(ctx, args, 1)?;
    let Some(bottom) = trunc_i64(bottom_number) else {
        return Err(ExcelError::Num.into());
    };
    let Some(top) = trunc_i64(top_number) else {
        return Err(ExcelError::Num.into());
    };
    if bottom > top {
        return Err(ExcelError::Num.into());
    }
    let span = i128::from(top) - i128::from(bottom) + 1;
    let random = unit_random(ctx);
    let span_f64 = span as f64;
    let offset = (random * span_f64).floor();
    let offset = if offset.is_finite() && offset >= 0.0 {
        let max_offset = (span - 1) as f64;
        offset.min(max_offset) as i128
    } else {
        0
    };
    let value = i128::from(bottom) + offset;
    let value = i64::try_from(value).map_err(|_| ExcelError::Num)?;
    Ok(Value::Number(value as f64))
}
