use super::{
    CallArg, ExcelError, FunctionContext, FunctionResult, Quote, Stub, Value, add_months_clamped,
    bisect_bracket, coupon_days_in_period, day_count_days, day_to_civil, excel_from, finite_number,
    is_last_day_of_month, number_value, parse_basis, parse_frequency, required_number,
    serial_floor,
};

fn odd_quote(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    stub: Stub,
    quote: Quote,
) -> Result<f64, ExcelError> {
    let system = ctx.date_system();
    let settlement = serial_floor(system, required_number(ctx, args, 0)?)?;
    let maturity = serial_floor(system, required_number(ctx, args, 1)?)?;
    let start = serial_floor(system, required_number(ctx, args, 2)?)?;
    let (end, index) = match stub {
        Stub::First => (serial_floor(system, required_number(ctx, args, 3)?)?, 4),
        Stub::Last => (maturity, 3),
    };
    let rate = required_number(ctx, args, index)?;
    let input = required_number(ctx, args, index + 1)?;
    let redemption = required_number(ctx, args, index + 2)?;
    let frequency = parse_frequency(ctx, args, index + 3)?;
    let basis = parse_basis(ctx, args, index + 4)?;
    if start >= settlement
        || settlement >= end
        || rate < 0.0
        || redemption <= 0.0
        || matches!(quote, Quote::Price) && input < 0.0
        || matches!(quote, Quote::Yield) && input <= 0.0
    {
        return Err(ExcelError::Num);
    }
    let months = 12 / frequency;
    let (anchor, step) = match stub {
        Stub::First => (end, -months),
        Stub::Last => (start, months),
    };
    let eom = is_last_day_of_month(system, anchor)?;
    let boundary = |offset| add_months_clamped(system, anchor, offset, eom);
    let mut full = 0.0;
    let mut accrued = 0.0;
    let mut remaining = 0.0;
    let mut prev = anchor;
    let mut offset = step;
    loop {
        let next = boundary(offset)?;
        let (left, right) = (prev.min(next), prev.max(next));
        let days = match stub {
            Stub::First => coupon_days_in_period(basis, frequency, system, left, right),
            Stub::Last => day_count_days(system, left, right, basis)? as f64,
        };
        let a = left.max(start);
        let b = right.min(end);
        let split = settlement.clamp(a, b);
        let fraction = |from, to| day_count_days(system, from, to, basis).map(|d| d as f64 / days);
        full += fraction(a, b)?;
        accrued += fraction(a, split)?;
        remaining += fraction(split, b)?;
        if next <= start || next >= end {
            break;
        }
        prev = next;
        offset += step;
    }
    let f = frequency as f64;
    let coupon = 100.0 * rate / f;
    let interest = coupon * accrued;
    if matches!(stub, Stub::Last) {
        let payment = redemption + coupon * full;
        return finite_number(match quote {
            Quote::Price => payment / (1.0 + input / f * remaining) - interest,
            Quote::Yield => (payment / (input + interest) - 1.0) * f / remaining,
        });
    }
    let (y, m, _) = day_to_civil(system, end)?;
    let (my, mm, _) = day_to_civil(system, maturity)?;
    let span = i64::from(my - y) * 12 + i64::from(mm) - i64::from(m);
    if span <= 0 || span % months != 0 || boundary(span)? != maturity {
        return Err(ExcelError::Num);
    }
    let n = (span / months) as f64;
    let price = |yld: f64| {
        let q = yld / f;
        let log = q.ln_1p();
        let exponent = -n * log;
        let annuity = if q == 0.0 { n } else { -exponent.exp_m1() / q };
        (coupon * (full + annuity) + redemption * exponent.exp()) * (-remaining * log).exp()
            - interest
    };
    match quote {
        Quote::Price => finite_number(price(input)),
        Quote::Yield => bisect_bracket(|y| price(y) - input, 0.0, 1e6, 1e-12)
            .filter(|&y| (price(y) - input).abs() <= 1e-6)
            .ok_or(ExcelError::Num),
    }
}

pub(super) fn fn_oddfprice(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    Ok(excel_from(
        odd_quote(ctx, args, Stub::First, Quote::Price),
        number_value,
    ))
}

pub(super) fn fn_oddfyield(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    Ok(excel_from(
        odd_quote(ctx, args, Stub::First, Quote::Yield),
        number_value,
    ))
}

pub(super) fn fn_oddlprice(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    Ok(excel_from(
        odd_quote(ctx, args, Stub::Last, Quote::Price),
        number_value,
    ))
}

pub(super) fn fn_oddlyield(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    Ok(excel_from(
        odd_quote(ctx, args, Stub::Last, Quote::Yield),
        number_value,
    ))
}
