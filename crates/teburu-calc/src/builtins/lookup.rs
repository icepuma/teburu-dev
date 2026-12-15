//! Lookup and reference pilot functions.
//!
//! `INDIRECT` resolves A1-style reference text (cell/range/whole-column/row,
//! sheet-qualified, and defined names referring to references); invalid text
//! yields `#REF!` and R1C1 text (`a1=FALSE`) is intentionally unsupported and
//! yields `#REF!`. `OFFSET` shifts/resizes a single-area reference (non-reference
//! arguments yield `#VALUE!`; out-of-grid or non-positive sizes yield `#REF!`).
//! Both record resolved dynamic references for dependency tracking and bounded
//! tracing. `XMATCH` supports exact, wildcard, next-smaller, next-larger,
//! reverse, and ascending/descending search modes; binary-search modes are
//! approximated with deterministic linear scans (documented unverified parity).

use std::cmp::Ordering;
use std::collections::BTreeSet;

use teburu_core::address::{CellAddr, CellRef, MAX_COLS, MAX_ROWS, RangeRef};
use teburu_core::value::ExcelError;

use crate::error::FunctionResult;
use crate::helpers::value_into_array;
use crate::operators::compare_text;
use crate::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError, Volatility,
};
use crate::value::{Array, Reference, Value};

