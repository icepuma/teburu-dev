use super::{
    RuntimeError, Value, ValueError, datetime, error_number, is_named_date_format,
    unsupported_format, vba,
};

pub(super) fn is_date_format(format: &str) -> bool {
    let lower = format.to_ascii_lowercase();
    if is_named_date_format(lower.trim()) {
        return true;
    }
    let chars: Vec<char> = format.chars().collect();
    let mut index = 0usize;
    let mut has_date_token = false;
    let mut has_numeric_placeholder = false;
    while index < chars.len() {
        let ch = chars[index];
        if ch == '"' {
            index += 1;
            while index < chars.len() {
                let inner = chars[index];
                index += 1;
                if inner == '"' {
                    break;
                }
            }
            continue;
        }
        if ch == '\\' {
            index += 2;
            continue;
        }
        if ch == '[' {
            index += 1;
            while index < chars.len() && chars[index] != ']' {
                index += 1;
            }
            index += 1;
            continue;
        }
        if matches!(ch, '0' | '#' | '?' | '@' | '&' | '%') {
            has_numeric_placeholder = true;
        }
        let lower_ch = ch.to_ascii_lowercase();
        if matches!(
            lower_ch,
            'y' | 'd' | 'h' | 'n' | 's' | 'm' | 'w' | 'q' | 't' | 'c'
        ) {
            has_date_token = true;
        }
        index += 1;
    }
    if has_numeric_placeholder {
        return false;
    }
    has_date_token
}

pub(super) fn value_to_date_serial(value: &Value) -> Result<f64, RuntimeError> {
    match value {
        Value::Date(serial) => Ok(*serial),
        Value::String(text) => datetime::parse_date_text(text)
            .ok_or_else(|| vba(error_number::TYPE_MISMATCH, "invalid date string")),
        Value::Null => Err(ValueError::invalid_null().into()),
        other => Ok(other.to_f64()?),
    }
}

pub(super) fn format_named_date(
    host: &dyn crate::host::HostServices,
    serial: f64,
    lower: &str,
    first_day: i64,
    first_week: i64,
) -> Result<String, RuntimeError> {
    let key = lower.trim().to_ascii_lowercase();
    match key.as_str() {
        "general date" => {
            let parts =
                datetime::parts_from_serial(serial).ok_or_else(|| vba(5, "date out of range"))?;
            let has_date = serial.floor() != 0.0;
            let has_time = (serial - serial.floor()).abs() > 0.0 || !has_date;
            if has_date && !has_time {
                let pattern = host.locale_short_date_pattern();
                return format_datetime_pattern(host, serial, &pattern, first_day, first_week);
            }
            if !has_date && has_time {
                let pattern = host.locale_short_time_pattern();
                let _ = parts;
                return format_datetime_pattern(host, serial, &pattern, first_day, first_week);
            }
            let date_pattern = host.locale_short_date_pattern();
            let date = format_datetime_pattern(host, serial, &date_pattern, first_day, first_week)?;
            let time =
                format_datetime_pattern(host, serial, "h:mm:ss AM/PM", first_day, first_week)?;
            Ok(format!("{date} {time}"))
        }
        "long date" => {
            let pattern = host.locale_long_date_pattern();
            format_datetime_pattern(host, serial, &pattern, first_day, first_week)
        }
        "medium date" => format_datetime_pattern(host, serial, "dd-mmm-yy", first_day, first_week),
        "short date" => {
            let pattern = host.locale_short_date_pattern();
            format_datetime_pattern(host, serial, &pattern, first_day, first_week)
        }
        "long time" => {
            let pattern = host.locale_long_time_pattern();
            format_datetime_pattern(host, serial, &pattern, first_day, first_week)
        }
        "medium time" => {
            format_datetime_pattern(host, serial, "hh:mm AM/PM", first_day, first_week)
        }
        "short time" => {
            let pattern = host.locale_short_time_pattern();
            format_datetime_pattern(host, serial, &pattern, first_day, first_week)
        }
        _ => Err(unsupported_format(lower, "unknown named date format")),
    }
}

