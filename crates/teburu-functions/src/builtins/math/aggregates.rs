use super::{
    AggregateCollectOptions, AggregateKind, CallArg, CellAddr, ExcelError, FunctionContext,
    FunctionResult, SheetId, Value, arg_number, arg_raw, coerce_to_number,
    collect_aggregate_numbers, is_missing_slot, number_value, trunc_i64,
};

fn aggregate_kind(function_num: i64) -> Option<AggregateKind> {
    Some(match function_num {
        1 => AggregateKind::Average,
        2 => AggregateKind::Count,
        3 => AggregateKind::CountA,
        4 => AggregateKind::Max,
        5 => AggregateKind::Min,
        6 => AggregateKind::Product,
        7 => AggregateKind::StdevS,
        8 => AggregateKind::StdevP,
        9 => AggregateKind::Sum,
        10 => AggregateKind::VarS,
        11 => AggregateKind::VarP,
        12 => AggregateKind::Median,
        13 => AggregateKind::Mode,
        14 => AggregateKind::Large,
        15 => AggregateKind::Small,
        16 => AggregateKind::PercentileInc,
        17 => AggregateKind::QuartileInc,
        18 => AggregateKind::PercentileExc,
        19 => AggregateKind::QuartileExc,
        _ => return None,
    })
}

fn aggregate_target_excluded(
    ctx: &dyn FunctionContext,
    sheet_id: &SheetId,
    addr: CellAddr,
    options: AggregateCollectOptions,
) -> bool {
    if (options.ignore_hidden || options.ignore_filtered)
        && let Some(sheet) = ctx.workbook().sheet(sheet_id)
    {
        let name = sheet.name().as_str();
        let row = addr.row();
        if ctx.row_filtered(name, row)
            || (options.ignore_hidden
                && (sheet.data().is_row_hidden(row) || ctx.row_hidden(name, row)))
        {
            return true;
        }
    }
    !options.suppress_calls.is_empty()
        && ctx.cell_formula_mentions(sheet_id, addr, options.suppress_calls)
}

fn collect_aggregate_values_with_options(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    start: usize,
    end: usize,
    options: AggregateCollectOptions,
) -> FunctionResult<Vec<f64>> {
    let mut numbers = Vec::new();
    let locale = ctx.locale().clone();
    for index in start..end.min(args.len()) {
        if is_missing_slot(args, index) {
            continue;
        }
        let raw = arg_raw(ctx, args, index)?;
        match raw {
            Value::Reference(reference) => {
                let targets = ctx.populated_cells_in_reference(&reference);
                for (sheet_id, addr) in targets {
                    ctx.consume_fuel(1)?;
                    if aggregate_target_excluded(ctx, &sheet_id, addr, options) {
                        continue;
                    }
                    let value = ctx.cell_value(&sheet_id, addr)?;
                    match value {
                        Value::Number(number) => numbers.push(number),
                        Value::Error(error) if options.ignore_errors => {
                            let _ = error;
                        }
                        Value::Error(error) => return Err(error.into()),
                        _ => {}
                    }
                }
            }
            Value::Array(array) => {
                for value in array.values() {
                    ctx.consume_fuel(1)?;
                    match value {
                        Value::Number(number) => numbers.push(*number),
                        Value::Error(error) if options.ignore_errors => {
                            let _ = error;
                        }
                        Value::Error(error) => return Err((*error).into()),
                        _ => {}
                    }
                }
            }
            Value::Number(number) => numbers.push(number),
            Value::Bool(boolean) => numbers.push(if boolean { 1.0 } else { 0.0 }),
            Value::Text(text) => {
                numbers.push(coerce_to_number(&Value::Text(text), &locale)?);
            }
            Value::Empty | Value::Missing => {}
            Value::Error(error) if options.ignore_errors => {
                let _ = error;
            }
            Value::Error(error) => return Err(error.into()),
            Value::Lambda(_) => return Err(ExcelError::Value.into()),
        }
    }
    Ok(numbers)
}

fn collect_aggregate_values(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    start: usize,
    end: usize,
    ignore_errors: bool,
) -> FunctionResult<Vec<f64>> {
    collect_aggregate_values_with_options(
        ctx,
        args,
        start,
        end,
        AggregateCollectOptions {
            ignore_errors,
            ..AggregateCollectOptions::default()
        },
    )
}

