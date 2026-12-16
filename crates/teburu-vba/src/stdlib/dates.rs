use super::{
    Interpreter, RuntimeError, Value, ValueError, arg_optional, arg_required, datetime,
    error_number, require_args, to_i64, to_text, unsupported, vba,
};

pub(super) fn host_now_serial(interp: &mut Interpreter) -> Result<f64, RuntimeError> {
    interp.bridge_now()?.ok_or_else(|| {
        unsupported(
            "vba.capability.clock_unavailable",
            "Date/Time",
            "host clock service is not available",
        )
    })
}

fn arg_date(value: &Value) -> Result<f64, RuntimeError> {
    match value {
        Value::Date(serial) => Ok(*serial),
        Value::String(text) => datetime::parse_date_text(text)
            .ok_or_else(|| vba(error_number::TYPE_MISMATCH, "invalid date string")),
        Value::Null => Err(ValueError::invalid_null().into()),
        Value::Empty | Value::Missing => Ok(0.0),
        other => Ok(other.to_f64()?),
    }
}

fn interval_arg(value: &Value) -> Result<String, RuntimeError> {
    let text = to_text(value)?;
    Ok(text.trim().to_ascii_lowercase())
}

pub(super) fn date_add(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 3, 3)?;
    let interval = interval_arg(arg_required(args, 0)?)?;
    let number = to_i64(
        arg_required(args, 1)?,
        i128::from(i64::MIN) / 16,
        i128::from(i64::MAX) / 16,
    )?;
    let serial = arg_date(arg_required(args, 2)?)?;
    let result = match interval.as_str() {
        "yyyy" => datetime::add_months(serial, number.saturating_mul(12)),
        "q" => datetime::add_months(serial, number.saturating_mul(3)),
        "m" => datetime::add_months(serial, number),
        "y" | "d" => Some(serial + number as f64),
        "w" | "ww" => Some(serial + (number.saturating_mul(7)) as f64),
        "h" => Some(serial + number as f64 / 24.0),
        "n" => Some(serial + number as f64 / 1440.0),
        "s" => Some(serial + number as f64 / 86_400.0),
        _ => return Err(vba(5, format!("invalid DateAdd interval '{interval}'"))),
    };
    let result = result.ok_or_else(|| vba(5, "DateAdd result out of range"))?;
    if datetime::parts_from_serial(result).is_none() {
        return Err(vba(5, "DateAdd result out of range"));
    }
    Ok(Value::Date(result))
}

fn weekday_offset(firstdayofweek: i64) -> Result<i64, RuntimeError> {
    if !(1..=7).contains(&firstdayofweek) {
        return Err(vba(5, "firstdayofweek must be 1..7"));
    }
    Ok((firstdayofweek - 1) % 7)
}

pub(super) fn date_diff(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 3, 5)?;
    let interval = interval_arg(arg_required(args, 0)?)?;
    let serial1 = arg_date(arg_required(args, 1)?)?;
    let serial2 = arg_date(arg_required(args, 2)?)?;
    let firstday = match arg_optional(args, 3) {
        Some(value) => to_i64(value, 1, 7)?,
        None => 1,
    };
    let _ = weekday_offset(firstday)?;
    let _firstweek = match arg_optional(args, 4) {
        Some(value) => to_i64(value, 1, 3)?,
        None => 1,
    };
    let parts1 = datetime::parts_from_serial(serial1).ok_or_else(|| vba(5, "date out of range"))?;
    let parts2 = datetime::parts_from_serial(serial2).ok_or_else(|| vba(5, "date out of range"))?;
    let result: i64 = match interval.as_str() {
        "yyyy" => i64::from(parts2.year - parts1.year),
        "q" => {
            let q1 = i64::from(parts1.year) * 4 + i64::from((parts1.month - 1) / 3);
            let q2 = i64::from(parts2.year) * 4 + i64::from((parts2.month - 1) / 3);
            q2 - q1
        }
        "m" => {
            (i64::from(parts2.year) * 12 + i64::from(parts2.month))
                - (i64::from(parts1.year) * 12 + i64::from(parts1.month))
        }
        "y" | "d" => datetime::serial_day(serial2) - datetime::serial_day(serial1),
        "w" | "ww" => {
            let day1 = datetime::serial_day(serial1);
            let day2 = datetime::serial_day(serial2);
            let offset = (firstday - 1) % 7;
            let week1 = (day1 - offset).div_euclid(7);
            let week2 = (day2 - offset).div_euclid(7);
            week2 - week1
        }
        "h" => (serial2 * 24.0).floor() as i64 - (serial1 * 24.0).floor() as i64,
        "n" => (serial2 * 1440.0).floor() as i64 - (serial1 * 1440.0).floor() as i64,
        "s" => (serial2 * 86_400.0).floor() as i64 - (serial1 * 86_400.0).floor() as i64,
        _ => return Err(vba(5, format!("invalid DateDiff interval '{interval}'"))),
    };
    Ok(Value::Long(result as i32))
}

