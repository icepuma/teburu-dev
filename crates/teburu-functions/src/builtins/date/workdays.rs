use super::{
    CallArg, DateSystem, ExcelError, FunctionContext, FunctionResult, Value, arg_number, arg_raw,
    coerce_to_number, is_missing_slot, number_value, parse_date_text, reference_populated_values,
    serial_day_number, trunc_i64, weekday_sunday_zero,
};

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
    let locale = ctx.locale().clone();
    let mut holidays = Vec::new();
    let push_value = |value: &Value, holidays: &mut Vec<i64>| -> Result<(), ExcelError> {
        match value {
            Value::Number(number) => {
                let day = serial_day_number(system, *number)?;
                holidays.push(day);
            }
            Value::Text(text) => {
                let serial = parse_date_text(text, system, &locale)?;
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

pub(super) fn fn_networkdays(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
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

pub(super) fn fn_networkdays_intl(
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

pub(super) fn fn_workday(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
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

pub(super) fn fn_workday_intl(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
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
