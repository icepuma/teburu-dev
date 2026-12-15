//! Dynamic-array functions: `FILTER`, `SORT`, `SORTBY`, `UNIQUE`,
//! `SEQUENCE`, and `RANDARRAY`.
//!
//! Behavior is derived from publicly documented Excel semantics with synthetic
//! fixtures. Text comparison for `UNIQUE` is case-insensitive (documented
//! best-effort parity; no Excel oracle). Sorting places errors after ordinary
//! values and blanks last deterministically.

use std::cmp::Ordering;

use teburu_core::value::ExcelError;

use crate::coerce::coerce_to_bool;
use crate::error::{EvalError, FunctionError, FunctionResult};
use crate::operators::compare_text;
use crate::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use crate::value::{Array, Value};

use super::{
    arg_bool_or, arg_number_or, arg_value, is_missing_slot, meta, number_value, register_native,
    trunc_i64, value_to_array,
};

pub(crate) fn register(registry: &mut FunctionRegistry) -> Result<(), RegistryError> {
    let cat = FunctionCategory::Array;
    register_native(
        registry,
        meta("FILTER", 2, Some(3), cat)
            .with_arg_mode(ArgMode::Lazy)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "FILTER",
        fn_filter,
    )?;
    register_native(
        registry,
        meta("SORT", 1, Some(4), cat).with_array_behavior(ArrayBehavior::ArrayAware),
        "SORT",
        fn_sort,
    )?;
    register_native(
        registry,
        meta("SORTBY", 2, None, cat).with_array_behavior(ArrayBehavior::ArrayAware),
        "SORTBY",
        fn_sortby,
    )?;
    register_native(
        registry,
        meta("UNIQUE", 1, Some(3), cat).with_array_behavior(ArrayBehavior::ArrayAware),
        "UNIQUE",
        fn_unique,
    )?;
    register_native(
        registry,
        meta("SEQUENCE", 1, Some(4), cat).with_array_behavior(ArrayBehavior::ArrayAware),
        "SEQUENCE",
        fn_sequence,
    )?;
    register_native(
        registry,
        meta("RANDARRAY", 0, Some(5), cat)
            .with_volatility(crate::registry::Volatility::Volatile)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "RANDARRAY",
        fn_randarray,
    )?;
    Ok(())
}

