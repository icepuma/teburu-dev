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
//! the operand suffix; complex text inputs are capped at 32,767 bytes
//! (`TB-CALC-RESOURCE-LIMIT`, resource `complex_text_length`) and complex
//! references honor array/fuel budgets. Bessel series/asymptotic expansions are deterministic,
//! bounded, and reject invalid orders/domains with `#NUM!`. All calculations
//! use plain IEEE-754 arithmetic and standard elementary functions (no host
//! math FFI or ambient state) and are wasm32-compatible.

mod bessel;
mod bits;
mod complex;
mod radix;
mod units;

use bessel::{fn_besseli, fn_besselj, fn_besselk, fn_bessely};
use bits::{fn_bitand, fn_bitlshift, fn_bitor, fn_bitrshift, fn_bitxor};
use complex::{
    fn_complex, im_abs, im_argument, im_conjugate, im_cos, im_cosh, im_cot, im_csc, im_csch,
    im_div, im_exp, im_imaginary, im_ln, im_log2, im_log10, im_power, im_product, im_real, im_sec,
    im_sech, im_sin, im_sinh, im_sqrt, im_sub, im_sum, im_tan,
};
use radix::{
    fn_bin2dec, fn_bin2hex, fn_bin2oct, fn_dec2bin, fn_dec2hex, fn_dec2oct, fn_hex2bin, fn_hex2dec,
    fn_hex2oct, fn_oct2bin, fn_oct2dec, fn_oct2hex,
};
use units::fn_convert;

use std::f64::consts::{LN_2, LN_10, PI};

use teburu_core::value::ExcelError;

use teburu_calc::coerce::{Locale, coerce_to_number, coerce_to_text, format_number_general};
use teburu_calc::error::{EvalError, FunctionError, FunctionResult};
use teburu_calc::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use teburu_calc::special;
use teburu_calc::value::{Array, Value};

use super::{meta, register_native};
use teburu_calc::helpers::{arg_number, arg_raw, arg_text, arg_value, is_missing_slot, trunc_i64};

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
        teburu_calc::error::FunctionError::Excel(error) => error,
        teburu_calc::error::FunctionError::Eval(_) => ExcelError::Num,
    })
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
