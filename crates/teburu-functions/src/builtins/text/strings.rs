use super::{
    CallArg, ExcelError, FunctionContext, FunctionResult, PatternToken, Value, arg_bool_or,
    arg_number, arg_number_or, arg_raw, arg_text, arg_value, coerce_to_number, coerce_to_text,
    is_missing_slot, lift_unary, number_value, parse_number_text, trunc_i64, value_to_array,
};

pub(super) fn fn_len(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_text(other, &locale) {
            Ok(text) => number_value(text.chars().count() as f64),
            Err(error) => Value::Error(error),
        },
    })
}

fn left_or_right(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    from_left: bool,
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let count = arg_number_or(ctx, args, 1, 1.0)?;
    if !count.is_finite() || count < 0.0 {
        return Err(ExcelError::Value.into());
    }
    let count = if count >= usize::MAX as f64 {
        usize::MAX
    } else {
        count.trunc() as usize
    };
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_text(other, &locale) {
            Ok(text) => {
                let chars: Vec<char> = text.chars().collect();
                let result: String = if from_left {
                    chars.into_iter().take(count).collect()
                } else {
                    let start = chars.len().saturating_sub(count);
                    chars.into_iter().skip(start).collect()
                };
                Value::Text(result)
            }
            Err(error) => Value::Error(error),
        },
    })
}

pub(super) fn fn_left(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    left_or_right(ctx, args, true)
}

pub(super) fn fn_right(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    left_or_right(ctx, args, false)
}

pub(super) fn fn_mid(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let text = arg_text(ctx, args, 0)?;
    let start = arg_number_or(ctx, args, 1, 1.0)?;
    let count = arg_number_or(ctx, args, 2, 0.0)?;
    if !start.is_finite() || !count.is_finite() || start < 1.0 || count < 0.0 {
        return Err(ExcelError::Value.into());
    }
    let start_index = if start >= usize::MAX as f64 {
        usize::MAX
    } else {
        (start.trunc() as usize).saturating_sub(1)
    };
    let count = if count >= usize::MAX as f64 {
        usize::MAX
    } else {
        count.trunc() as usize
    };
    let result: String = text.chars().skip(start_index).take(count).collect();
    Ok(Value::Text(result))
}

fn find_scalar(
    find_text: &str,
    within_text: &str,
    start_num: f64,
    case_insensitive: bool,
) -> Result<Value, ExcelError> {
    if !start_num.is_finite() || start_num < 1.0 {
        return Err(ExcelError::Value);
    }
    let within_chars: Vec<char> = within_text.chars().collect();
    let start_index = if start_num >= usize::MAX as f64 {
        usize::MAX
    } else {
        (start_num.trunc() as usize).saturating_sub(1)
    };
    if start_index > within_chars.len() {
        return Err(ExcelError::Value);
    }
    if find_text.is_empty() {
        return Ok(Value::Number((start_index + 1) as f64));
    }
    if case_insensitive {
        let text: Vec<char> = within_chars
            .iter()
            .flat_map(|ch| ch.to_lowercase())
            .collect();
        let search_start = within_chars[..start_index.min(within_chars.len())]
            .iter()
            .flat_map(|ch| ch.to_lowercase())
            .count();
        for position in search_start..=text.len() {
            if wildcard_prefix_matches(find_text, &text[position..]) {
                return Ok(Value::Number((position + 1) as f64));
            }
        }
        return Err(ExcelError::Value);
    }
    let suffix: String = within_chars.iter().skip(start_index).collect();
    if let Some(byte_offset) = suffix.find(find_text) {
        let char_offset = suffix[..byte_offset].chars().count();
        Ok(Value::Number((start_index + char_offset + 1) as f64))
    } else {
        Err(ExcelError::Value)
    }
}

pub(super) fn fn_find(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let find_text = arg_text(ctx, args, 0)?;
    let within_text = arg_text(ctx, args, 1)?;
    let start_num = arg_number_or(ctx, args, 2, 1.0)?;
    Ok(find_scalar(&find_text, &within_text, start_num, false)?)
}

