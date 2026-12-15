//! Date pilot functions using core 1900/1904 serial conversions.
//!
//! `TIME`, `WEEKDAY`, and `WEEKNUM` follow documented Excel conventions
//! including the 1900 fictional leap day and 1904 date system; week-number
//! rules cover return types 1, 2, 11..17, and ISO 8601 (21). Ambiguous
//! early-1900/system-boundary corners are best-effort unverified parity.

use teburu_core::date::{CivilDate, DateError, DateSystem, days_in_month};
use teburu_core::value::ExcelError;

use crate::coerce::coerce_to_number;
use crate::error::FunctionResult;
use crate::registry::{
    ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry, RegistryError,
};
use crate::value::Value;

use super::{
    arg_number, arg_value, lift_unary, meta, number_value, register_native, trunc_i64,
    volatile_metadata,
};

pub(crate) fn register(registry: &mut FunctionRegistry) -> Result<(), RegistryError> {
    let cat = FunctionCategory::Date;
    register_native(registry, meta("DATE", 3, Some(3), cat), "DATE", fn_date)?;
    register_native(
        registry,
        meta("YEAR", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "YEAR",
        fn_year,
    )?;
    register_native(
        registry,
        meta("MONTH", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "MONTH",
        fn_month,
    )?;
    register_native(
        registry,
        meta("DAY", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "DAY",
        fn_day,
    )?;
    register_native(
        registry,
        volatile_metadata("TODAY", 0, Some(0), cat),
        "TODAY",
        fn_today,
    )?;
    register_native(
        registry,
        volatile_metadata("NOW", 0, Some(0), cat),
        "NOW",
        fn_now,
    )?;
    register_native(registry, meta("EDATE", 2, Some(2), cat), "EDATE", fn_edate)?;
    register_native(
        registry,
        meta("EOMONTH", 2, Some(2), cat),
        "EOMONTH",
        fn_eomonth,
    )?;
    register_native(registry, meta("TIME", 3, Some(3), cat), "TIME", fn_time)?;
    register_native(
        registry,
        meta("WEEKDAY", 1, Some(2), cat),
        "WEEKDAY",
        fn_weekday,
    )?;
    register_native(
        registry,
        meta("WEEKNUM", 1, Some(2), cat),
        "WEEKNUM",
        fn_weeknum,
    )?;
    Ok(())
}

fn date_error_to_excel(_error: DateError) -> ExcelError {
    ExcelError::Num
}

fn date_parts(system: DateSystem, serial: f64) -> Result<(i32, u8, u8), ExcelError> {
    if !serial.is_finite() || serial < 0.0 {
        return Err(ExcelError::Num);
    }
    let day = serial.floor();
    if day > system.max_serial() as f64 {
        return Err(ExcelError::Num);
    }
    let day = day as i64;
    if system.is_fake_1900_leap_day(day) {
        return Ok((1900, 2, 29));
    }
    let date = system
        .serial_to_date_integer(day)
        .map_err(date_error_to_excel)?;
    Ok((date.year(), date.month(), date.day()))
}

fn date_serial(system: DateSystem, year: f64, month: f64, day: f64) -> Result<f64, ExcelError> {
    if !year.is_finite() || !month.is_finite() || !day.is_finite() {
        return Err(ExcelError::Num);
    }
    let raw_year = year.trunc();
    if !(0.0..=9999.0).contains(&raw_year) {
        return Err(ExcelError::Num);
    }
    let raw_year = raw_year as i64;
    let normalized_year = if raw_year <= 1899 {
        raw_year + 1900
    } else {
        raw_year
    };
    let Some(month) = trunc_i64(month) else {
        return Err(ExcelError::Num);
    };
    let Some(day) = trunc_i64(day) else {
        return Err(ExcelError::Num);
    };
    let Some(month_offset) = month.checked_sub(1) else {
        return Err(ExcelError::Num);
    };
    let Some(total_months) = normalized_year
        .checked_mul(12)
        .and_then(|value| value.checked_add(month_offset))
    else {
        return Err(ExcelError::Num);
    };
    let normalized_year = total_months.div_euclid(12);
    let normalized_month = total_months.rem_euclid(12) + 1;
    if !(1..=9999).contains(&normalized_year) {
        return Err(ExcelError::Num);
    }
    let normalized_month = u8::try_from(normalized_month).map_err(|_| ExcelError::Num)?;
    let normalized_year = i32::try_from(normalized_year).map_err(|_| ExcelError::Num)?;
    let first_of_month =
        CivilDate::new(normalized_year, normalized_month, 1).map_err(date_error_to_excel)?;
    let base_serial = system
        .date_to_serial_integer(first_of_month)
        .map_err(date_error_to_excel)?;
    let Some(day_offset) = day.checked_sub(1) else {
        return Err(ExcelError::Num);
    };
    let serial = base_serial.checked_add(day_offset).ok_or(ExcelError::Num)?;
    if serial < 0 || serial > system.max_serial() {
        return Err(ExcelError::Num);
    }
    Ok(serial as f64)
}

fn fn_date(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let year = arg_number(ctx, args, 0)?;
    let month = arg_number(ctx, args, 1)?;
    let day = arg_number(ctx, args, 2)?;
    let system = ctx.date_system();
    Ok(match date_serial(system, year, month, day) {
        Ok(serial) => Value::Number(serial),
        Err(error) => Value::Error(error),
    })
}

fn year_month_day(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    selector: u8,
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let system = ctx.date_system();
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(serial) => match date_parts(system, serial) {
                Ok((year, month, day)) => {
                    let result = match selector {
                        1 => f64::from(year),
                        2 => f64::from(month),
                        _ => f64::from(day),
                    };
                    Value::Number(result)
                }
                Err(error) => Value::Error(error),
            },
            Err(error) => Value::Error(error),
        },
    })
}

