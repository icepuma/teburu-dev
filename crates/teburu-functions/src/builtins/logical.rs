//! Logical and information pilot functions.

use std::cmp::Ordering;

use teburu_core::address::CellRef;
use teburu_core::value::ExcelError;

use teburu_calc::coerce::{coerce_to_bool, coerce_to_number};
use teburu_calc::error::FunctionResult;
use teburu_calc::operators::compare_values;
use teburu_calc::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use teburu_calc::value::{Array, Value};

use super::{meta, register_native, volatile_metadata};
use teburu_calc::helpers::{
    arg_raw, arg_text, arg_value, is_missing_slot, lift_unary_with_fuel, reference_populated_values,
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
    register_native(
        registry,
        meta("ISEVEN", 1, Some(1), info).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ISEVEN",
        fn_iseven,
    )?;
    register_native(
        registry,
        meta("ISODD", 1, Some(1), info).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ISODD",
        fn_isodd,
    )?;
    register_native(
        registry,
        meta("ISNONTEXT", 1, Some(1), info).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ISNONTEXT",
        fn_isnontext,
    )?;
    register_native(
        registry,
        meta("CELL", 1, Some(2), info)
            .with_arg_mode(ArgMode::Reference)
            .with_volatility(teburu_calc::registry::Volatility::Volatile)
            .with_capability("environment"),
        "CELL",
        fn_cell,
    )?;
    register_native(
        registry,
        volatile_metadata("INFO", 1, Some(1), info).with_capability("environment"),
        "INFO",
        fn_info,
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

fn eval_if_array(
    ctx: &mut dyn FunctionContext,
    cond_arr: &Array,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let mut need_true = false;
    let mut need_false = false;
    for item in cond_arr.values() {
        match coerce_to_bool(item) {
            Ok(true) => need_true = true,
            Ok(false) => need_false = true,
            Err(_) => {}
        }
        if need_true && need_false {
            break;
        }
    }
    let then_val = if need_true {
        if is_missing_slot(args, 1) {
            Some(Value::Number(0.0))
        } else {
            Some(branch_value(arg_value(ctx, args, 1)?))
        }
    } else {
        None
    };
    let else_val = if need_false {
        if args.len() < 3 {
            Some(Value::Bool(false))
        } else if is_missing_slot(args, 2) {
            Some(Value::Number(0.0))
        } else {
            Some(branch_value(arg_value(ctx, args, 2)?))
        }
    } else {
        None
    };
    let then_arr = then_val.as_ref().and_then(Value::as_array);
    let else_arr = else_val.as_ref().and_then(Value::as_array);
    let rows = cond_arr
        .rows()
        .max(then_arr.map_or(1, Array::rows))
        .max(else_arr.map_or(1, Array::rows));
    let cols = cond_arr
        .cols()
        .max(then_arr.map_or(1, Array::cols))
        .max(else_arr.map_or(1, Array::cols));
    let cells = (rows as u64).saturating_mul(cols as u64);
    if cells > ctx.max_array_cells() {
        return Err(teburu_calc::error::EvalError::ArrayLimitExceeded {
            cells,
            limit: ctx.max_array_cells(),
        }
        .into());
    }
    ctx.consume_fuel(cells)?;
    let pick = |val: Option<&Value>, arr: Option<&Array>, row: usize, col: usize| -> Value {
        let Some(val) = val else {
            return Value::Error(ExcelError::Na);
        };
        match arr {
            None => val.clone(),
            Some(array) => {
                let r = if array.rows() == 1 { 0 } else { row };
                let c = if array.cols() == 1 { 0 } else { col };
                array
                    .get(r, c)
                    .cloned()
                    .unwrap_or(Value::Error(ExcelError::Na))
            }
        }
    };
    let mut out = Vec::with_capacity(rows.saturating_mul(cols));
    for row in 0..rows {
        for col in 0..cols {
            let cr = if cond_arr.rows() == 1 { 0 } else { row };
            let cc = if cond_arr.cols() == 1 { 0 } else { col };
            let Some(cond_item) = cond_arr.get(cr, cc) else {
                out.push(Value::Error(ExcelError::Na));
                continue;
            };
            match coerce_to_bool(cond_item) {
                Ok(true) => out.push(pick(then_val.as_ref(), then_arr, row, col)),
                Ok(false) => out.push(pick(else_val.as_ref(), else_arr, row, col)),
                Err(error) => out.push(Value::Error(error)),
            }
        }
    }
    Ok(Value::Array(ctx.make_array(rows, cols, out)?))
}

fn eval_error_fallback_array(
    ctx: &mut dyn FunctionContext,
    val_arr: Array,
    args: &[CallArg<'_>],
    only_na: bool,
) -> FunctionResult<Value> {
    let matches_err = |item: &Value| {
        if only_na {
            matches!(item, Value::Error(ExcelError::Na))
        } else {
            item.is_error()
        }
    };
    if !val_arr.values().iter().any(matches_err) {
        return Ok(Value::Array(val_arr));
    }
    let fb_val = if is_missing_slot(args, 1) {
        Value::Number(0.0)
    } else {
        branch_value(arg_value(ctx, args, 1)?)
    };
    let fb_arr = fb_val.as_array();
    let rows = val_arr.rows().max(fb_arr.map_or(1, Array::rows));
    let cols = val_arr.cols().max(fb_arr.map_or(1, Array::cols));
    let cells = (rows as u64).saturating_mul(cols as u64);
    if cells > ctx.max_array_cells() {
        return Err(teburu_calc::error::EvalError::ArrayLimitExceeded {
            cells,
            limit: ctx.max_array_cells(),
        }
        .into());
    }
    ctx.consume_fuel(cells)?;
    let mut out = Vec::with_capacity(rows.saturating_mul(cols));
    for row in 0..rows {
        for col in 0..cols {
            let vr = if val_arr.rows() == 1 { 0 } else { row };
            let vc = if val_arr.cols() == 1 { 0 } else { col };
            let Some(item) = val_arr.get(vr, vc) else {
                out.push(Value::Error(ExcelError::Na));
                continue;
            };
            if matches_err(item) {
                let replacement = match fb_arr {
                    None => fb_val.clone(),
                    Some(array) => {
                        let fr = if array.rows() == 1 { 0 } else { row };
                        let fc = if array.cols() == 1 { 0 } else { col };
                        array
                            .get(fr, fc)
                            .cloned()
                            .unwrap_or(Value::Error(ExcelError::Na))
                    }
                };
                out.push(replacement);
            } else {
                out.push(item.clone());
            }
        }
    }
    Ok(Value::Array(ctx.make_array(rows, cols, out)?))
}

fn fn_if(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let condition_value = arg_value(ctx, args, 0)?;
    if let Value::Array(cond_arr) = condition_value {
        return eval_if_array(ctx, &cond_arr, args);
    }
    let condition = coerce_to_bool(&condition_value)?;
    if condition {
        eval_branch(ctx, args, 1)
    } else if args.len() < 3 {
        Ok(Value::Bool(false))
    } else {
        eval_branch(ctx, args, 2)
    }
}

fn fn_iferror(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    match value {
        Value::Array(arr) => eval_error_fallback_array(ctx, arr, args, false),
        other if other.is_error() => eval_branch(ctx, args, 1),
        other => Ok(other),
    }
}

fn fn_ifna(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    match value {
        Value::Array(arr) => eval_error_fallback_array(ctx, arr, args, true),
        Value::Error(ExcelError::Na) => eval_branch(ctx, args, 1),
        other => Ok(other),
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

fn fold_logicals(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    mut acc: bool,
    step: impl Fn(bool, bool) -> bool,
) -> FunctionResult<bool> {
    let mut seen = false;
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
                        Value::Bool(boolean) => {
                            seen = true;
                            acc = step(acc, boolean);
                        }
                        Value::Number(number) => {
                            seen = true;
                            acc = step(acc, number != 0.0);
                        }
                        _ => {}
                    }
                }
            }
            Value::Array(array) => {
                for cell in array.values() {
                    match cell {
                        Value::Error(error) => return Err((*error).into()),
                        Value::Bool(boolean) => {
                            seen = true;
                            acc = step(acc, *boolean);
                        }
                        Value::Number(number) => {
                            seen = true;
                            acc = step(acc, *number != 0.0);
                        }
                        _ => {}
                    }
                }
            }
            Value::Empty | Value::Missing | Value::Lambda(_) => {}
            Value::Bool(boolean) => {
                seen = true;
                acc = step(acc, *boolean);
            }
            Value::Number(number) => {
                seen = true;
                acc = step(acc, *number != 0.0);
            }
            Value::Text(_) => {
                seen = true;
                acc = step(acc, coerce_to_bool(&value)?);
            }
            Value::Error(error) => return Err((*error).into()),
        }
    }
    if !seen {
        return Err(ExcelError::Value.into());
    }
    Ok(acc)
}

