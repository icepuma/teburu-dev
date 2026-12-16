use super::{
    CallArg, EvalError, ExcelError, FunctionContext, FunctionError, FunctionResult, Value,
    arg_bool_or, arg_number, arg_number_or, arg_value, array_arg, is_missing_slot, number_value,
    trunc_i64, value_to_array,
};

fn positive_dimension(number: f64) -> Option<usize> {
    let value = trunc_i64(number)?;
    if value < 1 {
        return None;
    }
    usize::try_from(value).ok()
}

pub(super) fn fn_sequence(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let rows_number = arg_number_or(ctx, args, 0, 1.0)?;
    let cols_number = arg_number_or(ctx, args, 1, 1.0)?;
    let start = arg_number_or(ctx, args, 2, 1.0)?;
    let step = arg_number_or(ctx, args, 3, 1.0)?;
    if !start.is_finite() || !step.is_finite() {
        return Err(ExcelError::Num.into());
    }
    let Some(rows) = positive_dimension(rows_number) else {
        return Err(ExcelError::Value.into());
    };
    let Some(cols) = positive_dimension(cols_number) else {
        return Err(ExcelError::Value.into());
    };
    let cells = (rows as u64).saturating_mul(cols as u64);
    let limit = ctx.max_array_cells();
    if cells > limit {
        return Err(FunctionError::Eval(EvalError::ArrayLimitExceeded {
            cells,
            limit,
        }));
    }
    let mut values = Vec::with_capacity(rows.saturating_mul(cols));
    for index in 0..cells {
        ctx.consume_fuel(1)?;
        let value = start + step * index as f64;
        if !value.is_finite() {
            return Err(ExcelError::Num.into());
        }
        values.push(Value::Number(value));
    }
    Ok(Value::Array(ctx.make_array(rows, cols, values)?))
}

fn unit_random(ctx: &mut dyn FunctionContext) -> f64 {
    let value = ctx.environment_mut().next_random();
    if !value.is_finite() || value < 0.0 {
        0.0
    } else if value >= 1.0 {
        value.min(1.0 - f64::EPSILON / 2.0)
    } else {
        value
    }
}

pub(super) fn fn_randarray(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let rows_number = arg_number_or(ctx, args, 0, 1.0)?;
    let cols_number = arg_number_or(ctx, args, 1, 1.0)?;
    let min = arg_number_or(ctx, args, 2, 0.0)?;
    let max = arg_number_or(ctx, args, 3, 1.0)?;
    let whole = arg_bool_or(ctx, args, 4, false)?;
    if !min.is_finite() || !max.is_finite() || min > max {
        return Err(ExcelError::Value.into());
    }
    let Some(rows) = positive_dimension(rows_number) else {
        return Err(ExcelError::Value.into());
    };
    let Some(cols) = positive_dimension(cols_number) else {
        return Err(ExcelError::Value.into());
    };
    let cells = (rows as u64).saturating_mul(cols as u64);
    let limit = ctx.max_array_cells();
    if cells > limit {
        return Err(FunctionError::Eval(EvalError::ArrayLimitExceeded {
            cells,
            limit,
        }));
    }
    let whole_bottom = min.trunc();
    let whole_top = max.trunc();
    if whole && whole_bottom > whole_top {
        return Err(ExcelError::Value.into());
    }
    let mut values = Vec::with_capacity(rows.saturating_mul(cols));
    for _ in 0..cells {
        ctx.consume_fuel(1)?;
        let random = unit_random(ctx);
        let value = if whole {
            let span = whole_top - whole_bottom + 1.0;
            let offset = if span > 0.0 && span.is_finite() {
                (random * span).floor().min(span - 1.0)
            } else {
                0.0
            };
            whole_bottom + offset
        } else {
            min + random * (max - min)
        };
        if !value.is_finite() {
            return Err(ExcelError::Num.into());
        }
        values.push(number_value(value));
    }
    Ok(Value::Array(ctx.make_array(rows, cols, values)?))
}

