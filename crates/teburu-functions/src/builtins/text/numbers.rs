use super::{
    CallArg, ExcelError, FunctionContext, FunctionResult, Locale, Value, arg_bool_or,
    arg_number_or, arg_text, arg_value, coerce_to_number, coerce_to_text, format_value_code,
    lift_unary_with_fuel, number_value, parse_number_text_with_separators, read_separator,
};

pub(super) fn fn_text(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    if let Value::Error(error) = value {
        return Err(error.into());
    }
    let code = arg_text(ctx, args, 1)?;
    let count = match &value {
        Value::Array(array) => array.len() as u64,
        _ => 1,
    };
    let step_cost = if code.contains('/') { 32 } else { 1 };
    ctx.consume_fuel(count.saturating_mul(step_cost))?;
    let locale = ctx.locale().clone();
    let date_system = ctx.date_system();
    lift_unary_with_fuel(ctx, value, |value| {
        if let Value::Error(error) = value {
            return Value::Error(*error);
        }
        match format_value_code(value, &code, &locale, date_system) {
            Ok(text) => Value::Text(text),
            Err(error) => Value::Error(error.excel_error()),
        }
    })
}

pub(super) fn fn_dollar(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let decimals = arg_number_or(ctx, args, 1, 2.0)?;
    if !decimals.is_finite() {
        return Err(ExcelError::Value.into());
    }
    let decimals = decimals.trunc();
    let locale = ctx.locale().clone();
    let symbol = locale.currency_symbol();
    let date_system = ctx.date_system();
    lift_unary_with_fuel(ctx, value, |value| {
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

pub(super) fn fn_fixed(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let decimals = arg_number_or(ctx, args, 1, 2.0)?;
    let no_commas = arg_bool_or(ctx, args, 2, false)?;
    if !decimals.is_finite() {
        return Err(ExcelError::Value.into());
    }
    let decimals = decimals.trunc();
    let locale = ctx.locale().clone();
    let date_system = ctx.date_system();
    lift_unary_with_fuel(ctx, value, |value| {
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

pub(super) fn fn_numbervalue(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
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
    lift_unary_with_fuel(ctx, value, |value| {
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
