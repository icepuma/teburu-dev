//! Calendar/date-time helpers for the VBA `Date` type.
//!
//! VBA dates are OLE Automation style day counts stored as `Double`, with the
//! epoch 1899-12-30. Unlike the Excel 1900 worksheet serial system, there is no
//! fictitious 1900-02-29 leap day: serial 2 is 1900-01-01 and serial 61 is
//! 1900-03-01. The supported civil range is 0100-01-01 through 9999-12-31.
//! All conversions are pure integer/Gregorian arithmetic with no host clock,
//! timezone, or locale access.

/// Maximum supported year.
pub(crate) const MIN_YEAR: i32 = 100;
/// Maximum supported year.
pub(crate) const MAX_YEAR: i32 = 9999;
const SECONDS_PER_DAY: f64 = 86_400.0;

/// Broken-down date/time parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DateTimeParts {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

/// Days from 1970-01-01 to the given proleptic Gregorian civil date.
pub(crate) const fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = (year - era * 400) as i64;
    let month = month as i64;
    let day = day as i64;
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era as i64 * 146_097 + day_of_era - 719_468
}

/// Proleptic Gregorian civil date from days since 1970-01-01.
pub(crate) const fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let year = year + if month <= 2 { 1 } else { 0 };
    (year as i32, month as u32, day as u32)
}

/// Days from the VBA epoch (1899-12-30) to 1970-01-01.
const EPOCH_OFFSET_DAYS: i64 = 25_569;

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// Number of days in a Gregorian month.
pub(crate) fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Validates a civil date within the VBA Date range.
pub(crate) fn is_valid_date(year: i32, month: u32, day: u32) -> bool {
    (MIN_YEAR..=MAX_YEAR).contains(&year)
        && (1..=12).contains(&month)
        && day >= 1
        && day <= days_in_month(year, month)
}

/// Converts a civil date to a VBA day serial (time 00:00:00).
pub(crate) fn serial_from_ymd(year: i32, month: u32, day: u32) -> Option<f64> {
    if !is_valid_date(year, month, day) {
        return None;
    }
    let days = days_from_civil(year, month, day) + EPOCH_OFFSET_DAYS;
    Some(days as f64)
}

/// Converts a VBA date serial to local civil date/time parts, rounding to the
/// nearest second.
pub(crate) fn parts_from_serial(serial: f64) -> Option<DateTimeParts> {
    if !serial.is_finite() {
        return None;
    }
    let total_seconds = (serial * SECONDS_PER_DAY).round();
    let day_serial = (total_seconds / SECONDS_PER_DAY).floor() as i64;
    let seconds_in_day = (total_seconds - day_serial as f64 * SECONDS_PER_DAY).round() as i64;
    let (seconds_in_day, day_serial) = if seconds_in_day >= 86_400 {
        (seconds_in_day - 86_400, day_serial + 1)
    } else if seconds_in_day < 0 {
        (seconds_in_day + 86_400, day_serial - 1)
    } else {
        (seconds_in_day, day_serial)
    };
    let days_unix = day_serial - EPOCH_OFFSET_DAYS;
    let (year, month, day) = civil_from_days(days_unix);
    if !(MIN_YEAR..=MAX_YEAR).contains(&year) {
        return None;
    }
    let hour = (seconds_in_day / 3600) as u32;
    let minute = ((seconds_in_day % 3600) / 60) as u32;
    let second = (seconds_in_day % 60) as u32;
    Some(DateTimeParts {
        year,
        month,
        day,
        hour,
        minute,
        second,
    })
}

/// Serial day count (floor) for a serial value.
pub(crate) fn serial_day(serial: f64) -> i64 {
    serial.floor() as i64
}

/// Time-of-day fraction for a serial value.
pub(crate) fn time_fraction(serial: f64) -> f64 {
    serial - serial.floor()
}

/// Weekday index with Sunday = 0 through Saturday = 6.
pub(crate) fn weekday_sunday_zero(serial: f64) -> u32 {
    let day = serial_day(serial);
    ((day + 6).rem_euclid(7)) as u32
}