pub(super) fn fn_search(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let find_text = arg_text(ctx, args, 0)?;
    let within_text = arg_text(ctx, args, 1)?;
    let start_num = arg_number_or(ctx, args, 2, 1.0)?;
    Ok(find_scalar(&find_text, &within_text, start_num, true)?)
}

fn pattern_tokens(pattern: &str) -> Vec<PatternToken> {
    let chars: Vec<char> = pattern.to_lowercase().chars().collect();
    let mut tokens = Vec::with_capacity(chars.len());
    let mut index = 0usize;
    while index < chars.len() {
        match chars[index] {
            '~' => {
                if let Some(next) = chars.get(index + 1) {
                    tokens.push(PatternToken::Literal(*next));
                    index += 2;
                } else {
                    tokens.push(PatternToken::Literal('~'));
                    index += 1;
                }
            }
            '*' => {
                tokens.push(PatternToken::AnySequence);
                index += 1;
            }
            '?' => {
                tokens.push(PatternToken::AnyChar);
                index += 1;
            }
            ch => {
                tokens.push(PatternToken::Literal(ch));
                index += 1;
            }
        }
    }
    tokens
}

pub(super) fn wildcard_prefix_matches(pattern: &str, text: &[char]) -> bool {
    let tokens = pattern_tokens(pattern);
    let mut states = vec![false; text.len() + 1];
    states[0] = true;
    for token in tokens {
        let mut next = vec![false; text.len() + 1];
        match token {
            PatternToken::AnySequence => {
                let mut seen = false;
                for (index, state) in states.iter().enumerate() {
                    if *state {
                        seen = true;
                    }
                    if seen {
                        next[index] = true;
                    }
                }
            }
            PatternToken::AnyChar => {
                for index in 0..text.len() {
                    if states[index] {
                        next[index + 1] = true;
                    }
                }
            }
            PatternToken::Literal(literal) => {
                for index in 0..text.len() {
                    if states[index] && text[index] == literal {
                        next[index + 1] = true;
                    }
                }
            }
        }
        states = next;
    }
    states.into_iter().any(|state| state)
}

pub(super) fn fn_substitute(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let text = arg_text(ctx, args, 0)?;
    let old_text = arg_text(ctx, args, 1)?;
    let new_text = arg_text(ctx, args, 2)?;
    if old_text.is_empty() {
        return Ok(Value::Text(text));
    }
    let instance = if is_missing_slot(args, 3) {
        None
    } else {
        let value = arg_number_or(ctx, args, 3, 1.0)?;
        if !value.is_finite() || value < 1.0 {
            return Err(ExcelError::Value.into());
        }
        Some(if value >= usize::MAX as f64 {
            usize::MAX
        } else {
            value.trunc() as usize
        })
    };
    let text_chars: Vec<char> = text.chars().collect();
    let old_chars: Vec<char> = old_text.chars().collect();
    let mut result = String::new();
    let mut index = 0usize;
    let mut occurrence = 0usize;
    while index < text_chars.len() {
        let matches = index + old_chars.len() <= text_chars.len()
            && text_chars[index..index + old_chars.len()] == old_chars[..];
        if matches {
            occurrence += 1;
            let should_replace = match instance {
                None => true,
                Some(target) => occurrence == target,
            };
            if should_replace {
                result.push_str(&new_text);
            } else {
                for ch in &old_chars {
                    result.push(*ch);
                }
            }
            index += old_chars.len();
        } else {
            result.push(text_chars[index]);
            index += 1;
        }
    }
    Ok(Value::Text(result))
}

