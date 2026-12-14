//! Lookup and reference pilot functions.

use std::cmp::Ordering;

use teburu_core::value::ExcelError;

use crate::error::FunctionResult;
use crate::operators::compare_text;
use crate::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use crate::value::{Array, Value};

use super::{
    arg_bool_or, arg_number, arg_number_or, arg_value, is_missing_slot, meta, register_native,
    trunc_i64, value_to_array,
};
use crate::criteria::wildcard_match;

pub(crate) fn register(registry: &mut FunctionRegistry) -> Result<(), RegistryError> {
    let cat = FunctionCategory::Lookup;
    register_native(
        registry,
        meta("CHOOSE", 2, None, cat)
            .with_arg_mode(ArgMode::Lazy)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "CHOOSE",
        fn_choose,
    )?;
    register_native(
        registry,
        meta("INDEX", 2, Some(4), cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "INDEX",
        fn_index,
    )?;
    register_native(
        registry,
        meta("MATCH", 2, Some(3), cat).with_array_behavior(ArrayBehavior::ArrayAware),
        "MATCH",
        fn_match,
    )?;
    register_native(
        registry,
        meta("XLOOKUP", 3, Some(6), cat)
            .with_arg_mode(ArgMode::Lazy)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "XLOOKUP",
        fn_xlookup,
    )?;
    register_native(
        registry,
        meta("VLOOKUP", 3, Some(4), cat).with_array_behavior(ArrayBehavior::ArrayAware),
        "VLOOKUP",
        fn_vlookup,
    )?;
    register_native(
        registry,
        meta("HLOOKUP", 3, Some(4), cat).with_array_behavior(ArrayBehavior::ArrayAware),
        "HLOOKUP",
        fn_hlookup,
    )?;
    register_native(
        registry,
        meta("LOOKUP", 2, Some(3), cat).with_array_behavior(ArrayBehavior::ArrayAware),
        "LOOKUP",
        fn_lookup,
    )?;
    Ok(())
}

fn fn_choose(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let index_value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    let index_number = crate::coerce::coerce_to_number(&index_value, &locale)?;
    let Some(index) = trunc_i64(index_number) else {
        return Err(ExcelError::Value.into());
    };
    if index < 1 {
        return Err(ExcelError::Value.into());
    }
    let chosen_index = index as usize;
    if chosen_index >= args.len() {
        return Err(ExcelError::Value.into());
    }
    if is_missing_slot(args, chosen_index) {
        return Ok(Value::Number(0.0));
    }
    let value = ctx.evaluate(&args[chosen_index])?;
    if matches!(value, Value::Missing) {
        Ok(Value::Number(0.0))
    } else {
        Ok(value)
    }
}

fn array_from_value(ctx: &mut dyn FunctionContext, value: &Value) -> FunctionResult<Array> {
    if let Value::Error(error) = value {
        return Err((*error).into());
    }
    value_to_array(ctx, value)
}

fn fn_index(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let raw_array = super::arg_raw(ctx, args, 0)?;
    if let Value::Error(error) = raw_array {
        return Err(error.into());
    }
    let array = array_from_value(ctx, &raw_array)?;
    let rows = array.rows();
    let cols = array.cols();
    let row_arg_missing = is_missing_slot(args, 1);
    let column_arg_missing = is_missing_slot(args, 2);
    let area_arg_missing = is_missing_slot(args, 3);
    if !area_arg_missing {
        let area_number = arg_number(ctx, args, 3)?;
        let Some(area) = trunc_i64(area_number) else {
            return Err(ExcelError::Value.into());
        };
        if area != 1 {
            return Err(ExcelError::Ref.into());
        }
    }
    let row_number = if row_arg_missing {
        0
    } else {
        let value = arg_number(ctx, args, 1)?;
        match trunc_i64(value) {
            Some(number) if number >= 0 => number,
            _ => return Err(ExcelError::Value.into()),
        }
    };
    let column_number = if column_arg_missing {
        // A 1-row horizontal array with only row_num indexes its columns.
        if rows == 1 && cols > 1 && !row_arg_missing {
            if row_number == 0 {
                0
            } else {
                return index_value(&array, 0, row_number as usize - 1, rows, cols);
            }
        } else {
            1
        }
    } else {
        let value = arg_number(ctx, args, 2)?;
        match trunc_i64(value) {
            Some(number) if number >= 0 => number,
            _ => return Err(ExcelError::Value.into()),
        }
    };
    if row_number == 0 && column_number == 0 {
        return Ok(Value::Array(array));
    }
    if row_number == 0 {
        let col =
            usize::try_from(column_number.saturating_sub(1)).map_err(|_| ExcelError::Value)?;
        if col >= cols {
            return Err(ExcelError::Ref.into());
        }
        let mut values = Vec::with_capacity(rows);
        for row in 0..rows {
            let Some(value) = array.get(row, col) else {
                return Err(ExcelError::Ref.into());
            };
            values.push(value.clone());
        }
        let result = ctx.make_array(rows, 1, values)?;
        return Ok(Value::Array(result));
    }
    if column_number == 0 {
        let row = usize::try_from(row_number.saturating_sub(1)).map_err(|_| ExcelError::Value)?;
        if row >= rows {
            return Err(ExcelError::Ref.into());
        }
        let Some(row_values) = array.row(row) else {
            return Err(ExcelError::Ref.into());
        };
        let result = ctx.make_array(1, cols, row_values.to_vec())?;
        return Ok(Value::Array(result));
    }
    let row = usize::try_from(row_number.saturating_sub(1)).map_err(|_| ExcelError::Value)?;
    let col = usize::try_from(column_number.saturating_sub(1)).map_err(|_| ExcelError::Value)?;
    index_value(&array, row, col, rows, cols)
}

fn index_value(
    array: &Array,
    row: usize,
    col: usize,
    rows: usize,
    cols: usize,
) -> FunctionResult<Value> {
    if row >= rows || col >= cols {
        return Err(ExcelError::Ref.into());
    }
    match array.get(row, col) {
        Some(value) => Ok(value.clone()),
        None => Err(ExcelError::Ref.into()),
    }
}

fn lookup_equal(lookup: &Value, candidate: &Value, wildcard: bool) -> Result<bool, ExcelError> {
    if let Value::Error(error) = lookup {
        return Err(*error);
    }
    match (lookup, candidate) {
        (Value::Number(left), Value::Number(right)) => Ok(left == right),
        (Value::Bool(left), Value::Bool(right)) => Ok(left == right),
        (Value::Text(left), Value::Text(right)) => {
            if wildcard && (left.contains('*') || left.contains('?') || left.contains('~')) {
                Ok(wildcard_match(left, right))
            } else {
                Ok(compare_text(left, right) == Ordering::Equal)
            }
        }
        (Value::Empty, Value::Empty) => Ok(true),
        _ => Ok(false),
    }
}

fn compare_lookup(left: &Value, right: &Value) -> Option<Ordering> {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => left.partial_cmp(right),
        (Value::Bool(left), Value::Bool(right)) => Some(left.cmp(right)),
        (Value::Text(left), Value::Text(right)) => Some(compare_text(left, right)),
        _ => None,
    }
}

