use super::{
    FormatCondition, Interpreter, RuntimeError, Value, arg_optional, arg_required, error_number,
    format_datetime_pattern, format_named_date, format_named_numeric, format_numeric_pattern,
    group_digits_with, is_date_format, require_args, to_f64, to_i64, to_text, unsupported,
    value_to_date_serial, vba,
};

impl FormatCondition {
    pub(super) fn matches(self, number: f64) -> bool {
        match self {
            Self::Lt(bound) => number < bound,
            Self::Le(bound) => number <= bound,
            Self::Gt(bound) => number > bound,
            Self::Ge(bound) => number >= bound,
            Self::Eq(bound) => number == bound,
            Self::Ne(bound) => number != bound,
        }
    }
}

fn parse_format_condition(text: &str) -> Option<FormatCondition> {
    let trimmed = text.trim();
    let (operator, rest) = if let Some(rest) = trimmed.strip_prefix("<>") {
        ("<>", rest)
    } else if let Some(rest) = trimmed.strip_prefix("<=") {
        ("<=", rest)
    } else if let Some(rest) = trimmed.strip_prefix(">=") {
        (">=", rest)
    } else if let Some(rest) = trimmed.strip_prefix('<') {
        ("<", rest)
    } else if let Some(rest) = trimmed.strip_prefix('>') {
        (">", rest)
    } else {
        let rest = trimmed.strip_prefix('=')?;
        ("=", rest)
    };
    let bound: f64 = rest.trim().parse().ok()?;
    if !bound.is_finite() {
        return None;
    }
    Some(match operator {
        "<" => FormatCondition::Lt(bound),
        "<=" => FormatCondition::Le(bound),
        ">" => FormatCondition::Gt(bound),
        ">=" => FormatCondition::Ge(bound),
        "=" => FormatCondition::Eq(bound),
        _ => FormatCondition::Ne(bound),
    })
}

pub(super) fn unsupported_format(pattern: &str, detail: impl Into<String>) -> RuntimeError {
    unsupported(
        "vba.runtime.unsupported_format",
        "Format",
        format!("format pattern '{pattern}': {}", detail.into()),
    )
}

/// Expands bracketed format tags: strips color tags, turns currency/locale
/// tags into escaped literals, parses conditional tags, and rejects
/// `DBNum`/elapsed/unknown tags with typed diagnostics.
pub(super) fn expand_format_brackets(
    pattern: &str,
) -> Result<(Option<FormatCondition>, String), RuntimeError> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut condition: Option<FormatCondition> = None;
    let mut index = 0usize;
    while index < chars.len() {
        let ch = chars[index];
        if ch == '"' {
            out.push(ch);
            index += 1;
            while index < chars.len() {
                let inner = chars[index];
                out.push(inner);
                index += 1;
                if inner == '"' {
                    break;
                }
            }
            continue;
        }
        if ch == '\\' {
            out.push(ch);
            index += 1;
            if index < chars.len() {
                out.push(chars[index]);
                index += 1;
            }
            continue;
        }
        if ch == '[' {
            let mut content = String::new();
            index += 1;
            let mut closed = false;
            while index < chars.len() {
                if chars[index] == ']' {
                    closed = true;
                    index += 1;
                    break;
                }
                content.push(chars[index]);
                index += 1;
            }
            if !closed {
                return Err(unsupported_format(
                    pattern,
                    "unterminated '[' in format pattern",
                ));
            }
            let trimmed = content.trim();
            let lower = trimmed.to_ascii_lowercase();
            if lower.starts_with("dbnum") {
                return Err(unsupported_format(
                    pattern,
                    format!("DBNum tag '[{trimmed}]' is not supported deterministically"),
                ));
            }
            if matches!(
                lower.as_str(),
                "black" | "white" | "red" | "green" | "blue" | "yellow" | "cyan" | "magenta"
            ) || (lower.starts_with("color")
                && lower["color".len()..]
                    .trim()
                    .parse::<u8>()
                    .is_ok_and(|n| (1..=56).contains(&n)))
            {
                // Color tags do not change the returned plain string.
                continue;
            }
            if let Some(after) = trimmed.strip_prefix('$') {
                // Currency/locale tag: [$<symbol>-<locale>] or [$$-409].
                let symbol = match after.rsplit_once('-') {
                    Some((symbol, _locale)) => symbol,
                    None => after,
                };
                for sym_char in symbol.chars() {
                    out.push('\\');
                    out.push(sym_char);
                }
                continue;
            }
            if let Some(parsed) = parse_format_condition(trimmed) {
                if condition.is_some() {
                    return Err(unsupported_format(
                        pattern,
                        "multiple conditional sections in one format section",
                    ));
                }
                condition = Some(parsed);
                continue;
            }
            if matches!(lower.as_str(), "h" | "hh" | "m" | "mm" | "s" | "ss") {
                return Err(unsupported_format(
                    pattern,
                    format!("elapsed-time tag '[{trimmed}]' is not supported"),
                ));
            }
            return Err(unsupported_format(
                pattern,
                format!("unsupported bracket tag '[{trimmed}]'"),
            ));
        }
        out.push(ch);
        index += 1;
    }
    Ok((condition, out))
}

