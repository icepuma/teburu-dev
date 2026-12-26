//! Pilot built-in worksheet functions.
//!
//! This module registers the first calculation-engine pilot function set via
//! [`register_all`]. Functions are implemented with the same metadata-driven
//! [`teburu_calc::registry::Function`] ABI as custom/host functions, using shared
//! helpers from [`teburu_calc::helpers`] and [`teburu_calc::criteria`] for argument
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
#[cfg(any(feature = "lookup", feature = "math", feature = "statistical"))]
mod extent;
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

#[cfg(any(feature = "math", feature = "statistical"))]
pub(crate) const MAX_MATRIX_DIM: usize = 128;

use teburu_calc::registry::{FunctionRegistry, RegistryError};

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
    feature = "web"
))]
use teburu_calc::{
    error::FunctionResult,
    registry::{CallArg, FunctionCategory, FunctionContext, FunctionMetadata},
    value::Value,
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
pub fn enabled_families() -> Vec<&'static str> {
    vec![
        #[cfg(feature = "logical")]
        "logical",
        #[cfg(feature = "math")]
        "math",
        #[cfg(feature = "text")]
        "text",
        #[cfg(feature = "date")]
        "date",
        #[cfg(feature = "lookup")]
        "lookup",
        #[cfg(feature = "array")]
        "array",
        #[cfg(feature = "lambda")]
        "lambda",
        #[cfg(feature = "statistical")]
        "statistical",
        #[cfg(feature = "format")]
        "format",
        #[cfg(feature = "financial")]
        "financial",
        #[cfg(feature = "engineering")]
        "engineering",
        #[cfg(feature = "database")]
        "database",
        #[cfg(feature = "cube")]
        "cube",
        #[cfg(feature = "web")]
        "web",
    ]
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
    feature = "web"
))]
pub(crate) fn register_native(
    registry: &mut FunctionRegistry,
    metadata: FunctionMetadata,
    name: &'static str,
    func: fn(&mut dyn FunctionContext, &[CallArg<'_>]) -> FunctionResult<Value>,
) -> Result<(), RegistryError> {
    registry.register_native(metadata, name, func)
}

/// Returns metadata for `SUM`-like reference-aware aggregations.
#[cfg(any(feature = "math", feature = "statistical"))]
pub(crate) fn reference_aggregation_metadata(
    name: &str,
    min_args: usize,
    category: FunctionCategory,
) -> FunctionMetadata {
    use teburu_calc::registry::{ArgMode, ArrayBehavior};

    meta(name, min_args, None, category)
        .with_arg_mode(ArgMode::Reference)
        .with_array_behavior(ArrayBehavior::ArrayAware)
}

/// Marker helper for volatile date/time functions.
#[cfg(any(feature = "logical", feature = "math", feature = "date"))]
pub(crate) fn volatile_metadata(
    name: &str,
    min_args: usize,
    max_args: Option<usize>,
    category: FunctionCategory,
) -> FunctionMetadata {
    use teburu_calc::registry::{ArgMode, Volatility};

    meta(name, min_args, max_args, category)
        .with_arg_mode(ArgMode::Value)
        .with_volatility(Volatility::Volatile)
}

/// Actual/actual basis shared by YEARFRAC and the financial functions.
/// Intervals longer than a year use the average length of all calendar years touched.
#[cfg(any(feature = "date", feature = "financial"))]
fn actual_year_length(start: (i32, u8, u8), end: (i32, u8, u8)) -> f64 {
    use teburu_core::date::is_leap_year;
    let (first, m1, d1) = start.min(end);
    let (last, m2, d2) = start.max(end);
    if first == last {
        return if is_leap_year(first) { 366.0 } else { 365.0 };
    }
    if last == first + 1 && (m2, d2) <= (m1, d1) {
        let includes_leap_day = (is_leap_year(first) && (m1, d1) <= (2, 29))
            || (is_leap_year(last) && (m2, d2) >= (2, 29));
        return if includes_leap_day { 366.0 } else { 365.0 };
    }
    let leap_days = |y: i32| y / 4 - y / 100 + y / 400;
    365.0 + f64::from(leap_days(last) - leap_days(first - 1)) / f64::from(last - first + 1)
}

#[cfg(any(feature = "math", feature = "database", feature = "lookup"))]
fn variance(values: &[f64], sample: bool) -> Option<f64> {
    let count = values.len();
    if count == 0 || (sample && count < 2) {
        return None;
    }
    let average = values.iter().sum::<f64>() / count as f64;
    let total: f64 = values
        .iter()
        .map(|value| {
            let difference = value - average;
            difference * difference
        })
        .sum();
    Some(total / if sample { count - 1 } else { count } as f64)
}

#[cfg(any(feature = "math", feature = "statistical"))]
fn criteria_arg(
    ctx: &mut dyn FunctionContext,
    arguments: &[CallArg<'_>],
    criteria_index: usize,
) -> FunctionResult<teburu_calc::Criteria> {
    use teburu_core::value::ExcelError;
    let value = teburu_calc::helpers::arg_value(ctx, arguments, criteria_index)?;
    let locale = ctx.locale().clone();
    let value = match value {
        Value::Reference(reference) => {
            let array = if reference.single_area().is_some() {
                ctx.reference_to_array(&reference)?
            } else {
                return Err(ExcelError::Value.into());
            };
            array.get(0, 0).cloned().unwrap_or(Value::Empty)
        }
        Value::Array(array) if array.len() == 1 => array.get(0, 0).cloned().unwrap_or(Value::Empty),
        other => other,
    };
    Ok(teburu_calc::Criteria::from_value(&value, &locale)?)
}
