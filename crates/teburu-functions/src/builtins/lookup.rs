//! Lookup and reference pilot functions.
//!
//! `INDIRECT` resolves A1-style reference text (cell/range/whole-column/row,
//! sheet-qualified, and defined names referring to references); invalid text
//! yields `#REF!` and R1C1 text (`a1=FALSE`) is intentionally unsupported and
//! yields `#REF!`. `OFFSET` shifts/resizes a single-area reference (non-reference
//! arguments yield `#VALUE!`; out-of-grid or non-positive sizes yield `#REF!`).
//! Both record resolved dynamic references for dependency tracking and bounded
//! tracing. XMATCH and XLOOKUP use binary search on sorted vectors.
//! Wildcards and incomparable probes require a directional scan.

mod references;

use references::{
    fn_address, fn_areas, fn_formulatext, fn_indirect, fn_offset, fn_sheet, fn_sheets,
};

use std::cmp::Ordering;
use std::collections::BTreeSet;

use teburu_core::address::{CellAddr, CellRef, MAX_COLS, MAX_ROWS, RangeRef};
use teburu_core::value::ExcelError;

use teburu_calc::error::FunctionResult;
use teburu_calc::operators::compare_text;
use teburu_calc::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError, Volatility,
};
use teburu_calc::value::{Array, Reference, Value};

