//! Engineering worksheet functions (M6-13).
//!
//! Implements the complete engineering inventory: base conversions
//! (`BIN2*`/`DEC2*`/`HEX2*`/`OCT2*`) with Excel's 10-character two's-complement
//! conventions, bounded bitwise functions (`BITAND`, `BITOR`, `BITXOR`,
//! `BITLSHIFT`, `BITRSHIFT`), complex numbers (`COMPLEX` and all `IM*`
//! functions with `i`/`j` suffixes), Bessel functions (`BESSELI`, `BESSELJ`,
//! `BESSELK`, `BESSELY`), error functions (`ERF`, `ERF.PRECISE`, `ERFC`,
//! `ERFC.PRECISE`), comparison helpers (`DELTA`, `GESTEP`), and the full
//! `CONVERT` unit/prefix table including temperature and binary prefixes.
//!
//! # Determinism and limits
//!
//! Base conversions limit inputs to 10 binary/octal/hex digits and apply
//! sign-extension/two's-complement exactly as documented by Excel. Bitwise
//! functions truncate fractional inputs, require values in `0..=2^48-1`, and
//! `BITLSHIFT`/`BITRSHIFT` accept shift amounts in `-53..=53`. Complex
//! functions parse a strict `a+bi`/`a+bj` grammar and emit canonical text in
//! the operand suffix. Bessel series/asymptotic expansions are deterministic,
//! bounded, and reject invalid orders/domains with `#NUM!`. All calculations
//! use plain IEEE-754 arithmetic and standard elementary functions (no host
//! math FFI or ambient state) and are wasm32-compatible.

use std::f64::consts::{LN_2, LN_10, PI};

use teburu_core::value::ExcelError;

use crate::coerce::{Locale, coerce_to_number, coerce_to_text, format_number_general};
use crate::error::FunctionResult;
use crate::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use crate::special;
use crate::value::{Array, Value};

use super::{
    arg_number, arg_raw, arg_text, arg_value, is_missing_slot, meta, register_native, trunc_i64,
};

fn cat() -> FunctionCategory {
    FunctionCategory::Engineering
}

