//! Financial worksheet functions (M6-12).
//!
//! This module implements the complete financial inventory: time-value-of-money
//! (`FV`, `PV`, `PMT`, `IPMT`, `PPMT`, `NPER`, `RATE`, `PDURATION`, `RRI`,
//! `FVSCHEDULE`, `CUMIPMT`, `CUMPRINC`, `ISPMT`), cash-flow analysis (`NPV`,
//! `XNPV`, `IRR`, `XIRR`, `MIRR`), depreciation (`SLN`, `SYD`, `DB`, `DDB`,
//! `VDB`, `AMORLINC`, `AMORDEGRC`), day-count and bond/T-bill/securities
//! functions (`ACCRINT`, `ACCRINTM`, `COUP*`, `DISC`, `DURATION`, `INTRATE`,
//! `MDURATION`, `PRICE`, `PRICEDISC`, `PRICEMAT`, `RECEIVED`, `TBILL*`,
//! `YIELD`, `YIELDDISC`, `YIELDMAT`, and the odd first/last coupon variants),
//! and effective/nominal/fractional-dollar helpers (`EFFECT`, `NOMINAL`,
//! `DOLLARDE`, `DOLLARFR`).
//!
//! # Semantics and numerical policy
//!
//! * Day-count basis codes follow Excel: `0` = US (NASD) 30/360, `1` =
//!   actual/actual, `2` = actual/360, `3` = actual/365, `4` = European
//!   30/360. Date serial conversion uses the workbook's injected date system
//!   (`1900` or `1904`) and floors fractional serials.
//! * All rates are per-period rates unless the function documents an annual
//!   rate. Cash-flow timing follows Excel: `NPV` discounts the first supplied
//!   value one period, `IRR`/`XIRR`/`MIRR` treat the first value as time zero.
//! * Iterative solvers use deterministic Newton or bisection steps with fixed
//!   iteration limits; non-convergence or non-finite values return `#NUM!`.
//! * All arguments are coerced through the shared coercion helpers and read
//!   locale/date-system from [`FunctionContext`]; no host state is touched.
//!   Invalid domains return Excel error values (`#NUM!`, `#VALUE!`,
//!   `#DIV/0!`), never panics or `NaN`/infinity outputs.
//! * Odd first/last coupon pricing (`ODDFPRICE`/`ODDFYIELD`/`ODDLPRICE`/
//!   `ODDLYIELD`) splits accrual at coupon boundaries. Odd last yield uses
//!   simple interest. Basis and month-end conventions are documented in `docs/functions/PARITY-NOTES.md` (`FIN-*`).

mod cash_flows;
mod coupons;
mod depreciation;
mod odd_coupons;
mod payments;
mod securities;

use cash_flows::{fn_irr, fn_mirr, fn_npv, fn_xirr, fn_xnpv};
use coupons::{
    coupon_daybs, coupon_days_in_period, coupon_daysnc, coupon_period, fn_coupdaybs, fn_coupdays,
    fn_coupdaysnc, fn_coupncd, fn_coupnum, fn_couppcd,
};
use depreciation::{fn_amordegrc, fn_amorlinc, fn_db, fn_ddb, fn_sln, fn_syd, fn_vdb};
use odd_coupons::{fn_oddfprice, fn_oddfyield, fn_oddlprice, fn_oddlyield};
use payments::{
    bisect_bracket, collect_series, fn_cumipmt, fn_cumprinc, fn_fv, fn_fvschedule, fn_ipmt,
    fn_ispmt, fn_nper, fn_pduration, fn_pmt, fn_ppmt, fn_pv, fn_rate, fn_rri,
};
use securities::{
    fn_accrint, fn_accrintm, fn_disc, fn_dollarde, fn_dollarfr, fn_duration, fn_effect, fn_intrate,
    fn_mduration, fn_nominal, fn_price, fn_pricedisc, fn_pricemat, fn_received, fn_tbilleq,
    fn_tbillprice, fn_tbillyield, fn_yield, fn_yielddisc, fn_yieldmat,
};