fn fn_and(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    fold_logicals(ctx, args, true, |acc, v| acc && v).map(Value::Bool)
}

fn fn_or(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    fold_logicals(ctx, args, false, |acc, v| acc || v).map(Value::Bool)
}

fn fn_xor(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    fold_logicals(ctx, args, false, |acc, v| acc ^ v).map(Value::Bool)
}

fn fn_not(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary_with_fuel(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_bool(other) {
            Ok(boolean) => Value::Bool(!boolean),
            Err(error) => Value::Error(error),
        },
    })
}

fn fn_isblank(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary_with_fuel(ctx, value, |value| {
        Value::Bool(matches!(value, Value::Empty))
    })
}

fn fn_iserror(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary_with_fuel(ctx, value, |value| Value::Bool(value.is_error()))
}

fn fn_iserr(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary_with_fuel(ctx, value, |value| {
        Value::Bool(matches!(value, Value::Error(error) if *error != ExcelError::Na))
    })
}

fn fn_isna(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary_with_fuel(ctx, value, |value| {
        Value::Bool(matches!(value, Value::Error(ExcelError::Na)))
    })
}

fn fn_isnumber(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary_with_fuel(ctx, value, |value| {
        Value::Bool(matches!(value, Value::Number(_)))
    })
}