fn vector_from_array(array: &Array) -> Result<(Vec<Value>, bool), ExcelError> {
    if array.rows() == 1 {
        return Ok((array.values().to_vec(), true));
    }
    if array.cols() == 1 {
        return Ok((array.values().to_vec(), false));
    }
    Err(ExcelError::Na)
}

fn fn_match(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let lookup_value = arg_value(ctx, args, 0)?;
    if let Value::Error(error) = lookup_value {
        return Err(error.into());
    }
    let array_value = arg_value(ctx, args, 1)?;
    let array = array_from_value(ctx, &array_value)?;
    let (values, _) = vector_from_array(&array)?;
    let match_type = arg_number_or(ctx, args, 2, 1.0)?;
    let Some(match_type) = trunc_i64(match_type) else {
        return Err(ExcelError::Na.into());
    };
    let wildcard = match_type == 0
        && matches!(&lookup_value, Value::Text(text) if text.contains('*') || text.contains('?') || text.contains('~'));
    match match_type {
        0 => {
            for (index, candidate) in values.iter().enumerate() {
                ctx.consume_fuel(1)?;
                if lookup_equal(&lookup_value, candidate, wildcard)? {
                    return Ok(Value::Number((index + 1) as f64));
                }
            }
            Err(ExcelError::Na.into())
        }
        1 => {
            let mut best: Option<usize> = None;
            for (index, candidate) in values.iter().enumerate() {
                ctx.consume_fuel(1)?;
                match compare_lookup(candidate, &lookup_value) {
                    Some(Ordering::Equal) => {
                        best = Some(index);
                    }
                    Some(Ordering::Less) => {
                        best = Some(index);
                    }
                    _ => {}
                }
            }
            match best {
                Some(index) => Ok(Value::Number((index + 1) as f64)),
                None => Err(ExcelError::Na.into()),
            }
        }
        -1 => {
            let mut best: Option<usize> = None;
            for (index, candidate) in values.iter().enumerate() {
                ctx.consume_fuel(1)?;
                match compare_lookup(candidate, &lookup_value) {
                    Some(Ordering::Equal) => best = Some(index),
                    Some(Ordering::Greater) => best = Some(index),
                    _ => {}
                }
            }
            match best {
                Some(index) => Ok(Value::Number((index + 1) as f64)),
                None => Err(ExcelError::Na.into()),
            }
        }
        _ => Err(ExcelError::Na.into()),
    }
}

