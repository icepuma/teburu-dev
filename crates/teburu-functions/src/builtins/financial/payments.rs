use super::{
    Array, CallArg, ExcelError, FunctionContext, FunctionResult, Value, arg_number, arg_number_or,
    arg_raw, coerce_to_number, excel_from, finite_number, function_error_to_excel,
    function_result_value, is_missing_slot, number_value, required_number, trunc_i64,
};

fn payment_type(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> Result<f64, ExcelError> {
    let value = if is_missing_slot(args, index) {
        0.0
    } else {
        arg_number(ctx, args, index).map_err(function_error_to_excel)?
    };
    let Some(kind) = trunc_i64(value) else {
        return Err(ExcelError::Num);
    };
    if kind != 0 && kind != 1 {
        return Err(ExcelError::Num);
    }
    Ok(kind as f64)
}

fn fv_value(rate: f64, nper: f64, pmt: f64, pv: f64, kind: f64) -> Result<f64, ExcelError> {
    if !rate.is_finite() || !nper.is_finite() || !pmt.is_finite() || !pv.is_finite() {
        return Err(ExcelError::Num);
    }
    let result = if rate == 0.0 {
        -(pv + pmt * nper)
    } else {
        let growth = (1.0 + rate).powf(nper);
        if !growth.is_finite() || rate == -1.0 {
            return Err(ExcelError::Num);
        }
        -(pv * growth + pmt * (1.0 + rate * kind) * (growth - 1.0) / rate)
    };
    finite_number(result)
}

fn pv_value(rate: f64, nper: f64, pmt: f64, fv: f64, kind: f64) -> Result<f64, ExcelError> {
    if !rate.is_finite() || !nper.is_finite() || !pmt.is_finite() || !fv.is_finite() {
        return Err(ExcelError::Num);
    }
    let result = if rate == 0.0 {
        -(fv + pmt * nper)
    } else {
        let growth = (1.0 + rate).powf(nper);
        if !growth.is_finite() || growth == 0.0 || rate == -1.0 {
            return Err(ExcelError::Num);
        }
        -(fv + pmt * (1.0 + rate * kind) * (growth - 1.0) / rate) / growth
    };
    finite_number(result)
}

fn pmt_value(rate: f64, nper: f64, pv: f64, fv: f64, kind: f64) -> Result<f64, ExcelError> {
    if !rate.is_finite() || !nper.is_finite() || !pv.is_finite() || !fv.is_finite() {
        return Err(ExcelError::Num);
    }
    let result = if rate == 0.0 {
        if nper == 0.0 {
            return Err(ExcelError::Div0);
        }
        -(pv + fv) / nper
    } else {
        let growth = (1.0 + rate).powf(nper);
        let denominator = (1.0 + rate * kind) * (growth - 1.0);
        if !growth.is_finite() || denominator == 0.0 || !denominator.is_finite() {
            return Err(ExcelError::Num);
        }
        -(pv * growth + fv) * rate / denominator
    };
    finite_number(result)
}

pub(super) fn fn_fv(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let rate = required_number(ctx, args, 0)?;
        let nper = required_number(ctx, args, 1)?;
        let pmt = required_number(ctx, args, 2)?;
        let pv = arg_number_or(ctx, args, 3, 0.0).map_err(function_error_to_excel)?;
        let kind = payment_type(ctx, args, 4)?;
        fv_value(rate, nper, pmt, pv, kind)
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_pv(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let rate = required_number(ctx, args, 0)?;
        let nper = required_number(ctx, args, 1)?;
        let pmt = required_number(ctx, args, 2)?;
        let fv = arg_number_or(ctx, args, 3, 0.0).map_err(function_error_to_excel)?;
        let kind = payment_type(ctx, args, 4)?;
        pv_value(rate, nper, pmt, fv, kind)
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_pmt(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let rate = required_number(ctx, args, 0)?;
        let nper = required_number(ctx, args, 1)?;
        let pv = required_number(ctx, args, 2)?;
        let fv = arg_number_or(ctx, args, 3, 0.0).map_err(function_error_to_excel)?;
        let kind = payment_type(ctx, args, 4)?;
        pmt_value(rate, nper, pv, fv, kind)
    })();
    Ok(excel_from(result, number_value))
}

fn ipmt_value(
    rate: f64,
    per: f64,
    nper: f64,
    pv: f64,
    fv: f64,
    kind: f64,
) -> Result<f64, ExcelError> {
    if !per.is_finite() || !nper.is_finite() || per < 1.0 || per > nper || nper <= 0.0 {
        return Err(ExcelError::Num);
    }
    let per_int = per.trunc();
    let payment = pmt_value(rate, nper, pv, fv, kind)?;
    if rate == 0.0 {
        return Ok(0.0);
    }
    let result = if kind == 1.0 {
        if per_int == 1.0 {
            0.0
        } else {
            let m = per_int - 1.0;
            let growth = (1.0 + rate).powf(m);
            let balance = pv * (1.0 + rate).powf(m - 1.0) + payment * (growth - 1.0) / rate;
            -balance * rate
        }
    } else {
        let growth = (1.0 + rate).powf(per_int - 1.0);
        let balance = pv * growth + payment * (growth - 1.0) / rate;
        -balance * rate
    };
    finite_number(result)
}

pub(super) fn fn_ipmt(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let rate = required_number(ctx, args, 0)?;
        let per = required_number(ctx, args, 1)?;
        let nper = required_number(ctx, args, 2)?;
        let pv = required_number(ctx, args, 3)?;
        let fv = arg_number_or(ctx, args, 4, 0.0).map_err(function_error_to_excel)?;
        let kind = payment_type(ctx, args, 5)?;
        ipmt_value(rate, per, nper, pv, fv, kind)
    })();
    Ok(excel_from(result, number_value))
}

