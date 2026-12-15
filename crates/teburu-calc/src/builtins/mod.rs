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
//!   `ISTEXT`, `ISLOGICAL`, `ISNONTEXT`, `ISEVEN`, `ISODD`, `ISREF`,
//!   `ISFORMULA`, `TYPE`, `ERROR.TYPE`, `NA`, `N`, `TRUE`, `FALSE`,
//!   `ISOMITTED`, `CELL`/`INFO` (capability/default-backed environment info).
//! - **Math**: `SUM`, `PRODUCT`, `ABS`, `SIGN`, `INT`, `TRUNC`, `MOD`,
//!   `ROUND`, `ROUNDUP`, `ROUNDDOWN`, `MIN`, `MAX`, `SUMPRODUCT`, `SUMIF`,
//!   `SUMIFS`, `ROW`, `ROWS`, `COLUMN`, `COLUMNS`, `PI`, `RAND`,
//!   `RANDBETWEEN`, roots/logarithms/hyperbolics/trigonometry, rounding
//!   families (`CEILING*`, `FLOOR*`, `MROUND`, `EVEN`, `ODD`, `QUOTIENT`),
//!   combinatorics, `GCD`/`LCM`, `BASE`/`DECIMAL`, `ROMAN`/`ARABIC`,
//!   `MULTINOMIAL`, `SERIESSUM`, `SUMX2*`/`SUMXMY2`, `SUBTOTAL`, `AGGREGATE`.
//! - **Text**: `LEN`, `LEFT`, `RIGHT`, `MID`, `FIND`, `SEARCH`, `SUBSTITUTE`,
//!   `REPLACE`, `TRIM`, `LOWER`, `UPPER`, `PROPER`, `CONCAT`/`CONCATENATE`,
//!   `TEXTJOIN`, `VALUE`, `EXACT`, `CHAR`, `CODE`, `CLEAN`, `REPT`, `T`, `UNICHAR`,
//!   `UNICODE`, `TEXT`, `DOLLAR`, `FIXED`, `NUMBERVALUE`, `TEXTSPLIT`,
//!   `TEXTBEFORE`, `TEXTAFTER`, `VALUETOTEXT`, `ARRAYTOTEXT`.
//! - **Date**: `DATE`, `YEAR`, `MONTH`, `DAY`, `TODAY`, `NOW`, `EDATE`,
//!   `EOMONTH`.
//! - **Lookup/reference**: `CHOOSE`, `INDEX`, `MATCH`, `XMATCH`, `XLOOKUP`,
//!   `VLOOKUP`, `HLOOKUP`, `LOOKUP`, `INDIRECT`, `OFFSET`, `ADDRESS`, `AREAS`,
//!   `SHEET`, `SHEETS`, `FORMULATEXT`.
//! - **Dynamic arrays**: `FILTER`, `SORT`, `SORTBY`, `UNIQUE`, `SEQUENCE`,
//!   `RANDARRAY`, `TOCOL`, `TOROW`, `WRAPROWS`, `WRAPCOLS`, `TAKE`, `DROP`,
//!   `CHOOSEROWS`, `CHOOSECOLS`, `EXPAND`, `VSTACK`, `HSTACK`, `TRANSPOSE`.
//! - **Statistical** (feature `statistical`): aggregates/conditionals
//!   (`AVERAGE*`, `COUNT*`, `COUNTBLANK`, `COUNTIF*`, `AVERAGEIF*`,
//!   `MAXIFS`/`MINIFS`, `MEDIAN`, `MODE*`, `LARGE`/`SMALL`, `RANK*`,
//!   percentiles/quartiles/percent ranks, `STDEV*`, `VAR*`, correlation and
//!   covariance, `DEVSQ`, `AVEDEV`, `GEOMEAN`, `HARMEAN`, `TRIMMEAN`, `SKEW*`,
//!   `KURT`, `FREQUENCY`, `MAXA`/`MINA`), distributions/inverses/tests, and
//!   regression/forecast families including legacy compatibility names.
//! - **Date/time**: `DATE`, `YEAR`, `MONTH`, `DAY`, `HOUR`, `MINUTE`, `SECOND`,
//!   `TIME`, `TODAY`, `NOW`, `EDATE`, `EOMONTH`, `WEEKDAY`, `WEEKNUM`,
//!   `ISOWEEKNUM`, `DATEDIF`, `DAYS`, `DAYS360`, `YEARFRAC`, `NETWORKDAYS*`,
//!   `WORKDAY*`, `DATEVALUE`, `TIMEVALUE`.
//! - **Lambdas/higher-order**: `LET`/`LAMBDA` special forms (bound IR),
//!   `MAP`, `REDUCE`, `SCAN`, `BYROW`, `BYCOL`, `MAKEARRAY`.
//!
//! Later M6 waves add the remaining catalog (financial, engineering, database,
//! cube/web, regex text, time-series `FORECAST.ETS*`, etc.).
//! `LET` and `LAMBDA` are bound as dedicated IR nodes by the binder and
//! evaluated by the evaluator rather than registered as ordinary functions.
//! `INDIRECT` currently supports A1-style reference text (including
//! sheet-qualified references, ranges, and defined names); R1C1 text
//! (`a1=FALSE`) returns `#REF!` and is outside this parser slice.

