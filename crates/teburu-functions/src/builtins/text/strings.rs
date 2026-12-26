use super::{
    CallArg, ExcelError, FunctionContext, FunctionResult, PatternToken, Value, arg_bool_or,
    arg_number, arg_number_or, arg_raw, arg_text, arg_value, coerce_to_number, coerce_to_text,
    is_missing_slot, lift_unary_with_fuel, number_value, parse_number_text, trunc_i64,
    value_to_array,
};
use teburu_calc::operators::MAX_TEXT_CHARS;

pub(super) fn fn_len(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary_with_fuel(ctx, value, |value| match value {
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
    lift_unary_with_fuel(ctx, value, |value| match value {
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
    ctx: &mut dyn FunctionContext,
    find_text: &str,
    within_text: &str,
    start_num: f64,
    case_insensitive: bool,
) -> FunctionResult<Value> {
    if !start_num.is_finite() || start_num < 1.0 {
        return Err(ExcelError::Value.into());
    }
    let within_chars: Vec<char> = within_text.chars().collect();
    let start_index = if start_num >= usize::MAX as f64 {
        usize::MAX
    } else {
        (start_num.trunc() as usize).saturating_sub(1)
    };
    if start_index > within_chars.len() {
        return Err(ExcelError::Value.into());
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
        let tokens = pattern_tokens(find_text);
        return match wildcard_find_index(ctx, &tokens, &text, search_start)? {
            Some(position) => Ok(Value::Number((position + 1) as f64)),
            None => Err(ExcelError::Value.into()),
        };
    }
    let suffix: String = within_chars.iter().skip(start_index).collect();
    if let Some(byte_offset) = suffix.find(find_text) {
        let char_offset = suffix[..byte_offset].chars().count();
        Ok(Value::Number((start_index + char_offset + 1) as f64))
    } else {
        Err(ExcelError::Value.into())
    }
}

pub(super) fn fn_find(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let find_text = arg_text(ctx, args, 0)?;
    let within_text = arg_text(ctx, args, 1)?;
    let start_num = arg_number_or(ctx, args, 2, 1.0)?;
    find_scalar(ctx, &find_text, &within_text, start_num, false)
}

pub(super) fn fn_search(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let find_text = arg_text(ctx, args, 0)?;
    let within_text = arg_text(ctx, args, 1)?;
    let start_num = arg_number_or(ctx, args, 2, 1.0)?;
    find_scalar(ctx, &find_text, &within_text, start_num, true)
}

pub(super) fn pattern_tokens(pattern: &str) -> Vec<PatternToken> {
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
                if !matches!(tokens.last(), Some(PatternToken::AnySequence)) {
                    tokens.push(PatternToken::AnySequence);
                }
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

pub(super) fn wildcard_find_index(
    ctx: &mut dyn FunctionContext,
    tokens: &[PatternToken],
    text: &[char],
    search_start: usize,
) -> FunctionResult<Option<usize>> {
    if search_start > text.len() {
        return Ok(None);
    }
    if tokens.is_empty() {
        return Ok(Some(search_start));
    }
    let width = text.len() + 1;
    let mut states = vec![usize::MAX; width];
    let mut next = vec![usize::MAX; width];
    for (index, slot) in states.iter_mut().enumerate().skip(search_start) {
        *slot = index;
    }
    for token in tokens {
        ctx.consume_fuel(width as u64)?;
        let mut any_reachable = false;
        match *token {
            PatternToken::AnySequence => {
                let mut best = usize::MAX;
                for index in 0..width {
                    best = best.min(states[index]);
                    next[index] = best;
                    if best != usize::MAX {
                        any_reachable = true;
                    }
                }
            }
            PatternToken::AnyChar => {
                for index in 0..text.len() {
                    let start = states[index];
                    if start != usize::MAX {
                        next[index + 1] = start;
                        any_reachable = true;
                    }
                }
            }
            PatternToken::Literal(literal) => {
                for index in 0..text.len() {
                    let start = states[index];
                    if start != usize::MAX && text[index] == literal {
                        next[index + 1] = start;
                        any_reachable = true;
                    }
                }
            }
        }
        if !any_reachable {
            return Ok(None);
        }
        std::mem::swap(&mut states, &mut next);
        next.fill(usize::MAX);
    }
    Ok(states.into_iter().min().filter(|&pos| pos != usize::MAX))
}

#[cfg(test)]
pub(super) fn wildcard_prefix_matches(pattern: &str, text: &[char]) -> bool {
    let tokens = pattern_tokens(pattern);
    let (mut ti, mut si) = (0usize, 0usize);
    let mut star_ti: Option<usize> = None;
    let mut star_si = 0usize;
    while ti < tokens.len() {
        match tokens[ti] {
            PatternToken::AnySequence => {
                star_ti = Some(ti);
                star_si = si;
                ti += 1;
            }
            PatternToken::AnyChar if si < text.len() => {
                ti += 1;
                si += 1;
            }
            PatternToken::Literal(expected) if si < text.len() && text[si] == expected => {
                ti += 1;
                si += 1;
            }
            _ => {
                let Some(st) = star_ti else {
                    return false;
                };
                if star_si >= text.len() {
                    return false;
                }
                star_si += 1;
                si = star_si;
                ti = st + 1;
            }
        }
    }
    true
}

fn push_checked_text(
    ctx: &mut dyn FunctionContext,
    result: &mut String,
    out_chars: &mut usize,
    out_bytes: &mut usize,
    piece: &str,
    piece_chars: usize,
) -> FunctionResult<()> {
    let next_chars = out_chars
        .checked_add(piece_chars)
        .filter(|&len| len <= MAX_TEXT_CHARS)
        .ok_or(ExcelError::Value)?;
    let next_bytes = out_bytes
        .checked_add(piece.len())
        .ok_or(ExcelError::Value)?;
    ctx.consume_fuel(u64::try_from(piece.len()).unwrap_or(u64::MAX))?;
    result.push_str(piece);
    *out_chars = next_chars;
    *out_bytes = next_bytes;
    Ok(())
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
    let scan_bytes = text.len().saturating_add(old_text.len());
    ctx.consume_fuel(u64::try_from(scan_bytes).unwrap_or(u64::MAX))?;
    let old_chars = old_text.chars().count();
    let new_chars = new_text.chars().count();
    let mut result = String::new();
    let mut out_chars = 0usize;
    let mut out_bytes = 0usize;
    let mut cursor = 0usize;
    let mut occurrence = 0usize;
    while let Some(rel_pos) = text[cursor..].find(&old_text) {
        let match_pos = cursor + rel_pos;
        if match_pos > cursor {
            let prefix = &text[cursor..match_pos];
            push_checked_text(
                ctx,
                &mut result,
                &mut out_chars,
                &mut out_bytes,
                prefix,
                prefix.chars().count(),
            )?;
        }
        occurrence += 1;
        let should_replace = match instance {
            None => true,
            Some(target) => occurrence == target,
        };
        if should_replace {
            push_checked_text(
                ctx,
                &mut result,
                &mut out_chars,
                &mut out_bytes,
                &new_text,
                new_chars,
            )?;
            cursor = match_pos + old_text.len();
            if instance.is_some() {
                break;
            }
        } else {
            push_checked_text(
                ctx,
                &mut result,
                &mut out_chars,
                &mut out_bytes,
                &old_text,
                old_chars,
            )?;
            cursor = match_pos + old_text.len();
        }
    }
    if cursor < text.len() {
        let tail = &text[cursor..];
        push_checked_text(
            ctx,
            &mut result,
            &mut out_chars,
            &mut out_bytes,
            tail,
            tail.chars().count(),
        )?;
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
    lift_unary_with_fuel(ctx, value, |value| match value {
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
    lift_unary_with_fuel(ctx, value, |value| match value {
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
    lift_unary_with_fuel(ctx, value, |value| match value {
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
    lift_unary_with_fuel(ctx, value, |value| match value {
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
    let mut out_chars = 0usize;
    let mut out_bytes = 0usize;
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
            push_checked_text(
                ctx,
                &mut result,
                &mut out_chars,
                &mut out_bytes,
                &text,
                text.chars().count(),
            )?;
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
    let delim_chars = delimiter.chars().count();
    let mut result = String::new();
    let mut out_chars = 0usize;
    let mut out_bytes = 0usize;
    let mut wrote_piece = false;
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
            let text = coerce_to_text(&value, &locale)?;
            if wrote_piece {
                push_checked_text(
                    ctx,
                    &mut result,
                    &mut out_chars,
                    &mut out_bytes,
                    &delimiter,
                    delim_chars,
                )?;
            }
            push_checked_text(
                ctx,
                &mut result,
                &mut out_chars,
                &mut out_bytes,
                &text,
                text.chars().count(),
            )?;
            wrote_piece = true;
        }
    }
    Ok(Value::Text(result))
}

pub(super) fn fn_value(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary_with_fuel(ctx, value, |value| match value {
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
    lift_unary_with_fuel(ctx, value, |value| match value {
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
    lift_unary_with_fuel(ctx, value, |value| match value {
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
    lift_unary_with_fuel(ctx, value, |value| match value {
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
    if length > MAX_TEXT_CHARS {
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
    lift_unary_with_fuel(ctx, value, |value| match value {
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
    lift_unary_with_fuel(ctx, value, |value| match value {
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
    lift_unary_with_fuel(ctx, value, |value| match value {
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
