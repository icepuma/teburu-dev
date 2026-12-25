//! Dynamic-array functions: `FILTER`, `SORT`, `SORTBY`, `UNIQUE`,
//! `SEQUENCE`, and `RANDARRAY`.
//!
//! Behavior is derived from publicly documented Excel semantics with synthetic
//! fixtures. Text comparison for `UNIQUE` is case-insensitive (documented
//! best-effort parity; no Excel oracle). Sorting places errors after ordinary
//! values and blanks last deterministically.

mod selection;
mod stack;

use selection::{
    check_array_cells, fn_choosecols, fn_chooserows, fn_drop, fn_expand, fn_randarray, fn_sequence,
    fn_take, fn_tocol, fn_torow, fn_wrapcols, fn_wraprows,
};
use stack::{fn_hstack, fn_transpose, fn_vstack};

use std::cmp::Ordering;
use std::collections::BTreeMap;

use teburu_core::value::ExcelError;

use teburu_calc::coerce::coerce_to_bool;
use teburu_calc::error::{EvalError, FunctionError, FunctionResult};
use teburu_calc::operators::compare_text;
use teburu_calc::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use teburu_calc::value::{Array, Value};

use super::{meta, register_native};
use teburu_calc::helpers::{
    arg_bool_or, arg_number, arg_number_or, arg_value, is_missing_slot, number_value, trunc_i64,
    value_to_array,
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
            .with_volatility(teburu_calc::registry::Volatility::Volatile)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "RANDARRAY",
        fn_randarray,
    )?;

    // M6-06 modern reshaping and stacking functions. Excel groups these in the
    // Lookup and reference category.
    let lookup = FunctionCategory::Lookup;
    register_native(
        registry,
        meta("TOCOL", 1, Some(3), lookup).with_array_behavior(ArrayBehavior::ArrayAware),
        "TOCOL",
        fn_tocol,
    )?;
    register_native(
        registry,
        meta("TOROW", 1, Some(3), lookup).with_array_behavior(ArrayBehavior::ArrayAware),
        "TOROW",
        fn_torow,
    )?;
    register_native(
        registry,
        meta("WRAPROWS", 2, Some(3), lookup).with_array_behavior(ArrayBehavior::ArrayAware),
        "WRAPROWS",
        fn_wraprows,
    )?;
    register_native(
        registry,
        meta("WRAPCOLS", 2, Some(3), lookup).with_array_behavior(ArrayBehavior::ArrayAware),
        "WRAPCOLS",
        fn_wrapcols,
    )?;
    register_native(
        registry,
        meta("TAKE", 2, Some(3), lookup).with_array_behavior(ArrayBehavior::ArrayAware),
        "TAKE",
        fn_take,
    )?;
    register_native(
        registry,
        meta("DROP", 2, Some(3), lookup).with_array_behavior(ArrayBehavior::ArrayAware),
        "DROP",
        fn_drop,
    )?;
    register_native(
        registry,
        meta("CHOOSEROWS", 2, None, lookup).with_array_behavior(ArrayBehavior::ArrayAware),
        "CHOOSEROWS",
        fn_chooserows,
    )?;
    register_native(
        registry,
        meta("CHOOSECOLS", 2, None, lookup).with_array_behavior(ArrayBehavior::ArrayAware),
        "CHOOSECOLS",
        fn_choosecols,
    )?;
    register_native(
        registry,
        meta("EXPAND", 2, Some(4), lookup).with_array_behavior(ArrayBehavior::ArrayAware),
        "EXPAND",
        fn_expand,
    )?;
    register_native(
        registry,
        meta("VSTACK", 1, None, lookup).with_array_behavior(ArrayBehavior::ArrayAware),
        "VSTACK",
        fn_vstack,
    )?;
    register_native(
        registry,
        meta("HSTACK", 1, None, lookup).with_array_behavior(ArrayBehavior::ArrayAware),
        "HSTACK",
        fn_hstack,
    )?;
    register_native(
        registry,
        meta("TRANSPOSE", 1, Some(1), lookup).with_array_behavior(ArrayBehavior::ArrayAware),
        "TRANSPOSE",
        fn_transpose,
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
    enum Mode {
        Rows,
        Columns,
    }
    let array = array_arg(ctx, args, 0)?;
    let include = array_arg(ctx, args, 1)?;
    let rows = array.rows();
    let cols = array.cols();
    let row_filter = include.cols() == 1 && include.rows() == rows;
    let col_filter = include.rows() == 1 && include.cols() == cols;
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
        let key_row = usize::try_from(sort_index)
            .ok()
            .filter(|&i| i >= 1 && i <= rows)
            .map(|i| i - 1)
            .ok_or(ExcelError::Value)?;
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
        let key_col = usize::try_from(sort_index)
            .ok()
            .filter(|&i| i >= 1 && i <= cols)
            .map(|i| i - 1)
            .ok_or(ExcelError::Value)?;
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

/// Two values are equal in `UNIQUE` if their keys are equal.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum UniqueKey {
    Number(u64),
    Text(String),
    Bool(bool),
    Error(ExcelError),
    Blank,
}

