use super::{
    CallArg, ExcelError, FunctionContext, FunctionResult, NumberMode, Value, arg_number,
    arg_number_or, array_arg, array_numbers, collect_numbers, finite_or_num, for_each_number,
    parse_criteria_pairs, trunc_i64,
};

fn conditional_extremum(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    maximum: bool,
) -> FunctionResult<Value> {
    if args.len() < 3 || args.len().is_multiple_of(2) {
        return Err(ExcelError::Value.into());
    }
    let target = array_arg(ctx, args, 0)?;
    let rows = target.rows();
    let cols = target.cols();
    let pairs = parse_criteria_pairs(ctx, args, 1)?;
    for (range, _) in &pairs {
        if range.rows() != rows || range.cols() != cols {
            return Err(ExcelError::Value.into());
        }
    }
    let locale = ctx.locale().clone();
    let mut best: Option<f64> = None;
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
            let Some(cell) = target.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            match cell {
                Value::Error(error) => return Err((*error).into()),
                Value::Number(number) => {
                    best = Some(match best {
                        Some(current) => {
                            if maximum {
                                current.max(*number)
                            } else {
                                current.min(*number)
                            }
                        }
                        None => *number,
                    });
                }
                _ => {}
            }
        }
    }
    finite_or_num(best.unwrap_or(0.0))
}

pub(super) fn fn_maxifs(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    conditional_extremum(ctx, args, true)
}

pub(super) fn fn_minifs(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    conditional_extremum(ctx, args, false)
}

pub(super) fn fn_maxa(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    extremum_a(ctx, args, true)
}

pub(super) fn fn_mina(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    extremum_a(ctx, args, false)
}

fn extremum_a(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    maximum: bool,
) -> FunctionResult<Value> {
    let mut best: Option<f64> = None;
    for_each_number(
        ctx,
        args,
        0,
        args.len(),
        NumberMode::IncludeA,
        false,
        |number| {
            best = Some(match best {
                Some(current) => {
                    if maximum {
                        current.max(number)
                    } else {
                        current.min(number)
                    }
                }
                None => number,
            });
            Ok(())
        },
    )?;
    finite_or_num(best.unwrap_or(0.0))
}

pub(super) fn sorted_numbers(values: &mut [f64]) {
    values.sort_by(f64::total_cmp);
}

pub(super) fn fn_median(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let mut values = collect_numbers(ctx, args, 0, args.len(), NumberMode::Standard, false)?;
    if values.is_empty() {
        return Err(ExcelError::Num.into());
    }
    sorted_numbers(&mut values);
    let middle = values.len() / 2;
    let median = if values.len().is_multiple_of(2) {
        (values[middle - 1] + values[middle]) / 2.0
    } else {
        values[middle]
    };
    finite_or_num(median)
}

fn mode_candidates(values: &mut [f64]) -> Vec<f64> {
    sorted_numbers(values);
    let mut best_count = 0usize;
    let mut modes = Vec::new();
    let mut index = 0usize;
    while index < values.len() {
        let value = values[index];
        let mut end = index + 1;
        while end < values.len() && values[end] == value {
            end += 1;
        }
        let count = end - index;
        if count > best_count {
            best_count = count;
            modes.clear();
            modes.push(value);
        } else if count == best_count && count >= 2 {
            modes.push(value);
        }
        index = end;
    }
    if best_count < 2 { Vec::new() } else { modes }
}

pub(super) fn fn_mode_sngl(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let mut values = collect_numbers(ctx, args, 0, args.len(), NumberMode::Standard, false)?;
    let modes = mode_candidates(&mut values);
    match modes.first() {
        Some(value) => finite_or_num(*value),
        None => Err(ExcelError::Na.into()),
    }
}

pub(super) fn fn_mode_mult(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let mut values = collect_numbers(ctx, args, 0, args.len(), NumberMode::Standard, false)?;
    let modes = mode_candidates(&mut values);
    if modes.is_empty() {
        return Err(ExcelError::Na.into());
    }
    let rows = modes.len();
    Ok(Value::Array(ctx.make_array(
        rows,
        1,
        modes.into_iter().map(Value::Number).collect(),
    )?))
}

fn ranked_value(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    largest: bool,
) -> FunctionResult<Value> {
    let mut values = array_numbers(&array_arg(ctx, args, 0)?)?;
    if values.is_empty() {
        return Err(ExcelError::Num.into());
    }
    let k_number = arg_number(ctx, args, 1)?;
    let k = trunc_i64(k_number).ok_or(ExcelError::Num)?;
    if k < 1 || usize::try_from(k).map_or(true, |k| k > values.len()) {
        return Err(ExcelError::Num.into());
    }
    sorted_numbers(&mut values);
    let index = (k as usize) - 1;
    let value = if largest {
        values[values.len() - 1 - index]
    } else {
        values[index]
    };
    finite_or_num(value)
}

pub(super) fn fn_large(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    ranked_value(ctx, args, true)
}

pub(super) fn fn_small(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    ranked_value(ctx, args, false)
}

