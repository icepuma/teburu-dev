use super::{
    Interpreter, RuntimeError, Value, ValueError, VbaType, arg_optional, arg_required,
    error_number, require_args, to_i64, vba,
};

pub(super) fn convert_value(args: &[Value], ty: &VbaType) -> Result<Value, RuntimeError> {
    require_args(args, 1, 1)?;
    let value = arg_required(args, 0)?;
    Ok(value.coerce_to(ty)?)
}

pub(super) fn bool_result(
    args: &[Value],
    predicate: impl FnOnce(&Value) -> bool,
) -> Result<Value, RuntimeError> {
    require_args(args, 1, 1)?;
    Ok(Value::Bool(predicate(arg_required(args, 0)?)))
}

pub(super) fn bound_function(args: &[Value], lower: bool) -> Result<Value, RuntimeError> {
    require_args(args, 1, 2)?;
    let array_value = arg_required(args, 0)?;
    let array = match array_value {
        Value::Array(array) => array.borrow(),
        _ => {
            return Err(vba(
                error_number::TYPE_MISMATCH,
                "LBound/UBound requires an array",
            ));
        }
    };
    if array.dims.is_empty() {
        return Err(vba(
            error_number::SUBSCRIPT_OUT_OF_RANGE,
            "array is not allocated",
        ));
    }
    let dimension = match arg_optional(args, 1) {
        Some(value) => to_i64(value, 1, i64::from(i32::MAX))? as usize,
        None => 1,
    };
    let bound = if lower {
        array.lower_bound(dimension)?
    } else {
        array.upper_bound(dimension)?
    };
    Ok(Value::Long(bound))
}

pub(super) fn format_radix(value: &Value, octal: bool) -> Result<String, RuntimeError> {
    if matches!(value, Value::Null) {
        return Err(ValueError::invalid_null().into());
    }
    let bits = match value {
        Value::Byte(v) => u64::from(*v),
        Value::Integer(v) => u64::from(*v as u16),
        Value::Long(v) => u64::from(*v as u32),
        Value::LongLong(v) | Value::LongPtr(v) => *v as u64,
        other => {
            let number = other.to_rounded_i64(i128::from(i64::MIN), i128::from(i64::MAX))?;
            let bits = if let Ok(value32) = i32::try_from(number) {
                u64::from(value32 as u32)
            } else {
                number as u64
            };
            if octal {
                return Ok(format!("{bits:o}"));
            }
            return Ok(format!("{bits:X}"));
        }
    };
    if octal {
        Ok(format!("{bits:o}"))
    } else {
        Ok(format!("{bits:X}"))
    }
}

pub(super) fn val_parse(text: &str) -> f64 {
    let trimmed = text.trim_start();
    if trimmed.is_empty() {
        return 0.0;
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("&h") {
        let digits: String = rest.chars().take_while(char::is_ascii_hexdigit).collect();
        return u64::from_str_radix(&digits, 16).map_or(0.0, |v| v as f64);
    }
    if let Some(rest) = lower.strip_prefix("&o") {
        let digits: String = rest
            .chars()
            .take_while(|ch| ('0'..='7').contains(ch))
            .collect();
        return u64::from_str_radix(&digits, 8).map_or(0.0, |v| v as f64);
    }
    let mut collected = String::new();
    let mut chars = trimmed.chars().peekable();
    if matches!(chars.peek(), Some('+' | '-')) {
        collected.push(chars.next().expect("peeked"));
    }
    let mut seen_dot = false;
    let mut seen_exp = false;
    while let Some(&ch) = chars.peek() {
        if ch.is_ascii_digit() {
            collected.push(ch);
            chars.next();
        } else if ch == '.' && !seen_dot && !seen_exp {
            seen_dot = true;
            collected.push(ch);
            chars.next();
        } else if (ch == 'e' || ch == 'E') && !seen_exp {
            let mut lookahead = chars.clone();
            lookahead.next();
            let next = lookahead.peek().copied();
            let valid = match next {
                Some('+' | '-') => lookahead.nth(1).is_some_and(|c| c.is_ascii_digit()),
                Some(c) => c.is_ascii_digit(),
                None => false,
            };
            if !valid {
                break;
            }
            seen_exp = true;
            collected.push('e');
            chars.next();
            if matches!(chars.peek(), Some('+' | '-')) {
                collected.push(chars.next().expect("peeked"));
            }
        } else {
            break;
        }
    }
    collected
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .unwrap_or(0.0)
}

pub(super) fn code_page_for(interp: &Interpreter) -> u16 {
    interp.host.code_page()
}

pub(super) fn encode_codepage(text: &str, codepage: u16) -> Result<Vec<u8>, RuntimeError> {
    if codepage == 65001 {
        return Ok(text.as_bytes().to_vec());
    }
    let encoding = crate::encoding::encoding_for(codepage).map_err(|_| {
        vba(
            error_number::INVALID_CALL,
            format!("unsupported code page {codepage}"),
        )
    })?;
    let (encoded, _used, had_errors) = encoding.encode(text);
    if had_errors {
        return Err(vba(
            error_number::INVALID_CALL,
            format!("text cannot be represented in code page {codepage}"),
        ));
    }
    Ok(encoded.into_owned())
}

pub(super) fn decode_codepage(bytes: &[u8], codepage: u16) -> Result<String, RuntimeError> {
    if codepage == 65001 {
        return Ok(String::from_utf8_lossy(bytes).into_owned());
    }
    let encoding = crate::encoding::encoding_for(codepage).map_err(|_| {
        vba(
            error_number::INVALID_CALL,
            format!("unsupported code page {codepage}"),
        )
    })?;
    Ok(encoding.decode(bytes).0.into_owned())
}
