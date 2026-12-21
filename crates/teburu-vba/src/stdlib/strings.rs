use std::borrow::Cow;
use std::ops::Range;

use super::{
    Interpreter, Rc, RefCell, RuntimeError, Value, VbaArray, VbaType, arg_optional, arg_required,
    code_page_for, compare_mode_from_value, decode_codepage, encode_codepage, error_number,
    require_args, to_i64, to_text, vba,
};

pub(super) fn string_left_right(
    interp: &Interpreter,
    args: &[Value],
    left: bool,
    chars: bool,
) -> Result<Value, RuntimeError> {
    require_args(args, 2, 2)?;
    let value = arg_required(args, 0)?;
    if matches!(value, Value::Null) {
        return Ok(Value::Null);
    }
    let text = to_text(value)?;
    let length = to_i64(arg_required(args, 1)?, 0, i64::from(i32::MAX))? as usize;
    if chars {
        let chars_vec: Vec<char> = text.chars().collect();
        let take = length.min(chars_vec.len());
        let result: String = if left {
            chars_vec[..take].iter().collect()
        } else {
            chars_vec[chars_vec.len() - take..].iter().collect()
        };
        Ok(Value::String(result))
    } else {
        let codepage = code_page_for(interp);
        let bytes = encode_codepage(&text, codepage)?;
        let take = length.min(bytes.len());
        let slice = if left {
            &bytes[..take]
        } else {
            &bytes[bytes.len() - take..]
        };
        Ok(Value::String(decode_codepage(slice, codepage)?))
    }
}

pub(super) fn string_mid(
    interp: &Interpreter,
    args: &[Value],
    chars: bool,
) -> Result<Value, RuntimeError> {
    require_args(args, 2, 3)?;
    let value = arg_required(args, 0)?;
    if matches!(value, Value::Null) {
        return Ok(Value::Null);
    }
    let text = to_text(value)?;
    let start = to_i64(arg_required(args, 1)?, 1, i64::from(i32::MAX))? as usize;
    let count = match arg_optional(args, 2) {
        Some(value) => Some(to_i64(value, 0, i64::from(i32::MAX))? as usize),
        None => None,
    };
    if chars {
        let chars_vec: Vec<char> = text.chars().collect();
        let start_index = start - 1;
        if start_index >= chars_vec.len() {
            return Ok(Value::String(String::new()));
        }
        let remaining = chars_vec.len() - start_index;
        let take = count.map_or(remaining, |count| count.min(remaining));
        Ok(Value::String(
            chars_vec[start_index..start_index + take].iter().collect(),
        ))
    } else {
        let codepage = code_page_for(interp);
        let bytes = encode_codepage(&text, codepage)?;
        let start_index = start - 1;
        if start_index >= bytes.len() {
            return Ok(Value::String(String::new()));
        }
        let remaining = bytes.len() - start_index;
        let take = count.map_or(remaining, |count| count.min(remaining));
        Ok(Value::String(decode_codepage(
            &bytes[start_index..start_index + take],
            codepage,
        )?))
    }
}

/// Folds case one character at a time, so character positions stay the same.
/// The byte length can change.
fn fold_text(text: &str, text_compare: bool) -> Cow<'_, str> {
    if text_compare {
        Cow::Owned(
            text.chars()
                .map(|ch| ch.to_lowercase().next().unwrap_or(ch))
                .collect(),
        )
    } else {
        Cow::Borrowed(text)
    }
}

/// Finds non-overlapping matches in `folded`, the [`fold_text`] form of `text`,
/// and returns their byte ranges in `text`.
fn match_ranges<'a>(
    text: &'a str,
    folded: &'a str,
    needle: &'a str,
) -> impl Iterator<Item = Range<usize>> + 'a {
    let mut original = 0;
    let mut position = 0;
    let mut advance = move |end: usize| {
        original += text[original..]
            .chars()
            .zip(folded[position..end].chars())
            .map(|(ch, _)| ch.len_utf8())
            .sum::<usize>();
        position = end;
        original
    };
    folded
        .match_indices(needle)
        .map(move |(start, found)| advance(start)..advance(start + found.len()))
}

