use super::{
    CallArg, CouponTerms, DateSystem, ExcelError, FunctionContext, FunctionResult, Value,
    arg_bool_or, bisect_bracket, coupon_daybs, coupon_days_in_period, coupon_daysnc, coupon_period,
    excel_from, finite_number, function_error_to_excel, function_result_value, number_value,
    parse_basis, parse_frequency, required_number, serial_floor, yearfrac_basis,
};

pub(super) fn fn_accrintm(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let issue = required_number(ctx, args, 0)?;
        let settlement = required_number(ctx, args, 1)?;
        let rate = required_number(ctx, args, 2)?;
        let par = required_number(ctx, args, 3)?;
        let basis = parse_basis(ctx, args, 4)?;
        if rate <= 0.0 || par <= 0.0 {
            return Err(ExcelError::Num);
        }
        serial_floor(system, issue)?;
        let settlement_day = serial_floor(system, settlement)?;
        if serial_floor(system, issue)? >= settlement_day {
            return Err(ExcelError::Num);
        }
        finite_number(par * rate * yearfrac_basis(system, issue, settlement, basis)?)
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_accrint(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let issue = required_number(ctx, args, 0)?;
        let first_interest = required_number(ctx, args, 1)?;
        let settlement = required_number(ctx, args, 2)?;
        let rate = required_number(ctx, args, 3)?;
        let par = required_number(ctx, args, 4)?;
        let _frequency = parse_frequency(ctx, args, 5)?;
        let basis = parse_basis(ctx, args, 6)?;
        let calc_method = arg_bool_or(ctx, args, 7, true).map_err(function_error_to_excel)?;
        if rate <= 0.0 || par <= 0.0 {
            return Err(ExcelError::Num);
        }
        let issue_day = serial_floor(system, issue)?;
        let first_day = serial_floor(system, first_interest)?;
        let settlement_day = serial_floor(system, settlement)?;
        if issue_day >= settlement_day {
            return Err(ExcelError::Num);
        }
        let start = if settlement_day <= first_day || calc_method {
            issue
        } else {
            first_interest
        };
        finite_number(par * rate * yearfrac_basis(system, start, settlement, basis)?)
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_disc(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let price = required_number(ctx, args, 2)?;
        let redemption = required_number(ctx, args, 3)?;
        let basis = parse_basis(ctx, args, 4)?;
        if price <= 0.0 || redemption <= 0.0 {
            return Err(ExcelError::Num);
        }
        if serial_floor(system, settlement)? >= serial_floor(system, maturity)? {
            return Err(ExcelError::Num);
        }
        let yf = yearfrac_basis(system, settlement, maturity, basis)?;
        if yf == 0.0 {
            return Err(ExcelError::Div0);
        }
        finite_number((redemption - price) / redemption / yf)
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_pricedisc(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let discount = required_number(ctx, args, 2)?;
        let redemption = required_number(ctx, args, 3)?;
        let basis = parse_basis(ctx, args, 4)?;
        if discount <= 0.0 || redemption <= 0.0 {
            return Err(ExcelError::Num);
        }
        if serial_floor(system, settlement)? >= serial_floor(system, maturity)? {
            return Err(ExcelError::Num);
        }
        let yf = yearfrac_basis(system, settlement, maturity, basis)?;
        finite_number(redemption * (1.0 - discount * yf))
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_yielddisc(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let price = required_number(ctx, args, 2)?;
        let redemption = required_number(ctx, args, 3)?;
        let basis = parse_basis(ctx, args, 4)?;
        if price <= 0.0 || redemption <= 0.0 {
            return Err(ExcelError::Num);
        }
        if serial_floor(system, settlement)? >= serial_floor(system, maturity)? {
            return Err(ExcelError::Num);
        }
        let yf = yearfrac_basis(system, settlement, maturity, basis)?;
        if yf == 0.0 {
            return Err(ExcelError::Div0);
        }
        finite_number((redemption - price) / price / yf)
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_intrate(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let investment = required_number(ctx, args, 2)?;
        let redemption = required_number(ctx, args, 3)?;
        let basis = parse_basis(ctx, args, 4)?;
        if investment <= 0.0 || redemption <= 0.0 {
            return Err(ExcelError::Num);
        }
        if serial_floor(system, settlement)? >= serial_floor(system, maturity)? {
            return Err(ExcelError::Num);
        }
        let yf = yearfrac_basis(system, settlement, maturity, basis)?;
        if yf == 0.0 {
            return Err(ExcelError::Div0);
        }
        finite_number((redemption - investment) / investment / yf)
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_received(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let investment = required_number(ctx, args, 2)?;
        let discount = required_number(ctx, args, 3)?;
        let basis = parse_basis(ctx, args, 4)?;
        if investment <= 0.0 || discount <= 0.0 {
            return Err(ExcelError::Num);
        }
        if serial_floor(system, settlement)? >= serial_floor(system, maturity)? {
            return Err(ExcelError::Num);
        }
        let yf = yearfrac_basis(system, settlement, maturity, basis)?;
        let denominator = 1.0 - discount * yf;
        if denominator <= 0.0 {
            return Err(ExcelError::Num);
        }
        finite_number(investment / denominator)
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_pricemat(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let issue = required_number(ctx, args, 2)?;
        let rate = required_number(ctx, args, 3)?;
        let yld = required_number(ctx, args, 4)?;
        let basis = parse_basis(ctx, args, 5)?;
        if rate < 0.0 || yld < 0.0 {
            return Err(ExcelError::Num);
        }
        if serial_floor(system, settlement)? >= serial_floor(system, maturity)?
            || serial_floor(system, issue)? >= serial_floor(system, maturity)?
        {
            return Err(ExcelError::Num);
        }
        let issue_fraction = yearfrac_basis(system, issue, maturity, basis)?;
        let settlement_fraction = yearfrac_basis(system, settlement, maturity, basis)?;
        let denominator = 1.0 + yld * settlement_fraction;
        if denominator <= 0.0 {
            return Err(ExcelError::Num);
        }
        finite_number(100.0 * (1.0 + rate * issue_fraction) / denominator)
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_yieldmat(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let issue = required_number(ctx, args, 2)?;
        let rate = required_number(ctx, args, 3)?;
        let price = required_number(ctx, args, 4)?;
        let basis = parse_basis(ctx, args, 5)?;
        if rate < 0.0 || price <= 0.0 {
            return Err(ExcelError::Num);
        }
        if serial_floor(system, settlement)? >= serial_floor(system, maturity)?
            || serial_floor(system, issue)? >= serial_floor(system, maturity)?
        {
            return Err(ExcelError::Num);
        }
        let issue_fraction = yearfrac_basis(system, issue, maturity, basis)?;
        let settlement_fraction = yearfrac_basis(system, settlement, maturity, basis)?;
        if settlement_fraction == 0.0 {
            return Err(ExcelError::Div0);
        }
        finite_number((100.0 * (1.0 + rate * issue_fraction) / price - 1.0) / settlement_fraction)
    })();
    Ok(excel_from(result, number_value))
}

fn coupon_terms(
    system: DateSystem,
    settlement: f64,
    maturity: f64,
    frequency: i64,
    basis: i64,
) -> Result<CouponTerms, ExcelError> {
    let period = coupon_period(system, settlement, maturity, frequency)?;
    let daybs = coupon_daybs(system, settlement, maturity, frequency, basis)?;
    let daysnc = coupon_daysnc(system, settlement, maturity, frequency, basis)?;
    let days = coupon_days_in_period(basis, frequency, system, period.previous, period.next);
    Ok(CouponTerms {
        daybs,
        daysnc,
        days,
        count: period.count,
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "signature mirrors the underlying API/protocol shape"
)]
fn bond_price(
    ctx: &mut dyn FunctionContext,
    system: DateSystem,
    settlement: f64,
    maturity: f64,
    rate: f64,
    yld: f64,
    redemption: f64,
    frequency: i64,
    basis: i64,
) -> FunctionResult<f64> {
    if rate < 0.0 || yld < 0.0 || redemption <= 0.0 {
        return Err(ExcelError::Num.into());
    }
    let terms = coupon_terms(system, settlement, maturity, frequency, basis)?;
    if terms.days <= 0.0 || terms.count <= 0 || terms.count > 1_000_000 {
        return Err(ExcelError::Num.into());
    }
    ctx.consume_fuel(terms.count as u64)?;
    let per_yield = yld / frequency as f64;
    let factor = 1.0 + per_yield;
    if factor <= 0.0 {
        return Err(ExcelError::Num.into());
    }
    let coupon = 100.0 * rate / frequency as f64;
    let offset = terms.daysnc / terms.days;
    let first_discount = factor.powf(-offset);
    if !first_discount.is_finite() {
        return Err(ExcelError::Num.into());
    }
    let mut coupon_pv = 0.0;
    let mut discount = first_discount;
    for _ in 0..terms.count {
        coupon_pv += coupon * discount;
        discount /= factor;
        if !coupon_pv.is_finite() || !discount.is_finite() {
            return Err(ExcelError::Num.into());
        }
    }
    let redemption_pv = redemption * first_discount * factor.powi(-(terms.count as i32 - 1));
    let accrued = coupon * terms.daybs / terms.days;
    Ok(finite_number(redemption_pv + coupon_pv - accrued)?)
}

pub(super) fn fn_price(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> FunctionResult<f64> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let rate = required_number(ctx, args, 2)?;
        let yld = required_number(ctx, args, 3)?;
        let redemption = required_number(ctx, args, 4)?;
        let frequency = parse_frequency(ctx, args, 5)?;
        let basis = parse_basis(ctx, args, 6)?;
        bond_price(
            ctx, system, settlement, maturity, rate, yld, redemption, frequency, basis,
        )
    })();
    function_result_value(result)
}

pub(super) fn fn_yield(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> FunctionResult<f64> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let rate = required_number(ctx, args, 2)?;
        let price = required_number(ctx, args, 3)?;
        let redemption = required_number(ctx, args, 4)?;
        let frequency = parse_frequency(ctx, args, 5)?;
        let basis = parse_basis(ctx, args, 6)?;
        if price <= 0.0 || rate < 0.0 || redemption <= 0.0 {
            return Err(ExcelError::Num.into());
        }
        let _ = coupon_period(system, settlement, maturity, frequency)?;
        let eval = |ctx: &mut dyn FunctionContext, yld: f64| -> FunctionResult<f64> {
            match bond_price(
                ctx, system, settlement, maturity, rate, yld, redemption, frequency, basis,
            ) {
                Ok(value) => Ok(value - price),
                Err(teburu_calc::error::FunctionError::Excel(_)) => Ok(f64::NAN),
                Err(other) => Err(other),
            }
        };
        let low = 0.0;
        let high = 100.0;
        if let Some(solution) = bisect_bracket(ctx, eval, low, high, 1e-12)? {
            let check = eval(ctx, solution)?;
            if check.is_finite() && check.abs() <= 1e-6 {
                return Ok(finite_number(solution)?);
            }
        }
        // Expand upper bound deterministically for very high yields.
        let mut lower = 0.0;
        let mut upper = 100.0;
        while upper < 1e7 {
            ctx.consume_fuel(1)?;
            let f_low = eval(ctx, lower)?;
            let f_high = eval(ctx, upper)?;
            if f_low.is_finite()
                && f_high.is_finite()
                && f_low.signum() != f_high.signum()
                && let Some(solution) = bisect_bracket(ctx, eval, lower, upper, 1e-12)?
            {
                let check = eval(ctx, solution)?;
                if check.is_finite() && check.abs() <= 1e-6 {
                    return Ok(finite_number(solution)?);
                }
            }
            lower = upper;
            upper *= 4.0;
        }
        Err(ExcelError::Num.into())
    })();
    function_result_value(result)
}

#[expect(
    clippy::too_many_arguments,
    reason = "signature mirrors the underlying API/protocol shape"
)]
fn bond_duration(
    ctx: &mut dyn FunctionContext,
    system: DateSystem,
    settlement: f64,
    maturity: f64,
    coupon_rate: f64,
    yld: f64,
    frequency: i64,
    basis: i64,
) -> FunctionResult<f64> {
    if coupon_rate < 0.0 || yld < 0.0 {
        return Err(ExcelError::Num.into());
    }
    let terms = coupon_terms(system, settlement, maturity, frequency, basis)?;
    if terms.days <= 0.0 || terms.count <= 0 || terms.count > 1_000_000 {
        return Err(ExcelError::Num.into());
    }
    ctx.consume_fuel(terms.count as u64)?;
    let per_yield = yld / frequency as f64;
    let factor = 1.0 + per_yield;
    if factor <= 0.0 {
        return Err(ExcelError::Num.into());
    }
    let coupon = 100.0 * coupon_rate / frequency as f64;
    let offset = terms.daysnc / terms.days;
    let mut pv_total = 0.0;
    let mut weighted = 0.0;
    for k in 0..terms.count {
        let time_periods = k as f64 + offset;
        let discount = factor.powf(-time_periods);
        if !discount.is_finite() {
            return Err(ExcelError::Num.into());
        }
        let mut cashflow = coupon;
        if k == terms.count - 1 {
            cashflow += 100.0;
        }
        let pv = cashflow * discount;
        pv_total += pv;
        weighted += pv * time_periods / frequency as f64;
    }
    if pv_total == 0.0 || !pv_total.is_finite() {
        return Err(ExcelError::Num.into());
    }
    Ok(finite_number(weighted / pv_total)?)
}

pub(super) fn fn_duration(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> FunctionResult<f64> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let coupon = required_number(ctx, args, 2)?;
        let yld = required_number(ctx, args, 3)?;
        let frequency = parse_frequency(ctx, args, 4)?;
        let basis = parse_basis(ctx, args, 5)?;
        bond_duration(
            ctx, system, settlement, maturity, coupon, yld, frequency, basis,
        )
    })();
    function_result_value(result)
}