pub(crate) fn register(registry: &mut FunctionRegistry) -> Result<(), RegistryError> {
    let c = cat();
    register_native(
        registry,
        meta("BESSELI", 2, Some(2), c),
        "BESSELI",
        fn_besseli,
    )?;
    register_native(
        registry,
        meta("BESSELJ", 2, Some(2), c),
        "BESSELJ",
        fn_besselj,
    )?;
    register_native(
        registry,
        meta("BESSELK", 2, Some(2), c),
        "BESSELK",
        fn_besselk,
    )?;
    register_native(
        registry,
        meta("BESSELY", 2, Some(2), c),
        "BESSELY",
        fn_bessely,
    )?;
    for (name, min, max) in [
        ("BIN2DEC", 1, 1),
        ("BIN2HEX", 1, 2),
        ("BIN2OCT", 1, 2),
        ("DEC2BIN", 1, 2),
        ("DEC2HEX", 1, 2),
        ("DEC2OCT", 1, 2),
        ("HEX2BIN", 1, 2),
        ("HEX2DEC", 1, 1),
        ("HEX2OCT", 1, 2),
        ("OCT2BIN", 1, 2),
        ("OCT2DEC", 1, 1),
        ("OCT2HEX", 1, 2),
    ] {
        let func: fn(&mut dyn FunctionContext, &[CallArg<'_>]) -> FunctionResult<Value> = match name
        {
            "BIN2DEC" => fn_bin2dec,
            "BIN2HEX" => fn_bin2hex,
            "BIN2OCT" => fn_bin2oct,
            "DEC2BIN" => fn_dec2bin,
            "DEC2HEX" => fn_dec2hex,
            "DEC2OCT" => fn_dec2oct,
            "HEX2BIN" => fn_hex2bin,
            "HEX2DEC" => fn_hex2dec,
            "HEX2OCT" => fn_hex2oct,
            "OCT2BIN" => fn_oct2bin,
            "OCT2DEC" => fn_oct2dec,
            _ => fn_oct2hex,
        };
        register_native(
            registry,
            meta(name, min, Some(max), c),
            leak_name(name),
            func,
        )?;
    }
    register_native(
        registry,
        meta("BITAND", 2, Some(2), c).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "BITAND",
        fn_bitand,
    )?;
    register_native(
        registry,
        meta("BITOR", 2, Some(2), c).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "BITOR",
        fn_bitor,
    )?;
    register_native(
        registry,
        meta("BITXOR", 2, Some(2), c).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "BITXOR",
        fn_bitxor,
    )?;
    register_native(
        registry,
        meta("BITLSHIFT", 2, Some(2), c).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "BITLSHIFT",
        fn_bitlshift,
    )?;
    register_native(
        registry,
        meta("BITRSHIFT", 2, Some(2), c).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "BITRSHIFT",
        fn_bitrshift,
    )?;
    register_native(
        registry,
        meta("COMPLEX", 2, Some(3), c),
        "COMPLEX",
        fn_complex,
    )?;
    register_native(
        registry,
        meta("CONVERT", 3, Some(3), c).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "CONVERT",
        fn_convert,
    )?;
    register_native(
        registry,
        meta("DELTA", 1, Some(2), c).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "DELTA",
        fn_delta,
    )?;
    register_native(registry, meta("ERF", 1, Some(2), c), "ERF", fn_erf)?;
    register_native(
        registry,
        meta("ERF.PRECISE", 1, Some(1), c),
        "ERF.PRECISE",
        fn_erf_precise,
    )?;
    register_native(registry, meta("ERFC", 1, Some(1), c), "ERFC", fn_erfc)?;
    register_native(
        registry,
        meta("ERFC.PRECISE", 1, Some(1), c),
        "ERFC.PRECISE",
        fn_erfc_precise,
    )?;
    register_native(
        registry,
        meta("GESTEP", 1, Some(2), c).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "GESTEP",
        fn_gestep,
    )?;
    for (name, min, max) in [
        ("IMABS", 1, 1),
        ("IMAGINARY", 1, 1),
        ("IMARGUMENT", 1, 1),
        ("IMCONJUGATE", 1, 1),
        ("IMCOS", 1, 1),
        ("IMCOSH", 1, 1),
        ("IMCOT", 1, 1),
        ("IMCSC", 1, 1),
        ("IMCSCH", 1, 1),
        ("IMDIV", 2, 2),
        ("IMEXP", 1, 1),
        ("IMLN", 1, 1),
        ("IMLOG10", 1, 1),
        ("IMLOG2", 1, 1),
        ("IMPOWER", 2, 2),
        ("IMREAL", 1, 1),
        ("IMSEC", 1, 1),
        ("IMSECH", 1, 1),
        ("IMSIN", 1, 1),
        ("IMSINH", 1, 1),
        ("IMSQRT", 1, 1),
        ("IMSUB", 2, 2),
        ("IMTAN", 1, 1),
    ] {
        let func: fn(&mut dyn FunctionContext, &[CallArg<'_>]) -> FunctionResult<Value> = match name
        {
            "IMABS" => im_abs,
            "IMAGINARY" => im_imaginary,
            "IMARGUMENT" => im_argument,
            "IMCONJUGATE" => im_conjugate,
            "IMCOS" => im_cos,
            "IMCOSH" => im_cosh,
            "IMCOT" => im_cot,
            "IMCSC" => im_csc,
            "IMCSCH" => im_csch,
            "IMDIV" => im_div,
            "IMEXP" => im_exp,
            "IMLN" => im_ln,
            "IMLOG10" => im_log10,
            "IMLOG2" => im_log2,
            "IMPOWER" => im_power,
            "IMREAL" => im_real,
            "IMSEC" => im_sec,
            "IMSECH" => im_sech,
            "IMSIN" => im_sin,
            "IMSINH" => im_sinh,
            "IMSQRT" => im_sqrt,
            "IMSUB" => im_sub,
            _ => im_tan,
        };
        register_native(
            registry,
            meta(name, min, Some(max), c),
            leak_name(name),
            func,
        )?;
    }
    register_native(
        registry,
        meta("IMPRODUCT", 1, None, c)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "IMPRODUCT",
        im_product,
    )?;
    register_native(
        registry,
        meta("IMSUM", 1, None, c)
            .with_arg_mode(ArgMode::Reference)
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "IMSUM",
        im_sum,
    )?;
    Ok(())
}

// The registry requires `'static` names; the loops above only use the fixed
// uppercase inventory names, so leaking is avoided by using this small table.
fn leak_name(name: &str) -> &'static str {
    match name {
        "BIN2DEC" => "BIN2DEC",
        "BIN2HEX" => "BIN2HEX",
        "BIN2OCT" => "BIN2OCT",
        "DEC2BIN" => "DEC2BIN",
        "DEC2HEX" => "DEC2HEX",
        "DEC2OCT" => "DEC2OCT",
        "HEX2BIN" => "HEX2BIN",
        "HEX2DEC" => "HEX2DEC",
        "HEX2OCT" => "HEX2OCT",
        "OCT2BIN" => "OCT2BIN",
        "OCT2DEC" => "OCT2DEC",
        "OCT2HEX" => "OCT2HEX",
        "IMABS" => "IMABS",
        "IMAGINARY" => "IMAGINARY",
        "IMARGUMENT" => "IMARGUMENT",
        "IMCONJUGATE" => "IMCONJUGATE",
        "IMCOS" => "IMCOS",
        "IMCOSH" => "IMCOSH",
        "IMCOT" => "IMCOT",
        "IMCSC" => "IMCSC",
        "IMCSCH" => "IMCSCH",
        "IMDIV" => "IMDIV",
        "IMEXP" => "IMEXP",
        "IMLN" => "IMLN",
        "IMLOG10" => "IMLOG10",
        "IMLOG2" => "IMLOG2",
        "IMPOWER" => "IMPOWER",
        "IMREAL" => "IMREAL",
        "IMSEC" => "IMSEC",
        "IMSECH" => "IMSECH",
        "IMSIN" => "IMSIN",
        "IMSINH" => "IMSINH",
        "IMSQRT" => "IMSQRT",
        "IMSUB" => "IMSUB",
        "IMTAN" => "IMTAN",
        _ => "UNKNOWN",
    }
}

fn excel_from(result: Result<Value, ExcelError>) -> FunctionResult<Value> {
    match result {
        Ok(value) => Ok(value),
        Err(error) => Ok(Value::Error(error)),
    }
}

fn finite_value(value: f64) -> Result<Value, ExcelError> {
    if value.is_finite() {
        Ok(Value::Number(value))
    } else {
        Err(ExcelError::Num)
    }
}

fn number_arg(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> Result<f64, ExcelError> {
    arg_number(ctx, args, index).map_err(|error| match error {
        crate::error::FunctionError::Excel(error) => error,
        crate::error::FunctionError::Eval(_) => ExcelError::Num,
    })
}

// ---------------------------------------------------------------------------
// Base conversions
// ---------------------------------------------------------------------------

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
        crate::error::FunctionError::Excel(error) => error,
        crate::error::FunctionError::Eval(_) => ExcelError::Num,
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
    if value == 0 {
        return "0".to_owned();
    }
    const DIGITS: &[u8] = b"0123456789ABCDEF";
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
            2 => 10,
            8 => 10,
            16 => 10,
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
        crate::error::FunctionError::Excel(error) => error,
        crate::error::FunctionError::Eval(_) => ExcelError::Num,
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

fn fn_bin2dec(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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

fn fn_bin2hex(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    base_convert_to(ctx, args, 2, 10, 16, 40)
}

fn fn_bin2oct(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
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
            crate::error::FunctionError::Excel(error) => error,
            crate::error::FunctionError::Eval(_) => ExcelError::Num,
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

fn fn_dec2bin(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    decimal_to_base(ctx, args, 2, 10)
}

fn fn_dec2hex(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    decimal_to_base(ctx, args, 16, 40)
}

fn fn_dec2oct(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    decimal_to_base(ctx, args, 8, 30)
}

fn fn_hex2bin(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    base_convert_to(ctx, args, 16, 40, 2, 10)
}

fn fn_hex2dec(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    excel_from(parsed_base_signed(ctx, args, 16, 40).and_then(|value| finite_value(value as f64)))
}

fn fn_hex2oct(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    base_convert_to(ctx, args, 16, 40, 8, 30)
}

fn fn_oct2bin(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    base_convert_to(ctx, args, 8, 30, 2, 10)
}

fn fn_oct2dec(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    excel_from(parsed_base_signed(ctx, args, 8, 30).and_then(|value| finite_value(value as f64)))
}

fn fn_oct2hex(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    base_convert_to(ctx, args, 8, 30, 16, 40)
}

// ---------------------------------------------------------------------------
// Bitwise functions
// ---------------------------------------------------------------------------

const MAX_BIT_VALUE: u64 = (1u64 << 48) - 1;

fn bit_operand(raw: &Value, locale: &Locale) -> Result<u64, ExcelError> {
    let number = match raw {
        Value::Error(error) => return Err(*error),
        Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => return Err(ExcelError::Value),
        other => coerce_to_number(other, locale)?,
    };
    if !number.is_finite() {
        return Err(ExcelError::Num);
    }
    let truncated = number.trunc();
    if truncated < 0.0 || truncated > MAX_BIT_VALUE as f64 {
        return Err(ExcelError::Num);
    }
    Ok(truncated as u64)
}

fn bit_binary(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    op: fn(u64, u64) -> u64,
) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let locale = ctx.locale().clone();
        let left_raw = arg_value(ctx, args, 0).map_err(|error| match error {
            crate::error::FunctionError::Excel(error) => error,
            crate::error::FunctionError::Eval(_) => ExcelError::Num,
        })?;
        let right_raw = arg_value(ctx, args, 1).map_err(|error| match error {
            crate::error::FunctionError::Excel(error) => error,
            crate::error::FunctionError::Eval(_) => ExcelError::Num,
        })?;
        let left = bit_operand(&left_raw, &locale)?;
        let right = bit_operand(&right_raw, &locale)?;
        finite_value(op(left, right) as f64)
    })();
    excel_from(result)
}

fn fn_bitand(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    bit_binary(ctx, args, |left, right| left & right)
}

fn fn_bitor(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    bit_binary(ctx, args, |left, right| left | right)
}

fn fn_bitxor(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    bit_binary(ctx, args, |left, right| left ^ right)
}

fn bit_shift(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    left_shift: bool,
) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let locale = ctx.locale().clone();
        let value_raw = arg_value(ctx, args, 0).map_err(|error| match error {
            crate::error::FunctionError::Excel(error) => error,
            crate::error::FunctionError::Eval(_) => ExcelError::Num,
        })?;
        let shift_raw = arg_value(ctx, args, 1).map_err(|error| match error {
            crate::error::FunctionError::Excel(error) => error,
            crate::error::FunctionError::Eval(_) => ExcelError::Num,
        })?;
        let value = bit_operand(&value_raw, &locale)?;
        let shift_number = match &shift_raw {
            Value::Error(error) => return Err(*error),
            Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => {
                return Err(ExcelError::Value);
            }
            other => coerce_to_number(other, &locale)?,
        };
        if !shift_number.is_finite() {
            return Err(ExcelError::Num);
        }
        let Some(shift) = trunc_i64(shift_number) else {
            return Err(ExcelError::Num);
        };
        if !(-53..=53).contains(&shift) {
            return Err(ExcelError::Num);
        }
        let effective = if left_shift { shift } else { -shift };
        let result = if effective >= 0 {
            if effective > 63 {
                return Err(ExcelError::Num);
            }
            let shifted = (u128::from(value)) << (effective as u32);
            if shifted > u128::from(MAX_BIT_VALUE) {
                return Err(ExcelError::Num);
            }
            u64::try_from(shifted).map_err(|_| ExcelError::Num)?
        } else {
            let right = (-effective) as u32;
            if right > 63 { 0 } else { value >> right }
        };
        finite_value(result as f64)
    })();
    excel_from(result)
}

fn fn_bitlshift(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    bit_shift(ctx, args, true)
}

fn fn_bitrshift(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    bit_shift(ctx, args, false)
}

// ---------------------------------------------------------------------------
// Complex numbers
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct Complex {
    re: f64,
    im: f64,
    suffix: char,
}

