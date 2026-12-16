use super::{
    CallArg, EvalError, ExcelError, FunctionContext, FunctionError, FunctionResult, Regex,
    RegexError, Value, arg_number, arg_text, is_missing_slot, trunc_i64,
};

#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as a map_err adapter over owned error values"
)]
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

pub(super) fn fn_regextest(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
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

pub(super) fn fn_regexextract(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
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

pub(super) fn fn_regexreplace(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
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