fn ppmt_value(
    rate: f64,
    per: f64,
    nper: f64,
    pv: f64,
    fv: f64,
    kind: f64,
) -> Result<f64, ExcelError> {
    if !per.is_finite() || !nper.is_finite() || per < 1.0 || per > nper || nper <= 0.0 {
        return Err(ExcelError::Num);
    }
    let payment = pmt_value(rate, nper, pv, fv, kind)?;
    let interest = ipmt_value(rate, per, nper, pv, fv, kind)?;
    finite_number(payment - interest)
}

pub(super) fn fn_ppmt(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let rate = required_number(ctx, args, 0)?;
        let per = required_number(ctx, args, 1)?;
        let nper = required_number(ctx, args, 2)?;
        let pv = required_number(ctx, args, 3)?;
        let fv = arg_number_or(ctx, args, 4, 0.0).map_err(function_error_to_excel)?;
        let kind = payment_type(ctx, args, 5)?;
        ppmt_value(rate, per, nper, pv, fv, kind)
    })();
    Ok(excel_from(result, number_value))
}

fn nper_value(rate: f64, pmt: f64, pv: f64, fv: f64, kind: f64) -> Result<f64, ExcelError> {
    if !rate.is_finite() || !pmt.is_finite() || !pv.is_finite() || !fv.is_finite() {
        return Err(ExcelError::Num);
    }
    if rate == 0.0 {
        if pmt == 0.0 {
            return Err(ExcelError::Num);
        }
        return finite_number(-(pv + fv) / pmt);
    }
    if rate <= -1.0 {
        return Err(ExcelError::Num);
    }
    let a = pmt * (1.0 + rate * kind) / rate;
    let numerator = a - fv;
    let denominator = pv + a;
    if denominator == 0.0 {
        return Err(ExcelError::Num);
    }
    let ratio = numerator / denominator;
    if !(ratio.is_finite() && ratio > 0.0) {
        return Err(ExcelError::Num);
    }
    finite_number(ratio.ln() / (1.0 + rate).ln())
}

