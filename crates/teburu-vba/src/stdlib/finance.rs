use super::{
    RuntimeError, Value, ValueError, arg_optional, arg_required, error_number, require_args,
    to_f64, vba,
};

pub(super) fn fin_number(value: &Value) -> Result<f64, RuntimeError> {
    if matches!(value, Value::Null) {
        return Err(ValueError::invalid_null().into());
    }
    to_f64(value)
}

fn payment_type(value: Option<&Value>) -> Result<f64, RuntimeError> {
    match value {
        None => Ok(0.0),
        Some(v) => {
            let number = fin_number(v)?;
            if number == 0.0 {
                Ok(0.0)
            } else if number == 1.0 {
                Ok(1.0)
            } else {
                Err(vba(5, "payment type must be 0 or 1"))
            }
        }
    }
}

fn compute_pmt(rate: f64, nper: f64, pv: f64, fv: f64, pay_type: f64) -> Result<f64, RuntimeError> {
    if nper <= 0.0 {
        return Err(vba(5, "NPer must be positive"));
    }
    let result = if rate == 0.0 {
        -(pv + fv) / nper
    } else {
        let growth = (1.0 + rate).powf(nper);
        if !growth.is_finite() {
            return Err(vba(error_number::OVERFLOW, "financial growth overflow"));
        }
        -(pv * growth + fv) * rate / ((1.0 + rate * pay_type) * (growth - 1.0))
    };
    if !result.is_finite() {
        return Err(vba(
            5,
            "financial calculation did not produce a finite value",
        ));
    }
    Ok(result)
}

pub(super) fn financial_fv(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 3, 5)?;
    let rate = fin_number(arg_required(args, 0)?)?;
    let nper = fin_number(arg_required(args, 1)?)?;
    let pmt = fin_number(arg_required(args, 2)?)?;
    let pv = match arg_optional(args, 3) {
        Some(v) => fin_number(v)?,
        None => 0.0,
    };
    let pay_type = payment_type(arg_optional(args, 4))?;
    let result = if rate == 0.0 {
        -(pv + pmt * nper)
    } else {
        let growth = (1.0 + rate).powf(nper);
        -(pv * growth + pmt * (1.0 + rate * pay_type) * (growth - 1.0) / rate)
    };
    if !result.is_finite() {
        return Err(vba(5, "FV did not produce a finite value"));
    }
    Ok(Value::Double(result))
}

pub(super) fn financial_pv(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 3, 5)?;
    let rate = fin_number(arg_required(args, 0)?)?;
    let nper = fin_number(arg_required(args, 1)?)?;
    let pmt = fin_number(arg_required(args, 2)?)?;
    let fv = match arg_optional(args, 3) {
        Some(v) => fin_number(v)?,
        None => 0.0,
    };
    let pay_type = payment_type(arg_optional(args, 4))?;
    let result = if rate == 0.0 {
        -(fv + pmt * nper)
    } else {
        let growth = (1.0 + rate).powf(nper);
        if !growth.is_finite() || growth == 0.0 {
            return Err(vba(5, "PV growth domain error"));
        }
        -(fv + pmt * (1.0 + rate * pay_type) * (growth - 1.0) / rate) / growth
    };
    if !result.is_finite() {
        return Err(vba(5, "PV did not produce a finite value"));
    }
    Ok(Value::Double(result))
}

pub(super) fn financial_pmt_fn(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 3, 5)?;
    let rate = fin_number(arg_required(args, 0)?)?;
    let nper = fin_number(arg_required(args, 1)?)?;
    let pv = fin_number(arg_required(args, 2)?)?;
    let fv = match arg_optional(args, 3) {
        Some(v) => fin_number(v)?,
        None => 0.0,
    };
    let pay_type = payment_type(arg_optional(args, 4))?;
    Ok(Value::Double(compute_pmt(rate, nper, pv, fv, pay_type)?))
}