fn array_arg(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<Array> {
    let value = arg_value(ctx, args, index)?;
    if let Value::Error(error) = value {
        return Err(error.into());
    }
    value_to_array(ctx, &value)
}

fn fn_filter(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let array = array_arg(ctx, args, 0)?;
    let include = array_arg(ctx, args, 1)?;
    let rows = array.rows();
    let cols = array.cols();
    let row_filter = include.cols() == 1 && include.rows() == rows;
    let col_filter = include.rows() == 1 && include.cols() == cols;
    enum Mode {
        Rows,
        Columns,
    }
    let mode = if row_filter && include.rows() > 1 {
        Mode::Rows
    } else if col_filter {
        Mode::Columns
    } else if row_filter {
        Mode::Rows
    } else {
        return Err(ExcelError::Value.into());
    };
    let mut values = Vec::new();
    let mut kept_rows = Vec::new();
    let mut kept_cols = Vec::new();
    match mode {
        Mode::Rows => {
            for row in 0..rows {
                ctx.consume_fuel(1)?;
                let Some(cell) = include.get(row, 0) else {
                    return Err(ExcelError::Value.into());
                };
                let keep = coerce_to_bool(cell)?;
                if keep {
                    kept_rows.push(row);
                }
            }
            if kept_rows.is_empty() {
                return filter_empty(ctx, args);
            }
            values.reserve(kept_rows.len().saturating_mul(cols));
            for row in &kept_rows {
                let Some(row_values) = array.row(*row) else {
                    return Err(ExcelError::Value.into());
                };
                values.extend(row_values.iter().cloned());
            }
            let result = ctx.make_array(kept_rows.len(), cols, values)?;
            Ok(Value::Array(result))
        }
        Mode::Columns => {
            for col in 0..cols {
                ctx.consume_fuel(1)?;
                let Some(cell) = include.get(0, col) else {
                    return Err(ExcelError::Value.into());
                };
                let keep = coerce_to_bool(cell)?;
                if keep {
                    kept_cols.push(col);
                }
            }
            if kept_cols.is_empty() {
                return filter_empty(ctx, args);
            }
            values.reserve(rows.saturating_mul(kept_cols.len()));
            for row in 0..rows {
                for col in &kept_cols {
                    let Some(cell) = array.get(row, *col) else {
                        return Err(ExcelError::Value.into());
                    };
                    values.push(cell.clone());
                }
            }
            let result = ctx.make_array(rows, kept_cols.len(), values)?;
            Ok(Value::Array(result))
        }
    }
}

fn filter_empty(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    if args.len() > 2 && !is_missing_slot(args, 2) {
        let value = ctx.evaluate_value(&args[2])?;
        return Ok(value);
    }
    Err(ExcelError::Calc.into())
}

fn sort_rank(value: &Value) -> u8 {
    match value {
        Value::Number(_) => 0,
        Value::Text(_) => 1,
        Value::Bool(_) => 2,
        Value::Error(_) => 3,
        Value::Empty | Value::Missing => 4,
        Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => 5,
    }
}

fn sort_compare(left: &Value, right: &Value) -> Ordering {
    let left_rank = sort_rank(left);
    let right_rank = sort_rank(right);
    if left_rank != right_rank {
        return left_rank.cmp(&right_rank);
    }
    match (left, right) {
        (Value::Number(a), Value::Number(b)) => a.partial_cmp(b).unwrap_or_else(|| a.total_cmp(b)),
        (Value::Text(a), Value::Text(b)) => compare_text(a, b),
        (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
        (Value::Error(a), Value::Error(b)) => a.as_str().cmp(b.as_str()),
        (Value::Empty | Value::Missing, Value::Empty | Value::Missing) => Ordering::Equal,
        _ => Ordering::Equal,
    }
}

fn apply_order(ordering: Ordering, descending: bool) -> Ordering {
    if descending {
        ordering.reverse()
    } else {
        ordering
    }
}

fn fn_sort(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let array = array_arg(ctx, args, 0)?;
    let sort_index_number = arg_number_or(ctx, args, 1, 1.0)?;
    let sort_order_number = arg_number_or(ctx, args, 2, 1.0)?;
    let by_col = arg_bool_or(ctx, args, 3, false)?;
    let sort_index = trunc_i64(sort_index_number).ok_or(ExcelError::Value)?;
    let sort_order = trunc_i64(sort_order_number).ok_or(ExcelError::Value)?;
    if !matches!(sort_order, 1 | -1) {
        return Err(ExcelError::Value.into());
    }
    let descending = sort_order == -1;
    let rows = array.rows();
    let cols = array.cols();
    if by_col {
        if sort_index < 1 || sort_index as usize > rows {
            return Err(ExcelError::Value.into());
        }
        let key_row = sort_index as usize - 1;
        let mut order: Vec<usize> = (0..cols).collect();
        order.sort_by(|left, right| {
            let l = array.get(key_row, *left).unwrap_or(&Value::Empty);
            let r = array.get(key_row, *right).unwrap_or(&Value::Empty);
            apply_order(sort_compare(l, r), descending)
        });
        let mut values = Vec::with_capacity(rows.saturating_mul(cols));
        for row in 0..rows {
            for col in &order {
                ctx.consume_fuel(1)?;
                let Some(cell) = array.get(row, *col) else {
                    return Err(ExcelError::Value.into());
                };
                values.push(cell.clone());
            }
        }
        Ok(Value::Array(ctx.make_array(rows, cols, values)?))
    } else {
        if sort_index < 1 || sort_index as usize > cols {
            return Err(ExcelError::Value.into());
        }
        let key_col = sort_index as usize - 1;
        let mut order: Vec<usize> = (0..rows).collect();
        order.sort_by(|left, right| {
            let l = array.get(*left, key_col).unwrap_or(&Value::Empty);
            let r = array.get(*right, key_col).unwrap_or(&Value::Empty);
            apply_order(sort_compare(l, r), descending)
        });
        let mut values = Vec::with_capacity(rows.saturating_mul(cols));
        for row in &order {
            for col in 0..cols {
                ctx.consume_fuel(1)?;
                let Some(cell) = array.get(*row, col) else {
                    return Err(ExcelError::Value.into());
                };
                values.push(cell.clone());
            }
        }
        Ok(Value::Array(ctx.make_array(rows, cols, values)?))
    }
}

struct SortKey {
    values: Vec<Value>,
    descending: bool,
}

fn fn_sortby(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let array = array_arg(ctx, args, 0)?;
    let mut keys: Vec<SortKey> = Vec::new();
    let mut base = 1usize;
    while base < args.len() {
        let by_array = array_arg(ctx, args, base)?;
        let by_values = if by_array.rows() == 1 || by_array.cols() == 1 {
            by_array.values().to_vec()
        } else {
            return Err(ExcelError::Value.into());
        };
        let descending = if base + 1 < args.len() && !is_missing_slot(args, base + 1) {
            let number = arg_number_or(ctx, args, base + 1, 1.0)?;
            let order = trunc_i64(number).ok_or(ExcelError::Value)?;
            match order {
                1 => false,
                -1 => true,
                _ => return Err(ExcelError::Value.into()),
            }
        } else {
            false
        };
        keys.push(SortKey {
            values: by_values,
            descending,
        });
        base += 2;
    }
    if keys.is_empty() {
        return Err(ExcelError::Value.into());
    }
    let rows = array.rows();
    let cols = array.cols();
    let lengths: Vec<usize> = keys.iter().map(|key| key.values.len()).collect();
    let sort_columns = rows == 1 && cols > 1 && lengths.iter().all(|len| *len == cols);
    let sort_rows = lengths.iter().all(|len| *len == rows);
    if sort_columns {
        let mut order: Vec<usize> = (0..cols).collect();
        order.sort_by(|left, right| compare_keys(&keys, *left, *right));
        let mut values = Vec::with_capacity(rows.saturating_mul(cols));
        for col in &order {
            ctx.consume_fuel(1)?;
            let Some(cell) = array.get(0, *col) else {
                return Err(ExcelError::Value.into());
            };
            values.push(cell.clone());
        }
        Ok(Value::Array(ctx.make_array(1, cols, values)?))
    } else if sort_rows {
        let mut order: Vec<usize> = (0..rows).collect();
        order.sort_by(|left, right| compare_keys(&keys, *left, *right));
        let mut values = Vec::with_capacity(rows.saturating_mul(cols));
        for row in &order {
            for col in 0..cols {
                ctx.consume_fuel(1)?;
                let Some(cell) = array.get(*row, col) else {
                    return Err(ExcelError::Value.into());
                };
                values.push(cell.clone());
            }
        }
        Ok(Value::Array(ctx.make_array(rows, cols, values)?))
    } else {
        Err(ExcelError::Value.into())
    }
}

fn compare_keys(keys: &[SortKey], left: usize, right: usize) -> Ordering {
    for key in keys {
        let Some(l) = key.values.get(left) else {
            return Ordering::Equal;
        };
        let Some(r) = key.values.get(right) else {
            return Ordering::Equal;
        };
        let ordering = apply_order(sort_compare(l, r), key.descending);
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    Ordering::Equal
}

fn values_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(a), Value::Number(b)) => a == b,
        (Value::Text(a), Value::Text(b)) => compare_text(a, b) == Ordering::Equal,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::Error(a), Value::Error(b)) => a == b,
        (Value::Empty | Value::Missing, Value::Empty | Value::Missing) => true,
        _ => false,
    }
}

