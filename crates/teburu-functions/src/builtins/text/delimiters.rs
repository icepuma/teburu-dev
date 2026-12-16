use super::{
    CallArg, ExcelError, FunctionContext, FunctionResult, Value, arg_bool_or, arg_number_or,
    arg_raw, arg_text, arg_value, coerce_to_text, format_number_general, is_missing_slot,
    value_to_array,
};

pub(super) fn read_separator(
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

pub(super) fn fn_textsplit(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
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

pub(super) fn split_text(
    text: &str,
    delimiters: &[String],
    ignore_empty: bool,
    case_insensitive: bool,
) -> Vec<String> {
    let mut result = Vec::new();
    let mut remaining = text;
    loop {
        let found = find_next_delimiter(remaining, delimiters, case_insensitive);
        if let Some((position, length)) = found {
            let piece = &remaining[..position];
            if !ignore_empty || !piece.is_empty() {
                result.push(piece.to_owned());
            }
            remaining = &remaining[position + length..];
        } else {
            if !ignore_empty || !remaining.is_empty() {
                result.push(remaining.to_owned());
            }
            break;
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

pub(super) fn fn_textbefore(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    before_or_after(ctx, args, true)
}

pub(super) fn fn_textafter(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    before_or_after(ctx, args, false)
}

fn before_or_after(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    before: bool,
) -> FunctionResult<Value> {
    let text = arg_text(ctx, args, 0)?;
    let delimiters = delimiter_list(ctx, args, 1)?;
    if delimiters.is_empty() || delimiters.iter().any(std::string::String::is_empty) {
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
    if let Some((position, length)) = selected {
        if before {
            Ok(Value::Text(text[..position].to_owned()))
        } else {
            Ok(Value::Text(text[position + length..].to_owned()))
        }
    } else {
        if match_end && instance > 0 && usize::try_from(instance).is_ok_and(|i| i == count + 1) {
            return if before {
                Ok(Value::Text(text))
            } else {
                Ok(Value::Text(String::new()))
            };
        }
        Ok(not_found)
    }
}

pub(super) fn delimiter_positions_multi(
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

pub(super) fn fn_valuetotext(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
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

pub(super) fn fn_arraytotext(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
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