#[cfg(feature = "array")]
mod array;
#[cfg(feature = "cube")]
mod capability_cube;
#[cfg(any(feature = "cube", feature = "web", feature = "text"))]
mod capability_helpers;
#[cfg(feature = "web")]
mod capability_web;
#[cfg(feature = "database")]
mod database;
#[cfg(feature = "date")]
mod date;
#[cfg(feature = "statistical")]
mod distributions;
#[cfg(feature = "engineering")]
mod engineering;
#[cfg(feature = "statistical")]
mod ets;
#[cfg(feature = "financial")]
mod financial;
#[cfg(feature = "lookup")]
mod grouping;
#[cfg(feature = "lambda")]
mod lambda;
#[cfg(feature = "logical")]
mod logical;
#[cfg(feature = "lookup")]
mod lookup;
#[cfg(feature = "math")]
mod math;
#[cfg(feature = "statistical")]
mod regression;
#[cfg(feature = "statistical")]
mod stat_helpers;
#[cfg(feature = "statistical")]
mod statistical;
#[cfg(feature = "text")]
mod text;

use crate::error::FunctionResult;
use crate::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionMetadata,
    FunctionRegistry, RegistryError, Volatility,
};
use crate::value::Value;

#[cfg(any(
    feature = "logical",
    feature = "math",
    feature = "statistical",
    feature = "text",
    feature = "date",
    feature = "lookup",
    feature = "array",
    feature = "lambda",
    feature = "financial",
    feature = "engineering",
    feature = "database",
    feature = "cube",
    feature = "format",
    feature = "web"
))]
#[allow(unused_imports)]
pub(crate) use crate::helpers::{
    arg_bool_or, arg_number, arg_number_or, arg_raw, arg_text, arg_value, is_missing_slot,
    lift_unary, number_value, reference_populated_values, trunc_i64, value_to_array,
};

/// Registers all built-in function families compiled into this build into
/// `registry`.
///
/// # Errors
///
/// Returns [`RegistryError`] if the built-in metadata table contains a
/// duplicate name or alias collision (checked by unit tests).
pub fn register_all(registry: &mut FunctionRegistry) -> Result<(), RegistryError> {
    #[cfg(not(any(
        feature = "logical",
        feature = "math",
        feature = "statistical",
        feature = "text",
        feature = "date",
        feature = "lookup",
        feature = "array",
        feature = "lambda",
        feature = "financial",
        feature = "engineering",
        feature = "database",
        feature = "cube",
        feature = "web"
    )))]
    let _ = registry;
    #[cfg(feature = "logical")]
    logical::register(registry)?;
    #[cfg(feature = "math")]
    math::register(registry)?;
    #[cfg(feature = "text")]
    text::register(registry)?;
    #[cfg(feature = "statistical")]
    statistical::register(registry)?;
    #[cfg(feature = "statistical")]
    distributions::register(registry)?;
    #[cfg(feature = "statistical")]
    regression::register(registry)?;
    #[cfg(feature = "statistical")]
    ets::register(registry)?;
    #[cfg(feature = "date")]
    date::register(registry)?;
    #[cfg(feature = "lookup")]
    lookup::register(registry)?;
    #[cfg(feature = "lookup")]
    grouping::register(registry)?;
    #[cfg(feature = "lambda")]
    lambda::register(registry)?;
    #[cfg(feature = "array")]
    array::register(registry)?;
    #[cfg(feature = "financial")]
    financial::register(registry)?;
    #[cfg(feature = "engineering")]
    engineering::register(registry)?;
    #[cfg(feature = "database")]
    database::register(registry)?;
    #[cfg(feature = "cube")]
    capability_cube::register(registry)?;
    #[cfg(feature = "web")]
    capability_web::register(registry)?;
    Ok(())
}

