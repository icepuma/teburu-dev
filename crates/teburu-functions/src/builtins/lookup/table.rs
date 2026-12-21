//! Lookups in a table: `VLOOKUP`, `HLOOKUP` and `LOOKUP`.

use super::{
    Area, Array, CallArg, ExcelError, FunctionContext, FunctionResult, Ordering, Reference, Value,
    arg_bool_or, arg_number, arg_raw, arg_value, clip, compare_lookup, extent, is_missing_slot,
    lookup_equal, trunc_i64, value_into_array, xlookup_reference_value,
};

pub(super) fn fn_vlookup(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    table_lookup(ctx, args, false)
}

pub(super) fn fn_hlookup(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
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
    {
        let offset = table_offset(ctx, args);
        let approximate = arg_bool_or(ctx, args, 3, true);
        return area_lookup(ctx, &lookup, area, horizontal, offset, approximate);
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

/// Searches the first row or column of a range. Uses an index when the table
/// allows it. Reads the complete table before reporting an invalid argument.
fn area_lookup(
    ctx: &mut dyn FunctionContext,
    lookup: &Value,
    declared: &Area,
    horizontal: bool,
    offset: FunctionResult<usize>,
    approximate: FunctionResult<bool>,
) -> FunctionResult<Value> {
    let area = &clip(declared, extent(ctx, declared));
    let axes = |area: &Area| {
        let (rows, cols) = (area.bounds.row_count(), area.bounds.col_count());
        if horizontal {
            (cols as usize, rows as usize)
        } else {
            (rows as usize, cols as usize)
        }
    };
    let (len, _) = axes(area);
    let (declared_len, width) = axes(declared);
    let read = |ctx: &mut dyn FunctionContext, offset: usize, index: usize| {
        let (row, col) = if horizontal {
            (offset, index)
        } else {
            (index, offset)
        };
        xlookup_reference_value(ctx, declared, row as u32, col as u32)
    };
    // Only a blank matches the keys after the last value.
    let blank_end = len < declared_len && *lookup == Value::Empty;
    if let (Ok(offset), Ok(approximate)) = (&offset, &approximate)
        && *offset < width
        && (*approximate || !matches!(lookup, Value::Text(s) if s.contains(['*', '?', '~'])))
        && let Some(i) = ctx.indexed_position(area, horizontal, lookup, *approximate, true)
    {
        let scanned = if *approximate { len } else { (i + 1).min(len) };
        let found = i < len || (blank_end && !approximate);
        // The final cell read charges one step. Include the rest of the table budget here.
        ctx.consume_fuel(area.bounds.cell_count() + scanned as u64 - u64::from(found))?;
        if !found {
            return Err(ExcelError::Na.into());
        }
        return read(ctx, *offset, i);
    }
    let table = ctx.reference_to_array(&Reference::from_areas(vec![area.clone()]))?;
    let offset = offset?;
    if offset >= width {
        return Err(ExcelError::Ref.into());
    }
    let approximate = approximate?;
    let index = match lookup_index(ctx, table_keys(&table, horizontal), lookup, approximate) {
        Err(teburu_calc::FunctionError::Excel(ExcelError::Na)) if blank_end && !approximate => len,
        result => result?,
    };
    let (row, col) = if horizontal {
        (offset, index)
    } else {
        (index, offset)
    };
    Ok(table.get(row, col).cloned().unwrap_or(Value::Empty))
}

fn table_keys(table: &Array, horizontal: bool) -> impl Iterator<Item = &Value> {
    let (keys, stride) = if horizontal {
        (table.row(0).unwrap_or_default(), 1)
    } else {
        (table.values(), table.cols())
    };
    keys.iter().step_by(stride)
}

fn table_result(
    ctx: &mut dyn FunctionContext,
    lookup: &Value,
    table: &Array,
    horizontal: bool,
    offset: usize,
    approximate: bool,
) -> FunctionResult<Value> {
    let index = lookup_index(ctx, table_keys(table, horizontal), lookup, approximate)?;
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

pub(super) fn fn_lookup(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let lookup = arg_value(ctx, args, 0)?;
    if let Value::Error(error) = lookup {
        return Err(error.into());
    }
    let keys = arg_raw(ctx, args, 1)?;
    if is_missing_slot(args, 2) {
        if let Value::Reference(reference) = &keys
            && let Some(area) = reference.single_area()
            && !area.is_single_cell()
        {
            let (rows, cols) = (area.bounds.row_count(), area.bounds.col_count());
            let offset = rows.min(cols) as usize - 1;
            return area_lookup(ctx, &lookup, area, cols > rows, Ok(offset), Ok(true));
        }
        let keys = value_into_array(ctx, keys)?;
        let horizontal = keys.cols() > keys.rows();
        let size = keys.rows().min(keys.cols());
        return table_result(ctx, &lookup, &keys, horizontal, size - 1, true);
    }
    let results = arg_raw(ctx, args, 2)?;
    let (keys, key_axes) = lookup_vector(ctx, keys)?;
    let (results, result_axes) = lookup_vector(ctx, results)?;
    if key_axes.0.min(key_axes.1) != 1 || result_axes.0.min(result_axes.1) != 1 {
        return Err(ExcelError::Na.into());
    }
    let index = lookup_index(ctx, keys.values().iter(), &lookup, true)?;
    match results.values().get(index) {
        Some(value) => Ok(value.clone()),
        None if index < result_axes.0.max(result_axes.1) => Ok(Value::Empty),
        None => Err(ExcelError::Na.into()),
    }
}

/// Copies a range up to its last value. Also returns the original dimensions.
fn lookup_vector(
    ctx: &mut dyn FunctionContext,
    value: Value,
) -> FunctionResult<(Array, (usize, usize))> {
    if let Value::Reference(reference) = &value
        && let Some(area) = reference.single_area()
    {
        let axes = (
            area.bounds.row_count() as usize,
            area.bounds.col_count() as usize,
        );
        let area = clip(area, extent(ctx, area));
        let array = ctx.reference_to_array(&Reference::from_areas(vec![area]))?;
        return Ok((array, axes));
    }
    let array = value_into_array(ctx, value)?;
    let axes = (array.rows(), array.cols());
    Ok((array, axes))
}