fn fn_istext(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary_with_fuel(ctx, value, |value| {
        Value::Bool(matches!(value, Value::Text(_)))
    })
}

fn fn_islogical(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary_with_fuel(ctx, value, |value| {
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
        Value::Array(_) | Value::Reference(_) => 64.0,
        Value::Lambda(_) => 128.0,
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
    lift_unary_with_fuel(ctx, value, |value| match value {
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

fn parity_boolean(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    want_even: bool,
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary_with_fuel(ctx, value, move |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => {
                let truncated = number.trunc();
                let is_even = truncated % 2.0 == 0.0;
                Value::Bool(if want_even { is_even } else { !is_even })
            }
            Err(error) => Value::Error(error),
        },
    })
}

fn fn_iseven(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    parity_boolean(ctx, args, true)
}

fn fn_isodd(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    parity_boolean(ctx, args, false)
}

fn fn_isnontext(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary_with_fuel(ctx, value, |value| {
        Value::Bool(!matches!(value, Value::Text(_)))
    })
}

fn cell_top_left(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Option<(teburu_core::ids::SheetId, teburu_core::address::CellAddr)>> {
    if is_missing_slot(args, 1) {
        let Some(addr) = ctx.current_address() else {
            return Ok(None);
        };
        return Ok(Some((ctx.current_sheet_id().clone(), addr)));
    }
    let raw = arg_raw(ctx, args, 1)?;
    match raw {
        Value::Error(error) => Err(error.into()),
        Value::Reference(reference) => {
            let Some(area) = reference.first_area() else {
                return Err(ExcelError::Ref.into());
            };
            Ok(Some((area.sheet_id.clone(), area.top_left())))
        }
        _ => Err(ExcelError::Value.into()),
    }
}

fn cell_scalar_value(
    ctx: &mut dyn FunctionContext,
    cell: &(teburu_core::ids::SheetId, teburu_core::address::CellAddr),
) -> FunctionResult<Value> {
    let value = ctx.cell_value(&cell.0, cell.1)?;
    Ok(match value {
        Value::Array(array) => array
            .get(0, 0)
            .cloned()
            .unwrap_or(Value::Error(ExcelError::Value)),
        other => other,
    })
}

fn fn_cell(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let info = arg_text(ctx, args, 0)?.to_ascii_lowercase();
    let target = cell_top_left(ctx, args)?;
    let property = || {
        let key = format!("CELL.{}", info.to_ascii_uppercase());
        target
            .as_ref()
            .and_then(|(id, addr)| {
                let sheet = ctx.workbook().sheet(id)?;
                ctx.capability(&format!("{key}.{}!{}", sheet.name().as_str(), addr.to_a1()))
            })
            .or_else(|| ctx.capability(&key))
    };
    match info.as_str() {
        "address" => match target {
            Some((_, addr)) => Ok(Value::Text(
                CellRef::with_absolute(addr, true, true).to_a1(),
            )),
            None => Err(ExcelError::Value.into()),
        },
        "col" => match target {
            Some((_, addr)) => Ok(Value::Number(f64::from(addr.col()))),
            None => Err(ExcelError::Value.into()),
        },
        "row" => match target {
            Some((_, addr)) => Ok(Value::Number(f64::from(addr.row()))),
            None => Err(ExcelError::Value.into()),
        },
        "contents" => match target {
            Some(cell) => cell_scalar_value(ctx, &cell),
            None => Err(ExcelError::Value.into()),
        },
        "type" => match target {
            Some(cell) => {
                let value = cell_scalar_value(ctx, &cell)?;
                let kind = match value {
                    Value::Empty | Value::Missing => "b",
                    Value::Text(_) => "l",
                    _ => "v",
                };
                Ok(Value::Text(kind.to_owned()))
            }
            None => Err(ExcelError::Value.into()),
        },
        "filename" => Ok(Value::Text(
            property()
                .or_else(|| ctx.capability("workbook.filename"))
                .unwrap_or_default(),
        )),
        "format" => Ok(Value::Text(property().unwrap_or_else(|| "G".into()))),
        "prefix" => Ok(Value::Text(property().unwrap_or_default())),
        "color" | "parentheses" | "protect" | "width" => {
            let default = match info.as_str() {
                "protect" => 1,
                "width" => 8,
                _ => 0,
            };
            let number = property()
                .map(|raw| raw.parse::<u32>())
                .transpose()
                .map_err(|_| ExcelError::Value)?
                .unwrap_or(default);
            if info != "width" && number > 1 {
                return Err(ExcelError::Value.into());
            }
            Ok(Value::Number(f64::from(number)))
        }
        _ => Err(ExcelError::Value.into()),
    }
}

fn info_capability(ctx: &dyn FunctionContext, key: &str) -> Option<String> {
    let upper = key.to_ascii_uppercase();
    ctx.capability(&format!("INFO.{upper}"))
        .or_else(|| ctx.capability(&format!("info.{key}")))
}

fn fn_info(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let info_type = arg_text(ctx, args, 0)?.to_ascii_lowercase();
    let default = match info_type.as_str() {
        "memavail" | "memused" | "totmem" => return Err(ExcelError::Na.into()),
        "numfile" => {
            let count = match info_capability(ctx, &info_type) {
                Some(raw) => raw.parse::<u32>().map_err(|_| ExcelError::Value)?,
                None => ctx
                    .workbook()
                    .sheets()
                    .iter()
                    .filter(|sheet| sheet.kind() == teburu_core::SheetKind::Worksheet)
                    .count() as u32,
            };
            return Ok(Value::Number(f64::from(count)));
        }
        "origin" => "$A:$A$1",
        "recalc" => match ctx.workbook().calc_settings().mode() {
            teburu_core::workbook::CalcMode::Manual => "Manual",
            _ => "Automatic",
        },
        "osversion" | "directory" | "release" | "system" => {
            return info_capability(ctx, &info_type)
                .map(Value::Text)
                .ok_or_else(|| ExcelError::Na.into());
        }
        _ => return Err(ExcelError::Value.into()),
    };
    Ok(Value::Text(
        info_capability(ctx, &info_type).unwrap_or_else(|| default.into()),
    ))
}
