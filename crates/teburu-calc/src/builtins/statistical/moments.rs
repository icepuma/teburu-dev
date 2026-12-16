use super::{
    CallArg, ExcelError, FunctionContext, FunctionResult, NumberMode, Value, Welford, arg_number,
    array_arg, array_numbers, collect_numbers, finite_or_num, for_each_number, paired_arrays,
    paired_numbers, sorted_numbers,
};

fn stdev_variance(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    mode: NumberMode,
    sample: bool,
    square_root: bool,
) -> FunctionResult<Value> {
    let mut welford = Welford::new();
    for_each_number(ctx, args, 0, args.len(), mode, false, |number| {
        welford.add(number);
        Ok(())
    })?;
    let Some(variance) = welford.variance(sample) else {
        return Err(ExcelError::Div0.into());
    };
    let result = if square_root {
        variance.sqrt()
    } else {
        variance
    };
    finite_or_num(result)
}

pub(super) fn fn_stdev_sample(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    stdev_variance(ctx, args, NumberMode::Standard, true, true)
}

pub(super) fn fn_stdev_population(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    stdev_variance(ctx, args, NumberMode::Standard, false, true)
}

pub(super) fn fn_stdeva(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    stdev_variance(ctx, args, NumberMode::IncludeA, true, true)
}

pub(super) fn fn_stdevpa(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    stdev_variance(ctx, args, NumberMode::IncludeA, false, true)
}

pub(super) fn fn_var_sample(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    stdev_variance(ctx, args, NumberMode::Standard, true, false)
}

pub(super) fn fn_var_population(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    stdev_variance(ctx, args, NumberMode::Standard, false, false)
}

pub(super) fn fn_vara(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    stdev_variance(ctx, args, NumberMode::IncludeA, true, false)
}

pub(super) fn fn_varpa(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    stdev_variance(ctx, args, NumberMode::IncludeA, false, false)
}

pub(super) fn fn_devsq(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let mut welford = Welford::new();
    for_each_number(
        ctx,
        args,
        0,
        args.len(),
        NumberMode::Standard,
        false,
        |number| {
            welford.add(number);
            Ok(())
        },
    )?;
    if welford.count == 0 {
        return Err(ExcelError::Num.into());
    }
    finite_or_num(welford.m2)
}

pub(super) fn fn_avedev(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let values = collect_numbers(ctx, args, 0, args.len(), NumberMode::Standard, false)?;
    if values.is_empty() {
        return Err(ExcelError::Num.into());
    }
    let mut welford = Welford::new();
    for value in &values {
        welford.add(*value);
    }
    let mean = welford.mean;
    let total: f64 = values.iter().map(|value| (value - mean).abs()).sum();
    finite_or_num(total / values.len() as f64)
}

pub(super) fn fn_geomean(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let mut count = 0u64;
    let mut log_sum = 0.0;
    let mut invalid = false;
    for_each_number(
        ctx,
        args,
        0,
        args.len(),
        NumberMode::Standard,
        false,
        |number| {
            if number <= 0.0 {
                invalid = true;
            } else {
                log_sum += number.ln();
            }
            count = count.saturating_add(1);
            Ok(())
        },
    )?;
    if invalid || count == 0 {
        return Err(ExcelError::Num.into());
    }
    finite_or_num((log_sum / count as f64).exp())
}

pub(super) fn fn_harmean(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let mut count = 0u64;
    let mut harmonic = 0.0_f64;
    let mut invalid = false;
    for_each_number(
        ctx,
        args,
        0,
        args.len(),
        NumberMode::Standard,
        false,
        |number| {
            if number <= 0.0 {
                invalid = true;
            } else if count == 0 {
                harmonic = number;
                count = 1;
            } else {
                let new_count = count.saturating_add(1);
                let ratio = harmonic / number;
                let next = if ratio.is_finite() && ratio <= 1e150 {
                    new_count as f64 * harmonic / (count as f64 + ratio)
                } else {
                    let inverse = number / harmonic;
                    new_count as f64 * number / (count as f64 * inverse + 1.0)
                };
                harmonic = next;
                count = new_count;
            }
            Ok(())
        },
    )?;
    if invalid || count == 0 || !harmonic.is_finite() || harmonic <= 0.0 {
        return Err(ExcelError::Num.into());
    }
    finite_or_num(harmonic)
}

pub(super) fn fn_trimmean(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let mut values = array_numbers(&array_arg(ctx, args, 0)?)?;
    let percent = arg_number(ctx, args, 1)?;
    if !percent.is_finite() || percent < 0.0 || percent >= 1.0 {
        return Err(ExcelError::Num.into());
    }
    if values.is_empty() {
        return Err(ExcelError::Num.into());
    }
    let trim = ((values.len() as f64) * percent / 2.0).floor() as usize;
    if trim.saturating_mul(2) >= values.len() {
        return Err(ExcelError::Num.into());
    }
    sorted_numbers(&mut values);
    let kept = &values[trim..values.len() - trim];
    let sum: f64 = kept.iter().sum();
    finite_or_num(sum / kept.len() as f64)
}

fn central_moments(values: &[f64]) -> (f64, f64) {
    let mut welford = Welford::new();
    for value in values {
        welford.add(*value);
    }
    (welford.mean, welford.m2.max(0.0))
}

pub(super) fn fn_skew(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let values = collect_numbers(ctx, args, 0, args.len(), NumberMode::Standard, false)?;
    let n = values.len();
    if n < 3 {
        return Err(ExcelError::Div0.into());
    }
    let (mean, m2) = central_moments(&values);
    let sample_variance = m2 / (n - 1) as f64;
    let stddev = sample_variance.sqrt();
    if !stddev.is_finite() || stddev <= 0.0 {
        return Err(ExcelError::Div0.into());
    }
    let cube_sum: f64 = values
        .iter()
        .map(|value| ((value - mean) / stddev).powi(3))
        .sum();
    let nf = n as f64;
    let skew = nf / ((nf - 1.0) * (nf - 2.0)) * cube_sum;
    finite_or_num(skew)
}