pub(super) fn fn_replace(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let old_text = arg_text(ctx, args, 0)?;
    let start = arg_number_or(ctx, args, 1, 1.0)?;
    let num_chars = arg_number_or(ctx, args, 2, 0.0)?;
    let new_text = arg_text(ctx, args, 3)?;
    if !start.is_finite() || !num_chars.is_finite() || start < 1.0 || num_chars < 0.0 {
        return Err(ExcelError::Value.into());
    }
    let chars: Vec<char> = old_text.chars().collect();
    let start_index = if start >= usize::MAX as f64 {
        usize::MAX
    } else {
        (start.trunc() as usize).saturating_sub(1)
    };
    let remove_count = if num_chars >= usize::MAX as f64 {
        usize::MAX
    } else {
        num_chars.trunc() as usize
    };
    let prefix_end = start_index.min(chars.len());
    let suffix_start = start_index.saturating_add(remove_count).min(chars.len());
    let mut result = String::new();
    for ch in &chars[..prefix_end] {
        result.push(*ch);
    }
    result.push_str(&new_text);
    for ch in &chars[suffix_start..] {
        result.push(*ch);
    }
    Ok(Value::Text(result))
}

pub(super) fn fn_trim(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_text(other, &locale) {
            Ok(text) => {
                let parts: Vec<&str> = text.split(' ').filter(|part| !part.is_empty()).collect();
                Value::Text(parts.join(" "))
            }
            Err(error) => Value::Error(error),
        },
    })
}

pub(super) fn fn_lower(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_text(other, &locale) {
            Ok(text) => Value::Text(locale.lower(&text)),
            Err(error) => Value::Error(error),
        },
    })
}

pub(super) fn fn_upper(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_text(other, &locale) {
            Ok(text) => Value::Text(locale.upper(&text)),
            Err(error) => Value::Error(error),
        },
    })
}

pub(super) fn fn_proper(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_text(other, &locale) {
            Ok(text) => Value::Text(locale.proper(&text)),
            Err(error) => Value::Error(error),
        },
    })
}

fn flatten_values(
    ctx: &mut dyn FunctionContext,
    value: Value,
    out: &mut Vec<Value>,
) -> FunctionResult<()> {
    match value {
        Value::Array(array) => {
            for item in array.into_values() {
                flatten_values(ctx, item, out)?;
            }
        }
        Value::Reference(reference) => {
            let array = value_to_array(ctx, &Value::Reference(reference))?;
            for item in array.into_values() {
                flatten_values(ctx, item, out)?;
            }
        }
        Value::Missing => {}
        other => out.push(other),
    }
    Ok(())
}

pub(super) fn fn_concat(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let locale = ctx.locale().clone();
    let mut result = String::new();
    for index in 0..args.len() {
        let raw = arg_raw(ctx, args, index)?;
        if let Value::Error(error) = raw {
            return Err(error.into());
        }
        let mut flattened = Vec::new();
        flatten_values(ctx, raw, &mut flattened)?;
        for value in flattened {
            ctx.consume_fuel(1)?;
            let text = coerce_to_text(&value, &locale)?;
            result.push_str(&text);
        }
    }
    Ok(Value::Text(result))
}

pub(super) fn fn_textjoin(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let delimiter = arg_text(ctx, args, 0)?;
    let ignore_empty = arg_bool_or(ctx, args, 1, false)?;
    let locale = ctx.locale().clone();
    let mut pieces: Vec<String> = Vec::new();
    for index in 2..args.len() {
        let raw = arg_raw(ctx, args, index)?;
        if let Value::Error(error) = raw {
            return Err(error.into());
        }
        let mut flattened = Vec::new();
        flatten_values(ctx, raw, &mut flattened)?;
        for value in flattened {
            ctx.consume_fuel(1)?;
            if ignore_empty
                && (matches!(value, Value::Empty)
                    || matches!(&value, Value::Text(text) if text.is_empty()))
            {
                continue;
            }
            pieces.push(coerce_to_text(&value, &locale)?);
        }
    }
    Ok(Value::Text(pieces.join(&delimiter)))
}

pub(super) fn fn_value(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Number(number) => Value::Number(*number),
        Value::Text(text) => match parse_number_text(text, &locale) {
            Ok(number) => number_value(number),
            Err(error) => Value::Error(error),
        },
        Value::Empty | Value::Missing => Value::Number(0.0),
        Value::Bool(_) | Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => {
            Value::Error(ExcelError::Value)
        }
        Value::Error(error) => Value::Error(*error),
    })
}