/// Day of year (1-based) for a serial.
pub(crate) fn day_of_year(serial: f64) -> Option<u32> {
    let parts = parts_from_serial(serial)?;
    let start = serial_from_ymd(parts.year, 1, 1)?;
    let current = serial_from_ymd(parts.year, parts.month, parts.day)?;
    Some((current - start) as u32 + 1)
}

/// Adds a number of months to a serial, clamping the day to the target month.
pub(crate) fn add_months(serial: f64, months: i64) -> Option<f64> {
    let parts = parts_from_serial(serial)?;
    let month_index = i64::from(parts.year) * 12 + i64::from(parts.month) - 1 + months;
    let year = i32::try_from(month_index.div_euclid(12)).ok()?;
    let month = u32::try_from(month_index.rem_euclid(12) + 1).ok()?;
    if !(MIN_YEAR..=MAX_YEAR).contains(&year) {
        return None;
    }
    let day = parts.day.min(days_in_month(year, month));
    let new_date = serial_from_ymd(year, month, day)?;
    let fraction = serial - serial.floor();
    Some(new_date + fraction)
}

/// Month name in English (deterministic locale), full or abbreviated.
pub(crate) fn month_name(month: u32, abbreviate: bool) -> Option<&'static str> {
    const FULL: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    const ABBR: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    if !(1..=12).contains(&month) {
        return None;
    }
    let index = (month - 1) as usize;
    Some(if abbreviate { ABBR[index] } else { FULL[index] })
}

/// Weekday name in English (deterministic locale), Sunday = 1 .. Saturday = 7.
pub(crate) fn weekday_name(weekday: u32, abbreviate: bool) -> Option<&'static str> {
    const FULL: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    const ABBR: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    if !(1..=7).contains(&weekday) {
        return None;
    }
    let index = (weekday - 1) as usize;
    Some(if abbreviate { ABBR[index] } else { FULL[index] })
}

/// Localized month names for deterministic injected locales (French, German,
/// Spanish, Japanese); unknown locales fall back to invariant English.
pub(crate) fn month_name_for_locale(locale: &str, month: u32, abbreviate: bool) -> Option<String> {
    if !(1..=12).contains(&month) {
        return None;
    }
    let index = (month - 1) as usize;
    let prefix = locale
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let table: Option<(&[&str; 12], &[&str; 12])> = match prefix.as_str() {
        "fr" => Some((
            &[
                "janvier",
                "février",
                "mars",
                "avril",
                "mai",
                "juin",
                "juillet",
                "août",
                "septembre",
                "octobre",
                "novembre",
                "décembre",
            ],
            &[
                "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.",
                "nov.", "déc.",
            ],
        )),
        "de" => Some((
            &[
                "Januar",
                "Februar",
                "März",
                "April",
                "Mai",
                "Juni",
                "Juli",
                "August",
                "September",
                "Oktober",
                "November",
                "Dezember",
            ],
            &[
                "Jan", "Feb", "Mär", "Apr", "Mai", "Jun", "Jul", "Aug", "Sep", "Okt", "Nov", "Dez",
            ],
        )),
        "es" => Some((
            &[
                "enero",
                "febrero",
                "marzo",
                "abril",
                "mayo",
                "junio",
                "julio",
                "agosto",
                "septiembre",
                "octubre",
                "noviembre",
                "diciembre",
            ],
            &[
                "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic",
            ],
        )),
        "ja" => Some((
            &[
                "1月", "2月", "3月", "4月", "5月", "6月", "7月", "8月", "9月", "10月", "11月",
                "12月",
            ],
            &[
                "1月", "2月", "3月", "4月", "5月", "6月", "7月", "8月", "9月", "10月", "11月",
                "12月",
            ],
        )),
        _ => None,
    };
    if let Some((full, abbr)) = table {
        return Some(if abbreviate { abbr[index] } else { full[index] }.to_string());
    }
    month_name(month, abbreviate).map(str::to_string)
}