fn fn_xlookup(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let lookup_value = arg_value(ctx, args, 0)?;
    if let Value::Error(error) = lookup_value {
        return Err(error.into());
    }
    let lookup_raw = arg_value(ctx, args, 1)?;
    let lookup_array = array_from_value(ctx, &lookup_raw)?;
    let (lookup_values, horizontal) = vector_from_array(&lookup_array)?;
    let return_raw = arg_value(ctx, args, 2)?;
    let return_array = array_from_value(ctx, &return_raw)?;
    let match_mode = trunc_i64(arg_number_or(ctx, args, 4, 0.0)?).ok_or(ExcelError::Value)?;
    let search_mode = trunc_i64(arg_number_or(ctx, args, 5, 1.0)?).ok_or(ExcelError::Value)?;
    if !matches!(match_mode, -1..=2) || !matches!(search_mode, 1 | -1) {
        return Err(ExcelError::Value.into());
    }
    let wildcard = match_mode == 2;
    let exact_only = match_mode == 0 || match_mode == 2;
    let mut found: Option<usize> = None;
    let mut best_smaller: Option<(usize, Value)> = None;
    let mut best_larger: Option<(usize, Value)> = None;
    let indices: Vec<usize> = if search_mode == 1 {
        (0..lookup_values.len()).collect()
    } else {
        (0..lookup_values.len()).rev().collect()
    };
    for index in indices {
        ctx.consume_fuel(1)?;
        let candidate = &lookup_values[index];
        if lookup_equal(&lookup_value, candidate, wildcard)? {
            found = Some(index);
            break;
        }
        if !exact_only && let Some(ordering) = compare_lookup(candidate, &lookup_value) {
            match ordering {
                Ordering::Less => {
                    if best_smaller
                        .as_ref()
                        .and_then(|(_, current)| compare_lookup(candidate, current))
                        == Some(Ordering::Greater)
                        || best_smaller.is_none()
                    {
                        best_smaller = Some((index, candidate.clone()));
                    }
                }
                Ordering::Greater => {
                    if best_larger
                        .as_ref()
                        .and_then(|(_, current)| compare_lookup(candidate, current))
                        == Some(Ordering::Less)
                        || best_larger.is_none()
                    {
                        best_larger = Some((index, candidate.clone()));
                    }
                }
                Ordering::Equal => {}
            }
        }
    }
    let index = if let Some(index) = found {
        index
    } else if match_mode == -1 {
        match best_smaller {
            Some((index, _)) => index,
            None => return xlookup_not_found(ctx, args),
        }
    } else if match_mode == 1 {
        match best_larger {
            Some((index, _)) => index,
            None => return xlookup_not_found(ctx, args),
        }
    } else {
        return xlookup_not_found(ctx, args);
    };
    // Extract from return_array aligned with lookup orientation.
    if horizontal {
        if return_array.cols() == 1 && return_array.rows() == 1 {
            return Ok(return_array.get(0, 0).cloned().unwrap_or(Value::Empty));
        }
        if return_array.cols() != lookup_values.len() {
            return Err(ExcelError::Value.into());
        }
        if return_array.rows() == 1 {
            return Ok(return_array
                .get(0, index)
                .cloned()
                .unwrap_or(Value::Error(ExcelError::Ref)));
        }
        let mut column = Vec::with_capacity(return_array.rows());
        for row in 0..return_array.rows() {
            column.push(
                return_array
                    .get(row, index)
                    .cloned()
                    .unwrap_or(Value::Error(ExcelError::Ref)),
            );
        }
        let array = ctx.make_array(return_array.rows(), 1, column)?;
        Ok(Value::Array(array))
    } else {
        if return_array.rows() == 1 && return_array.cols() == 1 {
            return Ok(return_array.get(0, 0).cloned().unwrap_or(Value::Empty));
        }
        if return_array.rows() != lookup_values.len() {
            return Err(ExcelError::Value.into());
        }
        if return_array.cols() == 1 {
            return Ok(return_array
                .get(index, 0)
                .cloned()
                .unwrap_or(Value::Error(ExcelError::Ref)));
        }
        let Some(row) = return_array.row(index) else {
            return Err(ExcelError::Ref.into());
        };
        let array = ctx.make_array(1, return_array.cols(), row.to_vec())?;
        Ok(Value::Array(array))
    }
}