fn find_substring(haystack: &str, needle: &str, text_compare: bool) -> Option<usize> {
    let folded = fold_text(haystack, text_compare);
    let needle = fold_text(needle, text_compare);
    match_ranges(haystack, &folded, &needle)
        .next()
        .map(|range| range.start)
}

pub(super) fn string_instr(
    interp: &Interpreter,
    args: &[Value],
    chars: bool,
    default_compare: crate::module::OptionCompare,
) -> Result<Value, RuntimeError> {
    require_args(args, 2, 4)?;
    let (start, string1_index, string2_index, compare_index) = if args.len() == 2 {
        (1i64, 0usize, 1usize, None)
    } else if args.len() == 3 && !matches!(args[0], Value::Missing) {
        // InStr(start, string1, string2)
        let start = to_i64(arg_required(args, 0)?, 1, i64::from(i32::MAX))?;
        (start, 1usize, 2usize, None)
    } else {
        // InStr(start, string1, string2, compare)
        let start = if matches!(args[0], Value::Missing) {
            1
        } else {
            to_i64(arg_required(args, 0)?, 1, i64::from(i32::MAX))?
        };
        (start, 1usize, 2usize, args.get(3))
    };
    let string1 = arg_required(args, string1_index)?;
    let string2 = arg_required(args, string2_index)?;
    if matches!(string1, Value::Null) || matches!(string2, Value::Null) {
        return Ok(Value::Null);
    }
    let haystack = to_text(string1)?;
    let needle = to_text(string2)?;
    let _ = interp;
    let text_compare = compare_mode_from_value(compare_index, default_compare)?;
    let start_index = (start - 1) as usize;
    if !chars {
        // Byte-mode search works on encoded bytes in the deterministic code
        // page (UTF-8 by default) so offsets never panic.
        let codepage = code_page_for(interp);
        let hay_bytes = encode_codepage(&haystack, codepage)?;
        let needle_bytes = encode_codepage(&needle, codepage)?;
        let hay_bytes = hay_bytes.as_slice();
        let needle_bytes = needle_bytes.as_slice();
        let start_byte = start_index.min(hay_bytes.len());
        if needle_bytes.is_empty() {
            return Ok(Value::Long((start_byte + 1) as i32));
        }
        if needle_bytes.len() > hay_bytes.len().saturating_sub(start_byte) {
            return Ok(Value::Long(0));
        }
        let eq = |a: u8, b: u8| {
            if text_compare {
                a.eq_ignore_ascii_case(&b)
            } else {
                a == b
            }
        };
        for position in start_byte..=hay_bytes.len() - needle_bytes.len() {
            if hay_bytes[position..position + needle_bytes.len()]
                .iter()
                .zip(needle_bytes)
                .all(|(a, b)| eq(*a, *b))
            {
                return Ok(Value::Long((position + 1) as i32));
            }
        }
        return Ok(Value::Long(0));
    }
    if start_index > haystack.len() {
        return Ok(Value::Long(0));
    }
    let char_start = (start - 1) as usize;
    let Some(slice) = haystack
        .char_indices()
        .nth(char_start)
        .map(|(index, _)| &haystack[index..])
    else {
        return Ok(Value::Long(0));
    };
    let found = find_substring(slice, &needle, text_compare);
    let position = match found {
        Some(offset) => (char_start + slice[..offset].chars().count() + 1) as i32,
        None => 0,
    };
    Ok(Value::Long(position))
}