pub(super) fn is_named_date_format(lower: &str) -> bool {
    matches!(
        lower,
        "general date"
            | "long date"
            | "medium date"
            | "short date"
            | "long time"
            | "medium time"
            | "short time"
    )
}

fn is_named_numeric_format(lower: &str) -> bool {
    matches!(
        lower,
        "general number"
            | "general"
            | "fixed"
            | "standard"
            | "percent"
            | "currency"
            | "scientific"
            | "yes/no"
            | "true/false"
            | "on/off"
    )
}

pub(super) fn format_function(interp: &Interpreter, args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 1, 4)?;
    let expression = arg_required(args, 0)?;
    let format = match arg_optional(args, 1) {
        Some(value) => to_text(value)?,
        None => String::new(),
    };
    let first_day = match arg_optional(args, 2) {
        Some(value) => {
            let value = to_i64(value, 0, 7)?;
            if value == 0 { 1 } else { value }
        }
        None => 1,
    };
    let first_week = match arg_optional(args, 3) {
        Some(value) => {
            let value = to_i64(value, 0, 3)?;
            if value == 0 { 1 } else { value }
        }
        None => 1,
    };
    let host = interp.host.as_ref();
    let trimmed_format = format.trim();
    let lower_named = trimmed_format.to_ascii_lowercase();
    if matches!(expression, Value::Null) {
        let sections = split_format_sections(&format);
        if sections.len() == 4 {
            let (_condition, cleaned) = expand_format_brackets(sections[3])?;
            if cleaned.is_empty() {
                return Ok(Value::String(String::new()));
            }
            if let Some(literal) = format_string_pattern(expr_text_for_null(), &cleaned)? {
                return Ok(Value::String(literal));
            }
            return Ok(Value::String(unescape_format_literals(&cleaned)?));
        }
        return Ok(Value::Null);
    }
    if format.is_empty() {
        return Ok(Value::String(to_text(expression)?));
    }
    // Named formats.
    if is_named_date_format(&lower_named) {
        let serial = value_to_date_serial(expression)?;
        return Ok(Value::String(format_named_date(
            host,
            serial,
            &lower_named,
            first_day,
            first_week,
        )?));
    }
    if is_named_numeric_format(&lower_named) {
        if let Value::String(text) = expression {
            let lower_text = text.trim().to_ascii_lowercase();
            let is_truthy = matches!(lower_text.as_str(), "true" | "yes" | "on");
            match lower_named.as_str() {
                "yes/no" => {
                    return Ok(Value::String(
                        if is_truthy { "Yes" } else { "No" }.to_string(),
                    ));
                }
                "true/false" => {
                    return Ok(Value::String(
                        if is_truthy { "True" } else { "False" }.to_string(),
                    ));
                }
                "on/off" => {
                    return Ok(Value::String(
                        if is_truthy { "On" } else { "Off" }.to_string(),
                    ));
                }
                _ => {}
            }
        }
        let number = to_f64(expression)?;
        return Ok(Value::String(format_named_numeric(
            host,
            number,
            &lower_named,
        )?));
    }
    // User-defined string formats (for Null/string or any value with @/&).
    let sections = split_format_sections(&format);
    let string_pattern = format.contains('@')
        || format.contains('&')
        || sections
            .iter()
            .any(|section| is_case_directive_only(section));
    if string_pattern {
        let text = match expression {
            Value::String(text) => text.clone(),
            other => to_text(other)?,
        };
        let expanded: Vec<String> = sections
            .iter()
            .map(|section| expand_format_brackets(section).map(|(_, cleaned)| cleaned))
            .collect::<Result<Vec<_>, _>>()?;
        if expanded.len() > 2 {
            return Err(unsupported_format(
                &format,
                "string formats support at most two sections",
            ));
        }
        let chosen = if expanded.len() == 2 && text.is_empty() {
            &expanded[1]
        } else {
            &expanded[0]
        };
        if let Some(result) = format_string_pattern(&text, chosen)? {
            return Ok(Value::String(result));
        }
        return Err(unsupported_format(
            &format,
            "string placeholder expected in string format",
        ));
    }
    // Date/time user-defined formats.
    if is_date_format(&format) || is_date_format(sections[0]) {
        let serial = value_to_date_serial(expression)?;
        let (_, pattern) = expand_format_brackets(sections[0])?;
        return Ok(Value::String(format_datetime_pattern(
            host, serial, &pattern, first_day, first_week,
        )?));
    }
    if let Value::String(text) = expression
        && text.trim().parse::<f64>().is_err()
    {
        return Ok(Value::String(text.clone()));
    }
    let number = to_f64(expression)?;
    Ok(Value::String(format_numeric_pattern(
        host, number, &format,
    )?))
}