/// Localized weekday names for deterministic injected locales; unknown locales
/// fall back to invariant English. `weekday` is Sunday=1 .. Saturday=7.
pub(crate) fn weekday_name_for_locale(
    locale: &str,
    weekday: u32,
    abbreviate: bool,
) -> Option<String> {
    if !(1..=7).contains(&weekday) {
        return None;
    }
    let index = (weekday - 1) as usize;
    let prefix = locale
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let table: Option<(&[&str; 7], &[&str; 7])> = match prefix.as_str() {
        "fr" => Some((
            &[
                "dimanche", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi",
            ],
            &["dim.", "lun.", "mar.", "mer.", "jeu.", "ven.", "sam."],
        )),
        "de" => Some((
            &[
                "Sonntag",
                "Montag",
                "Dienstag",
                "Mittwoch",
                "Donnerstag",
                "Freitag",
                "Samstag",
            ],
            &["So", "Mo", "Di", "Mi", "Do", "Fr", "Sa"],
        )),
        "es" => Some((
            &[
                "domingo",
                "lunes",
                "martes",
                "miércoles",
                "jueves",
                "viernes",
                "sábado",
            ],
            &["dom", "lun", "mar", "mié", "jue", "vie", "sáb"],
        )),
        "ja" => Some((
            &[
                "日曜日",
                "月曜日",
                "火曜日",
                "水曜日",
                "木曜日",
                "金曜日",
                "土曜日",
            ],
            &["日", "月", "火", "水", "木", "金", "土"],
        )),
        _ => None,
    };
    if let Some((full, abbr)) = table {
        return Some(if abbreviate { abbr[index] } else { full[index] }.to_string());
    }
    weekday_name(weekday, abbreviate).map(str::to_string)
}

fn month_from_name(name: &str) -> Option<u32> {
    let lower = name.trim().trim_end_matches('.').to_ascii_lowercase();
    const FULL: [&str; 12] = [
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
    for (index, month) in FULL.iter().enumerate() {
        let abbrev = &month[..3];
        if lower == *month || lower == abbrev {
            return Some(index as u32 + 1);
        }
    }
    None
}

fn normalize_year(year: i32) -> i32 {
    if (0..=29).contains(&year) {
        2000 + year
    } else if (30..=99).contains(&year) {
        1900 + year
    } else {
        year
    }
}

/// Parses a time-of-day string into a day fraction.
pub(crate) fn parse_time_fraction(text: &str) -> Option<f64> {
    let mut working = text.trim().to_ascii_lowercase();
    let mut am_pm = None;
    if working.ends_with("am") {
        am_pm = Some(false);
        working = working[..working.len() - 2].trim().to_string();
    } else if working.ends_with("pm") {
        am_pm = Some(true);
        working = working[..working.len() - 2].trim().to_string();
    }
    let mut parts = working.split(':');
    let hour_text = parts.next()?.trim();
    let mut hour: i32 = hour_text.parse().ok()?;
    let minute: i32 = match parts.next() {
        Some(part) => part.trim().parse().ok()?,
        None => 0,
    };
    let sec_text = parts.next();
    if parts.next().is_some() {
        return None;
    }
    let second_f: f64 = match sec_text {
        Some(part) => part.trim().parse().ok()?,
        None => 0.0,
    };
    if !(0.0..60.0).contains(&second_f) || !(0..60).contains(&minute) {
        return None;
    }
    if let Some(pm) = am_pm {
        if !(1..=12).contains(&hour) {
            return None;
        }
        if pm && hour < 12 {
            hour += 12;
        } else if !pm && hour == 12 {
            hour = 0;
        }
    } else if !(0..=23).contains(&hour) {
        return None;
    }
    let total = f64::from(hour) * 3600.0 + f64::from(minute) * 60.0 + second_f;
    Some(total / SECONDS_PER_DAY)
}

/// Parses a deterministic date/time string. Supports ISO-like `yyyy-mm-dd`,
/// US-like `m/d/yyyy`, month-name formats, and time suffixes/AM-PM markers.
pub(crate) fn parse_date_text(text: &str) -> Option<f64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    // Try time-only first: if it parses, return the fraction.
    if !text.contains('-') && !text.contains('/') {
        if let Ok(number) = text.parse::<f64>()
            && number.is_finite()
        {
            return Some(number);
        }
        return parse_time_fraction(text);
    }
    // Separate date and optional time at whitespace or 'T'.
    let mut date_part = text;
    let mut time_part: Option<&str> = None;
    if let Some(index) = text.find('T') {
        date_part = &text[..index];
        time_part = Some(&text[index + 1..]);
    } else {
        // Find a whitespace boundary where the remainder looks like a time.
        for (index, ch) in text.char_indices() {
            if ch.is_whitespace() {
                let rest = text[index..].trim();
                if rest.contains(':')
                    || rest.to_ascii_lowercase().ends_with("am")
                    || rest.to_ascii_lowercase().ends_with("pm")
                {
                    let candidate_date = text[..index].trim();
                    if candidate_date.contains('-')
                        || candidate_date.contains('/')
                        || month_from_name(candidate_date.split_whitespace().next().unwrap_or(""))
                            .is_some()
                        || date_part_has_month_name(candidate_date)
                    {
                        date_part = candidate_date;
                        time_part = Some(rest);
                        break;
                    }
                }
            }
        }
    }
    let date_serial = parse_date_only(date_part)?;
    let time_fraction = match time_part {
        Some(part) if !part.trim().is_empty() => parse_time_fraction(part)?,
        _ => 0.0,
    };
    Some(date_serial + time_fraction)
}

