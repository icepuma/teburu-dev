use super::continuous::t_inv_two_tailed;
use super::{
    CallArg, ExcelError, FunctionContext, FunctionResult, SQRT_2, Value, array_arg, array_numbers,
    binomial_cdf, f_cdf_value, f_right_tail, finite_or_num, is_missing_slot, open_probability,
    positive_finite, required_integer, required_number, special, t_right_tail,
};

fn sample_variance(values: &[f64]) -> Option<f64> {
    if values.len() < 2 {
        return None;
    }
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let sum: f64 = values
        .iter()
        .map(|value| (value - mean) * (value - mean))
        .sum();
    Some((sum / (values.len() - 1) as f64).max(0.0))
}

pub(super) fn fn_t_test(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let array1 = array_arg(ctx, args, 0)?;
    let array2 = array_arg(ctx, args, 1)?;
    let tails = required_integer(ctx, args, 2)?;
    let test_type = required_integer(ctx, args, 3)?;
    if !matches!(tails, 1 | 2) {
        return Err(ExcelError::Num.into());
    }
    if !(1..=3).contains(&test_type) {
        return Err(ExcelError::Num.into());
    }
    let (t, df) = match test_type {
        1 => {
            if array1.rows() != array2.rows() || array1.cols() != array2.cols() {
                return Err(ExcelError::Na.into());
            }
            let mut differences = Vec::new();
            for (left, right) in array1.values().iter().zip(array2.values()) {
                match (left, right) {
                    (Value::Error(error), _) | (_, Value::Error(error)) => {
                        return Err((*error).into());
                    }
                    (Value::Number(x), Value::Number(y)) => differences.push(x - y),
                    _ => {}
                }
            }
            if differences.len() < 2 {
                return Err(ExcelError::Div0.into());
            }
            let n = differences.len() as f64;
            let mean = differences.iter().sum::<f64>() / n;
            let variance = sample_variance(&differences).ok_or(ExcelError::Div0)?;
            let se = (variance / n).sqrt();
            if !positive_finite(se) {
                return Err(ExcelError::Div0.into());
            }
            (mean / se, n - 1.0)
        }
        2 | 3 => {
            let values1 = array_numbers(&array1)?;
            let values2 = array_numbers(&array2)?;
            if values1.len() < 2 || values2.len() < 2 {
                return Err(ExcelError::Div0.into());
            }
            let n1 = values1.len() as f64;
            let n2 = values2.len() as f64;
            let mean1 = values1.iter().sum::<f64>() / n1;
            let mean2 = values2.iter().sum::<f64>() / n2;
            let var1 = sample_variance(&values1).ok_or(ExcelError::Div0)?;
            let var2 = sample_variance(&values2).ok_or(ExcelError::Div0)?;
            if test_type == 2 {
                let df = n1 + n2 - 2.0;
                let pooled = ((n1 - 1.0) * var1 + (n2 - 1.0) * var2) / df;
                let se = (pooled * (1.0 / n1 + 1.0 / n2)).sqrt();
                if !positive_finite(se) {
                    return Err(ExcelError::Div0.into());
                }
                ((mean1 - mean2) / se, df)
            } else {
                let v1 = var1 / n1;
                let v2 = var2 / n2;
                let se = (v1 + v2).sqrt();
                if !positive_finite(se) {
                    return Err(ExcelError::Div0.into());
                }
                let denominator = v1 * v1 / (n1 - 1.0) + v2 * v2 / (n2 - 1.0);
                if !positive_finite(denominator) {
                    return Err(ExcelError::Div0.into());
                }
                let df = (v1 + v2) * (v1 + v2) / denominator;
                ((mean1 - mean2) / se, df)
            }
        }
        _ => return Err(ExcelError::Num.into()),
    };
    let p = if tails == 2 {
        2.0 * t_right_tail(t.abs(), df)?
    } else {
        t_right_tail(t, df)?
    };
    finite_or_num(p.clamp(0.0, 1.0))
}