fn fn_year(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    year_month_day(ctx, args, 1)
}

fn fn_month(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    year_month_day(ctx, args, 2)
}

fn fn_day(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    year_month_day(ctx, args, 3)
}

fn fn_today(ctx: &mut dyn FunctionContext, _args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let date = ctx.environment().today();
    let system = ctx.date_system();
    Ok(match system.date_to_serial(date) {
        Ok(serial) => number_value(serial),
        Err(error) => Value::Error(date_error_to_excel(error)),
    })
}

fn fn_now(ctx: &mut dyn FunctionContext, _args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let (date, time) = ctx.environment().now();
    let system = ctx.date_system();
    Ok(match system.date_time_to_serial(date, time) {
        Ok(serial) => number_value(serial),
        Err(error) => Value::Error(date_error_to_excel(error)),
    })
}

fn add_months(
    system: DateSystem,
    serial: f64,
    months: f64,
    end_of_month: bool,
) -> Result<f64, ExcelError> {
    if !serial.is_finite() || serial < 0.0 || !months.is_finite() {
        return Err(ExcelError::Num);
    }
    let day_serial = serial.floor();
    if day_serial > system.max_serial() as f64 {
        return Err(ExcelError::Num);
    }
    let fraction = serial - day_serial;
    let day_serial = day_serial as i64;
    if system.is_fake_1900_leap_day(day_serial) {
        return Err(ExcelError::Num);
    }
    let date = system
        .serial_to_date_integer(day_serial)
        .map_err(date_error_to_excel)?;
    let Some(months) = trunc_i64(months) else {
        return Err(ExcelError::Num);
    };
    let base_months = i64::from(date.year())
        .checked_mul(12)
        .and_then(|value| value.checked_add(i64::from(date.month()) - 1))
        .ok_or(ExcelError::Num)?;
    let Some(total_months) = base_months.checked_add(months) else {
        return Err(ExcelError::Num);
    };
    let target_year = total_months.div_euclid(12);
    let target_month = total_months.rem_euclid(12) + 1;
    if !(1..=9999).contains(&target_year) {
        return Err(ExcelError::Num);
    }
    let target_year = i32::try_from(target_year).map_err(|_| ExcelError::Num)?;
    let target_month = u8::try_from(target_month).map_err(|_| ExcelError::Num)?;
    let max_day = days_in_month(target_year, target_month).map_err(date_error_to_excel)?;
    let target_day = if end_of_month {
        max_day
    } else {
        date.day().min(max_day)
    };
    let target_date =
        CivilDate::new(target_year, target_month, target_day).map_err(date_error_to_excel)?;
    let serial = system
        .date_to_serial_integer(target_date)
        .map_err(date_error_to_excel)?;
    let fraction = if end_of_month { 0.0 } else { fraction };
    Ok(serial as f64 + fraction)
}