impl Complex {
    fn new(re: f64, im: f64, suffix: char) -> Self {
        Self { re, im, suffix }
    }

    fn is_finite(self) -> bool {
        self.re.is_finite() && self.im.is_finite()
    }

    fn add(self, other: Self) -> Self {
        Self::new(
            self.re + other.re,
            self.im + other.im,
            self.suffix_or(other),
        )
    }

    fn sub(self, other: Self) -> Self {
        Self::new(
            self.re - other.re,
            self.im - other.im,
            self.suffix_or(other),
        )
    }

    fn mul(self, other: Self) -> Self {
        Self::new(
            self.re * other.re - self.im * other.im,
            self.re * other.im + self.im * other.re,
            self.suffix_or(other),
        )
    }

    fn div(self, other: Self) -> Result<Self, ExcelError> {
        let denom = other.re * other.re + other.im * other.im;
        if denom == 0.0 || !denom.is_finite() {
            return Err(ExcelError::Num);
        }
        Ok(Self::new(
            (self.re * other.re + self.im * other.im) / denom,
            (self.im * other.re - self.re * other.im) / denom,
            self.suffix_or(other),
        ))
    }

    fn suffix_or(self, _other: Self) -> char {
        self.suffix
    }

    fn scale(self, factor: f64) -> Self {
        Self::new(self.re * factor, self.im * factor, self.suffix)
    }
}

fn parse_strict_number(text: &str) -> Result<f64, ExcelError> {
    if text.is_empty() {
        return Err(ExcelError::Num);
    }
    let bytes = text.as_bytes();
    let mut index = 0usize;
    if bytes[index] == b'+' || bytes[index] == b'-' {
        index += 1;
    }
    let mut saw_digit = false;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        saw_digit = true;
        index += 1;
    }
    if index < bytes.len() && bytes[index] == b'.' {
        index += 1;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            saw_digit = true;
            index += 1;
        }
    }
    if !saw_digit {
        return Err(ExcelError::Num);
    }
    if index < bytes.len() && (bytes[index] == b'e' || bytes[index] == b'E') {
        index += 1;
        if index < bytes.len() && (bytes[index] == b'+' || bytes[index] == b'-') {
            index += 1;
        }
        let exponent_start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index == exponent_start {
            return Err(ExcelError::Num);
        }
    }
    if index != bytes.len() {
        return Err(ExcelError::Num);
    }
    let parsed: f64 = text.parse().map_err(|_| ExcelError::Num)?;
    if parsed.is_finite() {
        Ok(parsed)
    } else {
        Err(ExcelError::Num)
    }
}

fn parse_complex_text(input: &str) -> Result<Complex, ExcelError> {
    let text = input.trim();
    if text.is_empty() {
        return Err(ExcelError::Num);
    }
    let last = text.chars().last().ok_or(ExcelError::Num)?;
    if last != 'i' && last != 'j' {
        let value = parse_strict_number(text)?;
        return Ok(Complex::new(value, 0.0, 'i'));
    }
    let suffix = last;
    let body = &text[..text.len() - last.len_utf8()];
    if body.contains('i') || body.contains('j') {
        return Err(ExcelError::Num);
    }
    if body.is_empty() {
        return Ok(Complex::new(0.0, 1.0, suffix));
    }
    if body == "+" {
        return Ok(Complex::new(0.0, 1.0, suffix));
    }
    if body == "-" {
        return Ok(Complex::new(0.0, -1.0, suffix));
    }
    // Find the last sign that is not part of the exponent and not the leading sign.
    let mut split: Option<usize> = None;
    let chars: Vec<char> = body.chars().collect();
    for index in 0..chars.len() {
        let ch = chars[index];
        if (ch == '+' || ch == '-') && index > 0 {
            let previous = chars[index - 1];
            if previous != 'e' && previous != 'E' {
                split = Some(index);
            }
        }
    }
    if let Some(split_index) = split {
        let real_part: String = chars[..split_index].iter().collect();
        let imag_part: String = chars[split_index..].iter().collect();
        let re = parse_strict_number(&real_part)?;
        let im = if imag_part == "+" {
            1.0
        } else if imag_part == "-" {
            -1.0
        } else {
            parse_strict_number(&imag_part)?
        };
        Ok(Complex::new(re, im, suffix))
    } else {
        let im = parse_strict_number(body)?;
        Ok(Complex::new(0.0, im, suffix))
    }
}

fn complex_arg(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> Result<Complex, ExcelError> {
    let raw = arg_raw(ctx, args, index).map_err(|error| match error {
        crate::error::FunctionError::Excel(error) => error,
        crate::error::FunctionError::Eval(_) => ExcelError::Num,
    })?;
    let raw = match raw {
        Value::Array(array) if array.len() == 1 => array.get(0, 0).cloned().unwrap_or(Value::Empty),
        Value::Reference(reference) => {
            let array = ctx
                .reference_to_array(&reference)
                .map_err(|_| ExcelError::Value)?;
            array.get(0, 0).cloned().unwrap_or(Value::Empty)
        }
        other => other,
    };
    let locale = ctx.locale().clone();
    match raw {
        Value::Error(error) => Err(error),
        Value::Number(number) => {
            if number.is_finite() {
                Ok(Complex::new(number, 0.0, 'i'))
            } else {
                Err(ExcelError::Num)
            }
        }
        Value::Text(text) => parse_complex_text(&text),
        Value::Empty | Value::Missing => Ok(Complex::new(0.0, 0.0, 'i')),
        Value::Bool(_) => {
            let text = coerce_to_text(&raw, &locale)?;
            parse_complex_text(&text)
        }
        Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => Err(ExcelError::Value),
    }
}

fn clean_zero(value: f64) -> f64 {
    if value == 0.0 { 0.0 } else { value }
}

fn format_complex(value: Complex, locale: &Locale) -> Result<String, ExcelError> {
    if !value.is_finite() {
        return Err(ExcelError::Num);
    }
    let re = clean_zero(value.re);
    let im = clean_zero(value.im);
    let suffix = value.suffix;
    if im == 0.0 {
        return Ok(format_number_general(re, locale));
    }
    let imag_text = if im == 1.0 {
        suffix.to_string()
    } else if im == -1.0 {
        format!("-{suffix}")
    } else {
        format!("{}{}", format_number_general(im, locale), suffix)
    };
    if re == 0.0 {
        return Ok(imag_text);
    }
    if im > 0.0 {
        let positive = if im == 1.0 {
            format!("+{suffix}")
        } else {
            format!("+{}{}", format_number_general(im, locale), suffix)
        };
        Ok(format!("{}{}", format_number_general(re, locale), positive))
    } else {
        let negative = if im == -1.0 {
            format!("-{suffix}")
        } else {
            format!("{}{}", format_number_general(im, locale), suffix)
        };
        Ok(format!("{}{}", format_number_general(re, locale), negative))
    }
}

fn complex_result(value: Complex, ctx: &dyn FunctionContext) -> Result<Value, ExcelError> {
    if !value.is_finite() {
        return Err(ExcelError::Num);
    }
    let text = format_complex(value, ctx.locale())?;
    Ok(Value::Text(text))
}

fn complex_unary(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    func: fn(Complex) -> Result<Complex, ExcelError>,
) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let value = complex_arg(ctx, args, 0)?;
        let out = func(value)?;
        complex_result(out, ctx)
    })();
    excel_from(result)
}

fn complex_binary(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    func: fn(Complex, Complex) -> Result<Complex, ExcelError>,
) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let left = complex_arg(ctx, args, 0)?;
        let right = complex_arg(ctx, args, 1)?;
        let out = func(left, right)?;
        complex_result(out, ctx)
    })();
    excel_from(result)
}

fn fn_complex(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let re = number_arg(ctx, args, 0)?;
        let im = number_arg(ctx, args, 1)?;
        let suffix = if is_missing_slot(args, 2) {
            "i".to_owned()
        } else {
            arg_text(ctx, args, 2).map_err(|error| match error {
                crate::error::FunctionError::Excel(error) => error,
                crate::error::FunctionError::Eval(_) => ExcelError::Value,
            })?
        };
        if suffix != "i" && suffix != "j" {
            return Err(ExcelError::Value);
        }
        let suffix_char = suffix.chars().next().unwrap_or('i');
        if !re.is_finite() || !im.is_finite() {
            return Err(ExcelError::Num);
        }
        let complex = Complex::new(re, im, suffix_char);
        let text = format_complex(complex, ctx.locale())?;
        Ok(Value::Text(text))
    })();
    excel_from(result)
}