fn expr_text_for_null() -> &'static str {
    ""
}

fn is_case_directive_only(section: &str) -> bool {
    let trimmed = section.trim();
    if trimmed.is_empty() {
        return false;
    }
    let mut saw_directive = false;
    for ch in trimmed.chars() {
        match ch {
            '<' | '>' => saw_directive = true,
            '!' | ' ' | '\t' => {}
            _ => return false,
        }
    }
    saw_directive
}

fn unescape_format_literals(pattern: &str) -> Result<String, RuntimeError> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut index = 0usize;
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
            continue;
        }
        if ch == '\\' {
            index += 1;
            if index < chars.len() {
                out.push(chars[index]);
                index += 1;
            }
            continue;
        }
        if ch == '<' || ch == '>' || ch == '!' {
            index += 1;
            continue;
        }
        out.push(ch);
        index += 1;
    }
    Ok(out)
}

fn chars_is_empty_directive(literal: &str) -> bool {
    literal.is_empty()
}

fn format_string_pattern(text: &str, pattern: &str) -> Result<Option<String>, RuntimeError> {
    let mut placeholder_count = 0usize;
    let mut chars: Vec<char> = Vec::new();
    let mut index = 0usize;
    let pattern_chars: Vec<char> = pattern.chars().collect();
    let mut left_align = false;
    let mut lowercase = false;
    let mut uppercase = false;
    while index < pattern_chars.len() {
        let ch = pattern_chars[index];
        if ch == '"' {
            index += 1;
            while index < pattern_chars.len() && pattern_chars[index] != '"' {
                chars.push(pattern_chars[index]);
                index += 1;
            }
            if index < pattern_chars.len() {
                index += 1;
            }
            continue;
        }
        if ch == '\\' {
            index += 1;
            if index < pattern_chars.len() {
                chars.push(pattern_chars[index]);
                index += 1;
            }
            continue;
        }
        match ch {
            '@' | '&' => {
                placeholder_count += 1;
                chars.push(ch);
                index += 1;
            }
            '!' => {
                left_align = true;
                index += 1;
            }
            '<' => {
                lowercase = true;
                index += 1;
            }
            '>' => {
                uppercase = true;
                index += 1;
            }
            other => {
                chars.push(other);
                index += 1;
            }
        }
    }
    if placeholder_count == 0 {
        let mut literal: String = chars.into_iter().collect();
        if chars_is_empty_directive(&literal) {
            literal = if lowercase {
                text.to_lowercase()
            } else if uppercase {
                text.to_uppercase()
            } else {
                text.to_string()
            };
        } else {
            if lowercase {
                literal = literal.to_lowercase();
            }
            if uppercase {
                literal = literal.to_uppercase();
            }
        }
        return Ok(Some(literal));
    }
    let mut text = text.to_string();
    if lowercase {
        text = text.to_lowercase();
    }
    if uppercase {
        text = text.to_uppercase();
    }
    let text_chars: Vec<char> = text.chars().collect();
    let mut filled: Vec<char> = Vec::with_capacity(placeholder_count);
    if left_align {
        for position in 0..placeholder_count {
            filled.push(text_chars.get(position).copied().unwrap_or('\0'));
        }
    } else {
        let padding = placeholder_count.saturating_sub(text_chars.len());
        filled.extend(std::iter::repeat_n('\0', padding));
        let start = text_chars.len().saturating_sub(placeholder_count);
        for ch in &text_chars[start..] {
            filled.push(*ch);
        }
    }
    let mut placeholder_index = 0usize;
    let mut out = String::new();
    for ch in chars {
        if ch == '@' || ch == '&' {
            let filled_char = filled.get(placeholder_index).copied().unwrap_or('\0');
            placeholder_index += 1;
            if filled_char == '\0' {
                if ch == '@' {
                    out.push(' ');
                }
            } else {
                out.push(filled_char);
            }
        } else {
            out.push(ch);
        }
    }
    Ok(Some(out))
}