fn xlookup_not_found(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    if args.len() > 3 && !is_missing_slot(args, 3) {
        let value = arg_value(ctx, args, 3)?;
        if matches!(value, Value::Missing) {
            Ok(Value::Number(0.0))
        } else {
            Ok(value)
        }
    } else {
        Err(ExcelError::Na.into())
    }
}

fn approx_lookup_row(first_column: &[Value], lookup: &Value) -> Option<usize> {
    let mut best = None;
    for (index, candidate) in first_column.iter().enumerate() {
        match compare_lookup(candidate, lookup) {
            Some(Ordering::Equal) | Some(Ordering::Less) => best = Some(index),
            _ => {}
        }
    }
    best
}

fn fn_vlookup(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let lookup_value = arg_value(ctx, args, 0)?;
    if let Value::Error(error) = lookup_value {
        return Err(error.into());
    }
    let table_value = arg_value(ctx, args, 1)?;
    let table = array_from_value(ctx, &table_value)?;
    let col_number = arg_number(ctx, args, 2)?;
    let Some(col_index) = trunc_i64(col_number) else {
        return Err(ExcelError::Value.into());
    };
    if col_index < 1 {
        return Err(ExcelError::Value.into());
    }
    let col_index = col_index as usize - 1;
    if col_index >= table.cols() {
        return Err(ExcelError::Ref.into());
    }
    let range_lookup = arg_bool_or(ctx, args, 3, true)?;
    let first_column: Vec<Value> = (0..table.rows())
        .filter_map(|row| table.get(row, 0).cloned())
        .collect();
    let row = if range_lookup {
        approx_lookup_row(&first_column, &lookup_value)
    } else {
        let mut found = None;
        for (index, candidate) in first_column.iter().enumerate() {
            ctx.consume_fuel(1)?;
            if lookup_equal(&lookup_value, candidate, false)? {
                found = Some(index);
                break;
            }
        }
        found
    };
    let Some(row) = row else {
        return Err(ExcelError::Na.into());
    };
    Ok(table
        .get(row, col_index)
        .cloned()
        .unwrap_or(Value::Error(ExcelError::Ref)))
}

