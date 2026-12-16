use super::{
    NumToken, ParsedNumericSection, RuntimeError, error_number, expand_format_brackets,
    split_format_sections, unsupported_format, vba,
};

fn tokenize_format_section(pattern: &str, section: &str) -> Result<Vec<NumToken>, RuntimeError> {
    let chars: Vec<char> = section.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        let ch = chars[index];
        if ch == '"' {
            index += 1;
            while index < chars.len() && chars[index] != '"' {
                tokens.push(NumToken::Char(chars[index]));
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
                tokens.push(NumToken::Char(chars[index]));
                index += 1;
            }
            continue;
        }
        match ch {
            '0' | '#' | '?' => {
                tokens.push(NumToken::Digit(ch));
                index += 1;
            }
            '.' => {
                tokens.push(NumToken::Dot);
                index += 1;
            }
            ',' => {
                tokens.push(NumToken::Comma);
                index += 1;
            }
            '%' => {
                tokens.push(NumToken::Percent);
                index += 1;
            }
            'E' | 'e' => {
                let next = chars.get(index + 1).copied();
                if matches!(next, Some('+' | '-')) {
                    tokens.push(NumToken::Exp(ch, next == Some('+')));
                    index += 2;
                } else {
                    tokens.push(NumToken::Char(ch));
                    index += 1;
                }
            }
            '*' | '_' => {
                return Err(unsupported_format(
                    pattern,
                    "fill/space alignment directives ('*', '_') are not supported in plain Format output",
                ));
            }
            '@' | '&' => {
                return Err(unsupported_format(
                    pattern,
                    "string placeholder in numeric format",
                ));
            }
            '<' | '>' | '!' => {
                return Err(unsupported_format(
                    pattern,
                    "string alignment/case directive in numeric format",
                ));
            }
            other => {
                tokens.push(NumToken::Char(other));
                index += 1;
            }
        }
    }
    Ok(tokens)
}