pub(super) fn fn_f_test(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let left = array_arg(ctx, args, 0)?;
    let right = array_arg(ctx, args, 1)?;
    let values1 = array_numbers(&left)?;
    let values2 = array_numbers(&right)?;
    let var1 = sample_variance(&values1).ok_or(ExcelError::Div0)?;
    let var2 = sample_variance(&values2).ok_or(ExcelError::Div0)?;
    if !positive_finite(var1) || !positive_finite(var2) {
        return Err(ExcelError::Div0.into());
    }
    let f = var1 / var2;
    let df1 = (values1.len() - 1) as f64;
    let df2 = (values2.len() - 1) as f64;
    let left_tail = f_cdf_value(f, df1, df2)?;
    let right_tail = f_right_tail(f, df1, df2)?;
    let p = (2.0 * left_tail.min(right_tail)).min(1.0);
    finite_or_num(p)
}

pub(super) fn fn_chisq_test(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let actual = array_arg(ctx, args, 0)?;
    let expected = array_arg(ctx, args, 1)?;
    if actual.rows() != expected.rows() || actual.cols() != expected.cols() {
        return Err(ExcelError::Na.into());
    }
    let rows = actual.rows();
    let cols = actual.cols();
    let mut statistic = 0.0;
    for row in 0..rows {
        for col in 0..cols {
            ctx.consume_fuel(1)?;
            let Some(actual_cell) = actual.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            let Some(expected_cell) = expected.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            let actual_value = match actual_cell {
                Value::Error(error) => return Err((*error).into()),
                Value::Number(number) => *number,
                Value::Empty | Value::Missing => 0.0,
                _ => return Err(ExcelError::Value.into()),
            };
            let expected_value = match expected_cell {
                Value::Error(error) => return Err((*error).into()),
                Value::Number(number) => *number,
                Value::Empty | Value::Missing => 0.0,
                _ => return Err(ExcelError::Value.into()),
            };
            if expected_value == 0.0 {
                if actual_value == 0.0 {
                    continue;
                }
                return Err(ExcelError::Div0.into());
            }
            let difference = actual_value - expected_value;
            statistic += difference * difference / expected_value;
        }
    }
    let df = if rows == 1 && cols == 1 {
        return Err(ExcelError::Na.into());
    } else if rows == 1 || cols == 1 {
        rows.max(cols) - 1
    } else {
        (rows - 1) * (cols - 1)
    };
    let p = special::regularized_gamma_q(df as f64 / 2.0, statistic / 2.0);
    finite_or_num(p)
}

pub(super) fn fn_fisher(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    if !(x > -1.0 && x < 1.0) {
        return Err(ExcelError::Num.into());
    }
    finite_or_num(0.5 * ((1.0 + x) / (1.0 - x)).ln())
}

pub(super) fn fn_fisherinv(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let y = required_number(ctx, args, 0)?;
    if !y.is_finite() {
        return Err(ExcelError::Num.into());
    }
    let value = if y.abs() > 20.0 { y.signum() } else { y.tanh() };
    finite_or_num(value)
}

pub(super) fn fn_standardize(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let x = required_number(ctx, args, 0)?;
    let mean = required_number(ctx, args, 1)?;
    let standard_deviation = required_number(ctx, args, 2)?;
    if !positive_finite(standard_deviation) {
        return Err(ExcelError::Num.into());
    }
    finite_or_num((x - mean) / standard_deviation)
}