fn count_non_empty_with_options(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    start: usize,
    end: usize,
    options: AggregateCollectOptions,
) -> FunctionResult<usize> {
    let mut count = 0usize;
    for index in start..end.min(args.len()) {
        if is_missing_slot(args, index) {
            continue;
        }
        let raw = arg_raw(ctx, args, index)?;
        match raw {
            Value::Reference(reference) => {
                let targets = ctx.populated_cells_in_reference(&reference);
                for (sheet_id, addr) in targets {
                    ctx.consume_fuel(1)?;
                    if aggregate_target_excluded(ctx, &sheet_id, addr, options) {
                        continue;
                    }
                    if options.ignore_errors
                        && matches!(ctx.cell_value(&sheet_id, addr)?, Value::Error(_))
                    {
                        continue;
                    }
                    count += 1;
                }
            }
            Value::Array(array) => {
                for value in array.values() {
                    ctx.consume_fuel(1)?;
                    if !matches!(value, Value::Missing | Value::Empty)
                        && !(options.ignore_errors && matches!(value, Value::Error(_)))
                    {
                        count += 1;
                    }
                }
            }
            Value::Empty | Value::Missing => {}
            Value::Error(_) if options.ignore_errors => {}
            _ => count += 1,
        }
    }
    Ok(count)
}

fn mean(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let total: f64 = values.iter().sum();
    Some(total / values.len() as f64)
}

fn sorted(values: &[f64]) -> Vec<f64> {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted
}

fn percentile(values: &[f64], probability: f64, exclusive: bool) -> Result<f64, ExcelError> {
    if !probability.is_finite() {
        return Err(ExcelError::Num);
    }
    if values.is_empty() {
        return Err(ExcelError::Num);
    }
    if exclusive {
        if probability <= 0.0 || probability >= 1.0 {
            return Err(ExcelError::Num);
        }
    } else if !(0.0..=1.0).contains(&probability) {
        return Err(ExcelError::Num);
    }
    let values = sorted(values);
    let count = values.len() as f64;
    let rank = if exclusive {
        (count + 1.0) * probability
    } else {
        (count - 1.0) * probability + 1.0
    };
    if rank < 1.0 || rank > count {
        return Err(ExcelError::Num);
    }
    let lower = rank.floor() as usize;
    let upper = rank.ceil() as usize;
    let fraction = rank - rank.floor();
    let lower_value = values[lower.saturating_sub(1)];
    let upper_value = values[upper.saturating_sub(1).min(values.len() - 1)];
    Ok(lower_value + fraction * (upper_value - lower_value))
}

fn mode_value(values: &[f64]) -> Result<f64, ExcelError> {
    if values.is_empty() {
        return Err(ExcelError::Na);
    }
    let values = sorted(values);
    let mut best_value = values[0];
    let mut best_count = 0usize;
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
            best_value = value;
        }
        index = end;
    }
    if best_count < 2 {
        Err(ExcelError::Na)
    } else {
        Ok(best_value)
    }
}

fn aggregate_result(
    kind: AggregateKind,
    values: &[f64],
    k: Option<f64>,
) -> Result<Value, ExcelError> {
    let result = match kind {
        AggregateKind::Average => mean(values).ok_or(ExcelError::Div0)?,
        AggregateKind::Count | AggregateKind::CountA => values.len() as f64,
        AggregateKind::Max => {
            if values.is_empty() {
                0.0
            } else {
                values.iter().copied().fold(f64::NEG_INFINITY, f64::max)
            }
        }
        AggregateKind::Min => {
            if values.is_empty() {
                0.0
            } else {
                values.iter().copied().fold(f64::INFINITY, f64::min)
            }
        }
        AggregateKind::Product => {
            if values.is_empty() {
                0.0
            } else {
                values.iter().product()
            }
        }
        AggregateKind::StdevS => super::super::variance(values, true)
            .map(f64::sqrt)
            .ok_or(ExcelError::Div0)?,
        AggregateKind::StdevP => super::super::variance(values, false)
            .map(f64::sqrt)
            .ok_or(ExcelError::Div0)?,
        AggregateKind::Sum => values.iter().sum(),
        AggregateKind::VarS => super::super::variance(values, true).ok_or(ExcelError::Div0)?,
        AggregateKind::VarP => super::super::variance(values, false).ok_or(ExcelError::Div0)?,
        AggregateKind::Median => {
            if values.is_empty() {
                return Err(ExcelError::Num);
            }
            let sorted = sorted(values);
            let middle = sorted.len() / 2;
            if sorted.len().is_multiple_of(2) {
                (sorted[middle - 1] + sorted[middle]) / 2.0
            } else {
                sorted[middle]
            }
        }
        AggregateKind::Mode => mode_value(values)?,
        AggregateKind::Large | AggregateKind::Small => {
            let Some(k) = k else {
                return Err(ExcelError::Value);
            };
            if !k.is_finite() {
                return Err(ExcelError::Num);
            }
            let k = k.trunc();
            if k < 1.0 || k > values.len() as f64 {
                return Err(ExcelError::Num);
            }
            let index = k as usize - 1;
            let sorted = sorted(values);
            if matches!(kind, AggregateKind::Large) {
                sorted[sorted.len() - 1 - index]
            } else {
                sorted[index]
            }
        }
        AggregateKind::PercentileInc
        | AggregateKind::PercentileExc
        | AggregateKind::QuartileInc
        | AggregateKind::QuartileExc => {
            let probability = match kind {
                AggregateKind::QuartileInc | AggregateKind::QuartileExc => {
                    let Some(k) = k else {
                        return Err(ExcelError::Value);
                    };
                    if !k.is_finite() {
                        return Err(ExcelError::Num);
                    }
                    match k.trunc() as i64 {
                        0 => 0.0,
                        1 => 0.25,
                        2 => 0.5,
                        3 => 0.75,
                        4 => 1.0,
                        _ => return Err(ExcelError::Num),
                    }
                }
                _ => {
                    let Some(k) = k else {
                        return Err(ExcelError::Value);
                    };
                    k
                }
            };
            let exclusive = matches!(
                kind,
                AggregateKind::PercentileExc | AggregateKind::QuartileExc
            );
            percentile(values, probability, exclusive)?
        }
    };
    if result.is_finite() {
        Ok(number_value(result))
    } else {
        Err(ExcelError::Num)
    }
}