use super::{meta, register_native};
use teburu_calc::criteria::wildcard_match;
use teburu_calc::helpers::{
    arg_bool_or, arg_number, arg_number_or, arg_raw, arg_text, arg_value, is_missing_slot,
    trunc_i64, value_into_array, value_to_array,
};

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
        meta("XMATCH", 2, Some(4), cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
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
    let index_number = teburu_calc::coerce::coerce_to_number(&index_value, &locale)?;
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
    let raw_array = arg_raw(ctx, args, 0)?;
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
        if !wildcard
            && matches!(match_type, 0 | 1)
            && let Some(i) =
                ctx.indexed_position(area, horizontal, &lookup_value, match_type == 1, false)
        {
            ctx.consume_fuel(
                2 * if match_type == 1 {
                    len
                } else {
                    (i + 1).min(len)
                } as u64,
            )?;
            return if i < len {
                Ok(Value::Number((i + 1) as f64))
            } else {
                Err(ExcelError::Na.into())
            };
        }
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

struct SearchOptions {
    match_mode: i64,
    search_mode: i64,
}

fn search_options(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    slot: usize,
) -> FunctionResult<SearchOptions> {
    let match_mode = trunc_i64(arg_number_or(ctx, args, slot, 0.0)?).ok_or(ExcelError::Value)?;
    let search_mode =
        trunc_i64(arg_number_or(ctx, args, slot + 1, 1.0)?).ok_or(ExcelError::Value)?;
    if !matches!(match_mode, -1..=2) || !matches!(search_mode, -2 | -1 | 1 | 2) {
        return Err(ExcelError::Value.into());
    }
    Ok(SearchOptions {
        match_mode,
        search_mode,
    })
}

fn xlookup_find_index(
    ctx: &mut dyn FunctionContext,
    lookup_value: &Value,
    len: usize,
    options: &SearchOptions,
    mut candidate_at: impl FnMut(&mut dyn FunctionContext, usize) -> FunctionResult<Value>,
) -> FunctionResult<Option<usize>> {
    // Traverse descending input from the end so binary search always sees ascending keys.
    let position = |step| {
        if options.search_mode > 0 {
            step
        } else {
            len - 1 - step
        }
    };
    let wildcard = options.match_mode == 2;
    if options.search_mode.abs() == 2 && !wildcard {
        let (mut low, mut high) = (0, len);
        let mut exact = None;
        while low < high {
            let mid = low + (high - low) / 2;
            ctx.consume_fuel(1)?;
            let candidate = candidate_at(ctx, position(mid))?;
            match compare_lookup(&candidate, lookup_value) {
                Some(Ordering::Less) => low = mid + 1,
                Some(Ordering::Equal) => {
                    exact = Some(position(mid));
                    high = mid;
                }
                Some(Ordering::Greater) => high = mid,
                // Mixed types have no common ordering. Restart in the requested direction.
                None => break,
            }
        }
        if low == high {
            return Ok(exact.or_else(|| match options.match_mode {
                -1 => low.checked_sub(1).map(position),
                1 if low < len => Some(position(low)),
                _ => None,
            }));
        }
    }

    let wanted = options.match_mode.cmp(&0);
    let mut best: Option<(usize, Value)> = None;
    for step in 0..len {
        let index = position(step);
        ctx.consume_fuel(1)?;
        let candidate = candidate_at(ctx, index)?;
        if lookup_equal(lookup_value, &candidate, wildcard)? {
            return Ok(Some(index));
        }
        if !wildcard
            && wanted != Ordering::Equal
            && compare_lookup(&candidate, lookup_value) == Some(wanted)
            && best
                .as_ref()
                .is_none_or(|(_, current)| compare_lookup(current, &candidate) == Some(wanted))
        {
            best = Some((index, candidate));
        }
    }
    Ok(best.map(|(index, _)| index))
}

fn xlookup_reference_value(
    ctx: &mut dyn FunctionContext,
    area: &teburu_calc::value::Area,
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

fn search_area(
    ctx: &mut dyn FunctionContext,
    lookup_value: &Value,
    area: &teburu_calc::value::Area,
    options: &SearchOptions,
) -> FunctionResult<Option<usize>> {
    let rows = area.bounds.row_count();
    let cols = area.bounds.col_count();
    if rows != 1 && cols != 1 {
        return Err(ExcelError::Value.into());
    }
    if options.search_mode == 1
        && options.match_mode == 0
        && let Some(i) = ctx.indexed_position(area, rows == 1, lookup_value, false, false)
    {
        let len = rows.max(cols) as usize;
        ctx.consume_fuel(2 * (i + 1).min(len) as u64)?;
        return Ok((i < len).then_some(i));
    }
    xlookup_find_index(
        ctx,
        lookup_value,
        rows.max(cols) as usize,
        options,
        |ctx, index| {
            let offset = u32::try_from(index).map_err(|_| ExcelError::Ref)?;
            let (row, col) = if rows == 1 { (0, offset) } else { (offset, 0) };
            xlookup_reference_value(ctx, area, row, col)
        },
    )
}

fn xlookup_reference_result(
    ctx: &mut dyn FunctionContext,
    return_area: &teburu_calc::value::Area,
    horizontal: bool,
    len: usize,
    index: usize,
) -> FunctionResult<Value> {
    let ret_rows = return_area.bounds.row_count() as usize;
    let ret_cols = return_area.bounds.col_count() as usize;
    let index_u32 = u32::try_from(index).unwrap_or(u32::MAX);
    if ret_rows == 1 && ret_cols == 1 {
        return xlookup_reference_value(ctx, return_area, 0, 0);
    }
    let (keys, count) = if horizontal {
        (ret_cols, ret_rows)
    } else {
        (ret_rows, ret_cols)
    };
    if keys != len {
        return Err(ExcelError::Value.into());
    }
    let read = |ctx: &mut dyn FunctionContext, offset| {
        let (row, col) = if horizontal {
            (offset, index_u32)
        } else {
            (index_u32, offset)
        };
        xlookup_reference_value(ctx, return_area, row, col)
    };
    if count == 1 {
        return read(ctx, 0);
    }
    let cells = count as u64;
    let limit = ctx.max_array_cells();
    if cells > limit {
        return Err(teburu_calc::EvalError::ArrayLimitExceeded { cells, limit }.into());
    }
    ctx.consume_fuel(cells)?;
    let mut values = Vec::with_capacity(count);
    for offset in 0..count {
        values.push(read(
            ctx,
            u32::try_from(offset).map_err(|_| ExcelError::Ref)?,
        )?);
    }
    let (rows, cols) = if horizontal { (count, 1) } else { (1, count) };
    Ok(Value::Array(ctx.make_array(rows, cols, values)?))
}

fn fn_xlookup(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let lookup_value = arg_value(ctx, args, 0)?;
    if let Value::Error(error) = lookup_value {
        return Err(error.into());
    }
    let options = search_options(ctx, args, 4)?;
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
        let Some(index) = search_area(ctx, &lookup_value, lookup_area, &options)? else {
            return xlookup_not_found(ctx, args);
        };
        let rows = lookup_area.bounds.row_count();
        let cols = lookup_area.bounds.col_count();
        return xlookup_reference_result(
            ctx,
            return_area,
            rows == 1,
            rows.max(cols) as usize,
            index,
        );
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

fn fn_vlookup(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    table_lookup(ctx, args, false)
}

fn fn_hlookup(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    table_lookup(ctx, args, true)
}

fn table_offset(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<usize> {
    let number = trunc_i64(arg_number(ctx, args, 2)?)
        .filter(|n| *n >= 1)
        .ok_or(ExcelError::Value)?;
    Ok(usize::try_from(number - 1).map_err(|_| ExcelError::Ref)?)
}

fn table_lookup(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    horizontal: bool,
) -> FunctionResult<Value> {
    let lookup = arg_value(ctx, args, 0)?;
    if let Value::Error(error) = lookup {
        return Err(error.into());
    }
    let raw = arg_raw(ctx, args, 1)?;
    if let Value::Reference(reference) = &raw
        && let Some(area) = reference.single_area()
        && !area.is_single_cell()
        && let Ok(offset) = table_offset(ctx, args)
        && let Ok(approximate) = arg_bool_or(ctx, args, 3, true)
        && (approximate || !matches!(&lookup,Value::Text(s) if s.contains(['*','?','~'])))
    {
        let rows = area.bounds.row_count() as usize;
        let cols = area.bounds.col_count() as usize;
        let (len, width) = if horizontal {
            (cols, rows)
        } else {
            (rows, cols)
        };
        if offset < width
            && let Some(i) = ctx.indexed_position(area, horizontal, &lookup, approximate, true)
        {
            let scanned = if approximate { len } else { (i + 1).min(len) };
            // The final cell read charges one step. Include the rest of the table budget here.
            ctx.consume_fuel(area.bounds.cell_count() + scanned as u64 - u64::from(i < len))?;
            if i == len {
                return Err(ExcelError::Na.into());
            }
            let (r, c) = if horizontal { (offset, i) } else { (i, offset) };
            return xlookup_reference_value(ctx, area, r as u32, c as u32);
        }
    }
    let table = value_into_array(ctx, raw)?;
    let offset = table_offset(ctx, args)?;
    if offset
        >= if horizontal {
            table.rows()
        } else {
            table.cols()
        }
    {
        return Err(ExcelError::Ref.into());
    }
    let approximate = arg_bool_or(ctx, args, 3, true)?;
    table_result(ctx, &lookup, &table, horizontal, offset, approximate)
}

fn table_result(
    ctx: &mut dyn FunctionContext,
    lookup: &Value,
    table: &Array,
    horizontal: bool,
    offset: usize,
    approximate: bool,
) -> FunctionResult<Value> {
    let (keys, stride) = if horizontal {
        (table.row(0).unwrap_or_default(), 1)
    } else {
        (table.values(), table.cols())
    };
    let index = lookup_index(ctx, keys.iter().step_by(stride), lookup, approximate)?;
    let (row, col) = if horizontal {
        (offset, index)
    } else {
        (index, offset)
    };
    table.get(row, col).cloned().ok_or(ExcelError::Ref.into())
}

fn lookup_index<'a>(
    ctx: &mut dyn FunctionContext,
    keys: impl Iterator<Item = &'a Value>,
    lookup: &Value,
    approximate: bool,
) -> FunctionResult<usize> {
    let mut best = None;
    for (index, candidate) in keys.enumerate() {
        ctx.consume_fuel(1)?;
        if approximate {
            if matches!(
                compare_lookup(candidate, lookup),
                Some(Ordering::Equal | Ordering::Less)
            ) {
                best = Some(index);
            }
        } else if lookup_equal(lookup, candidate, true)? {
            return Ok(index);
        }
    }
    best.ok_or(ExcelError::Na.into())
}

fn fn_lookup(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let lookup = arg_value(ctx, args, 0)?;
    if let Value::Error(error) = lookup {
        return Err(error.into());
    }
    let raw = arg_value(ctx, args, 1)?;
    let keys = value_into_array(ctx, raw)?;
    if is_missing_slot(args, 2) {
        let horizontal = keys.cols() > keys.rows();
        let size = keys.rows().min(keys.cols());
        return table_result(ctx, &lookup, &keys, horizontal, size - 1, true);
    }
    let raw = arg_value(ctx, args, 2)?;
    let results = value_into_array(ctx, raw)?;
    if keys.rows().min(keys.cols()) != 1 || results.rows().min(results.cols()) != 1 {
        return Err(ExcelError::Na.into());
    }
    let index = lookup_index(ctx, keys.values().iter(), &lookup, true)?;
    results
        .values()
        .get(index)
        .cloned()
        .ok_or(ExcelError::Na.into())
}

fn fn_xmatch(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let lookup_value = arg_value(ctx, args, 0)?;
    if let Value::Error(error) = lookup_value {
        return Err(error.into());
    }
    let raw = arg_raw(ctx, args, 1)?;
    let options = search_options(ctx, args, 2)?;
    let index = if let Value::Reference(reference) = &raw {
        let area = reference.single_area().ok_or(ExcelError::Value)?;
        search_area(ctx, &lookup_value, area, &options)?
    } else {
        let array = value_into_array(ctx, raw)?;
        if array.rows() != 1 && array.cols() != 1 {
            return Err(ExcelError::Value.into());
        }
        let values = array.values();
        xlookup_find_index(ctx, &lookup_value, values.len(), &options, |_, i| {
            Ok(values[i].clone())
        })?
    }
    .ok_or(ExcelError::Na)?;
    Ok(Value::Number((index + 1) as f64))
}