impl UniqueKey {
    /// Returns `None` for values that equal nothing, such as lambdas.
    fn new(value: &Value) -> Option<Self> {
        match value {
            // Both zeros are equal.
            Value::Number(number) => (!number.is_nan())
                .then(|| Self::Number(if *number == 0. { 0 } else { number.to_bits() })),
            // Matches `compare_text`.
            Value::Text(text) => Some(Self::Text(text.to_lowercase())),
            Value::Bool(flag) => Some(Self::Bool(*flag)),
            Value::Error(error) => Some(Self::Error(*error)),
            Value::Empty | Value::Missing => Some(Self::Blank),
            Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => None,
        }
    }
}

/// Returns the first index of each distinct row or column, in order. Leaves
/// out repeated ones if `exactly_once` is set.
fn unique_indices(
    ctx: &mut dyn FunctionContext,
    array: &Array,
    by_col: bool,
    exactly_once: bool,
) -> FunctionResult<Vec<usize>> {
    let (lines, len) = if by_col {
        (array.cols(), array.rows())
    } else {
        (array.rows(), array.cols())
    };
    // A tree needs no random seed, and no input can force it to be slow.
    let mut seen: BTreeMap<Vec<UniqueKey>, (usize, bool)> = BTreeMap::new();
    for line in 0..lines {
        let mut key = Vec::with_capacity(len);
        let mut comparable = true;
        for at in 0..len {
            ctx.consume_fuel(1)?;
            let (row, col) = if by_col { (at, line) } else { (line, at) };
            match array.get(row, col).and_then(UniqueKey::new) {
                Some(part) if comparable => key.push(part),
                _ => comparable = false,
            }
        }
        if comparable {
            seen.entry(key)
                .and_modify(|(_, repeated)| *repeated = true)
                .or_insert((line, false));
        }
    }
    let mut kept: Vec<usize> = seen
        .into_values()
        .filter(|(_, repeated)| !(exactly_once && *repeated))
        .map(|(line, _)| line)
        .collect();
    kept.sort_unstable();
    Ok(kept)
}

fn fn_unique(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let array = array_arg(ctx, args, 0)?;
    let by_col = arg_bool_or(ctx, args, 1, false)?;
    let exactly_once = arg_bool_or(ctx, args, 2, false)?;
    let rows = array.rows();
    let cols = array.cols();
    let kept = unique_indices(ctx, &array, by_col, exactly_once)?;
    if kept.is_empty() {
        return Err(ExcelError::Calc.into());
    }
    if by_col {
        let mut values = Vec::with_capacity(rows.saturating_mul(kept.len()));
        for row in 0..rows {
            for col in &kept {
                ctx.consume_fuel(1)?;
                let Some(cell) = array.get(row, *col) else {
                    return Err(ExcelError::Value.into());
                };
                values.push(cell.clone());
            }
        }
        Ok(Value::Array(ctx.make_array(rows, kept.len(), values)?))
    } else {
        let mut values = Vec::with_capacity(kept.len().saturating_mul(cols));
        for row in &kept {
            ctx.consume_fuel(u64::try_from(cols).unwrap_or(u64::MAX))?;
            let Some(slice) = array.row(*row) else {
                return Err(ExcelError::Value.into());
            };
            values.extend(slice.iter().cloned());
        }
        Ok(Value::Array(ctx.make_array(kept.len(), cols, values)?))
    }
}