fn fn_hlookup(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let lookup_value = arg_value(ctx, args, 0)?;
    if let Value::Error(error) = lookup_value {
        return Err(error.into());
    }
    let table_value = arg_value(ctx, args, 1)?;
    let table = array_from_value(ctx, &table_value)?;
    let row_number = arg_number(ctx, args, 2)?;
    let Some(row_index) = trunc_i64(row_number) else {
        return Err(ExcelError::Value.into());
    };
    if row_index < 1 {
        return Err(ExcelError::Value.into());
    }
    let row_index = row_index as usize - 1;
    if row_index >= table.rows() {
        return Err(ExcelError::Ref.into());
    }
    let range_lookup = arg_bool_or(ctx, args, 3, true)?;
    let first_row = table.row(0).map(<[Value]>::to_vec).unwrap_or_default();
    let col = if range_lookup {
        approx_lookup_row(&first_row, &lookup_value)
    } else {
        let mut found = None;
        for (index, candidate) in first_row.iter().enumerate() {
            ctx.consume_fuel(1)?;
            if lookup_equal(&lookup_value, candidate, false)? {
                found = Some(index);
                break;
            }
        }
        found
    };
    let Some(col) = col else {
        return Err(ExcelError::Na.into());
    };
    Ok(table
        .get(row_index, col)
        .cloned()
        .unwrap_or(Value::Error(ExcelError::Ref)))
}

fn approx_lookup_index(values: &[Value], lookup: &Value) -> Option<usize> {
    let mut best = None;
    for (index, candidate) in values.iter().enumerate() {
        match compare_lookup(candidate, lookup) {
            Some(Ordering::Equal) => best = Some(index),
            Some(Ordering::Less) => best = Some(index),
            _ => {}
        }
    }
    best
}

fn fn_lookup(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let lookup_value = arg_value(ctx, args, 0)?;
    if let Value::Error(error) = lookup_value {
        return Err(error.into());
    }
    if args.len() == 2 || is_missing_slot(args, 2) {
        let array_value = arg_value(ctx, args, 1)?;
        let array = array_from_value(ctx, &array_value)?;
        if array.cols() > array.rows() {
            let first_row: Vec<Value> = array.row(0).map(<[Value]>::to_vec).unwrap_or_default();
            let Some(col) = approx_lookup_index(&first_row, &lookup_value) else {
                return Err(ExcelError::Na.into());
            };
            Ok(array
                .get(array.rows() - 1, col)
                .cloned()
                .unwrap_or(Value::Error(ExcelError::Na)))
        } else {
            let first_column: Vec<Value> = (0..array.rows())
                .filter_map(|row| array.get(row, 0).cloned())
                .collect();
            let Some(row) = approx_lookup_index(&first_column, &lookup_value) else {
                return Err(ExcelError::Na.into());
            };
            Ok(array
                .get(row, array.cols() - 1)
                .cloned()
                .unwrap_or(Value::Error(ExcelError::Na)))
        }
    } else {
        let lookup_value_array = arg_value(ctx, args, 1)?;
        let lookup_array = array_from_value(ctx, &lookup_value_array)?;
        let result_value_array = arg_value(ctx, args, 2)?;
        let result_array = array_from_value(ctx, &result_value_array)?;
        let (lookup_values, _) = vector_from_array(&lookup_array)?;
        let (result_values, _) = vector_from_array(&result_array)?;
        let Some(index) = approx_lookup_index(&lookup_values, &lookup_value) else {
            return Err(ExcelError::Na.into());
        };
        match result_values.get(index) {
            Some(value) => Ok(value.clone()),
            None => Err(ExcelError::Na.into()),
        }
    }
}