pub(super) fn fn_skew_p(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let values = collect_numbers(ctx, args, 0, args.len(), NumberMode::Standard, false)?;
    let n = values.len();
    if n == 0 {
        return Err(ExcelError::Div0.into());
    }
    let (mean, m2) = central_moments(&values);
    let sigma = (m2 / n as f64).sqrt();
    if !sigma.is_finite() || sigma <= 0.0 {
        return Err(ExcelError::Div0.into());
    }
    let cube_sum: f64 = values
        .iter()
        .map(|value| ((value - mean) / sigma).powi(3))
        .sum();
    finite_or_num(cube_sum / n as f64)
}

pub(super) fn fn_kurt(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let values = collect_numbers(ctx, args, 0, args.len(), NumberMode::Standard, false)?;
    let n = values.len();
    if n < 4 {
        return Err(ExcelError::Div0.into());
    }
    let (mean, m2) = central_moments(&values);
    let stddev = (m2 / (n - 1) as f64).sqrt();
    if !stddev.is_finite() || stddev <= 0.0 {
        return Err(ExcelError::Div0.into());
    }
    let fourth_sum: f64 = values
        .iter()
        .map(|value| ((value - mean) / stddev).powi(4))
        .sum();
    let nf = n as f64;
    let kurt = nf * (nf + 1.0) / ((nf - 1.0) * (nf - 2.0) * (nf - 3.0)) * fourth_sum
        - 3.0 * (nf - 1.0).powi(2) / ((nf - 2.0) * (nf - 3.0));
    finite_or_num(kurt)
}

pub(super) fn fn_frequency(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let data_array = array_arg(ctx, args, 0)?;
    let bins_array = array_arg(ctx, args, 1)?;
    let data = array_numbers(&data_array)?;
    let mut bins = Vec::new();
    for value in bins_array.values() {
        match value {
            Value::Error(error) => return Err((*error).into()),
            Value::Number(number) => bins.push(*number),
            _ => {}
        }
    }
    let mut indexed: Vec<(f64, usize)> = bins
        .iter()
        .copied()
        .enumerate()
        .map(|(index, bin)| (bin, index))
        .collect();
    indexed.sort_by(|left, right| left.0.total_cmp(&right.0));
    let mut counts = vec![0u64; bins.len() + 1];
    let mut overflow = 0u64;
    let sorted_bins: Vec<f64> = indexed.iter().map(|(bin, _)| *bin).collect();
    let mut bucket_counts = vec![0u64; sorted_bins.len()];
    for value in &data {
        let mut found = false;
        for (index, bin) in sorted_bins.iter().enumerate() {
            if *value <= *bin {
                bucket_counts[index] = bucket_counts[index].saturating_add(1);
                found = true;
                break;
            }
        }
        if !found {
            overflow = overflow.saturating_add(1);
        }
    }
    // Map sorted bucket counts back to the first occurrence of each bin value
    // in the original bins order. Duplicate bin upper bounds receive zero for
    // the repeated entries, matching sorted-input behavior.
    for (sorted_index, (_, original_index)) in indexed.iter().enumerate() {
        counts[*original_index] = bucket_counts[sorted_index];
    }
    counts[bins.len()] = overflow;
    let rows = bins.len() + 1;
    let values = counts
        .into_iter()
        .map(|count| Value::Number(count as f64))
        .collect();
    Ok(Value::Array(ctx.make_array(rows, 1, values)?))
}

fn covariance(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    sample: bool,
) -> FunctionResult<Value> {
    let (left, right) = paired_arrays(ctx, args, 0, 1)?;
    let pairs = paired_numbers(&left, &right)?;
    if pairs.is_empty() || (sample && pairs.len() < 2) {
        return Err(ExcelError::Div0.into());
    }
    let n = pairs.len() as f64;
    let mean_x: f64 = pairs.iter().map(|(x, _)| *x).sum::<f64>() / n;
    let mean_y: f64 = pairs.iter().map(|(_, y)| *y).sum::<f64>() / n;
    let total: f64 = pairs.iter().map(|(x, y)| (x - mean_x) * (y - mean_y)).sum();
    let denominator = if sample { n - 1.0 } else { n };
    finite_or_num(total / denominator)
}

pub(super) fn fn_covariance_p(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    covariance(ctx, args, false)
}

pub(super) fn fn_covariance_s(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    covariance(ctx, args, true)
}

pub(super) fn fn_correl(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let (left, right) = paired_arrays(ctx, args, 0, 1)?;
    let pairs = paired_numbers(&left, &right)?;
    if pairs.is_empty() {
        return Err(ExcelError::Div0.into());
    }
    let n = pairs.len() as f64;
    let mean_x: f64 = pairs.iter().map(|(x, _)| *x).sum::<f64>() / n;
    let mean_y: f64 = pairs.iter().map(|(_, y)| *y).sum::<f64>() / n;
    let mut sum_xy = 0.0;
    let mut sum_xx = 0.0;
    let mut sum_yy = 0.0;
    for (x, y) in &pairs {
        let dx = x - mean_x;
        let dy = y - mean_y;
        sum_xy += dx * dy;
        sum_xx += dx * dx;
        sum_yy += dy * dy;
    }
    let denominator = (sum_xx * sum_yy).sqrt();
    if !denominator.is_finite() || denominator <= 0.0 {
        return Err(ExcelError::Div0.into());
    }
    finite_or_num((sum_xy / denominator).clamp(-1.0, 1.0))
}
