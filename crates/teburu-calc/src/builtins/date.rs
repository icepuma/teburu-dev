//! Date pilot functions using core 1900/1904 serial conversions.
//!
//! `TIME`, `WEEKDAY`, and `WEEKNUM` follow documented Excel conventions
//! including the 1900 fictional leap day and 1904 date system; week-number
//! rules cover return types 1, 2, 11..17, and ISO 8601 (21). Ambiguous
//! early-1900/system-boundary corners are best-effort unverified parity.

use teburu_core::date::{CivilDate, DateError, DateSystem, days_in_month};
use teburu_core::value::ExcelError;

use crate::coerce::{coerce_to_number, coerce_to_text};
use crate::error::FunctionResult;
use crate::registry::{
    ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry, RegistryError,
};
use crate::value::Value;

use super::{
    arg_bool_or, arg_number, arg_number_or, arg_raw, arg_text, arg_value, is_missing_slot,
    lift_unary, meta, number_value, reference_populated_values, register_native, trunc_i64,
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
    register_native(
        registry,
        meta("HOUR", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "HOUR",
        fn_hour,
    )?;
    register_native(
        registry,
        meta("MINUTE", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "MINUTE",
        fn_minute,
    )?;
    register_native(
        registry,
        meta("SECOND", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "SECOND",
        fn_second,
    )?;
    register_native(
        registry,
        meta("DATEDIF", 3, Some(3), cat),
        "DATEDIF",
        fn_datedif,
    )?;
    register_native(registry, meta("DAYS", 2, Some(2), cat), "DAYS", fn_days)?;
    register_native(
        registry,
        meta("DAYS360", 2, Some(3), cat),
        "DAYS360",
        fn_days360,
    )?;
    register_native(
        registry,
        meta("YEARFRAC", 2, Some(3), cat),
        "YEARFRAC",
        fn_yearfrac,
    )?;
    register_native(
        registry,
        meta("ISOWEEKNUM", 1, Some(1), cat),
        "ISOWEEKNUM",
        fn_isoweeknum,
    )?;
    register_native(
        registry,
        meta("NETWORKDAYS", 2, Some(3), cat).with_arg_mode(crate::registry::ArgMode::Reference),
        "NETWORKDAYS",
        fn_networkdays,
    )?;
    register_native(
        registry,
        meta("NETWORKDAYS.INTL", 2, Some(4), cat)
            .with_arg_mode(crate::registry::ArgMode::Reference),
        "NETWORKDAYS.INTL",
        fn_networkdays_intl,
    )?;
    register_native(
        registry,
        meta("WORKDAY", 2, Some(3), cat).with_arg_mode(crate::registry::ArgMode::Reference),
        "WORKDAY",
        fn_workday,
    )?;
    register_native(
        registry,
        meta("WORKDAY.INTL", 2, Some(4), cat).with_arg_mode(crate::registry::ArgMode::Reference),
        "WORKDAY.INTL",
        fn_workday_intl,
    )?;
    register_native(
        registry,
        meta("DATEVALUE", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "DATEVALUE",
        fn_datevalue,
    )?;
    register_native(
        registry,
        meta("TIMEVALUE", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "TIMEVALUE",
        fn_timevalue,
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

// ---------------------------------------------------------------------------
// M6 date wave
// ---------------------------------------------------------------------------

fn time_of_day(serial: f64) -> Result<(u8, u8, u8), ExcelError> {
    if !serial.is_finite() || serial < 0.0 {
        return Err(ExcelError::Num);
    }
    let day = serial.floor();
    let fraction = serial - day;
    let total_seconds = (fraction * 86_400.0).round() as i64;
    let total_seconds = total_seconds.rem_euclid(86_400);
    Ok((
        (total_seconds / 3600) as u8,
        ((total_seconds % 3600) / 60) as u8,
        (total_seconds % 60) as u8,
    ))
}

fn time_component(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    selector: u8,
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(serial) => match time_of_day(serial) {
                Ok((hour, minute, second)) => Value::Number(f64::from(match selector {
                    1 => hour,
                    2 => minute,
                    _ => second,
                })),
                Err(error) => Value::Error(error),
            },
            Err(error) => Value::Error(error),
        },
    })
}

fn fn_hour(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    time_component(ctx, args, 1)
}

fn fn_minute(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    time_component(ctx, args, 2)
}

fn fn_second(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    time_component(ctx, args, 3)
}

fn civil_day_parts(system: DateSystem, serial: f64) -> Result<(i32, u8, u8), ExcelError> {
    let (year, month, day) = date_parts(system, serial)?;
    Ok((year, month, day))
}

fn serial_day_number(system: DateSystem, serial: f64) -> Result<i64, ExcelError> {
    if !serial.is_finite() || serial < 0.0 {
        return Err(ExcelError::Num);
    }
    let day = serial.floor();
    if day > system.max_serial() as f64 {
        return Err(ExcelError::Num);
    }
    Ok(day as i64)
}

fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_year(year: i32) -> i64 {
    if is_leap(year) { 366 } else { 365 }
}

fn fn_datedif(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let start = arg_number(ctx, args, 0)?;
    let end = arg_number(ctx, args, 1)?;
    let unit = arg_text(ctx, args, 2)?.trim().to_ascii_uppercase();
    let system = ctx.date_system();
    let result = (|| -> Result<f64, ExcelError> {
        let start_day = serial_day_number(system, start)?;
        let end_day = serial_day_number(system, end)?;
        if end_day < start_day {
            return Err(ExcelError::Num);
        }
        let (start_year, start_month, start_date) = civil_day_parts(system, start)?;
        let (end_year, end_month, end_date) = civil_day_parts(system, end)?;
        match unit.as_str() {
            "D" => Ok((end_day - start_day) as f64),
            "Y" => {
                let mut years = i64::from(end_year - start_year);
                if (end_month, end_date) < (start_month, start_date) {
                    years -= 1;
                }
                Ok(years.max(0) as f64)
            }
            "M" => {
                let mut months = (i64::from(end_year) - i64::from(start_year)) * 12
                    + i64::from(end_month)
                    - i64::from(start_month);
                if end_date < start_date {
                    months -= 1;
                }
                Ok(months.max(0) as f64)
            }
            "MD" => {
                if end_date >= start_date {
                    Ok(f64::from(end_date - start_date))
                } else {
                    let (previous_year, previous_month) = if end_month == 1 {
                        (end_year - 1, 12u8)
                    } else {
                        (end_year, end_month - 1)
                    };
                    let days = days_in_month(previous_year, previous_month)
                        .map_err(date_error_to_excel)?;
                    Ok(f64::from(days - start_date + end_date))
                }
            }
            "YM" => {
                let mut months = (i64::from(end_month) - i64::from(start_month)).rem_euclid(12);
                if end_date < start_date {
                    months = (months - 1).rem_euclid(12);
                }
                Ok(months as f64)
            }
            "YD" => {
                let target_year = if (end_month, end_date) >= (start_month, start_date) {
                    end_year
                } else {
                    end_year - 1
                };
                let max_day =
                    days_in_month(target_year, start_month).map_err(date_error_to_excel)?;
                let day = start_date.min(max_day);
                let date =
                    CivilDate::new(target_year, start_month, day).map_err(date_error_to_excel)?;
                let start_serial = system
                    .date_to_serial_integer(date)
                    .map_err(date_error_to_excel)?;
                Ok((end_day - start_serial).max(0) as f64)
            }
            _ => Err(ExcelError::Num),
        }
    })();
    Ok(match result {
        Ok(value) => number_value(value),
        Err(error) => Value::Error(error),
    })
}

fn parse_date_serial_with_text(value: &Value, system: DateSystem) -> Result<f64, ExcelError> {
    match value {
        Value::Number(number) => {
            if number.is_finite() {
                Ok(*number)
            } else {
                Err(ExcelError::Num)
            }
        }
        Value::Text(text) => parse_date_text(text, system),
        Value::Empty | Value::Missing => Ok(0.0),
        Value::Bool(_) => Err(ExcelError::Value),
        Value::Error(error) => Err(*error),
        Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => Err(ExcelError::Value),
    }
}

fn fn_days(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let end = arg_value(ctx, args, 0)?;
    let start = arg_value(ctx, args, 1)?;
    let locale = ctx.locale().clone();
    let system = ctx.date_system();
    let _ = locale;
    let result = (|| -> Result<f64, ExcelError> {
        let end = parse_date_serial_with_text(&end, system)?;
        let start = parse_date_serial_with_text(&start, system)?;
        Ok(end.floor() - start.floor())
    })();
    Ok(match result {
        Ok(value) => number_value(value),
        Err(error) => Value::Error(error),
    })
}

fn days360_value(
    system: DateSystem,
    start: f64,
    end: f64,
    european: bool,
) -> Result<f64, ExcelError> {
    let start_day = serial_day_number(system, start)?;
    let end_day = serial_day_number(system, end)?;
    let (mut start_year, mut start_month, mut start_date) =
        if system.is_fake_1900_leap_day(start_day) {
            (1900, 2, 29)
        } else {
            let date = system
                .serial_to_date_integer(start_day)
                .map_err(date_error_to_excel)?;
            (date.year(), date.month(), date.day())
        };
    let (mut end_year, mut end_month, mut end_date) = if system.is_fake_1900_leap_day(end_day) {
        (1900, 2, 29)
    } else {
        let date = system
            .serial_to_date_integer(end_day)
            .map_err(date_error_to_excel)?;
        (date.year(), date.month(), date.day())
    };
    if european {
        if start_date == 31 {
            start_date = 30;
        }
        if end_date == 31 {
            end_date = 30;
        }
    } else {
        if start_date == 31 {
            start_date = 30;
        }
        if end_date == 31 {
            if start_date < 30 {
                end_date = 1;
                end_month += 1;
                if end_month > 12 {
                    end_month = 1;
                    end_year += 1;
                }
            } else {
                end_date = 30;
            }
        }
    }
    let _ = (
        &mut start_year,
        &mut start_month,
        &mut end_year,
        &mut end_month,
    );
    Ok(((i64::from(end_year) - i64::from(start_year)) * 360
        + (i64::from(end_month) - i64::from(start_month)) * 30
        + i64::from(end_date)
        - i64::from(start_date)) as f64)
}

fn fn_days360(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let start = arg_number(ctx, args, 0)?;
    let end = arg_number(ctx, args, 1)?;
    let european = arg_bool_or(ctx, args, 2, false)?;
    let system = ctx.date_system();
    Ok(match days360_value(system, start, end, european) {
        Ok(value) => number_value(value),
        Err(error) => Value::Error(error),
    })
}

fn yearfrac_value(system: DateSystem, start: f64, end: f64, basis: i64) -> Result<f64, ExcelError> {
    let start_day = serial_day_number(system, start)?;
    let end_day = serial_day_number(system, end)?;
    let days = (end_day - start_day) as f64;
    match basis {
        0 => Ok(days360_value(system, start, end, false)? / 360.0),
        1 => {
            if days == 0.0 {
                return Ok(0.0);
            }
            let (start_year, _, _) = civil_day_parts(system, start)?;
            let (end_year, _, _) = civil_day_parts(system, end)?;
            let denominator = if start_year == end_year {
                days_in_year(start_year) as f64
            } else {
                let low = start_year.min(end_year);
                let high = start_year.max(end_year);
                let mut total_days = 0i64;
                for year in low..=high {
                    total_days += days_in_year(year);
                }
                total_days as f64 / f64::from(high - low + 1)
            };
            Ok(days / denominator)
        }
        2 => Ok(days / 360.0),
        3 => Ok(days / 365.0),
        4 => Ok(days360_value(system, start, end, true)? / 360.0),
        _ => Err(ExcelError::Num),
    }
}

fn fn_yearfrac(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let start = arg_number(ctx, args, 0)?;
    let end = arg_number(ctx, args, 1)?;
    let basis_number = arg_number_or(ctx, args, 2, 0.0)?;
    let Some(basis) = trunc_i64(basis_number) else {
        return Ok(Value::Error(ExcelError::Num));
    };
    let system = ctx.date_system();
    Ok(match yearfrac_value(system, start, end, basis) {
        Ok(value) => number_value(value),
        Err(error) => Value::Error(error),
    })
}

fn fn_isoweeknum(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let serial = arg_number(ctx, args, 0)?;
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
    match weeknum_value(system, year, month, date_day, weekday_sun0, 21) {
        Some(week) => Ok(Value::Number(week as f64)),
        None => Ok(Value::Error(ExcelError::Num)),
    }
}

fn weekend_mask(code: f64) -> Result<[bool; 7], ExcelError> {
    let Some(code) = trunc_i64(code) else {
        return Err(ExcelError::Value);
    };
    let mask = match code {
        1 => [false, false, false, false, false, true, true],
        2 => [true, false, false, false, false, false, true],
        3 => [true, true, false, false, false, false, false],
        4 => [false, true, true, false, false, false, false],
        5 => [false, false, true, true, false, false, false],
        6 => [false, false, false, true, true, false, false],
        7 => [false, false, false, false, true, true, false],
        11 => [false, false, false, false, false, false, true],
        12 => [true, false, false, false, false, false, false],
        13 => [false, true, false, false, false, false, false],
        14 => [false, false, true, false, false, false, false],
        15 => [false, false, false, true, false, false, false],
        16 => [false, false, false, false, true, false, false],
        17 => [false, false, false, false, false, true, false],
        _ => return Err(ExcelError::Value),
    };
    Ok(mask)
}

fn parse_weekend_arg(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<[bool; 7]> {
    if is_missing_slot(args, index) {
        return Ok([false, false, false, false, false, true, true]);
    }
    let raw = arg_raw(ctx, args, index)?;
    if let Value::Error(error) = raw {
        return Err(error.into());
    }
    match raw {
        Value::Text(text) => {
            if text.chars().count() != 7 || !text.chars().all(|ch| ch == '0' || ch == '1') {
                return Err(ExcelError::Value.into());
            }
            let mask: Vec<bool> = text.chars().map(|ch| ch == '1').collect();
            if mask.iter().all(|weekend| *weekend) {
                return Err(ExcelError::Value.into());
            }
            let mut result = [false; 7];
            result.copy_from_slice(&mask);
            Ok(result)
        }
        other => {
            let locale = ctx.locale().clone();
            let code = coerce_to_number(&other, &locale)?;
            Ok(weekend_mask(code)?)
        }
    }
}

fn collect_holidays(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<Vec<i64>> {
    if is_missing_slot(args, index) {
        return Ok(Vec::new());
    }
    let raw = arg_raw(ctx, args, index)?;
    if let Value::Error(error) = raw {
        return Err(error.into());
    }
    let system = ctx.date_system();
    let mut holidays = Vec::new();
    let push_value = |value: &Value, holidays: &mut Vec<i64>| -> Result<(), ExcelError> {
        match value {
            Value::Number(number) => {
                let day = serial_day_number(system, *number)?;
                holidays.push(day);
            }
            Value::Text(text) => {
                let serial = parse_date_text(text, system)?;
                holidays.push(serial.floor() as i64);
            }
            Value::Error(error) => return Err(*error),
            Value::Bool(_) => return Err(ExcelError::Value),
            _ => {}
        }
        Ok(())
    };
    match raw {
        Value::Reference(reference) => {
            for value in reference_populated_values(ctx, &reference)? {
                push_value(&value, &mut holidays)?;
            }
        }
        Value::Array(array) => {
            for value in array.values() {
                push_value(value, &mut holidays)?;
            }
        }
        other => push_value(&other, &mut holidays)?,
    }
    holidays.sort_unstable();
    holidays.dedup();
    Ok(holidays)
}

fn workday_bool(system: DateSystem, day: i64, mask: &[bool; 7], holidays: &[i64]) -> bool {
    if holidays.binary_search(&day).is_ok() {
        return false;
    }
    let weekday = weekday_sunday_zero(system, day).unwrap_or(0);
    let monday0 = usize::from((weekday + 6) % 7);
    !mask.get(monday0).copied().unwrap_or(false)
}

fn networkdays_value(
    system: DateSystem,
    start: f64,
    end: f64,
    mask: &[bool; 7],
    holidays: &[i64],
) -> Result<f64, ExcelError> {
    let start_day = serial_day_number(system, start)?;
    let end_day = serial_day_number(system, end)?;
    let (low, high, sign) = if start_day <= end_day {
        (start_day, end_day, 1.0)
    } else {
        (end_day, start_day, -1.0)
    };
    let mut count = 0i64;
    for day in low..=high {
        if workday_bool(system, day, mask, holidays) {
            count += 1;
        }
    }
    Ok(sign * count as f64)
}

fn fn_networkdays(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let start = arg_number(ctx, args, 0)?;
    let end = arg_number(ctx, args, 1)?;
    let holidays = collect_holidays(ctx, args, 2)?;
    let system = ctx.date_system();
    let mask = [false, false, false, false, false, true, true];
    Ok(
        match networkdays_value(system, start, end, &mask, &holidays) {
            Ok(value) => number_value(value),
            Err(error) => Value::Error(error),
        },
    )
}

fn fn_networkdays_intl(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let start = arg_number(ctx, args, 0)?;
    let end = arg_number(ctx, args, 1)?;
    let mask = parse_weekend_arg(ctx, args, 2)?;
    let holidays = collect_holidays(ctx, args, 3)?;
    let system = ctx.date_system();
    Ok(
        match networkdays_value(system, start, end, &mask, &holidays) {
            Ok(value) => number_value(value),
            Err(error) => Value::Error(error),
        },
    )
}

fn workday_value(
    system: DateSystem,
    start: f64,
    days: f64,
    mask: &[bool; 7],
    holidays: &[i64],
) -> Result<f64, ExcelError> {
    if !days.is_finite() {
        return Err(ExcelError::Num);
    }
    let Some(days) = trunc_i64(days) else {
        return Err(ExcelError::Num);
    };
    let mut day = serial_day_number(system, start)?;
    let direction = if days >= 0 { 1i64 } else { -1i64 };
    let mut remaining = days.abs();
    if remaining == 0 {
        if workday_bool(system, day, mask, holidays) {
            return Ok(day as f64);
        }
        let mut steps = 0i64;
        loop {
            day += direction;
            steps += 1;
            if workday_bool(system, day, mask, holidays) {
                return Ok(day as f64);
            }
            if steps > 3_000_000 || day < 0 || day > system.max_serial() {
                return Err(ExcelError::Num);
            }
        }
    }
    let mut steps = 0i64;
    while remaining > 0 {
        day += direction;
        steps += 1;
        if day < 0 || day > system.max_serial() {
            return Err(ExcelError::Num);
        }
        if workday_bool(system, day, mask, holidays) {
            remaining -= 1;
        }
        if steps > 6_000_000 {
            return Err(ExcelError::Num);
        }
    }
    Ok(day as f64)
}

fn fn_workday(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let start = arg_number(ctx, args, 0)?;
    let days = arg_number(ctx, args, 1)?;
    let holidays = collect_holidays(ctx, args, 2)?;
    let system = ctx.date_system();
    let mask = [false, false, false, false, false, true, true];
    Ok(match workday_value(system, start, days, &mask, &holidays) {
        Ok(value) => number_value(value),
        Err(error) => Value::Error(error),
    })
}

fn fn_workday_intl(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let start = arg_number(ctx, args, 0)?;
    let days = arg_number(ctx, args, 1)?;
    let mask = parse_weekend_arg(ctx, args, 2)?;
    let holidays = collect_holidays(ctx, args, 3)?;
    let system = ctx.date_system();
    Ok(match workday_value(system, start, days, &mask, &holidays) {
        Ok(value) => number_value(value),
        Err(error) => Value::Error(error),
    })
}

const MONTH_NAMES: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

fn month_from_name(name: &str) -> Option<u8> {
    let lowered = name.to_ascii_lowercase();
    for (index, month) in MONTH_NAMES.iter().enumerate() {
        if lowered == *month || (lowered.len() >= 3 && month.starts_with(&lowered)) {
            return u8::try_from(index + 1).ok();
        }
        if lowered.len() >= 3 && lowered == month[..3] {
            return u8::try_from(index + 1).ok();
        }
    }
    None
}

fn resolve_year(year: i64) -> i64 {
    if (0..=9999).contains(&year) {
        if year < 100 {
            if year < 30 { 2000 + year } else { 1900 + year }
        } else {
            year
        }
    } else {
        year
    }
}

fn parse_date_text(text: &str, system: DateSystem) -> Result<f64, ExcelError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(ExcelError::Value);
    }
    // Strip time tokens (`6:35`, `AM`, `PM`) and tokenize dates separated by
    // `-`, `/`, `.`, commas, or whitespace.
    let date_source: String = trimmed
        .split_whitespace()
        .filter(|token| {
            !token.contains(':')
                && !token.eq_ignore_ascii_case("am")
                && !token.eq_ignore_ascii_case("pm")
        })
        .collect::<Vec<_>>()
        .join(" ");
    if date_source.is_empty() {
        return Err(ExcelError::Value);
    }
    let normalized = date_source.replace(['/', '.', ','], "-");
    let tokens: Vec<&str> = normalized
        .split(|ch: char| ch == '-' || ch.is_whitespace())
        .filter(|part| !part.is_empty())
        .collect();
    let (year, month, day) = match tokens.as_slice() {
        [year, month, day] if year.len() == 4 => {
            let year = year.parse::<i64>().map_err(|_| ExcelError::Value)?;
            let month = month.parse::<u8>().map_err(|_| ExcelError::Value)?;
            let day = day.parse::<u8>().map_err(|_| ExcelError::Value)?;
            (year, month, day)
        }
        [first, second, year] if year.len() == 4 || year.len() == 2 => {
            let year = resolve_year(year.parse::<i64>().map_err(|_| ExcelError::Value)?);
            if let (Ok(month), Ok(day)) = (first.parse::<u8>(), second.parse::<u8>()) {
                (year, month, day)
            } else if let Some(month) = month_from_name(first) {
                let day = second.parse::<u8>().map_err(|_| ExcelError::Value)?;
                (year, month, day)
            } else if let Some(month) = month_from_name(second) {
                let day = first.parse::<u8>().map_err(|_| ExcelError::Value)?;
                (year, month, day)
            } else {
                return Err(ExcelError::Value);
            }
        }
        _ => return Err(ExcelError::Value),
    };
    if !(1..=12).contains(&month) || day == 0 || day > 31 {
        return Err(ExcelError::Value);
    }
    let year = i32::try_from(year).map_err(|_| ExcelError::Value)?;
    let date = CivilDate::new(year, month, day).map_err(|_| ExcelError::Value)?;
    let serial = system
        .date_to_serial_integer(date)
        .map_err(date_error_to_excel)?;
    Ok(serial as f64)
}

fn parse_time_text(text: &str) -> Result<f64, ExcelError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(ExcelError::Value);
    }
    let mut time_part = trimmed;
    // Strip a leading date token when present.
    if let Some(index) = trimmed.find(':') {
        let start = trimmed[..index]
            .char_indices()
            .rfind(|(_, ch)| !ch.is_ascii_digit())
            .map_or(0, |(position, ch)| position + ch.len_utf8());
        // Include an optional AM/PM suffix after the time.
        let mut end = trimmed.len();
        let suffix = trimmed[index..].to_ascii_uppercase();
        if let Some(am) = suffix.find("AM") {
            end = index + am + 2;
        } else if let Some(pm) = suffix.find("PM") {
            end = index + pm + 2;
        } else if let Some(pm) = suffix.find("A.M.") {
            end = index + pm + 4;
        } else if let Some(pm) = suffix.find("P.M.") {
            end = index + pm + 4;
        }
        time_part = &trimmed[start..end];
    }
    let uppercase = time_part.to_ascii_uppercase();
    let is_pm = uppercase.contains("PM") || uppercase.contains("P.M.");
    let is_am = uppercase.contains("AM") || uppercase.contains("A.M.");
    let cleaned: String = time_part
        .chars()
        .filter(|ch| ch.is_ascii_digit() || *ch == ':')
        .collect();
    let parts: Vec<&str> = cleaned.split(':').filter(|part| !part.is_empty()).collect();
    if parts.is_empty() || parts.len() > 3 {
        return Err(ExcelError::Value);
    }
    let hour = parts[0].parse::<i64>().map_err(|_| ExcelError::Value)?;
    let minute = parts
        .get(1)
        .map_or(Ok(0), |value| value.parse::<i64>())
        .map_err(|_| ExcelError::Value)?;
    let second = parts
        .get(2)
        .map_or(Ok(0), |value| value.parse::<i64>())
        .map_err(|_| ExcelError::Value)?;
    if !(0..=59).contains(&minute) || !(0..=59).contains(&second) {
        return Err(ExcelError::Value);
    }
    let mut hour = hour;
    if is_pm && (1..=12).contains(&hour) {
        if hour != 12 {
            hour += 12;
        }
    } else if is_am && hour == 12 {
        hour = 0;
    }
    if !(0..=23).contains(&hour) && !(is_am || is_pm) {
        if hour == 24 && minute == 0 && second == 0 {
            return Ok(0.0);
        }
        return Err(ExcelError::Value);
    }
    if !(0..=23).contains(&hour) {
        return Err(ExcelError::Value);
    }
    let total = hour * 3600 + minute * 60 + second;
    Ok(total as f64 / 86_400.0)
}

fn fn_datevalue(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    let system = ctx.date_system();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_text(other, &locale) {
            Ok(text) => match parse_date_text(&text, system) {
                Ok(serial) => number_value(serial),
                Err(error) => Value::Error(error),
            },
            Err(error) => Value::Error(error),
        },
    })
}

fn fn_timevalue(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_text(other, &locale) {
            Ok(text) => match parse_time_text(&text) {
                Ok(serial) => number_value(serial),
                Err(error) => Value::Error(error),
            },
            Err(error) => Value::Error(error),
        },
    })
}