pub(super) fn fn_nper(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let rate = required_number(ctx, args, 0)?;
        let pmt = required_number(ctx, args, 1)?;
        let pv = required_number(ctx, args, 2)?;
        let fv = arg_number_or(ctx, args, 3, 0.0).map_err(function_error_to_excel)?;
        let kind = payment_type(ctx, args, 4)?;
        nper_value(rate, pmt, pv, fv, kind)
    })();
    Ok(excel_from(result, number_value))
}

fn tvm_zero(rate: f64, nper: f64, pmt: f64, pv: f64, fv: f64, kind: f64) -> f64 {
    if rate == 0.0 {
        pv + pmt * nper + fv
    } else if rate <= -1.0 {
        f64::NAN
    } else {
        let growth = (1.0 + rate).powf(nper);
        if !growth.is_finite() {
            return f64::NAN;
        }
        pv * growth + pmt * (1.0 + rate * kind) * (growth - 1.0) / rate + fv
    }
}

pub(super) fn bisect_bracket(
    ctx: &mut dyn FunctionContext,
    mut f: impl FnMut(&mut dyn FunctionContext, f64) -> FunctionResult<f64>,
    mut low: f64,
    mut high: f64,
    tolerance: f64,
) -> FunctionResult<Option<f64>> {
    let mut f_low = f(ctx, low)?;
    let high_val = f(ctx, high)?;
    if !f_low.is_finite() || !high_val.is_finite() {
        return Ok(None);
    }
    if f_low == 0.0 {
        return Ok(Some(low));
    }
    if high_val == 0.0 {
        return Ok(Some(high));
    }
    if f_low.signum() == high_val.signum() {
        return Ok(None);
    }
    for _ in 0..200 {
        ctx.consume_fuel(1)?;
        let mid = 0.5 * (low + high);
        if (high - low).abs() <= tolerance * (1.0 + mid.abs()) {
            return Ok(Some(mid));
        }
        let f_mid = f(ctx, mid)?;
        if !f_mid.is_finite() {
            return Ok(None);
        }
        if f_mid == 0.0 {
            return Ok(Some(mid));
        }
        if f_low.signum() == f_mid.signum() {
            low = mid;
            f_low = f_mid;
        } else {
            high = mid;
        }
    }
    Ok(Some(0.5 * (low + high)))
}

fn solve_tvm_rate(
    ctx: &mut dyn FunctionContext,
    nper: f64,
    pmt: f64,
    pv: f64,
    fv: f64,
    kind: f64,
    guess: f64,
) -> FunctionResult<f64> {
    let eval = |_ctx: &mut dyn FunctionContext, r: f64| -> FunctionResult<f64> {
        Ok(tvm_zero(r, nper, pmt, pv, fv, kind))
    };
    if !nper.is_finite() || nper <= 0.0 || !pmt.is_finite() || !pv.is_finite() || !fv.is_finite() {
        return Err(ExcelError::Num.into());
    }
    if eval(ctx, 0.0)?.abs() <= 1e-14 {
        return Ok(0.0);
    }
    // Newton from the guess first.
    let mut rate = if guess.is_finite() && guess > -1.0 {
        guess
    } else {
        0.1
    };
    for _ in 0..100 {
        ctx.consume_fuel(1)?;
        let value = eval(ctx, rate)?;
        if !value.is_finite() {
            break;
        }
        if value.abs() <= 1e-12 * (1.0 + (pv.abs() + fv.abs())) {
            return Ok(finite_number(rate)?);
        }
        let step = (rate.abs() * 1e-6).max(1e-7);
        let deriv = (eval(ctx, rate + step)? - eval(ctx, rate - step)?) / (2.0 * step);
        if !deriv.is_finite() || deriv == 0.0 {
            break;
        }
        let next = rate - value / deriv;
        if !next.is_finite() || next <= -1.0 || next > 1e9 {
            break;
        }
        if (next - rate).abs() <= 1e-13 * (1.0 + next.abs()) {
            let check = eval(ctx, next)?;
            if check.is_finite() && check.abs() <= 1e-8 * (1.0 + pv.abs() + fv.abs()) {
                return Ok(finite_number(next)?);
            }
            break;
        }
        rate = next;
    }
    // Deterministic bracket scan around the guess.
    let mut points = vec![
        -0.999_999, -0.999, -0.99, -0.95, -0.9, -0.75, -0.5, -0.25, -0.1, 0.0, 0.01, 0.05, 0.1,
        0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 50.0, 100.0, 1000.0,
    ];
    if guess.is_finite() && guess > -1.0 && guess < 1e6 {
        points.push(guess);
    }
    points.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    points.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
    let mut brackets = Vec::new();
    for window in points.windows(2) {
        ctx.consume_fuel(1)?;
        let low = window[0];
        let high = window[1];
        let f_low = eval(ctx, low)?;
        let f_high = eval(ctx, high)?;
        if f_low.is_finite()
            && f_high.is_finite()
            && (f_low == 0.0 || f_high == 0.0 || f_low.signum() != f_high.signum())
        {
            brackets.push((low, high));
        }
    }
    let reference = if guess.is_finite() && guess > -1.0 {
        guess
    } else {
        0.1
    };
    brackets.sort_by(|a, b| {
        let da = (0.5 * (a.0 + a.1) - reference).abs();
        let db = (0.5 * (b.0 + b.1) - reference).abs();
        da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
    });
    for (low, high) in brackets {
        if let Some(solution) = bisect_bracket(ctx, eval, low, high, 1e-12)?
            && eval(ctx, solution)?.is_finite()
        {
            return Ok(finite_number(solution)?);
        }
    }
    Err(ExcelError::Num.into())
}