fn rank_result(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    average_ties: bool,
) -> FunctionResult<Value> {
    let number = arg_number(ctx, args, 0)?;
    let values = array_numbers(&array_arg(ctx, args, 1)?)?;
    let order = arg_number_or(ctx, args, 2, 0.0)?;
    let ascending = order != 0.0;
    let Some(_) = values.iter().find(|value| **value == number) else {
        return Err(ExcelError::Na.into());
    };
    let better = values
        .iter()
        .filter(|value| {
            if ascending {
                **value < number
            } else {
                **value > number
            }
        })
        .count();
    if !average_ties {
        return finite_or_num((better + 1) as f64);
    }
    let ties = values.iter().filter(|value| **value == number).count();
    let rank = better as f64 + 1.0 + (ties.saturating_sub(1) as f64) / 2.0;
    finite_or_num(rank)
}

pub(super) fn fn_rank_eq(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    rank_result(ctx, args, false)
}

pub(super) fn fn_rank_avg(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    rank_result(ctx, args, true)
}

fn percentile_value(
    values: &mut [f64],
    probability: f64,
    exclusive: bool,
) -> Result<f64, ExcelError> {
    if !probability.is_finite() || values.is_empty() {
        return Err(ExcelError::Num);
    }
    sorted_numbers(values);
    let count = values.len();
    if exclusive {
        if probability <= 0.0 || probability >= 1.0 {
            return Err(ExcelError::Num);
        }
        let position = (count as f64 + 1.0) * probability - 1.0;
        if position < 0.0 || position > (count as f64 - 1.0) {
            return Err(ExcelError::Num);
        }
        let lower = position.floor() as usize;
        let fraction = position - lower as f64;
        if lower + 1 >= count {
            return Ok(values[count - 1]);
        }
        Ok(values[lower] + fraction * (values[lower + 1] - values[lower]))
    } else {
        if !(0.0..=1.0).contains(&probability) {
            return Err(ExcelError::Num);
        }
        let position = (count as f64 - 1.0) * probability;
        let lower = position.floor() as usize;
        let fraction = position - lower as f64;
        if lower + 1 >= count {
            return Ok(values[count - 1]);
        }
        Ok(values[lower] + fraction * (values[lower + 1] - values[lower]))
    }
}

fn percentile_function(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    exclusive: bool,
) -> FunctionResult<Value> {
    let mut values = array_numbers(&array_arg(ctx, args, 0)?)?;
    let probability = arg_number(ctx, args, 1)?;
    finite_or_num(percentile_value(&mut values, probability, exclusive)?)
}

pub(super) fn fn_percentile_inc(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    percentile_function(ctx, args, false)
}

pub(super) fn fn_percentile_exc(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    percentile_function(ctx, args, true)
}

fn quartile_function(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    exclusive: bool,
) -> FunctionResult<Value> {
    let mut values = array_numbers(&array_arg(ctx, args, 0)?)?;
    let quart_number = arg_number(ctx, args, 1)?;
    let quart = trunc_i64(quart_number).ok_or(ExcelError::Num)?;
    if !(0..=4).contains(&quart) {
        return Err(ExcelError::Num.into());
    }
    let probability = quart as f64 / 4.0;
    finite_or_num(percentile_value(&mut values, probability, exclusive)?)
}

pub(super) fn fn_quartile_inc(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    quartile_function(ctx, args, false)
}

pub(super) fn fn_quartile_exc(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    quartile_function(ctx, args, true)
}

fn percentrank_function(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    exclusive: bool,
) -> FunctionResult<Value> {
    let mut values = array_numbers(&array_arg(ctx, args, 0)?)?;
    let target = arg_number(ctx, args, 1)?;
    let significance_number = arg_number_or(ctx, args, 2, 3.0)?;
    let significance = trunc_i64(significance_number).ok_or(ExcelError::Num)?;
    if significance < 1 {
        return Err(ExcelError::Num.into());
    }
    let places = significance.min(15) as i32;
    if values.is_empty() {
        return Err(ExcelError::Na.into());
    }
    sorted_numbers(&mut values);
    let minimum = values[0];
    let maximum = values[values.len() - 1];
    if target < minimum || target > maximum {
        return Err(ExcelError::Na.into());
    }
    let count = values.len();
    if count == 1 {
        return finite_or_num(if exclusive { 0.5 } else { 1.0 });
    }
    let denominator = if exclusive {
        count as f64 + 1.0
    } else {
        count as f64 - 1.0
    };
    let base_offset = if exclusive { 1.0 } else { 0.0 };
    let mut rank = None;
    for index in 0..count {
        if values[index] == target {
            rank = Some((base_offset + index as f64) / denominator);
            break;
        }
        if index + 1 < count && values[index] < target && target < values[index + 1] {
            let fraction = (target - values[index]) / (values[index + 1] - values[index]);
            rank = Some((base_offset + index as f64 + fraction) / denominator);
            break;
        }
    }
    let Some(rank) = rank else {
        return Err(ExcelError::Na.into());
    };
    let factor = 10_f64.powi(places);
    let truncated = (rank * factor).trunc() / factor;
    finite_or_num(truncated)
}

pub(super) fn fn_percentrank_inc(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    percentrank_function(ctx, args, false)
}

pub(super) fn fn_percentrank_exc(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    percentrank_function(ctx, args, true)
}
