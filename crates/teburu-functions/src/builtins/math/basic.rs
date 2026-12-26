use super::{
    Array, CallArg, ExcelError, FunctionContext, FunctionResult, RoundMode, Value, arg_number,
    arg_number_or, arg_raw, arg_value, coerce_to_number, criteria_arg, is_missing_slot,
    lift_unary_with_fuel, number_value, reference_populated_values,
};
use crate::builtins::extent::{aligned_arrays, common_extent};

pub(super) fn collect_aggregate_numbers(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Vec<f64>> {
    let mut numbers = Vec::new();
    for index in 0..args.len() {
        if is_missing_slot(args, index) {
            continue;
        }
        let raw = arg_raw(ctx, args, index)?;
        match raw {
            Value::Reference(reference) => {
                let values = reference_populated_values(ctx, &reference)?;
                for cell in values {
                    match cell {
                        Value::Error(error) => return Err(error.into()),
                        Value::Number(number) => numbers.push(number),
                        _ => {}
                    }
                }
            }
            Value::Array(array) => {
                let locale = ctx.locale().clone();
                for cell in array.values() {
                    match cell {
                        Value::Error(error) => return Err((*error).into()),
                        Value::Number(number) => numbers.push(*number),
                        Value::Bool(boolean) => numbers.push(if *boolean { 1.0 } else { 0.0 }),
                        Value::Text(_) => {
                            let coerced = coerce_to_number(cell, &locale)?;
                            numbers.push(coerced);
                        }
                        Value::Empty | Value::Missing => {}
                        Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => {
                            return Err(ExcelError::Value.into());
                        }
                    }
                }
            }
            Value::Number(number) => numbers.push(number),
            Value::Bool(boolean) => numbers.push(if boolean { 1.0 } else { 0.0 }),
            Value::Text(_) => {
                let locale = ctx.locale().clone();
                let coerced = coerce_to_number(&raw, &locale)?;
                numbers.push(coerced);
            }
            Value::Empty | Value::Missing => {}
            Value::Error(error) => return Err(error.into()),
            Value::Lambda(_) => return Err(ExcelError::Value.into()),
        }
    }
    Ok(numbers)
}

pub(super) fn fn_sum(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    if let [CallArg::Value(Value::Reference(reference))] = args
        && let Some(sum) = ctx.stored_sum(reference)?
    {
        return Ok(number_value(sum));
    }
    let numbers = collect_aggregate_numbers(ctx, args)?;
    let sum = numbers.into_iter().sum::<f64>();
    Ok(number_value(sum))
}

pub(super) fn fn_product(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let numbers = collect_aggregate_numbers(ctx, args)?;
    if numbers.is_empty() {
        return Ok(Value::Number(0.0));
    }
    let product = numbers.into_iter().product::<f64>();
    Ok(number_value(product))
}

pub(super) fn fn_abs(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary_with_fuel(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => number_value(number.abs()),
            Err(error) => Value::Error(error),
        },
    })
}

pub(super) fn fn_sign(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary_with_fuel(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => {
                let sign = if number > 0.0 {
                    1.0
                } else if number < 0.0 {
                    -1.0
                } else {
                    0.0
                };
                Value::Number(sign)
            }
            Err(error) => Value::Error(error),
        },
    })
}

pub(super) fn fn_int(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary_with_fuel(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => number_value(number.floor()),
            Err(error) => Value::Error(error),
        },
    })
}

fn round_scaled(scaled: f64, mode: RoundMode) -> f64 {
    if !scaled.is_finite() {
        return scaled;
    }
    match mode {
        RoundMode::Nearest => {
            if scaled >= 0.0 {
                (scaled + 0.5).floor()
            } else {
                -((-scaled + 0.5).floor())
            }
        }
        RoundMode::Up => {
            if scaled >= 0.0 {
                scaled.ceil()
            } else {
                -((-scaled).ceil())
            }
        }
        RoundMode::Down => scaled.trunc(),
    }
}

pub(super) fn round_decimal(value: f64, digits: f64, mode: RoundMode) -> Result<f64, ExcelError> {
    if !value.is_finite() || !digits.is_finite() {
        return Err(ExcelError::Num);
    }
    let digits = if digits >= 308.0 {
        308
    } else if digits <= -308.0 {
        -308
    } else {
        digits.trunc() as i32
    };
    let factor = 10f64.powi(digits.abs());
    if factor == 0.0 || !factor.is_finite() {
        // Clamped to +/-308, so factor is finite on IEEE-754 targets; guard
        // defensively anyway.
        return Ok(if digits >= 0 { value } else { 0.0 });
    }
    if digits >= 0 {
        let scaled = value * factor;
        if !scaled.is_finite() {
            return Ok(value);
        }
        let rounded = round_scaled(scaled, mode) / factor;
        if rounded.is_finite() {
            Ok(rounded)
        } else {
            Err(ExcelError::Num)
        }
    } else {
        let scaled = value / factor;
        let rounded = round_scaled(scaled, mode) * factor;
        if rounded.is_finite() {
            Ok(rounded)
        } else {
            Err(ExcelError::Num)
        }
    }
}

