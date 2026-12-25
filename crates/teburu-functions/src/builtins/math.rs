//! Mathematical pilot functions.

mod aggregates;
mod basic;
mod combinatorics;
mod dimensions;
mod matrix;
mod numerals;
mod rounding;
mod series;
mod trigonometry;

use aggregates::{fn_aggregate, fn_percentof, fn_subtotal, fn_sumsq};
use basic::{
    collect_aggregate_numbers, fn_abs, fn_int, fn_max, fn_min, fn_mod, fn_product, fn_sign, fn_sum,
    fn_sumif, fn_sumifs, fn_sumproduct, fn_trunc, round_decimal,
};
use combinatorics::{
    combinations, ctx_free_finite, fn_combin, fn_combina, fn_fact, fn_factdouble, fn_gcd, fn_lcm,
    fn_permut, fn_permutationa,
};
use dimensions::{fn_column, fn_columns, fn_pi, fn_rand, fn_randbetween, fn_row, fn_rows};
pub(crate) use matrix::MAX_MATRIX_DIM;
use matrix::{fn_mdeterm, fn_minverse, fn_mmult, fn_munit};
use numerals::{fn_arabic, fn_base, fn_decimal, fn_roman};
use rounding::{
    fn_ceiling, fn_ceiling_math, fn_ceiling_precise, fn_even, fn_floor, fn_floor_math,
    fn_floor_precise, fn_mround, fn_odd, fn_quotient, fn_round, fn_rounddown, fn_roundup,
};

use series::{fn_multinomial, fn_seriessum, fn_sumx2my2, fn_sumx2py2, fn_sumxmy2};
use trigonometry::{
    binary_number, fn_acos, fn_acosh, fn_acot, fn_acoth, fn_asin, fn_asinh, fn_atan, fn_atan2,
    fn_atanh, fn_cos, fn_cosh, fn_cot, fn_coth, fn_csc, fn_csch, fn_degrees, fn_exp, fn_ln, fn_log,
    fn_log10, fn_power, fn_radians, fn_sec, fn_sech, fn_sin, fn_sinh, fn_sqrt, fn_sqrtpi, fn_tan,
    fn_tanh, unary_number,
};

use teburu_core::address::CellAddr;
use teburu_core::ids::SheetId;
use teburu_core::value::ExcelError;

use teburu_calc::coerce::{coerce_to_number, coerce_to_text};
use teburu_calc::error::{EvalError, FunctionError, FunctionResult};
use teburu_calc::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use teburu_calc::value::{Array, Value};

use super::criteria_arg;
use super::{meta, reference_aggregation_metadata, register_native, volatile_metadata};
use teburu_calc::helpers::{
    arg_number, arg_number_or, arg_raw, arg_value, is_missing_slot, lift_unary, number_value,
    reference_populated_values, trunc_i64, value_to_array,
};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RoundMode {
    Nearest,
    Up,
    Down,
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

#[derive(Debug, Clone, Copy, Default)]
struct AggregateCollectOptions {
    ignore_errors: bool,
    ignore_hidden: bool,
    ignore_filtered: bool,
    suppress_calls: &'static [&'static str],
}
