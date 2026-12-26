use super::{
    CallArg, ExcelError, FunctionContext, FunctionResult, RoundMode, Value, arg_number,
    arg_number_or, arg_value, binary_number, coerce_to_number, lift_unary_with_fuel, number_value,
    round_decimal, unary_number,
};

fn round_function(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    mode: RoundMode,
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let digits = arg_number(ctx, args, 1)?;
    let locale = ctx.locale().clone();
    lift_unary_with_fuel(ctx, value, |value| match value {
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

pub(super) fn fn_round(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    round_function(ctx, args, RoundMode::Nearest)
}

pub(super) fn fn_roundup(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    round_function(ctx, args, RoundMode::Up)
}

pub(super) fn fn_rounddown(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    round_function(ctx, args, RoundMode::Down)
}

pub(super) fn fn_even(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        if !number.is_finite() {
            return Err(ExcelError::Num);
        }
        let magnitude = number.abs().ceil();
        let rounded = if magnitude % 2.0 == 0.0 {
            magnitude
        } else {
            magnitude + 1.0
        };
        Ok(if number < 0.0 { -rounded } else { rounded })
    })
}

pub(super) fn fn_odd(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        if !number.is_finite() {
            return Err(ExcelError::Num);
        }
        let magnitude = number.abs().ceil().max(1.0);
        let rounded = if magnitude % 2.0 == 1.0 {
            magnitude
        } else {
            magnitude + 1.0
        };
        Ok(if number < 0.0 { -rounded } else { rounded })
    })
}

/// Snaps a quotient that is within a small tolerance of an integer.
fn snap_integer(value: f64) -> f64 {
    let rounded = value.round();
    if (value - rounded).abs() <= 1e-10 * value.abs().max(1.0) {
        rounded
    } else {
        value
    }
}

fn ceiling_compat(number: f64, significance: f64) -> Result<f64, ExcelError> {
    if significance == 0.0 {
        return Ok(0.0);
    }
    if number == 0.0 {
        return Ok(0.0);
    }
    if (number > 0.0 && significance < 0.0) || (number < 0.0 && significance > 0.0) {
        return Err(ExcelError::Num);
    }
    let quotient = snap_integer(number / significance);
    Ok(quotient.ceil() * significance)
}

fn floor_compat(number: f64, significance: f64) -> Result<f64, ExcelError> {
    if significance == 0.0 {
        return Ok(0.0);
    }
    if number == 0.0 {
        return Ok(0.0);
    }
    if (number > 0.0 && significance < 0.0) || (number < 0.0 && significance > 0.0) {
        return Err(ExcelError::Num);
    }
    let quotient = snap_integer(number / significance);
    Ok(quotient.floor() * significance)
}

pub(super) fn fn_ceiling(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    binary_number(ctx, args, ceiling_compat)
}

pub(super) fn fn_floor(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    binary_number(ctx, args, floor_compat)
}

fn math_rounding(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    ceiling: bool,
    mode_arg: usize,
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let significance = arg_number_or(ctx, args, 1, 1.0)?;
    let mode = arg_number_or(ctx, args, mode_arg, 0.0)?;
    if !significance.is_finite() || !mode.is_finite() {
        return Err(ExcelError::Num.into());
    }
    let significance = significance.abs();
    if significance == 0.0 {
        return Ok(Value::Number(0.0));
    }
    let locale = ctx.locale().clone();
    lift_unary_with_fuel(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => {
                if number == 0.0 {
                    return Value::Number(0.0);
                }
                let magnitude = number.abs();
                let quotient = snap_integer(magnitude / significance);
                let toward_zero = quotient.floor();
                let away_from_zero = quotient.ceil();
                let rounded = if number > 0.0 {
                    if ceiling { away_from_zero } else { toward_zero }
                } else if mode.trunc() == 0.0 {
                    // CEILING.MATH rounds negatives away from zero by default;
                    // FLOOR.MATH rounds them toward zero by default.
                    if ceiling { away_from_zero } else { toward_zero }
                } else if ceiling {
                    toward_zero
                } else {
                    away_from_zero
                };
                number_value(if number < 0.0 {
                    -(rounded * significance)
                } else {
                    rounded * significance
                })
            }
            Err(error) => Value::Error(error),
        },
    })
}

pub(super) fn fn_ceiling_math(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    math_rounding(ctx, args, true, 2)
}

pub(super) fn fn_floor_math(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    math_rounding(ctx, args, false, 2)
}

fn precise_rounding(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    ceiling: bool,
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let significance = arg_number_or(ctx, args, 1, 1.0)?;
    if !significance.is_finite() {
        return Err(ExcelError::Num.into());
    }
    let significance = significance.abs();
    if significance == 0.0 {
        return Ok(Value::Number(0.0));
    }
    let locale = ctx.locale().clone();
    lift_unary_with_fuel(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => {
                let quotient = snap_integer(number / significance);
                let rounded = if ceiling {
                    quotient.ceil()
                } else {
                    quotient.floor()
                };
                number_value(rounded * significance)
            }
            Err(error) => Value::Error(error),
        },
    })
}

pub(super) fn fn_ceiling_precise(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    precise_rounding(ctx, args, true)
}

pub(super) fn fn_floor_precise(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    precise_rounding(ctx, args, false)
}

pub(super) fn fn_mround(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    binary_number(ctx, args, |number, multiple| {
        if multiple == 0.0 {
            return Ok(0.0);
        }
        if (number > 0.0 && multiple < 0.0) || (number < 0.0 && multiple > 0.0) {
            return Err(ExcelError::Num);
        }
        let quotient = snap_integer(number / multiple);
        let rounded = (quotient + quotient.signum() * 0.5).trunc();
        let result = rounded * multiple;
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

pub(super) fn fn_quotient(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    binary_number(ctx, args, |numerator, denominator| {
        if denominator == 0.0 {
            return Err(ExcelError::Div0);
        }
        let result = (numerator / denominator).trunc();
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}
