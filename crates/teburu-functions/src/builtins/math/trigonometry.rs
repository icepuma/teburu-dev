use super::{
    CallArg, ExcelError, FunctionContext, FunctionResult, Value, arg_number, arg_number_or,
    arg_value, coerce_to_number, lift_unary_with_fuel, number_value,
};

pub(super) fn unary_number(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    function: impl Fn(f64) -> Result<f64, ExcelError>,
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary_with_fuel(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => match function(number) {
                Ok(result) => number_value(result),
                Err(error) => Value::Error(error),
            },
            Err(error) => Value::Error(error),
        },
    })
}

pub(super) fn binary_number(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    function: impl Fn(f64, f64) -> Result<f64, ExcelError>,
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let other = arg_number(ctx, args, 1)?;
    let locale = ctx.locale().clone();
    lift_unary_with_fuel(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other_value => match coerce_to_number(other_value, &locale) {
            Ok(number) => match function(number, other) {
                Ok(result) => number_value(result),
                Err(error) => Value::Error(error),
            },
            Err(error) => Value::Error(error),
        },
    })
}

fn sqrt_value(number: f64) -> Result<f64, ExcelError> {
    if number < 0.0 {
        Err(ExcelError::Num)
    } else {
        Ok(number.sqrt())
    }
}

pub(super) fn fn_sqrt(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    unary_number(ctx, args, sqrt_value)
}

pub(super) fn fn_sqrtpi(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        if number < 0.0 {
            Err(ExcelError::Num)
        } else {
            Ok((number * std::f64::consts::PI).sqrt())
        }
    })
}

fn power_value(number: f64, exponent: f64) -> Result<f64, ExcelError> {
    if number == 0.0 {
        if exponent < 0.0 {
            return Err(ExcelError::Div0);
        }
        if exponent == 0.0 {
            return Err(ExcelError::Num);
        }
    }
    if number < 0.0 && exponent.fract() != 0.0 {
        return Err(ExcelError::Num);
    }
    let result = number.powf(exponent);
    if result.is_finite() {
        Ok(result)
    } else {
        Err(ExcelError::Num)
    }
}

pub(super) fn fn_power(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    binary_number(ctx, args, power_value)
}

pub(super) fn fn_exp(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        let result = number.exp();
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

pub(super) fn fn_ln(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        if number <= 0.0 {
            Err(ExcelError::Num)
        } else {
            Ok(number.ln())
        }
    })
}

pub(super) fn fn_log10(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        if number <= 0.0 {
            Err(ExcelError::Num)
        } else {
            Ok(number.log10())
        }
    })
}

pub(super) fn fn_log(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let base = arg_number_or(ctx, args, 1, 10.0)?;
    if !base.is_finite() || base <= 0.0 {
        return Err(ExcelError::Num.into());
    }
    if base == 1.0 {
        return Err(ExcelError::Div0.into());
    }
    let locale = ctx.locale().clone();
    lift_unary_with_fuel(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) if number > 0.0 => number_value(number.log(base)),
            Ok(_) => Value::Error(ExcelError::Num),
            Err(error) => Value::Error(error),
        },
    })
}

pub(super) fn fn_sin(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| Ok(number.sin()))
}

pub(super) fn fn_cos(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| Ok(number.cos()))
}

pub(super) fn fn_tan(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        let result = number.tan();
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

pub(super) fn fn_asin(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        if (-1.0..=1.0).contains(&number) {
            Ok(number.asin())
        } else {
            Err(ExcelError::Num)
        }
    })
}

pub(super) fn fn_acos(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        if (-1.0..=1.0).contains(&number) {
            Ok(number.acos())
        } else {
            Err(ExcelError::Num)
        }
    })
}

pub(super) fn fn_atan(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| Ok(number.atan()))
}

pub(super) fn fn_atan2(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    binary_number(ctx, args, |x, y| {
        if x == 0.0 && y == 0.0 {
            Err(ExcelError::Div0)
        } else {
            Ok(y.atan2(x))
        }
    })
}

pub(super) fn fn_sinh(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        let result = number.sinh();
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

pub(super) fn fn_cosh(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        let result = number.cosh();
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

pub(super) fn fn_tanh(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| Ok(number.tanh()))
}

pub(super) fn fn_asinh(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| Ok(number.asinh()))
}

pub(super) fn fn_acosh(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        if number < 1.0 {
            Err(ExcelError::Num)
        } else {
            Ok(number.acosh())
        }
    })
}

pub(super) fn fn_atanh(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        if number.abs() >= 1.0 {
            Err(ExcelError::Num)
        } else {
            Ok(number.atanh())
        }
    })
}

fn unary_math_lifted(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    func: fn(f64) -> Result<f64, ExcelError>,
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary_with_fuel(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => match func(number) {
                Ok(result) => number_value(result),
                Err(error) => Value::Error(error),
            },
            Err(error) => Value::Error(error),
        },
    })
}

pub(super) fn fn_acot(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    unary_math_lifted(ctx, args, |number| Ok(1.0f64.atan2(number)))
}

pub(super) fn fn_acoth(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    unary_math_lifted(ctx, args, |number| {
        if number.abs() <= 1.0 {
            return Err(ExcelError::Num);
        }
        let result = 0.5 * ((number + 1.0) / (number - 1.0)).ln();
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

pub(super) fn fn_cot(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_math_lifted(ctx, args, |number| {
        let sine = number.sin();
        if sine == 0.0 {
            return Err(ExcelError::Div0);
        }
        let result = number.cos() / sine;
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

pub(super) fn fn_coth(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    unary_math_lifted(ctx, args, |number| {
        if number == 0.0 {
            return Err(ExcelError::Div0);
        }
        let tanh = number.tanh();
        if tanh == 0.0 {
            return Err(ExcelError::Num);
        }
        let result = 1.0 / tanh;
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

pub(super) fn fn_csc(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_math_lifted(ctx, args, |number| {
        let sine = number.sin();
        if sine == 0.0 {
            return Err(ExcelError::Div0);
        }
        let result = 1.0 / sine;
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

pub(super) fn fn_csch(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    unary_math_lifted(ctx, args, |number| {
        if number == 0.0 {
            return Err(ExcelError::Div0);
        }
        let sinh = number.sinh();
        if sinh.is_infinite() {
            return Ok(0.0);
        }
        if sinh == 0.0 {
            return Err(ExcelError::Num);
        }
        let result = 1.0 / sinh;
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

pub(super) fn fn_sec(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_math_lifted(ctx, args, |number| {
        let cosine = number.cos();
        if cosine == 0.0 {
            return Err(ExcelError::Div0);
        }
        let result = 1.0 / cosine;
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

pub(super) fn fn_sech(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    unary_math_lifted(ctx, args, |number| {
        let cosh = number.cosh();
        if cosh.is_infinite() {
            return Ok(0.0);
        }
        let result = 1.0 / cosh;
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

pub(super) fn fn_degrees(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| Ok(number.to_degrees()))
}

pub(super) fn fn_radians(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| Ok(number.to_radians()))
}
