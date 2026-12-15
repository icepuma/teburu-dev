//! Text functions (pilot set plus the M6 text wave).
//!
//! String positions and lengths are counted in Unicode scalar values (`char`s)
//! rather than UTF-16 code units; case-insensitive comparisons use Unicode
//! lowercase mapping. These choices are documented best-effort behavior and are
//! tracked as unverified Excel parity for surrogate/Unicode edge cases.
//!
//! `CHAR`/`CODE` use a Windows-1252 table for bytes `0x80..=0x9F` (the Excel
//! compatibility ANSI code page) and return `#VALUE!` outside `1..=255`.
//! `UNICHAR`/`UNICODE` operate on Unicode scalar values.
//!
//! The `REGEX*` functions use the bounded in-house engine in
//! [`crate::regex`] (see `docs/adr/0023-regex-engine-fit.md`). The legacy
//! `*B` byte functions use a deterministic width policy: ASCII code points
//! count as one byte and all other Unicode scalar values count as two bytes,
//! with byte ranges aligned to whole characters (no invalid UTF-8 slices).
//! `ASC`/`DBCS`/`JIS` convert full-width/half-width ASCII forms and the
//! ideographic space only; kana conversion and locale-specific codepages are a
//! documented `conformance_pending` limitation. `BAHTTEXT`, `PHONETIC`, and
//! newer preview text functions remain `not_started` with documented reasons.

use teburu_core::value::ExcelError;

use crate::coerce::{
    Locale, coerce_to_number, coerce_to_text, format_number_general, parse_number_text,
    parse_number_text_with_separators,
};
use crate::error::{EvalError, FunctionError, FunctionResult};
use crate::format::{format_number_code, format_value_code};
use crate::regex::{Regex, RegexError};
use crate::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use crate::value::Value;

