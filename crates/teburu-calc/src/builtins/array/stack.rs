use super::{
    Array, CallArg, ExcelError, FunctionContext, FunctionResult, Value, array_arg,
    check_array_cells, is_missing_slot,
};

pub(super) fn fn_vstack(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let mut arrays = Vec::new();
    for index in 0..args.len() {
        if is_missing_slot(args, index) {
            continue;
        }
        arrays.push(array_arg(ctx, args, index)?);
    }
    if arrays.is_empty() {
        return Err(ExcelError::Calc.into());
    }
    let cols = arrays.iter().map(Array::cols).max().unwrap_or(0);
    let rows = arrays
        .iter()
        .try_fold(0usize, |total, array| total.checked_add(array.rows()))
        .ok_or(ExcelError::Value)?;
    check_array_cells(ctx, rows, cols)?;
    let mut values = Vec::with_capacity(rows.saturating_mul(cols));
    for array in &arrays {
        for row in 0..array.rows() {
            for col in 0..cols {
                ctx.consume_fuel(1)?;
                if let Some(value) = array.get(row, col) {
                    values.push(value.clone());
                } else {
                    values.push(Value::Error(ExcelError::Na));
                }
            }
        }
    }
    Ok(Value::Array(ctx.make_array(rows, cols, values)?))
}

pub(super) fn fn_hstack(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let mut arrays = Vec::new();
    for index in 0..args.len() {
        if is_missing_slot(args, index) {
            continue;
        }
        arrays.push(array_arg(ctx, args, index)?);
    }
    if arrays.is_empty() {
        return Err(ExcelError::Calc.into());
    }
    let rows = arrays.iter().map(Array::rows).max().unwrap_or(0);
    let cols = arrays
        .iter()
        .try_fold(0usize, |total, array| total.checked_add(array.cols()))
        .ok_or(ExcelError::Value)?;
    check_array_cells(ctx, rows, cols)?;
    let mut values = Vec::with_capacity(rows.saturating_mul(cols));
    for row in 0..rows {
        for array in &arrays {
            for col in 0..array.cols() {
                ctx.consume_fuel(1)?;
                if let Some(value) = array.get(row, col) {
                    values.push(value.clone());
                } else {
                    values.push(Value::Error(ExcelError::Na));
                }
            }
        }
    }
    Ok(Value::Array(ctx.make_array(rows, cols, values)?))
}

pub(super) fn fn_transpose(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let array = array_arg(ctx, args, 0)?;
    let rows = array.rows();
    let cols = array.cols();
    check_array_cells(ctx, cols, rows)?;
    let mut values = Vec::with_capacity(rows.saturating_mul(cols));
    for col in 0..cols {
        for row in 0..rows {
            ctx.consume_fuel(1)?;
            let Some(value) = array.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            values.push(value.clone());
        }
    }
    Ok(Value::Array(ctx.make_array(cols, rows, values)?))
}
