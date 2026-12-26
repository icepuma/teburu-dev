use super::{
    CallArg, ExcelError, FunctionContext, FunctionResult, Locale, Value, arg_number, arg_number_or,
    arg_text, arg_value, coerce_to_text, lift_unary_with_fuel, number_value, pattern_tokens,
    wildcard_find_index,
};

fn char_byte_width(ch: char) -> usize {
    if (ch as u32) <= 0x7F { 1 } else { 2 }
}

fn text_byte_len(text: &str) -> usize {
    text.chars().map(char_byte_width).sum()
}

fn char_byte_offsets(chars: &[char]) -> Vec<usize> {
    let mut offsets = Vec::with_capacity(chars.len() + 1);
    let mut total = 0usize;
    offsets.push(0);
    for ch in chars {
        total = total.saturating_add(char_byte_width(*ch));
        offsets.push(total);
    }
    offsets
}

pub(super) fn byte_bound_text(value: &Value, locale: &Locale) -> Value {
    match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_text(other, locale) {
            Ok(text) => Value::Text(text),
            Err(error) => Value::Error(error),
        },
    }
}

pub(super) fn fn_lenb(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary_with_fuel(ctx, value, |value| match byte_bound_text(value, &locale) {
        Value::Text(text) => number_value(text_byte_len(&text) as f64),
        other => other,
    })
}