pub(super) fn fn_exact(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let left_value = arg_value(ctx, args, 0)?;
    let right_value = arg_value(ctx, args, 1)?;
    let locale = ctx.locale().clone();
    if let Value::Error(error) = left_value {
        return Err(error.into());
    }
    if let Value::Error(error) = right_value {
        return Err(error.into());
    }
    let left = coerce_to_text(&left_value, &locale)?;
    let right = coerce_to_text(&right_value, &locale)?;
    Ok(Value::Bool(left == right))
}

/// Windows-1252 mappings for bytes `0x80..=0x9F`.
const CP1252_HIGH: [char; 32] = [
    '\u{20AC}', '\u{0081}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{008D}', '\u{017D}', '\u{008F}',
    '\u{0090}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{009D}', '\u{017E}', '\u{0178}',
];

pub(super) fn cp1252_char(code: u8) -> char {
    match code {
        0x80..=0x9F => CP1252_HIGH[usize::from(code - 0x80)],
        _ => char::from(code),
    }
}

pub(super) fn cp1252_code(ch: char) -> Option<u8> {
    let value = u32::from(ch);
    if let Ok(byte) = u8::try_from(value)
        && !(0x80..=0x9F).contains(&byte)
    {
        return Some(byte);
    }
    CP1252_HIGH
        .iter()
        .position(|candidate| *candidate == ch)
        .and_then(|index| u8::try_from(index + 0x80).ok())
}

pub(super) fn fn_char(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => match trunc_i64(number) {
                Some(code) if (1..=255).contains(&code) => {
                    let code = u8::try_from(code).unwrap_or(0);
                    Value::Text(cp1252_char(code).to_string())
                }
                _ => Value::Error(ExcelError::Value),
            },
            Err(error) => Value::Error(error),
        },
    })
}

pub(super) fn fn_code(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_text(other, &locale) {
            Ok(text) => match text.chars().next() {
                Some(ch) => Value::Number(f64::from(cp1252_code(ch).unwrap_or(63))),
                None => Value::Error(ExcelError::Value),
            },
            Err(error) => Value::Error(error),
        },
    })
}

pub(super) fn fn_clean(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_text(other, &locale) {
            Ok(text) => Value::Text(
                text.chars()
                    .filter(|ch| u32::from(*ch) >= 32)
                    .collect::<String>(),
            ),
            Err(error) => Value::Error(error),
        },
    })
}

pub(super) fn fn_rept(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let count = arg_number(ctx, args, 1)?;
    if let Value::Error(error) = value {
        return Err(error.into());
    }
    if !count.is_finite() || count < 0.0 {
        return Err(ExcelError::Value.into());
    }
    let locale = ctx.locale().clone();
    let text = coerce_to_text(&value, &locale)?;
    let count = if count >= 32_768.0 {
        return Err(ExcelError::Value.into());
    } else {
        count.trunc() as usize
    };
    let length = text.chars().count().saturating_mul(count);
    if length > 32_767 {
        return Err(ExcelError::Value.into());
    }
    let mut result = String::with_capacity(text.len().saturating_mul(count.min(1024)));
    for _ in 0..count {
        ctx.consume_fuel(1)?;
        result.push_str(&text);
    }
    Ok(Value::Text(result))
}

pub(super) fn fn_t(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary(ctx, value, |value| match value {
        Value::Text(text) => Value::Text(text.clone()),
        Value::Error(error) => Value::Error(*error),
        _ => Value::Text(String::new()),
    })
}

pub(super) fn fn_unichar(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => match trunc_i64(number) {
                Some(code) if (1..=0x10FFFF).contains(&code) => {
                    match u32::try_from(code).ok().and_then(char::from_u32) {
                        Some(ch) => Value::Text(ch.to_string()),
                        None => Value::Error(ExcelError::Value),
                    }
                }
                _ => Value::Error(ExcelError::Value),
            },
            Err(error) => Value::Error(error),
        },
    })
}

pub(super) fn fn_unicode(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_text(other, &locale) {
            Ok(text) => match text.chars().next() {
                Some(ch) => Value::Number(f64::from(u32::from(ch))),
                None => Value::Error(ExcelError::Value),
            },
            Err(error) => Value::Error(error),
        },
    })
}