pub(super) fn financial_nper(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 3, 5)?;
    let rate = fin_number(arg_required(args, 0)?)?;
    let pmt = fin_number(arg_required(args, 1)?)?;
    let pv = fin_number(arg_required(args, 2)?)?;
    let fv = match arg_optional(args, 3) {
        Some(v) => fin_number(v)?,
        None => 0.0,
    };
    let pay_type = payment_type(arg_optional(args, 4))?;
    if rate == 0.0 {
        if pmt == 0.0 {
            return Err(vba(5, "NPer undefined when rate and pmt are zero"));
        }
        return Ok(Value::Double(-(pv + fv) / pmt));
    }
    let z = pmt * (1.0 + rate * pay_type) / rate;
    let numerator = z - fv;
    let denominator = pv + z;
    if numerator / denominator <= 0.0 {
        return Err(vba(5, "NPer logarithmic domain error"));
    }
    let result = ((numerator / denominator).ln()) / (1.0 + rate).ln();
    if !result.is_finite() {
        return Err(vba(5, "NPer did not produce a finite value"));
    }
    Ok(Value::Double(result))
}

pub(super) fn financial_ipmt_ppmt(args: &[Value], interest: bool) -> Result<Value, RuntimeError> {
    require_args(args, 4, 6)?;
    let rate = fin_number(arg_required(args, 0)?)?;
    let per = fin_number(arg_required(args, 1)?)?;
    let nper = fin_number(arg_required(args, 2)?)?;
    let pv = fin_number(arg_required(args, 3)?)?;
    let fv = match arg_optional(args, 4) {
        Some(v) => fin_number(v)?,
        None => 0.0,
    };
    let pay_type = payment_type(arg_optional(args, 5))?;
    if per < 1.0 || per > nper {
        return Err(vba(5, "period must be between 1 and NPer"));
    }
    let pmt = compute_pmt(rate, nper, pv, fv, pay_type)?;
    let target = per.trunc() as i64;
    let periods = nper.ceil() as i64;
    let mut balance = pv;
    for period in 1..=periods.max(target) {
        let period_interest = if pay_type == 1.0 && period == 1 {
            0.0
        } else {
            -balance * rate
        };
        let principal = pmt - period_interest;
        if period == target {
            if interest {
                return Ok(Value::Double(period_interest));
            }
            return Ok(Value::Double(principal));
        }
        balance += principal;
    }
    Err(vba(5, "invalid IPmt/PPmt period"))
}

fn flatten_numeric(args: &[Value]) -> Result<Vec<f64>, RuntimeError> {
    let mut values = Vec::new();
    for arg in args {
        match arg {
            Value::Array(array) => {
                for element in &array.borrow().elements {
                    values.push(fin_number(element)?);
                }
            }
            Value::Missing | Value::Empty => {}
            other => values.push(fin_number(other)?),
        }
    }
    Ok(values)
}

fn npv_at(rate: f64, flows: &[f64]) -> f64 {
    let mut sum = 0.0;
    let factor = 1.0 + rate;
    for (index, flow) in flows.iter().enumerate() {
        let period = index as i32 + 1;
        let power = factor.powi(period);
        if power == 0.0 {
            return f64::NAN;
        }
        sum += flow / power;
    }
    sum
}

pub(super) fn financial_npv(args: &[Value]) -> Result<Value, RuntimeError> {
    if args.len() < 2 {
        return Err(vba(
            error_number::ARGUMENT_NOT_OPTIONAL,
            "NPV requires rate and at least one value",
        ));
    }
    let rate = fin_number(arg_required(args, 0)?)?;
    if rate == -1.0 {
        return Err(vba(error_number::DIVISION_BY_ZERO, "NPV rate cannot be -1"));
    }
    let flows = flatten_numeric(&args[1..])?;
    let result = npv_at(rate, &flows);
    if !result.is_finite() {
        return Err(vba(5, "NPV did not produce a finite value"));
    }
    Ok(Value::Double(result))
}

fn irr_value(rate: f64, flows: &[f64]) -> f64 {
    let mut sum = 0.0;
    let mut factor = 1.0;
    for flow in flows {
        sum += flow / factor;
        factor *= 1.0 + rate;
        if !factor.is_finite() || factor == 0.0 {
            return f64::NAN;
        }
    }
    sum
}

