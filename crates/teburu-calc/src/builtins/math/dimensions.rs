use super::{
    CallArg, ExcelError, FunctionContext, FunctionResult, Value, arg_number, arg_raw,
    coerce_to_number, is_missing_slot, trunc_i64,
};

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

pub(super) fn fn_row(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    row_or_column(ctx, args, true)
}

pub(super) fn fn_column(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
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

pub(super) fn fn_rows(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    rows_or_columns(ctx, args, true)
}

pub(super) fn fn_columns(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    rows_or_columns(ctx, args, false)
}

pub(super) fn fn_pi(
    _ctx: &mut dyn FunctionContext,
    _args: &[CallArg<'_>],
) -> FunctionResult<Value> {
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

pub(super) fn fn_rand(
    ctx: &mut dyn FunctionContext,
    _args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    Ok(Value::Number(unit_random(ctx)))
}

pub(super) fn fn_randbetween(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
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
