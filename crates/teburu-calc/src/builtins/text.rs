//! Text pilot functions.
//!
//! String positions and lengths are counted in Unicode scalar values (`char`s)
//! rather than UTF-16 code units; case-insensitive comparisons use Unicode
//! lowercase mapping. These choices are documented best-effort behavior and are
//! tracked as unverified Excel parity for surrogate/Unicode edge cases.

use teburu_core::value::ExcelError;

use crate::coerce::{coerce_to_text, parse_number_text};
use crate::error::FunctionResult;
use crate::registry::{
    ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry, RegistryError,
};
use crate::value::Value;

use super::{
    arg_bool, arg_number_or, arg_raw, arg_text, arg_value, lift_unary, meta, number_value,
    register_native, value_to_array,
};

pub(crate) fn register(registry: &mut FunctionRegistry) -> Result<(), RegistryError> {
    let cat = FunctionCategory::Text;
    register_native(
        registry,
        meta("LEN", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "LEN",
        fn_len,
    )?;
    register_native(
        registry,
        meta("LEFT", 1, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "LEFT",
        fn_left,
    )?;
    register_native(
        registry,
        meta("RIGHT", 1, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "RIGHT",
        fn_right,
    )?;
    register_native(registry, meta("MID", 3, Some(3), cat), "MID", fn_mid)?;
    register_native(registry, meta("FIND", 2, Some(3), cat), "FIND", fn_find)?;
    register_native(
        registry,
        meta("SEARCH", 2, Some(3), cat),
        "SEARCH",
        fn_search,
    )?;
    register_native(
        registry,
        meta("SUBSTITUTE", 3, Some(4), cat),
        "SUBSTITUTE",
        fn_substitute,
    )?;
    register_native(
        registry,
        meta("REPLACE", 4, Some(4), cat),
        "REPLACE",
        fn_replace,
    )?;
    register_native(
        registry,
        meta("TRIM", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "TRIM",
        fn_trim,
    )?;
    register_native(
        registry,
        meta("LOWER", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "LOWER",
        fn_lower,
    )?;
    register_native(
        registry,
        meta("UPPER", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "UPPER",
        fn_upper,
    )?;
    register_native(
        registry,
        meta("PROPER", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "PROPER",
        fn_proper,
    )?;
    register_native(
        registry,
        meta("CONCAT", 1, None, cat)
            .with_aliases(["CONCATENATE"])
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "CONCAT",
        fn_concat,
    )?;
    register_native(
        registry,
        meta("TEXTJOIN", 3, None, cat).with_array_behavior(ArrayBehavior::ArrayAware),
        "TEXTJOIN",
        fn_textjoin,
    )?;
    register_native(
        registry,
        meta("VALUE", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "VALUE",
        fn_value,
    )?;
    register_native(registry, meta("EXACT", 2, Some(2), cat), "EXACT", fn_exact)?;
    Ok(())
}

fn fn_len(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_left(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    left_or_right(ctx, args, true)
}

fn fn_right(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    left_or_right(ctx, args, false)
}

fn fn_mid(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_find(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let find_text = arg_text(ctx, args, 0)?;
    let within_text = arg_text(ctx, args, 1)?;
    let start_num = arg_number_or(ctx, args, 2, 1.0)?;
    Ok(find_scalar(&find_text, &within_text, start_num, false)?)
}

fn fn_search(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let find_text = arg_text(ctx, args, 0)?;
    let within_text = arg_text(ctx, args, 1)?;
    let start_num = arg_number_or(ctx, args, 2, 1.0)?;
    Ok(find_scalar(&find_text, &within_text, start_num, true)?)
}

#[derive(Debug, Clone, Copy)]
enum PatternToken {
    AnySequence,
    AnyChar,
    Literal(char),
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

fn wildcard_prefix_matches(pattern: &str, text: &[char]) -> bool {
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

fn fn_substitute(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let text = arg_text(ctx, args, 0)?;
    let old_text = arg_text(ctx, args, 1)?;
    let new_text = arg_text(ctx, args, 2)?;
    if old_text.is_empty() {
        return Ok(Value::Text(text));
    }
    let instance = if super::is_missing_slot(args, 3) {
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

fn fn_replace(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_trim(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_lower(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_text(other, &locale) {
            Ok(text) => Value::Text(text.to_lowercase()),
            Err(error) => Value::Error(error),
        },
    })
}

fn fn_upper(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_text(other, &locale) {
            Ok(text) => Value::Text(text.to_uppercase()),
            Err(error) => Value::Error(error),
        },
    })
}

fn proper_text(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut new_word = true;
    for ch in text.chars() {
        if ch.is_alphabetic() {
            if new_word {
                for upper in ch.to_uppercase() {
                    result.push(upper);
                }
            } else {
                for lower in ch.to_lowercase() {
                    result.push(lower);
                }
            }
            new_word = false;
        } else {
            result.push(ch);
            new_word = true;
        }
    }
    result
}

fn fn_proper(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_text(other, &locale) {
            Ok(text) => Value::Text(proper_text(&text)),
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

fn fn_concat(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_textjoin(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let delimiter = arg_text(ctx, args, 0)?;
    let ignore_empty = arg_bool(ctx, args, 1)?;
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

fn fn_value(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Number(number) => Value::Number(*number),
        Value::Text(text) => match parse_number_text(text, &locale) {
            Ok(number) => number_value(number),
            Err(error) => Value::Error(error),
        },
        Value::Empty | Value::Missing => Value::Number(0.0),
        Value::Bool(_) => Value::Error(ExcelError::Value),
        Value::Error(error) => Value::Error(*error),
        Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => Value::Error(ExcelError::Value),
    })
}

fn fn_exact(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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