pub(super) fn string_instrrev(
    interp: &Interpreter,
    args: &[Value],
    default_compare: crate::module::OptionCompare,
) -> Result<Value, RuntimeError> {
    require_args(args, 2, 4)?;
    let _ = interp;
    let string1 = arg_required(args, 0)?;
    let string2 = arg_required(args, 1)?;
    if matches!(string1, Value::Null) || matches!(string2, Value::Null) {
        return Ok(Value::Null);
    }
    let haystack = to_text(string1)?;
    let needle = to_text(string2)?;
    let start = match arg_optional(args, 2) {
        Some(value) => to_i64(value, -1, i64::from(i32::MAX))?,
        None => -1,
    };
    let text_compare = compare_mode_from_value(args.get(3), default_compare)?;
    let chars: Vec<char> = haystack.chars().collect();
    let needle_chars: Vec<char> = needle.chars().collect();
    let start_pos = if start == -1 {
        chars.len()
    } else if start <= 0 {
        return Err(vba(5, "InStrRev start must be positive or -1"));
    } else {
        (start as usize).min(chars.len())
    };
    if needle_chars.is_empty() {
        return Ok(Value::Long(start_pos as i32));
    }
    if needle_chars.len() > start_pos {
        return Ok(Value::Long(0));
    }
    let normalize = |ch: char, fold: bool| {
        if fold {
            ch.to_lowercase().next().unwrap_or(ch)
        } else {
            ch
        }
    };
    let hay_norm: Vec<char> = chars
        .iter()
        .map(|ch| normalize(*ch, text_compare))
        .collect();
    let needle_norm: Vec<char> = needle_chars
        .iter()
        .map(|ch| normalize(*ch, text_compare))
        .collect();
    let mut position = 0;
    for end in (needle_norm.len()..=start_pos).rev() {
        let start_index = end - needle_norm.len();
        if hay_norm[start_index..end] == needle_norm[..] {
            position = start_index + 1;
            break;
        }
    }
    Ok(Value::Long(position as i32))
}

pub(super) fn string_replace(
    interp: &Interpreter,
    args: &[Value],
    default_compare: crate::module::OptionCompare,
) -> Result<Value, RuntimeError> {
    require_args(args, 3, 6)?;
    let expression = arg_required(args, 0)?;
    if matches!(expression, Value::Null) {
        return Ok(Value::Null);
    }
    let text = to_text(expression)?;
    let find = to_text(arg_required(args, 1)?)?;
    let replacement = to_text(arg_required(args, 2)?)?;
    let start = match arg_optional(args, 3) {
        Some(value) => to_i64(value, 1, i64::from(i32::MAX))? as usize,
        None => 1,
    };
    let count = match arg_optional(args, 4) {
        Some(value) => to_i64(value, -1, i64::from(i32::MAX))?,
        None => -1,
    };
    let text_compare = compare_mode_from_value(args.get(5), default_compare)?;
    if find.is_empty() {
        return Ok(Value::String(text));
    }
    let start = match text.char_indices().nth(start - 1) {
        Some((offset, _)) => offset,
        None if start == text.chars().count() + 1 => text.len(),
        None => return Ok(Value::String(String::new())),
    };
    let rest = &text[start..];
    let folded = fold_text(rest, text_compare);
    let find = fold_text(&find, text_compare);
    let count = usize::try_from(count).unwrap_or(usize::MAX);
    let mut result = text[..start].to_string();
    let mut copied = 0;
    for range in match_ranges(rest, &folded, &find).take(count) {
        // Check the size before the text grows.
        interp.check_string_len(result.len() + (range.start - copied) + replacement.len())?;
        result.push_str(&rest[copied..range.start]);
        result.push_str(&replacement);
        copied = range.end;
    }
    interp.check_string_len(result.len() + rest.len() - copied)?;
    result.push_str(&rest[copied..]);
    Ok(Value::String(result))
}

pub(super) fn string_split(
    interp: &Interpreter,
    args: &[Value],
    default_compare: crate::module::OptionCompare,
) -> Result<Value, RuntimeError> {
    require_args(args, 1, 4)?;
    let _ = interp;
    let expression = arg_required(args, 0)?;
    if matches!(expression, Value::Null) {
        return Ok(Value::Null);
    }
    let text = to_text(expression)?;
    let delimiter = match arg_optional(args, 1) {
        Some(value) => to_text(value)?,
        None => " ".to_string(),
    };
    let limit = match arg_optional(args, 2) {
        Some(value) => to_i64(value, -1, i64::from(i32::MAX))?,
        None => -1,
    };
    let text_compare = compare_mode_from_value(args.get(3), default_compare)?;
    let parts: Vec<String> = if text.is_empty() {
        vec![String::new()]
    } else if delimiter.is_empty() {
        vec![text]
    } else if limit == 0 {
        Vec::new()
    } else if !text_compare {
        if limit < 0 {
            text.split(&delimiter).map(str::to_string).collect()
        } else {
            text.splitn(limit as usize, &delimiter)
                .map(str::to_string)
                .collect()
        }
    } else {
        split_case_insensitive(&text, &delimiter, limit)
    };
    let elements: Vec<Value> = parts.into_iter().map(Value::String).collect();
    let cells = elements.len();
    interp.check_array_cells(cells)?;
    Ok(Value::Array(Rc::new(RefCell::new(
        VbaArray::from_elements(elements, VbaType::String),
    ))))
}

