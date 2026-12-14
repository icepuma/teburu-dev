//! Date pilot functions using core 1900/1904 serial conversions.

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
