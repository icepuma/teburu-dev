use super::{
    CallArg, ExcelError, FunctionContext, FunctionResult, PI, Value, excel_from, finite_value,
    number_arg, special, trunc_i64,
};

const EULER_GAMMA: f64 = 0.577_215_664_901_532_9;

const BESSEL_MAX_ORDER: i64 = 10_000;

fn bessel_order(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> Result<i64, ExcelError> {
    let raw = number_arg(ctx, args, 1)?;
    let Some(order) = trunc_i64(raw) else {
        return Err(ExcelError::Num);
    };
    if !(0..=BESSEL_MAX_ORDER).contains(&order) {
        return Err(ExcelError::Num);
    }
    Ok(order)
}

fn bessel_j_series(x: f64, order: i64) -> f64 {
    let n = order as usize;
    if x == 0.0 {
        return if order == 0 { 1.0 } else { 0.0 };
    }
    let sign = if x < 0.0 && order % 2 == 1 { -1.0 } else { 1.0 };
    let ax = x.abs();
    let half = ax / 2.0;
    let mut term = if n == 0 {
        1.0
    } else {
        let ln_term = n as f64 * half.ln() - special::ln_gamma((n + 1) as f64);
        ln_term.exp()
    };
    if !term.is_finite() {
        return 0.0;
    }
    let mut sum = term;
    let u = half * half;
    for k in 0..600 {
        let kf = k as f64;
        term *= -u / ((kf + 1.0) * (kf + n as f64 + 1.0));
        sum += term;
        if term.abs() <= sum.abs() * 1e-16 && k > 4 {
            break;
        }
        if !sum.is_finite() {
            break;
        }
    }
    sign * sum
}

fn bessel_y_series_zero_one(x: f64) -> (f64, f64) {
    let j0 = bessel_j_series(x, 0);
    let j1 = bessel_j_series(x, 1);
    let u = x * x / 4.0;
    let mut term = 1.0;
    let mut harmonic = 0.0;
    let mut s0 = 0.0;
    let mut s0_prime = 0.0;
    for k in 1..=600 {
        let kf = k as f64;
        term *= u / (kf * kf);
        harmonic += 1.0 / kf;
        let sign = if k % 2 == 1 { 1.0 } else { -1.0 };
        let contribution = sign * harmonic * term;
        s0 += contribution;
        s0_prime += contribution * 2.0 * kf / x;
        if contribution.abs() <= (1.0 + s0.abs()) * 1e-17 && k > 4 {
            break;
        }
    }
    let l = (x / 2.0).ln() + EULER_GAMMA;
    let y0 = (2.0 / PI) * (l * j0 + s0);
    let y1 = (2.0 / PI) * (l * j1 - j0 / x - s0_prime);
    (y0, y1)
}

fn bessel_asymptotic(x: f64, order: i64, y_kind: bool) -> f64 {
    let mu = 4.0 * (order as f64) * (order as f64);
    let mut term = 1.0;
    let mut p = 1.0;
    let mut q = 0.0;
    for k in 1..=16 {
        let kf = k as f64;
        let odd = 2.0 * kf - 1.0;
        term *= (mu - odd * odd) / (kf * 8.0 * x);
        if k % 2 == 0 {
            let sign = if (k / 2) % 2 == 0 { 1.0 } else { -1.0 };
            p += sign * term;
        } else {
            let sign = if ((k - 1) / 2) % 2 == 0 { 1.0 } else { -1.0 };
            q += sign * term;
        }
        if term.abs() <= 1e-17 {
            break;
        }
    }
    let chi = x - order as f64 * PI / 2.0 - PI / 4.0;
    let amplitude = (2.0 / (PI * x)).sqrt();
    if y_kind {
        amplitude * (chi.sin() * p + chi.cos() * q)
    } else {
        amplitude * (chi.cos() * p - chi.sin() * q)
    }
}

fn bessel_j_value(x: f64, order: i64) -> f64 {
    if x == 0.0 {
        return if order == 0 { 1.0 } else { 0.0 };
    }
    let abs_x = x.abs();
    let parity = if x < 0.0 && order % 2 == 1 { -1.0 } else { 1.0 };
    let value = if abs_x > 25.0 && order <= 50 {
        bessel_asymptotic(abs_x, order, false)
    } else {
        bessel_j_series(abs_x, order)
    };
    parity * value
}

fn bessel_y_value(x: f64, order: i64) -> f64 {
    if order > 250 && x > 25.0 {
        let y0 = bessel_asymptotic(x, 0, true);
        let y1 = bessel_asymptotic(x, 1, true);
        let mut previous = y0;
        let mut current = y1;
        if order == 0 {
            return y0;
        }
        if order == 1 {
            return y1;
        }
        for n in 1..order {
            let next = 2.0 * n as f64 / x * current - previous;
            previous = current;
            current = next;
            if !current.is_finite() {
                return f64::NAN;
            }
        }
        return current;
    }
    let (mut previous, mut current) = if x > 25.0 {
        (bessel_asymptotic(x, 0, true), bessel_asymptotic(x, 1, true))
    } else {
        bessel_y_series_zero_one(x)
    };
    if order == 0 {
        return previous;
    }
    if order == 1 {
        return current;
    }
    for n in 1..order {
        let next = 2.0 * n as f64 / x * current - previous;
        previous = current;
        current = next;
        if !current.is_finite() {
            return f64::NAN;
        }
    }
    current
}

fn bessel_i_value(x: f64, order: i64) -> f64 {
    let sign = if x < 0.0 && order % 2 == 1 { -1.0 } else { 1.0 };
    let ax = x.abs();
    let half = ax / 2.0;
    if ax == 0.0 {
        return if order == 0 { 1.0 } else { 0.0 };
    }
    let n = order as usize;
    let mut term = if n == 0 {
        1.0
    } else {
        (n as f64 * half.ln() - special::ln_gamma((n + 1) as f64)).exp()
    };
    if !term.is_finite() {
        return f64::NAN;
    }
    let mut sum = term;
    let u = half * half;
    for k in 0..600 {
        let kf = k as f64;
        term *= u / ((kf + 1.0) * (kf + n as f64 + 1.0));
        sum += term;
        if !sum.is_finite() {
            return f64::NAN;
        }
        if term <= sum * 1e-17 && k > 4 {
            break;
        }
    }
    sign * sum
}

fn bessel_k_series(x: f64, order: i64) -> Result<f64, ExcelError> {
    let n = order as usize;
    let half = x / 2.0;
    let u = half * half;
    let mut sum1 = 0.0;
    if n > 0 {
        let mut term = special::gamma(n as f64);
        if !term.is_finite() {
            return Err(ExcelError::Num);
        }
        for k in 0..n {
            let kf = k as f64;
            let nk = n as f64;
            let denominator = (nk - kf) * kf;
            if k > 0 {
                term *= -u / denominator;
            }
            if !term.is_finite() {
                return Err(ExcelError::Num);
            }
            sum1 += term;
        }
        let scale = 0.5 * half.powi(-(order as i32));
        sum1 *= scale;
    }
    let i_n = bessel_i_value(x, order);
    let log_term = if order % 2 == 0 {
        -(half.ln()) * i_n
    } else {
        half.ln() * i_n
    };
    // Second infinite sum.
    let mut harmonic_k = 0.0;
    let mut harmonic_nk = 0.0;
    for k in 1..=n {
        harmonic_nk += 1.0 / k as f64;
    }
    let mut term = 1.0 / special::gamma((n + 1) as f64);
    let mut sum2 = 0.0;
    for k in 0..600 {
        let psi_sum = harmonic_k + harmonic_nk - 2.0 * EULER_GAMMA;
        let contribution = psi_sum * term;
        sum2 += contribution;
        if contribution.abs() <= (1.0 + sum2.abs()) * 1e-17 && k > 4 {
            break;
        }
        let kf = k as f64;
        harmonic_k += 1.0 / (kf + 1.0);
        harmonic_nk += 1.0 / (n as f64 + kf + 1.0);
        term *= u / ((kf + 1.0) * (n as f64 + kf + 1.0));
        if !term.is_finite() {
            return Err(ExcelError::Num);
        }
    }
    let factor = 0.5 * if order % 2 == 0 { 1.0 } else { -1.0 } * half.powi(order as i32);
    let value = sum1 + log_term + factor * sum2;
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExcelError::Num)
    }
}