fn solve_irr(flows: &[f64], guess: f64) -> Option<f64> {
    if flows.len() < 2 {
        return None;
    }
    let has_pos = flows.iter().any(|v| *v > 0.0);
    let has_neg = flows.iter().any(|v| *v < 0.0);
    if !has_pos || !has_neg {
        return None;
    }
    let mut rate = guess.clamp(-0.99, 10.0);
    for _ in 0..100 {
        let value = irr_value(rate, flows);
        if !value.is_finite() {
            break;
        }
        if value.abs() < 1e-10 {
            return Some(rate);
        }
        // Numerical derivative.
        let delta = 1e-6;
        let upper = irr_value(rate + delta, flows);
        let lower = irr_value(rate - delta, flows);
        let derivative = (upper - lower) / (2.0 * delta);
        if !derivative.is_finite() || derivative == 0.0 {
            break;
        }
        let next = rate - value / derivative;
        if !next.is_finite() || next <= -1.0 {
            break;
        }
        if (next - rate).abs() < 1e-12 {
            return Some(next);
        }
        rate = next;
    }
    // Bisection fallback on [-0.9999, 100] deterministic sign scan.
    let mut previous_rate = -0.9999;
    let mut previous_value = irr_value(previous_rate, flows);
    for step in 1..=400 {
        let candidate = -0.9999 + (100.9999) * f64::from(step) / 400.0;
        let value = irr_value(candidate, flows);
        if value.is_finite() && previous_value.is_finite() && previous_value * value <= 0.0 {
            let mut low = previous_rate;
            let mut high = candidate;
            for _ in 0..100 {
                let mid = (low + high) / 2.0;
                let mid_value = irr_value(mid, flows);
                if mid_value.abs() < 1e-10 {
                    return Some(mid);
                }
                if previous_value * mid_value <= 0.0 {
                    high = mid;
                } else {
                    low = mid;
                }
            }
            return Some((low + high) / 2.0);
        }
        previous_rate = candidate;
        previous_value = value;
    }
    None
}

pub(super) fn financial_irr(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 1, 2)?;
    let flows = match arg_required(args, 0)? {
        Value::Array(array) => {
            let borrowed = array.borrow();
            let mut flows = Vec::with_capacity(borrowed.elements.len());
            for element in &borrowed.elements {
                flows.push(fin_number(element)?);
            }
            flows
        }
        other => vec![fin_number(other)?],
    };
    let guess = match arg_optional(args, 1) {
        Some(value) => fin_number(value)?,
        None => 0.1,
    };
    let rate = solve_irr(&flows, guess)
        .ok_or_else(|| vba(5, "IRR did not converge or cash flows are invalid"))?;
    Ok(Value::Double(rate))
}

pub(super) fn financial_mirr(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 3, 3)?;
    let flows = match arg_required(args, 0)? {
        Value::Array(array) => {
            let borrowed = array.borrow();
            let mut flows = Vec::with_capacity(borrowed.elements.len());
            for element in &borrowed.elements {
                flows.push(fin_number(element)?);
            }
            flows
        }
        _ => return Err(vba(error_number::TYPE_MISMATCH, "MIRR requires an array")),
    };
    let finance_rate = fin_number(arg_required(args, 1)?)?;
    let reinvest_rate = fin_number(arg_required(args, 2)?)?;
    if flows.len() < 2 {
        return Err(vba(5, "MIRR requires at least two cash flows"));
    }
    let n = flows.len() as i32;
    let mut future_positive = 0.0;
    let mut present_negative = 0.0;
    for (index, flow) in flows.iter().enumerate() {
        let exponent = n - 1 - index as i32;
        if *flow > 0.0 {
            future_positive += flow * (1.0 + reinvest_rate).powi(exponent);
        } else if *flow < 0.0 {
            present_negative += flow / (1.0 + finance_rate).powi(index as i32);
        }
    }
    if future_positive == 0.0 || present_negative == 0.0 {
        return Err(vba(
            5,
            "MIRR requires both positive and negative cash flows",
        ));
    }
    let ratio = future_positive / (-present_negative);
    if ratio <= 0.0 {
        return Err(vba(5, "MIRR domain error"));
    }
    let result = ratio.powf(1.0 / f64::from(n - 1)) - 1.0;
    if !result.is_finite() {
        return Err(vba(5, "MIRR did not produce a finite value"));
    }
    Ok(Value::Double(result))
}