fn truncate_digits(value: f64, digits: f64) -> Value {
    match round_decimal(value, digits, RoundMode::Down) {
        Ok(number) => number_value(number),
        Err(error) => Value::Error(error),
    }
}

pub(super) fn fn_trunc(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let digits = arg_number_or(ctx, args, 1, 0.0)?;
    let locale = ctx.locale().clone();
    lift_unary_with_fuel(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => truncate_digits(number, digits),
            Err(error) => Value::Error(error),
        },
    })
}

pub(super) fn fn_mod(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let divisor = arg_number(ctx, args, 1)?;
    let locale = ctx.locale().clone();
    lift_unary_with_fuel(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => {
                if divisor == 0.0 {
                    return Value::Error(ExcelError::Div0);
                }
                let quotient = (number / divisor).floor();
                let result = number - divisor * quotient;
                if !result.is_finite() {
                    Value::Error(ExcelError::Num)
                } else if result == 0.0 {
                    Value::Number(0.0)
                } else {
                    Value::Number(result)
                }
            }
            Err(error) => Value::Error(error),
        },
    })
}

pub(super) fn fn_min(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let numbers = collect_aggregate_numbers(ctx, args)?;
    let mut iter = numbers.into_iter();
    let Some(first) = iter.next() else {
        return Ok(Value::Number(0.0));
    };
    let minimum = iter.fold(first, f64::min);
    Ok(number_value(minimum))
}

pub(super) fn fn_max(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let numbers = collect_aggregate_numbers(ctx, args)?;
    let mut iter = numbers.into_iter();
    let Some(first) = iter.next() else {
        return Ok(Value::Number(0.0));
    };
    let maximum = iter.fold(first, f64::max);
    Ok(number_value(maximum))
}

pub(super) fn fn_sumproduct(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    if let [
        CallArg::Value(Value::Reference(left)),
        CallArg::Value(Value::Reference(right)),
    ] = args
        && let Some(total) = ctx.stored_dot_product(left, right)
    {
        return Ok(number_value(total));
    }
    let mut values = Vec::with_capacity(args.len());
    for index in 0..args.len() {
        let raw = arg_raw(ctx, args, index)?;
        if let Value::Error(error) = raw {
            return Err(error.into());
        }
        values.push(raw);
    }
    // Positions that are blank in every argument add nothing.
    let (arrays, _) = aligned_arrays(ctx, values)?;
    let Some(first) = arrays.first() else {
        return Ok(Value::Number(0.0));
    };
    let rows = first.rows();
    let cols = first.cols();
    let mut total = 0.0;
    for row in 0..rows {
        for col in 0..cols {
            ctx.consume_fuel(1)?;
            let mut product = 1.0;
            for array in &arrays {
                let Some(cell) = array.get(row, col) else {
                    return Err(ExcelError::Value.into());
                };
                match cell {
                    Value::Error(error) => return Err((*error).into()),
                    Value::Number(number) => product *= number,
                    _ => {
                        product = 0.0;
                    }
                }
            }
            total += product;
        }
    }
    Ok(number_value(total))
}

fn trim_area(
    area: &teburu_calc::value::Area,
    rows: u32,
    cols: u32,
) -> Option<teburu_calc::value::Area> {
    if rows == 0 || cols == 0 {
        return None;
    }
    let top = area.bounds.top_left();
    let end = teburu_core::address::CellAddr::new(
        top.row().checked_add(rows - 1)?,
        top.col().checked_add(cols - 1)?,
    )
    .ok()?;
    let bounds = teburu_core::address::RangeRef::from_addrs(top, end).ok()?;
    Some(teburu_calc::value::Area::new(
        area.sheet_id.clone(),
        area.sheet_name.clone(),
        bounds,
    ))
}

fn single_reference_area(value: &Value) -> Option<&teburu_calc::value::Area> {
    match value {
        Value::Reference(reference) => reference.single_area(),
        _ => None,
    }
}