fn im_abs(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let value = complex_arg(ctx, args, 0)?;
        finite_value(value.re.hypot(value.im))
    })();
    excel_from(result)
}

fn im_imaginary(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let value = complex_arg(ctx, args, 0)?;
        finite_value(value.im)
    })();
    excel_from(result)
}

fn im_real(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let value = complex_arg(ctx, args, 0)?;
        finite_value(value.re)
    })();
    excel_from(result)
}

fn im_argument(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let value = complex_arg(ctx, args, 0)?;
        if value.re == 0.0 && value.im == 0.0 {
            return Err(ExcelError::Div0);
        }
        finite_value(value.im.atan2(value.re))
    })();
    excel_from(result)
}

fn im_conjugate(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_unary(ctx, args, |value| {
        Ok(Complex::new(value.re, -value.im, value.suffix))
    })
}

fn im_cos(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        Ok(Complex::new(
            z.re.cos() * z.im.cosh(),
            -z.re.sin() * z.im.sinh(),
            z.suffix,
        ))
    })
}

fn im_cosh(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        Ok(Complex::new(
            z.re.cosh() * z.im.cos(),
            z.re.sinh() * z.im.sin(),
            z.suffix,
        ))
    })
}

fn im_sin(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        Ok(Complex::new(
            z.re.sin() * z.im.cosh(),
            z.re.cos() * z.im.sinh(),
            z.suffix,
        ))
    })
}

fn im_sinh(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        Ok(Complex::new(
            z.re.sinh() * z.im.cos(),
            z.re.cosh() * z.im.sin(),
            z.suffix,
        ))
    })
}

fn im_tan(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        let sin = Complex::new(z.re.sin() * z.im.cosh(), z.re.cos() * z.im.sinh(), z.suffix);
        let cos = Complex::new(
            z.re.cos() * z.im.cosh(),
            -z.re.sin() * z.im.sinh(),
            z.suffix,
        );
        sin.div(cos)
    })
}

fn im_cot(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        let sin = Complex::new(z.re.sin() * z.im.cosh(), z.re.cos() * z.im.sinh(), z.suffix);
        let cos = Complex::new(
            z.re.cos() * z.im.cosh(),
            -z.re.sin() * z.im.sinh(),
            z.suffix,
        );
        cos.div(sin)
    })
}

fn im_sec(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        let cos = Complex::new(
            z.re.cos() * z.im.cosh(),
            -z.re.sin() * z.im.sinh(),
            z.suffix,
        );
        Complex::new(1.0, 0.0, z.suffix).div(cos)
    })
}

fn im_csc(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        let sin = Complex::new(z.re.sin() * z.im.cosh(), z.re.cos() * z.im.sinh(), z.suffix);
        Complex::new(1.0, 0.0, z.suffix).div(sin)
    })
}

fn im_sech(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        let cosh = Complex::new(z.re.cosh() * z.im.cos(), z.re.sinh() * z.im.sin(), z.suffix);
        Complex::new(1.0, 0.0, z.suffix).div(cosh)
    })
}

fn im_csch(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        let sinh = Complex::new(z.re.sinh() * z.im.cos(), z.re.cosh() * z.im.sin(), z.suffix);
        Complex::new(1.0, 0.0, z.suffix).div(sinh)
    })
}

fn im_exp(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        let magnitude = z.re.exp();
        if !magnitude.is_finite() {
            return Err(ExcelError::Num);
        }
        Ok(Complex::new(
            magnitude * z.im.cos(),
            magnitude * z.im.sin(),
            z.suffix,
        ))
    })
}

fn complex_ln(z: Complex) -> Result<Complex, ExcelError> {
    let magnitude = z.re.hypot(z.im);
    if magnitude == 0.0 || !magnitude.is_finite() {
        return Err(ExcelError::Num);
    }
    Ok(Complex::new(magnitude.ln(), z.im.atan2(z.re), z.suffix))
}

fn im_ln(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_unary(ctx, args, complex_ln)
}

fn im_log10(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        let ln = complex_ln(z)?;
        Ok(ln.scale(1.0 / LN_10))
    })
}

fn im_log2(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        let ln = complex_ln(z)?;
        Ok(ln.scale(1.0 / LN_2))
    })
}

fn im_sqrt(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_unary(ctx, args, |z| {
        if z.im == 0.0 {
            if z.re >= 0.0 {
                return Ok(Complex::new(z.re.sqrt(), 0.0, z.suffix));
            }
            return Ok(Complex::new(0.0, (-z.re).sqrt(), z.suffix));
        }
        let magnitude = z.re.hypot(z.im);
        if magnitude == 0.0 {
            return Ok(Complex::new(0.0, 0.0, z.suffix));
        }
        let sqrt_r = magnitude.sqrt();
        let half_angle = z.im.atan2(z.re) / 2.0;
        Ok(Complex::new(
            sqrt_r * half_angle.cos(),
            sqrt_r * half_angle.sin(),
            z.suffix,
        ))
    })
}

fn im_div(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_binary(ctx, args, Complex::div)
}

fn im_sub(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    complex_binary(ctx, args, |left, right| Ok(left.sub(right)))
}

fn im_power(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let base = complex_arg(ctx, args, 0)?;
        let exponent = complex_arg(ctx, args, 1)?;
        let out = if exponent.im == 0.0 && exponent.re.fract() == 0.0 && exponent.re.abs() <= 1024.0
        {
            let mut result = Complex::new(1.0, 0.0, base.suffix);
            let mut factor = base;
            let mut power = exponent.re.abs() as u32;
            while power > 0 {
                if power & 1 == 1 {
                    result = result.mul(factor);
                }
                power >>= 1;
                if power > 0 {
                    factor = factor.mul(factor);
                }
            }
            if exponent.re < 0.0 {
                Complex::new(1.0, 0.0, base.suffix).div(result)?
            } else {
                result
            }
        } else {
            if base.re == 0.0 && base.im == 0.0 {
                return Err(ExcelError::Num);
            }
            let ln = complex_ln(base)?;
            let product = ln.mul(exponent);
            let magnitude = product.re.exp();
            Complex::new(
                magnitude * product.im.cos(),
                magnitude * product.im.sin(),
                base.suffix,
            )
        };
        complex_result(out, ctx)
    })();
    excel_from(result)
}

fn collect_complex_values(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> Result<Vec<Complex>, ExcelError> {
    let mut values = Vec::new();
    for index in 0..args.len() {
        if is_missing_slot(args, index) {
            continue;
        }
        let raw = arg_raw(ctx, args, index).map_err(|error| match error {
            crate::error::FunctionError::Excel(error) => error,
            crate::error::FunctionError::Eval(_) => ExcelError::Num,
        })?;
        match raw {
            Value::Reference(reference) => {
                let array = ctx
                    .reference_to_array(&reference)
                    .map_err(|_| ExcelError::Value)?;
                collect_complex_array(&array, &mut values)?;
            }
            Value::Array(array) => collect_complex_array(&array, &mut values)?,
            Value::Error(error) => return Err(error),
            Value::Missing | Value::Empty => {}
            scalar => values.push(complex_from_scalar(&scalar, ctx.locale())?),
        }
    }
    if values.is_empty() {
        return Err(ExcelError::Num);
    }
    Ok(values)
}

fn collect_complex_array(array: &Array, values: &mut Vec<Complex>) -> Result<(), ExcelError> {
    for value in array.values() {
        match value {
            Value::Error(error) => return Err(*error),
            Value::Empty | Value::Missing => {}
            Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => {
                return Err(ExcelError::Value);
            }
            other => values.push(complex_from_scalar(other, &Locale::en_us())?),
        }
    }
    Ok(())
}

fn complex_from_scalar(value: &Value, locale: &Locale) -> Result<Complex, ExcelError> {
    match value {
        Value::Error(error) => Err(*error),
        Value::Number(number) => {
            if number.is_finite() {
                Ok(Complex::new(*number, 0.0, 'i'))
            } else {
                Err(ExcelError::Num)
            }
        }
        Value::Text(text) => parse_complex_text(text),
        Value::Empty | Value::Missing => Ok(Complex::new(0.0, 0.0, 'i')),
        Value::Bool(_) => {
            let text = coerce_to_text(value, locale)?;
            parse_complex_text(&text)
        }
        Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => Err(ExcelError::Value),
    }
}

fn im_sum(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let values = collect_complex_values(ctx, args)?;
        let mut total = Complex::new(0.0, 0.0, values[0].suffix);
        for value in values {
            total = total.add(value);
        }
        complex_result(total, ctx)
    })();
    excel_from(result)
}

