use super::{
    CallArg, ExcelError, FunctionContext, FunctionResult, Value, arg_number_or, bisect_bracket,
    collect_series, excel_from, finite_number, function_error_to_excel, function_result_value,
    is_missing_slot, number_value, required_number,
};

pub(super) fn fn_npv(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let rate = required_number(ctx, args, 0)?;
        if !rate.is_finite() {
            return Err(ExcelError::Num);
        }
        if rate == -1.0 {
            return Err(ExcelError::Div0);
        }
        let mut total = 0.0;
        let mut factor = 1.0 / (1.0 + rate);
        for index in 1..args.len() {
            if is_missing_slot(args, index) {
                continue;
            }
            let series = collect_series(ctx, args, index)?;
            for cashflow in series {
                total += cashflow * factor;
                if !total.is_finite() {
                    return Err(ExcelError::Num);
                }
                factor /= 1.0 + rate;
                if !factor.is_finite() || factor == 0.0 && total.is_infinite() {
                    return Err(ExcelError::Num);
                }
            }
        }
        finite_number(total)
    })();
    Ok(excel_from(result, number_value))
}

fn date_series(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> Result<Vec<f64>, ExcelError> {
    let values = collect_series(ctx, args, index)?;
    if values.is_empty() {
        return Err(ExcelError::Value);
    }
    Ok(values)
}

fn xnpv_value(rate: f64, values: &[f64], dates: &[f64]) -> Result<f64, ExcelError> {
    if !rate.is_finite() || rate <= -1.0 {
        return Err(ExcelError::Num);
    }
    if values.len() != dates.len() || values.is_empty() {
        return Err(ExcelError::Num);
    }
    let base = dates[0].floor();
    let year_days = 365.0;
    let mut total = 0.0;
    for (value, date) in values.iter().zip(dates.iter()) {
        if !date.is_finite() || *date < 0.0 {
            return Err(ExcelError::Num);
        }
        if !value.is_finite() {
            return Err(ExcelError::Num);
        }
        let exponent = (date.floor() - base) / year_days;
        let discount = (1.0 + rate).powf(exponent);
        if !discount.is_finite() || discount == 0.0 {
            return Err(ExcelError::Num);
        }
        total += value / discount;
        if !total.is_finite() {
            return Err(ExcelError::Num);
        }
    }
    finite_number(total)
}

pub(super) fn fn_xnpv(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let rate = required_number(ctx, args, 0)?;
        let values = collect_series(ctx, args, 1)?;
        let dates = date_series(ctx, args, 2)?;
        xnpv_value(rate, &values, &dates)
    })();
    Ok(excel_from(result, number_value))
}

fn npv_polynomial(rate: f64, values: &[f64]) -> f64 {
    if rate <= -1.0 {
        return f64::NAN;
    }
    let inv = 1.0 / (1.0 + rate);
    let mut factor = 1.0;
    let mut total = 0.0;
    for value in values {
        total += value * factor;
        factor *= inv;
        if !total.is_finite() || !factor.is_finite() {
            return f64::NAN;
        }
    }
    total
}