fn reference_offset_addr(
    top: teburu_core::address::CellAddr,
    row: usize,
    col: usize,
) -> FunctionResult<teburu_core::address::CellAddr> {
    let row = u32::try_from(row)
        .ok()
        .and_then(|row| top.row().checked_add(row))
        .ok_or(ExcelError::Value)?;
    let col = u32::try_from(col)
        .ok()
        .and_then(|col| top.col().checked_add(col))
        .ok_or(ExcelError::Value)?;
    teburu_core::address::CellAddr::new(row, col).map_err(|_| ExcelError::Value.into())
}

pub(super) fn fn_sumif(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let criteria_raw = arg_raw(ctx, args, 0)?;
    if let Value::Error(error) = criteria_raw {
        return Err(error.into());
    }
    let criteria = criteria_arg(ctx, args, 1)?;
    let sum_missing = is_missing_slot(args, 2);
    let sum_raw = if sum_missing {
        criteria_raw.clone()
    } else {
        let sum_raw = arg_raw(ctx, args, 2)?;
        if let Value::Error(error) = sum_raw {
            return Err(error.into());
        }
        sum_raw
    };
    if let (Some(criteria_area), Some(sum_area)) = (
        single_reference_area(&criteria_raw),
        single_reference_area(&sum_raw),
    ) {
        let rows = criteria_area.bounds.row_count() as usize;
        let cols = criteria_area.bounds.col_count() as usize;
        if sum_area.bounds.row_count() as usize != rows
            || sum_area.bounds.col_count() as usize != cols
        {
            return Err(ExcelError::Value.into());
        }
        // The rest of both ranges is blank and adds nothing.
        let (rows, cols) = common_extent(ctx, [criteria_area, sum_area]);
        if let Some(exact) = criteria.exact_value()
            && let (Some(c_trim), Some(s_trim)) = (
                trim_area(criteria_area, rows, cols),
                trim_area(sum_area, rows, cols),
            )
            && let Some(total) = ctx.indexed_sum_if(&c_trim, &s_trim, &exact)
        {
            return Ok(number_value(total));
        }
        let (rows, cols) = (rows as usize, cols as usize);
        let cells = (rows as u64).saturating_mul(cols as u64);
        if cells <= ctx.max_array_cells() {
            ctx.consume_fuel(cells.saturating_mul(if sum_missing { 1 } else { 2 }))?;
            let locale = ctx.locale().clone();
            let criteria_top = criteria_area.bounds.top_left();
            let sum_top = sum_area.bounds.top_left();
            let criteria_sheet = criteria_area.sheet_id.clone();
            let sum_sheet = sum_area.sheet_id.clone();
            let mut total = 0.0;
            for row in 0..rows {
                for col in 0..cols {
                    ctx.consume_fuel(1)?;
                    let criteria_addr = reference_offset_addr(criteria_top, row, col)?;
                    let criteria_cell = ctx.cell_value(&criteria_sheet, criteria_addr)?;
                    if !criteria.matches(&criteria_cell, &locale) {
                        continue;
                    }
                    let sum_cell = if sum_missing {
                        criteria_cell
                    } else {
                        let sum_addr = reference_offset_addr(sum_top, row, col)?;
                        ctx.cell_value(&sum_sheet, sum_addr)?
                    };
                    match sum_cell {
                        Value::Error(error) => return Err(error.into()),
                        Value::Number(number) => total += number,
                        _ => {}
                    }
                }
            }
            return Ok(number_value(total));
        }
    }
    let criteria_array = teburu_calc::helpers::value_into_array(ctx, criteria_raw)?;
    let sum_array = if sum_missing {
        criteria_array.clone()
    } else {
        teburu_calc::helpers::value_into_array(ctx, sum_raw)?
    };
    if criteria_array.rows() != sum_array.rows() || criteria_array.cols() != sum_array.cols() {
        return Err(ExcelError::Value.into());
    }
    let locale = ctx.locale().clone();
    let mut total = 0.0;
    for row in 0..criteria_array.rows() {
        for col in 0..criteria_array.cols() {
            ctx.consume_fuel(1)?;
            let Some(criteria_cell) = criteria_array.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            if !criteria.matches(criteria_cell, &locale) {
                continue;
            }
            let Some(sum_cell) = sum_array.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            match sum_cell {
                Value::Error(error) => return Err((*error).into()),
                Value::Number(number) => total += number,
                _ => {}
            }
        }
    }
    Ok(number_value(total))
}