pub(super) fn fn_rate(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> FunctionResult<f64> {
        let nper = required_number(ctx, args, 0)?;
        let pmt = required_number(ctx, args, 1)?;
        let pv = required_number(ctx, args, 2)?;
        let fv = arg_number_or(ctx, args, 3, 0.0).map_err(function_error_to_excel)?;
        let kind = payment_type(ctx, args, 4)?;
        let guess = arg_number_or(ctx, args, 5, 0.1).map_err(function_error_to_excel)?;
        solve_tvm_rate(ctx, nper, pmt, pv, fv, kind, guess)
    })();
    function_result_value(result)
}

pub(super) fn fn_pduration(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let rate = required_number(ctx, args, 0)?;
        let pv = required_number(ctx, args, 1)?;
        let fv = required_number(ctx, args, 2)?;
        if rate <= 0.0 || pv <= 0.0 || fv <= 0.0 {
            return Err(ExcelError::Num);
        }
        finite_number((fv.ln() - pv.ln()) / (1.0 + rate).ln())
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_rri(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let nper = required_number(ctx, args, 0)?;
        let pv = required_number(ctx, args, 1)?;
        let fv = required_number(ctx, args, 2)?;
        if nper <= 0.0 || pv <= 0.0 || fv < 0.0 {
            return Err(ExcelError::Num);
        }
        finite_number((fv / pv).powf(1.0 / nper) - 1.0)
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn collect_series(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> Result<Vec<f64>, ExcelError> {
    let raw = arg_raw(ctx, args, index).map_err(function_error_to_excel)?;
    let locale = ctx.locale().clone();
    let mut values = Vec::new();
    match raw {
        Value::Reference(reference) => {
            let array = ctx
                .reference_to_array(&reference)
                .map_err(|_| ExcelError::Value)?;
            push_array_numbers(&array, false, &locale, &mut values)?;
        }
        Value::Array(array) => push_array_numbers(&array, false, &locale, &mut values)?,
        Value::Error(error) => return Err(error),
        Value::Missing | Value::Empty => {}
        Value::Lambda(_) => return Err(ExcelError::Value),
        scalar => {
            let number = coerce_to_number(&scalar, &locale)?;
            values.push(number);
        }
    }
    Ok(values)
}

fn push_array_numbers(
    array: &Array,
    direct: bool,
    locale: &teburu_calc::coerce::Locale,
    out: &mut Vec<f64>,
) -> Result<(), ExcelError> {
    for value in array.values() {
        match value {
            Value::Error(error) => return Err(*error),
            Value::Number(number) => {
                if number.is_finite() {
                    out.push(*number);
                } else {
                    return Err(ExcelError::Num);
                }
            }
            Value::Text(text) if direct => {
                out.push(coerce_to_number(&Value::Text(text.clone()), locale)?);
            }
            Value::Bool(boolean) if direct => {
                out.push(if *boolean { 1.0 } else { 0.0 });
            }
            Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => {
                return Err(ExcelError::Value);
            }
            _ => {}
        }
    }
    Ok(())
}

pub(super) fn fn_fvschedule(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let principal = required_number(ctx, args, 0)?;
        let schedule = collect_series(ctx, args, 1)?;
        if schedule.is_empty() {
            return Err(ExcelError::Value);
        }
        let mut value = principal;
        for rate in schedule {
            value *= 1.0 + rate;
            if !value.is_finite() {
                return Err(ExcelError::Num);
            }
        }
        finite_number(value)
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_cumipmt(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> FunctionResult<f64> {
        let rate = required_number(ctx, args, 0)?;
        let nper = required_number(ctx, args, 1)?;
        let pv = required_number(ctx, args, 2)?;
        let start = required_number(ctx, args, 3)?;
        let end = required_number(ctx, args, 4)?;
        let kind = payment_type(ctx, args, 5)?;
        if rate <= 0.0 || nper <= 0.0 || pv <= 0.0 {
            return Err(ExcelError::Num.into());
        }
        if !start.is_finite() || !end.is_finite() || start < 1.0 || end < start || end > nper {
            return Err(ExcelError::Num.into());
        }
        let start_i = start.trunc() as i64;
        let end_i = end.trunc() as i64;
        if end_i > 1_000_000 {
            return Err(ExcelError::Num.into());
        }
        ctx.consume_fuel((end_i - start_i + 1) as u64)?;
        let mut total = 0.0;
        for per in start_i..=end_i {
            total += ipmt_value(rate, per as f64, nper, pv, 0.0, kind)?;
            if !total.is_finite() {
                return Err(ExcelError::Num.into());
            }
        }
        Ok(finite_number(total)?)
    })();
    function_result_value(result)
}

pub(super) fn fn_cumprinc(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> FunctionResult<f64> {
        let rate = required_number(ctx, args, 0)?;
        let nper = required_number(ctx, args, 1)?;
        let pv = required_number(ctx, args, 2)?;
        let start = required_number(ctx, args, 3)?;
        let end = required_number(ctx, args, 4)?;
        let kind = payment_type(ctx, args, 5)?;
        if rate <= 0.0 || nper <= 0.0 || pv <= 0.0 {
            return Err(ExcelError::Num.into());
        }
        if !start.is_finite() || !end.is_finite() || start < 1.0 || end < start || end > nper {
            return Err(ExcelError::Num.into());
        }
        let start_i = start.trunc() as i64;
        let end_i = end.trunc() as i64;
        if end_i > 1_000_000 {
            return Err(ExcelError::Num.into());
        }
        ctx.consume_fuel((end_i - start_i + 1) as u64)?;
        let mut total = 0.0;
        for per in start_i..=end_i {
            total += ppmt_value(rate, per as f64, nper, pv, 0.0, kind)?;
            if !total.is_finite() {
                return Err(ExcelError::Num.into());
            }
        }
        Ok(finite_number(total)?)
    })();
    function_result_value(result)
}

pub(super) fn fn_ispmt(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let rate = required_number(ctx, args, 0)?;
        let per = required_number(ctx, args, 1)?;
        let nper = required_number(ctx, args, 2)?;
        let pv = required_number(ctx, args, 3)?;
        if nper == 0.0 || !nper.is_finite() {
            return Err(ExcelError::Div0);
        }
        finite_number(pv * rate * (per / nper - 1.0))
    })();
    Ok(excel_from(result, number_value))
}
