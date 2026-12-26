use super::{
    CallArg, CivilDate, DateOrder, DateSystem, ExcelError, FunctionContext, FunctionResult, Locale,
    Value, arg_value, coerce_to_text, date_error_to_excel, lift_unary_with_fuel, number_value,
};

fn month_from_name(name: &str, locale: &Locale) -> Option<u8> {
    locale.month_from_name(name)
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

pub(super) fn parse_date_text(
    text: &str,
    system: DateSystem,
    locale: &Locale,
) -> Result<f64, ExcelError> {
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
            if let Some(month) = month_from_name(first, locale) {
                let day = second.parse::<u8>().map_err(|_| ExcelError::Value)?;
                (year, month, day)
            } else if let Some(month) = month_from_name(second, locale) {
                let day = first.parse::<u8>().map_err(|_| ExcelError::Value)?;
                (year, month, day)
            } else if let (Ok(first_number), Ok(second_number)) =
                (first.parse::<u8>(), second.parse::<u8>())
            {
                match locale.date_order() {
                    DateOrder::DayMonthYear => (year, second_number, first_number),
                    DateOrder::MonthDayYear | DateOrder::YearMonthDay => {
                        (year, first_number, second_number)
                    }
                }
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

pub(super) fn fn_datevalue(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    let system = ctx.date_system();
    lift_unary_with_fuel(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_text(other, &locale) {
            Ok(text) => match parse_date_text(&text, system, &locale) {
                Ok(serial) => number_value(serial),
                Err(error) => Value::Error(error),
            },
            Err(error) => Value::Error(error),
        },
    })
}

pub(super) fn fn_timevalue(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary_with_fuel(ctx, value, |value| match value {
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
