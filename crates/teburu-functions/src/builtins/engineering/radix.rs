use super::{
    CallArg, ExcelError, FunctionContext, FunctionResult, Locale, Value, arg_raw, arg_value,
    coerce_to_number, excel_from, finite_value, is_missing_slot, trunc_i64,
};

fn radix_invalid() -> ExcelError {
    ExcelError::Num
}

fn parse_base_text(value: &Value, radix: u32, max_len: usize) -> Result<u64, ExcelError> {
    let text = match value {
        Value::Error(error) => return Err(*error),
        Value::Number(number) => {
            if !number.is_finite()
                || *number < 0.0
                || number.fract() != 0.0
                || *number > 9_007_199_254_740_992.0
            {
                return Err(radix_invalid());
            }
            format!("{}", *number as u64)
        }
        Value::Text(text) => text.trim().to_owned(),
        Value::Bool(_) => return Err(ExcelError::Value),
        Value::Array(_)
        | Value::Reference(_)
        | Value::Lambda(_)
        | Value::Missing
        | Value::Empty => {
            return Err(ExcelError::Value);
        }
    };
    if text.is_empty() || text.chars().count() > max_len {
        return Err(radix_invalid());
    }
    let mut value: u64 = 0;
    for ch in text.chars() {
        let digit = ch.to_digit(radix).ok_or_else(radix_invalid)?;
        value = value
            .checked_mul(u64::from(radix))
            .and_then(|value| value.checked_add(u64::from(digit)))
            .ok_or_else(radix_invalid)?;
    }
    Ok(value)
}

fn signed_from_bits(value: u64, bits: u32) -> i64 {
    let sign = 1u64 << (bits - 1);
    if value & sign != 0 {
        let mask = (1u64 << bits) - 1;
        let magnitude = ((!value) & mask) + 1;
        -i64::try_from(magnitude).unwrap_or(i64::MAX)
    } else {
        i64::try_from(value).unwrap_or(i64::MAX)
    }
}

fn signed_bits_value(value: i64, bits: u32) -> u64 {
    if value >= 0 {
        value as u64
    } else {
        let mask = (1u64 << bits) - 1;
        (value as u64) & mask
    }
}

fn parse_decimal_arg(value: &Value, locale: &Locale) -> Result<i64, ExcelError> {
    let number = match value {
        Value::Error(error) => return Err(*error),
        Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => return Err(ExcelError::Value),
        other => coerce_to_number(other, locale)?,
    };
    if !number.is_finite() {
        return Err(ExcelError::Num);
    }
    let truncated = number.trunc();
    if truncated < i64::MIN as f64 || truncated > i64::MAX as f64 {
        return Err(ExcelError::Num);
    }
    Ok(truncated as i64)
}