pub(super) fn check_array_cells(
    ctx: &dyn FunctionContext,
    rows: usize,
    cols: usize,
) -> FunctionResult<()> {
    let cells = u64::try_from(rows)
        .ok()
        .and_then(|rows| {
            u64::try_from(cols)
                .ok()
                .and_then(|cols| rows.checked_mul(cols))
        })
        .unwrap_or(u64::MAX);
    let limit = ctx.max_array_cells();
    if cells > limit {
        return Err(FunctionError::Eval(EvalError::ArrayLimitExceeded {
            cells,
            limit,
        }));
    }
    Ok(())
}

fn optional_dimension(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<Option<i64>> {
    if is_missing_slot(args, index) {
        return Ok(None);
    }
    let number = arg_number_or(ctx, args, index, 0.0)?;
    trunc_i64(number)
        .map(Some)
        .ok_or_else(|| ExcelError::Value.into())
}

fn scalar_optional_value(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
    default: Value,
) -> FunctionResult<Value> {
    if is_missing_slot(args, index) {
        return Ok(default);
    }
    let value = arg_value(ctx, args, index)?;
    match value {
        Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => Err(ExcelError::Value.into()),
        other => Ok(other),
    }
}

pub(super) fn fn_tocol(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    flatten_to_vector(ctx, args, true)
}

pub(super) fn fn_torow(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    flatten_to_vector(ctx, args, false)
}

fn flatten_to_vector(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    column: bool,
) -> FunctionResult<Value> {
    let array = array_arg(ctx, args, 0)?;
    let ignore_number = arg_number_or(ctx, args, 1, 0.0)?;
    let ignore = trunc_i64(ignore_number).ok_or(ExcelError::Value)?;
    if !(0..=3).contains(&ignore) {
        return Err(ExcelError::Value.into());
    }
    let ignore_blanks = matches!(ignore, 1 | 3);
    let ignore_errors = matches!(ignore, 2 | 3);
    let by_column = arg_bool_or(ctx, args, 2, false)?;
    let mut values = Vec::with_capacity(array.len());
    let rows = array.rows();
    let cols = array.cols();
    if by_column {
        for col in 0..cols {
            for row in 0..rows {
                ctx.consume_fuel(1)?;
                let Some(value) = array.get(row, col) else {
                    return Err(ExcelError::Value.into());
                };
                if is_ignored_flatten_value(value, ignore_blanks, ignore_errors) {
                    continue;
                }
                values.push(value.clone());
            }
        }
    } else {
        for value in array.values() {
            ctx.consume_fuel(1)?;
            if is_ignored_flatten_value(value, ignore_blanks, ignore_errors) {
                continue;
            }
            values.push(value.clone());
        }
    }
    if values.is_empty() {
        return Err(ExcelError::Calc.into());
    }
    let count = values.len();
    let result = if column {
        ctx.make_array(count, 1, values)?
    } else {
        ctx.make_array(1, count, values)?
    };
    Ok(Value::Array(result))
}

fn is_ignored_flatten_value(value: &Value, ignore_blanks: bool, ignore_errors: bool) -> bool {
    let blank = matches!(value, Value::Empty | Value::Missing);
    let error = matches!(value, Value::Error(_));
    (ignore_blanks && blank) || (ignore_errors && error)
}

fn wrap_vector(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    by_columns: bool,
) -> FunctionResult<Value> {
    let vector = array_arg(ctx, args, 0)?;
    if vector.rows() != 1 && vector.cols() != 1 {
        return Err(ExcelError::Value.into());
    }
    let wrap_number = arg_number(ctx, args, 1)?;
    let wrap = trunc_i64(wrap_number).ok_or(ExcelError::Value)?;
    if wrap < 1 {
        return Err(ExcelError::Num.into());
    }
    let wrap = usize::try_from(wrap).map_err(|_| ExcelError::Num)?;
    let pad = scalar_optional_value(ctx, args, 2, Value::Error(ExcelError::Na))?;
    let source = vector.values();
    let count = source.len();
    let groups = count.div_ceil(wrap);
    let (rows, cols) = if by_columns {
        (wrap, groups)
    } else {
        (groups, wrap)
    };
    check_array_cells(ctx, rows, cols)?;
    let mut values = Vec::with_capacity(rows.saturating_mul(cols));
    if by_columns {
        for col in 0..cols {
            for row in 0..rows {
                ctx.consume_fuel(1)?;
                let index = col.saturating_mul(rows).saturating_add(row);
                values.push(source.get(index).cloned().unwrap_or_else(|| pad.clone()));
            }
        }
    } else {
        for row in 0..rows {
            for col in 0..cols {
                ctx.consume_fuel(1)?;
                let index = row.saturating_mul(cols).saturating_add(col);
                values.push(source.get(index).cloned().unwrap_or_else(|| pad.clone()));
            }
        }
    }
    Ok(Value::Array(ctx.make_array(rows, cols, values)?))
}

pub(super) fn fn_wraprows(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    wrap_vector(ctx, args, false)
}

pub(super) fn fn_wrapcols(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    wrap_vector(ctx, args, true)
}

fn selection_start_len(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
    length: usize,
    default: i64,
) -> FunctionResult<(usize, usize)> {
    let amount = match optional_dimension(ctx, args, index)? {
        Some(value) => value,
        None => default,
    };
    if amount == 0 {
        return Ok((0, 0));
    }
    let take = usize::try_from(amount.unsigned_abs())
        .unwrap_or(usize::MAX)
        .min(length);
    let start = if amount > 0 { 0 } else { length - take };
    Ok((start, take))
}

pub(super) fn fn_take(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let array = array_arg(ctx, args, 0)?;
    let rows_default = i64::try_from(array.rows()).unwrap_or(i64::MAX);
    let cols_default = i64::try_from(array.cols()).unwrap_or(i64::MAX);
    let (row_start, row_count) = selection_start_len(ctx, args, 1, array.rows(), rows_default)?;
    let (col_start, col_count) = selection_start_len(ctx, args, 2, array.cols(), cols_default)?;
    if row_count == 0 || col_count == 0 {
        return Err(ExcelError::Calc.into());
    }
    check_array_cells(ctx, row_count, col_count)?;
    let mut values = Vec::with_capacity(row_count.saturating_mul(col_count));
    for row in row_start..row_start + row_count {
        for col in col_start..col_start + col_count {
            ctx.consume_fuel(1)?;
            let Some(value) = array.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            values.push(value.clone());
        }
    }
    Ok(Value::Array(ctx.make_array(row_count, col_count, values)?))
}

pub(super) fn fn_drop(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let array = array_arg(ctx, args, 0)?;
    let drop_rows = optional_dimension(ctx, args, 1)?.unwrap_or(0);
    let drop_cols = optional_dimension(ctx, args, 2)?.unwrap_or(0);
    let rows = array.rows();
    let cols = array.cols();
    let (row_start, row_count) = if drop_rows >= 0 {
        let dropped = usize::try_from(drop_rows).unwrap_or(usize::MAX).min(rows);
        (dropped, rows - dropped)
    } else {
        let dropped = usize::try_from(drop_rows.unsigned_abs())
            .unwrap_or(usize::MAX)
            .min(rows);
        (0, rows - dropped)
    };
    let (col_start, col_count) = if drop_cols >= 0 {
        let dropped = usize::try_from(drop_cols).unwrap_or(usize::MAX).min(cols);
        (dropped, cols - dropped)
    } else {
        let dropped = usize::try_from(drop_cols.unsigned_abs())
            .unwrap_or(usize::MAX)
            .min(cols);
        (0, cols - dropped)
    };
    if row_count == 0 || col_count == 0 {
        return Err(ExcelError::Calc.into());
    }
    check_array_cells(ctx, row_count, col_count)?;
    let mut values = Vec::with_capacity(row_count.saturating_mul(col_count));
    for row in row_start..row_start + row_count {
        for col in col_start..col_start + col_count {
            ctx.consume_fuel(1)?;
            let Some(value) = array.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            values.push(value.clone());
        }
    }
    Ok(Value::Array(ctx.make_array(row_count, col_count, values)?))
}

fn collect_index_arguments(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    start: usize,
    dimension: usize,
) -> FunctionResult<Vec<usize>> {
    if args.len() <= start {
        return Err(ExcelError::Value.into());
    }
    let locale = ctx.locale().clone();
    let mut indices = Vec::new();
    for index in start..args.len() {
        if is_missing_slot(args, index) {
            return Err(ExcelError::Value.into());
        }
        let value = arg_value(ctx, args, index)?;
        match value {
            Value::Error(error) => return Err(error.into()),
            Value::Array(array) => {
                for cell in array.values() {
                    indices.push(resolve_position(cell, dimension, &locale)?);
                }
            }
            Value::Reference(_) => {
                let array = value_to_array(ctx, &value)?;
                for cell in array.values() {
                    indices.push(resolve_position(cell, dimension, &locale)?);
                }
            }
            Value::Lambda(_) => return Err(ExcelError::Value.into()),
            scalar => indices.push(resolve_position(&scalar, dimension, &locale)?),
        }
    }
    if indices.is_empty() {
        return Err(ExcelError::Value.into());
    }
    Ok(indices)
}

fn resolve_position(
    value: &Value,
    dimension: usize,
    locale: &teburu_calc::coerce::Locale,
) -> FunctionResult<usize> {
    let number = teburu_calc::coerce::coerce_to_number(value, locale)?;
    let position = trunc_i64(number).ok_or(ExcelError::Value)?;
    if position == 0 {
        return Err(ExcelError::Value.into());
    }
    let dimension_i64 = i64::try_from(dimension).map_err(|_| ExcelError::Value)?;
    let resolved = if position > 0 {
        position - 1
    } else {
        dimension_i64 + position
    };
    if resolved < 0 || resolved >= dimension_i64 {
        return Err(ExcelError::Value.into());
    }
    usize::try_from(resolved).map_err(|_| ExcelError::Value.into())
}

pub(super) fn fn_chooserows(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let array = array_arg(ctx, args, 0)?;
    let rows = collect_index_arguments(ctx, args, 1, array.rows())?;
    let cols = array.cols();
    check_array_cells(ctx, rows.len(), cols)?;
    let mut values = Vec::with_capacity(rows.len().saturating_mul(cols));
    for row in &rows {
        for col in 0..cols {
            ctx.consume_fuel(1)?;
            let Some(value) = array.get(*row, col) else {
                return Err(ExcelError::Value.into());
            };
            values.push(value.clone());
        }
    }
    Ok(Value::Array(ctx.make_array(rows.len(), cols, values)?))
}

pub(super) fn fn_choosecols(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let array = array_arg(ctx, args, 0)?;
    let cols = collect_index_arguments(ctx, args, 1, array.cols())?;
    let rows = array.rows();
    check_array_cells(ctx, rows, cols.len())?;
    let mut values = Vec::with_capacity(rows.saturating_mul(cols.len()));
    for row in 0..rows {
        for col in &cols {
            ctx.consume_fuel(1)?;
            let Some(value) = array.get(row, *col) else {
                return Err(ExcelError::Value.into());
            };
            values.push(value.clone());
        }
    }
    Ok(Value::Array(ctx.make_array(rows, cols.len(), values)?))
}

pub(super) fn fn_expand(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let array = array_arg(ctx, args, 0)?;
    let original_rows = array.rows();
    let original_cols = array.cols();
    let rows = if is_missing_slot(args, 1) {
        original_rows
    } else {
        let number = arg_number(ctx, args, 1)?;
        let value = trunc_i64(number).ok_or(ExcelError::Value)?;
        if value < 0 {
            return Err(ExcelError::Value.into());
        }
        usize::try_from(value).map_err(|_| ExcelError::Value)?
    };
    let cols = if is_missing_slot(args, 2) {
        original_cols
    } else {
        let number = arg_number(ctx, args, 2)?;
        let value = trunc_i64(number).ok_or(ExcelError::Value)?;
        if value < 0 {
            return Err(ExcelError::Value.into());
        }
        usize::try_from(value).map_err(|_| ExcelError::Value)?
    };
    if rows < original_rows || cols < original_cols {
        return Err(ExcelError::Value.into());
    }
    let pad = scalar_optional_value(ctx, args, 3, Value::Error(ExcelError::Na))?;
    check_array_cells(ctx, rows, cols)?;
    let mut values = Vec::with_capacity(rows.saturating_mul(cols));
    for row in 0..rows {
        for col in 0..cols {
            ctx.consume_fuel(1)?;
            if let Some(value) = array.get(row, col) {
                values.push(value.clone());
            } else {
                values.push(pad.clone());
            }
        }
    }
    Ok(Value::Array(ctx.make_array(rows, cols, values)?))
}