fn edate_like(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    end_of_month: bool,
) -> FunctionResult<Value> {
    let start_value = arg_value(ctx, args, 0)?;
    let months = arg_number(ctx, args, 1)?;
    let locale = ctx.locale().clone();
    match start_value {
        Value::Error(error) => Err(error.into()),
        other => match coerce_to_number(&other, &locale) {
            Ok(serial) => {
                let system = ctx.date_system();
                Ok(match add_months(system, serial, months, end_of_month) {
                    Ok(result) => number_value(result),
                    Err(error) => Value::Error(error),
                })
            }
            Err(error) => Err(error.into()),
        },
    }
}

fn fn_edate(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    edate_like(ctx, args, false)
}

fn fn_eomonth(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    edate_like(ctx, args, true)
}

fn fn_time(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let hour = arg_number(ctx, args, 0)?;
    let minute = arg_number(ctx, args, 1)?;
    let second = arg_number(ctx, args, 2)?;
    let Some(hour) = trunc_i64(hour) else {
        return Ok(Value::Error(ExcelError::Num));
    };
    let Some(minute) = trunc_i64(minute) else {
        return Ok(Value::Error(ExcelError::Num));
    };
    let Some(second) = trunc_i64(second) else {
        return Ok(Value::Error(ExcelError::Num));
    };
    if !(0..=32767).contains(&hour)
        || !(0..=32767).contains(&minute)
        || !(0..=32767).contains(&second)
    {
        return Ok(Value::Error(ExcelError::Num));
    }
    let Some(total_seconds) = hour
        .checked_mul(3600)
        .and_then(|value| value.checked_add(minute * 60))
        .and_then(|value| value.checked_add(second))
    else {
        return Ok(Value::Error(ExcelError::Num));
    };
    let fraction = total_seconds.rem_euclid(86_400) as f64 / 86_400.0;
    Ok(number_value(fraction))
}

fn serial_day(system: DateSystem, serial: f64) -> Result<i64, ExcelError> {
    if !serial.is_finite() || serial < 0.0 {
        return Err(ExcelError::Num);
    }
    let day = serial.floor();
    if day > system.max_serial() as f64 {
        return Err(ExcelError::Num);
    }
    Ok(day as i64)
}

/// Returns 0=Sunday .. 6=Saturday for an integer serial day.
fn weekday_sunday_zero(system: DateSystem, day: i64) -> Result<u8, ExcelError> {
    if day < 0 || day > system.max_serial() {
        return Err(ExcelError::Num);
    }
    let offset = match system {
        DateSystem::Date1900 => (day + 6).rem_euclid(7),
        DateSystem::Date1904 => (day + 5).rem_euclid(7),
    };
    u8::try_from(offset).map_err(|_| ExcelError::Num)
}

fn fn_weekday(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let serial = arg_number(ctx, args, 0)?;
    let return_type_number = if super::is_missing_slot(args, 1) {
        1.0
    } else {
        arg_number(ctx, args, 1)?
    };
    let Some(return_type) = trunc_i64(return_type_number) else {
        return Ok(Value::Error(ExcelError::Num));
    };
    let system = ctx.date_system();
    let day = match serial_day(system, serial) {
        Ok(day) => day,
        Err(error) => return Ok(Value::Error(error)),
    };
    let sunday_zero = match weekday_sunday_zero(system, day) {
        Ok(value) => i64::from(value),
        Err(error) => return Ok(Value::Error(error)),
    };
    let weekday = match return_type {
        1 | 17 => sunday_zero + 1,
        2 | 11 => (sunday_zero + 6).rem_euclid(7) + 1,
        3 => (sunday_zero + 6).rem_euclid(7),
        12..=16 => {
            let start_day = return_type - 10;
            (sunday_zero - start_day).rem_euclid(7) + 1
        }
        _ => return Ok(Value::Error(ExcelError::Num)),
    };
    Ok(Value::Number(weekday as f64))
}