fn parse_places(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> Result<Option<usize>, ExcelError> {
    if is_missing_slot(args, index) {
        return Ok(None);
    }
    let raw = arg_value(ctx, args, index).map_err(|error| match error {
        teburu_calc::error::FunctionError::Excel(error) => error,
        teburu_calc::error::FunctionError::Eval(_) => ExcelError::Num,
    })?;
    let locale = ctx.locale().clone();
    let raw = match raw {
        Value::Reference(reference) => {
            let array = ctx
                .reference_to_array(&reference)
                .map_err(|_| ExcelError::Value)?;
            array.get(0, 0).cloned().unwrap_or(Value::Empty)
        }
        other => other,
    };
    let number = coerce_to_number(&raw, &locale)?;
    let Some(places) = trunc_i64(number) else {
        return Err(ExcelError::Num);
    };
    if !(1..=10).contains(&places) {
        return Err(ExcelError::Num);
    }
    Ok(Some(places as usize))
}

fn format_radix(mut value: u64, radix: u32) -> String {
    const DIGITS: &[u8] = b"0123456789ABCDEF";
    if value == 0 {
        return "0".to_owned();
    }
    let mut chars = Vec::new();
    while value > 0 {
        let digit = (value % u64::from(radix)) as usize;
        chars.push(DIGITS[digit.min(15)] as char);
        value /= u64::from(radix);
    }
    chars.reverse();
    chars.into_iter().collect()
}

fn format_base_result(
    value: i64,
    radix: u32,
    bits: u32,
    places: Option<usize>,
) -> Result<Value, ExcelError> {
    if value < 0 {
        let masked = signed_bits_value(value, bits);
        let text = format_radix(masked, radix);
        let width = match radix {
            2 | 8 | 16 => 10,
            _ => return Err(ExcelError::Num),
        };
        let padded = format!("{text:0>width$}");
        return Ok(Value::Text(padded));
    }
    let text = format_radix(value as u64, radix);
    if let Some(places) = places {
        if text.len() > places {
            return Err(ExcelError::Num);
        }
        Ok(Value::Text(format!("{text:0>places$}")))
    } else {
        Ok(Value::Text(text))
    }
}

fn parsed_base_signed(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    radix: u32,
    bits: u32,
) -> Result<i64, ExcelError> {
    let raw = arg_raw(ctx, args, 0).map_err(|error| match error {
        teburu_calc::error::FunctionError::Excel(error) => error,
        teburu_calc::error::FunctionError::Eval(_) => ExcelError::Num,
    })?;
    let raw = match raw {
        Value::Reference(reference) => {
            let array = ctx
                .reference_to_array(&reference)
                .map_err(|_| ExcelError::Value)?;
            array.get(0, 0).cloned().unwrap_or(Value::Empty)
        }
        other => other,
    };
    let value = parse_base_text(&raw, radix, 10)?;
    Ok(signed_from_bits(value, bits))
}

pub(super) fn fn_bin2dec(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    excel_from(parsed_base_signed(ctx, args, 2, 10).and_then(|value| finite_value(value as f64)))
}

fn base_convert_to(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    from_radix: u32,
    from_bits: u32,
    to_radix: u32,
    to_bits: u32,
) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let value = parsed_base_signed(ctx, args, from_radix, from_bits)?;
        let min = -(1i64 << (to_bits - 1));
        let max = (1i64 << (to_bits - 1)) - 1;
        if value < min || value > max {
            return Err(ExcelError::Num);
        }
        let places = parse_places(ctx, args, 1)?;
        format_base_result(value, to_radix, to_bits, places)
    })();
    excel_from(result)
}

pub(super) fn fn_bin2hex(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    base_convert_to(ctx, args, 2, 10, 16, 40)
}

pub(super) fn fn_bin2oct(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    base_convert_to(ctx, args, 2, 10, 8, 30)
}

fn decimal_to_base(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    radix: u32,
    bits: u32,
) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let raw = arg_raw(ctx, args, 0).map_err(|error| match error {
            teburu_calc::error::FunctionError::Excel(error) => error,
            teburu_calc::error::FunctionError::Eval(_) => ExcelError::Num,
        })?;
        let raw = match raw {
            Value::Reference(reference) => {
                let array = ctx
                    .reference_to_array(&reference)
                    .map_err(|_| ExcelError::Value)?;
                array.get(0, 0).cloned().unwrap_or(Value::Empty)
            }
            other => other,
        };
        let locale = ctx.locale().clone();
        let value = parse_decimal_arg(&raw, &locale)?;
        let min = -(1i64 << (bits - 1));
        let max = (1i64 << (bits - 1)) - 1;
        if value < min || value > max {
            return Err(ExcelError::Num);
        }
        let places = parse_places(ctx, args, 1)?;
        format_base_result(value, radix, bits, places)
    })();
    excel_from(result)
}

pub(super) fn fn_dec2bin(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    decimal_to_base(ctx, args, 2, 10)
}

pub(super) fn fn_dec2hex(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    decimal_to_base(ctx, args, 16, 40)
}

pub(super) fn fn_dec2oct(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    decimal_to_base(ctx, args, 8, 30)
}

pub(super) fn fn_hex2bin(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    base_convert_to(ctx, args, 16, 40, 2, 10)
}

pub(super) fn fn_hex2dec(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    excel_from(parsed_base_signed(ctx, args, 16, 40).and_then(|value| finite_value(value as f64)))
}

pub(super) fn fn_hex2oct(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    base_convert_to(ctx, args, 16, 40, 8, 30)
}

pub(super) fn fn_oct2bin(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    base_convert_to(ctx, args, 8, 30, 2, 10)
}

pub(super) fn fn_oct2dec(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    excel_from(parsed_base_signed(ctx, args, 8, 30).and_then(|value| finite_value(value as f64)))
}

pub(super) fn fn_oct2hex(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    base_convert_to(ctx, args, 8, 30, 16, 40)
}