fn bessel_k_asymptotic(x: f64, order: i64) -> f64 {
    let mu = 4.0 * (order as f64) * (order as f64);
    let mut term = 1.0;
    let mut sum = 1.0;
    for k in 1..=16 {
        let kf = k as f64;
        let odd = 2.0 * kf - 1.0;
        term *= (mu - odd * odd) / (kf * 8.0 * x);
        sum += term;
        if term.abs() <= sum.abs() * 1e-17 {
            break;
        }
    }
    (PI / (2.0 * x)).sqrt() * (-x).exp() * sum
}

fn bessel_k_value(x: f64, order: i64) -> Result<f64, ExcelError> {
    if x > 25.0 && order <= 250 {
        return Ok(bessel_k_asymptotic(x, order));
    }
    if x > 25.0 {
        let mut previous = bessel_k_asymptotic(x, 0);
        let mut current = bessel_k_asymptotic(x, 1);
        if order == 0 {
            return Ok(previous);
        }
        if order == 1 {
            return Ok(current);
        }
        for n in 1..order {
            let next = previous + 2.0 * n as f64 / x * current;
            previous = current;
            current = next;
            if !current.is_finite() {
                return Err(ExcelError::Num);
            }
        }
        return Ok(current);
    }
    bessel_k_series(x, order)
}

pub(super) fn fn_besselj(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let x = number_arg(ctx, args, 0)?;
        let order = bessel_order(ctx, args)?;
        if !x.is_finite() {
            return Err(ExcelError::Num);
        }
        finite_value(bessel_j_value(x, order))
    })();
    excel_from(result)
}

pub(super) fn fn_bessely(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let x = number_arg(ctx, args, 0)?;
        let order = bessel_order(ctx, args)?;
        if !x.is_finite() || x <= 0.0 {
            return Err(ExcelError::Num);
        }
        finite_value(bessel_y_value(x, order))
    })();
    excel_from(result)
}

pub(super) fn fn_besseli(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let x = number_arg(ctx, args, 0)?;
        let order = bessel_order(ctx, args)?;
        if !x.is_finite() {
            return Err(ExcelError::Num);
        }
        finite_value(bessel_i_value(x, order))
    })();
    excel_from(result)
}

pub(super) fn fn_besselk(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let x = number_arg(ctx, args, 0)?;
        let order = bessel_order(ctx, args)?;
        if !x.is_finite() || x <= 0.0 {
            return Err(ExcelError::Num);
        }
        finite_value(bessel_k_value(x, order)?)
    })();
    excel_from(result)
}