pub(super) fn date_part(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 2, 4)?;
    let interval = interval_arg(arg_required(args, 0)?)?;
    let serial = arg_date(arg_required(args, 1)?)?;
    let firstday = match arg_optional(args, 2) {
        Some(value) => to_i64(value, 1, 7)?,
        None => 1,
    };
    let firstweek = match arg_optional(args, 3) {
        Some(value) => to_i64(value, 1, 3)?,
        None => 1,
    };
    let parts = datetime::parts_from_serial(serial).ok_or_else(|| vba(5, "date out of range"))?;
    let result: i64 = match interval.as_str() {
        "yyyy" => i64::from(parts.year),
        "q" => i64::from((parts.month - 1) / 3 + 1),
        "m" => i64::from(parts.month),
        "y" => i64::from(datetime::day_of_year(serial).ok_or_else(|| vba(5, "date out of range"))?),
        "d" => i64::from(parts.day),
        "w" => {
            let sunday_zero = datetime::weekday_sunday_zero(serial);
            let offset = (firstday - 1) % 7;
            i64::from((sunday_zero + 7 - offset as u32) % 7 + 1)
        }
        "ww" => {
            let day_of_year =
                datetime::day_of_year(serial).ok_or_else(|| vba(5, "date out of range"))?;
            let jan1 = datetime::serial_from_ymd(parts.year, 1, 1)
                .ok_or_else(|| vba(5, "date out of range"))?;
            let jan1_wd = datetime::weekday_sunday_zero(jan1);
            let start_offset = (i64::from(jan1_wd) + 7 - ((firstday - 1) % 7)) % 7;
            let week = (start_offset + i64::from(day_of_year) - 1) / 7 + 1;
            let week = if firstweek >= 2 && start_offset > 3 {
                week - 1
            } else {
                week
            };
            week.max(1)
        }
        "h" => i64::from(parts.hour),
        "n" => i64::from(parts.minute),
        "s" => i64::from(parts.second),
        _ => return Err(vba(5, format!("invalid DatePart interval '{interval}'"))),
    };
    Ok(Value::Long(result as i32))
}

fn normalize_date_serial(year: i64, month: i64, day: i64) -> Result<f64, RuntimeError> {
    let year = if (0..=29).contains(&year) {
        2000 + year
    } else if (30..=99).contains(&year) {
        1900 + year
    } else {
        year
    };
    let month_index = year
        .checked_mul(12)
        .and_then(|v| v.checked_add(month - 1))
        .ok_or_else(|| vba(5, "DateSerial overflow"))?;
    let normalized_year = month_index.div_euclid(12);
    let normalized_month = month_index.rem_euclid(12) + 1;
    if !(100..=9999).contains(&normalized_year) {
        return Err(vba(5, "DateSerial year out of range"));
    }
    let days = datetime::days_from_civil(normalized_year as i32, normalized_month as u32, 1)
        .checked_add(day - 1)
        .ok_or_else(|| vba(5, "DateSerial overflow"))?;
    let serial = days as f64 + 25_569.0;
    if datetime::parts_from_serial(serial).is_none() {
        return Err(vba(5, "DateSerial out of range"));
    }
    Ok(serial)
}

pub(super) fn date_serial_fn(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 3, 3)?;
    let year = to_i64(arg_required(args, 0)?, -1_000_000, 1_000_000)?;
    let month = to_i64(arg_required(args, 1)?, -1_000_000, 1_000_000)?;
    let day = to_i64(arg_required(args, 2)?, -10_000_000, 10_000_000)?;
    Ok(Value::Date(normalize_date_serial(year, month, day)?))
}

