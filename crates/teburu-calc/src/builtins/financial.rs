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
//! * Solvers (`RATE`, `IRR`, `XIRR`, `YIELD`, `ODDFYIELD`, `ODDLYIELD`) are
//!   deterministic Newton/bisection hybrids with bracket bounds and fixed
//!   iteration limits; non-convergence or non-finite values return `#NUM!`.
//! * All arguments are coerced through the shared coercion helpers and read
//!   locale/date-system from [`FunctionContext`]; no host state is touched.
//!   Invalid domains return Excel error values (`#NUM!`, `#VALUE!`,
//!   `#DIV/0!`), never panics or `NaN`/infinity outputs.
//! * Odd first/last coupon pricing (`ODDFPRICE`/`ODDFYIELD`/`ODDLPRICE`/
//!   `ODDLYIELD`) uses a cash-flow dated-discount approximation documented as
//!   `conformance_pending` in `docs/functions/PARITY-NOTES.md` (`FIN-*`).

use teburu_core::date::{CivilDate, DateSystem, days_in_month};
use teburu_core::value::ExcelError;

use crate::coerce::coerce_to_number;
use crate::error::FunctionResult;
use crate::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use crate::value::{Array, Value};

use super::{
    arg_bool_or, arg_number, arg_number_or, arg_raw, is_missing_slot, meta, number_value,
    register_native, trunc_i64,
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

// ---------------------------------------------------------------------------
// Shared numeric/date helpers
// ---------------------------------------------------------------------------

fn excel_from<T>(result: Result<T, ExcelError>, f: impl FnOnce(T) -> Value) -> Value {
    match result {
        Ok(value) => f(value),
        Err(error) => Value::Error(error),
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
fn function_error_to_excel(error: crate::error::FunctionError) -> ExcelError {
    match error {
        crate::error::FunctionError::Excel(error) => error,
        crate::error::FunctionError::Eval(_) => ExcelError::Num,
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

fn days_in_year(year: i32) -> i64 {
    if days_in_month(year, 2).is_ok_and(|days| days == 29) {
        366
    } else {
        365
    }
}

fn yearfrac_basis(system: DateSystem, start: f64, end: f64, basis: i64) -> Result<f64, ExcelError> {
    let start_day = serial_floor(system, start)?;
    let end_day = serial_floor(system, end)?;
    let days = day_count_days(system, start_day, end_day, basis)?;
    match basis {
        0 | 2 | 4 => Ok(days as f64 / 360.0),
        1 => {
            if days == 0 {
                return Ok(0.0);
            }
            let (y1, _, _) = day_to_civil(system, start_day)?;
            let (y2, _, _) = day_to_civil(system, end_day)?;
            let denominator = if y1 == y2 {
                days_in_year(y1) as f64
            } else {
                let low = y1.min(y2);
                let high = y1.max(y2);
                let mut total = 0i64;
                for year in low..=high {
                    total += days_in_year(year);
                }
                total as f64 / f64::from(high - low + 1)
            };
            Ok(days as f64 / denominator)
        }
        3 => Ok(days as f64 / 365.0),
        _ => Err(ExcelError::Num),
    }
}

// ---------------------------------------------------------------------------
// TVM
// ---------------------------------------------------------------------------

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

fn fn_fv(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_pv(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_pmt(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_ipmt(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_ppmt(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_nper(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn bisect_bracket(
    mut f: impl FnMut(f64) -> f64,
    mut low: f64,
    mut high: f64,
    tolerance: f64,
) -> Option<f64> {
    let mut f_low = f(low);
    let mut f_high = f(high);
    if !f_low.is_finite() || !f_high.is_finite() {
        return None;
    }
    if f_low == 0.0 {
        return Some(low);
    }
    if f_high == 0.0 {
        return Some(high);
    }
    if f_low.signum() == f_high.signum() {
        return None;
    }
    for _ in 0..200 {
        let mid = 0.5 * (low + high);
        if (high - low).abs() <= tolerance * (1.0 + mid.abs()) {
            return Some(mid);
        }
        let f_mid = f(mid);
        if !f_mid.is_finite() {
            return None;
        }
        if f_mid == 0.0 {
            return Some(mid);
        }
        if f_low.signum() == f_mid.signum() {
            low = mid;
            f_low = f_mid;
        } else {
            high = mid;
            f_high = f_mid;
        }
    }
    let _ = f_high;
    Some(0.5 * (low + high))
}

fn solve_tvm_rate(
    nper: f64,
    pmt: f64,
    pv: f64,
    fv: f64,
    kind: f64,
    guess: f64,
) -> Result<f64, ExcelError> {
    let mut eval = |r: f64| -> f64 { tvm_zero(r, nper, pmt, pv, fv, kind) };
    if !nper.is_finite() || nper <= 0.0 || !pmt.is_finite() || !pv.is_finite() || !fv.is_finite() {
        return Err(ExcelError::Num);
    }
    if eval(0.0).abs() <= 1e-14 {
        return Ok(0.0);
    }
    // Newton from the guess first.
    let mut rate = if guess.is_finite() && guess > -1.0 {
        guess
    } else {
        0.1
    };
    for _ in 0..100 {
        let value = eval(rate);
        if !value.is_finite() {
            break;
        }
        if value.abs() <= 1e-12 * (1.0 + (pv.abs() + fv.abs())) {
            return finite_number(rate);
        }
        let step = (rate.abs() * 1e-6).max(1e-7);
        let deriv = (eval(rate + step) - eval(rate - step)) / (2.0 * step);
        if !deriv.is_finite() || deriv == 0.0 {
            break;
        }
        let next = rate - value / deriv;
        if !next.is_finite() || next <= -1.0 || next > 1e9 {
            break;
        }
        if (next - rate).abs() <= 1e-13 * (1.0 + next.abs()) {
            let check = eval(next);
            if check.is_finite() && check.abs() <= 1e-8 * (1.0 + pv.abs() + fv.abs()) {
                return finite_number(next);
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
        let low = window[0];
        let high = window[1];
        let f_low = eval(low);
        let f_high = eval(high);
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
        if let Some(solution) = bisect_bracket(&mut eval, low, high, 1e-12)
            && eval(solution).is_finite()
        {
            return finite_number(solution);
        }
    }
    Err(ExcelError::Num)
}

fn fn_rate(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let nper = required_number(ctx, args, 0)?;
        let pmt = required_number(ctx, args, 1)?;
        let pv = required_number(ctx, args, 2)?;
        let fv = arg_number_or(ctx, args, 3, 0.0).map_err(function_error_to_excel)?;
        let kind = payment_type(ctx, args, 4)?;
        let guess = arg_number_or(ctx, args, 5, 0.1).map_err(function_error_to_excel)?;
        solve_tvm_rate(nper, pmt, pv, fv, kind, guess)
    })();
    Ok(excel_from(result, number_value))
}

fn fn_pduration(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_rri(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn collect_series(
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
    locale: &crate::coerce::Locale,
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

fn fn_fvschedule(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_cumipmt(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let rate = required_number(ctx, args, 0)?;
        let nper = required_number(ctx, args, 1)?;
        let pv = required_number(ctx, args, 2)?;
        let start = required_number(ctx, args, 3)?;
        let end = required_number(ctx, args, 4)?;
        let kind = payment_type(ctx, args, 5)?;
        if rate <= 0.0 || nper <= 0.0 || pv <= 0.0 {
            return Err(ExcelError::Num);
        }
        if !start.is_finite() || !end.is_finite() || start < 1.0 || end < start || end > nper {
            return Err(ExcelError::Num);
        }
        let start_i = start.trunc() as i64;
        let end_i = end.trunc() as i64;
        if end_i > 1_000_000 {
            return Err(ExcelError::Num);
        }
        let mut total = 0.0;
        for per in start_i..=end_i {
            total += ipmt_value(rate, per as f64, nper, pv, 0.0, kind)?;
            if !total.is_finite() {
                return Err(ExcelError::Num);
            }
        }
        finite_number(total)
    })();
    Ok(excel_from(result, number_value))
}

fn fn_cumprinc(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let rate = required_number(ctx, args, 0)?;
        let nper = required_number(ctx, args, 1)?;
        let pv = required_number(ctx, args, 2)?;
        let start = required_number(ctx, args, 3)?;
        let end = required_number(ctx, args, 4)?;
        let kind = payment_type(ctx, args, 5)?;
        if rate <= 0.0 || nper <= 0.0 || pv <= 0.0 {
            return Err(ExcelError::Num);
        }
        if !start.is_finite() || !end.is_finite() || start < 1.0 || end < start || end > nper {
            return Err(ExcelError::Num);
        }
        let start_i = start.trunc() as i64;
        let end_i = end.trunc() as i64;
        if end_i > 1_000_000 {
            return Err(ExcelError::Num);
        }
        let mut total = 0.0;
        for per in start_i..=end_i {
            total += ppmt_value(rate, per as f64, nper, pv, 0.0, kind)?;
            if !total.is_finite() {
                return Err(ExcelError::Num);
            }
        }
        finite_number(total)
    })();
    Ok(excel_from(result, number_value))
}

fn fn_ispmt(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

// ---------------------------------------------------------------------------
// Cash flows
// ---------------------------------------------------------------------------

fn fn_npv(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_xnpv(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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
    values: &[f64],
    guess: f64,
    eval: impl Fn(f64) -> f64 + Copy,
    lower_domain: f64,
    upper_domain: f64,
) -> Result<f64, ExcelError> {
    let scale: f64 = values.iter().map(|value| value.abs()).sum::<f64>().max(1.0);
    if !guess.is_finite() || guess <= lower_domain {
        return Err(ExcelError::Num);
    }
    let mut rate = guess;
    for _ in 0..100 {
        let value = eval(rate);
        if !value.is_finite() {
            break;
        }
        if value.abs() <= 1e-10 * scale {
            return finite_number(rate);
        }
        let step = (rate.abs() * 1e-6).max(1e-8);
        let deriv = (eval(rate + step) - eval(rate - step)) / (2.0 * step);
        if !deriv.is_finite() || deriv == 0.0 {
            break;
        }
        let next = rate - value / deriv;
        if !next.is_finite() || next <= lower_domain || next >= upper_domain {
            break;
        }
        if (next - rate).abs() <= 1e-13 * (1.0 + next.abs()) {
            let check = eval(next);
            if check.is_finite() && check.abs() <= 1e-7 * scale {
                return finite_number(next);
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
        let f_low = eval(low);
        let f_high = eval(high);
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
        if let Some(solution) = bisect_bracket(eval, low, high, 1e-12) {
            let check = eval(solution);
            if check.is_finite() && check.abs() <= 1e-6 * scale {
                return finite_number(solution);
            }
        }
    }
    Err(ExcelError::Num)
}

fn fn_irr(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let values = collect_series(ctx, args, 0)?;
        if values.len() < 2 {
            return Err(ExcelError::Num);
        }
        let has_positive = values.iter().any(|value| *value > 0.0);
        let has_negative = values.iter().any(|value| *value < 0.0);
        if !has_positive || !has_negative {
            return Err(ExcelError::Num);
        }
        let guess = arg_number_or(ctx, args, 1, 0.1).map_err(function_error_to_excel)?;
        solve_irr_like(
            &values,
            guess,
            |rate| npv_polynomial(rate, &values),
            -1.0,
            f64::INFINITY,
        )
    })();
    Ok(excel_from(result, number_value))
}

fn fn_xirr(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let values = collect_series(ctx, args, 0)?;
        let dates = date_series(ctx, args, 1)?;
        if values.len() != dates.len() || values.len() < 2 {
            return Err(ExcelError::Num);
        }
        let has_positive = values.iter().any(|value| *value > 0.0);
        let has_negative = values.iter().any(|value| *value < 0.0);
        if !has_positive || !has_negative {
            return Err(ExcelError::Num);
        }
        let guess = arg_number_or(ctx, args, 2, 0.1).map_err(function_error_to_excel)?;
        solve_irr_like(
            &values,
            guess,
            |rate| xnpv_value(rate, &values, &dates).unwrap_or(f64::NAN),
            -1.0,
            f64::INFINITY,
        )
    })();
    Ok(excel_from(result, number_value))
}

fn fn_mirr(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

// ---------------------------------------------------------------------------
// Depreciation
// ---------------------------------------------------------------------------

fn fn_sln(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let cost = required_number(ctx, args, 0)?;
        let salvage = required_number(ctx, args, 1)?;
        let life = required_number(ctx, args, 2)?;
        if life == 0.0 {
            return Err(ExcelError::Div0);
        }
        finite_number((cost - salvage) / life)
    })();
    Ok(excel_from(result, number_value))
}

fn fn_syd(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let cost = required_number(ctx, args, 0)?;
        let salvage = required_number(ctx, args, 1)?;
        let life = required_number(ctx, args, 2)?;
        let per = required_number(ctx, args, 3)?;
        if life <= 0.0 || per < 1.0 || per > life {
            return Err(ExcelError::Num);
        }
        let per = per.trunc();
        finite_number((cost - salvage) * (life - per + 1.0) * 2.0 / (life * (life + 1.0)))
    })();
    Ok(excel_from(result, number_value))
}

fn depreciation_rate(cost: f64, salvage: f64, life: f64) -> Result<f64, ExcelError> {
    if cost < 0.0 || salvage < 0.0 || life <= 0.0 || salvage > cost {
        return Err(ExcelError::Num);
    }
    if cost == 0.0 {
        return Ok(0.0);
    }
    if salvage == 0.0 {
        return Ok(1.0);
    }
    let raw = 1.0 - (salvage / cost).powf(1.0 / life);
    // Excel rounds the fixed-declining rate to three decimal places.
    finite_number((raw * 1000.0).round() / 1000.0)
}

fn fn_db(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let cost = required_number(ctx, args, 0)?;
        let salvage = required_number(ctx, args, 1)?;
        let life = required_number(ctx, args, 2)?;
        let period = required_number(ctx, args, 3)?;
        let month = if is_missing_slot(args, 4) {
            12.0
        } else {
            required_number(ctx, args, 4)?
        };
        let month = month.trunc();
        if !(1.0..=12.0).contains(&month) || period <= 0.0 {
            return Err(ExcelError::Num);
        }
        let life_trunc = life.trunc();
        if life_trunc <= 0.0 || period > life_trunc + 1.0 {
            return Err(ExcelError::Num);
        }
        if life_trunc < 1.0 {
            return Err(ExcelError::Num);
        }
        let rate = depreciation_rate(cost, salvage, life_trunc)?;
        let period_i = period.trunc() as i64;
        let life_i = life_trunc as i64;
        if period_i > 10_000_000 {
            return Err(ExcelError::Num);
        }
        let mut total = 0.0;
        let mut depreciation = 0.0;
        for current in 1..=period_i {
            if current == 1 {
                depreciation = cost * rate * month / 12.0;
            } else if current == life_i + 1 && month < 12.0 {
                depreciation = (cost - total) * rate * (12.0 - month) / 12.0;
            } else {
                depreciation = (cost - total) * rate;
            }
            if !depreciation.is_finite() {
                return Err(ExcelError::Num);
            }
            total += depreciation;
        }
        finite_number(depreciation)
    })();
    Ok(excel_from(result, number_value))
}

fn fn_ddb(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let cost = required_number(ctx, args, 0)?;
        let salvage = required_number(ctx, args, 1)?;
        let life = required_number(ctx, args, 2)?;
        let period = required_number(ctx, args, 3)?;
        let factor = if is_missing_slot(args, 4) {
            2.0
        } else {
            required_number(ctx, args, 4)?
        };
        if cost < 0.0 || salvage < 0.0 || life <= 0.0 || period <= 0.0 || factor <= 0.0 {
            return Err(ExcelError::Num);
        }
        if period > life || salvage > cost {
            return Err(ExcelError::Num);
        }
        let rate = factor / life;
        let period_int = period.trunc();
        if period_int > 1e9 {
            return Err(ExcelError::Num);
        }
        let previous_periods = period_int - 1.0;
        let book_before = if rate >= 1.0 {
            if previous_periods > 0.0 {
                salvage
            } else {
                cost
            }
        } else {
            cost * (1.0 - rate).powf(previous_periods)
        };
        let declining = book_before * rate;
        let remaining_depreciable = (book_before - salvage).max(0.0);
        let depreciation = declining.min(remaining_depreciable);
        finite_number(depreciation)
    })();
    Ok(excel_from(result, number_value))
}

fn fn_vdb(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let cost = required_number(ctx, args, 0)?;
        let salvage = required_number(ctx, args, 1)?;
        let life = required_number(ctx, args, 2)?;
        let start = required_number(ctx, args, 3)?;
        let end = required_number(ctx, args, 4)?;
        let factor = if is_missing_slot(args, 5) {
            2.0
        } else {
            required_number(ctx, args, 5)?
        };
        let no_switch = arg_bool_or(ctx, args, 6, false).map_err(function_error_to_excel)?;
        if cost < 0.0
            || salvage < 0.0
            || life <= 0.0
            || factor <= 0.0
            || start < 0.0
            || end < start
            || end > life
            || salvage > cost
        {
            return Err(ExcelError::Num);
        }
        if end - start > 1_000_000.0 {
            return Err(ExcelError::Num);
        }
        if start == end {
            return Ok(0.0);
        }
        let last = end.ceil().max(1.0) as i64;
        let mut book = cost;
        let mut total = 0.0;
        let rate = factor / life;
        for period in 1..=last {
            if book <= salvage {
                break;
            }
            let period_start = (period - 1) as f64;
            let period_end = period as f64;
            let ddb_dep = {
                let declining = book * rate;
                let remaining = (book - salvage).max(0.0);
                declining.min(remaining)
            };
            let dep = if no_switch {
                ddb_dep
            } else {
                let remaining_life = (life - period_start).max(1.0);
                let straight = (book - salvage).max(0.0) / remaining_life;
                ddb_dep.max(straight)
            };
            let overlap_start = start.max(period_start);
            let overlap_end = end.min(period_end);
            if overlap_end > overlap_start {
                let fraction = (overlap_end - overlap_start).min(1.0);
                total += dep * fraction;
                if !total.is_finite() {
                    return Err(ExcelError::Num);
                }
            }
            book -= dep;
        }
        finite_number(total)
    })();
    Ok(excel_from(result, number_value))
}

fn dep_serial_dates(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> Result<(DateSystem, f64, f64, i64), ExcelError> {
    let system = ctx.date_system();
    let purchased = required_number(ctx, args, 1)?;
    let first_period = required_number(ctx, args, 2)?;
    let parsed_purchase = serial_floor(system, purchased)?;
    let parsed_first = serial_floor(system, first_period)?;
    if parsed_first < parsed_purchase {
        return Err(ExcelError::Num);
    }
    let basis = parse_basis(ctx, args, 6)?;
    let _ = parsed_purchase;
    let _ = parsed_first;
    let purchase = purchased.floor();
    let first = first_period.floor();
    Ok((system, purchase, first, basis))
}

fn fn_amorlinc(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let cost = required_number(ctx, args, 0)?;
        let (system, purchased, first_period, basis) = dep_serial_dates(ctx, args)?;
        let salvage = required_number(ctx, args, 3)?;
        let period = required_number(ctx, args, 4)?;
        let rate = required_number(ctx, args, 5)?;
        if cost < 0.0 || salvage < 0.0 || salvage > cost || rate < 0.0 || period < 0.0 {
            return Err(ExcelError::Num);
        }
        let period_int = period.trunc() as i64;
        if period_int > 10_000_000 {
            return Err(ExcelError::Num);
        }
        let initial_fraction = yearfrac_basis(system, purchased, first_period, basis)?;
        let depreciable = cost - salvage;
        let first_dep = (cost * rate * initial_fraction).min(depreciable);
        if period_int == 0 {
            return finite_number(first_dep);
        }
        let annual = cost * rate;
        let mut remaining = (depreciable - first_dep).max(0.0);
        let mut dep = 0.0;
        for _ in 1..=period_int {
            dep = annual.min(remaining);
            remaining -= dep;
            if remaining <= 0.0 {
                break;
            }
        }
        finite_number(dep)
    })();
    Ok(excel_from(result, number_value))
}

fn fn_amordegrc(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let cost = required_number(ctx, args, 0)?;
        let (system, purchased, first_period, basis) = dep_serial_dates(ctx, args)?;
        let salvage = required_number(ctx, args, 3)?;
        let period = required_number(ctx, args, 4)?;
        let rate = required_number(ctx, args, 5)?;
        if cost < 0.0 || salvage < 0.0 || salvage > cost || rate < 0.0 || period < 0.0 {
            return Err(ExcelError::Num);
        }
        let period_int = period.trunc() as i64;
        let life = if rate > 0.0 { 1.0 / rate } else { 0.0 };
        let coefficient = if life < 3.0 {
            1.0
        } else if life < 5.0 {
            1.5
        } else if life <= 6.0 {
            2.0
        } else {
            2.5
        };
        let adjusted_rate = rate * coefficient;
        let initial_fraction = yearfrac_basis(system, purchased, first_period, basis)?;
        let depreciable = cost - salvage;
        if period_int == 0 {
            return finite_number(
                (cost * adjusted_rate * initial_fraction)
                    .round()
                    .min(depreciable),
            );
        }
        if period_int > 10_000_000 {
            return Err(ExcelError::Num);
        }
        let mut accumulated = (cost * adjusted_rate * initial_fraction)
            .round()
            .min(depreciable);
        let mut dep = accumulated;
        for current in 1..=period_int {
            if current == 1 {
                // period 1 reports the first full period on the remaining base.
                let remaining = (cost - accumulated - salvage).max(0.0);
                dep = ((cost - accumulated) * adjusted_rate)
                    .round()
                    .min(remaining);
            } else {
                let remaining = (cost - accumulated - salvage).max(0.0);
                dep = ((cost - accumulated) * adjusted_rate)
                    .round()
                    .min(remaining);
            }
            accumulated += dep;
            if accumulated >= depreciable && current < period_int {
                dep = 0.0;
            }
        }
        finite_number(dep)
    })();
    Ok(excel_from(result, number_value))
}