fn day_of_year(year: i32, month: u8, day: u8) -> i64 {
    const CUMULATIVE: [i64; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let index = usize::from(month.saturating_sub(1).min(11));
    let base = CUMULATIVE.get(index).copied().unwrap_or(0);
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let leap_adjust = if leap && month > 2 { 1 } else { 0 };
    base + i64::from(day) + leap_adjust
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn jan1_weekday_sun0(system: DateSystem, year: i32) -> Option<i64> {
    let date = CivilDate::new(year, 1, 1).ok()?;
    let serial = system.date_to_serial_integer(date).ok()?;
    let weekday = weekday_sunday_zero(system, serial).ok()?;
    Some(i64::from(weekday))
}

fn iso_weeks_in_year(system: DateSystem, year: i32) -> i64 {
    let Some(jan1_sun0) = jan1_weekday_sun0(system, year) else {
        return 52;
    };
    let jan1_iso = (jan1_sun0 + 6).rem_euclid(7) + 1;
    if jan1_iso == 4 || (jan1_iso == 3 && is_leap_year(year)) {
        53
    } else {
        52
    }
}

fn weeknum_iso(system: DateSystem, year: i32, ordinal: i64, weekday_sun0: i64) -> Option<i64> {
    let monday0 = (weekday_sun0 + 6).rem_euclid(7);
    let weekday_iso = monday0 + 1;
    let week = (ordinal - weekday_iso + 10).div_euclid(7);
    if week < 1 {
        if year <= 1 {
            return Some(1);
        }
        return Some(iso_weeks_in_year(system, year - 1));
    }
    if week > iso_weeks_in_year(system, year) {
        return Some(1);
    }
    Some(week)
}

fn weeknum_value(
    system: DateSystem,
    year: i32,
    month: u8,
    day: u8,
    weekday_sun0: i64,
    return_type: i64,
) -> Option<i64> {
    let ordinal = day_of_year(year, month, day);
    if return_type == 21 {
        return weeknum_iso(system, year, ordinal, weekday_sun0);
    }
    let start_day = match return_type {
        1 | 17 => 0,
        2 | 11 => 1,
        12..=16 => return_type - 10,
        _ => return None,
    };
    let jan1 = jan1_weekday_sun0(system, year)?;
    let offset = (jan1 - start_day).rem_euclid(7);
    Some((ordinal - 1 + offset).div_euclid(7) + 1)
}

fn fn_weeknum(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let serial = arg_number(ctx, args, 0)?;
    let return_type_number = if super::is_missing_slot(args, 1) {
        1.0
    } else {
        arg_number(ctx, args, 1)?
    };
    let Some(return_type) = trunc_i64(return_type_number) else {
        return Ok(Value::Error(ExcelError::Num));
    };
    if !matches!(return_type, 1 | 2 | 11..=17 | 21) {
        return Ok(Value::Error(ExcelError::Num));
    }
    let system = ctx.date_system();
    let day = match serial_day(system, serial) {
        Ok(day) => day,
        Err(error) => return Ok(Value::Error(error)),
    };
    let weekday_sun0 = match weekday_sunday_zero(system, day) {
        Ok(value) => i64::from(value),
        Err(error) => return Ok(Value::Error(error)),
    };
    let (year, month, date_day) = if system.is_fake_1900_leap_day(day) {
        (1900, 2, 29)
    } else {
        match system.serial_to_date_integer(day) {
            Ok(date) => (date.year(), date.month(), date.day()),
            Err(error) => return Ok(Value::Error(date_error_to_excel(error))),
        }
    };
    match weeknum_value(system, year, month, date_day, weekday_sun0, return_type) {
        Some(week) => Ok(Value::Number(week as f64)),
        None => Ok(Value::Error(ExcelError::Num)),
    }
}