pub(super) fn financial_rate(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 3, 6)?;
    let nper = fin_number(arg_required(args, 0)?)?;
    let pmt = fin_number(arg_required(args, 1)?)?;
    let pv = fin_number(arg_required(args, 2)?)?;
    let fv = match arg_optional(args, 3) {
        Some(v) => fin_number(v)?,
        None => 0.0,
    };
    let pay_type = payment_type(arg_optional(args, 4))?;
    let guess = match arg_optional(args, 5) {
        Some(v) => fin_number(v)?,
        None => 0.1,
    };
    if nper <= 0.0 {
        return Err(vba(5, "Rate requires positive NPer"));
    }
    let function = |rate: f64| -> f64 {
        if rate.abs() < 1e-12 {
            return pv + pmt * nper + fv;
        }
        let growth = (1.0 + rate).powf(nper);
        pv * growth + pmt * (1.0 + rate * pay_type) * (growth - 1.0) / rate + fv
    };
    let mut rate = guess.clamp(-0.99, 10.0);
    for _ in 0..100 {
        let value = function(rate);
        if !value.is_finite() {
            break;
        }
        if value.abs() < 1e-9 {
            return Ok(Value::Double(rate));
        }
        let delta = 1e-6;
        let derivative = (function(rate + delta) - function(rate - delta)) / (2.0 * delta);
        if !derivative.is_finite() || derivative == 0.0 {
            break;
        }
        let next = rate - value / derivative;
        if !next.is_finite() || next <= -1.0 {
            break;
        }
        if (next - rate).abs() < 1e-12 {
            return Ok(Value::Double(next));
        }
        rate = next;
    }
    let mut previous_rate = -0.99;
    let mut previous_value = function(previous_rate);
    for step in 1..=400 {
        let candidate = -0.99 + 10.99 * f64::from(step) / 400.0;
        let value = function(candidate);
        if value.is_finite() && previous_value.is_finite() && previous_value * value <= 0.0 {
            let mut low = previous_rate;
            let mut high = candidate;
            for _ in 0..100 {
                let mid = (low + high) / 2.0;
                let mid_value = function(mid);
                if mid_value.abs() < 1e-9 {
                    return Ok(Value::Double(mid));
                }
                if previous_value * mid_value <= 0.0 {
                    high = mid;
                } else {
                    low = mid;
                }
            }
            return Ok(Value::Double((low + high) / 2.0));
        }
        previous_rate = candidate;
        previous_value = value;
    }
    Err(vba(5, "Rate did not converge"))
}

pub(super) fn financial_sln(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 3, 3)?;
    let cost = fin_number(arg_required(args, 0)?)?;
    let salvage = fin_number(arg_required(args, 1)?)?;
    let life = fin_number(arg_required(args, 2)?)?;
    if life == 0.0 {
        return Err(vba(
            error_number::DIVISION_BY_ZERO,
            "SLN life cannot be zero",
        ));
    }
    Ok(Value::Double((cost - salvage) / life))
}

pub(super) fn financial_syd(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 4, 4)?;
    let cost = fin_number(arg_required(args, 0)?)?;
    let salvage = fin_number(arg_required(args, 1)?)?;
    let life = fin_number(arg_required(args, 2)?)?;
    let period = fin_number(arg_required(args, 3)?)?;
    if life <= 0.0 {
        return Err(vba(5, "SYD life must be positive"));
    }
    if period < 1.0 || period > life {
        return Err(vba(5, "SYD period must be within life"));
    }
    Ok(Value::Double(
        (cost - salvage) * (life - period + 1.0) * 2.0 / (life * (life + 1.0)),
    ))
}

pub(super) fn financial_ddb(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 4, 5)?;
    let cost = fin_number(arg_required(args, 0)?)?;
    let salvage = fin_number(arg_required(args, 1)?)?;
    let life = fin_number(arg_required(args, 2)?)?;
    let period = fin_number(arg_required(args, 3)?)?;
    let factor = match arg_optional(args, 4) {
        Some(value) => fin_number(value)?,
        None => 2.0,
    };
    if life <= 0.0 || factor <= 0.0 || cost < 0.0 || salvage < 0.0 || salvage > cost {
        return Err(vba(5, "DDB arguments out of range"));
    }
    if period < 1.0 || period > life || period.fract() != 0.0 {
        return Err(vba(5, "DDB period must be an integer within 1..=life"));
    }
    let total_periods = period as i64;
    let mut book_value = cost;
    let mut depreciation = 0.0;
    for _ in 0..total_periods {
        let candidate = book_value * factor / life;
        let max_depreciation = (book_value - salvage).max(0.0);
        depreciation = candidate.min(max_depreciation);
        book_value -= depreciation;
    }
    if !depreciation.is_finite() {
        return Err(vba(5, "DDB did not produce a finite value"));
    }
    Ok(Value::Double(depreciation))
}