pub(super) fn fn_sumifs(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    if args.len() < 3 || args.len().is_multiple_of(2) {
        return Err(ExcelError::Value.into());
    }
    let sum_raw = arg_raw(ctx, args, 0)?;
    if let Value::Error(error) = sum_raw {
        return Err(error.into());
    }
    let mut raw_pairs: Vec<(Value, teburu_calc::criteria::Criteria)> = Vec::new();
    let mut index = 1usize;
    while index + 1 < args.len() {
        let range_raw = arg_raw(ctx, args, index)?;
        if let Value::Error(error) = range_raw {
            return Err(error.into());
        }
        let criteria = criteria_arg(ctx, args, index + 1)?;
        raw_pairs.push((range_raw, criteria));
        index += 2;
    }
    if let Some(sum_area) = single_reference_area(&sum_raw) {
        let rows = sum_area.bounds.row_count() as usize;
        let cols = sum_area.bounds.col_count() as usize;
        let mut all_references = true;
        for (range_raw, _) in &raw_pairs {
            if let Some(area) = single_reference_area(range_raw) {
                if area.bounds.row_count() as usize != rows
                    || area.bounds.col_count() as usize != cols
                {
                    return Err(ExcelError::Value.into());
                }
            } else {
                all_references = false;
                break;
            }
        }
        let (rows, cols) = if all_references {
            // The rest of every range is blank and adds nothing.
            let areas = raw_pairs
                .iter()
                .filter_map(|(raw, _)| single_reference_area(raw))
                .chain([sum_area]);
            let (rows, cols) = common_extent(ctx, areas);
            if raw_pairs.len() == 1
                && let Some(criteria_area) = single_reference_area(&raw_pairs[0].0)
                && let Some(exact) = raw_pairs[0].1.exact_value()
                && let (Some(c_trim), Some(s_trim)) = (
                    trim_area(criteria_area, rows, cols),
                    trim_area(sum_area, rows, cols),
                )
                && let Some(total) = ctx.indexed_sum_if(&c_trim, &s_trim, &exact)
            {
                return Ok(number_value(total));
            }
            (rows as usize, cols as usize)
        } else {
            (rows, cols)
        };
        let cells = (rows as u64).saturating_mul(cols as u64);
        if all_references && cells <= ctx.max_array_cells() {
            ctx.consume_fuel(
                cells.saturating_mul(u64::try_from(raw_pairs.len() + 1).unwrap_or(u64::MAX)),
            )?;
            let locale = ctx.locale().clone();
            let sum_top = sum_area.bounds.top_left();
            let sum_sheet = sum_area.sheet_id.clone();
            let pair_refs: Vec<_> = raw_pairs
                .iter()
                .filter_map(|(raw, criteria)| {
                    single_reference_area(raw).map(|area| {
                        (
                            area.sheet_id.clone(),
                            area.bounds.top_left(),
                            criteria.clone(),
                        )
                    })
                })
                .collect();
            let mut total = 0.0;
            for row in 0..rows {
                for col in 0..cols {
                    ctx.consume_fuel(1)?;
                    let mut matched = true;
                    for (sheet_id, top, criteria) in &pair_refs {
                        let addr = reference_offset_addr(*top, row, col)?;
                        let cell = ctx.cell_value(sheet_id, addr)?;
                        if !criteria.matches(&cell, &locale) {
                            matched = false;
                            break;
                        }
                    }
                    if !matched {
                        continue;
                    }
                    let sum_addr = reference_offset_addr(sum_top, row, col)?;
                    match ctx.cell_value(&sum_sheet, sum_addr)? {
                        Value::Error(error) => return Err(error.into()),
                        Value::Number(number) => total += number,
                        _ => {}
                    }
                }
            }
            return Ok(number_value(total));
        }
    }
    let sum_array = teburu_calc::helpers::value_into_array(ctx, sum_raw)?;
    let rows = sum_array.rows();
    let cols = sum_array.cols();
    let mut pairs: Vec<(Array, teburu_calc::criteria::Criteria)> = Vec::new();
    for (range_raw, criteria) in raw_pairs {
        let range_array = teburu_calc::helpers::value_into_array(ctx, range_raw)?;
        if range_array.rows() != rows || range_array.cols() != cols {
            return Err(ExcelError::Value.into());
        }
        pairs.push((range_array, criteria));
    }
    let locale = ctx.locale().clone();
    let mut total = 0.0;
    for row in 0..rows {
        for col in 0..cols {
            ctx.consume_fuel(1)?;
            let mut matched = true;
            for (range, criteria) in &pairs {
                let Some(cell) = range.get(row, col) else {
                    return Err(ExcelError::Value.into());
                };
                if !criteria.matches(cell, &locale) {
                    matched = false;
                    break;
                }
            }
            if !matched {
                continue;
            }
            let Some(sum_cell) = sum_array.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            match sum_cell {
                Value::Error(error) => return Err((*error).into()),
                Value::Number(number) => total += number,
                _ => {}
            }
        }
    }
    Ok(number_value(total))
}