fn slices_equal(left: &[Value], right: &[Value]) -> bool {
    left.len() == right.len() && left.iter().zip(right).all(|(a, b)| values_equal(a, b))
}

fn fn_unique(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let array = array_arg(ctx, args, 0)?;
    let by_col = arg_bool_or(ctx, args, 1, false)?;
    let exactly_once = arg_bool_or(ctx, args, 2, false)?;
    let rows = array.rows();
    let cols = array.cols();
    if by_col {
        let mut columns: Vec<Vec<Value>> = Vec::with_capacity(cols);
        for col in 0..cols {
            let mut column = Vec::with_capacity(rows);
            for row in 0..rows {
                let Some(cell) = array.get(row, col) else {
                    return Err(ExcelError::Value.into());
                };
                column.push(cell.clone());
            }
            columns.push(column);
        }
        let mut counts = vec![0usize; columns.len()];
        for column in &columns {
            for (other_index, other) in columns.iter().enumerate() {
                if slices_equal(column, other) {
                    counts[other_index] += 1;
                }
            }
        }
        let mut kept_indices = Vec::new();
        for index in 0..columns.len() {
            let occurs = counts[index];
            let keep = if exactly_once {
                occurs == 1
            } else {
                occurs >= 1
            };
            let first_occurrence = if exactly_once {
                true
            } else {
                !columns[..index]
                    .iter()
                    .any(|earlier| slices_equal(earlier, &columns[index]))
            };
            if keep && first_occurrence {
                kept_indices.push(index);
            }
        }
        if kept_indices.is_empty() {
            return Err(ExcelError::Calc.into());
        }
        let mut values = Vec::with_capacity(rows.saturating_mul(kept_indices.len()));
        for row in 0..rows {
            for col in &kept_indices {
                ctx.consume_fuel(1)?;
                let Some(cell) = array.get(row, *col) else {
                    return Err(ExcelError::Value.into());
                };
                values.push(cell.clone());
            }
        }
        Ok(Value::Array(ctx.make_array(
            rows,
            kept_indices.len(),
            values,
        )?))
    } else {
        let mut row_values: Vec<Vec<Value>> = Vec::with_capacity(rows);
        for row in 0..rows {
            let Some(slice) = array.row(row) else {
                return Err(ExcelError::Value.into());
            };
            row_values.push(slice.to_vec());
        }
        let mut counts = vec![0usize; row_values.len()];
        for row in &row_values {
            for (other_index, other) in row_values.iter().enumerate() {
                if slices_equal(row, other) {
                    counts[other_index] += 1;
                }
            }
        }
        let mut kept_indices = Vec::new();
        for index in 0..row_values.len() {
            let occurs = counts[index];
            let keep = if exactly_once {
                occurs == 1
            } else {
                occurs >= 1
            };
            let first_occurrence = if exactly_once {
                true
            } else {
                !row_values[..index]
                    .iter()
                    .any(|earlier| slices_equal(earlier, &row_values[index]))
            };
            if keep && first_occurrence {
                kept_indices.push(index);
            }
        }
        if kept_indices.is_empty() {
            return Err(ExcelError::Calc.into());
        }
        let mut values = Vec::with_capacity(kept_indices.len().saturating_mul(cols));
        for row in &kept_indices {
            ctx.consume_fuel(1)?;
            let Some(slice) = array.row(*row) else {
                return Err(ExcelError::Value.into());
            };
            values.extend(slice.iter().cloned());
        }
        Ok(Value::Array(ctx.make_array(
            kept_indices.len(),
            cols,
            values,
        )?))
    }
}

fn positive_dimension(number: f64) -> Option<usize> {
    let value = trunc_i64(number)?;
    if value < 1 {
        return None;
    }
    usize::try_from(value).ok()
}

fn fn_sequence(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_randarray(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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