fn byte_count(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<usize> {
    let number = arg_number_or(ctx, args, index, 1.0)?;
    if !number.is_finite() || number < 0.0 {
        return Err(ExcelError::Value.into());
    }
    if number >= usize::MAX as f64 {
        Ok(usize::MAX)
    } else {
        Ok(number.trunc() as usize)
    }
}

fn left_or_right_byte(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    from_left: bool,
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let limit = byte_count(ctx, args, 1)?;
    let locale = ctx.locale().clone();
    lift_unary_with_fuel(ctx, value, |value| match byte_bound_text(value, &locale) {
        Value::Text(text) => {
            let chars: Vec<char> = text.chars().collect();
            if from_left {
                let mut bytes = 0usize;
                let mut result = String::new();
                for ch in chars {
                    let width = char_byte_width(ch);
                    if bytes.saturating_add(width) > limit {
                        break;
                    }
                    bytes += width;
                    result.push(ch);
                }
                Value::Text(result)
            } else {
                let mut bytes = 0usize;
                let mut taken: Vec<char> = Vec::new();
                for ch in chars.into_iter().rev() {
                    let width = char_byte_width(ch);
                    if bytes.saturating_add(width) > limit {
                        break;
                    }
                    bytes += width;
                    taken.push(ch);
                }
                taken.reverse();
                Value::Text(taken.into_iter().collect())
            }
        }
        other => other,
    })
}

pub(super) fn fn_leftb(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    left_or_right_byte(ctx, args, true)
}

pub(super) fn fn_rightb(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    left_or_right_byte(ctx, args, false)
}

pub(super) fn fn_midb(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let text = arg_text(ctx, args, 0)?;
    let start = arg_number(ctx, args, 1)?;
    let count = arg_number(ctx, args, 2)?;
    if !start.is_finite() || !count.is_finite() || start < 1.0 || count < 0.0 {
        return Err(ExcelError::Value.into());
    }
    let start_offset = if start >= usize::MAX as f64 {
        usize::MAX
    } else {
        (start.trunc() as usize).saturating_sub(1)
    };
    let count_bytes = if count >= usize::MAX as f64 {
        usize::MAX
    } else {
        count.trunc() as usize
    };
    let end_offset = start_offset.saturating_add(count_bytes);
    let mut byte_pos = 0usize;
    let mut result = String::new();
    for ch in text.chars() {
        let width = char_byte_width(ch);
        let char_start = byte_pos;
        let char_end = byte_pos.saturating_add(width);
        if char_start >= start_offset && char_end <= end_offset {
            result.push(ch);
        }
        byte_pos = char_end;
        if byte_pos > end_offset && char_start >= start_offset {
            break;
        }
    }
    Ok(Value::Text(result))
}

pub(super) fn fn_replaceb(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let text = arg_text(ctx, args, 0)?;
    let start = arg_number(ctx, args, 1)?;
    let count = arg_number(ctx, args, 2)?;
    let new_text = arg_text(ctx, args, 3)?;
    if !start.is_finite() || !count.is_finite() || start < 1.0 || count < 0.0 {
        return Err(ExcelError::Value.into());
    }
    let start_offset = if start >= usize::MAX as f64 {
        usize::MAX
    } else {
        (start.trunc() as usize).saturating_sub(1)
    };
    let count_bytes = if count >= usize::MAX as f64 {
        usize::MAX
    } else {
        count.trunc() as usize
    };
    let end_offset = start_offset.saturating_add(count_bytes);
    let chars: Vec<char> = text.chars().collect();
    let offsets = char_byte_offsets(&chars);
    let start_char = offsets
        .iter()
        .position(|offset| *offset >= start_offset)
        .unwrap_or(chars.len());
    let end_char = offsets
        .iter()
        .enumerate()
        .skip(start_char)
        .find(|(_, offset)| **offset >= end_offset)
        .map_or(chars.len(), |(index, _)| index);
    let mut result = String::new();
    if let Some(prefix) = chars.get(..start_char) {
        result.extend(prefix.iter());
    }
    result.push_str(&new_text);
    if let Some(suffix) = chars.get(end_char..) {
        result.extend(suffix.iter());
    }
    Ok(Value::Text(result))
}

fn byte_find(
    ctx: &mut dyn FunctionContext,
    find_text: &str,
    within_text: &str,
    start_num: f64,
    case_insensitive: bool,
    wildcard: bool,
) -> FunctionResult<Value> {
    if !start_num.is_finite() || start_num < 1.0 {
        return Err(ExcelError::Value.into());
    }
    let within_chars: Vec<char> = within_text.chars().collect();
    let offsets = char_byte_offsets(&within_chars);
    let total_bytes = offsets.last().copied().unwrap_or(0);
    let start_byte = if start_num >= usize::MAX as f64 {
        usize::MAX
    } else {
        (start_num.trunc() as usize).saturating_sub(1)
    };
    if start_byte > total_bytes {
        return Err(ExcelError::Value.into());
    }
    let start_char = offsets
        .iter()
        .position(|offset| *offset >= start_byte)
        .unwrap_or(within_chars.len());
    if find_text.is_empty() {
        return Ok(Value::Number((offsets[start_char] + 1) as f64));
    }
    let find_chars: Vec<char> = find_text.chars().collect();
    if wildcard {
        let lowered: Vec<char> = within_chars.iter().map(char::to_ascii_lowercase).collect();
        let tokens = pattern_tokens(find_text);
        return match wildcard_find_index(ctx, &tokens, &lowered, start_char)? {
            Some(position) => Ok(Value::Number((offsets[position] + 1) as f64)),
            None => Err(ExcelError::Value.into()),
        };
    }
    if case_insensitive {
        let lowered_find: Vec<char> = find_chars
            .iter()
            .map(|ch| ch.to_lowercase().next().unwrap_or(*ch))
            .collect();
        for position in start_char..=within_chars.len() {
            if position + lowered_find.len() > within_chars.len() {
                break;
            }
            let matched = within_chars[position..position + lowered_find.len()]
                .iter()
                .map(|ch| ch.to_lowercase().next().unwrap_or(*ch))
                .eq(lowered_find.iter().copied());
            if matched {
                return Ok(Value::Number((offsets[position] + 1) as f64));
            }
        }
        return Err(ExcelError::Value.into());
    }
    for position in start_char..=within_chars.len() {
        if position + find_chars.len() > within_chars.len() {
            break;
        }
        if within_chars[position..position + find_chars.len()] == find_chars[..] {
            return Ok(Value::Number((offsets[position] + 1) as f64));
        }
    }
    Err(ExcelError::Value.into())
}

pub(super) fn fn_findb(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let find_text = arg_text(ctx, args, 0)?;
    let within_text = arg_text(ctx, args, 1)?;
    let start_num = arg_number_or(ctx, args, 2, 1.0)?;
    byte_find(ctx, &find_text, &within_text, start_num, false, false)
}

pub(super) fn fn_searchb(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let find_text = arg_text(ctx, args, 0)?;
    let within_text = arg_text(ctx, args, 1)?;
    let start_num = arg_number_or(ctx, args, 2, 1.0)?;
    byte_find(ctx, &find_text, &within_text, start_num, true, true)
}
