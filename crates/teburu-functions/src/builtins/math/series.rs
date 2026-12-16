use super::{
    Array, CallArg, ExcelError, FunctionContext, FunctionResult, Value, arg_number, arg_raw,
    collect_aggregate_numbers, combinations, ctx_free_finite, number_value, trunc_i64,
    value_to_array,
};

pub(super) fn fn_multinomial(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let numbers = collect_aggregate_numbers(ctx, args)?;
    let mut values = Vec::with_capacity(numbers.len());
    let mut total = 0i64;
    for number in numbers {
        let Some(value) = trunc_i64(number) else {
            return Err(ExcelError::Num.into());
        };
        if value < 0 {
            return Err(ExcelError::Num.into());
        }
        total = total.checked_add(value).ok_or(ExcelError::Num)?;
        values.push(value);
    }
    let mut result = 1.0f64;
    let mut running = 0i64;
    for value in values {
        running += value;
        result *= combinations(running as f64, value as f64)?;
        ctx_free_finite(result)?;
    }
    Ok(number_value(result))
}

pub(super) fn fn_seriessum(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let x = arg_number(ctx, args, 0)?;
    let n = arg_number(ctx, args, 1)?;
    let m = arg_number(ctx, args, 2)?;
    let raw = arg_raw(ctx, args, 3)?;
    if let Value::Error(error) = raw {
        return Err(error.into());
    }
    let coefficients = value_to_array(ctx, &raw)?;
    let mut total = 0.0f64;
    for (index, coefficient) in coefficients.values().iter().enumerate() {
        ctx.consume_fuel(1)?;
        let coefficient = match coefficient {
            Value::Number(number) => *number,
            Value::Empty | Value::Missing => 0.0,
            Value::Error(error) => return Err((*error).into()),
            Value::Bool(_)
            | Value::Text(_)
            | Value::Array(_)
            | Value::Reference(_)
            | Value::Lambda(_) => {
                return Err(ExcelError::Value.into());
            }
        };
        let exponent = n + m * index as f64;
        let power = x.powf(exponent);
        if !power.is_finite() {
            return Err(ExcelError::Num.into());
        }
        total += coefficient * power;
    }
    Ok(number_value(total))
}

fn pair_arrays(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<(Array, Array)> {
    let first_raw = arg_raw(ctx, args, 0)?;
    let second_raw = arg_raw(ctx, args, 1)?;
    if let Value::Error(error) = first_raw {
        return Err(error.into());
    }
    if let Value::Error(error) = second_raw {
        return Err(error.into());
    }
    let first = value_to_array(ctx, &first_raw)?;
    let second = value_to_array(ctx, &second_raw)?;
    if first.rows() != second.rows() || first.cols() != second.cols() {
        return Err(ExcelError::Na.into());
    }
    Ok((first, second))
}

fn sum_pairwise(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    formula: impl Fn(f64, f64) -> f64,
) -> FunctionResult<Value> {
    let (first, second) = pair_arrays(ctx, args)?;
    let mut total = 0.0f64;
    for row in 0..first.rows() {
        for col in 0..first.cols() {
            ctx.consume_fuel(1)?;
            let Some(left) = first.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            let Some(right) = second.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            if let Value::Error(error) = left {
                return Err((*error).into());
            }
            if let Value::Error(error) = right {
                return Err((*error).into());
            }
            let (Value::Number(left), Value::Number(right)) = (left, right) else {
                continue;
            };
            total += formula(*left, *right);
        }
    }
    Ok(number_value(total))
}

pub(super) fn fn_sumx2my2(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    sum_pairwise(ctx, args, |left, right| left * left - right * right)
}

pub(super) fn fn_sumx2py2(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    sum_pairwise(ctx, args, |left, right| left * left + right * right)
}

pub(super) fn fn_sumxmy2(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    sum_pairwise(ctx, args, |left, right| (left - right) * (left - right))
}