use super::{
    arg_bool_or, arg_number, arg_number_or, arg_raw, arg_text, arg_value, is_missing_slot, meta,
    register_native, trunc_i64, value_to_array,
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
        meta("MATCH", 2, Some(3), cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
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
    register_native(
        registry,
        meta("XMATCH", 2, Some(4), cat).with_array_behavior(ArrayBehavior::ArrayAware),
        "XMATCH",
        fn_xmatch,
    )?;
    register_native(
        registry,
        meta("INDIRECT", 1, Some(2), cat)
            .with_arg_mode(ArgMode::Value)
            .with_array_behavior(ArrayBehavior::ArrayAware)
            .with_volatility(Volatility::Volatile),
        "INDIRECT",
        fn_indirect,
    )?;
    register_native(
        registry,
        meta("OFFSET", 3, Some(5), cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware)
            .with_volatility(Volatility::Volatile),
        "OFFSET",
        fn_offset,
    )?;
    register_native(
        registry,
        meta("ADDRESS", 2, Some(5), cat).with_array_behavior(ArrayBehavior::ArrayAware),
        "ADDRESS",
        fn_address,
    )?;
    register_native(
        registry,
        meta("AREAS", 1, Some(1), cat).with_arg_mode(ArgMode::Reference),
        "AREAS",
        fn_areas,
    )?;
    register_native(
        registry,
        meta("SHEET", 0, Some(1), cat).with_arg_mode(ArgMode::Reference),
        "SHEET",
        fn_sheet,
    )?;
    register_native(
        registry,
        meta("SHEETS", 0, Some(1), cat).with_arg_mode(ArgMode::Reference),
        "SHEETS",
        fn_sheets,
    )?;
    register_native(
        registry,
        meta("FORMULATEXT", 1, Some(1), cat).with_arg_mode(ArgMode::Reference),
        "FORMULATEXT",
        fn_formulatext,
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
    let match_type = arg_number_or(ctx, args, 2, 1.0)?;
    let Some(match_type) = trunc_i64(match_type) else {
        return Err(ExcelError::Na.into());
    };
    let wildcard = match_type == 0
        && matches!(&lookup_value, Value::Text(text) if text.contains('*') || text.contains('?') || text.contains('~'));
    let array_value = arg_raw(ctx, args, 1)?;
    if let Value::Reference(reference) = &array_value
        && let Some(area) = reference.single_area()
        && (area.bounds.row_count() == 1 || area.bounds.col_count() == 1)
    {
        let rows = area.bounds.row_count() as usize;
        let cols = area.bounds.col_count() as usize;
        let len = rows.saturating_mul(cols);
        ctx.consume_fuel(u64::try_from(len).unwrap_or(u64::MAX))?;
        let horizontal = rows == 1;
        let top = area.bounds.top_left();
        let sheet_id = area.sheet_id.clone();
        let mut best: Option<usize> = None;
        for index in 0..len {
            let offset = u32::try_from(index).unwrap_or(u32::MAX);
            let (row, col) = if horizontal {
                (Some(top.row()), top.col().checked_add(offset))
            } else {
                (top.row().checked_add(offset), Some(top.col()))
            };
            let (Some(row), Some(col)) = (row, col) else {
                return Err(ExcelError::Na.into());
            };
            let Ok(addr) = CellAddr::new(row, col) else {
                return Err(ExcelError::Na.into());
            };
            ctx.consume_fuel(1)?;
            let candidate = ctx.cell_value(&sheet_id, addr)?;
            match match_type {
                0 => {
                    if lookup_equal(&lookup_value, &candidate, wildcard)? {
                        return Ok(Value::Number((index + 1) as f64));
                    }
                }
                1 => {
                    if let Some(Ordering::Equal | Ordering::Less) =
                        compare_lookup(&candidate, &lookup_value)
                    {
                        best = Some(index);
                    }
                }
                -1 => {
                    if let Some(Ordering::Equal | Ordering::Greater) =
                        compare_lookup(&candidate, &lookup_value)
                    {
                        best = Some(index);
                    }
                }
                _ => return Err(ExcelError::Na.into()),
            }
        }
        return match match_type {
            0 => Err(ExcelError::Na.into()),
            _ => match best {
                Some(index) => Ok(Value::Number((index + 1) as f64)),
                None => Err(ExcelError::Na.into()),
            },
        };
    }
    let array = value_into_array(ctx, array_value)?;
    if array.rows() != 1 && array.cols() != 1 {
        return Err(ExcelError::Na.into());
    }
    let values = array.values();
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
                if let Some(Ordering::Equal | Ordering::Less) =
                    compare_lookup(candidate, &lookup_value)
                {
                    best = Some(index);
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
                if let Some(Ordering::Equal | Ordering::Greater) =
                    compare_lookup(candidate, &lookup_value)
                {
                    best = Some(index);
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

struct XlookupSearchOptions {
    match_mode: i64,
    search_mode: i64,
    wildcard: bool,
    exact_only: bool,
}

fn xlookup_find_index(
    ctx: &mut dyn FunctionContext,
    lookup_value: &Value,
    len: usize,
    options: &XlookupSearchOptions,
    mut candidate_at: impl FnMut(&mut dyn FunctionContext, usize) -> FunctionResult<Value>,
) -> FunctionResult<Option<usize>> {
    let mut found: Option<usize> = None;
    let mut best_smaller: Option<(usize, Value)> = None;
    let mut best_larger: Option<(usize, Value)> = None;
    let forward = options.search_mode == 1;
    for step in 0..len {
        let index = if forward { step } else { len - 1 - step };
        ctx.consume_fuel(1)?;
        let candidate = candidate_at(ctx, index)?;
        if lookup_equal(lookup_value, &candidate, options.wildcard)? {
            found = Some(index);
            break;
        }
        if !options.exact_only
            && let Some(ordering) = compare_lookup(&candidate, lookup_value)
        {
            match ordering {
                Ordering::Less => {
                    if best_smaller
                        .as_ref()
                        .and_then(|(_, current)| compare_lookup(&candidate, current))
                        == Some(Ordering::Greater)
                        || best_smaller.is_none()
                    {
                        best_smaller = Some((index, candidate));
                    }
                }
                Ordering::Greater => {
                    if best_larger
                        .as_ref()
                        .and_then(|(_, current)| compare_lookup(&candidate, current))
                        == Some(Ordering::Less)
                        || best_larger.is_none()
                    {
                        best_larger = Some((index, candidate));
                    }
                }
                Ordering::Equal => {}
            }
        }
    }
    Ok(if let Some(index) = found {
        Some(index)
    } else if options.match_mode == -1 {
        best_smaller.map(|(index, _)| index)
    } else if options.match_mode == 1 {
        best_larger.map(|(index, _)| index)
    } else {
        None
    })
}

fn xlookup_reference_value(
    ctx: &mut dyn FunctionContext,
    area: &crate::value::Area,
    row_offset: u32,
    col_offset: u32,
) -> FunctionResult<Value> {
    let top = area.bounds.top_left();
    let Some(row) = top.row().checked_add(row_offset) else {
        return Ok(Value::Error(ExcelError::Ref));
    };
    let Some(col) = top.col().checked_add(col_offset) else {
        return Ok(Value::Error(ExcelError::Ref));
    };
    let Ok(addr) = CellAddr::new(row, col) else {
        return Ok(Value::Error(ExcelError::Ref));
    };
    Ok(ctx.cell_value(&area.sheet_id, addr)?)
}

fn xlookup_reference_fast_path(
    ctx: &mut dyn FunctionContext,
    lookup_value: &Value,
    lookup_area: &crate::value::Area,
    return_area: &crate::value::Area,
    options: &XlookupSearchOptions,
) -> FunctionResult<Option<Value>> {
    let rows = lookup_area.bounds.row_count() as usize;
    let cols = lookup_area.bounds.col_count() as usize;
    if rows != 1 && cols != 1 {
        return Ok(None);
    }
    let horizontal = rows == 1;
    let len = rows.saturating_mul(cols);
    let lookup_sheet = lookup_area.sheet_id.clone();
    let top = lookup_area.bounds.top_left();
    let index = xlookup_find_index(ctx, lookup_value, len, options, |ctx, index| {
        let (row_offset, col_offset) = if horizontal {
            (0, u32::try_from(index).unwrap_or(u32::MAX))
        } else {
            (u32::try_from(index).unwrap_or(u32::MAX), 0)
        };
        let Some(row) = top.row().checked_add(row_offset) else {
            return Ok(Value::Error(ExcelError::Ref));
        };
        let Some(col) = top.col().checked_add(col_offset) else {
            return Ok(Value::Error(ExcelError::Ref));
        };
        let Ok(addr) = CellAddr::new(row, col) else {
            return Ok(Value::Error(ExcelError::Ref));
        };
        Ok(ctx.cell_value(&lookup_sheet, addr)?)
    })?;
    let Some(index) = index else {
        return Ok(None);
    };
    let ret_rows = return_area.bounds.row_count() as usize;
    let ret_cols = return_area.bounds.col_count() as usize;
    let index_u32 = u32::try_from(index).unwrap_or(u32::MAX);
    if ret_rows == 1 && ret_cols == 1 {
        return Ok(Some(xlookup_reference_value(ctx, return_area, 0, 0)?));
    }
    if horizontal {
        if ret_cols != len {
            return Ok(Some(Value::Error(ExcelError::Value)));
        }
        if ret_rows == 1 {
            let value = xlookup_reference_value(ctx, return_area, 0, index_u32)?;
            return Ok(Some(value));
        }
        let mut column = Vec::with_capacity(ret_rows);
        for row in 0..ret_rows {
            column.push(xlookup_reference_value(
                ctx,
                return_area,
                u32::try_from(row).unwrap_or(u32::MAX),
                index_u32,
            )?);
        }
        let array = ctx.make_array(ret_rows, 1, column)?;
        Ok(Some(Value::Array(array)))
    } else {
        if ret_rows != len {
            return Ok(Some(Value::Error(ExcelError::Value)));
        }
        if ret_cols == 1 {
            let value = xlookup_reference_value(ctx, return_area, index_u32, 0)?;
            return Ok(Some(value));
        }
        let mut row_values = Vec::with_capacity(ret_cols);
        for col in 0..ret_cols {
            row_values.push(xlookup_reference_value(
                ctx,
                return_area,
                index_u32,
                u32::try_from(col).unwrap_or(u32::MAX),
            )?);
        }
        let array = ctx.make_array(1, ret_cols, row_values)?;
        Ok(Some(Value::Array(array)))
    }
}

fn fn_xlookup(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let lookup_value = arg_value(ctx, args, 0)?;
    if let Value::Error(error) = lookup_value {
        return Err(error.into());
    }
    let match_mode = trunc_i64(arg_number_or(ctx, args, 4, 0.0)?).ok_or(ExcelError::Value)?;
    let search_mode = trunc_i64(arg_number_or(ctx, args, 5, 1.0)?).ok_or(ExcelError::Value)?;
    if !matches!(match_mode, -1..=2) || !matches!(search_mode, 1 | -1) {
        return Err(ExcelError::Value.into());
    }
    let options = XlookupSearchOptions {
        match_mode,
        search_mode,
        wildcard: match_mode == 2,
        exact_only: match_mode == 0 || match_mode == 2,
    };
    let lookup_raw = arg_raw(ctx, args, 1)?;
    let return_raw = arg_raw(ctx, args, 2)?;
    if let (Value::Reference(lookup_reference), Value::Reference(return_reference)) =
        (&lookup_raw, &return_raw)
        && let (Some(lookup_area), Some(return_area)) = (
            lookup_reference.single_area(),
            return_reference.single_area(),
        )
        && (lookup_area.bounds.row_count() == 1 || lookup_area.bounds.col_count() == 1)
    {
        let rows = lookup_area.bounds.row_count() as usize;
        let cols = lookup_area.bounds.col_count() as usize;
        ctx.consume_fuel(u64::try_from(rows.saturating_mul(cols)).unwrap_or(u64::MAX))?;
        if let Some(value) =
            xlookup_reference_fast_path(ctx, &lookup_value, lookup_area, return_area, &options)?
        {
            return Ok(value);
        }
    }
    let lookup_array = value_into_array(ctx, lookup_raw)?;
    let horizontal = if lookup_array.rows() == 1 {
        true
    } else if lookup_array.cols() == 1 {
        false
    } else {
        return Err(ExcelError::Na.into());
    };
    let lookup_values = lookup_array.values();
    let return_array = value_into_array(ctx, return_raw)?;
    let index = xlookup_find_index(
        ctx,
        &lookup_value,
        lookup_values.len(),
        &options,
        |_, index| Ok(lookup_values[index].clone()),
    )?;
    let Some(index) = index else {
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
        if let Some(Ordering::Equal | Ordering::Less) = compare_lookup(candidate, lookup) {
            best = Some(index);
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
        if let Some(Ordering::Equal | Ordering::Less) = compare_lookup(candidate, lookup) {
            best = Some(index);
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

fn fn_xmatch(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let lookup_value = arg_value(ctx, args, 0)?;
    if let Value::Error(error) = lookup_value {
        return Err(error.into());
    }
    let lookup_raw = arg_value(ctx, args, 1)?;
    let lookup_array = array_from_value(ctx, &lookup_raw)?;
    if lookup_array.rows() > 1 && lookup_array.cols() > 1 {
        return Err(ExcelError::Value.into());
    }
    let (lookup_values, _) = vector_from_array(&lookup_array)?;
    let match_mode = trunc_i64(arg_number_or(ctx, args, 2, 0.0)?).ok_or(ExcelError::Value)?;
    let search_mode = trunc_i64(arg_number_or(ctx, args, 3, 1.0)?).ok_or(ExcelError::Value)?;
    if !matches!(match_mode, -1..=2) || !matches!(search_mode, -2 | -1 | 1 | 2) {
        return Err(ExcelError::Value.into());
    }
    let wildcard = match_mode == 2;
    let exact_only = match_mode == 0 || match_mode == 2;
    let reverse = search_mode == -1 || search_mode == -2;
    let mut found: Option<usize> = None;
    let mut best_smaller: Option<(usize, Value)> = None;
    let mut best_larger: Option<(usize, Value)> = None;
    let indices: Vec<usize> = if reverse {
        (0..lookup_values.len()).rev().collect()
    } else {
        (0..lookup_values.len()).collect()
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
            None => return Err(ExcelError::Na.into()),
        }
    } else if match_mode == 1 {
        match best_larger {
            Some((index, _)) => index,
            None => return Err(ExcelError::Na.into()),
        }
    } else {
        return Err(ExcelError::Na.into());
    };
    Ok(Value::Number((index + 1) as f64))
}

fn fn_indirect(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let raw_text = arg_value(ctx, args, 0)?;
    if let Value::Error(error) = raw_text {
        return Err(error.into());
    }
    let locale = ctx.locale().clone();
    let text = crate::coerce::coerce_to_text(&raw_text, &locale)?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(ExcelError::Ref.into());
    }
    let a1 = arg_bool_or(ctx, args, 1, true)?;
    if !a1 {
        // R1C1 reference text is intentionally outside this parser slice.
        return Err(ExcelError::Ref.into());
    }
    let resolved = ctx.resolve_reference_text(trimmed)?;
    match resolved {
        Value::Reference(reference) => {
            ctx.record_dynamic_reference("INDIRECT", &reference);
            Ok(Value::Reference(reference))
        }
        Value::Error(error) => Err(error.into()),
        _ => Err(ExcelError::Ref.into()),
    }
}

fn fn_offset(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let raw_reference = arg_raw(ctx, args, 0)?;
    if let Value::Error(error) = raw_reference {
        return Err(error.into());
    }
    let Value::Reference(reference) = raw_reference else {
        return Err(ExcelError::Value.into());
    };
    let Some(base) = reference.single_area() else {
        return Err(ExcelError::Value.into());
    };
    let row_offset = trunc_i64(arg_number(ctx, args, 1)?).ok_or(ExcelError::Value)?;
    let col_offset = trunc_i64(arg_number(ctx, args, 2)?).ok_or(ExcelError::Value)?;
    let base_rows = i64::from(base.bounds.row_count());
    let base_cols = i64::from(base.bounds.col_count());
    let height = if is_missing_slot(args, 3) {
        base_rows
    } else {
        trunc_i64(arg_number(ctx, args, 3)?).ok_or(ExcelError::Value)?
    };
    let width = if is_missing_slot(args, 4) {
        base_cols
    } else {
        trunc_i64(arg_number(ctx, args, 4)?).ok_or(ExcelError::Value)?
    };
    if height <= 0 || width <= 0 {
        return Err(ExcelError::Ref.into());
    }
    let top_row = i128::from(base.top_left().row()) + i128::from(row_offset);
    let left_col = i128::from(base.top_left().col()) + i128::from(col_offset);
    let bottom_row = top_row + i128::from(height) - 1;
    let right_col = left_col + i128::from(width) - 1;
    if top_row < 1
        || left_col < 1
        || bottom_row > i128::from(MAX_ROWS)
        || right_col > i128::from(MAX_COLS)
    {
        return Err(ExcelError::Ref.into());
    }
    let top_row = u32::try_from(top_row).map_err(|_| ExcelError::Ref)?;
    let left_col = u32::try_from(left_col).map_err(|_| ExcelError::Ref)?;
    let bottom_row = u32::try_from(bottom_row).map_err(|_| ExcelError::Ref)?;
    let right_col = u32::try_from(right_col).map_err(|_| ExcelError::Ref)?;
    let top = CellAddr::new(top_row, left_col).map_err(|_| ExcelError::Ref)?;
    let bottom = CellAddr::new(bottom_row, right_col).map_err(|_| ExcelError::Ref)?;
    let bounds = if top == bottom {
        RangeRef::single(CellRef::new(top))
    } else {
        RangeRef::from_addrs(top, bottom).map_err(|_| ExcelError::Ref)?
    };
    let result = Reference::single(base.sheet_id.clone(), base.sheet_name.clone(), bounds);
    ctx.record_dynamic_reference("OFFSET", &result);
    Ok(Value::Reference(result))
}

fn sheet_needs_quotes(sheet: &str) -> bool {
    let mut chars = sheet.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if first.is_ascii_digit() {
        return true;
    }
    if !(first.is_ascii_alphabetic() || first == '_') {
        return true;
    }
    !sheet
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '.')
}

fn quote_sheet_name(sheet: &str) -> String {
    if !sheet_needs_quotes(sheet) {
        return sheet.to_owned();
    }
    let quote = '\'';
    let mut result = String::with_capacity(sheet.len() + 2);
    result.push(quote);
    for ch in sheet.chars() {
        if ch == quote {
            result.push(quote);
        }
        result.push(ch);
    }
    result.push(quote);
    result
}

fn fn_address(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let row_number = arg_number(ctx, args, 0)?;
    let column_number = arg_number(ctx, args, 1)?;
    let abs_number = arg_number_or(ctx, args, 2, 1.0)?;
    let a1 = arg_bool_or(ctx, args, 3, true)?;
    let Some(row) = trunc_i64(row_number) else {
        return Err(ExcelError::Value.into());
    };
    let Some(col) = trunc_i64(column_number) else {
        return Err(ExcelError::Value.into());
    };
    let Some(abs_num) = trunc_i64(abs_number) else {
        return Err(ExcelError::Value.into());
    };
    if !(1..=i64::from(MAX_ROWS)).contains(&row)
        || !(1..=i64::from(MAX_COLS)).contains(&col)
        || !(1..=4).contains(&abs_num)
    {
        return Err(ExcelError::Value.into());
    }
    let row = u32::try_from(row).map_err(|_| ExcelError::Value)?;
    let col = u32::try_from(col).map_err(|_| ExcelError::Value)?;
    let addr = CellAddr::new(row, col).map_err(|_| ExcelError::Value)?;
    let row_absolute = abs_num == 1 || abs_num == 2;
    let col_absolute = abs_num == 1 || abs_num == 3;
    let address = if a1 {
        CellRef::with_absolute(addr, col_absolute, row_absolute).to_a1()
    } else {
        let row_part = if row_absolute {
            format!("R{row}")
        } else {
            format!("R[{row}]")
        };
        let col_part = if col_absolute {
            format!("C{col}")
        } else {
            format!("C[{col}]")
        };
        format!("{row_part}{col_part}")
    };
    let result = if args.len() > 4 && !is_missing_slot(args, 4) {
        let sheet = arg_text(ctx, args, 4)?;
        if sheet.is_empty() {
            address
        } else {
            format!("{}!{}", quote_sheet_name(&sheet), address)
        }
    } else {
        address
    };
    Ok(Value::Text(result))
}

fn fn_areas(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let raw = arg_raw(ctx, args, 0)?;
    match raw {
        Value::Error(error) => Err(error.into()),
        Value::Reference(reference) => {
            if reference.is_empty() {
                Err(ExcelError::Ref.into())
            } else {
                Ok(Value::Number(reference.areas().len() as f64))
            }
        }
        _ => Err(ExcelError::Value.into()),
    }
}

fn sheet_position(
    ctx: &dyn FunctionContext,
    sheet_id: &teburu_core::ids::SheetId,
) -> Option<usize> {
    ctx.workbook()
        .sheets()
        .iter()
        .position(|sheet| sheet.id() == sheet_id)
        .map(|index| index + 1)
}

fn fn_sheet(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    if args.is_empty() || is_missing_slot(args, 0) {
        return match sheet_position(ctx, ctx.current_sheet_id()) {
            Some(position) => Ok(Value::Number(position as f64)),
            None => Err(ExcelError::Ref.into()),
        };
    }
    let raw = arg_raw(ctx, args, 0)?;
    match raw {
        Value::Error(error) => Err(error.into()),
        Value::Reference(reference) => {
            let Some(area) = reference.first_area() else {
                return Err(ExcelError::Ref.into());
            };
            match sheet_position(ctx, &area.sheet_id) {
                Some(position) => Ok(Value::Number(position as f64)),
                None => Err(ExcelError::Ref.into()),
            }
        }
        Value::Text(name) => {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                return Err(ExcelError::Value.into());
            }
            match ctx
                .workbook()
                .sheets()
                .iter()
                .position(|sheet| sheet.name().as_str().eq_ignore_ascii_case(trimmed))
            {
                Some(index) => Ok(Value::Number((index + 1) as f64)),
                None => Err(ExcelError::Na.into()),
            }
        }
        Value::Empty | Value::Missing => match sheet_position(ctx, ctx.current_sheet_id()) {
            Some(position) => Ok(Value::Number(position as f64)),
            None => Err(ExcelError::Ref.into()),
        },
        _ => Err(ExcelError::Value.into()),
    }
}

fn fn_sheets(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    if args.is_empty() || is_missing_slot(args, 0) {
        return Ok(Value::Number(ctx.workbook().sheets().len() as f64));
    }
    let raw = arg_raw(ctx, args, 0)?;
    match raw {
        Value::Error(error) => Err(error.into()),
        Value::Reference(reference) => {
            if reference.is_empty() {
                return Err(ExcelError::Ref.into());
            }
            let mut sheets = BTreeSet::new();
            for area in reference.areas() {
                sheets.insert(area.sheet_id.clone());
            }
            Ok(Value::Number(sheets.len() as f64))
        }
        _ => Err(ExcelError::Value.into()),
    }
}

fn fn_formulatext(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let raw = arg_raw(ctx, args, 0)?;
    match raw {
        Value::Error(error) => Err(error.into()),
        Value::Reference(reference) => {
            let Some(area) = reference.single_area() else {
                return Err(ExcelError::Value.into());
            };
            let addr = area.top_left();
            match ctx.formula_text(&area.sheet_id, addr) {
                Some(text) => Ok(Value::Text(text)),
                None => Err(ExcelError::Na.into()),
            }
        }
        _ => Err(ExcelError::Value.into()),
    }
}