use teburu_core::date::{CivilDate, DateSystem, days_in_month};
use teburu_core::value::ExcelError;

use teburu_calc::coerce::coerce_to_number;
use teburu_calc::error::FunctionResult;
use teburu_calc::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use teburu_calc::value::{Array, Value};

use super::{meta, register_native};
use teburu_calc::helpers::{
    arg_bool_or, arg_number, arg_number_or, arg_raw, is_missing_slot, number_value, trunc_i64,
};

fn cat() -> FunctionCategory {
    FunctionCategory::Financial
}

pub(crate) fn register(registry: &mut FunctionRegistry) -> Result<(), RegistryError> {
    let c = cat();
    register_native(
        registry,
        meta("ACCRINT", 6, Some(8), c),
        "ACCRINT",
        fn_accrint,
    )?;
    register_native(
        registry,
        meta("ACCRINTM", 4, Some(5), c),
        "ACCRINTM",
        fn_accrintm,
    )?;
    register_native(
        registry,
        meta("AMORDEGRC", 6, Some(7), c),
        "AMORDEGRC",
        fn_amordegrc,
    )?;
    register_native(
        registry,
        meta("AMORLINC", 6, Some(7), c),
        "AMORLINC",
        fn_amorlinc,
    )?;
    register_native(
        registry,
        meta("COUPDAYBS", 3, Some(4), c),
        "COUPDAYBS",
        fn_coupdaybs,
    )?;
    register_native(
        registry,
        meta("COUPDAYS", 3, Some(4), c),
        "COUPDAYS",
        fn_coupdays,
    )?;
    register_native(
        registry,
        meta("COUPDAYSNC", 3, Some(4), c),
        "COUPDAYSNC",
        fn_coupdaysnc,
    )?;
    register_native(
        registry,
        meta("COUPNCD", 3, Some(4), c),
        "COUPNCD",
        fn_coupncd,
    )?;
    register_native(
        registry,
        meta("COUPNUM", 3, Some(4), c),
        "COUPNUM",
        fn_coupnum,
    )?;
    register_native(
        registry,
        meta("COUPPCD", 3, Some(4), c),
        "COUPPCD",
        fn_couppcd,
    )?;
    register_native(
        registry,
        meta("CUMIPMT", 6, Some(6), c),
        "CUMIPMT",
        fn_cumipmt,
    )?;
    register_native(
        registry,
        meta("CUMPRINC", 6, Some(6), c),
        "CUMPRINC",
        fn_cumprinc,
    )?;
    register_native(registry, meta("DB", 4, Some(5), c), "DB", fn_db)?;
    register_native(registry, meta("DDB", 4, Some(5), c), "DDB", fn_ddb)?;
    register_native(registry, meta("DISC", 4, Some(5), c), "DISC", fn_disc)?;
    register_native(
        registry,
        meta("DOLLARDE", 2, Some(2), c),
        "DOLLARDE",
        fn_dollarde,
    )?;
    register_native(
        registry,
        meta("DOLLARFR", 2, Some(2), c),
        "DOLLARFR",
        fn_dollarfr,
    )?;
    register_native(
        registry,
        meta("DURATION", 5, Some(6), c),
        "DURATION",
        fn_duration,
    )?;
    register_native(registry, meta("EFFECT", 2, Some(2), c), "EFFECT", fn_effect)?;
    register_native(registry, meta("FV", 3, Some(5), c), "FV", fn_fv)?;
    register_native(
        registry,
        meta("FVSCHEDULE", 2, Some(2), c).with_arg_mode(ArgMode::Reference),
        "FVSCHEDULE",
        fn_fvschedule,
    )?;
    register_native(
        registry,
        meta("INTRATE", 4, Some(5), c),
        "INTRATE",
        fn_intrate,
    )?;
    register_native(registry, meta("IPMT", 4, Some(6), c), "IPMT", fn_ipmt)?;
    register_native(
        registry,
        meta("IRR", 1, Some(2), c)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "IRR",
        fn_irr,
    )?;
    register_native(registry, meta("ISPMT", 4, Some(4), c), "ISPMT", fn_ispmt)?;
    register_native(
        registry,
        meta("MDURATION", 5, Some(6), c),
        "MDURATION",
        fn_mduration,
    )?;
    register_native(
        registry,
        meta("MIRR", 3, Some(3), c).with_arg_mode(ArgMode::Reference),
        "MIRR",
        fn_mirr,
    )?;
    register_native(
        registry,
        meta("NOMINAL", 2, Some(2), c),
        "NOMINAL",
        fn_nominal,
    )?;
    register_native(registry, meta("NPER", 3, Some(5), c), "NPER", fn_nper)?;
    register_native(
        registry,
        meta("NPV", 2, None, c)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "NPV",
        fn_npv,
    )?;
    register_native(
        registry,
        meta("ODDFPRICE", 8, Some(9), c),
        "ODDFPRICE",
        fn_oddfprice,
    )?;
    register_native(
        registry,
        meta("ODDFYIELD", 8, Some(9), c),
        "ODDFYIELD",
        fn_oddfyield,
    )?;
    register_native(
        registry,
        meta("ODDLPRICE", 7, Some(8), c),
        "ODDLPRICE",
        fn_oddlprice,
    )?;
    register_native(
        registry,
        meta("ODDLYIELD", 7, Some(8), c),
        "ODDLYIELD",
        fn_oddlyield,
    )?;
    register_native(
        registry,
        meta("PDURATION", 3, Some(3), c),
        "PDURATION",
        fn_pduration,
    )?;
    register_native(registry, meta("PMT", 3, Some(5), c), "PMT", fn_pmt)?;
    register_native(registry, meta("PPMT", 4, Some(6), c), "PPMT", fn_ppmt)?;
    register_native(registry, meta("PRICE", 6, Some(7), c), "PRICE", fn_price)?;
    register_native(
        registry,
        meta("PRICEDISC", 4, Some(5), c),
        "PRICEDISC",
        fn_pricedisc,
    )?;
    register_native(
        registry,
        meta("PRICEMAT", 5, Some(6), c),
        "PRICEMAT",
        fn_pricemat,
    )?;
    register_native(registry, meta("PV", 3, Some(5), c), "PV", fn_pv)?;
    register_native(registry, meta("RATE", 3, Some(6), c), "RATE", fn_rate)?;
    register_native(
        registry,
        meta("RECEIVED", 4, Some(5), c),
        "RECEIVED",
        fn_received,
    )?;
    register_native(registry, meta("RRI", 3, Some(3), c), "RRI", fn_rri)?;
    register_native(registry, meta("SLN", 3, Some(3), c), "SLN", fn_sln)?;
    register_native(registry, meta("SYD", 4, Some(4), c), "SYD", fn_syd)?;
    register_native(
        registry,
        meta("TBILLEQ", 3, Some(3), c),
        "TBILLEQ",
        fn_tbilleq,
    )?;
    register_native(
        registry,
        meta("TBILLPRICE", 3, Some(3), c),
        "TBILLPRICE",
        fn_tbillprice,
    )?;
    register_native(
        registry,
        meta("TBILLYIELD", 3, Some(3), c),
        "TBILLYIELD",
        fn_tbillyield,
    )?;
    register_native(registry, meta("VDB", 5, Some(7), c), "VDB", fn_vdb)?;
    register_native(
        registry,
        meta("XIRR", 2, Some(3), c)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "XIRR",
        fn_xirr,
    )?;
    register_native(
        registry,
        meta("XNPV", 3, Some(3), c)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "XNPV",
        fn_xnpv,
    )?;
    register_native(registry, meta("YIELD", 6, Some(7), c), "YIELD", fn_yield)?;
    register_native(
        registry,
        meta("YIELDDISC", 4, Some(5), c),
        "YIELDDISC",
        fn_yielddisc,
    )?;
    register_native(
        registry,
        meta("YIELDMAT", 5, Some(6), c),
        "YIELDMAT",
        fn_yieldmat,
    )?;
    Ok(())
}