fn im_product(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let values = collect_complex_values(ctx, args)?;
        let mut total = Complex::new(1.0, 0.0, values[0].suffix);
        for value in values {
            total = total.mul(value);
            if !total.is_finite() {
                return Err(ExcelError::Num);
            }
        }
        complex_result(total, ctx)
    })();
    excel_from(result)
}

// ---------------------------------------------------------------------------
// Bessel and error functions
// ---------------------------------------------------------------------------

const EULER_GAMMA: f64 = 0.577_215_664_901_532_9;
const BESSEL_MAX_ORDER: i64 = 10_000;

fn bessel_order(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> Result<i64, ExcelError> {
    let raw = number_arg(ctx, args, 1)?;
    let Some(order) = trunc_i64(raw) else {
        return Err(ExcelError::Num);
    };
    if !(0..=BESSEL_MAX_ORDER).contains(&order) {
        return Err(ExcelError::Num);
    }
    Ok(order)
}

fn bessel_j_series(x: f64, order: i64) -> f64 {
    let n = order as usize;
    if x == 0.0 {
        return if order == 0 { 1.0 } else { 0.0 };
    }
    let sign = if x < 0.0 && order % 2 == 1 { -1.0 } else { 1.0 };
    let ax = x.abs();
    let half = ax / 2.0;
    let mut term = if n == 0 {
        1.0
    } else {
        let ln_term = n as f64 * half.ln() - special::ln_gamma((n + 1) as f64);
        ln_term.exp()
    };
    if !term.is_finite() {
        return 0.0;
    }
    let mut sum = term;
    let u = half * half;
    for k in 0..600 {
        let kf = k as f64;
        term *= -u / ((kf + 1.0) * (kf + n as f64 + 1.0));
        sum += term;
        if term.abs() <= sum.abs() * 1e-16 && k > 4 {
            break;
        }
        if !sum.is_finite() {
            break;
        }
    }
    sign * sum
}

fn bessel_y_series_zero_one(x: f64) -> (f64, f64) {
    let j0 = bessel_j_series(x, 0);
    let j1 = bessel_j_series(x, 1);
    let u = x * x / 4.0;
    let mut term = 1.0;
    let mut harmonic = 0.0;
    let mut s0 = 0.0;
    let mut s0_prime = 0.0;
    for k in 1..=600 {
        let kf = k as f64;
        term *= u / (kf * kf);
        harmonic += 1.0 / kf;
        let sign = if k % 2 == 1 { 1.0 } else { -1.0 };
        let contribution = sign * harmonic * term;
        s0 += contribution;
        s0_prime += contribution * 2.0 * kf / x;
        if contribution.abs() <= (1.0 + s0.abs()) * 1e-17 && k > 4 {
            break;
        }
    }
    let l = (x / 2.0).ln() + EULER_GAMMA;
    let y0 = (2.0 / PI) * (l * j0 + s0);
    let y1 = (2.0 / PI) * (l * j1 - j0 / x - s0_prime);
    (y0, y1)
}

fn bessel_asymptotic(x: f64, order: i64, y_kind: bool) -> f64 {
    let mu = 4.0 * (order as f64) * (order as f64);
    let mut term = 1.0;
    let mut p = 1.0;
    let mut q = 0.0;
    for k in 1..=16 {
        let kf = k as f64;
        let odd = 2.0 * kf - 1.0;
        term *= (mu - odd * odd) / (kf * 8.0 * x);
        if k % 2 == 0 {
            let sign = if (k / 2) % 2 == 0 { 1.0 } else { -1.0 };
            p += sign * term;
        } else {
            let sign = if ((k - 1) / 2) % 2 == 0 { 1.0 } else { -1.0 };
            q += sign * term;
        }
        if term.abs() <= 1e-17 {
            break;
        }
    }
    let chi = x - order as f64 * PI / 2.0 - PI / 4.0;
    let amplitude = (2.0 / (PI * x)).sqrt();
    if y_kind {
        amplitude * (chi.sin() * p + chi.cos() * q)
    } else {
        amplitude * (chi.cos() * p - chi.sin() * q)
    }
}

fn bessel_j_value(x: f64, order: i64) -> f64 {
    if x == 0.0 {
        return if order == 0 { 1.0 } else { 0.0 };
    }
    let abs_x = x.abs();
    let parity = if x < 0.0 && order % 2 == 1 { -1.0 } else { 1.0 };
    let value = if abs_x > 25.0 && order <= 50 {
        bessel_asymptotic(abs_x, order, false)
    } else {
        bessel_j_series(abs_x, order)
    };
    parity * value
}

fn bessel_y_value(x: f64, order: i64) -> f64 {
    if order > 250 && x > 25.0 {
        let y0 = bessel_asymptotic(x, 0, true);
        let y1 = bessel_asymptotic(x, 1, true);
        let mut previous = y0;
        let mut current = y1;
        if order == 0 {
            return y0;
        }
        if order == 1 {
            return y1;
        }
        for n in 1..order {
            let next = 2.0 * n as f64 / x * current - previous;
            previous = current;
            current = next;
            if !current.is_finite() {
                return f64::NAN;
            }
        }
        return current;
    }
    let (mut previous, mut current) = if x > 25.0 {
        (bessel_asymptotic(x, 0, true), bessel_asymptotic(x, 1, true))
    } else {
        bessel_y_series_zero_one(x)
    };
    if order == 0 {
        return previous;
    }
    if order == 1 {
        return current;
    }
    for n in 1..order {
        let next = 2.0 * n as f64 / x * current - previous;
        previous = current;
        current = next;
        if !current.is_finite() {
            return f64::NAN;
        }
    }
    current
}

fn bessel_i_value(x: f64, order: i64) -> f64 {
    let sign = if x < 0.0 && order % 2 == 1 { -1.0 } else { 1.0 };
    let ax = x.abs();
    let half = ax / 2.0;
    if ax == 0.0 {
        return if order == 0 { 1.0 } else { 0.0 };
    }
    let n = order as usize;
    let mut term = if n == 0 {
        1.0
    } else {
        (n as f64 * half.ln() - special::ln_gamma((n + 1) as f64)).exp()
    };
    if !term.is_finite() {
        return f64::NAN;
    }
    let mut sum = term;
    let u = half * half;
    for k in 0..600 {
        let kf = k as f64;
        term *= u / ((kf + 1.0) * (kf + n as f64 + 1.0));
        sum += term;
        if !sum.is_finite() {
            return f64::NAN;
        }
        if term <= sum * 1e-17 && k > 4 {
            break;
        }
    }
    sign * sum
}

fn bessel_k_series(x: f64, order: i64) -> Result<f64, ExcelError> {
    let n = order as usize;
    let half = x / 2.0;
    let u = half * half;
    let mut sum1 = 0.0;
    if n > 0 {
        let mut term = special::gamma(n as f64);
        if !term.is_finite() {
            return Err(ExcelError::Num);
        }
        for k in 0..n {
            let kf = k as f64;
            let nk = n as f64;
            let denominator = (nk - kf) * kf;
            if k > 0 {
                term *= -u / denominator;
            }
            if !term.is_finite() {
                return Err(ExcelError::Num);
            }
            sum1 += term;
        }
        let scale = 0.5 * half.powi(-(order as i32));
        sum1 *= scale;
    }
    let i_n = bessel_i_value(x, order);
    let log_term = if order % 2 == 0 {
        -(half.ln()) * i_n
    } else {
        half.ln() * i_n
    };
    // Second infinite sum.
    let mut harmonic_k = 0.0;
    let mut harmonic_nk = 0.0;
    for k in 1..=n {
        harmonic_nk += 1.0 / k as f64;
    }
    let mut term = 1.0 / special::gamma((n + 1) as f64);
    let mut sum2 = 0.0;
    for k in 0..600 {
        let psi_sum = harmonic_k + harmonic_nk - 2.0 * EULER_GAMMA;
        let contribution = psi_sum * term;
        sum2 += contribution;
        if contribution.abs() <= (1.0 + sum2.abs()) * 1e-17 && k > 4 {
            break;
        }
        let kf = k as f64;
        harmonic_k += 1.0 / (kf + 1.0);
        harmonic_nk += 1.0 / (n as f64 + kf + 1.0);
        term *= u / ((kf + 1.0) * (n as f64 + kf + 1.0));
        if !term.is_finite() {
            return Err(ExcelError::Num);
        }
    }
    let factor = 0.5 * if order % 2 == 0 { 1.0 } else { -1.0 } * half.powi(order as i32);
    let value = sum1 + log_term + factor * sum2;
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExcelError::Num)
    }
}