use super::capability_helpers::{CapabilityLookup, argument_key_from_values, lookup_capability};
use super::{
    arg_bool_or, arg_number, arg_number_or, arg_raw, arg_text, arg_value, is_missing_slot,
    lift_unary, meta, number_value, register_native, trunc_i64, value_to_array,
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
    register_native(
        registry,
        meta("CHAR", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "CHAR",
        fn_char,
    )?;
    register_native(
        registry,
        meta("CODE", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "CODE",
        fn_code,
    )?;
    register_native(
        registry,
        meta("CLEAN", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "CLEAN",
        fn_clean,
    )?;
    register_native(
        registry,
        meta("REPT", 2, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "REPT",
        fn_rept,
    )?;
    register_native(
        registry,
        meta("T", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "T",
        fn_t,
    )?;
    register_native(
        registry,
        meta("UNICHAR", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "UNICHAR",
        fn_unichar,
    )?;
    register_native(
        registry,
        meta("UNICODE", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "UNICODE",
        fn_unicode,
    )?;
    register_native(
        registry,
        meta("TEXT", 2, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "TEXT",
        fn_text,
    )?;
    register_native(
        registry,
        meta("DOLLAR", 1, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "DOLLAR",
        fn_dollar,
    )?;
    register_native(
        registry,
        meta("FIXED", 1, Some(3), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "FIXED",
        fn_fixed,
    )?;
    register_native(
        registry,
        meta("NUMBERVALUE", 1, Some(3), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "NUMBERVALUE",
        fn_numbervalue,
    )?;
    register_native(
        registry,
        meta("TEXTSPLIT", 2, Some(6), cat).with_array_behavior(ArrayBehavior::ArrayAware),
        "TEXTSPLIT",
        fn_textsplit,
    )?;
    register_native(
        registry,
        meta("TEXTBEFORE", 2, Some(6), cat),
        "TEXTBEFORE",
        fn_textbefore,
    )?;
    register_native(
        registry,
        meta("TEXTAFTER", 2, Some(6), cat),
        "TEXTAFTER",
        fn_textafter,
    )?;
    register_native(
        registry,
        meta("VALUETOTEXT", 1, Some(2), cat).with_array_behavior(ArrayBehavior::Scalar),
        "VALUETOTEXT",
        fn_valuetotext,
    )?;
    register_native(
        registry,
        meta("ARRAYTOTEXT", 1, Some(2), cat).with_array_behavior(ArrayBehavior::ArrayAware),
        "ARRAYTOTEXT",
        fn_arraytotext,
    )?;
    register_native(
        registry,
        meta("REGEXTEST", 2, Some(3), cat)
            .with_prefix("_xlfn.")
            .with_array_behavior(ArrayBehavior::Scalar),
        "REGEXTEST",
        fn_regextest,
    )?;
    register_native(
        registry,
        meta("REGEXEXTRACT", 2, Some(4), cat)
            .with_prefix("_xlfn.")
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "REGEXEXTRACT",
        fn_regexextract,
    )?;
    register_native(
        registry,
        meta("REGEXREPLACE", 3, Some(5), cat)
            .with_prefix("_xlfn.")
            .with_array_behavior(ArrayBehavior::Scalar),
        "REGEXREPLACE",
        fn_regexreplace,
    )?;
    register_native(
        registry,
        meta("FINDB", 2, Some(3), cat).with_array_behavior(ArrayBehavior::Scalar),
        "FINDB",
        fn_findb,
    )?;
    register_native(
        registry,
        meta("SEARCHB", 2, Some(3), cat).with_array_behavior(ArrayBehavior::Scalar),
        "SEARCHB",
        fn_searchb,
    )?;
    register_native(
        registry,
        meta("LEFTB", 1, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "LEFTB",
        fn_leftb,
    )?;
    register_native(
        registry,
        meta("RIGHTB", 1, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "RIGHTB",
        fn_rightb,
    )?;
    register_native(
        registry,
        meta("LENB", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "LENB",
        fn_lenb,
    )?;
    register_native(registry, meta("MIDB", 3, Some(3), cat), "MIDB", fn_midb)?;
    register_native(
        registry,
        meta("REPLACEB", 4, Some(4), cat),
        "REPLACEB",
        fn_replaceb,
    )?;
    register_native(
        registry,
        meta("ASC", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ASC",
        fn_asc,
    )?;
    register_native(
        registry,
        meta("DBCS", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "DBCS",
        fn_dbcs,
    )?;
    register_native(
        registry,
        meta("JIS", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "JIS",
        fn_dbcs,
    )?;
    register_native(
        registry,
        meta("BAHTTEXT", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "BAHTTEXT",
        fn_bahttext,
    )?;
    register_native(
        registry,
        meta("PHONETIC", 1, Some(1), cat).with_arg_mode(ArgMode::Reference),
        "PHONETIC",
        fn_phonetic,
    )?;
    register_native(
        registry,
        meta("FORMATNUMBER", 1, Some(2), cat)
            .with_prefix("_xlfn.")
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "FORMATNUMBER",
        fn_formatnumber,
    )?;
    register_native(
        registry,
        meta("DETECTLANGUAGE", 1, Some(1), cat)
            .with_prefix("_xlfn.")
            .with_capability("ai")
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "DETECTLANGUAGE",
        fn_detectlanguage,
    )?;
    register_native(
        registry,
        meta("TRANSLATE", 1, Some(3), cat)
            .with_capability("transform")
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "TRANSLATE",
        fn_translate,
    )?;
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
            Ok(text) => Value::Text(locale.lower(&text)),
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
            Ok(text) => Value::Text(locale.upper(&text)),
            Err(error) => Value::Error(error),
        },
    })
}

fn fn_proper(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

/// Windows-1252 mappings for bytes `0x80..=0x9F`.
const CP1252_HIGH: [char; 32] = [
    '\u{20AC}', '\u{0081}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{008D}', '\u{017D}', '\u{008F}',
    '\u{0090}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{009D}', '\u{017E}', '\u{0178}',
];

fn cp1252_char(code: u8) -> char {
    match code {
        0x80..=0x9F => CP1252_HIGH[usize::from(code - 0x80)],
        _ => char::from(code),
    }
}

fn cp1252_code(ch: char) -> Option<u8> {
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

fn fn_char(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_code(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_clean(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_rept(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_t(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary(ctx, value, |value| match value {
        Value::Text(text) => Value::Text(text.clone()),
        Value::Error(error) => Value::Error(*error),
        _ => Value::Text(String::new()),
    })
}

fn fn_unichar(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_unicode(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_text(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    if let Value::Error(error) = value {
        return Err(error.into());
    }
    let code = arg_text(ctx, args, 1)?;
    let locale = ctx.locale().clone();
    let date_system = ctx.date_system();
    lift_unary(ctx, value, |value| {
        if let Value::Error(error) = value {
            return Value::Error(*error);
        }
        match format_value_code(value, &code, &locale, date_system) {
            Ok(text) => Value::Text(text),
            Err(error) => Value::Error(error.excel_error()),
        }
    })
}

fn fn_dollar(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let decimals = arg_number_or(ctx, args, 1, 2.0)?;
    if !decimals.is_finite() {
        return Err(ExcelError::Value.into());
    }
    let decimals = decimals.trunc();
    let locale = ctx.locale().clone();
    let symbol = locale.currency_symbol();
    let date_system = ctx.date_system();
    lift_unary(ctx, value, |value| {
        if let Value::Error(error) = value {
            return Value::Error(*error);
        }
        let (number, fraction, _) = match round_for_fraction(value, &locale, decimals) {
            Ok(result) => result,
            Err(error) => return Value::Error(error),
        };
        let negative = number < 0.0;
        let mut code = String::new();
        if negative {
            code.push('(');
        }
        code.push_str(&format!("\"{symbol}\"#,##0{fraction}"));
        if negative {
            code.push(')');
        }
        match format_value_code(&Value::Number(number.abs()), &code, &locale, date_system) {
            Ok(text) => Value::Text(text),
            Err(error) => Value::Error(error.excel_error()),
        }
    })
}

fn fn_fixed(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let decimals = arg_number_or(ctx, args, 1, 2.0)?;
    let no_commas = arg_bool_or(ctx, args, 2, false)?;
    if !decimals.is_finite() {
        return Err(ExcelError::Value.into());
    }
    let decimals = decimals.trunc();
    let locale = ctx.locale().clone();
    let date_system = ctx.date_system();
    lift_unary(ctx, value, |value| {
        if let Value::Error(error) = value {
            return Value::Error(*error);
        }
        let (number, fraction, _) = match round_for_fraction(value, &locale, decimals) {
            Ok(result) => result,
            Err(error) => return Value::Error(error),
        };
        let code = if no_commas {
            format!("0{fraction}")
        } else {
            format!("#,##0{fraction}")
        };
        match format_value_code(&Value::Number(number), &code, &locale, date_system) {
            Ok(text) => Value::Text(text),
            Err(error) => Value::Error(error.excel_error()),
        }
    })
}

/// Rounds `value` to `decimals` (which may be negative), returning the rounded
/// number and the format-code fraction suffix with `decimals.max(0)` places.
fn round_for_fraction(
    value: &Value,
    locale: &Locale,
    decimals: f64,
) -> Result<(f64, String, usize), ExcelError> {
    let number = coerce_to_number(value, locale)?;
    let decimals = decimals.clamp(-308.0, 308.0) as i32;
    let factor = 10f64.powi(decimals.abs());
    let rounded = if decimals >= 0 {
        let scaled = number * factor;
        if scaled.is_finite() {
            (scaled + scaled.signum() * 0.5).trunc() / factor
        } else {
            number
        }
    } else {
        let scaled = number / factor;
        if scaled.is_finite() {
            (scaled + scaled.signum() * 0.5).trunc() * factor
        } else {
            number
        }
    };
    let places = usize::try_from(decimals.max(0)).unwrap_or(0).min(30);
    let suffix = if places == 0 {
        String::new()
    } else {
        format!(".{}", "0".repeat(places))
    };
    Ok((rounded, suffix, places))
}

fn fn_numbervalue(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    if let Value::Error(error) = value {
        return Err(error.into());
    }
    let locale = ctx.locale().clone();
    let decimal = match read_separator(ctx, args, 1)? {
        Some(separator) => separator,
        None => locale.decimal_separator(),
    };
    let grouping = match read_separator(ctx, args, 2)? {
        Some(separator) => Some(separator),
        None => locale.grouping_separator(),
    };
    if grouping == Some(decimal) {
        return Err(ExcelError::Value.into());
    }
    lift_unary(ctx, value, |value| {
        let text = match coerce_to_text(value, &locale) {
            Ok(text) => text,
            Err(error) => return Value::Error(error),
        };
        if text.trim().is_empty() {
            return Value::Number(0.0);
        }
        match parse_number_text_with_separators(&text, decimal, grouping, locale.currency_symbol())
        {
            Ok(number) => number_value(number),
            Err(error) => Value::Error(error),
        }
    })
}

fn read_separator(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<Option<char>> {
    if is_missing_slot(args, index) {
        return Ok(None);
    }
    let value = arg_value(ctx, args, index)?;
    if matches!(value, Value::Empty | Value::Missing) {
        return Ok(None);
    }
    let locale = ctx.locale().clone();
    let text = coerce_to_text(&value, &locale)?;
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(separator), None) => Ok(Some(separator)),
        _ => Err(ExcelError::Value.into()),
    }
}

fn fn_textsplit(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let text = arg_text(ctx, args, 0)?;
    let col_delimiters = delimiter_list(ctx, args, 1)?;
    if col_delimiters.is_empty() {
        return Err(ExcelError::Value.into());
    }
    let row_delimiters = if is_missing_slot(args, 2) {
        Vec::new()
    } else {
        let delimiters = delimiter_list(ctx, args, 2)?;
        if delimiters.is_empty() {
            return Err(ExcelError::Value.into());
        }
        delimiters
    };
    let ignore_empty = arg_bool_or(ctx, args, 3, false)?;
    let match_mode = arg_number_or(ctx, args, 4, 0.0)?;
    if !match_mode.is_finite() || !matches!(match_mode.trunc(), 0.0 | 1.0) {
        return Err(ExcelError::Value.into());
    }
    let case_insensitive = match_mode.trunc() == 1.0;
    let pad = if is_missing_slot(args, 5) {
        Value::Error(ExcelError::Na)
    } else {
        arg_value(ctx, args, 5)?
    };
    let rows_initial: Vec<String> = if row_delimiters.is_empty() {
        vec![text]
    } else {
        split_text(&text, &row_delimiters, ignore_empty, case_insensitive)
    };
    let mut rows: Vec<Vec<Value>> = Vec::new();
    let mut width = 1usize;
    for row in rows_initial {
        let cells = split_text(&row, &col_delimiters, ignore_empty, case_insensitive);
        width = width.max(cells.len());
        rows.push(cells.into_iter().map(Value::Text).collect());
    }
    let height = rows.len().max(1);
    if rows.is_empty() {
        rows.push(Vec::new());
    }
    if ignore_empty {
        width = width.max(1);
    }
    let mut values = Vec::with_capacity(height.saturating_mul(width));
    for row in &mut rows {
        row.resize(width, pad.clone());
        for value in row.iter() {
            values.push(value.clone());
        }
    }
    let array = ctx.make_array(height, width, values)?;
    Ok(Value::Array(array))
}

fn delimiter_list(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<Vec<String>> {
    let raw = arg_raw(ctx, args, index)?;
    if let Value::Error(error) = raw {
        return Err(error.into());
    }
    let locale = ctx.locale().clone();
    match raw {
        Value::Array(array) => {
            let mut delimiters = Vec::new();
            for value in array.into_values() {
                if let Value::Error(error) = value {
                    return Err(error.into());
                }
                if matches!(value, Value::Empty | Value::Missing) {
                    continue;
                }
                let text = coerce_to_text(&value, &locale)?;
                if text.is_empty() {
                    return Err(ExcelError::Value.into());
                }
                delimiters.push(text);
            }
            Ok(delimiters)
        }
        Value::Missing | Value::Empty => Err(ExcelError::Value.into()),
        Value::Reference(reference) => {
            let array = value_to_array(ctx, &Value::Reference(reference))?;
            let mut delimiters = Vec::new();
            for value in array.into_values() {
                if let Value::Error(error) = value {
                    return Err(error.into());
                }
                if matches!(value, Value::Empty | Value::Missing) {
                    continue;
                }
                let text = coerce_to_text(&value, &locale)?;
                if text.is_empty() {
                    return Err(ExcelError::Value.into());
                }
                delimiters.push(text);
            }
            Ok(delimiters)
        }
        other => {
            let text = coerce_to_text(&other, &locale)?;
            if text.is_empty() {
                Err(ExcelError::Value.into())
            } else {
                Ok(vec![text])
            }
        }
    }
}

fn split_text(
    text: &str,
    delimiters: &[String],
    ignore_empty: bool,
    case_insensitive: bool,
) -> Vec<String> {
    let mut result = Vec::new();
    let mut remaining = text;
    loop {
        let found = find_next_delimiter(remaining, delimiters, case_insensitive);
        match found {
            Some((position, length)) => {
                let piece = &remaining[..position];
                if !ignore_empty || !piece.is_empty() {
                    result.push(piece.to_owned());
                }
                remaining = &remaining[position + length..];
            }
            None => {
                if !ignore_empty || !remaining.is_empty() {
                    result.push(remaining.to_owned());
                }
                break;
            }
        }
    }
    if result.is_empty() {
        result.push(String::new());
    }
    result
}

/// Finds `needle` in `text`, optionally comparing ASCII case-insensitively.
///
/// Returns the original byte offset and the matched byte length so callers can
/// slice safely even when Unicode case mapping changes string lengths.
fn find_delimiter(text: &str, needle: &str, case_insensitive: bool) -> Option<(usize, usize)> {
    if needle.is_empty() {
        return None;
    }
    if !case_insensitive {
        return text.find(needle).map(|position| (position, needle.len()));
    }
    for (position, _) in text.char_indices() {
        let mut matched_end = position;
        let mut source = text[position..].char_indices();
        let mut matched = true;
        for expected in needle.chars() {
            match source.next() {
                Some((offset, actual)) if actual.eq_ignore_ascii_case(&expected) => {
                    matched_end = position + offset + actual.len_utf8();
                }
                _ => {
                    matched = false;
                    break;
                }
            }
        }
        if matched {
            return Some((position, matched_end - position));
        }
    }
    None
}

fn find_next_delimiter(
    text: &str,
    delimiters: &[String],
    case_insensitive: bool,
) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    for delimiter in delimiters {
        if delimiter.is_empty() {
            continue;
        }
        if let Some((position, length)) = find_delimiter(text, delimiter, case_insensitive)
            && best.is_none_or(|(best_position, best_length)| {
                position < best_position || (position == best_position && length > best_length)
            })
        {
            best = Some((position, length));
        }
    }
    best
}

fn fn_textbefore(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    before_or_after(ctx, args, true)
}

fn fn_textafter(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    before_or_after(ctx, args, false)
}

fn before_or_after(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    before: bool,
) -> FunctionResult<Value> {
    let text = arg_text(ctx, args, 0)?;
    let delimiters = delimiter_list(ctx, args, 1)?;
    if delimiters.is_empty() || delimiters.iter().any(|delimiter| delimiter.is_empty()) {
        return Err(ExcelError::Value.into());
    }
    let instance = arg_number_or(ctx, args, 2, 1.0)?;
    if !instance.is_finite() || instance.trunc() == 0.0 {
        return Err(ExcelError::Value.into());
    }
    let instance = instance.trunc() as i64;
    let match_mode = arg_number_or(ctx, args, 3, 0.0)?;
    if !match_mode.is_finite() || !matches!(match_mode.trunc(), 0.0 | 1.0) {
        return Err(ExcelError::Value.into());
    }
    let case_insensitive = match_mode.trunc() == 1.0;
    let match_end = arg_bool_or(ctx, args, 4, false)?;
    let not_found = if is_missing_slot(args, 5) {
        Value::Error(ExcelError::Na)
    } else {
        let value = arg_value(ctx, args, 5)?;
        if let Value::Error(error) = value {
            return Err(error.into());
        }
        value
    };
    let positions = delimiter_positions_multi(&text, &delimiters, case_insensitive);
    let count = positions.len();
    let selected = if instance > 0 {
        let index = usize::try_from(instance)
            .ok()
            .and_then(|value| value.checked_sub(1));
        index.and_then(|index| positions.get(index).copied())
    } else {
        let offset = instance.unsigned_abs();
        let index = usize::try_from(offset)
            .ok()
            .and_then(|offset| positions.len().checked_sub(offset));
        index.and_then(|index| positions.get(index).copied())
    };
    match selected {
        Some((position, length)) => {
            if before {
                Ok(Value::Text(text[..position].to_owned()))
            } else {
                Ok(Value::Text(text[position + length..].to_owned()))
            }
        }
        None => {
            if match_end && instance > 0 && usize::try_from(instance).is_ok_and(|i| i == count + 1)
            {
                return if before {
                    Ok(Value::Text(text))
                } else {
                    Ok(Value::Text(String::new()))
                };
            }
            Ok(not_found)
        }
    }
}

fn delimiter_positions_multi(
    text: &str,
    delimiters: &[String],
    case_insensitive: bool,
) -> Vec<(usize, usize)> {
    let mut positions = Vec::new();
    let mut start = 0usize;
    while start <= text.len() {
        let mut best: Option<(usize, usize)> = None;
        for needle in delimiters {
            if needle.is_empty() {
                continue;
            }
            if let Some((relative, length)) =
                find_delimiter(&text[start..], needle, case_insensitive)
            {
                let position = start + relative;
                if best.is_none_or(|(best_position, best_length)| {
                    position < best_position || (position == best_position && length > best_length)
                }) {
                    best = Some((position, length));
                }
            }
        }
        let Some((position, length)) = best else {
            break;
        };
        positions.push((position, length));
        start = position + length.max(1);
    }
    positions
}

fn fn_valuetotext(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let format = arg_number_or(ctx, args, 1, 0.0)?;
    if !format.is_finite() || !matches!(format.trunc(), 0.0 | 1.0) {
        return Err(ExcelError::Value.into());
    }
    let strict = format.trunc() == 1.0;
    let locale = ctx.locale().clone();
    let value = match value {
        Value::Array(array) => array
            .get(0, 0)
            .cloned()
            .unwrap_or(Value::Error(ExcelError::Value)),
        Value::Reference(reference) => {
            let array = value_to_array(ctx, &Value::Reference(reference))?;
            array
                .get(0, 0)
                .cloned()
                .unwrap_or(Value::Error(ExcelError::Value))
        }
        other => other,
    };
    Ok(Value::Text(match value {
        Value::Text(text) => {
            if strict {
                format!("\"{}\"", text.replace('"', "\"\""))
            } else {
                text
            }
        }
        Value::Number(number) => format_number_general(number, &locale),
        Value::Bool(boolean) => {
            if boolean {
                "TRUE".to_owned()
            } else {
                "FALSE".to_owned()
            }
        }
        Value::Error(error) => error.as_str().to_owned(),
        Value::Empty | Value::Missing => {
            if strict {
                "\"\"".to_owned()
            } else {
                String::new()
            }
        }
        Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => {
            return Err(ExcelError::Value.into());
        }
    }))
}

fn fn_arraytotext(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let raw = arg_raw(ctx, args, 0)?;
    if let Value::Error(error) = raw {
        return Err(error.into());
    }
    let array = value_to_array(ctx, &raw)?;
    let format = arg_number_or(ctx, args, 1, 0.0)?;
    if !format.is_finite() || !matches!(format.trunc(), 0.0 | 1.0) {
        return Err(ExcelError::Value.into());
    }
    let strict = format.trunc() == 1.0;
    let locale = ctx.locale().clone();
    if !strict {
        let mut pieces = Vec::with_capacity(array.rows().saturating_mul(array.cols()));
        for value in array.values() {
            pieces.push(match value {
                Value::Text(text) => text.clone(),
                Value::Number(number) => format_number_general(*number, &locale),
                Value::Bool(boolean) => {
                    if *boolean {
                        "TRUE".to_owned()
                    } else {
                        "FALSE".to_owned()
                    }
                }
                Value::Error(error) => error.as_str().to_owned(),
                Value::Empty | Value::Missing => String::new(),
                Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => {
                    return Err(ExcelError::Value.into());
                }
            });
        }
        return Ok(Value::Text(pieces.join(", ")));
    }
    let mut rows = Vec::with_capacity(array.rows());
    for row in 0..array.rows() {
        let mut cells = Vec::with_capacity(array.cols());
        for col in 0..array.cols() {
            let Some(value) = array.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            cells.push(match value {
                Value::Text(text) => format!("\"{}\"", text.replace('"', "\"\"")),
                Value::Number(number) => format_number_general(*number, &locale),
                Value::Bool(boolean) => {
                    if *boolean {
                        "TRUE".to_owned()
                    } else {
                        "FALSE".to_owned()
                    }
                }
                Value::Error(error) => error.as_str().to_owned(),
                Value::Empty | Value::Missing => String::new(),
                Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => {
                    return Err(ExcelError::Value.into());
                }
            });
        }
        rows.push(cells.join(","));
    }
    Ok(Value::Text(format!("{{{}}}", rows.join(";"))))
}

// ---------------------------------------------------------------------------
// Regex functions (bounded in-house engine)
// ---------------------------------------------------------------------------

fn map_regex_error(error: RegexError) -> FunctionError {
    match error {
        RegexError::Syntax(_) => ExcelError::Value.into(),
        RegexError::InputTooLong { limit, .. } => {
            FunctionError::Eval(EvalError::ResourceLimitExceeded {
                resource: "regex_input_length",
                limit: limit as u64,
            })
        }
        RegexError::PatternTooLong { limit, .. } => {
            FunctionError::Eval(EvalError::ResourceLimitExceeded {
                resource: "regex_pattern_length",
                limit: limit as u64,
            })
        }
        RegexError::PatternTooComplex { limit } => {
            FunctionError::Eval(EvalError::ResourceLimitExceeded {
                resource: "regex_pattern_complexity",
                limit: limit as u64,
            })
        }
        RegexError::LimitExceeded { limit } => {
            FunctionError::Eval(EvalError::ResourceLimitExceeded {
                resource: "regex_steps",
                limit,
            })
        }
    }
}

fn regex_case_sensitivity(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<bool> {
    if is_missing_slot(args, index) {
        return Ok(false);
    }
    let number = arg_number(ctx, args, index)?;
    if !number.is_finite() {
        return Err(ExcelError::Value.into());
    }
    let Some(flag) = trunc_i64(number) else {
        return Err(ExcelError::Value.into());
    };
    match flag {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(ExcelError::Value.into()),
    }
}

fn regex_fuel(ctx: &mut dyn FunctionContext, text: &str) -> FunctionResult<()> {
    let steps = (text.chars().count() as u64 / 32).max(1);
    ctx.consume_fuel(steps)?;
    Ok(())
}

fn regex_slice(text: &str, start: usize, end: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    chars
        .get(start..end)
        .map(|slice| slice.iter().collect())
        .unwrap_or_default()
}

fn fn_regextest(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let text = arg_text(ctx, args, 0)?;
    let pattern = arg_text(ctx, args, 1)?;
    let case_insensitive = regex_case_sensitivity(ctx, args, 2)?;
    let regex = Regex::new(&pattern, case_insensitive).map_err(map_regex_error)?;
    regex_fuel(ctx, &text)?;
    let matched = regex.is_match(&text).map_err(map_regex_error)?;
    Ok(Value::Bool(matched))
}

fn regex_return_mode(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<i64> {
    if is_missing_slot(args, 2) {
        return Ok(0);
    }
    let number = arg_number(ctx, args, 2)?;
    if !number.is_finite() {
        return Err(ExcelError::Value.into());
    }
    let Some(mode) = trunc_i64(number) else {
        return Err(ExcelError::Value.into());
    };
    match mode {
        0..=2 => Ok(mode),
        _ => Err(ExcelError::Value.into()),
    }
}

fn fn_regexextract(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let text = arg_text(ctx, args, 0)?;
    let pattern = arg_text(ctx, args, 1)?;
    let mode = regex_return_mode(ctx, args)?;
    let case_insensitive = regex_case_sensitivity(ctx, args, 3)?;
    let regex = Regex::new(&pattern, case_insensitive).map_err(map_regex_error)?;
    regex_fuel(ctx, &text)?;
    match mode {
        0 => match regex.find(&text).map_err(map_regex_error)? {
            Some(found) => Ok(Value::Text(regex_slice(&text, found.start, found.end))),
            None => Ok(Value::Error(ExcelError::Na)),
        },
        1 => {
            let matches = regex.find_all(&text).map_err(map_regex_error)?;
            if matches.is_empty() {
                return Ok(Value::Error(ExcelError::Na));
            }
            let values: Vec<Value> = matches
                .iter()
                .map(|found| Value::Text(regex_slice(&text, found.start, found.end)))
                .collect();
            let rows = values.len();
            let array = ctx
                .make_array(rows, 1, values)
                .map_err(FunctionError::Eval)?;
            Ok(Value::Array(array))
        }
        2 => {
            let Some(found) = regex.find(&text).map_err(map_regex_error)? else {
                return Ok(Value::Error(ExcelError::Na));
            };
            let groups = regex.group_count();
            if groups == 0 {
                return Ok(Value::Error(ExcelError::Value));
            }
            let chars: Vec<char> = text.chars().collect();
            let mut values = Vec::with_capacity(groups);
            for index in 1..=groups {
                values.push(Value::Text(
                    found.group_text(&chars, index).unwrap_or_default(),
                ));
            }
            let array = ctx
                .make_array(1, groups, values)
                .map_err(FunctionError::Eval)?;
            Ok(Value::Array(array))
        }
        _ => Ok(Value::Error(ExcelError::Value)),
    }
}

fn fn_regexreplace(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let text = arg_text(ctx, args, 0)?;
    let pattern = arg_text(ctx, args, 1)?;
    let replacement = arg_text(ctx, args, 2)?;
    let occurrence = if is_missing_slot(args, 3) {
        0i64
    } else {
        let number = arg_number(ctx, args, 3)?;
        if !number.is_finite() {
            return Err(ExcelError::Value.into());
        }
        let Some(value) = trunc_i64(number) else {
            return Err(ExcelError::Value.into());
        };
        if value < 0 {
            return Err(ExcelError::Value.into());
        }
        value
    };
    let case_insensitive = regex_case_sensitivity(ctx, args, 4)?;
    let regex = Regex::new(&pattern, case_insensitive).map_err(map_regex_error)?;
    regex_fuel(ctx, &text)?;
    let occurrence_option = if occurrence == 0 {
        None
    } else {
        Some(usize::try_from(occurrence).map_err(|_| ExcelError::Value)?)
    };
    let (replaced, _count) = regex
        .replace(&text, occurrence_option, |found, chars| {
            Regex::expand_replacement(&replacement, found, chars)
        })
        .map_err(map_regex_error)?;
    Ok(Value::Text(replaced))
}

// ---------------------------------------------------------------------------
// Legacy byte-mode text functions (*B)
// ---------------------------------------------------------------------------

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

fn byte_bound_text(value: &Value, locale: &Locale) -> Value {
    match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_text(other, locale) {
            Ok(text) => Value::Text(text),
            Err(error) => Value::Error(error),
        },
    }
}

fn fn_lenb(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match byte_bound_text(value, &locale) {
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
    lift_unary(ctx, value, |value| match byte_bound_text(value, &locale) {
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

fn fn_leftb(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    left_or_right_byte(ctx, args, true)
}

fn fn_rightb(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    left_or_right_byte(ctx, args, false)
}

fn fn_midb(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_replaceb(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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
        .map(|(index, _)| index)
        .unwrap_or(chars.len());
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
    find_text: &str,
    within_text: &str,
    start_num: f64,
    case_insensitive: bool,
    wildcard: bool,
) -> Result<Value, ExcelError> {
    if !start_num.is_finite() || start_num < 1.0 {
        return Err(ExcelError::Value);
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
        return Err(ExcelError::Value);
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
        let lowered: Vec<char> = within_chars
            .iter()
            .map(|ch| ch.to_ascii_lowercase())
            .collect();
        for position in start_char..=within_chars.len() {
            if wildcard_prefix_matches(find_text, &lowered[position..]) {
                return Ok(Value::Number((offsets[position] + 1) as f64));
            }
        }
        return Err(ExcelError::Value);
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
        return Err(ExcelError::Value);
    }
    for position in start_char..=within_chars.len() {
        if position + find_chars.len() > within_chars.len() {
            break;
        }
        if within_chars[position..position + find_chars.len()] == find_chars[..] {
            return Ok(Value::Number((offsets[position] + 1) as f64));
        }
    }
    Err(ExcelError::Value)
}

fn fn_findb(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let find_text = arg_text(ctx, args, 0)?;
    let within_text = arg_text(ctx, args, 1)?;
    let start_num = arg_number_or(ctx, args, 2, 1.0)?;
    Ok(byte_find(
        &find_text,
        &within_text,
        start_num,
        false,
        false,
    )?)
}

fn fn_searchb(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let find_text = arg_text(ctx, args, 0)?;
    let within_text = arg_text(ctx, args, 1)?;
    let start_num = arg_number_or(ctx, args, 2, 1.0)?;
    Ok(byte_find(&find_text, &within_text, start_num, true, true)?)
}

// ---------------------------------------------------------------------------
// ASC / DBCS / JIS (width conversion subset)
// ---------------------------------------------------------------------------

fn to_halfwidth(text: &str) -> String {
    text.chars()
        .map(|ch| {
            let code = ch as u32;
            if code == 0x3000 {
                ' '
            } else if (0xFF01..=0xFF5E).contains(&code) {
                char::from_u32(code - 0xFEE0).unwrap_or(ch)
            } else {
                ch
            }
        })
        .collect()
}

fn to_fullwidth(text: &str) -> String {
    text.chars()
        .map(|ch| {
            let code = ch as u32;
            if ch == ' ' {
                '\u{3000}'
            } else if (0x21..=0x7E).contains(&code) {
                char::from_u32(code + 0xFEE0).unwrap_or(ch)
            } else {
                ch
            }
        })
        .collect()
}

fn width_transform(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    fullwidth: bool,
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match byte_bound_text(value, &locale) {
        Value::Text(text) => Value::Text(if fullwidth {
            to_fullwidth(&text)
        } else {
            to_halfwidth(&text)
        }),
        other => other,
    })
}

fn fn_asc(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    width_transform(ctx, args, false)
}

fn fn_dbcs(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    width_transform(ctx, args, true)
}

// ---------------------------------------------------------------------------
// BAHTTEXT, PHONETIC, FORMATNUMBER, DETECTLANGUAGE, TRANSLATE
// ---------------------------------------------------------------------------

const THAI_DIGITS: [&str; 10] = [
    "ศูนย์",
    "หนึ่ง",
    "สอง",
    "สาม",
    "สี่",
    "ห้า",
    "หก",
    "เจ็ด",
    "แปด",
    "เก้า",
];
const THAI_POSITIONS: [&str; 6] = ["", "สิบ", "ร้อย", "พัน", "หมื่น", "แสน"];
const MAX_BAHT_INTEGER: f64 = 999_999_999_999.0;

fn thai_six_digit(mut group: u32, higher_groups: bool) -> String {
    let mut result = String::new();
    let mut emitted_higher = false;
    for position in (0..=5).rev() {
        let power = 10u32.pow(position as u32);
        let digit = (group / power) % 10;
        if digit == 0 {
            continue;
        }
        let word = THAI_DIGITS[digit as usize];
        match position {
            0 => {
                if digit == 1 && (emitted_higher || higher_groups) {
                    result.push_str("เอ็ด");
                } else {
                    result.push_str(word);
                }
            }
            1 => {
                if digit == 1 {
                    result.push_str("สิบ");
                } else if digit == 2 {
                    result.push_str("ยี่สิบ");
                } else {
                    result.push_str(word);
                    result.push_str("สิบ");
                }
            }
            _ => {
                result.push_str(word);
                result.push_str(THAI_POSITIONS[position as usize]);
            }
        }
        emitted_higher = true;
        group %= power;
    }
    result
}

fn thai_integer_text(mut value: u64) -> String {
    if value == 0 {
        return "ศูนย์".to_owned();
    }
    let mut chunks = Vec::new();
    while value > 0 {
        chunks.push((value % 1_000_000) as u32);
        value /= 1_000_000;
    }
    let mut output = String::new();
    for index in (0..chunks.len()).rev() {
        let chunk = chunks[index];
        if chunk == 0 {
            continue;
        }
        let higher_nonzero = chunks[index + 1..].iter().any(|value| *value != 0);
        output.push_str(&thai_six_digit(chunk, higher_nonzero));
        for _ in 0..index {
            output.push_str("ล้าน");
        }
    }
    output
}

fn baht_text(number: f64) -> Result<String, ExcelError> {
    if !number.is_finite() {
        return Err(ExcelError::Num);
    }
    if number.abs() > MAX_BAHT_INTEGER {
        return Err(ExcelError::Num);
    }
    let negative = number < 0.0;
    // Add a tiny decimal tie tolerance before rounding to satang so values
    // such as 1.005 (binary 1.0049999999999999) round as users expect.
    let scaled = (number.abs() * 100.0 + 1e-9).round();
    if !scaled.is_finite() || scaled < 0.0 {
        return Err(ExcelError::Num);
    }
    let total_satang = scaled as u64;
    let integer = total_satang / 100;
    let satang = total_satang % 100;
    if integer > 999_999_999_999 {
        return Err(ExcelError::Num);
    }
    let mut output = String::new();
    if negative && total_satang != 0 {
        output.push_str("ลบ");
    }
    output.push_str(&thai_integer_text(integer));
    output.push_str("บาท");
    if satang == 0 {
        output.push_str("ถ้วน");
    } else {
        output.push_str(&thai_integer_text(satang));
        output.push_str("สตางค์");
    }
    Ok(output)
}

fn fn_bahttext(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => match baht_text(number) {
                Ok(text) => Value::Text(text),
                Err(error) => Value::Error(error),
            },
            Err(error) => Value::Error(error),
        },
    })
}

fn phonetic_from_text(text: &str) -> Value {
    // Phonetic/furigana runs are not represented in the calc value model;
    // return the original text deterministically (documented conformance gap).
    Value::Text(text.to_owned())
}

fn fn_phonetic(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let raw = arg_raw(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    match raw {
        Value::Error(error) => Err(error.into()),
        Value::Reference(reference) => {
            let [area] = reference.areas() else {
                return Ok(Value::Error(ExcelError::Na));
            };
            let sheet_id = area.sheet_id.clone();
            let addr = area.top_left();
            let value = ctx.cell_value(&sheet_id, addr)?;
            match value {
                Value::Error(error) => Err(error.into()),
                Value::Empty | Value::Missing => Ok(Value::Text(String::new())),
                Value::Text(text) => Ok(phonetic_from_text(&text)),
                Value::Number(_) | Value::Bool(_) => match coerce_to_text(&value, &locale) {
                    Ok(text) => Ok(phonetic_from_text(&text)),
                    Err(error) => Ok(Value::Error(error)),
                },
                Value::Array(array) => {
                    let first = array.get(0, 0).cloned().unwrap_or(Value::Empty);
                    match first {
                        Value::Text(text) => Ok(phonetic_from_text(&text)),
                        Value::Empty | Value::Missing => Ok(Value::Text(String::new())),
                        Value::Error(error) => Err(error.into()),
                        other => match coerce_to_text(&other, &locale) {
                            Ok(text) => Ok(phonetic_from_text(&text)),
                            Err(error) => Ok(Value::Error(error)),
                        },
                    }
                }
                Value::Reference(_) | Value::Lambda(_) => Ok(Value::Error(ExcelError::Value)),
            }
        }
        Value::Array(array) => {
            let first = array.get(0, 0).cloned().unwrap_or(Value::Empty);
            match first {
                Value::Error(error) => Err(error.into()),
                Value::Empty | Value::Missing => Ok(Value::Text(String::new())),
                Value::Text(text) => Ok(phonetic_from_text(&text)),
                other => match coerce_to_text(&other, &locale) {
                    Ok(text) => Ok(phonetic_from_text(&text)),
                    Err(error) => Ok(Value::Error(error)),
                },
            }
        }
        Value::Empty | Value::Missing => Ok(Value::Text(String::new())),
        Value::Text(text) => Ok(phonetic_from_text(&text)),
        Value::Number(_) | Value::Bool(_) => match coerce_to_text(&raw, &locale) {
            Ok(text) => Ok(phonetic_from_text(&text)),
            Err(error) => Ok(Value::Error(error)),
        },
        Value::Lambda(_) => Ok(Value::Error(ExcelError::Value)),
    }
}

fn fn_formatnumber(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    if let Value::Error(error) = value {
        return Err(error.into());
    }
    if !is_missing_slot(args, 1) {
        let format_value = arg_value(ctx, args, 1)?;
        if let Value::Error(error) = format_value {
            return Err(error.into());
        }
        let locale = ctx.locale().clone();
        let code = coerce_to_text(&format_value, &locale)?;
        if !code.is_empty() {
            let system = ctx.date_system();
            if let Err(error) = format_number_code(0.0, &code, &locale, system) {
                return Err(error.excel_error().into());
            }
        }
    }
    // FORMATNUMBER returns the value unchanged (number/comparison semantics are
    // preserved); the preferred display format is not stored on calc values.
    Ok(value)
}

fn capability_result(result: CapabilityLookup, absent: ExcelError) -> Value {
    match result {
        CapabilityLookup::Missing => Value::Error(absent),
        CapabilityLookup::Pending => Value::Error(ExcelError::GettingData),
        CapabilityLookup::Value(value) => value,
    }
}

fn detect_language_text(ctx: &mut dyn FunctionContext, text: &str) -> FunctionResult<Value> {
    let locale = ctx.locale().clone();
    let key = argument_key_from_values(&[Value::Text(text.to_owned())], &locale)?;
    let result = lookup_capability(ctx, "DETECTLANGUAGE", &["ai"], &key);
    Ok(capability_result(result, ExcelError::Na))
}

fn fn_detectlanguage(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    match value {
        Value::Error(error) => Err(error.into()),
        Value::Text(text) => detect_language_text(ctx, &text),
        Value::Array(array) => {
            let rows = array.rows();
            let cols = array.cols();
            let mut results = Vec::with_capacity(array.len());
            for cell in array.values() {
                match cell {
                    Value::Error(error) => return Err((*error).into()),
                    Value::Text(text) => results.push(detect_language_text(ctx, text)?),
                    _ => results.push(Value::Error(ExcelError::Value)),
                }
            }
            let result = ctx.make_array(rows, cols, results)?;
            Ok(Value::Array(result))
        }
        _ => Err(ExcelError::Value.into()),
    }
}

fn translate_text(
    ctx: &mut dyn FunctionContext,
    text: &str,
    source: &str,
    target: &str,
) -> FunctionResult<Value> {
    let locale = ctx.locale().clone();
    let key = argument_key_from_values(
        &[
            Value::Text(text.to_owned()),
            Value::Text(source.to_owned()),
            Value::Text(target.to_owned()),
        ],
        &locale,
    )?;
    let result = lookup_capability(ctx, "TRANSLATE", &["transform"], &key);
    Ok(capability_result(result, ExcelError::Na))
}

fn optional_translate_language(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<String> {
    if is_missing_slot(args, index) {
        return Ok(String::new());
    }
    let value = arg_value(ctx, args, index)?;
    if let Value::Error(error) = value {
        return Err(error.into());
    }
    let locale = ctx.locale().clone();
    Ok(coerce_to_text(&value, &locale)?)
}

fn fn_translate(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let source = optional_translate_language(ctx, args, 1)?;
    let target = optional_translate_language(ctx, args, 2)?;
    match value {
        Value::Error(error) => Err(error.into()),
        Value::Text(text) => translate_text(ctx, &text, &source, &target),
        Value::Array(array) => {
            let rows = array.rows();
            let cols = array.cols();
            let mut results = Vec::with_capacity(array.len());
            for cell in array.values() {
                match cell {
                    Value::Error(error) => return Err((*error).into()),
                    Value::Text(text) => {
                        results.push(translate_text(ctx, text, &source, &target)?);
                    }
                    _ => results.push(Value::Error(ExcelError::Value)),
                }
            }
            let result = ctx.make_array(rows, cols, results)?;
            Ok(Value::Array(result))
        }
        _ => Err(ExcelError::Value.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cp1252_round_trips() {
        assert_eq!(cp1252_char(65), 'A');
        assert_eq!(cp1252_char(128), '€');
        assert_eq!(cp1252_char(153), '™');
        assert_eq!(cp1252_code('A'), Some(65));
        assert_eq!(cp1252_code('€'), Some(128));
        assert_eq!(cp1252_code('漢'), None);
    }

    #[test]
    fn wildcard_matching_prefix() {
        assert!(wildcard_prefix_matches("a*c", &['a', 'b', 'c']));
        assert!(wildcard_prefix_matches("a?c", &['a', 'b', 'c']));
        assert!(!wildcard_prefix_matches("a?c", &['a', 'b']));
        assert!(wildcard_prefix_matches("~*", &['*']));
    }

    #[test]
    fn split_text_non_overlapping() {
        let delimiters = vec![",".to_owned()];
        assert_eq!(
            split_text("a,,b", &delimiters, false, false),
            vec!["a", "", "b"]
        );
        assert_eq!(split_text("a,,b", &delimiters, true, false), vec!["a", "b"]);
        assert_eq!(
            split_text("aXbxc", &[String::from("x")], false, true),
            vec!["a", "b", "c"]
        );
    }

    #[test]
    fn delimiter_positions_are_non_overlapping() {
        assert_eq!(
            delimiter_positions_multi("aaaa", &[String::from("aa")], false),
            vec![(0, 2), (2, 2)]
        );
        assert_eq!(
            delimiter_positions_multi("a-b_c", &[String::from("-"), String::from("_")], false),
            vec![(1, 1), (3, 1)]
        );
    }

    #[test]
    fn format_error_maps_to_excel_error() {
        assert_eq!(
            crate::format::FormatError::DateOutOfRange.excel_error(),
            ExcelError::Value
        );
        assert_eq!(
            crate::format::FormatError::NonFinite.excel_error(),
            ExcelError::Num
        );
    }
}
