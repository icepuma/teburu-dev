//! Mathematical pilot functions.

use teburu_core::address::CellAddr;
use teburu_core::ids::SheetId;
use teburu_core::value::ExcelError;

use crate::coerce::{coerce_to_number, coerce_to_text};
use crate::error::{EvalError, FunctionError, FunctionResult};
use crate::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use crate::value::{Array, Value};

use super::{
    arg_number, arg_number_or, arg_raw, arg_value, is_missing_slot, lift_unary, meta, number_value,
    reference_aggregation_metadata, reference_populated_values, register_native, trunc_i64,
    value_to_array, volatile_metadata,
};
use crate::criteria::criteria_arg;

pub(crate) fn register(registry: &mut FunctionRegistry) -> Result<(), RegistryError> {
    let cat = FunctionCategory::Math;
    register_native(
        registry,
        reference_aggregation_metadata("SUM", 1, cat),
        "SUM",
        fn_sum,
    )?;
    register_native(
        registry,
        reference_aggregation_metadata("PRODUCT", 1, cat),
        "PRODUCT",
        fn_product,
    )?;
    register_native(
        registry,
        meta("ABS", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ABS",
        fn_abs,
    )?;
    register_native(
        registry,
        meta("SIGN", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "SIGN",
        fn_sign,
    )?;
    register_native(
        registry,
        meta("INT", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "INT",
        fn_int,
    )?;
    register_native(
        registry,
        meta("TRUNC", 1, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "TRUNC",
        fn_trunc,
    )?;
    register_native(
        registry,
        meta("MOD", 2, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "MOD",
        fn_mod,
    )?;
    register_native(
        registry,
        meta("ROUND", 2, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ROUND",
        fn_round,
    )?;
    register_native(
        registry,
        meta("ROUNDUP", 2, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ROUNDUP",
        fn_roundup,
    )?;
    register_native(
        registry,
        meta("ROUNDDOWN", 2, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ROUNDDOWN",
        fn_rounddown,
    )?;
    register_native(
        registry,
        reference_aggregation_metadata("MIN", 1, cat),
        "MIN",
        fn_min,
    )?;
    register_native(
        registry,
        reference_aggregation_metadata("MAX", 1, cat),
        "MAX",
        fn_max,
    )?;
    register_native(
        registry,
        reference_aggregation_metadata("SUMPRODUCT", 1, cat),
        "SUMPRODUCT",
        fn_sumproduct,
    )?;
    register_native(
        registry,
        meta("SUMIF", 2, Some(3), cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "SUMIF",
        fn_sumif,
    )?;
    register_native(
        registry,
        meta("SUMIFS", 3, None, cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "SUMIFS",
        fn_sumifs,
    )?;
    register_native(
        registry,
        meta("ROW", 0, Some(1), cat).with_arg_mode(ArgMode::Reference),
        "ROW",
        fn_row,
    )?;
    register_native(
        registry,
        meta("ROWS", 1, Some(1), cat).with_arg_mode(ArgMode::Reference),
        "ROWS",
        fn_rows,
    )?;
    register_native(
        registry,
        meta("COLUMN", 0, Some(1), cat).with_arg_mode(ArgMode::Reference),
        "COLUMN",
        fn_column,
    )?;
    register_native(
        registry,
        meta("COLUMNS", 1, Some(1), cat).with_arg_mode(ArgMode::Reference),
        "COLUMNS",
        fn_columns,
    )?;
    register_native(registry, meta("PI", 0, Some(0), cat), "PI", fn_pi)?;
    register_native(
        registry,
        volatile_metadata("RAND", 0, Some(0), cat),
        "RAND",
        fn_rand,
    )?;
    register_native(
        registry,
        volatile_metadata("RANDBETWEEN", 2, Some(2), cat),
        "RANDBETWEEN",
        fn_randbetween,
    )?;

    // M6 math wave: roots, logarithms, trigonometry, rounding families,
    // combinatorics, base conversions, roman numerals, and aggregate wrappers.
    register_native(
        registry,
        meta("SQRT", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "SQRT",
        fn_sqrt,
    )?;
    register_native(
        registry,
        meta("SQRTPI", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "SQRTPI",
        fn_sqrtpi,
    )?;
    register_native(
        registry,
        meta("POWER", 2, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "POWER",
        fn_power,
    )?;
    register_native(
        registry,
        meta("EXP", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "EXP",
        fn_exp,
    )?;
    register_native(
        registry,
        meta("LN", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "LN",
        fn_ln,
    )?;
    register_native(
        registry,
        meta("LOG", 1, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "LOG",
        fn_log,
    )?;
    register_native(
        registry,
        meta("LOG10", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "LOG10",
        fn_log10,
    )?;
    for (name, function) in [
        (
            "SIN",
            fn_sin as fn(&mut dyn FunctionContext, &[CallArg<'_>]) -> FunctionResult<Value>,
        ),
        ("COS", fn_cos),
        ("TAN", fn_tan),
        ("ASIN", fn_asin),
        ("ACOS", fn_acos),
        ("ATAN", fn_atan),
        ("SINH", fn_sinh),
        ("COSH", fn_cosh),
        ("TANH", fn_tanh),
        ("ASINH", fn_asinh),
        ("ACOSH", fn_acosh),
        ("ATANH", fn_atanh),
        ("DEGREES", fn_degrees),
        ("RADIANS", fn_radians),
        ("EVEN", fn_even),
        ("ODD", fn_odd),
        ("FACT", fn_fact),
        ("FACTDOUBLE", fn_factdouble),
        ("ACOT", fn_acot),
        ("ACOTH", fn_acoth),
        ("COT", fn_cot),
        ("COTH", fn_coth),
        ("CSC", fn_csc),
        ("CSCH", fn_csch),
        ("SEC", fn_sec),
        ("SECH", fn_sech),
    ] {
        register_native(
            registry,
            meta(name, 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
            name,
            function,
        )?;
    }
    register_native(
        registry,
        meta("ATAN2", 2, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ATAN2",
        fn_atan2,
    )?;
    register_native(
        registry,
        meta("CEILING", 2, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "CEILING",
        fn_ceiling,
    )?;
    register_native(
        registry,
        meta("CEILING.MATH", 1, Some(3), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "CEILING.MATH",
        fn_ceiling_math,
    )?;
    register_native(
        registry,
        meta("CEILING.PRECISE", 1, Some(2), cat)
            .with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "CEILING.PRECISE",
        fn_ceiling_precise,
    )?;
    register_native(
        registry,
        meta("ISO.CEILING", 1, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ISO.CEILING",
        fn_ceiling_precise,
    )?;
    register_native(
        registry,
        meta("FLOOR", 2, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "FLOOR",
        fn_floor,
    )?;
    register_native(
        registry,
        meta("FLOOR.MATH", 1, Some(3), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "FLOOR.MATH",
        fn_floor_math,
    )?;
    register_native(
        registry,
        meta("FLOOR.PRECISE", 1, Some(2), cat)
            .with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "FLOOR.PRECISE",
        fn_floor_precise,
    )?;
    register_native(
        registry,
        meta("MROUND", 2, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "MROUND",
        fn_mround,
    )?;
    register_native(
        registry,
        meta("QUOTIENT", 2, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "QUOTIENT",
        fn_quotient,
    )?;
    register_native(
        registry,
        meta("COMBIN", 2, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "COMBIN",
        fn_combin,
    )?;
    register_native(
        registry,
        meta("COMBINA", 2, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "COMBINA",
        fn_combina,
    )?;
    register_native(
        registry,
        meta("PERMUT", 2, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "PERMUT",
        fn_permut,
    )?;
    register_native(
        registry,
        meta("PERMUTATIONA", 2, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "PERMUTATIONA",
        fn_permutationa,
    )?;
    register_native(
        registry,
        reference_aggregation_metadata("GCD", 1, cat),
        "GCD",
        fn_gcd,
    )?;
    register_native(
        registry,
        reference_aggregation_metadata("LCM", 1, cat),
        "LCM",
        fn_lcm,
    )?;
    register_native(
        registry,
        meta("BASE", 2, Some(3), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "BASE",
        fn_base,
    )?;
    register_native(
        registry,
        meta("DECIMAL", 2, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "DECIMAL",
        fn_decimal,
    )?;
    register_native(
        registry,
        meta("ROMAN", 1, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ROMAN",
        fn_roman,
    )?;
    register_native(
        registry,
        meta("ARABIC", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ARABIC",
        fn_arabic,
    )?;
    register_native(
        registry,
        reference_aggregation_metadata("MULTINOMIAL", 1, cat),
        "MULTINOMIAL",
        fn_multinomial,
    )?;
    register_native(
        registry,
        meta("SERIESSUM", 4, Some(4), cat).with_array_behavior(ArrayBehavior::ArrayAware),
        "SERIESSUM",
        fn_seriessum,
    )?;
    for (name, function) in [
        (
            "SUMX2MY2",
            fn_sumx2my2 as fn(&mut dyn FunctionContext, &[CallArg<'_>]) -> FunctionResult<Value>,
        ),
        ("SUMX2PY2", fn_sumx2py2),
        ("SUMXMY2", fn_sumxmy2),
    ] {
        register_native(
            registry,
            meta(name, 2, Some(2), cat).with_array_behavior(ArrayBehavior::ArrayAware),
            name,
            function,
        )?;
    }
    register_native(
        registry,
        meta("SUBTOTAL", 2, None, cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "SUBTOTAL",
        fn_subtotal,
    )?;
    register_native(
        registry,
        meta("AGGREGATE", 3, None, cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "AGGREGATE",
        fn_aggregate,
    )?;
    register_native(
        registry,
        reference_aggregation_metadata("SUMSQ", 1, cat),
        "SUMSQ",
        fn_sumsq,
    )?;
    register_native(
        registry,
        meta("PERCENTOF", 2, Some(2), cat)
            .with_prefix("_xlfn.")
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "PERCENTOF",
        fn_percentof,
    )?;
    register_native(
        registry,
        meta("MDETERM", 1, Some(1), cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "MDETERM",
        fn_mdeterm,
    )?;
    register_native(
        registry,
        meta("MINVERSE", 1, Some(1), cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "MINVERSE",
        fn_minverse,
    )?;
    register_native(
        registry,
        meta("MMULT", 2, Some(2), cat)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "MMULT",
        fn_mmult,
    )?;
    register_native(
        registry,
        meta("MUNIT", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ArrayAware),
        "MUNIT",
        fn_munit,
    )?;
    Ok(())
}

fn collect_aggregate_numbers(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Vec<f64>> {
    let mut numbers = Vec::new();
    for index in 0..args.len() {
        if is_missing_slot(args, index) {
            continue;
        }
        let raw = arg_raw(ctx, args, index)?;
        match raw {
            Value::Reference(reference) => {
                let values = reference_populated_values(ctx, &reference)?;
                for cell in values {
                    match cell {
                        Value::Error(error) => return Err(error.into()),
                        Value::Number(number) => numbers.push(number),
                        _ => {}
                    }
                }
            }
            Value::Array(array) => {
                let locale = ctx.locale().clone();
                for cell in array.values() {
                    match cell {
                        Value::Error(error) => return Err((*error).into()),
                        Value::Number(number) => numbers.push(*number),
                        Value::Bool(boolean) => numbers.push(if *boolean { 1.0 } else { 0.0 }),
                        Value::Text(_) => {
                            let coerced = coerce_to_number(cell, &locale)?;
                            numbers.push(coerced);
                        }
                        Value::Empty | Value::Missing => {}
                        Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => {
                            return Err(ExcelError::Value.into());
                        }
                    }
                }
            }
            Value::Number(number) => numbers.push(number),
            Value::Bool(boolean) => numbers.push(if boolean { 1.0 } else { 0.0 }),
            Value::Text(_) => {
                let locale = ctx.locale().clone();
                let coerced = coerce_to_number(&raw, &locale)?;
                numbers.push(coerced);
            }
            Value::Empty | Value::Missing => {}
            Value::Error(error) => return Err(error.into()),
            Value::Lambda(_) => return Err(ExcelError::Value.into()),
        }
    }
    Ok(numbers)
}

fn fn_sum(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let numbers = collect_aggregate_numbers(ctx, args)?;
    let sum = numbers.into_iter().sum::<f64>();
    Ok(number_value(sum))
}

fn fn_product(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let numbers = collect_aggregate_numbers(ctx, args)?;
    if numbers.is_empty() {
        return Ok(Value::Number(0.0));
    }
    let product = numbers.into_iter().product::<f64>();
    Ok(number_value(product))
}

fn fn_abs(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, ctx.locale()) {
            Ok(number) => number_value(number.abs()),
            Err(error) => Value::Error(error),
        },
    })
}

fn fn_sign(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, ctx.locale()) {
            Ok(number) => {
                let sign = if number > 0.0 {
                    1.0
                } else if number < 0.0 {
                    -1.0
                } else {
                    0.0
                };
                Value::Number(sign)
            }
            Err(error) => Value::Error(error),
        },
    })
}

fn fn_int(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, ctx.locale()) {
            Ok(number) => number_value(number.floor()),
            Err(error) => Value::Error(error),
        },
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RoundMode {
    Nearest,
    Up,
    Down,
}

fn round_scaled(scaled: f64, mode: RoundMode) -> f64 {
    if !scaled.is_finite() {
        return scaled;
    }
    match mode {
        RoundMode::Nearest => {
            if scaled >= 0.0 {
                (scaled + 0.5).floor()
            } else {
                -((-scaled + 0.5).floor())
            }
        }
        RoundMode::Up => {
            if scaled >= 0.0 {
                scaled.ceil()
            } else {
                -((-scaled).ceil())
            }
        }
        RoundMode::Down => scaled.trunc(),
    }
}

fn round_decimal(value: f64, digits: f64, mode: RoundMode) -> Result<f64, ExcelError> {
    if !value.is_finite() || !digits.is_finite() {
        return Err(ExcelError::Num);
    }
    let digits = if digits >= 308.0 {
        308
    } else if digits <= -308.0 {
        -308
    } else {
        digits.trunc() as i32
    };
    let factor = 10f64.powi(digits.abs());
    if factor == 0.0 || !factor.is_finite() {
        // Clamped to +/-308, so factor is finite on IEEE-754 targets; guard
        // defensively anyway.
        return Ok(if digits >= 0 { value } else { 0.0 });
    }
    if digits >= 0 {
        let scaled = value * factor;
        if !scaled.is_finite() {
            return Ok(value);
        }
        let rounded = round_scaled(scaled, mode) / factor;
        if rounded.is_finite() {
            Ok(rounded)
        } else {
            Err(ExcelError::Num)
        }
    } else {
        let scaled = value / factor;
        let rounded = round_scaled(scaled, mode) * factor;
        if rounded.is_finite() {
            Ok(rounded)
        } else {
            Err(ExcelError::Num)
        }
    }
}

fn truncate_digits(value: f64, digits: f64) -> Value {
    match round_decimal(value, digits, RoundMode::Down) {
        Ok(number) => number_value(number),
        Err(error) => Value::Error(error),
    }
}

fn fn_trunc(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let digits = arg_number_or(ctx, args, 1, 0.0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => truncate_digits(number, digits),
            Err(error) => Value::Error(error),
        },
    })
}

fn fn_mod(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let divisor = arg_number(ctx, args, 1)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => {
                if divisor == 0.0 {
                    return Value::Error(ExcelError::Div0);
                }
                let quotient = (number / divisor).floor();
                let result = number - divisor * quotient;
                if !result.is_finite() {
                    Value::Error(ExcelError::Num)
                } else if result == 0.0 {
                    Value::Number(0.0)
                } else {
                    Value::Number(result)
                }
            }
            Err(error) => Value::Error(error),
        },
    })
}

fn round_function(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    mode: RoundMode,
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let digits = arg_number(ctx, args, 1)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => match round_decimal(number, digits, mode) {
                Ok(rounded) => number_value(rounded),
                Err(error) => Value::Error(error),
            },
            Err(error) => Value::Error(error),
        },
    })
}

fn fn_round(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    round_function(ctx, args, RoundMode::Nearest)
}

fn fn_roundup(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    round_function(ctx, args, RoundMode::Up)
}

fn fn_rounddown(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    round_function(ctx, args, RoundMode::Down)
}

fn fn_min(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let numbers = collect_aggregate_numbers(ctx, args)?;
    let mut iter = numbers.into_iter();
    let Some(first) = iter.next() else {
        return Ok(Value::Number(0.0));
    };
    let minimum = iter.fold(first, f64::min);
    Ok(number_value(minimum))
}

fn fn_max(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let numbers = collect_aggregate_numbers(ctx, args)?;
    let mut iter = numbers.into_iter();
    let Some(first) = iter.next() else {
        return Ok(Value::Number(0.0));
    };
    let maximum = iter.fold(first, f64::max);
    Ok(number_value(maximum))
}

fn fn_sumproduct(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let mut arrays: Vec<Array> = Vec::with_capacity(args.len());
    for index in 0..args.len() {
        let raw = arg_raw(ctx, args, index)?;
        if let Value::Error(error) = raw {
            return Err(error.into());
        }
        let array = value_to_array(ctx, &raw)?;
        arrays.push(array);
    }
    let Some(first) = arrays.first() else {
        return Ok(Value::Number(0.0));
    };
    let rows = first.rows();
    let cols = first.cols();
    for array in &arrays {
        if array.rows() != rows || array.cols() != cols {
            return Err(ExcelError::Value.into());
        }
    }
    let mut total = 0.0;
    for row in 0..rows {
        for col in 0..cols {
            ctx.consume_fuel(1)?;
            let mut product = 1.0;
            for array in &arrays {
                let Some(cell) = array.get(row, col) else {
                    return Err(ExcelError::Value.into());
                };
                match cell {
                    Value::Error(error) => return Err((*error).into()),
                    Value::Number(number) => product *= number,
                    _ => {
                        product = 0.0;
                    }
                }
            }
            total += product;
        }
    }
    Ok(number_value(total))
}

fn single_reference_area(value: &Value) -> Option<&crate::value::Area> {
    match value {
        Value::Reference(reference) => reference.single_area(),
        _ => None,
    }
}

fn reference_offset_addr(
    top: teburu_core::address::CellAddr,
    row: usize,
    col: usize,
) -> FunctionResult<teburu_core::address::CellAddr> {
    let row = u32::try_from(row)
        .ok()
        .and_then(|row| top.row().checked_add(row))
        .ok_or(ExcelError::Value)?;
    let col = u32::try_from(col)
        .ok()
        .and_then(|col| top.col().checked_add(col))
        .ok_or(ExcelError::Value)?;
    teburu_core::address::CellAddr::new(row, col).map_err(|_| ExcelError::Value.into())
}

fn fn_sumif(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let criteria_raw = arg_raw(ctx, args, 0)?;
    if let Value::Error(error) = criteria_raw {
        return Err(error.into());
    }
    let criteria = criteria_arg(ctx, args, 1)?;
    let sum_missing = is_missing_slot(args, 2);
    let sum_raw = if sum_missing {
        criteria_raw.clone()
    } else {
        let sum_raw = arg_raw(ctx, args, 2)?;
        if let Value::Error(error) = sum_raw {
            return Err(error.into());
        }
        sum_raw
    };
    if let (Some(criteria_area), Some(sum_area)) = (
        single_reference_area(&criteria_raw),
        single_reference_area(&sum_raw),
    ) {
        let rows = criteria_area.bounds.row_count() as usize;
        let cols = criteria_area.bounds.col_count() as usize;
        if sum_area.bounds.row_count() as usize != rows
            || sum_area.bounds.col_count() as usize != cols
        {
            return Err(ExcelError::Value.into());
        }
        let cells = (rows as u64).saturating_mul(cols as u64);
        if cells <= ctx.max_array_cells() {
            ctx.consume_fuel(cells.saturating_mul(if sum_missing { 1 } else { 2 }))?;
            let locale = ctx.locale().clone();
            let criteria_top = criteria_area.bounds.top_left();
            let sum_top = sum_area.bounds.top_left();
            let criteria_sheet = criteria_area.sheet_id.clone();
            let sum_sheet = sum_area.sheet_id.clone();
            let mut total = 0.0;
            for row in 0..rows {
                for col in 0..cols {
                    ctx.consume_fuel(1)?;
                    let criteria_addr = reference_offset_addr(criteria_top, row, col)?;
                    let criteria_cell = ctx.cell_value(&criteria_sheet, criteria_addr)?;
                    if !criteria.matches(&criteria_cell, &locale) {
                        continue;
                    }
                    let sum_cell = if sum_missing {
                        criteria_cell
                    } else {
                        let sum_addr = reference_offset_addr(sum_top, row, col)?;
                        ctx.cell_value(&sum_sheet, sum_addr)?
                    };
                    match sum_cell {
                        Value::Error(error) => return Err(error.into()),
                        Value::Number(number) => total += number,
                        _ => {}
                    }
                }
            }
            return Ok(number_value(total));
        }
    }
    let criteria_array = crate::helpers::value_into_array(ctx, criteria_raw)?;
    let sum_array = if sum_missing {
        criteria_array.clone()
    } else {
        crate::helpers::value_into_array(ctx, sum_raw)?
    };
    if criteria_array.rows() != sum_array.rows() || criteria_array.cols() != sum_array.cols() {
        return Err(ExcelError::Value.into());
    }
    let locale = ctx.locale().clone();
    let mut total = 0.0;
    for row in 0..criteria_array.rows() {
        for col in 0..criteria_array.cols() {
            ctx.consume_fuel(1)?;
            let Some(criteria_cell) = criteria_array.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            if !criteria.matches(criteria_cell, &locale) {
                continue;
            }
            let Some(sum_cell) = sum_array.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            match sum_cell {
                Value::Error(error) => return Err((*error).into()),
                Value::Number(number) => total += number,
                _ => {}
            }
        }
    }
    Ok(number_value(total))
}

fn fn_sumifs(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    if args.len() < 3 || args.len().is_multiple_of(2) {
        return Err(ExcelError::Value.into());
    }
    let sum_raw = arg_raw(ctx, args, 0)?;
    if let Value::Error(error) = sum_raw {
        return Err(error.into());
    }
    let mut raw_pairs: Vec<(Value, crate::criteria::Criteria)> = Vec::new();
    let mut index = 1usize;
    while index + 1 < args.len() {
        let range_raw = arg_raw(ctx, args, index)?;
        if let Value::Error(error) = range_raw {
            return Err(error.into());
        }
        let criteria = criteria_arg(ctx, args, index + 1)?;
        raw_pairs.push((range_raw, criteria));
        index += 2;
    }
    if let Some(sum_area) = single_reference_area(&sum_raw) {
        let rows = sum_area.bounds.row_count() as usize;
        let cols = sum_area.bounds.col_count() as usize;
        let mut all_references = true;
        for (range_raw, _) in &raw_pairs {
            if let Some(area) = single_reference_area(range_raw) {
                if area.bounds.row_count() as usize != rows
                    || area.bounds.col_count() as usize != cols
                {
                    return Err(ExcelError::Value.into());
                }
            } else {
                all_references = false;
                break;
            }
        }
        let cells = (rows as u64).saturating_mul(cols as u64);
        if all_references && cells <= ctx.max_array_cells() {
            ctx.consume_fuel(
                cells.saturating_mul(u64::try_from(raw_pairs.len() + 1).unwrap_or(u64::MAX)),
            )?;
            let locale = ctx.locale().clone();
            let sum_top = sum_area.bounds.top_left();
            let sum_sheet = sum_area.sheet_id.clone();
            let pair_refs: Vec<_> = raw_pairs
                .iter()
                .filter_map(|(raw, criteria)| {
                    single_reference_area(raw).map(|area| {
                        (
                            area.sheet_id.clone(),
                            area.bounds.top_left(),
                            criteria.clone(),
                        )
                    })
                })
                .collect();
            let mut total = 0.0;
            for row in 0..rows {
                for col in 0..cols {
                    ctx.consume_fuel(1)?;
                    let mut matched = true;
                    for (sheet_id, top, criteria) in &pair_refs {
                        let addr = reference_offset_addr(*top, row, col)?;
                        let cell = ctx.cell_value(sheet_id, addr)?;
                        if !criteria.matches(&cell, &locale) {
                            matched = false;
                            break;
                        }
                    }
                    if !matched {
                        continue;
                    }
                    let sum_addr = reference_offset_addr(sum_top, row, col)?;
                    match ctx.cell_value(&sum_sheet, sum_addr)? {
                        Value::Error(error) => return Err(error.into()),
                        Value::Number(number) => total += number,
                        _ => {}
                    }
                }
            }
            return Ok(number_value(total));
        }
    }
    let sum_array = crate::helpers::value_into_array(ctx, sum_raw)?;
    let rows = sum_array.rows();
    let cols = sum_array.cols();
    let mut pairs: Vec<(Array, crate::criteria::Criteria)> = Vec::new();
    for (range_raw, criteria) in raw_pairs {
        let range_array = crate::helpers::value_into_array(ctx, range_raw)?;
        if range_array.rows() != rows || range_array.cols() != cols {
            return Err(ExcelError::Value.into());
        }
        pairs.push((range_array, criteria));
    }
    let locale = ctx.locale().clone();
    let mut total = 0.0;
    for row in 0..rows {
        for col in 0..cols {
            ctx.consume_fuel(1)?;
            let mut matched = true;
            for (range, criteria) in &pairs {
                let Some(cell) = range.get(row, col) else {
                    return Err(ExcelError::Value.into());
                };
                if !criteria.matches(cell, &locale) {
                    matched = false;
                    break;
                }
            }
            if !matched {
                continue;
            }
            let Some(sum_cell) = sum_array.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            match sum_cell {
                Value::Error(error) => return Err((*error).into()),
                Value::Number(number) => total += number,
                _ => {}
            }
        }
    }
    Ok(number_value(total))
}

fn row_or_column(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    use_row: bool,
) -> FunctionResult<Value> {
    let argument = if args.is_empty() || is_missing_slot(args, 0) {
        Value::Missing
    } else {
        arg_raw(ctx, args, 0)?
    };
    match argument {
        Value::Missing => {
            let Some(addr) = ctx.current_address() else {
                return Err(ExcelError::Value.into());
            };
            let coordinate = if use_row { addr.row() } else { addr.col() };
            Ok(Value::Number(f64::from(coordinate)))
        }
        Value::Error(error) => Err(error.into()),
        Value::Reference(reference) => {
            let Some(area) = reference.first_area() else {
                return Err(ExcelError::Ref.into());
            };
            let addr = area.top_left();
            let coordinate = if use_row { addr.row() } else { addr.col() };
            Ok(Value::Number(f64::from(coordinate)))
        }
        _ => Err(ExcelError::Value.into()),
    }
}

fn fn_row(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    row_or_column(ctx, args, true)
}

fn fn_column(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    row_or_column(ctx, args, false)
}

fn rows_or_columns(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    use_rows: bool,
) -> FunctionResult<Value> {
    let raw = arg_raw(ctx, args, 0)?;
    match raw {
        Value::Reference(reference) => {
            let Some(area) = reference.single_area() else {
                return Err(ExcelError::Value.into());
            };
            let count = if use_rows {
                area.bounds.row_count()
            } else {
                area.bounds.col_count()
            };
            Ok(Value::Number(f64::from(count)))
        }
        Value::Array(array) => {
            let count = if use_rows { array.rows() } else { array.cols() };
            Ok(Value::Number(count as f64))
        }
        Value::Error(error) => Err(error.into()),
        Value::Missing => Ok(Value::Number(1.0)),
        other => {
            let locale = ctx.locale().clone();
            if let Value::Error(error) = &other {
                return Err((*error).into());
            }
            let _ = coerce_to_number(&other, &locale);
            Ok(Value::Number(1.0))
        }
    }
}

fn fn_rows(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    rows_or_columns(ctx, args, true)
}

fn fn_columns(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    rows_or_columns(ctx, args, false)
}

fn fn_pi(_ctx: &mut dyn FunctionContext, _args: &[CallArg<'_>]) -> FunctionResult<Value> {
    Ok(Value::Number(std::f64::consts::PI))
}

fn unit_random(ctx: &mut dyn FunctionContext) -> f64 {
    let value = ctx.environment_mut().next_random();
    if !value.is_finite() || value < 0.0 {
        0.0
    } else if value >= 1.0 {
        // Keep the result strictly inside [0, 1) for custom environments that
        // return the closed upper bound.
        value.min(1.0 - f64::EPSILON / 2.0)
    } else {
        value
    }
}

fn fn_rand(ctx: &mut dyn FunctionContext, _args: &[CallArg<'_>]) -> FunctionResult<Value> {
    Ok(Value::Number(unit_random(ctx)))
}

fn fn_randbetween(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let bottom_number = arg_number(ctx, args, 0)?;
    let top_number = arg_number(ctx, args, 1)?;
    let Some(bottom) = trunc_i64(bottom_number) else {
        return Err(ExcelError::Num.into());
    };
    let Some(top) = trunc_i64(top_number) else {
        return Err(ExcelError::Num.into());
    };
    if bottom > top {
        return Err(ExcelError::Num.into());
    }
    let span = i128::from(top) - i128::from(bottom) + 1;
    let random = unit_random(ctx);
    let span_f64 = span as f64;
    let offset = (random * span_f64).floor();
    let offset = if offset.is_finite() && offset >= 0.0 {
        let max_offset = (span - 1) as f64;
        offset.min(max_offset) as i128
    } else {
        0
    };
    let value = i128::from(bottom) + offset;
    let value = i64::try_from(value).map_err(|_| ExcelError::Num)?;
    Ok(Value::Number(value as f64))
}

// ---------------------------------------------------------------------------
// M6 math wave
// ---------------------------------------------------------------------------

fn unary_number(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    function: impl Fn(f64) -> Result<f64, ExcelError>,
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => match function(number) {
                Ok(result) => number_value(result),
                Err(error) => Value::Error(error),
            },
            Err(error) => Value::Error(error),
        },
    })
}

fn binary_number(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    function: impl Fn(f64, f64) -> Result<f64, ExcelError>,
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let other = arg_number(ctx, args, 1)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other_value => match coerce_to_number(other_value, &locale) {
            Ok(number) => match function(number, other) {
                Ok(result) => number_value(result),
                Err(error) => Value::Error(error),
            },
            Err(error) => Value::Error(error),
        },
    })
}

fn sqrt_value(number: f64) -> Result<f64, ExcelError> {
    if number < 0.0 {
        Err(ExcelError::Num)
    } else {
        Ok(number.sqrt())
    }
}

fn fn_sqrt(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, sqrt_value)
}

fn fn_sqrtpi(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        if number < 0.0 {
            Err(ExcelError::Num)
        } else {
            Ok((number * std::f64::consts::PI).sqrt())
        }
    })
}

fn power_value(number: f64, exponent: f64) -> Result<f64, ExcelError> {
    if number == 0.0 {
        if exponent < 0.0 {
            return Err(ExcelError::Div0);
        }
        if exponent == 0.0 {
            return Err(ExcelError::Num);
        }
    }
    if number < 0.0 && exponent.fract() != 0.0 {
        return Err(ExcelError::Num);
    }
    let result = number.powf(exponent);
    if result.is_finite() {
        Ok(result)
    } else {
        Err(ExcelError::Num)
    }
}

fn fn_power(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    binary_number(ctx, args, power_value)
}

fn fn_exp(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        let result = number.exp();
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

fn fn_ln(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        if number <= 0.0 {
            Err(ExcelError::Num)
        } else {
            Ok(number.ln())
        }
    })
}

fn fn_log10(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        if number <= 0.0 {
            Err(ExcelError::Num)
        } else {
            Ok(number.log10())
        }
    })
}

fn fn_log(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let base = arg_number_or(ctx, args, 1, 10.0)?;
    if !base.is_finite() || base <= 0.0 {
        return Err(ExcelError::Num.into());
    }
    if base == 1.0 {
        return Err(ExcelError::Div0.into());
    }
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) if number > 0.0 => number_value(number.log(base)),
            Ok(_) => Value::Error(ExcelError::Num),
            Err(error) => Value::Error(error),
        },
    })
}

fn fn_sin(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| Ok(number.sin()))
}

fn fn_cos(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| Ok(number.cos()))
}

fn fn_tan(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        let result = number.tan();
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

fn fn_asin(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        if (-1.0..=1.0).contains(&number) {
            Ok(number.asin())
        } else {
            Err(ExcelError::Num)
        }
    })
}

fn fn_acos(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        if (-1.0..=1.0).contains(&number) {
            Ok(number.acos())
        } else {
            Err(ExcelError::Num)
        }
    })
}

fn fn_atan(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| Ok(number.atan()))
}

fn fn_atan2(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    binary_number(ctx, args, |x, y| {
        if x == 0.0 && y == 0.0 {
            Err(ExcelError::Div0)
        } else {
            Ok(y.atan2(x))
        }
    })
}

fn fn_sinh(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        let result = number.sinh();
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

fn fn_cosh(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        let result = number.cosh();
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

fn fn_tanh(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| Ok(number.tanh()))
}

fn fn_asinh(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| Ok(number.asinh()))
}

fn fn_acosh(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        if number < 1.0 {
            Err(ExcelError::Num)
        } else {
            Ok(number.acosh())
        }
    })
}

fn fn_atanh(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        if number.abs() >= 1.0 {
            Err(ExcelError::Num)
        } else {
            Ok(number.atanh())
        }
    })
}

fn unary_math_lifted(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    func: fn(f64) -> Result<f64, ExcelError>,
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => match func(number) {
                Ok(result) => number_value(result),
                Err(error) => Value::Error(error),
            },
            Err(error) => Value::Error(error),
        },
    })
}

fn fn_acot(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_math_lifted(ctx, args, |number| Ok(1.0f64.atan2(number)))
}

fn fn_acoth(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_math_lifted(ctx, args, |number| {
        if number.abs() <= 1.0 {
            return Err(ExcelError::Num);
        }
        let result = 0.5 * ((number + 1.0) / (number - 1.0)).ln();
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

fn fn_cot(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_math_lifted(ctx, args, |number| {
        let sine = number.sin();
        if sine == 0.0 {
            return Err(ExcelError::Div0);
        }
        let result = number.cos() / sine;
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

fn fn_coth(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_math_lifted(ctx, args, |number| {
        if number == 0.0 {
            return Err(ExcelError::Div0);
        }
        let tanh = number.tanh();
        if tanh == 0.0 {
            return Err(ExcelError::Num);
        }
        let result = 1.0 / tanh;
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

fn fn_csc(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_math_lifted(ctx, args, |number| {
        let sine = number.sin();
        if sine == 0.0 {
            return Err(ExcelError::Div0);
        }
        let result = 1.0 / sine;
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

fn fn_csch(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_math_lifted(ctx, args, |number| {
        if number == 0.0 {
            return Err(ExcelError::Div0);
        }
        let sinh = number.sinh();
        if sinh.is_infinite() {
            return Ok(0.0);
        }
        if sinh == 0.0 {
            return Err(ExcelError::Num);
        }
        let result = 1.0 / sinh;
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

fn fn_sec(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_math_lifted(ctx, args, |number| {
        let cosine = number.cos();
        if cosine == 0.0 {
            return Err(ExcelError::Div0);
        }
        let result = 1.0 / cosine;
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

fn fn_sech(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_math_lifted(ctx, args, |number| {
        let cosh = number.cosh();
        if cosh.is_infinite() {
            return Ok(0.0);
        }
        let result = 1.0 / cosh;
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

fn fn_degrees(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| Ok(number.to_degrees()))
}

fn fn_radians(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| Ok(number.to_radians()))
}

fn fn_even(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        if !number.is_finite() {
            return Err(ExcelError::Num);
        }
        let magnitude = number.abs().ceil();
        let rounded = if magnitude % 2.0 == 0.0 {
            magnitude
        } else {
            magnitude + 1.0
        };
        Ok(if number < 0.0 { -rounded } else { rounded })
    })
}

fn fn_odd(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        if !number.is_finite() {
            return Err(ExcelError::Num);
        }
        let magnitude = number.abs().ceil().max(1.0);
        let rounded = if magnitude % 2.0 == 1.0 {
            magnitude
        } else {
            magnitude + 1.0
        };
        Ok(if number < 0.0 { -rounded } else { rounded })
    })
}

/// Snaps a quotient that is within a small tolerance of an integer.
fn snap_integer(value: f64) -> f64 {
    let rounded = value.round();
    if (value - rounded).abs() <= 1e-10 * value.abs().max(1.0) {
        rounded
    } else {
        value
    }
}

fn ceiling_compat(number: f64, significance: f64) -> Result<f64, ExcelError> {
    if significance == 0.0 {
        return Ok(0.0);
    }
    if number == 0.0 {
        return Ok(0.0);
    }
    if (number > 0.0 && significance < 0.0) || (number < 0.0 && significance > 0.0) {
        return Err(ExcelError::Num);
    }
    let quotient = snap_integer(number / significance);
    Ok(quotient.ceil() * significance)
}

fn floor_compat(number: f64, significance: f64) -> Result<f64, ExcelError> {
    if significance == 0.0 {
        return Ok(0.0);
    }
    if number == 0.0 {
        return Ok(0.0);
    }
    if (number > 0.0 && significance < 0.0) || (number < 0.0 && significance > 0.0) {
        return Err(ExcelError::Num);
    }
    let quotient = snap_integer(number / significance);
    Ok(quotient.floor() * significance)
}

fn fn_ceiling(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    binary_number(ctx, args, ceiling_compat)
}

fn fn_floor(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    binary_number(ctx, args, floor_compat)
}

fn math_rounding(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    ceiling: bool,
    mode_arg: usize,
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let significance = arg_number_or(ctx, args, 1, 1.0)?;
    let mode = arg_number_or(ctx, args, mode_arg, 0.0)?;
    if !significance.is_finite() || !mode.is_finite() {
        return Err(ExcelError::Num.into());
    }
    let significance = significance.abs();
    if significance == 0.0 {
        return Ok(Value::Number(0.0));
    }
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => {
                if number == 0.0 {
                    return Value::Number(0.0);
                }
                let magnitude = number.abs();
                let quotient = snap_integer(magnitude / significance);
                let toward_zero = quotient.floor();
                let away_from_zero = quotient.ceil();
                let rounded = if number > 0.0 {
                    if ceiling { away_from_zero } else { toward_zero }
                } else if mode.trunc() == 0.0 {
                    // CEILING.MATH rounds negatives away from zero by default;
                    // FLOOR.MATH rounds them toward zero by default.
                    if ceiling { away_from_zero } else { toward_zero }
                } else if ceiling {
                    toward_zero
                } else {
                    away_from_zero
                };
                number_value(if number < 0.0 {
                    -(rounded * significance)
                } else {
                    rounded * significance
                })
            }
            Err(error) => Value::Error(error),
        },
    })
}

fn fn_ceiling_math(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    math_rounding(ctx, args, true, 2)
}

fn fn_floor_math(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    math_rounding(ctx, args, false, 2)
}

fn precise_rounding(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    ceiling: bool,
) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let significance = arg_number_or(ctx, args, 1, 1.0)?;
    if !significance.is_finite() {
        return Err(ExcelError::Num.into());
    }
    let significance = significance.abs();
    if significance == 0.0 {
        return Ok(Value::Number(0.0));
    }
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => {
                let quotient = snap_integer(number / significance);
                let rounded = if ceiling {
                    quotient.ceil()
                } else {
                    quotient.floor()
                };
                number_value(rounded * significance)
            }
            Err(error) => Value::Error(error),
        },
    })
}

fn fn_ceiling_precise(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    precise_rounding(ctx, args, true)
}

fn fn_floor_precise(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    precise_rounding(ctx, args, false)
}

fn fn_mround(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    binary_number(ctx, args, |number, multiple| {
        if multiple == 0.0 {
            return Ok(0.0);
        }
        if (number > 0.0 && multiple < 0.0) || (number < 0.0 && multiple > 0.0) {
            return Err(ExcelError::Num);
        }
        let quotient = snap_integer(number / multiple);
        let rounded = (quotient + quotient.signum() * 0.5).trunc();
        let result = rounded * multiple;
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

fn fn_quotient(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    binary_number(ctx, args, |numerator, denominator| {
        if denominator == 0.0 {
            return Err(ExcelError::Div0);
        }
        let result = (numerator / denominator).trunc();
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

fn factorial(number: f64) -> Result<f64, ExcelError> {
    let Some(number) = trunc_i64(number) else {
        return Err(ExcelError::Num);
    };
    if !(0..=170).contains(&number) {
        return Err(ExcelError::Num);
    }
    let mut result = 1.0f64;
    for factor in 2..=number {
        result *= factor as f64;
    }
    if result.is_finite() {
        Ok(result)
    } else {
        Err(ExcelError::Num)
    }
}

fn fn_fact(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, factorial)
}

fn fn_factdouble(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    unary_number(ctx, args, |number| {
        let Some(number) = trunc_i64(number) else {
            return Err(ExcelError::Num);
        };
        if !(0..=300).contains(&number) {
            return Err(ExcelError::Num);
        }
        let mut result = 1.0f64;
        let mut factor = number;
        while factor > 1 {
            result *= factor as f64;
            factor -= 2;
        }
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

fn combinations(n: f64, k: f64) -> Result<f64, ExcelError> {
    let Some(n) = trunc_i64(n) else {
        return Err(ExcelError::Num);
    };
    let Some(k) = trunc_i64(k) else {
        return Err(ExcelError::Num);
    };
    if n < 0 || k < 0 || k > n {
        return Err(ExcelError::Num);
    }
    let k = k.min(n - k);
    let mut result = 1.0f64;
    for step in 1..=k {
        result = result * (n - k + step) as f64 / step as f64;
        ctx_free_finite(result)?;
    }
    Ok(result)
}

fn ctx_free_finite(value: f64) -> Result<(), ExcelError> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(ExcelError::Num)
    }
}

fn fn_combin(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    binary_number(ctx, args, combinations)
}

fn fn_combina(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    binary_number(ctx, args, |n, k| {
        let Some(n) = trunc_i64(n) else {
            return Err(ExcelError::Num);
        };
        let Some(k) = trunc_i64(k) else {
            return Err(ExcelError::Num);
        };
        if n < 0 || k < 0 {
            return Err(ExcelError::Num);
        }
        if n == 0 {
            return if k == 0 {
                Ok(1.0)
            } else {
                Err(ExcelError::Num)
            };
        }
        let Some(total) = n.checked_add(k).and_then(|value| value.checked_sub(1)) else {
            return Err(ExcelError::Num);
        };
        combinations(total as f64, k as f64)
    })
}

fn permutations(n: f64, k: f64) -> Result<f64, ExcelError> {
    let Some(n) = trunc_i64(n) else {
        return Err(ExcelError::Num);
    };
    let Some(k) = trunc_i64(k) else {
        return Err(ExcelError::Num);
    };
    if n < 0 || k < 0 || k > n {
        return Err(ExcelError::Num);
    }
    let mut result = 1.0f64;
    for step in 0..k {
        result *= (n - step) as f64;
        ctx_free_finite(result)?;
    }
    Ok(result)
}

fn fn_permut(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    binary_number(ctx, args, permutations)
}

fn fn_permutationa(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    binary_number(ctx, args, |n, k| {
        if n < 0.0 || k < 0.0 {
            return Err(ExcelError::Num);
        }
        let result = n.trunc().powf(k.trunc());
        if result.is_finite() {
            Ok(result)
        } else {
            Err(ExcelError::Num)
        }
    })
}

fn gcd_pair(mut left: i64, mut right: i64) -> i64 {
    left = left.abs();
    right = right.abs();
    while right != 0 {
        let remainder = left % right;
        left = right;
        right = remainder;
    }
    left
}

fn integer_arguments(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Vec<i64>> {
    let numbers = collect_aggregate_numbers(ctx, args)?;
    let mut values = Vec::with_capacity(numbers.len());
    for number in numbers {
        let Some(value) = trunc_i64(number) else {
            return Err(ExcelError::Num.into());
        };
        if value < 0 {
            return Err(ExcelError::Num.into());
        }
        values.push(value);
    }
    Ok(values)
}

fn fn_gcd(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let values = integer_arguments(ctx, args)?;
    let result = values.into_iter().fold(0i64, gcd_pair);
    Ok(Value::Number(result as f64))
}

fn fn_lcm(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let values = integer_arguments(ctx, args)?;
    if values.is_empty() {
        return Ok(Value::Number(0.0));
    }
    let mut result: i128 = 1;
    for value in values {
        if value == 0 {
            return Ok(Value::Number(0.0));
        }
        let value = i128::from(value);
        let gcd = i128::from(gcd_pair(result as i64, value as i64)).abs();
        result = result / gcd.max(1) * value;
        if result > 9_007_199_254_740_992i128 {
            return Err(ExcelError::Num.into());
        }
    }
    Ok(Value::Number(result as f64))
}

fn digit_char(digit: u32) -> char {
    const DIGITS: &[u8; 36] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    DIGITS
        .get(usize::try_from(digit).unwrap_or(0))
        .map_or('0', |byte| char::from(*byte))
}

fn digit_value(ch: char) -> Option<u32> {
    match ch.to_ascii_uppercase() {
        '0'..='9' => Some(u32::from(ch) - u32::from('0')),
        'A'..='Z' => Some(u32::from(ch) - u32::from('A') + 10),
        _ => None,
    }
}

fn base_text(number: f64, radix: u32, min_length: usize) -> Result<String, ExcelError> {
    let Some(number) = trunc_i64(number) else {
        return Err(ExcelError::Num);
    };
    if !(0..=9_007_199_254_740_992i64).contains(&number) {
        return Err(ExcelError::Num);
    }
    let mut number = number as u64;
    let mut digits = Vec::new();
    loop {
        digits.push(digit_char((number % u64::from(radix)) as u32));
        number /= u64::from(radix);
        if number == 0 {
            break;
        }
    }
    while digits.len() < min_length {
        digits.push('0');
    }
    digits.reverse();
    Ok(digits.into_iter().collect())
}

fn fn_base(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let radix = arg_number(ctx, args, 1)?;
    let min_length = arg_number_or(ctx, args, 2, 0.0)?;
    if !radix.is_finite() || !(2.0..=36.0).contains(&radix) {
        return Err(ExcelError::Num.into());
    }
    let radix = radix.trunc() as u32;
    if !min_length.is_finite() || min_length < 0.0 {
        return Err(ExcelError::Num.into());
    }
    if min_length > 255.0 {
        return Err(ExcelError::Value.into());
    }
    let min_length = min_length.trunc() as usize;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => match base_text(number, radix, min_length) {
                Ok(text) => Value::Text(text),
                Err(error) => Value::Error(error),
            },
            Err(error) => Value::Error(error),
        },
    })
}

fn fn_decimal(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let radix = arg_number(ctx, args, 1)?;
    if !radix.is_finite() || !(2.0..=36.0).contains(&radix) {
        return Err(ExcelError::Num.into());
    }
    let radix = radix.trunc() as u32;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_text(other, &locale) {
            Ok(text) => match decimal_text(&text, radix) {
                Ok(number) => number_value(number),
                Err(error) => Value::Error(error),
            },
            Err(error) => Value::Error(error),
        },
    })
}

fn decimal_text(text: &str, radix: u32) -> Result<f64, ExcelError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(0.0);
    }
    let (negative, body) = if let Some(rest) = trimmed.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = trimmed.strip_prefix('+') {
        (false, rest)
    } else {
        (false, trimmed)
    };
    let body = if radix == 16 {
        body.strip_prefix("0x")
            .or_else(|| body.strip_prefix("0X"))
            .unwrap_or(body)
    } else if radix == 2 {
        body.strip_prefix("0b")
            .or_else(|| body.strip_prefix("0B"))
            .unwrap_or(body)
    } else {
        body
    };
    if body.is_empty() {
        return Err(ExcelError::Num);
    }
    let mut value = 0f64;
    for ch in body.chars() {
        let Some(digit) = digit_value(ch) else {
            return Err(ExcelError::Num);
        };
        if digit >= radix {
            return Err(ExcelError::Num);
        }
        value = value * f64::from(radix) + f64::from(digit);
        if value > 9_007_199_254_740_992.0 {
            return Err(ExcelError::Num);
        }
    }
    Ok(if negative { -value } else { value })
}

const ROMAN_CLASSIC: &[(i32, &str)] = &[
    (1000, "M"),
    (900, "CM"),
    (500, "D"),
    (400, "CD"),
    (100, "C"),
    (90, "XC"),
    (50, "L"),
    (40, "XL"),
    (10, "X"),
    (9, "IX"),
    (5, "V"),
    (4, "IV"),
    (1, "I"),
];

const ROMAN_FORM1: &[(i32, &str)] = &[
    (1000, "M"),
    (950, "LM"),
    (500, "D"),
    (450, "LD"),
    (100, "C"),
    (95, "VC"),
    (50, "L"),
    (45, "VL"),
    (10, "X"),
    (9, "IX"),
    (5, "V"),
    (4, "IV"),
    (1, "I"),
];

const ROMAN_FORM2: &[(i32, &str)] = &[
    (1000, "M"),
    (990, "XM"),
    (500, "D"),
    (490, "XD"),
    (100, "C"),
    (99, "IC"),
    (50, "L"),
    (49, "IL"),
    (10, "X"),
    (9, "IX"),
    (5, "V"),
    (4, "IV"),
    (1, "I"),
];

const ROMAN_FORM3: &[(i32, &str)] = &[
    (1000, "M"),
    (995, "VM"),
    (500, "D"),
    (495, "VD"),
    (100, "C"),
    (95, "VC"),
    (50, "L"),
    (45, "VL"),
    (10, "X"),
    (9, "IX"),
    (5, "V"),
    (4, "IV"),
    (1, "I"),
];

const ROMAN_FORM4: &[(i32, &str)] = &[
    (1000, "M"),
    (999, "IM"),
    (500, "D"),
    (499, "ID"),
    (100, "C"),
    (99, "IC"),
    (50, "L"),
    (49, "IL"),
    (10, "X"),
    (9, "IX"),
    (5, "V"),
    (4, "IV"),
    (1, "I"),
];

fn roman_table(form: i64) -> Option<&'static [(i32, &'static str)]> {
    match form {
        0 => Some(ROMAN_CLASSIC),
        1 => Some(ROMAN_FORM1),
        2 => Some(ROMAN_FORM2),
        3 => Some(ROMAN_FORM3),
        4 => Some(ROMAN_FORM4),
        _ => None,
    }
}

fn fn_roman(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let form = arg_number_or(ctx, args, 1, 0.0)?;
    if let Value::Error(error) = value {
        return Err(error.into());
    }
    if !form.is_finite() {
        return Err(ExcelError::Value.into());
    }
    let Some(table) = roman_table(form.trunc() as i64) else {
        return Err(ExcelError::Value.into());
    };
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_number(other, &locale) {
            Ok(number) => {
                if !number.is_finite() {
                    return Value::Error(ExcelError::Value);
                }
                let number = number.trunc();
                if !(0.0..=3999.0).contains(&number) {
                    return Value::Error(ExcelError::Value);
                }
                let mut remaining = number as i32;
                let mut result = String::new();
                for (amount, symbol) in table {
                    while remaining >= *amount {
                        result.push_str(symbol);
                        remaining -= *amount;
                    }
                }
                Value::Text(result)
            }
            Err(error) => Value::Error(error),
        },
    })
}

fn roman_value(ch: char) -> Option<i32> {
    match ch.to_ascii_uppercase() {
        'I' => Some(1),
        'V' => Some(5),
        'X' => Some(10),
        'L' => Some(50),
        'C' => Some(100),
        'D' => Some(500),
        'M' => Some(1000),
        _ => None,
    }
}

fn arabic_value(text: &str) -> Result<f64, ExcelError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(0.0);
    }
    let (negative, body) = if let Some(rest) = trimmed.strip_prefix('-') {
        (true, rest)
    } else {
        (false, trimmed)
    };
    if body.is_empty() {
        return Err(ExcelError::Value);
    }
    let mut values = Vec::with_capacity(body.len());
    for ch in body.chars() {
        let Some(value) = roman_value(ch) else {
            return Err(ExcelError::Value);
        };
        values.push(value);
    }
    let mut total = 0i32;
    for (index, value) in values.iter().enumerate() {
        if values.get(index + 1).is_some_and(|next| *next > *value) {
            total -= *value;
        } else {
            total += *value;
        }
    }
    if total > 3999 {
        return Err(ExcelError::Value);
    }
    Ok(if negative {
        -f64::from(total)
    } else {
        f64::from(total)
    })
}

fn fn_arabic(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let value = arg_value(ctx, args, 0)?;
    let locale = ctx.locale().clone();
    lift_unary(ctx, value, |value| match value {
        Value::Error(error) => Value::Error(*error),
        other => match coerce_to_text(other, &locale) {
            Ok(text) => match arabic_value(&text) {
                Ok(number) => number_value(number),
                Err(error) => Value::Error(error),
            },
            Err(error) => Value::Error(error),
        },
    })
}

fn fn_multinomial(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let numbers = collect_aggregate_numbers(ctx, args)?;
    let mut values = Vec::with_capacity(numbers.len());
    let mut total = 0i64;
    for number in numbers {
        let Some(value) = trunc_i64(number) else {
            return Err(ExcelError::Num.into());
        };
        if value < 0 {
            return Err(ExcelError::Num.into());
        }
        total = total.checked_add(value).ok_or(ExcelError::Num)?;
        values.push(value);
    }
    let mut result = 1.0f64;
    let mut running = 0i64;
    for value in values {
        running += value;
        result *= combinations(running as f64, value as f64)?;
        ctx_free_finite(result)?;
    }
    Ok(number_value(result))
}

fn fn_seriessum(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let x = arg_number(ctx, args, 0)?;
    let n = arg_number(ctx, args, 1)?;
    let m = arg_number(ctx, args, 2)?;
    let raw = arg_raw(ctx, args, 3)?;
    if let Value::Error(error) = raw {
        return Err(error.into());
    }
    let coefficients = value_to_array(ctx, &raw)?;
    let mut total = 0.0f64;
    for (index, coefficient) in coefficients.values().iter().enumerate() {
        ctx.consume_fuel(1)?;
        let coefficient = match coefficient {
            Value::Number(number) => *number,
            Value::Empty | Value::Missing => 0.0,
            Value::Error(error) => return Err((*error).into()),
            Value::Bool(_)
            | Value::Text(_)
            | Value::Array(_)
            | Value::Reference(_)
            | Value::Lambda(_) => {
                return Err(ExcelError::Value.into());
            }
        };
        let exponent = n + m * index as f64;
        let power = x.powf(exponent);
        if !power.is_finite() {
            return Err(ExcelError::Num.into());
        }
        total += coefficient * power;
    }
    Ok(number_value(total))
}

fn pair_arrays(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<(Array, Array)> {
    let first_raw = arg_raw(ctx, args, 0)?;
    let second_raw = arg_raw(ctx, args, 1)?;
    if let Value::Error(error) = first_raw {
        return Err(error.into());
    }
    if let Value::Error(error) = second_raw {
        return Err(error.into());
    }
    let first = value_to_array(ctx, &first_raw)?;
    let second = value_to_array(ctx, &second_raw)?;
    if first.rows() != second.rows() || first.cols() != second.cols() {
        return Err(ExcelError::Na.into());
    }
    Ok((first, second))
}

fn sum_pairwise(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    formula: impl Fn(f64, f64) -> f64,
) -> FunctionResult<Value> {
    let (first, second) = pair_arrays(ctx, args)?;
    let mut total = 0.0f64;
    for row in 0..first.rows() {
        for col in 0..first.cols() {
            ctx.consume_fuel(1)?;
            let Some(left) = first.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            let Some(right) = second.get(row, col) else {
                return Err(ExcelError::Value.into());
            };
            if let Value::Error(error) = left {
                return Err((*error).into());
            }
            if let Value::Error(error) = right {
                return Err((*error).into());
            }
            let (Value::Number(left), Value::Number(right)) = (left, right) else {
                continue;
            };
            total += formula(*left, *right);
        }
    }
    Ok(number_value(total))
}

fn fn_sumx2my2(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    sum_pairwise(ctx, args, |left, right| left * left - right * right)
}

fn fn_sumx2py2(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    sum_pairwise(ctx, args, |left, right| left * left + right * right)
}

fn fn_sumxmy2(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    sum_pairwise(ctx, args, |left, right| (left - right) * (left - right))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AggregateKind {
    Average,
    Count,
    CountA,
    Max,
    Min,
    Product,
    StdevS,
    StdevP,
    Sum,
    VarS,
    VarP,
    Median,
    Mode,
    Large,
    Small,
    PercentileInc,
    PercentileExc,
    QuartileInc,
    QuartileExc,
}

fn aggregate_kind(function_num: i64) -> Option<AggregateKind> {
    Some(match function_num {
        1 => AggregateKind::Average,
        2 => AggregateKind::Count,
        3 => AggregateKind::CountA,
        4 => AggregateKind::Max,
        5 => AggregateKind::Min,
        6 => AggregateKind::Product,
        7 => AggregateKind::StdevS,
        8 => AggregateKind::StdevP,
        9 => AggregateKind::Sum,
        10 => AggregateKind::VarS,
        11 => AggregateKind::VarP,
        12 => AggregateKind::Median,
        13 => AggregateKind::Mode,
        14 => AggregateKind::Large,
        15 => AggregateKind::Small,
        16 => AggregateKind::PercentileInc,
        17 => AggregateKind::QuartileInc,
        18 => AggregateKind::PercentileExc,
        19 => AggregateKind::QuartileExc,
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, Default)]
struct AggregateCollectOptions {
    ignore_errors: bool,
    ignore_hidden: bool,
    ignore_filtered: bool,
    suppress_subtotal: bool,
    suppress_aggregate: bool,
}

fn aggregate_target_excluded(
    ctx: &dyn FunctionContext,
    sheet_id: &SheetId,
    addr: CellAddr,
    options: AggregateCollectOptions,
) -> bool {
    let sheet_name = ctx
        .workbook()
        .sheet(sheet_id)
        .map(|sheet| sheet.name().as_str().to_owned())
        .unwrap_or_default();
    let hidden = ctx.row_hidden(&sheet_name, addr.row());
    let filtered = ctx.row_filtered(&sheet_name, addr.row());
    if options.ignore_filtered && filtered {
        return true;
    }
    if options.ignore_hidden && (hidden || filtered) {
        return true;
    }
    if options.suppress_subtotal && ctx.cell_formula_mentions(sheet_id, addr, &["SUBTOTAL"]) {
        return true;
    }
    if options.suppress_aggregate
        && ctx.cell_formula_mentions(sheet_id, addr, &["SUBTOTAL", "AGGREGATE"])
    {
        return true;
    }
    false
}

fn collect_aggregate_values_with_options(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    start: usize,
    end: usize,
    options: AggregateCollectOptions,
) -> FunctionResult<Vec<f64>> {
    let mut numbers = Vec::new();
    let locale = ctx.locale().clone();
    for index in start..end.min(args.len()) {
        if is_missing_slot(args, index) {
            continue;
        }
        let raw = arg_raw(ctx, args, index)?;
        match raw {
            Value::Reference(reference) => {
                let targets = ctx.populated_cells_in_reference(&reference);
                for (sheet_id, addr) in targets {
                    ctx.consume_fuel(1)?;
                    if aggregate_target_excluded(ctx, &sheet_id, addr, options) {
                        continue;
                    }
                    let value = ctx.cell_value(&sheet_id, addr)?;
                    match value {
                        Value::Number(number) => numbers.push(number),
                        Value::Error(error) if options.ignore_errors => {
                            let _ = error;
                        }
                        Value::Error(error) => return Err(error.into()),
                        _ => {}
                    }
                }
            }
            Value::Array(array) => {
                for value in array.values() {
                    ctx.consume_fuel(1)?;
                    match value {
                        Value::Number(number) => numbers.push(*number),
                        Value::Error(error) if options.ignore_errors => {
                            let _ = error;
                        }
                        Value::Error(error) => return Err((*error).into()),
                        _ => {}
                    }
                }
            }
            Value::Number(number) => numbers.push(number),
            Value::Bool(boolean) => numbers.push(if boolean { 1.0 } else { 0.0 }),
            Value::Text(text) => {
                numbers.push(coerce_to_number(&Value::Text(text), &locale)?);
            }
            Value::Empty | Value::Missing => {}
            Value::Error(error) if options.ignore_errors => {
                let _ = error;
            }
            Value::Error(error) => return Err(error.into()),
            Value::Lambda(_) => return Err(ExcelError::Value.into()),
        }
    }
    Ok(numbers)
}

fn collect_aggregate_values(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    start: usize,
    end: usize,
    ignore_errors: bool,
) -> FunctionResult<Vec<f64>> {
    collect_aggregate_values_with_options(
        ctx,
        args,
        start,
        end,
        AggregateCollectOptions {
            ignore_errors,
            ..AggregateCollectOptions::default()
        },
    )
}

fn count_non_empty_with_options(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    start: usize,
    end: usize,
    options: AggregateCollectOptions,
) -> FunctionResult<usize> {
    let mut count = 0usize;
    for index in start..end.min(args.len()) {
        if is_missing_slot(args, index) {
            continue;
        }
        let raw = arg_raw(ctx, args, index)?;
        match raw {
            Value::Reference(reference) => {
                let targets = ctx.populated_cells_in_reference(&reference);
                for (sheet_id, addr) in targets {
                    ctx.consume_fuel(1)?;
                    if aggregate_target_excluded(ctx, &sheet_id, addr, options) {
                        continue;
                    }
                    count += 1;
                }
            }
            Value::Array(array) => {
                for value in array.values() {
                    ctx.consume_fuel(1)?;
                    if !matches!(value, Value::Missing) {
                        count += 1;
                    }
                }
            }
            Value::Empty | Value::Missing => {}
            _ => count += 1,
        }
    }
    Ok(count)
}

fn mean(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let total: f64 = values.iter().sum();
    Some(total / values.len() as f64)
}

fn variance(values: &[f64], sample: bool) -> Option<f64> {
    let count = values.len();
    if count == 0 || (sample && count < 2) {
        return None;
    }
    let average = mean(values)?;
    let total: f64 = values
        .iter()
        .map(|value| {
            let difference = value - average;
            difference * difference
        })
        .sum();
    Some(total / if sample { count - 1 } else { count } as f64)
}

fn sorted(values: &[f64]) -> Vec<f64> {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted
}

fn percentile(values: &[f64], probability: f64, exclusive: bool) -> Result<f64, ExcelError> {
    if !probability.is_finite() {
        return Err(ExcelError::Num);
    }
    if values.is_empty() {
        return Err(ExcelError::Num);
    }
    if exclusive {
        if probability <= 0.0 || probability >= 1.0 {
            return Err(ExcelError::Num);
        }
    } else if !(0.0..=1.0).contains(&probability) {
        return Err(ExcelError::Num);
    }
    let values = sorted(values);
    let count = values.len() as f64;
    let rank = if exclusive {
        (count + 1.0) * probability
    } else {
        (count - 1.0) * probability + 1.0
    };
    if rank < 1.0 || rank > count {
        return Err(ExcelError::Num);
    }
    let lower = rank.floor() as usize;
    let upper = rank.ceil() as usize;
    let fraction = rank - rank.floor();
    let lower_value = values[lower.saturating_sub(1)];
    let upper_value = values[upper.saturating_sub(1).min(values.len() - 1)];
    Ok(lower_value + fraction * (upper_value - lower_value))
}

fn mode_value(values: &[f64]) -> Result<f64, ExcelError> {
    if values.is_empty() {
        return Err(ExcelError::Na);
    }
    let values = sorted(values);
    let mut best_value = values[0];
    let mut best_count = 0usize;
    let mut index = 0usize;
    while index < values.len() {
        let value = values[index];
        let mut end = index + 1;
        while end < values.len() && values[end] == value {
            end += 1;
        }
        let count = end - index;
        if count > best_count {
            best_count = count;
            best_value = value;
        }
        index = end;
    }
    if best_count < 2 {
        Err(ExcelError::Na)
    } else {
        Ok(best_value)
    }
}

fn aggregate_result(
    kind: AggregateKind,
    values: &[f64],
    k: Option<f64>,
) -> Result<Value, ExcelError> {
    let result = match kind {
        AggregateKind::Average => mean(values).ok_or(ExcelError::Div0)?,
        AggregateKind::Count | AggregateKind::CountA => values.len() as f64,
        AggregateKind::Max => {
            if values.is_empty() {
                0.0
            } else {
                values.iter().copied().fold(f64::NEG_INFINITY, f64::max)
            }
        }
        AggregateKind::Min => {
            if values.is_empty() {
                0.0
            } else {
                values.iter().copied().fold(f64::INFINITY, f64::min)
            }
        }
        AggregateKind::Product => {
            if values.is_empty() {
                0.0
            } else {
                values.iter().product()
            }
        }
        AggregateKind::StdevS => variance(values, true)
            .map(f64::sqrt)
            .ok_or(ExcelError::Div0)?,
        AggregateKind::StdevP => variance(values, false)
            .map(f64::sqrt)
            .ok_or(ExcelError::Div0)?,
        AggregateKind::Sum => values.iter().sum(),
        AggregateKind::VarS => variance(values, true).ok_or(ExcelError::Div0)?,
        AggregateKind::VarP => variance(values, false).ok_or(ExcelError::Div0)?,
        AggregateKind::Median => {
            if values.is_empty() {
                return Err(ExcelError::Num);
            }
            let sorted = sorted(values);
            let middle = sorted.len() / 2;
            if sorted.len().is_multiple_of(2) {
                (sorted[middle - 1] + sorted[middle]) / 2.0
            } else {
                sorted[middle]
            }
        }
        AggregateKind::Mode => mode_value(values)?,
        AggregateKind::Large | AggregateKind::Small => {
            let Some(k) = k else {
                return Err(ExcelError::Value);
            };
            if !k.is_finite() {
                return Err(ExcelError::Num);
            }
            let k = k.trunc();
            if k < 1.0 || k > values.len() as f64 {
                return Err(ExcelError::Num);
            }
            let index = k as usize - 1;
            let sorted = sorted(values);
            if matches!(kind, AggregateKind::Large) {
                sorted[sorted.len() - 1 - index]
            } else {
                sorted[index]
            }
        }
        AggregateKind::PercentileInc
        | AggregateKind::PercentileExc
        | AggregateKind::QuartileInc
        | AggregateKind::QuartileExc => {
            let probability = match kind {
                AggregateKind::QuartileInc | AggregateKind::QuartileExc => {
                    let Some(k) = k else {
                        return Err(ExcelError::Value);
                    };
                    if !k.is_finite() {
                        return Err(ExcelError::Num);
                    }
                    match k.trunc() as i64 {
                        0 => 0.0,
                        1 => 0.25,
                        2 => 0.5,
                        3 => 0.75,
                        4 => 1.0,
                        _ => return Err(ExcelError::Num),
                    }
                }
                _ => {
                    let Some(k) = k else {
                        return Err(ExcelError::Value);
                    };
                    k
                }
            };
            let exclusive = matches!(
                kind,
                AggregateKind::PercentileExc | AggregateKind::QuartileExc
            );
            percentile(values, probability, exclusive)?
        }
    };
    if result.is_finite() {
        Ok(number_value(result))
    } else {
        Err(ExcelError::Num)
    }
}

fn fn_subtotal(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let function_num = arg_number(ctx, args, 0)?;
    let Some(function_num) = trunc_i64(function_num) else {
        return Err(ExcelError::Value.into());
    };
    let (base_num, ignore_hidden) = if (101..=111).contains(&function_num) {
        (function_num - 100, true)
    } else {
        (function_num, false)
    };
    if !(1..=11).contains(&base_num) {
        return Err(ExcelError::Value.into());
    }
    let Some(kind) = aggregate_kind(base_num) else {
        return Err(ExcelError::Value.into());
    };
    let options = AggregateCollectOptions {
        ignore_errors: kind == AggregateKind::Count,
        ignore_hidden,
        ignore_filtered: true,
        suppress_subtotal: true,
        suppress_aggregate: false,
    };
    if kind == AggregateKind::CountA {
        let count = count_non_empty_with_options(ctx, args, 1, args.len(), options)?;
        return Ok(Value::Number(count as f64));
    }
    let values = collect_aggregate_values_with_options(ctx, args, 1, args.len(), options)?;
    aggregate_result(kind, &values, None).map_err(Into::into)
}

fn fn_aggregate(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let function_num = arg_number(ctx, args, 0)?;
    let options_number = arg_number(ctx, args, 1)?;
    if !options_number.is_finite() || !(0.0..=7.0).contains(&options_number.trunc()) {
        return Err(ExcelError::Value.into());
    }
    let option_code = options_number.trunc() as i64;
    let Some(function_num) = trunc_i64(function_num) else {
        return Err(ExcelError::Value.into());
    };
    let Some(kind) = aggregate_kind(function_num) else {
        return Err(ExcelError::Value.into());
    };
    let ignore_errors = matches!(option_code, 2 | 3 | 6 | 7);
    let ignore_hidden = matches!(option_code, 1 | 3 | 5 | 7);
    let suppress_nested = option_code <= 3;
    let k_required = matches!(
        kind,
        AggregateKind::Large
            | AggregateKind::Small
            | AggregateKind::PercentileInc
            | AggregateKind::PercentileExc
            | AggregateKind::QuartileInc
            | AggregateKind::QuartileExc
    );
    let (end, k) = if k_required {
        if args.len() < 4 {
            return Err(ExcelError::Value.into());
        }
        (args.len() - 1, Some(arg_number(ctx, args, args.len() - 1)?))
    } else {
        (args.len(), None)
    };
    let collect_options = AggregateCollectOptions {
        ignore_errors: ignore_errors || matches!(kind, AggregateKind::Count),
        ignore_hidden,
        ignore_filtered: false,
        suppress_subtotal: suppress_nested,
        suppress_aggregate: suppress_nested,
    };
    if kind == AggregateKind::CountA {
        let count = count_non_empty_with_options(ctx, args, 2, end, collect_options)?;
        return Ok(Value::Number(count as f64));
    }
    let values = collect_aggregate_values_with_options(ctx, args, 2, end, collect_options)?;
    aggregate_result(kind, &values, k).map_err(Into::into)
}

fn fn_sumsq(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let numbers = collect_aggregate_numbers(ctx, args)?;
    let mut total = 0.0;
    for number in numbers {
        total += number * number;
    }
    Ok(number_value(total))
}

fn fn_percentof(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let subset = collect_aggregate_values(ctx, args, 0, 1, false)?;
    let all = collect_aggregate_values(ctx, args, 1, 2, false)?;
    let subset_sum: f64 = subset.iter().sum();
    let all_sum: f64 = all.iter().sum();
    if all_sum == 0.0 {
        return Err(ExcelError::Div0.into());
    }
    Ok(number_value(subset_sum / all_sum))
}

const MAX_MATRIX_DIM: usize = 128;

fn matrix_dimension_exceeded() -> FunctionError {
    FunctionError::Eval(EvalError::ResourceLimitExceeded {
        resource: "matrix_dimension",
        limit: MAX_MATRIX_DIM as u64,
    })
}

fn matrix_from_arg(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<(usize, usize, Vec<Vec<f64>>)> {
    let raw = arg_raw(ctx, args, index)?;
    if let Value::Error(error) = raw {
        return Err(error.into());
    }
    let array = value_to_array(ctx, &raw)?;
    let rows = array.rows();
    let cols = array.cols();
    if rows > MAX_MATRIX_DIM || cols > MAX_MATRIX_DIM {
        return Err(matrix_dimension_exceeded());
    }
    let mut matrix = Vec::with_capacity(rows);
    for row_index in 0..rows {
        let mut row = Vec::with_capacity(cols);
        for col_index in 0..cols {
            let Some(value) = array.get(row_index, col_index) else {
                return Err(ExcelError::Value.into());
            };
            match value {
                Value::Number(number) => {
                    if !number.is_finite() {
                        return Err(ExcelError::Num.into());
                    }
                    row.push(*number);
                }
                Value::Error(error) => return Err((*error).into()),
                _ => return Err(ExcelError::Value.into()),
            }
        }
        matrix.push(row);
    }
    Ok((rows, cols, matrix))
}

fn consume_matrix_fuel(ctx: &mut dyn FunctionContext, operations: usize) -> FunctionResult<()> {
    let steps = u64::try_from(operations.max(1)).unwrap_or(u64::MAX);
    ctx.consume_fuel(steps)?;
    Ok(())
}

#[expect(
    clippy::needless_range_loop,
    reason = "index loop keeps row/column coordinates explicit"
)]
fn fn_mdeterm(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let (rows, cols, mut matrix) = matrix_from_arg(ctx, args, 0)?;
    if rows != cols {
        return Err(ExcelError::Value.into());
    }
    let n = rows;
    consume_matrix_fuel(ctx, n.saturating_mul(n).saturating_mul(n))?;
    let mut determinant = 1.0;
    let mut sign = 1.0;
    for col in 0..n {
        let mut pivot_row = col;
        let mut pivot_abs = matrix[col][col].abs();
        for row in (col + 1)..n {
            let candidate = matrix[row][col].abs();
            if candidate > pivot_abs {
                pivot_abs = candidate;
                pivot_row = row;
            }
        }
        if pivot_abs == 0.0 {
            return Ok(Value::Number(0.0));
        }
        if pivot_row != col {
            matrix.swap(col, pivot_row);
            sign = -sign;
        }
        let pivot = matrix[col][col];
        determinant *= pivot;
        for row in (col + 1)..n {
            let factor = matrix[row][col] / pivot;
            for inner in (col + 1)..n {
                matrix[row][inner] -= factor * matrix[col][inner];
            }
        }
    }
    let result = determinant * sign;
    if result.is_finite() {
        Ok(Value::Number(result))
    } else {
        Ok(Value::Error(ExcelError::Num))
    }
}

#[expect(
    clippy::needless_range_loop,
    reason = "index loop keeps row/column coordinates explicit"
)]
fn fn_minverse(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let (rows, cols, matrix) = matrix_from_arg(ctx, args, 0)?;
    if rows != cols {
        return Err(ExcelError::Value.into());
    }
    let n = rows;
    consume_matrix_fuel(ctx, n.saturating_mul(n).saturating_mul(n))?;
    let mut augmented = vec![vec![0.0f64; n.saturating_mul(2)]; n];
    for row in 0..n {
        for col in 0..n {
            augmented[row][col] = matrix[row][col];
        }
        augmented[row][n + row] = 1.0;
    }
    for col in 0..n {
        let mut pivot_row = col;
        let mut pivot_abs = augmented[col][col].abs();
        for row in (col + 1)..n {
            let candidate = augmented[row][col].abs();
            if candidate > pivot_abs {
                pivot_abs = candidate;
                pivot_row = row;
            }
        }
        if pivot_abs <= 1e-14 {
            return Err(ExcelError::Num.into());
        }
        if pivot_row != col {
            augmented.swap(col, pivot_row);
        }
        let pivot = augmented[col][col];
        for value in &mut augmented[col] {
            *value /= pivot;
        }
        for row in 0..n {
            if row == col {
                continue;
            }
            let factor = augmented[row][col];
            if factor == 0.0 {
                continue;
            }
            for inner in 0..augmented[row].len() {
                augmented[row][inner] -= factor * augmented[col][inner];
            }
        }
    }
    let mut values = Vec::with_capacity(n.saturating_mul(n));
    for row in 0..n {
        for col in 0..n {
            let value = augmented[row][n + col];
            if !value.is_finite() {
                return Err(ExcelError::Num.into());
            }
            values.push(Value::Number(value));
        }
    }
    let result = ctx.make_array(n, n, values)?;
    Ok(Value::Array(result))
}

#[expect(
    clippy::needless_range_loop,
    reason = "index loop keeps row/column coordinates explicit"
)]
fn fn_mmult(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let (rows_a, cols_a, a) = matrix_from_arg(ctx, args, 0)?;
    let (rows_b, cols_b, b) = matrix_from_arg(ctx, args, 1)?;
    if cols_a != rows_b {
        return Err(ExcelError::Value.into());
    }
    consume_matrix_fuel(ctx, rows_a.saturating_mul(cols_a).saturating_mul(cols_b))?;
    let mut values = Vec::with_capacity(rows_a.saturating_mul(cols_b));
    for row in 0..rows_a {
        for col in 0..cols_b {
            let mut total = 0.0;
            for inner in 0..cols_a {
                total += a[row][inner] * b[inner][col];
            }
            if !total.is_finite() {
                return Err(ExcelError::Num.into());
            }
            values.push(Value::Number(total));
        }
    }
    let result = ctx.make_array(rows_a, cols_b, values)?;
    Ok(Value::Array(result))
}

fn fn_munit(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let number = arg_number(ctx, args, 0)?;
    let Some(dimension) = trunc_i64(number) else {
        return Err(ExcelError::Value.into());
    };
    if dimension < 1 {
        return Err(ExcelError::Value.into());
    }
    let dimension = usize::try_from(dimension).map_err(|_| ExcelError::Value)?;
    if dimension > MAX_MATRIX_DIM {
        return Err(matrix_dimension_exceeded());
    }
    consume_matrix_fuel(ctx, dimension.saturating_mul(dimension))?;
    let mut values = Vec::with_capacity(dimension.saturating_mul(dimension));
    for row in 0..dimension {
        for col in 0..dimension {
            values.push(Value::Number(if row == col { 1.0 } else { 0.0 }));
        }
    }
    let result = ctx.make_array(dimension, dimension, values)?;
    Ok(Value::Array(result))
}