fn solve_irr_like(
    ctx: &mut dyn FunctionContext,
    values: &[f64],
    guess: f64,
    eval: impl Fn(f64) -> f64 + Copy,
    lower_domain: f64,
    upper_domain: f64,
) -> FunctionResult<f64> {
    let eval_cost = values.len() as u64;
    let mut charged_eval = |ctx: &mut dyn FunctionContext, rate: f64| -> FunctionResult<f64> {
        ctx.consume_fuel(eval_cost)?;
        Ok(eval(rate))
    };
    let scale: f64 = values.iter().map(|value| value.abs()).sum::<f64>().max(1.0);
    if !guess.is_finite() || guess <= lower_domain {
        return Err(ExcelError::Num.into());
    }
    let mut rate = guess;
    for _ in 0..100 {
        let value = charged_eval(ctx, rate)?;
        if !value.is_finite() {
            break;
        }
        if value.abs() <= 1e-10 * scale {
            return Ok(finite_number(rate)?);
        }
        let step = (rate.abs() * 1e-6).max(1e-8);
        let deriv =
            (charged_eval(ctx, rate + step)? - charged_eval(ctx, rate - step)?) / (2.0 * step);
        if !deriv.is_finite() || deriv == 0.0 {
            break;
        }
        let next = rate - value / deriv;
        if !next.is_finite() || next <= lower_domain || next >= upper_domain {
            break;
        }
        if (next - rate).abs() <= 1e-13 * (1.0 + next.abs()) {
            let check = charged_eval(ctx, next)?;
            if check.is_finite() && check.abs() <= 1e-7 * scale {
                return Ok(finite_number(next)?);
            }
            break;
        }
        rate = next;
    }
    let mut points = vec![
        -0.999_999, -0.99, -0.9, -0.5, -0.25, -0.1, 0.0, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0,
        50.0, 100.0, 1000.0,
    ];
    if guess > lower_domain && guess < upper_domain && guess < 1e6 {
        points.push(guess);
    }
    points.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    points.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
    let mut brackets = Vec::new();
    for window in points.windows(2) {
        let (low, high) = (window[0], window[1]);
        if low <= lower_domain || high >= upper_domain {
            continue;
        }
        let f_low = charged_eval(ctx, low)?;
        let f_high = charged_eval(ctx, high)?;
        if f_low.is_finite()
            && f_high.is_finite()
            && (f_low == 0.0 || f_high == 0.0 || f_low.signum() != f_high.signum())
        {
            brackets.push((low, high));
        }
    }
    brackets.sort_by(|a, b| {
        let da = (0.5 * (a.0 + a.1) - guess).abs();
        let db = (0.5 * (b.0 + b.1) - guess).abs();
        da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
    });
    for (low, high) in brackets {
        if let Some(solution) = bisect_bracket(ctx, &mut charged_eval, low, high, 1e-12)? {
            let check = charged_eval(ctx, solution)?;
            if check.is_finite() && check.abs() <= 1e-6 * scale {
                return Ok(finite_number(solution)?);
            }
        }
    }
    Err(ExcelError::Num.into())
}

pub(super) fn fn_irr(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> FunctionResult<f64> {
        let values = collect_series(ctx, args, 0)?;
        if values.len() < 2 {
            return Err(ExcelError::Num.into());
        }
        let has_positive = values.iter().any(|value| *value > 0.0);
        let has_negative = values.iter().any(|value| *value < 0.0);
        if !has_positive || !has_negative {
            return Err(ExcelError::Num.into());
        }
        let guess = arg_number_or(ctx, args, 1, 0.1).map_err(function_error_to_excel)?;
        solve_irr_like(
            ctx,
            &values,
            guess,
            |rate| npv_polynomial(rate, &values),
            -1.0,
            f64::INFINITY,
        )
    })();
    function_result_value(result)
}

pub(super) fn fn_xirr(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> FunctionResult<f64> {
        let values = collect_series(ctx, args, 0)?;
        let dates = date_series(ctx, args, 1)?;
        if values.len() != dates.len() || values.len() < 2 {
            return Err(ExcelError::Num.into());
        }
        let has_positive = values.iter().any(|value| *value > 0.0);
        let has_negative = values.iter().any(|value| *value < 0.0);
        if !has_positive || !has_negative {
            return Err(ExcelError::Num.into());
        }
        let guess = arg_number_or(ctx, args, 2, 0.1).map_err(function_error_to_excel)?;
        solve_irr_like(
            ctx,
            &values,
            guess,
            |rate| xnpv_value(rate, &values, &dates).unwrap_or(f64::NAN),
            -1.0,
            f64::INFINITY,
        )
    })();
    function_result_value(result)
}

pub(super) fn fn_mirr(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let values = collect_series(ctx, args, 0)?;
        let finance_rate = required_number(ctx, args, 1)?;
        let reinvest_rate = required_number(ctx, args, 2)?;
        if values.len() < 2 || finance_rate <= -1.0 || reinvest_rate <= -1.0 {
            return Err(ExcelError::Num);
        }
        let n = values.len();
        let mut positive_fv = 0.0;
        let mut negative_pv = 0.0;
        let mut has_positive = false;
        let mut has_negative = false;
        for (index, value) in values.iter().enumerate() {
            if *value > 0.0 {
                has_positive = true;
                positive_fv += value * (1.0 + reinvest_rate).powi((n - 1 - index) as i32);
            } else if *value < 0.0 {
                has_negative = true;
                negative_pv += value / (1.0 + finance_rate).powi(index as i32);
            }
            if !positive_fv.is_finite() || !negative_pv.is_finite() {
                return Err(ExcelError::Num);
            }
        }
        if !has_positive || !has_negative || negative_pv == 0.0 {
            return Err(ExcelError::Div0);
        }
        let ratio = positive_fv / -negative_pv;
        if ratio <= 0.0 || !ratio.is_finite() {
            return Err(ExcelError::Num);
        }
        finite_number(ratio.powf(1.0 / (n - 1) as f64) - 1.0)
    })();
    Ok(excel_from(result, number_value))
}