pub(super) fn date_value_fn(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 1, 1)?;
    let value = arg_required(args, 0)?;
    let serial = match value {
        Value::Date(serial) => *serial,
        Value::String(text) => datetime::parse_date_text(text)
            .ok_or_else(|| vba(error_number::TYPE_MISMATCH, "invalid date string"))?,
        _ => {
            return Err(vba(
                error_number::TYPE_MISMATCH,
                "DateValue requires a string",
            ));
        }
    };
    Ok(Value::Date(serial.floor()))
}

pub(super) fn time_serial_fn(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 3, 3)?;
    let hour = to_i64(arg_required(args, 0)?, -1_000_000, 1_000_000)?;
    let minute = to_i64(arg_required(args, 1)?, -100_000_000, 100_000_000)?;
    let second = to_i64(
        arg_required(args, 2)?,
        i128::from(-6_000_000_000i64),
        i128::from(6_000_000_000i64),
    )?;
    let total = hour
        .checked_mul(3600)
        .and_then(|v| v.checked_add(minute.checked_mul(60)?))
        .and_then(|v| v.checked_add(second))
        .ok_or_else(|| vba(5, "TimeSerial overflow"))?;
    let seconds_in_day = total.rem_euclid(86_400);
    Ok(Value::Date(seconds_in_day as f64 / 86_400.0))
}

pub(super) fn time_value_fn(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 1, 1)?;
    let value = arg_required(args, 0)?;
    let serial = match value {
        Value::Date(serial) => *serial,
        Value::String(text) => {
            if let Some(fraction) = datetime::parse_time_fraction(text) {
                fraction
            } else {
                let parsed = datetime::parse_date_text(text)
                    .ok_or_else(|| vba(error_number::TYPE_MISMATCH, "invalid time string"))?;
                datetime::time_fraction(parsed)
            }
        }
        _ => {
            return Err(vba(
                error_number::TYPE_MISMATCH,
                "TimeValue requires a string",
            ));
        }
    };
    Ok(Value::Date(datetime::time_fraction(serial)))
}

pub(super) fn month_name_fn(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 1, 2)?;
    let month = to_i64(arg_required(args, 0)?, 1, 12)? as u32;
    let abbreviate = match arg_optional(args, 1) {
        Some(value) => value.to_bool()?,
        None => false,
    };
    let name =
        datetime::month_name(month, abbreviate).ok_or_else(|| vba(5, "month must be 1..12"))?;
    Ok(Value::String(name.to_string()))
}

pub(super) fn weekday_name_fn(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 1, 3)?;
    let weekday = to_i64(arg_required(args, 0)?, 1, 7)?;
    let abbreviate = match arg_optional(args, 1) {
        Some(value) => value.to_bool()?,
        None => false,
    };
    let firstday = match arg_optional(args, 2) {
        Some(value) => to_i64(value, 1, 7)?,
        None => 1,
    };
    let sunday_zero = ((weekday - 1) + (firstday - 1)).rem_euclid(7) as u32 + 1;
    let name = datetime::weekday_name(sunday_zero, abbreviate)
        .ok_or_else(|| vba(5, "weekday must be 1..7"))?;
    Ok(Value::String(name.to_string()))
}

pub(super) fn weekday_fn(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 1, 2)?;
    let serial = arg_date(arg_required(args, 0)?)?;
    if datetime::parts_from_serial(serial).is_none() {
        return Err(vba(5, "date out of range"));
    }
    let firstday = match arg_optional(args, 1) {
        Some(value) => to_i64(value, 1, 7)?,
        None => 1,
    };
    let offset = (firstday - 1) % 7;
    let sunday_zero = datetime::weekday_sunday_zero(serial);
    let result = (sunday_zero + 7 - offset as u32) % 7 + 1;
    Ok(Value::Long(result as i32))
}

pub(super) fn date_component_fn(kind: &str, args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 1, 1)?;
    let serial = arg_date(arg_required(args, 0)?)?;
    let parts = datetime::parts_from_serial(serial).ok_or_else(|| vba(5, "date out of range"))?;
    let value = match kind {
        "year" => i64::from(parts.year),
        "month" => i64::from(parts.month),
        "day" => i64::from(parts.day),
        "hour" => i64::from(parts.hour),
        "minute" => i64::from(parts.minute),
        _ => i64::from(parts.second),
    };
    Ok(Value::Long(value as i32))
}
