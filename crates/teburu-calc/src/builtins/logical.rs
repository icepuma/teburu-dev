//! Logical and information pilot functions.

use std::cmp::Ordering;

use teburu_core::value::ExcelError;

use crate::coerce::coerce_to_bool;
use crate::error::FunctionResult;
use crate::operators::compare_values;
use crate::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use crate::value::Value;

use super::{
    arg_raw, arg_value, is_missing_slot, lift_unary, meta, reference_populated_values,
    register_native,
};

pub(crate) fn register(registry: &mut FunctionRegistry) -> Result<(), RegistryError> {
    let cat = FunctionCategory::Logical;
    let info = FunctionCategory::Information;
    register_native(
        registry,
        meta("IF", 2, Some(3), cat)
            .with_arg_mode(ArgMode::Lazy)
            .with_array_behavior(ArrayBehavior::Scalar),
        "IF",
        fn_if,
    )?;
    register_native(
        registry,
        meta("IFERROR", 2, Some(2), cat)
            .with_arg_mode(ArgMode::Lazy)
            .with_array_behavior(ArrayBehavior::Scalar),
        "IFERROR",
        fn_iferror,
    )?;
    register_native(
        registry,
        meta("IFNA", 2, Some(2), cat)
            .with_arg_mode(ArgMode::Lazy)
            .with_array_behavior(ArrayBehavior::Scalar),
        "IFNA",
        fn_ifna,
    )?;
    register_native(
        registry,
        meta("IFS", 2, None, cat)
            .with_arg_mode(ArgMode::Lazy)
            .with_array_behavior(ArrayBehavior::Scalar),
        "IFS",
        fn_ifs,
    )?;
    register_native(
        registry,
        meta("SWITCH", 3, None, cat)
            .with_arg_mode(ArgMode::Lazy)
            .with_array_behavior(ArrayBehavior::Scalar),
        "SWITCH",
        fn_switch,
    )?;
    register_native(
        registry,
        meta("AND", 1, None, cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "AND",
        fn_and,
    )?;
    register_native(
        registry,
        meta("OR", 1, None, cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "OR",
        fn_or,
    )?;
    register_native(
        registry,
        meta("XOR", 1, None, cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "XOR",
        fn_xor,
    )?;
    register_native(
        registry,
        meta("NOT", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "NOT",
        fn_not,
    )?;
    register_native(
        registry,
        meta("ISBLANK", 1, Some(1), info).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ISBLANK",
        fn_isblank,
    )?;
    register_native(
        registry,
        meta("ISERROR", 1, Some(1), info).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ISERROR",
        fn_iserror,
    )?;
    register_native(
        registry,
        meta("ISERR", 1, Some(1), info).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ISERR",
        fn_iserr,
    )?;
    register_native(
        registry,
        meta("ISNA", 1, Some(1), info).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ISNA",
        fn_isna,
    )?;
    register_native(
        registry,
        meta("ISNUMBER", 1, Some(1), info).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ISNUMBER",
        fn_isnumber,
    )?;
    register_native(
        registry,
        meta("ISTEXT", 1, Some(1), info).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ISTEXT",
        fn_istext,
    )?;
    register_native(
        registry,
        meta("ISLOGICAL", 1, Some(1), info).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ISLOGICAL",
        fn_islogical,
    )?;
    register_native(
        registry,
        meta("ISREF", 1, Some(1), info).with_arg_mode(ArgMode::Reference),
        "ISREF",
        fn_isref,
    )?;
    register_native(
        registry,
        meta("ISFORMULA", 1, Some(1), info).with_arg_mode(ArgMode::Reference),
        "ISFORMULA",
        fn_isformula,
    )?;
    register_native(registry, meta("TYPE", 1, Some(1), info), "TYPE", fn_type)?;
    register_native(
        registry,
        meta("ERROR.TYPE", 1, Some(1), info),
        "ERROR.TYPE",
        fn_error_type,
    )?;
    register_native(registry, meta("NA", 0, Some(0), info), "NA", fn_na)?;
    register_native(
        registry,
        meta("N", 1, Some(1), info).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "N",
        fn_n,
    )?;
    register_native(registry, meta("TRUE", 0, Some(0), cat), "TRUE", fn_true)?;
    register_native(registry, meta("FALSE", 0, Some(0), cat), "FALSE", fn_false)?;
    register_native(
        registry,
        meta("ISOMITTED", 1, Some(1), info).with_arg_mode(ArgMode::Lazy),
        "ISOMITTED",
        fn_isomitted,
    )?;
    Ok(())
}

fn branch_value(value: Value) -> Value {
    if matches!(value, Value::Missing) {
        Value::Number(0.0)
    } else {
        value
    }
}

fn eval_branch(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<Value> {
    if is_missing_slot(args, index) {
        return Ok(Value::Number(0.0));
    }
    let value = match args.get(index) {
        Some(arg) => ctx.evaluate(arg)?,
        None => Value::Missing,
    };
    Ok(branch_value(value))
}

fn fn_if(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let condition_value = arg_value(ctx, args, 0)?;
    let condition = coerce_to_bool(&condition_value)?;
    if condition {
        eval_branch(ctx, args, 1)
    } else if is_missing_slot(args, 2) {
        Ok(Value::Bool(false))
    } else {
        eval_branch(ctx, args, 2)
    }
}

fn fn_iferror(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    if value.is_error() {
        eval_branch(ctx, args, 1)
    } else {
        Ok(value)
    }
}

fn fn_ifna(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    if matches!(value, Value::Error(ExcelError::Na)) {
        eval_branch(ctx, args, 1)
    } else {
        Ok(value)
    }
}

fn fn_ifs(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    if args.is_empty() || !args.len().is_multiple_of(2) {
        return Err(ExcelError::Value.into());
    }
    let mut index = 0usize;
    while index < args.len() {
        let condition_value = arg_value(ctx, args, index)?;
        let condition = coerce_to_bool(&condition_value)?;
        if condition {
            return eval_branch(ctx, args, index + 1);
        }
        index += 2;
    }
    Err(ExcelError::Na.into())
}

fn fn_switch(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    if args.len() < 3 {
        return Err(ExcelError::Value.into());
    }
    let expression = arg_value(ctx, args, 0)?;
    if let Value::Error(error) = expression {
        return Err(error.into());
    }
    let mut index = 1usize;
    while index + 1 < args.len() {
        let candidate = arg_value(ctx, args, index)?;
        let ordering = compare_values(&expression, &candidate)?;
        if ordering == Ordering::Equal {
            return eval_branch(ctx, args, index + 1);
        }
        index += 2;
    }
    if index < args.len() {
        eval_branch(ctx, args, index)
    } else {
        Err(ExcelError::Na.into())
    }
}

fn collect_logicals(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Vec<bool>> {
    let mut logicals = Vec::new();
    for index in 0..args.len() {
        if is_missing_slot(args, index) {
            continue;
        }
        let value = arg_raw(ctx, args, index)?;
        match &value {
            Value::Reference(reference) => {
                let values = reference_populated_values(ctx, reference)?;
                for cell in values {
                    match cell {
                        Value::Error(error) => return Err(error.into()),
                        Value::Bool(boolean) => logicals.push(boolean),
                        Value::Number(number) => logicals.push(number != 0.0),
                        Value::Empty | Value::Text(_) => {}
                        _ => {}
                    }
                }
            }
            Value::Array(array) => {
                for cell in array.values() {
                    match cell {
                        Value::Error(error) => return Err((*error).into()),
                        Value::Bool(boolean) => logicals.push(*boolean),
                        Value::Number(number) => logicals.push(*number != 0.0),
                        Value::Empty | Value::Text(_) => {}
                        _ => {}
                    }
                }
            }
            Value::Empty => {}
            Value::Bool(boolean) => logicals.push(*boolean),
            Value::Number(number) => logicals.push(*number != 0.0),
            Value::Text(_) => logicals.push(coerce_to_bool(&value)?),
            Value::Error(error) => return Err((*error).into()),
            Value::Missing | Value::Lambda(_) => {}
        }
    }
    if logicals.is_empty() {
        return Err(ExcelError::Value.into());
    }
    Ok(logicals)
}

fn fn_and(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let logicals = collect_logicals(ctx, args)?;
    Ok(Value::Bool(logicals.into_iter().all(|value| value)))
}

fn fn_or(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let logicals = collect_logicals(ctx, args)?;
    Ok(Value::Bool(logicals.into_iter().any(|value| value)))
}

fn fn_xor(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let logicals = collect_logicals(ctx, args)?;
    let true_count = logicals.into_iter().filter(|value| *value).count();
    Ok(Value::Bool(true_count % 2 == 1))
}

fn fn_not(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_bool(other) {
            Ok(boolean) => Value::Bool(!boolean),
            Err(error) => Value::Error(error),
        },
    })
}

fn fn_isblank(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary(ctx, value, |value| {
        Value::Bool(matches!(value, Value::Empty))
    })
}

fn fn_iserror(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary(ctx, value, |value| Value::Bool(value.is_error()))
}

fn fn_iserr(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary(ctx, value, |value| {
        Value::Bool(matches!(value, Value::Error(error) if *error != ExcelError::Na))
    })
}

fn fn_isna(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary(ctx, value, |value| {
        Value::Bool(matches!(value, Value::Error(ExcelError::Na)))
    })
}

fn fn_isnumber(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary(ctx, value, |value| {
        Value::Bool(matches!(value, Value::Number(_)))
    })
}

fn fn_istext(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary(ctx, value, |value| {
        Value::Bool(matches!(value, Value::Text(_)))
    })
}

fn fn_islogical(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary(ctx, value, |value| {
        Value::Bool(matches!(value, Value::Bool(_)))
    })
}

fn fn_isref(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_raw(ctx, args, 0)?;
    Ok(Value::Bool(matches!(value, Value::Reference(_))))
}

fn fn_isformula(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_raw(ctx, args, 0)?;
    match value {
        Value::Reference(reference) => {
            let Some(area) = reference.single_area() else {
                return Err(ExcelError::Value.into());
            };
            if !area.is_single_cell() {
                return Err(ExcelError::Value.into());
            }
            let addr = area.top_left();
            Ok(Value::Bool(ctx.is_formula_cell(&area.sheet_id, addr)))
        }
        Value::Error(error) => Err(error.into()),
        _ => Err(ExcelError::Value.into()),
    }
}

fn fn_type(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let code = match value {
        Value::Empty | Value::Missing | Value::Number(_) => 1.0,
        Value::Text(_) => 2.0,
        Value::Bool(_) => 4.0,
        Value::Error(_) => 16.0,
        Value::Array(_) => 64.0,
        Value::Lambda(_) => 128.0,
        Value::Reference(_) => 64.0,
    };
    Ok(Value::Number(code))
}

fn error_type_code(error: ExcelError) -> Option<f64> {
    let code = match error {
        ExcelError::Null => 1.0,
        ExcelError::Div0 => 2.0,
        ExcelError::Value => 3.0,
        ExcelError::Ref => 4.0,
        ExcelError::Name => 5.0,
        ExcelError::Num => 6.0,
        ExcelError::Na => 7.0,
        ExcelError::GettingData => 8.0,
        ExcelError::Spill => 9.0,
        ExcelError::Calc => 10.0,
        ExcelError::Connect => 11.0,
        ExcelError::Blocked => 12.0,
        ExcelError::Unknown => 13.0,
        ExcelError::Field => 14.0,
        ExcelError::Busy => 15.0,
        ExcelError::Python => 16.0,
    };
    Some(code)
}

fn fn_error_type(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    match value {
        Value::Error(error) => match error_type_code(error) {
            Some(code) => Ok(Value::Number(code)),
            None => Ok(Value::Error(ExcelError::Na)),
        },
        _ => Ok(Value::Error(ExcelError::Na)),
    }
}

fn fn_na(_ctx: &mut dyn FunctionContext, _args: &[CallArg<'_>]) -> FunctionResult<Value> {
    Ok(Value::Error(ExcelError::Na))
}

fn fn_n(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary(ctx, value, |value| match value {
        Value::Number(number) => Value::Number(*number),
        Value::Bool(boolean) => Value::Number(if *boolean { 1.0 } else { 0.0 }),
        Value::Text(_) | Value::Empty | Value::Missing => Value::Number(0.0),
        Value::Error(error) => Value::Error(*error),
        Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => Value::Error(ExcelError::Value),
    })
}

fn fn_true(_ctx: &mut dyn FunctionContext, _args: &[CallArg<'_>]) -> FunctionResult<Value> {
    Ok(Value::Bool(true))
}

fn fn_false(_ctx: &mut dyn FunctionContext, _args: &[CallArg<'_>]) -> FunctionResult<Value> {
    Ok(Value::Bool(false))
}

fn fn_isomitted(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let Some(arg) = args.first() else {
        return Ok(Value::Bool(true));
    };
    if matches!(arg, CallArg::Missing) {
        return Ok(Value::Bool(true));
    }
    let value = ctx.evaluate(arg)?;
    Ok(Value::Bool(matches!(value, Value::Missing)))
}
