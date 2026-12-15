//! Pilot built-in worksheet functions.
//!
//! This module registers the first calculation-engine pilot function set via
//! [`register_all`]. Functions are implemented with the same metadata-driven
//! [`crate::registry::Function`] ABI as custom/host functions, using shared
//! helpers from [`crate::helpers`] and [`crate::criteria`] for argument
//! evaluation, coercion, array lifting, criteria, and lambda invocation.
//!
//! # Implemented pilot coverage
//!
//! - **Logical/information**: `IF`, `IFERROR`, `IFNA`, `IFS`, `SWITCH`, `AND`,
//!   `OR`, `NOT`, `XOR`, `ISBLANK`, `ISERROR`, `ISERR`, `ISNA`, `ISNUMBER`,
//!   `ISTEXT`, `ISLOGICAL`, `ISREF`, `ISFORMULA`, `TYPE`, `ERROR.TYPE`, `NA`,
//!   `N`, `TRUE`, `FALSE`, `ISOMITTED`.
//! - **Math**: `SUM`, `PRODUCT`, `ABS`, `SIGN`, `INT`, `TRUNC`, `MOD`,
//!   `ROUND`, `ROUNDUP`, `ROUNDDOWN`, `MIN`, `MAX`, `SUMPRODUCT`, `SUMIF`,
//!   `SUMIFS`, `ROW`, `ROWS`, `COLUMN`, `COLUMNS`, `PI`, `RAND`,
//!   `RANDBETWEEN`.
//! - **Text**: `LEN`, `LEFT`, `RIGHT`, `MID`, `FIND`, `SEARCH`, `SUBSTITUTE`,
//!   `REPLACE`, `TRIM`, `LOWER`, `UPPER`, `PROPER`, `CONCAT`/`CONCATENATE`,
//!   `TEXTJOIN`, `VALUE`, `EXACT`.
//! - **Date**: `DATE`, `YEAR`, `MONTH`, `DAY`, `TODAY`, `NOW`, `EDATE`,
//!   `EOMONTH`.
//! - **Lookup/reference**: `CHOOSE`, `INDEX`, `MATCH`, `XMATCH`, `XLOOKUP`,
//!   `VLOOKUP`, `HLOOKUP`, `LOOKUP`, `INDIRECT`, `OFFSET`, `ADDRESS`, `AREAS`,
//!   `SHEET`, `SHEETS`, `FORMULATEXT`.
//! - **Dynamic arrays**: `FILTER`, `SORT`, `SORTBY`, `UNIQUE`, `SEQUENCE`,
//!   `RANDARRAY`.
//! - **Date/time**: `DATE`, `YEAR`, `MONTH`, `DAY`, `TIME`, `TODAY`, `NOW`,
//!   `EDATE`, `EOMONTH`, `WEEKDAY`, `WEEKNUM`.
//! - **Lambdas/higher-order**: `LET`/`LAMBDA` special forms (bound IR),
//!   `MAP`, `REDUCE`, `SCAN`, `BYROW`, `BYCOL`, `MAKEARRAY`.
//!
//! Later M6 waves add the remaining catalog (statistical, financial, dynamic
//! array reshaping beyond the pilot set, number-format `TEXT`, etc.).
//! `LET` and `LAMBDA` are bound as dedicated IR nodes by the binder and
//! evaluated by the evaluator rather than registered as ordinary functions.
//! `INDIRECT` currently supports A1-style reference text (including
//! sheet-qualified references, ranges, and defined names); R1C1 text
//! (`a1=FALSE`) returns `#REF!` and is outside this parser slice.

mod array;
mod date;
mod lambda;
mod logical;
mod lookup;
mod math;
mod text;

use crate::error::FunctionResult;
use crate::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionMetadata,
    FunctionRegistry, RegistryError, Volatility,
};
use crate::value::Value;

pub(crate) use crate::helpers::{
    arg_bool, arg_bool_or, arg_number, arg_number_or, arg_raw, arg_text, arg_value,
    is_missing_slot, lift_unary, number_value, reference_populated_values, trunc_i64,
    value_to_array,
};

/// Registers all pilot built-in functions into `registry`.
///
/// # Errors
///
/// Returns [`RegistryError`] if the built-in metadata table contains a
/// duplicate name or alias collision (checked by unit tests).
pub fn register_all(registry: &mut FunctionRegistry) -> Result<(), RegistryError> {
    logical::register(registry)?;
    math::register(registry)?;
    text::register(registry)?;
    date::register(registry)?;
    lookup::register(registry)?;
    lambda::register(registry)?;
    array::register(registry)?;
    Ok(())
}

pub(crate) fn meta(
    name: &str,
    min_args: usize,
    max_args: Option<usize>,
    category: FunctionCategory,
) -> FunctionMetadata {
    FunctionMetadata::new(name, min_args, max_args, category)
}

pub(crate) fn register_native(
    registry: &mut FunctionRegistry,
    metadata: FunctionMetadata,
    name: &'static str,
    func: fn(&mut dyn FunctionContext, &[CallArg<'_>]) -> FunctionResult<Value>,
) -> Result<(), RegistryError> {
    registry.register_native(metadata, name, func)
}

/// Returns metadata for `SUM`-like reference-aware aggregations.
pub(crate) fn reference_aggregation_metadata(
    name: &str,
    min_args: usize,
    category: FunctionCategory,
) -> FunctionMetadata {
    meta(name, min_args, None, category)
        .with_arg_mode(ArgMode::Reference)
        .with_array_behavior(ArrayBehavior::ArrayAware)
}

/// Marker helper for volatile date/time functions.
pub(crate) fn volatile_metadata(
    name: &str,
    min_args: usize,
    max_args: Option<usize>,
    category: FunctionCategory,
) -> FunctionMetadata {
    meta(name, min_args, max_args, category)
        .with_arg_mode(ArgMode::Value)
        .with_volatility(Volatility::Volatile)
}
