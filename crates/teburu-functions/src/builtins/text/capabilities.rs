use super::{
    CallArg, CapabilityLookup, ExcelError, FunctionContext, FunctionResult, Value, arg_value,
    argument_key_from_values, coerce_to_text, format_number_code, is_missing_slot,
    lookup_capability,
};

pub(super) fn fn_formatnumber(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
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
            if let Some(address) = ctx.current_address() {
                let sheet = ctx.current_sheet_name().to_owned();
                ctx.environment_mut()
                    .prefer_number_format(&sheet, address, &code);
            }
        }
    }
    // Numeric and comparison semantics remain independent of display metadata.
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

pub(super) fn fn_detectlanguage(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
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

pub(super) fn fn_translate(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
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
