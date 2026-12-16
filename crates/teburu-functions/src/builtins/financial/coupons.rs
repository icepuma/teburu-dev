use super::{
    CallArg, CouponPeriod, DateSystem, ExcelError, FunctionContext, FunctionResult, Value,
    add_months_clamped, day_count_days, day_to_civil, excel_from, is_last_day_of_month,
    number_value, parse_basis, parse_frequency, required_number, serial_floor,
};

pub(super) fn coupon_period(
    system: DateSystem,
    settlement: f64,
    maturity: f64,
    frequency: i64,
) -> Result<CouponPeriod, ExcelError> {
    let settlement_day = serial_floor(system, settlement)?;
    let maturity_day = serial_floor(system, maturity)?;
    if settlement_day >= maturity_day {
        return Err(ExcelError::Num);
    }
    let months = 12 / frequency;
    let eom = is_last_day_of_month(system, maturity_day)?;
    let mut next = maturity_day;
    let mut previous = add_months_clamped(system, maturity_day, -months, eom)?;
    let mut guard = 0u32;
    while previous > settlement_day {
        guard += 1;
        if guard > 1_000_000 {
            return Err(ExcelError::Num);
        }
        next = previous;
        previous = add_months_clamped(system, previous, -months, eom)?;
    }
    let (ny, nm, _) = day_to_civil(system, next)?;
    let (my, mm, _) = day_to_civil(system, maturity_day)?;
    let month_difference = (i64::from(my) - i64::from(ny)) * 12 + (i64::from(mm) - i64::from(nm));
    if month_difference < 0 || month_difference % months != 0 {
        return Err(ExcelError::Num);
    }
    let count = month_difference / months + 1;
    Ok(CouponPeriod {
        previous,
        next,
        count,
    })
}

pub(super) fn coupon_days_in_period(
    basis: i64,
    frequency: i64,
    _system: DateSystem,
    previous: i64,
    next: i64,
) -> f64 {
    match basis {
        1 => (next - previous) as f64,
        0 | 2 | 4 => 360.0 / frequency as f64,
        3 => 365.0 / frequency as f64,
        _ => 0.0,
    }
}

pub(super) fn coupon_daybs(
    system: DateSystem,
    settlement: f64,
    maturity: f64,
    frequency: i64,
    basis: i64,
) -> Result<f64, ExcelError> {
    let period = coupon_period(system, settlement, maturity, frequency)?;
    let settlement_day = serial_floor(system, settlement)?;
    day_count_days(system, period.previous, settlement_day, basis).map(|days| days as f64)
}

pub(super) fn coupon_daysnc(
    system: DateSystem,
    settlement: f64,
    maturity: f64,
    frequency: i64,
    basis: i64,
) -> Result<f64, ExcelError> {
    let period = coupon_period(system, settlement, maturity, frequency)?;
    let settlement_day = serial_floor(system, settlement)?;
    let total = coupon_days_in_period(basis, frequency, system, period.previous, period.next);
    let elapsed = day_count_days(system, period.previous, settlement_day, basis)? as f64;
    Ok((total - elapsed).max(0.0))
}

fn coupon_days(
    system: DateSystem,
    settlement: f64,
    maturity: f64,
    frequency: i64,
    basis: i64,
) -> Result<f64, ExcelError> {
    let period = coupon_period(system, settlement, maturity, frequency)?;
    Ok(coupon_days_in_period(
        basis,
        frequency,
        system,
        period.previous,
        period.next,
    ))
}

pub(super) fn fn_coupdaybs(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let frequency = parse_frequency(ctx, args, 2)?;
        let basis = parse_basis(ctx, args, 3)?;
        coupon_daybs(system, settlement, maturity, frequency, basis)
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_coupdays(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let frequency = parse_frequency(ctx, args, 2)?;
        let basis = parse_basis(ctx, args, 3)?;
        coupon_days(system, settlement, maturity, frequency, basis)
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_coupdaysnc(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let frequency = parse_frequency(ctx, args, 2)?;
        let basis = parse_basis(ctx, args, 3)?;
        coupon_daysnc(system, settlement, maturity, frequency, basis)
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_coupncd(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let frequency = parse_frequency(ctx, args, 2)?;
        let _basis = parse_basis(ctx, args, 3)?;
        let period = coupon_period(system, settlement, maturity, frequency)?;
        Ok(period.next as f64)
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_coupnum(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let frequency = parse_frequency(ctx, args, 2)?;
        let _basis = parse_basis(ctx, args, 3)?;
        let period = coupon_period(system, settlement, maturity, frequency)?;
        Ok(period.count as f64)
    })();
    Ok(excel_from(result, number_value))
}

pub(super) fn fn_couppcd(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let frequency = parse_frequency(ctx, args, 2)?;
        let _basis = parse_basis(ctx, args, 3)?;
        let period = coupon_period(system, settlement, maturity, frequency)?;
        Ok(period.previous as f64)
    })();
    Ok(excel_from(result, number_value))
}