fn bessel_k_asymptotic(x: f64, order: i64) -> f64 {
    let mu = 4.0 * (order as f64) * (order as f64);
    let mut term = 1.0;
    let mut sum = 1.0;
    for k in 1..=16 {
        let kf = k as f64;
        let odd = 2.0 * kf - 1.0;
        term *= (mu - odd * odd) / (kf * 8.0 * x);
        sum += term;
        if term.abs() <= sum.abs() * 1e-17 {
            break;
        }
    }
    (PI / (2.0 * x)).sqrt() * (-x).exp() * sum
}

fn bessel_k_value(x: f64, order: i64) -> Result<f64, ExcelError> {
    if x > 25.0 && order <= 250 {
        return Ok(bessel_k_asymptotic(x, order));
    }
    if x > 25.0 {
        let mut previous = bessel_k_asymptotic(x, 0);
        let mut current = bessel_k_asymptotic(x, 1);
        if order == 0 {
            return Ok(previous);
        }
        if order == 1 {
            return Ok(current);
        }
        for n in 1..order {
            let next = previous + 2.0 * n as f64 / x * current;
            previous = current;
            current = next;
            if !current.is_finite() {
                return Err(ExcelError::Num);
            }
        }
        return Ok(current);
    }
    bessel_k_series(x, order)
}

fn fn_besselj(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let x = number_arg(ctx, args, 0)?;
        let order = bessel_order(ctx, args)?;
        if !x.is_finite() {
            return Err(ExcelError::Num);
        }
        finite_value(bessel_j_value(x, order))
    })();
    excel_from(result)
}

fn fn_bessely(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let x = number_arg(ctx, args, 0)?;
        let order = bessel_order(ctx, args)?;
        if !x.is_finite() || x <= 0.0 {
            return Err(ExcelError::Num);
        }
        finite_value(bessel_y_value(x, order))
    })();
    excel_from(result)
}

fn fn_besseli(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let x = number_arg(ctx, args, 0)?;
        let order = bessel_order(ctx, args)?;
        if !x.is_finite() {
            return Err(ExcelError::Num);
        }
        finite_value(bessel_i_value(x, order))
    })();
    excel_from(result)
}

fn fn_besselk(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let x = number_arg(ctx, args, 0)?;
        let order = bessel_order(ctx, args)?;
        if !x.is_finite() || x <= 0.0 {
            return Err(ExcelError::Num);
        }
        finite_value(bessel_k_value(x, order)?)
    })();
    excel_from(result)
}

fn fn_erf(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let lower = number_arg(ctx, args, 0)?;
        if is_missing_slot(args, 1) {
            finite_value(special::erf(lower))
        } else {
            let upper = number_arg(ctx, args, 1)?;
            finite_value(special::erf(upper) - special::erf(lower))
        }
    })();
    excel_from(result)
}

fn fn_erf_precise(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let x = number_arg(ctx, args, 0)?;
        finite_value(special::erf(x))
    })();
    excel_from(result)
}

fn fn_erfc(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let x = number_arg(ctx, args, 0)?;
        finite_value(special::erfc(x))
    })();
    excel_from(result)
}

fn fn_erfc_precise(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    fn_erfc(ctx, args)
}

fn fn_delta(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let first = number_arg(ctx, args, 0)?;
        let second = if is_missing_slot(args, 1) {
            0.0
        } else {
            number_arg(ctx, args, 1)?
        };
        Ok(Value::Number(if first == second { 1.0 } else { 0.0 }))
    })();
    excel_from(result)
}

fn fn_gestep(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let number = number_arg(ctx, args, 0)?;
        let step = if is_missing_slot(args, 1) {
            0.0
        } else {
            number_arg(ctx, args, 1)?
        };
        Ok(Value::Number(if number >= step { 1.0 } else { 0.0 }))
    })();
    excel_from(result)
}

// ---------------------------------------------------------------------------
// CONVERT
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnitCategory {
    Mass,
    Distance,
    Time,
    Pressure,
    Force,
    Energy,
    Power,
    Magnetism,
    Temperature,
    Volume,
    Area,
    Information,
    Speed,
}

#[derive(Debug, Clone, Copy)]
enum TempScale {
    Celsius,
    Fahrenheit,
    Kelvin,
    Rankine,
    Reaumur,
}

#[derive(Debug, Clone, Copy)]
struct UnitDef {
    symbol: &'static str,
    category: UnitCategory,
    factor: f64,
    metric_prefix: bool,
    binary_prefix: bool,
}

#[derive(Debug, Clone, Copy)]
enum ParsedUnit {
    Linear { category: UnitCategory, factor: f64 },
    Temperature(TempScale),
}