pub(super) fn fn_mduration(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> FunctionResult<f64> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let coupon = required_number(ctx, args, 2)?;
        let yld = required_number(ctx, args, 3)?;
        let frequency = parse_frequency(ctx, args, 4)?;
        let basis = parse_basis(ctx, args, 5)?;
        let duration = bond_duration(
            ctx, system, settlement, maturity, coupon, yld, frequency, basis,
        )?;
        let factor = 1.0 + yld / frequency as f64;
        if factor == 0.0 {
            return Err(ExcelError::Num.into());
        }
        Ok(finite_number(duration / factor)?)
    })();
    function_result_value(result)
}

fn tbill_days(system: DateSystem, settlement: f64, maturity: f64) -> Result<f64, ExcelError> {
    let start = serial_floor(system, settlement)?;
    let end = serial_floor(system, maturity)?;
    if end <= start {
        return Err(ExcelError::Num);
    }
    let days = end - start;
    if days > 366 {
        return Err(ExcelError::Num);
    }
    Ok(days as f64)
}

pub(super) fn fn_tbilleq(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let discount = required_number(ctx, args, 2)?;
        if discount <= 0.0 {
            return Err(ExcelError::Num);
        }
        let days = tbill_days(system, settlement, maturity)?;
        let denominator = 360.0 - discount * days;
        if denominator <= 0.0 {
            return Err(ExcelError::Num);
        }
        finite_number(365.0 * discount / denominator)
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_tbillprice(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let discount = required_number(ctx, args, 2)?;
        if discount <= 0.0 {
            return Err(ExcelError::Num);
        }
        let days = tbill_days(system, settlement, maturity)?;
        finite_number(100.0 * (1.0 - discount * days / 360.0))
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_tbillyield(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let price = required_number(ctx, args, 2)?;
        if price <= 0.0 || price > 100.0 {
            return Err(ExcelError::Num);
        }
        let days = tbill_days(system, settlement, maturity)?;
        finite_number((100.0 - price) / price * 360.0 / days)
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_effect(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let nominal = required_number(ctx, args, 0)?;
        let periods = required_number(ctx, args, 1)?;
        let periods = periods.trunc();
        if nominal <= 0.0 || periods < 1.0 {
            return Err(ExcelError::Num);
        }
        finite_number((1.0 + nominal / periods).powf(periods) - 1.0)
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_nominal(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let effect = required_number(ctx, args, 0)?;
        let periods = required_number(ctx, args, 1)?;
        let periods = periods.trunc();
        if effect <= 0.0 || periods < 1.0 {
            return Err(ExcelError::Num);
        }
        finite_number(periods * ((1.0 + effect).powf(1.0 / periods) - 1.0))
    })();
    Ok(excel_from(result, number_value))
}

fn fraction_denominator(value: f64) -> Result<(f64, f64), ExcelError> {
    if !value.is_finite() {
        return Err(ExcelError::Num);
    }
    let denominator = value.trunc();
    if denominator < 0.0 {
        return Err(ExcelError::Num);
    }
    if denominator == 0.0 {
        return Err(ExcelError::Div0);
    }
    let scale = 10f64.powf(denominator.log10().ceil());
    Ok((denominator, scale))
}

pub(super) fn fn_dollarde(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let fractional = required_number(ctx, args, 0)?;
        let fraction = required_number(ctx, args, 1)?;
        let (denominator, scale) = fraction_denominator(fraction)?;
        let whole = fractional.trunc();
        let fraction_part = fractional - whole;
        finite_number(whole + fraction_part * scale / denominator)
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_dollarfr(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let decimal = required_number(ctx, args, 0)?;
        let fraction = required_number(ctx, args, 1)?;
        let (denominator, scale) = fraction_denominator(fraction)?;
        let whole = decimal.trunc();
        let fraction_part = decimal - whole;
        finite_number(whole + fraction_part * denominator / scale)
    })();
    Ok(excel_from(result, number_value))
}