pub(super) fn format_datetime_pattern(
    host: &dyn crate::host::HostServices,
    serial: f64,
    pattern: &str,
    first_day: i64,
    first_week: i64,
) -> Result<String, RuntimeError> {
    let parts = datetime::parts_from_serial(serial)
        .ok_or_else(|| vba(error_number::INVALID_CALL, "date out of range"))?;
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut index = 0usize;
    let mut last_token_hour = false;
    let has_ampm = pattern.to_ascii_lowercase().contains("am/pm")
        || pattern.to_ascii_lowercase().contains("a/p")
        || pattern.to_ascii_lowercase().contains("ampm");
    while index < chars.len() {
        let ch = chars[index];
        if ch == '"' {
            index += 1;
            while index < chars.len() && chars[index] != '"' {
                out.push(chars[index]);
                index += 1;
            }
            if index < chars.len() {
                index += 1;
            }
            last_token_hour = false;
            continue;
        }
        if ch == '\\' {
            index += 1;
            if index < chars.len() {
                out.push(chars[index]);
                index += 1;
            }
            last_token_hour = false;
            continue;
        }
        if ch == '[' {
            // Bracket tags were expanded before formatting, but tolerate a
            // literal bracket in a quoted-equivalent context safely.
            out.push(ch);
            index += 1;
            continue;
        }
        if ch == '/' {
            out.push(host.date_separator());
            index += 1;
            continue;
        }
        if ch == ':' {
            out.push(host.time_separator());
            index += 1;
            continue;
        }
        let slice_string = |range: std::ops::Range<usize>| -> String {
            chars
                .get(range)
                .map(|slice| slice.iter().collect::<String>())
                .unwrap_or_default()
        };
        if slice_string(index..index.saturating_add(5)).eq_ignore_ascii_case("am/pm") {
            let is_pm = parts.hour >= 12;
            if ch.is_uppercase() {
                out.push_str(if is_pm { "PM" } else { "AM" });
            } else {
                out.push_str(if is_pm { "pm" } else { "am" });
            }
            index += 5;
            last_token_hour = false;
            continue;
        }
        if slice_string(index..index.saturating_add(4)).eq_ignore_ascii_case("ampm") {
            let is_pm = parts.hour >= 12;
            out.push_str(if is_pm { "PM" } else { "AM" });
            index += 4;
            last_token_hour = false;
            continue;
        }
        if slice_string(index..index.saturating_add(3)).eq_ignore_ascii_case("a/p") {
            let is_pm = parts.hour >= 12;
            out.push_str(if is_pm { "P" } else { "A" });
            index += 3;
            last_token_hour = false;
            continue;
        }
        let lower_ch = ch.to_ascii_lowercase();
        let run_len = chars[index..]
            .iter()
            .take_while(|c| c.to_ascii_lowercase() == lower_ch && c.is_ascii_alphabetic())
            .count();
        match lower_ch {
            'y' => {
                if run_len == 1 {
                    let day_of_year =
                        datetime::day_of_year(serial).ok_or_else(|| vba(5, "date out of range"))?;
                    out.push_str(&day_of_year.to_string());
                } else if run_len == 2 {
                    out.push_str(&format!("{:02}", parts.year.rem_euclid(100)));
                } else {
                    out.push_str(&format!("{:04}", parts.year));
                }
                index += run_len;
                last_token_hour = false;
            }
            'd' => {
                match run_len {
                    1 => out.push_str(&parts.day.to_string()),
                    2 => out.push_str(&format!("{:02}", parts.day)),
                    3 => {
                        let wd = datetime::weekday_sunday_zero(serial) + 1;
                        out.push_str(&host.locale_weekday_name(wd, true).unwrap_or_default());
                    }
                    4 => {
                        let wd = datetime::weekday_sunday_zero(serial) + 1;
                        out.push_str(&host.locale_weekday_name(wd, false).unwrap_or_default());
                    }
                    5 => {
                        let pattern = host.locale_short_date_pattern();
                        out.push_str(&format_datetime_pattern(
                            host, serial, &pattern, first_day, first_week,
                        )?);
                    }
                    _ => {
                        let pattern = host.locale_long_date_pattern();
                        out.push_str(&format_datetime_pattern(
                            host, serial, &pattern, first_day, first_week,
                        )?);
                    }
                }
                index += run_len;
                last_token_hour = false;
            }
            'm' => {
                let next_is_seconds = chars
                    .get(index + run_len)
                    .is_some_and(|c| c.eq_ignore_ascii_case(&'s'));
                let minute = last_token_hour || next_is_seconds;
                if minute {
                    match run_len {
                        1 => out.push_str(&parts.minute.to_string()),
                        _ => out.push_str(&format!("{:02}", parts.minute)),
                    }
                } else {
                    match run_len {
                        1 | 2 => out.push_str(&format!("{:0width$}", parts.month, width = run_len)),
                        3 => out.push_str(
                            &host
                                .locale_month_name(parts.month, true)
                                .unwrap_or_default(),
                        ),
                        _ => out.push_str(
                            &host
                                .locale_month_name(parts.month, false)
                                .unwrap_or_default(),
                        ),
                    }
                }
                index += run_len;
                last_token_hour = false;
            }
            'h' => {
                let hour12 = if parts.hour % 12 == 0 {
                    12
                } else {
                    parts.hour % 12
                };
                let hour = if has_ampm { hour12 } else { parts.hour };
                match run_len {
                    1 => out.push_str(&hour.to_string()),
                    _ => out.push_str(&format!("{hour:02}")),
                }
                index += run_len;
                last_token_hour = true;
            }
            'n' => {
                match run_len {
                    1 => out.push_str(&parts.minute.to_string()),
                    _ => out.push_str(&format!("{:02}", parts.minute)),
                }
                index += run_len;
                last_token_hour = false;
            }
            's' => {
                match run_len {
                    1 => out.push_str(&parts.second.to_string()),
                    _ => out.push_str(&format!("{:02}", parts.second)),
                }
                index += run_len;
                last_token_hour = false;
            }
            'w' => {
                if run_len == 1 {
                    let wd = weekday_with_first_day(serial, first_day);
                    out.push_str(&wd.to_string());
                } else {
                    let week = week_of_year(serial, first_day, first_week)?;
                    out.push_str(&week.to_string());
                }
                index += run_len;
                last_token_hour = false;
            }
            'q' => {
                out.push_str(&((parts.month - 1) / 3 + 1).to_string());
                index += run_len;
                last_token_hour = false;
            }
            'c' => {
                let pattern = if serial.floor() == 0.0 && serial != 0.0 {
                    "h:mm:ss AM/PM".to_string()
                } else if parts.hour == 0 && parts.minute == 0 && parts.second == 0 {
                    host.locale_short_date_pattern()
                } else {
                    format!("{} h:mm:ss AM/PM", host.locale_short_date_pattern())
                };
                out.push_str(&format_datetime_pattern(
                    host, serial, &pattern, first_day, first_week,
                )?);
                index += run_len;
                last_token_hour = false;
            }
            't' => {
                if run_len >= 5 {
                    let pattern = host.locale_long_time_pattern();
                    out.push_str(&format_datetime_pattern(
                        host, serial, &pattern, first_day, first_week,
                    )?);
                } else {
                    out.push_str(&slice_string(index..index + run_len));
                }
                index += run_len;
                last_token_hour = false;
            }
            _ => {
                out.push(ch);
                index += 1;
                if ch != ' ' {
                    last_token_hour = false;
                }
            }
        }
    }
    Ok(out)
}

fn weekday_with_first_day(serial: f64, first_day: i64) -> u32 {
    let sunday_zero = datetime::weekday_sunday_zero(serial);
    let offset = ((first_day - 1) % 7) as u32;
    (sunday_zero + 7 - offset) % 7 + 1
}

fn week_of_year(serial: f64, first_day: i64, first_week: i64) -> Result<u32, RuntimeError> {
    let parts = datetime::parts_from_serial(serial).ok_or_else(|| vba(5, "date out of range"))?;
    let day_of_year = datetime::day_of_year(serial).ok_or_else(|| vba(5, "date out of range"))?;
    let jan1 =
        datetime::serial_from_ymd(parts.year, 1, 1).ok_or_else(|| vba(5, "date out of range"))?;
    let jan1_wd = weekday_with_first_day(jan1, first_day);
    let start_offset = i64::from(jan1_wd) - 1;
    let mut week = (start_offset + i64::from(day_of_year) - 1) / 7 + 1;
    if first_week >= 2 && start_offset > 3 {
        week -= 1;
    }
    if first_week >= 3 && start_offset > 0 {
        week -= 1;
    }
    Ok(week.max(1) as u32)
}