fn parse_numeric_section(
    pattern: &str,
    raw_section: &str,
) -> Result<ParsedNumericSection, RuntimeError> {
    let (condition, section) = expand_format_brackets(raw_section)?;
    if section.is_empty() {
        return Ok(ParsedNumericSection {
            condition,
            prefix: String::new(),
            suffix: String::new(),
            int_spec: Vec::new(),
            frac_spec: Vec::new(),
            has_decimal: false,
            grouping: false,
            scale_commas: 0,
            percents: 0,
            scientific: None,
            literal_only: None,
            empty: true,
        });
    }
    let tokens = tokenize_format_section(pattern, &section)?;
    let percents = tokens
        .iter()
        .filter(|token| matches!(token, NumToken::Percent))
        .count();
    let first_field = tokens
        .iter()
        .position(|token| matches!(token, NumToken::Digit(_) | NumToken::Dot));
    let Some(start) = first_field else {
        let mut literal = String::new();
        for token in &tokens {
            if let NumToken::Char(ch) = token {
                literal.push(*ch);
            } else if let NumToken::Percent = token {
                literal.push('%');
            } else if let NumToken::Comma = token {
                literal.push(',');
            } else if let NumToken::Dot = token {
                literal.push('.');
            } else if let NumToken::Digit(ch) = token {
                literal.push(*ch);
            }
        }
        return Ok(ParsedNumericSection {
            condition,
            prefix: String::new(),
            suffix: String::new(),
            int_spec: Vec::new(),
            frac_spec: Vec::new(),
            has_decimal: false,
            grouping: false,
            scale_commas: 0,
            percents: 0,
            scientific: None,
            literal_only: Some(literal),
            empty: false,
        });
    };
    let mut prefix = String::new();
    for token in &tokens[..start] {
        match token {
            NumToken::Char(ch) | NumToken::Digit(ch) => prefix.push(*ch),
            NumToken::Percent => prefix.push('%'),
            NumToken::Comma => prefix.push(','),
            NumToken::Dot => prefix.push('.'),
            NumToken::Exp(ch, plus) => {
                prefix.push(*ch);
                prefix.push(if *plus { '+' } else { '-' });
            }
        }
    }
    let mut field: Vec<NumToken> = Vec::new();
    let mut suffix = String::new();
    let mut index = start;
    let mut in_suffix = false;
    while index < tokens.len() {
        let token = &tokens[index];
        if !in_suffix {
            match token {
                NumToken::Digit(_) | NumToken::Dot | NumToken::Comma | NumToken::Exp(_, _) => {
                    field.push(token.clone());
                }
                NumToken::Percent => {
                    in_suffix = true;
                    suffix.push('%');
                }
                NumToken::Char(ch) => {
                    in_suffix = true;
                    suffix.push(*ch);
                }
            }
        } else {
            match token {
                NumToken::Char(ch) | NumToken::Digit(ch) => suffix.push(*ch),
                NumToken::Percent => suffix.push('%'),
                NumToken::Comma => suffix.push(','),
                NumToken::Dot => suffix.push('.'),
                NumToken::Exp(ch, plus) => {
                    suffix.push(*ch);
                    suffix.push(if *plus { '+' } else { '-' });
                }
            }
        }
        index += 1;
    }
    // Locate scientific marker.
    let mut exp_index = None;
    for (idx, token) in field.iter().enumerate() {
        if matches!(token, NumToken::Exp(_, _)) {
            if exp_index.is_some() {
                return Err(unsupported_format(
                    pattern,
                    "multiple scientific markers in one section",
                ));
            }
            exp_index = Some(idx);
        }
    }
    let (mantissa_tokens, scientific) = match exp_index {
        Some(idx) => {
            let NumToken::Exp(letter, plus) = field[idx] else {
                unreachable!("checked Exp token");
            };
            let exponent_tokens = &field[idx + 1..];
            let mut exp_digits = 0usize;
            for token in exponent_tokens {
                match token {
                    NumToken::Digit(_) => exp_digits += 1,
                    _ => {
                        return Err(unsupported_format(
                            pattern,
                            "exponent must contain only digit placeholders",
                        ));
                    }
                }
            }
            if exp_digits == 0 {
                return Err(unsupported_format(
                    pattern,
                    "scientific format requires exponent placeholders",
                ));
            }
            (&field[..idx], Some((letter, plus, exp_digits.max(1))))
        }
        None => (&field[..], None),
    };
    let dot_count = mantissa_tokens
        .iter()
        .filter(|token| matches!(token, NumToken::Dot))
        .count();
    if dot_count > 1 {
        return Err(unsupported_format(
            pattern,
            "multiple decimal placeholders in one section",
        ));
    }
    let mut int_tokens: Vec<NumToken> = Vec::new();
    let mut frac_tokens: Vec<NumToken> = Vec::new();
    let mut seen_dot = false;
    let mut has_decimal = false;
    for token in mantissa_tokens {
        match token {
            NumToken::Dot => {
                seen_dot = true;
                has_decimal = true;
            }
            other => {
                if seen_dot {
                    frac_tokens.push(other.clone());
                } else {
                    int_tokens.push(other.clone());
                }
            }
        }
    }
    if frac_tokens
        .iter()
        .any(|token| !matches!(token, NumToken::Digit(_)))
    {
        return Err(unsupported_format(
            pattern,
            "fractional part may only contain digit placeholders",
        ));
    }
    let int_spec: Vec<char> = int_tokens
        .iter()
        .filter_map(|token| match token {
            NumToken::Digit(ch) => Some(*ch),
            _ => None,
        })
        .collect();
    let frac_spec: Vec<char> = frac_tokens
        .iter()
        .filter_map(|token| match token {
            NumToken::Digit(ch) => Some(*ch),
            _ => None,
        })
        .collect();
    if int_spec.is_empty() && frac_spec.is_empty() {
        return Err(unsupported_format(
            pattern,
            "no numeric placeholders in format section",
        ));
    }
    // Analyze commas in integer part: trailing commas scale, earlier commas group.
    let last_digit_index = int_tokens
        .iter()
        .rposition(|token| matches!(token, NumToken::Digit(_)));
    let mut scale_commas = 0usize;
    let mut grouping = false;
    if let Some(last_digit) = last_digit_index {
        for (idx, token) in int_tokens.iter().enumerate() {
            if matches!(token, NumToken::Comma) {
                if idx > last_digit {
                    scale_commas += 1;
                } else if idx > 0
                    && int_tokens[..idx]
                        .iter()
                        .any(|t| matches!(t, NumToken::Digit(_)))
                {
                    grouping = true;
                }
            }
        }
    }
    Ok(ParsedNumericSection {
        condition,
        prefix,
        suffix,
        int_spec,
        frac_spec,
        has_decimal,
        grouping,
        scale_commas,
        percents,
        scientific,
        literal_only: None,
        empty: false,
    })
}