pub(super) fn fn_prob(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let x_array = array_arg(ctx, args, 0)?;
    let prob_array = array_arg(ctx, args, 1)?;
    if x_array.rows() != prob_array.rows() || x_array.cols() != prob_array.cols() {
        return Err(ExcelError::Na.into());
    }
    let lower = required_number(ctx, args, 2)?;
    let upper = if is_missing_slot(args, 3) {
        lower
    } else {
        required_number(ctx, args, 3)?
    };
    if lower > upper {
        return Err(ExcelError::Num.into());
    }
    let mut probability_total = 0.0;
    let mut selected = 0.0;
    let mut pairs = 0usize;
    for (x_value, prob_value) in x_array.values().iter().zip(prob_array.values()) {
        match (x_value, prob_value) {
            (Value::Error(error), _) | (_, Value::Error(error)) => {
                return Err((*error).into());
            }
            (Value::Number(x), Value::Number(probability)) => {
                if !(0.0..=1.0).contains(probability) {
                    return Err(ExcelError::Num.into());
                }
                pairs += 1;
                probability_total += probability;
                let matches_lower = *x >= lower;
                let matches_upper = if is_missing_slot(args, 3) {
                    (*x - lower).abs() <= f64::EPSILON
                } else {
                    *x <= upper
                };
                if matches_lower && matches_upper {
                    selected += probability;
                }
            }
            _ => {}
        }
    }
    if pairs == 0 || (probability_total - 1.0).abs() > 1e-9 {
        return Err(ExcelError::Num.into());
    }
    finite_or_num(selected)
}

pub(super) fn fn_binom_dist_range(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let trials = required_integer(ctx, args, 0)?;
    let probability = required_number(ctx, args, 1)?;
    let first = required_integer(ctx, args, 2)?;
    let last = if is_missing_slot(args, 3) {
        first
    } else {
        required_integer(ctx, args, 3)?
    };
    if trials < 0
        || !(0.0..=1.0).contains(&probability)
        || first < 0
        || last < first
        || last > trials
    {
        return Err(ExcelError::Num.into());
    }
    let upper = binomial_cdf(last, trials, probability);
    let lower = if first == 0 {
        0.0
    } else {
        binomial_cdf(first - 1, trials, probability)
    };
    finite_or_num((upper - lower).clamp(0.0, 1.0))
}

fn confidence_parameters(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<(f64, f64, i64)> {
    let alpha = required_number(ctx, args, 0)?;
    let sd = required_number(ctx, args, 1)?;
    let size = required_integer(ctx, args, 2)?;
    if !open_probability(alpha) || !positive_finite(sd) || size < 1 {
        return Err(ExcelError::Num.into());
    }
    Ok((alpha, sd, size))
}

pub(super) fn fn_confidence_norm(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let (alpha, sd, size) = confidence_parameters(ctx, args)?;
    let z = special::normal_quantile(1.0 - alpha / 2.0);
    finite_or_num(z * sd / (size as f64).sqrt())
}

pub(super) fn fn_confidence_t(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let (alpha, sd, size) = confidence_parameters(ctx, args)?;
    if size <= 1 {
        return Err(ExcelError::Num.into());
    }
    let t = t_inv_two_tailed(alpha, (size - 1) as f64)?;
    finite_or_num(t * sd / (size as f64).sqrt())
}

pub(super) fn fn_z_test(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let array = array_arg(ctx, args, 0)?;
    let hypothesis = required_number(ctx, args, 1)?;
    let values = array_numbers(&array)?;
    if values.is_empty() {
        return Err(ExcelError::Na.into());
    }
    let sigma = if is_missing_slot(args, 2) {
        if values.len() < 2 {
            return Err(ExcelError::Div0.into());
        }
        let mean: f64 = values.iter().sum::<f64>() / values.len() as f64;
        let variance: f64 = values
            .iter()
            .map(|value| (value - mean) * (value - mean))
            .sum::<f64>()
            / (values.len() - 1) as f64;
        variance.sqrt()
    } else {
        required_number(ctx, args, 2)?
    };
    if !positive_finite(sigma) {
        return Err(ExcelError::Num.into());
    }
    let n = values.len() as f64;
    let mean: f64 = values.iter().sum::<f64>() / n;
    let standard_error = sigma / n.sqrt();
    if !positive_finite(standard_error) {
        return Err(ExcelError::Div0.into());
    }
    let z = (mean - hypothesis) / standard_error;
    finite_or_num(0.5 * special::erfc(z / SQRT_2))
}