const UNITS: &[UnitDef] = &[
    // Mass (grams)
    UnitDef {
        symbol: "g",
        category: UnitCategory::Mass,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "sg",
        category: UnitCategory::Mass,
        factor: 14_593.902_937_206_365,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "lbm",
        category: UnitCategory::Mass,
        factor: 453.592_37,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "u",
        category: UnitCategory::Mass,
        factor: 1.660_539_066_6e-24,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ozm",
        category: UnitCategory::Mass,
        factor: 28.349_523_125,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "grain",
        category: UnitCategory::Mass,
        factor: 0.064_798_91,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "cwt",
        category: UnitCategory::Mass,
        factor: 45_359.237,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "shweight",
        category: UnitCategory::Mass,
        factor: 45_359.237,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "uk_cwt",
        category: UnitCategory::Mass,
        factor: 50_802.345_44,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "lcwt",
        category: UnitCategory::Mass,
        factor: 50_802.345_44,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "hweight",
        category: UnitCategory::Mass,
        factor: 50_802.345_44,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "stone",
        category: UnitCategory::Mass,
        factor: 6_350.293_18,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ton",
        category: UnitCategory::Mass,
        factor: 907_184.74,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "uk_ton",
        category: UnitCategory::Mass,
        factor: 1_016_046.908_8,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "LTON",
        category: UnitCategory::Mass,
        factor: 1_016_046.908_8,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "brton",
        category: UnitCategory::Mass,
        factor: 1_016_046.908_8,
        metric_prefix: false,
        binary_prefix: false,
    },
    // Distance (meters)
    UnitDef {
        symbol: "m",
        category: UnitCategory::Distance,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "mi",
        category: UnitCategory::Distance,
        factor: 1_609.344,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Nmi",
        category: UnitCategory::Distance,
        factor: 1_852.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "in",
        category: UnitCategory::Distance,
        factor: 0.0254,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ft",
        category: UnitCategory::Distance,
        factor: 0.3048,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "yd",
        category: UnitCategory::Distance,
        factor: 0.9144,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ang",
        category: UnitCategory::Distance,
        factor: 1e-10,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ell",
        category: UnitCategory::Distance,
        factor: 1.143,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ly",
        category: UnitCategory::Distance,
        factor: 9.460_730_472_580_8e15,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "parsec",
        category: UnitCategory::Distance,
        factor: 3.085_677_581_491_367e16,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "pc",
        category: UnitCategory::Distance,
        factor: 3.085_677_581_491_367e16,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Picapt",
        category: UnitCategory::Distance,
        factor: 0.0254 / 72.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Pica",
        category: UnitCategory::Distance,
        factor: 0.0254 / 72.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "pica",
        category: UnitCategory::Distance,
        factor: 0.0254 / 6.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "survey_mi",
        category: UnitCategory::Distance,
        factor: 1_609.347_218_694_437_5,
        metric_prefix: false,
        binary_prefix: false,
    },
    // Time (seconds)
    UnitDef {
        symbol: "yr",
        category: UnitCategory::Time,
        factor: 31_557_600.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "day",
        category: UnitCategory::Time,
        factor: 86_400.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "d",
        category: UnitCategory::Time,
        factor: 86_400.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "hr",
        category: UnitCategory::Time,
        factor: 3_600.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "mn",
        category: UnitCategory::Time,
        factor: 60.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "min",
        category: UnitCategory::Time,
        factor: 60.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "sec",
        category: UnitCategory::Time,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "s",
        category: UnitCategory::Time,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    // Pressure (pascals)
    UnitDef {
        symbol: "Pa",
        category: UnitCategory::Pressure,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "p",
        category: UnitCategory::Pressure,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "atm",
        category: UnitCategory::Pressure,
        factor: 101_325.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "at",
        category: UnitCategory::Pressure,
        factor: 101_325.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "mmHg",
        category: UnitCategory::Pressure,
        factor: 133.322_387_415,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "psi",
        category: UnitCategory::Pressure,
        factor: 6_894.757_293_168_361,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Torr",
        category: UnitCategory::Pressure,
        factor: 101_325.0 / 760.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    // Force (newtons)
    UnitDef {
        symbol: "N",
        category: UnitCategory::Force,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "dyn",
        category: UnitCategory::Force,
        factor: 1e-5,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "dy",
        category: UnitCategory::Force,
        factor: 1e-5,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "lbf",
        category: UnitCategory::Force,
        factor: 4.448_221_615_260_5,
        metric_prefix: false,
        binary_prefix: false,
    },
    // Energy (joules)
    UnitDef {
        symbol: "J",
        category: UnitCategory::Energy,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "e",
        category: UnitCategory::Energy,
        factor: 1e-7,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "c",
        category: UnitCategory::Energy,
        factor: 4.184,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "cal",
        category: UnitCategory::Energy,
        factor: 4.1868,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "eV",
        category: UnitCategory::Energy,
        factor: 1.602_176_634e-19,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ev",
        category: UnitCategory::Energy,
        factor: 1.602_176_634e-19,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "HPh",
        category: UnitCategory::Energy,
        factor: 2_684_519.537_696_172_7,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "hh",
        category: UnitCategory::Energy,
        factor: 2_684_519.537_696_172_7,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Wh",
        category: UnitCategory::Energy,
        factor: 3_600.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "wh",
        category: UnitCategory::Energy,
        factor: 3_600.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "flb",
        category: UnitCategory::Energy,
        factor: 1.355_817_948_331_400_3,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "BTU",
        category: UnitCategory::Energy,
        factor: 1_055.055_852_62,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "btu",
        category: UnitCategory::Energy,
        factor: 1_055.055_852_62,
        metric_prefix: false,
        binary_prefix: false,
    },
    // Power (watts)
    UnitDef {
        symbol: "HP",
        category: UnitCategory::Power,
        factor: 745.699_871_582_270_2,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "h",
        category: UnitCategory::Power,
        factor: 745.699_871_582_270_2,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "PS",
        category: UnitCategory::Power,
        factor: 735.498_75,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "W",
        category: UnitCategory::Power,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "w",
        category: UnitCategory::Power,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    // Magnetism (tesla)
    UnitDef {
        symbol: "T",
        category: UnitCategory::Magnetism,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ga",
        category: UnitCategory::Magnetism,
        factor: 1e-4,
        metric_prefix: false,
        binary_prefix: false,
    },
    // Temperature (special conversion)
    UnitDef {
        symbol: "C",
        category: UnitCategory::Temperature,
        factor: 1.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "cel",
        category: UnitCategory::Temperature,
        factor: 1.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "F",
        category: UnitCategory::Temperature,
        factor: 1.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "fah",
        category: UnitCategory::Temperature,
        factor: 1.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "K",
        category: UnitCategory::Temperature,
        factor: 1.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "kel",
        category: UnitCategory::Temperature,
        factor: 1.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Rank",
        category: UnitCategory::Temperature,
        factor: 1.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Reau",
        category: UnitCategory::Temperature,
        factor: 1.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    // Volume (liters)
    UnitDef {
        symbol: "tsp",
        category: UnitCategory::Volume,
        factor: 0.004_928_921_593_75,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "tspm",
        category: UnitCategory::Volume,
        factor: 0.005,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "tbs",
        category: UnitCategory::Volume,
        factor: 0.014_786_764_781_25,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "oz",
        category: UnitCategory::Volume,
        factor: 0.029_573_529_562_5,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "cup",
        category: UnitCategory::Volume,
        factor: 0.236_588_236_5,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "pt",
        category: UnitCategory::Volume,
        factor: 0.473_176_473,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "us_pt",
        category: UnitCategory::Volume,
        factor: 0.473_176_473,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "uk_pt",
        category: UnitCategory::Volume,
        factor: 0.568_261_25,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "qt",
        category: UnitCategory::Volume,
        factor: 0.946_352_946,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "uk_qt",
        category: UnitCategory::Volume,
        factor: 1.136_522_5,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "gal",
        category: UnitCategory::Volume,
        factor: 3.785_411_784,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "uk_gal",
        category: UnitCategory::Volume,
        factor: 4.546_09,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "l",
        category: UnitCategory::Volume,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "L",
        category: UnitCategory::Volume,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "lt",
        category: UnitCategory::Volume,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "m3",
        category: UnitCategory::Volume,
        factor: 1_000.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "m^3",
        category: UnitCategory::Volume,
        factor: 1_000.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ang3",
        category: UnitCategory::Volume,
        factor: 1e-27,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ang^3",
        category: UnitCategory::Volume,
        factor: 1e-27,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "barrel",
        category: UnitCategory::Volume,
        factor: 158.987_294_928,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "bushel",
        category: UnitCategory::Volume,
        factor: 35.239_070_166_88,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ft3",
        category: UnitCategory::Volume,
        factor: 28.316_846_592,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ft^3",
        category: UnitCategory::Volume,
        factor: 28.316_846_592,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "in3",
        category: UnitCategory::Volume,
        factor: 0.016_387_064,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "in^3",
        category: UnitCategory::Volume,
        factor: 0.016_387_064,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ly3",
        category: UnitCategory::Volume,
        factor: 8.467_866_646_237_156e50,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ly^3",
        category: UnitCategory::Volume,
        factor: 8.467_866_646_237_156e50,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "mi3",
        category: UnitCategory::Volume,
        factor: 4_168_181_825_440.579,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "mi^3",
        category: UnitCategory::Volume,
        factor: 4_168_181_825_440.579,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "yd3",
        category: UnitCategory::Volume,
        factor: 764.554_857_984,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "yd^3",
        category: UnitCategory::Volume,
        factor: 764.554_857_984,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Nmi3",
        category: UnitCategory::Volume,
        factor: 6_352_182_208_000.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Nmi^3",
        category: UnitCategory::Volume,
        factor: 6_352_182_208_000.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Picapt3",
        category: UnitCategory::Volume,
        factor: 4.394_168e-8,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Picapt^3",
        category: UnitCategory::Volume,
        factor: 4.394_168e-8,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Pica3",
        category: UnitCategory::Volume,
        factor: 4.394_168e-8,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Pica^3",
        category: UnitCategory::Volume,
        factor: 4.394_168e-8,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "GRT",
        category: UnitCategory::Volume,
        factor: 2_831.684_659_2,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "regton",
        category: UnitCategory::Volume,
        factor: 2_831.684_659_2,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "MTON",
        category: UnitCategory::Volume,
        factor: 1_132.673_863_68,
        metric_prefix: false,
        binary_prefix: false,
    },
    // Area (square meters)
    UnitDef {
        symbol: "uk_acre",
        category: UnitCategory::Area,
        factor: 4_046.856_422_4,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "us_acre",
        category: UnitCategory::Area,
        factor: 4_046.872_609_874_252,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ang2",
        category: UnitCategory::Area,
        factor: 1e-20,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ang^2",
        category: UnitCategory::Area,
        factor: 1e-20,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ar",
        category: UnitCategory::Area,
        factor: 100.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ft2",
        category: UnitCategory::Area,
        factor: 0.092_903_04,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ft^2",
        category: UnitCategory::Area,
        factor: 0.092_903_04,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ha",
        category: UnitCategory::Area,
        factor: 10_000.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "in2",
        category: UnitCategory::Area,
        factor: 0.000_645_16,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "in^2",
        category: UnitCategory::Area,
        factor: 0.000_645_16,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ly2",
        category: UnitCategory::Area,
        factor: 8.950_542_107_481_89e31,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ly^2",
        category: UnitCategory::Area,
        factor: 8.950_542_107_481_89e31,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "m2",
        category: UnitCategory::Area,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "m^2",
        category: UnitCategory::Area,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Morgen",
        category: UnitCategory::Area,
        factor: 2_500.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "mi2",
        category: UnitCategory::Area,
        factor: 2_589_988.110_336,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "mi^2",
        category: UnitCategory::Area,
        factor: 2_589_988.110_336,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Nmi2",
        category: UnitCategory::Area,
        factor: 3_429_904.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Nmi^2",
        category: UnitCategory::Area,
        factor: 3_429_904.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Picapt2",
        category: UnitCategory::Area,
        factor: 1.244_521_604_938_271_6e-7,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Picapt^2",
        category: UnitCategory::Area,
        factor: 1.244_521_604_938_271_6e-7,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Pica2",
        category: UnitCategory::Area,
        factor: 1.244_521_604_938_271_6e-7,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Pica^2",
        category: UnitCategory::Area,
        factor: 1.244_521_604_938_271_6e-7,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "yd2",
        category: UnitCategory::Area,
        factor: 0.836_127_36,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "yd^2",
        category: UnitCategory::Area,
        factor: 0.836_127_36,
        metric_prefix: false,
        binary_prefix: false,
    },
    // Information (bits)
    UnitDef {
        symbol: "bit",
        category: UnitCategory::Information,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: true,
    },
    UnitDef {
        symbol: "byte",
        category: UnitCategory::Information,
        factor: 8.0,
        metric_prefix: true,
        binary_prefix: true,
    },
    // Speed (meters/second)
    UnitDef {
        symbol: "admkn",
        category: UnitCategory::Speed,
        factor: 1_853.184 / 3_600.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "kn",
        category: UnitCategory::Speed,
        factor: 1_852.0 / 3_600.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "m/h",
        category: UnitCategory::Speed,
        factor: 1.0 / 3_600.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "m/hr",
        category: UnitCategory::Speed,
        factor: 1.0 / 3_600.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "m/s",
        category: UnitCategory::Speed,
        factor: 1.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "m/sec",
        category: UnitCategory::Speed,
        factor: 1.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "mph",
        category: UnitCategory::Speed,
        factor: 0.447_04,
        metric_prefix: false,
        binary_prefix: false,
    },
];

const DECIMAL_PREFIXES: &[(&str, f64)] = &[
    ("Y", 1e24),
    ("Z", 1e21),
    ("E", 1e18),
    ("P", 1e15),
    ("T", 1e12),
    ("G", 1e9),
    ("M", 1e6),
    ("k", 1e3),
    ("h", 1e2),
    ("da", 10.0),
    ("e", 10.0),
    ("d", 1e-1),
    ("c", 1e-2),
    ("m", 1e-3),
    ("u", 1e-6),
    ("n", 1e-9),
    ("p", 1e-12),
    ("f", 1e-15),
    ("a", 1e-18),
    ("z", 1e-21),
    ("y", 1e-24),
];

const BINARY_PREFIXES: &[(&str, f64)] = &[
    ("Yi", 1.208_925_819_614_629_2e24),
    ("Zi", 1.180_591_620_717_411_3e21),
    ("Ei", 1.152_921_504_606_847e18),
    ("Pi", 1.125_899_906_842_624e15),
    ("Ti", 1_099_511_627_776.0),
    ("Gi", 1_073_741_824.0),
    ("Mi", 1_048_576.0),
    ("ki", 1_024.0),
];

fn temp_scale(unit: &str) -> Option<TempScale> {
    match unit {
        "C" | "cel" => Some(TempScale::Celsius),
        "F" | "fah" => Some(TempScale::Fahrenheit),
        "K" | "kel" => Some(TempScale::Kelvin),
        "Rank" => Some(TempScale::Rankine),
        "Reau" => Some(TempScale::Reaumur),
        _ => None,
    }
}

fn to_celsius(scale: TempScale, value: f64) -> f64 {
    match scale {
        TempScale::Celsius => value,
        TempScale::Fahrenheit => (value - 32.0) * 5.0 / 9.0,
        TempScale::Kelvin => value - 273.15,
        TempScale::Rankine => (value - 491.67) * 5.0 / 9.0,
        TempScale::Reaumur => value * 1.25,
    }
}

fn from_celsius(scale: TempScale, value: f64) -> f64 {
    match scale {
        TempScale::Celsius => value,
        TempScale::Fahrenheit => value * 9.0 / 5.0 + 32.0,
        TempScale::Kelvin => value + 273.15,
        TempScale::Rankine => (value + 273.15) * 9.0 / 5.0,
        TempScale::Reaumur => value / 1.25,
    }
}

fn parse_unit(unit: &str) -> Option<ParsedUnit> {
    if let Some(scale) = temp_scale(unit) {
        return Some(ParsedUnit::Temperature(scale));
    }
    if let Some(def) = UNITS.iter().find(|def| def.symbol == unit) {
        return Some(ParsedUnit::Linear {
            category: def.category,
            factor: def.factor,
        });
    }
    for (prefix, multiplier) in BINARY_PREFIXES {
        if let Some(rest) = unit.strip_prefix(prefix)
            && let Some(def) = UNITS
                .iter()
                .find(|def| def.symbol == rest && def.binary_prefix)
        {
            return Some(ParsedUnit::Linear {
                category: def.category,
                factor: def.factor * multiplier,
            });
        }
    }
    for (prefix, multiplier) in DECIMAL_PREFIXES {
        if let Some(rest) = unit.strip_prefix(prefix)
            && let Some(def) = UNITS
                .iter()
                .find(|def| def.symbol == rest && def.metric_prefix)
        {
            let exponent = match rest {
                "m2" | "m^2" => 2i32,
                "m3" | "m^3" => 3i32,
                _ => 1i32,
            };
            return Some(ParsedUnit::Linear {
                category: def.category,
                factor: def.factor * multiplier.powi(exponent),
            });
        }
    }
    None
}

fn convert_units(number: f64, from: &str, to: &str) -> Result<f64, ExcelError> {
    let from_unit = parse_unit(from).ok_or(ExcelError::Na)?;
    let to_unit = parse_unit(to).ok_or(ExcelError::Na)?;
    match (from_unit, to_unit) {
        (ParsedUnit::Temperature(a), ParsedUnit::Temperature(b)) => {
            finite_result(from_celsius(b, to_celsius(a, number)))
        }
        (
            ParsedUnit::Linear {
                category: from_category,
                factor: from_factor,
            },
            ParsedUnit::Linear {
                category: to_category,
                factor: to_factor,
            },
        ) => {
            if from_category != to_category {
                return Err(ExcelError::Na);
            }
            finite_result(number * from_factor / to_factor)
        }
        _ => Err(ExcelError::Na),
    }
}

fn finite_result(value: f64) -> Result<f64, ExcelError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExcelError::Num)
    }
}

fn fn_convert(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let number = number_arg(ctx, args, 0)?;
        let from = arg_text(ctx, args, 1).map_err(|error| match error {
            crate::error::FunctionError::Excel(error) => error,
            crate::error::FunctionError::Eval(_) => ExcelError::Num,
        })?;
        let to = arg_text(ctx, args, 2).map_err(|error| match error {
            crate::error::FunctionError::Excel(error) => error,
            crate::error::FunctionError::Eval(_) => ExcelError::Num,
        })?;
        let value = convert_units(number, &from, &to)?;
        finite_value(value)
    })();
    excel_from(result)
}