pub(super) fn format_named_numeric(
    host: &dyn crate::host::HostServices,
    number: f64,
    lower: &str,
) -> Result<String, RuntimeError> {
    if !number.is_finite() {
        return Err(vba(error_number::OVERFLOW, "Format value is not finite"));
    }
    let grouped = |value: f64, digits: usize| format_grouped_localized(host, value, digits);
    match lower {
        "general number" | "general" => Ok(format_general_number(host, number)),
        "fixed" => Ok(format_fixed_localized(host, number, 2)),
        "standard" => Ok(grouped(number, 2)),
        "percent" => Ok(format!("{}%", grouped(number * 100.0, 2))),
        "currency" => {
            let symbol = host.currency_symbol();
            let body = grouped(number.abs(), 2);
            Ok(if number < 0.0 {
                format!("({symbol}{body})")
            } else {
                format!("{symbol}{body}")
            })
        }
        "scientific" => format_scientific_named(host, number),
        "yes/no" => Ok(if number != 0.0 {
            "Yes".to_string()
        } else {
            "No".to_string()
        }),
        "true/false" => Ok(if number != 0.0 {
            "True".to_string()
        } else {
            "False".to_string()
        }),
        "on/off" => Ok(if number != 0.0 {
            "On".to_string()
        } else {
            "Off".to_string()
        }),
        _ => Err(unsupported_format(lower, "unknown named numeric format")),
    }
}

fn format_scientific_named(
    host: &dyn crate::host::HostServices,
    number: f64,
) -> Result<String, RuntimeError> {
    let (mantissa, exponent) = split_scientific(number.abs());
    let body = format_fixed_localized(host, mantissa, 2);
    let sign = if number < 0.0 { "-" } else { "" };
    let exp_sign = if exponent >= 0 { "+" } else { "-" };
    Ok(format!(
        "{sign}{body}E{exp_sign}{:02}",
        exponent.unsigned_abs()
    ))
}

fn split_scientific(value: f64) -> (f64, i32) {
    if value == 0.0 || !value.is_finite() {
        return (value, 0);
    }
    let mut exponent = value.log10().floor() as i32;
    let mut mantissa = value / 10f64.powi(exponent);
    if mantissa >= 10.0 {
        mantissa /= 10.0;
        exponent += 1;
    }
    (mantissa, exponent)
}

fn format_general_number(host: &dyn crate::host::HostServices, value: f64) -> String {
    if value == 0.0 {
        return "0".to_string();
    }
    let mut text = format!("{value}");
    if host.decimal_separator() != '.' {
        text = text.replace('.', &host.decimal_separator().to_string());
    }
    text
}

fn format_fixed_localized(
    host: &dyn crate::host::HostServices,
    value: f64,
    digits: usize,
) -> String {
    let fixed = format!("{value:.digits$}");
    let (int_part, frac_part) = match fixed.split_once('.') {
        Some((a, b)) => (a.to_string(), b.to_string()),
        None => (fixed, String::new()),
    };
    let (sign, int_digits) = match int_part.strip_prefix('-') {
        Some(rest) => ("-", rest.to_string()),
        None => ("", int_part),
    };
    let mut out = format!("{sign}{int_digits}");
    if !frac_part.is_empty() {
        out.push(host.decimal_separator());
        out.push_str(&frac_part);
    }
    out
}

fn format_grouped_localized(
    host: &dyn crate::host::HostServices,
    value: f64,
    digits: usize,
) -> String {
    let negative = value < 0.0;
    let fixed = format!("{:.prec$}", value.abs(), prec = digits);
    let (int_part, frac_part) = match fixed.split_once('.') {
        Some((a, b)) => (
            group_digits_with(a, host.thousands_separator()),
            Some(b.to_string()),
        ),
        None => (group_digits_with(&fixed, host.thousands_separator()), None),
    };
    let mut body = int_part;
    if let Some(frac) = frac_part {
        body.push(host.decimal_separator());
        body.push_str(&frac);
    }
    if negative { format!("-{body}") } else { body }
}