pub(super) fn split_format_sections(pattern: &str) -> Vec<&str> {
    let mut sections = Vec::new();
    let mut start = 0usize;
    let mut in_quotes = false;
    let mut escaped = false;
    for (index, ch) in pattern.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && !in_quotes {
            escaped = true;
            continue;
        }
        if ch == '"' {
            in_quotes = !in_quotes;
        } else if ch == ';' && !in_quotes {
            sections.push(&pattern[start..index]);
            start = index + 1;
        }
    }
    sections.push(&pattern[start..]);
    sections
}

pub(super) fn format_number_variant(
    interp: &Interpreter,
    kind: &str,
    args: &[Value],
) -> Result<Value, RuntimeError> {
    require_args(args, 1, 5)?;
    let expression = arg_required(args, 0)?;
    if matches!(expression, Value::Null) {
        return Ok(Value::Null);
    }
    let host = interp.host.as_ref();
    let number = to_f64(expression)?;
    let digits = match arg_optional(args, 1) {
        Some(value) => {
            let number = to_i64(value, -1, 15)? as i32;
            if number < 0 { 2 } else { number as usize }
        }
        None => 2,
    };
    let include_leading = match arg_optional(args, 2) {
        Some(value) => tri_state(value)?,
        None => true,
    };
    let use_parens = match arg_optional(args, 3) {
        Some(value) => tri_state(value)?,
        None => false,
    };
    let group_digits_flag = match arg_optional(args, 4) {
        Some(value) => tri_state(value)?,
        None => true,
    };
    let scaled = if kind == "formatpercent" {
        number * 100.0
    } else {
        number
    };
    if !scaled.is_finite() {
        return Err(vba(error_number::OVERFLOW, "Format value is not finite"));
    }
    let fixed = format!("{:.prec$}", scaled.abs(), prec = digits);
    let (int_raw, frac_part) = match fixed.split_once('.') {
        Some((a, b)) => (a.to_string(), b.to_string()),
        None => (fixed.clone(), String::new()),
    };
    let mut int_part = if group_digits_flag {
        group_digits_with(&int_raw, host.thousands_separator())
    } else {
        int_raw
    };
    let mut fixed_body = if frac_part.is_empty() {
        int_part.clone()
    } else {
        format!("{int_part}{}{frac_part}", host.decimal_separator())
    };
    if !include_leading && scaled.abs() < 1.0 && scaled != 0.0 {
        int_part.clear();
        if !frac_part.is_empty() {
            let trimmed = frac_part.trim_start_matches('0');
            let trimmed = if trimmed.is_empty() { "0" } else { trimmed };
            fixed_body = format!("{}{trimmed}", host.decimal_separator());
        } else {
            fixed_body = "0".to_string();
        }
    }
    let negative = scaled < 0.0 && scaled != 0.0;
    let body = match kind {
        "formatpercent" => format!("{fixed_body}%"),
        "formatcurrency" => {
            let symbol = host.currency_symbol();
            if negative && use_parens {
                return Ok(Value::String(format!("({symbol}{fixed_body})")));
            }
            format!("{symbol}{fixed_body}")
        }
        _ => fixed_body,
    };
    let result = if negative && !use_parens {
        format!("-{body}")
    } else if negative && kind != "formatcurrency" {
        format!("({body})")
    } else {
        body
    };
    Ok(Value::String(result))
}

fn tri_state(value: &Value) -> Result<bool, RuntimeError> {
    let number = to_i64(value, -2, 1)?;
    Ok(match number {
        -2 => true,
        0 => false,
        _ => true,
    })
}

pub(super) fn format_datetime_variant(
    interp: &Interpreter,
    args: &[Value],
) -> Result<Value, RuntimeError> {
    require_args(args, 1, 2)?;
    let expression = arg_required(args, 0)?;
    if matches!(expression, Value::Null) {
        return Ok(Value::Null);
    }
    let host = interp.host.as_ref();
    let serial = value_to_date_serial(expression)?;
    let format = match arg_optional(args, 1) {
        Some(value) => to_i64(value, 0, 4)?,
        None => 0,
    };
    let pattern = match format {
        0 => "General Date",
        1 => "Long Date",
        2 => "Short Date",
        3 => "Long Time",
        4 => "Short Time",
        _ => {
            return Err(vba(
                error_number::INVALID_CALL,
                "FormatDateTime format must be 0..4",
            ));
        }
    };
    Ok(Value::String(format_named_date(
        host, serial, pattern, 1, 1,
    )?))
}