/// Lists the additive function-family feature names compiled into this build.
///
/// This is useful for diagnostics and coverage tooling; the returned slice is
/// deterministic and lists the enabled family modules plus `format` when the
/// format feature is active.
#[must_use]
#[allow(unused_mut, clippy::vec_init_then_push)]
pub fn enabled_families() -> Vec<&'static str> {
    let mut families = Vec::new();
    #[cfg(feature = "logical")]
    families.push("logical");
    #[cfg(feature = "math")]
    families.push("math");
    #[cfg(feature = "text")]
    families.push("text");
    #[cfg(feature = "date")]
    families.push("date");
    #[cfg(feature = "lookup")]
    families.push("lookup");
    #[cfg(feature = "array")]
    families.push("array");
    #[cfg(feature = "lambda")]
    families.push("lambda");
    #[cfg(feature = "statistical")]
    families.push("statistical");
    #[cfg(feature = "format")]
    families.push("format");
    #[cfg(feature = "financial")]
    families.push("financial");
    #[cfg(feature = "engineering")]
    families.push("engineering");
    #[cfg(feature = "database")]
    families.push("database");
    #[cfg(feature = "cube")]
    families.push("cube");
    #[cfg(feature = "web")]
    families.push("web");
    families
}

#[cfg(any(
    feature = "logical",
    feature = "math",
    feature = "statistical",
    feature = "text",
    feature = "date",
    feature = "lookup",
    feature = "array",
    feature = "lambda",
    feature = "financial",
    feature = "engineering",
    feature = "database",
    feature = "cube",
    feature = "format",
    feature = "web"
))]
pub(crate) fn meta(
    name: &str,
    min_args: usize,
    max_args: Option<usize>,
    category: FunctionCategory,
) -> FunctionMetadata {
    FunctionMetadata::new(name, min_args, max_args, category)
}

#[cfg(any(
    feature = "logical",
    feature = "math",
    feature = "statistical",
    feature = "text",
    feature = "date",
    feature = "lookup",
    feature = "array",
    feature = "lambda",
    feature = "financial",
    feature = "engineering",
    feature = "database",
    feature = "cube",
    feature = "format",
    feature = "web"
))]
#[allow(dead_code)]
pub(crate) fn register_native(
    registry: &mut FunctionRegistry,
    metadata: FunctionMetadata,
    name: &'static str,
    func: fn(&mut dyn FunctionContext, &[CallArg<'_>]) -> FunctionResult<Value>,
) -> Result<(), RegistryError> {
    registry.register_native(metadata, name, func)
}

/// Returns metadata for `SUM`-like reference-aware aggregations.
#[cfg(any(
    feature = "logical",
    feature = "math",
    feature = "statistical",
    feature = "text",
    feature = "date",
    feature = "lookup",
    feature = "array",
    feature = "lambda",
    feature = "financial",
    feature = "engineering",
    feature = "database",
    feature = "cube",
    feature = "format",
    feature = "web"
))]
#[allow(dead_code)]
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
#[cfg(any(
    feature = "logical",
    feature = "math",
    feature = "statistical",
    feature = "text",
    feature = "date",
    feature = "lookup",
    feature = "array",
    feature = "lambda",
    feature = "financial",
    feature = "engineering",
    feature = "database",
    feature = "cube",
    feature = "format",
    feature = "web"
))]
#[allow(dead_code)]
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