pub(super) fn fn_subtotal(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let function_num = arg_number(ctx, args, 0)?;
    let Some(function_num) = trunc_i64(function_num) else {
        return Err(ExcelError::Value.into());
    };
    let (base_num, ignore_hidden) = if (101..=111).contains(&function_num) {
        (function_num - 100, true)
    } else {
        (function_num, false)
    };
    if !(1..=11).contains(&base_num) {
        return Err(ExcelError::Value.into());
    }
    let Some(kind) = aggregate_kind(base_num) else {
        return Err(ExcelError::Value.into());
    };
    let options = AggregateCollectOptions {
        ignore_errors: kind == AggregateKind::Count,
        ignore_hidden,
        ignore_filtered: true,
        suppress_calls: &["SUBTOTAL"],
    };
    if kind == AggregateKind::CountA {
        let count = count_non_empty_with_options(ctx, args, 1, args.len(), options)?;
        return Ok(Value::Number(count as f64));
    }
    let values = collect_aggregate_values_with_options(ctx, args, 1, args.len(), options)?;
    aggregate_result(kind, &values, None).map_err(Into::into)
}

pub(super) fn fn_aggregate(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let function_num = arg_number(ctx, args, 0)?;
    let options_number = arg_number(ctx, args, 1)?;
    if !options_number.is_finite() || !(0.0..=7.0).contains(&options_number.trunc()) {
        return Err(ExcelError::Value.into());
    }
    let option_code = options_number.trunc() as i64;
    let Some(function_num) = trunc_i64(function_num) else {
        return Err(ExcelError::Value.into());
    };
    let Some(kind) = aggregate_kind(function_num) else {
        return Err(ExcelError::Value.into());
    };
    let ignore_errors = matches!(option_code, 2 | 3 | 6 | 7);
    let ignore_hidden = matches!(option_code, 1 | 3 | 5 | 7);
    let suppress_nested = option_code <= 3;
    let k_required = matches!(
        kind,
        AggregateKind::Large
            | AggregateKind::Small
            | AggregateKind::PercentileInc
            | AggregateKind::PercentileExc
            | AggregateKind::QuartileInc
            | AggregateKind::QuartileExc
    );
    let (end, k) = if k_required {
        if args.len() < 4 {
            return Err(ExcelError::Value.into());
        }
        (args.len() - 1, Some(arg_number(ctx, args, args.len() - 1)?))
    } else {
        (args.len(), None)
    };
    let collect_options = AggregateCollectOptions {
        ignore_errors: ignore_errors || matches!(kind, AggregateKind::Count),
        ignore_hidden,
        ignore_filtered: false,
        suppress_calls: if suppress_nested {
            &["SUBTOTAL", "AGGREGATE"]
        } else {
            &[]
        },
    };
    if kind == AggregateKind::CountA {
        let count = count_non_empty_with_options(ctx, args, 2, end, collect_options)?;
        return Ok(Value::Number(count as f64));
    }
    let values = collect_aggregate_values_with_options(ctx, args, 2, end, collect_options)?;
    aggregate_result(kind, &values, k).map_err(Into::into)
}

pub(super) fn fn_sumsq(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let numbers = collect_aggregate_numbers(ctx, args)?;
    let mut total = 0.0;
    for number in numbers {
        total += number * number;
    }
    Ok(number_value(total))
}

pub(super) fn fn_percentof(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let subset = collect_aggregate_values(ctx, args, 0, 1, false)?;
    let all = collect_aggregate_values(ctx, args, 1, 2, false)?;
    let subset_sum: f64 = subset.iter().sum();
    let all_sum: f64 = all.iter().sum();
    if all_sum == 0.0 {
        return Err(ExcelError::Div0.into());
    }
    Ok(number_value(subset_sum / all_sum))
}