// ---------------------------------------------------------------------------
// Day count and coupon schedule
// ---------------------------------------------------------------------------

struct CouponPeriod {
    previous: i64,
    next: i64,
    count: i64,
}

fn coupon_period(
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

fn coupon_days_in_period(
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

fn coupon_daybs(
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

fn coupon_daysnc(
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

fn fn_coupdaybs(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_coupdays(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_coupdaysnc(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_coupncd(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_coupnum(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_couppcd(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

// ---------------------------------------------------------------------------
// Securities / bonds / T-bills
// ---------------------------------------------------------------------------

fn fn_accrintm(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_accrint(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_disc(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_pricedisc(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_yielddisc(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_intrate(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_received(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_pricemat(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_yieldmat(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

struct CouponTerms {
    daybs: f64,
    daysnc: f64,
    days: f64,
    count: i64,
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
    system: DateSystem,
    settlement: f64,
    maturity: f64,
    rate: f64,
    yld: f64,
    redemption: f64,
    frequency: i64,
    basis: i64,
) -> Result<f64, ExcelError> {
    if rate < 0.0 || yld < 0.0 || redemption <= 0.0 {
        return Err(ExcelError::Num);
    }
    let terms = coupon_terms(system, settlement, maturity, frequency, basis)?;
    if terms.days <= 0.0 || terms.count <= 0 || terms.count > 1_000_000 {
        return Err(ExcelError::Num);
    }
    let per_yield = yld / frequency as f64;
    let factor = 1.0 + per_yield;
    if factor <= 0.0 {
        return Err(ExcelError::Num);
    }
    let coupon = 100.0 * rate / frequency as f64;
    let offset = terms.daysnc / terms.days;
    let first_discount = factor.powf(-offset);
    if !first_discount.is_finite() {
        return Err(ExcelError::Num);
    }
    let mut coupon_pv = 0.0;
    let mut discount = first_discount;
    for _ in 0..terms.count {
        coupon_pv += coupon * discount;
        discount /= factor;
        if !coupon_pv.is_finite() || !discount.is_finite() {
            return Err(ExcelError::Num);
        }
    }
    let redemption_pv = redemption * first_discount * factor.powi(-(terms.count as i32 - 1));
    let accrued = coupon * terms.daybs / terms.days;
    finite_number(redemption_pv + coupon_pv - accrued)
}

fn fn_price(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let rate = required_number(ctx, args, 2)?;
        let yld = required_number(ctx, args, 3)?;
        let redemption = required_number(ctx, args, 4)?;
        let frequency = parse_frequency(ctx, args, 5)?;
        let basis = parse_basis(ctx, args, 6)?;
        bond_price(
            system, settlement, maturity, rate, yld, redemption, frequency, basis,
        )
    })();
    Ok(excel_from(result, number_value))
}

fn fn_yield(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let rate = required_number(ctx, args, 2)?;
        let price = required_number(ctx, args, 3)?;
        let redemption = required_number(ctx, args, 4)?;
        let frequency = parse_frequency(ctx, args, 5)?;
        let basis = parse_basis(ctx, args, 6)?;
        if price <= 0.0 || rate < 0.0 || redemption <= 0.0 {
            return Err(ExcelError::Num);
        }
        let _ = coupon_period(system, settlement, maturity, frequency)?;
        let eval = |yld: f64| -> f64 {
            bond_price(
                system, settlement, maturity, rate, yld, redemption, frequency, basis,
            )
            .unwrap_or(f64::NAN)
                - price
        };
        let low = 0.0;
        let high = 100.0;
        if let Some(solution) = bisect_bracket(&mut { eval }, low, high, 1e-12) {
            let check = eval(solution);
            if check.is_finite() && check.abs() <= 1e-6 {
                return finite_number(solution);
            }
        }
        // Expand upper bound deterministically for very high yields.
        let mut lower = 0.0;
        let mut upper = 100.0;
        while upper < 1e7 {
            let f_low = eval(lower);
            let f_high = eval(upper);
            if f_low.is_finite()
                && f_high.is_finite()
                && f_low.signum() != f_high.signum()
                && let Some(solution) = bisect_bracket(eval, lower, upper, 1e-12)
            {
                let check = eval(solution);
                if check.is_finite() && check.abs() <= 1e-6 {
                    return finite_number(solution);
                }
            }
            lower = upper;
            upper *= 4.0;
        }
        Err(ExcelError::Num)
    })();
    Ok(excel_from(result, number_value))
}

fn bond_duration(
    system: DateSystem,
    settlement: f64,
    maturity: f64,
    coupon_rate: f64,
    yld: f64,
    frequency: i64,
    basis: i64,
) -> Result<f64, ExcelError> {
    if coupon_rate < 0.0 || yld < 0.0 {
        return Err(ExcelError::Num);
    }
    let terms = coupon_terms(system, settlement, maturity, frequency, basis)?;
    if terms.days <= 0.0 || terms.count <= 0 || terms.count > 1_000_000 {
        return Err(ExcelError::Num);
    }
    let per_yield = yld / frequency as f64;
    let factor = 1.0 + per_yield;
    if factor <= 0.0 {
        return Err(ExcelError::Num);
    }
    let coupon = 100.0 * coupon_rate / frequency as f64;
    let offset = terms.daysnc / terms.days;
    let mut pv_total = 0.0;
    let mut weighted = 0.0;
    for k in 0..terms.count {
        let time_periods = k as f64 + offset;
        let discount = factor.powf(-time_periods);
        if !discount.is_finite() {
            return Err(ExcelError::Num);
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
        return Err(ExcelError::Num);
    }
    finite_number(weighted / pv_total)
}

fn fn_duration(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let coupon = required_number(ctx, args, 2)?;
        let yld = required_number(ctx, args, 3)?;
        let frequency = parse_frequency(ctx, args, 4)?;
        let basis = parse_basis(ctx, args, 5)?;
        bond_duration(system, settlement, maturity, coupon, yld, frequency, basis)
    })();
    Ok(excel_from(result, number_value))
}

fn fn_mduration(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let coupon = required_number(ctx, args, 2)?;
        let yld = required_number(ctx, args, 3)?;
        let frequency = parse_frequency(ctx, args, 4)?;
        let basis = parse_basis(ctx, args, 5)?;
        let duration = bond_duration(system, settlement, maturity, coupon, yld, frequency, basis)?;
        let factor = 1.0 + yld / frequency as f64;
        if factor == 0.0 {
            return Err(ExcelError::Num);
        }
        finite_number(duration / factor)
    })();
    Ok(excel_from(result, number_value))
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

fn fn_tbilleq(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_tbillprice(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_tbillyield(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_effect(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_nominal(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_dollarde(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_dollarfr(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

// ---------------------------------------------------------------------------
// Odd first/last coupon securities (cash-flow dated discount approximation)
// ---------------------------------------------------------------------------

struct CashFlow {
    serial: f64,
    amount: f64,
}

fn cashflow_price(
    system: DateSystem,
    settlement: f64,
    flows: &[CashFlow],
    yld: f64,
    frequency: i64,
    basis: i64,
) -> Result<f64, ExcelError> {
    if yld < 0.0 || flows.is_empty() {
        return Err(ExcelError::Num);
    }
    let per_yield = yld / frequency as f64;
    let factor = 1.0 + per_yield;
    if factor <= 0.0 {
        return Err(ExcelError::Num);
    }
    let settlement_day = serial_floor(system, settlement)?;
    let mut total = 0.0;
    for flow in flows {
        let flow_day = serial_floor(system, flow.serial)?;
        if flow_day <= settlement_day {
            return Err(ExcelError::Num);
        }
        let periods = yearfrac_basis(system, settlement, flow.serial, basis)? * frequency as f64;
        let discount = factor.powf(-periods);
        if !discount.is_finite() {
            return Err(ExcelError::Num);
        }
        total += flow.amount * discount;
        if !total.is_finite() {
            return Err(ExcelError::Num);
        }
    }
    finite_number(total)
}

#[expect(
    clippy::too_many_arguments,
    reason = "signature mirrors the underlying API/protocol shape"
)]
fn odd_last_price(
    system: DateSystem,
    settlement: f64,
    maturity: f64,
    last_interest: f64,
    rate: f64,
    yld: f64,
    redemption: f64,
    frequency: i64,
    basis: i64,
) -> Result<f64, ExcelError> {
    if rate < 0.0 || yld < 0.0 || redemption <= 0.0 {
        return Err(ExcelError::Num);
    }
    let settlement_day = serial_floor(system, settlement)?;
    let maturity_day = serial_floor(system, maturity)?;
    let last_day = serial_floor(system, last_interest)?;
    if settlement_day >= maturity_day || last_day >= maturity_day {
        return Err(ExcelError::Num);
    }
    let months = 12 / frequency;
    let eom = is_last_day_of_month(system, maturity_day)?;
    let mut dates = vec![maturity_day];
    let mut cursor = maturity_day;
    loop {
        let previous = add_months_clamped(system, cursor, -months, eom)?;
        if previous <= last_day {
            break;
        }
        dates.push(previous);
        cursor = previous;
        if dates.len() > 1_000_000 {
            return Err(ExcelError::Num);
        }
    }
    dates.reverse();
    let mut flows = Vec::new();
    let coupon = 100.0 * rate / frequency as f64;
    let final_accrual = yearfrac_basis(system, last_interest, maturity, basis)? * 100.0 * rate;
    for date in &dates {
        let mut amount = coupon;
        if *date == maturity_day {
            amount = redemption + final_accrual;
        }
        if *date > settlement_day {
            flows.push(CashFlow {
                serial: *date as f64,
                amount,
            });
        }
    }
    let price = cashflow_price(system, settlement, &flows, yld, frequency, basis)?;
    // Subtract aggregated accrued coupon from strip date to settlement.
    let strip = last_day.max(settlement_day);
    let accrued = 100.0 * rate * yearfrac_basis(system, last_interest, strip as f64, basis)?;
    finite_number(price - accrued)
}

#[expect(
    clippy::too_many_arguments,
    reason = "signature mirrors the underlying API/protocol shape"
)]
fn odd_first_flows(
    system: DateSystem,
    issue: f64,
    first_coupon: f64,
    maturity: f64,
    rate: f64,
    redemption: f64,
    frequency: i64,
    basis: i64,
) -> Result<Vec<CashFlow>, ExcelError> {
    let issue_day = serial_floor(system, issue)?;
    let first_day = serial_floor(system, first_coupon)?;
    let maturity_day = serial_floor(system, maturity)?;
    if issue_day >= first_day || first_day > maturity_day {
        return Err(ExcelError::Num);
    }
    let months = 12 / frequency;
    let eom = is_last_day_of_month(system, maturity_day)?;
    let mut coupon_dates = vec![first_day];
    let mut cursor = first_day;
    while cursor < maturity_day {
        let next = add_months_clamped(system, cursor, months, eom)?;
        if next <= cursor {
            return Err(ExcelError::Num);
        }
        coupon_dates.push(next);
        cursor = next;
        if coupon_dates.len() > 1_000_000 {
            return Err(ExcelError::Num);
        }
    }
    if coupon_dates.last() != Some(&maturity_day) {
        return Err(ExcelError::Num);
    }
    let first_coupon_amount = 100.0 * rate * yearfrac_basis(system, issue, first_coupon, basis)?;
    let regular_coupon = 100.0 * rate / frequency as f64;
    let mut flows = Vec::new();
    for (index, date) in coupon_dates.iter().enumerate() {
        let mut amount = if index == 0 {
            first_coupon_amount
        } else {
            regular_coupon
        };
        if *date == maturity_day {
            amount += redemption;
        }
        flows.push(CashFlow {
            serial: *date as f64,
            amount,
        });
    }
    Ok(flows)
}

#[expect(
    clippy::too_many_arguments,
    reason = "signature mirrors the underlying API/protocol shape"
)]
fn odd_first_price(
    system: DateSystem,
    settlement: f64,
    issue: f64,
    first_coupon: f64,
    maturity: f64,
    rate: f64,
    yld: f64,
    redemption: f64,
    frequency: i64,
    basis: i64,
) -> Result<f64, ExcelError> {
    if rate < 0.0 || yld < 0.0 || redemption <= 0.0 {
        return Err(ExcelError::Num);
    }
    let settlement_day = serial_floor(system, settlement)?;
    let flows = odd_first_flows(
        system,
        issue,
        first_coupon,
        maturity,
        rate,
        redemption,
        frequency,
        basis,
    )?;
    let price = cashflow_price(system, settlement, &flows, yld, frequency, basis)?;
    let accrued = 100.0 * rate * yearfrac_basis(system, issue, settlement_day as f64, basis)?;
    finite_number(price - accrued)
}

fn fn_oddlprice(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let last_interest = required_number(ctx, args, 2)?;
        let rate = required_number(ctx, args, 3)?;
        let yld = required_number(ctx, args, 4)?;
        let redemption = required_number(ctx, args, 5)?;
        let frequency = parse_frequency(ctx, args, 6)?;
        let basis = parse_basis(ctx, args, 7)?;
        odd_last_price(
            system,
            settlement,
            maturity,
            last_interest,
            rate,
            yld,
            redemption,
            frequency,
            basis,
        )
    })();
    Ok(excel_from(result, number_value))
}

fn fn_oddlyield(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let last_interest = required_number(ctx, args, 2)?;
        let rate = required_number(ctx, args, 3)?;
        let price = required_number(ctx, args, 4)?;
        let redemption = required_number(ctx, args, 5)?;
        let frequency = parse_frequency(ctx, args, 6)?;
        let basis = parse_basis(ctx, args, 7)?;
        if price <= 0.0 {
            return Err(ExcelError::Num);
        }
        let eval = |yld: f64| -> f64 {
            odd_last_price(
                system,
                settlement,
                maturity,
                last_interest,
                rate,
                yld,
                redemption,
                frequency,
                basis,
            )
            .unwrap_or(f64::NAN)
                - price
        };
        let mut upper = 10.0;
        let mut brackets = Vec::new();
        let points = [
            0.0, 0.01, 0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 50.0, 100.0,
        ];
        for window in points.windows(2) {
            let f_low = eval(window[0]);
            let f_high = eval(window[1]);
            if f_low.is_finite() && f_high.is_finite() && f_low.signum() != f_high.signum() {
                brackets.push((window[0], window[1]));
            }
        }
        while brackets.is_empty() && upper < 1e6 {
            let low = upper;
            upper *= 4.0;
            let f_low = eval(low);
            let f_high = eval(upper);
            if f_low.is_finite() && f_high.is_finite() && f_low.signum() != f_high.signum() {
                brackets.push((low, upper));
            }
        }
        for (low, high) in brackets {
            if let Some(solution) = bisect_bracket(&mut { eval }, low, high, 1e-12) {
                let check = eval(solution);
                if check.is_finite() && check.abs() <= 1e-6 {
                    return finite_number(solution);
                }
            }
        }
        Err(ExcelError::Num)
    })();
    Ok(excel_from(result, number_value))
}

fn fn_oddfprice(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let issue = required_number(ctx, args, 2)?;
        let first_coupon = required_number(ctx, args, 3)?;
        let rate = required_number(ctx, args, 4)?;
        let yld = required_number(ctx, args, 5)?;
        let redemption = required_number(ctx, args, 6)?;
        let frequency = parse_frequency(ctx, args, 7)?;
        let basis = parse_basis(ctx, args, 8)?;
        odd_first_price(
            system,
            settlement,
            issue,
            first_coupon,
            maturity,
            rate,
            yld,
            redemption,
            frequency,
            basis,
        )
    })();
    Ok(excel_from(result, number_value))
}

fn fn_oddfyield(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<f64, ExcelError> {
        let system = ctx.date_system();
        let settlement = required_number(ctx, args, 0)?;
        let maturity = required_number(ctx, args, 1)?;
        let issue = required_number(ctx, args, 2)?;
        let first_coupon = required_number(ctx, args, 3)?;
        let rate = required_number(ctx, args, 4)?;
        let price = required_number(ctx, args, 5)?;
        let redemption = required_number(ctx, args, 6)?;
        let frequency = parse_frequency(ctx, args, 7)?;
        let basis = parse_basis(ctx, args, 8)?;
        if price <= 0.0 {
            return Err(ExcelError::Num);
        }
        let eval = |yld: f64| -> f64 {
            odd_first_price(
                system,
                settlement,
                issue,
                first_coupon,
                maturity,
                rate,
                yld,
                redemption,
                frequency,
                basis,
            )
            .unwrap_or(f64::NAN)
                - price
        };
        let points = [
            0.0, 0.01, 0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 50.0, 100.0,
        ];
        let mut brackets = Vec::new();
        for window in points.windows(2) {
            let f_low = eval(window[0]);
            let f_high = eval(window[1]);
            if f_low.is_finite() && f_high.is_finite() && f_low.signum() != f_high.signum() {
                brackets.push((window[0], window[1]));
            }
        }
        let mut upper = 100.0;
        while brackets.is_empty() && upper < 1e6 {
            let low = upper;
            upper *= 4.0;
            let f_low = eval(low);
            let f_high = eval(upper);
            if f_low.is_finite() && f_high.is_finite() && f_low.signum() != f_high.signum() {
                brackets.push((low, upper));
            }
        }
        for (low, high) in brackets {
            if let Some(solution) = bisect_bracket(&mut { eval }, low, high, 1e-12) {
                let check = eval(solution);
                if check.is_finite() && check.abs() <= 1e-6 {
                    return finite_number(solution);
                }
            }
        }
        Err(ExcelError::Num)
    })();
    Ok(excel_from(result, number_value))
}