fn excel_from<T>(result: Result<T, ExcelError>, f: impl FnOnce(T) -> Value) -> Value {
    match result {
        Ok(value) => f(value),
        Err(error) => Value::Error(error),
    }
}

fn function_result_value(result: FunctionResult<f64>) -> FunctionResult<Value> {
    match result {
        Ok(value) => Ok(number_value(value)),
        Err(teburu_calc::error::FunctionError::Excel(error)) => Ok(Value::Error(error)),
        Err(other) => Err(other),
    }
}

fn finite_number(value: f64) -> Result<f64, ExcelError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExcelError::Num)
    }
}

fn required_number(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> Result<f64, ExcelError> {
    if is_missing_slot(args, index) {
        return Err(ExcelError::Value);
    }
    arg_number(ctx, args, index).map_err(function_error_to_excel)
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as a map_err adapter over owned error values"
)]
fn function_error_to_excel(error: teburu_calc::error::FunctionError) -> ExcelError {
    match error {
        teburu_calc::error::FunctionError::Excel(error) => error,
        teburu_calc::error::FunctionError::Eval(_) => ExcelError::Num,
    }
}

fn parse_basis(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> Result<i64, ExcelError> {
    let basis = if is_missing_slot(args, index) {
        0.0
    } else {
        arg_number(ctx, args, index).map_err(function_error_to_excel)?
    };
    let Some(basis) = trunc_i64(basis) else {
        return Err(ExcelError::Num);
    };
    if !(0..=4).contains(&basis) {
        return Err(ExcelError::Num);
    }
    Ok(basis)
}

fn parse_frequency(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> Result<i64, ExcelError> {
    let frequency = required_number(ctx, args, index)?;
    let Some(frequency) = trunc_i64(frequency) else {
        return Err(ExcelError::Num);
    };
    if !matches!(frequency, 1 | 2 | 4) {
        return Err(ExcelError::Num);
    }
    Ok(frequency)
}

fn serial_floor(system: DateSystem, serial: f64) -> Result<i64, ExcelError> {
    if !serial.is_finite() || serial < 0.0 {
        return Err(ExcelError::Num);
    }
    let day = serial.floor();
    if day > system.max_serial() as f64 {
        return Err(ExcelError::Num);
    }
    Ok(day as i64)
}

fn day_to_civil(system: DateSystem, day: i64) -> Result<(i32, u8, u8), ExcelError> {
    if day < 0 || day > system.max_serial() {
        return Err(ExcelError::Num);
    }
    if system.is_fake_1900_leap_day(day) {
        return Ok((1900, 2, 29));
    }
    let date = system
        .serial_to_date_integer(day)
        .map_err(|_| ExcelError::Num)?;
    Ok((date.year(), date.month(), date.day()))
}

fn civil_to_serial(system: DateSystem, year: i32, month: u8, day: u8) -> Result<i64, ExcelError> {
    let date = CivilDate::new(year, month, day).map_err(|_| ExcelError::Num)?;
    system
        .date_to_serial_integer(date)
        .map_err(|_| ExcelError::Num)
}

fn is_last_day_of_month(system: DateSystem, day: i64) -> Result<bool, ExcelError> {
    let (year, month, date) = day_to_civil(system, day)?;
    let max_day = days_in_month(year, month).map_err(|_| ExcelError::Num)?;
    Ok(date == max_day)
}

fn add_months_clamped(
    system: DateSystem,
    day: i64,
    months: i64,
    end_of_month: bool,
) -> Result<i64, ExcelError> {
    let (year, month, date) = day_to_civil(system, day)?;
    let base = i64::from(year)
        .checked_mul(12)
        .and_then(|value| value.checked_add(i64::from(month) - 1))
        .ok_or(ExcelError::Num)?;
    let total = base.checked_add(months).ok_or(ExcelError::Num)?;
    let target_year = total.div_euclid(12);
    let target_month = total.rem_euclid(12) + 1;
    if !(1..=9999).contains(&target_year) {
        return Err(ExcelError::Num);
    }
    let target_year = i32::try_from(target_year).map_err(|_| ExcelError::Num)?;
    let target_month = u8::try_from(target_month).map_err(|_| ExcelError::Num)?;
    let max_day = days_in_month(target_year, target_month).map_err(|_| ExcelError::Num)?;
    let target_day = if end_of_month {
        max_day
    } else {
        date.min(max_day)
    };
    civil_to_serial(system, target_year, target_month, target_day)
}

fn us30_360_days(start: (i32, u8, u8), end: (i32, u8, u8)) -> i64 {
    let (y1, m1, mut d1) = start;
    let (mut y2, mut m2, mut d2) = end;
    let start_last_feb = m1 == 2 && days_in_month(y1, m1).is_ok_and(|max| d1 == max);
    let end_last_feb = m2 == 2 && days_in_month(y2, m2).is_ok_and(|max| d2 == max);
    if start_last_feb && end_last_feb {
        d2 = 30;
    }
    if start_last_feb || d1 == 31 {
        d1 = 30;
    }
    if d2 == 31 && d1 >= 30 {
        d2 = 30;
    } else if d2 == 31 {
        d2 = 1;
        m2 += 1;
        if m2 > 12 {
            m2 = 1;
            y2 += 1;
        }
    }
    (i64::from(y2) - i64::from(y1)) * 360 + (i64::from(m2) - i64::from(m1)) * 30 + i64::from(d2)
        - i64::from(d1)
}

fn eu30_360_days(start: (i32, u8, u8), end: (i32, u8, u8)) -> i64 {
    let (y1, m1, d1) = start;
    let (y2, m2, d2) = end;
    (i64::from(y2) - i64::from(y1)) * 360
        + (i64::from(m2) - i64::from(m1)) * 30
        + i64::from(d2.min(30))
        - i64::from(d1.min(30))
}

fn day_count_days(system: DateSystem, start: i64, end: i64, basis: i64) -> Result<i64, ExcelError> {
    match basis {
        0 => {
            let start_parts = day_to_civil(system, start)?;
            let end_parts = day_to_civil(system, end)?;
            Ok(us30_360_days(start_parts, end_parts))
        }
        1..=3 => Ok(end - start),
        4 => {
            let start_parts = day_to_civil(system, start)?;
            let end_parts = day_to_civil(system, end)?;
            Ok(eu30_360_days(start_parts, end_parts))
        }
        _ => Err(ExcelError::Num),
    }
}

fn yearfrac_basis(system: DateSystem, start: f64, end: f64, basis: i64) -> Result<f64, ExcelError> {
    let start_day = serial_floor(system, start)?;
    let end_day = serial_floor(system, end)?;
    let days = day_count_days(system, start_day, end_day, basis)?;
    match basis {
        0 | 2 | 4 => Ok(days as f64 / 360.0),
        1 => Ok(days as f64
            / super::actual_year_length(
                day_to_civil(system, start_day)?,
                day_to_civil(system, end_day)?,
            )),
        3 => Ok(days as f64 / 365.0),
        _ => Err(ExcelError::Num),
    }
}

struct CouponPeriod {
    previous: i64,
    next: i64,
    count: i64,
}

struct CouponTerms {
    daybs: f64,
    daysnc: f64,
    days: f64,
    count: i64,
}

// Odd coupon securities. Split the stub at regular coupon boundaries once,
// before solving for the yield. Each boundary uses the same month anchor.
#[derive(Clone, Copy)]
enum Stub {
    First,
    Last,
}
#[derive(Clone, Copy)]
enum Quote {
    Price,
    Yield,
}
