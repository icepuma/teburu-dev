use super::{
    CallArg, ExcelError, FunctionContext, FunctionResult, Locale, Value, arg_value,
    coerce_to_number, excel_from, finite_value, trunc_i64,
};

const MAX_BIT_VALUE: u64 = (1u64 << 48) - 1;

fn bit_operand(raw: &Value, locale: &Locale) -> Result<u64, ExcelError> {
    let number = match raw {
        Value::Error(error) => return Err(*error),
        Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => return Err(ExcelError::Value),
        other => coerce_to_number(other, locale)?,
    };
    if !number.is_finite() {
        return Err(ExcelError::Num);
    }
    let truncated = number.trunc();
    if truncated < 0.0 || truncated > MAX_BIT_VALUE as f64 {
        return Err(ExcelError::Num);
    }
    Ok(truncated as u64)
}

fn bit_binary(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    op: fn(u64, u64) -> u64,
) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let locale = ctx.locale().clone();
        let left_raw = arg_value(ctx, args, 0).map_err(|error| match error {
            teburu_calc::error::FunctionError::Excel(error) => error,
            teburu_calc::error::FunctionError::Eval(_) => ExcelError::Num,
        })?;
        let right_raw = arg_value(ctx, args, 1).map_err(|error| match error {
            teburu_calc::error::FunctionError::Excel(error) => error,
            teburu_calc::error::FunctionError::Eval(_) => ExcelError::Num,
        })?;
        let left = bit_operand(&left_raw, &locale)?;
        let right = bit_operand(&right_raw, &locale)?;
        finite_value(op(left, right) as f64)
    })();
    excel_from(result)
}

pub(super) fn fn_bitand(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    bit_binary(ctx, args, |left, right| left & right)
}

pub(super) fn fn_bitor(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    bit_binary(ctx, args, |left, right| left | right)
}

pub(super) fn fn_bitxor(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    bit_binary(ctx, args, |left, right| left ^ right)
}

fn bit_shift(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    left_shift: bool,
) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let locale = ctx.locale().clone();
        let value_raw = arg_value(ctx, args, 0).map_err(|error| match error {
            teburu_calc::error::FunctionError::Excel(error) => error,
            teburu_calc::error::FunctionError::Eval(_) => ExcelError::Num,
        })?;
        let shift_raw = arg_value(ctx, args, 1).map_err(|error| match error {
            teburu_calc::error::FunctionError::Excel(error) => error,
            teburu_calc::error::FunctionError::Eval(_) => ExcelError::Num,
        })?;
        let value = bit_operand(&value_raw, &locale)?;
        let shift_number = match &shift_raw {
            Value::Error(error) => return Err(*error),
            Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => {
                return Err(ExcelError::Value);
            }
            other => coerce_to_number(other, &locale)?,
        };
        if !shift_number.is_finite() {
            return Err(ExcelError::Num);
        }
        let Some(shift) = trunc_i64(shift_number) else {
            return Err(ExcelError::Num);
        };
        if !(-53..=53).contains(&shift) {
            return Err(ExcelError::Num);
        }
        let effective = if left_shift { shift } else { -shift };
        let result = if effective >= 0 {
            if effective > 63 {
                return Err(ExcelError::Num);
            }
            let shifted = (u128::from(value)) << (effective as u32);
            if shifted > u128::from(MAX_BIT_VALUE) {
                return Err(ExcelError::Num);
            }
            u64::try_from(shifted).map_err(|_| ExcelError::Num)?
        } else {
            let right = (-effective) as u32;
            if right > 63 { 0 } else { value >> right }
        };
        finite_value(result as f64)
    })();
    excel_from(result)
}

pub(super) fn fn_bitlshift(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    bit_shift(ctx, args, true)
}

pub(super) fn fn_bitrshift(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    bit_shift(ctx, args, false)
}