pub(super) fn group_digits_with(digits: &str, separator: char) -> String {
    let negative = digits.starts_with('-');
    let digits = digits.strip_prefix('-').unwrap_or(digits);
    let mut out = String::new();
    let len = digits.len();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (len - index).is_multiple_of(3) {
            out.push(separator);
        }
        out.push(ch);
    }
    if negative { format!("-{out}") } else { out }
}

pub(super) fn format_numeric_pattern(
    host: &dyn crate::host::HostServices,
    number: f64,
    pattern: &str,
) -> Result<String, RuntimeError> {
    if !number.is_finite() {
        return Err(vba(error_number::OVERFLOW, "Format value is not finite"));
    }
    let raw_sections = split_format_sections(pattern);
    if raw_sections.len() > 4 {
        return Err(unsupported_format(
            pattern,
            "Format patterns support at most four sections",
        ));
    }
    let mut sections = Vec::with_capacity(raw_sections.len());
    for raw in &raw_sections {
        sections.push(parse_numeric_section(pattern, raw)?);
    }
    let has_conditions = sections.iter().any(|section| section.condition.is_some());
    let chosen_index = if has_conditions {
        let mut selected = None;
        for (idx, section) in sections.iter().enumerate() {
            if let Some(condition) = section.condition
                && condition.matches(number)
            {
                selected = Some(idx);
                break;
            }
        }
        if selected.is_none() {
            // An unconditional section is a fallback for unmatched values.
            selected = sections
                .iter()
                .position(|section| section.condition.is_none());
        }
        selected
    } else if number < 0.0 && sections.len() >= 2 {
        Some(1)
    } else if number == 0.0 && sections.len() >= 3 {
        Some(2)
    } else {
        Some(0)
    };
    let mut selected_index = chosen_index.ok_or_else(|| {
        unsupported_format(pattern, "no conditional format section matches the value")
    })?;
    let mut suppress_sign = selected_index > 0 || has_conditions;
    if sections[selected_index].empty {
        // Missing section: fall back to the first section, preserving sign.
        selected_index = 0;
        suppress_sign = false;
    }
    let section = &sections[selected_index];
    if let Some(literal) = &section.literal_only {
        return Ok(literal.clone());
    }
    let mut work = number.abs();
    for _ in 0..section.scale_commas {
        work /= 1000.0;
    }
    for _ in 0..section.percents {
        work *= 100.0;
    }
    let frac_places = section.frac_spec.len().min(15);
    let mut exponent = 0i32;
    let mut body: String;
    if let Some((letter, plus_sign, exponent_digits)) = section.scientific {
        let (mantissa, mut exp) = split_scientific(work);
        let mut mantissa = mantissa;
        let mut rounded = round_fixed(mantissa, frac_places);
        if rounded >= 10.0 {
            rounded /= 10.0;
            exp += 1;
        }
        mantissa = rounded;
        exponent = exp;
        let mantissa_body = build_numeric_body(
            host,
            mantissa,
            &section.int_spec,
            &section.frac_spec,
            section.has_decimal,
            section.grouping,
        );
        let negative_exp = exponent < 0;
        let exp_abs = exponent.unsigned_abs();
        let mut exp_text = format!("{exp_abs:0exponent_digits$}");
        let exp_sign = if negative_exp {
            "-"
        } else if plus_sign {
            "+"
        } else {
            ""
        };
        body = format!("{mantissa_body}{letter}{exp_sign}{exp_text}");
        let _ = &mut exp_text;
        let _ = &mut rounded;
    } else {
        body = build_numeric_body(
            host,
            work,
            &section.int_spec,
            &section.frac_spec,
            section.has_decimal,
            section.grouping,
        );
    }
    let rounded_value = if let Some((_, _, _)) = section.scientific {
        exponent as f64
    } else {
        work
    };
    let min_int_digits = section.int_spec.iter().filter(|c| **c == '0').count();
    if rounded_value == 0.0
        && min_int_digits == 0
        && !section.int_spec.contains(&'0')
        && !section.has_decimal
        && !section.scientific.is_some()
    {
        body.clear();
    }
    let sign = if !suppress_sign && number < 0.0 && body != "0" && !body.is_empty() {
        "-".to_string()
    } else {
        String::new()
    };
    Ok(format!(
        "{}{sign}{}{}",
        section.prefix, body, section.suffix
    ))
}