fn split_case_insensitive(text: &str, delimiter: &str, limit: i64) -> Vec<String> {
    let folded = fold_text(text, true);
    let delimiter = fold_text(delimiter, true);
    let splits = usize::try_from(limit).map_or(usize::MAX, |limit| limit.saturating_sub(1));
    let mut start = 0;
    let mut result = Vec::new();
    for range in match_ranges(text, &folded, &delimiter).take(splits) {
        result.push(text[start..range.start].to_string());
        start = range.end;
    }
    result.push(text[start..].to_string());
    result
}

pub(super) fn string_join(interp: &Interpreter, args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 1, 2)?;
    let array_value = arg_required(args, 0)?;
    let delimiter = match arg_optional(args, 1) {
        Some(value) => to_text(value)?,
        None => " ".to_string(),
    };
    let Value::Array(array) = array_value else {
        return Err(vba(
            error_number::TYPE_MISMATCH,
            "Join requires a one-dimensional array",
        ));
    };
    let borrowed = array.borrow();
    let mut result = String::new();
    for (index, element) in borrowed.elements.iter().enumerate() {
        let part = match element {
            Value::String(text) => Cow::Borrowed(text.as_str()),
            other => Cow::Owned(to_text(other)?),
        };
        let delimiter = if index == 0 { "" } else { delimiter.as_str() };
        // Check the size before the text grows.
        interp.check_string_len(result.len() + delimiter.len() + part.len())?;
        result.push_str(delimiter);
        result.push_str(&part);
    }
    Ok(Value::String(result))
}

pub(super) fn string_filter(
    interp: &Interpreter,
    args: &[Value],
    default_compare: crate::module::OptionCompare,
) -> Result<Value, RuntimeError> {
    require_args(args, 2, 4)?;
    let Value::Array(array) = arg_required(args, 0)? else {
        return Err(vba(error_number::TYPE_MISMATCH, "Filter requires an array"));
    };
    let _ = interp;
    let needle = to_text(arg_required(args, 1)?)?;
    let include = match arg_optional(args, 2) {
        Some(value) => value.to_bool()?,
        None => true,
    };
    let text_compare = compare_mode_from_value(args.get(3), default_compare)?;
    let borrowed = array.borrow();
    let mut filtered = Vec::new();
    for element in &borrowed.elements {
        let text = to_text(element)?;
        let contains = find_substring(&text, &needle, text_compare).is_some();
        if contains == include {
            filtered.push(Value::String(text));
        }
    }
    Ok(Value::Array(Rc::new(RefCell::new(
        VbaArray::from_elements(filtered, VbaType::String),
    ))))
}

pub(super) fn string_strcomp(
    interp: &Interpreter,
    args: &[Value],
    default_compare: crate::module::OptionCompare,
) -> Result<Value, RuntimeError> {
    require_args(args, 2, 3)?;
    let _ = interp;
    let first = arg_required(args, 0)?;
    let second = arg_required(args, 1)?;
    if matches!(first, Value::Null) || matches!(second, Value::Null) {
        return Ok(Value::Null);
    }
    let a = to_text(first)?;
    let b = to_text(second)?;
    let text_compare = compare_mode_from_value(args.get(2), default_compare)?;
    let ordering = if text_compare {
        a.to_lowercase().cmp(&b.to_lowercase())
    } else {
        a.cmp(&b)
    };
    let result = match ordering {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    };
    Ok(Value::Long(result))
}

pub(super) fn proper_case(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut start_word = true;
    for ch in text.chars() {
        if ch.is_alphabetic() {
            if start_word {
                result.extend(ch.to_uppercase());
                start_word = false;
            } else {
                result.extend(ch.to_lowercase());
            }
        } else {
            result.push(ch);
            start_word = true;
        }
    }
    result
}