fn date_part_has_month_name(text: &str) -> bool {
    text.split_whitespace()
        .any(|word| month_from_name(word).is_some())
}

fn parse_date_only(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    if trimmed.contains('/') || trimmed.contains('-') {
        let separator = if trimmed.contains('/') { '/' } else { '-' };
        let parts: Vec<&str> = trimmed.split(separator).map(str::trim).collect();
        if parts.len() != 3 {
            return None;
        }
        let (year, month, day) = if parts[0].len() >= 3 {
            (
                parts[0].parse::<i32>().ok()?,
                parts[1].parse::<u32>().ok()?,
                parts[2].parse::<u32>().ok()?,
            )
        } else {
            let first = parts[0].parse::<i32>().ok()?;
            let second = parts[1].parse::<i32>().ok()?;
            let year = normalize_year(parts[2].parse::<i32>().ok()?);
            if first > 12 && second <= 12 {
                (year, second as u32, first as u32)
            } else {
                (year, first as u32, second as u32)
            }
        };
        return serial_from_ymd(year, month, day);
    }
    // Month-name forms: "January 1, 2020", "1 Jan 2020", "Jan-1-2020".
    let normalized = trimmed.replace(',', " ");
    let tokens: Vec<&str> = normalized.split_whitespace().collect();
    if tokens.len() == 3 {
        if let Some(month) = month_from_name(tokens[0]) {
            let day = tokens[1].parse::<u32>().ok()?;
            let year = normalize_year(tokens[2].parse::<i32>().ok()?);
            return serial_from_ymd(year, month, day);
        }
        if let Some(month) = month_from_name(tokens[1]) {
            let day = tokens[0].parse::<u32>().ok()?;
            let year = normalize_year(tokens[2].parse::<i32>().ok()?);
            return serial_from_ymd(year, month, day);
        }
    }
    if tokens.len() == 2
        && let Some(month) = month_from_name(tokens[0])
        && let Ok(year) = tokens[1].parse::<i32>()
    {
        return serial_from_ymd(normalize_year(year), month, 1);
    }
    None
}

/// Formats date/time parts using a deterministic English long representation.
pub(crate) fn format_parts_default(parts: DateTimeParts) -> String {
    if parts.hour == 0 && parts.minute == 0 && parts.second == 0 {
        format!("{}/{:02}/{:02}", parts.month, parts.day, parts.year)
    } else {
        format!(
            "{}/{:02}/{:02} {:02}:{:02}:{:02}",
            parts.month, parts.day, parts.year, parts.hour, parts.minute, parts.second
        )
    }
}