fn round_fixed(value: f64, digits: usize) -> f64 {
    if digits == 0 {
        value.round_ties_even()
    } else {
        let factor = 10f64.powi(i32::try_from(digits).unwrap_or(0));
        (value * factor).round_ties_even() / factor
    }
}

fn build_numeric_body(
    host: &dyn crate::host::HostServices,
    value: f64,
    int_spec: &[char],
    frac_spec: &[char],
    has_decimal: bool,
    grouping: bool,
) -> String {
    let max_frac = frac_spec.len().min(15);
    let factor = 10f64.powi(i32::try_from(max_frac).unwrap_or(0));
    let rounded = if max_frac == 0 {
        value.round_ties_even()
    } else {
        (value * factor).round_ties_even() / factor
    };
    let formatted = format!("{rounded:.max_frac$}");
    let (int_digits_raw, frac_digits_raw) = match formatted.split_once('.') {
        Some((a, b)) => (a.to_string(), b.to_string()),
        None => (formatted, String::new()),
    };
    // Integer placeholders.
    let mut int_digits = int_digits_raw;
    if int_digits == "0" && !int_spec.contains(&'0') && (rounded != 0.0 || !frac_spec.is_empty()) {
        int_digits.clear();
    }
    let mut int_out_rev: Vec<char> = Vec::new();
    let mut digit_iter = int_digits.chars().rev();
    let spec_iter = int_spec.iter().rev();
    for spec in spec_iter {
        if let Some(digit) = digit_iter.next() {
            int_out_rev.push(digit);
        } else {
            match spec {
                '0' => int_out_rev.push('0'),
                '?' => int_out_rev.push(' '),
                _ => {}
            }
        }
    }
    for digit in digit_iter {
        int_out_rev.push(digit);
    }
    let mut int_out: String = int_out_rev.into_iter().rev().collect();
    if int_spec.is_empty() && rounded < 1.0 {
        int_out.clear();
    }
    if grouping && !int_out.is_empty() {
        let leading_spaces = int_out.chars().take_while(|c| *c == ' ').count();
        let rest: String = int_out.chars().skip(leading_spaces).collect();
        let grouped = group_digits_with(&rest, host.thousands_separator());
        int_out = format!("{}{grouped}", " ".repeat(leading_spaces));
    }
    // Fraction placeholders. Trailing zeros beyond the last significant digit
    // follow placeholder type: '0' prints zero, '?' prints a space, '#' drops.
    let frac_chars: Vec<char> = frac_digits_raw.chars().collect();
    let last_nonzero = frac_chars.iter().rposition(|ch| *ch != '0');
    let mut frac_out = String::new();
    for (index, spec) in frac_spec.iter().enumerate() {
        match frac_chars.get(index) {
            Some(digit) => {
                let significant = last_nonzero.is_some_and(|last| index <= last);
                if significant || *spec == '0' {
                    frac_out.push(*digit);
                } else if *spec == '?' {
                    frac_out.push(' ');
                } else if *spec == '#' {
                    // dropped
                } else {
                    frac_out.push(*digit);
                }
            }
            None => match spec {
                '0' => frac_out.push('0'),
                '?' => frac_out.push(' '),
                _ => {}
            },
        }
    }
    let show_decimal = has_decimal && (!frac_out.is_empty() || frac_spec.iter().any(|c| *c != '#'));
    let mut result = int_out;
    if show_decimal {
        result.push(host.decimal_separator());
        result.push_str(&frac_out);
    }
    if result.is_empty()
        && rounded == 0.0
        && int_spec.iter().all(|c| *c == '#')
        && frac_spec.is_empty()
    {
        result.clear();
    }
    result
}
